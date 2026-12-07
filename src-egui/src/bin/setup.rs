//! VANTA's installer and uninstaller: one small window in VANTA's own
//! look. Installing is a welcome, the choices for those who want them,
//! the work with a single line of progress, and done. Started as
//! `uninstall.exe` (or with `--uninstall`) it takes VANTA off again, and
//! can put Windows back as it was first. `/autoupdate` (an update VANTA
//! started itself) goes straight to the work with what was chosen before.

#![cfg_attr(not(test), windows_subsystem = "windows")]

use eframe::egui::{self, pos2, vec2, RichText, Sense};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tzt_rig::i18n::tr;
use tzt_rig::lock_ext::LockSafe;
use tzt_rig::setup::{self, Options, Payload};
use tzt_rig::theme::{self, DialogColors};
use tzt_rig::windows::ui_kit;

const SIZE: [f32; 2] = [620.0, 500.0];
const FOOT: f32 = 68.0;

#[derive(Debug, Clone, PartialEq)]
enum Screen {
    Welcome,
    Choices,
    Working,
    Done,
    Failed(String),
    Remove,
    Removed,
}

/// How far the work is, as its thread tells it.
#[derive(Default)]
struct Work {
    label: &'static str,
    part: f32,
    result: Option<Result<(), String>>,
}

struct Setup {
    dc: DialogColors,
    screen: Screen,
    options: Options,
    payload: Option<Payload>,
    version: String,
    work: Arc<Mutex<Work>>,
    /// Uninstalling: the folder VANTA is in.
    remove_from: Option<PathBuf>,
    restore_windows: bool,
    start_after: bool,
    /// A development build asked only to be looked at: nothing is installed.
    look_only: bool,
    /// The bar's own, eased towards where the work is.
    shown: f32,
}

impl Setup {
    fn new(cc: &eframe::CreationContext<'_>, start: Start) -> Self {
        // Language, font and the translating of every drawn text, as in VANTA.
        tzt_rig::i18n::apply(&cc.egui_ctx, &start.settings);
        let dark = tzt_core::settings::wants_dark(
            &start.appearance,
            tzt_rig::win32_dark_mode::is_system_dark_mode(),
        );
        let dc = if dark {
            DialogColors::dark()
        } else {
            DialogColors::light()
        };
        let mut me = Self {
            dc,
            screen: start.screen,
            options: start.options,
            payload: start.payload,
            version: start.version,
            work: Arc::default(),
            remove_from: start.remove_from,
            restore_windows: start.restore_windows,
            start_after: true,
            look_only: start.look_only,
            shown: 0.0,
        };
        if me.options.update && me.screen == Screen::Working {
            me.begin_install(&cc.egui_ctx);
        }
        me
    }

    fn begin_install(&mut self, ctx: &egui::Context) {
        self.screen = Screen::Working;
        self.shown = 0.0;
        let work = self.work.clone();
        *work.lock_safe() = Work::default();
        let ctx = ctx.clone();
        let options = self.options.clone();
        let payload = self.payload.take();
        let look_only = self.look_only;
        std::thread::spawn(move || {
            let result = if look_only {
                pretend(&work, &ctx, &options);
                Ok(())
            } else {
                match payload {
                    Some(mut payload) => {
                        setup::install(&options, &mut payload, &mut |step, i, n| {
                            let mut w = work.lock_safe();
                            w.label = step.label();
                            w.part = i as f32 / n as f32;
                            ctx.request_repaint();
                        })
                    }
                    None => Err("this installer carries no files".to_owned()),
                }
            };
            let mut w = work.lock_safe();
            w.part = 1.0;
            w.result = Some(result);
            ctx.request_repaint();
        });
    }

    fn begin_removal(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.remove_from.clone() else {
            return;
        };
        self.screen = Screen::Working;
        self.shown = 0.0;
        let work = self.work.clone();
        *work.lock_safe() = Work::default();
        let ctx = ctx.clone();
        let restore = self.restore_windows;
        let look_only = self.look_only;
        std::thread::spawn(move || {
            let result = if look_only {
                for (i, step) in setup::removal_steps(restore).iter().enumerate() {
                    let mut w = work.lock_safe();
                    w.label = step.label();
                    w.part = i as f32 / 5.0;
                    drop(w);
                    ctx.request_repaint();
                    std::thread::sleep(std::time::Duration::from_millis(700));
                }
                Ok(())
            } else {
                setup::uninstall(&dir, restore, &mut |step, i, n| {
                    let mut w = work.lock_safe();
                    w.label = step.label();
                    w.part = i as f32 / n as f32;
                    ctx.request_repaint();
                })
            };
            let mut w = work.lock_safe();
            w.part = 1.0;
            w.result = Some(result);
            ctx.request_repaint();
        });
    }
}

/// A development build's stand-in for the work: the steps, a moment each.
fn pretend(work: &Arc<Mutex<Work>>, ctx: &egui::Context, options: &Options) {
    let steps = setup::install_steps(options);
    for (i, step) in steps.iter().enumerate() {
        {
            let mut w = work.lock_safe();
            w.label = step.label();
            w.part = i as f32 / steps.len() as f32;
        }
        ctx.request_repaint();
        std::thread::sleep(std::time::Duration::from_millis(600));
    }
}

impl eframe::App for Setup {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let dc = self.dc;
        dc.apply_to_ctx(&ctx);
        let removing = self.remove_from.is_some();

        // The work's end moves the window on.
        if self.screen == Screen::Working {
            let result = self.work.lock_safe().result.take();
            match result {
                Some(Ok(())) if removing => self.screen = Screen::Removed,
                Some(Ok(())) if self.options.update => {
                    if !self.look_only {
                        setup::launch(
                            &self.options.dir,
                            &[format!("--just-updated={}", self.version)],
                        );
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Some(Ok(())) => self.screen = Screen::Done,
                Some(Err(e)) => self.screen = Screen::Failed(e),
                None => {}
            }
        }

        egui::CentralPanel::default()
            .frame(ui_kit::dialog_frame(&dc))
            .show(ui, |ui| {
                let full = ui.max_rect();
                ui.painter().rect_stroke(
                    full,
                    0.0,
                    egui::Stroke::new(1.0, dc.card_border),
                    egui::StrokeKind::Inside,
                );
                let busy = self.screen == Screen::Working;
                if bar(ui, &dc, full, !busy) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                let foot = egui::Rect::from_min_max(
                    pos2(full.left() + 32.0, full.bottom() - FOOT),
                    pos2(full.right() - 32.0, full.bottom()),
                );
                let body = egui::Rect::from_min_max(
                    pos2(full.left() + 40.0, full.top() + 46.0),
                    pos2(full.right() - 40.0, foot.top()),
                );
                let key = match &self.screen {
                    Screen::Welcome => 0,
                    Screen::Choices => 1,
                    Screen::Working => 2,
                    Screen::Done => 3,
                    Screen::Failed(_) => 4,
                    Screen::Remove => 5,
                    Screen::Removed => 6,
                };
                let t = ui_kit::motion::entered(&ctx, egui::Id::unique("setup_in"), key);
                let screen = self.screen.clone();
                ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
                    ui.set_opacity(t);
                    ui.add_space((1.0 - t) * ui_kit::motion::RISE);
                    match &screen {
                        Screen::Welcome => self.welcome(ui),
                        Screen::Choices => self.choices(ui),
                        Screen::Working => self.working(ui, removing),
                        Screen::Done => self.done(ui),
                        Screen::Failed(why) => failed(ui, &dc, why, removing),
                        Screen::Remove => self.remove(ui),
                        Screen::Removed => heading(
                            ui,
                            &dc,
                            "VANTA was removed",
                            "Your settings, clips and screenshots were left where they are.",
                        ),
                    }
                });
                ui.scope_builder(egui::UiBuilder::new().max_rect(foot), |ui| {
                    ui.add_space((FOOT - 28.0) / 2.0);
                    ui_kit::row(ui, |ui| self.foot(ui, &ctx));
                });
            });
    }
}

/// The window's own top: VANTA's mark and name, a place to drag it by, and
/// the close button. True when close was pressed.
fn bar(ui: &mut egui::Ui, dc: &DialogColors, full: egui::Rect, can_close: bool) -> bool {
    let bar = egui::Rect::from_min_size(full.min, vec2(full.width(), 46.0));
    let close = egui::Rect::from_min_max(pos2(bar.right() - 46.0, bar.top()), bar.max);
    let drag = ui.interact(
        egui::Rect::from_min_max(bar.min, pos2(close.left(), bar.bottom())),
        egui::Id::unique("setup_drag"),
        Sense::click_and_drag(),
    );
    if drag.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    let p = ui.painter();
    let mark =
        egui::Rect::from_center_size(pos2(bar.left() + 30.0, bar.center().y), vec2(22.0, 22.0));
    let icon = tzt_rig::brand::app_icon(ui.ctx());
    p.image(
        icon.id(),
        mark,
        egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
    p.text(
        pos2(mark.right() + 10.0, bar.center().y),
        egui::Align2::LEFT_CENTER,
        "VANTA",
        tzt_rig::fonts::heading(15.0),
        dc.title,
    );
    if !can_close {
        return false;
    }
    let resp = ui.interact(close, egui::Id::unique("setup_close"), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Close")));
    let lit = ui
        .ctx()
        .animate_bool_with_time(resp.id, resp.hovered(), ui_kit::motion::QUICK);
    let p = ui.painter();
    p.rect_filled(
        close,
        0.0,
        egui::Color32::from_rgb(196, 43, 28).gamma_multiply(lit),
    );
    let c = close.center();
    let colour = dc.title.lerp_to_gamma(egui::Color32::WHITE, lit);
    let stroke = egui::Stroke::new(1.2, colour);
    p.line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], stroke);
    p.line_segment([c + vec2(5.0, -5.0), c + vec2(-5.0, 5.0)], stroke);
    resp.clicked()
}

/// A screen's heading and the line under it, at the reading side.
fn heading(ui: &mut egui::Ui, dc: &DialogColors, title: &str, sub: &str) {
    ui.add_space(18.0);
    ui.with_layout(ui_kit::text_layout(), |ui| {
        ui.label(
            RichText::new(tr(title))
                .font(tzt_rig::fonts::medium(26.0))
                .color(dc.title),
        );
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(tr(sub)).size(13.5).color(dc.muted)).wrap());
    });
    ui.add_space(20.0);
}

fn failed(ui: &mut egui::Ui, dc: &DialogColors, why: &str, removing: bool) {
    heading(
        ui,
        dc,
        if removing {
            "VANTA could not be removed"
        } else {
            "VANTA could not be installed"
        },
        "Nothing else was changed. Close this window and try again; if it keeps happening, the line below says why.",
    );
    ui_kit::group(ui, dc, None, None, |g| {
        g.row(why, None, |_| {});
    });
}

impl Setup {
    fn welcome(&mut self, ui: &mut egui::Ui) {
        let dc = self.dc;
        ui.add_space(26.0);
        ui.vertical_centered(|ui| {
            let (mark, _) = ui.allocate_exact_size(vec2(84.0, 84.0), Sense::hover());
            let icon = tzt_rig::brand::app_icon(ui.ctx());
            ui.painter().image(
                icon.id(),
                mark,
                egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
            ui.add_space(16.0);
            ui.label(
                RichText::new(tr("Welcome to VANTA"))
                    .font(tzt_rig::fonts::medium(28.0))
                    .color(dc.title),
            );
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    RichText::new(tr(
                        "Your PC's numbers over your games, clips and recordings, and a Windows that looks and runs the way you like.",
                    ))
                    .size(13.5)
                    .color(dc.muted),
                )
                .wrap(),
            );
            ui.add_space(14.0);
            ui.label(
                RichText::new(format!("{} {}", tr("Version"), self.version))
                    .size(12.0)
                    .color(dc.label),
            );
        });
    }

    fn choices(&mut self, ui: &mut egui::Ui) {
        let dc = self.dc;
        heading(
            ui,
            &dc,
            "Before it installs",
            "Everything here can be left as it is.",
        );
        let mut pick = false;
        let dir = self.options.dir.display().to_string();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui_kit::group(ui, &dc, None, None, |g| {
                    g.row("Where", Some(&dir), |ui| {
                        if theme::dialog_btn_secondary(ui, tr("Choose…"), &dc).clicked() {
                            pick = true;
                        }
                    });
                    g.row("Desktop shortcut", None, |ui| {
                        ui_kit::toggle(ui, &dc, &mut self.options.desktop_shortcut);
                    });
                    g.row(
                        "Processor temperature and power",
                        Some("Installs the PawnIO driver, which reads them. Without it those two stay empty; everything else works."),
                        |ui| {
                            ui_kit::toggle(ui, &dc, &mut self.options.cpu_driver);
                        },
                    );
                    g.row(
                        "Save clips into protected folders",
                        Some("Only if Windows Security guards your folders (controlled folder access): lets VANTA's recorder save into Videos and Pictures. It can also be allowed later, from Capture."),
                        |ui| {
                            ui_kit::toggle(ui, &dc, &mut self.options.allow_saving);
                        },
                    );
                });
            });
        if pick {
            if let Some(mut chosen) = rfd::FileDialog::new()
                .set_directory(self.options.dir.parent().unwrap_or(&self.options.dir))
                .pick_folder()
            {
                if !chosen
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("VANTA"))
                {
                    chosen.push("VANTA");
                }
                if setup::safe_dir(&chosen) {
                    self.options.dir = chosen;
                }
            }
        }
    }

    fn working(&mut self, ui: &mut egui::Ui, removing: bool) {
        let dc = self.dc;
        let (label, part) = {
            let w = self.work.lock_safe();
            (w.label, w.part)
        };
        let title = if removing {
            "Removing VANTA…"
        } else if self.options.update {
            "Updating VANTA…"
        } else {
            "Installing VANTA…"
        };
        ui.add_space(70.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(tr(title))
                    .font(tzt_rig::fonts::medium(24.0))
                    .color(dc.title),
            );
            ui.add_space(26.0);
            // The bar glides to where the work is, and creeps a little while
            // a long step runs so it never looks stuck.
            let dt = ui.input(|i| i.stable_dt).min(0.1);
            let ahead = (part + 0.1).min(0.98);
            self.shown += (part - self.shown).max(0.0) * (dt * 6.0).min(1.0);
            if self.shown < ahead {
                self.shown += dt * 0.012;
            }
            let (rail, _) =
                ui.allocate_exact_size(vec2(ui.available_width().min(420.0), 6.0), Sense::hover());
            ui.painter().rect_filled(rail, 3.0, dc.toggle_off);
            let mut fill = rail;
            fill.set_width(rail.width() * self.shown.clamp(0.02, 1.0));
            if ui_kit::rtl() {
                fill = fill.translate(vec2(rail.width() - fill.width(), 0.0));
            }
            ui.painter().rect_filled(fill, 3.0, dc.toggle_on);
            ui.add_space(14.0);
            ui.label(RichText::new(tr(label)).size(12.5).color(dc.muted));
        });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
    }

    fn done(&mut self, ui: &mut egui::Ui) {
        let dc = self.dc;
        heading(
            ui,
            &dc,
            "VANTA is installed",
            "It lives in the tray, next to the clock. The first time it opens, a short tour shows you around.",
        );
        ui_kit::group(ui, &dc, None, None, |g| {
            g.row("Start VANTA now", None, |ui| {
                ui_kit::toggle(ui, &dc, &mut self.start_after);
            });
        });
    }

    fn remove(&mut self, ui: &mut egui::Ui) {
        let dc = self.dc;
        heading(
            ui,
            &dc,
            "Remove VANTA?",
            "The program, its service and its shortcuts go. Your settings, clips and screenshots stay.",
        );
        ui_kit::group(ui, &dc, None, None, |g| {
            g.row(
                "Put Windows back as it was",
                Some("Undoes what VANTA changed in Windows: every tweak, the taskbar and the colours, the background and the filters. Left off, those changes stay."),
                |ui| {
                    ui_kit::toggle(ui, &dc, &mut self.restore_windows);
                },
            );
        });
    }

    /// The buttons along the bottom, for the screen showing.
    fn foot(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let dc = self.dc;
        let close = |ctx: &egui::Context| ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        match self.screen.clone() {
            Screen::Welcome => {
                if theme::dialog_btn_text(ui, tr("Options"), &dc).clicked() {
                    self.screen = Screen::Choices;
                }
                ui.with_layout(ui_kit::end_layout(), |ui| {
                    if theme::dialog_btn_primary(ui, tr("Install")).clicked() {
                        self.begin_install(ctx);
                    }
                });
            }
            Screen::Choices => {
                ui.with_layout(ui_kit::end_layout(), |ui| {
                    if theme::dialog_btn_primary(ui, tr("Install")).clicked() {
                        self.begin_install(ctx);
                    }
                    ui.add_space(8.0);
                    if theme::dialog_btn_secondary(ui, tr("Back"), &dc).clicked() {
                        self.screen = Screen::Welcome;
                    }
                });
            }
            Screen::Working => {}
            Screen::Done => {
                ui.with_layout(ui_kit::end_layout(), |ui| {
                    if theme::dialog_btn_primary(ui, tr("Finish")).clicked() {
                        if self.start_after && !self.look_only {
                            setup::launch(&self.options.dir, &[]);
                        }
                        close(ctx);
                    }
                });
            }
            Screen::Failed(_) | Screen::Removed => {
                ui.with_layout(ui_kit::end_layout(), |ui| {
                    if theme::dialog_btn_primary(ui, tr("Close")).clicked() {
                        close(ctx);
                    }
                });
            }
            Screen::Remove => {
                ui.with_layout(ui_kit::end_layout(), |ui| {
                    if theme::dialog_btn_danger(ui, tr("Remove"), &dc).clicked() {
                        self.begin_removal(ctx);
                    }
                    ui.add_space(8.0);
                    if theme::dialog_btn_secondary(ui, tr("Cancel"), &dc).clicked() {
                        close(ctx);
                    }
                });
            }
        }
    }
}

/// What the window opens with, worked out before it exists.
struct Start {
    screen: Screen,
    options: Options,
    payload: Option<Payload>,
    version: String,
    remove_from: Option<PathBuf>,
    restore_windows: bool,
    look_only: bool,
    appearance: String,
    settings: tzt_core::settings::Settings,
}

/// The value after `name` in the arguments.
fn value_of(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// Whether this run takes VANTA off: asked to, or started under the
/// uninstaller's name.
fn removing(args: &[String], exe_name: &str) -> bool {
    args.iter().any(|a| a == "--uninstall") || exe_name.eq_ignore_ascii_case(setup::UNINSTALLER)
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exe = std::env::current_exe().unwrap_or_default();
    let exe_name = exe
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    // A development build can be looked at without touching the PC:
    // VANTA_SETUP_LOOK=welcome|choices|working|done|failed|remove|removed.
    let look = if cfg!(debug_assertions) {
        std::env::var("VANTA_SETUP_LOOK").ok()
    } else {
        None
    };
    if look.is_none() && !tzt_rig::elevation::is_elevated() {
        // Installing writes to Program Files and the services: asked once.
        setup::start_elevated(&args);
        return Ok(());
    }

    let uninstalling =
        removing(&args, &exe_name) || look.as_deref().is_some_and(|l| l.starts_with("remove"));
    let saved = tzt_rig::windows::aesthetics_page::data_dir()
        .filter(|d| tzt_core::settings::settings_path(d).exists())
        .map(|d| tzt_core::settings::load_settings(&d));
    let appearance = saved
        .as_ref()
        .map_or_else(tzt_core::settings::default_appearance, |s| {
            s.appearance.clone()
        });

    let mut options = Options::found();
    options.update = args.iter().any(|a| a.eq_ignore_ascii_case("/autoupdate"));
    let mut start = Start {
        screen: Screen::Welcome,
        options,
        payload: None,
        version: tzt_rig::update_check::APP_VERSION.to_owned(),
        remove_from: None,
        restore_windows: args.iter().any(|a| a == "--restore"),
        look_only: look.is_some(),
        appearance,
        settings: saved.unwrap_or_default(),
    };
    if uninstalling {
        let dir = value_of(&args, "--dir")
            .map(PathBuf::from)
            .or_else(|| {
                exe.parent()
                    .map(PathBuf::from)
                    .filter(|d| d.join("vanta.exe").exists())
            })
            .unwrap_or_else(|| start.options.dir.clone());
        // The folder can't be deleted from inside it: carry on from a copy.
        if look.is_none() && setup::continue_from_temp(&dir, &[]) {
            return Ok(());
        }
        start.remove_from = Some(dir);
        start.screen = Screen::Remove;
    } else {
        match Payload::open() {
            Ok(mut payload) => {
                start.version = payload.version();
                start.payload = Some(payload);
                if start.options.update {
                    start.screen = Screen::Working;
                }
            }
            Err(_) if look.is_some() => {}
            Err(e) => start.screen = Screen::Failed(e),
        }
    }
    match look.as_deref() {
        Some("choices") => start.screen = Screen::Choices,
        Some("working") => {
            start.options.update = true;
            start.screen = Screen::Working;
        }
        Some("done") => start.screen = Screen::Done,
        Some("failed") => {
            start.screen = Screen::Failed("vanta.exe is in use: access is denied".to_owned())
        }
        Some("removed") => start.screen = Screen::Removed,
        _ => {}
    }

    let viewport = egui::ViewportBuilder::default()
        .with_title("VANTA Setup")
        .with_inner_size(SIZE)
        .with_decorations(false)
        .with_resizable(false);
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "VANTA Setup",
        options,
        Box::new(|cc| Ok(Box::new(Setup::new(cc, start)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uninstaller_is_known_by_its_name_or_by_being_asked() {
        let none: Vec<String> = Vec::new();
        assert!(!removing(&none, "vanta-setup.exe"));
        assert!(removing(&none, "uninstall.exe"));
        assert!(removing(&none, "Uninstall.EXE"));
        assert!(removing(&["--uninstall".to_owned()], "vanta-setup.exe"));
    }

    #[test]
    fn a_folder_given_after_dir_is_read() {
        let args: Vec<String> = ["--uninstall", "--dir", "C:\\Program Files\\VANTA"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        assert_eq!(
            value_of(&args, "--dir").as_deref(),
            Some("C:\\Program Files\\VANTA")
        );
        assert_eq!(value_of(&args, "--other"), None);
        assert_eq!(value_of(&["--dir".to_owned()], "--dir"), None);
    }
}
