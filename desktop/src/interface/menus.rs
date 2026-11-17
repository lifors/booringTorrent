use super::{Palette, controls::pointing, font, motion, paint_label, shell::Icon};
use eframe::egui::{self, Color32, Frame, Sense, Stroke, pos2, vec2};

pub(super) fn show(popup: egui::Popup<'_>, width: f32, content: impl FnOnce(&mut egui::Ui)) {
    let ctx = popup.ctx();
    let colors = Palette::new(ctx.theme());
    let screen = ctx.screen_rect();
    let width = width.min(screen.width() - 32.0);
    let frame = Frame::new()
        .fill(colors.surface)
        .stroke(Stroke::new(1.0_f32, colors.border))
        .corner_radius(15)
        .inner_margin(7)
        .shadow(egui::Shadow {
            offset: [0, 5],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(if ctx.theme() == egui::Theme::Dark {
                96
            } else {
                37
            }),
        });
    popup.gap(6.0).frame(frame).width(width + 16.0).show(|ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        egui::ScrollArea::vertical()
            .max_height((screen.height() - 44.0).min(480.0))
            .auto_shrink([false, true])
            .show(ui, content);
    });
}

pub(super) fn divider(ui: &mut egui::Ui) {
    let c = Palette::ui(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline(
        rect.left() + 9.0..=rect.right() - 9.0,
        rect.center().y,
        Stroke::new(1.0_f32, c.border),
    );
}

pub(super) fn item(ui: &mut egui::Ui, title: &str, icon: Option<Icon>, enabled: bool) -> bool {
    row(ui, title, icon, enabled, Trailing::None, false)
}

pub(super) fn choice(ui: &mut egui::Ui, title: &str, icon: Option<Icon>, selected: bool) -> bool {
    row(ui, title, icon, true, Trailing::Selection(selected), false)
}

pub(super) fn shortcut(ui: &mut egui::Ui, title: &str, icon: Icon, keys: &str) -> bool {
    row(ui, title, Some(icon), true, Trailing::Shortcut(keys), false)
}

pub(super) fn destructive(ui: &mut egui::Ui, title: &str, icon: Icon, enabled: bool) -> bool {
    row(ui, title, Some(icon), enabled, Trailing::None, true)
}

enum Trailing<'a> {
    None,
    Selection(bool),
    Shortcut(&'a str),
}

fn row(
    ui: &mut egui::Ui,
    title: &str,
    icon: Option<Icon>,
    enabled: bool,
    trailing: Trailing<'_>,
    danger: bool,
) -> bool {
    let c = Palette::ui(ui);
    let response = ui
        .add_enabled_ui(enabled, |ui| {
            let (rect, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
            let selected = matches!(trailing, Trailing::Selection(true));
            let ink = if danger { c.red } else { c.ink };
            let feedback = motion::feedback(ui, &response, response.has_focus());
            if selected || feedback.hover > 0.0 || feedback.press > 0.0 {
                let normal = if selected {
                    c.mint
                } else {
                    Color32::TRANSPARENT
                };
                let highlight = if danger {
                    c.rose
                } else if selected {
                    c.mint
                } else {
                    c.tint
                };
                let fill = feedback.color(normal, highlight, highlight.lerp_to_gamma(ink, 0.10));
                ui.painter().rect_filled(rect, 8, fill);
            }
            if response.has_focus() {
                ui.painter().rect_stroke(
                    rect,
                    8,
                    Stroke::new(1.0_f32, c.accent),
                    egui::StrokeKind::Inside,
                );
            }
            let mut label_rect = rect.shrink2(vec2(11.0, 0.0));
            if let Some(icon) = icon {
                icon.paint(
                    ui,
                    pos2(rect.left() + 19.0, rect.center().y),
                    if danger { c.red } else { c.muted },
                );
                label_rect.min.x = rect.left() + 37.0;
            }
            match trailing {
                Trailing::Selection(value) => {
                    label_rect.max.x -= 22.0;
                    if value {
                        let center = pos2(rect.right() - 17.0, rect.center().y);
                        ui.painter().line(
                            vec![
                                center + vec2(-5.0, 0.0),
                                center + vec2(-1.5, 3.5),
                                center + vec2(5.0, -4.0),
                            ],
                            Stroke::new(2.0_f32, c.accent),
                        );
                    }
                }
                Trailing::Shortcut(keys) => {
                    let galley =
                        ui.painter()
                            .layout_no_wrap(keys.into(), font(12.0, false), c.muted);
                    let x = label_rect.right() - galley.size().x;
                    let y = rect.center().y - galley.mesh_bounds.center().y;
                    label_rect.max.x = x - 12.0;
                    ui.painter().galley(pos2(x, y), galley, c.muted);
                }
                Trailing::None => {}
            }
            paint_label(ui, label_rect, title, 15.0, ink, selected);
            response.widget_info(|| match trailing {
                Trailing::Selection(selected) => egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    enabled,
                    selected,
                    title,
                ),
                _ => egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, title),
            });
            response
        })
        .inner;
    if pointing(response).clicked() {
        ui.close();
        true
    } else {
        false
    }
}
