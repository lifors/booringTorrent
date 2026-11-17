use super::{Palette, RADIUS, SEMIBOLD, is_torrent_path, wash};
use eframe::egui::{self, Align2, Color32, FontFamily, FontId, Rect, Stroke, vec2};

pub(super) fn backdrop(ctx: &egui::Context, colors: Palette) {
    ctx.layer_painter(egui::LayerId::background()).rect_filled(
        ctx.screen_rect(),
        0,
        colors.background,
    );
}

pub(super) fn torrent_drop_overlay(ctx: &egui::Context, colors: Palette) {
    let count = ctx.input(|input| {
        input
            .raw
            .hovered_files
            .iter()
            .filter(|file| file.path.as_deref().is_some_and(is_torrent_path))
            .count()
    });
    let id = egui::Id::new("torrent-drop-overlay");
    let progress = ctx.animate_bool_with_time(id, count > 0, ctx.style().animation_time * 1.25);
    let opacity = progress * progress * (3.0 - 2.0 * progress);
    let count = ctx.data_mut(|data| {
        if count > 0 {
            data.insert_temp(id.with("count"), count);
        }
        data.get_temp::<usize>(id.with("count")).unwrap_or(1)
    });
    if opacity <= 0.0 {
        return;
    }

    let screen = ctx.screen_rect();
    let layer = egui::LayerId::new(egui::Order::Tooltip, id);
    let mut painter = ctx.layer_painter(layer);
    painter.set_opacity(opacity);
    painter.rect_filled(screen, 0, Color32::from_black_alpha(100));
    let content_start = ctx.graphics_mut(|graphics| graphics.entry(layer).next_idx());
    let target = screen.shrink(18.0);
    painter.rect_filled(target, 20, colors.background.gamma_multiply(0.97));
    painter.rect_stroke(
        target,
        20,
        Stroke::new(2.0_f32, colors.accent),
        egui::StrokeKind::Inside,
    );

    let center = target.center();
    let icon = center - vec2(0.0, 66.0);
    painter.circle_filled(icon, 30.0, colors.mint);
    let stroke = Stroke::new(2.5_f32, colors.accent);
    painter.line_segment([icon - vec2(0.0, 12.0), icon + vec2(0.0, 6.0)], stroke);
    painter.line(
        vec![
            icon + vec2(-7.0, -1.0),
            icon + vec2(0.0, 6.0),
            icon + vec2(7.0, -1.0),
        ],
        stroke,
    );
    painter.line(
        vec![
            icon + vec2(-12.0, 6.0),
            icon + vec2(-12.0, 13.0),
            icon + vec2(12.0, 13.0),
            icon + vec2(12.0, 6.0),
        ],
        stroke,
    );
    let lines = if count == 1 {
        ["Отпустите файл,", "чтобы добавить торрент"]
    } else {
        ["Отпустите файлы,", "чтобы добавить торренты"]
    };
    for (index, line) in lines.into_iter().enumerate() {
        painter.text(
            center + vec2(0.0, -12.0 + index as f32 * 28.0),
            Align2::CENTER_CENTER,
            line,
            FontId::new(24.0, FontFamily::Name(SEMIBOLD.into())),
            colors.ink,
        );
    }
    painter.text(
        center + vec2(0.0, 58.0),
        Align2::CENTER_CENTER,
        "Затем выберите папку и настройки загрузки",
        FontId::proportional(14.0),
        colors.muted,
    );
    let scale = 0.97 + 0.03 * opacity;
    let transform = egui::emath::TSTransform::from_translation(center.to_vec2())
        * egui::emath::TSTransform::from_scaling(scale)
        * egui::emath::TSTransform::from_translation(-center.to_vec2());
    ctx.graphics_mut(|graphics| {
        let shapes = graphics.entry(layer);
        shapes.transform_range(content_start, shapes.next_idx(), transform);
    });
}

pub(super) fn glass(
    ui: &egui::Ui,
    rect: Rect,
    radius: u8,
    top: Color32,
    bottom: Color32,
    border: Color32,
) {
    wash(ui, rect, radius, top, bottom, border);
}

pub(super) fn navigation_glass(ui: &egui::Ui, rect: Rect, c: Palette) {
    glass(
        ui,
        rect,
        RADIUS,
        c.sidebar,
        c.sidebar_end,
        Color32::TRANSPARENT,
    );
}
