//! The Drives page's Benchmark tab: pick a drive and one of its filesystems, set a run up, confirm it, watch it,
//! read the result and compare past runs. It says when a result was cached or couldn't be checked, and why a
//! filesystem can't be benchmarked. The run itself is `App::bench` (src/bench.rs).

use super::kv_rows;
use super::stress::span;
use super::tuning::setting_row;
use crate::app::App;
use crate::bench::{self, DEPTHS, Kind, Live, Note, Plan, Record, SIZES, TIMES, TestResult, Volume};
use crate::sampler::{Disk, Shared};
use crate::theme::*;
// `Kind` here is the test's (what it reads or writes); the button's kind goes by `Button`
use crate::widgets::{Kind as Button, *};
use egui::{Align, Align2, Color32, Layout, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;

const ABOUT: &str = "Makes one temporary file on the filesystem you pick, fills it with data that can't be compressed, and reads and writes it in four ways: large blocks in order (how fast big files copy) and small blocks at random places (how quick the drive is under programs and games). Each is run with one request at a time and with several at once. The reads and writes go past the system's cache, and Cinder holds each test against the drive's own counters, so a figure that memory helped with is marked as such. The file is removed when the benchmark ends, when you stop it, or when Cinder closes; nothing else on the drive is touched.";
const LIMITS: [&str; 3] = [
    "It measures the drive through its filesystem, as programs use it, never the bare drive: encryption, the filesystem and a USB enclosure are part of the figure.",
    "Write tests wear a solid-state drive a little. Each is limited in how much it writes, and the most a run can write is shown before it starts.",
    "Figures compare best between runs with the same set-up; the comparison says what differs.",
];
// the documented way (WMI) needs administrator rights, and the shell's own property for it isn't documented
const NO_BITLOCKER: &str = "Cinder can't tell whether BitLocker encrypts a drive, so that isn't noted on a result.";
const WHERE: &str = if cfg!(windows) { "Volume" } else { "Filesystem" };
const RESTRICTED: &str = "Cinder may not create files here as this user, and it never asks for administrator rights to run a benchmark. Pick another filesystem on this drive, if it has one.";
const NOT_MOUNTED: &str = "Cinder found no filesystem on this drive that it can use, so there's nowhere to put the benchmark's file. Either none is in use (mounted) right now, or it's a kind Cinder can't match to a drive: a ZFS pool on Linux, or a volume without a drive letter on Windows. Cinder never benchmarks a bare drive: that would destroy what's on it. If the drive just isn't open yet, open it in your file manager, then come back.";
const SPANNED: &str = "This filesystem spans several drives. A benchmark on it measures the set, not this drive alone, and Cinder can't check it against one drive's counters, so every figure would be marked “not verified”.";
/// How long the dialog's Start stays unarmed: longer than a double-click on the button that opened it.
const ARM_S: f64 = 0.6;
/// How many past runs can be compared at once: one color and letter each.
const COMPARE: usize = 4;

/// The tab's own state: what's picked for the next run, and what's open below.
pub struct BenchUi {
    pub vols: bench::Volumes,
    /// The drive picked (`Disk::key`) and the filesystem on it (`Volume::label`); the first of each until one is.
    pub drive: String,
    pub volume: String,
    /// Places in `bench::SIZES`, `TIMES` and `DEPTHS`.
    pub size: usize,
    pub secs: usize,
    pub qd: usize,
    /// Which of `Kind::ALL` run.
    pub tests: [bool; 4],
    /// On a filesystem across several drives: run anyway, without the cache check.
    pub unchecked: bool,
    /// The run waiting for its confirmation, and when the dialog opened.
    confirm: Option<(Plan, f64)>,
    /// The result that's open (its start time), and the newest finished run this tab has opened by itself.
    pub open: Option<u64>,
    last: Option<u64>,
    /// The past runs ticked for comparing, by start time.
    pub picked: Vec<u64>,
    clearing: bool,
    /// The frame this tab was last drawn in: a dialog doesn't outlive leaving the tab.
    seen: u64,
}

impl Default for BenchUi {
    fn default() -> Self {
        BenchUi { vols: Default::default(), drive: String::new(), volume: String::new(), size: 1, secs: 0, qd: 3, tests: [true; 4], unchecked: false, confirm: None, open: None, last: None, picked: Vec::new(), clearing: false, seen: 0 }
    }
}

/// Buttons at the right of the page's title while this tab is open: Stop, while a benchmark runs.
pub fn header_actions(app: &mut App, ui: &mut Ui, _data: &mut Shared) {
    if app.bench.status().is_some() && button(ui, Some(icon::STOP), "Stop benchmark", Button::Danger).clicked() {
        bench::stop(&app.bench);
    }
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let (frame, st, f) = (ui.ctx().cumulative_frame_nr(), app.bench.view(), app.settings.fahrenheit);
    let bu = &mut app.bench_ui;
    if bu.seen != 0 && frame > bu.seen + 1 {
        (bu.confirm, bu.clearing) = (None, false);
    }
    bu.seen = frame;
    // a run that just finished opens its own result
    if st.last != bu.last {
        (bu.last, bu.open) = (st.last, st.last);
    }
    bu.picked.retain(|at| st.records.iter().any(|r| r.at == *at));
    bu.vols.refresh(&data.info.disks, &app.bench.state);
    for e in st.notice.iter().chain(&st.error) {
        card(ui, |ui| said(ui, icon::WARNING_CIRCLE, pal().crit, e, pal().text));
        ui.add_space(GAP);
    }
    match &st.live {
        Some(live) => live_view(app, ui, live, f),
        None => {
            if st.stopped {
                card(ui, |ui| said(ui, icon::INFO, pal().text3, "The benchmark was stopped. A stopped run keeps no result, and its temporary file is gone.", pal().text2));
                ui.add_space(GAP);
            }
            if let Some(r) = app.bench_ui.open.and_then(|at| st.records.iter().find(|r| r.at == at)) {
                result_card(app, ui, r, f);
                ui.add_space(GAP);
            }
            setup(app, ui, data);
        }
    }
    ui.add_space(GAP);
    let picked: Vec<&Record> = app.bench_ui.picked.iter().filter_map(|at| st.records.iter().find(|r| r.at == *at)).collect();
    if !picked.is_empty() {
        card(ui, |ui| compare(ui, &picked));
        ui.add_space(GAP);
    }
    past_card(app, ui, &st.records);
    confirm_dialog(app, ui);
    clear_dialog(app, ui, st.records.len());
}

// ---------------------------------------------------------------- words

/// "256 MiB", "1 GiB", "1.5 GiB", "412 GiB".
fn size_text(mib: u64) -> String {
    if mib < 1024 {
        return format!("{mib} MiB");
    }
    let g = mib as f32 / 1024.0;
    format!("{} GiB", num(g, if g >= 100.0 || g.fract() == 0.0 { 0 } else { 1 }))
}

fn bytes_text(bytes: u64) -> String {
    size_text(bytes / bench::MIB)
}

/// "66 µs", "2.40 ms", "125 ms": how long a request took.
fn ms_text(ms: f64) -> String {
    match ms {
        x if !x.is_finite() => "—".into(),
        x if x < 0.01 => format!("{} µs", num((x * 1000.0) as f32, 1)),
        x if x < 1.0 => format!("{} µs", num((x * 1000.0) as f32, 0)),
        x if x < 100.0 => format!("{} ms", num(x as f32, 2)),
        x => format!("{} ms", num(x as f32, 0)),
    }
}

/// A speed as a figure and its unit: ("1,234", "MB/s"). Nothing measured is "—", never a zero.
fn rate_parts(mbs: Option<f64>) -> (String, &'static str) {
    match mbs.filter(|x| x.is_finite()) {
        None => ("—".into(), ""),
        Some(x) if x >= 100.0 => (num(x as f32, 0), "MB/s"),
        Some(x) if x >= 1.0 => (num(x as f32, 1), "MB/s"),
        Some(x) => (num((x * 1000.0) as f32, 0), "KB/s"),
    }
}

fn rate_text(mbs: Option<f64>) -> String {
    let (n, unit) = rate_parts(mbs);
    if unit.is_empty() { n } else { format!("{n} {unit}") }
}

fn drive_name(d: &Disk) -> &str {
    if d.model.is_empty() { &d.name } else { &d.model }
}

/// "Sequential read · queue depth 8".
fn test_name(kind: Kind, qd: u32) -> String {
    format!("{} · queue depth {qd}", kind.name())
}

/// "1 GiB file · 5 s a test · queue depth 32".
fn setup_text(r: &Record) -> String {
    format!("{} file · {} s a test · queue depth {}", size_text(r.size_mib), r.secs, r.qd)
}

/// A test's speed in a sentence: "2,410 MB/s · 2,298 requests a second", or that nothing was measured.
fn figures_text(t: &TestResult) -> String {
    match (t.mbs(), t.iops()) {
        (Some(_), Some(iops)) => format!("{} · {} requests a second", rate_text(t.mbs()), num(iops as f32, 0)),
        _ => "Nothing was measured".into(),
    }
}

/// A test's request times in a sentence. A percentile that too few requests support is named as unsaid, never
/// shown as a figure.
fn latency_text(t: &TestResult) -> String {
    let Some(avg) = t.avg_ms else { return "No request finished while it was measured, so there are no request times.".into() };
    let names = ["half", "95%", "99%", "99.9%"];
    let said: Vec<String> = names.iter().zip(t.pcts()).filter_map(|(n, p)| Some(format!("{n} within {}", ms_text(p?)))).collect();
    let unsaid: Vec<&str> = names.iter().zip(t.pcts()).filter(|(_, p)| p.is_none()).map(|(n, _)| if *n == "half" { "the middle" } else { *n }).collect();
    let mut s = format!("A request took {} on average", ms_text(avg));
    if !said.is_empty() {
        s += &format!("; {}", said.join(", "));
    }
    if !unsaid.is_empty() {
        s += &format!(". Too few requests to say for {}", unsaid.join(", "));
    }
    s + "."
}

/// What the run needs and does, said before it starts: space, the most it writes, and how long it takes.
fn summary(p: &Plan) -> [String; 3] {
    let v = &p.volume;
    let writes = p.specs().iter().filter(|s| s.kind.write()).count();
    [
        format!("Needs {} of free space: {} is free here, and Cinder keeps {} of that clear.", size_text(p.size_mib), bytes_text(v.free), bytes_text(bench::margin(v.total))),
        if writes == 0 {
            format!("Writes {} to the drive, once, to make the file. The tests picked only read.", size_text(p.size_mib))
        } else {
            format!("Writes at most {} to the drive: the file once, then up to {} in each of the {writes} write tests.", size_text(p.written_max_mib()), size_text(p.cap_mib))
        },
        format!("The tests take about {}, after the time it takes to fill the file.", span(p.tests_secs())),
    ]
}

/// What sets these runs apart, for the comparison: figures from different set-ups aren't like for like.
fn differences(runs: &[&Record]) -> Vec<&'static str> {
    type Same<'a> = &'a dyn Fn(&Record, &Record) -> bool;
    let all: [(&'static str, Same); 8] = [
        ("drive", &|a, b| a.drive == b.drive && a.model == b.model),
        ("filesystem", &|a, b| a.fs == b.fs),
        ("encryption", &|a, b| a.notes.contains(&Note::Encrypted) == b.notes.contains(&Note::Encrypted)),
        ("file size", &|a, b| a.size_mib == b.size_mib),
        ("time per test", &|a, b| a.secs == b.secs),
        ("queue depth", &|a, b| a.qd == b.qd),
        ("system", &|a, b| a.os == b.os),
        ("Cinder version", &|a, b| a.version == b.version),
    ];
    all.iter().filter(|(_, same)| runs.windows(2).any(|w| !same(w[0], w[1]))).map(|(name, _)| *name).collect()
}

// ---------------------------------------------------------------- small parts

/// An icon in `color` and a sentence beside it: the icon and the words carry the meaning, the color only helps.
fn said(ui: &mut Ui, ic: &str, color: Color32, text: &str, ink: Color32) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(RichText::new(ic).font(regular(16.0)).color(color));
        ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(ink)).wrap());
    });
}

fn note_line(ui: &mut Ui, n: Note) {
    let (ic, color) = if n.doubt() { (icon::WARNING, pal().warn) } else { (icon::INFO, pal().text3) };
    said(ui, ic, color, n.text(), pal().text2);
}

/// One line of painted text, cut with "…" to fit `w`, with its left edge (its right edge, for `right`) at `x`.
#[allow(clippy::too_many_arguments)]
fn cell(p: &egui::Painter, x: f32, y: f32, w: f32, right: bool, text: &str, font: egui::FontId, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(w.max(0.0));
    let g = p.layout_job(job);
    p.galley(pos2(if right { x - g.size().x } else { x }, y - g.size().y / 2.0), g, color);
}

/// A hairline across the card.
fn rule(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, pal().border));
}

// ---------------------------------------------------------------- setting a run up

fn setup(app: &mut App, ui: &mut Ui, data: &Shared) {
    if data.hist.is_empty() {
        return empty(ui, "Reading this PC's hardware…", "A benchmark can be set up once Cinder has its first readings.");
    }
    if data.info.disks.is_empty() {
        return empty(ui, "No drives found", "Cinder found no drive it can read on this PC, so there's nothing to benchmark.");
    }
    // two columns when there's room, otherwise one after the other
    if ui.available_width() >= 900.0 {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.columns(2, |c| {
            about_card(&mut c[0]);
            setup_card(app, &mut c[1], data);
        });
    } else {
        about_card(ui);
        ui.add_space(GAP);
        setup_card(app, ui, data);
    }
}

/// What the benchmark does, and what it can't.
fn about_card(ui: &mut Ui) {
    card(ui, |ui| {
        card_title(ui, icon::INFO, "What the benchmark does", "");
        ui.add(egui::Label::new(RichText::new(ABOUT).font(regular(BODY)).color(pal().text2)).wrap());
        ui.add_space(4.0);
        ui.label(RichText::new("What to keep in mind").font(medium(BODY)).color(pal().text));
        for l in LIMITS.iter().chain(cfg!(windows).then_some(&NO_BITLOCKER)) {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("•").font(regular(BODY)).color(pal().text3));
                ui.add(egui::Label::new(RichText::new(*l).font(regular(BODY)).color(pal().text2)).wrap());
            });
        }
    });
}

/// A pick among a few named things: a list when there are several, plain words when there's one.
fn pick(ui: &mut Ui, id: &str, names: &[String], at: usize) -> Option<usize> {
    let mut picked = None;
    if names.len() == 1 {
        ui.add(egui::Label::new(RichText::new(&names[0]).font(regular(BODY)).color(pal().text)).truncate());
        return None;
    }
    egui::ComboBox::from_id_salt(id).width(250.0).icon(caret).truncate().selected_text(names[at].as_str()).show_ui(ui, |ui| {
        for (i, name) in names.iter().enumerate() {
            if ui.selectable_label(i == at, name).clicked() {
                picked = Some(i);
            }
        }
    });
    picked
}

fn setup_card(app: &mut App, ui: &mut Ui, data: &Shared) {
    let disks = &data.info.disks;
    // (read here: the card below holds the tab's own state)
    let other = if app.stress.status().is_some() { Some("A stress test is running. Stop it first: the two would spoil each other's figures.".to_string()) } else { app.busy.map(|job| format!("Cinder is busy with something else ({}). Wait for that to finish.", job.trim_end_matches('…'))) };
    let f = app.settings.fahrenheit;
    let bu = &mut app.bench_ui;
    let di = disks.iter().position(|d| d.key == bu.drive).unwrap_or(0);
    let disk = &disks[di];
    let vols = bu.vols.of(&disk.name);
    let mut go = None;
    card(ui, |ui| {
        card_title(ui, icon::SLIDERS_HORIZONTAL, "Set up", "");
        ui.add_space(6.0);
        let warmth = data.now.disk_temps.get(di).copied().filter(|t| t.is_finite()).map_or("no temperature reported".to_string(), |t| temp(t, f));
        let about: Vec<String> = [disk.kind.to_string(), format!("{} GB", num(disk.size_gb, 0)), warmth].into_iter().filter(|s| !s.is_empty()).collect();
        let names: Vec<String> = disks.iter().map(|d| drive_name(d).to_string()).collect();
        setting_row(ui, "Drive", &about.join(" · "), |ui| {
            if let Some(i) = pick(ui, "bench-drive", &names, di) {
                (bu.drive, bu.volume) = (disks[i].key.clone(), String::new());
            }
        });
        let Some(vols) = vols else {
            // (the look runs on its own thread; its first answer is a moment away)
            return said(ui, icon::CIRCLE_NOTCH, pal().text3, "Looking at this drive's filesystems…", pal().text2);
        };
        if vols.is_empty() {
            return said(ui, icon::INFO, pal().text3, NOT_MOUNTED, pal().text2);
        }
        let vi = vols.iter().position(|v| v.label == bu.volume).unwrap_or(0);
        let vol: &Volume = &vols[vi];
        let room = if vol.refused.is_some() { vol.fs.clone() } else { format!("{} · {} free of {}", vol.fs, bytes_text(vol.free), bytes_text(vol.total)) };
        let names: Vec<String> = vols.iter().map(|v| v.label.clone()).collect();
        setting_row(ui, WHERE, &room, |ui| {
            if let Some(i) = pick(ui, "bench-volume", &names, vi) {
                bu.volume = vols[i].label.clone();
            }
        });
        if let Some(why) = &vol.refused {
            return said(ui, icon::WARNING, pal().warn, &format!("This can't be benchmarked. {why}"), pal().text2);
        }
        if vol.restricted {
            return said(ui, icon::LOCK, pal().warn, RESTRICTED, pal().text2);
        }
        // (the sizes go up, so the ones that fit come first)
        let fitting = SIZES.iter().filter(|s| bench::fits(**s, vol.free, vol.total) && bench::takes(&vol.fs, **s)).count();
        if fitting == 0 {
            let short = format!("Not enough free space. The smallest file is {} and Cinder keeps {} clear beside it, but only {} is free here.", size_text(SIZES[0]), bytes_text(bench::margin(vol.total)), bytes_text(vol.free));
            return said(ui, icon::WARNING, pal().warn, &short, pal().text2);
        }
        let spanned = vol.disks.len() > 1;
        if spanned {
            said(ui, icon::WARNING, pal().warn, SPANNED, pal().text2);
            setting_row(ui, "Run without the cache check", "", |ui| {
                toggle(ui, &mut bu.unchecked, "Run without the cache check");
            });
        }
        ui.add_space(4.0);
        ui.label(RichText::new("Tests").font(semibold(BODY)).color(pal().text));
        for (i, kind) in Kind::ALL.iter().enumerate() {
            let hint = if kind.random() { format!("4 KiB at a time, at random places · queue depth 1, then {}", DEPTHS[bu.qd]) } else { format!("1 MiB at a time, in order · queue depth 1, then {}", bench::SEQ_QD) };
            setting_row(ui, kind.name(), &hint, |ui| {
                toggle(ui, &mut bu.tests[i], kind.name());
            });
        }
        ui.add_space(4.0);
        bu.size = bu.size.min(fitting - 1);
        let sizes: Vec<String> = SIZES[..fitting].iter().map(|s| size_text(*s)).collect();
        let hint = match SIZES.len() - fitting {
            0 => "A larger file takes longer to fill, but shows more of the drive than its fast first gigabytes.".to_string(),
            _ if bench::fits(SIZES[fitting], vol.free, vol.total) => "FAT32 can't hold a file of 4 GiB or more.".to_string(),
            1 => format!("{} doesn't fit in the free space here.", size_text(SIZES[fitting])),
            _ => format!("{} and larger don't fit in the free space here.", size_text(SIZES[fitting])),
        };
        setting_row(ui, "File size", &hint, |ui| {
            segmented(ui, "bench-size", &mut bu.size, &sizes.iter().map(String::as_str).collect::<Vec<_>>());
        });
        bu.secs = bu.secs.min(TIMES.len() - 1);
        setting_row(ui, "Time per test", "How long each test is measured for, after a short warm-up.", |ui| {
            segmented(ui, "bench-secs", &mut bu.secs, &["5 s", "10 s", "30 s"]);
        });
        bu.qd = bu.qd.min(DEPTHS.len() - 1);
        setting_row(ui, "Queue depth", "How many requests the random tests keep going at once in their second pass.", |ui| {
            segmented(ui, "bench-qd", &mut bu.qd, &["4", "8", "16", "32"]);
        });
        ui.add_space(4.0);
        let plan = Plan { disk: disk.clone(), volume: vol.clone(), size_mib: SIZES[bu.size], secs: TIMES[bu.secs], qd: DEPTHS[bu.qd], tests: bu.tests, cap_mib: bench::cap_mib(SIZES[bu.size]) };
        for line in summary(&plan) {
            ui.add(egui::Label::new(RichText::new(line).font(regular(SMALL)).color(pal().text2)).wrap());
        }
        let blocked = if !bu.tests.contains(&true) {
            Some("Pick at least one test.".to_string())
        } else if spanned && !bu.unchecked {
            Some("Turn on “Run without the cache check” to benchmark a filesystem that spans several drives.".to_string())
        } else {
            other
        };
        ui.add_space(2.0);
        let start = ui.add_enabled_ui(blocked.is_none(), |ui| button(ui, Some(icon::PLAY), "Start…", Button::Primary)).inner;
        if start.on_hover_text("Shows what the run needs first. Nothing runs until you confirm there.").clicked() {
            go = Some(plan);
        }
        if let Some(why) = blocked {
            ui.add(egui::Label::new(RichText::new(why).font(regular(SMALL)).color(pal().text3)).wrap());
        }
    });
    if let Some(plan) = go {
        app.bench_ui.confirm = Some((plan, ui.input(|i| i.time)));
    }
}

/// The dialog every run starts through: where the file goes, the space it needs and the most it writes.
fn confirm_dialog(app: &mut App, ui: &mut Ui) {
    let Some((plan, opened)) = app.bench_ui.confirm.clone() else { return };
    let wait = (opened + ARM_S - ui.input(|i| i.time)).max(0.0);
    if wait > 0.0 {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(wait));
    }
    let resp = modal("bench-confirm").show(ui.ctx(), |ui| {
        ui.set_width(440.0);
        ui.label(RichText::new("Start the drive benchmark?").font(semibold(TITLE)).color(pal().text));
        ui.add_space(6.0);
        let para = |ui: &mut Ui, text: &str| ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(pal().text2)).wrap());
        para(ui, &format!("Cinder makes a temporary file on {} ({}), fills it, and runs {} tests on it.", plan.volume.label, drive_name(&plan.disk), plan.specs().len()));
        for line in summary(&plan) {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("•").font(regular(BODY)).color(pal().text3));
                para(ui, &line);
            });
        }
        para(ui, "The file is removed when the benchmark ends, when you stop it, or when Cinder closes. Other programs that use this drive will be slower meanwhile, and the figures are only the drive's own if they leave it alone.");
        ui.add_space(18.0);
        let mut done = None;
        // Min, not Center: a centered row fills the height the dialog had last time, so it could never shrink
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            // disabled, it can't take focus or clicks, so neither Enter nor a double-click presses it early
            if ui.add_enabled_ui(wait == 0.0, |ui| button(ui, None, "Start benchmark", Button::Primary)).inner.clicked() {
                done = Some(true);
            }
            if button(ui, None, "Cancel", Button::Secondary).clicked() {
                done = Some(false);
            }
        });
        done
    });
    if resp.inner.is_some() || resp.should_close() {
        app.bench_ui.confirm = None;
    }
    if resp.inner == Some(true) {
        // (a format, or another job, may have begun while the dialog was open)
        let begun = if app.busy.is_some() { Err("Cinder is busy with something else. Wait for that to finish, then start the benchmark.".to_string()) } else { bench::start(&app.bench, plan, app.shared.clone(), ui.ctx().clone()) };
        if let Err(e) = begun {
            app.toast(e, false);
        }
    }
}

// ---------------------------------------------------------------- while a run goes

fn live_view(app: &mut App, ui: &mut Ui, l: &Live, f: bool) {
    let (n, at) = (l.specs.len(), l.done.len());
    card(ui, |ui| {
        card_title(ui, icon::GAUGE, "Benchmark running", &format!("{} · {}", drive_name(&l.plan.disk), l.plan.volume.label));
        ui.add_space(4.0);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
        meter(ui.painter(), bar, l.progress(), pal().accent_fg);
        ui.horizontal(|ui| {
            ui.set_min_height(32.0);
            let step = match (l.stopping, l.filling, l.specs.get(at)) {
                (true, ..) => "Stopping…".to_string(),
                (_, true, _) => format!("Making and filling the file: {}%", num(l.frac.clamp(0.0, 1.0) * 100.0, 0)),
                (_, _, Some(s)) => format!("Test {} of {n}: {}", at + 1, test_name(s.kind, s.qd)),
                _ => "Finishing…".to_string(),
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled_ui(!l.stopping, |ui| button(ui, Some(icon::STOP), "Stop benchmark", Button::Danger)).inner.clicked() {
                    bench::stop(&app.bench);
                }
                // (what's left of the line, cut to fit beside the button)
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(RichText::new(step).font(medium(BODY)).color(pal().text)).truncate()));
            });
        });
        let (fr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::hover());
        let (value, unit) = rate_parts(l.mbs.map(f64::from));
        metric(ui.painter(), pos2(fr.left(), fr.top() + 4.0), if l.filling { "Writing now" } else { "Speed now" }, &value, unit, if l.mbs.is_none() { "No reading yet" } else { "" }, FIGURE, pal().text);
        // a drive without a temperature says so, rather than showing none
        let warmth = l.temp.map_or("—".to_string(), |t| num(temp_val(t, f), 0));
        let limit = match (l.temp, l.plan.disk.warn_c) {
            (None, _) => "Not reported".to_string(),
            (_, Some(w)) => format!("Warning at {}", temp(w, f)),
            _ => String::new(),
        };
        metric(ui.painter(), pos2(fr.left() + fr.width() / 2.0, fr.top() + 4.0), "Drive temperature", &warmth, temp_unit(f), &limit, FIGURE, pal().text);
        // the speed since this step began: a drive that slows down partway shows it here
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
        let top = l.trace.iter().copied().fold(0.0f32, f32::max);
        sparkline(ui.painter(), line, &l.trace, pal().accent_fg, 0.0, top * 1.15);
    });
    ui.add_space(GAP);
    card(ui, |ui| {
        card_title(ui, icon::LIST_CHECKS, "Tests", &format!("{at} of {n} done"));
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, s) in l.specs.iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            let state = match l.done.get(i) {
                // (what puts it in doubt is said in the result, which opens when the run ends)
                Some(t) if t.notes.iter().any(|n| n.doubt()) => format!("{} {}", icon::WARNING, figures_text(t)),
                Some(t) => figures_text(t),
                None if i == at && !l.filling => format!("Running: {}%", num(l.frac.clamp(0.0, 1.0) * 100.0, 0)),
                None => "Waiting".to_string(),
            };
            let name = test_name(s.kind, s.qd);
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {state}")));
            let (p, y, half) = (ui.painter(), rect.center().y, rect.width() / 2.0);
            p.hline(rect.x_range(), rect.top().round() + 0.5, Stroke::new(1.0, pal().border));
            cell(p, rect.left(), y, half - 10.0, false, &name, regular(BODY), pal().text);
            let ink = if l.done.get(i).is_some() { pal().text } else { pal().text3 };
            cell(p, rect.right(), y, half, true, &state, medium(BODY), ink);
            if i == at && !l.filling {
                meter(p, Rect::from_min_size(pos2(rect.left(), rect.bottom() - 4.0), vec2(rect.width(), 3.0)), l.frac, pal().accent_fg);
            }
        }
    });
}

// ---------------------------------------------------------------- results

/// The run's own lines: what was measured, on what, how.
fn rows(r: &Record, f: bool) -> Vec<(&'static str, String)> {
    let drive: Vec<String> = [r.model.clone(), r.kind.clone(), if r.size_gb > 0.0 { format!("{} GB", num(r.size_gb, 0)) } else { String::new() }].into_iter().filter(|s| !s.is_empty()).collect();
    let warmth = match (r.temp_start, r.temp_max) {
        (Some(a), Some(b)) => format!("{} at the start, {} at its hottest{}", temp(a, f), temp(b, f), r.warn_c.map_or(String::new(), |w| format!(" · warning at {}", temp(w, f)))),
        _ => "Not reported by this drive".into(),
    };
    vec![
        ("Drive", if drive.is_empty() { "—".into() } else { drive.join(" · ") }),
        (WHERE, [r.fs.as_str(), r.os.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" on ")),
        ("Started", if r.when.is_empty() { "—".into() } else { r.when.clone() }),
        ("Set-up", setup_text(r)),
        ("Drive temperature", warmth),
        ("Free space at the start", r.free_pct.map_or("—".into(), |p| format!("{}%", num(p, 0)))),
        ("Took", span(r.ran_s)),
        ("Measured by", if r.version.is_empty() { "—".into() } else { format!("Cinder {}{}", if r.version.starts_with("0.") { "Beta " } else { "" }, r.version) }),
    ]
}

fn result_card(app: &mut App, ui: &mut Ui, r: &Record, f: bool) {
    card(ui, |ui| {
        card_title(ui, icon::LIST_CHECKS, "Benchmark result", "");
        // never color alone: an icon and the words
        let (color, ic, label, text) = if r.error.is_empty() { (pal().good, icon::CHECK_CIRCLE, "Completed", "Every test ran through.".to_string()) } else { (pal().crit, icon::WARNING_CIRCLE, "Ended by an error", format!("{}. The tests before it are kept.", r.error.trim_end_matches('.'))) };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new(ic).font(regular(18.0)).color(color));
            ui.label(RichText::new(label).font(semibold(BODY)).color(pal().text));
            ui.label(RichText::new(text).font(regular(BODY)).color(pal().text2));
        });
        // (a results file can't flood the card)
        r.notes.iter().take(12).for_each(|n| note_line(ui, *n));
        kv_rows(ui, &rows(r, f));
        ui.spacing_mut().item_spacing.y = ITEM_GAP;
        for t in r.tests.iter().take(16) {
            rule(ui);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.label(RichText::new(test_name(t.kind, t.qd)).font(medium(BODY)).color(pal().text));
                ui.label(RichText::new(figures_text(t)).font(semibold(BODY)).color(pal().text));
            });
            ui.add(egui::Label::new(RichText::new(latency_text(t)).font(regular(SMALL)).color(pal().text2)).wrap());
            t.notes.iter().take(6).for_each(|n| note_line(ui, *n));
        }
        if r.tests.is_empty() {
            ui.label(RichText::new("No test finished.").font(regular(BODY)).color(pal().text3));
        }
        rule(ui);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if button(ui, Some(icon::X), "Close", Button::Secondary).clicked() {
                app.bench_ui.open = None;
            }
            if button(ui, Some(icon::TRASH), "Delete this result", Button::Ghost).on_hover_text("Forgets this run. It can't be undone.").clicked() {
                app.bench.delete(r.at);
                app.bench_ui.open = None;
            }
        });
    });
}

/// The color and letter each compared run goes by.
fn mark(i: usize) -> (Color32, char) {
    ([pal().cpu, pal().yellow, pal().magenta, pal().aqua][i % COMPARE], (b'A' + (i % COMPARE) as u8) as char)
}

/// The ticked runs side by side: who is who, what differs between them, and a bar per run for every test.
fn compare(ui: &mut Ui, runs: &[&Record]) {
    card_title(ui, icon::CHART_BAR, "Comparison", &format!("{} run{}, up to {COMPARE} at a time · MB/s, longer is faster", runs.len(), if runs.len() == 1 { "" } else { "s" }));
    for (i, r) in runs.iter().enumerate() {
        let (color, letter) = mark(i);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (dot_at, _) = ui.allocate_exact_size(vec2(10.0, 18.0), Sense::hover());
            dot(ui.painter(), dot_at.center(), color);
            ui.label(RichText::new(letter).font(semibold(BODY)).color(pal().text));
            let who: Vec<&str> = [r.when.get(..16).unwrap_or(&r.when), r.model.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
            ui.add(egui::Label::new(RichText::new(format!("{} · {}", who.join(" · "), setup_text(r))).font(regular(BODY)).color(pal().text2)).wrap());
        });
    }
    if runs.len() < 2 {
        ui.label(RichText::new("Tick another run below to compare it with this one.").font(regular(BODY)).color(pal().text3));
        return;
    }
    let differ = differences(runs);
    let doubt = runs.iter().any(|r| r.tests.iter().any(|t| r.doubts(t)));
    if !differ.is_empty() {
        said(ui, icon::WARNING, pal().warn, &format!("These runs differ in: {}. Keep that in mind when reading the bars.", differ.join(", ")), pal().text2);
    }
    if doubt {
        said(ui, icon::WARNING, pal().warn, &format!("The figures marked {} are in doubt, so they don't compare well. Click that run in the list below to see why.", icon::WARNING), pal().text2);
    }
    if differ.is_empty() && !doubt {
        said(ui, icon::CHECK_CIRCLE, pal().good, "Same drive and set-up: these figures are like for like.", pal().text2);
    }
    // every test any of the runs has, in the order they run; a queue depth only some used gets its own line
    let mut tests: Vec<(Kind, u32)> = Vec::new();
    for kind in Kind::ALL {
        let mut depths: Vec<u32> = runs.iter().flat_map(|r| r.tests.iter().filter(move |t| t.kind == kind).map(|t| t.qd)).collect();
        depths.sort_unstable();
        depths.dedup();
        tests.extend(depths.into_iter().take(8).map(|qd| (kind, qd)));
    }
    ui.spacing_mut().item_spacing.y = 2.0;
    for (kind, qd) in tests {
        ui.add_space(6.0);
        ui.label(RichText::new(test_name(kind, qd)).font(medium(SMALL)).color(pal().text));
        let speeds: Vec<Option<f64>> = runs.iter().map(|r| r.test(kind, qd).and_then(TestResult::mbs)).collect();
        // (each test on its own scale: a random test's bars would vanish beside a sequential one's)
        let top = speeds.iter().flatten().copied().fold(0.0, f64::max);
        for (i, mbs) in speeds.iter().enumerate() {
            let (color, letter) = mark(i);
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
            let test = runs[i].test(kind, qd);
            let doubt = test.is_some_and(|t| runs[i].doubts(t));
            let shown = match (mbs, test) {
                (Some(_), _) if doubt => format!("{} {}", icon::WARNING, rate_text(*mbs)),
                (Some(_), _) => rate_text(*mbs),
                (None, Some(_)) => "nothing measured".to_string(),
                (None, None) => "not run".to_string(),
            };
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{letter}: {shown}{}", if doubt { ", in doubt" } else { "" })));
            let (p, y) = (ui.painter(), rect.center().y);
            p.text(pos2(rect.left(), y), Align2::LEFT_CENTER, letter, medium(SMALL), pal().text2);
            let bars = Rect::from_min_max(pos2(rect.left() + 18.0, y - 4.0), pos2(rect.right() - 118.0, y + 4.0));
            if let Some(x) = mbs.filter(|_| top > 0.0 && bars.width() > 8.0) {
                meter(p, bars, (x / top) as f32, color);
            }
            cell(p, rect.right(), y, 110.0, true, &shown, medium(SMALL), if mbs.is_some() { pal().text } else { pal().text3 });
        }
    }
}

/// Earlier runs, newest first: a click opens one above, a tick puts it in the comparison.
fn past_card(app: &mut App, ui: &mut Ui, records: &[Record]) {
    card(ui, |ui| {
        let detail = if records.is_empty() { String::new() } else { format!("{} saved · newest first · click one to open it, tick some to compare", records.len()) };
        card_title(ui, icon::LIST_BULLETS, "Past runs", &detail);
        if records.is_empty() {
            ui.label(RichText::new("No benchmark has been run yet.").font(regular(BODY)).color(pal().text3));
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        // where each column starts, as a share of the width right of the tick box; the last two end at their right
        // (the first holds a whole start time beside the mark of a failed run in the narrowest window)
        const COLS: [f32; 6] = [0.0, 0.28, 0.53, 0.74, 0.87, 1.0];
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let x = |i: usize| head.left() + 36.0 + (head.width() - 44.0) * COLS[i];
        let put = |p: &egui::Painter, i: usize, y: f32, text: &str, font: egui::FontId, color: Color32| if i >= 3 { cell(p, x(i + 1), y, x(i + 1) - x(i) - 8.0, true, text, font, color) } else { cell(p, x(i), y, x(i + 1) - x(i) - 10.0, false, text, font, color) };
        for (i, name) in ["Started", "Drive", "Set-up", "Read", "Write"].iter().enumerate() {
            put(ui.painter(), i, head.center().y, name, regular(SMALL), pal().text3);
        }
        for r in records.iter().rev() {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            let (tick_at, body) = (Rect::from_min_max(rect.min, pos2(rect.left() + 32.0, rect.bottom())), Rect::from_min_max(pos2(rect.left() + 32.0, rect.top()), rect.max));
            let (tick, row) = (ui.interact(tick_at, egui::Id::unique("bench-tick").with(r.at), Sense::click()), ui.interact(body, egui::Id::unique("bench-row").with(r.at), Sense::click()));
            let when: String = r.when.chars().take(16).collect();
            let (open, ticked, failed, doubt) = (app.bench_ui.open == Some(r.at), app.bench_ui.picked.contains(&r.at), !r.error.is_empty(), r.tests.iter().any(|t| r.doubts(t)));
            // the sequential tests with one request at a time: the two figures most runs have in common
            let speed = |kind: Kind| r.test(kind, 1).and_then(TestResult::mbs).map_or("—".to_string(), |x| num(x as f32, 0));
            let (read, write) = (speed(Kind::SeqRead), speed(Kind::SeqWrite));
            let size = size_text(r.size_mib);
            let set_up = format!("{size} · {} s · QD {}", r.secs, r.qd);
            tick.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, ticked, format!("Compare the run of {when}")));
            row.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, format!("{when}, {}, {set_up}, sequential read {read} MB/s, sequential write {write} MB/s{}{}", r.model, if failed { ", ended by an error" } else { "" }, if doubt { ", with figures in doubt" } else { "" })));
            let p = ui.painter();
            if open || row.hovered() {
                p.rect_filled(body, 8, if open { pal().selected } else { pal().hover });
            }
            for (resp, at) in [(&tick, tick_at), (&row, body)] {
                if focus_visible(resp) {
                    p.rect_stroke(at, 8, Stroke::new(2.0, pal().accent_fg), egui::StrokeKind::Inside);
                }
            }
            p.hline(rect.x_range(), rect.top().round() + 0.5, Stroke::new(1.0, pal().border));
            let y = rect.center().y;
            // the tick box: filled with a check mark when ticked, in its run's place among the compared ones
            let b = Rect::from_center_size(pos2(rect.left() + 16.0, y), vec2(16.0, 16.0));
            if ticked {
                p.rect_filled(b, 4, pal().accent);
                p.text(b.center(), Align2::CENTER_CENTER, icon::CHECK, regular(12.0), pal().on_accent);
            } else {
                p.rect_stroke(b, 4, Stroke::new(1.5, if tick.hovered() { pal().text2 } else { pal().border_hi }), egui::StrokeKind::Inside);
            }
            // a run an error ended, or with figures in doubt, is marked with an icon, with the words on opening it
            let started = if when.is_empty() { "—".to_string() } else { when.clone() };
            let marked = if failed { Some(icon::WARNING_CIRCLE) } else { doubt.then_some(icon::WARNING) };
            put(p, 0, y, &marked.map_or(started.clone(), |ic| format!("{ic} {started}")), regular(BODY), pal().text2);
            put(p, 1, y, if r.model.is_empty() { "—" } else { &r.model }, regular(BODY), pal().text);
            put(p, 2, y, &format!("{size} · {} s", r.secs), regular(BODY), pal().text2);
            put(p, 3, y, &read, medium(BODY), pal().text);
            put(p, 4, y, &write, medium(BODY), pal().text);
            if tick.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Compare this run with others").clicked() {
                let picked = &mut app.bench_ui.picked;
                if ticked {
                    picked.retain(|at| *at != r.at);
                } else {
                    // (the earliest tick makes room for a fifth)
                    picked.drain(..(picked.len() + 1).saturating_sub(COMPARE));
                    picked.push(r.at);
                }
            }
            if row.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                app.bench_ui.open = (!open).then_some(r.at);
            }
        }
        ui.add_space(ITEM_GAP);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if button(ui, Some(icon::TRASH), "Clear all…", Button::Ghost).clicked() {
                app.bench_ui.clearing = true;
            }
            ui.label(RichText::new("Read and Write: the sequential tests at queue depth 1, in MB/s.").font(regular(SMALL)).color(pal().text3));
        });
    });
}

/// Asks before every saved result goes.
fn clear_dialog(app: &mut App, ui: &mut Ui, n: usize) {
    if !app.bench_ui.clearing {
        return;
    }
    let resp = modal("bench-clear").show(ui.ctx(), |ui| {
        ui.set_width(400.0);
        ui.label(RichText::new("Clear the benchmark results?").font(semibold(TITLE)).color(pal().text));
        ui.add_space(6.0);
        let which = if n == 1 { "the one saved result".to_string() } else { format!("all {n} saved results") };
        ui.add(egui::Label::new(RichText::new(format!("Forgets {which} on this PC. This can't be undone.")).font(regular(BODY)).color(pal().text2)).wrap());
        ui.add_space(18.0);
        let mut done = None;
        // Min, not Center: a centered row fills the height the dialog had last time, so it could never shrink
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            if button(ui, None, "Clear results", Button::Danger).clicked() {
                done = Some(true);
            }
            if button(ui, None, "Cancel", Button::Secondary).clicked() {
                done = Some(false);
            }
        });
        done
    });
    app.bench_ui.clearing = resp.inner.is_none() && !resp.should_close();
    if resp.inner == Some(true) {
        app.bench.clear();
        (app.bench_ui.open, app.bench_ui.picked) = (None, Vec::new());
    }
}

// ---------------------------------------------------------------- made-up state for tests and screenshots

/// The made-up filesystems `demo` puts on the first two drives: a home that can be benchmarked and a system
/// filesystem too full for the larger files on the first, one this user may not write to on the second.
#[cfg(test)]
fn demo_volumes(disks: &[Disk]) -> Vec<(String, Vec<Volume>)> {
    let vol = |label: &str, fs: &str, free_gib: u64, total_gib: u64, on: &Disk| Volume { label: label.into(), fs: fs.into(), dir: label.into(), free: free_gib << 30, total: total_gib << 30, disks: vec![on.name.clone()], ..Default::default() };
    disks
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let vols = match i {
                0 => vec![vol("/home", "ext4", 412, 916, d), vol("/", "btrfs", 3, 5, d)],
                1 => vec![Volume { restricted: true, ..vol("/run/media/alex/Example Media", "ext4", 1200, 3600, d) }],
                _ => Vec::new(),
            };
            (d.name.clone(), vols)
        })
        .collect()
}

/// Fills the tab with a made-up state for the page's tests and the screenshots: the set-up with past runs
/// (`Idle`), the dialog a run starts through (`Confirm`), a run three tests in (`Running`), its result on top
/// (`Finished`), or two past runs compared (`Compare`). `data` gets two made-up drives and a first reading only
/// when it has none. Starts nothing and saves nothing.
#[cfg(test)]
pub fn demo(app: &mut App, data: &mut Shared, phase: bench::Demo) {
    use bench::Demo;
    if data.info.disks.is_empty() {
        data.info.disks = vec![
            Disk { name: "nvme0n1".into(), model: "Example SSD 1TB".into(), size_gb: 1000.2, warn_c: Some(70.0), kind: "NVMe SSD", key: "demo-ssd".into() },
            Disk { name: "sda".into(), model: "Example HDD 4TB".into(), size_gb: 4000.8, warn_c: None, kind: "Hard drive", key: "demo-hdd".into() },
        ];
        data.now.disk_temps = vec![41.0, f32::NAN];
    }
    if data.hist.is_empty() {
        data.hist.push_back(crate::sampler::Frame { t: data.now.t, v: data.now.v });
    }
    let vols = demo_volumes(&data.info.disks);
    let size_mib = 1024;
    let plan = Plan { disk: data.info.disks[0].clone(), volume: vols[0].1[0].clone(), size_mib, secs: 5, qd: 32, tests: [true; 4], cap_mib: bench::cap_mib(size_mib) };
    app.bench = bench::demo(phase, &plan);
    app.bench_ui = BenchUi::default();
    app.bench_ui.vols.set(Some(vols));
    let at: Vec<u64> = app.bench.view().records.iter().map(|r| r.at).collect();
    match phase {
        Demo::Confirm => app.bench_ui.confirm = Some((plan, 0.0)),
        Demo::Compare => app.bench_ui.picked = vec![at[0], at[2]],
        Demo::Idle | Demo::Running | Demo::Finished => {}
    }
    (app.page, app.drives_tab) = (crate::app::Page::Drives, 2);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Demo;

    /// Draws the tab twice at `width` (the first pass only sizes things) and returns every word it painted. On the
    /// way it checks that each word lies inside the padding of a card or a dialog: nothing runs into an edge or
    /// out of its card.
    fn draw(ctx: &egui::Context, app: &mut App, data: &mut Shared, width: f32) -> String {
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 20000.0))), ..Default::default() };
        // dropping an output with its font upload unapplied asserts in debug builds
        ctx.run_ui(input(), |ui| show(app, ui, data)).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| show(app, ui, data));
        out.textures_delta.clear();
        // cards and dialogs, by their corners (a dialog fades in, so its color isn't the palette's yet)
        let corners = |n: u8| egui::CornerRadius::same(n);
        let boxes: Vec<Rect> = out.shapes.iter().filter_map(|s| if let egui::Shape::Rect(r) = &s.shape { Some(r) } else { None }).filter(|r| r.corner_radius == corners(RADIUS) || r.corner_radius == corners(16)).map(|r| r.rect).collect();
        let texts: Vec<_> = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t) } else { None }).filter(|t| !t.galley.text().trim().is_empty()).collect();
        for t in &texts {
            let r = t.visual_bounding_rect();
            assert!(boxes.iter().any(|b| b.shrink(PAD - 2.0).contains_rect(r)), "at {width}: {:?} at {r:?} is outside every card", t.galley.text());
        }
        // (a text cut short to fit ends in the mark it's drawn with)
        texts.iter().map(|t| format!("{}{}", t.galley.text(), if t.galley.elided { "…" } else { "" })).collect::<Vec<_>>().join("\n")
    }

    fn fresh() -> (egui::Context, App, Shared) {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        app.settings.fahrenheit = false;
        (ctx, app, Shared::default())
    }

    fn has(text: &str, wants: &[&str], what: &str) {
        for want in wants {
            assert!(text.contains(want), "{what}: no {want:?} in\n{text}");
        }
    }

    #[test]
    fn the_tab_says_what_it_waits_for_before_there_is_anything_to_pick() {
        for width in [1024.0, 624.0] {
            let (ctx, mut app, mut data) = fresh();
            // before the first reading: loading, and nothing to start
            let mut none = Shared::default();
            let text = draw(&ctx, &mut app, &mut none, width);
            has(&text, &["Reading this PC's hardware…", "No benchmark has been run yet."], "loading");
            assert!(!text.contains("Start…"), "{text}");
            // a PC with no drive Cinder can read
            none.hist.push_back(crate::sampler::Frame { t: 0.0, v: none.now.v });
            let text = draw(&ctx, &mut app, &mut none, width);
            assert!(text.contains("No drives found") && !text.contains("Start…"), "{text}");
            // drives, but the look at their filesystems isn't back yet
            demo(&mut app, &mut data, Demo::Idle);
            app.bench_ui.vols.set(None);
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["Example SSD 1TB", "NVMe SSD · 1,000 GB · 41 °C", "Looking at this drive's filesystems…"], "looking");
            assert!(!text.contains("Start…"), "{text}");
            // a drive with nothing mounted: said, with what to do, and never a raw-drive benchmark
            app.bench_ui.vols.set(Some(Vec::new()));
            let text = draw(&ctx, &mut app, &mut data, width);
            assert!(text.contains("nowhere to put the benchmark's file") && text.contains("never benchmarks a bare drive") && !text.contains("Start…"), "{text}");
            // (a drive in a ZFS pool looks the same from here, and is in use)
            assert!(text.contains("a ZFS pool on Linux") && !text.contains("None of this drive's filesystems is in use"), "{text}");
        }
    }

    #[test]
    fn the_set_up_shows_space_and_writes_before_anything_starts() {
        let (ctx, mut app, mut data) = fresh();
        for width in [1024.0, 624.0] {
            demo(&mut app, &mut data, Demo::Idle);
            let text = draw(&ctx, &mut app, &mut data, width);
            has(
                &text,
                &[
                    "What the benchmark does",
                    "What to keep in mind",
                    "Set up",
                    "Example SSD 1TB",
                    "/home",
                    "ext4 · 412 GiB free of 916 GiB",
                    "Sequential read",
                    "Random write",
                    "1 MiB at a time, in order · queue depth 1, then 8",
                    "4 KiB at a time, at random places · queue depth 1, then 32",
                    "256 MiB",
                    "16 GiB",
                    "30 s",
                    "Needs 1 GiB of free space: 412 GiB is free here, and Cinder keeps 18.3 GiB of that clear.",
                    "Writes at most 17 GiB to the drive: the file once, then up to 4 GiB in each of the 4 write tests.",
                    "The tests take about 48 s, after the time it takes to fill the file.",
                    "Start…",
                    "Past runs",
                    "3 saved",
                    "2026-12-18 21:14",
                    "2,410",
                    "1,950",
                    "Clear all…",
                ],
                "idle",
            );
            assert!(!text.contains("Benchmark result") && !text.contains("Benchmark running") && !text.contains("Comparison"), "{text}");
            // only read tests picked: the file is all that's written, and a longer test takes longer
            (app.bench_ui.tests, app.bench_ui.secs, app.bench_ui.qd) = ([true, false, true, false], 2, 0);
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["Writes 1 GiB to the drive, once, to make the file. The tests picked only read.", "The tests take about 2 min 8 s", "queue depth 1, then 4"], "reads only");
            // no test picked: said, beside a Start that can't be pressed
            app.bench_ui.tests = [false; 4];
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["Pick at least one test.", "Start…"], "no test");
            // drawing never starts anything, nor opens the dialog
            assert!(app.bench_ui.confirm.is_none() && app.bench.status().is_none());
        }
    }

    #[test]
    fn a_past_runs_start_time_and_set_up_are_never_cut_short() {
        let (ctx, mut app, mut data) = fresh();
        demo(&mut app, &mut data, Demo::Idle);
        // the run an error ended, which has a mark before its time: a time with no narrow 1 in it, and the longest set-up
        {
            let mut st = app.bench.state.lock().unwrap();
            (st.records[1].when, st.records[1].size_mib, st.records[1].secs) = ("2028-08-28 20:58:00".into(), 256, 30);
        }
        // (the smallest window leaves the page a little over 620 wide)
        let text = draw(&ctx, &mut app, &mut data, 620.0);
        has(&text, &["2028-08-28 20:58", "256 MiB · 30 s", "Example SSD 1TB"], "narrowest");
        for cut in ["2028-08-28 20:58…", "256 MiB · 30 s…", "Example SSD 1TB…", "2026-12-18 21:14…"] {
            assert!(!text.contains(cut), "cut short: {cut}\n{text}");
        }
    }

    #[test]
    fn a_filesystem_that_cant_be_benchmarked_says_why() {
        let (ctx, mut app, mut data) = fresh();
        for width in [1024.0, 624.0] {
            demo(&mut app, &mut data, Demo::Idle);
            // the system's filesystem: 3 GiB free of 5, so only the two smallest files fit, and the pick follows
            (app.bench_ui.volume, app.bench_ui.size) = ("/".into(), 3);
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["btrfs · 3 GiB free of 5 GiB", "256 MiB", "4 GiB and larger don't fit in the free space here.", "Needs 1 GiB of free space", "Start…"], "nearly full");
            assert!(!text.contains("16 GiB") && app.bench_ui.size == 1, "{text}");
            // the second drive: mounted, but not this user's to write to
            app.bench_ui.drive = "demo-hdd".into();
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["Example HDD 4TB", "Hard drive · 4,001 GB · no temperature reported", "/run/media/alex/Example Media", "never asks for administrator rights"], "restricted");
            assert!(!text.contains("Start…"), "{text}");
            let mut vols = demo_volumes(&data.info.disks);
            // refused outright, with the platform's reason
            vols[1].1[0] = Volume { refused: Some("It's a network or shared folder: a benchmark would measure the network.".into()), ..vols[1].1[0].clone() };
            app.bench_ui.vols.set(Some(vols.clone()));
            let text = draw(&ctx, &mut app, &mut data, width);
            assert!(text.contains("This can't be benchmarked. It's a network or shared folder") && !text.contains("free of") && !text.contains("Start…"), "{text}");
            // too little room for even the smallest file
            vols[1].1[0] = Volume { refused: None, restricted: false, free: 900 << 20, total: 64 << 30, ..vols[1].1[0].clone() };
            app.bench_ui.vols.set(Some(vols.clone()));
            let text = draw(&ctx, &mut app, &mut data, width);
            assert!(text.contains("Not enough free space. The smallest file is 256 MiB and Cinder keeps 1.3 GiB clear beside it, but only 900 MiB is free here.") && !text.contains("Start…"), "{text}");
            // across several drives: flagged, and only run on the user's say-so
            vols[1].1[0] = Volume { free: 500 << 30, disks: vec!["sda".into(), "sdb".into()], ..vols[1].1[0].clone() };
            app.bench_ui.vols.set(Some(vols));
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["This filesystem spans several drives.", "Run without the cache check", "Turn on “Run without the cache check”", "Start…"], "spanned");
            app.bench_ui.unchecked = true;
            let text = draw(&ctx, &mut app, &mut data, width);
            assert!(!text.contains("Turn on “Run without the cache check”"), "{text}");
        }
    }

    #[test]
    fn a_fat32_drive_is_offered_only_files_it_can_hold() {
        let (ctx, mut app, mut data) = fresh();
        demo(&mut app, &mut data, Demo::Idle);
        // as Linux and Windows name it, with room for a 16 GiB file; exFAT has no such limit
        for (fs, fat) in [("vfat", true), ("FAT32", true), ("exfat", false), ("exFAT", false)] {
            let mut vols = demo_volumes(&data.info.disks);
            vols[0].1 = vec![Volume { fs: fs.into(), free: 28 << 30, total: 29 << 30, ..vols[0].1[0].clone() }];
            app.bench_ui.vols.set(Some(vols));
            app.bench_ui.size = 3;
            let text = draw(&ctx, &mut app, &mut data, 1024.0);
            has(&text, &["256 MiB", "Start…"], fs);
            assert_eq!((text.contains("FAT32 can't hold a file of 4 GiB or more."), text.contains("16 GiB"), app.bench_ui.size), (fat, !fat, if fat { 1 } else { 3 }), "{fs}\n{text}");
            assert!(!text.contains("fit in the free space here"), "{fs}\n{text}");
        }
        // too little room for 4 GiB as well: that is what's said
        let mut vols = demo_volumes(&data.info.disks);
        vols[0].1 = vec![Volume { fs: "vfat".into(), free: 3 << 30, total: 29 << 30, ..vols[0].1[0].clone() }];
        app.bench_ui.vols.set(Some(vols));
        let text = draw(&ctx, &mut app, &mut data, 1024.0);
        has(&text, &["4 GiB and larger don't fit in the free space here."], "little room");
    }

    #[test]
    fn a_run_starts_only_through_its_dialog() {
        let (ctx, mut app, mut data) = fresh();
        for width in [1024.0, 624.0] {
            demo(&mut app, &mut data, Demo::Confirm);
            let text = draw(&ctx, &mut app, &mut data, width);
            has(
                &text,
                &[
                    "Start the drive benchmark?",
                    "Cinder makes a temporary file on /home (Example SSD 1TB), fills it, and runs 8 tests on it.",
                    "Needs 1 GiB of free space",
                    "Writes at most 17 GiB to the drive",
                    "The file is removed when the benchmark ends",
                    "Start benchmark",
                    "Cancel",
                ],
                "dialog",
            );
            // drawing the dialog starts nothing
            assert!(app.bench_ui.confirm.is_some() && app.bench.status().is_none());
        }
        // the dialog doesn't outlive leaving the tab: after frames in which the tab wasn't drawn, it's gone
        for _ in 0..3 {
            ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        }
        let text = draw(&ctx, &mut app, &mut data, 1024.0);
        assert!(!text.contains("Start the drive benchmark?") && app.bench_ui.confirm.is_none(), "{text}");
    }

    #[test]
    fn a_running_benchmark_shows_its_progress_and_a_stop() {
        let (ctx, mut app, mut data) = fresh();
        for width in [1024.0, 624.0] {
            demo(&mut app, &mut data, Demo::Running);
            assert_eq!(app.bench.status().as_deref(), Some("Drive benchmark 62%"));
            let text = draw(&ctx, &mut app, &mut data, width);
            has(
                &text,
                &[
                    "Benchmark running",
                    "Example SSD 1TB · /home",
                    "Test 5 of 8: Random read · queue depth 1",
                    "Stop benchmark",
                    "Speed now",
                    "62.4",
                    "MB/s",
                    "Drive temperature",
                    "47",
                    "Warning at 70 °C",
                    "4 of 8 done",
                    "2,410 MB/s · 2,298 requests a second",
                    "Running: 60%",
                    "Waiting",
                    "Past runs",
                ],
                "running",
            );
            assert!(!text.contains("Start…") && !text.contains("Set up"), "no second run can be set up meanwhile\n{text}");
            // a finished test that's in doubt is marked at once
            assert!(!text.contains(&format!("{} 2,410 MB/s", icon::WARNING)), "{text}");
            app.bench.state.lock().unwrap().live.as_mut().unwrap().done[0].notes = vec![Note::Busy];
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &[&format!("{} 2,410 MB/s · 2,298 requests a second", icon::WARNING)], "in doubt");
            // filling the file, on a drive that reports no temperature: said, not shown as a number
            let mut st = app.bench.state.lock().unwrap();
            let l = st.live.as_mut().unwrap();
            (l.filling, l.done, l.temp, l.frac) = (true, Vec::new(), None, 0.25);
            drop(st);
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["Making and filling the file: 25%", "Writing now", "Not reported", "0 of 8 done"], "filling");
            assert!(!text.contains("Running:"), "{text}");
            app.bench.state.lock().unwrap().live.as_mut().unwrap().stopping = true;
            let text = draw(&ctx, &mut app, &mut data, width);
            assert!(text.contains("Stopping…") && app.bench.status().as_deref() == Some("Drive benchmark stopping"), "{text}");
        }
    }

    #[test]
    fn a_result_explains_itself() {
        let (ctx, mut app, mut data) = fresh();
        for width in [1024.0, 624.0] {
            demo(&mut app, &mut data, Demo::Finished);
            let text = draw(&ctx, &mut app, &mut data, width);
            has(
                &text,
                &[
                    "Benchmark result",
                    "Completed",
                    "Every test ran through.",
                    "Encrypted: every read and write also passes through the processor",
                    "Example SSD 1TB · NVMe SSD · 1,000 GB",
                    "ext4 on Linux",
                    "2026-12-18 21:14:31",
                    "1 GiB file · 5 s a test · queue depth 32",
                    "41 °C at the start, 58 °C at its hottest · warning at 70 °C",
                    "52%",
                    "Sequential read · queue depth 1",
                    "2,410 MB/s · 2,298 requests a second",
                    "Random read · queue depth 32",
                    "1,210 MB/s · 295,410 requests a second",
                    // 11,490 requests in the slowest test: enough for every percentile
                    "A request took 430 µs on average; half within 404 µs, 95% within 688 µs, 99% within 1.03 ms, 99.9% within 2.80 ms.",
                    "Close",
                    "Delete this result",
                    "Set up",
                    "Start…",
                ],
                "finished",
            );
            // the run an error ended, opened from the list: the error, the tests before it, and its own marks
            let at: Vec<u64> = app.bench.view().records.iter().map(|r| r.at).collect();
            app.bench_ui.open = Some(at[1]);
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["Ended by an error", "Reading failed 412 MiB into the file: Input/output error (os error 5). The tests before it are kept.", "Sequential read · queue depth 8"], "failed");
            assert!(!text.contains("Sequential write · queue depth 1") && !text.contains("Every test ran through."), "{text}");
            // the older run has a test that memory helped with: marked on that test
            app.bench_ui.open = Some(at[0]);
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["Cached: the drive's own counters show less data than this test moved", "4 GiB file · 5 s a test · queue depth 32"], "cached");
        }
        // °F reaches the temperatures
        app.settings.fahrenheit = true;
        let text = draw(&ctx, &mut app, &mut data, 1024.0);
        assert!(text.contains("106 °F at the start, 136 °F at its hottest · warning at 158 °F") && !text.contains("°C"), "{text}");
    }

    #[test]
    fn past_runs_are_compared_side_by_side() {
        let (ctx, mut app, mut data) = fresh();
        for width in [1024.0, 624.0] {
            demo(&mut app, &mut data, Demo::Compare);
            let text = draw(&ctx, &mut app, &mut data, width);
            has(
                &text,
                &[
                    "Comparison",
                    "2 runs, up to 4 at a time · MB/s, longer is faster",
                    "2026-12-11 19:02 · Example SSD 1TB · 4 GiB file · 5 s a test · queue depth 32",
                    "2026-12-18 21:14 · Example SSD 1TB · 1 GiB file · 5 s a test · queue depth 32",
                    "These runs differ in: file size. Keep that in mind when reading the bars.",
                    "are in doubt, so they don't compare well.",
                    "Random write · queue depth 32",
                    "2,410 MB/s",
                    "2,241 MB/s",
                ],
                "compare",
            );
            // the test that memory helped with is marked beside its bar, and no other is; so is its run in the list
            let marks: Vec<&str> = text.lines().filter(|l| l.starts_with(icon::WARNING) && l.ends_with(" MB/s")).collect();
            assert_eq!(marks, [format!("{} 3,236 MB/s", icon::WARNING)], "{text}");
            has(&text, &[&format!("{} 2026-12-11 19:02", icon::WARNING)], "past runs");
            assert!(!text.contains(&format!("{} 2026-12-18 21:14", icon::WARNING)), "{text}");
            // each run has its letter beside its bars, not only a color
            assert!(text.lines().filter(|l| *l == "A").count() >= 9 && text.lines().filter(|l| *l == "B").count() >= 9, "{text}");
            // with the run an error ended: the tests it never reached say so
            let at: Vec<u64> = app.bench.view().records.iter().map(|r| r.at).collect();
            app.bench_ui.picked = vec![at[2], at[1]];
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["Same drive and set-up: these figures are like for like.", "not run"], "with a failed run");
            assert!(!text.contains("in doubt"), "{text}");
            // another program was using the drive during one test: the same set-up, but never called like for like
            app.bench.state.lock().unwrap().records[2].tests[0].notes = vec![Note::Busy];
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["are in doubt, so they don't compare well.", &format!("{} 2,410 MB/s", icon::WARNING)], "busy");
            assert!(!text.contains("like for like") && !text.contains("These runs differ"), "{text}");
            // the drive ran hot: that's noted once for the run, and puts every figure of it in doubt
            {
                let mut st = app.bench.state.lock().unwrap();
                (st.records[2].tests[0].notes, st.records[2].notes) = (Vec::new(), vec![Note::Encrypted, Note::Hot]);
            }
            let text = draw(&ctx, &mut app, &mut data, width);
            assert_eq!(text.lines().filter(|l| l.starts_with(icon::WARNING) && l.ends_with(" MB/s")).count(), 8, "{text}");
            assert!(!text.contains("like for like"), "{text}");
            // one run ticked: nothing to compare yet, said
            app.bench_ui.picked = vec![at[2]];
            let text = draw(&ctx, &mut app, &mut data, width);
            assert!(text.contains("Tick another run below to compare it with this one.") && text.contains("1 run, up to 4") && !text.contains("These runs differ"), "{text}");
            // a deleted run leaves the comparison; clearing asks first
            app.bench.delete(at[2]);
            app.bench_ui.clearing = true;
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["2 saved", "Clear the benchmark results?", "Forgets all 2 saved results on this PC. This can't be undone.", "Clear results"], "clearing");
            assert!(!text.contains("Comparison") && app.bench_ui.picked.is_empty() && app.bench.view().records.len() == 2, "{text}");
        }
    }

    #[test]
    fn problems_and_a_stopped_run_are_said_above_the_set_up() {
        let (ctx, mut app, mut data) = fresh();
        demo(&mut app, &mut data, Demo::Idle);
        let mut st = app.bench.state.lock().unwrap();
        (st.notice, st.error, st.stopped) = (Some("2 saved results couldn't be read and were left out of the past runs.".into()), Some("This filesystem doesn't allow reads and writes that go past the system's cache.".into()), true);
        drop(st);
        for width in [1024.0, 624.0] {
            let text = draw(&ctx, &mut app, &mut data, width);
            has(&text, &["2 saved results couldn't be read", "doesn't allow reads and writes that go past the system's cache", "The benchmark was stopped. A stopped run keeps no result", "Start…"], "problems");
        }
    }

    #[test]
    fn odd_saved_results_draw_without_a_crash() {
        let (ctx, mut app, mut data) = fresh();
        demo(&mut app, &mut data, Demo::Idle);
        // what a damaged or edited results file can hold
        let wild = TestResult { kind: Kind::RndWrite, qd: u32::MAX, bytes: u64::MAX, ops: u64::MAX, secs: 1e-300, avg_ms: Some(f64::INFINITY), p50: Some(-1.0), p95: Some(f64::NAN), p99: Some(1e300), p999: None, notes: vec![Note::Cached; 300] };
        let odd = Record { at: 7, when: "ünï©ødé — ünï©ødé — ünï©ødé".into(), model: "x".repeat(400), kind: "y".repeat(400), size_gb: f32::NAN, fs: "z".repeat(400), size_mib: u64::MAX, secs: u32::MAX, qd: u32::MAX, tests: vec![wild; 300], notes: vec![Note::Hot; 300], temp_start: Some(f32::NAN), temp_max: Some(-1e9), free_pct: Some(f32::INFINITY), error: "e".repeat(2000), ran_s: 1e30, ..Default::default() };
        let bare = Record { at: 8, ..Default::default() };
        app.bench.state.lock().unwrap().records = vec![odd, bare];
        for (open, picked) in [(7, vec![7, 8]), (8, vec![8, 7])] {
            (app.bench_ui.open, app.bench_ui.picked) = (Some(open), picked);
            let text = draw(&ctx, &mut app, &mut data, 624.0);
            has(&text, &["Benchmark result", "Comparison", "Past runs"], "odd");
        }
        // a run with nothing in it shows no made-up figure
        let text = draw(&ctx, &mut app, &mut data, 1024.0);
        has(&text, &["No test finished.", "Not reported by this drive"], "bare");
    }

    #[test]
    fn figures_and_times_read_as_what_they_are() {
        assert_eq!([256, 1024, 1536, 16384, 421_888].map(size_text), ["256 MiB", "1 GiB", "1.5 GiB", "16 GiB", "412 GiB"]);
        assert_eq!([0.0005, 0.066, 0.999, 2.4, 125.4, f64::NAN].map(ms_text), ["0.5 µs", "66 µs", "999 µs", "2.40 ms", "125 ms", "—"]);
        assert_eq!([None, Some(0.5), Some(62.44), Some(3480.2), Some(f64::NAN)].map(rate_text), ["—", "500 KB/s", "62.4 MB/s", "3,480 MB/s", "—"]);
        // a percentile that too few requests support is named as unsaid
        let t = TestResult { ops: 150, bytes: 150 << 20, secs: 1.0, avg_ms: Some(6.5), p50: Some(6.1), ..Default::default() };
        assert_eq!(latency_text(&t), "A request took 6.50 ms on average; half within 6.10 ms. Too few requests to say for 95%, 99%, 99.9%.");
        assert_eq!(latency_text(&TestResult { avg_ms: Some(900.0), ..Default::default() }), "A request took 900 ms on average. Too few requests to say for the middle, 95%, 99%, 99.9%.");
        assert_eq!(latency_text(&TestResult::default()), "No request finished while it was measured, so there are no request times.");
        assert_eq!((figures_text(&t), figures_text(&TestResult::default())), ("157 MB/s · 150 requests a second".to_string(), "Nothing was measured".to_string()));
        // every percentile reported has its place in the sentence
        assert_eq!(bench::PCTS.len(), t.pcts().len());
    }

    #[test]
    fn a_comparison_names_what_differs() {
        let d = Disk { key: "a".into(), model: "Example SSD 1TB".into(), ..Default::default() };
        let base = bench::demo_record(&d, 1, "2026-12-18 21:14:31", 1024, 1.0);
        assert!(differences(&[&base, &base.clone()]).is_empty());
        let other = Record { drive: "b".into(), size_mib: 4096, secs: 30, qd: 8, fs: "ntfs".into(), os: "Windows".into(), version: "0.19.0".into(), notes: vec![Note::Encrypted], ..base.clone() };
        assert_eq!(differences(&[&base, &other]), ["drive", "filesystem", "encryption", "file size", "time per test", "queue depth", "system", "Cinder version"]);
        // any one of three that's different counts
        assert_eq!(differences(&[&base, &base, &Record { secs: 10, ..base.clone() }]), ["time per test"]);
    }

    #[test]
    fn every_color_comes_from_the_palette() {
        // light and dark are the palette's to decide: nothing here may paint a color of its own
        // (git may give the file Windows line endings there)
        let code = include_str!("bench.rs").replace('\r', "");
        let code = code.split("#[cfg(test)]\nmod tests").next().unwrap();
        for own in ["Color32::from_", "Color32::WHITE", "Color32::BLACK", "Color32::RED", "rgb("] {
            assert!(!code.contains(own), "{own}");
        }
    }
}
