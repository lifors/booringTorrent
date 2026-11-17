use super::Desktop;
use crate::library::{Row, State, Theme};
use eframe::egui::{
    self, Color32, FontFamily, FontId, Frame, Margin, Rect, RichText, Sense, Stroke, UiBuilder,
    pos2, vec2,
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use torrent_engine::Phase;

mod appearance;
mod controls;
#[cfg(windows)]
mod default_app;
mod details;
mod dialogs;
#[cfg(windows)]
pub(crate) use default_app::DefaultAppPrompt;
mod list;
mod menus;
mod metrics;
mod motion;
mod shell;
mod table;
pub(crate) use details::DetailTab;
pub(super) use dialogs::Dialogs;
pub(super) use list::TorrentList;
pub(super) use metrics::DiskSpace;
use metrics::Metrics;

const GUTTER: i8 = 12;
const GAP: f32 = 12.0;
const RADIUS: u8 = 12;
const WORKSPACE_TOP: i8 = 8;
const WORKSPACE_BOTTOM: i8 = 14;
const WORKSPACE_RADIUS: u8 = 10;
const DEFAULT_DIVIDER_POSITION: f32 = 0.68;

#[derive(Clone, Copy)]
struct Palette {
    background: Color32,
    sidebar: Color32,
    sidebar_end: Color32,
    surface: Color32,
    surface_top: Color32,
    inset: Color32,
    ink: Color32,
    muted: Color32,
    border: Color32,
    tint: Color32,
    accent: Color32,
    mint: Color32,
    green: Color32,
    violet: Color32,
    blue: Color32,
    red: Color32,
    rose: Color32,
    amber: Color32,
}

impl Palette {
    fn new(theme: egui::Theme) -> Self {
        match theme {
            egui::Theme::Light => Self {
                background: Color32::from_rgb(253, 253, 255),
                sidebar: Color32::from_rgb(241, 243, 248),
                sidebar_end: Color32::from_rgb(241, 243, 248),
                surface: Color32::from_rgb(255, 255, 255),
                surface_top: Color32::from_rgb(255, 255, 255),
                inset: Color32::from_rgb(243, 244, 248),
                ink: Color32::from_rgb(20, 22, 27),
                muted: Color32::from_rgb(72, 78, 94),
                border: Color32::from_rgb(229, 231, 237),
                tint: Color32::from_rgb(236, 239, 245),
                accent: Color32::from_rgb(0, 112, 245),
                mint: Color32::from_rgb(225, 236, 255),
                green: Color32::from_rgb(34, 197, 55),
                violet: Color32::from_rgb(129, 84, 207),
                blue: Color32::from_rgb(0, 112, 245),
                red: Color32::from_rgb(198, 50, 60),
                rose: Color32::from_rgb(255, 240, 241),
                amber: Color32::from_rgb(149, 96, 0),
            },
            egui::Theme::Dark => Self {
                background: Color32::from_rgb(24, 25, 29),
                sidebar: Color32::from_rgb(32, 33, 38),
                sidebar_end: Color32::from_rgb(32, 33, 38),
                surface: Color32::from_rgb(32, 33, 38),
                surface_top: Color32::from_rgb(32, 33, 38),
                inset: Color32::from_rgb(43, 45, 51),
                ink: Color32::from_rgb(241, 242, 245),
                muted: Color32::from_rgb(166, 170, 181),
                border: Color32::from_rgb(50, 52, 59),
                tint: Color32::from_rgb(43, 46, 54),
                accent: Color32::from_rgb(54, 140, 255),
                mint: Color32::from_rgb(37, 52, 73),
                green: Color32::from_rgb(101, 221, 136),
                violet: Color32::from_rgb(183, 138, 243),
                blue: Color32::from_rgb(54, 140, 255),
                red: Color32::from_rgb(255, 122, 128),
                rose: Color32::from_rgb(60, 38, 45),
                amber: Color32::from_rgb(227, 184, 99),
            },
        }
    }

    fn ui(ui: &egui::Ui) -> Self {
        Self::new(if ui.visuals().dark_mode {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        })
    }
}
const SEMIBOLD: &str = "Semibold";

fn card(colors: Palette) -> Frame {
    Frame::new()
        .fill(colors.surface)
        .stroke(Stroke::new(1.0_f32, colors.border))
        .corner_radius(RADIUS)
}

fn wash(ui: &egui::Ui, rect: Rect, radius: u8, top: Color32, bottom: Color32, border: Color32) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 || !ui.is_rect_visible(rect) {
        return;
    }
    let mut mesh = egui::Mesh::default();
    let color =
        |y: f32| top.lerp_to_gamma(bottom, ((y - rect.top()) / rect.height()).clamp(0.0, 1.0));
    let r = f32::from(radius)
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0);
    if r == 0.0 {
        for point in [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ] {
            mesh.colored_vertex(point, color(point.y));
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
    } else {
        const CORNER_STEPS: u32 = 10;
        let start = [
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
            rect.left_top(),
        ];
        let offsets = [vec2(-r, r), vec2(-r, -r), vec2(r, -r), vec2(r, r)];
        let quarter = std::f32::consts::FRAC_PI_2;
        let feather = (0.5 / ui.pixels_per_point()).min(r / 2.0);
        mesh.colored_vertex(rect.center(), color(rect.center().y));
        for (i, (corner, offset)) in start.into_iter().zip(offsets).enumerate() {
            for sample in 0..=CORNER_STEPS {
                let angle = (i as f32 - 1.0 + sample as f32 / CORNER_STEPS as f32) * quarter;
                let direction = vec2(angle.cos(), angle.sin());
                let inner = corner + offset + (r - feather) * direction;
                let outer = corner + offset + (r + feather) * direction;
                mesh.colored_vertex(inner, color(inner.y));
                mesh.colored_vertex(outer, Color32::TRANSPARENT);
            }
        }
        let points = 4 * (CORNER_STEPS + 1);
        for i in 0..points {
            let inner = 1 + i * 2;
            let next = 1 + ((i + 1) % points) * 2;
            mesh.add_triangle(0, inner, next);
            mesh.add_triangle(inner, inner + 1, next);
            mesh.add_triangle(next, inner + 1, next + 1);
        }
    }
    ui.painter().add(mesh);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, border),
        egui::StrokeKind::Inside,
    );
}

fn font(size: f32, semibold: bool) -> FontId {
    let family = if semibold {
        FontFamily::Name(SEMIBOLD.into())
    } else {
        FontFamily::Proportional
    };
    FontId::new(size, family)
}

fn label(text: impl Into<String>, size: f32, color: Color32, semibold: bool) -> RichText {
    RichText::new(text).font(font(size, semibold)).color(color)
}

fn action(ui: &mut egui::Ui, text: &str, enabled: bool, primary: bool) -> egui::Response {
    let colors = Palette::ui(ui);
    ui.add_enabled_ui(enabled, |ui| {
        let ink = if primary { Color32::WHITE } else { colors.ink };
        let text_galley = ui
            .painter()
            .layout_no_wrap(text.into(), font(16.0, primary), ink);
        let (hit, response) =
            ui.allocate_exact_size(vec2(text_galley.size().x + 26.0, 38.0), Sense::click());
        let feedback = motion::feedback(ui, &response, false);
        let rect = hit.shrink(feedback.press * 0.6);
        let (fill, border) = if primary {
            (
                feedback.color(
                    colors.accent,
                    colors.accent.lerp_to_gamma(Color32::WHITE, 0.10),
                    colors.accent.lerp_to_gamma(Color32::BLACK, 0.12),
                ),
                Color32::TRANSPARENT,
            )
        } else {
            (
                feedback.color(colors.surface, colors.tint, colors.mint),
                colors.border,
            )
        };
        ui.painter().rect_filled(rect, 9, fill);
        ui.painter().rect_stroke(
            rect,
            9,
            Stroke::new(1.0_f32, border),
            egui::StrokeKind::Inside,
        );
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(2.0),
                7,
                Stroke::new(1.0_f32, if primary { ink } else { colors.accent }),
                egui::StrokeKind::Inside,
            );
        }
        let origin = rect.center() - text_galley.mesh_bounds.center().to_vec2();
        ui.painter().galley(origin, text_galley, ink);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text));
        controls::pointing(response)
    })
    .inner
}

fn draw_badge(ui: &egui::Ui, rect: Rect, fill: Color32, ink: Color32) {
    ui.painter().rect_filled(rect, 11.0, fill);
    let center = rect.center();
    let stroke = Stroke::new(2.0_f32, ink);
    let tip = center + vec2(0.0, 4.0);
    ui.painter()
        .line_segment([center - vec2(0.0, 9.0), tip], stroke);
    ui.painter()
        .line_segment([center + vec2(-5.5, -1.5), tip], stroke);
    ui.painter()
        .line_segment([tip, center + vec2(5.5, -1.5)], stroke);
    ui.painter()
        .line_segment([center + vec2(-8.0, 9.0), center + vec2(8.0, 9.0)], stroke);
}

fn file_icon(ui: &egui::Ui, rect: Rect, folder: bool) {
    let c = Palette::ui(ui);
    let painter = ui.painter();
    if folder {
        let body = Rect::from_min_max(rect.min + vec2(0.0, 7.0), rect.max - vec2(0.0, 3.0));
        painter.rect_filled(
            Rect::from_min_size(rect.min + vec2(1.0, 3.0), vec2(13.0, 11.0)),
            3,
            c.blue,
        );
        wash(
            ui,
            body,
            4,
            c.blue.lerp_to_gamma(Color32::WHITE, 0.58),
            c.blue.lerp_to_gamma(Color32::WHITE, 0.44),
            c.blue.lerp_to_gamma(Color32::WHITE, 0.20),
        );
    } else {
        let paper = rect.shrink2(vec2(3.0, 1.0));
        let fold = 8.0;
        painter.add(egui::Shape::convex_polygon(
            vec![
                paper.left_top(),
                paper.right_top() + vec2(-fold, 0.0),
                paper.right_top() + vec2(0.0, fold),
                paper.right_bottom(),
                paper.left_bottom(),
            ],
            c.tint,
            Stroke::new(1.0_f32, c.muted.gamma_multiply(0.6)),
        ));
        painter.line(
            vec![
                paper.right_top() + vec2(-fold, 0.0),
                paper.right_top() + vec2(-fold, fold),
                paper.right_top() + vec2(0.0, fold),
            ],
            Stroke::new(1.0_f32, c.muted.gamma_multiply(0.6)),
        );
        let center = paper.center() + vec2(0.0, 5.0);
        painter.circle_filled(center, 6.0, c.muted.gamma_multiply(0.55));
        painter.circle_filled(center, 1.7, c.surface);
    }
}

fn paint_label(ui: &egui::Ui, rect: Rect, value: &str, size: f32, color: Color32, semibold: bool) {
    let mut text =
        egui::text::LayoutJob::simple(value.to_owned(), font(size, semibold), color, rect.width());
    text.wrap.max_rows = 1;
    text.wrap.break_anywhere = true;
    let galley = ui.painter().layout_job(text);
    let pos = pos2(rect.left(), rect.center().y - galley.mesh_bounds.center().y);
    ui.painter()
        .with_clip_rect(ui.clip_rect().intersect(rect))
        .galley(pos, galley, color);
}

fn status(row: &Row, colors: Palette) -> (&'static str, Color32, Color32) {
    match row.state {
        State::Paused => ("На паузе", colors.tint, colors.muted),
        State::Pausing => ("Остановка", colors.tint, colors.muted),
        State::Removing => ("Удаление", colors.tint, colors.muted),
        State::Failed => ("Ошибка", colors.rose, colors.red),
        State::Running => match row.progress.phase {
            Phase::Queued => ("В очереди", colors.tint, colors.muted),
            Phase::Metadata => ("Метаданные", colors.tint, colors.muted),
            Phase::Checking => ("Проверка", colors.tint, colors.blue),
            Phase::Waiting => ("Ожидание пиров", colors.tint, colors.muted),
            Phase::WaitingData => ("Ожидание данных", colors.tint, colors.muted),
            Phase::Downloading => ("Загружается", colors.mint, colors.accent),
            Phase::Seeding => ("Раздаётся", colors.mint, colors.green),
        },
    }
}

fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    let Some(tail) = text.strip_prefix(r"\\?\") else {
        return text.into_owned();
    };
    if let Some(network) = tail.strip_prefix(r"UNC\") {
        return format!(r"\\{network}");
    }
    if matches!(
        tail.as_bytes(),
        [b'A'..=b'Z' | b'a'..=b'z', b':', b'\\', ..]
    ) {
        return tail.to_owned();
    }
    text.into_owned()
}

fn is_torrent_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("torrent"))
}

fn rate(bytes: u64) -> String {
    format!("{}/с", size(bytes))
}

fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
    let mut unit = 0;
    let mut amount = bytes as f64;
    while amount >= 1024.0 && unit + 1 < UNITS.len() {
        amount /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} Б")
    } else {
        format!("{amount:.1} {}", UNITS[unit]).replace('.', ",")
    }
}

pub(super) fn configure(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let semibold = FontFamily::Name(SEMIBOLD.into());
    fonts.families.insert(
        semibold.clone(),
        fonts.families[&FontFamily::Proportional].clone(),
    );
    if let Some(root) = std::env::var_os("SystemRoot") {
        let folder = PathBuf::from(root).join("Fonts");
        for (family, name) in [
            (FontFamily::Proportional, "segoeui"),
            (semibold, "segoeuib"),
        ] {
            if let Ok(data) = std::fs::read(folder.join(format!("{name}.ttf"))) {
                fonts
                    .font_data
                    .insert(name.into(), egui::FontData::from_owned(data).into());
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .insert(0, name.into());
            }
        }
        // Segoe UI's text faces omit several standard control symbols.
        // Use Windows' symbol face as a fallback for every UI font weight.
        if let Ok(data) = std::fs::read(folder.join("seguisym.ttf")) {
            fonts
                .font_data
                .insert("symbols".into(), egui::FontData::from_owned(data).into());
            for family in fonts.families.values_mut() {
                family.push("symbols".into());
            }
        }
    }
    ctx.set_fonts(fonts);

    let animation_time = motion::animation_time();
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let colors = Palette::new(theme);
        let mut style = theme.default_style();
        style.animation_time = animation_time;
        let visuals = &mut style.visuals;
        visuals.override_text_color = Some(colors.ink);
        visuals.panel_fill = colors.background;
        visuals.window_fill = colors.surface;
        visuals.window_stroke = Stroke::new(1.0_f32, colors.border);
        visuals.selection.bg_fill = colors.mint;
        visuals.selection.stroke = Stroke::new(1.0_f32, colors.accent);
        visuals.extreme_bg_color = colors.background;
        visuals.faint_bg_color = colors.tint;
        visuals.widgets.inactive.weak_bg_fill = colors.surface;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, colors.border);
        visuals.widgets.hovered.weak_bg_fill = colors.tint;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, colors.muted.gamma_multiply(0.55));
        visuals.widgets.active.weak_bg_fill = colors.mint;
        visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, colors.accent);
        visuals.widgets.hovered.expansion = 0.0;
        visuals.widgets.active.expansion = 0.0;
        style.interaction.selectable_labels = false;
        style.spacing.button_padding = vec2(13.0, 7.0);
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.scroll = egui::style::ScrollStyle::solid();
        style.spacing.scroll.bar_inner_margin = 8.0;
        ctx.set_style_of(theme, style);
    }
    apply_theme(ctx, Theme::Automatic);
}

fn apply_theme(ctx: &egui::Context, theme: Theme) {
    use egui::{SystemTheme, ThemePreference, ViewportCommand};

    let (preference, window_theme) = match theme {
        Theme::Automatic => (ThemePreference::System, SystemTheme::SystemDefault),
        Theme::Light => (ThemePreference::Light, SystemTheme::Light),
        Theme::Dark => (ThemePreference::Dark, SystemTheme::Dark),
    };
    ctx.set_theme(preference);
    ctx.send_viewport_cmd(ViewportCommand::SetTheme(window_theme));
}

impl eframe::App for Desktop {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(windows)]
        if ctx.input(|input| input.viewport().close_requested()) {
            let hidden_or_exiting = if let Some(tray) = &self.tray {
                tray.close(ctx)
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                false
            };
            if !hidden_or_exiting {
                self.view.lock().unwrap().notice =
                    Some("Не удалось скрыть окно в трей. Загрузки продолжаются.".into());
            }
        }
        let (rows, notice, ready, theme, speeds) = {
            let view = self.view.lock().unwrap();
            (
                view.rows.clone(),
                view.notice.clone(),
                view.ready,
                view.theme,
                view.speeds.clone(),
            )
        };
        if self.theme != theme {
            self.theme = theme;
            apply_theme(ctx, theme);
        }
        let colors = Palette::new(ctx.theme());
        appearance::backdrop(ctx, colors);
        self.list.retain(&rows);
        self.poll_picker(ctx);
        let dropped_files = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
        if !dropped_files.is_empty() {
            let mut pending = self.pending_files.lock().unwrap();
            pending.extend(dropped_files.into_iter().filter_map(|file| {
                let path = file.path?;
                is_torrent_path(&path).then_some(crate::open_request::OpenRequest::Torrent(path))
            }));
        }
        if ready && self.can_add() {
            let path = self.pending_files.lock().unwrap().pop_front();
            if let Some(path) = path {
                match path {
                    crate::open_request::OpenRequest::Torrent(path) => {
                        self.open_torrent_path(ctx, path)
                    }
                    crate::open_request::OpenRequest::Magnet(uri) => self.open_magnet_uri(ctx, uri),
                }
            }
        }
        self.shortcuts(ctx, ready, &rows);
        #[cfg(windows)]
        shell::title_bar(ctx, !self.dialogs.active());
        let metrics = Metrics::new(&rows);
        self.disk_space.refresh();
        self.sidebar(ctx, ready, &metrics, &rows);
        shell::status_bar(ctx, ready, &metrics);
        egui::CentralPanel::default()
            .frame(Frame::new().fill(colors.sidebar).inner_margin(Margin {
                left: GUTTER,
                right: GUTTER,
                top: WORKSPACE_TOP,
                bottom: WORKSPACE_BOTTOM,
            }))
            .show(ctx, |ui| {
                let background = ui.painter().add(egui::Shape::Noop);
                let content = ui.max_rect();
                let panel = Rect::from_min_max(
                    content.min - vec2(f32::from(GUTTER), f32::from(WORKSPACE_TOP)),
                    content.max + vec2(f32::from(GUTTER), f32::from(WORKSPACE_BOTTOM)),
                );
                let query = self.search.trim().to_lowercase();
                let visible = self.list.rows(&rows, &query);
                self.toolbar(ui, visible.len());
                ui.add_space(6.0);
                self.transfer_summary(ui, &metrics, &speeds, &visible);
                if let Some(message) = notice {
                    ui.add_space(6.0);
                    card(colors)
                        .fill(colors.rose)
                        .inner_margin(Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if controls::pointing(ui.button("Скрыть")).clicked() {
                                    self.view.lock().unwrap().notice = None;
                                }
                                ui.add(
                                    egui::Label::new(label(&message, 13.0, colors.red, false))
                                        .truncate(),
                                )
                                .on_hover_text_at_pointer(message);
                            });
                        });
                }
                ui.add_space(4.0);
                let bottom = self.workspace(ui, &visible, ready, !query.is_empty());
                let upper = Rect::from_min_max(panel.min, pos2(panel.right(), bottom));
                ui.painter().set(
                    background,
                    egui::epaint::RectShape::filled(upper, WORKSPACE_RADIUS, colors.background),
                );
            });
        self.management_dialogs(ctx);
        #[cfg(windows)]
        self.default_app.show(ctx, self.dialogs.active());
        appearance::torrent_drop_overlay(ctx, colors);
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

impl Desktop {
    fn workspace(&mut self, ui: &mut egui::Ui, rows: &[&Row], ready: bool, searching: bool) -> f32 {
        let c = Palette::ui(ui);
        let mut selected = rows.iter().copied().filter(|row| self.list.contains(row));
        let first = selected.next();
        let selected_count = first.is_some() as usize + selected.count();
        let detail_row = first.filter(|_| selected_count == 1);
        if selected_count > 1 {
            ui.horizontal(|ui| {
                ui.label(label(
                    format!("Выбрано {selected_count}"),
                    13.0,
                    c.accent,
                    true,
                ));
                let targets: Vec<_> = rows
                    .iter()
                    .copied()
                    .filter(|row| self.list.contains(row))
                    .collect();
                let menu = action(ui, "Действия с выбранными ▾", true, false);
                menus::show(egui::Popup::menu(&menu), 306.0, |ui| {
                    self.context_actions(ui, &targets);
                });
                if action(ui, "Снять выделение", true, false).clicked() {
                    self.list.clear();
                }
            });
            ui.add_space(6.0);
        }
        let available = ui.available_size();
        let (area, _) = ui.allocate_exact_size(available, Sense::hover());
        let mut table = area;
        if detail_row.is_some() {
            let split = GAP + 2.0;
            let usable = (area.height() - split).max(0.0);
            let minimum = match self.list.presentation {
                list::Presentation::Table => 99.0_f32,
                list::Presentation::Cards => 128.0_f32,
            };
            let table_min = minimum.min(usable * 0.28);
            let detail_max = usable - table_min;
            let detail_min = 126.0_f32.min(detail_max);
            let screen = ui.ctx().screen_rect();
            let detail_height = self
                .details_fraction
                .map_or_else(
                    || area.bottom() - (screen.top() + screen.height() * DEFAULT_DIVIDER_POSITION),
                    |fraction| usable * fraction,
                )
                .clamp(detail_min, detail_max);
            table.max.y = area.bottom() - split - detail_height;
            let separator = Rect::from_min_max(
                table.left_bottom(),
                pos2(area.right(), table.bottom() + split),
            );
            let handle = ui
                .interact(separator, ui.id().with("details-divider"), Sense::drag())
                .on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical)
                .on_hover_text_at_pointer("Перетащите, чтобы изменить высоту подробностей");
            if !self.dialogs.active() {
                let movement = divider_motion(ui, &handle);
                if movement != 0.0 && usable > 0.0 {
                    let height = (detail_height - movement).clamp(detail_min, detail_max);
                    self.details_fraction = Some(height / usable);
                    ui.ctx().request_repaint();
                }
            }
            let grip_center = separator.center();
            let grip_ink = if handle.hovered() || handle.dragged() {
                c.accent
            } else {
                c.muted.gamma_multiply(0.55)
            };
            for offset in [-1.5, 1.5] {
                ui.painter().rect_filled(
                    Rect::from_center_size(grip_center + vec2(0.0, offset), vec2(27.0, 1.0)),
                    1,
                    grip_ink,
                );
            }
        }

        let mut list = ui.new_child(
            UiBuilder::new()
                .id_salt("task-table")
                .max_rect(table.shrink(1.0)),
        );
        list.set_clip_rect(ui.clip_rect().intersect(table.shrink(1.0)));
        match self.list.presentation {
            list::Presentation::Table => self.tasks(&mut list, rows, ready, searching),
            list::Presentation::Cards => self.cards(&mut list, rows, ready, searching),
        }

        if let Some(row) = detail_row {
            let upper_edge = table.bottom();
            let panel = Rect::from_min_max(
                pos2(area.left() - f32::from(GUTTER), table.bottom() + GAP + 2.0),
                area.max + vec2(f32::from(GUTTER), f32::from(WORKSPACE_BOTTOM)),
            );
            ui.painter()
                .rect_filled(panel, WORKSPACE_RADIUS, c.background);
            let content = panel.shrink2(vec2(18.0, 12.0));
            let mut detail =
                ui.new_child(UiBuilder::new().id_salt("task-details").max_rect(content));
            detail.set_clip_rect(content.intersect(ui.ctx().screen_rect()));
            self.inspect_files(row);
            self.detail_panel(&mut detail, row);
            upper_edge
        } else {
            area.bottom() + f32::from(WORKSPACE_BOTTOM)
        }
    }
}

fn divider_motion(ui: &egui::Ui, handle: &egui::Response) -> f32 {
    if handle.dragged() {
        return handle.drag_delta().y;
    }
    ui.input(|input| {
        if handle.drag_stopped() && input.pointer.button_released(egui::PointerButton::Primary) {
            return input.pointer.delta().y;
        }
        // egui does not register a drag when the press and release arrive in the same frame.
        let mut origin = None;
        for event in &input.events {
            if let egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                ..
            } = event
            {
                if *pressed {
                    origin = handle.rect.contains(*pos).then_some(pos.y);
                } else if let Some(y) = origin {
                    return pos.y - y;
                }
            }
        }
        0.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::library::{Command, View};
    use eframe::App;
    use std::sync::{Arc, Mutex};
    use tokio::sync::mpsc::UnboundedReceiver;
    use torrent_engine::{FileProgress, Journal, Progress};

    pub(super) fn test_desktop() -> (Desktop, UnboundedReceiver<Command>) {
        let row = Row {
            safety: crate::library::SafetyOptions::default(),
            id: "test-torrent".into(),
            folder: PathBuf::new(),
            progress: Progress::new("Тестовая раздача"),
            state: State::Running,
            error: String::new(),
            journal: Journal::default(),
            inspecting_files: false,
            files_note: None,
            tag: None,
            tag_color: None,
            magnet: None,
            metainfo_known: false,
            added_at: None,
            speeds: Default::default(),
        };
        let mut list = TorrentList::default();
        list.select(&[&row], 0, false, false);
        let (commands, receiver) = tokio::sync::mpsc::unbounded_channel();
        let app = Desktop {
            pending_files: Default::default(),
            #[cfg(windows)]
            _launch_window: None,
            #[cfg(windows)]
            default_app: DefaultAppPrompt::default(),
            commands,
            list,
            view: Arc::new(Mutex::new(View {
                rows: vec![row],
                ready: true,
                theme: Theme::Dark,
                ..View::default()
            })),
            dialogs: Dialogs::default(),
            search: String::new(),
            details_fraction: None,
            detail_tab: DetailTab::Info,
            sidebar_collapsed: false,
            disk_space: DiskSpace::default(),
            theme: Theme::Dark,
            #[cfg(windows)]
            tray: None,
        };
        (app, receiver)
    }

    #[cfg(windows)]
    #[test]
    fn close_without_a_tray_keeps_window_and_downloads_running() {
        let (mut app, mut commands) = test_desktop();
        let ctx = egui::Context::default();
        configure(&ctx);
        let mut frame = eframe::Frame::_new_kittest();
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 812.0))),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let output = ctx.run(input, |ctx| app.update(ctx, &mut frame));
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::CancelClose)
        );
        assert!(
            commands.try_recv().is_err(),
            "closing must not stop downloads"
        );
        assert!(
            app.view
                .lock()
                .unwrap()
                .notice
                .as_ref()
                .unwrap()
                .contains("Не удалось")
        );
    }

    #[test]
    fn dropped_torrents_wait_for_readiness_and_open_standard_dialogs_in_order() {
        use crate::open_request::OpenRequest;

        let folder = tempfile::tempdir().unwrap();
        let first = folder.path().join("Первый.TORRENT");
        let second = folder.path().join("Второй.torrent");
        let torrent = b"d4:infod6:lengthi0e4:name8:file.bin12:piece lengthi16384e6:pieces0:ee";
        std::fs::write(&first, torrent).unwrap();
        std::fs::write(&second, torrent).unwrap();
        let (mut app, mut commands) = test_desktop();
        app.view.lock().unwrap().ready = false;
        let ctx = egui::Context::default();
        configure(&ctx);
        let mut frame = eframe::Frame::_new_kittest();
        let mut render = |app: &mut Desktop, dropped_files| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 768.0))),
                    dropped_files,
                    ..Default::default()
                },
                |ctx| app.update(ctx, &mut frame),
            )
        };
        let dropped = |path| egui::DroppedFile {
            path: Some(path),
            ..Default::default()
        };
        let _ = render(
            &mut app,
            vec![
                dropped(first.clone()),
                dropped(folder.path().join("notes.txt")),
                egui::DroppedFile::default(),
                dropped(second.clone()),
            ],
        );
        assert!(!app.dialogs.active());
        assert_eq!(
            *app.pending_files.lock().unwrap(),
            std::collections::VecDeque::from([
                OpenRequest::Torrent(first),
                OpenRequest::Torrent(second.clone()),
            ])
        );

        app.view.lock().unwrap().ready = true;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let output = render(&mut app, vec![]);
            if output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Добавить торрент")
            }) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "add dialog did not open"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let third = folder.path().join("Третий.torrent");
        let _ = render(&mut app, vec![dropped(third.clone())]);
        assert_eq!(
            *app.pending_files.lock().unwrap(),
            std::collections::VecDeque::from([
                OpenRequest::Torrent(second),
                OpenRequest::Torrent(third.clone()),
            ])
        );
        assert!(
            commands.try_recv().is_err(),
            "dropping must not start a download"
        );

        app.dialogs = Dialogs::default();
        let _ = render(&mut app, vec![]);
        assert!(app.dialogs.active());
        assert_eq!(
            *app.pending_files.lock().unwrap(),
            std::collections::VecDeque::from([OpenRequest::Torrent(third)])
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let output = render(&mut app, vec![]);
            if output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Добавить торрент")
            }) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "second add dialog did not open"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn opened_torrents_follow_quick_download_settings_and_disk_click_starts_download() {
        for (count, quick) in [(0, true), (1, true), (2, true), (1, false)] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("test.torrent");
            std::fs::write(
                &path,
                b"d4:infod6:lengthi0e4:name8:file.bin12:piece lengthi16384e6:pieces0:ee",
            )
            .unwrap();
            let (mut app, mut commands) = test_desktop();
            app.view.lock().unwrap().download_settings =
                crate::download_settings::DownloadSettings {
                    folders: (0..count)
                        .map(|i| {
                            (
                                PathBuf::from(format!("disk-{i}")),
                                root.path().join(format!("downloads-{i}")),
                            )
                        })
                        .collect(),
                    quick_download: quick,
                };
            let ctx = egui::Context::default();
            configure(&ctx);
            app.open_torrent_path(&ctx, path);
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut frame = eframe::Frame::_new_kittest();
            let mut render = |app: &mut Desktop, events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(640.0, 420.0))),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.update(ctx, &mut frame),
                )
            };
            loop {
                let output = render(&mut app, vec![]);
                if quick && count == 1 {
                    if let Ok(command) = commands.try_recv() {
                        assert!(
                            matches!(command, Command::AddTorrent(_, folder, true, _, None) if folder == root.path().join("downloads-0"))
                        );
                        assert!(!app.dialogs.active());
                        break;
                    }
                } else {
                    let heading = if quick && count > 1 {
                        "Выберите диск"
                    } else {
                        "Добавить торрент"
                    };
                    if output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == heading)) {
                        assert!(commands.try_recv().is_err());
                        if quick && count > 1 {
                            let _ = render(&mut app, vec![]);
                            let output = render(&mut app, vec![]);
                            let pos = output.shapes.iter().find_map(|shape| match &shape.shape {
                                egui::Shape::Text(text) if text.galley.text() == "disk-1" => Some(text.visual_bounding_rect().center()),
                                _ => None,
                            }).expect("configured disk is visible");
                            let click = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
                            let _ = render(&mut app, vec![egui::Event::PointerMoved(pos), click(true)]);
                            let _ = render(&mut app, vec![click(false)]);
                            assert!(matches!(commands.try_recv().unwrap(), Command::AddTorrent(_, folder, true, _, None) if folder == root.path().join("downloads-1")));
                            // The closed modal blocks input until its fade-out ends.
                            for _ in 0..20 { let _ = render(&mut app, vec![]); }
                            assert!(!app.dialogs.active());
                        }
                        break;
                    }
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "opening torrent did not complete"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn files_in_subfolders_are_visible_without_expanding_a_folder() {
        let (mut app, _commands) = test_desktop();
        app.detail_tab = DetailTab::Files;
        app.view.lock().unwrap().rows[0].progress.files = Arc::from(
            ["collection/video/film.mkv", "collection/subtitles/film.srt"].map(|path| {
                FileProgress {
                    path: Arc::from(std::path::Path::new(path)),
                    total: 1024,
                    verified: 512,
                    active_pieces: 0,
                    pieces: 2,
                    verified_pieces: 1,
                    down_rate: 0,
                }
            }),
        );
        let ctx = egui::Context::default();
        configure(&ctx);
        let mut frame = eframe::Frame::_new_kittest();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 1080.0))),
            ..Default::default()
        };
        let _ = ctx.run(input.clone(), |ctx| app.update(ctx, &mut frame));
        let output = ctx.run(input, |ctx| app.update(ctx, &mut frame));
        let labels: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|item| {
                let egui::Shape::Text(text) = &item.shape else {
                    return None;
                };
                item.clip_rect
                    .contains_rect(text.visual_bounding_rect())
                    .then(|| text.galley.text())
            })
            .collect();
        assert!(labels.contains(&"film.mkv"));
        assert!(labels.contains(&"film.srt"));
        assert!(!labels.contains(&"collection"));
    }

    #[test]
    fn divider_accepts_a_quick_drag() {
        let ctx = egui::Context::default();
        let divider = Rect::from_min_max(pos2(0.0, 100.0), pos2(400.0, 114.0));
        let press = |y, pressed| egui::Event::PointerButton {
            pos: pos2(200.0, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let input = egui::RawInput {
            events: vec![press(106.0, true), press(162.0, false)],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let handle = ui.interact(divider, egui::Id::new("divider-test"), Sense::drag());
                assert_eq!(divider_motion(ui, &handle), 56.0);
            });
        });
    }

    #[test]
    fn main_controls_fit_at_supported_window_sizes_and_scales() {
        for (width, height) in [
            (1920.0, 1080.0),
            (1366.0, 768.0),
            (1280.0, 768.0),
            (1000.0, 650.0),
            (640.0, 420.0),
        ] {
            for scale in [1.0, 1.25, 1.5] {
                if width / scale < 640.0 || height / scale < 420.0 {
                    continue;
                }
                for theme in [Theme::Light, Theme::Dark] {
                    let (mut app, _receiver) = test_desktop();
                    app.view.lock().unwrap().theme = theme;
                    let ctx = egui::Context::default();
                    configure(&ctx);
                    apply_theme(&ctx, theme);
                    let screen =
                        Rect::from_min_size(pos2(0.0, 0.0), vec2(width / scale, height / scale));
                    let mut input = egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    };
                    let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
                    viewport.native_pixels_per_point = Some(scale);
                    let mut frame = eframe::Frame::_new_kittest();
                    let _ = ctx.run(input.clone(), |ctx| app.update(ctx, &mut frame));
                    let output = ctx.run(input, |ctx| app.update(ctx, &mut frame));
                    for caption in [
                        "Все торренты",
                        "Поиск торрентов",
                        "Название",
                        "Журнал",
                        "DHT · ожидание",
                    ] {
                        assert!(
                            output.shapes.iter().any(|clipped| {
                                let egui::Shape::Text(text) = &clipped.shape else {
                                    return false;
                                };
                                let visible = clipped.clip_rect.intersect(screen).expand(1.0);
                                text.galley.text() == caption
                                    && visible.contains_rect(text.visual_bounding_rect())
                            }),
                            "Не помещается «{caption}» в окне {width}×{height} при масштабе {scale}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn inline_controls_send_only_the_target_command_without_selecting_a_row() {
        for state in [State::Running, State::Paused, State::Failed] {
            let (mut app, mut commands) = test_desktop();
            app.list.clear();
            app.view.lock().unwrap().rows[0].state = state;
            let ctx = egui::Context::default();
            configure(&ctx);
            let mut frame = eframe::Frame::_new_kittest();
            let mut render = |events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 768.0))),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.update(ctx, &mut frame),
                )
            };
            let _ = render(vec![]);
            let output = render(vec![]);
            let row = output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    egui::Shape::Text(text) if text.galley.text() == "Тестовая раздача" => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .expect("torrent row is visible");
            let pos = output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    egui::Shape::Rect(button)
                        if button.rect.height() == 34.0
                            && button.rect.width()
                                == if state == State::Failed { 132.0 } else { 34.0 }
                            && (button.rect.center().y - row.y).abs() < 20.0
                            && button.rect.left() > 1000.0 =>
                    {
                        Some(button.rect.center())
                    }
                    _ => None,
                })
                .expect("inline control is visible");
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let _ = render(vec![egui::Event::PointerMoved(pos), press(true)]);
            let _ = render(vec![press(false)]);
            match (state, commands.try_recv().unwrap()) {
                (State::Running, Command::Pause(id))
                | (State::Paused | State::Failed, Command::Resume(id)) => {
                    assert_eq!(id, "test-torrent")
                }
                _ => panic!("wrong inline command"),
            }
            assert!(commands.try_recv().is_err());
            assert!(!app.list.contains(&app.view.lock().unwrap().rows[0]));
        }
    }

    #[test]
    fn search_shortcut_accepts_control_and_mac_command() {
        for modifiers in [
            egui::Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            },
            egui::Modifiers {
                mac_cmd: true,
                command: true,
                ..Default::default()
            },
        ] {
            let (mut app, _commands) = test_desktop();
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                modifiers,
                events: vec![egui::Event::Key {
                    key: egui::Key::F,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                app.shortcuts(ctx, true, &[]);
                assert!(ctx.memory(|memory| memory.has_focus(egui::Id::new(dialogs::SEARCH))));
            });
        }
    }

    #[test]
    fn command_click_toggles_selection_and_row_opens_details() {
        let (mut app, _commands) = test_desktop();
        let ctx = egui::Context::default();
        configure(&ctx);
        apply_theme(&ctx, Theme::Dark);
        let mut frame = eframe::Frame::_new_kittest();
        let mut render = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 768.0))),
                modifiers: events
                    .iter()
                    .find_map(|event| match event {
                        egui::Event::PointerButton { modifiers, .. } => Some(*modifiers),
                        _ => None,
                    })
                    .unwrap_or_default(),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| app.update(ctx, &mut frame))
        };
        let _ = render(vec![]);
        let first = render(vec![]);
        let text = |output: &egui::FullOutput, caption: &str| {
            output
                .shapes
                .iter()
                .filter_map(|item| match &item.shape {
                    egui::Shape::Text(text) if text.galley.text() == caption => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .min_by(|a, b| a.y.total_cmp(&b.y))
        };
        assert!(text(&first, "Журнал").is_some());
        let row = text(&first, "Тестовая раздача").unwrap();
        assert!(!first.shapes.iter().any(|item| matches!(&item.shape,
            egui::Shape::Rect(mark) if mark.rect.size() == vec2(14.0, 14.0))));
        let mut click = |pos, command| {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers {
                    ctrl: command && !cfg!(target_os = "macos"),
                    mac_cmd: command && cfg!(target_os = "macos"),
                    command,
                    ..Default::default()
                },
            };
            let _ = render(vec![egui::Event::PointerMoved(pos), button(true)]);
            let _ = render(vec![button(false)]);
            render(vec![])
        };
        assert!(text(&click(row, true), "Журнал").is_none());
        assert!(text(&click(row, false), "Журнал").is_some());
        assert!(text(&click(row, true), "Журнал").is_none());
        assert!(text(&click(row, true), "Журнал").is_some());

        let switch = first
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                egui::Shape::Rect(frame) if frame.rect.size() == vec2(46.0, 36.0) => {
                    Some(frame.rect)
                }
                _ => None,
            })
            .unwrap();
        let menu = click(switch.center(), false);
        let cards = click(text(&menu, "Карточки").unwrap(), false);
        assert!(text(&cards, "Тестовая раздача").is_some());
        assert!(text(&cards, "Журнал").is_some());
        assert!(text(&cards, "Название").is_none());
        let menu = click(switch.center(), false);
        let table = click(text(&menu, "Таблица").unwrap(), false);
        assert!(text(&table, "Название").is_some());
    }

    #[test]
    fn divider_tooltip_is_placed_at_the_pointer() {
        let (mut app, _commands) = test_desktop();
        let ctx = egui::Context::default();
        configure(&ctx);
        apply_theme(&ctx, Theme::Dark);
        let mut frame = eframe::Frame::_new_kittest();
        let mut render = |time, events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 768.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| app.update(ctx, &mut frame))
        };
        let _ = render(0.0, vec![]);
        let idle = render(0.1, vec![]);
        let grip = idle
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                egui::Shape::Rect(grip) if grip.rect.size() == vec2(27.0, 1.0) => Some(grip.rect),
                _ => None,
            })
            .unwrap();
        let pointer = pos2(900.0, grip.center().y);
        let _ = render(0.2, vec![egui::Event::PointerMoved(pointer)]);
        let _ = render(1.0, vec![]);
        let hovered = render(1.1, vec![]);
        let tooltip = hovered
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                egui::Shape::Text(text)
                    if text.galley.text() == "Перетащите, чтобы изменить высоту подробностей" =>
                {
                    Some(text.visual_bounding_rect().min)
                }
                _ => None,
            })
            .expect("divider tooltip is visible");
        assert!((tooltip.x - pointer.x).abs() < 35.0);
        assert!((tooltip.y - pointer.y).abs() < 45.0);
    }

    #[test]
    fn context_menu_and_delete_keep_removal_behind_confirmation() {
        let (mut app, mut commands) = test_desktop();
        let ctx = egui::Context::default();
        configure(&ctx);
        apply_theme(&ctx, Theme::Dark);
        let mut frame = eframe::Frame::_new_kittest();
        let mut render = |events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 768.0))),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| app.update(ctx, &mut frame))
        };
        let _ = render(vec![]);
        let output = render(vec![]);
        let row = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Тестовая раздача" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .min_by(|a, b| a.y.total_cmp(&b.y))
            .unwrap();
        let pointer = |pressed| egui::Event::PointerButton {
            pos: row,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let has_text = |output: &egui::FullOutput, caption: &str| {
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == caption)
            })
        };
        let _ = render(vec![egui::Event::PointerMoved(row), pointer(true)]);
        let _ = render(vec![pointer(false)]);
        assert!(has_text(&render(vec![]), "Повторно проверить данные"));
        let _ = render(vec![key(egui::Key::Escape)]);
        let _ = render(vec![]);
        assert!(!egui::Popup::is_any_open(&ctx));
        let _ = render(vec![key(egui::Key::Delete)]);
        assert!(has_text(&render(vec![]), "Убрать из списка?"));
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn inline_journal_and_speed_follow_the_selected_torrent() {
        use std::time::Instant;
        use torrent_engine::LogLevel;

        let (mut app, _commands) = test_desktop();
        {
            let mut view = app.view.lock().unwrap();
            let row = &view.rows[0];
            row.journal
                .record(LogLevel::Warning, "Проверка связи для первой раздачи");
            let now = Instant::now();
            row.speeds.record(now - Duration::from_secs(1), 0, 0);
            row.speeds.record(now, 64 * 1024, 0);
            let mut second = row.clone();
            second.id = "second-torrent".into();
            second.journal = Journal::default();
            second.speeds = Default::default();
            second
                .journal
                .record(LogLevel::Error, "Ошибка второй раздачи");
            view.rows.push(second);
        }
        let ctx = egui::Context::default();
        configure(&ctx);
        apply_theme(&ctx, Theme::Dark);
        let mut frame = eframe::Frame::_new_kittest();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1280.0, 768.0))),
            ..Default::default()
        };
        let mut render =
            |app: &mut Desktop| ctx.run(input.clone(), |ctx| app.update(ctx, &mut frame));
        let text = |output: &egui::FullOutput, caption: &str| {
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == caption)
            })
        };
        app.detail_tab = DetailTab::Journal;
        let _ = render(&mut app);
        let first = render(&mut app);
        assert!(text(&first, "Проверка связи для первой раздачи"));
        assert!(!text(&first, "Ошибка второй раздачи"));

        app.detail_tab = DetailTab::Speed;
        let speed = render(&mut app);
        assert!(text(&speed, "−5 мин"));
        assert!(text(&speed, "64,0 КБ/с"));

        {
            let view = app.view.lock().unwrap();
            app.list
                .select(&[&view.rows[0], &view.rows[1]], 1, false, false);
        }
        let speed = render(&mut app);
        assert!(!text(&speed, "64,0 КБ/с"));
        app.detail_tab = DetailTab::Journal;
        let second = render(&mut app);
        assert!(text(&second, "Ошибка второй раздачи"));
        assert!(!text(&second, "Проверка связи для первой раздачи"));
    }

    #[test]
    fn automatic_theme_follows_live_system_changes() {
        let ctx = egui::Context::default();
        configure(&ctx);
        let check = |system_theme, expected| {
            let input = egui::RawInput {
                system_theme: Some(system_theme),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                assert_eq!(ctx.theme(), expected);
                assert_eq!(
                    ctx.style().visuals.panel_fill,
                    Palette::new(expected).background
                );
            });
        };
        use egui::Theme::{Dark, Light};

        check(Light, Light);
        check(Dark, Dark);
        apply_theme(&ctx, Theme::Light);
        check(Dark, Light);
        apply_theme(&ctx, Theme::Dark);
        check(Light, Dark);
        apply_theme(&ctx, Theme::Automatic);
        check(Light, Light);
        check(Dark, Dark);
    }
}
