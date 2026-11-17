use super::{
    Desktop, Palette, action, details, draw_badge, label, menus, motion, paint_label, rate, size,
    status, wash,
};
use crate::library::{Command, Row, State};
use eframe::egui::{self, Color32, Rect, Sense, Stroke, pos2, vec2};
use torrent_engine::Phase;

use super::controls::pointing;
use super::list::{Column, Filter, Presentation};
use super::metrics::{complete, peer_counts};
use super::shell::Icon;

const ROW_HEIGHT: f32 = 60.0;
const MIN_WIDTH: f32 = 800.0;
const HEADINGS: [&str; 5] = ["Название", "Прогресс", "Скорость", "Осталось", ""];
const SORT_COLUMNS: [Column; 4] = [
    Column::Name,
    Column::Progress,
    Column::Down,
    Column::Remaining,
];
const SORT_OPTIONS: [(&str, Column); 9] = [
    ("Название", Column::Name),
    ("Размер", Column::Size),
    ("Прогресс", Column::Progress),
    ("Состояние", Column::State),
    ("Скачивание", Column::Down),
    ("Отдача", Column::Up),
    ("Осталось", Column::Remaining),
    ("Сиды", Column::Seeds),
    ("Личи", Column::Leeches),
];

fn columns(row: Rect) -> [Rect; HEADINGS.len()] {
    let inner = row.shrink2(vec2(10.0, 0.0));
    let flexible = (row.width() - 400.0).max(370.0);
    let widths = [flexible * 0.56, flexible * 0.44, 114.0, 140.0, 94.0];
    let mut x = inner.left();
    widths.map(|width| {
        let rect = Rect::from_min_size(pos2(x, inner.top()), vec2(width, inner.height()));
        x += width + 8.0;
        rect
    })
}

fn rule(ui: &egui::Ui, rect: Rect, color: Color32) {
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0_f32, color),
    );
}

fn progress_for(row: &Row) -> (bool, f32, String) {
    let p = &row.progress;
    let known = p.total > 0 || !p.files.is_empty() || p.phase == Phase::Seeding;
    let finished = complete(row);
    let fraction = if finished {
        1.0
    } else {
        p.verified as f64 / p.total.max(1) as f64
    };
    let percent = if !known && row.state != State::Failed {
        "—".into()
    } else if finished {
        "100%".into()
    } else {
        format!("{}%", (fraction * 100.0).round().clamp(0.0, 99.0) as u8)
    };
    (known, fraction as f32, percent)
}

fn progress_bar(ui: &egui::Ui, bar: Rect, fraction: f32, ink: Color32) {
    let c = Palette::ui(ui);
    let radius = (bar.height() / 2.0) as u8;
    ui.painter().rect_filled(bar, radius, c.border);
    if fraction > 0.0 {
        let fill = Rect::from_min_size(bar.min, vec2(bar.width() * fraction, bar.height()));
        if ink == c.accent {
            super::controls::accent_surface(ui, fill, radius, false);
        } else {
            ui.painter().rect_filled(fill, radius, ink);
        }
    }
}

fn sort_arrow(ui: &egui::Ui, center: egui::Pos2, down: bool, ink: Color32) {
    let sign = if down { 1.0 } else { -1.0 };
    ui.painter().line(
        vec![
            center + vec2(-2.7, -sign),
            center + vec2(0.0, sign * 1.5),
            center + vec2(2.7, -sign),
        ],
        Stroke::new(1.25_f32, ink),
    );
}

fn task_card(ui: &mut egui::Ui, rect: Rect, row: &Row, selected: bool) -> egui::Response {
    let c = Palette::ui(ui);
    let split = rect.right() - 34.0;
    let body = ui.interact(rect, ui.id().with("card"), Sense::click());
    let p = &row.progress;
    body.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &p.name)
    });
    if !ui.is_rect_visible(rect) {
        return body;
    }
    let feedback = motion::feedback(ui, &body, false);
    let selection = motion::transition(ui, body.id.with("selected"), selected, 0.18);
    let top = feedback
        .color(c.surface_top, c.tint, c.mint)
        .lerp_to_gamma(c.mint.lerp_to_gamma(c.accent, 0.09), selection);
    let bottom = c.surface.lerp_to_gamma(c.mint, selection);
    let border = c
        .border
        .lerp_to_gamma(c.accent.gamma_multiply(0.55), selection);
    super::appearance::glass(
        ui,
        rect,
        11,
        top,
        bottom,
        if body.has_focus() { c.accent } else { border },
    );
    let (state, tint, ink) = status(row, c);
    let tile = Rect::from_min_size(rect.min + vec2(12.0, 12.0), vec2(34.0, 34.0));
    wash(ui, tile, 8, tint.lerp_to_gamma(ink, 0.10), tint, c.border);
    Icon::Package.paint(ui, tile.center(), ink);
    let title = Rect::from_min_max(
        rect.min + vec2(55.0, 10.0),
        pos2(split - 4.0, rect.top() + 31.0),
    );
    paint_label(ui, title, &p.name, 14.0, c.ink, true);
    let (known, fraction, percent) = progress_for(row);
    let caption = if known {
        format!("{state}  ·  {}", size(p.total))
    } else {
        state.to_owned()
    };
    paint_label(
        ui,
        title.translate(vec2(0.0, 22.0)),
        &caption,
        12.0,
        ink,
        false,
    );
    let progress = Rect::from_min_max(
        rect.min + vec2(12.0, 65.0),
        pos2(rect.right() - 56.0, rect.top() + 71.0),
    );
    progress_bar(ui, progress, fraction, ink);
    let value = Rect::from_min_max(
        pos2(progress.right() + 8.0, rect.top() + 58.0),
        pos2(rect.right() - 9.0, rect.top() + 78.0),
    );
    paint_label(ui, value, &percent, 12.0, c.ink, true);
    for (i, (icon, bytes, color)) in [
        (Icon::Down, p.down_rate, c.accent),
        (Icon::Up, p.up_rate, c.violet),
    ]
    .into_iter()
    .enumerate()
    {
        let origin = rect.min + vec2(20.0 + i as f32 * rect.width() * 0.5, 89.0);
        icon.paint(ui, origin, color);
        let text = Rect::from_min_size(
            origin + vec2(12.0, -9.0),
            vec2(rect.width() * 0.5 - 36.0, 18.0),
        );
        paint_label(ui, text, &rate(bytes), 12.0, c.muted, false);
    }
    pointing(body).on_hover_text_at_pointer(format!("{}\n{caption} · {percent}", p.name))
}

fn task_row(
    ui: &mut egui::Ui,
    width: f32,
    row: &Row,
    selected: bool,
    ready: bool,
    commands: &tokio::sync::mpsc::UnboundedSender<Command>,
) -> (egui::Response, egui::Response) {
    let c = Palette::ui(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::hover());
    let [name, progress, speed, eta, actions] = columns(rect);
    let retry_label = row.state == State::Failed && width >= 960.0;
    let action_width = if retry_label { 132.0 } else { 34.0 };
    let action_right = actions.right() - 54.0;
    // Inline controls have their own hit areas and never toggle selection.
    let response = ui.interact(
        Rect::from_min_max(
            rect.min,
            pos2(
                (actions.left() - 4.0).min(action_right - action_width - 4.0),
                rect.bottom(),
            ),
        ),
        ui.id().with("row"),
        Sense::click(),
    );
    let p = &row.progress;
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &p.name)
    });
    let background = rect.shrink2(vec2(1.0, 2.0));
    let selection = motion::transition(ui, response.id.with("selected"), selected, 0.18);
    let feedback = motion::feedback(ui, &response, response.has_focus());
    if selection > 0.0 || feedback.hover > 0.0 || feedback.press > 0.0 {
        let fill = feedback.color(Color32::TRANSPARENT, c.tint, c.mint);
        ui.painter()
            .rect_filled(background, 10, fill.lerp_to_gamma(c.mint, selection));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            background,
            10,
            Stroke::new(1.0_f32, c.accent),
            egui::StrokeKind::Inside,
        );
    }
    rule(ui, background.shrink2(vec2(9.0, 0.0)), c.border);
    let (caption, _, ink) = status(row, c);
    let tile = Rect::from_center_size(pos2(name.left() + 16.0, name.center().y), vec2(32.0, 34.0));
    super::file_icon(ui, tile, p.files.len() > 1 || !p.name.contains('.'));
    let title = Rect::from_min_max(
        pos2(name.left() + 51.0, name.center().y - 22.0),
        pos2(name.right(), name.center().y + 2.0),
    );
    paint_label(ui, title, &p.name, 18.0, c.ink, true);
    let (known, fraction, percent) = progress_for(row);
    let subtitle = if row.state == State::Failed && !row.error.is_empty() {
        row.error.clone()
    } else if known {
        format!("{caption} · {} из {}", size(p.verified), size(p.total))
    } else {
        caption.into()
    };
    let mut subtitle_rect = Rect::from_min_max(
        pos2(title.left(), name.center().y + 2.0),
        pos2(title.right(), name.center().y + 22.0),
    );
    let status_icon = match (row.state, p.phase) {
        (State::Paused, _) => Some(Icon::Pause),
        (State::Failed, _) => Some(Icon::Alert),
        (State::Running, Phase::Downloading) => Some(Icon::Down),
        (State::Running, Phase::Seeding) => Some(Icon::Up),
        _ => None,
    };
    if let Some(icon) = status_icon {
        icon.paint_small(
            ui,
            pos2(subtitle_rect.left() + 7.0, subtitle_rect.center().y),
            ink,
        );
        subtitle_rect.min.x += 20.0;
    }
    paint_label(
        ui,
        subtitle_rect,
        &subtitle,
        15.0,
        if row.state == State::Failed {
            c.red
        } else {
            c.muted
        },
        false,
    );
    let y = progress.center().y;
    let value = Rect::from_min_size(pos2(progress.right() - 49.0, y - 11.0), vec2(49.0, 22.0));
    paint_label(ui, value, &percent, 16.0, c.ink, false);
    progress_bar(
        ui,
        Rect::from_min_size(
            pos2(progress.left(), y - 5.0),
            vec2(progress.width() - 57.0, 10.0),
        ),
        fraction,
        ink,
    );
    let downloading = row.state == State::Running && p.down_rate > 0;
    let uploading = row.state == State::Running && p.up_rate > 0;
    let mut speed_cell = speed;
    let speed_text = if downloading {
        rate(p.down_rate)
    } else if uploading {
        Icon::Up.paint_small(ui, pos2(speed.left() + 6.0, speed.center().y), c.green);
        speed_cell.min.x += 18.0;
        rate(p.up_rate)
    } else {
        "—".into()
    };
    paint_label(ui, speed_cell, &speed_text, 16.0, c.ink, false);
    let mut eta_cell = eta;
    if retry_label {
        eta_cell.max.x = eta_cell.max.x.min(action_right - action_width - 8.0);
    }
    paint_label(ui, eta_cell, &details::eta(row), 16.0, c.ink, false);
    let (hint, command) = match row.state {
        State::Running => ("Пауза", Some(Command::Pause(row.id.clone()))),
        State::Paused => ("Продолжить", Some(Command::Resume(row.id.clone()))),
        State::Failed => ("Повторить", Some(Command::Resume(row.id.clone()))),
        State::Pausing | State::Removing => ("Подождите…", None),
    };
    let button = Rect::from_center_size(
        pos2(action_right - action_width / 2.0, actions.center().y),
        vec2(action_width, 34.0),
    );
    let enabled = ready && command.is_some();
    let action_id = ui.id().with("quick-action");
    let response_action = ui
        .add_enabled_ui(enabled, |ui| {
            pointing(ui.interact(button, action_id, Sense::click()))
        })
        .inner;
    if !retry_label {
        let icon = match row.state {
            State::Paused => Icon::Play,
            State::Failed => Icon::Retry,
            State::Running | State::Pausing | State::Removing => Icon::Pause,
        };
        super::controls::round_action(ui, button, &response_action, icon);
    } else {
        let feedback = motion::feedback(ui, &response_action, false);
        let button = button.shrink(feedback.press * 0.7);
        ui.painter()
            .add(super::controls::soft_shadow(ui).as_shape(button, 12));
        wash(
            ui,
            button,
            12,
            c.surface,
            feedback.color(c.inset, c.tint, c.mint),
            c.muted.lerp_to_gamma(c.border, 0.74),
        );
        let ink = if enabled { c.ink } else { c.muted };
        let galley = ui
            .painter()
            .layout_no_wrap(hint.into(), super::font(15.0, false), ink);
        Icon::Retry.paint(ui, pos2(button.left() + 19.0, button.center().y), ink);
        ui.painter().galley(
            button.center() + vec2(9.0, 0.0) - galley.size() / 2.0,
            galley,
            ink,
        );
    }
    response_action
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, hint));
    if ready
        && response_action.on_hover_text_at_pointer(hint).clicked()
        && let Some(command) = command
    {
        let _ = commands.send(command);
    }
    let menu = pointing(ui.put(
        Rect::from_center_size(
            pos2(actions.right() - 14.0, actions.center().y),
            vec2(28.0, 32.0),
        ),
        egui::Button::new(label("⋯", 21.0, c.ink, true)).frame(false),
    ))
    .on_hover_text_at_pointer("Действия с торрентом");
    let [seeds, leeches] = peer_counts(row);
    let response = pointing(response).on_hover_text_at_pointer(format!(
        "{}\n{}\n↓ {} · ↑ {}\nСиды: {seeds} · Личи: {leeches}{}",
        p.name,
        subtitle,
        rate(p.down_rate),
        rate(p.up_rate),
        row.tag
            .as_ref()
            .map_or_else(String::new, |tag| format!("\nМетка: {tag}"))
    ));
    (response, menu)
}

impl Desktop {
    pub(super) fn sorting_menu(&mut self, ui: &mut egui::Ui) {
        let caption = self.list.sort.map_or(
            "По дате добавления".to_owned(),
            |(key, reverse)| {
                let name = SORT_OPTIONS
                    .iter()
                    .find(|(_, column)| *column == key)
                    .map_or("", |(title, _)| *title);
                format!("{name} {}", if reverse { "↓" } else { "↑" })
            },
        );
        let compact = ui.available_width() < 150.0;
        let response = super::controls::sort_button(ui, &caption, compact);
        menus::show(
            egui::Popup::menu(&response).align(egui::emath::RectAlign::BOTTOM_END),
            206.0,
            |ui| {
                if menus::choice(ui, "По дате добавления", None, self.list.sort.is_none())
                {
                    self.list.sort = None;
                }
                menus::divider(ui);
                for (title, column) in SORT_OPTIONS {
                    let current = self.list.sort.filter(|(key, _)| *key == column);
                    let caption = match current {
                        Some((_, true)) => format!("{title} ↓"),
                        Some((_, false)) => format!("{title} ↑"),
                        None => title.to_owned(),
                    };
                    if menus::choice(ui, &caption, None, current.is_some()) {
                        self.list.sort_by(column);
                    }
                }
            },
        );
    }

    pub(super) fn presentation_switch(&mut self, ui: &mut egui::Ui, rows: &[&Row]) {
        let c = Palette::ui(ui);
        let (rect, response) = ui.allocate_exact_size(vec2(46.0, 36.0), Sense::click());
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
        let feedback = motion::feedback(ui, &response, open);
        wash(
            ui,
            rect,
            11,
            c.surface_top,
            feedback.color(c.surface, c.tint, c.mint),
            if response.has_focus() {
                c.accent
            } else {
                c.border
            },
        );
        let cards = motion::transition(
            ui,
            response.id.with("cards"),
            self.list.presentation == Presentation::Cards,
            0.16,
        );
        if cards < 1.0 {
            Icon::List.paint(ui, rect.center(), c.ink.gamma_multiply(1.0 - cards));
        }
        if cards > 0.0 {
            Icon::Grid.paint(ui, rect.center(), c.ink.gamma_multiply(cards));
        }
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Вид списка")
        });
        let response = pointing(response).on_hover_text_at_pointer("Вид списка");
        menus::show(
            egui::Popup::menu(&response).align(egui::emath::RectAlign::BOTTOM_END),
            226.0,
            |ui| {
                for (mode, title, icon) in [
                    (Presentation::Table, "Таблица", Icon::List),
                    (Presentation::Cards, "Карточки", Icon::Grid),
                ] {
                    if menus::choice(ui, title, Some(icon), self.list.presentation == mode) {
                        self.list.presentation = mode;
                    }
                }
                menus::divider(ui);
                let all = !rows.is_empty() && rows.iter().all(|row| self.list.contains(row));
                let title = if all {
                    "Снять выделение"
                } else {
                    "Выбрать видимые"
                };
                if menus::item(ui, title, Some(Icon::Check), !rows.is_empty()) {
                    self.list.toggle_visible(rows);
                }
            },
        );
    }

    pub(super) fn cards(&mut self, ui: &mut egui::Ui, rows: &[&Row], ready: bool, filtering: bool) {
        if rows.is_empty() {
            self.empty_state(ui, ready, filtering);
            return;
        }
        const GAP: f32 = 10.0;
        const HEIGHT: f32 = 105.0;
        egui::Frame::new().inner_margin(10).show(ui, |ui| {
            let columns = ((ui.available_width() + GAP) / (264.0 + GAP))
                .floor()
                .max(1.0) as usize;
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            egui::ScrollArea::vertical()
                .id_salt("task-cards")
                .auto_shrink([false, false])
                .show_rows(ui, HEIGHT, rows.len().div_ceil(columns), |ui, lines| {
                    let width =
                        (ui.available_width() - (columns - 1) as f32 * GAP) / columns as f32;
                    for line in lines {
                        ui.horizontal(|ui| {
                            let first = line * columns;
                            for index in first..(first + columns).min(rows.len()) {
                                let row = rows[index];
                                let selected = self.list.contains(row);
                                let response = ui
                                    .push_id(&row.id, |ui| {
                                        let (rect, _) = ui.allocate_exact_size(
                                            vec2(width, HEIGHT),
                                            Sense::hover(),
                                        );
                                        task_card(ui, rect, row, selected)
                                    })
                                    .inner;
                                self.task_interaction(ui, rows, index, selected, response);
                            }
                        });
                    }
                });
        });
    }

    pub(super) fn tasks(&mut self, ui: &mut egui::Ui, rows: &[&Row], ready: bool, filtering: bool) {
        let c = Palette::ui(ui);
        let visible_width = ui.available_width();
        ui.spacing_mut().item_spacing.y = 0.0;
        if rows.is_empty() {
            self.empty_state(ui, ready, filtering);
            return;
        }
        let (header, _) = ui.allocate_exact_size(vec2(visible_width, 34.0), Sense::hover());
        let scroll = egui::ScrollArea::both()
            .id_salt("tasks")
            .auto_shrink([false, false])
            .show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
                let width = ui.available_width().max(MIN_WIDTH);
                ui.set_min_width(width);
                for index in range {
                    let row = rows[index];
                    let selected = self.list.contains(row);
                    let (response, menu) = ui
                        .push_id(&row.id, |ui| {
                            task_row(
                                ui,
                                width,
                                row,
                                selected,
                                ready && !self.dialogs.active(),
                                &self.commands,
                            )
                        })
                        .inner;
                    self.task_interaction(ui, rows, index, selected, response);
                    if menu.clicked() && !selected {
                        self.list.select(rows, index, false, false);
                    }
                    menus::show(
                        egui::Popup::menu(&menu).align(egui::emath::RectAlign::BOTTOM_END),
                        306.0,
                        |ui| {
                            self.context_actions(ui, &[row]);
                        },
                    );
                }
            });
        rule(ui, header, c.border);
        let head = Rect::from_min_size(
            header.min - vec2(scroll.state.offset.x, 0.0),
            vec2(scroll.content_size.x, header.height()),
        );
        ui.scope(|ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(header));
            for (i, ((rect, title), column)) in columns(head)
                .into_iter()
                .zip(HEADINGS)
                .zip(SORT_COLUMNS)
                .enumerate()
            {
                let response =
                    pointing(ui.interact(rect, ui.id().with(("sort", i)), Sense::click()));
                let sort = self.list.sort.filter(|(key, _)| *key == column);
                let ink = if sort.is_some() || response.hovered() {
                    c.accent
                } else {
                    c.ink
                };
                let text =
                    ui.painter()
                        .layout_no_wrap(title.to_owned(), super::font(16.0, false), ink);
                let center = pos2(
                    (rect.left() + text.size().x + 8.0).min(rect.right() - 4.0),
                    head.center().y,
                );
                let bounds = Rect::from_min_max(rect.min, pos2(center.x - 4.0, rect.bottom()));
                // Align the font's line box, so descenders don't shift a heading vertically.
                let origin = pos2(rect.left(), head.center().y - text.size().y / 2.0);
                ui.painter()
                    .with_clip_rect(ui.clip_rect().intersect(bounds))
                    .galley(origin, text, ink);
                if let Some((_, descending)) = sort {
                    sort_arrow(ui, center, descending, ink);
                }

                if response.clicked() {
                    self.list.sort_by(column);
                    ui.ctx().request_repaint();
                }
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        format!("Сортировать по колонке {title}"),
                    )
                });
                response.on_hover_text_at_pointer(
                    if matches!(column, Column::Seeds | Column::Leeches) {
                        "Сортировать · подключённые / доступные по ответам трекеров"
                    } else {
                        "Сортировать по этой колонке"
                    },
                );
            }
        });
    }

    fn task_interaction(
        &mut self,
        ui: &egui::Ui,
        rows: &[&Row],
        index: usize,
        selected: bool,
        response: egui::Response,
    ) {
        if response.clicked() {
            let modifiers = ui.input(|input| input.modifiers);
            self.list
                .select(rows, index, modifiers.command, modifiers.shift);
            ui.ctx().request_repaint();
        } else if response.secondary_clicked() && !selected {
            self.list.select(rows, index, false, false);
            ui.ctx().request_repaint();
        }
        menus::show(egui::Popup::context_menu(&response), 306.0, |ui| {
            let selected: Vec<_> = rows
                .iter()
                .copied()
                .filter(|row| self.list.contains(row))
                .collect();
            self.context_actions(ui, &selected);
        });
    }

    fn empty_state(&mut self, ui: &mut egui::Ui, ready: bool, filtering: bool) {
        let c = Palette::ui(ui);
        let height = ui.available_height();
        ui.set_min_size(ui.available_size());
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.add_space(((height - 152.0) / 2.0).max(8.0));
            let (icon, _) = ui.allocate_exact_size(vec2(64.0, 64.0), Sense::hover());
            if filtering {
                draw_badge(ui, icon, c.mint, c.accent);
            } else {
                crate::branding::paint_icon(ui, icon);
            }
            if filtering {
                ui.label(label("Ничего не найдено", 19.0, c.ink, true));
                if action(ui, "Очистить поиск", true, false).clicked() {
                    self.search.clear();
                    ui.ctx().request_repaint();
                }
            } else if ready && (self.list.filter != Filter::All || self.list.tag.is_some()) {
                ui.label(label("В этом разделе нет торрентов", 19.0, c.ink, true));
            } else if ready {
                ui.label(label("Пока нет торрентов", 19.0, c.ink, true));
                ui.label(label(
                    "Откройте .torrent или добавьте magnet-ссылку.",
                    13.0,
                    c.muted,
                    false,
                ));
                if action(ui, "Открыть .torrent…", self.can_add(), false).clicked() {
                    self.open_torrent(ui.ctx());
                }
            } else {
                ui.label(label("Открываем список загрузок", 19.0, c.ink, true));
            }
        });
    }
}
