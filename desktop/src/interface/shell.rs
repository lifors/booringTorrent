use super::{Desktop, GUTTER, Palette, card, label, paint_label, rate, size};
use crate::{
    library::{Command, Row, Theme},
    speed_history::{Sample, SpeedHistory},
};
use eframe::egui::{
    self, Align, Color32, Frame, Layout, Margin, Pos2, Rect, Sense, Stroke, UiBuilder, pos2, vec2,
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use torrent_engine::TrackerStatus;

use super::metrics::{Drive, Metrics};
use super::{controls, menus, motion};
use super::{dialogs::SEARCH, list::Filter};

pub(super) fn theme_appearance(theme: Theme) -> (&'static str, Icon) {
    match theme {
        Theme::Automatic => ("Системная", Icon::Display),
        Theme::Light => ("Светлая", Icon::Sun),
        Theme::Dark => ("Тёмная", Icon::Moon),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Icon {
    List,
    Layers,
    Download,
    Plus,
    ChevronDown,
    Folder,
    Play,
    Retry,
    Close,
    Sun,
    Moon,
    Down,
    Up,
    Check,
    Pause,
    Alert,
    Drive,
    Package,
    Search,
    Grid,
    Display,
    File,
    Link,
    Trash,
    Info,
    TagOutline,
    Sidebar,
    Settings,
    Tag(Color32),
}

impl Icon {
    pub(super) fn paint(self, ui: &egui::Ui, center: Pos2, color: Color32) {
        self.paint_weight(ui, center, color, 1.5);
    }

    pub(super) fn paint_small(self, ui: &egui::Ui, center: Pos2, color: Color32) {
        if matches!(self, Self::Up | Self::Down) {
            let sign = if matches!(self, Self::Down) {
                1.0
            } else {
                -1.0
            };
            let p = |x: f32, y: f32| center + vec2(x, y * sign);
            let stroke = Stroke::new(2.2_f32, color);
            ui.painter()
                .line_segment([p(0.0, -6.0), p(0.0, 6.0)], stroke);
            ui.painter()
                .line(vec![p(-4.0, 2.0), p(0.0, 6.0), p(4.0, 2.0)], stroke);
        } else {
            self.paint_weight(ui, center, color, 2.0);
        }
    }

    fn paint_weight(self, ui: &egui::Ui, center: Pos2, color: Color32, width: f32) {
        let painter = ui.painter();
        let stroke = Stroke::new(width, color);
        let p = |x, y| center + vec2(x, y);
        let line = |x1, y1, x2, y2| painter.line_segment([p(x1, y1), p(x2, y2)], stroke);
        match self {
            Self::Settings => {
                painter.circle_stroke(center, 6.0, stroke);
                painter.circle_stroke(center, 2.0, stroke);
                for i in 0..8 {
                    let angle = i as f32 * std::f32::consts::TAU / 8.0;
                    let direction = vec2(angle.cos(), angle.sin());
                    painter
                        .line_segment([center + direction * 6.0, center + direction * 9.0], stroke);
                }
            }
            Self::Layers => {
                painter.line(
                    vec![
                        p(-9.0, -4.0),
                        p(0.0, -9.0),
                        p(9.0, -4.0),
                        p(0.0, 1.0),
                        p(-9.0, -4.0),
                    ],
                    stroke,
                );
                for y in [0.0, 4.0] {
                    painter.line(vec![p(-9.0, y), p(0.0, y + 5.0), p(9.0, y)], stroke);
                }
            }
            Self::Download => {
                line(0.0, -10.0, 0.0, 4.0);
                painter.line(vec![p(-5.0, -1.0), p(0.0, 4.0), p(5.0, -1.0)], stroke);
                painter.line(
                    vec![p(-9.0, 5.0), p(-9.0, 9.0), p(9.0, 9.0), p(9.0, 5.0)],
                    stroke,
                );
            }
            Self::Plus => {
                line(-7.0, 0.0, 7.0, 0.0);
                line(0.0, -7.0, 0.0, 7.0);
            }
            Self::ChevronDown => {
                painter.line(vec![p(-5.0, -2.5), p(0.0, 2.5), p(5.0, -2.5)], stroke);
            }
            Self::Folder => {
                painter.line(
                    vec![
                        p(-8.0, 7.0),
                        p(-8.0, -7.0),
                        p(-2.0, -7.0),
                        p(1.0, -4.0),
                        p(7.0, -4.0),
                        p(7.0, -1.0),
                    ],
                    stroke,
                );
                painter.line(
                    vec![
                        p(-8.0, 7.0),
                        p(-5.0, -1.0),
                        p(10.0, -1.0),
                        p(7.0, 7.0),
                        p(-8.0, 7.0),
                    ],
                    stroke,
                );
            }
            Self::Play => {
                painter.add(egui::Shape::convex_polygon(
                    vec![p(-3.5, -6.5), p(7.0, 0.0), p(-3.5, 6.5)],
                    color,
                    Stroke::NONE,
                ));
            }
            Self::Retry => {
                let points = (0..=32)
                    .map(|i| {
                        let angle = std::f32::consts::FRAC_PI_4
                            + i as f32 / 32.0 * std::f32::consts::PI * 1.5;
                        p(angle.cos() * 7.0, angle.sin() * 7.0)
                    })
                    .collect();
                painter.line(points, stroke);
                let tip = 7.0 * std::f32::consts::FRAC_1_SQRT_2;
                painter.line(
                    vec![p(tip - 5.0, -tip), p(tip, -tip), p(tip, -tip - 5.0)],
                    stroke,
                );
            }
            Self::Close => {
                line(-7.0, -7.0, 7.0, 7.0);
                line(7.0, -7.0, -7.0, 7.0);
            }
            Self::Sun => {
                painter.circle_stroke(center, 5.0, stroke);
                for i in 0..8 {
                    let angle = i as f32 * std::f32::consts::FRAC_PI_4;
                    let direction = vec2(angle.cos(), angle.sin());
                    painter.line_segment(
                        [center + direction * 8.0, center + direction * 11.0],
                        stroke,
                    );
                }
            }
            Self::Moon => {
                let top = p(2.8, -8.6);
                let base = p(-6.4, 6.4);
                let tip = p(8.6, 2.8);
                let curves = [
                    [top, p(-5.2, -11.2), p(-12.3, 0.5), base],
                    [base, p(-1.6, 11.2), p(6.5, 9.3), tip],
                    [tip, p(1.2, 4.9), p(-3.5, -1.2), top],
                ];
                let mut outline = Vec::new();
                for points in curves {
                    let curve = egui::epaint::CubicBezierShape::from_points_stroke(
                        points,
                        false,
                        Color32::TRANSPARENT,
                        Stroke::NONE,
                    );
                    // Each segment's last point is the next segment's first point.
                    let mut segment = curve.flatten(Some(0.04 / ui.pixels_per_point()));
                    segment.pop();
                    outline.extend(segment);
                }
                painter.add(egui::Shape::closed_line(outline, stroke));
            }
            Self::List => {
                for y in [-5.0, 0.0, 5.0] {
                    line(-7.0, y, 7.0, y);
                }
            }
            Self::Grid => {
                for (x, y) in [(-4.0, -4.0), (4.0, -4.0), (-4.0, 4.0), (4.0, 4.0)] {
                    painter.rect_stroke(
                        Rect::from_center_size(p(x, y), vec2(5.0, 5.0)),
                        1.0,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                }
            }
            Self::Display => {
                painter.rect_stroke(
                    Rect::from_center_size(p(0.0, -2.0), vec2(17.0, 12.0)),
                    3,
                    stroke,
                    egui::StrokeKind::Inside,
                );
                line(0.0, 4.0, 0.0, 8.0);
                line(-4.0, 8.0, 4.0, 8.0);
            }
            Self::File => {
                painter.line(
                    vec![
                        p(-6.0, -8.0),
                        p(2.0, -8.0),
                        p(6.0, -4.0),
                        p(6.0, 8.0),
                        p(-6.0, 8.0),
                        p(-6.0, -8.0),
                    ],
                    stroke,
                );
                painter.line(vec![p(2.0, -8.0), p(2.0, -4.0), p(6.0, -4.0)], stroke);
                line(-3.0, 1.0, 3.0, 1.0);
                line(-3.0, 4.0, 3.0, 4.0);
            }
            Self::Link => {
                for x in [-4.0, 4.0] {
                    painter.rect_stroke(
                        Rect::from_center_size(p(x, 0.0), vec2(9.0, 8.0)),
                        4,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                }
                line(-4.0, 0.0, 4.0, 0.0);
            }
            Self::Trash => {
                painter.line(
                    vec![p(-6.0, -4.0), p(-5.0, 8.0), p(5.0, 8.0), p(6.0, -4.0)],
                    stroke,
                );
                line(-8.0, -5.0, 8.0, -5.0);
                painter.line(
                    vec![p(-3.0, -5.0), p(-3.0, -8.0), p(3.0, -8.0), p(3.0, -5.0)],
                    stroke,
                );
                line(-2.0, -1.0, -2.0, 5.0);
                line(2.0, -1.0, 2.0, 5.0);
            }
            Self::Info => {
                painter.circle_stroke(center, 8.0, stroke);
                painter.circle_filled(p(0.0, -3.5), 1.0, color);
                line(0.0, -0.5, 0.0, 4.0);
            }
            Self::TagOutline => {
                painter.line(
                    vec![
                        p(-8.0, 1.0),
                        p(1.0, -8.0),
                        p(8.0, -8.0),
                        p(8.0, -1.0),
                        p(-1.0, 8.0),
                        p(-8.0, 1.0),
                    ],
                    stroke,
                );
                painter.circle_filled(p(4.0, -4.0), 1.2, color);
            }
            Self::Sidebar => {
                painter.rect_stroke(
                    Rect::from_center_size(center, vec2(17.0, 14.0)),
                    3,
                    stroke,
                    egui::StrokeKind::Inside,
                );
                line(-3.0, -6.0, -3.0, 6.0);
            }
            Self::Tag(ink) => {
                painter.circle_filled(center, 7.0, ink);
            }
            Self::Down | Self::Up => {
                let sign = if matches!(self, Self::Down) {
                    1.0
                } else {
                    -1.0
                };
                line(0.0, -9.0 * sign, 0.0, 8.0 * sign);
                line(-6.0, 2.0 * sign, 0.0, 8.0 * sign);
                line(0.0, 8.0 * sign, 6.0, 2.0 * sign);
            }
            Self::Check => {
                painter.circle_stroke(center, 9.0, stroke);
                line(-4.0, 0.0, -1.0, 3.0);
                line(-1.0, 3.0, 4.0, -3.0);
            }
            Self::Pause => {
                line(-2.5, -6.0, -2.5, 6.0);
                line(2.5, -6.0, 2.5, 6.0);
            }
            Self::Alert => {
                let corners = [p(0.0, -9.0), p(9.0, 7.0), p(-9.0, 7.0)];
                let mut outline = Vec::with_capacity(21);
                for i in 0..3 {
                    let corner = corners[i];
                    let entry = corner + (corners[(i + 2) % 3] - corner).normalized() * 2.5;
                    let exit = corner + (corners[(i + 1) % 3] - corner).normalized() * 2.5;
                    for step in 0..=6 {
                        let t = step as f32 / 6.0;
                        outline.push(entry.lerp(corner, t).lerp(corner.lerp(exit, t), t));
                    }
                }
                painter.add(egui::Shape::closed_line(outline, stroke));
                line(0.0, -3.0, 0.0, 1.0);
                painter.circle_filled(p(0.0, 4.0), 0.9, color);
            }
            Self::Drive => {
                painter.rect_stroke(
                    Rect::from_center_size(center, vec2(16.0, 11.0)),
                    3.0,
                    stroke,
                    egui::StrokeKind::Inside,
                );
                line(-4.0, 1.0, 1.0, 1.0);
                painter.circle_filled(p(4.0, 1.0), 0.9, color);
            }
            Self::Package => {
                painter.rect_stroke(
                    Rect::from_center_size(center, vec2(16.0, 13.0)),
                    3.0,
                    stroke,
                    egui::StrokeKind::Inside,
                );
                line(-7.0, -2.5, 7.0, -2.5);
                line(-2.0, 1.0, 2.0, 1.0);
            }
            Self::Search => {
                painter.circle_stroke(p(-1.8, -1.8), 5.7, stroke);
                line(2.4, 2.4, 7.0, 7.0);
            }
        }
    }
}

#[cfg(windows)]
pub(super) fn title_bar(ctx: &egui::Context, draggable: bool) {
    use egui::{CursorIcon, ResizeDirection, ViewportCommand};

    let c = Palette::new(ctx.theme());
    let maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
    let screen = ctx.screen_rect();
    if draggable && !maximized {
        let (pointer, pressed) =
            ctx.input(|input| (input.pointer.hover_pos(), input.pointer.primary_pressed()));
        if let Some(pointer) = pointer.filter(|pos| screen.contains(*pos)) {
            let x = if pointer.x - screen.left() < 5.0 {
                -1
            } else if screen.right() - pointer.x < 5.0 {
                1
            } else {
                0
            };
            let y = if pointer.y - screen.top() < 5.0 {
                -1
            } else if screen.bottom() - pointer.y < 5.0 {
                1
            } else {
                0
            };
            let resize = match (x, y) {
                (-1, -1) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNwSe)),
                (1, -1) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNeSw)),
                (-1, 1) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeNeSw)),
                (1, 1) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeNwSe)),
                (-1, _) => Some((ResizeDirection::West, CursorIcon::ResizeHorizontal)),
                (1, _) => Some((ResizeDirection::East, CursorIcon::ResizeHorizontal)),
                (_, -1) => Some((ResizeDirection::North, CursorIcon::ResizeVertical)),
                (_, 1) => Some((ResizeDirection::South, CursorIcon::ResizeVertical)),
                _ => None,
            };
            if let Some((direction, cursor)) = resize {
                ctx.set_cursor_icon(cursor);
                if pressed {
                    ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
                }
            }
        }
    }
    egui::TopBottomPanel::top("window-title")
        .exact_height(40.0)
        .show_separator_line(false)
        .frame(Frame::new().fill(c.sidebar))
        .show(ctx, |ui| {
            let rect = ui.max_rect();
            let controls = [
                ("Закрыть окно", ViewportCommand::Close),
                (
                    if maximized {
                        "Восстановить окно"
                    } else {
                        "Развернуть окно"
                    },
                    ViewportCommand::Maximized(!maximized),
                ),
                ("Свернуть окно", ViewportCommand::Minimized(true)),
            ];
            for (index, (title, command)) in controls.into_iter().enumerate() {
                let right = rect.right() - 4.0 - index as f32 * 52.0;
                let button = Rect::from_min_max(
                    pos2(right - 52.0, rect.top() + 5.0),
                    pos2(right, rect.bottom()),
                );
                let response =
                    controls::pointing(ui.interact(button, ui.id().with(index), Sense::click()));
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title)
                });
                let feedback = motion::feedback(ui, &response, response.has_focus());
                let fill = if index == 0 {
                    c.red
                } else if ui.visuals().dark_mode {
                    Color32::from_rgb(43, 69, 104)
                } else {
                    Color32::from_rgb(211, 226, 249)
                };
                let active_ink = match index {
                    0 if !ui.visuals().dark_mode => Color32::WHITE,
                    0 => Color32::from_rgb(54, 15, 19),
                    _ if !ui.visuals().dark_mode => Color32::from_rgb(21, 69, 134),
                    _ => c.ink,
                };
                let ink = c.ink.lerp_to_gamma(active_ink, feedback.hover);
                let fill =
                    feedback.color(c.sidebar, fill, fill.lerp_to_gamma(Color32::BLACK, 0.13));
                let center = pos2(button.center().x, rect.center().y);
                if feedback.hover > 0.0 || feedback.press > 0.0 {
                    let highlight = Rect::from_center_size(center, vec2(46.0, 28.0));
                    ui.painter().rect_filled(highlight, 7, fill);
                }
                match index {
                    0 => Icon::Close.paint(ui, center, ink),
                    1 => {
                        let square = Rect::from_center_size(center, vec2(11.0, 11.0));
                        let stroke = Stroke::new(1.3_f32, ink);
                        if maximized {
                            let back = square.translate(vec2(2.0, -2.0));
                            ui.painter()
                                .rect_stroke(back, 0, stroke, egui::StrokeKind::Inside);
                            ui.painter().rect_filled(square, 0, fill);
                        }
                        ui.painter()
                            .rect_stroke(square, 0, stroke, egui::StrokeKind::Inside);
                    }
                    _ => {
                        ui.painter().hline(
                            center.x - 6.0..=center.x + 6.0,
                            center.y,
                            Stroke::new(1.4_f32, ink),
                        );
                    }
                }
                if response.on_hover_text(title).clicked() {
                    ctx.send_viewport_cmd(command);
                }
            }
            let title_area = Rect::from_min_max(
                rect.min + vec2(5.0, 5.0),
                pos2(rect.right() - 160.0, rect.bottom()),
            );
            if draggable {
                let title = ui.interact(title_area, ui.id().with("drag"), Sense::click_and_drag());
                if title.double_clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                } else if title.drag_started() {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
            }
            let logo = Rect::from_center_size(
                pos2(rect.left() + 122.0, rect.center().y),
                vec2(200.0, 32.0),
            );
            crate::branding::paint_logo(ui, logo);
            ui.painter().hline(
                rect.x_range(),
                rect.bottom() - 0.5,
                Stroke::new(1.0_f32, c.border),
            );
        });
}

impl Desktop {
    pub(super) fn transfer_summary(
        &mut self,
        ui: &mut egui::Ui,
        m: &Metrics,
        speeds: &SpeedHistory,
        rows: &[&Row],
    ) {
        let c = Palette::ui(ui);
        let wide = ui.available_width() >= 980.0;
        card(c)
            .fill(if ui.visuals().dark_mode {
                c.background
            } else {
                c.surface.lerp_to_gamma(c.inset, 0.55)
            })
            .shadow(egui::Shadow {
                offset: [0, 1],
                color: Color32::from_black_alpha(14),
                ..controls::soft_shadow(ui)
            })
            .inner_margin(Margin::symmetric(14, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_min_height(34.0);
                    ui.spacing_mut().item_spacing.x = 12.0;
                    speed(ui, Icon::Down, m.down, c.accent, "Скачивание");
                    if wide {
                        mini_sparkline(ui, speeds, c.accent, |p| p.down);
                    }
                    transfer_separator(ui, c);
                    speed(ui, Icon::Up, m.up, c.violet, "Отдача");
                    if wide {
                        mini_sparkline(ui, speeds, c.violet, |p| p.up);
                    }
                    if ui.available_width() > 450.0 {
                        transfer_separator(ui, c);
                        ui.label(label(
                            format!(
                                "{} {}",
                                m.downloading,
                                if m.downloading == 1 {
                                    "загружается"
                                } else {
                                    "загружаются"
                                }
                            ),
                            16.0,
                            c.muted,
                            false,
                        ));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.presentation_switch(ui, rows);
                        transfer_separator(ui, c);
                        self.sorting_menu(ui);
                    });
                });
            });
    }
}

fn transfer_separator(ui: &mut egui::Ui, colors: Palette) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, 20.0), Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        Stroke::new(1.0_f32, colors.muted.gamma_multiply(0.44)),
    );
}

fn mini_sparkline(
    ui: &mut egui::Ui,
    speeds: &SpeedHistory,
    ink: Color32,
    value: impl Fn(&Sample) -> u64,
) {
    let (rect, _) = ui.allocate_exact_size(vec2(64.0, 24.0), Sense::hover());
    let now = Instant::now();
    let samples = speeds.within(now, SPARK_WINDOW);
    sparkline(ui, rect, &samples, now, ink, value);
}

const SPARK_WINDOW: Duration = Duration::from_secs(38);

fn sparkline(
    ui: &egui::Ui,
    cell: Rect,
    samples: &[Sample],
    now: Instant,
    ink: Color32,
    value: impl Fn(&Sample) -> u64,
) {
    let rect = cell.shrink2(vec2(1.0, 2.0));
    if rect.width() < 18.0 || samples.len() < 2 {
        return;
    }
    let peak = samples.iter().map(&value).max().unwrap_or(0).max(1);
    let painter = ui
        .painter()
        .with_clip_rect(ui.clip_rect().intersect(rect.expand(1.0)));
    let position = |sample: &Sample| {
        let age =
            now.saturating_duration_since(sample.at).as_secs_f32() / SPARK_WINDOW.as_secs_f32();
        let fraction = value(sample) as f64 / peak as f64;
        pos2(
            rect.right() - rect.width() * age,
            rect.bottom() - rect.height() * 0.76 * fraction as f32,
        )
    };
    for segment in
        samples.chunk_by(|a, b| b.at.saturating_duration_since(a.at) <= Duration::from_secs(2))
    {
        if segment.len() < 2 {
            continue;
        }
        let mut points = Vec::with_capacity(segment.len() * 3);
        points.push(position(&segment[0]));
        for pair in segment.windows(2) {
            let (a, b) = (position(&pair[0]), position(&pair[1]));
            for t in [1.0_f32 / 3.0, 2.0 / 3.0, 1.0] {
                let ease = t * t * (3.0 - 2.0 * t);
                points.push(pos2(egui::lerp(a.x..=b.x, t), egui::lerp(a.y..=b.y, ease)));
            }
        }
        let mut mesh = egui::Mesh::default();
        for (i, point) in points.iter().enumerate() {
            mesh.colored_vertex(*point, ink.gamma_multiply(0.19));
            mesh.colored_vertex(pos2(point.x, rect.bottom()), Color32::TRANSPARENT);
            if i > 0 {
                let a = (i - 1) as u32 * 2;
                mesh.add_triangle(a, a + 1, a + 2);
                mesh.add_triangle(a + 1, a + 2, a + 3);
            }
        }
        painter.add(mesh);
        painter.add(egui::Shape::line(
            points,
            Stroke::new(
                1.35_f32,
                ink.gamma_multiply(if peak == 1 { 0.38 } else { 0.85 }),
            ),
        ));
    }
}

pub(super) fn status_bar(ctx: &egui::Context, ready: bool, m: &Metrics) {
    let c = Palette::new(ctx.theme());
    egui::TopBottomPanel::bottom("status")
        .show_separator_line(true)
        .frame(
            Frame::new()
                .fill(c.inset)
                .inner_margin(Margin::symmetric(GUTTER, 8)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(22.0);
                let (status, caption) = m.dht_status();
                let color = match status {
                    Some(TrackerStatus::Working) => c.green,
                    Some(TrackerStatus::Failed) => c.red,
                    Some(TrackerStatus::Pending | TrackerStatus::Updating) => c.amber,
                    _ => c.muted,
                };
                let (dot, _) = ui.allocate_exact_size(vec2(10.0, 14.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 5.0, color);
                let caption = if ready { caption } else { "запуск" };
                ui.label(label(format!("DHT · {caption}"), 14.0, c.ink, false));
                ui.add_space(12.0);
                transfer_separator(ui, c);
                ui.add_space(14.0);
                ui.label(label(format!("Пиры {}", m.peers), 14.0, c.ink, false));
                if ui.available_width() > 230.0 {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let ports = m
                            .ports
                            .iter()
                            .map(u16::to_string)
                            .collect::<Vec<_>>()
                            .join(", ");
                        ui.label(label(
                            format!("Трекеры {}/{}", m.working_trackers, m.trackers),
                            14.0,
                            c.muted,
                            false,
                        ))
                        .on_hover_text_at_pointer(format!(
                            "Ответившие / все трекеры\nTCP: {}",
                            if ports.is_empty() { "—" } else { &ports }
                        ));
                    });
                }
            });
        });
}

fn speed(ui: &mut egui::Ui, icon: Icon, bytes: u64, color: Color32, caption: &str) {
    let c = Palette::ui(ui);
    let value = rate(bytes);
    let galley = ui
        .painter()
        .layout_no_wrap(value, super::font(16.0, true), c.ink);
    let (rect, response) =
        ui.allocate_exact_size(vec2(25.0 + galley.size().x, 20.0), Sense::hover());
    icon.paint_weight(ui, pos2(rect.left() + 9.0, rect.center().y), color, 2.5);
    let origin = pos2(rect.left() + 21.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(origin, galley, c.ink);
    response.on_hover_text_at_pointer(caption);
}

fn nav_row(
    ui: &mut egui::Ui,
    narrow: bool,
    icon: Icon,
    title: &str,
    count: usize,
    current: bool,
) -> egui::Response {
    let c = Palette::ui(ui);
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    let selection = motion::transition(ui, response.id.with("selected"), current, 0.18);
    let feedback = motion::feedback(ui, &response, response.has_focus());
    let ink = c.muted.lerp_to_gamma(c.accent, selection);
    if selection > 0.0 || feedback.hover > 0.0 || feedback.press > 0.0 {
        let selected = c.mint.lerp_to_gamma(c.accent, 0.06);
        let fill = feedback.color(Color32::TRANSPARENT, c.tint, c.mint);
        ui.painter()
            .rect_filled(rect, 9, fill.lerp_to_gamma(selected, selection));
    }
    let x = if narrow {
        rect.center().x
    } else {
        rect.left() + 18.0
    };
    icon.paint(ui, pos2(x, rect.center().y), ink);
    if !narrow {
        paint_label(
            ui,
            Rect::from_min_max(rect.min + vec2(39.0, 0.0), rect.max - vec2(30.0, 0.0)),
            title,
            17.0,
            c.ink,
            false,
        );
        if current || count > 0 {
            let galley =
                ui.painter()
                    .layout_no_wrap(count.to_string(), super::font(16.0, true), ink);
            let width = (galley.size().x + 12.0).max(21.0);
            let badge = Rect::from_center_size(
                pos2(rect.right() - 11.0 - width / 2.0, rect.center().y),
                vec2(width, 20.0),
            );
            ui.painter()
                .galley(badge.center() - galley.size() / 2.0, galley, ink);
        }
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::SelectableLabel,
            true,
            current,
            format!("{title} · {count}"),
        )
    });
    controls::pointing(response).on_hover_text_at_pointer(format!("{title} · {count}"))
}

fn drive_rows(ui: &mut egui::Ui, drives: &[Drive]) {
    let c = Palette::ui(ui);
    if drives.is_empty() {
        ui.label(label("Диски не найдены", 14.0, c.muted, false));
    }
    for drive in drives {
        let (row, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
        let center = row.top() + 12.0;
        Icon::Drive.paint(ui, pos2(row.left() + 13.0, center), c.muted);
        let name = &drive.name;
        let name_width = if cfg!(target_os = "macos") {
            (row.width() * 0.35).min(100.0)
        } else {
            22.0
        };
        let name_rect =
            Rect::from_min_size(pos2(row.left() + 29.0, row.top()), vec2(name_width, 24.0));
        paint_label(ui, name_rect, name, 15.0, c.ink, true);
        let text_rect = Rect::from_min_max(
            pos2(name_rect.right() + 5.0, row.top()),
            pos2(row.right() - 8.0, row.top() + 24.0),
        );

        if let Some(disk) = drive.usage {
            paint_label(
                ui,
                text_rect,
                &format!("Свободно {}", size(disk.available)),
                14.0,
                c.muted,
                false,
            );
            let bar = Rect::from_min_max(
                pos2(row.left() + 8.0, row.top() + 28.0),
                pos2(row.right() - 8.0, row.top() + 35.0),
            );
            ui.painter().rect_filled(bar, 4, c.border);
            let fill = Rect::from_min_size(
                bar.min,
                vec2(bar.width() * disk.used_fraction(), bar.height()),
            );
            if fill.width() > 0.0 {
                if disk.nearly_full() {
                    ui.painter().rect_filled(fill, 4, c.red);
                } else {
                    controls::accent_surface(ui, fill, 4, false);
                }
            }
            response.on_hover_text_at_pointer(format!(
                "Диск {name}\nЗанято {:.0}% · {} из {}{}",
                disk.used_fraction() * 100.0,
                size(disk.total.saturating_sub(disk.free)),
                size(disk.total),
                if disk.nearly_full() {
                    "\nМало свободного места"
                } else {
                    ""
                },
            ));
        } else {
            let status = if drive.loading() {
                "Определяем объём…"
            } else {
                "Объём недоступен"
            };
            paint_label(ui, text_rect, status, 14.0, c.muted, false);
            response.on_hover_text_at_pointer(format!("Диск {name}\n{status}"));
        }
    }
}

impl Desktop {
    pub(super) fn sidebar(&mut self, ctx: &egui::Context, ready: bool, m: &Metrics, rows: &[Row]) {
        let c = Palette::new(ctx.theme());
        let compact = ctx.screen_rect().width() < 1000.0;
        let narrow = self.sidebar_collapsed || compact;
        let width = if narrow { 66.0 } else { 240.0 };
        egui::SidePanel::left("navigation")
            .exact_width(width)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(c.sidebar).inner_margin(Margin {
                left: 12,
                right: 12,
                top: 24,
                bottom: 12,
            }))
            .show(ctx, |ui| {
                let (rail, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
                super::appearance::navigation_glass(ui, rail, c);
                let mut nav = ui.new_child(UiBuilder::new().id_salt("rail").max_rect(rail));
                nav.set_clip_rect(ui.clip_rect().intersect(rail));
                nav.spacing_mut().item_spacing.y = 2.0;
                // Native title bars do not contain the application branding.
                #[cfg(not(windows))]
                {
                    let (rect, _) =
                        nav.allocate_exact_size(vec2(nav.available_width(), 38.0), Sense::hover());
                    if narrow {
                        crate::branding::paint_icon(&nav, rect);
                    } else {
                        crate::branding::paint_logo(&nav, rect.shrink(4.0));
                    }
                    nav.add_space(18.0);
                }
                if !compact {
                    let caption = if self.sidebar_collapsed {
                        "Развернуть панель"
                    } else {
                        "Свернуть панель"
                    };
                    let toggle = if narrow {
                        controls::icon_button(&mut nav, Icon::Sidebar, caption, true, false)
                    } else {
                        nav.allocate_ui_with_layout(
                            vec2(nav.available_width(), 38.0),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                let toggle =
                                    controls::icon_button(ui, Icon::Sidebar, caption, true, false);
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add_space(12.0);
                                    ui.label(label("МЕДИАТЕКА", 13.0, c.muted, true));
                                });
                                toggle
                            },
                        )
                        .inner
                    };
                    if toggle.clicked() {
                        self.sidebar_collapsed = !self.sidebar_collapsed;
                    }
                    nav.add_space(6.0);
                }
                let available = nav.available_height();
                let drives_height = (self.disk_space.drives().len().max(1) as f32 * 44.0)
                    .min((available * 0.30).clamp(44.0, 220.0));
                let footer_height = if narrow { 134.0 } else { 80.0 + drives_height };
                let body_height = (available - footer_height).max(0.0);
                egui::ScrollArea::vertical()
                    .id_salt("sidebar-library")
                    .max_height(body_height)
                    .auto_shrink([false, false])
                    .show(&mut nav, |ui| self.sidebar_contents(ui, narrow, m, rows));
                nav.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    let enabled = ready && self.can_add();
                    if narrow {
                        if controls::icon_button(ui, Icon::Settings, "Настройки", enabled, false)
                            .clicked()
                        {
                            self.open_settings();
                        }
                        let button = controls::theme_button(ui, self.theme, true, ready);
                        self.theme_menu(&button);
                    } else {
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 42.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let theme_width = (ui.available_width() - 46.0).max(0.0);
                                ui.allocate_ui_with_layout(
                                    vec2(theme_width, 42.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        let button =
                                            controls::theme_button(ui, self.theme, false, ready);
                                        self.theme_menu(&button);
                                    },
                                );
                                if controls::icon_button(
                                    ui,
                                    Icon::Settings,
                                    "Настройки",
                                    enabled,
                                    false,
                                )
                                .clicked()
                                {
                                    self.open_settings();
                                }
                            },
                        );
                    }
                    let drives = self.disk_space.drives();
                    if narrow {
                        let button = controls::icon_button(ui, Icon::Drive, "Диски", true, false);
                        menus::show(
                            egui::Popup::menu(&button).align(egui::emath::RectAlign::RIGHT_END),
                            232.0,
                            |ui| {
                                ui.label(label("ДИСКИ", 13.0, c.muted, true));
                                drive_rows(ui, drives);
                            },
                        );
                    } else {
                        ui.add_space(10.0);
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), drives_height + 22.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.label(label("ДИСКИ", 13.0, c.muted, true));
                                egui::ScrollArea::vertical()
                                    .id_salt("sidebar-drives")
                                    .max_height(drives_height)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| drive_rows(ui, drives));
                            },
                        );
                    }
                });
            });
    }

    fn sidebar_contents(&mut self, ui: &mut egui::Ui, narrow: bool, m: &Metrics, rows: &[Row]) {
        let c = Palette::ui(ui);
        let heading = |ui: &mut egui::Ui, text: &str| {
            if !narrow {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(label(text, 13.0, c.muted, true));
                });
                ui.add_space(if text == "МЕТКИ" { 3.0 } else { 10.0 });
            }
        };
        for (icon, filter, count) in [
            (Icon::Layers, Filter::All, m.all),
            (Icon::Download, Filter::Downloading, m.downloading),
            (Icon::Up, Filter::Seeding, m.seeding),
            (Icon::Check, Filter::Complete, m.complete),
            (Icon::Pause, Filter::Paused, m.paused),
            (Icon::Alert, Filter::Failed, m.failed),
        ] {
            let current = self.list.filter == filter && self.list.tag.is_none();
            if nav_row(ui, narrow, icon, filter.title(), count, current).clicked() {
                self.list.filter = filter;
                self.list.tag = None;
            }
        }
        let mut tags = BTreeMap::new();
        for row in rows {
            if let Some(tag) = row.tag.as_deref() {
                let entry = tags.entry(tag).or_insert((
                    0usize,
                    row.tag_color
                        .unwrap_or_else(|| crate::tag_color::fallback(tag)),
                ));
                entry.0 += 1;
            }
        }
        if tags.is_empty() {
            return;
        }
        ui.add_space(24.0);
        heading(ui, "МЕТКИ");
        for (tag, (count, rgb)) in tags {
            let icon = Icon::Tag(Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
            let current = self.list.tag.as_deref() == Some(tag);
            let response = nav_row(ui, narrow, icon, tag, count, current);
            if response.clicked() {
                self.list.filter = Filter::All;
                self.list.tag = (!current).then(|| tag.to_owned());
            }
            menus::show(egui::Popup::context_menu(&response), 252.0, |ui| {
                if menus::item(
                    ui,
                    "Редактировать метку…",
                    Some(Icon::TagOutline),
                    !self.dialogs.active(),
                ) {
                    self.edit_tag(tag, rows);
                }
            });
        }
    }

    fn theme_menu(&mut self, button: &egui::Response) {
        menus::show(
            egui::Popup::menu(button).align(egui::emath::RectAlign::TOP_START),
            216.0,
            |ui| {
                for theme in [Theme::Automatic, Theme::Light, Theme::Dark] {
                    let (caption, icon) = theme_appearance(theme);
                    if menus::choice(ui, caption, Some(icon), self.theme == theme)
                        && self.theme != theme
                    {
                        let _ = self.commands.send(Command::SetTheme(theme));
                    }
                }
            },
        );
    }

    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui, count: usize) {
        let c = Palette::ui(ui);
        let compact = ui.available_width() < 680.0;
        let noun = match (count % 100, count % 10) {
            (11..=14, _) => "задач",
            (_, 1) => "задача",
            (_, 2..=4) => "задачи",
            _ => "задач",
        };
        let task_count = format!("{count} {noun}");
        let title = self
            .list
            .tag
            .as_deref()
            .unwrap_or_else(|| self.list.filter.title())
            .to_owned();
        if compact {
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(label(&title, 23.0, c.ink, true)).truncate());
                ui.label(label(&task_count, 15.0, c.muted, false));
            });
            ui.add_space(4.0);
        }
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), if compact { 40.0 } else { 58.0 }),
            Layout::right_to_left(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let (file, options) = controls::add_button(ui, self.can_add());
                if file.clicked() {
                    self.open_torrent(ui.ctx());
                }
                menus::show(
                    egui::Popup::menu(&options).align(egui::emath::RectAlign::BOTTOM_END),
                    264.0,
                    |ui| {
                        if menus::shortcut(
                            ui,
                            "Открыть .torrent…",
                            Icon::File,
                            crate::platform::OPEN_SHORTCUT,
                        ) {
                            self.open_torrent(ui.ctx());
                        }
                        if menus::item(ui, "Добавить magnet-ссылку…", Some(Icon::Link), true)
                        {
                            self.open_magnet(ui.ctx());
                        }
                    },
                );
                let width = if compact {
                    ui.available_width()
                } else {
                    (ui.available_width() - 235.0).clamp(160.0, 300.0)
                };
                self.search_field(ui, width);
                if !compact {
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(egui::Label::new(label(title, 31.0, c.ink, true)).truncate());
                        ui.label(label(&task_count, 15.0, c.muted, false));
                    });
                }
            },
        );
    }

    fn search_field(&mut self, ui: &mut egui::Ui, width: f32) {
        let c = Palette::ui(ui);
        let id = egui::Id::new(SEARCH);
        let (field, _) = ui.allocate_exact_size(vec2(width, 38.0), Sense::hover());
        let focused = ui.memory(|memory| memory.has_focus(id));
        super::appearance::glass(
            ui,
            field,
            11,
            c.inset,
            c.inset,
            if focused { c.accent } else { c.border },
        );
        Icon::Search.paint(ui, pos2(field.left() + 19.0, field.center().y), c.muted);
        let trailing = if self.search.is_empty() { 8.0 } else { 34.0 };
        let input_rect =
            Rect::from_min_max(field.min + vec2(34.0, 3.0), field.max - vec2(trailing, 3.0));
        ui.put(
            input_rect,
            egui::TextEdit::singleline(&mut self.search)
                .id(id)
                .hint_text("Поиск торрентов")
                .font(super::font(16.0, false))
                .desired_width(input_rect.width())
                .margin(Margin::symmetric(1, 6))
                .frame(false),
        )
        .on_hover_text_at_pointer(format!(
            "Поиск торрентов · {}",
            crate::platform::SEARCH_SHORTCUT
        ));
        if !self.search.is_empty() {
            let clear = Rect::from_center_size(
                pos2(field.right() - 18.0, field.center().y),
                vec2(28.0, 28.0),
            );
            if controls::pointing(ui.put(
                clear,
                egui::Button::new(label("×", 17.0, c.muted, false)).frame(false),
            ))
            .on_hover_text_at_pointer("Очистить поиск")
            .clicked()
            {
                self.search.clear();
                ui.memory_mut(|memory| memory.request_focus(id));
            }
        }
    }
}
