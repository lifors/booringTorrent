use crate::download_settings::DownloadSettings;
use crate::speed_history::{STEP, SpeedHistory};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};
use torrent_engine::{
    CancellationToken, Config, Input, Journal, LogLevel, MAX_META, Magnet, Metainfo, Progress, hex,
};

const MAX_JOURNAL_BYTES: u64 = 6 * 1024 * 1024;

pub enum Command {
    AddTorrent(Vec<u8>, PathBuf, bool, SafetyOptions, Option<Tag>),
    AddMagnet(String, PathBuf, bool, SafetyOptions, Option<Tag>),
    SetSafety(String, SafetyOptions),
    Pause(String),
    Resume(String),
    InspectFiles(String),
    Recheck(String),
    Remove(String),
    RemoveFiles(String),
    SetTag(Vec<String>, Option<String>, [u8; 3]),
    SetTheme(Theme),
    SetDownloadSettings(DownloadSettings),
    Exit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    pub color: [u8; 3],
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetyOptions {
    pub allow_existing_files: bool,
    pub allow_local_network: bool,
    pub public_magnet: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    Automatic,
    Light,
    Dark,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Running,
    Pausing,
    Paused,
    Removing,
    Failed,
}

#[derive(Clone)]
pub struct Row {
    pub safety: SafetyOptions,
    pub id: String,
    pub folder: PathBuf,
    pub progress: Progress,
    pub state: State,
    pub error: String,
    pub journal: Journal,
    pub inspecting_files: bool,
    pub files_note: Option<String>,
    pub tag: Option<String>,
    pub tag_color: Option<[u8; 3]>,
    pub magnet: Option<String>,
    pub metainfo_known: bool,
    pub added_at: Option<String>,
    pub speeds: SpeedHistory,
}

#[derive(Default)]
pub struct View {
    pub rows: Vec<Row>,
    pub notice: Option<String>,
    pub ready: bool,
    pub theme: Theme,
    pub download_settings: DownloadSettings,
    pub speeds: SpeedHistory,
}

#[derive(Clone, Serialize, Deserialize)]
enum Source {
    Torrent,
    Magnet(String),
}

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    #[serde(default)]
    safety: SafetyOptions,
    id: String,
    name: String,
    source: Source,
    folder: PathBuf,
    paused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tag_color: Option<[u8; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    added_at: Option<String>,
}

struct Worker {
    cancel: CancellationToken,
    progress: watch::Receiver<Progress>,
    join: JoinHandle<Result<()>>,
    completion_notified: bool,
}

impl Worker {
    fn sync_progress(&mut self, row: &mut Row) {
        row.progress = self.progress.borrow().clone();
        if row.progress.completed_download && !self.completion_notified {
            self.completion_notified = true;
            #[cfg(target_os = "macos")]
            if row.state != State::Removing {
                crate::platform::completion_sound();
            }
            #[cfg(windows)]
            if row.state != State::Removing {
                use windows_sys::Win32::{
                    System::Diagnostics::Debug::MessageBeep,
                    UI::WindowsAndMessaging::MB_ICONINFORMATION,
                };
                // Windows queues playback asynchronously.
                if unsafe { MessageBeep(MB_ICONINFORMATION) } != 0 {
                    row.journal
                        .record(LogLevel::Info, "Звуковой сигнал о завершении отправлен");
                } else {
                    row.journal.record(
                        LogLevel::Warning,
                        "Windows не воспроизвела сигнал о завершении",
                    );
                }
            }
        }
    }
}

struct Job {
    worker: Option<Worker>,
    inspection: Option<Inspection>,
    row: Row,
    saved_revision: u64,
    after_stop: Option<AfterStop>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterStop {
    Recheck,
    RemoveFiles,
}

struct Inspection {
    cancel: CancellationToken,
    join: JoinHandle<Result<Option<Progress>>>,
}

struct Library {
    folder: PathBuf,
    records: Vec<Record>,
    jobs: HashMap<String, Job>,
    theme: Theme,
    download_settings: DownloadSettings,
    _lock: File,
}

pub fn start() -> (
    mpsc::UnboundedSender<Command>,
    Arc<Mutex<View>>,
    std::thread::JoinHandle<()>,
) {
    let (tx, rx) = mpsc::unbounded_channel();
    let view = Arc::new(Mutex::new(View::default()));
    let output = view.clone();
    let worker = std::thread::spawn(move || {
        let result = (|| {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            rt.block_on(manager(rx, &output))
        })();
        if let Err(error) = result {
            output.lock().unwrap().notice = Some(format!("{error:#}"));
        }
    });
    (tx, view, worker)
}

async fn manager(mut commands: mpsc::UnboundedReceiver<Command>, view: &Mutex<View>) -> Result<()> {
    let mut library = Library::open()?;
    for record in library.records.clone() {
        library.launch(record, None);
    }
    let speeds = {
        let mut view = view.lock().unwrap();
        view.theme = library.theme;
        view.download_settings = library.download_settings.clone();
        view.ready = true;
        view.speeds.clone()
    };
    let mut tick = tokio::time::interval(Duration::from_millis(200));
    let mut save = tokio::time::interval(Duration::from_secs(2));
    let mut sample = tokio::time::interval(STEP);
    sample.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = tick.tick() => if let Some(error) = library.reap().await {
                view.lock().unwrap().notice = Some(error);
            },
            _ = sample.tick() => {
                let now = Instant::now();
                let (mut down, mut up) = (0u64, 0u64);
                for job in library.jobs.values().filter(|job| job.row.state == State::Running) {
                    let p = &job.row.progress;
                    job.row.speeds.record(now, p.down_rate, p.up_rate);
                    down = down.saturating_add(p.down_rate);
                    up = up.saturating_add(p.up_rate);
                }
                speeds.record(now, down, up);
                continue;
            },
            _ = save.tick() => if let Err(error) = library.save_journals() {
                let mut view = view.lock().unwrap();
                view.notice.get_or_insert_with(|| format!("{error:#}"));
            },
            command = commands.recv() => match command {
                Some(Command::Exit) | None => break,
                Some(command) => if let Err(error) = library.command(command) {
                    view.lock().unwrap().notice = Some(format!("{error:#}"));
                },
            },
        }
        let rows = library
            .records
            .iter()
            .filter_map(|record| library.jobs.get(&record.id))
            .chain(
                library
                    .jobs
                    .values()
                    .filter(|job| job.row.state == State::Removing),
            )
            .map(|job| job.row.clone())
            .collect();
        let mut view = view.lock().unwrap();
        view.rows = rows;
        view.theme = library.theme;
        view.download_settings = library.download_settings.clone();
    }
    for job in library.jobs.values() {
        if let Some(worker) = &job.worker {
            worker.cancel.cancel();
        }
        if let Some(inspection) = &job.inspection {
            inspection.cancel.cancel();
        }
    }
    for job in library.jobs.values_mut() {
        if let Some(inspection) = job.inspection.take() {
            let _ = inspection.join.await;
        }
        if let Some(mut worker) = job.worker.take() {
            let result = (&mut worker.join).await;
            worker.sync_progress(&mut job.row);
            match result {
                Ok(Ok(())) => job
                    .row
                    .journal
                    .record(LogLevel::Info, "Сеанс остановлен при закрытии приложения"),
                Ok(Err(error)) => job
                    .row
                    .journal
                    .record(LogLevel::Error, format!("Остановка сеанса: {error:#}")),
                Err(error) => job
                    .row
                    .journal
                    .record(LogLevel::Error, format!("Фоновая задача: {error}")),
            }
        }
    }
    library.save_journals()
}

fn journal_path(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!("{id}.journal.json"))
}

fn load_journal(path: &Path) -> Result<Journal> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Journal::default()),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(MAX_JOURNAL_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_JOURNAL_BYTES,
        "файл журнала слишком большой"
    );
    Ok(Journal::restore(serde_json::from_slice(&bytes)?))
}

impl Library {
    fn save_journals(&mut self) -> Result<()> {
        let mut failure = None;
        for (id, job) in &mut self.jobs {
            if job.row.state == State::Removing {
                continue;
            }
            if let Some((revision, entries)) = job.row.journal.changed_since(job.saved_revision) {
                let result = serde_json::to_vec(&entries)
                    .context("не удалось подготовить журнал")
                    .and_then(|bytes| replace(&journal_path(&self.folder, id), &bytes))
                    .with_context(|| {
                        format!("Не удалось сохранить журнал «{}»", job.row.progress.name)
                    });
                match result {
                    Ok(()) => job.saved_revision = revision,
                    Err(error) => {
                        failure.get_or_insert(error);
                    }
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }

    fn open() -> Result<Self> {
        Self::open_at(crate::platform::settings_folder()?)
    }

    fn open_at(folder: PathBuf) -> Result<Self> {
        fs::create_dir_all(&folder)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(folder.join("instance.lock"))?;
        lock.try_lock().with_context(|| {
            format!(
                "{} уже запущен или папка настроек недоступна",
                crate::APP_NAME
            )
        })?;
        let records: Vec<Record> = match fs::read(folder.join("tasks.json")) {
            Ok(data) => {
                serde_json::from_slice(&data).context("не удалось прочитать список задач")?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(error.into()),
        };
        let mut ids = std::collections::HashSet::new();
        for record in &records {
            ensure!(
                record.id.len() == 40
                    && record.id.bytes().all(|byte| byte.is_ascii_hexdigit())
                    && ids.insert(record.id.to_ascii_lowercase()),
                "некорректный идентификатор в списке задач"
            );
        }
        let theme = fs::read(folder.join("theme.json"))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let mut download_settings: DownloadSettings =
            match fs::read(folder.join("downloads.json")) {
                Ok(data) => serde_json::from_slice(&data)
                    .context("не удалось прочитать настройки загрузок")?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    DownloadSettings::default()
                }
                Err(error) => return Err(error.into()),
            };
        download_settings.normalize();
        Ok(Self {
            folder,
            records,
            jobs: HashMap::new(),
            theme,
            download_settings,
            _lock: lock,
        })
    }

    fn save(&self, records: &[Record]) -> Result<()> {
        replace(
            &self.folder.join("tasks.json"),
            &serde_json::to_vec_pretty(records)?,
        )
        .context("не удалось сохранить список задач")
    }

    fn torrent(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{id}.torrent"))
    }
    fn cache(&self, id: &str) -> PathBuf {
        self.folder.join(format!("{id}.info"))
    }

    fn read_input(&self, record: &Record) -> Result<Input> {
        let input = match &record.source {
            Source::Torrent => {
                Input::Torrent(Metainfo::parse(&read_torrent(&self.torrent(&record.id))?)?)
            }
            Source::Magnet(uri) => Input::Magnet(Magnet::parse(uri)?),
        };
        ensure!(
            hex(&input.hash()) == record.id,
            "идентификатор сохранённой задачи изменился"
        );
        Ok(input)
    }

    fn launch(&mut self, record: Record, input: Option<Input>) {
        let mut job = self.jobs.remove(&record.id).unwrap_or_else(|| {
            let journal =
                load_journal(&journal_path(&self.folder, &record.id)).unwrap_or_else(|error| {
                    let journal = Journal::default();
                    journal.record(
                        LogLevel::Warning,
                        format!("Не удалось прочитать предыдущий журнал: {error:#}"),
                    );
                    journal
                });
            let added_at = record.added_at.clone().or_else(|| {
                journal
                    .snapshot()
                    .into_iter()
                    .find(|entry| entry.message == "Раздача добавлена в список")
                    .map(|entry| entry.timestamp)
            });
            Job {
                row: Row {
                    safety: record.safety,
                    id: record.id.clone(),
                    folder: record.folder.clone(),
                    progress: Progress::new(record.name.clone()),
                    state: State::Paused,
                    error: String::new(),
                    journal,
                    inspecting_files: false,
                    files_note: None,
                    tag: record.tag.clone(),
                    tag_color: record.tag_color,
                    magnet: match &record.source {
                        Source::Magnet(uri) => Some(uri.clone()),
                        Source::Torrent => None,
                    },
                    metainfo_known: false,
                    added_at,
                    speeds: SpeedHistory::default(),
                },
                worker: None,
                inspection: None,
                saved_revision: 0,
                after_stop: None,
            }
        });
        let row = &mut job.row;
        row.safety = record.safety;
        if let Some(inspection) = job.inspection.take() {
            inspection.cancel.cancel();
        }
        row.inspecting_files = false;
        row.files_note = None;
        if input.is_some() {
            row.journal
                .record(LogLevel::Info, "Раздача добавлена в список");
        }
        let input = input.map_or_else(|| self.read_input(&record), Ok);
        if let Ok(Input::Torrent(meta)) = &input {
            row.magnet = (!meta.private).then(|| format!("magnet:?xt=urn:btih:{}", row.id));
            row.metainfo_known = true;
        }
        let worker = if record.paused {
            None
        } else {
            match input {
                Ok(input) => {
                    let (tx, rx) = watch::channel(Progress::new(input.name()));
                    let cancel = CancellationToken::new();
                    let mut config = Config::new(record.folder);
                    config.metadata_cache = Some(self.cache(&record.id));
                    config.file_state = Some(self.folder.join(format!("{}.files.json", record.id)));
                    config.allow_existing_files = record.safety.allow_existing_files;
                    config.allow_local_network = record.safety.allow_local_network;
                    config.public_magnet = record.safety.public_magnet;
                    config.journal = row.journal.clone();
                    let join = tokio::spawn(torrent_engine::run(input, config, tx, cancel.clone()));
                    row.state = State::Running;
                    row.error.clear();
                    Some(Worker {
                        cancel,
                        progress: rx,
                        join,
                        completion_notified: false,
                    })
                }
                Err(error) => {
                    row.state = State::Failed;
                    row.error = format!("{error:#}");
                    row.journal.record(LogLevel::Error, &row.error);
                    None
                }
            }
        };
        job.worker = worker;
        self.jobs.insert(record.id, job);
    }

    fn command(&mut self, command: Command) -> Result<()> {
        match command {
            Command::AddTorrent(bytes, folder, start, safety, tag) => {
                let input = Input::Torrent(Metainfo::parse(&bytes)?);
                self.add(
                    folder,
                    Source::Torrent,
                    input,
                    Some(&bytes),
                    start,
                    safety,
                    tag,
                )?;
            }
            Command::AddMagnet(uri, folder, start, safety, tag) => {
                let input = Input::Magnet(Magnet::parse(&uri)?);
                self.add(folder, Source::Magnet(uri), input, None, start, safety, tag)?;
            }
            Command::SetSafety(id, safety) => {
                ensure!(
                    self.jobs
                        .get(&id)
                        .is_some_and(|job| job.worker.is_none() && job.after_stop.is_none()),
                    "перед изменением настроек поставьте загрузку на паузу"
                );
                let mut records = self.records.clone();
                let record = records
                    .iter_mut()
                    .find(|record| record.id == id)
                    .context("задача отсутствует")?;
                record.safety = safety;
                self.save(&records)?;
                self.records = records;
                self.jobs.get_mut(&id).unwrap().row.safety = safety;
            }
            Command::Pause(id) => {
                if self
                    .jobs
                    .get(&id)
                    .is_some_and(|job| job.row.state == State::Running)
                {
                    self.paused(&id, true)?;
                    let job = self.jobs.get_mut(&id).unwrap();
                    job.row.state = State::Pausing;
                    job.row.journal.record(LogLevel::Info, "Запрошена пауза");
                    if let Some(worker) = &job.worker {
                        worker.cancel.cancel();
                    }
                }
            }
            Command::Resume(id) => {
                if self.jobs.get(&id).is_some_and(|job| {
                    job.after_stop.is_none()
                        && matches!(job.row.state, State::Paused | State::Failed)
                }) {
                    let record = self.paused(&id, false)?;
                    self.jobs[&id]
                        .row
                        .journal
                        .record(LogLevel::Info, "Запрошено продолжение загрузки");
                    self.launch(record, None);
                }
            }
            Command::InspectFiles(id) => self.inspect_files(&id, false),
            Command::Recheck(id) => {
                if let Some(job) = self.jobs.get_mut(&id) {
                    if job.row.state == State::Running && job.after_stop.is_none() {
                        job.after_stop = Some(AfterStop::Recheck);
                        job.row.state = State::Pausing;
                        job.row
                            .journal
                            .record(LogLevel::Info, "Запрошена повторная проверка");
                        if let Some(worker) = &job.worker {
                            worker.cancel.cancel();
                        }
                    } else if job.row.state == State::Paused {
                        self.inspect_files(&id, true);
                    }
                }
            }
            Command::Remove(id) => self.remove(&id)?,
            Command::RemoveFiles(id) => self.schedule_file_removal(&id)?,
            Command::SetTag(ids, tag, color) => {
                let mut records = self.records.clone();
                for record in &mut records {
                    if ids.contains(&record.id) {
                        record.tag.clone_from(&tag);
                        record.tag_color = tag.as_ref().map(|_| color);
                    } else if tag.is_some() && record.tag == tag {
                        // A named label has one color across all torrents.
                        record.tag_color = Some(color);
                    }
                }
                self.save(&records)?;
                for record in &records {
                    if let Some(job) = self.jobs.get_mut(&record.id) {
                        job.row.tag.clone_from(&record.tag);
                        job.row.tag_color = record.tag_color;
                    }
                }
                self.records = records;
            }
            Command::SetTheme(theme) => {
                replace(
                    &self.folder.join("theme.json"),
                    &serde_json::to_vec(&theme)?,
                )
                .context("не удалось сохранить тему оформления")?;
                self.theme = theme;
            }
            Command::SetDownloadSettings(mut settings) => {
                settings.normalize();
                replace(
                    &self.folder.join("downloads.json"),
                    &serde_json::to_vec_pretty(&settings)?,
                )
                .context("не удалось сохранить настройки загрузок")?;
                self.download_settings = settings;
            }
            Command::Exit => {}
        }
        Ok(())
    }

    fn inspect_files(&mut self, id: &str, force: bool) {
        if !self.jobs.get(id).is_some_and(|job| {
            job.row.state == State::Paused
                && job.inspection.is_none()
                && job.after_stop.is_none()
                && (force || job.row.progress.files.is_empty())
        }) {
            return;
        }
        let Some(record) = self.records.iter().find(|record| record.id == id) else {
            return;
        };
        let input = self.read_input(record);
        let cache = self.cache(id);
        let job = self.jobs.get_mut(id).unwrap();
        match input {
            Ok(input) => {
                let cancel = CancellationToken::new();
                let join = tokio::spawn(torrent_engine::inspect_files(
                    input,
                    record.folder.clone(),
                    cache,
                    cancel.clone(),
                ));
                job.row.inspecting_files = true;
                job.row.files_note = None;
                job.inspection = Some(Inspection { cancel, join });
            }
            Err(error) => {
                job.row.files_note = Some(format!("Не удалось прочитать метаданные: {error:#}"));
            }
        }
    }

    fn add(
        &mut self,
        folder: PathBuf,
        source: Source,
        input: Input,
        bytes: Option<&[u8]>,
        start: bool,
        safety: SafetyOptions,
        tag: Option<Tag>,
    ) -> Result<()> {
        let id = hex(&input.hash());
        ensure!(
            !self.jobs.contains_key(&id),
            "эта раздача уже есть в списке или удаляется"
        );
        let folder = folder.canonicalize().context("папка загрузки недоступна")?;
        let settings = self.folder.canonicalize()?;
        ensure!(
            folder.is_dir() && !folder.starts_with(&settings) && !settings.starts_with(&folder),
            "выберите папку загрузки, отдельную от папки настроек приложения"
        );
        if let Some(bytes) = bytes {
            replace(&self.torrent(&id), bytes)?;
        }
        let tag = tag.and_then(|tag| {
            let name = tag.name.trim().to_owned();
            if name.is_empty() {
                return None;
            }
            let color = self
                .records
                .iter()
                .find(|record| record.tag.as_deref() == Some(&name))
                .map(|record| {
                    record
                        .tag_color
                        .unwrap_or_else(|| crate::tag_color::fallback(&name))
                })
                .unwrap_or(tag.color);
            Some(Tag { name, color })
        });
        let record = Record {
            safety,
            id,
            name: input.name().into(),
            source,
            folder,
            paused: !start,
            tag: tag.as_ref().map(|tag| tag.name.clone()),
            tag_color: tag.map(|tag| tag.color),
            added_at: Some(torrent_engine::local_timestamp()),
        };
        let mut records = self.records.clone();
        records.push(record.clone());
        self.save(&records)?;
        self.records = records;
        self.launch(record, Some(input));
        Ok(())
    }

    fn paused(&mut self, id: &str, paused: bool) -> Result<Record> {
        let mut records = self.records.clone();
        let record = records
            .iter_mut()
            .find(|record| record.id == id)
            .context("задача отсутствует")?;
        record.paused = paused;
        let record = record.clone();
        self.save(&records)?;
        self.records = records;
        Ok(record)
    }

    fn remove(&mut self, id: &str) -> Result<()> {
        if !self.records.iter().any(|record| record.id == id)
            || self.jobs[id].after_stop == Some(AfterStop::RemoveFiles)
        {
            return Ok(());
        }
        let mut records = self.records.clone();
        records.retain(|record| record.id != id);
        self.save(&records)?;
        self.records = records;
        let job = self.jobs.get_mut(id).unwrap();
        job.after_stop = None;
        job.row.state = State::Removing;
        if let Some(inspection) = &job.inspection {
            inspection.cancel.cancel();
        }
        if let Some(worker) = &job.worker {
            worker.cancel.cancel();
        }
        Ok(())
    }

    fn schedule_file_removal(&mut self, id: &str) -> Result<()> {
        if !self.jobs.get(id).is_some_and(|job| {
            job.after_stop.is_none() && !matches!(job.row.state, State::Pausing | State::Removing)
        }) {
            return Ok(());
        }
        let record = self
            .records
            .iter()
            .find(|record| record.id == id)
            .context("задача отсутствует")?;
        self.download_manifest(record)?;
        self.paused(id, true)?;
        let job = self.jobs.get_mut(id).unwrap();
        job.after_stop = Some(AfterStop::RemoveFiles);
        job.row.state = State::Pausing;
        if let Some(inspection) = &job.inspection {
            inspection.cancel.cancel();
        }
        if let Some(worker) = &job.worker {
            worker.cancel.cancel();
        }
        Ok(())
    }

    fn download_manifest(&self, record: &Record) -> Result<Metainfo> {
        self.read_input(record)?
            .local_metadata(&self.cache(&record.id))?
            .context("метаданные файлов ещё не получены")
    }

    async fn remove_files(&mut self, id: &str) -> Result<()> {
        let record = self
            .records
            .iter()
            .find(|record| record.id == id)
            .context("задача отсутствует")?;
        let root = record
            .folder
            .canonicalize()
            .context("папка загрузки недоступна")?;
        ensure!(
            path_key(&root) == path_key(&record.folder),
            "папка загрузки перенаправлена"
        );
        let settings = self.folder.canonicalize()?;
        ensure!(
            !path_key(&root).starts_with(path_key(&settings))
                && !path_key(&settings).starts_with(path_key(&root)),
            "папка загрузки пересекается с настройками приложения"
        );
        let manifest = self.download_manifest(record)?;
        let paths: std::collections::BTreeSet<_> = manifest
            .files()
            .map(|(path, _)| path_key(&root.join(path)))
            .collect();
        for other in self.records.iter().filter(|other| other.id != id) {
            let other_root = match other.folder.canonicalize() {
                Ok(root) => root,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(error).context("не удалось проверить папки других торрентов");
                }
            };
            let (a, b) = (path_key(&root), path_key(&other_root));
            if !a.starts_with(&b) && !b.starts_with(&a) {
                continue;
            }
            let other_manifest = self
                .download_manifest(other)
                .with_context(|| format!("не удалось исключить общие файлы с «{}»", other.name))?;
            for (path, _) in other_manifest.files() {
                let path = path_key(&other_root.join(path));
                ensure!(
                    !path.ancestors().any(|parent| paths.contains(parent))
                        && !paths
                            .range(path.clone()..)
                            .next()
                            .is_some_and(|target| target.starts_with(&path)),
                    "файлы используются также торрентом «{}»",
                    other.name
                );
            }
        }
        tokio::task::spawn_blocking(move || {
            torrent_engine::remove_download_files(&root, &manifest)
        })
        .await??;
        self.remove(id)
    }

    async fn reap(&mut self) -> Option<String> {
        let mut removed = Vec::new();
        let mut stopped = Vec::new();
        let mut notice = None;
        for (id, job) in &mut self.jobs {
            if job
                .inspection
                .as_ref()
                .is_some_and(|inspection| inspection.join.is_finished())
            {
                let inspection = job.inspection.take().unwrap();
                let result = inspection
                    .join
                    .await
                    .context("проверка файлов прервалась")
                    .and_then(|result| result);
                job.row.inspecting_files = false;
                if job.row.state == State::Paused {
                    match result {
                        Ok(Some(progress)) => job.row.progress = progress,
                        Ok(None) => {
                            job.row.files_note =
                                Some("Список файлов появится после получения метаданных".into())
                        }
                        Err(error) => {
                            let note = format!("Не удалось проверить файлы: {error:#}");
                            job.row.journal.record(LogLevel::Warning, &note);
                            job.row.files_note = Some(note);
                        }
                    }
                }
            }
            if job
                .worker
                .as_ref()
                .is_some_and(|worker| worker.join.is_finished())
            {
                let mut worker = job.worker.take().unwrap();
                let result = (&mut worker.join)
                    .await
                    .context("фоновая задача завершилась с ошибкой")
                    .and_then(|result| result);
                worker.sync_progress(&mut job.row);
                match job.row.state {
                    State::Pausing => {
                        job.row.state = State::Paused;
                        match result {
                            Ok(()) => job
                                .row
                                .journal
                                .record(LogLevel::Info, "Сеанс поставлен на паузу"),
                            Err(error) => job
                                .row
                                .journal
                                .record(LogLevel::Error, format!("Остановка сеанса: {error:#}")),
                        }
                    }
                    State::Removing => {}
                    _ => {
                        job.row.state = State::Failed;
                        job.row.error = result
                            .err()
                            .map(|error| format!("{error:#}"))
                            .unwrap_or_else(|| "загрузка остановилась".into());
                        job.row.journal.record(LogLevel::Error, &job.row.error);
                    }
                }
                job.row.progress.down_rate = 0;
                job.row.progress.up_rate = 0;
                job.row.progress.peers = 0;
            } else if let Some(worker) = &mut job.worker {
                worker.sync_progress(&mut job.row);
            }
            if job.worker.is_none() && job.inspection.is_none() {
                if job.row.state == State::Removing {
                    removed.push(id.clone());
                } else if let Some(action) = job.after_stop.take() {
                    stopped.push((id.clone(), action));
                }
            }
        }
        for (id, action) in stopped {
            match action {
                AfterStop::Recheck => {
                    if let Some(record) =
                        self.records.iter().find(|record| record.id == id).cloned()
                    {
                        self.launch(record, None);
                    }
                }
                AfterStop::RemoveFiles => {
                    if let Err(error) = self.remove_files(&id).await {
                        let job = self.jobs.get_mut(&id).unwrap();
                        job.row.state = State::Paused;
                        job.row.error = format!("Не удалось удалить файлы: {error:#}");
                        job.row.journal.record(LogLevel::Error, &job.row.error);
                        notice.get_or_insert_with(|| job.row.error.clone());
                    }
                }
            }
        }
        for id in removed {
            self.jobs.remove(&id);
            let _ = fs::remove_file(self.torrent(&id));
            let _ = fs::remove_file(journal_path(&self.folder, &id));
            let _ = fs::remove_file(self.cache(&id));
            let _ = fs::remove_file(self.folder.join(format!("{id}.files.json")));
        }
        notice
    }
}

fn path_key(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let path = path.to_string_lossy();
        let path = path
            .strip_prefix(r"\\?\UNC\")
            .map(|unc| format!(r"\\{unc}"))
            .unwrap_or_else(|| path.trim_start_matches(r"\\?\").to_owned());
        PathBuf::from(path.to_lowercase())
    }
    #[cfg(not(windows))]
    path.to_owned()
}

pub(crate) fn read_torrent(path: &Path) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(path)
        .context("не удалось открыть .torrent")?
        .take((MAX_META + 1) as u64)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= MAX_META, "файл .torrent больше 8 МБ");
    Ok(data)
}

fn replace(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().context("путь без папки")?)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_labels_are_saved_with_torrents_and_magnets() {
        let root = tempfile::tempdir().unwrap();
        let settings = root.path().join("settings");
        let folder = root.path().join("downloads");
        fs::create_dir(&folder).unwrap();
        let color = [40, 169, 177];
        let bytes =
            b"d4:infod6:lengthi0e4:name8:file.bin12:piece lengthi16384e6:pieces0:ee".to_vec();
        let first_id = hex(&Metainfo::parse(&bytes).unwrap().hash);
        {
            let mut library = Library::open_at(settings.clone()).unwrap();
            library
                .command(Command::AddTorrent(
                    bytes.clone(),
                    folder.clone(),
                    false,
                    SafetyOptions::default(),
                    Some(Tag {
                        name: "  Фильмы  ".into(),
                        color,
                    }),
                ))
                .unwrap();
            // A duplicate add must not modify the existing torrent's label.
            assert!(
                library
                    .command(Command::AddTorrent(
                        bytes,
                        folder.clone(),
                        false,
                        SafetyOptions::default(),
                        Some(Tag {
                            name: "Другая".into(),
                            color: [1, 2, 3]
                        })
                    ))
                    .is_err()
            );
            library
                .command(Command::AddMagnet(
                    format!("magnet:?xt=urn:btih:{}", "a".repeat(40)),
                    folder.clone(),
                    false,
                    SafetyOptions::default(),
                    Some(Tag {
                        name: "Фильмы".into(),
                        color: [1, 2, 3],
                    }),
                ))
                .unwrap();
            assert!(
                library
                    .jobs
                    .values()
                    .all(|job| job.row.tag.as_deref() == Some("Фильмы")
                        && job.row.tag_color == Some(color))
            );
            library
                .command(Command::AddMagnet(
                    format!("magnet:?xt=urn:btih:{}", "b".repeat(40)),
                    folder,
                    false,
                    SafetyOptions::default(),
                    Some(Tag {
                        name: "  ".into(),
                        color,
                    }),
                ))
                .unwrap();
        }
        let library = Library::open_at(settings).unwrap();
        for id in [first_id, "a".repeat(40)] {
            let record = library
                .records
                .iter()
                .find(|record| record.id == id)
                .unwrap();
            assert_eq!(record.tag.as_deref(), Some("Фильмы"));
            assert_eq!(record.tag_color, Some(color));
        }
        let untagged = library
            .records
            .iter()
            .find(|record| record.id == "b".repeat(40))
            .unwrap();
        assert!(untagged.tag.is_none() && untagged.tag_color.is_none());
    }

    #[test]
    fn label_colors_are_shared_persisted_and_cleared_with_the_label() {
        let root = tempfile::tempdir().unwrap();
        let legacy = r#"{"id":"a","name":"test","source":"Torrent","folder":"downloads","paused":true,"tag":"Фильмы"}"#;
        let record: Record = serde_json::from_str(legacy).unwrap();
        assert_eq!(record.tag_color, None);
        let chosen = [164, 112, 226];
        {
            let mut library = Library::open_at(root.path().to_owned()).unwrap();
            library.records = ["a", "b"]
                .map(|id| Record {
                    id: id.repeat(40),
                    ..record.clone()
                })
                .to_vec();
            for record in library.records.clone() {
                library.launch(record, None);
            }
            library
                .command(Command::SetTag(
                    vec!["a".repeat(40)],
                    Some("Фильмы".into()),
                    chosen,
                ))
                .unwrap();
            assert!(
                library
                    .records
                    .iter()
                    .all(|record| record.tag_color == Some(chosen))
            );
            assert!(
                library
                    .jobs
                    .values()
                    .all(|job| job.row.tag_color == Some(chosen))
            );
        }
        {
            let mut library = Library::open_at(root.path().to_owned()).unwrap();
            assert!(
                library
                    .records
                    .iter()
                    .all(|record| record.tag_color == Some(chosen))
            );
            library
                .command(Command::SetTag(vec!["a".repeat(40)], None, chosen))
                .unwrap();
        }
        let library = Library::open_at(root.path().to_owned()).unwrap();
        assert_eq!(library.records[0].tag, None);
        assert_eq!(library.records[0].tag_color, None);
        assert_eq!(library.records[1].tag_color, Some(chosen));
    }

    #[test]
    fn legacy_tasks_default_to_safe_options_and_explicit_options_survive_restart() {
        let json = format!(
            r#"{{"id":"{}","name":"test","source":"Torrent","folder":"downloads","paused":true}}"#,
            "0".repeat(40)
        );
        let record: Record = serde_json::from_str(&json).unwrap();
        assert!(!record.safety.allow_existing_files);
        assert!(!record.safety.allow_local_network);
        assert!(!record.safety.public_magnet);

        let root = tempfile::tempdir().unwrap();
        let id = record.id.clone();
        {
            let mut library = Library::open_at(root.path().to_owned()).unwrap();
            library.records.push(record.clone());
            library.launch(record, None);
            library
                .command(Command::SetSafety(
                    id.clone(),
                    SafetyOptions {
                        allow_existing_files: true,
                        allow_local_network: true,
                        public_magnet: true,
                    },
                ))
                .unwrap();
        }
        let library = Library::open_at(root.path().to_owned()).unwrap();
        let options = library
            .records
            .iter()
            .find(|record| record.id == id)
            .unwrap()
            .safety;
        assert!(
            options.allow_existing_files && options.allow_local_network && options.public_magnet
        );
    }

    #[test]
    fn remembers_each_theme_after_restart() {
        let root = tempfile::tempdir().unwrap();
        let settings = root.path().join("settings");
        assert_eq!(
            Library::open_at(settings.clone()).unwrap().theme,
            Theme::Automatic
        );
        for theme in [Theme::Dark, Theme::Light, Theme::Automatic] {
            Library::open_at(settings.clone())
                .unwrap()
                .command(Command::SetTheme(theme))
                .unwrap();
            assert_eq!(Library::open_at(settings.clone()).unwrap().theme, theme);
        }
    }

    #[test]
    fn download_settings_survive_restart_and_clear_quick_mode_without_folders() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings");
        assert_eq!(
            Library::open_at(path.clone()).unwrap().download_settings,
            DownloadSettings::default()
        );
        let settings = DownloadSettings {
            folders: [(root.path().to_owned(), root.path().join("Загрузки"))].into(),
            quick_download: true,
        };
        Library::open_at(path.clone())
            .unwrap()
            .command(Command::SetDownloadSettings(settings.clone()))
            .unwrap();
        assert_eq!(
            Library::open_at(path.clone()).unwrap().download_settings,
            settings
        );
        Library::open_at(path.clone())
            .unwrap()
            .command(Command::SetDownloadSettings(DownloadSettings {
                quick_download: true,
                ..Default::default()
            }))
            .unwrap();
        assert_eq!(
            Library::open_at(path).unwrap().download_settings,
            DownloadSettings::default()
        );
    }

    #[test]
    fn failed_download_settings_save_keeps_previous_settings() {
        let root = tempfile::tempdir().unwrap();
        let mut library = Library::open_at(root.path().to_owned()).unwrap();
        fs::create_dir(root.path().join("downloads.json")).unwrap();
        let settings = DownloadSettings {
            folders: [(root.path().to_owned(), root.path().join("downloads"))].into(),
            quick_download: true,
        };
        assert!(
            library
                .command(Command::SetDownloadSettings(settings))
                .is_err()
        );
        assert_eq!(library.download_settings, DownloadSettings::default());
    }

    #[tokio::test]
    async fn preserves_pause_on_restart_and_keeps_downloads_when_removed() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("downloads");
        let settings = root.path().join("settings");
        fs::create_dir(&target).unwrap();
        let torrent = b"d4:infod6:lengthi0e4:name8:file.bin12:piece lengthi16384e6:pieces0:ee";
        let meta = Metainfo::parse(torrent).unwrap();
        let id = hex(&meta.hash);
        let path = target.join("file.bin");
        fs::write(&path, []).unwrap();
        {
            let library = Library::open_at(settings.clone()).unwrap();
            replace(&library.torrent(&id), torrent).unwrap();
            library
                .save(&[Record {
                    safety: SafetyOptions::default(),
                    id: id.clone(),
                    name: meta.name,
                    source: Source::Torrent,
                    folder: target,
                    paused: true,
                    tag: None,
                    tag_color: None,
                    added_at: None,
                }])
                .unwrap();
        }
        {
            let mut library = Library::open_at(settings.clone()).unwrap();
            let record = library.records[0].clone();
            assert!(record.paused);
            assert_eq!(library.read_input(&record).unwrap().hash(), meta.hash);
            library.launch(record, None);
            assert!(library.jobs[&id].row.state == State::Paused);
            library.command(Command::Remove(id.clone())).unwrap();
            library.reap().await;
            assert!(!library.torrent(&id).exists());
        }
        assert!(Library::open_at(settings).unwrap().records.is_empty());
        assert!(path.exists());
    }

    #[test]
    fn restores_each_tasks_journal_after_restart() {
        let root = tempfile::tempdir().unwrap();
        let settings = root.path().join("settings");
        let records = ["a", "b"].map(|digit| Record {
            safety: SafetyOptions::default(),
            id: digit.repeat(40),
            name: digit.to_owned(),
            source: Source::Torrent,
            folder: root.path().to_owned(),
            paused: true,
            tag: None,
            tag_color: None,
            added_at: None,
        });
        {
            let mut library = Library::open_at(settings.clone()).unwrap();
            library.save(&records).unwrap();
            for record in records.iter().cloned() {
                library.launch(record, None);
            }
            library.jobs[&records[0].id]
                .row
                .journal
                .record(LogLevel::Warning, "Ошибка пира");
            library.jobs[&records[1].id]
                .row
                .journal
                .record(LogLevel::Info, "На паузе");
            library.save_journals().unwrap();
        }
        let mut library = Library::open_at(settings).unwrap();
        for record in library.records.clone() {
            library.launch(record, None);
        }
        for (record, expected) in records.iter().zip(["Ошибка пира", "На паузе"]) {
            let entries = library.jobs[&record.id].row.journal.snapshot();
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].message, expected);
        }
    }

    #[tokio::test]
    async fn file_removal_refuses_shared_paths_and_keeps_unrelated_files() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("downloads");
        let settings = root.path().join("settings");
        fs::create_dir(&folder).unwrap();
        let payload = folder.join("file.bin");
        let unrelated = folder.join("unrelated.txt");
        fs::write(&payload, []).unwrap();
        fs::write(&unrelated, b"keep").unwrap();
        let mut library = Library::open_at(settings.clone()).unwrap();
        let mut ids = Vec::new();
        for length in [16384, 32768] {
            let data =
                format!("d4:infod6:lengthi0e4:name8:file.bin12:piece lengthi{length}e6:pieces0:ee");
            ids.push(hex(&Metainfo::parse(data.as_bytes()).unwrap().hash));
            library
                .command(Command::AddTorrent(
                    data.into_bytes(),
                    folder.clone(),
                    false,
                    SafetyOptions::default(),
                    None,
                ))
                .unwrap();
        }
        library
            .command(Command::RemoveFiles(ids[0].clone()))
            .unwrap();
        library.reap().await;
        assert!(payload.exists());
        assert!(library.jobs[&ids[0]].row.state == State::Paused);
        assert!(
            library.jobs[&ids[0]]
                .row
                .error
                .contains("используются также")
        );
        library.command(Command::Remove(ids[1].clone())).unwrap();
        library.reap().await;
        library
            .command(Command::RemoveFiles(ids[0].clone()))
            .unwrap();
        library.reap().await;
        assert!(!payload.exists(), "{}", library.jobs[&ids[0]].row.error);
        assert_eq!(fs::read(unrelated).unwrap(), b"keep");
        library.reap().await;
        assert!(library.records.is_empty());
    }
}
