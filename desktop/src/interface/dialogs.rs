use super::{
    Desktop, Palette, action, controls, display_path, label, menus, paint_label, shell::Icon, size,
};
use crate::download_settings::DownloadSettings;
use crate::library::{Command, Row, SafetyOptions, State, read_torrent};
use eframe::egui::{self, Align, Color32, Layout, Sense};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, TryRecvError},
};
use torrent_engine::{Magnet, Metainfo};

pub(super) const SEARCH: &str = "torrent-search";
const MAGNET: &str = "magnet-link";
mod closing;
mod settings;
mod tags;

#[derive(Default)]
pub(crate) struct Dialogs {
    modal: Option<Dialog>,
    picker: Option<Receiver<Result<Option<Pick>, String>>>,
    closing: Option<closing::Closing>,
    layout: Option<&'static str>,
    generation: u64,
}

impl Dialogs {
    pub(super) fn active(&self) -> bool {
        self.modal.is_some() || self.picker.is_some() || self.closing.is_some()
    }
}

enum Pick {
    Torrent(Vec<u8>, Metainfo),
    Folder(PathBuf),
    DefaultFolder(PathBuf, PathBuf),
}

enum Dialog {
    Add(Add),
    Settings {
        settings: DownloadSettings,
        error: Option<String>,
    },
    Safety {
        id: String,
        options: SafetyOptions,
    },
    Remove {
        targets: Vec<(String, String)>,
        folder: Option<PathBuf>,
    },
    Tag {
        ids: Vec<String>,
        original: Option<String>,
        text: String,
        color: [u8; 3],
        suggested: [u8; 3],
    },
}

enum Source {
    Torrent(Vec<u8>, Metainfo),
    Magnet { uri: String, name: Option<String> },
}

struct Add {
    tag: tags::Selection,
    safety: SafetyOptions,
    source: Source,
    folder: Option<PathBuf>,
    start: bool,
    error: Option<String>,
    quick: bool,
}

impl Desktop {
    pub(super) fn edit_tag(&mut self, name: &str, rows: &[Row]) {
        let matching: Vec<_> = rows
            .iter()
            .filter(|row| row.tag.as_deref() == Some(name))
            .collect();
        let Some(first) = matching.first() else {
            return;
        };
        let color = first
            .tag_color
            .unwrap_or_else(|| crate::tag_color::fallback(name));
        self.dialogs.modal = Some(Dialog::Tag {
            ids: matching.iter().map(|row| row.id.clone()).collect(),
            original: Some(name.to_owned()),
            text: name.to_owned(),
            color,
            suggested: color,
        });
    }

    pub(super) fn open_settings(&mut self) {
        let settings = self.view.lock().unwrap().download_settings.clone();
        self.dialogs.modal = Some(Dialog::Settings {
            settings,
            error: None,
        });
    }

    fn prepare_add(&mut self, source: Source) {
        let settings = self.view.lock().unwrap().download_settings.clone();
        let mut add = Add::new(source);
        add.tag = tags::Selection::new(&tags::known(&self.view.lock().unwrap().rows));
        if add.prepare_quick(&settings) {
            match add.command() {
                Ok(command) => {
                    let _ = self.commands.send(command);
                    return;
                }
                Err(error) => {
                    add.error = Some(error);
                    add.quick = false;
                }
            }
        }
        self.dialogs.modal = Some(Dialog::Add(add));
    }

    pub(super) fn can_add(&self) -> bool {
        !self.dialogs.active() && !self.commands.is_closed()
    }

    pub(super) fn open_torrent(&mut self, ctx: &egui::Context) {
        self.pick(ctx, || {
            let Some(path) = rfd::FileDialog::new()
                .set_title("Открыть торрент")
                .add_filter("BitTorrent", &["torrent"])
                .pick_file()
            else {
                return Ok(None);
            };
            let bytes = read_torrent(&path).map_err(|error| format!("{error:#}"))?;
            let meta = Metainfo::parse(&bytes).map_err(|error| format!("{error:#}"))?;
            Ok(Some(Pick::Torrent(bytes, meta)))
        });
    }

    pub(super) fn open_torrent_path(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.pick(ctx, move || {
            let bytes = read_torrent(&path)
                .map_err(|error| format!("Не удалось открыть «{}»: {error:#}", path.display()))?;
            let meta = Metainfo::parse(&bytes)
                .map_err(|error| format!("Некорректный торрент «{}»: {error:#}", path.display()))?;
            Ok(Some(Pick::Torrent(bytes, meta)))
        });
    }

    pub(super) fn open_magnet(&mut self, ctx: &egui::Context) {
        self.open_magnet_uri(ctx, String::new());
    }

    pub(super) fn open_magnet_uri(&mut self, ctx: &egui::Context, uri: String) {
        let name = Magnet::parse(&uri).ok().map(|magnet| magnet.name);
        self.prepare_add(Source::Magnet { uri, name });
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(MAGNET)));
    }

    fn pick(
        &mut self,
        ctx: &egui::Context,
        task: impl FnOnce() -> Result<Option<Pick>, String> + Send + 'static,
    ) {
        if self.dialogs.picker.is_some() {
            return;
        }
        let (send, receive) = mpsc::channel();
        let ctx = ctx.clone();
        self.dialogs.picker = Some(receive);
        std::thread::spawn(move || {
            let _ = send.send(task());
            ctx.request_repaint();
        });
    }

    pub(super) fn poll_picker(&mut self, ctx: &egui::Context) {
        let Some(picker) = &self.dialogs.picker else {
            return;
        };
        let result = match picker.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Не удалось открыть системный диалог".into()),
        };
        self.dialogs.picker = None;
        match result {
            Ok(Some(Pick::Torrent(bytes, meta))) => {
                self.prepare_add(Source::Torrent(bytes, meta));
            }
            Ok(Some(Pick::Folder(folder))) => {
                if let Some(Dialog::Add(add)) = self.dialogs.modal.as_mut() {
                    add.folder = Some(folder);
                    add.error = None;
                }
            }
            Ok(Some(Pick::DefaultFolder(drive, folder))) => {
                if let Some(Dialog::Settings { settings, error }) = self.dialogs.modal.as_mut() {
                    *error = settings.set_folder(drive, folder).err();
                }
            }
            Ok(None) => {}
            Err(error) => self.view.lock().unwrap().notice = Some(error),
        }
        ctx.request_repaint();
    }

    pub(super) fn request_removal(&mut self, rows: &[&Row], with_files: bool) {
        let targets: Vec<_> = rows
            .iter()
            .filter(|row| !matches!(row.state, State::Pausing | State::Removing))
            .map(|row| (row.id.clone(), row.progress.name.clone()))
            .collect();
        if !targets.is_empty() {
            self.dialogs.modal = Some(Dialog::Remove {
                targets,
                folder: with_files.then(|| rows[0].folder.clone()),
            });
        }
    }

    pub(super) fn shortcuts(&mut self, ctx: &egui::Context, ready: bool, rows: &[Row]) {
        if !self.can_add() || egui::Popup::is_any_open(ctx) {
            return;
        }
        let consume = |modifiers, key| ctx.input_mut(|input| input.consume_key(modifiers, key));
        if consume(egui::Modifiers::COMMAND, egui::Key::O) {
            self.open_torrent(ctx);
            return;
        }
        if !ready {
            return;
        }
        if consume(egui::Modifiers::COMMAND, egui::Key::F) {
            ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(SEARCH)));
            return;
        }
        let search = egui::Id::new(SEARCH);
        let editing = ctx.memory(|memory| memory.has_focus(search));
        if consume(egui::Modifiers::NONE, egui::Key::Escape) {
            if editing {
                ctx.memory_mut(|memory| memory.surrender_focus(search));
            } else if ctx.dragged_id().is_none() {
                self.list.clear();
            }
            return;
        }
        if editing {
            return;
        }
        let space = consume(egui::Modifiers::NONE, egui::Key::Space);
        let delete = consume(egui::Modifiers::NONE, egui::Key::Delete)
            || (cfg!(target_os = "macos")
                && consume(egui::Modifiers::COMMAND, egui::Key::Backspace));
        if !space && !delete {
            return;
        }
        let query = self.search.trim().to_lowercase();
        let visible = self.list.rows(rows, &query);
        let targets: Vec<_> = visible
            .into_iter()
            .filter(|row| self.list.contains(row))
            .collect();
        if delete {
            self.request_removal(&targets, false);
        } else {
            let pause = targets.iter().any(|row| row.state == State::Running);
            for row in targets {
                let command = match row.state {
                    State::Running if pause => Command::Pause(row.id.clone()),
                    State::Paused | State::Failed if !pause => Command::Resume(row.id.clone()),
                    _ => continue,
                };
                let _ = self.commands.send(command);
            }
        }
    }

    pub(super) fn open_folder(&self, path: &std::path::Path) {
        if let Err(error) = crate::platform::open_folder(path) {
            self.view.lock().unwrap().notice = Some(format!("Не удалось открыть папку: {error}"));
        }
    }

    pub(super) fn context_actions(&mut self, ui: &mut egui::Ui, rows: &[&Row]) {
        let one = (rows.len() == 1).then(|| rows[0]);
        let resumable = |row: &Row| matches!(row.state, State::Paused | State::Failed);
        let pausable = |row: &Row| row.state == State::Running;
        let recheckable = |row: &Row| {
            matches!(row.state, State::Running | State::Paused) && !row.inspecting_files
        };
        for (caption, icon, applicable, make) in [
            (
                "Продолжить",
                Icon::Play,
                resumable as fn(&Row) -> bool,
                Command::Resume as fn(String) -> Command,
            ),
            ("Пауза", Icon::Pause, pausable, Command::Pause),
            (
                "Повторно проверить данные",
                Icon::Retry,
                recheckable,
                Command::Recheck,
            ),
        ] {
            if menus::item(
                ui,
                caption,
                Some(icon),
                rows.iter().any(|row| applicable(row)),
            ) {
                for row in rows.iter().filter(|row| applicable(row)) {
                    let _ = self.commands.send(make(row.id.clone()));
                }
            }
        }
        menus::divider(ui);
        if let Some(row) = one {
            if menus::item(
                ui,
                "Настройки безопасности…",
                Some(Icon::Info),
                matches!(row.state, State::Paused | State::Failed),
            ) {
                self.dialogs.modal = Some(Dialog::Safety {
                    id: row.id.clone(),
                    options: row.safety,
                });
            }
            if menus::item(ui, "Открыть папку загрузки", Some(Icon::Folder), true)
            {
                self.open_folder(&row.folder);
            }
            if menus::item(
                ui,
                "Копировать magnet-ссылку",
                Some(Icon::Link),
                row.magnet.is_some(),
            ) && let Some(uri) = &row.magnet
            {
                ui.ctx().copy_text(uri.clone());
            }
            if menus::item(ui, "Копировать info hash", Some(Icon::File), true) {
                ui.ctx().copy_text(row.id.clone());
            }
            if menus::item(ui, "Открыть журнал", Some(Icon::List), true) {
                self.detail_tab = super::DetailTab::Journal;
            }
            if menus::item(ui, "Информация о торренте", Some(Icon::Info), true) {
                self.detail_tab = super::DetailTab::Info;
            }
            if let Some(tag) = &row.tag
                && menus::item(
                    ui,
                    &format!("Показать с меткой «{tag}»"),
                    Some(Icon::TagOutline),
                    true,
                )
            {
                self.list.filter = super::list::Filter::All;
                self.list.tag = Some(tag.clone());
            }
        }
        if menus::item(
            ui,
            "Установить метку…",
            Some(Icon::TagOutline),
            !rows.is_empty(),
        ) {
            let known = tags::known(&self.view.lock().unwrap().rows);
            let suggested = crate::tag_color::suggest(&known.values().copied().collect::<Vec<_>>());
            let text = one.and_then(|row| row.tag.clone()).unwrap_or_default();
            let color = known.get(text.trim()).copied().unwrap_or(suggested);
            self.dialogs.modal = Some(Dialog::Tag {
                ids: rows.iter().map(|row| row.id.clone()).collect(),
                original: None,
                text,
                color,
                suggested,
            });
        }
        menus::divider(ui);
        let removable = |row: &Row| !matches!(row.state, State::Pausing | State::Removing);
        if menus::destructive(
            ui,
            "Убрать из списка…",
            Icon::Close,
            rows.iter().any(|row| removable(row)),
        ) {
            self.request_removal(rows, false);
        }
        if menus::destructive(
            ui,
            "Удалить вместе с файлами…",
            Icon::Trash,
            one.is_some_and(|row| {
                removable(row) && (row.metainfo_known || !row.progress.files.is_empty())
            }),
        ) {
            self.request_removal(rows, true);
        }
    }

    pub(super) fn management_dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut current) = self.dialogs.modal.take() else {
            if let Some(closing) = &self.dialogs.closing {
                if !closing.show(ctx) {
                    self.dialogs.closing = None;
                    ctx.request_repaint();
                }
            }
            return;
        };
        self.dialogs.closing = None;
        let title = match &current {
            Dialog::Add(add) if add.quick => "Выберите диск",
            Dialog::Add(_) => "Добавить торрент",
            Dialog::Settings { .. } => "Настройки",
            Dialog::Safety { .. } => "Настройки безопасности",
            Dialog::Remove {
                folder: Some(_), ..
            } => "Удалить торрент и файлы?",
            Dialog::Remove { .. } => "Убрать из списка?",
            Dialog::Tag {
                original: Some(_), ..
            } => "Редактировать метку",
            Dialog::Tag { .. } => "Метка торрента",
        };
        if self.dialogs.layout != Some(title) {
            self.dialogs.generation = self.dialogs.generation.wrapping_add(1);
            self.dialogs.layout = Some(title);
        }
        let c = Palette::new(ctx.theme());
        let waiting = self.dialogs.picker.is_some();
        let mut browse = false;
        let mut default_browse = None;
        let download_settings = self.view.lock().unwrap().download_settings.clone();
        let known_tags = tags::known(&self.view.lock().unwrap().rows);
        let window = egui::Modal::new(egui::Id::new("torrent-management"))
            .frame(dialog_frame(c))
            .backdrop_color(Color32::from_black_alpha(77))
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 72.0).min(512.0));
                // Area remembers its previous content size. It must not become the
                // next dialog's height limit (especially after closing or resizing).
                ui.set_max_height((ctx.screen_rect().height() - 72.0).max(80.0));
                ui.spacing_mut().item_spacing.y = 10.0;
                let close = dialog_header(ui, title, !waiting);
                let action = egui::ScrollArea::vertical()
                    .id_salt(("dialog-body", self.dialogs.generation))
                    .auto_shrink([false, true])
                    .max_height((ctx.screen_rect().height() - 160.0).max(80.0))
                    .show(ui, |ui| match &mut current {
                    Dialog::Add(add) => add.render(ui, waiting, &mut browse, &download_settings, &known_tags),
                    Dialog::Settings { settings, error } => settings::render(ui, settings, error, self.disk_space.drives(), waiting, &mut default_browse),
                    Dialog::Safety { options, .. } => {
                        safety_options(ui, options, true);
                        buttons(ui, "Сохранить", true, false)
                    }
                    Dialog::Remove { targets, folder } => {
                        let files = folder.is_some();
                        ui.label(label(if files {
                            "Файлы раздачи и её пустые папки будут удалены с диска. Это действие нельзя отменить."
                        } else {
                            "Скачанные файлы останутся в папке загрузки."
                        }, 15.0, c.muted, false));
                        egui::Frame::new()
                            .fill(c.inset)
                            .corner_radius(10)
                            .inner_margin(12)
                            .show(ui, |ui| {
                                ui.set_width((ui.available_width() - 24.0).max(0.0));
                                for (_, title) in targets.iter().take(5) {
                                    ui.add(egui::Label::new(label(title, 15.0, c.ink, true)).wrap());
                                }
                                if targets.len() > 5 {
                                    ui.label(format!("И ещё {}", targets.len() - 5));
                                }
                                if let Some(folder) = folder {
                                    ui.add(egui::Label::new(label(format!("Папка загрузки: {}", display_path(folder)), 13.0, c.muted, false)).wrap());
                                }
                            });
                        buttons(ui, if files { "Удалить файлы" } else { "Убрать" }, true, files)
                    }
                    Dialog::Tag { text, color, suggested, original, .. } => {
                        let valid = tags::render(ui, text, color, *suggested, &known_tags, original.as_deref());
                        buttons(ui, "Сохранить", valid, false)
                    }
                    }).inner;
                if close { ModalAction::Cancel } else { action }
            });
        let choosing_default = default_browse.is_some();
        if let Some((drive, folder)) = default_browse {
            self.pick(ctx, move || {
                Ok(rfd::FileDialog::new()
                    .set_title(format!("Папка загрузки для {}", drive.display()))
                    .set_directory(folder)
                    .pick_folder()
                    .map(|folder| Pick::DefaultFolder(drive, folder)))
            });
        }
        if browse {
            self.pick(ctx, || {
                Ok(rfd::FileDialog::new()
                    .set_title("Выберите папку загрузки")
                    .pick_folder()
                    .map(Pick::Folder))
            });
        }
        match window.inner {
            ModalAction::Submit => match &mut current {
                Dialog::Settings { settings, .. } => {
                    let _ = self
                        .commands
                        .send(Command::SetDownloadSettings(settings.clone()));
                }
                Dialog::Safety { id, options } => {
                    let _ = self.commands.send(Command::SetSafety(id.clone(), *options));
                }
                Dialog::Add(add) => {
                    if add.folder.is_none() && !add.prepare_quick(&download_settings) && add.quick {
                        self.dialogs.modal = Some(current);
                        return;
                    }
                    match add.command() {
                        Ok(command) => {
                            let _ = self.commands.send(command);
                        }
                        Err(error) => {
                            add.error = Some(error);
                            self.dialogs.modal = Some(current);
                        }
                    }
                }
                Dialog::Remove { targets, folder } => {
                    for (id, _) in targets.drain(..) {
                        let command = if folder.is_some() {
                            Command::RemoveFiles(id)
                        } else {
                            Command::Remove(id)
                        };
                        let _ = self.commands.send(command);
                    }
                }
                Dialog::Tag {
                    ids,
                    text,
                    color,
                    original,
                    ..
                } => {
                    let tag = text.trim();
                    let tag = (!tag.is_empty()).then(|| tag.to_owned());
                    let sent = self.commands.send(Command::SetTag(
                        std::mem::take(ids),
                        tag.clone(),
                        *color,
                    ));
                    if sent.is_ok() && original.is_some() && self.list.tag == *original {
                        self.list.tag = tag;
                    }
                }
            },
            ModalAction::Cancel => {}
            ModalAction::Keep
                if waiting || browse || choosing_default || !window.should_close() =>
            {
                self.dialogs.modal = Some(current)
            }
            ModalAction::Keep => {}
        }
        if self.dialogs.modal.is_none() {
            self.dialogs.layout = None;
            // These shapes were painted before submitting consumed any data.
            // The fading frame never executes widgets or commands again.
            self.dialogs.closing = closing::Closing::capture(ctx, &window.response);
            if self.dialogs.closing.is_some() {
                ctx.request_repaint();
            }
        }
    }
}

impl Add {
    fn new(source: Source) -> Self {
        Self {
            tag: tags::Selection::new(&Default::default()),
            safety: SafetyOptions::default(),
            source,
            folder: None,
            start: true,
            error: None,
            quick: false,
        }
    }

    // An empty/invalid pasted magnet still needs the regular input dialog.
    fn prepare_quick(&mut self, settings: &DownloadSettings) -> bool {
        let valid = match &self.source {
            Source::Torrent(..) => true,
            Source::Magnet { uri, .. } => Magnet::parse(uri.trim()).is_ok(),
        };
        self.quick = valid && settings.quick_enabled();
        if self.quick && settings.folders.len() == 1 {
            self.folder = settings.folders.values().next().cloned();
            return true;
        }
        false
    }

    fn command(&mut self) -> Result<Command, String> {
        let folder = self.folder.clone().ok_or("Выберите папку загрузки")?;
        match &mut self.source {
            Source::Torrent(bytes, _) => Ok(Command::AddTorrent(
                std::mem::take(bytes),
                folder,
                self.start,
                self.safety,
                self.tag.value(),
            )),
            Source::Magnet { uri, .. } => {
                Magnet::parse(uri.trim()).map_err(|error| format!("{error:#}"))?;
                Ok(Command::AddMagnet(
                    uri.trim().into(),
                    folder,
                    self.start,
                    self.safety,
                    self.tag.value(),
                ))
            }
        }
    }

    fn render(
        &mut self,
        ui: &mut egui::Ui,
        waiting: bool,
        browse: &mut bool,
        settings: &DownloadSettings,
        known_tags: &std::collections::BTreeMap<String, [u8; 3]>,
    ) -> ModalAction {
        let c = Palette::ui(ui);
        if self.quick {
            let name = match &self.source {
                Source::Torrent(_, meta) => meta.name.as_str(),
                Source::Magnet { name, .. } => name.as_deref().unwrap_or("Magnet-раздача"),
            };
            ui.add(egui::Label::new(label(name, 17.0, c.ink, true)).truncate())
                .on_hover_text(name);
            ui.label(label(
                "Загрузка начнётся сразу после выбора диска.",
                14.0,
                c.muted,
                false,
            ));
            ui.add_space(10.0);
            let mut selected = None;
            let gap = 16.0;
            let width = (ui.available_width() - gap) / 2.0;
            egui::Grid::new("quick-download-grid")
                .spacing(egui::vec2(gap, gap))
                .show(ui, |ui| {
                    for (index, (drive, folder)) in settings.folders.iter().enumerate() {
                        if controls::download_drive_button(
                            ui,
                            &display_path(drive),
                            &display_path(folder),
                            width,
                            !waiting,
                        )
                        .clicked()
                        {
                            selected = Some(folder.clone());
                        }
                        if index % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
            if let Some(folder) = selected {
                self.folder = Some(folder);
                return ModalAction::Submit;
            }
            if let Some(error) = &self.error {
                ui.colored_label(c.red, error);
            }
            dialog_divider(ui);
            return ui
                .allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 38.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        if ui
                            .add_enabled_ui(!waiting, |ui| {
                                controls::secondary_icon_button(
                                    ui,
                                    "Обычная загрузка",
                                    Icon::Download,
                                )
                            })
                            .inner
                            .clicked()
                        {
                            self.quick = false;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if action(ui, "Отмена", !waiting, false).clicked() {
                                ModalAction::Cancel
                            } else {
                                ModalAction::Keep
                            }
                        })
                        .inner
                    },
                )
                .inner;
        }
        let has_source = match &mut self.source {
            Source::Torrent(_, meta) => {
                ui.add(egui::Label::new(label(&meta.name, 15.0, c.ink, true)).truncate())
                    .on_hover_text_at_pointer(&meta.name);
                ui.label(label(size(meta.length), 13.0, c.muted, false));
                egui::ScrollArea::vertical()
                    .id_salt("torrent-preview-files")
                    .max_height(137.0)
                    .show_rows(ui, 19.0, meta.files().len(), |ui, range| {
                        for (path, len) in meta.files().skip(range.start).take(range.len()) {
                            let line = format!("{}  ·  {}", path.display(), size(len));
                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 19.0),
                                Sense::hover(),
                            );
                            paint_label(ui, rect, &line, 12.0, c.muted, false);
                            response.on_hover_text_at_pointer(line);
                        }
                    });
                true
            }
            Source::Magnet { uri, name } => {
                if dialog_field(
                    ui,
                    egui::TextEdit::singleline(uri)
                        .id(egui::Id::new(MAGNET))
                        .hint_text("magnet:?xt=urn:btih:…")
                        .char_limit(65536),
                )
                .changed()
                {
                    self.error = None;
                    *name = Magnet::parse(uri.trim()).ok().map(|magnet| magnet.name);
                }
                if let Some(name) = name {
                    ui.add(egui::Label::new(label(name.as_str(), 14.0, c.ink, true)).truncate());
                }
                ui.label(label(
                    "Название и файлы появятся после получения метаданных от пиров.",
                    12.0,
                    c.muted,
                    false,
                ));
                !uri.trim().is_empty()
            }
        };
        menus::divider(ui);
        if !settings.folders.is_empty() {
            ui.label(label("Папки по умолчанию", 13.0, c.muted, false));
            ui.horizontal_wrapped(|ui| {
                for (drive, folder) in &settings.folders {
                    if action(ui, &display_path(drive), !waiting, false)
                        .on_hover_text(display_path(folder))
                        .clicked()
                    {
                        self.folder = Some(folder.clone());
                        self.error = None;
                    }
                }
            });
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled_ui(!waiting, |ui| controls::folder_button(ui, "Выбрать папку…"))
                .inner
                .clicked()
            {
                *browse = true;
            }
            if let Some(path) = &self.folder {
                let path = display_path(path);
                ui.add(egui::Label::new(label(&path, 12.0, c.muted, false)).truncate())
                    .on_hover_text_at_pointer(path);
            }
        });
        self.tag.render(ui, known_tags);
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(label("Начать загрузку сразу", 15.0, c.ink, false)).truncate());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                controls::toggle(ui, &mut self.start, "Начать загрузку сразу");
            });
        });
        if let Some(error) = &self.error {
            ui.label(label(error, 12.0, c.red, false));
        }
        egui::CollapsingHeader::new("Настройки безопасности").show(ui, |ui| {
            safety_options(
                ui,
                &mut self.safety,
                matches!(self.source, Source::Magnet { .. }),
            );
        });
        if waiting {
            ModalAction::Keep
        } else {
            let quick = self.folder.is_none() && settings.quick_enabled();
            buttons(
                ui,
                if quick && settings.folders.len() > 1 {
                    "Выбрать диск"
                } else {
                    "Добавить"
                },
                has_source && (self.folder.is_some() || quick),
                false,
            )
        }
    }
}

fn safety_options(ui: &mut egui::Ui, options: &mut SafetyOptions, magnet: bool) {
    ui.checkbox(
        &mut options.allow_existing_files,
        "Использовать существующие файлы",
    );
    ui.label("При первом запуске несовпадающие части существующих файлов будут перезаписаны. Без разрешения загрузка остановится при конфликте.");
    ui.checkbox(
        &mut options.allow_local_network,
        "Разрешить исходящие подключения в локальную сеть",
    );
    if magnet {
        ui.checkbox(
            &mut options.public_magnet,
            "Это публичная magnet-раздача: разрешить DHT и прямые адреса пиров",
        );
        ui.label("Для приватных раздач оставьте выключенным и используйте ссылку с трекером или файл .torrent.");
    }
}

#[derive(PartialEq)]
enum ModalAction {
    Keep,
    Cancel,
    Submit,
}

fn dialog_frame(c: Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(c.surface)
        .stroke(egui::Stroke::new(
            1.0_f32,
            c.border.lerp_to_gamma(c.muted, 0.35),
        ))
        .corner_radius(22)
        .inner_margin(24)
        .shadow(egui::Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(58),
        })
}

fn dialog_header(ui: &mut egui::Ui, title: &str, enabled: bool) -> bool {
    let c = Palette::ui(ui);
    let mut close = false;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 38.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            close = controls::icon_button(ui, Icon::Close, "Закрыть", enabled, true).clicked();
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(label(title, 25.0, c.ink, true)).wrap());
            });
        },
    );
    close
}

fn dialog_divider(ui: &mut egui::Ui) {
    ui.add_space(12.0);
    menus::divider(ui);
    ui.add_space(4.0);
}

fn buttons(ui: &mut egui::Ui, submit: &str, enabled: bool, danger: bool) -> ModalAction {
    dialog_divider(ui);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 38.0),
        Layout::right_to_left(Align::Center),
        |ui| {
            let clicked = if danger {
                let c = Palette::ui(ui);
                controls::pointing(
                    ui.add_enabled(
                        enabled,
                        egui::Button::new(label(submit, 13.0, c.red, true))
                            .min_size(egui::vec2(0.0, 34.0))
                            .corner_radius(8),
                    ),
                )
                .clicked()
            } else {
                action(ui, submit, enabled, true).clicked()
            };
            let cancel = action(ui, "Отмена", true, false).clicked();
            if clicked {
                ModalAction::Submit
            } else if cancel {
                ModalAction::Cancel
            } else {
                ModalAction::Keep
            }
        },
    )
    .inner
}

fn dialog_field(ui: &mut egui::Ui, field: egui::TextEdit<'_>) -> egui::Response {
    let c = Palette::ui(ui);
    let width = ui.available_width();
    egui::Frame::new()
        .fill(c.inset)
        .stroke(egui::Stroke::new(1.0_f32, c.border))
        .corner_radius(11)
        .show(ui, |ui| {
            ui.add_sized(
                egui::vec2((width - 2.0).max(0.0), 40.0),
                field
                    .frame(false)
                    .margin(egui::Margin::symmetric(12, 8))
                    .font(super::font(15.0, false))
                    .vertical_align(Align::Center),
            )
        })
        .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    mod lifecycle;

    #[test]
    fn sidebar_context_menu_edits_all_torrents_with_the_label() {
        use eframe::App;
        let (mut app, mut commands) = crate::interface::tests::test_desktop();
        let color = [164, 112, 226];
        {
            let mut view = app.view.lock().unwrap();
            view.rows[0].tag = Some("Фильмы".into());
            view.rows[0].tag_color = Some(color);
            let mut second = view.rows[0].clone();
            second.id = "second".into();
            view.rows.push(second);
            let mut other = view.rows[0].clone();
            other.id = "other".into();
            other.tag = Some("Игры".into());
            view.rows.push(other);
        }
        app.list.clear();
        let ctx = egui::Context::default();
        crate::interface::configure(&ctx);
        let mut frame = eframe::Frame::_new_kittest();
        let mut time = 0.0;
        let mut render = |app: &mut Desktop, events| {
            time += 0.2;
            ctx.run(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1280.0, 812.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| app.update(ctx, &mut frame),
            )
        };
        let text_position = |output: &egui::FullOutput, caption: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == caption => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {caption}"))
        };
        let click = |pos, button| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        for _ in 0..4 {
            let _ = render(&mut app, vec![]);
        }
        let output = render(&mut app, vec![]);
        let tag = text_position(&output, "Фильмы");
        let _ = render(&mut app, click(tag, egui::PointerButton::Secondary));
        let output = render(&mut app, vec![]);
        assert!(
            app.list.tag.is_none(),
            "right-click must not change the filter"
        );
        let edit = text_position(&output, "Редактировать метку…");
        let _ = render(&mut app, click(edit, egui::PointerButton::Primary));
        assert!(
            matches!(&app.dialogs.modal, Some(Dialog::Tag { ids, original, text, color: actual, .. })
            if ids == &["test-torrent", "second"] && original.as_deref() == Some("Фильмы") && text == "Фильмы" && *actual == color)
        );
        app.list.tag = Some("Фильмы".into());
        for name in ["", "Игры"] {
            if let Some(Dialog::Tag { text, .. }) = &mut app.dialogs.modal {
                *text = name.into();
            }
            let output = render(&mut app, vec![]);
            let save = text_position(&output, "Сохранить");
            let _ = render(&mut app, click(save, egui::PointerButton::Primary));
            assert!(app.dialogs.active());
            assert!(commands.try_recv().is_err());
        }
        let changed_color = [40, 169, 177];
        if let Some(Dialog::Tag { text, color, .. }) = &mut app.dialogs.modal {
            *text = "Кино".into();
            *color = changed_color;
        }
        let _ = render(&mut app, vec![]);
        let output = render(&mut app, vec![]);
        let save = text_position(&output, "Сохранить");
        let _ = render(&mut app, click(save, egui::PointerButton::Primary));
        assert!(
            matches!(commands.try_recv().unwrap(), Command::SetTag(ids, Some(tag), color)
            if ids == ["test-torrent", "second"] && tag == "Кино" && color == changed_color)
        );
        assert_eq!(app.list.tag.as_deref(), Some("Кино"));
        let _ = render(&mut app, vec![]);
        assert!(!app.dialogs.active());
    }

    #[test]
    fn tag_dialog_is_compact_and_palette_click_is_saved() {
        let (mut app, mut commands) = crate::interface::tests::test_desktop();
        let ctx = egui::Context::default();
        crate::interface::configure(&ctx);
        let initial = crate::tag_color::COLORS[0].0;
        app.dialogs.modal = Some(Dialog::Tag {
            ids: vec!["test-torrent".into()],
            original: None,
            text: "Фильмы".into(),
            color: initial,
            suggested: initial,
        });
        let mut time = 0.0;
        let mut render = |app: &mut Desktop, events| {
            time += 0.2;
            ctx.run(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(930.0, 697.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| app.management_dialogs(ctx),
            )
        };
        for _ in 0..4 {
            let _ = render(&mut app, vec![]);
        }
        let rect = ctx.memory(|memory| {
            memory
                .area_rect(egui::Id::new("torrent-management"))
                .unwrap()
        });
        assert!(
            rect.height() < 380.0,
            "tag dialog has excess blank space: {rect:?}"
        );
        let output = render(&mut app, vec![]);
        let chosen = crate::tag_color::COLORS[2].0;
        let color = Color32::from_rgb(chosen[0], chosen[1], chosen[2]);
        let swatch = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(shape) if shape.fill == color => Some(shape.rect.center()),
                _ => None,
            })
            .expect("palette swatch");
        let click = |pos| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let output = render(&mut app, click(swatch));
        assert!(matches!(&app.dialogs.modal, Some(Dialog::Tag { color, .. }) if *color == chosen));
        let save = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Сохранить" => {
                    Some(text.pos + text.galley.size() / 2.0)
                }
                _ => None,
            })
            .expect("save button");
        let _ = render(&mut app, click(save));
        assert!(
            matches!(commands.try_recv().unwrap(), Command::SetTag(ids, Some(tag), color)
            if ids == ["test-torrent"] && tag == "Фильмы" && color == chosen)
        );
    }

    fn torrent() -> Add {
        let bytes =
            b"d4:infod6:lengthi0e4:name8:file.bin12:piece lengthi16384e6:pieces0:ee".to_vec();
        let meta = Metainfo::parse(&bytes).unwrap();
        Add::new(Source::Torrent(bytes, meta))
    }

    fn settings(count: usize, quick_download: bool) -> DownloadSettings {
        DownloadSettings {
            folders: (0..count)
                .map(|i| {
                    (
                        PathBuf::from(format!("disk-{i}")),
                        PathBuf::from(format!("downloads-{i}")),
                    )
                })
                .collect(),
            quick_download,
        }
    }

    #[test]
    fn single_configured_disk_starts_immediately_with_safe_defaults() {
        let mut add = torrent();
        assert!(add.prepare_quick(&settings(1, true)));
        match add.command().unwrap() {
            Command::AddTorrent(bytes, folder, start, safety, tag) => {
                assert!(tag.is_none());
                assert!(!bytes.is_empty());
                assert_eq!(folder, PathBuf::from("downloads-0"));
                assert!(start);
                assert!(
                    !safety.allow_existing_files
                        && !safety.allow_local_network
                        && !safety.public_magnet
                );
            }
            _ => panic!("expected torrent command"),
        }
    }

    #[test]
    fn multiple_configured_disks_require_selection_and_use_the_selected_folder() {
        let mut add = torrent();
        let settings = settings(2, true);
        assert!(!add.prepare_quick(&settings));
        assert!(add.quick);
        assert!(add.folder.is_none());
        assert!(add.command().is_err());
        add.folder = settings.folders.get(&PathBuf::from("disk-1")).cloned();
        assert!(
            matches!(add.command().unwrap(), Command::AddTorrent(_, folder, true, _, None) if folder == PathBuf::from("downloads-1"))
        );
    }

    #[test]
    fn disabled_or_unconfigured_quick_mode_keeps_regular_dialog() {
        for settings in [settings(0, true), settings(1, false), settings(2, false)] {
            let mut add = torrent();
            assert!(!add.prepare_quick(&settings));
            assert!(!add.quick);
            assert!(add.folder.is_none());
        }
    }

    #[test]
    fn valid_magnets_use_quick_mode_but_empty_or_invalid_input_does_not() {
        for uri in ["", "magnet:invalid"] {
            let mut add = Add::new(Source::Magnet {
                uri: uri.into(),
                name: None,
            });
            assert!(!add.prepare_quick(&settings(1, true)));
            assert!(!add.quick);
        }
        let uri = format!("magnet:?xt=urn:btih:{}", "a".repeat(40));
        let mut add = Add::new(Source::Magnet { uri, name: None });
        assert!(add.prepare_quick(&settings(1, true)));
        assert!(
            matches!(add.command().unwrap(), Command::AddMagnet(_, folder, true, _, None) if folder == PathBuf::from("downloads-0"))
        );
    }
}
