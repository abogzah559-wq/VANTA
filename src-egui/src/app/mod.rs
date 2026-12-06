//! Parts of the main binary's `TztRigApp`, split out of `main.rs` (#225).

pub(crate) mod background;
pub(crate) mod capture_panel;
pub(crate) mod widgets_panel;
pub(crate) mod desktop_background;
mod dialogs;
mod overlay_window;
pub(crate) mod popup;
mod settings_reload;
pub(crate) mod startup;
pub(crate) mod state;
pub(crate) mod toast;
mod tray_actions;
pub(crate) mod tray_card;
