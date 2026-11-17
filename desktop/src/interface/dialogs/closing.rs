use eframe::egui::{self, Color32, Rect};

/// Paint-only snapshot: actions have already been handled exactly once.
pub(super) struct Closing {
    shapes: Vec<egui::epaint::ClippedShape>,
    rect: Rect,
    started: f64,
    duration: f64,
}

impl Closing {
    pub(super) fn capture(ctx: &egui::Context, response: &egui::Response) -> Option<Self> {
        let duration = f64::from(ctx.style().animation_time);
        if duration <= 0.0 {
            return None;
        }
        let shapes = ctx.graphics(|graphics| {
            graphics
                .get(response.layer_id)
                .map(|list| list.all_entries().cloned().collect::<Vec<_>>())
        })?;
        Some(Self {
            shapes,
            rect: response.rect,
            started: ctx.input(|input| input.time),
            duration,
        })
    }

    pub(super) fn show(&self, ctx: &egui::Context) -> bool {
        let progress =
            ((ctx.input(|input| input.time) - self.started) / self.duration).clamp(0.0, 1.0) as f32;
        if progress >= 1.0 || ctx.style().animation_time <= 0.0 {
            return false;
        }
        let opacity = 1.0 - progress * progress * (3.0 - 2.0 * progress);
        egui::Modal::new(egui::Id::new("torrent-management"))
            .frame(egui::Frame::NONE)
            .backdrop_color(Color32::TRANSPARENT)
            .area(egui::Modal::default_area(egui::Id::new("torrent-management")).fade_in(false))
            .show(ctx, |ui| {
                ui.set_min_size(self.rect.size());
                for shape in &self.shapes {
                    let mut painter = ui.painter().with_clip_rect(shape.clip_rect);
                    painter.set_opacity(opacity);
                    painter.add(shape.shape.clone());
                }
            });
        ctx.request_repaint();
        true
    }
}
