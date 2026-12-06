//! VANTA's own icon as a texture.

use egui::{Context, TextureHandle, TextureOptions};

/// VANTA's own icon, for the title bar and the app's own pages.
pub fn app_icon(ctx: &Context) -> TextureHandle {
    let id = egui::Id::unique("vanta-app-icon");
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return t;
    }
    let img = image::load_from_memory(include_bytes!("../../assets/icon-256.png"))
        .expect("icon png")
        .to_rgba8();
    let (w, h) = img.dimensions();
    let color_image =
        egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
    // Mipmaps: drawn small, it stays smooth.
    let t = ctx.load_texture(
        "vanta-icon",
        color_image,
        TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)),
    );
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}
