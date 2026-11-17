use super::{
    Palette, font, motion, paint_label,
    shell::{Icon, theme_appearance},
    wash,
};
use crate::library::Theme;
use eframe::egui::{self, Color32, Rect, Sense, Stroke, pos2, vec2};

pub(super) fn soft_shadow(ui: &egui::Ui) -> egui::Shadow {
    egui::Shadow {
        offset: [0, 2],
        blur: 5,
        spread: 0,
        color: Color32::from_black_alpha(if ui.visuals().dark_mode { 40 } else { 22 }),
    }
}

pub(super) fn accent_surface(ui: &egui::Ui, rect: Rect, radius: u8, hovered: bool) {
    let c = Palette::ui(ui);
    let top = c
        .accent
        .lerp_to_gamma(Color32::WHITE, if hovered { 0.25 } else { 0.17 });
    let bottom = c.accent.lerp_to_gamma(Color32::BLACK, 0.04);
    wash(ui, rect, radius, top, bottom, Color32::TRANSPARENT);
}

pub(super) fn pointing(response: egui::Response) -> egui::Response {
    if response.enabled() {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

fn accessible(response: egui::Response, title: &str, enabled: bool) -> egui::Response {
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, title));
    pointing(response)
}

pub(super) fn toggle(ui: &mut egui::Ui, value: &mut bool, title: &str) -> egui::Response {
    let c = Palette::ui(ui);
    let (rect, mut response) = ui.allocate_exact_size(vec2(44.0, 26.0), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    let position = motion::transition(ui, response.id.with("position"), *value, 0.20);
    let feedback = motion::feedback(ui, &response, false);
    let track = c.border.lerp_to_gamma(c.accent, position);
    let fill = feedback.color(
        track,
        track.lerp_to_gamma(Color32::WHITE, 0.08),
        track.lerp_to_gamma(Color32::BLACK, 0.09),
    );
    ui.painter().rect_filled(rect, 13, fill);
    let x = egui::lerp((rect.left() + 13.0)..=(rect.right() - 13.0), position);
    let center = pos2(x, rect.center().y);
    let radius = 10.0 - feedback.press * 0.8;
    ui.painter().circle_filled(
        center + vec2(0.0, 1.0),
        radius,
        Color32::from_black_alpha(28),
    );
    ui.painter().circle_filled(center, radius, Color32::WHITE);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            15,
            Stroke::new(1.0_f32, c.accent),
            egui::StrokeKind::Outside,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *value, title)
    });
    pointing(response)
}

pub(super) fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    title: &str,
    enabled: bool,
    framed: bool,
) -> egui::Response {
    let c = Palette::ui(ui);
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            let (rect, response) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::click());
            if framed {
                round_action(ui, rect, &response, icon);
            } else {
                let feedback = motion::feedback(ui, &response, false);
                if feedback.hover > 0.0 || feedback.press > 0.0 {
                    ui.painter().rect_filled(
                        rect,
                        9,
                        feedback.color(Color32::TRANSPARENT, c.tint, c.mint),
                    );
                }
                icon.paint(ui, rect.center(), if enabled { c.ink } else { c.muted });
            }
            if !framed && response.has_focus() {
                ui.painter().rect_stroke(
                    rect,
                    9,
                    Stroke::new(1.0_f32, c.accent),
                    egui::StrokeKind::Inside,
                );
            }
            response
        })
        .inner;
    accessible(response, title, enabled).on_hover_text_at_pointer(title)
}

pub(super) fn round_action(ui: &egui::Ui, rect: Rect, response: &egui::Response, icon: Icon) {
    let c = Palette::ui(ui);
    let feedback = motion::feedback(ui, response, false);
    let radius = 17.0 * (1.0 + 0.06 * feedback.hover - 0.14 * feedback.press);
    let center = rect.center();
    ui.painter().add(soft_shadow(ui).as_shape(
        Rect::from_center_size(center, vec2(radius * 2.0, radius * 2.0)),
        radius.round() as u8,
    ));
    ui.painter().circle_filled(
        center,
        radius,
        feedback.color(c.inset, c.tint.lerp_to_gamma(c.ink, 0.08), c.mint),
    );
    ui.painter().circle_stroke(
        center,
        radius,
        Stroke::new(
            1.0_f32,
            c.border.lerp_to_gamma(c.muted, feedback.hover * 0.6),
        ),
    );
    if response.has_focus() {
        ui.painter()
            .circle_stroke(center, radius + 2.0, Stroke::new(1.0_f32, c.accent));
    }
    icon.paint(ui, center, if response.enabled() { c.ink } else { c.muted });
}

pub(super) fn download_drive_button(
    ui: &mut egui::Ui,
    title: &str,
    folder: &str,
    width: f32,
    enabled: bool,
) -> egui::Response {
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            let c = Palette::ui(ui);
            let (rect, response) = ui.allocate_exact_size(vec2(width, 96.0), Sense::click());
            let feedback = motion::feedback(ui, &response, response.has_focus());
            let rect = rect.shrink(feedback.press * 0.8);
            let highlight = feedback
                .hover
                .max(if response.has_focus() { 1.0 } else { 0.0 });
            let ink = c.ink.lerp_to_gamma(c.accent, highlight);
            wash(
                ui,
                rect,
                14,
                c.surface.lerp_to_gamma(c.mint, highlight),
                feedback.color(c.inset, c.mint, c.mint.lerp_to_gamma(c.accent, 0.08)),
                c.border.lerp_to_gamma(c.accent, highlight),
            );
            Icon::Drive.paint(ui, rect.min + vec2(27.0, 30.0), ink);
            paint_label(
                ui,
                Rect::from_min_max(
                    rect.min + vec2(50.0, 10.0),
                    pos2(rect.right() - 16.0, rect.top() + 50.0),
                ),
                title,
                25.0,
                ink,
                true,
            );
            paint_label(
                ui,
                Rect::from_min_max(rect.min + vec2(16.0, 58.0), rect.max - vec2(16.0, 14.0)),
                folder,
                14.0,
                c.muted,
                false,
            );
            response
        })
        .inner;
    accessible(response, &format!("Скачать на {title}: {folder}"), enabled).on_hover_text(folder)
}

pub(super) fn folder_button(ui: &mut egui::Ui, title: &str) -> egui::Response {
    secondary_icon_button(ui, title, Icon::Folder)
}

pub(super) fn secondary_icon_button(ui: &mut egui::Ui, title: &str, icon: Icon) -> egui::Response {
    let c = Palette::ui(ui);
    let galley = ui
        .painter()
        .layout_no_wrap(title.into(), font(16.0, false), c.ink);
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 52.0, 38.0), Sense::click());
    let feedback = motion::feedback(ui, &response, false);
    ui.painter().add(soft_shadow(ui).as_shape(rect, 11));
    wash(
        ui,
        rect,
        11,
        c.surface,
        feedback.color(c.inset, c.tint, c.mint),
        if response.has_focus() {
            c.accent
        } else {
            c.border
        },
    );
    icon.paint(ui, pos2(rect.left() + 20.0, rect.center().y), c.ink);
    ui.painter().galley(
        pos2(rect.left() + 39.0, rect.center().y - galley.size().y / 2.0),
        galley,
        c.ink,
    );
    accessible(response, title, ui.is_enabled())
}

pub(super) fn add_button(ui: &mut egui::Ui, enabled: bool) -> (egui::Response, egui::Response) {
    let (id, rect) = ui.allocate_space(vec2(166.0, 38.0));
    let split = rect.right() - 35.0;
    let file_rect = Rect::from_min_max(rect.min, pos2(split, rect.bottom()));
    let options_rect = Rect::from_min_max(pos2(split, rect.top()), rect.max);
    let (file, options) = ui
        .add_enabled_ui(enabled, |ui| {
            (
                ui.interact(file_rect, id.with("file"), Sense::click()),
                ui.interact(options_rect, id.with("options"), Sense::click()),
            )
        })
        .inner;
    accent_surface(ui, rect, 13, false);
    for (area, response) in [(file_rect, &file), (options_rect, &options)] {
        let open = response.id == options.id
            && egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(response));
        let feedback = motion::feedback(ui, response, open);
        if feedback.hover > 0.0 || feedback.press > 0.0 {
            ui.painter()
                .with_clip_rect(ui.clip_rect().intersect(area))
                .rect_filled(
                    rect,
                    13,
                    feedback.color(
                        Color32::TRANSPARENT,
                        Color32::from_white_alpha(23),
                        Color32::from_black_alpha(28),
                    ),
                );
        }
        if response.enabled() && response.has_focus() {
            ui.painter().rect_stroke(
                area.shrink(2.0),
                9,
                Stroke::new(1.0_f32, Color32::WHITE),
                egui::StrokeKind::Inside,
            );
        }
    }
    let ink = Color32::WHITE;
    Icon::Plus.paint(ui, pos2(rect.left() + 19.0, rect.center().y), ink);
    let text = Rect::from_min_max(rect.min + vec2(36.0, 0.0), rect.max - vec2(39.0, 0.0));
    paint_label(ui, text, "Добавить", 17.0, ink, true);
    ui.painter().line_segment(
        [
            pos2(split, rect.top() + 9.0),
            pos2(split, rect.bottom() - 9.0),
        ],
        Stroke::new(1.0_f32, Color32::from_white_alpha(80)),
    );
    Icon::ChevronDown.paint(ui, pos2(rect.right() - 17.0, rect.center().y), ink);
    (
        accessible(file, "Открыть .torrent-файл", enabled).on_hover_text(format!(
            "Открыть .torrent-файл · {}",
            crate::platform::OPEN_SHORTCUT
        )),
        accessible(options, "Варианты добавления торрента", enabled),
    )
}

pub(super) fn theme_button(
    ui: &mut egui::Ui,
    theme: Theme,
    narrow: bool,
    enabled: bool,
) -> egui::Response {
    let c = Palette::ui(ui);
    let (title, _) = theme_appearance(theme);
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
            let open =
                egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
            let feedback = motion::feedback(ui, &response, open);
            wash(
                ui,
                rect,
                12,
                c.surface,
                feedback.color(c.inset, c.tint, c.mint),
                if response.has_focus() {
                    c.accent
                } else {
                    c.border
                },
            );
            let center = if narrow {
                rect.center()
            } else {
                pos2(rect.left() + 23.0, rect.center().y)
            };
            for (index, option) in [Theme::Automatic, Theme::Light, Theme::Dark]
                .into_iter()
                .enumerate()
            {
                let opacity = motion::transition(
                    ui,
                    response.id.with(("theme-icon", index)),
                    theme == option,
                    0.16,
                );
                if opacity > 0.0 {
                    theme_appearance(option)
                        .1
                        .paint(ui, center, c.ink.gamma_multiply(opacity));
                }
            }
            if !narrow {
                paint_label(
                    ui,
                    Rect::from_min_max(rect.min + vec2(45.0, 0.0), rect.max - vec2(35.0, 0.0)),
                    title,
                    16.0,
                    c.ink,
                    false,
                );
                Icon::ChevronDown.paint(ui, pos2(rect.right() - 19.0, rect.center().y), c.ink);
            }
            response
        })
        .inner;
    accessible(response, &format!("Тема: {title}"), enabled)
        .on_hover_text_at_pointer("Тема оформления и команды окна")
}

pub(super) fn sort_button(ui: &mut egui::Ui, caption: &str, compact: bool) -> egui::Response {
    let c = Palette::ui(ui);
    let text = ui
        .painter()
        .layout_no_wrap(caption.into(), font(16.0, false), c.ink);
    let width = if compact { 32.0 } else { text.size().x + 34.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let feedback = motion::feedback(ui, &response, open || response.has_focus());
    if feedback.hover > 0.0 || feedback.press > 0.0 {
        ui.painter().rect_filled(
            rect,
            8,
            feedback.color(Color32::TRANSPARENT, c.tint, c.mint),
        );
    }
    if !compact {
        ui.painter().galley(
            pos2(rect.left() + 4.0, rect.center().y - text.size().y / 2.0),
            text,
            c.ink,
        );
    }
    Icon::ChevronDown.paint(ui, pos2(rect.right() - 13.0, rect.center().y), c.ink);
    accessible(response, "Сортировка торрентов", true)
        .on_hover_text_at_pointer("Сортировка торрентов")
}

pub(super) fn segments<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    tabs: &[(T, &str)],
    selected: &mut T,
    size: f32,
    height: f32,
) {
    let c = Palette::ui(ui);
    let id = ui.id().with("segment-selection");
    let origin = ui.next_widget_position().to_vec2();
    let padding = if size < 15.0 { 20.0 } else { 34.0 };
    let mut cells = Vec::with_capacity(tabs.len());
    for &(tab, caption) in tabs {
        let regular = ui
            .painter()
            .layout_no_wrap(caption.into(), font(size, false), c.ink);
        let bold = ui
            .painter()
            .layout_no_wrap(caption.into(), font(size, true), Color32::WHITE);
        let minimum = if cells.is_empty() && size >= 15.0 {
            100.0
        } else {
            0.0
        };
        let width = (regular.size().x.max(bold.size().x) + padding).max(minimum);
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
        if response.clicked() {
            *selected = tab;
        }
        let feedback = motion::feedback(ui, &response, false);
        if feedback.hover > 0.0 || feedback.press > 0.0 {
            ui.painter().rect_filled(
                rect,
                8,
                feedback.color(Color32::TRANSPARENT, c.tint, c.mint),
            );
        }
        cells.push((tab, caption, rect, response, regular, bold, feedback));
    }
    let target = cells.iter().find(|cell| cell.0 == *selected);
    let highlight = motion::slide(ui, id, target.map(|cell| cell.2.translate(-origin)))
        .map(|rect| rect.translate(origin));
    if let Some(rect) = highlight {
        let press = target.map_or(0.0, |cell| cell.6.press);
        let rect = rect.shrink(press * 0.7);
        accent_surface(ui, rect, 10, false);
        if press > 0.0 {
            ui.painter()
                .rect_filled(rect, 10, Color32::from_black_alpha((press * 18.0) as u8));
        }
    }
    for (tab, caption, rect, response, regular, bold, _) in cells {
        let active = tab == *selected;
        if active && highlight == Some(rect) {
            ui.painter()
                .galley(rect.center() - bold.size() / 2.0, bold, Color32::WHITE);
        } else {
            let origin = rect.center() - regular.size() / 2.0;
            ui.painter().galley(origin, regular.clone(), c.ink);
            if let Some(pill) = highlight.filter(|pill| pill.intersects(rect)) {
                ui.painter()
                    .with_clip_rect(ui.clip_rect().intersect(pill.shrink(2.0)))
                    .galley_with_override_text_color(origin, regular, Color32::WHITE);
            }
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(1.0),
                9,
                Stroke::new(1.0_f32, c.accent),
                egui::StrokeKind::Inside,
            );
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Button, true, active, caption)
        });
        pointing(response);
    }
}
