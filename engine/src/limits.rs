use tokio::sync::Semaphore;

// Shared across all runs in this process, including metadata discovery.
pub(crate) static SESSIONS: Semaphore = Semaphore::const_new(4);
pub(crate) static CONNECTIONS: Semaphore = Semaphore::const_new(96);
pub(crate) static DOWNLOAD_BYTES: Semaphore = Semaphore::const_new(128 * 1024 * 1024);
pub(crate) static FILES: Semaphore = Semaphore::const_new(4096);

pub(crate) const FILE_CACHE_SIZE: usize = 128;

pub(crate) fn file_cache_size(files: usize) -> u32 {
    files.clamp(1, FILE_CACHE_SIZE) as u32
}
