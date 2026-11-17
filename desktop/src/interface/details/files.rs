use super::{Palette, bar, display_path, empty, label, line, paint_label, rate, size, table};
use crate::library::{Row, State};
use eframe::egui::{self, Rect, pos2, vec2};
use torrent_engine::FileProgress;

pub(super) fn show(ui: &mut egui::Ui, row: &Row) {
    let c = Palette::ui(ui);
    let files = &row.progress.files;
    if files.is_empty() {
        empty(
            ui,
            row.files_note.as_deref().unwrap_or(
                if row.inspecting_files || row.state == State::Paused {
                    "Проверяем файлы на диске…"
                } else if row.state == State::Failed {
                    "Список файлов недоступен. Подробности в журнале."
                } else {
                    "Список файлов появится после получения метаданных."
                },
            ),
        );
        return;
    }
    if row.inspecting_files {
        ui.label(label(
            "Повторно проверяем файлы на диске…",
            12.0,
            c.muted,
            false,
        ));
    } else if let Some(note) = &row.files_note {
        ui.label(label(note, 12.0, c.muted, false));
    }
    table(
        ui,
        &[("Имя", 5.1), ("Размер", 1.6), ("Готово", 3.1)],
        files.len(),
        52.0,
        |ui, index, columns, response| {
            let file = &files[index];
            let path = file.path.as_ref();
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            let cell = columns[0];
            let icon =
                Rect::from_center_size(pos2(cell.left() + 14.0, cell.center().y), vec2(28.0, 32.0));
            super::super::file_icon(ui, icon, false);
            let title = Rect::from_min_max(cell.min + vec2(40.0, 0.0), cell.max);
            render_file(ui, row, file, &name, title, columns, response);
        },
    );
}

fn render_file(
    ui: &mut egui::Ui,
    row: &Row,
    file: &FileProgress,
    name: &str,
    title: Rect,
    columns: &[Rect],
    response: egui::Response,
) {
    let c = Palette::ui(ui);
    let running = row.state == State::Running;
    let path = row.folder.join(file.path.as_ref());
    let name_rect = Rect::from_min_max(title.min, pos2(title.right(), title.center().y));
    let path_rect = Rect::from_min_max(
        pos2(title.left(), title.center().y - 3.0),
        title.max - vec2(0.0, 3.0),
    );
    paint_label(ui, name_rect, name, 17.0, c.ink, true);
    paint_label(
        ui,
        path_rect,
        &display_path(path.parent().unwrap_or(&row.folder)),
        14.0,
        c.muted,
        false,
    );
    line(ui, columns[1], &size(file.total));
    let complete = file.verified >= file.total;
    let fraction = if complete {
        1.0
    } else {
        file.verified as f64 / file.total as f64
    };
    let percent = if complete {
        100.0
    } else {
        (fraction * 100.0).min(99.9)
    };
    let progress = columns[2];
    let text = Rect::from_min_size(
        pos2(progress.right() - 56.0, progress.center().y - 10.0),
        vec2(56.0, 22.0),
    );
    line(
        ui,
        text,
        &format!(
            "{}%",
            if complete {
                100
            } else {
                (percent.round() as u8).min(99)
            }
        ),
    );
    bar(
        ui,
        Rect::from_min_size(
            pos2(progress.left(), progress.center().y - 5.0),
            vec2((progress.width() - 64.0).max(0.0), 10.0),
        ),
        fraction as f32,
    );
    response.on_hover_text_at_pointer(format!(
        "{}\n{} из {} · {}%\nПроверено частей: {} из {}\nПриём по проверенным данным: {}",
        display_path(&path),
        size(file.verified),
        size(file.total),
        format!("{percent:.1}").replace('.', ","),
        file.verified_pieces,
        file.pieces,
        rate(if running { file.down_rate } else { 0 })
    ));
}
