use super::{Icon, Palette, controls::pointing, empty, label, menus, paint_label, rule};
use crate::library::Row;
use eframe::egui::{self, Color32, Rect, Sense, vec2};
use std::fmt::Write;
use torrent_engine::{JOURNAL_LIMIT, LogEntry, LogLevel};

pub(super) fn show(ui: &mut egui::Ui, row: &Row) {
    let c = Palette::ui(ui);
    let count = row.journal.entry_count();
    if count == 0 {
        empty(ui, "Для этой раздачи пока нет событий.");
        return;
    }
    ui.label(label(
        format!("Последние {JOURNAL_LIMIT} событий · ПКМ для копирования"),
        12.0,
        c.muted,
        false,
    ));
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .stick_to_bottom(true)
            .show_rows(ui, 43.0, count, |ui, range| {
                for (id, entry) in row.journal.entries_in(range) {
                    ui.push_id(id, |ui| {
                        let (rect, response) = ui
                            .allocate_exact_size(vec2(ui.available_width(), 43.0), Sense::click());
                        let (level, color) = level(entry.level, c);
                        if response.hovered() || response.has_focus() {
                            ui.painter().rect_filled(rect, 6, c.tint);
                        }
                        let text = rect.shrink2(vec2(6.0, 0.0));
                        let line = Rect::from_min_size(
                            text.min + vec2(0.0, 3.0),
                            vec2(text.width(), 17.0),
                        );
                        paint_label(
                            ui,
                            line,
                            &format!("{}  ·  {level}", entry.timestamp),
                            12.0,
                            color,
                            true,
                        );
                        paint_label(
                            ui,
                            line.translate(vec2(0.0, 18.0)),
                            &entry.message,
                            13.0,
                            c.ink,
                            false,
                        );
                        rule(ui, rect);
                        let response = pointing(response).on_hover_text_at_pointer(&entry.message);
                        menus::show(egui::Popup::context_menu(&response), 230.0, |ui| {
                            if menus::item(ui, "Копировать событие", Some(Icon::File), true)
                            {
                                ui.ctx().copy_text(formatted(&entry, c));
                            }
                            if menus::item(ui, "Копировать журнал", Some(Icon::List), true)
                            {
                                let mut copy = format!("{}\n\n", row.progress.name);
                                for entry in row.journal.snapshot() {
                                    let _ = writeln!(copy, "{}", formatted(&entry, c));
                                }
                                ui.ctx().copy_text(copy);
                            }
                        });
                    });
                }
            });
    });
}

fn formatted(entry: &LogEntry, colors: Palette) -> String {
    format!(
        "{} · {} · {}",
        entry.timestamp,
        level(entry.level, colors).0,
        entry.message
    )
}

fn level(level: LogLevel, colors: Palette) -> (&'static str, Color32) {
    match level {
        LogLevel::Info => ("Событие", colors.muted),
        LogLevel::Warning => ("Предупреждение", colors.amber),
        LogLevel::Error => ("Ошибка", colors.red),
    }
}
