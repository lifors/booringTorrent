use std::{
    net::SocketAddr,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use url::{Position, Url};

#[derive(Clone, Debug)]
pub struct PeerProgress {
    pub address: SocketAddr,
    pub client: Option<String>,
    pub pieces: Option<usize>,
    pub incoming: bool,
    pub choked: bool,
    pub downloaded: u64,
    pub uploaded: u64,
    pub down_rate: u64,
    pub up_rate: u64,
}

pub(crate) struct PeerMetrics {
    view: Mutex<PeerProgress>,
    pub downloaded: AtomicU64,
    pub uploaded: AtomicU64,
}

impl PeerMetrics {
    pub fn new(address: SocketAddr, incoming: bool) -> Self {
        Self {
            view: Mutex::new(PeerProgress {
                address,
                client: None,
                pieces: None,
                incoming,
                choked: true,
                downloaded: 0,
                uploaded: 0,
                down_rate: 0,
                up_rate: 0,
            }),
            downloaded: AtomicU64::new(0),
            uploaded: AtomicU64::new(0),
        }
    }

    pub fn update(&self, update: impl FnOnce(&mut PeerProgress)) {
        update(&mut self.view.lock().unwrap());
    }

    pub fn snapshot(&self) -> PeerProgress {
        let mut view = self.view.lock().unwrap().clone();
        view.downloaded = self.downloaded.load(Ordering::Relaxed);
        view.uploaded = self.uploaded.load(Ordering::Relaxed);
        view
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackerStatus {
    Pending,
    Updating,
    Working,
    Failed,
    Disabled,
}

#[derive(Clone, Debug)]
pub struct TrackerProgress {
    pub endpoint: String,
    pub status: TrackerStatus,
    pub next_update: Option<Duration>,
    pub last_update: Option<Instant>,
    pub seeders: Option<u64>,
    pub leechers: Option<u64>,
    pub completed: Option<u64>,
    pub addresses: Option<usize>,
    pub detail: String,
}

impl TrackerProgress {
    pub(crate) fn new(url: &Url) -> Self {
        // Query strings, credentials and path components can contain tracker passkeys.
        Self::source(format!(
            "{}://{}",
            url.scheme(),
            &url[Position::BeforeHost..Position::AfterPort]
        ))
    }

    pub(crate) fn source(endpoint: String) -> Self {
        Self {
            endpoint,
            status: TrackerStatus::Pending,
            next_update: None,
            last_update: None,
            seeders: None,
            leechers: None,
            completed: None,
            addresses: None,
            detail: String::new(),
        }
    }

    pub(crate) fn reply(&mut self, reply: &crate::tracker::Reply) {
        self.last_update = Some(Instant::now());
        self.status = TrackerStatus::Working;
        self.seeders = reply.seeders;
        self.leechers = reply.leechers;
        self.completed = reply.completed;
        self.addresses = Some(reply.peers.len());
        self.detail.clear();
    }

    pub(crate) fn fail(&mut self, error: &anyhow::Error) {
        self.last_update = Some(Instant::now());
        self.status = TrackerStatus::Failed;
        self.detail = format!("{error:#}")
            .chars()
            .take(300)
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
    }
}
