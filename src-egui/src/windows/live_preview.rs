//! Trying an option on the real thing by resting the pointer on it, the way
//! Office previews a font: after a short pause the option under the pointer
//! is shown, and leaving it puts back what is chosen. Nothing is saved until
//! a click.

use eframe::egui;
use std::time::{Duration, Instant};

/// How long the pointer rests on an option before it is tried.
const PAUSE: Duration = Duration::from_millis(350);

#[derive(Clone)]
struct Hover<T> {
    /// What is under the pointer, and since when.
    over: Option<T>,
    since: Instant,
    /// What is being tried now.
    shown: Option<T>,
}

/// Tells when what is tried should change: `Some(Some(x))` to try `x`,
/// `Some(None)` to put the chosen one back, `None` to leave things as they
/// are. `over` is the option under the pointer this frame, if it isn't the
/// chosen one.
pub fn settle<T: Clone + PartialEq + Send + Sync + 'static>(
    ctx: &egui::Context,
    id: egui::Id,
    over: Option<T>,
) -> Option<Option<T>> {
    let mut h: Hover<T> = ctx.data(|d| d.get_temp(id)).unwrap_or_else(|| Hover {
        over: None,
        since: Instant::now(),
        shown: None,
    });
    if h.over != over {
        h.over = over;
        h.since = Instant::now();
    }
    let mut change = None;
    if h.over != h.shown {
        let waited = h.since.elapsed();
        // Leaving is at once; trying waits for the pointer to rest.
        if h.over.is_none() || waited >= PAUSE {
            h.shown.clone_from(&h.over);
            change = Some(h.shown.clone());
        } else {
            ctx.request_repaint_after(PAUSE - waited);
        }
    }
    if h.shown.is_some() {
        // While something is tried the page keeps saying so (see
        // `shell_mods::preview_alive`): were it to go away, the chosen one
        // comes back by itself.
        ctx.request_repaint_after(Duration::from_millis(400));
    }
    ctx.data_mut(|d| d.insert_temp(id, h));
    change
}

/// Whether something is being tried under `id` now.
pub fn trying<T: Clone + PartialEq + Send + Sync + 'static>(
    ctx: &egui::Context,
    id: egui::Id,
) -> bool {
    ctx.data(|d| d.get_temp::<Hover<T>>(id))
        .is_some_and(|h| h.shown.is_some())
}
