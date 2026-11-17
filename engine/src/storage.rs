use crate::metainfo::{Hash, Metainfo, sha1};
use anyhow::{Context, Result, ensure};
use cap_std::{
    ambient_authority,
    fs::{Dir, OpenOptions},
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use tokio_util::sync::CancellationToken;

pub(crate) struct Storage {
    root: Dir,
    files: Vec<StoredFile>,
    cache: BTreeMap<usize, CachedFile>,
    recent: VecDeque<usize>,
    writable: bool,
    _permits: tokio::sync::SemaphorePermit<'static>,
}

struct StoredFile {
    identity: Option<FileIdentity>,
    length: Option<u64>,
}

struct CachedFile {
    file: File,
    dirty: bool,
}

impl CachedFile {
    fn flush(&mut self) -> Result<()> {
        if self.dirty {
            self.file.sync_data()?;
            self.dirty = false;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct FileIdentity {
    volume: u64,
    index: u64,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct FileState {
    hash: Hash,
    root: PathBuf,
    files: BTreeMap<PathBuf, FileIdentity>,
}

impl FileState {
    fn load(path: Option<&Path>, root: &Path, meta: &Metainfo) -> Result<(Self, bool)> {
        let root = root.canonicalize()?;
        if let Some(path) = path {
            match File::open(path) {
                Ok(file) => {
                    let mut bytes = Vec::new();
                    file.take(16 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
                    ensure!(
                        bytes.len() <= 16 * 1024 * 1024,
                        "слишком большой список файлов загрузки"
                    );
                    let state: Self = serde_json::from_slice(&bytes)?;
                    ensure!(
                        state.hash == meta.hash
                            && state.root == root
                            && state.files.len() <= meta.files.len(),
                        "список файлов относится к другой загрузке или папке"
                    );
                    return Ok((state, true));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok((
            Self {
                hash: meta.hash,
                root,
                files: BTreeMap::new(),
            },
            false,
        ))
    }

    fn save(&self, path: &Path) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(
            path.parent().context("путь списка файлов без папки")?,
        )?;
        serde_json::to_writer(&mut file, self)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Access {
    Inspect,
    Write {
        expected: Option<FileIdentity>,
        adopt: bool,
    },
    Reopen {
        expected: FileIdentity,
        writable: bool,
    },
    Delete,
}

pub fn remove_download_files(root: &Path, meta: &Metainfo) -> Result<()> {
    let _permit = crate::limits::FILES
        .try_acquire()
        .context("слишком много открытых файлов; повторите удаление позже")?;
    let root = Dir::open_ambient_dir(root, ambient_authority())
        .context("не удалось открыть папку загрузки")?;
    // Preflight the entire list before deleting anything, without keeping every
    // handle open. Recheck identity and locking on the second pass.
    let mut files = Vec::new();
    for spec in &meta.files {
        let path = &spec.path;
        let Some(file) = open_file(&root, path, spec.len, Access::Delete)
            .with_context(|| format!("не удалось проверить {}", path.display()))?
        else {
            continue;
        };
        file.try_lock()
            .with_context(|| format!("файл занят: {}", path.display()))?;
        files.push((spec, identity(&file)?));
    }
    for (spec, expected) in files {
        let path = &spec.path;
        let Some(file) = open_file(&root, path, spec.len, Access::Delete)
            .with_context(|| format!("не удалось проверить {}", path.display()))?
        else {
            continue;
        };
        ensure!(
            identity(&file)? == expected,
            "Файл загрузки был заменён другим файлом; удаление запрещено."
        );
        file.try_lock()
            .with_context(|| format!("файл занят: {}", path.display()))?;
        #[cfg(windows)]
        unlink_handle(&file).with_context(|| format!("не удалось удалить {}", path.display()))?;
        #[cfg(not(windows))]
        {
            let mut parent = root.try_clone()?;
            for part in path.parent().context("нет папки файла")?.iter() {
                ensure!(
                    !parent.symlink_metadata(part)?.is_symlink(),
                    "обнаружена ссылка в папке загрузки"
                );
                parent = parent.open_dir(part)?;
            }
            let name = path.file_name().context("нет имени файла")?.to_owned();
            parent
                .remove_file(&name)
                .with_context(|| format!("не удалось удалить {}", path.display()))?;
        }
    }
    remove_empty_download_directories(&root, meta)?;
    Ok(())
}

fn remove_empty_download_directories(root: &Dir, meta: &Metainfo) -> Result<()> {
    // Only directories named by the manifest are candidates. Never recurse
    // through their contents or remove the user's download root.
    let mut directories = BTreeSet::new();
    for spec in &meta.files {
        if let Some(parent) = spec.path.parent() {
            directories.extend(
                parent.ancestors()
                    .filter(|path| !path.as_os_str().is_empty())
                    .map(Path::to_owned),
            );
        }
    }
    let mut directories: Vec<_> = directories.into_iter().collect();
    directories.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for path in directories {
        remove_empty_directory(root, &path)
            .with_context(|| format!("не удалось удалить пустую папку {}", path.display()))?;
    }
    Ok(())
}

fn remove_empty_directory(root: &Dir, path: &Path) -> Result<()> {
    let mut parent = root.try_clone()?;
    let mut parts = path.iter().peekable();
    while let Some(part) = parts.next() {
        let metadata = match parent.symlink_metadata(part) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        ensure!(
            metadata.is_dir() && !is_redirected(&metadata, Access::Delete),
            "ссылка или необычная папка"
        );
        if parts.peek().is_some() {
            parent = parent.open_dir(part)?;
        } else {
            // Non-recursive rmdir preserves unrelated files and subdirectories,
            // including anything created after the manifest was checked.
            match parent.remove_dir(part) {
                Ok(()) => {}
                Err(error) if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
                ) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn unlink_handle(file: &File) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    };
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    // The opened handle identifies the file even if its name changes.
    let result = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    };
    if result == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

impl Storage {
    pub fn open(
        root: &Path,
        meta: &Metainfo,
        state_path: Option<&Path>,
        allow_existing: bool,
        permits: tokio::sync::SemaphorePermit<'static>,
    ) -> Result<Self> {
        let (mut state, saved) = FileState::load(state_path, root, meta)?;
        let root = Dir::open_ambient_dir(root, ambient_authority())?;
        let mut disk = Self::new(root, true, permits);
        for (index, spec) in meta.files.iter().enumerate() {
            let access = Access::Write {
                expected: state.files.get(&spec.path).copied(),
                adopt: allow_existing && !saved,
            };
            disk.make_room()?;
            let file = open_file(&disk.root, &spec.path, spec.len, access)
                .with_context(|| format!("не удалось открыть {}", spec.path.display()))?
                .context("не удалось создать файл")?;
            state.files.insert(spec.path.clone(), identity(&file)?);
            disk.remember(index, Some(file))?;
        }
        // Record ownership before any downloaded bytes can be written.
        if let Some(path) = state_path {
            state.save(path)?;
        }
        Ok(disk)
    }

    pub fn open_existing(
        root: &Path,
        meta: &Metainfo,
        permits: tokio::sync::SemaphorePermit<'static>,
    ) -> Result<Self> {
        let root = Dir::open_ambient_dir(root, ambient_authority())
            .context("не удалось открыть папку загрузки")?;
        let mut disk = Self::new(root, false, permits);
        for (index, spec) in meta.files.iter().enumerate() {
            disk.make_room()?;
            let file = open_file(&disk.root, &spec.path, spec.len, Access::Inspect)
                .with_context(|| format!("не удалось открыть {}", spec.path.display()))?;
            disk.remember(index, file)?;
        }
        Ok(disk)
    }

    fn new(root: Dir, writable: bool, permits: tokio::sync::SemaphorePermit<'static>) -> Self {
        Self {
            root,
            files: Vec::new(),
            cache: BTreeMap::new(),
            recent: VecDeque::new(),
            writable,
            _permits: permits,
        }
    }

    fn remember(&mut self, index: usize, file: Option<File>) -> Result<()> {
        self.files.push(StoredFile {
            identity: file.as_ref().map(identity).transpose()?,
            length: file
                .as_ref()
                .map(|f| f.metadata().map(|m| m.len()))
                .transpose()?,
        });
        if let Some(file) = file {
            self.cache.insert(index, CachedFile { file, dirty: false });
            self.recent.push_back(index);
        }
        Ok(())
    }

    fn make_room(&mut self) -> Result<()> {
        if self.cache.len() >= self._permits.num_permits() {
            let index = *self.recent.front().context("пустой кэш файлов")?;
            // Keep the handle and dirty flag if syncing fails. Never discard
            // unsynced writes when evicting a file from the cache.
            self.cache.get_mut(&index).unwrap().flush()?;
            self.cache.remove(&index);
            self.recent.pop_front();
        }
        Ok(())
    }

    fn file(&mut self, meta: &Metainfo, index: usize) -> Result<Option<&mut CachedFile>> {
        let Some(expected) = self.files[index].identity else {
            return Ok(None);
        };
        if !self.cache.contains_key(&index) {
            self.make_room()?;
            let spec = &meta.files[index];
            let file = open_file(
                &self.root,
                &spec.path,
                spec.len,
                Access::Reopen {
                    expected,
                    writable: self.writable,
                },
            )
            .with_context(|| format!("не удалось открыть {}", spec.path.display()))?
            .with_context(|| format!("файл загрузки исчез: {}", spec.path.display()))?;
            self.cache.insert(index, CachedFile { file, dirty: false });
        } else if let Some(position) = self.recent.iter().position(|&value| value == index) {
            self.recent.remove(position);
        }
        self.recent.push_back(index);
        Ok(self.cache.get_mut(&index))
    }

    pub fn verify(&mut self, meta: &Metainfo, cancel: &CancellationToken) -> Result<Vec<bool>> {
        let mut verified = vec![false; meta.pieces.len()];
        for (index, available) in verified.iter_mut().enumerate() {
            if cancel.is_cancelled() {
                break;
            }
            let offset = index as u64 * meta.piece_length as u64;
            let size = meta.piece_size(index);
            if !ranges(meta, offset, size).all(|(file, disk, _, count)| {
                self.files[file]
                    .length
                    .is_some_and(|len| len >= disk + count as u64)
            }) {
                continue;
            }
            if let Some(data) = self.read(meta, index, 0, size)? {
                *available = sha1(&data) == meta.pieces[index];
            }
        }
        Ok(verified)
    }

    pub fn read(
        &mut self,
        meta: &Metainfo,
        piece: usize,
        begin: usize,
        len: usize,
    ) -> Result<Option<Vec<u8>>> {
        let mut data = vec![0; len];
        let offset = piece as u64 * meta.piece_length as u64 + begin as u64;
        for (file, disk, buffer, count) in ranges(meta, offset, len) {
            let Some(cached) = self.file(meta, file)? else {
                return Ok(None);
            };
            let file = &mut cached.file;
            file.seek(SeekFrom::Start(disk))?;
            if let Err(error) = file.read_exact(&mut data[buffer..buffer + count]) {
                if error.kind() == std::io::ErrorKind::UnexpectedEof {
                    return Ok(None);
                }
                return Err(error.into());
            }
        }
        Ok(Some(data))
    }

    pub fn write(&mut self, meta: &Metainfo, piece: usize, data: &[u8]) -> Result<()> {
        ensure!(self.writable, "хранилище открыто только для чтения");
        let offset = piece as u64 * meta.piece_length as u64;
        for (index, disk, buffer, count) in ranges(meta, offset, data.len()) {
            let cached = self
                .file(meta, index)?
                .context("файл загрузки отсутствует")?;
            let file = &mut cached.file;
            ensure!(
                single_link(file)?,
                "обнаружена жёсткая ссылка в папке загрузки"
            );
            file.seek(SeekFrom::Start(disk))?;
            cached.dirty = true;
            file.write_all(&data[buffer..buffer + count])?;
            let length = self.files[index].length.get_or_insert(0);
            *length = (*length).max(disk + count as u64);
        }
        Ok(())
    }

    pub fn flush(&mut self) -> Result<()> {
        for cached in self.cache.values_mut() {
            cached.flush()?;
        }
        Ok(())
    }
}

fn open_file(root: &Dir, path: &Path, len: u64, access: Access) -> Result<Option<File>> {
    let creating = matches!(access, Access::Write { .. });
    let writable = creating || matches!(access, Access::Reopen { writable: true, .. });
    let mut dir = root.try_clone()?;
    let mut parts = path.iter().peekable();
    while let Some(part) = parts.next() {
        let directory = parts.peek().is_some();
        if creating && directory {
            match dir.create_dir(part) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
        }
        match dir.symlink_metadata(part) {
            Ok(metadata) => ensure!(
                !is_redirected(&metadata, access)
                    && if directory {
                        metadata.is_dir()
                    } else {
                        metadata.is_file()
                    },
                "ссылка или необычный файл"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !creating => {
                return Ok(None);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !directory => {}
            Err(error) => return Err(error.into()),
        }
        if directory {
            dir = dir.open_dir(part)?;
            continue;
        }
        let mut options = OpenOptions::new();
        options.read(true).write(writable);
        #[cfg(windows)]
        if matches!(access, Access::Delete) {
            use cap_std::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                DELETE, FILE_GENERIC_READ, FILE_SHARE_READ,
            };
            options
                .access_mode(FILE_GENERIC_READ | DELETE)
                .share_mode(FILE_SHARE_READ);
        }
        let file = if let Access::Write { expected, adopt } = access {
            let mut create = options.clone();
            create.create_new(true);
            match dir.open_with(part, &create) {
                Ok(file) => file.into_std(),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    ensure!(
                        expected.is_some() || adopt,
                        "Файл уже существует. Выберите другую папку или явно разрешите использование существующих файлов при добавлении раздачи."
                    );
                    let file = dir.open_with(part, &options)?.into_std();
                    if let Some(expected) = expected {
                        ensure!(
                            identity(&file)? == expected,
                            "Файл загрузки был заменён другим файлом; запись запрещена."
                        );
                    }
                    file
                }
                Err(error) => return Err(error.into()),
            }
        } else {
            dir.open_with(part, &options)?.into_std()
        };
        if let Access::Reopen { expected, .. } = access {
            ensure!(
                identity(&file)? == expected,
                "Файл загрузки был заменён другим файлом; доступ запрещён."
            );
        }
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file() && metadata.len() <= len && single_link(&file)?,
            "файл имеет другой размер или является ссылкой"
        );
        if writable {
            file.try_lock().context("файл занят")?;
        }
        return Ok(Some(file));
    }
    anyhow::bail!("пустой путь файла")
}

fn is_redirected(metadata: &cap_std::fs::Metadata, _access: Access) -> bool {
    #[cfg(windows)]
    {
        use cap_std::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        metadata.is_symlink() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}

pub(crate) fn ranges(
    meta: &Metainfo,
    offset: u64,
    len: usize,
) -> impl Iterator<Item = (usize, u64, usize, usize)> + '_ {
    let end = offset + len as u64;
    let first = meta
        .files
        .partition_point(|file| file.offset + file.len <= offset);
    meta.files
        .iter()
        .enumerate()
        .skip(first)
        .take_while(move |(_, file)| file.offset < end)
        .filter_map(move |(index, file)| {
            let start = file.offset.max(offset);
            let stop = (file.offset + file.len).min(end);
            (stop > start).then(|| {
                (
                    index,
                    start - file.offset,
                    (start - offset) as usize,
                    (stop - start) as usize,
                )
            })
        })
}

#[cfg(windows)]
fn identity(file: &File) -> std::io::Result<FileIdentity> {
    use std::{mem::MaybeUninit, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::GetFileInformationByHandle;
    let mut info = MaybeUninit::uninit();
    // A successful call initializes the complete structure.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let info = unsafe { info.assume_init() };
    Ok(FileIdentity {
        volume: u64::from(info.dwVolumeSerialNumber),
        index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    })
}

#[cfg(unix)]
fn identity(file: &File) -> std::io::Result<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    Ok(FileIdentity {
        volume: meta.dev(),
        index: meta.ino(),
    })
}

#[cfg(windows)]
fn single_link(file: &File) -> std::io::Result<bool> {
    use std::{mem::MaybeUninit, os::windows::io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::GetFileInformationByHandle;
    let mut info = MaybeUninit::uninit();
    // The output is initialized only when the call succeeds.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let info = unsafe { info.assume_init() };
    Ok(info.nNumberOfLinks == 1 && info.dwFileAttributes & 0x400 == 0)
}

#[cfg(unix)]
fn single_link(file: &File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    Ok(file.metadata()?.nlink() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits;

    fn meta() -> Metainfo {
        let mut data = b"d4:infod6:lengthi5e4:name8:file.bin12:piece lengthi5e6:pieces20:".to_vec();
        data.extend_from_slice(&sha1(b"hello"));
        data.extend_from_slice(b"ee");
        Metainfo::parse(&data).unwrap()
    }

    async fn open(root: &Path, state: &Path, adopt: bool) -> Result<Storage> {
        Storage::open(
            root,
            &meta(),
            Some(state),
            adopt,
            limits::FILES.acquire().await.unwrap(),
        )
    }

    #[tokio::test]
    async fn refuses_existing_files_without_modifying_them() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state.json");
        let path = root.path().join("file.bin");
        for bytes in [b"world".as_slice(), b"hi".as_slice(), b"".as_slice()] {
            std::fs::write(&path, bytes).unwrap();
            assert!(open(root.path(), &state, false).await.is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            assert!(!state.exists());
        }
    }

    #[tokio::test]
    async fn resumes_owned_files_but_rejects_replacements_even_with_adoption_enabled() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state.json");
        let path = root.path().join("file.bin");
        let mut disk = open(root.path(), &state, false).await.unwrap();
        disk.write(&meta(), 0, b"hello").unwrap();
        disk.flush().unwrap();
        drop(disk);
        let mut disk = open(root.path(), &state, false).await.unwrap();
        assert_eq!(
            disk.verify(&meta(), &CancellationToken::new()).unwrap(),
            [true]
        );
        drop(disk);
        std::fs::rename(&path, root.path().join("original.bin")).unwrap();
        std::fs::write(&path, b"world").unwrap();
        assert!(open(root.path(), &state, true).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"world");
    }

    #[tokio::test]
    async fn explicit_adoption_is_recorded_and_bound_to_the_download_folder() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let state = root.path().join("state.json");
        std::fs::write(root.path().join("file.bin"), b"world").unwrap();
        let mut disk = open(root.path(), &state, true).await.unwrap();
        disk.write(&meta(), 0, b"hello").unwrap();
        drop(disk);
        drop(open(root.path(), &state, false).await.unwrap());
        assert!(open(other.path(), &state, true).await.is_err());
        assert!(!other.path().join("file.bin").exists());
    }

    fn multi_file_meta(lengths: &[usize], piece_length: usize) -> (Metainfo, Vec<u8>) {
        let mut encoded = b"d4:infod5:filesl".to_vec();
        let mut data = Vec::new();
        for (index, &length) in lengths.iter().enumerate() {
            encoded.extend_from_slice(format!("d6:lengthi{length}e4:pathl").as_bytes());
            crate::bencode::bytes(&mut encoded, format!("file-{index}.bin").as_bytes());
            encoded.extend_from_slice(b"ee");
            data.extend(std::iter::repeat_n((index % 251) as u8, length));
        }
        encoded.extend_from_slice(
            format!("e4:name5:files12:piece lengthi{piece_length}e6:pieces").as_bytes(),
        );
        let hashes: Vec<_> = data.chunks(piece_length).flat_map(sha1).collect();
        crate::bencode::bytes(&mut encoded, &hashes);
        encoded.extend_from_slice(b"ee");
        (Metainfo::parse(&encoded).unwrap(), data)
    }

    #[tokio::test]
    async fn thousands_of_files_download_resume_inspect_and_delete_with_bounded_handles() {
        // More files than both the former metadata limit and the global handle
        // budget. A piece also spans more files than fit in one cache.
        let lengths: Vec<_> = (0..5151)
            .map(|index| usize::from(index % 19 != 0))
            .collect();
        let (meta, data) = multi_file_meta(&lengths, 257);
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state.json");
        let budget = limits::file_cache_size(meta.files.len());
        assert_eq!(budget as usize, limits::FILE_CACHE_SIZE);
        let mut disk = Storage::open(
            root.path(),
            &meta,
            Some(&state),
            false,
            limits::FILES.acquire_many(budget).await.unwrap(),
        )
        .unwrap();
        assert_eq!(disk.cache.len(), budget as usize);
        assert!(
            disk.verify(&meta, &CancellationToken::new())
                .unwrap()
                .iter()
                .all(|v| !v)
        );
        for (index, piece) in data.chunks(meta.piece_length).enumerate().rev() {
            disk.write(&meta, index, piece).unwrap();
            assert!(disk.cache.len() <= budget as usize);
        }
        disk.flush().unwrap();
        assert!(disk.cache.values().all(|file| !file.dirty));
        assert!(
            disk.verify(&meta, &CancellationToken::new())
                .unwrap()
                .iter()
                .all(|v| *v)
        );
        drop(disk);

        let mut disk = Storage::open(
            root.path(),
            &meta,
            Some(&state),
            false,
            limits::FILES.acquire_many(budget).await.unwrap(),
        )
        .unwrap();
        assert!(
            disk.verify(&meta, &CancellationToken::new())
                .unwrap()
                .iter()
                .all(|v| *v)
        );
        drop(disk);
        let mut disk = Storage::open_existing(
            root.path(),
            &meta,
            limits::FILES.acquire_many(budget).await.unwrap(),
        )
        .unwrap();
        assert!(
            disk.verify(&meta, &CancellationToken::new())
                .unwrap()
                .iter()
                .all(|v| *v)
        );
        assert!(disk.cache.len() <= budget as usize);
        drop(disk);

        remove_download_files(root.path(), &meta).unwrap();
        assert!(
            meta.files
                .iter()
                .all(|file| !root.path().join(&file.path).exists())
        );
    }

    #[tokio::test]
    async fn cache_reuses_recent_handles_and_flushes_evicted_writes() {
        let (meta, data) = multi_file_meta(&[5, 5, 5], 5);
        let root = tempfile::tempdir().unwrap();
        let mut disk = Storage::open(
            root.path(),
            &meta,
            None,
            false,
            limits::FILES.acquire_many(2).await.unwrap(),
        )
        .unwrap();
        disk.write(&meta, 1, &data[5..10]).unwrap();
        // Touch file 1, making file 2 the least recently used entry.
        assert_eq!(disk.read(&meta, 1, 0, 5).unwrap().unwrap(), data[5..10]);
        disk.write(&meta, 0, &data[..5]).unwrap();
        assert!(disk.cache.contains_key(&1));
        assert!(!disk.cache.contains_key(&2));
        disk.write(&meta, 2, &data[10..]).unwrap();
        assert!(!disk.cache.contains_key(&1));
        // Eviction releases the lock and preserves the written bytes.
        assert_eq!(
            std::fs::read(root.path().join(&meta.files[1].path)).unwrap(),
            data[5..10]
        );
        assert_eq!(disk.read(&meta, 1, 0, 5).unwrap().unwrap(), data[5..10]);
        assert_eq!(disk.cache.len(), 2);
        disk.flush().unwrap();
        assert!(disk.cache.values().all(|file| !file.dirty));
    }

    #[tokio::test]
    async fn reopening_rejects_replaced_missing_and_hard_linked_files() {
        for change in ["replace", "remove", "hard-link"] {
            let (meta, _) = multi_file_meta(&[5, 5], 5);
            let root = tempfile::tempdir().unwrap();
            let mut disk = Storage::open(
                root.path(),
                &meta,
                None,
                false,
                limits::FILES.acquire().await.unwrap(),
            )
            .unwrap();
            let path = root.path().join(&meta.files[0].path);
            let original = root.path().join("original.bin");
            // File 0 was evicted during initialization; its identity remains.
            if change == "hard-link" {
                std::fs::hard_link(&path, &original).unwrap();
            } else {
                std::fs::rename(&path, &original).unwrap();
                if change == "replace" {
                    std::fs::write(&path, b"world").unwrap();
                }
            }
            assert!(disk.write(&meta, 0, b"hello").is_err(), "{change}");
            assert_eq!(std::fs::read(&original).unwrap(), b"");
            if change == "replace" {
                assert_eq!(std::fs::read(&path).unwrap(), b"world");
            } else if change == "remove" {
                assert!(!path.exists(), "reopening must not recreate a missing file");
            }
        }
    }

    #[tokio::test]
    async fn inspection_handles_missing_and_short_files_without_creating_them() {
        let (meta, data) = multi_file_meta(&[5, 5, 5, 0], 5);
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("files")).unwrap();
        std::fs::write(root.path().join(&meta.files[0].path), &data[..5]).unwrap();
        std::fs::write(root.path().join(&meta.files[1].path), &data[5..7]).unwrap();
        let mut disk =
            Storage::open_existing(root.path(), &meta, limits::FILES.acquire().await.unwrap())
                .unwrap();
        assert_eq!(
            disk.verify(&meta, &CancellationToken::new()).unwrap(),
            [true, false, false]
        );
        assert!(disk.write(&meta, 0, b"hello").is_err());
        assert!(!root.path().join(&meta.files[2].path).exists());
        assert!(!root.path().join(&meta.files[3].path).exists());
    }

    #[tokio::test]
    async fn inspection_rejects_replacement_after_eviction() {
        let (meta, data) = multi_file_meta(&[5, 5], 5);
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("files")).unwrap();
        for (spec, bytes) in meta.files.iter().zip(data.chunks(5)) {
            std::fs::write(root.path().join(&spec.path), bytes).unwrap();
        }
        let mut disk =
            Storage::open_existing(root.path(), &meta, limits::FILES.acquire().await.unwrap())
                .unwrap();
        let path = root.path().join(&meta.files[0].path);
        std::fs::rename(&path, root.path().join("original.bin")).unwrap();
        std::fs::write(&path, &data[..5]).unwrap();
        assert!(disk.read(&meta, 0, 0, 5).is_err());
    }

    #[test]
    fn deletion_preflight_preserves_earlier_files_when_a_later_file_is_unsafe() {
        let (meta, _) = multi_file_meta(&[5, 5], 5);
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("files")).unwrap();
        let first = root.path().join(&meta.files[0].path);
        let second = root.path().join(&meta.files[1].path);
        std::fs::write(&first, b"hello").unwrap();
        std::fs::write(&second, b"too long").unwrap();
        assert!(remove_download_files(root.path(), &meta).is_err());
        assert_eq!(std::fs::read(&first).unwrap(), b"hello");
        assert_eq!(std::fs::read(&second).unwrap(), b"too long");
    }
}
