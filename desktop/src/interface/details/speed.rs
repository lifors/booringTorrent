use super::{Palette, duration, empty, label, paint_label, rate};
use crate::{
    library::{Row, State},
    speed_history::{STEP, Sample, WINDOW},
};
use eframe::egui::{self, Color32, Rect, Sense, Shape, Stroke, pos2, vec2};
use std::time::Instant;

pub(super) fn show(ui: &mut egui::Ui, row: &Row) {
    let c = Palette::ui(ui);
    let now = Instant::now();
    let points = row.speeds.recent(now);
    let running = row.state == State::Running;
    let available = ui.available_height().max(0.0);
    egui::ScrollArea::vertical()
        .max_height(available)
        .show(ui, |ui| {
            let top = ui.next_widget_position().y;
            ui.horizontal_wrapped(|ui| {
                legend(
                    ui,
                    c.accent,
                    "Скачивание",
                    if running { row.progress.down_rate } else { 0 },
                );
                legend(
                    ui,
                    c.violet,
                    "Отдача",
                    if running { row.progress.up_rate } else { 0 },
                );
            });
            if points.is_empty() {
                empty(
                    ui,
                    if running {
                        "Ожидаем первое измерение скорости."
                    } else {
                        "За последние пять минут измерений нет."
                    },
                );
            } else {
                let legend_height = ui.next_widget_position().y - top;
                plot(ui, &points, now, (available - legend_height).max(82.0));
            }
        });
}

fn legend(ui: &mut egui::Ui, color: Color32, caption: &str, bytes: u64) {
    let c = Palette::ui(ui);
    ui.horizontal(|ui| {
        let (mark, _) = ui.allocate_exact_size(vec2(11.0, 12.0), Sense::hover());
        ui.painter().circle_filled(mark.center(), 3.0, color);
        ui.label(label(caption, 12.0, c.muted, false));
        ui.label(label(rate(bytes), 12.0, c.ink, true));
    });
}

fn plot(ui: &mut egui::Ui, points: &[Sample], now: Instant, height: f32) {
    let c = Palette::ui(ui);
    let max = points
        .iter()
        .map(|p| p.down.max(p.up))
        .max()
        .unwrap_or(0)
        .max(1);
    let scale = max.checked_next_power_of_two().unwrap_or(u64::MAX);
    let (area, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    ui.painter().rect_filled(area, 9, c.inset);
    let graph = Rect::from_min_max(area.min + vec2(92.0, 13.0), area.max - vec2(12.0, 23.0));
    let x = |seconds: f32| graph.right() - graph.width() * seconds / WINDOW.as_secs_f32();
    let y = |bytes: u64| graph.bottom() - graph.height() * (bytes as f64 / scale as f64) as f32;
    let stroke = Stroke::new(1.0_f32, c.border);

    axis_line(ui, graph, area, y(scale), &rate(scale), stroke);
    if scale > 1 {
        axis_line(ui, graph, area, y(scale / 2), &rate(scale / 2), stroke);
    }
    axis_line(ui, graph, area, graph.bottom(), "0 Б/с", stroke);
    for minutes in (0..=5).rev() {
        let position = x(minutes as f32 * 60.0);
        ui.painter().line_segment(
            [pos2(position, graph.top()), pos2(position, graph.bottom())],
            stroke,
        );
        let text = if minutes == 0 {
            "Сейчас".to_owned()
        } else {
            format!("−{minutes} мин")
        };
        let bounds = Rect::from_min_size(
            pos2(
                (position - 20.0).min(area.right() - 51.0),
                graph.bottom() + 3.0,
            ),
            vec2(47.0, 17.0),
        );
        paint_label(ui, bounds, &text, 11.0, c.muted, false);
    }

    let gaps = |a: &Sample, b: &Sample| b.at.saturating_duration_since(a.at) > STEP * 2;
    for segment in points.chunk_by(|a, b| !gaps(a, b)) {
        for (ink, width, value) in [
            (
                c.accent,
                2.8_f32,
                (|p: &Sample| p.down) as fn(&Sample) -> u64,
            ),
            (c.violet, 1.5_f32, (|p: &Sample| p.up) as fn(&Sample) -> u64),
        ] {
            let path: Vec<_> = segment
                .iter()
                .map(|point| {
                    pos2(
                        x(now.saturating_duration_since(point.at).as_secs_f32()),
                        y(value(point)),
                    )
                })
                .collect();
            if path.len() == 1 {
                ui.painter().circle_filled(path[0], width, ink);
            } else {
                ui.painter().add(Shape::line(path, Stroke::new(width, ink)));
            }
        }
    }

    if let Some(pointer) = response.hover_pos().filter(|pos| graph.contains(*pos))
        && let Some(sample) = points.iter().min_by(|a, b| {
            let distance = |point: &Sample| {
                (pointer.x - x(now.saturating_duration_since(point.at).as_secs_f32())).abs()
            };
            distance(a).total_cmp(&distance(b))
        })
    {
        let age = now.saturating_duration_since(sample.at);
        let position = x(age.as_secs_f32());
        if (pointer.x - position).abs()
            <= graph.width() * (STEP * 2).as_secs_f32() / WINDOW.as_secs_f32()
        {
            ui.painter().line_segment(
                [pos2(position, graph.top()), pos2(position, graph.bottom())],
                Stroke::new(1.0_f32, c.muted),
            );
            response.on_hover_text_at_pointer(format!(
                "{} назад\nСкачивание  {}\nОтдача  {}",
                duration(age),
                rate(sample.down),
                rate(sample.up)
            ));
        }
    }
}

fn axis_line(ui: &egui::Ui, graph: Rect, area: Rect, y: f32, text: &str, stroke: Stroke) {
    ui.painter()
        .line_segment([pos2(graph.left(), y), pos2(graph.right(), y)], stroke);
    let rect = Rect::from_min_size(pos2(area.left() + 9.0, y - 8.0), vec2(79.0, 16.0));
    paint_label(ui, rect, text, 11.0, Palette::ui(ui).muted, false);
}
