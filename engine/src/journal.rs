use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

pub const JOURNAL_LIMIT: usize = 1000;

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum LogLevel {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: LogLevel,
    pub message: String,
}

#[derive(Clone, Default)]
pub struct Journal(Arc<Mutex<History>>);

#[derive(Default)]
struct History {
    revision: u64,
    entries: VecDeque<LogEntry>,
}

impl Journal {
    pub fn restore(mut entries: Vec<LogEntry>) -> Self {
        entries.drain(..entries.len().saturating_sub(JOURNAL_LIMIT));
        Self(Arc::new(Mutex::new(History {
            revision: 0,
            entries: entries.into(),
        })))
    }

    pub fn record(&self, level: LogLevel, message: impl AsRef<str>) {
        let entry = LogEntry {
            timestamp: local_timestamp(),
            level,
            message: message
                .as_ref()
                .chars()
                .take(600)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect(),
        };
        let mut history = self.0.lock().unwrap();
        if history.entries.len() == JOURNAL_LIMIT {
            history.entries.pop_front();
        }
        history.entries.push_back(entry);
        history.revision += 1;
    }

    pub fn snapshot(&self) -> Vec<LogEntry> {
        self.0.lock().unwrap().entries.iter().cloned().collect()
    }

    pub fn entry_count(&self) -> usize {
        self.0.lock().unwrap().entries.len()
    }

    pub fn entries_in(&self, range: std::ops::Range<usize>) -> Vec<(u64, LogEntry)> {
        let history = self.0.lock().unwrap();
        let first = history.revision + (JOURNAL_LIMIT - history.entries.len()) as u64;
        history
            .entries
            .iter()
            .skip(range.start)
            .take(range.len())
            .cloned()
            .zip(first + range.start as u64..)
            .map(|(entry, id)| (id, entry))
            .collect()
    }

    pub fn changed_since(&self, revision: u64) -> Option<(u64, Vec<LogEntry>)> {
        let history = self.0.lock().unwrap();
        (history.revision != revision)
            .then(|| (history.revision, history.entries.iter().cloned().collect()))
    }
}

#[cfg(windows)]
pub fn local_timestamp() -> String {
    use std::mem::MaybeUninit;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut output = MaybeUninit::uninit();
    // GetLocalTime fills the supplied SYSTEMTIME on return.
    let time = unsafe {
        GetLocalTime(output.as_mut_ptr());
        output.assume_init()
    };
    format!(
        "{:02}.{:02}.{:04} {:02}:{:02}:{:02}",
        time.wDay, time.wMonth, time.wYear, time.wHour, time.wMinute, time.wSecond
    )
}

#[cfg(unix)]
pub fn local_timestamp() -> String {
    let mut output = std::mem::MaybeUninit::<libc::tm>::uninit();
    // localtime_r writes caller-owned storage and is safe across worker threads.
    let time = unsafe {
        let now = libc::time(std::ptr::null_mut());
        if libc::localtime_r(&now, output.as_mut_ptr()).is_null() {
            return "Время недоступно".into();
        }
        output.assume_init()
    };
    format!(
        "{:02}.{:02}.{:04} {:02}:{:02}:{:02}",
        time.tm_mday,
        time.tm_mon + 1,
        time.tm_year + 1900,
        time.tm_hour,
        time.tm_min,
        time.tm_sec
    )
}

#[cfg(not(any(windows, unix)))]
pub fn local_timestamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!(
        "{:02}:{:02}:{:02} UTC",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}
