use crate::library::{Row, State};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use torrent_engine::{Phase, TrackerStatus};

#[derive(Default)]
pub(super) struct Metrics {
    pub all: usize,
    pub active: usize,
    pub downloading: usize,
    pub seeding: usize,
    pub complete: usize,
    pub paused: usize,
    pub failed: usize,
    pub down: u64,
    pub up: u64,
    pub peers: usize,
    pub ports: BTreeSet<u16>,
    pub working_trackers: usize,
    pub trackers: usize,
    dht: [usize; 5],
}

impl Metrics {
    pub fn new(rows: &[Row]) -> Self {
        let mut metrics = Self {
            all: rows.len(),
            ..Self::default()
        };
        for row in rows {
            let p = &row.progress;
            metrics.complete += usize::from(complete(row));
            metrics.paused += usize::from(row.state == State::Paused);
            metrics.failed += usize::from(row.state == State::Failed);
            if row.state != State::Running {
                continue;
            }
            metrics.active += 1;
            metrics.downloading += usize::from(downloading(row));
            metrics.seeding += usize::from(p.phase == Phase::Seeding);
            metrics.down = metrics.down.saturating_add(p.down_rate);
            metrics.up = metrics.up.saturating_add(p.up_rate);
            metrics.peers += p.peers;
            if p.port != 0 {
                metrics.ports.insert(p.port);
            }
            for tracker in p.trackers.iter() {
                if tracker.endpoint == "DHT" {
                    let index = match tracker.status {
                        TrackerStatus::Working => 0,
                        TrackerStatus::Updating => 1,
                        TrackerStatus::Pending => 2,
                        TrackerStatus::Failed => 3,
                        TrackerStatus::Disabled => 4,
                    };
                    metrics.dht[index] += 1;
                } else {
                    metrics.trackers += 1;
                    metrics.working_trackers +=
                        usize::from(tracker.status == TrackerStatus::Working);
                }
            }
        }
        metrics
    }

    pub fn dht_status(&self) -> (Option<TrackerStatus>, &'static str) {
        let [working, updating, pending, failed, disabled] = self.dht;
        if self.active == 0 {
            (None, "нет задач")
        } else if working > 0 {
            (Some(TrackerStatus::Working), "работает")
        } else if updating > 0 {
            (Some(TrackerStatus::Updating), "обновляется")
        } else if pending > 0 || working + updating + pending + failed + disabled < self.active {
            (Some(TrackerStatus::Pending), "ожидание")
        } else if failed > 0 {
            (Some(TrackerStatus::Failed), "ошибка")
        } else {
            (Some(TrackerStatus::Disabled), "отключён")
        }
    }
}

pub(super) fn complete(row: &Row) -> bool {
    let p = &row.progress;
    p.phase == Phase::Seeding || (p.total > 0 && p.verified >= p.total)
}

pub(super) fn downloading(row: &Row) -> bool {
    row.state == State::Running && !complete(row)
}

fn connected_types(row: &Row) -> (usize, usize) {
    let p = &row.progress;
    let (mut seeds, mut leeches) = (0, 0);
    if p.piece_count > 0 {
        for peer in p.peer_details.iter() {
            match peer.pieces {
                Some(pieces) if pieces == p.piece_count => seeds += 1,
                Some(_) => leeches += 1,
                None => {}
            }
        }
    }
    (seeds, leeches)
}

fn reported(row: &Row, seeds: bool) -> Option<u64> {
    row.progress
        .trackers
        .iter()
        .filter_map(|t| if seeds { t.seeders } else { t.leechers })
        .max()
}

pub(super) fn peer_count_values(row: &Row, seeds: bool) -> (usize, Option<u64>) {
    let (seeders, leechers) = connected_types(row);
    (if seeds { seeders } else { leechers }, reported(row, seeds))
}

pub(super) fn peer_counts(row: &Row) -> [String; 2] {
    let (seeds, leeches) = connected_types(row);
    let all_classified = seeds + leeches == row.progress.peers;
    let counts = |connected, reported: Option<u64>| {
        let connected = if all_classified {
            format!("{connected}")
        } else if connected > 0 {
            format!("≥{connected}")
        } else {
            "—".into()
        };
        let reported = reported.map_or_else(|| "—".into(), |count| count.to_string());
        format!("{connected} / {reported}")
    };
    [
        counts(seeds, reported(row, true)),
        counts(leeches, reported(row, false)),
    ]
}

#[derive(Clone, Copy, Debug)]
pub(super) struct DiskUsage {
    pub available: u64,
    pub free: u64,
    pub total: u64,
}

impl DiskUsage {
    pub fn used_fraction(self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.total.saturating_sub(self.free) as f64 / self.total as f64) as f32
    }

    pub fn nearly_full(self) -> bool {
        self.total > 0 && self.free <= self.total / 10
    }
}

#[derive(Default)]
pub(crate) struct DiskSpace {
    sampled_at: Option<Instant>,
    drives: Vec<Drive>,
}

pub(super) struct Drive {
    pub name: String,
    pub path: PathBuf,
    pub usage: Option<DiskUsage>,
    pending: Option<JoinHandle<Option<DiskUsage>>>,
}

impl Drive {
    pub(super) fn loading(&self) -> bool {
        self.pending.is_some()
    }
}

impl DiskSpace {
    pub(super) fn drives(&self) -> &[Drive] {
        &self.drives
    }

    pub(super) fn refresh(&mut self) {
        for drive in &mut self.drives {
            if drive.pending.as_ref().is_some_and(JoinHandle::is_finished)
                && let Some(task) = drive.pending.take()
            {
                drive.usage = task.join().ok().flatten();
            }
        }
        if self
            .sampled_at
            .is_some_and(|at| at.elapsed() < Duration::from_secs(10))
        {
            return;
        }
        self.sampled_at = Some(Instant::now());
        let volumes = drive_paths();
        self.drives
            .retain(|drive| volumes.iter().any(|(_, path)| path == &drive.path));
        for (name, path) in volumes {
            let index = match self.drives.iter().position(|drive| drive.path == path) {
                Some(index) => index,
                None => {
                    let index = self.drives.len();
                    self.drives.push(Drive {
                        name,
                        path: path.clone(),
                        usage: None,
                        pending: None,
                    });
                    index
                }
            };
            let drive = &mut self.drives[index];
            if drive.pending.is_none() {
                drive.pending = std::thread::Builder::new()
                    .name("disk-space".into())
                    .spawn(move || free_bytes(&path))
                    .ok();
            }
        }
    }
}

#[cfg(windows)]
fn drive_paths() -> Vec<(String, PathBuf)> {
    use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;

    // The bitmask contains one bit for each currently assigned drive letter.
    let mask = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .filter(|letter| mask & (1 << (letter - b'A')) != 0)
        .map(|letter| {
            (
                format!("{}:", char::from(letter)),
                PathBuf::from(format!("{}:\\", char::from(letter))),
            )
        })
        .collect()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn drive_paths() -> Vec<(String, PathBuf)> {
    Vec::new()
}

#[cfg(windows)]
fn free_bytes(path: &Path) -> Option<DiskUsage> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        Storage::FileSystem::GetDiskFreeSpaceExW,
        System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode},
    };

    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0;
    let mut total = 0;
    let mut available = 0;
    // An empty removable drive must not open a Windows error dialog from the probe thread.
    let ok = unsafe {
        SetThreadErrorMode(SEM_FAILCRITICALERRORS, std::ptr::null_mut());
        GetDiskFreeSpaceExW(path.as_ptr(), &mut available, &mut total, &mut free)
    };
    (ok != 0 && total > 0).then_some(DiskUsage {
        available,
        free,
        total,
    })
}

#[cfg(not(any(windows, target_os = "macos")))]
fn free_bytes(_: &Path) -> Option<DiskUsage> {
    None
}

#[cfg(target_os = "macos")]
fn drive_paths() -> Vec<(String, PathBuf)> {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    // Probe the writable APFS data volume, not the sealed system snapshot.
    let data = PathBuf::from("/System/Volumes/Data");
    let mut drives = vec![(
        "Системный том".into(),
        if data.is_dir() {
            data
        } else {
            PathBuf::from("/")
        },
    )];
    // MNT_NOWAIT uses the kernel's cached mount list; no network volume is probed here.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if count <= 0 {
        return drives;
    }
    let mut mounts = Vec::<libc::statfs>::with_capacity(count as usize + 8);
    let bytes =
        (mounts.capacity() * std::mem::size_of::<libc::statfs>()).min(i32::MAX as usize) as i32;
    let count = unsafe { libc::getfsstat(mounts.as_mut_ptr(), bytes, libc::MNT_NOWAIT) };
    if count <= 0 {
        return drives;
    }
    // getfsstat initializes at most the number of records that fit in the buffer.
    unsafe {
        mounts.set_len((count as usize).min(mounts.capacity()));
    }
    for mount in mounts {
        if mount.f_flags & libc::MNT_LOCAL as u32 == 0 {
            continue;
        }
        let bytes: Vec<u8> = mount
            .f_mntonname
            .iter()
            .take_while(|&&byte| byte != 0)
            .map(|&byte| byte as u8)
            .collect();
        let path = PathBuf::from(OsStr::from_bytes(&bytes));
        if path.parent() != Some(Path::new("/Volumes")) {
            continue;
        }
        let Some(name) = path.file_name() else {
            continue;
        };
        drives.push((name.to_string_lossy().into_owned(), path));
    }
    drives[1..].sort_by(|left, right| left.0.cmp(&right.0));
    drives
}

#[cfg(target_os = "macos")]
fn free_bytes(path: &Path) -> Option<DiskUsage> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::statfs>::uninit();
    if unsafe { libc::statfs(path.as_ptr(), info.as_mut_ptr()) } != 0 {
        return None;
    }
    let info = unsafe { info.assume_init() };
    let block = u64::from(info.f_bsize);
    (info.f_blocks > 0).then_some(DiskUsage {
        available: info.f_bavail.saturating_mul(block),
        free: info.f_bfree.saturating_mul(block),
        total: info.f_blocks.saturating_mul(block),
    })
}

#[cfg(test)]
mod disk_tests {
    use super::DiskUsage;

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_system_volume_reports_capacity() {
        let drives = super::drive_paths();
        let (_, path) = drives.first().expect("system volume");
        let usage = super::free_bytes(path).expect("statfs on system volume");
        assert!(usage.total > 0);
        assert!(usage.free <= usage.total);
        assert!(usage.available <= usage.total);
        assert!(
            super::free_bytes(std::path::Path::new("/nonexistent-boringtorrent-volume")).is_none()
        );
    }

    #[test]
    fn usage_and_warning_follow_volume_capacity_not_available_quota() {
        let disk = DiskUsage {
            available: 5,
            free: 40,
            total: 100,
        };
        assert!((disk.used_fraction() - 0.6).abs() < 0.001);
        assert!(!disk.nearly_full());
        assert!(!DiskUsage { free: 11, ..disk }.nearly_full());
        assert!(DiskUsage { free: 10, ..disk }.nearly_full());
        assert!(DiskUsage { free: 0, ..disk }.nearly_full());
        assert_eq!(DiskUsage { free: 0, ..disk }.used_fraction(), 1.0);
        assert_eq!(DiskUsage { free: 120, ..disk }.used_fraction(), 0.0);
        let unknown = DiskUsage { total: 0, ..disk };
        assert!(!unknown.nearly_full());
        assert_eq!(unknown.used_fraction(), 0.0);
    }
}
