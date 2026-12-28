//! Settings: start-up, appearance, units, update rate, keybinds, alerts, recordings, setup, bug reports, updates and about.

use crate::app::App;
use crate::keybinds::{self, Action};
use crate::sampler::Shared;
use crate::sys::{self, notify};
use crate::settings;
use crate::theme::*;
use crate::widgets::*;
use egui::{Align, Layout, RichText, Ui, vec2};
use egui_phosphor::regular as icon;

/// Title and description on the left, control on the right. The control is placed first, so the text wraps in
/// the space it leaves instead of running underneath it.
pub fn row(ui: &mut Ui, title: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        // a fixed height before anything is placed, so a lone title centres on a taller control
        ui.set_min_height(34.0);
        control(ui);
        ui.add_space(16.0);
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let title = RichText::new(title).font(medium(BODY)).color(pal().text);
            if desc.is_empty() {
                ui.label(title);
            } else {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(title);
                    ui.add(egui::Label::new(RichText::new(desc).font(regular(SMALL)).color(pal().text3)).wrap());
                });
            }
        });
    });
}

pub fn divider(ui: &mut Ui) {
    ui.add_space(10.0);
    let r = ui.available_rect_before_wrap();
    ui.painter().hline(r.x_range(), r.top().round() + 0.5, egui::Stroke::new(1.0, pal().border));
    ui.add_space(11.0);
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    // one readable column: full-width rows put each toggle a screen away from its label
    let w = ui.available_width().min(720.0);
    ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| body(app, ui, data));
}

fn body(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let mut changed = false;
    let s = &mut app.settings;
    let ctx = ui.ctx().clone();
    let mut toast: Option<(String, bool)> = None;
    card(ui, |ui| {
        card_title(ui, icon::GEAR_SIX, "General", "");
        ui.add_space(12.0);
        let mut auto = app.autostart;
        row(ui, "Open at login", "Start Cinder when the desktop starts", |ui| {
            if toggle(ui, &mut auto, "Open at login").changed() {
                match sys::set_autostart(auto) {
                    Ok(()) => app.autostart = auto,
                    Err(e) => toast = Some((format!("Couldn't change the login item: {e}"), false)),
                }
            }
        });
        divider(ui);
        row(ui, "Appearance", "System follows your desktop's light or dark setting", |ui| {
            let mut i = s.appearance.min(2) as usize;
            if segmented(ui, "appearance", &mut i, &["System", "Light", "Dark"]) {
                s.appearance = i as u8;
                changed = true;
            }
        });
        divider(ui);
        row(ui, "Update rate", "How often readings refresh. Faster uses a little more CPU.", |ui| {
            let opts = [500, 1000, 2000];
            let mut i = opts.iter().position(|v| *v == s.interval_ms).unwrap_or(1);
            if segmented(ui, "rate", &mut i, &["0.5 s", "1 s", "2 s"]) {
                s.interval_ms = opts[i];
                changed = true;
            }
        });
        divider(ui);
        row(ui, "Temperature unit", "", |ui| {
            let mut i = s.fahrenheit as usize;
            if segmented(ui, "unit", &mut i, &["Celsius", "Fahrenheit"]) {
                s.fahrenheit = i == 1;
                changed = true;
            }
        });
    });
    ui.add_space(GAP);
    card(ui, |ui| {
        card_title(ui, icon::BELL, "Alerts", "Desktop notifications while Cinder is open");
        ui.add_space(12.0);
        row(ui, "Temperature alerts", "Notify me when a temperature crosses a limit (at most every 5 minutes)", |ui| {
            changed |= toggle(ui, &mut s.alerts, "Temperature alerts").changed();
        });
        if s.alerts {
            let fahrenheit = s.fahrenheit;
            let gpu_desc = format!("Most graphics cards slow themselves down at {}–{} (hotspot, or core where there's no hotspot sensor)", temp_val(90.0, fahrenheit) as i32, temp(110.0, fahrenheit));
            let cpu_desc = format!("Desktop CPUs slow themselves down at {}–{}", temp_val(95.0, fahrenheit) as i32, temp(100.0, fahrenheit));
            // shortcut: Windows has no CPU temperature without a kernel driver, so no CPU alert there yet
            for (label, desc, value, range) in [
                ("GPU", gpu_desc.as_str(), &mut s.alert_gpu_c, (70, 110)),
                ("CPU", cpu_desc.as_str(), &mut s.alert_cpu_c, (60, 100)),
            ]
            .into_iter()
            .filter(|r| if r.0 == "GPU" { !data.info.gpu_key.is_empty() } else { !cfg!(windows) })
            {
                divider(ui);
                let mut v = *value as i64;
                row(ui, label, desc, |ui| {
                    ui.add_sized([70.0, 20.0], egui::Label::new(RichText::new(temp(v as f32, fahrenheit)).font(medium(BODY)).color(pal().text)));
                    ui.add_space(8.0);
                    ui.allocate_ui(egui::vec2(240.0, 28.0), |ui| {
                        let r = slider(ui, &mut v, range, 1, None, label);
                        if r.changed() {
                            *value = v as f32;
                        }
                        // saved once it's let go of, not at every degree on the way: the window waits for the file
                        changed |= r.drag_stopped() || (r.changed() && !r.dragged());
                    });
                });
            }
        }
        if crate::app::page_shown(crate::app::Page::Tuning) && cfg!(target_os = "linux") {
            divider(ui);
            row(ui, "Tune restored", "Notify me when the tune guard puts my tune back", |ui| {
                changed |= toggle(ui, &mut s.alert_tune, "Tune restored").changed();
            });
        }
        ui.add_space(12.0);
        if button(ui, Some(icon::BELL_RINGING), "Send a test notification", Kind::Secondary).clicked() {
            #[cfg(target_os = "linux")]
            if !super::overlay::in_path(&["notify-send"]) {
                toast = Some((sys::NO_NOTIFY.into(), false));
            }
            notify("Cinder", "Test notification", false);
        }
    });
    ui.add_space(GAP);
    card(ui, |ui| {
        card_title(ui, icon::RECORD, "Recordings", "");
        ui.add_space(12.0);
        let dir = settings::recordings_dir();
        row(ui, "Folder", &dir.display().to_string(), |ui| {
            if button(ui, Some(icon::FOLDER_OPEN), "Open", Kind::Secondary).clicked() {
                let _ = std::fs::create_dir_all(&dir);
                sys::open(&dir);
            }
        });
        ui.add_space(4.0);
        ui.label(RichText::new(format!("Record{} writes every sample to a CSV file you can open in a spreadsheet.", keybinds::hint(&app.settings.keybinds, Action::Record))).font(regular(SMALL)).color(pal().text3));
    });
    ui.add_space(GAP);
    keybinds_card(app, ui);
    let s = &mut app.settings;
    ui.add_space(GAP);
    card(ui, |ui| {
        card_title(ui, icon::CLOCK_COUNTER_CLOCKWISE, "History and recording", "What Cinder keeps on this PC while it's open");
        ui.add_space(12.0);
        row(ui, "Drive activity", "Keeps what each drive read and wrote each minute, how quickly it answered and its temperature. Off keeps nothing new and deletes nothing; a shorter time removes older history when Cinder next starts. Cinder never sends it anywhere.", |ui| {
            let opts = [0, 30, 90, 365];
            let mut i = opts.iter().position(|v| *v == s.storage_days).unwrap_or(2);
            if segmented(ui, "storage-days", &mut i, &["Off", "30 days", "90 days", "1 year"]) {
                s.storage_days = opts[i];
                changed = true;
            }
        });
        if s.storage_days != 0 {
            divider(ui);
            row(ui, "Programs using the drives", "Shows which programs are reading and writing on the Drives page, and keeps the names of the three busiest in each busy minute. Cinder never sends them anywhere.", |ui| {
                changed |= toggle(ui, &mut s.storage_procs, "Programs using the drives").changed();
            });
        }
        divider(ui);
        row(ui, "Game sessions", "Keeps when each game ran and how hot, loaded and fast the PC was while it did. Cinder never sends it anywhere.", |ui| {
            changed |= toggle(ui, &mut s.games_record, "Game sessions").changed();
        });
        // Linux has no frame counter Cinder can rely on, so there's nothing to switch there
        if cfg!(windows) && s.games_record {
            divider(ui);
            row(ui, "Frame rates in game sessions", "Keeps each session's frame rates, once Windows lets Cinder count frames: the Games page's Sessions tab offers that one-time step. Cinder never sends them anywhere.", |ui| {
                changed |= toggle(ui, &mut s.games_fps, "Frame rates in game sessions").changed();
            });
        }
        divider(ui);
        row(ui, "Health alerts", "Notify me when a drive turns critical or the memory reports new errors. The Health page keeps one reading per drive a day either way, and Cinder never sends them anywhere.", |ui| {
            changed |= toggle(ui, &mut s.health_alerts, "Health alerts").changed();
        });
    });
    if crate::setup::bundled_helper_present() {
        ui.add_space(GAP);
        card(ui, |ui| {
            card_title(ui, icon::SHIELD_CHECK, "Background service", "");
            ui.add_space(12.0);
            let state = if app.setup_needed { "Not installed, not running or out of date" } else { "Installed" };
            row(ui, state, "Applies your tune at boot, guards it, runs your case-fan curves and reads CPU power", |ui| {
                let label = if app.setup_needed { "Set up…" } else { "Reinstall…" };
                if ui.add_enabled_ui(app.busy.is_none(), |ui| button(ui, None, label, Kind::Secondary)).inner.clicked() {
                    app.run_setup(&ctx, false);
                }
            });
        });
    }
    if cfg!(windows) {
        ui.add_space(GAP);
        card(ui, |ui| {
            card_title(ui, icon::SLIDERS_HORIZONTAL, "Graphics tuning", "Experimental");
            ui.add_space(12.0);
            let desc = "Power limit, clocks, voltage and fan curve for AMD Radeon cards, through AMD's driver. Tried on one card so far. \
                        Each time Cinder applies a tune, also when it starts, everything set on AMD Software's Tuning page is reset first. \
                        Turning it off leaves the card as it is: click Stock settings, then Apply, to undo a tune first.";
            row(ui, "AMD graphics tuning", desc, |ui| {
                if toggle(ui, &mut app.settings.amd_tuning, "AMD graphics tuning").changed() {
                    crate::app::WIN_TUNING.store(app.settings.amd_tuning && app.safe.is_none(), std::sync::atomic::Ordering::Relaxed);
                    changed = true;
                }
            });
        });
    }
    // shown while on even without NVIDIA's library (safe mode), so it can always be turned off
    if app.settings.nvidia_tuning || data.info.gpu_driver.starts_with("NVIDIA") {
        ui.add_space(GAP);
        card(ui, |ui| {
            card_title(ui, icon::SLIDERS_HORIZONTAL, "Graphics tuning", "Alpha");
            ui.add_space(12.0);
            let admin = if cfg!(windows) { " Windows asks for permission once to set it up." } else { "" };
            let desc = format!("Power limit, clock offsets and fan curve for NVIDIA cards. {}{admin}", crate::pages::tuning::NV_WARNING);
            row(ui, "NVIDIA tuning (alpha)", &desc, |ui| {
                if toggle(ui, &mut app.settings.nvidia_tuning, "NVIDIA tuning (alpha)").changed() {
                    changed = true;
                    crate::pages::tuning::nvidia_switched(app, &ctx, data);
                }
            });
            let off = if cfg!(windows) {
                "Turning it off stops Cinder changing the card, sets its power limit and clock offsets back to stock and removes the background task (Windows asks for permission; if you say no, click Stock settings, then Apply, first)."
            } else {
                "Turning it off stops Cinder changing the card. What it already set stays until the PC restarts: click Stock settings, then Apply, to undo it first."
            };
            ui.label(RichText::new(off).font(regular(SMALL)).color(pal().text3));
        });
    }
    ui.add_space(GAP);
    card(ui, |ui| {
        card_title(ui, icon::LIFEBUOY, "Troubleshooting", "");
        ui.add_space(12.0);
        row(ui, "Report a bug", "Describe what went wrong and Cinder saves it with a test report you can send. Nothing is uploaded.", |ui| {
            if ui.add_enabled_ui(app.busy.is_none(), |ui| button(ui, Some(icon::BUG), "Report a bug…", Kind::Secondary)).inner.clicked() {
                app.bug = Some(String::new());
            }
        });
        divider(ui);
        if data.info.gpus.len() > 1 {
            let current = data.info.gpus.iter().find(|g| g.0 == data.info.gpu_key).map_or("—", |g| g.1.as_str()).to_string();
            row(ui, "Graphics card", "Which one Cinder shows", |ui| {
                egui::ComboBox::from_id_salt("gpu-pick").width(260.0).icon(caret).selected_text(current).show_ui(ui, |ui| {
                    for (key, name) in &data.info.gpus {
                        if ui.selectable_label(*key == data.info.gpu_key, name).clicked() {
                            if *key != data.info.gpu_key {
                                app.tuning.drop_gpu_edits();
                            }
                            app.settings.gpu = Some(key.clone());
                            *app.ctl.gpu_pref.lock().unwrap() = Some(key.clone());
                            app.ctl.rediscover.store(true, std::sync::atomic::Ordering::Relaxed);
                            changed = true;
                        }
                    }
                });
            });
            divider(ui);
        }
        row(ui, "Test report", "Saves a zip with this PC's hardware, readings and Cinder's logs to your Desktop, with your name and addresses removed. Nothing is uploaded.", |ui| {
            if ui.add_enabled_ui(app.busy.is_none(), |ui| button(ui, Some(icon::FILE_ZIP), "Create test report", Kind::Secondary)).inner.clicked() {
                app.create_report(&ctx, data, None);
            }
        });
        divider(ui);
        let logs = settings::log_dir();
        row(ui, "Logs", &logs.display().to_string(), |ui| {
            if button(ui, Some(icon::FOLDER_OPEN), "Open", Kind::Secondary).clicked() {
                let _ = std::fs::create_dir_all(&logs);
                sys::open(&logs);
            }
        });
        divider(ui);
        let safe = app.safe.is_some();
        let desc = if safe {
            "Cinder draws in software and leaves out graphics driver add-ons. Try normal mode after a graphics driver update."
        } else {
            "Draws in software and leaves out graphics driver add-ons. Try it if Cinder crashes, flickers or shows a blank window."
        };
        row(ui, if safe { "Safe mode is on" } else { "Safe mode" }, desc, |ui| {
            let label = if safe { "Try normal mode" } else { "Restart in safe mode" };
            if button(ui, Some(icon::ARROW_CLOCKWISE), label, Kind::Secondary).clicked() {
                app.restart_with_safe_mode(&ctx, !safe);
            }
        });
        if cfg!(target_os = "linux") && !app.offer_install {
            divider(ui);
            row(ui, "Uninstall", "Removes Cinder and its background service from this PC", |ui| {
                if ui.add_enabled_ui(app.busy.is_none(), |ui| button(ui, None, "Uninstall…", Kind::Danger)).inner.clicked() {
                    app.confirm = Some(crate::app::Confirm::Uninstall);
                }
            });
        }
    });
    ui.add_space(GAP);
    super::update::card_ui(app, ui);
    ui.add_space(GAP);
    card(ui, |ui| {
        card_title(ui, icon::INFO, "About", "");
        ui.add_space(10.0);
        ui.label(RichText::new(crate::NAME).font(medium(BODY)).color(pal().text));
        ui.label(RichText::new("Made by Kyle and Claude").font(regular(BODY)).color(pal().text2));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (label, url) in [("GitHub", REPO.to_string()), ("Releases", format!("{REPO}/releases")), ("Issues", format!("{REPO}/issues"))] {
                if button(ui, Some(icon::ARROW_SQUARE_OUT), label, Kind::Secondary).on_hover_text(&url).clicked() {
                    sys::open(std::path::Path::new(&url));
                }
            }
        });
        ui.add_space(6.0);
        ui.label(RichText::new("Built with Rust and egui. Geist typeface (SIL Open Font License) and Phosphor icons (MIT). THIRD-PARTY-LICENSES.txt in the download has the licenses of everything built in.").font(regular(SMALL)).color(pal().text3));
        if !app.renderer.is_empty() {
            ui.label(RichText::new(format!("Drawing with {}", app.renderer)).font(regular(SMALL)).color(pal().text3));
        }
    });
    if let Some((t, ok)) = toast {
        app.toast(t, ok);
    }
    if changed {
        app.sync_settings();
    }
    bug_dialog(app, &ctx, data);
}

/// Every keybind with its keys: click them, then press new ones.
fn keybinds_card(app: &mut App, ui: &mut Ui) {
    let keys = keybinds::resolve(&app.settings.keybinds);
    let (mut edit, mut set) = (None, None);
    let mut kept = false; // the click was on the keybind that waits
    let mut reset = false;
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let r = "Reset all";
            card_title_beside(ui, icon::KEYBOARD, "Keybinds", "", button_w(ui, None, r) + 12.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                reset = ui.add_enabled_ui(!app.settings.keybinds.is_empty(), |ui| button(ui, None, r, Kind::Secondary)).inner.clicked();
            });
        });
        ui.add_space(4.0);
        let (note, color) = match (&app.key_note, app.key_edit) {
            (Some(note), _) => (note.clone(), pal().warn),
            (None, Some(a)) => (format!("Press the new keys for “{}”. Esc cancels.", a.name()), pal().text2),
            _ => ("Click a keybind, then press the new keys.".into(), pal().text3),
        };
        ui.label(RichText::new(note).font(regular(SMALL)).color(color));
        ui.add_space(8.0);
        let mut line = |ui: &mut Ui, action: Action, now: Option<keybinds::Chord>| {
            let name = action.name();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.set_min_height(36.0);
                ui.spacing_mut().item_spacing.x = 4.0;
                // each in a place of its own, so the keys line up
                let small = |ui: &mut Ui, on: bool, ic: &str, what: &str| {
                    let what = format!("{what}: {name}");
                    if !on {
                        ui.add_space(button_w(ui, Some(ic), "") + 4.0);
                        return false;
                    }
                    let r = button(ui, Some(ic), "", Kind::Ghost);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &what));
                    r.on_hover_text(what).clicked()
                };
                if small(ui, now.is_some(), icon::X, "Remove keybind") {
                    set = Some((action, None));
                }
                if small(ui, now != action.default(), icon::ARROW_COUNTER_CLOCKWISE, "Reset keybind") {
                    set = Some((action, action.default()));
                }
                let waits = app.key_edit == Some(action);
                let label = if waits { "Press keys…".to_string() } else { now.map_or("Not set".to_string(), |c| c.to_string()) };
                let r = button(ui, None, &label, if waits { Kind::Primary } else if now.is_some() { Kind::Secondary } else { Kind::Ghost });
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name}: {label}")));
                kept |= waits && r.contains_pointer();
                if r.clicked() {
                    edit = Some(Some(action).filter(|_| !waits));
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(name).font(medium(BODY)).color(pal().text)).truncate());
                });
            });
        };
        // the pages, and beside them (below in a narrow window) the rest
        let (pages, rest): (Vec<_>, Vec<_>) = keys.iter().partition(|k| matches!(k.0, Action::Open(_)));
        let mut group = |ui: &mut Ui, title: &str, list: &[&(Action, Option<keybinds::Chord>)]| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).font(medium(SMALL)).color(pal().text3));
            list.iter().for_each(|k| line(ui, k.0, k.1));
        };
        if ui.available_width() >= 600.0 {
            ui.spacing_mut().item_spacing.x = 32.0;
            ui.columns(2, |c| {
                group(&mut c[0], "Open a page", &pages);
                group(&mut c[1], "Actions", &rest);
            });
        } else {
            group(ui, "Open a page", &pages);
            ui.add_space(10.0);
            group(ui, "Actions", &rest);
        }
        if cfg!(windows) {
            ui.add_space(6.0);
            let note = if crate::hud::KEY_TAKEN.load(std::sync::atomic::Ordering::Relaxed) {
                RichText::new("Another program already uses the overlay's keybind, so it does nothing in Cinder. Pick other keys.").color(pal().warn)
            } else {
                RichText::new("The overlay's keybind works in games too, while the overlay is on. No other program gets those keys then.").color(pal().text3)
            };
            ui.label(note.font(regular(SMALL)));
        }
    });
    if let Some((action, keys)) = set {
        app.set_key(action, keys);
    } else if reset {
        app.settings.keybinds.clear();
        app.edit_key(None);
        app.sync_settings();
    } else if let Some(action) = edit {
        app.edit_key(action);
    } else if app.key_edit.is_some() && !kept && ui.input(|i| i.pointer.any_pressed()) {
        app.edit_key(None); // clicked somewhere else
    }
}

pub const REPO: &str = "https://github.com/Kryzillo/cinder";

/// Report a bug: the tester's words go into a zip with the test report, or into a GitHub issue they review first.
fn bug_dialog(app: &mut App, ctx: &egui::Context, data: &Shared) {
    let Some(mut text) = app.bug.take() else { return };
    let mut close = false;
    let resp = modal("bug-report").show(ctx, |ui| {
        ui.set_width(480.0);
        ui.label(RichText::new("Report a bug").font(semibold(TITLE)).color(pal().text));
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new("What went wrong, and what were you doing when it happened?").font(regular(BODY)).color(pal().text2)).wrap());
        ui.add_space(10.0);
        let edit = ui.add(egui::TextEdit::multiline(&mut text).desired_rows(6).desired_width(f32::INFINITY).char_limit(4000).font(regular(BODY))
            .hint_text(RichText::new("For example: the fans stopped after I applied a tune and restarted").color(pal().text3)));
        if edit.gained_focus() || ui.memory(|m| m.focused().is_none()) {
            edit.request_focus();
        }
        ui.add_space(8.0);
        ui.add(egui::Label::new(RichText::new("Save bug report puts this and a test report (hardware, readings and logs, with your name and addresses removed) in a zip on your Desktop for you to send. Open GitHub issue fills in a new issue that you check before submitting; it needs a GitHub account.").font(regular(SMALL)).color(pal().text3)).wrap());
        ui.add_space(16.0);
        let ready = !text.trim().is_empty();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_enabled_ui(ready && app.busy.is_none(), |ui| {
                if button(ui, Some(icon::FILE_ZIP), "Save bug report", Kind::Primary).clicked() {
                    app.create_report(ctx, data, Some(text.trim().to_string()));
                    close = true;
                }
            });
            ui.add_enabled_ui(ready, |ui| {
                if button(ui, Some(icon::GITHUB_LOGO), "Open GitHub issue", Kind::Secondary).clicked() {
                    sys::open(std::path::Path::new(&issue_url(text.trim(), data, &app.renderer, super::system::desktop())));
                }
            });
            if button(ui, None, "Cancel", Kind::Ghost).clicked() {
                close = true;
            }
        });
    });
    // Escape or a click outside closes it only while it's empty, so a stray click doesn't lose what was typed
    if !(close || (resp.should_close() && text.trim().is_empty())) {
        app.bug = Some(text);
    }
}

/// A prefilled new-issue link: the tester's words plus version and hardware, with names and addresses removed.
fn issue_url(text: &str, data: &Shared, renderer: &str, desktop: Option<String>) -> String {
    let i = &data.info;
    // names and addresses come out before anything is cut, so a cut can't leave part of one behind
    let text = crate::diag::scrub(text);
    let title: String = text.lines().next().unwrap_or("").trim().chars().take(70).collect();
    let system = crate::diag::scrub(&format!(
        "**System**\n\n- {}\n- {} · {}\n{}- Processor: {}\n- Graphics: {} · {}\n- Drawing with: {renderer}\n",
        crate::NAME, i.os, i.kernel, desktop.map(|d| format!("- Desktop: {d}\n")).unwrap_or_default(), i.cpu_name, i.gpu_name, i.gpu_driver
    ));
    let link = |words: &str| format!("{REPO}/issues/new?title={}&body={}", encode(&title), encode(&format!("**What went wrong**\n\n{words}\n\n{system}")));
    // Windows hands links to the browser through the shell, which cuts them at about 2,000 characters; the saved
    // bug report keeps the whole description
    let mut words: Vec<char> = text.chars().collect();
    let mut url = link(&text);
    while url.len() > 2000 && !words.is_empty() {
        words.truncate(words.len() * 4 / 5);
        url = link(&format!("{}…", words.iter().collect::<String>()));
    }
    url
}

#[test]
fn issue_links_stay_openable() {
    let url = issue_url(&"Вентилятор не крутится после перезагрузки. ".repeat(60), &Shared::default(), "wgpu", None);
    assert!(url.len() <= 2000 && url.starts_with(REPO), "{}", url.len());
    assert!(url.contains("%E2%80%A6")); // the "…" that marks the cut
    let url = issue_url("Fans stop", &Shared::default(), "wgpu", None);
    assert!(url.contains("Fans%20stop") && !url.contains("Desktop"), "{url}");
    // where the system names its desktop, so does the issue
    let url = issue_url("Fans stop", &Shared::default(), "wgpu", Some("KDE Plasma · Wayland".into()));
    assert!(url.contains(&encode("\n- Desktop: KDE Plasma · Wayland\n- Processor: ")), "{url}");
}

/// Percent-encodes everything but unreserved URL characters.
fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[test]
fn url_encoding() {
    assert_eq!(encode("Fans stop & restart?"), "Fans%20stop%20%26%20restart%3F");
    assert_eq!(encode("°C ü"), "%C2%B0C%20%C3%BC");
    assert_eq!(encode("a-b_c.d~e"), "a-b_c.d~e");
}

#[test]
fn the_history_and_recording_card_has_every_switch() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    app.settings = settings::Settings::default();
    let drawn = crate::pages::tests::texts(&ctx, &mut app, show);
    let mut want = vec!["History and recording", "Drive activity", "90 days", "Programs using the drives", "Game sessions", "Health alerts"];
    if cfg!(windows) {
        want.push("Frame rates in game sessions");
    }
    for title in want {
        assert!(drawn.iter().any(|t| t == title), "{title}: {drawn:?}");
    }
    // each says that what it keeps goes nowhere. (Not that it stays on this PC: Windows copies a roaming profile to others)
    assert!(drawn.iter().filter(|t| t.contains("Cinder never sends ")).count() >= 4 && !drawn.iter().any(|t| t.contains("stay on this PC") || t.contains("stays on this PC")), "{drawn:?}");
    // a switch that's off takes the ones that depend on it away
    (app.settings.storage_days, app.settings.games_record) = (0, false);
    let drawn = crate::pages::tests::texts(&ctx, &mut app, show);
    assert!(!drawn.iter().any(|t| t == "Programs using the drives" || t == "Frame rates in game sessions"), "{drawn:?}");
}

#[test]
fn an_alert_limit_is_saved_when_the_slider_is_let_go() {
    use egui_kittest::kittest::Queryable;
    use std::sync::atomic::Ordering::Relaxed;
    let mut app = App::build(&egui::Context::default(), false, None);
    app.settings = settings::Settings { alerts: true, alert_gpu_c: 70.0, ..Default::default() };
    let mut data = Shared::default();
    data.info.gpu_key = "a card".into();
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1024.0, 3000.0)).with_accessibility_check(false).build_ui_state(
        |ui, (app, data): &mut (App, Shared)| {
            crate::theme::install(ui.ctx());
            show(app, ui, data);
        },
        (app, data),
    );
    // every save also sends the update rate on: whether that was done since the last look, and the limit now
    let saved = |h: &mut egui_kittest::Harness<(App, Shared)>| {
        h.run_steps(2);
        let app = &h.state().0;
        (app.ctl.interval_ms.swap(1, Relaxed) != 1, app.settings.alert_gpu_c)
    };
    saved(&mut h);
    let r = h.get_by(|n| n.role() == egui::accesskit::Role::Slider && n.label().as_deref() == Some("GPU")).rect();
    let at = |x: f32| egui::pos2(r.left() + r.width() * x, r.center().y);
    h.drag_at(at(0.1));
    h.run_steps(2);
    let mut last = 70.0;
    for x in [0.3, 0.5, 0.7] {
        h.hover_at(at(x));
        let (wrote, limit) = saved(&mut h);
        assert!(!wrote && limit > last, "{x}: {wrote} {limit}");
        last = limit;
    }
    h.drop_at(at(0.7));
    assert_eq!(saved(&mut h), (true, last));
    assert_eq!(saved(&mut h), (false, last), "once");
    // a click on the rail and an arrow key are one change each
    h.drag_at(at(0.5));
    h.drop_at(at(0.5));
    assert_eq!(saved(&mut h), (true, 90.0));
    h.get_by(|n| n.role() == egui::accesskit::Role::Slider && n.label().as_deref() == Some("GPU")).focus();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowRight);
    assert_eq!(saved(&mut h), (true, 91.0));
    // the tests share a home: leave no settings behind in it
    h.state_mut().0.settings = Default::default();
    h.state_mut().0.sync_settings();
}
