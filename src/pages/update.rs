//! Settings → Updates: what's installed, what GitHub has, and the way from one to the other (src/update.rs does it).

use super::prefs::{divider, row};
use crate::app::App;
use crate::sys;
use crate::theme::*;
use crate::update::{Stage, View};
use crate::widgets::*;
use egui::{Align, Color32, RichText, Ui, vec2};
use egui_phosphor::regular as icon;

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// The one line that says where things stand: mark, color, words.
fn status(v: &View) -> (&'static str, Color32, String) {
    let new = v.found.as_ref().map_or(String::new(), |r| r.version.to_string());
    match &v.stage {
        Stage::Idle => (icon::CIRCLE, pal().text3, "Not checked yet.".into()),
        Stage::Checking => (icon::ARROWS_CLOCKWISE, pal().text2, "Checking for updates…".into()),
        Stage::UpToDate => (icon::CHECK_CIRCLE, pal().good, "You're running the latest version of Cinder.".into()),
        Stage::Available => (icon::DOWNLOAD_SIMPLE, pal().accent_fg, format!("Update available: Cinder {new}")),
        Stage::Downloading(n) => {
            let size = v.found.as_ref().and_then(|r| r.asset.as_ref().ok()).map_or(0, |a| a.size);
            let words = if *n >= size { "Checking the download…".into() } else { format!("Downloading: {} of {}", mb(*n), mb(size)) };
            (icon::DOWNLOAD_SIMPLE, pal().accent_fg, words)
        }
        Stage::Ready => (icon::CHECK_CIRCLE, pal().good, format!("Cinder {new} is downloaded and checked. Restart required to finish: Cinder closes, updates and opens again.")),
        Stage::Installing | Stage::Restart(_) => (icon::ARROWS_CLOCKWISE, pal().text2, format!("Installing Cinder {new}…")),
        // an update that failed, or a check that did
        Stage::Failed(e) => (icon::WARNING_CIRCLE, pal().crit, format!("{}. {e}", if v.found.is_some() { "Update failed" } else { "Couldn't check for updates" })),
    }
}

pub fn card_ui(app: &mut App, ui: &mut Ui) {
    let v = app.update.view();
    let ctx = ui.ctx().clone();
    let r = ui.scope(|ui| card(ui, |ui| body(app, ui, &v))).response;
    // over a few frames: a page that was never drawn doesn't know its height, so it can't scroll in its first
    if app.show_update > 0 {
        app.show_update -= 1;
        ui.scroll_to_rect_animation(r.rect, Some(Align::TOP), egui::style::ScrollAnimation::none());
        ctx.request_repaint();
    }
}

fn body(app: &mut App, ui: &mut Ui, v: &View) {
    let ctx = ui.ctx().clone();
    card_title(ui, icon::ARROWS_CLOCKWISE, "Updates", "");
    ui.add_space(8.0);
    kv(ui, "Installed version", env!("CARGO_PKG_VERSION"), false);
    kv(ui, if app.settings.update_pre { "Latest version" } else { "Latest stable version" }, &v.latest.as_ref().map_or("Not known yet".into(), |v| v.to_string()), false);
    kv(ui, "Last checked", v.checked.as_deref().unwrap_or("Not since Cinder started"), true);
    ui.add_space(10.0);

    let (mark, color, words) = status(v);
    let working = matches!(v.stage, Stage::Checking | Stage::Installing | Stage::Restart(_));
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if working {
            ui.add(egui::Spinner::new().size(14.0).color(color));
        } else {
            ui.label(RichText::new(mark).font(regular(16.0)).color(color));
        }
        let text = if matches!(v.stage, Stage::Idle) { pal().text2 } else { pal().text };
        ui.add(egui::Label::new(RichText::new(words).font(medium(BODY)).color(text)).wrap());
    });
    let asset = v.found.as_ref().map(|r| &r.asset);
    if let (Stage::Downloading(n), Some(Ok(a))) = (&v.stage, asset) {
        ui.add_space(8.0);
        let frac = *n as f32 / a.size as f32;
        let (rect, bar) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), egui::Sense::hover());
        bar.widget_info(|| {
            let mut i = egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, "Download progress");
            i.value = Some(f64::from(frac * 100.0));
            i
        });
        meter(ui.painter(), rect, frac, pal().accent);
    }
    if let (Stage::Available, Some(Err(why))) = (&v.stage, asset) {
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(format!("Cinder can't install it by itself. {why}")).font(regular(BODY)).color(pal().text2)).wrap());
    }
    if let Some(notes) = v.found.as_ref().map(|r| r.notes.as_str()).filter(|n| !n.is_empty()) {
        ui.add_space(12.0);
        ui.label(RichText::new("What's new").font(medium(SMALL)).color(pal().text3));
        ui.add_space(4.0);
        egui::Frame::new().fill(pal().bg).stroke(egui::Stroke::new(1.0, pal().border)).corner_radius(10).inner_margin(12).show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("update-notes").min_scrolled_height(220.0).max_height(220.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(notes).font(regular(BODY)).color(pal().text2)).wrap());
            });
        });
    }

    ui.add_space(12.0);
    let blocked = app.update_blocked();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        match (&v.stage, asset) {
            (Stage::Downloading(_), _) => {
                if button(ui, Some(icon::X), "Cancel", Kind::Secondary).clicked() {
                    app.update.cancel();
                }
            }
            (Stage::Ready, _) => {
                let go = ui.add_enabled_ui(blocked.is_none(), |ui| button(ui, Some(icon::ARROW_CLOCKWISE), "Restart and update", Kind::Primary)).inner;
                if go.clicked() {
                    app.update.install(&ctx);
                }
            }
            (Stage::Available | Stage::Failed(_), Some(Ok(a))) => {
                let label = if matches!(v.stage, Stage::Failed(_)) { "Try again" } else { "Download and install" };
                if button(ui, Some(icon::DOWNLOAD_SIMPLE), label, Kind::Primary).on_hover_text(format!("{}, {}, from GitHub", a.name, mb(a.size))).clicked() {
                    app.update_later = None; // how this goes is worth a notice
                    app.update.download(&ctx);
                }
            }
            _ => {}
        }
        if let Some(r) = v.found.as_ref()
            && button(ui, Some(icon::ARROW_SQUARE_OUT), "Release page", Kind::Secondary).on_hover_text(&r.page).clicked()
        {
            sys::open(std::path::Path::new(&r.page));
        }
        if !matches!(v.stage, Stage::Downloading(_) | Stage::Ready | Stage::Installing | Stage::Restart(_)) {
            let check = ui.add_enabled_ui(v.stage != Stage::Checking, |ui| {
                button(ui, Some(icon::ARROWS_CLOCKWISE), "Check for updates", Kind::Secondary).on_hover_text("Asks GitHub for Cinder's newest release. Nothing about this PC is sent.")
            });
            if check.inner.clicked() {
                app.update.check(&ctx);
            }
        }
    });
    let note = match (&v.stage, asset, blocked) {
        (Stage::Ready, _, Some(why)) => Some(why),
        (Stage::Available, Some(Ok(_)), _) => Some("Cinder downloads and checks it first, then asks before it restarts. Your settings and history stay."),
        _ => None,
    };
    if let Some(note) = note {
        ui.add_space(6.0);
        ui.label(RichText::new(note).font(regular(SMALL)).color(pal().text3));
    }
    ui.add_space(8.0);
    divider(ui);
    let mut on = app.settings.update_check;
    row(ui, "Check automatically", "Asks GitHub for a newer version when Cinder starts and every 12 hours while it's open. Nothing is downloaded or installed until you say so.", |ui: &mut Ui| {
        if toggle(ui, &mut on, "Check for updates automatically").changed() {
            app.settings.update_check = on;
            app.update.auto(on);
            app.sync_settings();
        }
    });
    divider(ui);
    let mut on = app.settings.update_pre;
    // (not while an update is on its way: the check that follows would wait for it, and this would look ignored)
    let free = !matches!(v.stage, Stage::Checking | Stage::Downloading(_) | Stage::Ready | Stage::Installing | Stage::Restart(_));
    row(ui, "Download pre-release versions", "Also offers versions that are still being tested, which can have more bugs. Turned off again, Cinder stays on the version you have until a newer finished one is out.", |ui: &mut Ui| {
        if ui.add_enabled_ui(free, |ui| toggle(ui, &mut on, "Download pre-release versions")).inner.changed() {
            app.settings.update_pre = on;
            app.sync_settings();
            app.update.pre_releases(on);
            app.update.check(&ctx);
        }
    });
    // the one other thing Cinder asks the internet for by itself. Only Windows has an Epic Games launcher to read
    if cfg!(windows) {
        divider(ui);
        let mut on = app.settings.epic_covers;
        row(ui, "Download Epic Games covers", COVERS, |ui: &mut Ui| {
            if toggle(ui, &mut on, "Download Epic Games covers when Cinder starts").changed() {
                app.settings.epic_covers = on;
                app.sync_settings();
            }
        });
    }
}

/// What the covers switch says: what is fetched and when, and what the other side learns.
const COVERS: &str = "Once each time Cinder starts, fetches the covers of your installed Epic Games games that aren't on this PC yet, from Epic's server (epicgames.com). Epic's server sees your public IP address and which covers are asked for. Off, those games show their names, and covers already downloaded stay.";

/// A made-up release at one stage, for pictures and tests.
#[cfg(test)]
pub fn demo(app: &mut App, stage: Stage, file: bool) {
    let notes = "What's new in Beta 0.21.0\n\nWindows: faster start\nCinder's window opens about half a second sooner.\n\nFixed\n- The Drives page no longer shows a drive twice after it is plugged in again.\n- Fan curves keep their last point.";
    app.page = crate::app::Page::Settings;
    app.update.set(View {
        latest: Some(if stage == Stage::UpToDate { crate::update::installed() } else { semver::Version::new(0, 21, 0) }),
        found: (!matches!(stage, Stage::Idle | Stage::UpToDate | Stage::Checking)).then(|| crate::update::demo_release(notes, file)),
        checked: Some("2026-12-25 14:05:09".into()),
        stage,
    });
}
