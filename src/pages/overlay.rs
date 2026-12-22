//! Game overlay: design the in-game overlay with a live preview, then apply it to one of Steam's
//! Performance Overlay levels (and to desktop-mode games run through MangoHud). On Windows Cinder draws
//! the same layout itself (src/hud.rs), with this page's layout code.

use super::prefs::divider;
use super::tuning::{setting_row, slider_row};
use crate::app::App;
use crate::fps::Frames;
use crate::overlay::{self, Overlay, PARTS, POSITIONS, ROWS, Row, SensorRef};
use crate::sampler::{Shared, m};
use crate::settings::Settings;
use crate::theme::*;
use crate::widgets::*;
use egui::epaint::Mesh;
use egui::{Color32, CursorIcon, FontId, Galley, Painter, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2};
use egui_phosphor::regular as icon;
use std::sync::Arc;

#[derive(Default)]
pub struct OverlayUi {
    pub draft: Option<Overlay>,
    /// Whether Cinder's overlay files are in place; None = look again.
    written: Option<bool>,
    screen: Option<Vec2>,
    /// The window is too narrow for the side-by-side preview: show() puts it above the editor.
    stacked: bool,
    /// Windows: the FPS permission was given in this run; it counts from the next sign-in.
    #[cfg(windows)]
    pub fps_allowed: bool,
}

fn draft(app: &mut App) -> &mut Overlay {
    app.overlay.draft.get_or_insert_with(|| app.settings.overlay.clone())
}

fn written(app: &mut App) -> bool {
    *app.overlay.written.get_or_insert_with(overlay::written)
}

pub fn header_actions(app: &mut App, ui: &mut Ui) {
    if !mangohud_installed() {
        return;
    }
    if button(ui, Some(icon::ARROW_COUNTER_CLOCKWISE), "Default layout", Kind::Secondary).on_hover_text("Load the starting layout into the editor").clicked() {
        app.overlay.draft = Some(Overlay::default());
    }
    if !cfg!(windows) && written(app) && button(ui, Some(icon::X), "Remove", Kind::Ghost).on_hover_text("Delete the overlay files so Steam's own layouts come back").clicked() {
        match overlay::remove() {
            Ok(()) => {
                app.overlay.written = Some(false);
                app.toast("Overlay removed", true);
            }
            Err(e) => app.toast(format!("Couldn't remove the overlay: {e}"), false),
        }
    }
}

pub fn footer(app: &mut App, ui: &mut Ui, data: &Shared) {
    if !mangohud_installed() {
        return;
    }
    let o = draft(app).clone();
    let dirty = o != app.settings.overlay;
    if !dirty && (cfg!(windows) || written(app)) {
        return;
    }
    let text = if dirty { "Unsaved overlay changes".to_string() } else { format!("Not applied yet: Steam's level {} shows its own layout", o.level) };
    match save_bar(ui, "overlay-footer", &text, true, dirty) {
        Some(true) => apply(app, data, o),
        Some(false) => app.overlay.draft = Some(app.settings.overlay.clone()),
        None => {}
    }
}

fn apply(app: &mut App, data: &Shared, o: Overlay) {
    if cfg!(windows) {
        // no files: the overlay's window takes the layout from the settings
        app.settings.overlay = o;
        app.sync_settings();
        return app.toast(if app.settings.overlay_on { "Overlay updated" } else { "Overlay saved. Turn it on at the top of this page to see it." }, true);
    }
    let gpu = data.info.gpu_dev.as_deref().and_then(overlay::gpu_power_file);
    match overlay::write(&o, app.settings.fahrenheit, gpu.as_deref()) {
        Ok(()) => {
            app.overlay.written = Some(true);
            app.toast(format!("Overlay set for Steam's level {}", o.level), true);
            app.settings.overlay = o;
            app.sync_settings();
        }
        Err(e) => app.toast(format!("Couldn't write the overlay: {e}"), false),
    }
}

/// Checked once per run: installing it means restarting Cinder.
fn mangohud_installed() -> bool {
    if cfg!(test) || cfg!(windows) {
        return true; // the screenshot tests show the editor; Windows draws the overlay itself
    }
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path).chain([std::path::PathBuf::from("/usr/bin")]).any(|d| d.join("mangohud").exists() || d.join("mangoapp").exists())
    })
}

pub fn show(app: &mut App, ui: &mut Ui, data: &Shared) {
    if !mangohud_installed() {
        card(ui, |ui| {
            ui.label(RichText::new("MangoHud isn't installed").font(semibold(TITLE)).color(pal().text));
            ui.label(RichText::new("The overlay is drawn by MangoHud. Install the mangohud package from your software store, then restart Cinder.").font(regular(BODY)).color(pal().text2));
        });
        return;
    }
    if cfg!(windows) {
        windows_card(app, ui);
        ui.add_space(GAP);
    }
    if app.overlay.stacked {
        preview_card(app, ui, data);
        if cfg!(windows) {
            ui.add_space(GAP);
        }
    }
    let mut o = draft(app).clone();
    if !cfg!(windows) {
        if where_card(ui, &mut o) {
            app.toast("Copied", true);
        }
        ui.add_space(GAP);
    }
    rows_card(ui, &mut o, data, &app.settings);
    ui.add_space(GAP);
    layout_card(ui, &mut o);
    ui.add_space(GAP);
    look_card(ui, &mut o);
    app.overlay.draft = Some(o);
}

/// Windows: the switch, and what to expect. Cinder draws the overlay in a window above the game, so nothing is
/// added to the game itself.
fn windows_card(app: &mut App, ui: &mut Ui) {
    #[cfg_attr(not(windows), allow(unused_mut, unused_variables))]
    let (mut switched, mut allow) = (false, false);
    card(ui, |ui| {
        card_title(ui, icon::GAME_CONTROLLER, "Show it", "");
        ui.add_space(12.0);
        setting_row(ui, "Show the overlay", "On top of games and everything else, on the screen the game is on. Alt+Shift+F9 hides and shows it while you play.", |ui| {
            switched = toggle(ui, &mut app.settings.overlay_on, "Show the overlay").changed();
        });
        divider(ui);
        let notes = "Cinder has to be running (it can be minimized). The overlay shows over games in borderless or windowed mode; a game in exclusive fullscreen covers it, so switch that game to borderless. Cinder doesn't put anything inside the game, which keeps it clear of anti-cheat: FPS is counted from Windows' own record of the frames the program in front shows.";
        ui.label(RichText::new(notes).font(regular(SMALL)).color(pal().text3));
        #[cfg(windows)]
        match crate::fps::STATE.load(std::sync::atomic::Ordering::Relaxed) {
            0 | crate::fps::RUNNING => {}
            crate::fps::DENIED if app.overlay.fps_allowed => {
                divider(ui);
                ui.label(RichText::new("FPS is allowed. Sign out of Windows and back in to start it; until then it shows a dash.").font(regular(SMALL)).color(pal().text2));
            }
            crate::fps::DENIED => {
                divider(ui);
                let why = "Windows only lets accounts in its Performance Log Users group count a game's frames. Cinder can add your account (Windows asks for permission). Programs you run can then read Windows' performance records too, and your account stays in the group until you take it out, also after uninstalling Cinder. It takes effect when you next sign in to Windows (if you already allowed it, sign out and back in); until then FPS shows a dash.";
                setting_row(ui, "FPS needs a one-time permission", why, |ui| allow = button(ui, None, "Allow FPS…", Kind::Primary).clicked());
            }
            code => {
                divider(ui);
                ui.label(RichText::new(format!("Windows refused to count frames (code {code}), so FPS shows a dash.")).font(regular(SMALL)).color(pal().warn));
            }
        }
    });
    #[cfg(windows)]
    if allow {
        let ctx = ui.ctx().clone();
        app.allow_fps(&ctx);
    }
    if switched {
        app.sync_settings();
    }
}

/// Returns true when the launch option was copied.
fn where_card(ui: &mut Ui, o: &mut Overlay) -> bool {
    let mut copied = false;
    card(ui, |ui| {
        card_title(ui, icon::GAME_CONTROLLER, "Where it shows", "");
        ui.add_space(12.0);
        let mut i = (o.level.clamp(1, 4) - 1) as usize;
        let hint = format!("Quick Access (···) › Performance › Performance Overlay Level {}. The other levels keep Steam's layouts.", i + 1);
        setting_row(ui, "Game Mode", &hint, |ui| {
            if segmented(ui, "ov-level", &mut i, &["Level 1", "Level 2", "Level 3", "Level 4"]) {
                o.level = i as u8 + 1;
            }
        });
        divider(ui);
        setting_row(ui, "Desktop mode", "Add  mangohud %command%  to a game's launch options in Steam.", |ui| {
            if button(ui, Some(icon::COPY), "Copy", Kind::Secondary).clicked() {
                ui.ctx().copy_text("mangohud %command%".into());
                copied = true;
            }
        });
    });
    copied
}

/// A reading toggle under a line, ticked when on.
fn chip(ui: &mut Ui, label: &str, on: bool) -> bool {
    let text = if on { format!("{} {label}", icon::CHECK) } else { label.to_string() };
    let g = galley(ui.painter(), text, medium(SMALL), pal().text);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 22.0, 26.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(egui::Role::CheckBox, true, on, label));
    let (fill, stroke, fg) = if on {
        (mix(pal().card, pal().accent, 0.22), pal().accent.gamma_multiply(0.7), pal().text)
    } else if resp.hovered() {
        (pal().hover, pal().border_hi, pal().text)
    } else {
        (Color32::TRANSPARENT, pal().border_hi, pal().text2)
    };
    let p = ui.painter();
    p.rect(r, 13, fill, Stroke::new(1.0, stroke), StrokeKind::Inside);
    if crate::widgets::focus_visible(&resp) {
        p.rect_stroke(r.expand(2.0), 15, Stroke::new(2.0, pal().accent_fg), StrokeKind::Outside);
    }
    p.galley_with_override_text_color(r.center() - g.size() / 2.0, g, fg);
    resp.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// The name a picked sensor starts with: the user's fan names, and the drive model for NVMe.
fn sensor_label(chip: &str, label: &str, names: &Settings) -> String {
    if chip.starts_with("Motherboard")
        && let Some(n) = label.strip_prefix("Fan ").and_then(|n| n.parse::<u8>().ok())
    {
        return names.fan_name(n);
    }
    match chip.strip_prefix("NVMe · ") {
        Some(model) if label == "Composite" => model.to_string(),
        _ => label.to_string(),
    }
}

fn rows_card(ui: &mut Ui, o: &mut Overlay, data: &Shared, names: &Settings) {
    card(ui, |ui| {
        card_title(ui, icon::LIST_CHECKS, "What it shows", "Top to bottom");
        ui.add_space(8.0);
        let n = o.rows.len();
        let (mut swap, mut remove) = (None, None);
        for i in 0..n {
            if !overlay::row_ok(&o.rows[i].id) {
                continue; // a line this system can't show
            }
            // the shown lines above and below (Windows hides some): the arrows step over hidden ones
            let prev = (0..i).rfind(|&j| overlay::row_ok(&o.rows[j].id));
            let next = (i + 1..n).find(|&j| overlay::row_ok(&o.rows[j].id));
            if prev.is_some() {
                let r = ui.available_rect_before_wrap();
                ui.painter().hline(r.x_range(), r.top().round() + 0.5, Stroke::new(1.0, pal().border));
            }
            let name = ROWS.iter().find(|r| r.0 == o.rows[i].id).map_or("", |r| r.1);
            ui.horizontal(|ui| {
                ui.set_min_height(42.0);
                let row = &mut o.rows[i];
                toggle(ui, &mut row.on, name);
                ui.add_space(8.0);
                match &mut row.sensor {
                    Some(s) => {
                        ui.add(egui::TextEdit::singleline(&mut s.label).desired_width(170.0).char_limit(32).font(medium(BODY)))
                            .on_hover_text(format!("{} · {}", s.chip, s.name));
                    }
                    None => {
                        ui.label(RichText::new(name).font(medium(BODY)).color(if row.on { pal().text } else { pal().text2 }));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if row.sensor.is_some() && button(ui, Some(icon::TRASH), "", Kind::Ghost).on_hover_text("Remove this sensor").clicked() {
                        remove = Some(i);
                    }
                    if ui.add_enabled_ui(next.is_some(), |ui| button(ui, Some(icon::CARET_DOWN), "", Kind::Ghost)).inner.on_hover_text("Move down").clicked() {
                        swap = next.map(|j| (i, j));
                    }
                    if ui.add_enabled_ui(prev.is_some(), |ui| button(ui, Some(icon::CARET_UP), "", Kind::Ghost)).inner.on_hover_text("Move up").clicked() {
                        swap = prev.map(|j| (j, i));
                    }
                });
            });
            let indent = egui::Frame::new().inner_margin(egui::Margin { left: 48, right: 0, top: 0, bottom: 10 });
            if let Some(s) = &o.rows[i].sensor {
                indent.show(ui, |ui| ui.label(RichText::new(format!("{} · {}", s.chip, s.name)).font(regular(SMALL)).color(pal().text3)));
            }
            let id = o.rows[i].id.clone();
            if o.rows[i].on && PARTS.iter().any(|p| p.0 == id && overlay::part_ok(p.1)) {
                indent.show(ui, |ui| ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for (_, key, label) in PARTS.iter().filter(|p| p.0 == id && overlay::part_ok(p.1)) {
                        let on = o.parts.contains(*key);
                        if chip(ui, label, on) {
                            if on {
                                o.parts.remove(*key);
                            } else {
                                o.parts.insert(key.to_string());
                            }
                        }
                    }
                }));
            }
        }
        if let Some((a, b)) = swap {
            o.rows.swap(a, b);
        }
        if let Some(i) = remove {
            o.rows.remove(i);
        }
        ui.add_space(10.0);
        let hint = if data.sensors.is_empty() { "Reading sensors…" } else { "Add any sensor…" };
        egui::ComboBox::from_id_salt("ov-add").icon(caret).selected_text(RichText::new(format!("{}  {hint}", icon::PLUS)).color(pal().text2)).width(340.0).height(420.0).show_ui(ui, |ui| {
            let mut last = "";
            for s in &data.sensors {
                if s.chip != last {
                    ui.label(RichText::new(&s.chip).font(semibold(SMALL)).color(pal().text3));
                    last = &s.chip;
                }
                let now = if s.value.is_finite() { format!("  {} {}", num(s.value, if s.unit == "V" { 2 } else { 0 }), s.unit) } else { String::new() };
                // Windows' readings have no file: the overlay finds them by name
                if ui.selectable_label(false, format!("{}{now}", s.label)).clicked()
                    && let Some(path) = if cfg!(windows) { Some(String::new()) } else { s.stable_path() }
                {
                    let label = sensor_label(&s.chip, &s.label, names);
                    let sensor = SensorRef { label, chip: s.chip.clone(), name: s.label.clone(), path, unit: s.unit.to_string(), div: s.div };
                    o.rows.push(Row { id: "sensor".into(), on: true, sensor: Some(sensor) });
                }
            }
        });
    });
}

/// MangoHud's eight anchors as a little screen; the middle has none.
fn position_picker(ui: &mut Ui, pos: &mut String) {
    let cell = vec2(30.0, 18.0);
    let (rect, _) = ui.allocate_exact_size(vec2(cell.x * 3.0 + 12.0, cell.y * 3.0 + 12.0), Sense::hover());
    ui.painter().rect(rect, 6, pal().well, Stroke::new(1.0, pal().border), StrokeKind::Inside);
    for (i, name) in POSITIONS.iter().enumerate() {
        if name.is_empty() {
            continue;
        }
        let r = Rect::from_min_size(rect.min + vec2(4.0 + (i % 3) as f32 * (cell.x + 2.0), 4.0 + (i / 3) as f32 * (cell.y + 2.0)), cell);
        let resp = ui.interact(r, egui::Id::unique("ov-pos").with(i), Sense::click());
        let sel = *pos == *name;
        resp.widget_info(|| WidgetInfo::selected(egui::Role::RadioButton, true, sel, name.replace('-', " ")));
        if resp.clicked() {
            *pos = name.to_string();
        }
        let fill = if sel { pal().accent } else if resp.hovered() { pal().raised_hi } else { pal().raised };
        ui.painter().rect_filled(r.shrink(1.0), 3, fill);
        if crate::widgets::focus_visible(&resp) {
            ui.painter().rect_stroke(r, 3, Stroke::new(2.0, pal().accent_fg), StrokeKind::Outside);
        }
        resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(name.replace('-', " "));
    }
}

fn layout_card(ui: &mut Ui, o: &mut Overlay) {
    card(ui, |ui| {
        card_title(ui, icon::ARROWS_OUT_CARDINAL, "Position & size", "");
        ui.add_space(12.0);
        setting_row(ui, "Position", "", |ui| position_picker(ui, &mut o.position));
        divider(ui);
        let mut lay = o.horizontal as usize;
        setting_row(ui, "Layout", "", |ui| {
            if segmented(ui, "ov-layout", &mut lay, &["Vertical", "Horizontal"]) {
                o.horizontal = lay == 1;
            }
        });
        ui.add_space(14.0);
        if !o.horizontal {
            let mut per = o.columns - 1;
            slider_row(ui, "Readings per line", &mut per, (1, 8), 1, Some(4), "", "More than this wrap onto a second line.");
            o.columns = per + 1;
            ui.add_space(14.0);
        }
        slider_row(ui, "Text size", &mut o.font_size, (12, 64), 1, Some(24), "px", "");
        ui.add_space(14.0);
        slider_row(ui, "Move sideways", &mut o.offset[0], (-600, 600), 5, Some(0), "px", "Positive moves it right.");
        ui.add_space(14.0);
        slider_row(ui, "Move up or down", &mut o.offset[1], (-400, 400), 5, Some(0), "px", "Positive moves it down.");
    });
}

fn look_card(ui: &mut Ui, o: &mut Overlay) {
    card(ui, |ui| {
        card_title(ui, icon::PALETTE, "Look", "");
        ui.add_space(12.0);
        slider_row(ui, "Background opacity", &mut o.background, (0, 100), 5, Some(50), "%", "");
        ui.add_space(14.0);
        slider_row(ui, "Corner rounding", &mut o.corners, (0, 24), 1, Some(8), "px", "");
        ui.add_space(8.0);
        setting_row(ui, "Text outline", "A thin dark edge that keeps text readable over bright scenes.", |ui| {
            toggle(ui, &mut o.outline, "Text outline");
        });
        divider(ui);
        ui.label(RichText::new("Colors").font(medium(BODY)).color(pal().text));
        ui.add_space(10.0);
        let c = &mut o.colors;
        let list: [(&str, &mut [u8; 3]); 8] = [
            ("Text", &mut c.text),
            ("Background", &mut c.background),
            ("GPU", &mut c.gpu),
            ("CPU", &mut c.cpu),
            ("VRAM", &mut c.vram),
            ("RAM", &mut c.ram),
            ("FPS & game info", &mut c.fps),
            ("Frame time graph", &mut c.frametime),
        ];
        egui::Grid::new("ov-colors").num_columns(4).spacing([18.0, 10.0]).min_col_width(60.0).show(ui, |ui| {
            for (i, (name, rgb)) in list.into_iter().enumerate() {
                ui.label(RichText::new(name).font(regular(BODY)).color(pal().text2));
                ui.color_edit_button_srgb(rgb);
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
    });
}

// ---------------------------------------------------------------- preview

/// The connected display's preferred mode, which Game Mode renders at (Windows: the main screen).
fn screen_px() -> Vec2 {
    #[cfg(windows)]
    return crate::hud::screen_px();
    #[cfg(not(windows))]
    screen_px_linux()
}

#[cfg(not(windows))]
fn screen_px_linux() -> Vec2 {
    for e in std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten() {
        let p = e.path();
        if std::fs::read_to_string(p.join("status")).is_ok_and(|s| s.trim() == "connected")
            && let Some(mode) = std::fs::read_to_string(p.join("modes")).ok().and_then(|m| m.lines().next().map(str::to_string))
            && let Some((w, h)) = mode.split_once('x')
            && let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<f32>())
        {
            return vec2(w, h);
        }
    }
    vec2(2560.0, 1440.0)
}

/// One overlay line: a coloured label and its readings (value, raised unit), a bare text line, or the graph.
/// `small` lines are custom text (CPU power, total power, sensors), which MangoHud draws in its small font.
struct Line {
    label: String,
    color: Color32,
    cells: Vec<(String, &'static str)>,
    graph: bool,
    /// The graph's frame times, ms.
    ms: Vec<f32>,
    small: bool,
}

fn line(label: impl Into<String>, color: [u8; 3], cells: Vec<(String, &'static str)>) -> Line {
    Line { label: label.into(), color: Color32::from_rgb(color[0], color[1], color[2]), cells, graph: false, ms: Vec::new(), small: false }
}

/// What the previews show for a game's frames: no game is running in Cinder's own window.
fn example_frames() -> Frames {
    Frames { fps: 144.0, ms: frametimes().to_vec() }
}

/// The overlay's lines with this PC's live readings and the game's `frames`.
fn lines(o: &Overlay, data: &Shared, f: bool, screen: Vec2, frames: &Frames) -> Vec<Line> {
    let (v, c) = (&data.now.v, &o.colors);
    let n0 = |x: f32| if x.is_finite() { format!("{x:.0}") } else { "–".into() };
    let n1 = |x: f32| if x.is_finite() { format!("{x:.1}") } else { "–".into() };
    // MangoHud draws % and degrees full size, other units small and raised
    let pct = |x: f32| (format!("{}%", n0(x)), "");
    let deg = |x: f32| format!("{}{}", n0(temp_val(x, f)), if f { "°F" } else { "°C" });
    let parts = |id: &'static str| PARTS.iter().filter(move |p| p.0 == id && o.has(p.1) && overlay::part_ok(p.1)).map(|p| p.1);
    let small = |label: &str, value: String| Line { small: true, ..line(label, c.text, vec![(value, "")]) };
    let mut out = Vec::new();
    for r in o.rows.iter().filter(|r| r.on && overlay::row_ok(&r.id)) {
        let l = match r.id.as_str() {
            "gpu_stats" => {
                let mut cells = vec![pct(v[m::GPU_USE])];
                cells.extend(parts("gpu_stats").map(|k| match k {
                    "gpu_temp" => (deg(v[m::GPU_EDGE]), ""),
                    "gpu_junction_temp" => (deg(v[m::GPU_HOT]), "Jnc"),
                    "gpu_mem_temp" => (deg(v[m::GPU_MEMT]), "Mem"),
                    // NVIDIA on Windows reports the fan in percent only
                    "gpu_fan" if !v[m::GPU_FAN].is_finite() && v[m::GPU_FAN_PCT].is_finite() => pct(v[m::GPU_FAN_PCT]),
                    "gpu_fan" => (n0(v[m::GPU_FAN]), "RPM"),
                    "gpu_core_clock" => (n0(v[m::GPU_SCLK]), "MHz"),
                    "gpu_power" => (n1(v[m::GPU_W]), "W"),
                    _ => (n0(v[m::GPU_MV]), "mV"),
                }));
                line("GPU", c.gpu, cells)
            }
            "cpu_stats" => {
                let mut cells = vec![pct(v[m::CPU_USE])];
                cells.extend(parts("cpu_stats").map(|k| if k == "cpu_temp" { (deg(v[m::CPU_TEMP]), "") } else { (n0(v[m::CPU_MHZ]), "MHz") }));
                line("CPU", c.cpu, cells)
            }
            "cpu_power" => small("CPU power", format!("{} W", n0(v[m::CPU_W]))),
            "total_power" => small("Total power", format!("{} W", n0(v[m::TOTAL_W]))),
            "vram" => {
                let mut cells = vec![(n1(v[m::VRAM]), "GiB")];
                cells.extend(parts("vram").map(|_| (n0(v[m::GPU_MCLK]), "MHz")));
                line("VRAM", c.vram, cells)
            }
            "ram" => {
                let mut cells = vec![(n1(v[m::RAM]), "GiB")];
                cells.extend(parts("ram").map(|k| if k == "swap" { (n1(data.now.swap_used_gb), "GiB") } else { ("2.1".to_string(), "GiB") }));
                line("RAM", c.ram, cells)
            }
            "fps" => {
                let mut cells = vec![(n0(frames.fps), "FPS")];
                cells.extend(parts("fps").map(|_| (n1(1000.0 / frames.fps), "ms")));
                // MangoHud names the game's graphics layer here; Windows' overlay doesn't know it
                line(if cfg!(windows) { "FPS" } else { "DXVK" }, c.fps, cells)
            }
            "frame_timing" => Line { graph: true, ms: frames.ms.clone(), ..line("Frametime", c.fps, vec![]) },
            "core_load" => {
                for (i, core) in data.now.cores.iter().enumerate() {
                    out.push(line(format!("CPU{i}"), c.cpu, vec![pct(core.usage)]));
                }
                continue;
            }
            "resolution" => line("Resolution", c.text, vec![(format!("{}x{}", screen.x, screen.y), "")]),
            "engine_version" => line("DXVK 2.6 · Vulkan 1.4", c.fps, vec![]),
            "wine" => line("Proton 10.0", c.fps, vec![]),
            "gpu_name" => line(data.info.gpu_name.clone(), c.gpu, vec![]),
            "time" => line({ let [.., h, mi, sec] = crate::sys::local_time(); format!("{h:02}:{mi:02}:{sec:02}") }, c.text, vec![]),
            _ => {
                let Some(s) = &r.sensor else { continue };
                let x = data.sensors.iter().find(|x| x.chip == s.chip && x.label == s.name).map_or(f32::NAN, |x| x.value);
                let value = match s.unit.as_str() {
                    "°C" => deg(x),
                    "V" => format!("{} V", if x.is_finite() { format!("{x:.2}") } else { "–".into() }),
                    "A" => format!("{} A", n1(x)),
                    "%" => format!("{}%", n0(x)),
                    u => format!("{} {u}", n0(x)),
                };
                small(&s.label, value)
            }
        };
        out.push(l);
    }
    out
}

enum Item {
    Text(Pos2, Arc<Galley>),
    /// The frame-time graph and its frame times, ms.
    Graph(Rect, Vec<f32>),
}

/// The overlay laid out at scale `s` (screen pixels → points), relative to its top-left corner.
struct Hud {
    size: Vec2,
    items: Vec<Item>,
}

/// Proportions measured from MangoHud 0.8 at font_size 24: columns about five font sizes wide,
/// small text at 0.55, a 2.4-line frame-time block with its caption.
fn layout(p: &Painter, lines: &[Line], o: &Overlay, s: f32) -> Hud {
    let fs = (o.font_size.clamp(8, 96) as f32 * s).max(1.0);
    let (font, small) = (medium(fs), medium((fs * 0.55).max(1.0)));
    let text = Color32::from_rgb(o.colors.text[0], o.colors.text[1], o.colors.text[2]);
    let g = |t: &str, f: &FontId, c: Color32| p.layout_no_wrap(t.to_string(), f.clone(), c);
    let (pad, gap, gh) = (fs * 0.35, fs * 0.5, fs * 2.4);
    let lh = |l: &Line| if l.small { fs * 0.62 } else { fs * 1.2 };
    let cell = |l: &Line, (v, u): &(String, &str)| (g(v, if l.small { &small } else { &font }, text), (!u.is_empty()).then(|| g(u, &small, text)));
    let caption = |l: &Line| {
        let (lo, hi) = l.ms.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        let range = if l.ms.is_empty() { "min – · max –".to_string() } else { format!("min {lo:.1}ms · max {hi:.1}ms") };
        (g(&l.label, &small, l.color), g(&range, &small, text))
    };
    let mut items = Vec::new();

    if o.horizontal {
        let mut x = pad;
        let h = if lines.iter().any(|l| l.graph) { gh } else { fs * 1.2 };
        let mid = pad + h / 2.0;
        for (i, l) in lines.iter().enumerate() {
            if i > 0 {
                x += gap * 1.4;
            }
            if l.graph {
                let (cap, _) = caption(l);
                items.push(Item::Text(pos2(x, pad), cap));
                items.push(Item::Graph(Rect::from_min_size(pos2(x, pad + fs * 0.7), vec2(fs * 6.0, h - fs * 0.9)), l.ms.clone()));
                x += fs * 6.0;
                continue;
            }
            let lg = g(&l.label, if l.small { &small } else { &font }, l.color);
            items.push(Item::Text(pos2(x, mid - lg.size().y / 2.0), lg.clone()));
            x += lg.size().x;
            for c in &l.cells {
                let (vg, ug) = cell(l, c);
                x += gap * 0.6;
                let vy = mid - vg.size().y / 2.0;
                items.push(Item::Text(pos2(x, vy), vg.clone()));
                x += vg.size().x;
                if let Some(ug) = ug {
                    items.push(Item::Text(pos2(x + fs * 0.06, vy + fs * 0.08), ug.clone()));
                    x += ug.size().x + fs * 0.06;
                }
            }
        }
        return Hud { size: vec2(x + pad, h + pad * 2.0), items };
    }

    // vertical: a table of a label column and `per` reading columns; extra readings wrap under the first
    let per = (o.columns.clamp(2, 10) - 1) as usize;
    type Cell = (Arc<Galley>, Option<Arc<Galley>>);
    enum V {
        Cells(Option<Arc<Galley>>, Vec<Cell>, f32),
        Text(Arc<Galley>),
        Graph(Arc<Galley>, Arc<Galley>, Vec<f32>),
    }
    let mut rows = Vec::new();
    for l in lines {
        if l.graph {
            let (cap, range) = caption(l);
            rows.push(V::Graph(cap, range, l.ms.clone()));
        } else if l.cells.is_empty() {
            rows.push(V::Text(g(&l.label, &font, l.color)));
        } else {
            for (k, chunk) in l.cells.chunks(per).enumerate() {
                let label = (k == 0).then(|| g(&l.label, if l.small { &small } else { &font }, l.color));
                rows.push(V::Cells(label, chunk.iter().map(|c| cell(l, c)).collect(), lh(l)));
            }
        }
    }
    let mut label_w = fs * 3.4;
    let mut cols = vec![(0.0f32, 0.0f32); per];
    let mut text_w = 0.0f32;
    for r in &rows {
        match r {
            V::Cells(label, cells, _) => {
                label_w = label_w.max(label.as_ref().map_or(0.0, |l| l.size().x));
                for (j, (vg, ug)) in cells.iter().enumerate() {
                    cols[j].0 = cols[j].0.max(vg.size().x);
                    cols[j].1 = cols[j].1.max(ug.as_ref().map_or(0.0, |u| u.size().x + fs * 0.06));
                }
            }
            V::Text(t) => text_w = text_w.max(t.size().x),
            V::Graph(..) => text_w = text_w.max(fs * 8.0),
        }
    }
    let used = cols.iter().filter(|c| c.0 > 0.0).count();
    for c in &mut cols {
        c.0 = c.0.max(fs * 4.6 - c.1); // readings sit right-aligned in wide, even columns
    }
    let table_w = label_w + cols.iter().take(used).map(|c| gap + c.0 + c.1).sum::<f32>();
    let content_w = table_w.max(text_w);
    let mut y = pad;
    for r in rows {
        match r {
            V::Graph(cap, range, ms) => {
                items.push(Item::Text(pos2(pad + content_w - range.size().x, y), range));
                items.push(Item::Text(pos2(pad, y), cap));
                items.push(Item::Graph(Rect::from_min_size(pos2(pad, y + fs * 0.8), vec2(content_w, gh - fs * 1.0)), ms));
                y += gh;
            }
            V::Text(t) => {
                items.push(Item::Text(pos2(pad, y + (fs * 1.2 - t.size().y) / 2.0), t));
                y += fs * 1.2;
            }
            V::Cells(label, cells, h) => {
                let mid = y + h / 2.0;
                if let Some(l) = label {
                    items.push(Item::Text(pos2(pad, mid - l.size().y / 2.0), l));
                }
                let mut x = pad + label_w;
                for (j, (vg, ug)) in cells.into_iter().enumerate() {
                    x += gap;
                    // readings right-aligned in their column, units raised after them
                    let vy = mid - vg.size().y / 2.0;
                    items.push(Item::Text(pos2(x + cols[j].0 - vg.size().x, vy), vg));
                    if let Some(ug) = ug {
                        items.push(Item::Text(pos2(x + cols[j].0 + fs * 0.06, vy + fs * 0.08), ug));
                    }
                    x += cols[j].0 + cols[j].1;
                }
                y += h;
            }
        }
    }
    Hud { size: vec2(content_w + pad * 2.0, y + pad), items }
}

/// A made-up but steady frame-time trace with the odd stutter.
fn frametimes() -> [f32; 64] {
    std::array::from_fn(|i| {
        let x = ((i as u32).wrapping_mul(2_654_435_761) >> 16) as f32 / 65535.0;
        6.9 + (x - 0.5) * 0.9 + if i % 23 == 11 { 4.5 } else { 0.0 }
    })
}

fn paint(p: &Painter, hud: &Hud, at: Pos2, o: &Overlay, s: f32) {
    let c = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
    let bg = c(o.colors.background);
    let alpha = (o.background.clamp(0, 100) as f32 / 100.0 * 255.0) as u8;
    let rect = Rect::from_min_size(at, hud.size);
    p.rect_filled(rect, o.corners.clamp(0, 30) as f32 * s, Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), alpha));
    let fs = o.font_size as f32 * s;
    let t = (1.5 * s).clamp(0.4, 2.0);
    for it in &hud.items {
        match it {
            Item::Text(pos, g) => {
                let pos = at + pos.to_vec2();
                if o.outline && fs >= 6.0 {
                    for d in [vec2(-t, 0.0), vec2(t, 0.0), vec2(0.0, -t), vec2(0.0, t)] {
                        p.galley_with_override_text_color(pos + d, g.clone(), Color32::from_black_alpha(220));
                    }
                }
                p.galley(pos, g.clone(), Color32::WHITE);
            }
            Item::Graph(r, ms) if ms.len() > 1 => {
                let r = r.translate(at.to_vec2());
                // a little room under the fastest frame and over the slowest
                let (lo, hi) = ms.iter().fold((f32::INFINITY, 0.0f32), |(lo, hi), v| (lo.min(*v * 0.8), hi.max(*v * 1.1)));
                let n = (ms.len() - 1) as f32;
                let pts: Vec<Pos2> = ms.iter().enumerate().map(|(i, v)| pos2(r.left() + r.width() * i as f32 / n, r.bottom() - r.height() * ((v - lo) / (hi - lo).max(0.001)).clamp(0.0, 1.0))).collect();
                p.add(Shape::line(pts, Stroke::new((1.5 * s).max(0.6), c(o.colors.frametime))));
            }
            Item::Graph(..) => {} // no frames yet
        }
    }
}

/// The overlay drawn at its real size at the top-left of `ctx`'s screen, for Windows' overlay window. Returns its size.
pub fn draw(ctx: &egui::Context, o: &Overlay, data: &Shared, f: bool, screen: Vec2, frames: &Frames) -> Vec2 {
    let p = ctx.layer_painter(egui::LayerId::background());
    let hud = layout(&p, &lines(o, data, f, screen, frames), o, 1.0);
    paint(&p, &hud, Pos2::ZERO, o, 1.0);
    hud.size
}

/// Where an overlay of `size` pixels goes on the screen `area`, as MangoHud places it.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn place_px(o: &Overlay, area: Rect, size: Vec2) -> Pos2 {
    place(o, area, size, 10.0, vec2(o.offset[0] as f32, o.offset[1] as f32))
}

/// Where MangoHud puts an overlay of `size` inside `area` (all in points at scale `s`).
fn place(o: &Overlay, area: Rect, size: Vec2, margin: f32, offset: Vec2) -> Pos2 {
    let i = POSITIONS.iter().position(|p| *p == o.position).unwrap_or(0);
    let x = match i % 3 {
        0 => area.left() + margin,
        1 => area.center().x - size.x / 2.0,
        _ => area.right() - size.x - margin,
    };
    let y = match i / 3 {
        0 => area.top() + margin,
        1 => area.center().y - size.y / 2.0,
        _ => area.bottom() - size.y - margin,
    };
    pos2(x, y) + offset
}

/// A dusk landscape, so the background opacity and colours read as they would over a game.
fn scene(p: &Painter, r: Rect) {
    let horizon = r.top() + r.height() * 0.62;
    let mut mesh = Mesh::default();
    let mut quad = |a: Rect, top: Color32, bottom: Color32| {
        let i = mesh.vertices.len() as u32;
        mesh.colored_vertex(a.left_top(), top);
        mesh.colored_vertex(a.right_top(), top);
        mesh.colored_vertex(a.right_bottom(), bottom);
        mesh.colored_vertex(a.left_bottom(), bottom);
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i, i + 2, i + 3);
    };
    quad(Rect::from_min_max(r.min, pos2(r.right(), horizon)), Color32::from_rgb(0x1F, 0x33, 0x5E), Color32::from_rgb(0xE3, 0x93, 0x5F));
    quad(Rect::from_min_max(pos2(r.left(), horizon), r.max), Color32::from_rgb(0x3A, 0x34, 0x3A), Color32::from_rgb(0x12, 0x12, 0x16));
    p.add(Shape::mesh(mesh));
    let u = r.width();
    p.circle_filled(pos2(r.left() + u * 0.66, horizon - u * 0.045), u * 0.055, Color32::from_rgb(0xFF, 0xDC, 0x9C));
    for (x, rad, col) in [(0.12, 0.30, 0x463F55), (0.5, 0.42, 0x342F42), (0.92, 0.28, 0x3E3850)] {
        p.circle_filled(pos2(r.left() + u * x, horizon + u * rad * 0.86), u * rad, Color32::from_rgb((col >> 16) as u8, (col >> 8) as u8, col as u8));
    }
}

pub fn preview(app: &mut App, ui: &mut Ui, data: &Shared) {
    if !mangohud_installed() {
        return;
    }
    app.overlay.stacked = ui.available_width() < 980.0;
    if app.overlay.stacked {
        return;
    }
    let w = (ui.available_width() * 0.45).clamp(340.0, 620.0);
    egui::Panel::right("overlay-preview")
        .exact_size(w)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 32, top: 6, bottom: 20 }))
        .show(ui, |ui| {
            egui::ScrollArea::vertical().id_salt("ov-preview").auto_shrink([false, false]).show(ui, |ui| preview_card(app, ui, data));
        });
}

fn preview_card(app: &mut App, ui: &mut Ui, data: &Shared) {
    let o = draft(app).clone();
    let screen = *app.overlay.screen.get_or_insert_with(screen_px);
    let f = app.settings.fahrenheit;
    card(ui, |ui| {
        card_title(ui, icon::EYE, "Preview", &format!("{}×{} screen", screen.x, screen.y));
        ui.add_space(14.0);
        let lines = lines(&o, data, f, screen, &example_frames());
        let full = ui.available_width();

        // the whole screen, to judge position and size
        let (r, _) = ui.allocate_exact_size(vec2(full, full * screen.y / screen.x), Sense::hover());
        let s = r.width() / screen.x;
        let p = ui.painter().with_clip_rect(r);
        scene(&p, r);
        let hud = layout(&p, &lines, &o, s);
        let off = vec2(o.offset[0] as f32, o.offset[1] as f32) * s;
        paint(&p, &hud, place(&o, r, hud.size, 10.0 * s, off), &o, s);
        ui.painter().rect_stroke(r, 6, Stroke::new(1.0, pal().border_hi), StrokeKind::Inside);

        // and at the size it will really be, so the text can be read
        ui.add_space(18.0);
        ui.label(RichText::new("Actual size").font(medium(BODY)).color(pal().text));
        ui.add_space(8.0);
        let s = 1.0 / ui.ctx().pixels_per_point();
        let hud = layout(ui.painter(), &lines, &o, s);
        let wide = hud.size.x + 32.0 > full;
        let actual = |ui: &mut Ui| {
            let (r, _) = ui.allocate_exact_size(vec2(full.max(hud.size.x + 32.0), hud.size.y + 32.0), Sense::hover());
            let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
            // the matching corner of the same landscape, at a screen's width
            let i = POSITIONS.iter().position(|q| *q == o.position).unwrap_or(0);
            let bw = r.width().max(full * 2.2);
            let big = Rect::from_min_size(r.min, vec2(bw, bw * screen.y / screen.x));
            let shift = vec2(
                [0.0, (big.width() - r.width()) / 2.0, big.width() - r.width()][i % 3],
                [0.0, (big.height() - r.height()) / 2.0, big.height() - r.height()][i / 3],
            );
            scene(&p, big.translate(-shift));
            paint(&p, &hud, place(&o, r, hud.size, 16.0, Vec2::ZERO), &o, s);
            p.rect_stroke(r, 6, Stroke::new(1.0, pal().border_hi), StrokeKind::Inside);
        };
        if wide {
            egui::ScrollArea::horizontal().id_salt("ov-actual").show(ui, actual);
        } else {
            actual(ui);
        }
        ui.add_space(10.0);
        let note = if wide { "Scroll sideways to see all of it. " } else { "" };
        ui.label(RichText::new(format!("{note}FPS and frame times are examples; everything else is live from this PC.")).font(regular(SMALL)).color(pal().text3));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picked_sensors_get_friendly_names() {
        let mut s = Settings::default();
        s.fan_names.insert("2".into(), "AIO radiator".into());
        assert_eq!(sensor_label("Motherboard (nct6798)", "Fan 2", &s), "AIO radiator");
        assert_eq!(sensor_label("Motherboard (nct6798)", "Fan 4", &s), "Fan 4");
        assert_eq!(sensor_label("NVMe · Samsung SSD 980 PRO 2TB", "Composite", &s), "Samsung SSD 980 PRO 2TB");
        assert_eq!(sensor_label("Graphics (amdgpu)", "Hotspot · junction", &s), "Hotspot · junction");
    }
}
