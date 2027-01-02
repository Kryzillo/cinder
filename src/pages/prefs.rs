//! Settings: start-up, appearance, units, update rate, keybinds, alerts, recordings, setup, bug reports, updates and about.

use crate::app::{App, HwJob};
use crate::hw::setup::{Found, State};
use crate::hw::status::Status;
use crate::keybinds::{self, Action};
use crate::sampler::{Reading, Shared};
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
        // a fixed height before anything is placed, so a lone title centers on a taller control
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
    // first, to be found at once. (Only Windows ever looks at the hardware service: there, what the other pages are
    // missing sends the user to this card)
    if app.hw.lock().unwrap().1 != 0 {
        hw_card(app, ui);
        ui.add_space(GAP);
    }
    let mut changed = experimental_card(app, ui, data);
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
            // a PC without the processor's temperature has no limit to set: the row says why instead
            let no_cpu = data.info.gap(Reading::CpuTemp).words();
            for (label, desc, value, range) in [
                ("GPU", gpu_desc.as_str(), &mut s.alert_gpu_c, (70, 110)),
                ("CPU", cpu_desc.as_str(), &mut s.alert_cpu_c, (60, 100)),
            ]
            .into_iter()
            .filter(|r| r.0 != "GPU" || !data.info.gpu_key.is_empty())
            {
                divider(ui);
                if let Some((state, why)) = no_cpu.filter(|_| label == "CPU") {
                    row(ui, label, why, |ui| _ = ui.label(RichText::new(state).font(regular(BODY)).color(pal().text3)));
                    continue;
                }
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
        if s.games_record {
            divider(ui);
            let about = if cfg!(windows) { "Keeps each session's frame rates, once Windows lets Cinder count frames: the Games page's Sessions tab offers that one-time step. Cinder never sends them anywhere." } else { "Keeps each session's frame rates, once that is set up: the Games page's Sessions tab offers that one-time step. Off takes the setup back. Cinder never sends them anywhere." };
            row(ui, "Frame rates in game sessions", about, |ui| {
                if toggle(ui, &mut s.games_fps, "Frame rates in game sessions").changed() {
                    changed = true;
                    #[cfg(target_os = "linux")]
                    if !s.games_fps
                        && let Err(e) = crate::fps::undo()
                    {
                        toast = Some((e, false));
                    }
                }
            });
        }
        divider(ui);
        row(ui, "Sensor log", "Keeps the main readings once a minute for 7 days, so the Health page can show what the PC was doing before a crash or an error. It holds no names of games or programs. Off keeps nothing new. Cinder never sends it anywhere.", |ui| {
            changed |= toggle(ui, &mut s.trail, "Sensor log").changed();
        });
        divider(ui);
        row(ui, "Health alerts", "Notify me when a drive turns critical or the memory reports new errors. The Health page keeps one reading per drive a day, and a battery's use, either way, and Cinder never sends them anywhere.", |ui| {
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
        if crate::setup::portable() {
            divider(ui);
            row(ui, "Uninstall", PORTABLE_REMOVE, |ui| {
                if button(ui, Some(icon::FOLDER_OPEN), "Open folder", Kind::Secondary).clicked()
                    && let Some(dir) = std::env::current_exe().ok().as_deref().and_then(std::path::Path::parent)
                {
                    sys::open(dir);
                }
            });
        } else if !app.offer_install {
            divider(ui);
            let desc = if cfg!(windows) { "Removes Cinder from this PC, and its background parts if you set them up" } else { "Removes Cinder and its background service from this PC" };
            row(ui, "Uninstall", desc, |ui| {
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

/// Windows' portable copy has no uninstaller (README.txt in its zip says the same).
const PORTABLE_REMOVE: &str = "This is the portable copy, so you remove it by deleting its folder. \
    First undo what you turned on: Stock settings, then Apply, for anything you tuned; NVIDIA tuning; Open at login; and the hardware service. Then quit Cinder (Ctrl+Q). \
    Your settings stay in %APPDATA%\\Cinder and the logs in %LOCALAPPDATA%\\Cinder: delete those too if you want everything gone.";

const HW_ABOUT: &str = "Windows only gives the processor's temperature and power, and the fan speeds, to a kernel driver. \
    Cinder uses PawnIO for that, a signed driver from pawnio.eu, and a small background service of its own that reads the sensors and runs while Cinder is open. It sets case fan speeds only with Case fan control on, below, and never a power limit or voltage. \
    Both come with Cinder's setup program unless you untick them there, or from the buttons here. \
    These readings are new and have been run on one Intel laptop and one AMD Ryzen desktop so far. \
    Before updating or removing PawnIO, close Cinder: its service keeps PawnIO open until about 15 seconds after Cinder closes.";
const HW_BOARD: &str = "Motherboard sensors (beta)";
const HW_FANS: &str = "Case fan control (beta)";
const HW_FANS_ABOUT: &str = "Fixed speeds and curves for case fans while Cinder is open. Not yet tried on a real board. Don't use it on a pump or together with other fan software. Windows asks for permission when you change this.";
const HW_BOARD_WARNING: &str = "Reads fan speeds, temperatures and voltages from the motherboard's sensor chip. Tried on one real board so far. Don't use it together with the board maker's fan software.";

/// Everything in Cinder that is still being tested, with its switches, in one box. A graphics card's switch is there only
/// with such a card in the PC, or while it's on, so it can always be turned off. No box when there's nothing to switch.
/// True when a setting changed.
fn experimental_card(app: &mut App, ui: &mut Ui, data: &mut Shared) -> bool {
    let [amd, nvidia] = data.info.gpu_makers;
    let amd = cfg!(windows) && (amd || app.settings.amd_tuning);
    let nvidia = nvidia || app.settings.nvidia_tuning;
    // (only Windows ever looks at the hardware service)
    let (hw, at) = app.hw.lock().unwrap().clone();
    let board = at != 0;
    if !(amd || nvidia || board) {
        return false;
    }
    let ctx = ui.ctx().clone();
    let mut changed = false;
    let r = ui.scope(|ui| card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new(icon::WARNING).font(regular(18.0)).color(pal().warn));
            ui.label(RichText::new("Experimental Features").font(semibold(TITLE)).color(pal().text));
        });
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new("Still being tested. They can be wrong, crash a game or freeze the PC. All are off until you turn them on.").font(regular(SMALL)).color(pal().text3)).wrap());
        ui.add_space(12.0);
        let mut first = true;
        let mut next = |ui: &mut Ui| if !std::mem::take(&mut first) { divider(ui) };
        if amd {
            next(ui);
            let desc = "Power limit, clocks, voltage and fan curve for Radeon cards. Applying a tune first resets AMD Software's Tuning page. Before you turn this off, click Stock settings, then Apply.";
            row(ui, "AMD GPU tuning (beta)", desc, |ui| {
                if toggle(ui, &mut app.settings.amd_tuning, "AMD GPU tuning (beta)").changed() {
                    let was = crate::app::gpu_tuning();
                    crate::app::WIN_TUNING.store(app.settings.amd_tuning && app.safe.is_none(), std::sync::atomic::Ordering::Relaxed);
                    crate::pages::tuning::gpu_switched_on(app, data, was);
                    app.ctl.refresh_tune.store(true, std::sync::atomic::Ordering::Release);
                    changed = true;
                }
            });
        }
        if nvidia {
            next(ui);
            let off = if cfg!(windows) {
                "Windows asks for permission to set it up, and again to remove it when you turn it off, which sets the card back to stock."
            } else {
                "Before you turn this off, click Stock settings, then Apply: otherwise the tune stays until the PC restarts."
            };
            row(ui, "NVIDIA GPU tuning (beta)", &format!("Power limit, clock offsets and fan curve. Tried on one real card so far, so start with small changes. {off}"), |ui| {
                if toggle(ui, &mut app.settings.nvidia_tuning, "NVIDIA GPU tuning (beta)").changed() {
                    changed = true;
                    crate::pages::tuning::nvidia_switched(app, &ctx, data);
                }
            });
        }
        if board {
            next(ui);
            // while the service is set up the switch is the service's: it shows what the service does, and changing it
            // sets the service up again. What it shows afterwards is what that left, whether or not it went through
            let mut on = hw_board_shown(&hw, app.settings.hw_board);
            let set_up = hw.service.is_some();
            let note = if set_up { "Windows asks for permission when you change this." } else { "Needs the hardware service, under Hardware sensors above." };
            row(ui, HW_BOARD, &format!("{HW_BOARD_WARNING} {note}"), |ui| {
                if ui.add_enabled_ui(app.busy.is_none(), |ui| toggle(ui, &mut on, HW_BOARD)).inner.changed() {
                    if set_up {
                        // (the case fans can't be set without the chip)
                        app.hw_job(&ctx, HwJob::SetUp, on, hw.fans.clone().filter(|_| on));
                    } else {
                        app.settings.hw_board = on;
                        changed = true;
                    }
                }
            });
            let mut on = crate::hw::setup::fans_mine(hw.fans.as_deref());
            if on || fans_can(&hw, at) {
                next(ui);
                row(ui, HW_FANS, HW_FANS_ABOUT, |ui| {
                    if ui.add_enabled_ui(app.busy.is_none(), |ui| toggle(ui, &mut on, HW_FANS)).inner.changed() {
                        let tune = settings::tune_path().to_string_lossy().into_owned();
                        app.hw_job(&ctx, HwJob::SetUp, true, on.then_some(tune));
                    }
                });
            }
        }
    })).response;
    ui.add_space(GAP);
    // over a few frames, as the Updates card does
    if app.show_experimental > 0 {
        app.show_experimental -= 1;
        ui.scroll_to_rect_animation(r.rect, Some(Align::TOP), egui::style::ScrollAnimation::none());
        ctx.request_repaint();
    }
    changed
}

/// Whether case fan control can be offered: the service reads a chip it can set fans on, or hasn't been asked to look for
/// one. Not before the service is set up, and not on a PC where it found none (most laptops).
fn fans_can(found: &Found, at: u64) -> bool {
    found.service.is_some() && found.status.as_ref().is_some_and(|st| st.live(at) && (!st.fan_ctl.is_empty() || found.board != Some(true)))
}

/// What the motherboard switch shows: once the service is set up, what the service does (its config.json, the same
/// on every Windows account, whatever became of the set-up that last wrote it); before that, this account's choice
/// for the set-up to come (`choice`).
pub fn hw_board_shown(found: &Found, choice: bool) -> bool {
    if found.service.is_some() { found.board == Some(true) } else { choice }
}

/// The hardware service's state in words: what it is, and what that means or what to do about it. `live`: its
/// document, when that is of now. Nothing is said to be read that the document doesn't say is. `safe`: Cinder is in
/// safe mode, where it leaves a stopped service stopped.
pub fn hw_words(state: &State, found: &Found, live: Option<&Status>, safe: bool) -> (String, String) {
    let driver = found.driver.as_deref().unwrap_or_default();
    let (title, body) = match state {
        State::NoDriver => ("PawnIO isn't installed".into(), "Get it from pawnio.eu and install it, then come back here to set up Cinder's service.".into()),
        State::OldDriver(v) => {
            let min = crate::hw::setup::MIN_DRIVER.map(|n| n.to_string()).join(".");
            (format!("PawnIO {v} is too old"), format!("Cinder's service needs PawnIO {min} or newer. Get the current one from pawnio.eu."))
        }
        State::Missing => ("Not set up".into(), format!("PawnIO {driver} is installed. Set up Cinder's service to read the sensors: Windows asks for permission once.")),
        State::Outdated(v) => {
            let meanwhile = if live.is_some() { "It keeps reading until then." } else { "It reads nothing for this version until then." };
            ("Set up by another version of Cinder".into(), format!("The service is from Cinder {v}, and this is {}. Update it: Windows asks for permission once. {meanwhile}", env!("CARGO_PKG_VERSION")))
        }
        // (nothing is wrong with it, and setting it up again would be two permission prompts for nothing)
        State::Stopped if safe => ("Set up, not running".into(), "Cinder doesn't start the service in safe mode, so its readings are off until Cinder runs in normal mode again.".into()),
        State::Stopped => ("Set up, not running".into(), "Cinder starts the service when it opens, and the service stops when Cinder closes. If it stays stopped, remove it and set it up again.".into()),
        // (one part failing leaves the other reading: the title doesn't say that nothing is read)
        State::Failed(e) => ("Running, with a problem".into(), e.clone()),
        State::Running => {
            let part = |what: &str, source: &str, note: &str| match (source.is_empty(), note.is_empty()) {
                (false, _) => format!("{what}: {source}."),
                (true, false) => format!("{what}: {note}"),
                (true, true) => format!("{what}: no readings."),
            };
            let st = live.cloned().unwrap_or_default();
            // a source that the reader has settled gives no temperature or no power isn't named as if it read them
            let source = match (st.cpu_source.is_empty(), st.cpu_no_temp, st.cpu_no_power) {
                (true, ..) | (_, false, false) => st.cpu_source.clone(),
                (_, true, true) => format!("{}, which give no temperature and no power on this processor", st.cpu_source),
                (_, true, false) => format!("{}, which give no temperature on this processor", st.cpu_source),
                (_, false, true) => format!("{}, which give no power reading on this processor", st.cpu_source),
            };
            ("Running".into(), format!("{} {}", part("Processor", &source, &st.cpu_note), part("Motherboard", &st.board_chip, &st.board_note)))
        }
    };
    // the versions, where the sentence hasn't named them already
    let mut versions = Vec::new();
    if !driver.is_empty() && !matches!(state, State::OldDriver(_) | State::Missing) {
        versions.push(format!("PawnIO {driver}"));
    }
    if let Some(v) = found.service.as_deref().filter(|_| !matches!(state, State::Outdated(_))) {
        versions.push(format!("service from Cinder {v}"));
    }
    (title, if versions.is_empty() { body } else { format!("{body} ({})", versions.join(", ")) })
}

/// The one thing each state lets the user do, besides removing a service that is set up.
fn hw_action(state: &State) -> Option<&'static str> {
    match state {
        State::NoDriver | State::OldDriver(_) => Some("Get PawnIO…"),
        State::Missing => Some("Set up…"),
        State::Outdated(_) => Some("Update…"),
        State::Stopped | State::Failed(_) | State::Running => None,
    }
}

/// Windows: PawnIO and Cinder's hardware service: what they are for, the state they are in, the buttons that state
/// allows. (Whether it also reads the motherboard's chip is under
/// Experimental Features.)
pub fn hw_card(app: &mut App, ui: &mut Ui) {
    let (found, at) = app.hw.lock().unwrap().clone();
    let state = crate::hw::setup::state(&found, at);
    let live = found.status.as_ref().filter(|st| st.live(at));
    let (ctx, idle) = (ui.ctx().clone(), app.busy.is_none());
    let board = hw_board_shown(&found, app.settings.hw_board);
    card(ui, |ui| {
        card_title(ui, icon::THERMOMETER, "Hardware sensors", "");
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(HW_ABOUT).font(regular(SMALL)).color(pal().text3)).wrap());
        ui.add_space(12.0);
        let (title, body) = hw_words(&state, &found, live, app.safe.is_some());
        row(ui, &title, &body, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_enabled_ui(idle, |ui| {
                if found.service.is_some() && button(ui, None, "Remove", Kind::Secondary).on_hover_text("Stops and removes Cinder's hardware service. Windows asks for permission. PawnIO stays: you can remove it here afterwards.").clicked() {
                    app.hw_job(&ctx, HwJob::Remove, board, None);
                }
                // (only once the service is gone: it uses PawnIO)
                if found.driver.is_some() && found.service.is_none() && button(ui, Some(icon::ARROW_SQUARE_OUT), "Remove PawnIO…", Kind::Secondary).on_hover_text("Opens Windows' list of apps: choose PawnIO there, then Uninstall. Other monitoring programs may use it too.").clicked() {
                    sys::open(std::path::Path::new("ms-settings:appsfeatures"));
                }
                if let Some(action) = hw_action(&state) {
                    // PawnIO is the user's to install: its button only opens its site
                    let get = action == "Get PawnIO…";
                    if button(ui, get.then_some(icon::ARROW_SQUARE_OUT), action, Kind::Secondary).clicked() {
                        if get {
                            sys::open(std::path::Path::new(crate::hw::setup::PAWNIO_SITE));
                        } else {
                            // (Update… keeps what the service does; Set up… takes this account's choice)
                            app.hw_job(&ctx, HwJob::SetUp, board, found.fans.clone());
                        }
                    }
                }
            });
        });
    });
}

/// Made-up states of Windows' hardware service for tests and pictures, with what the sampler would then say is
/// missing: 0 no PawnIO, 1 PawnIO without the service, 2 the service reading an Intel processor and a board's chip.
#[cfg(test)]
pub fn hw_demo(app: &mut App, data: &mut Shared, state: usize) {
    use crate::sampler::why;
    let at = crate::tune::unix_now();
    let status = Status {
        hw: crate::hw::status::LAYOUT, version: env!("CARGO_PKG_VERSION").into(), at, driver: "2.2.0".into(),
        cpu_source: "Intel thermal and energy registers".into(), cpu_w: Some(86.0), cpu_temp_c: Some(66.0), cpu_limit_c: Some(100.0),
        core_temp_c: vec![Some(64.0); data.now.cores.len()], core_mv: vec![1215; data.now.cores.len()],
        cpu_why_can: why::THERMAL | why::POWER | why::CURRENT, cpu_why: why::POWER,
        pl1_w: Some(125.0), pl2_w: Some(253.0), pl_tau_s: Some(56.0), pl_locked: Some(true), pl1_on: Some(true), pl2_on: Some(true),
        board_chip: "Nuvoton NCT6798D".into(), fans: vec![Some(1150.0), Some(0.0)], board_temps: vec![("SYSTIN".into(), 38.0)], board_volts: vec![(3, 3.3)], fan_ctl: vec![1, 2],
        ..Default::default()
    };
    let driver = (state > 0).then(|| "2.2.0".to_string());
    let found = if state > 1 { Found { driver, service: Some(env!("CARGO_PKG_VERSION").into()), status: Some(status.clone()), board: Some(true), fans: None } } else { Found { driver, ..Default::default() } };
    let facts = crate::sampler::hw_found(&found, at, false);
    (data.info.gaps, data.info.fan_headers, data.info.fan_ctl) = (facts.gaps, facts.fans, facts.fan_ctl);
    // the processor's readings as the sampler files them: none without the service, the document's with it
    let s = &mut data.now;
    s.cores.iter_mut().for_each(|c| (c.temp, c.mv) = (f32::NAN, f32::NAN));
    s.v[crate::sampler::m::CPU_HOT] = f32::NAN;
    (s.cpu_thr, s.cpu_limit, s.cpu_hot) = Default::default();
    crate::sampler::hw_readings(s, &if state > 1 { status.clone() } else { Status::default() });
    if state > 1 {
        crate::sampler::merge_helper(s, serde_json::to_value(&status).ok().as_ref());
    }
    *app.hw.lock().unwrap() = (found, at);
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
    for title in ["History and recording", "Drive activity", "90 days", "Programs using the drives", "Game sessions", "Frame rates in game sessions", "Health alerts"] {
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
fn troubleshooting_says_how_to_remove_cinder_on_windows_too() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    let drawn = crate::pages::tests::texts(&ctx, &mut app, show);
    let has = |s: &str| drawn.iter().any(|t| t == s);
    // (a test program is no installed copy: on Windows that's the portable one's row, which starts no uninstaller)
    assert!(has("Uninstall") && has("Uninstall…") != cfg!(windows) && has("Open folder") == cfg!(windows), "{drawn:?}");
}

#[test]
fn experimental_features_share_one_box_and_name_only_what_the_pc_has() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    fn page<const AMD: bool, const NV: bool, const HW: bool>(app: &mut App, ui: &mut Ui, data: &mut Shared) {
        app.hw.lock().unwrap().1 = 0;
        if HW {
            hw_demo(app, data, 1);
        }
        data.info.gpu_makers = [AMD, NV];
        show(app, ui, data);
    }
    let mut shown = |amd_on: bool, nv_on: bool, page: fn(&mut App, &mut Ui, &mut Shared)| {
        (app.settings.amd_tuning, app.settings.nvidia_tuning) = (amd_on, nv_on);
        let drawn = crate::pages::tests::texts(&ctx, &mut app, page);
        let n = |what: &str| drawn.iter().filter(|t| *t == what).count();
        [n("Experimental Features"), n("AMD GPU tuning (beta)"), n("NVIDIA GPU tuning (beta)"), n(HW_BOARD)]
    };
    let win = cfg!(windows) as usize;
    // no such card and nothing on: no box, as on a laptop with Intel graphics
    assert_eq!(shown(false, false, page::<false, false, false>), [0; 4]);
    assert_eq!(shown(false, false, page::<true, false, false>), [win, win, 0, 0], "on Linux AMD tuning isn't experimental");
    assert_eq!(shown(false, false, page::<false, true, false>), [1, 0, 1, 0]);
    assert_eq!(shown(false, false, page::<true, true, true>), [1, win, 1, 1]);
    assert_eq!(shown(false, false, page::<false, false, true>), [1, 0, 0, 1]);
    // one that's on can always be turned off, whatever became of the card
    assert_eq!(shown(true, true, page::<false, false, false>), [1, win, 1, 0]);
}

#[test]
fn case_fan_control_is_offered_only_where_it_could_work_and_can_always_be_turned_off() {
    let can = |fan_ctl: Vec<u8>, board| fans_can(&Found { service: Some("x".into()), board, status: Some(Status { hw: crate::hw::status::LAYOUT, at: 5, fan_ctl, ..Default::default() }), ..Default::default() }, 5);
    assert!(can(vec![1], Some(true)));
    assert!(can(vec![], Some(false)) && can(vec![], None), "nothing has looked for a chip yet");
    assert!(!can(vec![], Some(true)), "no chip it can set, as on most laptops");
    assert!(!fans_can(&Found { board: Some(false), ..Default::default() }, 5), "the service comes first");
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    fn page<const STATE: usize, const ON: bool>(app: &mut App, ui: &mut Ui, data: &mut Shared) {
        hw_demo(app, data, STATE);
        if ON {
            app.hw.lock().unwrap().0.fans = Some(settings::tune_path().to_string_lossy().into_owned());
        }
        show(app, ui, data);
    }
    let mut shown = |page: fn(&mut App, &mut Ui, &mut Shared)| crate::pages::tests::texts(&ctx, &mut app, page).iter().any(|t| t == HW_FANS);
    assert_eq!([shown(page::<1, false>), shown(page::<2, false>), shown(page::<1, true>)], [false, true, true]);
}

#[test]
fn the_updates_card_has_a_switch_for_each_thing_cinder_asks_the_internet_for_by_itself() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    app.settings = settings::Settings::default();
    let drawn = crate::pages::tests::texts(&ctx, &mut app, show);
    assert!(drawn.iter().any(|t| t == "Check automatically"), "{drawn:?}");
    // Epic Games is only read on Windows: elsewhere there is nothing to switch
    assert_eq!(drawn.iter().any(|t| t == "Download Epic Games covers"), cfg!(windows), "{drawn:?}");
    // it says when, from where, and what the other side learns
    if let Some(said) = drawn.iter().find(|t| t.contains("Epic's server")) {
        assert!(said.contains("Once each time Cinder starts") && said.contains("epicgames.com") && said.contains("IP address") && said.contains("which covers"), "{said}");
    }
}

#[test]
fn the_hardware_service_has_words_and_one_action_for_every_state() {
    use crate::hw::{setup::state, status::LAYOUT};
    let ours = env!("CARGO_PKG_VERSION");
    let live = Status { hw: LAYOUT, at: 1000, cpu_source: "Intel thermal and energy registers".into(), board_note: "Reading the motherboard's sensor chip is switched off.".into(), ..Default::default() };
    let found = |driver: Option<&str>, service: Option<&str>, status: Option<&Status>| Found { driver: driver.map(String::from), service: service.map(String::from), status: status.cloned(), board: None, fans: None };
    let said = |f: Found| {
        let st = state(&f, 1001);
        let (title, body) = hw_words(&st, &f, f.status.as_ref().filter(|s| s.live(1001)), false);
        (title, body, hw_action(&st))
    };
    let versions = format!("(PawnIO 2.2.0, service from Cinder {ours})");
    assert_eq!(said(found(None, Some(ours), Some(&live))), ("PawnIO isn't installed".into(), format!("Get it from pawnio.eu and install it, then come back here to set up Cinder's service. (service from Cinder {ours})"), Some("Get PawnIO…")));
    assert_eq!(said(found(Some("2.1.0.0"), None, None)), ("PawnIO 2.1.0.0 is too old".into(), "Cinder's service needs PawnIO 2.2.0 or newer. Get the current one from pawnio.eu.".into(), Some("Get PawnIO…")));
    assert_eq!(said(found(Some("2.2.0"), None, None)), ("Not set up".into(), "PawnIO 2.2.0 is installed. Set up Cinder's service to read the sensors: Windows asks for permission once.".into(), Some("Set up…")));
    // set up by another version: it keeps reading only while it writes this layout
    let (title, body, action) = said(found(Some("2.2.0"), Some("0.20.0"), Some(&live)));
    assert_eq!((title.as_str(), action), ("Set up by another version of Cinder", Some("Update…")));
    assert_eq!(body, format!("The service is from Cinder 0.20.0, and this is {ours}. Update it: Windows asks for permission once. It keeps reading until then. (PawnIO 2.2.0)"));
    assert!(said(found(Some("2.2.0"), Some("0.20.0"), None)).1.contains("It reads nothing for this version until then."));
    let (title, body, action) = said(found(Some("2.2.0"), Some(ours), None));
    assert!(title == "Set up, not running" && body.starts_with("Cinder starts the service when it opens") && body.ends_with(&versions) && action.is_none(), "{body}");
    // safe mode doesn't start it: that is why it is stopped, and nobody is sent to set it up again
    let stopped = found(Some("2.2.0"), Some(ours), None);
    let (title, body) = hw_words(&state(&stopped, 1001), &stopped, None, true);
    assert!(title == "Set up, not running" && body.starts_with("Cinder doesn't start the service in safe mode") && !body.contains("set it up again") && body.ends_with(&versions), "{body}");
    // (every other state reads the same in safe mode)
    let missing = found(Some("2.2.0"), None, None);
    assert_eq!(hw_words(&state(&missing, 1001), &missing, None, true), hw_words(&state(&missing, 1001), &missing, None, false));
    let failed = Status { errors: vec!["PawnIO didn't take its module on this PC.".into(), "second".into()], ..live.clone() };
    assert_eq!(said(found(Some("2.2.0"), Some(ours), Some(&failed))), ("Running, with a problem".into(), format!("PawnIO didn't take its module on this PC. {versions}"), None));
    // running: what it reads is what its document says, no more
    assert_eq!(said(found(Some("2.2.0"), Some(ours), Some(&live))), ("Running".into(), format!("Processor: Intel thermal and energy registers. Motherboard: Reading the motherboard's sensor chip is switched off. {versions}"), None));
    let unknown = Status { cpu_source: String::new(), cpu_note: "An AMD family Cinder doesn't know.".into(), board_note: String::new(), ..live.clone() };
    assert!(said(found(Some("2.2.0"), Some(ours), Some(&unknown))).1.starts_with("Processor: An AMD family Cinder doesn't know. Motherboard: no readings. "));
    // a processor whose registers give nothing (a virtual machine): the source isn't named as if it read them
    let body = |no_temp, no_power| said(found(Some("2.2.0"), Some(ours), Some(&Status { cpu_no_temp: no_temp, cpu_no_power: no_power, ..live.clone() }))).1;
    assert!(body(true, true).starts_with("Processor: Intel thermal and energy registers, which give no temperature and no power on this processor. Motherboard: "));
    assert!(body(true, false).starts_with("Processor: Intel thermal and energy registers, which give no temperature on this processor. "));
    assert!(body(false, true).starts_with("Processor: Intel thermal and energy registers, which give no power reading on this processor. "));
}

#[test]
fn the_motherboard_switch_shows_what_the_service_does_once_it_is_set_up() {
    let found = |service: bool, board| Found { service: service.then(|| "0.21.0".to_string()), board, ..Default::default() };
    // not set up: this account's choice for the set-up to come
    assert!(hw_board_shown(&found(false, None), true) && !hw_board_shown(&found(false, None), false));
    assert!(!hw_board_shown(&found(false, Some(true)), false), "a config.json left behind without a service does nothing");
    // set up: what its config.json says, whatever this account chose (another account's set-up, settings that were
    // reset, a set-up that failed after writing it)
    assert!(hw_board_shown(&found(true, Some(true)), false) && !hw_board_shown(&found(true, Some(false)), true));
    // no config.json: the service reads no chip
    assert!(!hw_board_shown(&found(true, None), true));
}

#[test]
fn the_hardware_sensors_card_offers_only_what_the_state_allows() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    app.settings = settings::Settings::default();
    let has = |drawn: &[String], what: &str| drawn.iter().any(|t| t.contains(what));
    // every system but Windows never looks, and has no card
    assert!(!has(&crate::pages::tests::texts(&ctx, &mut app, show), "Hardware sensors"));
    // the card alone, then the whole page, with the service in each made-up state
    fn card_of<const STATE: usize>(app: &mut App, ui: &mut Ui, data: &mut Shared) {
        hw_demo(app, data, STATE);
        // (in a column of no height of its own, as on the page: a row centers its parts in whatever height it is given)
        ui.allocate_ui_with_layout(vec2(720.0, 0.0), Layout::top_down(Align::Min), |ui| hw_card(app, ui));
    }
    fn page<const STATE: usize>(app: &mut App, ui: &mut Ui, data: &mut Shared) {
        hw_demo(app, data, STATE);
        show(app, ui, data);
    }
    type Page = fn(&mut App, &mut Ui, &mut Shared);
    let (cards, pages): ([Page; 3], [Page; 3]) = ([card_of::<0>, card_of::<1>, card_of::<2>], [page::<0>, page::<1>, page::<2>]);
    let cards = cards.map(|page| crate::pages::tests::texts(&ctx, &mut app, page));
    for (d, (state, action)) in cards.iter().zip([("PawnIO isn't installed", "Get PawnIO…"), ("Not set up", "Set up…"), ("Running", "Remove")]) {
        assert!(has(d, "Hardware sensors") && has(d, "a signed driver from pawnio.eu") && has(d, "sets case fan speeds only with Case fan control on, below, and never a power limit or voltage"), "{d:?}");
        // no more than is true: nothing here ran on real hardware, the service does write one lock bit on Nuvoton
        // chips (so no "only reads"), and PawnIO can't be updated under an open Cinder
        assert!(has(d, "have been run on one Intel laptop and one AMD Ryzen desktop so far") && has(d, "Before updating or removing PawnIO, close Cinder") && !has(d, "only reads"), "{d:?}");
        assert!(!has(d, HW_BOARD), "that switch is under Experimental Features: {d:?}");
        assert!(has(d, state), "{state}: {d:?}");
        for button in ["Get PawnIO…", "Set up…", "Update…", "Remove", "Remove PawnIO…"] {
            assert_eq!(d.iter().any(|t| t == button), button == action || (button, action) == ("Remove PawnIO…", "Set up…"), "{button} while {state}: {d:?}");
        }
    }
    // a service left behind after PawnIO was removed can still be removed, beside the way to get PawnIO back
    fn left_behind(app: &mut App, ui: &mut Ui, _: &mut Shared) {
        *app.hw.lock().unwrap() = (Found { service: Some(env!("CARGO_PKG_VERSION").into()), ..Default::default() }, crate::tune::unix_now());
        ui.allocate_ui_with_layout(vec2(720.0, 0.0), Layout::top_down(Align::Min), |ui| hw_card(app, ui));
    }
    let d = crate::pages::tests::texts(&ctx, &mut app, left_behind);
    assert!(has(&d, "PawnIO isn't installed"), "{d:?}");
    for button in ["Get PawnIO…", "Set up…", "Update…", "Remove", "Remove PawnIO…"] {
        assert_eq!(d.iter().any(|t| t == button), matches!(button, "Get PawnIO…" | "Remove"), "{button} without PawnIO: {d:?}");
    }
    let drawn = pages.map(|page| crate::pages::tests::texts(&ctx, &mut app, page));
    assert!(drawn.iter().all(|d| has(d, "Hardware sensors")));
    // the processor's temperature alert follows the reading: why it can't be set, then its limit
    assert!(has(&drawn[0], "Needs more rights") && has(&drawn[1], "Needs Cinder's hardware service, which isn't set up: Settings → Hardware sensors → Set up…"));
    assert!(!has(&drawn[2], "Needs more rights") && has(&drawn[2], "Desktop CPUs slow themselves down at"), "{:?}", drawn[2]);
    // only a service that is set up is set up again by the switch, which then says so
    let again = "Windows asks for permission when you change this.";
    assert_eq!([0, 1, 2].map(|i| has(&drawn[i], again)), [false, false, true]);
    assert!(has(&cards[2], "Nuvoton NCT6798D"), "{:?}", cards[2]);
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
