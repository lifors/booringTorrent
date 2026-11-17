use super::{Palette, action, card, label};
use crate::associations;
use eframe::egui::{self, Align2, Margin, vec2};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct DefaultAppPrompt {
    visible: bool,
    last_check: Option<Instant>,
    settings_opened: bool,
    error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_fits_the_bottom_right_and_later_dismisses_it() {
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            for size in [vec2(640.0, 420.0), vec2(1280.0, 812.0)] {
                let ctx = egui::Context::default();
                super::super::configure(&ctx);
                ctx.set_theme(theme);
                let mut prompt = DefaultAppPrompt {
                    visible: true,
                    last_check: Some(Instant::now()),
                    ..Default::default()
                };
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let _ = ctx.run(input.clone(), |ctx| prompt.show(ctx, false));
                let output = ctx.run(input.clone(), |ctx| prompt.show(ctx, false));
                let mut later = None;
                for shape in &output.shapes {
                    if let egui::Shape::Text(text) = &shape.shape {
                        let bounds = text.visual_bounding_rect();
                        assert!(
                            screen.contains_rect(bounds),
                            "{} overflows at {size:?}",
                            text.galley.text()
                        );
                        assert!(bounds.top() > size.y / 2.0);
                        if text.galley.text() == "Позже" {
                            later = Some(bounds.center());
                        }
                    }
                }
                let position = later.expect("prompt must contain its dismiss button");
                let mut click = input.clone();
                click.events.push(egui::Event::PointerMoved(position));
                for pressed in [true, false] {
                    click.events.push(egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                let _ = ctx.run(click, |ctx| prompt.show(ctx, false));
                assert!(!prompt.visible);
                let output = ctx.run(input.clone(), |ctx| prompt.show(ctx, false));
                assert!(output.shapes.is_empty());
                prompt.visible = true;
                let output = ctx.run(input, |ctx| prompt.show(ctx, true));
                assert!(
                    output.shapes.is_empty(),
                    "prompt must not overlap an add dialog"
                );
            }
        }
    }
}

impl DefaultAppPrompt {
    pub(crate) fn startup() -> Self {
        let registration = associations::register();
        let status = associations::is_default();
        Self {
            visible: !matches!(status, Ok(true)),
            last_check: Some(Instant::now()),
            error: registration
                .err()
                .or_else(|| status.err())
                .map(|error| format!("{error:#}")),
            ..Self::default()
        }
    }

    pub(super) fn request(&mut self) {
        self.visible = true;
        self.error = None;
        match associations::open_settings() {
            Ok(()) => self.settings_opened = true,
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    pub(super) fn show(&mut self, ctx: &egui::Context, modal_active: bool) {
        if !self.visible {
            return;
        }
        if self
            .last_check
            .is_none_or(|time| time.elapsed() >= Duration::from_secs(2))
        {
            self.last_check = Some(Instant::now());
            if matches!(associations::is_default(), Ok(true)) {
                self.visible = false;
                return;
            }
        }
        if modal_active {
            return;
        }
        let colors = Palette::new(ctx.theme());
        egui::Area::new(egui::Id::new("default-torrent-app"))
            .anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -44.0))
            .order(egui::Order::Foreground)
            .movable(false)
            .show(ctx, |ui| {
                card(colors).inner_margin(Margin::same(18))
                    .shadow(egui::Shadow { offset: [0, 4], blur: 20, spread: 0,
                        color: egui::Color32::from_black_alpha(35) })
                    .show(ui, |ui| {
                        ui.set_width(350.0_f32.min(ctx.screen_rect().width() - 80.0));
                        ui.label(label("Открывать торренты в BoringTorrent?", 17.0, colors.ink, true));
                        ui.add_space(6.0);
                        ui.label(label(if self.settings_opened {
                            "Выберите BoringTorrent для .torrent в настройках Windows. Это окно закроется после выбора."
                        } else {
                            "Сделайте клиент приложением по умолчанию, чтобы открывать .torrent двойным щелчком."
                        }, 14.0, colors.muted, false));
                        if let Some(error) = &self.error {
                            ui.add_space(6.0);
                            ui.label(label(error, 13.0, colors.red, false));
                        }
                        ui.add_space(12.0);
                        ui.horizontal_wrapped(|ui| {
                            if action(ui, if self.settings_opened { "Открыть настройки" } else { "Сделать по умолчанию" }, true, true).clicked() {
                                self.request();
                            }
                            if action(ui, "Позже", true, false).clicked() {
                                self.visible = false;
                            }
                        });
                    });
            });
    }
}
