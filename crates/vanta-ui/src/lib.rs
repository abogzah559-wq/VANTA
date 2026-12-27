//! VANTA's UI toolkit: windows whose content is a Windows composition
//! visual tree, drawn with Direct2D and DirectWrite (`01` §3).
//!
//! - [`ui::Ui`]: the UI thread, its `DispatcherQueue`, the compositor and
//!   the message loop.
//! - [`device::Device`]: Direct3D 11, Direct2D and the composition graphics
//!   device, replaced when the GPU is lost.
//! - [`surface`]: content drawn once and painted again only when it
//!   changed or the device was replaced.
//! - [`window::Window`]: top-level windows with no GDI surface, laid out in
//!   DIPs at each monitor's scale.
//! - [`layout`]: the retained layout tree (stacks, grid, overlay, scroll,
//!   padding; right-to-left mirroring; pixel snapping).
//! - [`scene::Scene`]: shows a layout tree with composition visuals.
//! - [`text`]: DirectWrite with the bundled fonts on the type scale.
//! - [`motion`]: the springs of the design system on the compositor,
//!   implicit animations that keep their speed when interrupted, reduced
//!   motion.
//! - [`glass`]: the five glass materials and Solid, their shadows, and
//!   what they fall back to.
//! - [`input`]: pointer, wheel and keyboard input for the interactive nodes
//!   of a layout tree: hover, press, drag, scrolling, focus, access keys,
//!   shortcuts, text and the IME.
//! - [`edit`]: what a text field holds and how it is edited.
//! - [`icon`]: the Lucide icons, read from their files and drawn with
//!   Direct2D.
//! - [`micro`]: the micro-interactions: morphing icons, the slide arrow,
//!   shake, pulse ring, hold and slide to confirm, magnetic hover, glare.
//! - [`widgets`]: the controls of `02` §7: buttons, switches, check boxes,
//!   radio buttons, segmented controls, tabs, sliders, steppers, badges,
//!   chips, key caps, tooltips, progress, cards, setting rows, disclosures,
//!   banners, empty states and slide to confirm.
//! - [`tokens`]: the design tokens.
//! - [`access`]: what the widgets are to assistive technology, given to
//!   Windows' UI Automation for each window; the contrast check of the
//!   text on show.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod edit;
pub mod icon;
pub mod input;
pub mod layout;
pub mod region;
pub mod tokens;

#[cfg(windows)]
pub mod access;
#[cfg(windows)]
pub mod clip;
#[cfg(windows)]
pub mod device;
#[cfg(windows)]
pub mod effects;
#[cfg(windows)]
pub mod glass;
#[cfg(windows)]
pub mod micro;
#[cfg(windows)]
pub mod motion;
#[cfg(windows)]
mod overlay;
#[cfg(windows)]
pub mod popup;
#[cfg(windows)]
pub mod scene;
#[cfg(windows)]
pub mod surface;
#[cfg(windows)]
pub mod text;
#[cfg(windows)]
pub mod ui;
#[cfg(windows)]
pub mod view;
#[cfg(windows)]
pub mod widgets;
#[cfg(windows)]
pub mod window;

#[cfg(windows)]
pub use ui::{give_memory_back, on_its_own_thread, Poster, Ui};
#[cfg(windows)]
pub use window::{WeakWindow, Window, WindowOptions};
