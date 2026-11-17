use super::{Desktop, Palette, display_path, label, paint_label, rate, size, status};
use super::{controls, menus, shell::Icon};
use crate::library::{Command, Row, State};
use eframe::egui::{self, Align, Layout, Rect, Sense, Stroke, pos2, vec2};
use std::time::Duration;
use torrent_engine::{Phase, TrackerStatus};

mod files;
mod journal;
mod speed;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DetailTab {
    Files,
    Info,
    Peers,
    Trackers,
    Speed,
    Journal,
}

impl Desktop {
    pub(super) fn inspect_files(&self, row: &Row) {
        if row.state == State::Paused
            && row.progress.files.is_empty()
            && !row.inspecting_files
            && row.files_note.is_none()
        {
            let _ = self.commands.send(Command::InspectFiles(row.id.clone()));
        }
    }

    pub(super) fn detail_panel(&mut self, ui: &mut egui::Ui, row: &Row) {
        let c = Palette::ui(ui);
        let p = &row.progress;
        let compact = ui.available_height() < 165.0;
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if controls::icon_button(ui, Icon::Close, "Закрыть подробности", true, false)
                    .on_hover_text_at_pointer("Закрыть подробности · Esc")
                    .clicked()
                {
                    self.list.clear();
                }
                let (icon, caption, command) = match row.state {
                    State::Running => (Icon::Pause, "Пауза", Some(Command::Pause(row.id.clone()))),
                    State::Paused => (
                        Icon::Play,
                        "Продолжить",
                        Some(Command::Resume(row.id.clone())),
                    ),
                    State::Failed => (
                        Icon::Retry,
                        "Повторить",
                        Some(Command::Resume(row.id.clone())),
                    ),
                    State::Pausing | State::Removing => (Icon::Pause, "Подождите…", None),
                };
                if controls::icon_button(ui, icon, caption, command.is_some(), true).clicked()
                    && let Some(command) = command
                {
                    let _ = self.commands.send(command);
                }
                let folder_title = if ui.available_width() > 400.0 {
                    "Открыть папку"
                } else {
                    "Папка"
                };
                if controls::folder_button(ui, folder_title)
                    .on_hover_text_at_pointer(display_path(&row.folder))
                    .clicked()
                {
                    self.open_folder(&row.folder);
                }
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(label(&p.name, 23.0, c.ink, true)).truncate())
                        .on_hover_text_at_pointer(&p.name);
                });
            });
        });
        ui.add_space(if compact { 4.0 } else { 6.0 });
        let info_open = self.detail_tab == DetailTab::Info;
        let tab_font = if ui.available_width() < 620.0 {
            13.0
        } else {
            15.0
        };
        egui::Frame::new()
            .fill(c.inset)
            .corner_radius(10)
            .shadow(controls::soft_shadow(ui))
            .inner_margin(3)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().button_padding = vec2(12.0, 5.0);
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let tabs = [
                        if info_open {
                            (DetailTab::Files, "К файлам")
                        } else {
                            (DetailTab::Files, "Файлы")
                        },
                        (DetailTab::Peers, "Пиры"),
                        (DetailTab::Trackers, "Трекеры"),
                        (DetailTab::Speed, "Скорость"),
                        (DetailTab::Journal, "Журнал"),
                    ];
                    controls::segments(
                        ui,
                        &tabs,
                        &mut self.detail_tab,
                        tab_font,
                        if compact { 26.0 } else { 31.0 },
                    );
                });
            });
        ui.add_space(6.0);
        ui.push_id(&row.id, |ui| match self.detail_tab {
            DetailTab::Files => files::show(ui, row),
            DetailTab::Info => {
                egui::ScrollArea::vertical()
                    .id_salt("info")
                    .show(ui, |ui| info(ui, row, || self.open_folder(&row.folder)));
            }
            DetailTab::Peers => peers(ui, row),
            DetailTab::Trackers => trackers(ui, row),
            DetailTab::Speed => speed::show(ui, row),
            DetailTab::Journal => journal::show(ui, row),
        });
    }
}

pub(super) fn eta(row: &Row) -> String {
    let p = &row.progress;
    if row.state == State::Running && p.verified < p.total {
        p.eta().map(duration).unwrap_or_else(|| "—".into())
    } else {
        "—".into()
    }
}

fn duration(duration: Duration) -> String {
    let secs = duration.as_secs();
    let days = secs / 86_400;
    let hours = secs / 3600 % 24;
    let minutes = secs / 60 % 60;
    if days > 0 {
        format!("{days} д {hours} ч")
    } else if hours > 0 {
        format!("{hours} ч {minutes} мин")
    } else if minutes > 0 {
        format!("{minutes} мин {} с", secs % 60)
    } else {
        format!("{secs} с")
    }
}

fn empty(ui: &mut egui::Ui, text: &str) {
    let colors = Palette::ui(ui);
    ui.add(egui::Label::new(label(text, 13.0, colors.muted, false)).wrap());
}

fn cells(rect: Rect, headers: &[(&str, f32)]) -> Vec<Rect> {
    let gap = 8.0;
    let inner = rect.shrink2(vec2(6.0, 0.0));
    let unit = (inner.width() - gap * (headers.len() - 1) as f32).max(0.0)
        / headers.iter().map(|(_, weight)| weight).sum::<f32>();
    let mut x = inner.left();
    headers
        .iter()
        .map(|(_, weight)| {
            let width = weight * unit;
            let cell = Rect::from_min_size(pos2(x, inner.top()), vec2(width, inner.height()));
            x += width + gap;
            cell
        })
        .collect()
}

fn table(
    ui: &mut egui::Ui,
    headers: &[(&str, f32)],
    len: usize,
    height: f32,
    mut render: impl FnMut(&mut egui::Ui, usize, &[Rect], egui::Response),
) {
    let colors = Palette::ui(ui);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::hover());
        let scroll = egui::ScrollArea::vertical()
            .id_salt(headers[0].0)
            .max_height(ui.available_height().max(0.0))
            .auto_shrink([false, true])
            .show_rows(ui, height, len, |ui, visible| {
                for index in visible {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                    if response.hovered() {
                        ui.painter().rect_filled(rect, 5.0, colors.surface);
                    }
                    render(ui, index, &cells(rect, headers), response);
                    rule(ui, rect);
                }
            });

        let head = Rect::from_min_size(head.min, vec2(scroll.inner_rect.width(), head.height()));
        for (cell, (text, _)) in cells(head, headers).into_iter().zip(headers) {
            paint_label(ui, cell, text, 15.0, colors.ink, false);
        }
        rule(ui, head);
    });
}

fn rule(ui: &egui::Ui, rect: Rect) {
    let colors = Palette::ui(ui);
    ui.painter().line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0_f32, colors.border),
    );
}

fn line(ui: &egui::Ui, rect: Rect, value: &str) {
    let colors = Palette::ui(ui);
    paint_label(ui, rect, value, 16.0, colors.ink, false);
}

fn titled_cell(ui: &egui::Ui, rect: Rect, title: &str, caption: &str) {
    let colors = Palette::ui(ui);
    let top = Rect::from_min_size(rect.min + vec2(0.0, 4.0), vec2(rect.width(), 20.0));
    paint_label(ui, top, title, 13.0, colors.ink, true);
    paint_label(
        ui,
        top.translate(vec2(0.0, 19.0)),
        caption,
        11.0,
        colors.muted,
        false,
    );
}

fn bar(ui: &egui::Ui, rect: Rect, fraction: f32) {
    let colors = Palette::ui(ui);
    let radius = (rect.height() / 2.0) as u8;
    ui.painter().rect_filled(rect, radius, colors.border);
    if fraction > 0.0 {
        let fill = Rect::from_min_size(
            rect.min,
            vec2(rect.width() * fraction.clamp(0.0, 1.0), rect.height()),
        );
        controls::accent_surface(ui, fill, radius, false);
    }
}

fn info(ui: &mut egui::Ui, row: &Row, open_folder: impl FnOnce()) {
    let colors = Palette::ui(ui);
    let p = &row.progress;
    let progress = verified_fraction(row);
    let have_metadata = progress.is_some();
    ui.spacing_mut().item_spacing.y = 3.0;
    let elapsed = p.elapsed.as_secs_f64();
    let average = |bytes| {
        if elapsed > 0.0 {
            rate((bytes as f64 / elapsed) as u64)
        } else {
            "—".into()
        }
    };
    let ratio = if p.downloaded > 0 {
        format!("{:.3}", p.uploaded as f64 / p.downloaded as f64).replace('.', ",")
    } else {
        "—".into()
    };
    let seeders = p
        .peer_details
        .iter()
        .filter(|peer| p.piece_count > 0 && peer.pieces == Some(p.piece_count))
        .count();
    let start = ui.cursor().min;
    let divider = start.x + ui.available_width() / 2.0;
    ui.columns(2, |columns| {
        info_line(&mut columns[0], "Состояние", status(row, colors).0);
        if let Some(fraction) = progress {
            columns[0].horizontal(|ui| {
                info_key(ui, "Прогресс");
                ui.label(label(progress_text(fraction), 13.0, colors.ink, true));
                let (rect, _) = ui.allocate_exact_size(
                    vec2(ui.available_width().min(240.0), 6.0),
                    Sense::hover(),
                );
                bar(ui, rect, fraction as f32);
            });
            info_line(
                &mut columns[0],
                "Проверено",
                &format!("{} из {}", size(p.verified), size(p.total)),
            );
        }
        for (name, value) in [
            (
                "Общий размер",
                if have_metadata {
                    size(p.total)
                } else {
                    "—".into()
                },
            ),
            ("Осталось", eta(row)),
            ("Принято за сеанс", size(p.downloaded)),
            ("Отдано за сеанс", size(p.uploaded)),
            ("Соотношение за сеанс", ratio),
        ] {
            info_line(&mut columns[0], name, &value);
        }
        columns[1].label(label("Сеанс", 13.0, colors.ink, true));
        for (name, value) in [
            (
                "Приём",
                format!(
                    "{}  ·  средняя {}",
                    rate(p.down_rate),
                    average(p.downloaded)
                ),
            ),
            (
                "Отдача",
                format!("{}  ·  средняя {}", rate(p.up_rate), average(p.uploaded)),
            ),
            (
                "Пиры подключены / найдены",
                format!("{} / {}", p.peers, p.known_peers),
            ),
            ("Подключённые сиды", seeders.to_string()),
            (
                "Проверено частей",
                if have_metadata {
                    format!("{} из {}", p.verified_pieces, p.piece_count)
                } else {
                    "—".into()
                },
            ),
            (
                "Размер части",
                if have_metadata {
                    size(p.piece_length as u64)
                } else {
                    "—".into()
                },
            ),
            ("Длительность сеанса", duration(p.elapsed)),
        ] {
            info_line(&mut columns[1], name, &value);
        }
    });
    ui.painter().line_segment(
        [
            pos2(divider, start.y),
            pos2(divider, ui.cursor().top() - 3.0),
        ],
        Stroke::new(1.0_f32, colors.border),
    );
    ui.add_space(3.0);
    info_line(ui, "Добавлен", row.added_at.as_deref().unwrap_or("—"));
    let hash = p
        .info_hash
        .as_ref()
        .map(torrent_engine::hex)
        .unwrap_or_else(|| row.id.clone());
    let hash_row = info_line(ui, "Хеш (SHA-1)", &hash);
    menus::show(egui::Popup::context_menu(&hash_row), 230.0, |ui| {
        if menus::item(ui, "Копировать info hash", Some(Icon::File), true) {
            ui.ctx().copy_text(hash);
        }
    });
    let path = display_path(&row.folder);
    let folder_row = info_line(ui, "Папка", &path);
    menus::show(egui::Popup::context_menu(&folder_row), 246.0, |ui| {
        if menus::item(ui, "Открыть папку загрузки", Some(Icon::Folder), true) {
            open_folder();
        }
        if menus::item(ui, "Копировать путь", Some(Icon::File), true) {
            ui.ctx().copy_text(path);
        }
    });
}

fn verified_fraction(row: &Row) -> Option<f64> {
    let p = &row.progress;
    (p.piece_length > 0 || p.total > 0 || p.phase == Phase::Seeding).then(|| {
        if p.total == 0 || super::metrics::complete(row) {
            1.0
        } else {
            (p.verified as f64 / p.total as f64).min(1.0 - f64::EPSILON)
        }
    })
}

fn progress_text(fraction: f64) -> String {
    let percent = if fraction == 1.0 {
        100.0
    } else {
        (fraction * 100.0).min(99.9)
    };
    format!("{percent:.1}%").replace('.', ",")
}

fn info_line(ui: &mut egui::Ui, name: &str, value: &str) -> egui::Response {
    let c = Palette::ui(ui);
    ui.horizontal(|ui| {
        info_key(ui, name);
        ui.add(
            egui::Label::new(label(value, 12.0, c.ink, false))
                .wrap()
                .selectable(true),
        )
        .on_hover_text_at_pointer(value)
    })
    .inner
}

fn info_key(ui: &mut egui::Ui, name: &str) {
    let c = Palette::ui(ui);
    let width = (ui.available_width() * 0.51).min(170.0);
    let (rect, response) = ui.allocate_exact_size(vec2(width, 17.0), Sense::hover());
    paint_label(ui, rect, name, 12.0, c.muted, false);
    response.on_hover_text_at_pointer(name);
}

fn peers(ui: &mut egui::Ui, row: &Row) {
    let p = &row.progress;
    if p.peer_details.is_empty() {
        empty(ui, "Сейчас нет подключённых пиров.");
        return;
    }
    let headers = [
        ("Пир", 2.0),
        ("Клиент", 1.5),
        ("Готово", 0.8),
        ("Приём", 1.0),
        ("Отдача", 1.0),
        ("Принято", 1.0),
        ("Отдано", 1.0),
    ];
    table(
        ui,
        &headers,
        p.peer_details.len(),
        46.0,
        |ui, index, columns, response| {
            let peer = &p.peer_details[index];
            let address = peer.address.to_string();
            let direction = if peer.incoming {
                "Входящее"
            } else {
                "Исходящее"
            };
            let caption = if peer.choked {
                format!("{direction} · запросы приостановлены пиром")
            } else {
                direction.to_owned()
            };
            titled_cell(ui, columns[0], &address, &caption);
            let percent = peer.pieces.filter(|_| p.piece_count > 0).map_or_else(
                || "—".into(),
                |pieces| {
                    format!("{:.1}%", 100.0 * pieces as f64 / p.piece_count as f64)
                        .replace('.', ",")
                },
            );
            let client = peer.client.as_deref().unwrap_or("—");
            for (column, value) in columns[1..].iter().zip([
                client.to_owned(),
                percent,
                rate(peer.down_rate),
                rate(peer.up_rate),
                size(peer.downloaded),
                size(peer.uploaded),
            ]) {
                line(ui, *column, &value);
            }
            response.on_hover_text_at_pointer(format!("{address}\n{caption}\nКлиент: {client}"));
        },
    );
}

fn trackers(ui: &mut egui::Ui, row: &Row) {
    let colors = Palette::ui(ui);
    let trackers = &row.progress.trackers;
    if trackers.is_empty() {
        empty(ui, "Сведений о трекерах пока нет.");
        return;
    }
    let headers = [
        ("Трекер", 2.1),
        ("Состояние", 1.55),
        ("Обновление", 1.55),
        ("Сиды", 0.65),
        ("Личи", 0.65),
        ("Завершили", 1.0),
        ("Адреса", 0.85),
    ];
    table(
        ui,
        &headers,
        trackers.len(),
        46.0,
        |ui, index, columns, response| {
            let tracker = &trackers[index];
            let (state, color) = match tracker.status {
                TrackerStatus::Disabled => ("Отключён", colors.muted),
                _ if row.state == State::Paused || row.state == State::Pausing => {
                    ("На паузе", colors.muted)
                }
                _ if row.state != State::Running => ("Остановлен", colors.muted),
                TrackerStatus::Pending => ("Ожидает", colors.muted),
                TrackerStatus::Updating => ("Запрос…", colors.muted),
                TrackerStatus::Working => ("Работает", colors.accent),
                TrackerStatus::Failed => ("Ошибка", colors.red),
            };
            if tracker.detail.is_empty() {
                paint_label(ui, columns[0], &tracker.endpoint, 13.0, colors.ink, true);
            } else {
                titled_cell(ui, columns[0], &tracker.endpoint, &tracker.detail);
            }
            paint_label(ui, columns[1], state, 13.0, color, true);
            let count =
                |number: Option<u64>| number.map_or_else(|| "—".into(), |value| value.to_string());
            let previous = tracker.last_update.map_or_else(
                || "—".into(),
                |time| format!("{} назад", duration(time.elapsed())),
            );
            let next = tracker
                .next_update
                .filter(|_| row.state == State::Running)
                .map(|time| format!("Через {}", duration(time)));
            if let Some(next) = &next {
                titled_cell(ui, columns[2], &previous, next);
            } else {
                line(ui, columns[2], &previous);
            }
            for (column, value) in columns[3..].iter().zip([
                count(tracker.seeders),
                count(tracker.leechers),
                count(tracker.completed),
                count(tracker.addresses.map(|count| count as u64)),
            ]) {
                line(ui, *column, &value);
            }
            response.on_hover_text_at_pointer(format!(
                "{} · {state}\nПоследнее обновление: {previous}\n{}\n{}",
                tracker.endpoint,
                next.as_deref().unwrap_or(""),
                tracker.detail
            ));
        },
    );
}
