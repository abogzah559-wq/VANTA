//! Real pictures of Windows with each look, for the Aesthetics page: taken
//! from a real screen with the option on, so a choice shows what it does.

use std::collections::HashMap;
use std::sync::Mutex;

const PICTURES: &[(&str, &[u8])] = &[
    (
        "align-0",
        include_bytes!("../../assets/previews/align-0.png"),
    ),
    (
        "align-1",
        include_bytes!("../../assets/previews/align-1.png"),
    ),
    (
        "combine-0",
        include_bytes!("../../assets/previews/combine-0.png"),
    ),
    (
        "combine-1",
        include_bytes!("../../assets/previews/combine-1.png"),
    ),
    (
        "combine-2",
        include_bytes!("../../assets/previews/combine-2.png"),
    ),
    (
        "search-0",
        include_bytes!("../../assets/previews/search-0.png"),
    ),
    (
        "search-1",
        include_bytes!("../../assets/previews/search-1.png"),
    ),
    (
        "search-2",
        include_bytes!("../../assets/previews/search-2.png"),
    ),
    (
        "search-3",
        include_bytes!("../../assets/previews/search-3.png"),
    ),
    (
        "seconds-0",
        include_bytes!("../../assets/previews/seconds-0.png"),
    ),
    (
        "seconds-1",
        include_bytes!("../../assets/previews/seconds-1.png"),
    ),
    (
        "start-hidden",
        include_bytes!("../../assets/previews/start-hidden.png"),
    ),
    (
        "start-shown",
        include_bytes!("../../assets/previews/start-shown.png"),
    ),
    (
        "system-0",
        include_bytes!("../../assets/previews/system-0.png"),
    ),
    (
        "system-1",
        include_bytes!("../../assets/previews/system-1.png"),
    ),
    (
        "taskview-0",
        include_bytes!("../../assets/previews/taskview-0.png"),
    ),
    (
        "taskview-1",
        include_bytes!("../../assets/previews/taskview-1.png"),
    ),
    ("clock-", include_bytes!("../../assets/previews/clock-.png")),
    (
        "clock-bold",
        include_bytes!("../../assets/previews/clock-bold.png"),
    ),
    (
        "clock-big",
        include_bytes!("../../assets/previews/clock-big.png"),
    ),
    (
        "clock-time",
        include_bytes!("../../assets/previews/clock-time.png"),
    ),
    (
        "clock-light",
        include_bytes!("../../assets/previews/clock-light.png"),
    ),
    (
        "weather-",
        include_bytes!("../../assets/previews/weather-.png"),
    ),
    (
        "weather-soft",
        include_bytes!("../../assets/previews/weather-soft.png"),
    ),
    (
        "weather-icon",
        include_bytes!("../../assets/previews/weather-icon.png"),
    ),
    (
        "weather-text",
        include_bytes!("../../assets/previews/weather-text.png"),
    ),
    (
        "weather-hidden",
        include_bytes!("../../assets/previews/weather-hidden.png"),
    ),
    ("theme-", include_bytes!("../../assets/previews/theme-.png")),
    ("dock-0", include_bytes!("../../assets/previews/dock-0.png")),
    (
        "snap-off",
        include_bytes!("../../assets/previews/snap-off.png"),
    ),
    (
        "snap-edges",
        include_bytes!("../../assets/previews/snap-edges.png"),
    ),
    (
        "snap-windows",
        include_bytes!("../../assets/previews/snap-windows.png"),
    ),
    (
        "settings-",
        include_bytes!("../../assets/previews/settings-.png"),
    ),
    (
        "settings-midnight",
        include_bytes!("../../assets/previews/settings-midnight.png"),
    ),
    (
        "settings-accent",
        include_bytes!("../../assets/previews/settings-accent.png"),
    ),
    ("files-", include_bytes!("../../assets/previews/files-.png")),
    (
        "files-seamless",
        include_bytes!("../../assets/previews/files-seamless.png"),
    ),
    (
        "files-accent",
        include_bytes!("../../assets/previews/files-accent.png"),
    ),
    ("panel-", include_bytes!("../../assets/previews/panel-.png")),
    (
        "panel-glass",
        include_bytes!("../../assets/previews/panel-glass.png"),
    ),
    (
        "panel-midnight",
        include_bytes!("../../assets/previews/panel-midnight.png"),
    ),
    (
        "startmenu-",
        include_bytes!("../../assets/previews/startmenu-.png"),
    ),
    (
        "startmenu-clear",
        include_bytes!("../../assets/previews/startmenu-clear.png"),
    ),
    (
        "startmenu-glass",
        include_bytes!("../../assets/previews/startmenu-glass.png"),
    ),
    (
        "startmenu-midnight",
        include_bytes!("../../assets/previews/startmenu-midnight.png"),
    ),
    ("dock-1", include_bytes!("../../assets/previews/dock-1.png")),
    ("icons-", include_bytes!("../../assets/previews/icons-.png")),
    (
        "icons-small",
        include_bytes!("../../assets/previews/icons-small.png"),
    ),
    (
        "icons-large",
        include_bytes!("../../assets/previews/icons-large.png"),
    ),
    (
        "spacing-",
        include_bytes!("../../assets/previews/spacing-.png"),
    ),
    (
        "spacing-tight",
        include_bytes!("../../assets/previews/spacing-tight.png"),
    ),
    (
        "spacing-wide",
        include_bytes!("../../assets/previews/spacing-wide.png"),
    ),
    (
        "win-corners-windows",
        include_bytes!("../../assets/previews/win-corners-windows.png"),
    ),
    (
        "win-corners-small",
        include_bytes!("../../assets/previews/win-corners-small.png"),
    ),
    (
        "win-corners-square",
        include_bytes!("../../assets/previews/win-corners-square.png"),
    ),
    (
        "win-border-windows",
        include_bytes!("../../assets/previews/win-border-windows.png"),
    ),
    (
        "win-border-hidden",
        include_bytes!("../../assets/previews/win-border-hidden.png"),
    ),
    (
        "win-border-accent",
        include_bytes!("../../assets/previews/win-border-accent.png"),
    ),
    (
        "win-border-colour",
        include_bytes!("../../assets/previews/win-border-colour.png"),
    ),
    (
        "win-title-windows",
        include_bytes!("../../assets/previews/win-title-windows.png"),
    ),
    (
        "win-title-micaalt",
        include_bytes!("../../assets/previews/win-title-micaalt.png"),
    ),
    (
        "win-title-acrylic",
        include_bytes!("../../assets/previews/win-title-acrylic.png"),
    ),
    (
        "theme-clear",
        include_bytes!("../../assets/previews/theme-clear.png"),
    ),
    (
        "theme-frosted",
        include_bytes!("../../assets/previews/theme-frosted.png"),
    ),
    (
        "theme-midnight",
        include_bytes!("../../assets/previews/theme-midnight.png"),
    ),
    (
        "theme-outline",
        include_bytes!("../../assets/previews/theme-outline.png"),
    ),
    (
        "theme-pills",
        include_bytes!("../../assets/previews/theme-pills.png"),
    ),
    (
        "transparency-0",
        include_bytes!("../../assets/previews/transparency-0.png"),
    ),
    (
        "transparency-1",
        include_bytes!("../../assets/previews/transparency-1.png"),
    ),
];

/// The picture `name` as a texture (made once).
pub fn texture(ctx: &egui::Context, name: &str) -> Option<egui::TextureHandle> {
    static CACHE: Mutex<Option<HashMap<String, Option<egui::TextureHandle>>>> = Mutex::new(None);
    let mut guard = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cache = guard.get_or_insert_with(HashMap::new);
    if let Some(t) = cache.get(name) {
        return t.clone();
    }
    // Pictures taken on this very PC come first (`previews` in the app's
    // data folder); the ones built in otherwise.
    let own = crate::windows::aesthetics_page::data_dir()
        .map(|d| d.join("previews").join(format!("{name}.png")))
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| image::load_from_memory(&b).ok());
    let tex = own
        .or_else(|| {
            PICTURES
                .iter()
                .find(|(n, _)| *n == name)
                .and_then(|(_, bytes)| image::load_from_memory(bytes).ok())
        })
        .map(|img| {
            let img = img.to_rgba8();
            let (w, h) = img.dimensions();
            ctx.load_texture(
                format!("preview-{name}"),
                egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &img),
                egui::TextureOptions::LINEAR,
            )
        });
    cache.insert(name.to_owned(), tex.clone());
    tex
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_picture_reads() {
        for (name, bytes) in super::PICTURES {
            assert!(image::load_from_memory(bytes).is_ok(), "{name}");
        }
    }
}
