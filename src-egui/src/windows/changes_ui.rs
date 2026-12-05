//! "What VANTA changed" on the General page: every change in place in
//! Windows now, each with its own Undo, above the reset of them all.

use super::ui_kit;
use crate::changes::{self, Change};
use crate::i18n::tr;
use crate::lock_ext::LockSafe;
use crate::theme::{self, DialogColors};
use eframe::egui::{self, Color32, RichText};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct State {
    /// `None` until read the first time.
    list: Option<Vec<Change>>,
    read_at: Option<Instant>,
    /// What the last Undo could not do.
    problem: Option<String>,
}

static STATE: Mutex<State> = Mutex::new(State {
    list: None,
    read_at: None,
    problem: None,
});
/// The whole list is open (it starts with its first few lines).
static SHOW_ALL: AtomicBool = AtomicBool::new(false);
const FIRST: usize = 6;
/// A read or an undo is running.
static BUSY: AtomicBool = AtomicBool::new(false);

/// The list is read again this often while the page shows: a change made
/// on another page, or in Windows itself, turns up by itself.
const EVERY: Duration = Duration::from_secs(3);

fn work(ctx: &egui::Context, dir: &Path, undo: Option<changes::Undo>) {
    if BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    let (ctx, dir) = (ctx.clone(), dir.to_path_buf());
    std::thread::spawn(move || {
        let problem = undo.and_then(|u| changes::undo(&dir, &u).err());
        let list = changes::list(&dir);
        {
            let mut st = STATE.lock_safe();
            st.list = Some(list);
            st.read_at = Some(Instant::now());
            if problem.is_some() {
                st.problem = problem;
            }
        }
        BUSY.store(false, Ordering::Relaxed);
        ctx.request_repaint();
    });
}

pub fn group(ui: &mut egui::Ui, dc: &DialogColors, dir: &Path) {
    let (list, due, problem) = {
        let st = STATE.lock_safe();
        (
            st.list.clone(),
            st.read_at.is_none_or(|t| t.elapsed() >= EVERY),
            st.problem.clone(),
        )
    };
    if due {
        work(ui.ctx(), dir, None);
    }
    ui.ctx().request_repaint_after(EVERY);
    let busy = BUSY.load(Ordering::Relaxed);
    let mut undo: Option<changes::Undo> = None;
    ui_kit::group(
        ui,
        dc,
        Some("What VANTA changed"),
        Some("Every change VANTA made in Windows that is in place now. Undo one here, or all of them below."),
        |g| match &list {
            None => g.row("Reading…", None, |ui| {
                ui.spinner();
            }),
            Some(list) if list.is_empty() => {
                g.row("Nothing: Windows is as VANTA found it", None, |_| {});
            }
            Some(list) => {
                let all = SHOW_ALL.load(Ordering::Relaxed) || list.len() <= FIRST + 1;
                let shown = if all { list.len() } else { FIRST };
                for change in &list[..shown] {
                    g.row(change.title, Some(change.kind.name()), |ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            if theme::dialog_btn_secondary(ui, tr("Undo"), dc).clicked() {
                                undo = Some(change.undo.clone());
                            }
                        });
                    });
                }
                if !all {
                    let more = format!("{} {}", list.len() - shown, tr("more changes"));
                    g.row(&more, None, |ui| {
                        if theme::dialog_btn_secondary(ui, tr("Show all"), dc).clicked() {
                            SHOW_ALL.store(true, Ordering::Relaxed);
                        }
                    });
                }
            }
        },
    );
    if let Some(p) = problem {
        ui.label(
            RichText::new(p)
                .size(11.5)
                .color(Color32::from_rgb(255, 99, 88)),
        );
    }
    if let Some(u) = undo {
        STATE.lock_safe().problem = None;
        work(ui.ctx(), dir, Some(u));
    }
}
