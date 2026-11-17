use crate::{
    Journal, LogLevel, PeerProgress, TrackerProgress, TrackerStatus, dht, limits,
    metainfo::{Hash, MAX_META, Magnet, Metainfo, sha1},
    network::NetworkPolicy,
    peer,
    storage::{Storage, ranges},
    telemetry::PeerMetrics,
    tracker::{self, Announce, Event},
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{Read, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{Mutex as AsyncMutex, broadcast, watch},
    task::{JoinSet, spawn_blocking},
    time::{Instant, timeout},
};
use tokio_util::sync::CancellationToken;
use url::Url;

pub enum Input {
    Torrent(Metainfo),
    Magnet(Magnet),
}

impl Input {
    pub fn hash(&self) -> Hash {
        match self {
            Self::Torrent(meta) => meta.hash,
            Self::Magnet(magnet) => magnet.hash,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Torrent(meta) => &meta.name,
            Self::Magnet(magnet) => &magnet.name,
        }
    }

    pub fn local_metadata(self, cache: &Path) -> Result<Option<Metainfo>> {
        match self {
            Self::Torrent(meta) => Ok(Some(meta)),
            Self::Magnet(magnet) => match read_cache(cache.to_owned(), magnet.hash) {
                Ok(bytes) => Ok(Some(Metainfo::from_info(&bytes, magnet.trackers)?)),
                Err(error)
                    if error
                        .downcast_ref::<std::io::Error>()
                        .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
                {
                    Ok(None)
                }
                Err(error) => Err(error),
            },
        }
    }
}

pub struct Config {
    pub folder: PathBuf,
    pub metadata_cache: Option<PathBuf>,
    pub dht: bool,
    pub listen_port: u16,
    pub journal: Journal,
    pub allow_local_network: bool,
    /// Only enable for magnets explicitly identified as public by the user.
    pub public_magnet: bool,
    pub allow_existing_files: bool,
    pub file_state: Option<PathBuf>,
}

impl Config {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            metadata_cache: None,
            dht: true,
            listen_port: 0,
            journal: Journal::default(),
            allow_local_network: false,
            public_magnet: false,
            allow_existing_files: false,
            file_state: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Queued,
    Metadata,
    Checking,
    Waiting,
    WaitingData,
    Downloading,
    Seeding,
}

#[derive(Clone, Debug)]
pub struct Progress {
    pub name: String,
    pub phase: Phase,
    pub total: u64,
    pub verified: u64,
    pub down_rate: u64,
    pub up_rate: u64,
    pub uploaded: u64,
    pub peers: usize,
    pub port: u16,
    pub detail: String,
    pub files: Arc<[FileProgress]>,
    pub info_hash: Option<Hash>,
    pub piece_length: usize,
    pub piece_count: usize,
    pub verified_pieces: usize,
    pub downloaded: u64,
    pub elapsed: Duration,
    pub known_peers: usize,
    pub peer_details: Arc<[PeerProgress]>,
    pub trackers: Arc<[TrackerProgress]>,
    pub completed_download: bool,
}

#[derive(Clone, Debug)]
pub struct FileProgress {
    pub path: Arc<Path>,
    pub total: u64,
    pub verified: u64,
    pub active_pieces: usize,
    pub pieces: usize,
    pub verified_pieces: usize,
    pub down_rate: u64,
}

impl Progress {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            phase: Phase::Checking,
            total: 0,
            verified: 0,
            down_rate: 0,
            up_rate: 0,
            uploaded: 0,
            peers: 0,
            port: 0,
            detail: String::new(),
            files: Arc::from([]),
            info_hash: None,
            piece_length: 0,
            piece_count: 0,
            verified_pieces: 0,
            downloaded: 0,
            elapsed: Duration::ZERO,
            known_peers: 0,
            peer_details: Arc::from([]),
            trackers: Arc::from([]),
            completed_download: false,
        }
    }

    pub fn eta(&self) -> Option<Duration> {
        let remaining = self.total.saturating_sub(self.verified);
        (remaining != 0 && self.down_rate != 0 && self.phase == Phase::Downloading)
            .then(|| Duration::from_secs(remaining.div_ceil(self.down_rate)))
    }

    fn set_metadata(&mut self, meta: &Metainfo) {
        self.name = meta.name.clone();
        self.total = meta.length;
        self.info_hash = Some(meta.hash);
        self.piece_length = meta.piece_length;
        self.piece_count = meta.pieces.len();
        self.trackers = meta.trackers.iter().map(TrackerProgress::new).collect();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Piece {
    Missing,
    Reserved,
    Verified,
}

struct Pieces {
    items: Vec<Piece>,
    verified: u64,
    verified_pieces: usize,
    cursor: usize,
    missing: usize,
    reserved_bytes: usize,
    files: Vec<FileProgress>,
    file_revision: u64,
}

const DOWNLOAD_MEMORY: usize = 64 * 1024 * 1024;
const OUTBOUND_LIMIT: usize = 24;
const CONNECTION_LIMIT: usize = 40;
const FLUSH_INTERVAL: Duration = Duration::from_secs(2);

pub(crate) struct Swarm {
    pub network: NetworkPolicy,
    pub meta: Arc<Metainfo>,
    pub id: Hash,
    pub cancel: CancellationToken,
    pub changes: broadcast::Sender<usize>,
    pub downloaded: AtomicU64,
    pub uploaded: AtomicU64,
    pub live_peers: Mutex<HashMap<SocketAddr, Arc<PeerMetrics>>>,
    pub alternatives: AtomicBool,
    pub journal: Journal,
    pieces: Mutex<Pieces>,
    disk: Arc<AsyncMutex<Storage>>,
}

pub(crate) struct Reservation {
    swarm: Arc<Swarm>,
    pub index: usize,
    pub len: usize,
    _memory: tokio::sync::SemaphorePermit<'static>,
}

impl Reservation {
    pub async fn commit(self, data: Vec<u8>) -> Result<()> {
        let mut disk = self.swarm.disk.clone().lock_owned().await;
        if self.swarm.cancel.is_cancelled() {
            return Ok(());
        }
        spawn_blocking(move || self.write(&mut disk, &data)).await?
    }

    fn write(&self, disk: &mut Storage, data: &[u8]) -> Result<()> {
        let swarm = &self.swarm;
        ensure!(
            sha1(data) == swarm.meta.pieces[self.index],
            "пир прислал повреждённую часть {} (SHA-1)",
            self.index + 1
        );
        disk.write(&swarm.meta, self.index, data)
            .map_err(DiskError)?;
        let mut pieces = swarm.pieces.lock().unwrap();
        pieces.items[self.index] = Piece::Verified;
        pieces.verified += self.len as u64;
        pieces.verified_pieces += 1;
        credit_piece(&swarm.meta, &mut pieces.files, self.index, self.len);
        pieces.file_revision += 1;
        let _ = swarm.changes.send(self.index);
        Ok(())
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let mut pieces = self.swarm.pieces.lock().unwrap();
        pieces.reserved_bytes -= self.len;
        change_file_activity(&self.swarm.meta, &mut pieces.files, self.index, false);
        pieces.file_revision += 1;
        if pieces.items[self.index] == Piece::Reserved {
            pieces.items[self.index] = Piece::Missing;
            pieces.missing += 1;
        }
    }
}

#[derive(Debug)]
struct DiskError(anyhow::Error);

impl std::fmt::Display for DiskError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "ошибка диска: {:#}", self.0)
    }
}

impl std::error::Error for DiskError {}

impl Swarm {
    fn verified(&self) -> u64 {
        self.pieces.lock().unwrap().verified
    }

    fn update_file_progress(&self, progress: &mut Progress, revision: &mut u64) {
        let pieces = self.pieces.lock().unwrap();
        if *revision != pieces.file_revision {
            progress.verified = pieces.verified;
            progress.verified_pieces = pieces.verified_pieces;
            progress.files = Arc::from(pieces.files.clone());
            *revision = pieces.file_revision;
        }
    }

    pub fn complete(&self) -> bool {
        self.verified() == self.meta.length
    }

    pub fn available(&self, index: usize) -> bool {
        self.pieces.lock().unwrap().items[index] == Piece::Verified
    }

    pub fn bitfield(&self) -> Vec<u8> {
        let pieces = self.pieces.lock().unwrap();
        let mut bytes = vec![0; pieces.items.len().div_ceil(8)];
        for (index, piece) in pieces.items.iter().enumerate() {
            if *piece == Piece::Verified {
                bytes[index / 8] |= 0x80 >> (index % 8);
            }
        }
        bytes
    }

    pub fn reserve(self: &Arc<Self>, remote: &[bool]) -> Option<Reservation> {
        let mut pieces = self.pieces.lock().unwrap();
        let len = pieces.items.len();
        let capacity = DOWNLOAD_MEMORY - pieces.reserved_bytes;
        if pieces.missing == 0 || capacity == 0 {
            return None;
        }
        let index = (pieces.cursor..len)
            .chain(0..pieces.cursor)
            .find(|&index| {
                remote[index]
                    && pieces.items[index] == Piece::Missing
                    && self.meta.piece_size(index) <= capacity
            })?;
        let size = self.meta.piece_size(index);
        let memory = limits::DOWNLOAD_BYTES.try_acquire_many(size as u32).ok()?;
        pieces.items[index] = Piece::Reserved;
        pieces.missing -= 1;
        pieces.reserved_bytes += size;
        change_file_activity(&self.meta, &mut pieces.files, index, true);
        pieces.file_revision += 1;
        pieces.cursor = (index + 1) % len;
        Some(Reservation {
            swarm: self.clone(),
            index,
            len: size,
            _memory: memory,
        })
    }

    pub async fn read(&self, index: usize, begin: usize, len: usize) -> Result<Vec<u8>> {
        let mut disk = self.disk.clone().lock_owned().await;
        let meta = self.meta.clone();
        let result = spawn_blocking(move || disk.read(&meta, index, begin, len))
            .await?
            .and_then(|data| data.context("проверенная часть отсутствует на диске"));
        Ok(result.map_err(DiskError)?)
    }

    async fn flush(&self) -> Result<()> {
        let mut disk = self.disk.clone().lock_owned().await;
        spawn_blocking(move || disk.flush())
            .await?
            .map_err(DiskError)?;
        Ok(())
    }
}

fn file_progress(meta: &Metainfo, verified: &[bool]) -> Vec<FileProgress> {
    let mut files: Vec<_> = meta
        .files
        .iter()
        .map(|file| FileProgress {
            path: Arc::from(file.path.as_path()),
            total: file.len,
            verified: 0,
            active_pieces: 0,
            pieces: if file.len == 0 {
                0
            } else {
                ((file.offset + file.len - 1) / meta.piece_length as u64
                    - file.offset / meta.piece_length as u64
                    + 1) as usize
            },
            verified_pieces: 0,
            down_rate: 0,
        })
        .collect();
    for (index, &have) in verified.iter().enumerate() {
        if have {
            credit_piece(meta, &mut files, index, meta.piece_size(index));
        }
    }
    files
}

fn credit_piece(meta: &Metainfo, files: &mut [FileProgress], index: usize, len: usize) {
    let offset = index as u64 * meta.piece_length as u64;
    for (file, _, _, count) in ranges(meta, offset, len) {
        files[file].verified += count as u64;
        files[file].verified_pieces += 1;
    }
}

fn change_file_activity(meta: &Metainfo, files: &mut [FileProgress], index: usize, active: bool) {
    let offset = index as u64 * meta.piece_length as u64;
    for (file, _, _, _) in ranges(meta, offset, meta.piece_size(index)) {
        if active {
            files[file].active_pieces += 1;
        } else {
            files[file].active_pieces -= 1;
        }
    }
}

pub async fn inspect_files(
    input: Input,
    folder: PathBuf,
    cache: PathBuf,
    cancel: CancellationToken,
) -> Result<Option<Progress>> {
    let _session = tokio::select! {
        _ = cancel.cancelled() => return Ok(None),
        permit = limits::SESSIONS.acquire() => permit?,
    };
    // Blocking inspection keeps its permits until the actual disk work finishes.
    spawn_blocking(move || {
        let _session = _session;
        let Some(meta) = input.local_metadata(&cache)? else {
            return Ok(None);
        };
        let files = limits::FILES
            .try_acquire_many(limits::file_cache_size(meta.files.len()))
            .context("слишком много открытых файлов; повторите проверку позже")?;
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let mut disk = Storage::open_existing(&folder, &meta, files)?;
        let pieces = disk.verify(&meta, &cancel)?;
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let files = file_progress(&meta, &pieces);
        let mut progress = Progress::new(&meta.name);
        progress.set_metadata(&meta);
        progress.trackers = std::iter::once(dht_status(true, meta.private))
            .chain(progress.trackers.iter().cloned())
            .collect();
        progress.verified = files.iter().map(|file| file.verified).sum();
        progress.verified_pieces = pieces.iter().filter(|&&have| have).count();
        progress.files = Arc::from(files);
        Ok(Some(progress))
    })
    .await?
}

pub async fn run(
    input: Input,
    config: Config,
    progress: watch::Sender<Progress>,
    cancel: CancellationToken,
) -> Result<()> {
    progress.send_modify(|state| {
        state.phase = Phase::Queued;
    });
    let _session = tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        permit = limits::SESSIONS.acquire() => permit?,
    };
    let mut id = rand::random::<Hash>();
    id[..8].copy_from_slice(b"-TT0001-");
    let node_id = rand::random::<Hash>();
    let network = NetworkPolicy {
        allow_local: config.allow_local_network,
    };
    let client = network.client()?;
    let mut state = Progress::new(input.name());
    state.info_hash = Some(input.hash());
    let listener = TcpListener::bind(("0.0.0.0", config.listen_port))
        .await
        .context("Не удалось открыть TCP-порт")?;
    state.port = listener.local_addr()?.port();
    config.journal.record(
        LogLevel::Info,
        format!("Сеанс запущен. TCP-порт {}", state.port),
    );
    let (meta, seed_peers) = match input {
        Input::Torrent(meta) => (meta, Vec::new()),
        Input::Magnet(magnet) => {
            config
                .journal
                .record(LogLevel::Info, "Ищем метаданные magnet-ссылки");
            state.phase = Phase::Metadata;
            state.trackers = magnet
                .trackers
                .iter()
                .map(TrackerProgress::new)
                .chain(std::iter::once(dht_status(
                    config.dht && config.public_magnet,
                    false,
                )))
                .collect();
            progress.send_replace(state.clone());
            let result = tokio::select! {
                _ = cancel.cancelled() => return Ok(()),
                result = metadata(magnet, &client, id, node_id, state.port, &config, &progress) => result?,
            };
            result
        }
    };
    if cancel.is_cancelled() {
        return Ok(());
    }
    let meta = Arc::new(meta);
    state.set_metadata(&meta);
    state.phase = Phase::Checking;
    state.files = Arc::from(file_progress(&meta, &[]));
    progress.send_replace(state.clone());
    config.journal.record(
        LogLevel::Info,
        format!("Проверка файлов на диске. Частей: {}", meta.pieces.len()),
    );
    let copy = meta.clone();
    let token = cancel.clone();
    let folder = config.folder;
    let file_state = config.file_state;
    let allow_existing = config.allow_existing_files;
    let file_permits = tokio::select! {
        _ = cancel.cancelled() => return Ok(()),
        permit = limits::FILES.acquire_many(limits::file_cache_size(copy.files.len())) => permit?,
    };
    let (disk, pieces) = spawn_blocking(move || {
        let mut disk = Storage::open(
            &folder,
            &copy,
            file_state.as_deref(),
            allow_existing,
            file_permits,
        )?;
        let pieces = disk.verify(&copy, &token)?;
        Ok::<_, anyhow::Error>((disk, pieces))
    })
    .await??;
    if cancel.is_cancelled() {
        return Ok(());
    }
    let files = file_progress(&meta, &pieces);
    let verified = files.iter().map(|file| file.verified).sum();
    state.verified = verified;
    state.files = Arc::from(files.clone());
    let verified_count = pieces.iter().filter(|&&have| have).count();
    state.verified_pieces = verified_count;
    config.journal.record(
        LogLevel::Info,
        format!("Проверено частей: {verified_count} из {}", pieces.len()),
    );
    let pieces = Pieces {
        missing: pieces.len() - verified_count,
        reserved_bytes: 0,
        files,
        file_revision: 0,
        items: pieces
            .into_iter()
            .map(|have| {
                if have {
                    Piece::Verified
                } else {
                    Piece::Missing
                }
            })
            .collect(),
        verified,
        verified_pieces: verified_count,
        cursor: 0,
    };
    let swarm = Arc::new(Swarm {
        network,
        meta,
        id,
        cancel,
        changes: broadcast::channel(1024).0,
        downloaded: AtomicU64::new(0),
        uploaded: AtomicU64::new(0),
        live_peers: Mutex::new(HashMap::new()),
        alternatives: AtomicBool::new(false),
        journal: config.journal,
        pieces: Mutex::new(pieces),
        disk: Arc::new(AsyncMutex::new(disk)),
    });
    supervise(
        swarm, listener, state, progress, client, seed_peers, config.dht, node_id,
    )
    .await
}

struct TrackerState {
    url: Url,
    next: Instant,
    started: bool,
    busy: bool,
    view: TrackerProgress,
}

struct Sample {
    at: Instant,
    downloaded: u64,
    uploaded: u64,
    files: Arc<[FileProgress]>,
    peers: Arc<[PeerProgress]>,
}

impl Sample {
    fn new(at: Instant, state: &Progress) -> Self {
        Self {
            at,
            downloaded: state.downloaded,
            uploaded: state.uploaded,
            files: state.files.clone(),
            peers: state.peer_details.clone(),
        }
    }
}

fn rate_since(current: u64, previous: u64, seconds: f64) -> u64 {
    (current.saturating_sub(previous) as f64 / seconds) as u64
}

fn dht_status(enabled: bool, private: bool) -> TrackerProgress {
    let mut view = TrackerProgress::source("DHT".into());
    if !enabled || private {
        view.status = TrackerStatus::Disabled;
        view.detail = if private {
            "Приватная раздача"
        } else {
            "Отключён в настройках движка"
        }
        .into();
    }
    view
}

struct Candidate {
    retry_at: Instant,
    failures: u32,
}

impl Candidate {
    fn disconnected(&mut self, productive: bool) -> u64 {
        self.failures = if productive {
            0
        } else {
            (self.failures + 1).min(4)
        };
        let seconds = 15 << self.failures.saturating_sub(1);
        self.retry_at = Instant::now() + Duration::from_secs(seconds);
        seconds
    }
}

async fn supervise(
    swarm: Arc<Swarm>,
    listener: TcpListener,
    mut state: Progress,
    progress: watch::Sender<Progress>,
    client: reqwest::Client,
    seed_peers: Vec<SocketAddr>,
    enable_dht: bool,
    node_id: Hash,
) -> Result<()> {
    let mut known = HashMap::new();
    let network = swarm.network;
    let mut active = HashSet::new();
    let mut peers = JoinSet::new();
    let mut announces = JoinSet::new();
    let mut dht = JoinSet::new();
    let mut last_dht = None;
    let mut trackers: Vec<_> = swarm
        .meta
        .trackers
        .iter()
        .map(|url| TrackerState {
            url: url.clone(),
            next: Instant::now(),
            started: false,
            busy: false,
            view: TrackerProgress::new(url),
        })
        .collect();
    add_peers(&mut known, &active, seed_peers);
    let mut tick = tokio::time::interval(Duration::from_millis(400));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let session_start = Instant::now();
    let mut samples = VecDeque::from([Sample::new(session_start, &state)]);
    let mut dht_view = dht_status(enable_dht, swarm.meta.private);
    let mut flushed = swarm.verified();
    let mut next_flush = Instant::now() + FLUSH_INTERVAL;
    let mut complete = swarm.complete();
    let mut completed = vec![false; trackers.len()];
    let mut failure = None;
    let mut file_revision = 0;

    loop {
        tokio::select! {
            biased;
            _ = swarm.cancel.cancelled() => break,
            _ = tick.tick() => {
                let now = Instant::now();
                let verified = swarm.verified();
                let just_completed = !complete && verified == swarm.meta.length;
                if verified != flushed && (just_completed || now >= next_flush) {
                    if let Err(error) = swarm.flush().await { failure = Some(error); break; }
                    flushed = verified;
                    next_flush = Instant::now() + FLUSH_INTERVAL;
                }
                if just_completed {
                    complete = true;
                    state.completed_download = true;
                    swarm.journal.record(LogLevel::Info, "Загрузка завершена. Все части проверены и записаны.");
                    completed.fill(true);
                    for tracker in &mut trackers {
                        if tracker.started { tracker.next = now; }
                    }
                }
                for (index, tracker) in trackers.iter_mut().enumerate() {
                    let event = if !tracker.started { Event::Started } else if completed[index] { Event::Completed } else { Event::None };
                    if !tracker.busy && tracker.next <= now {
                        tracker.busy = true;
                        tracker.view.status = TrackerStatus::Updating;
                        if event == Event::Completed { completed[index] = false; }
                        let url = tracker.url.clone();
                        let client = client.clone();
                        let params = announce_params(&swarm, state.port, event);
                        announces.spawn(async move { (index, event, tracker::announce(&client, &url, params, network).await) });
                    }
                }
                let dht_interval = Duration::from_secs(if !complete && state.down_rate == 0 { 60 } else { 180 });
                if enable_dht && !swarm.meta.private && dht.is_empty()
                    && last_dht.is_none_or(|last| now - last >= dht_interval)
                {
                    let hash = swarm.meta.hash;
                    let port = state.port;
                    dht.spawn(async move { dht::discover(hash, node_id, Some(port), network).await });
                    last_dht = Some(now);
                    dht_view.status = TrackerStatus::Updating;
                }
                let mut candidates: Vec<_> = known.iter().filter(|(address, candidate)| candidate.retry_at <= now && !active.contains(*address))
                    .map(|(&address, candidate)| (candidate.failures, candidate.retry_at, address)).collect();
                let slots = OUTBOUND_LIMIT.saturating_sub(active.len());
                swarm.alternatives.store(candidates.len() > slots, Ordering::Relaxed);
                if slots != 0 {
                    candidates.sort_unstable();
                    for (_, _, address) in candidates.into_iter().take(slots) {
                        active.insert(address);
                        spawn_peer(&mut peers, address, None, &swarm);
                    }
                }
                let downloaded = swarm.downloaded.load(Ordering::Relaxed);
                let uploaded = swarm.uploaded.load(Ordering::Relaxed);
                let now = Instant::now();
                while samples.get(1).is_some_and(|sample| now - sample.at >= Duration::from_secs(3)) {
                    samples.pop_front();
                }
                let previous = &samples[0];
                let dt = (now - previous.at).as_secs_f64().max(0.2);
                state.down_rate = if complete { 0 } else { rate_since(downloaded, previous.downloaded, dt) };
                state.up_rate = rate_since(uploaded, previous.uploaded, dt);
                let mut peer_views: Vec<_> = swarm.live_peers.lock().unwrap().values().map(|peer| peer.snapshot()).collect();
                peer_views.sort_unstable_by_key(|peer| peer.address);
                for peer in &mut peer_views {
                    let older = previous.peers.binary_search_by_key(&peer.address, |view| view.address)
                        .ok().map(|index| &previous.peers[index]);
                    peer.down_rate = rate_since(peer.downloaded, older.map_or(0, |view| view.downloaded), dt);
                    peer.up_rate = rate_since(peer.uploaded, older.map_or(0, |view| view.uploaded), dt);
                }
                let connected = peer_views.len();
                state.peer_details = peer_views.into();
                state.phase = if complete { Phase::Seeding } else if connected == 0 { Phase::Waiting }
                    else if state.down_rate > 0 { Phase::Downloading } else { Phase::WaitingData };
                swarm.update_file_progress(&mut state, &mut file_revision);
                let file_rate = |file: &FileProgress, previous: &FileProgress| if complete { 0 }
                    else { rate_since(file.verified, previous.verified, dt) };
                if state.files.iter().zip(previous.files.iter()).any(|(file, previous)| file.down_rate != file_rate(file, previous)) {
                    for (file, previous) in Arc::make_mut(&mut state.files).iter_mut().zip(previous.files.iter()) {
                        file.down_rate = file_rate(file, previous);
                    }
                }
                state.downloaded = downloaded;
                state.uploaded = uploaded;
                state.elapsed = now - session_start;
                state.peers = connected;
                state.known_peers = known.len();
                dht_view.next_update = last_dht.filter(|_| dht.is_empty())
                    .map(|last| (last + dht_interval).saturating_duration_since(now));
                state.trackers = std::iter::once(dht_view.clone()).chain(trackers.iter().map(|tracker| {
                    let mut view = tracker.view.clone();
                    view.next_update = (!tracker.busy).then(|| tracker.next.saturating_duration_since(now));
                    view
                })).collect();
                samples.push_back(Sample::new(now, &state));
                state.detail = match state.phase {
                    Phase::Waiting if !active.is_empty() => "Подключаемся к найденным пирам".into(),
                    Phase::WaitingData => "Соединения открыты, ждём нужные блоки".into(),
                    _ => String::new(),
                };
                progress.send_replace(state.clone());
            }
            accept = listener.accept() => {
                match accept {
                    Ok((stream, address)) if active.len() < CONNECTION_LIMIT && active.insert(address) => spawn_peer(&mut peers, address, Some(stream), &swarm),
                    Ok(_) => {},
                    Err(error) => {
                        swarm.journal.record(LogLevel::Warning, format!("Входящие подключения: {error}"));
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
            }
            Some(Ok((address, productive, result))) = peers.join_next(), if !peers.is_empty() => {
                active.remove(&address);
                let retry = known.get_mut(&address).map(|candidate| candidate.disconnected(productive));
                if let Err(error) = result {
                    if error.is::<DiskError>() { failure = Some(error); break; }
                    let message = peer::describe_error(&error);
                    let retry = retry.map(|seconds| format!(" Повтор возможен через {seconds} с.")).unwrap_or_default();
                    swarm.journal.record(LogLevel::Warning, format!("Пир {address} · {message}.{retry}"));
                }
            }
            Some(Ok((index, event, result))) = announces.join_next(), if !announces.is_empty() => {
                let tracker = &mut trackers[index];
                tracker.busy = false;
                match result {
                    Ok(reply) => {
                        tracker.view.reply(&reply);
                        tracker.started = true;
                        tracker.next = Instant::now() + if completed[index] { Duration::ZERO } else { reply.interval };
                        swarm.journal.record(LogLevel::Info, format!("Трекер {} вернул адресов: {}",
                            tracker.url.host_str().unwrap_or_default(), reply.peers.len()));
                        add_peers(&mut known, &active, reply.peers);
                    }
                    Err(error) => {
                        tracker.view.fail(&error);
                        tracker.next = Instant::now() + Duration::from_secs(45);
                        swarm.journal.record(LogLevel::Warning, format!("Трекер {}: {error:#}", tracker.url.host_str().unwrap_or_default()));
                        if event == Event::Completed { completed[index] = true; }
                    }
                }
            }
            Some(Ok(addresses)) = dht.join_next(), if !dht.is_empty() => {
                dht_view.status = TrackerStatus::Working;
                dht_view.last_update = Some(std::time::Instant::now());
                dht_view.addresses = Some(addresses.len());
                swarm.journal.record(LogLevel::Info, format!("DHT нашёл адресов: {}", addresses.len()));
                add_peers(&mut known, &active, addresses);
            }
        }
    }
    swarm.cancel.cancel();
    peers.shutdown().await;
    let flush = swarm.flush().await;
    let completed_on_stop = !complete && failure.is_none() && flush.is_ok() && swarm.complete();
    if completed_on_stop {
        swarm.journal.record(
            LogLevel::Info,
            "Загрузка завершена. Все части проверены и записаны.",
        );
    }
    progress.send_modify(|state| {
        swarm.update_file_progress(state, &mut file_revision);
        state.completed_download |= completed_on_stop;
        state.downloaded = swarm.downloaded.load(Ordering::Relaxed);
        state.uploaded = swarm.uploaded.load(Ordering::Relaxed);
        state.elapsed = session_start.elapsed();
        state.peer_details = Arc::from([]);
        state.peers = 0;
        for tracker in Arc::make_mut(&mut state.trackers) {
            tracker.next_update = None;
        }
    });
    announces.shutdown().await;
    dht.shutdown().await;
    let params = announce_params(&swarm, state.port, Event::Stopped);
    let mut stopped = JoinSet::new();
    for tracker in trackers.into_iter().filter(|tracker| tracker.started) {
        let client = client.clone();
        stopped.spawn(async move {
            let _ = tracker::announce(&client, &tracker.url, params, network).await;
        });
    }
    let _ = timeout(Duration::from_secs(1), async {
        while stopped.join_next().await.is_some() {}
    })
    .await;
    failure.map_or(flush, Err)
}

fn add_peers(
    known: &mut HashMap<SocketAddr, Candidate>,
    active: &HashSet<SocketAddr>,
    peers: Vec<SocketAddr>,
) {
    for address in peers {
        if address.port() == 0
            || address.ip().is_unspecified()
            || address.ip().is_multicast()
            || known.contains_key(&address)
        {
            continue;
        }
        if known.len() >= 512 {
            let stale = known
                .iter()
                .filter(|(address, entry)| entry.failures > 0 && !active.contains(*address))
                .max_by_key(|(_, entry)| (entry.failures, entry.retry_at))
                .map(|(&address, _)| address);
            let Some(stale) = stale else {
                break;
            };
            known.remove(&stale);
        }
        known.insert(
            address,
            Candidate {
                retry_at: Instant::now(),
                failures: 0,
            },
        );
    }
}

fn spawn_peer(
    tasks: &mut JoinSet<(SocketAddr, bool, Result<()>)>,
    address: SocketAddr,
    stream: Option<tokio::net::TcpStream>,
    swarm: &Arc<Swarm>,
) {
    let swarm = swarm.clone();
    tasks.spawn(async move {
        let (productive, result) = peer::transfer(address, stream, swarm).await;
        (address, productive, result)
    });
}

fn announce_params(swarm: &Swarm, port: u16, event: Event) -> Announce {
    Announce {
        hash: swarm.meta.hash,
        peer_id: swarm.id,
        port,
        downloaded: swarm.downloaded.load(Ordering::Relaxed),
        uploaded: swarm.uploaded.load(Ordering::Relaxed),
        left: swarm.meta.length - swarm.verified(),
        event,
    }
}

async fn metadata(
    magnet: Magnet,
    client: &reqwest::Client,
    id: Hash,
    node_id: Hash,
    port: u16,
    config: &Config,
    progress: &watch::Sender<Progress>,
) -> Result<(Metainfo, Vec<SocketAddr>)> {
    use futures_util::{StreamExt, stream};
    let hash = magnet.hash;
    let network = NetworkPolicy {
        allow_local: config.allow_local_network,
    };
    if let Some(path) = config.metadata_cache.clone()
        && let Ok(Ok(data)) = spawn_blocking(move || read_cache(path, hash)).await
    {
        let meta = Metainfo::from_info(&data, magnet.trackers)?;
        config
            .journal
            .record(LogLevel::Info, "Метаданные загружены из локального кеша");
        let peers = if meta.private {
            Vec::new()
        } else {
            magnet.peers
        };
        return Ok((meta, peers));
    }
    ensure!(
        config.public_magnet || !magnet.trackers.is_empty(),
        "Для безопасного поиска magnet нужен трекер. Для публичной раздачи разрешите DHT при добавлении или откройте .torrent."
    );
    let direct_peers = if config.public_magnet {
        magnet.peers.clone()
    } else {
        Vec::new()
    };
    let mut known = direct_peers.clone();
    let params = Announce {
        hash,
        peer_id: id,
        port,
        downloaded: 0,
        uploaded: 0,
        left: 1,
        event: Event::None,
    };
    let mut first = true;
    loop {
        if !known.is_empty() {
            let mut peers = stream::iter(known.iter().copied().take(64))
                .map(|address| async move {
                    (
                        address,
                        peer::fetch_metadata(address, hash, id, network).await,
                    )
                })
                .buffer_unordered(8);
            while let Some((address, result)) = peers.next().await {
                match result {
                    Ok(data) => {
                        let meta = Metainfo::from_info(&data, magnet.trackers)?;
                        config.journal.record(
                            LogLevel::Info,
                            format!("Метаданные получены от пира {address}"),
                        );
                        if let Some(path) = config.metadata_cache.clone() {
                            if let Err(error) = spawn_blocking(move || write_cache(path, &data))
                                .await
                                .context("запись кеша метаданных")
                                .and_then(|result| result)
                            {
                                config.journal.record(
                                    LogLevel::Warning,
                                    format!("Не удалось сохранить кеш метаданных: {error:#}"),
                                );
                            }
                        }
                        drop(peers);
                        let peers = if meta.private { Vec::new() } else { known };
                        return Ok((meta, peers));
                    }
                    Err(error) => config.journal.record(
                        LogLevel::Warning,
                        format!(
                            "Пир {address} · метаданные: {}",
                            peer::describe_error(&error)
                        ),
                    ),
                }
            }
        }
        known.clone_from(&direct_peers);
        let tracker_count = magnet.trackers.len();
        progress.send_modify(|state| {
            for tracker in &mut Arc::make_mut(&mut state.trackers)[..tracker_count] {
                tracker.status = TrackerStatus::Updating;
            }
        });
        let mut queries = stream::iter(magnet.trackers.clone().into_iter().enumerate())
            .map(|(index, url)| {
                let client = client.clone();
                async move {
                    let result = tracker::announce(&client, &url, params, network).await;
                    (index, url, result)
                }
            })
            .buffer_unordered(8);
        while let Some((index, url, result)) = queries.next().await {
            progress.send_modify(|state| {
                let view = &mut Arc::make_mut(&mut state.trackers)[index];
                match &result {
                    Ok(reply) => view.reply(reply),
                    Err(error) => view.fail(error),
                }
            });
            let host = url.host_str().unwrap_or_default();
            match result {
                Ok(reply) => {
                    config.journal.record(
                        LogLevel::Info,
                        format!(
                            "Трекер {host} · адресов для поиска метаданных: {}",
                            reply.peers.len()
                        ),
                    );
                    known.extend(reply.peers);
                }
                Err(error) => config.journal.record(
                    LogLevel::Warning,
                    format!("Трекер {host} · поиск метаданных: {error:#}"),
                ),
            }
        }
        if config.dht && config.public_magnet && (magnet.trackers.is_empty() || !first) {
            progress.send_modify(|state| {
                Arc::make_mut(&mut state.trackers)[tracker_count].status = TrackerStatus::Updating;
            });
            let addresses = dht::discover(hash, node_id, None, network).await;
            progress.send_modify(|state| {
                let view = &mut Arc::make_mut(&mut state.trackers)[tracker_count];
                view.status = TrackerStatus::Working;
                view.last_update = Some(std::time::Instant::now());
                view.addresses = Some(addresses.len());
            });
            config.journal.record(
                LogLevel::Info,
                format!("DHT · адресов для поиска метаданных: {}", addresses.len()),
            );
            known.extend(addresses);
        }
        known.sort_unstable();
        known.dedup();
        if !first {
            progress.send_modify(|state| {
                state.detail = "Жду пиры, которые могут передать метаданные".into()
            });
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
        first = false;
    }
}

fn read_cache(path: PathBuf, hash: Hash) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take((MAX_META + 1) as u64)
        .read_to_end(&mut data)?;
    ensure!(
        data.len() <= MAX_META && sha1(&data) == hash,
        "неверные метаданные в кеше"
    );
    Ok(data)
}

fn write_cache(path: PathBuf, data: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().context("путь кеша без папки")?)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}
