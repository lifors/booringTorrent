use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, Ui, pos2};
use std::sync::Arc;

const ICON: &[u8] = include_bytes!("../assets/branding/icons/icon-256.png");
const LOGO_LIGHT: &[u8] = include_bytes!("../assets/branding/logo-light.png");
const LOGO_DARK: &[u8] = include_bytes!("../assets/branding/logo-dark.png");

pub(crate) fn window_icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(ICON).expect("embedded snail icon must be a valid PNG")
}

struct Branding {
    icon: TextureHandle,
    light: TextureHandle,
    dark: TextureHandle,
}

fn textures(ctx: &egui::Context) -> Arc<Branding> {
    let id = egui::Id::new("boringTorrent-branding");
    if let Some(branding) = ctx.data(|data| data.get_temp::<Arc<Branding>>(id)) {
        return branding;
    }
    let load = |name, bytes| {
        let image = eframe::icon_data::from_png_bytes(bytes).expect("valid embedded branding PNG");
        ctx.load_texture(
            name,
            egui::ColorImage::from_rgba_unmultiplied(
                [image.width as usize, image.height as usize],
                &image.rgba,
            ),
            TextureOptions::LINEAR,
        )
    };
    let branding = Arc::new(Branding {
        icon: load("snail", ICON),
        light: load("boringTorrent-light", LOGO_LIGHT),
        dark: load("boringTorrent-dark", LOGO_DARK),
    });
    ctx.data_mut(|data| data.insert_temp(id, branding.clone()));
    branding
}

fn paint(ui: &Ui, rect: Rect, texture: &TextureHandle) {
    let size = texture.size_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    let target = Rect::from_center_size(rect.center(), size * scale);
    ui.painter().image(
        texture.id(),
        target,
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

pub(crate) fn paint_logo(ui: &Ui, rect: Rect) {
    let branding = textures(ui.ctx());
    paint(
        ui,
        rect,
        if ui.visuals().dark_mode {
            &branding.dark
        } else {
            &branding.light
        },
    );
}

pub(crate) fn paint_icon(ui: &Ui, rect: Rect) {
    paint(ui, rect, &textures(ui.ctx()).icon);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_artwork_decodes_with_transparency_and_matching_logo_sizes() {
        let icon = window_icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba[3], 0);
        assert!(icon.rgba.chunks_exact(4).any(|pixel| pixel[3] == 255));
        let light = eframe::icon_data::from_png_bytes(LOGO_LIGHT).unwrap();
        let dark = eframe::icon_data::from_png_bytes(LOGO_DARK).unwrap();
        assert_eq!((light.width, light.height), (dark.width, dark.height));
        assert_ne!(light.rgba, dark.rgba);
        assert!(light.width > light.height * 4);
        for (light, dark) in light.rgba.chunks_exact(4).zip(dark.rgba.chunks_exact(4)) {
            assert_eq!(
                light[3], dark[3],
                "theme variants must preserve the silhouette"
            );
        }
    }
}
