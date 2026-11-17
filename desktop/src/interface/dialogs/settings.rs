use super::*;
use crate::interface::metrics::Drive;
use std::collections::BTreeMap;

pub(super) fn render(
    ui: &mut egui::Ui,
    settings: &mut DownloadSettings,
    error: &mut Option<String>,
    drives: &[Drive],
    waiting: bool,
    browse: &mut Option<(PathBuf, PathBuf)>,
) -> ModalAction {
    let c = Palette::ui(ui);
    ui.label(label("Папки загрузки по умолчанию", 16.0, c.ink, true));
    ui.label(label(
        "Выберите папку для каждого нужного диска.",
        13.0,
        c.muted,
        false,
    ));
    let mut volumes: BTreeMap<PathBuf, (String, bool)> = drives
        .iter()
        .map(|drive| (drive.path.clone(), (drive.name.clone(), true)))
        .collect();
    for drive in settings.folders.keys() {
        volumes
            .entry(drive.clone())
            .or_insert_with(|| (display_path(drive), false));
    }
    if volumes.is_empty() {
        ui.label("Диски не найдены.");
    }
    ui.add_enabled_ui(!waiting, |ui| {
        for (drive, (name, connected)) in volumes {
            ui.push_id(&drive, |ui| {
                menus::divider(ui);
                ui.label(label(format!("{}{}", name, if connected { "" } else { " · не подключён" }), 15.0, c.ink, true));
                if let Some(folder) = settings.folders.get(&drive) {
                    ui.add(egui::Label::new(label(display_path(folder), 13.0, c.muted, false)).wrap());
                } else { ui.label(label("Папка не выбрана", 13.0, c.muted, false)); }
                ui.horizontal(|ui| {
                    if controls::folder_button(ui, "Выбрать папку…").clicked() {
                        let initial = settings.folders.get(&drive).unwrap_or(&drive).clone();
                        *browse = Some((drive.clone(), initial));
                    }
                    if settings.folders.contains_key(&drive) && action(ui, "Сбросить", true, false).clicked() {
                        settings.folders.remove(&drive);
                        settings.normalize();
                        *error = None;
                    }
                });
            });
        }
        menus::divider(ui);
        ui.horizontal(|ui| {
            ui.label(label("Быстрая загрузка", 16.0, c.ink, true));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(!settings.folders.is_empty(), |ui| {
                    controls::toggle(ui, &mut settings.quick_download, "Быстрая загрузка");
                });
            });
        });
        ui.label(label(if settings.folders.is_empty() {
            "Чтобы включить быструю загрузку, выберите папку хотя бы для одного диска."
        } else {
            "Один диск — загрузка начинается автоматически. Несколько дисков — сначала выберите диск. При выключенной опции открывается обычный диалог добавления."
        }, 13.0, c.muted, false));
    });
    if let Some(error) = error {
        ui.colored_label(c.red, error.as_str());
    }
    if waiting || browse.is_some() {
        ModalAction::Keep
    } else {
        buttons(ui, "Сохранить", true, false)
    }
}
