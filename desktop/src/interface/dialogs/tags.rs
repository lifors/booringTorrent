use super::*;
use std::collections::BTreeMap;

pub(super) struct Selection {
    name: String,
    color: [u8; 3],
    suggested: [u8; 3],
}

impl Selection {
    pub(super) fn new(known: &BTreeMap<String, [u8; 3]>) -> Self {
        let color = crate::tag_color::suggest(&known.values().copied().collect::<Vec<_>>());
        Self {
            name: String::new(),
            color,
            suggested: color,
        }
    }

    pub(super) fn value(&self) -> Option<crate::library::Tag> {
        let name = self.name.trim();
        (!name.is_empty()).then(|| crate::library::Tag {
            name: name.to_owned(),
            color: self.color,
        })
    }

    pub(super) fn render(&mut self, ui: &mut egui::Ui, known: &BTreeMap<String, [u8; 3]>) {
        let c = Palette::ui(ui);
        ui.label(label("Метка (необязательно)", 14.0, c.ink, true));
        let previous = self.name.trim().to_owned();
        if dialog_field(
            ui,
            egui::TextEdit::singleline(&mut self.name)
                .id(egui::Id::new("initial-torrent-tag"))
                .hint_text("Без метки — выберите или введите название")
                .char_limit(40),
        )
        .changed()
        {
            if let Some(color) = known.get(self.name.trim()) {
                self.color = *color;
            } else if known.contains_key(&previous) {
                self.color = self.suggested;
            }
        }
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("initial-tag-options")
                .selected_text("Выбрать метку")
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.name.is_empty(), "Без метки")
                        .clicked()
                    {
                        self.name.clear();
                        self.color = self.suggested;
                    }
                    for (name, color) in known {
                        let text = label(
                            name,
                            14.0,
                            Color32::from_rgb(color[0], color[1], color[2]),
                            false,
                        );
                        if ui
                            .selectable_label(self.name.trim() == name, text)
                            .clicked()
                        {
                            self.name.clone_from(name);
                            self.color = *color;
                        }
                    }
                });
            if !self.name.trim().is_empty() {
                ui.add_enabled_ui(!known.contains_key(self.name.trim()), |ui| {
                    ui.color_edit_button_srgb(&mut self.color);
                });
                ui.label(label("Цвет метки", 13.0, c.muted, false));
            }
        });
    }
}

pub(super) fn known(rows: &[Row]) -> BTreeMap<String, [u8; 3]> {
    rows.iter()
        .filter_map(|row| {
            row.tag.as_ref().map(|name| {
                (
                    name.clone(),
                    row.tag_color
                        .unwrap_or_else(|| crate::tag_color::fallback(name)),
                )
            })
        })
        .collect()
}

pub(super) fn render(
    ui: &mut egui::Ui,
    text: &mut String,
    color: &mut [u8; 3],
    suggested: [u8; 3],
    known: &BTreeMap<String, [u8; 3]>,
    original: Option<&str>,
) -> bool {
    let c = Palette::ui(ui);
    ui.label(label(
        if original.is_some() {
            "Изменения применятся ко всем торрентам с этой меткой."
        } else {
            "Пустое поле снимает метку."
        },
        14.0,
        c.muted,
        false,
    ));
    let previous = text.trim().to_owned();
    if dialog_field(
        ui,
        egui::TextEdit::singleline(text)
            .hint_text("Название метки")
            .char_limit(40),
    )
    .changed()
        && original.is_none()
    {
        if let Some(existing) = known.get(text.trim()) {
            *color = *existing;
        } else if known.contains_key(&previous) {
            *color = suggested;
        }
    }
    if !known.is_empty() && original.is_none() {
        ui.horizontal_wrapped(|ui| {
            for (name, rgb) in known {
                if ui.selectable_label(text.trim() == name, name).clicked() {
                    text.clone_from(name);
                    *color = *rgb;
                }
            }
        });
    }
    ui.label(label("Цвет метки", 14.0, c.ink, true));
    ui.horizontal_wrapped(|ui| {
        for (rgb, name) in crate::tag_color::COLORS {
            let ink = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            let selected = *color == rgb;
            let response = controls::pointing(
                ui.add(
                    egui::Button::new(if selected { "✓" } else { " " })
                        .fill(ink)
                        .stroke(egui::Stroke::new(
                            if selected { 2.0_f32 } else { 0.0_f32 },
                            c.ink,
                        ))
                        .corner_radius(16)
                        .min_size(egui::vec2(32.0, 32.0)),
                ),
            )
            .on_hover_text(name);
            if response.clicked() {
                *color = rgb;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.color_edit_button_srgb(color);
        ui.label(label("Свой цвет", 14.0, c.muted, false));
    });
    if let Some(original) = original {
        if text.trim().is_empty() {
            ui.label(label("Введите название метки.", 13.0, c.red, false));
            return false;
        }
        if text.trim() != original && known.contains_key(text.trim()) {
            ui.label(label(
                "Метка с таким названием уже существует.",
                13.0,
                c.red,
                false,
            ));
            return false;
        }
    }
    true
}
