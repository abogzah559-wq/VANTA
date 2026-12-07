//! The Capture page: instant replay, recording and screenshots — what is
//! happening now, the three actions, and how the capture records.

use crate::capture_link::{self, Request};
use crate::i18n::{tr, trf};
use crate::theme::{self, DialogColors};
use crate::windows::ui_kit;
use std::time::Duration;
use tzt_core::settings;
use tzt_core::shortcut::Action;

const LENGTHS: [(u32, &str); 8] = [
    (30, "30 seconds"),
    (60, "1 minute"),
    (120, "2 minutes"),
    (180, "3 minutes"),
    (300, "5 minutes"),
    (600, "10 minutes"),
    (900, "15 minutes"),
    (1200, "20 minutes"),
];

const HEIGHTS: [(u32, &str); 4] = [
    (0, "The screen's own"),
    (1440, "1440p"),
    (1080, "1080p"),
    (720, "720p"),
];

/// The memory limits offered, MB.
const LIMITS: [u32; 5] = [256, 512, 1024, 2048, 4096];

/// "512 MB", "1.3 GB".
fn size_label(bytes: u64) -> String {
    let mb = bytes as f64 / f64::from(1u32 << 20);
    if mb < 1000.0 {
        trf("{} MB", &[&format!("{mb:.0}")])
    } else {
        trf("{} GB", &[&format!("{:.1}", mb / 1024.0)])
    }
}

/// What a second of replay takes with these settings on a screen of
/// `screen` pixels, bytes.
fn bytes_per_sec(draft: &settings::Settings, screen: (u32, u32)) -> [u64; 3] {
    use tzt_capture::protocol;
    let (w, h) = protocol::output_size(screen.0, screen.1, draft.capture_max_height);
    let sound = draft.capture_sound || draft.capture_mic;
    ["standard", "high", "best"].map(|q| {
        let rate = protocol::bitrate(
            w,
            h,
            draft.capture_fps.clamp(30, 144),
            capture_link::quality_bpp(q),
        );
        protocol::bytes_per_sec(rate, sound)
    })
}

/// Length × quality = size: what each choice takes, the one chosen marked,
/// and a press on another chooses it. Sizes over the memory limit are
/// greyed.
fn size_table(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    draft: &mut settings::Settings,
    screen: (u32, u32),
) {
    const ROWS: [u32; 5] = [60, 180, 300, 600, 1200];
    const QUALITIES: [(&str, &str); 3] =
        [("standard", "Standard"), ("high", "High"), ("best", "Best")];
    let per = bytes_per_sec(draft, screen);
    let limit = u64::from(draft.capture_memory_mb) << 20;
    let row_h = 30.0;
    let side = 14.0;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), row_h * (ROWS.len() + 1) as f32),
        egui::Sense::hover(),
    );
    let first = (rect.width() - 2.0 * side).min(150.0);
    let col = ((rect.width() - 2.0 * side - first) / 3.0).floor();
    // Column 0 is the length, 1–3 the qualities; mirrored right to left.
    let cell = |c: usize, r: usize| {
        let (x, w) = if c == 0 {
            (side, first)
        } else {
            (side + first + (c - 1) as f32 * col, col)
        };
        let left = if ui_kit::rtl() {
            rect.right() - x - w
        } else {
            rect.left() + x
        };
        egui::Rect::from_min_size(
            egui::pos2(left, rect.top() + r as f32 * row_h),
            egui::vec2(w, row_h),
        )
    };
    let lead = |r: egui::Rect| {
        if ui_kit::rtl() {
            (r.right_center(), egui::Align2::RIGHT_CENTER)
        } else {
            (r.left_center(), egui::Align2::LEFT_CENTER)
        }
    };
    let small = egui::FontId::proportional(11.5);
    let body = egui::FontId::proportional(12.5);
    let (at, align) = lead(cell(0, 0));
    ui.painter()
        .text(at, align, tr("Length"), small.clone(), dc.muted);
    for (c, (_, name)) in QUALITIES.iter().enumerate() {
        ui.painter().text(
            cell(c + 1, 0).center(),
            egui::Align2::CENTER_CENTER,
            tr(name),
            small.clone(),
            dc.muted,
        );
    }
    for (r, secs) in ROWS.iter().enumerate() {
        let line = cell(0, r + 1);
        ui.painter().hline(
            rect.x_range().shrink(side),
            line.top(),
            egui::Stroke::new(1.0, dc.card_border.gamma_multiply(0.6)),
        );
        let (at, align) = lead(line);
        ui.painter()
            .text(at, align, length_label(*secs), body.clone(), dc.text);
        for (c, (key, _)) in QUALITIES.iter().enumerate() {
            let area = cell(c + 1, r + 1);
            let id = ui.scope_id().with(("replay-size", r, c));
            let resp = ui
                .interact(area, id, egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let chosen = draft.capture_seconds == *secs && draft.capture_quality == *key;
            let over = ui_kit::motion::hover(ui.ctx(), id.with("hover"), resp.hovered());
            let mark = ui_kit::motion::hover(ui.ctx(), id.with("chosen"), chosen);
            let pill = area.shrink2(egui::vec2(6.0, 4.0));
            if mark > 0.0 || over > 0.0 {
                ui.painter().rect_filled(
                    pill,
                    egui::CornerRadius::same(8),
                    dc.inner
                        .gamma_multiply(over.max(mark))
                        .lerp_to_gamma(dc.toggle_on, 0.28 * mark),
                );
            }
            let bytes = per[c] * u64::from(*secs);
            let fits = per[c] * u64::from(*secs + tzt_capture::protocol::SEGMENT_SECS) <= limit;
            let color = if chosen {
                dc.title
            } else if fits {
                dc.text
            } else {
                dc.muted
            };
            ui.painter().text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                size_label(bytes),
                body.clone(),
                color,
            );
            if resp.clicked() {
                draft.capture_seconds = *secs;
                draft.capture_quality = (*key).to_owned();
            }
        }
    }
}

fn length_label(secs: u32) -> String {
    LENGTHS
        .iter()
        .find(|(s, _)| *s == secs)
        .map_or_else(|| format!("{secs} s"), |(_, l)| tr(l).to_owned())
}

/// "1:05" for a duration.
pub fn clock(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// The shortcut's label, or nothing when it's off.
fn key(draft: &settings::Settings, action: Action) -> String {
    draft
        .shortcuts
        .get(action)
        .map(|c| c.to_string())
        .unwrap_or_default()
}

/// One big action button: a title, its shortcut under it.
fn action_button(
    ui: &mut egui::Ui,
    dc: &DialogColors,
    title: &str,
    shortcut: &str,
    accent: egui::Color32,
    width: f32,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 64.0), egui::Sense::click());
    let t = ui.ctx().animate_bool(resp.id, resp.hovered());
    let p = ui.painter();
    p.rect_filled(
        rect,
        egui::CornerRadius::same(12),
        dc.inner.lerp_to_gamma(accent, 0.08 + 0.1 * t),
    );
    p.rect_stroke(
        rect,
        egui::CornerRadius::same(12),
        egui::Stroke::new(1.0, accent.gamma_multiply(0.5 + 0.4 * t)),
        egui::StrokeKind::Inside,
    );
    p.text(
        rect.center() - egui::vec2(0.0, 9.0),
        egui::Align2::CENTER_CENTER,
        tr(title),
        egui::FontId::proportional(14.0),
        dc.title,
    );
    if !shortcut.is_empty() {
        p.text(
            rect.center() + egui::vec2(0.0, 13.0),
            egui::Align2::CENTER_CENTER,
            shortcut,
            egui::FontId::proportional(11.0),
            dc.muted,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

pub fn page(ui: &mut egui::Ui, dc: &DialogColors, draft: &mut settings::Settings) {
    ui_kit::page_header(
        ui,
        dc,
        "Capture",
        "Keep the last minutes of a game and save them with one key, record, or take a screenshot. Everything is recorded on the graphics card, so games keep their frame rate.",
    );
    let status = capture_link::get().map(|l| l.status()).unwrap_or_default();
    if status.running || status.recording.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }

    // Now: what the capture is doing.
    ui_kit::group(ui, dc, Some("Now"), None, |g| {
        g.block(|ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(14, 4))
                .show(ui, |ui| {
                    let (dot, line) = if let Some((_, since)) = &status.recording {
                        (
                            egui::Color32::from_rgb(255, 69, 58),
                            trf("Recording · {}", &[&clock(since.elapsed())]),
                        )
                    } else if draft.capture_replay && status.running {
                        // Fewer seconds than asked when the memory limit
                        // is short.
                        let keeps = if status.seconds > 0 {
                            status.seconds.min(draft.capture_seconds)
                        } else {
                            draft.capture_seconds
                        };
                        let filled = status.kept().as_secs().min(u64::from(keeps));
                        if status.paused {
                            (
                                egui::Color32::from_rgb(255, 159, 10),
                                trf(
                                    "Instant replay is paused · {} kept",
                                    &[&clock(Duration::from_secs(filled))],
                                ),
                            )
                        } else {
                            (
                                egui::Color32::from_rgb(52, 199, 89),
                                trf(
                                    "Instant replay is on · {} of {} kept",
                                    &[&clock(Duration::from_secs(filled)), &length_label(keeps)],
                                ),
                            )
                        }
                    } else if draft.capture_replay && status.waiting {
                        (
                            dc.muted,
                            tr("Instant replay is waiting for a game").to_owned(),
                        )
                    } else if draft.capture_replay {
                        (
                            egui::Color32::from_rgb(255, 159, 10),
                            tr("Instant replay is starting…").to_owned(),
                        )
                    } else {
                        (dc.muted, tr("Instant replay is off").to_owned())
                    };
                    ui_kit::row(ui, |ui| {
                        let (r, _) =
                            ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                        ui.painter().circle_filled(r.center(), 5.0, dot);
                        ui.label(
                            egui::RichText::new(line)
                                .size(13.0)
                                .strong()
                                .color(dc.title),
                        );
                    });
                    let hint = |ui: &mut egui::Ui, text: String| {
                        // In a row, so it starts at the reading edge like the line above.
                        ui_kit::row(ui, |ui| {
                            ui.label(egui::RichText::new(text).size(11.5).color(dc.muted));
                        });
                    };
                    if !status.running && draft.capture_replay && status.waiting {
                        hint(
                            ui,
                            tr("Nothing is captured or written until a game is in front.")
                                .to_owned(),
                        );
                    } else if status.running && status.paused {
                        hint(
                            ui,
                            tr("The game is not in front. It carries on when the game is back.")
                                .to_owned(),
                        );
                    }
                    if let (true, Some((w, h, rate))) = (status.running, status.video) {
                        hint(
                            ui,
                            format!(
                                "{w}×{h} · {} fps · {:.0} Mb/s · {} · {}",
                                draft.capture_fps,
                                f64::from(rate) / 1e6,
                                if status.sound {
                                    tr("with sound")
                                } else {
                                    tr("without sound")
                                },
                                if status.memory {
                                    tr("kept in memory")
                                } else {
                                    tr("kept on the drive")
                                }
                            ),
                        );
                    }
                    if let Some(last) = &status.last {
                        ui.add_space(4.0);
                        ui_kit::row(ui, |ui| {
                            let name = last
                                .path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default();
                            ui.label(
                                egui::RichText::new(trf("Last saved: {}", &[&name]))
                                    .size(11.5)
                                    .color(dc.text),
                            );
                            if ui.link(tr("Open")).clicked() {
                                capture_link::open_path(&last.path);
                            }
                            if ui.link(tr("Show in folder")).clicked() {
                                capture_link::show_in_folder(&last.path);
                            }
                        });
                    }
                    if status.blocked_by_security {
                        security_block(ui, dc);
                    } else if let Some((err, at)) = &status.error {
                        if at.elapsed() < Duration::from_secs(60) && err != "replay-off" {
                            ui.label(
                                egui::RichText::new(err)
                                    .size(11.5)
                                    .color(egui::Color32::from_rgb(255, 99, 88)),
                            );
                        }
                    }
                });
        });
        g.block(|ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(12, 0))
                .show(ui, |ui| {
                    let gap = 10.0;
                    let w = ((ui.available_width() - 2.0 * gap) / 3.0).floor();
                    let layout = if ui_kit::rtl() {
                        egui::Layout::right_to_left(egui::Align::Min)
                    } else {
                        egui::Layout::left_to_right(egui::Align::Min)
                    };
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 64.0),
                        layout,
                        |ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            let link = capture_link::get();
                            if action_button(
                                ui,
                                dc,
                                "Save the replay",
                                &key(draft, Action::SaveReplay),
                                egui::Color32::from_rgb(52, 199, 89),
                                w,
                            ) {
                                if !draft.capture_replay {
                                    draft.capture_replay = true;
                                } else if let Some(l) = link {
                                    l.request(Request::SaveReplay);
                                }
                            }
                            let recording = status.recording.is_some();
                            if action_button(
                                ui,
                                dc,
                                if recording {
                                    "Stop recording"
                                } else {
                                    "Record"
                                },
                                &key(draft, Action::RecordVideo),
                                egui::Color32::from_rgb(255, 69, 58),
                                w,
                            ) {
                                if let Some(l) = link {
                                    l.request(Request::Record);
                                }
                            }
                            if action_button(
                                ui,
                                dc,
                                "Screenshot",
                                &key(draft, Action::Screenshot),
                                egui::Color32::from_rgb(10, 132, 255),
                                w,
                            ) {
                                if let Some(l) = link {
                                    l.request(Request::Screenshot);
                                }
                            }
                        },
                    );
                    ui.add_space(8.0);
                    ui_kit::row(ui, |ui| {
                        if theme::dialog_btn_secondary(ui, tr("Open the folder"), dc).clicked() {
                            let folder =
                                capture_link::options(draft, std::path::Path::new(".")).folder;
                            let _ = std::fs::create_dir_all(&folder);
                            capture_link::open_path(&folder);
                        }
                        let panel = key(draft, Action::CapturePanel);
                        if !panel.is_empty() {
                            ui.label(
                                egui::RichText::new(trf("{} opens these over a game", &[&panel]))
                                    .size(11.5)
                                    .color(dc.muted),
                            );
                        }
                    });
                });
        });
    });

    // The screen the sizes are worked out for: the one being captured, or
    // the main one.
    let screen = status
        .video
        .filter(|_| status.running && draft.capture_max_height == 0)
        .map_or_else(crate::geometry::main_screen_pixels, |(w, h, _)| (w, h));
    ui_kit::group(
        ui,
        dc,
        Some("Instant replay"),
        Some("The last minutes are kept ready and nothing is saved until you ask. A tray mark shows while the screen is being captured."),
        |g| {
            g.row("Instant replay", Some("Keeps the last minutes, ready to save"), |ui| {
                ui_kit::toggle(ui, dc, &mut draft.capture_replay);
            });
            g.row(
                "When",
                Some("In games only, nothing is captured or written on the desktop"),
                |ui| {
                    let mut when = if draft.capture_when == "always" {
                        "always".to_owned()
                    } else {
                        "games".to_owned()
                    };
                    if ui_kit::segmented(
                        ui,
                        dc,
                        &mut when,
                        &[
                            ("games".to_owned(), "Only in games"),
                            ("always".to_owned(), "Always"),
                        ],
                    ) {
                        draft.capture_when = when;
                    }
                },
            );
            g.row("Length", Some("How far back a saved clip reaches"), |ui| {
                ui_kit::dropdown(ui, "capture_seconds", length_label(draft.capture_seconds), |ui| {
                    for (secs, label) in LENGTHS {
                        ui.selectable_value(&mut draft.capture_seconds, secs, tr(label));
                    }
                });
            });
            g.row(
                "Where it is kept",
                Some("Automatic uses memory while the replay fits under the limit, and the drive beyond it"),
                |ui| {
                    let mut keep = match draft.capture_keep.as_str() {
                        "memory" | "drive" => draft.capture_keep.clone(),
                        _ => "auto".to_owned(),
                    };
                    if ui_kit::segmented(
                        ui,
                        dc,
                        &mut keep,
                        &[
                            ("auto".to_owned(), "Automatic"),
                            ("memory".to_owned(), "Memory"),
                            ("drive".to_owned(), "Drive"),
                        ],
                    ) {
                        draft.capture_keep = keep;
                    }
                },
            );
            if draft.capture_keep != "drive" {
                g.row(
                    "Memory limit",
                    Some("The replay never takes more; in Memory, a longer one is kept shorter"),
                    |ui| {
                        let label = |mb: u32| size_label(u64::from(mb) << 20);
                        ui_kit::dropdown(
                            ui,
                            "capture_memory",
                            label(draft.capture_memory_mb),
                            |ui| {
                                for mb in LIMITS {
                                    ui.selectable_value(&mut draft.capture_memory_mb, mb, label(mb));
                                }
                            },
                        );
                    },
                );
            }
            if draft.capture_keep != "memory" {
                g.row(
                    "Drive folder",
                    Some("Where a replay kept on the drive is written; pick a drive other than Windows' to spare it"),
                    |ui| {
                        ui_kit::field(
                            ui,
                            dc,
                            &mut draft.capture_buffer_folder,
                            tr("VANTA's own folder"),
                            260.0,
                        );
                    },
                );
            }
            g.block(|ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(14, 0))
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(trf(
                                "What a replay takes at {}×{}, {} fps",
                                &[&screen.0, &screen.1, &draft.capture_fps],
                            ))
                            .size(12.0)
                            .color(dc.muted),
                        );
                    });
                ui.add_space(4.0);
                size_table(ui, dc, draft, screen);
            });
        },
    );

    ui_kit::group(ui, dc, Some("Video"), None, |g| {
        g.row("Quality", None, |ui| {
            let mut q = draft.capture_quality.clone();
            if ui_kit::segmented(
                ui,
                dc,
                &mut q,
                &[
                    ("standard".to_owned(), "Standard"),
                    ("high".to_owned(), "High"),
                    ("best".to_owned(), "Best"),
                ],
            ) {
                draft.capture_quality = q;
            }
        });
        g.row("Frame rate", None, |ui| {
            let mut fps = draft.capture_fps;
            if ui_kit::segmented(ui, dc, &mut fps, &[(30, "30"), (60, "60"), (120, "120")]) {
                draft.capture_fps = fps;
            }
        });
        g.row("Size", Some("Smaller files, a little less detail"), |ui| {
            let current = HEIGHTS
                .iter()
                .find(|(h, _)| *h == draft.capture_max_height)
                .map_or("The screen's own", |(_, l)| l);
            ui_kit::dropdown(ui, "capture_height", tr(current), |ui| {
                for (h, label) in HEIGHTS {
                    ui.selectable_value(&mut draft.capture_max_height, h, tr(label));
                }
            });
        });
        let screens = crate::geometry::screen_count();
        if screens > 1 {
            g.row("Screen", None, |ui| {
                let label = |i: u8| {
                    if i == 0 {
                        tr("Main screen").to_owned()
                    } else {
                        trf("Screen {}", &[&i])
                    }
                };
                ui_kit::dropdown(ui, "capture_monitor", label(draft.capture_monitor), |ui| {
                    for i in 0..=screens.min(8) as u8 {
                        let text = label(i);
                        ui.selectable_value(&mut draft.capture_monitor, i, text);
                    }
                });
            });
        }
        g.row("Sound", Some("What the PC plays"), |ui| {
            ui_kit::toggle(ui, dc, &mut draft.capture_sound);
        });
        g.row(
            "Microphone",
            Some("Your voice, mixed with the PC's sound"),
            |ui| {
                ui_kit::toggle(ui, dc, &mut draft.capture_mic);
            },
        );
        if draft.capture_mic {
            g.row("Microphone level", None, |ui| {
                ui.add(
                    egui::Slider::new(&mut draft.capture_mic_volume, 0.1..=2.0)
                        .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                );
            });
        }
        g.row(
            "Mouse pointer",
            Some("Shown in recordings and clips"),
            |ui| {
                ui_kit::toggle(ui, dc, &mut draft.capture_cursor);
            },
        );
    });

    ui_kit::group(
        ui,
        dc,
        Some("Saving"),
        Some("Each game gets a folder of its own, named after it."),
        |g| {
            g.row("Folder", None, |ui| {
                let shown = if draft.capture_folder.trim().is_empty() {
                    capture_link::default_folder().display().to_string()
                } else {
                    draft.capture_folder.clone()
                };
                ui_kit::field(ui, dc, &mut draft.capture_folder, &shown, 260.0);
            });
        },
    );
}

/// Windows Security keeps the capture out of its folder: why, and the one
/// button that lets the capture program save (asked here, never done on
/// its own).
pub fn security_block(ui: &mut egui::Ui, dc: &crate::theme::DialogColors) {
    use std::sync::Mutex;
    static RESULT: Mutex<Option<Result<(), String>>> = Mutex::new(None);
    ui.add_space(4.0);
    ui.label(
        egui::RichText::new(tr(
            "Windows Security (controlled folder access) is stopping VANTA from saving clips and screenshots.",
        ))
        .size(11.5)
        .color(egui::Color32::from_rgb(255, 159, 10)),
    );
    let result = RESULT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    match result {
        Some(Ok(())) => {
            ui.label(
                egui::RichText::new(tr("Allowed — clips and screenshots save again."))
                    .size(11.5)
                    .color(egui::Color32::from_rgb(52, 199, 89)),
            );
        }
        other => {
            if let Some(Err(e)) = other {
                ui.label(
                    egui::RichText::new(e)
                        .size(11.0)
                        .color(egui::Color32::from_rgb(255, 99, 88)),
                );
            }
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(tr("Allow VANTA to save")).color(dc.text),
                    )
                    .corner_radius(8.0),
                )
                .clicked()
            {
                std::thread::spawn(|| {
                    let r = crate::folder_guard::allow_capture();
                    if r.is_ok() {
                        if let Some(l) = capture_link::get() {
                            l.clear_security_block();
                        }
                    }
                    *RESULT
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(r);
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks() {
        assert_eq!(clock(Duration::from_secs(5)), "0:05");
        assert_eq!(clock(Duration::from_secs(125)), "2:05");
        assert_eq!(clock(Duration::from_secs(3725)), "1:02:05");
    }

    #[test]
    fn a_longer_or_better_replay_takes_more() {
        let s = settings::Settings::default();
        let per = bytes_per_sec(&s, (2560, 1440));
        assert!(per[0] < per[1] && per[1] < per[2]);
        // 1440p60 at the standard quality: 13.3 Mbit/s (20 at its peak)
        // and sound, 2.5 MB/s.
        assert_eq!(per[0], (19_906_560 + 160_000) / 8);
        // A smaller picture takes less.
        let mut small = settings::Settings::default();
        small.capture_max_height = 720;
        assert!(bytes_per_sec(&small, (2560, 1440))[0] < per[0]);
    }

    #[test]
    fn lengths_have_labels() {
        assert_eq!(length_label(300), "5 minutes");
        assert_eq!(length_label(45), "45 s");
    }
}
