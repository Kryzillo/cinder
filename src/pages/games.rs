//! The Games page's Library tab: the games found on this PC (`App::lib`) as a grid of tiles, with their covers where
//! the launcher keeps one on this PC or Cinder downloaded one (Epic Games), and the controls to add, rename, hide, and tie a program to a game or untie
//! it. Clicking a game opens its history: `app.games.open` is set to its id. Under the pointer a cover turns into the
//! game's last session and a Play button (`hover_panel`).
//!
//! The window only ever copies the library (when it changed) and paints: scanning, checking a typed path and
//! decoding covers each happen on a thread of their own.

use crate::app::App;
use crate::games::{self, Game, Lib, Source, State, Status};
use crate::sampler::Shared;
use crate::sessions::Seen;
use crate::theme::*;
use crate::widgets::*;
use egui::text::{LayoutJob, TextWrapping};
use egui::{Align, Color32, ColorImage, CursorIcon, FontId, Layout, Painter, Pos2, Rect, RichText, Role, Sense, Stroke, StrokeKind, TextureHandle, Ui, WidgetInfo, pos2, vec2};
use egui_phosphor::regular as icon;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// A game's history, from the session store: seconds played in all, and when it was last played (Unix seconds).
pub type Played = (u64, u64);

/// What a tile shows under the pointer.
#[derive(Clone, Copy, Default)]
struct Recent {
    /// The last finished session: average FPS, 1% low, then the graphics card's and the processor's average use (%)
    /// and average temperature (°C).
    last: Option<[Option<f32>; 6]>,
    fahrenheit: bool,
    /// A session of it is open now.
    playing: bool,
}

/// The narrowest a tile gets; a row holds as many as fit.
const TILE_W: f32 = 150.0;
/// The name, launcher and playtime lines under a cover.
const TEXT_H: f32 = 64.0;
const SORTS: [&str; 4] = ["Last played", "Name", "Playtime", "Launcher"];
/// How many covers stay decoded (a few screens' worth), and how many are decoded at once.
const MAX_COVERS: usize = 64;
const MAX_DECODING: usize = 4;
/// How often the open page asks whether a launcher's files changed.
const REFRESH: Duration = Duration::from_secs(15);
/// How often the open "Add a game" dialog asks which programs are running.
const RUNNING: Duration = Duration::from_secs(2);
/// How long a game's Play button rests after it was pressed.
const STARTING: Duration = Duration::from_secs(10);

enum Cover {
    Loading,
    /// Not a picture Cinder can show: the tile shows the name instead.
    Failed,
    /// The cover and its blurred copy, with the frame it was last drawn in.
    Ready([TextureHandle; 2], u64),
}

/// A decoder's answer: the file, and its picture if it is one.
type Decoded = (PathBuf, Option<[ColorImage; 2]>);

/// The covers decoded so far, by file.
struct Covers {
    slots: HashMap<PathBuf, Cover>,
    done: (mpsc::Sender<Decoded>, mpsc::Receiver<Decoded>),
}

impl Default for Covers {
    fn default() -> Self {
        Covers { slots: HashMap::new(), done: mpsc::channel() }
    }
}

impl Covers {
    /// Takes in what the decoders finished, and lets go of the covers drawn longest ago when there are too many.
    fn collect(&mut self, ctx: &egui::Context) {
        let frame = ctx.cumulative_frame_nr();
        while let Ok((path, img)) = self.done.1.try_recv() {
            let cover = img.map_or(Cover::Failed, |img| Cover::Ready(img.map(|img| ctx.load_texture("cover", img, egui::TextureOptions::LINEAR)), frame));
            self.slots.insert(path, cover);
        }
        while self.slots.values().filter(|c| matches!(c, Cover::Ready(..))).count() > MAX_COVERS {
            // never one that's on screen: those were drawn this frame or the last
            let oldest = self.slots.iter().filter_map(|(p, c)| if let Cover::Ready(_, used) = c { Some((*used, p.clone())) } else { None }).min().filter(|(used, _)| used + 1 < frame);
            let Some((_, path)) = oldest else { break };
            self.slots.remove(&path);
        }
    }

    /// The cover in `file` (`crop`: see `art::decode`), once it's decoded. Asking is what starts the decode, so only tiles on screen ask.
    fn get(&mut self, ctx: &egui::Context, file: &Path, crop: bool) -> Option<[TextureHandle; 2]> {
        match self.slots.get_mut(file) {
            Some(Cover::Ready(texture, used)) => {
                *used = ctx.cumulative_frame_nr();
                return Some(texture.clone());
            }
            Some(_) => return None,
            None => {}
        }
        // the rest wait their turn: every finished decode asks for a repaint, which asks again
        if self.slots.values().filter(|c| matches!(c, Cover::Loading)).count() >= MAX_DECODING {
            return None;
        }
        let (tx, ctx, path) = (self.done.0.clone(), ctx.clone(), file.to_path_buf());
        let work = move || {
            let img = games::art::decode(&path, crop).map(|img| {
                let soft = games::art::blurred(&img);
                [img, soft]
            });
            let _ = tx.send((path, img));
            ctx.request_repaint();
        };
        let started = std::thread::Builder::new().name("games-cover".into()).spawn(work).is_ok();
        self.slots.insert(file.to_path_buf(), if started { Cover::Loading } else { Cover::Failed });
        None
    }
}

/// The library as the page last copied it.
#[derive(Default)]
struct View {
    rev: Option<u64>,
    games: Vec<Game>,
    status: Vec<Status>,
    scanned: bool,
    scanning: bool,
    /// Covers are being downloaded (games/covers.rs).
    fetching: bool,
    load_error: Option<String>,
    /// The names more than one entry goes by: those tiles say where each one is.
    twins: HashSet<String>,
}

/// The "Add a game" dialog.
#[derive(Default)]
struct Add {
    path: String,
    name: String,
    /// The game the path is added to, when it isn't a new one.
    to: Option<String>,
    error: Option<String>,
    /// The running programs the library doesn't know, to pick from, and when they were last asked for.
    running: Vec<(String, PathBuf)>,
    asked: Option<Instant>,
    /// The check of the path is running on its thread.
    wait: Option<mpsc::Receiver<Result<String, String>>>,
    /// Gone when the dialog is: a check still running then adds nothing.
    open: Arc<()>,
}

/// One game's dialog: its name while it's edited.
struct Edit {
    id: String,
    name: String,
}

/// The tab's own state.
#[derive(Default)]
pub struct LibraryUi {
    search: String,
    sort: usize,
    launcher: Option<Source>,
    drive: Option<String>,
    /// 0 the library, 1 the hidden games.
    hidden: usize,
    view: View,
    covers: Covers,
    add: Option<Add>,
    edit: Option<Edit>,
    refreshed: Option<Instant>,
    /// The game Play was last pressed for, and when.
    started: Option<(String, Instant)>,
    /// A game that didn't start and what to say about it, from its thread.
    failed: Arc<Mutex<Option<(String, String)>>>,
    /// Play history for the fixture's games, where the session store has none.
    #[cfg(test)]
    fake_played: HashMap<String, Played>,
}

impl LibraryUi {
    /// The game whose Play was just pressed: a launcher takes a while to bring it up.
    fn starting(&self, ctx: &egui::Context) -> Option<String> {
        let id = self.started.as_ref().filter(|(_, at)| at.elapsed() < STARTING).map(|(id, _)| id.clone());
        if id.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        id
    }

    /// Back to the library itself, whole.
    pub fn restart(&mut self) {
        self.hidden = 0;
        self.search.clear();
    }
}

/// The running programs to offer in the "Add a game" dialog: those with a program file the library doesn't know,
/// each file once, by name.
fn unknown(lib: &Lib, seen: Vec<Seen>) -> Vec<(String, PathBuf)> {
    let lib = games::lock(lib);
    let mut running: Vec<(String, PathBuf)> = seen.into_iter().filter_map(|s| Some((s.name, s.exe?))).filter(|(_, exe)| !lib.knows(exe)).collect();
    running.sort_by_key(|(name, exe)| (name.to_lowercase(), exe.clone()));
    running.dedup_by(|a, b| a.1 == b.1);
    running
}

/// What the page asks of the window.
#[derive(Default)]
struct Out {
    /// The game whose history to open.
    open: Option<String>,
    /// The game to start.
    play: Option<String>,
    toast: Option<(String, bool)>,
}

/// Every game's play history, by library id, from the sessions recorded and the ones in progress: the time played
/// in all and when it was last played. A game with no session has no entry: its tile shows no playtime, never a zero.
fn history(data: &Shared) -> HashMap<&str, Played> {
    let mut out: HashMap<&str, Played> = HashMap::new();
    for s in data.sessions.list.iter().chain(data.sessions.open.iter().map(|l| &l.s)) {
        let e = out.entry(s.game.as_str()).or_default();
        *e = (e.0 + s.secs(), e.1.max(s.end));
    }
    out
}

/// A game's last session and whether it's running now.
fn recent(data: &Shared, fahrenheit: bool, id: &str) -> Recent {
    let avg = |s: &crate::sessions::Session, key| s.stat(key).map(|s| s.avg);
    let last = data.sessions.list.iter().filter(|s| s.game == id).max_by_key(|s| s.end);
    Recent { last: last.map(|s| [s.fps.map(|f| f.avg), s.fps.and_then(|f| f.low1), avg(s, "gpu_use"), avg(s, "cpu_use"), avg(s, "gpu_temp"), avg(s, "cpu_temp")]), fahrenheit, playing: data.sessions.open.iter().any(|l| l.s.game == id) }
}

/// Starts a game of the library.
pub fn play(app: &mut App, ctx: &egui::Context, id: &str) {
    let Some((name, start)) = games::lock(&app.lib).get(id).and_then(|g| Some((g.name.clone(), g.starts()?))) else { return };
    app.toast(format!("Starting “{name}”…"), true);
    app.library_ui.started = Some((id.to_string(), Instant::now()));
    let (failed, ctx, id) = (app.library_ui.failed.clone(), ctx.clone(), id.to_string());
    crate::sys::start(start, app.safe.is_some(), move |r| {
        if let Err(why) = r {
            *failed.lock().unwrap() = Some((id, format!("“{name}” couldn't be started: {why}")));
            ctx.request_repaint();
        }
    });
}

/// Says that a game didn't start, on whichever page that is heard.
pub fn say_failed(app: &mut App) {
    let failed = app.library_ui.failed.lock().unwrap().take();
    if let Some((id, why)) = failed {
        app.library_ui.started.take_if(|s| s.0 == id);
        app.toast_unlogged(why); // it names a game
    }
}

/// Buttons at the right of the page's title while this tab is open.
pub fn header_actions(app: &mut App, ui: &mut Ui, _data: &mut Shared) {
    let scanning = games::lock(&app.lib).scanning;
    let rescan = ui.add_enabled_ui(!scanning, |ui| button(ui, Some(icon::ARROWS_CLOCKWISE), if scanning { "Scanning…" } else { "Rescan" }, Kind::Secondary)).inner;
    if rescan.on_hover_text("Look for installed games again").clicked() {
        games::lock(&app.lib).rescan();
    }
    if button(ui, Some(icon::PLUS), "Add game", Kind::Secondary).on_hover_text("Add a game no launcher lists").clicked() {
        app.library_ui.add = Some(Add::default());
    }
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let (recorded, fahrenheit) = (history(data), app.settings.fahrenheit);
    #[cfg(test)]
    let fake = app.library_ui.fake_played.clone();
    let played = |id: &str| {
        let found = recorded.get(id).copied();
        #[cfg(test)]
        let found = found.or(fake.get(id).copied());
        found
    };
    let out = page(&mut app.library_ui, ui, &app.lib, &played, &|id| recent(data, fahrenheit, id), &crate::sessions::Detector::seen, crate::tune::unix_now());
    if let Some(id) = &out.play {
        play(app, ui.ctx(), id);
    }
    if let Some((text, ok)) = out.toast {
        app.toast(text, ok);
    }
    if out.open.is_some() {
        app.games.open = out.open;
        app.sessions_ui.close();
        app.to_top = true;
        ui.ctx().clear_animations(); // its tile is at rest when the library is back
    }
}

/// "1 game", "12 games".
fn count(n: usize) -> String {
    if n == 1 { "1 game".into() } else { format!("{n} games") }
}

/// "A", "A and B", "A, B and C".
fn list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// Time played: "under a minute", "42 min", "3 h 5 min", "120 h".
fn span(secs: u64) -> String {
    match (secs / 3600, secs % 3600 / 60) {
        (0, 0) => "under a minute".into(),
        (0, m) => format!("{m} min"),
        (h, m) if h < 100 && m > 0 => format!("{h} h {m} min"),
        (h, _) => format!("{h} h"),
    }
}

/// How long ago, in the largest whole unit: "less than an hour ago", "5 hours ago", "3 days ago", "2 months ago".
fn since(now: u64, at: u64) -> String {
    if at > now + 3600 {
        return "at an unknown time".into(); // the clock ran ahead then
    }
    let ago = now.saturating_sub(at);
    let (n, unit) = match ago {
        0..3600 => return "less than an hour ago".into(),
        3600..86_400 => (ago / 3600, "hour"),
        86_400..1_209_600 => (ago / 86_400, "day"),
        1_209_600..5_184_000 => (ago / 604_800, "week"),
        5_184_000..63_072_000 => (ago / 2_592_000, "month"),
        _ => (ago / 31_536_000, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// One line of text cut to `width`; true when it was cut.
fn one_line(p: &Painter, at: Pos2, text: &str, font: FontId, color: Color32, width: f32) -> bool {
    let mut job = LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width);
    let galley = p.layout_job(job);
    let cut = galley.elided;
    p.galley(at, galley, color);
    cut
}

/// A card with a warning sign and a sentence.
fn problem(ui: &mut Ui, text: &str) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon::WARNING).font(regular(16.0)).color(pal().warn));
            ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(pal().text)).wrap());
        });
    });
    ui.add_space(GAP);
}

fn body(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(pal().text2)).wrap());
}

fn combo(ui: &mut Ui, id: &str, width: f32, selected: &str, options: impl FnOnce(&mut Ui)) {
    egui::ComboBox::from_id_salt(id).width(width).icon(caret).selected_text(RichText::new(selected).font(regular(BODY))).show_ui(ui, options);
}

/// What was done to a tile.
#[derive(PartialEq)]
enum Hit {
    Open,
    Options,
    Play,
}

/// How many seconds a cover's panel takes to come in: any longer and pointing at one game after another feels slow.
const OVER: f32 = 0.14;
/// How far a cover grows to each side under the pointer.
const GROW: f32 = 3.0;

/// How tall a Play button is.
pub const PLAY_H: f32 = 38.0;

/// Over a cover the pointer is on: the last session's figures and Play under them, on the cover out of focus. `t`: how
/// far it has come in (0 to 1). Without an `id` it is on its way out, and only drawn. Returns whether Play was pressed.
fn hover_panel(ui: &mut Ui, [still, cover]: [Rect; 2], soft: Option<&TextureHandle>, g: &Game, recent: Recent, starting: bool, id: Option<egui::Id>, t: f32) -> bool {
    // the same in both themes: the picture is darkened until white reads on any of them
    const TEXT: Color32 = Color32::WHITE;
    // all of it fades in at once, where it will be when the cover has grown: text only moves by whole pixels, which
    // looks like stutter
    let mut p = ui.painter().clone();
    p.multiply_opacity(t);
    if let Some(soft) = soft {
        p.add(picture(soft, cover, t));
    }
    p.add(growing(cover, Color32::from_black_alpha(if soft.is_some() { 140 } else { 200 }), t));
    let cover = still.expand(GROW);
    let play = Rect::from_min_max(pos2(cover.left() + 10.0, cover.bottom() - 10.0 - PLAY_H), cover.max - vec2(10.0, 10.0));
    let top = Rect::from_min_max(cover.min + vec2(12.0, 8.0), pos2(cover.right() - 12.0, play.top() - 6.0));
    let centered = |p: &egui::Painter, rect: Rect, text: &str, font| {
        let mut job = LayoutJob::simple(text.into(), font, TEXT, rect.width());
        job.halign = Align::Center;
        let text = p.layout_job(job);
        p.galley(pos2(rect.center().x, rect.center().y - text.size().y / 2.0), text, TEXT);
    };
    if let Some(last) = recent.last {
        let whole = |v: Option<f32>, unit: &str| v.filter(|v| v.is_finite()).map_or("—".to_string(), |v| format!("{v:.0}{unit}"));
        let heat = |v: Option<f32>| v.filter(|v| v.is_finite()).map_or("—".to_string(), |v| temp(v, recent.fahrenheit));
        let rows = [("Average FPS", whole(last[0], "")), ("1% low", whole(last[1], "")), ("GPU usage", whole(last[2], "%")), ("CPU usage", whole(last[3], "%")), ("GPU temp", heat(last[4])), ("CPU temp", heat(last[5]))];
        let step = (top.height() / 7.0).min(28.0);
        let y = |n: usize| top.top() + step * (n as f32 + 0.5);
        p.text(pos2(top.left(), y(0)), egui::Align2::LEFT_CENTER, "Last session", medium(SMALL), TEXT.gamma_multiply(0.75));
        for (n, (name, value)) in rows.iter().enumerate() {
            p.text(pos2(top.left(), y(n + 1)), egui::Align2::LEFT_CENTER, *name, regular(SMALL), TEXT);
            p.text(pos2(top.right(), y(n + 1)), egui::Align2::RIGHT_CENTER, value, semibold(BODY), TEXT);
        }
    } else {
        centered(&p, top, "No sessions yet", medium(BODY));
    }
    if g.starts().is_none() {
        centered(&p, play, "Cinder doesn't know how to start this game", regular(SMALL));
        return false;
    }
    play_button(ui, &p, play, &g.name, recent.playing, starting, id, TEXT)
}

/// A cover's shape on its way to or from `t` = 1: between whole pixels while it grows, or its edges jump from one to the
/// next, and on them at rest, where it's sharp.
fn growing(rect: Rect, fill: Color32, t: f32) -> egui::epaint::RectShape {
    egui::epaint::RectShape::filled(rect, 10, fill).with_round_to_pixels(t <= 0.0 || t >= 1.0)
}

fn picture(texture: &TextureHandle, rect: Rect, t: f32) -> egui::epaint::RectShape {
    growing(rect, Color32::WHITE, t).with_texture(texture.id(), zoomed(t))
}

/// The part of a cover that is drawn: it comes a little closer under the pointer.
fn zoomed(t: f32) -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)).shrink(0.035 * t)
}

/// A game's Play button, drawn with `p` in `rect`. Without an `id` it is only drawn. `ring`: the
/// color that shows it has the keyboard. Returns whether it was pressed.
#[allow(clippy::too_many_arguments)]
pub fn play_button(ui: &mut Ui, p: &egui::Painter, rect: Rect, name: &str, playing: bool, starting: bool, id: Option<egui::Id>, ring: Color32) -> bool {
    let (label, ready) = match (playing, starting) {
        (true, _) => ("Playing", false),
        (_, true) => ("Starting…", false),
        _ => ("Play", true),
    };
    // (it takes the clicks while it rests too: a double click's second one isn't for the tile under it)
    let resp = id.map(|id| ui.interact(rect, id, Sense::click()));
    let on = resp.as_ref().filter(|_| ready);
    let (hovered, held) = (on.is_some_and(|r| r.hovered()), on.is_some_and(|r| r.is_pointer_button_down_on()));
    let grow = id.map_or(0.0, |id| ui.ctx().animate_bool_with_time(id.with("grow"), hovered && !held, 0.12));
    let rect = rect.expand(1.5 * grow);
    let (fill, _, fg) = button_colors(pal(), Kind::Go, true, hovered, held);
    p.rect_filled(rect, 9, if ready { fill } else { fill.gamma_multiply(0.5) });
    if resp.as_ref().is_some_and(focus_visible) {
        p.rect_stroke(rect.expand(2.0), 11, Stroke::new(2.0, ring), StrokeKind::Outside);
    }
    // the triangle and the word, centered as one
    let fg = if ready { fg } else { Color32::WHITE };
    let text = p.layout_no_wrap(label.into(), semibold(TITLE), fg);
    let mark = if ready { 20.0 } else { 0.0 };
    let (left, y) = (rect.center().x - (mark + text.size().x) / 2.0, rect.center().y);
    if ready {
        p.add(egui::Shape::convex_polygon(vec![pos2(left, y - 7.0), pos2(left + 12.0, y), pos2(left, y + 7.0)], fg, Stroke::NONE));
    }
    p.galley(pos2(left + mark, y - text.size().y / 2.0), text, fg);
    let Some(resp) = resp else { return false };
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, ready, format!("{label} {name}")));
    let pressed = ready && resp.clicked();
    if ready {
        resp.on_hover_cursor(CursorIcon::PointingHand);
    }
    pressed
}

/// What the top of a game's history shows of the library's entry.
#[derive(Default)]
pub struct Top {
    pub cover: Option<TextureHandle>,
    /// The library has the game, and knows how to start it.
    pub known: bool,
    pub starts: bool,
    pub starting: bool,
}

pub fn top(app: &mut App, ctx: &egui::Context, id: &str) -> Top {
    let Some(g) = games::lock(&app.lib).get(id).cloned() else { return Top::default() };
    let state = &mut app.library_ui;
    state.covers.collect(ctx);
    let cover = g.art.as_deref().and_then(|file| state.covers.get(ctx, file, g.source == games::Source::Battlestate)).map(|[cover, _]| cover);
    let starting = state.starting(ctx).is_some_and(|s| s == id);
    Top { cover, known: true, starts: g.starts().is_some(), starting }
}

/// One game's tile in `rect`: its cover, or its name where there's no cover to show, then its name, launcher and
/// playtime. `recent` is asked only for the tile that shows it.
#[allow(clippy::too_many_arguments)]
fn tile(ui: &mut Ui, covers: &mut Covers, rect: Rect, g: &Game, place: &str, history: Option<Played>, recent: &dyn Fn(&str) -> Recent, starting: bool, now: u64) -> Option<Hit> {
    let id = ui.scope_id().with(("game", &g.id));
    // by the keyboard the tile, Play and the options follow each other. Read first: Tab has moved on once they're added
    let ids = [id, id.with("play"), id.with("options")];
    let keyed = ids.iter().any(|id| ui.ctx().read_response(*id).is_some_and(|r| focus_visible(&r)));
    let resp = ui.interact(rect, id, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &g.name));
    let cover = Rect::from_min_size(rect.min, vec2(rect.width(), rect.height() - TEXT_H));
    let over = resp.contains_pointer() || keyed || focus_visible(&resp);
    // (even, not eased: it starts at once both ways, and turns back midway without a jump)
    // under the pointer the cover grows a little, comes closer, and its panel comes in over it; away from it, back again
    let t = ui.ctx().animate_bool_with_time(id.with("over"), over, OVER);
    let (still, cover) = (cover, cover.expand(GROW * t));
    let p = ui.painter().clone();
    let mut back = growing(cover, pal().raised, t);
    (back.stroke, back.stroke_kind) = (Stroke::new(1.0, if resp.hovered() { pal().border_hi } else { pal().border }), StrokeKind::Inside);
    p.add(back);
    let art = g.art.as_deref().and_then(|file| covers.get(ui.ctx(), file, g.source == games::Source::Battlestate));
    match &art {
        Some([texture, _]) => {
            // whole and undistorted (a square or wide picture was made upright when it was read)
            let size = texture.resolution_vec2();
            let fit = size * (cover.width() / size.x).min(cover.height() / size.y);
            p.add(picture(texture, Rect::from_center_size(cover.center(), fit), t));
        }
        None if t >= 1.0 => {} // the panel's text is there
        None => {
            let mut p = p.clone();
            p.multiply_opacity(1.0 - t);
            let mut job = LayoutJob::simple(g.name.clone(), semibold(TITLE), pal().text2, still.width() - 28.0);
            (job.halign, job.wrap.max_rows) = (Align::Center, 5);
            let galley = p.layout_job(job);
            p.galley(pos2(still.center().x, still.center().y - galley.size().y / 2.0), galley, pal().text2);
        }
    }
    let play = (over || t > 0.0) && hover_panel(ui, [still, cover], art.as_ref().map(|a| &a[1]), g, recent(&g.id), starting, over.then_some(ids[1]), t);
    let (lifted, cover) = (cover, still);
    // on top of the tile, so a click on it is its own
    let dots = Rect::from_min_size(pos2(rect.right() - 26.0, cover.bottom() + 5.0), vec2(26.0, 26.0));
    let menu = ui.interact(dots, ids[2], Sense::click());
    menu.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Options for {}", g.name)));
    if focus_visible(&resp) {
        p.rect_stroke(lifted.expand(2.0), 12, Stroke::new(2.0, pal().accent_fg), StrokeKind::Outside);
    }
    let (x, y, w) = (rect.left() + 2.0, cover.bottom() + 9.0, rect.width() - 4.0);
    let cut = one_line(&p, pos2(x, y), &g.name, semibold(BODY), pal().text, w - 28.0);
    let launcher = if place.is_empty() { g.launchers() } else { format!("{} · {place}", g.launchers()) };
    one_line(&p, pos2(x, y + 20.0), &launcher, regular(SMALL), pal().text2, w);
    // no history is no line: a game never played here doesn't read as "0 min"
    let history = history.map(|(secs, last)| (format!("{} · {}", span(secs), since(now, last)), format!("Played {} in all, last {}", span(secs), since(now, last))));
    if let Some((line, _)) = &history {
        one_line(&p, pos2(x, y + 37.0), line, regular(SMALL), pal().text3, w);
    }
    if menu.hovered() || focus_visible(&menu) {
        p.rect_filled(dots, 6, pal().hover);
    }
    if focus_visible(&menu) {
        p.rect_stroke(dots.expand(1.0), 7, Stroke::new(2.0, pal().accent_fg), StrokeKind::Outside);
    }
    p.text(dots.center(), egui::Align2::CENTER_CENTER, icon::DOTS_THREE, regular(16.0), pal().text2);
    let (open, options) = (resp.clicked(), menu.clicked());
    menu.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Rename, hide or remove");
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
    // (not over the figures)
    let below = resp.hover_pos().is_some_and(|at| at.y > cover.bottom());
    match (cut, history.filter(|_| below)) {
        (true, Some((_, full))) => resp.on_hover_text(format!("{}\n{full}", g.name)),
        (true, None) if below => resp.on_hover_text(g.name.as_str()),
        (false, Some((_, full))) => resp.on_hover_text(full),
        _ => resp,
    };
    match (play, options, open) {
        (true, ..) => Some(Hit::Play),
        (_, true, _) => Some(Hit::Options),
        (.., true) => Some(Hit::Open),
        _ => None,
    }
}

/// How each launcher's scan went, and which launchers aren't read at all.
fn looked(ui: &mut Ui, status: &[Status]) {
    card(ui, |ui| {
        card_title(ui, icon::MAGNIFYING_GLASS, "Where Cinder looked", "");
        ui.spacing_mut().item_spacing.y = 0.0;
        for s in status {
            let (value, color) = match (&s.state, s.found) {
                (State::NotInstalled, _) => ("Not found on this PC".to_string(), pal().text3),
                (State::Found, 0) => ("No games found".into(), pal().text2),
                (State::Found, n) => (count(n), pal().text),
                (State::Failed(_), 0) => ("Couldn't be read".into(), pal().warn),
                (State::Failed(_), n) => (format!("{}, some files couldn't be read", count(n)), pal().warn),
            };
            kv_colored(ui, s.name, &value, color, false);
        }
        ui.add_space(12.0);
        let unread = format!("Cinder doesn't read {}. Their games can be added with Add game.", games::not_read());
        ui.add(egui::Label::new(RichText::new(if status.is_empty() { "Cinder doesn't read any game launcher on this system. Games can be added with Add game." } else { unread.as_str() }).font(regular(SMALL)).color(pal().text3)).wrap());
    });
}

/// The page when the library holds no game at all: which launchers were looked for, and the way to add one.
fn nothing(ui: &mut Ui, status: &[Status]) -> bool {
    let names = |want: fn(&Status) -> bool| list(&status.iter().filter(|s| want(s)).map(|s| s.name).collect::<Vec<_>>());
    let (missing, there) = (names(|s| s.state == State::NotInstalled), names(|s| s.state != State::NotInstalled));
    let text = match (missing.is_empty(), there.is_empty()) {
        (true, true) => "Cinder doesn't read any game launcher on this system.".to_string(),
        (false, true) => format!("Cinder looked for {missing} and found none of them on this PC."),
        (true, false) => format!("Cinder found {there} on this PC, but found no installed game it can read."),
        (false, false) => format!("Cinder found {there} on this PC, but found no installed game it can read. It also looked for {missing}."),
    };
    card(ui, |ui| {
        ui.label(RichText::new("No games found").font(semibold(TITLE)).color(pal().text));
        body(ui, &format!("{text} A game from anywhere else can be added by its folder or its program file."));
        ui.add_space(4.0);
        button(ui, Some(icon::PLUS), "Add game", Kind::Primary).clicked()
    })
}

fn page(state: &mut LibraryUi, ui: &mut Ui, lib: &Lib, history: &dyn Fn(&str) -> Option<Played>, recent: &dyn Fn(&str) -> Recent, seen: &dyn Fn() -> Vec<Seen>, now: u64) -> Out {
    let mut out = Out::default();
    // before the library's changes are looked at: a decode that found no file just before its download landed is then
    // dropped with the other failures, and tried again
    state.covers.collect(ui.ctx());
    let save_error = {
        let mut l = games::lock(lib);
        // a game installed or removed while the page is open shows without a restart
        if state.refreshed.is_none_or(|at| at.elapsed() >= REFRESH) {
            l.refresh();
            state.refreshed = Some(Instant::now());
        }
        // (the count too: tests and fixtures put games in by hand, without the scan's bookkeeping)
        if state.view.rev != Some(l.rev) || state.view.games.len() != l.games.len() {
            let mut names: HashMap<String, usize> = HashMap::new();
            for g in &l.games {
                *names.entry(games::name_key(&g.name)).or_default() += 1;
            }
            state.view = View { rev: Some(l.rev), games: l.games.clone(), status: l.status.clone(), scanned: l.scanned, scanning: l.scanning, fetching: l.fetching, load_error: l.load_error.clone(), twins: names.into_iter().filter(|(_, n)| *n > 1).map(|(name, _)| name).collect() };
            // a cover that wasn't there may be there now: a download counts as a change for this
            state.covers.slots.retain(|_, c| !matches!(c, Cover::Failed));
        }
        l.save_error()
    };
    if state.view.scanning || state.view.fetching {
        // the scan's end, and each cover that was downloaded, comes from its thread, which can't wake the window
        ui.ctx().request_repaint_after(Duration::from_millis(200));
    }
    add_dialog(state, ui, lib, seen, &mut out);
    edit_dialog(state, ui, lib, &mut out);

    let view = &state.view;
    for text in view.load_error.iter().chain(&save_error) {
        problem(ui, text);
    }
    for s in &view.status {
        if let State::Failed(why) = &s.state {
            problem(ui, &format!("{}: {why}. The games that could be read are listed.", s.name));
        }
    }
    if !view.scanned {
        card(ui, |ui| {
            ui.label(RichText::new("Looking for games…").font(semibold(TITLE)).color(pal().text));
            body(ui, "Reading the game launchers' files on this PC.");
        });
        return out;
    }
    if view.games.is_empty() {
        if nothing(ui, &view.status) {
            state.add = Some(Add::default());
        }
        ui.add_space(GAP);
        looked(ui, &state.view.status);
        return out;
    }

    // filters that no longer name anything are let go, so the page can't be stuck on an empty choice
    let hidden = view.games.iter().filter(|g| g.hidden).count();
    if hidden == 0 || hidden == view.games.len() {
        state.hidden = (hidden > 0) as usize;
    }
    let mut sources: Vec<Source> = view.games.iter().flat_map(|g| std::iter::once(g.source).chain(g.also.iter().copied())).collect();
    sources.sort();
    sources.dedup();
    let mut drives: Vec<&str> = view.games.iter().map(|g| g.drive.as_str()).filter(|d| !d.is_empty()).collect();
    drives.sort();
    drives.dedup();
    state.launcher = state.launcher.filter(|l| sources.contains(l));
    state.drive = state.drive.take().filter(|d| drives.contains(&d.as_str()));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 8.0);
        search(ui, &mut state.search, "Search games", 190.0);
        combo(ui, "library-sort", 150.0, &format!("Sort: {}", SORTS[state.sort]), |ui| {
            for (n, name) in SORTS.iter().enumerate() {
                if ui.selectable_label(state.sort == n, *name).clicked() {
                    state.sort = n;
                }
            }
        });
        if sources.len() > 1 {
            combo(ui, "library-launcher", 150.0, state.launcher.map_or("All launchers", Source::label), |ui| {
                for choice in std::iter::once(None).chain(sources.iter().copied().map(Some)) {
                    if ui.selectable_label(state.launcher == choice, choice.map_or("All launchers", Source::label)).clicked() {
                        state.launcher = choice;
                    }
                }
            });
        }
        if drives.len() > 1 {
            let chosen = state.drive.clone().unwrap_or_else(|| "All drives".into());
            combo(ui, "library-drive", 150.0, &chosen, |ui| {
                for choice in std::iter::once(None).chain(drives.iter().map(|d| Some(d.to_string()))) {
                    if ui.selectable_label(state.drive == choice, choice.as_deref().unwrap_or("All drives")).clicked() {
                        state.drive = choice;
                    }
                }
            });
        }
        if hidden > 0 && hidden < view.games.len() {
            segmented(ui, "library-hidden", &mut state.hidden, &["Library", &format!("Hidden ({hidden})")]);
        }
    });
    ui.add_space(GAP);

    let query = games::name_key(&state.search);
    let wanted = |g: &&Game| {
        let launcher = state.launcher.is_none_or(|l| g.source == l || g.also.contains(&l));
        let drive = state.drive.as_ref().is_none_or(|d| g.drive == *d);
        g.hidden == (state.hidden == 1) && launcher && drive && (query.is_empty() || games::name_key(&g.name).contains(&query))
    };
    // the library keeps its games by name, so the same game's installs sit side by side
    let mut shown: Vec<(&Game, Option<Played>)> = view.games.iter().filter(wanted).map(|g| (g, history(&g.id))).collect();
    match state.sort {
        // games never played here come last, by name
        0 => shown.sort_by_key(|(_, p)| std::cmp::Reverse(p.map(|p| p.1))),
        2 => shown.sort_by_key(|(_, p)| std::cmp::Reverse(p.map(|p| p.0))),
        3 => shown.sort_by_key(|(g, _)| g.source),
        _ => {}
    }
    if state.hidden == 1 {
        ui.label(RichText::new("Hidden games stay out of the library and Cinder records no sessions for them. The sessions they already have are kept. To bring one back, open its options (the three dots) and choose Show in library.").font(regular(SMALL)).color(pal().text3));
        ui.add_space(ITEM_GAP);
    }
    if shown.is_empty() {
        card(ui, |ui| body(ui, "No game matches the search and filters."));
    }
    let width = ui.available_width();
    let cols = (((width + GAP) / (TILE_W + GAP)).floor() as usize).clamp(1, 12);
    let w = ((width - GAP * (cols as f32 - 1.0)) / cols as f32).floor();
    let h = (w * 1.5).round() + TEXT_H;
    let mut options = None;
    let starting = state.starting(ui.ctx());
    for line in shown.chunks(cols) {
        let (row, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
        for (n, (g, p)) in line.iter().enumerate() {
            let rect = Rect::from_min_size(pos2(row.left() + n as f32 * (w + GAP), row.top()), vec2(w, h));
            // a long library costs only its rows on screen
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let place = if view.twins.contains(&games::name_key(&g.name)) { g.drive.as_str() } else { "" };
            match tile(ui, &mut state.covers, rect, g, place, *p, recent, starting.as_ref() == Some(&g.id), now) {
                Some(Hit::Open) => out.open = Some(g.id.clone()),
                Some(Hit::Options) => options = Some(Edit { id: g.id.clone(), name: g.name.clone() }),
                Some(Hit::Play) => out.play = Some(g.id.clone()),
                None => {}
            }
        }
        ui.add_space(GAP);
    }
    looked(ui, &view.status);
    if options.is_some() {
        state.edit = options;
    }
    out
}

/// How wide a dialog is: its own width, or what the window has.
fn dialog_width(ui: &Ui, want: f32) -> f32 {
    want.min(ui.ctx().content_rect().width() - 96.0).max(200.0)
}

fn field(ui: &mut Ui, text: &mut String, hint: &str) -> egui::Response {
    ui.add(egui::TextEdit::singleline(text).hint_text(RichText::new(hint).color(pal().text3)).char_limit(1024).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 8)).font(regular(BODY)))
}

/// The "Add a game" dialog: a typed or pasted path, or a running program, as a new game or as part of one the
/// library has. The path is checked on a thread; the dialog stays until the answer is in, and closing it before
/// then (Cancel while it says "Checking…") adds nothing.
fn add_dialog(state: &mut LibraryUi, ui: &mut Ui, lib: &Lib, seen: &dyn Fn() -> Vec<Seen>, out: &mut Out) {
    let LibraryUi { add: slot, view, .. } = state;
    let Some(add) = slot else { return };
    // the list follows what's running while the dialog is open (asking is also what keeps the detector looking)
    if add.asked.is_none_or(|at| at.elapsed() >= RUNNING) {
        (add.running, add.asked) = (unknown(lib, seen()), Some(Instant::now()));
    }
    ui.ctx().request_repaint_after(RUNNING);
    match add.wait.as_ref().map(|rx| rx.try_recv()) {
        Some(Ok(Ok(id))) => {
            let name = games::lock(lib).get(&id).map(|g| g.name.clone()).unwrap_or_default();
            out.toast = Some((if add.to.is_some() { format!("That program now counts as “{name}”") } else { format!("Added “{name}” to the library") }, true));
            *slot = None;
            return;
        }
        Some(Ok(Err(why))) => (add.error, add.wait) = (Some(why), None),
        Some(Err(mpsc::TryRecvError::Disconnected)) => (add.error, add.wait) = (Some("That path couldn't be checked. Try again.".into()), None),
        Some(Err(mpsc::TryRecvError::Empty)) | None => {}
    }
    let resp = modal("library-add").show(ui.ctx(), |ui| {
        ui.set_width(dialog_width(ui, 460.0));
        ui.label(RichText::new("Add a game").font(semibold(TITLE)).color(pal().text));
        ui.add_space(4.0);
        let appimage = if cfg!(windows) { "" } else { " An AppImage counts on its own." };
        body(ui, &format!("Type or paste the game's folder, or the path of its program file. Every program in that folder then counts as the game.{appimage}"));
        ui.add_space(12.0);
        let path = field(ui, &mut add.path, if cfg!(windows) { r"D:\Games\Example Game" } else { "/home/alex/Games/Example Game" });
        let enter = path.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(4.0);
        ui.label(RichText::new("Or pick a program that's running now").font(medium(SMALL)).color(pal().text2));
        if add.running.is_empty() {
            ui.add(egui::Label::new(RichText::new("None found yet. Programs in system folders and the ones already in the library aren't listed.").font(regular(SMALL)).color(pal().text3)).wrap());
        } else {
            egui::ScrollArea::vertical().id_salt("library-running").max_height(132.0).auto_shrink([false, true]).show(ui, |ui| {
                for (name, exe) in &add.running {
                    let exe = exe.to_string_lossy();
                    if ui.selectable_label(add.path == exe, RichText::new(name).font(regular(BODY))).on_hover_text(exe.as_ref()).clicked() {
                        add.path = exe.into_owned();
                    }
                }
            });
        }
        ui.add_space(8.0);
        // a hidden game records nothing, so a program can't be added to one: they aren't offered
        let offered = || view.games.iter().filter(|g| !g.hidden);
        let chosen = add.to.as_ref().and_then(|id| offered().find(|g| g.id == *id));
        if chosen.is_none() {
            add.to = None;
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Add it as").font(regular(BODY)).color(pal().text2));
            let width = (ui.available_width() - 12.0).min(280.0);
            // two games of one name are told apart here as their tiles are: by launcher and drive
            let part = |g: &Game| match (view.twins.contains(&games::name_key(&g.name)), g.drive.is_empty()) {
                (false, _) => format!("Part of “{}”", g.name),
                (true, true) => format!("Part of “{}” ({})", g.name, g.launchers()),
                (true, false) => format!("Part of “{}” ({} · {})", g.name, g.launchers(), g.drive),
            };
            combo(ui, "library-add-to", width, &chosen.map_or("A new game".to_string(), part), |ui| {
                if ui.selectable_label(add.to.is_none(), "A new game").clicked() {
                    add.to = None;
                }
                for g in offered() {
                    if ui.selectable_label(add.to.as_ref() == Some(&g.id), part(g)).clicked() {
                        add.to = Some(g.id.clone());
                    }
                }
            });
        });
        if add.to.is_none() {
            ui.add_space(4.0);
            field(ui, &mut add.name, "Name (left empty: taken from the folder or the program)");
        }
        if let Some(why) = &add.error {
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(why).font(regular(BODY)).color(pal().crit)).wrap());
        }
        ui.add_space(16.0);
        let mut done = None;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let ready = add.wait.is_none() && !add.path.trim().is_empty();
            if ui.add_enabled_ui(ready, |ui| button(ui, None, if add.wait.is_some() { "Checking…" } else { "Add" }, Kind::Primary)).inner.clicked() || (enter && ready) {
                done = Some(true);
            }
            if button(ui, None, "Cancel", Kind::Secondary).clicked() {
                done = Some(false);
            }
        });
        done
    });
    if resp.inner == Some(true) {
        let (tx, rx) = mpsc::channel();
        let ctx = ui.ctx().clone();
        let open = Arc::downgrade(&add.open);
        let done = move |answer| {
            let _ = tx.send(answer);
            ctx.request_repaint();
        };
        games::add_while(lib, add.name.clone(), PathBuf::from(&add.path), add.to.clone(), move || open.strong_count() > 0, done);
        (add.wait, add.error) = (Some(rx), None);
    } else if resp.inner == Some(false) || resp.should_close() {
        *slot = None;
    }
}

/// One game's dialog: its name, where it is, what was tied to it, and the ways to hide it or take it out.
fn edit_dialog(state: &mut LibraryUi, ui: &mut Ui, lib: &Lib, out: &mut Out) {
    let LibraryUi { edit: slot, view, .. } = state;
    let Some(edit) = slot else { return };
    // a rescan can take the game away under the dialog
    let Some(g) = view.games.iter().find(|g| g.id == edit.id) else {
        *slot = None;
        return;
    };
    #[derive(PartialEq)]
    enum Do {
        Save,
        Hide,
        Remove,
        Untie(PathBuf),
        Close,
    }
    let resp = modal("library-edit").show(ui.ctx(), |ui| {
        ui.set_width(dialog_width(ui, 460.0));
        ui.add(egui::Label::new(RichText::new(&g.name).font(semibold(TITLE)).color(pal().text)).wrap());
        ui.add_space(10.0);
        let name = ui.add(egui::TextEdit::singleline(&mut edit.name).char_limit(100).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 8)).font(regular(BODY)));
        let enter = name.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if !g.manual {
            ui.label(RichText::new("Leave the name empty to go back to the launcher's.").font(regular(SMALL)).color(pal().text3));
        }
        ui.add_space(6.0);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            kv(ui, "Launcher", &g.launchers(), false);
            kv(ui, "Folder", &g.dir.to_string_lossy(), g.drive.is_empty() && g.exe.is_none());
            if !g.drive.is_empty() {
                kv(ui, "Drive", &g.drive, g.exe.is_none());
            }
            if let Some(exe) = &g.exe {
                kv(ui, "Program", &exe.strip_prefix(&g.dir).unwrap_or(exe).to_string_lossy(), true);
            }
        });
        let mut done = None;
        if !g.tied.is_empty() {
            ui.add_space(10.0);
            ui.label(RichText::new("Also counts as this game").font(medium(SMALL)).color(pal().text2));
            for path in &g.tied {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, None, "Stop counting", Kind::Secondary).on_hover_text("It stops counting as this game. No file is touched.").clicked() {
                            done = Some(Do::Untie(path.clone()));
                        }
                        // by name, as the Add dialog lists programs: the whole path is a hover away
                        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(RichText::new(name).font(regular(BODY)).color(pal().text)).truncate()).on_hover_text(path.to_string_lossy()));
                    });
                });
            }
        }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            let hide = if g.hidden { button(ui, Some(icon::EYE), "Show in library", Kind::Secondary) } else { button(ui, Some(icon::EYE_SLASH), "Hide", Kind::Secondary).on_hover_text("Keep it out of the library and stop recording its sessions. The sessions it already has are kept.") };
            if hide.clicked() {
                done = Some(Do::Hide);
            }
            if g.manual && button(ui, Some(icon::TRASH), "Remove", Kind::Secondary).on_hover_text("Take it out of the library. Its files aren't touched.").clicked() {
                done = Some(Do::Remove);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ready = !g.manual || !edit.name.trim().is_empty();
                if ui.add_enabled_ui(ready, |ui| button(ui, None, "Save", Kind::Primary)).inner.clicked() || (enter && ready) {
                    done = Some(Do::Save);
                }
                if button(ui, None, "Cancel", Kind::Secondary).clicked() {
                    done = Some(Do::Close);
                }
            });
        });
        done
    });
    let close = resp.should_close();
    let Some(action) = resp.inner.or(close.then_some(Do::Close)) else { return };
    let mut l = games::lock(lib);
    match action {
        Do::Save => l.rename(&g.id, &edit.name),
        Do::Hide => {
            l.hide(&g.id, !g.hidden);
            out.toast = Some((if g.hidden { format!("“{}” is back in the library", g.name) } else { format!("“{}” is hidden and no longer recorded. It's under Hidden, at the top of the library.", g.name) }, true));
        }
        Do::Remove => {
            l.remove(&g.id);
            out.toast = Some((format!("Removed “{}” from the library", g.name), true));
        }
        Do::Untie(path) => {
            l.untie(&path);
            out.toast = Some((format!("That program no longer counts as “{}”", g.name), true));
        }
        Do::Close => {}
    }
    *slot = None;
}

/// Made-up libraries for tests and screenshots, one per `phase`: 0 a library with covers and play history, 1 no
/// launcher found, 2 the first scan still running, 3 a launcher and the saved choices that couldn't be read, 4 the
/// "Add a game" dialog, 5 the hidden list, 6 one game's dialog (with a program tied to the game).
#[cfg(test)]
pub fn demo(app: &mut App, ctx: &egui::Context, phase: usize) {
    let status = |found: [usize; 2]| -> Vec<Status> { games::launchers().iter().enumerate().map(|(n, l)| Status { name: l.name, state: if found.get(n).is_some_and(|f| *f > 0) { State::Found } else { State::NotInstalled }, found: found.get(n).copied().unwrap_or(0) }).collect() };
    let (first, second) = if cfg!(windows) { (r"C:\Program Files (x86)\Steam\steamapps\common", r"D:\Games") } else { ("/home/alex/.local/share/Steam/steamapps/common", "/run/media/alex/Games") };
    // ids as the sessions fixture names its games ("example-racing-4"), so its sessions land on these tiles
    let slug = |name: &str| name.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    let game = |n: u32, name: &str, source: Source, root: &str| Game { id: slug(name), name: name.into(), source, dir: Path::new(root).join(name), steam_app: (source == Source::Steam).then_some(1234560 + n), art: (n % 4 != 3).then(|| PathBuf::from(format!("example-cover-{n}"))), ..Default::default() };
    let other = Source::Epic;
    let mut found = vec![
        game(0, "Example Racing 4", Source::Steam, first),
        game(1, "Example Quest II", Source::Steam, second),
        game(2, "Example Tactics", other, second),
        game(3, "Example Rogue", Source::Steam, first),
        game(4, "Example City Builder", Source::Steam, second),
        game(5, "Example Kart", other, second),
        game(6, "Example Quest", Source::Steam, first),
        game(7, "Example Farm & Friends: The Harvest Festival", Source::Steam, second),
        game(8, "Example Shooter", Source::Steam, second),
    ];
    // the same game installed twice, from two launchers, on two drives; and one two launchers share
    found.push(Game { id: "example-racing-4-epic".into(), dir: Path::new(second).join("Other").join("Example Racing 4"), ..game(9, "Example Racing 4", other, second) });
    found[4].also = vec![other];
    let mut lib = match phase {
        1 => games::demo(Vec::new(), status([0, 0])),
        2 => games::Library::default(),
        _ => games::demo(found, status([7, 3])),
    };
    let mut ui_state = LibraryUi::default();
    if phase != 1 && phase != 2 {
        lib.hide("example-shooter", true);
        lib.rename("example-kart", "Example Kart (with the family)");
        lib.tie(&Path::new(first).join("Example Kart Launcher"), "example-kart");
        for (id, secs, days) in [("example-racing-4", 412_000, 0), ("example-quest-ii", 95_400, 3), ("example-tactics", 5_400, 21), ("example-city-builder", 1_260, 190), ("example-kart", 40, 800)] {
            ui_state.fake_played.insert(id.into(), (secs, crate::tune::unix_now() - days * 86_400 - 1_800));
        }
        // covers painted here: no file is read
        for n in (0..10u32).filter(|n| n % 4 != 3) {
            let (w, h) = if n == 2 { (184, 86) } else { (120, 180) };
            let tint = [Color32::from_rgb(190, 70, 60), Color32::from_rgb(60, 120, 190), Color32::from_rgb(70, 160, 110), Color32::from_rgb(170, 130, 60), Color32::from_rgb(130, 90, 180)][n as usize % 5];
            let pixels = (0..w * h).map(|i| mix(tint, Color32::BLACK, (i / w) as f32 / h as f32 * 0.6)).collect();
            let img = ColorImage::new([w, h], pixels);
            let soft = games::art::blurred(&img);
            ui_state.covers.slots.insert(PathBuf::from(format!("example-cover-{n}")), Cover::Ready([img, soft].map(|img| ctx.load_texture("cover", img, egui::TextureOptions::LINEAR)), u64::MAX - 1));
        }
    }
    match phase {
        3 => {
            lib.status[0].state = State::Failed(format!("{} couldn't be read (Permission denied (os error 13))", Path::new(second).join("SteamLibrary").join("steamapps").join("appmanifest_1234560.acf").display()));
            lib.load_error = Some(format!("The games you added, renamed or hid couldn't be read (expected value at line 1 column 1), so the library starts without them. The old file was kept as {}.", Path::new(if cfg!(windows) { r"C:\Users\alex\AppData\Roaming\cinder" } else { "/home/alex/.config/cinder" }).join("games.bad.json").display()));
            lib.rev += 1;
        }
        4 => ui_state.add = Some(Add { path: Path::new(second).join("Example Space Sim").join(if cfg!(windows) { "spacesim.exe" } else { "spacesim" }).to_string_lossy().into_owned(), running: vec![("Example Space Sim".into(), Path::new(second).join("Example Space Sim").join("spacesim")), ("example-chat".into(), Path::new(first).join("example-chat"))], asked: Some(Instant::now() + Duration::from_secs(3600)), error: Some("There's no folder or file at that path.".into()), ..Default::default() }),
        5 => ui_state.hidden = 1,
        6 => ui_state.edit = Some(Edit { id: "example-kart".into(), name: "Example Kart (with the family)".into() }),
        _ => {}
    }
    *games::lock(&app.lib) = lib;
    app.library_ui = ui_state;
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Shape};
    use std::sync::Mutex;

    struct Drawn {
        texts: Vec<String>,
        /// Every text with where it was drawn.
        placed: Vec<(String, Rect)>,
        cards: Vec<Rect>,
        covers: Vec<Rect>,
        out: Out,
    }

    impl Drawn {
        fn has(&self, what: &str) -> bool {
            self.texts.iter().any(|t| t.contains(what))
        }

        fn at(&self, what: &str) -> Rect {
            self.placed.iter().find(|(t, _)| t == what).unwrap_or_else(|| panic!("{what:?} isn't drawn: {:?}", self.texts)).1
        }
    }

    /// "Now" for the page under test.
    const NOW: u64 = 1_800_000_000;

    fn history(id: &str) -> Option<Played> {
        match id {
            "steam:1" => Some((412_000, NOW - 1_800)),
            "steam:2" => Some((40, NOW - 3 * 86_400)),
            "epic:quest" => Some((5_400, NOW - 40 * 86_400)),
            _ => None,
        }
    }

    fn played_before(id: &str) -> Recent {
        Recent { last: (id == "steam:1").then_some([Some(142.4), Some(97.6), Some(88.2), None, Some(70.6), Some(81.2)]), fahrenheit: false, playing: id == "steam:2" }
    }

    #[test]
    fn a_game_under_the_pointer_shows_its_last_session_and_can_be_started() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let (mut state, lib): (_, Lib) = (LibraryUi::default(), Arc::new(Mutex::new(library())));
        games::lock(&lib).games.iter_mut().find(|g| g.id == "steam:1").unwrap().steam_app = Some(1);
        games::lock(&lib).games.iter_mut().find(|g| g.id == "steam:2").unwrap().steam_app = Some(2);
        let d = draw(&ctx, 1100.0, &mut state, &lib);
        assert!(!d.texts.contains(&"Play".into()) && !d.has("Last session"), "{:?}", d.texts);
        let tile = |d: &Drawn, launcher: &str| {
            let at = d.placed.iter().filter(|(t, _)| t == "Example Racing 4").map(|t| t.1).find(|r| d.placed.iter().any(|(t, l)| t.starts_with(launcher) && (l.left() - r.left()).abs() < 3.0 && l.top() > r.top() && l.top() < r.bottom() + 12.0));
            let at = at.unwrap_or_else(|| panic!("no {launcher} tile: {:?}", d.placed));
            *d.covers.iter().find(|c| (c.left() - at.left()).abs() < 6.0 && at.top() > c.bottom() && at.top() < c.bottom() + 30.0).unwrap()
        };
        let cover = tile(&d, "Steam");
        frame(&ctx, 1100.0, &mut state, &lib, vec![Event::PointerMoved(cover.center_top() + vec2(0.0, 30.0))]);
        let d = settle(&ctx, 1100.0, &mut state, &lib);
        for text in ["Last session", "Average FPS", "142", "1% low", "98", "GPU usage", "88%", "CPU usage", "—", "GPU temp", "71 °C", "CPU temp", "81 °C", "Play"] {
            assert!(cover.shrink(8.0).contains_rect(d.at(text)), "{text:?} at {:?} in {cover:?}", d.at(text));
        }
        assert!(d.at("Play").top() > d.at("CPU temp").bottom() && d.at("Play").top() > cover.bottom() - 10.0 - PLAY_H, "figures above, Play below");
        // the figures still open the game's history, the button starts it
        let d = click(&ctx, 1100.0, &mut state, &lib, cover.center_top() + vec2(0.0, 30.0));
        assert_eq!((d.out.open.as_deref(), d.out.play), (Some("steam:1"), None));
        let d = click(&ctx, 1100.0, &mut state, &lib, cover.center_bottom() - vec2(0.0, 25.0));
        assert_eq!((d.out.open, d.out.play.as_deref()), (None, Some("steam:1")));
        // pressed: it rests for a while, and a click there does nothing else
        state.started = Some(("steam:1".into(), Instant::now()));
        let d = click(&ctx, 1100.0, &mut state, &lib, cover.center_bottom() - vec2(0.0, 25.0));
        assert!(d.has("Starting…") && d.out.play.is_none() && d.out.open.is_none() && !d.texts.contains(&"Play".into()), "{:?}", d.texts);
        // one Cinder can't start says so, and one never played has no figures
        let cover = tile(&d, "Epic");
        frame(&ctx, 1100.0, &mut state, &lib, vec![Event::PointerMoved(cover.center())]);
        let d = settle(&ctx, 1100.0, &mut state, &lib);
        assert!(d.has("No sessions yet") && d.has("doesn't know how to start") && !d.has("Last session"), "{:?}", d.texts);
        // running already
        let name = d.at("Example Tactics");
        frame(&ctx, 1100.0, &mut state, &lib, vec![Event::PointerMoved(name.center())]);
        let d = settle(&ctx, 1100.0, &mut state, &lib);
        assert!(d.has("Playing") && !d.texts.contains(&"Play".into()), "{:?}", d.texts);
    }

    #[test]
    fn play_is_reached_with_the_keyboard() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let (mut state, lib): (_, Lib) = (LibraryUi::default(), Arc::new(Mutex::new(library())));
        games::lock(&lib).games.iter_mut().for_each(|g| g.start = crate::games::start::legendary("Example"));
        draw(&ctx, 1100.0, &mut state, &lib);
        let key = |key, shift| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers { shift, ..Default::default() } };
        let mut press = |k, shift| {
            frame(&ctx, 1100.0, &mut state, &lib, vec![key(k, shift)]).out.play.or(frame(&ctx, 1100.0, &mut state, &lib, Vec::new()).out.play)
        };
        // Tab through the page, trying Enter's stand-in (Space) only where Play has the focus
        let at_play = |ctx: &egui::Context| ctx.memory(|m| m.focused()).is_some_and(|id| ctx.read_response(id).is_some_and(|r| (r.rect.height() - PLAY_H).abs() < 0.5 && r.rect.width() > 100.0));
        let mut met = 0;
        for _ in 0..40 {
            press(egui::Key::Tab, false);
            met += at_play(&ctx) as u32;
        }
        assert!(met >= 3, "{met}: Play of each game is on the way");
        while !at_play(&ctx) {
            press(egui::Key::Tab, true);
            met += 1;
            assert!(met < 100, "backwards too");
        }
        assert!(press(egui::Key::Space, false).is_some());
    }

    /// Two drives' folders as this system writes them, and what the page calls each drive.
    const DRIVES: [(&str, &str); 2] = if cfg!(windows) { [(r"D:\games", "D:"), (r"C:\Users\alex", "C:")] } else { [("/games", "/"), ("/home/alex", "/home")] };

    fn on(drive: usize, rest: &[&str]) -> PathBuf {
        rest.iter().fold(PathBuf::from(DRIVES[drive].0), |p, part| p.join(part))
    }

    fn running() -> Vec<Seen> {
        vec![
            Seen { pid: 4, name: "example-chat".into(), exe: Some(on(0, &["example-chat", "chat"])) },
            Seen { pid: 5, name: "example-chat".into(), exe: Some(on(0, &["example-chat", "chat"])) },
            Seen { pid: 6, name: "Example Racing 4".into(), exe: Some(on(0, &["steam", "Example Racing 4", "racing"])) },
            Seen { pid: 7, name: "kernel-thing".into(), exe: None },
            Seen { pid: 8, name: "Example Space Sim".into(), exe: Some(on(0, &["Example Space Sim", "spacesim"])) },
            Seen { pid: 9, name: "Example Kart".into(), exe: Some(on(0, &["xbox", "Example Kart", "kart"])) },
        ]
    }

    /// One frame of the page at `width`, with these input events.
    fn frame(ctx: &egui::Context, width: f32, state: &mut LibraryUi, lib: &Lib, events: Vec<Event>) -> Drawn {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 4000.0))), events, ..Default::default() };
        let mut result = Out::default();
        let mut out = ctx.run_ui(input, |ui| result = page(state, ui, lib, &history, &played_before, &running, NOW));
        // dropping an output with its font upload unapplied asserts in debug builds
        out.textures_delta.clear();
        let mut drawn = Drawn { texts: Vec::new(), placed: Vec::new(), cards: Vec::new(), covers: Vec::new(), out: result };
        for s in &out.shapes {
            match &s.shape {
                Shape::Text(t) if !t.galley.text().trim().is_empty() => {
                    drawn.texts.push(t.galley.text().to_string());
                    drawn.placed.push((t.galley.text().to_string(), t.visual_bounding_rect()));
                }
                Shape::Rect(r) if r.fill == pal().card => drawn.cards.push(r.rect),
                Shape::Rect(r) if r.fill == pal().raised && r.rect.height() > 100.0 => drawn.covers.push(r.rect),
                _ => {}
            }
        }
        drawn
    }

    /// The page as it settles: drawn twice, and every word inside its card or its tile, and inside the window.
    fn draw(ctx: &egui::Context, width: f32, state: &mut LibraryUi, lib: &Lib) -> Drawn {
        frame(ctx, width, state, lib, Vec::new());
        let drawn = frame(ctx, width, state, lib, Vec::new());
        for (text, r) in &drawn.placed {
            // a typed path longer than its field is cut off by the field, which the text's own bounds don't show
            if state.add.as_ref().is_some_and(|a| a.path == *text) {
                continue;
            }
            assert!(r.left() >= 0.0 && r.right() <= width, "at {width}: {text:?} at {r:?} leaves the window");
            if let Some(card) = drawn.cards.iter().find(|c| c.contains(r.center())) {
                assert!(card.shrink(PAD - 2.0).contains_rect(*r), "at {width}: {text:?} at {r:?} leaves its card {card:?}");
            }
            let tile = drawn.covers.iter().map(|c| Rect::from_min_max(c.min, pos2(c.right(), c.bottom() + TEXT_H))).find(|t| t.contains(r.center()));
            if let Some(tile) = tile {
                assert!(tile.expand(1.0).contains_rect(*r), "at {width}: {text:?} at {r:?} leaves its tile {tile:?}");
            }
        }
        drawn
    }

    /// The page once what moves has come to rest.
    fn settle(ctx: &egui::Context, width: f32, state: &mut LibraryUi, lib: &Lib) -> Drawn {
        (0..40).map(|_| frame(ctx, width, state, lib, Vec::new())).last().unwrap()
    }

    /// A click at `at`: the pointer goes there, presses, and lets go.
    fn click(ctx: &egui::Context, width: f32, state: &mut LibraryUi, lib: &Lib, at: Pos2) -> Drawn {
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(ctx, width, state, lib, vec![Event::PointerMoved(at)]);
        frame(ctx, width, state, lib, vec![button(true)]);
        frame(ctx, width, state, lib, vec![button(false)])
    }

    fn found(names: &[(&'static str, State, usize)]) -> Vec<Status> {
        names.iter().map(|(name, state, found)| Status { name, state: state.clone(), found: *found }).collect()
    }

    fn game(id: &str, name: &str, source: Source, dir: PathBuf) -> Game {
        Game { id: id.into(), name: name.into(), source, dir, ..Default::default() }
    }

    fn library() -> games::Library {
        let mut lib = games::demo(
            vec![
                game("steam:1", "Example Racing 4", Source::Steam, on(0, &["steam", "Example Racing 4"])),
                game("steam:2", "Example Tactics", Source::Steam, on(1, &["steam", "Example Tactics"])),
                game("steam:3", "Example Rogue with a name far too long for any tile to show whole", Source::Steam, on(0, &["steam", "Example Rogue"])),
                Game { also: vec![Source::Gog], ..game("epic:quest", "Example Quest", Source::Epic, on(0, &["epic", "Example Quest"])) },
                game("epic:racing", "Example Racing 4", Source::Epic, on(1, &["epic", "Example Racing 4"])),
                game("xbox:kart", "Example Kart", Source::Xbox, on(0, &["xbox", "Example Kart"])),
            ],
            found(&[("Steam", State::Found, 3), ("Heroic", State::Found, 2), ("Legendary", State::NotInstalled, 0)]),
        );
        lib.hide("xbox:kart", true);
        lib
    }

    #[test]
    fn words_for_time() {
        for (secs, want) in [(0, "under a minute"), (59, "under a minute"), (60, "1 min"), (3_599, "59 min"), (3_600, "1 h"), (11_100, "3 h 5 min"), (359_940, "99 h 59 min"), (360_060, "100 h"), (412_000, "114 h")] {
            assert_eq!(span(secs), want, "{secs}");
        }
        for (ago, want) in [(0, "less than an hour ago"), (3_599, "less than an hour ago"), (3_600, "1 hour ago"), (86_399, "23 hours ago"), (86_400, "1 day ago"), (13 * 86_400, "13 days ago"), (14 * 86_400, "2 weeks ago"), (59 * 86_400, "8 weeks ago"), (60 * 86_400, "2 months ago"), (729 * 86_400, "24 months ago"), (730 * 86_400, "2 years ago")] {
            assert_eq!(since(NOW, NOW - ago), want, "{ago}");
        }
        assert_eq!(since(5, 9), "less than an hour ago", "a clock set back");
        assert_eq!(since(NOW, NOW + 86_400), "at an unknown time", "played while the clock ran a day ahead");
        assert_eq!((list(&[]), list(&["A"]), list(&["A", "B"]), list(&["A", "B", "C"])), (String::new(), "A".into(), "A and B".into(), "A, B and C".into()));
        assert_eq!((count(1), count(0), count(12)), ("1 game".into(), "0 games".into(), "12 games".into()));
    }

    #[test]
    fn the_page_says_what_it_is_waiting_for_and_what_it_looked_for() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        for width in [1100.0, 600.0] {
            // before the first scan ends: looking, not "no games"
            let (mut state, lib) = (LibraryUi::default(), Lib::default());
            let d = draw(&ctx, width, &mut state, &lib);
            assert!(d.has("Looking for games") && !d.has("No games found") && !d.has("Where Cinder looked"), "{width}: {:?}", d.texts);

            // no launcher on this PC: each one looked for is named, with the way to add a game
            let lib: Lib = Arc::new(Mutex::new(games::demo(Vec::new(), found(&[("Steam", State::NotInstalled, 0), ("Heroic", State::NotInstalled, 0), ("Legendary", State::NotInstalled, 0)]))));
            let mut state = LibraryUi::default();
            let d = draw(&ctx, width, &mut state, &lib);
            assert!(d.has("No games found") && d.has("Cinder looked for Steam, Heroic and Legendary and found none of them on this PC.") && d.has("Add game"), "{width}: {:?}", d.texts);
            assert!(d.has("Where Cinder looked") && d.texts.iter().filter(|t| *t == "Not found on this PC").count() == 3 && d.has("Cinder doesn't read"), "{width}: {:?}", d.texts);
            assert!(!d.has("Search games") && !d.has("Sort:"), "nothing to search");
            // its button opens the dialog, with the running programs the library doesn't know
            click(&ctx, width, &mut state, &lib, d.at("Add game").center());
            let d = draw(&ctx, width, &mut state, &lib);
            assert!(state.add.as_ref().is_some_and(|a| a.running.len() == 4) && d.has("Add a game"), "{:?}", d.texts);
            state.add = None;

            // a launcher that's there with nothing installed is told from one that isn't there
            let lib: Lib = Arc::new(Mutex::new(games::demo(Vec::new(), found(&[("Steam", State::Found, 0), ("Heroic", State::NotInstalled, 0)]))));
            // (one library per window in the app: a new one here needs a new page)
            let d = draw(&ctx, width, &mut LibraryUi::default(), &lib);
            assert!(d.has("Cinder found Steam on this PC, but found no installed game it can read. It also looked for Heroic.") && !d.has("No games installed"), "{width}: {:?}", d.texts);
            // a system Cinder reads no launcher on
            let lib: Lib = Arc::new(Mutex::new(games::demo(Vec::new(), Vec::new())));
            let d = draw(&ctx, width, &mut LibraryUi::default(), &lib);
            assert!(d.has("No games found") && d.texts.iter().filter(|t| t.contains("Cinder doesn't read any game launcher on this system.")).count() == 2, "{width}: {:?}", d.texts);

            // what couldn't be read is said per launcher, and the rest is still listed
            let mut broken = library();
            broken.status[1].state = State::Failed("/home/alex/.config/heroic/gog_store/installed.json couldn't be read (Permission denied (os error 13))".into());
            broken.status[1].found = 2;
            broken.load_error = Some("The games you added, renamed or hid couldn't be read (expected value at line 1 column 1), so the library starts without them. The old file was kept as /home/alex/.config/cinder/games.bad.json.".into());
            broken.rev += 1;
            let lib: Lib = Arc::new(Mutex::new(broken));
            let d = draw(&ctx, width, &mut LibraryUi::default(), &lib);
            assert!(d.has("Heroic: /home/alex/.config/heroic/gog_store/installed.json couldn't be read (Permission denied (os error 13)). The games that could be read are listed."), "{width}: {:?}", d.texts);
            assert!(d.has("games.bad.json") && d.has("2 games, some files couldn't be read") && d.has("3 games") && d.has("Example Tactics"), "{width}: {:?}", d.texts);
        }
    }

    #[test]
    fn the_library_is_a_grid_that_searches_sorts_and_filters() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        for width in [1100.0, 600.0] {
            let (mut state, lib): (_, Lib) = (LibraryUi::default(), Arc::new(Mutex::new(library())));
            let d = draw(&ctx, width, &mut state, &lib);
            // every game that isn't hidden has a tile; tiles fill rows, as many as fit
            assert_eq!(d.covers.len(), 5, "{width}: {:?}", d.texts);
            let per_row = d.covers.iter().filter(|c| c.top() == d.covers[0].top()).count();
            assert_eq!(per_row, if width >= 1100.0 { 5 } else { 3 }, "{width}");
            assert!(d.covers.iter().all(|c| c.width() >= TILE_W && (c.height() - c.width() * 1.5).abs() < 1.0), "{width}: {:?}", d.covers);
            assert!(d.has("Search games") && d.has("Sort: Last played") && d.has("All launchers") && d.has("All drives") && d.has("Hidden (1)"), "{width}: {:?}", d.texts);
            assert!(!d.has("Example Kart"), "a hidden game is out of the library");
            // a game two launchers share names both; one installed twice says where each install is
            assert!(d.has("Epic Games + GOG") && d.has(&format!("Steam · {}", DRIVES[0].1)) && d.has(&format!("Epic Games · {}", DRIVES[1].1)), "{width}: {:?}", d.texts);
            // history where there is some, and no line at all where there's none: never a zero
            assert!(d.has("114 h · less than an hour ago") && d.has("under a minute · 3 days ago") && d.has("1 h 30 min · 5 weeks ago"), "{width}: {:?}", d.texts);
            assert!(d.texts.iter().filter(|t| t.contains(" ago")).count() == 3 && !d.has("ever"), "{width}: {:?}", d.texts);
            // with no cover, the tile itself carries the name (a long one whole there, and cut to a line under it)
            assert_eq!(d.texts.iter().filter(|t| *t == "Example Tactics").count(), 2);

            // by name, the two installs of one game sit side by side
            state.sort = 1;
            let d = draw(&ctx, width, &mut state, &lib);
            let order = |d: &Drawn| -> Vec<String> { d.covers.iter().map(|c| d.placed.iter().find(|(_, r)| c.contains(r.center())).unwrap().0.clone()).collect() };
            assert_eq!(order(&d)[..4], ["Example Quest", "Example Racing 4", "Example Racing 4", "Example Rogue with a name far too long for any tile to show whole"]);
            // the most played and the last played first; games never played here last, by name
            state.sort = 2;
            assert_eq!(order(&draw(&ctx, width, &mut state, &lib))[..4], ["Example Racing 4", "Example Quest", "Example Tactics", "Example Racing 4"]);
            state.sort = 0;
            let d = draw(&ctx, width, &mut state, &lib);
            assert!(d.has("Sort: Last played"));
            assert_eq!(order(&d)[..3], ["Example Racing 4", "Example Tactics", "Example Quest"]);
            state.sort = 3;
            assert_eq!(order(&draw(&ctx, width, &mut state, &lib))[3], "Example Quest", "Steam's games, then Epic's");
            state.sort = 0;

            // search ignores case and punctuation; the launcher filter counts a shared install for both launchers
            state.search = "  QUEST ".into();
            assert_eq!(order(&draw(&ctx, width, &mut state, &lib)), ["Example Quest"]);
            state.search = "nothing like this".into();
            let d = draw(&ctx, width, &mut state, &lib);
            assert!(d.covers.is_empty() && d.has("No game matches the search and filters.") && d.has("Where Cinder looked"), "{width}: {:?}", d.texts);
            state.search.clear();
            state.launcher = Some(Source::Gog);
            let d = draw(&ctx, width, &mut state, &lib);
            assert!(d.has("GOG") && order(&d) == ["Example Quest"], "{width}: {:?}", d.texts);
            (state.launcher, state.drive) = (Some(Source::Steam), Some(DRIVES[1].1.into()));
            assert_eq!(order(&draw(&ctx, width, &mut state, &lib)), ["Example Tactics"]);
            // a choice that names nothing any more is let go
            (state.launcher, state.drive) = (Some(Source::Manual), Some("/mnt/gone".into()));
            assert_eq!(draw(&ctx, width, &mut state, &lib).covers.len(), 5);
            assert_eq!((state.launcher, state.drive.clone()), (None, None));

            // the hidden list holds what was hidden, and says what hiding means
            state.hidden = 1;
            let d = draw(&ctx, width, &mut state, &lib);
            assert!(order(&d) == ["Example Kart"] && d.has("Xbox app") && d.has("Cinder records no sessions for them"), "{width}: {:?}", d.texts);
            // brought back: the list is gone, and so is the choice of it
            games::lock(&lib).hide("xbox:kart", false);
            let d = draw(&ctx, width, &mut state, &lib);
            assert!(state.hidden == 0 && d.covers.len() == 6 && !d.has("Hidden ("), "{width}: {:?}", d.texts);
        }
    }

    #[test]
    fn a_click_opens_a_game_and_its_options() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let (mut state, lib): (_, Lib) = (LibraryUi::default(), Arc::new(Mutex::new(library())));
        let d = draw(&ctx, 1100.0, &mut state, &lib);
        // the tile opens the game's history
        let tactics = *d.covers.iter().find(|c| c.contains(d.at("Example Tactics").center())).unwrap();
        let d = click(&ctx, 1100.0, &mut state, &lib, tactics.center());
        assert_eq!((d.out.open.as_deref(), state.edit.is_some()), (Some("steam:2"), false));
        // its options button opens its dialog, and not the game
        let dots = pos2(tactics.right() - 13.0, tactics.bottom() + 18.0);
        let d = click(&ctx, 1100.0, &mut state, &lib, dots);
        assert_eq!((d.out.open.as_deref(), state.edit.as_ref().map(|e| e.id.as_str())), (None, Some("steam:2")));
        for width in [1100.0, 600.0] {
            let d = draw(&ctx, width, &mut state, &lib);
            assert!(d.has("Launcher") && d.has("Folder") && d.has("Drive") && d.has("Hide") && d.has("Save") && d.has("Cancel") && d.has("Leave the name empty"), "{width}: {:?}", d.texts);
            assert!(!d.has("Remove"), "a launcher's game can be hidden, not removed");
        }
        // hiding through the dialog: the game leaves the grid, and the page says where it went
        let d = draw(&ctx, 1100.0, &mut state, &lib);
        let d = click(&ctx, 1100.0, &mut state, &lib, d.at("Hide").center());
        assert!(d.out.toast.as_ref().is_some_and(|(t, ok)| *ok && t.contains("“Example Tactics” is hidden and no longer recorded")), "{:?}", d.out.toast);
        assert!(state.edit.is_none() && games::lock(&lib).get("steam:2").unwrap().hidden);
        assert!(draw(&ctx, 1100.0, &mut state, &lib).has("Hidden (2)"));

        // a game added by hand can be renamed and removed; a rescan that takes a game away closes its dialog
        let manual = Game { manual: true, ..game("manual:1", "Example Space Sim", Source::Manual, on(0, &["Example Space Sim"])) };
        games::lock(&lib).games.push(manual);
        games::lock(&lib).rev += 1;
        state.edit = Some(Edit { id: "manual:1".into(), name: "Example Space Sim".into() });
        let d = draw(&ctx, 1100.0, &mut state, &lib);
        assert!(d.has("Remove") && d.has("Added by you") && !d.has("Leave the name empty"), "{:?}", d.texts);
        games::lock(&lib).rename("steam:1", "Example Racing 4"); // rebuilds from what the scans found
        draw(&ctx, 1100.0, &mut state, &lib);
        assert!(state.edit.is_none());
    }

    #[test]
    fn a_game_is_added_through_the_dialog() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let root = games::tests::scratch("page-add");
        games::tests::put(&root.join("Example Space Sim").join("spacesim"), "");
        let (mut state, lib): (_, Lib) = (LibraryUi::default(), Arc::new(Mutex::new(library())));
        state.add = Some(Add::default());
        // the programs the library already knows (a hidden game's too), and those without a path, aren't offered; one
        // program is listed once
        draw(&ctx, 1100.0, &mut state, &lib);
        assert_eq!(state.add.as_ref().unwrap().running.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Example Space Sim", "example-chat"]);
        for width in [1100.0, 600.0] {
            let d = draw(&ctx, width, &mut state, &lib);
            assert!(d.has("Add a game") && d.has("Or pick a program that's running now") && d.has("example-chat") && d.has("A new game") && d.has("Name (left empty: taken from the folder or the program)") && d.has("Cancel"), "{width}: {:?}", d.texts);
            assert_eq!(d.has("An AppImage counts on its own."), !cfg!(windows), "{width}: {:?}", d.texts);
        }
        // a path that isn't there: the dialog stays and says so
        let d = draw(&ctx, 1100.0, &mut state, &lib);
        let answer = |state: &mut LibraryUi, lib: &Lib| {
            for _ in 0..500 {
                let d = frame(&ctx, 1100.0, state, lib, Vec::new());
                if state.add.as_ref().is_none_or(|a| a.wait.is_none()) {
                    return d;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the check never answered");
        };
        state.add.as_mut().unwrap().path = root.join("nowhere").to_string_lossy().into_owned();
        click(&ctx, 1100.0, &mut state, &lib, d.at("Add").center());
        assert!(state.add.as_ref().is_some_and(|a| a.wait.is_some()), "the check runs on its thread, not in the frame");
        answer(&mut state, &lib);
        let d = draw(&ctx, 1100.0, &mut state, &lib);
        assert!(d.has("There's no folder or file at that path.") && d.has("Add a game"), "{:?}", d.texts);
        // one that is: added, named after its folder, said, and the dialog closes
        state.add.as_mut().unwrap().path = root.join("Example Space Sim").to_string_lossy().into_owned();
        click(&ctx, 1100.0, &mut state, &lib, d.at("Add").center());
        let d = answer(&mut state, &lib);
        assert_eq!(d.out.toast, Some(("Added “Example Space Sim” to the library".into(), true)));
        assert!(state.add.is_none() && draw(&ctx, 1100.0, &mut state, &lib).has("Added by you"));
        // tied to a game the library has: the program then counts as that game
        games::tests::put(&root.join("launcher").join("start"), "");
        state.add = Some(Add { path: root.join("launcher").join("start").to_string_lossy().into_owned(), to: Some("steam:2".into()), ..Default::default() });
        let d = draw(&ctx, 1100.0, &mut state, &lib);
        assert!(d.texts.iter().any(|t| t == "Part of “Example Tactics”") && !d.has("Name (left empty") && d.has("example-chat"), "{:?}", d.texts);
        // one of two games that share a name says which it is
        state.add.as_mut().unwrap().to = Some("epic:racing".into());
        let twin = draw(&ctx, 1100.0, &mut state, &lib);
        assert!(twin.has("Part of “Example Racing 4” (Epic Games"), "{:?}", twin.texts);
        // a hidden game records nothing: it isn't in the list, and can't be what the program is added to
        let at = twin.placed.iter().find(|(t, _)| t.starts_with("Part of “Example Racing 4” (Epic Games")).unwrap().1.center();
        click(&ctx, 1100.0, &mut state, &lib, at);
        let list = frame(&ctx, 1100.0, &mut state, &lib, Vec::new());
        assert!(list.has("Part of “Example Quest”") && !list.has("Example Kart"), "{:?}", list.texts);
        click(&ctx, 1100.0, &mut state, &lib, list.at("A new game").center());
        assert!(state.add.as_ref().unwrap().to.is_none() && !frame(&ctx, 1100.0, &mut state, &lib, Vec::new()).has("Part of “Example Quest”"), "picked, and the list is closed again");
        state.add.as_mut().unwrap().to = Some("xbox:kart".into());
        let hidden = draw(&ctx, 1100.0, &mut state, &lib);
        assert!(state.add.as_ref().unwrap().to.is_none() && hidden.has("A new game") && hidden.has("Name (left empty") && !hidden.has("Example Kart"), "{:?}", hidden.texts);
        state.add.as_mut().unwrap().to = Some("steam:2".into());
        click(&ctx, 1100.0, &mut state, &lib, d.at("Add").center());
        assert_eq!(answer(&mut state, &lib).out.toast, Some(("That program now counts as “Example Tactics”".into(), true)));
        let tied = games::canonical(&root.join("launcher"));
        assert_eq!(games::lock(&lib).by_path(&tied.join("start")).map(|g| g.id.clone()).as_deref(), Some("steam:2"));
        // the game's dialog lists what was tied to it, and unties it: for a launcher's game too
        state.edit = Some(Edit { id: "steam:2".into(), name: "Example Tactics".into() });
        for width in [1100.0, 600.0] {
            let d = draw(&ctx, width, &mut state, &lib);
            assert!(d.has("Also counts as this game") && d.texts.iter().any(|t| t == "launcher") && d.has("Stop counting"), "{width}: {:?}", d.texts);
        }
        let d = draw(&ctx, 1100.0, &mut state, &lib);
        let d = click(&ctx, 1100.0, &mut state, &lib, d.at("Stop counting").center());
        assert_eq!(d.out.toast, Some(("That program no longer counts as “Example Tactics”".into(), true)));
        assert!(state.edit.is_none() && games::lock(&lib).by_path(&tied.join("start")).is_none());
        state.edit = Some(Edit { id: "steam:2".into(), name: "Example Tactics".into() });
        assert!(!draw(&ctx, 1100.0, &mut state, &lib).has("Also counts as this game"), "nothing tied, nothing listed");
        state.edit = None;
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn covers_are_decoded_off_the_window_and_bounded() {
        use image::{ExtendedColorType, ImageEncoder};
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let root = games::tests::scratch("page-covers");
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png).write_image(&[60u8, 120, 190].repeat(60 * 90), 60, 90, ExtendedColorType::Rgb8).unwrap();
        games::tests::put(&root.join("cover.png"), &png);
        games::tests::put(&root.join("broken.jpg"), "not a picture");
        let with = |id: &str, name: &str, art: &str| Game { art: Some(root.join(art)), ..game(id, name, Source::Steam, on(0, &[name])) };
        let lib: Lib = Arc::new(Mutex::new(games::demo(vec![with("steam:1", "Example Racing 4", "cover.png"), with("steam:2", "Example Tactics", "broken.jpg"), with("steam:3", "Example Rogue", "missing.jpg")], found(&[("Steam", State::Found, 3)]))));
        let mut state = LibraryUi::default();
        // the first frame only asks: the tile shows the name until the picture is in
        let d = frame(&ctx, 1100.0, &mut state, &lib, Vec::new());
        assert_eq!(d.texts.iter().filter(|t| *t == "Example Racing 4").count(), 2);
        for _ in 0..500 {
            frame(&ctx, 1100.0, &mut state, &lib, Vec::new());
            if !state.covers.slots.values().any(|c| matches!(c, Cover::Loading)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let kind = |state: &LibraryUi, art: &str| match state.covers.slots.get(&root.join(art)) {
            Some(Cover::Ready(texture, _)) => format!("ready {:?}", texture[0].resolution()),
            Some(Cover::Failed) => "failed".into(),
            Some(Cover::Loading) => "loading".into(),
            None => "none".into(),
        };
        assert_eq!((kind(&state, "cover.png"), kind(&state, "broken.jpg"), kind(&state, "missing.jpg")), ("ready [60, 90]".into(), "failed".into(), "failed".into()));
        // the cover takes the name's place on the tile; a file that's no picture leaves the name there, silently
        let d = draw(&ctx, 1100.0, &mut state, &lib);
        assert_eq!((d.texts.iter().filter(|t| *t == "Example Racing 4").count(), d.texts.iter().filter(|t| *t == "Example Tactics").count()), (1, 2));
        assert!(!d.has("couldn't") && !d.has("failed"), "{:?}", d.texts);
        // a rescan gives a cover that failed another try
        games::lock(&lib).rename("steam:3", "Example Rogue II");
        frame(&ctx, 1100.0, &mut state, &lib, Vec::new());
        assert_ne!(kind(&state, "missing.jpg"), "failed");

        // more covers than the cache holds: the ones drawn longest ago go, never one drawn this frame
        let mut covers = Covers::default();
        let texture = |n: usize| ctx.load_texture("cover", ColorImage::new([2, 3], vec![Color32::from_gray(n as u8); 6]), egui::TextureOptions::LINEAR);
        let now = ctx.cumulative_frame_nr();
        for n in 0..MAX_COVERS + 10 {
            covers.slots.insert(PathBuf::from(format!("{n}")), Cover::Ready([texture(n), texture(n)], if n < 20 { now } else { 0 }));
        }
        covers.collect(&ctx);
        assert_eq!(covers.slots.len(), MAX_COVERS);
        assert!((0..20).all(|n| covers.slots.contains_key(Path::new(&n.to_string()))));
        // all of them on screen: none is dropped under the page
        for cover in covers.slots.values_mut() {
            *cover = Cover::Ready([texture(0), texture(0)], now);
        }
        covers.slots.insert("one more".into(), Cover::Ready([texture(1), texture(1)], now));
        covers.collect(&ctx);
        assert_eq!(covers.slots.len(), MAX_COVERS + 1);
        // only a few are decoded at once: the rest wait their turn
        let mut covers = Covers::default();
        for n in 0..MAX_DECODING {
            covers.slots.insert(PathBuf::from(format!("{n}")), Cover::Loading);
        }
        assert!(covers.get(&ctx, &root.join("cover.png"), false).is_none() && covers.slots.len() == MAX_DECODING);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn play_time_is_added_up_from_the_sessions() {
        let mut data = Shared::default();
        assert!(super::history(&data).is_empty(), "no session, no play time: never a zero");
        crate::sessions::demo(&mut data);
        let played = super::history(&data);
        // four finished sessions and the one in progress; three finished ones
        assert_eq!(played["example-racing-4"], ((95 + 61 + 124 + 77 + 40) * 60, data.sessions.open[0].s.end));
        assert_eq!(played["example-quest-ii"].0, (142 + 33 + 48) * 60);
        assert!(played["example-quest-ii"].1 < played["example-racing-4"].1 && played.len() == 2);
    }

    #[test]
    fn the_fixture_draws_every_state_through_the_app() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let texts = |app: &mut App, phase: usize| {
            demo(app, &ctx, phase);
            let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 4000.0))), ..Default::default() };
            let mut data = Shared::default();
            ctx.run_ui(input(), |ui| show(app, ui, &mut data)).textures_delta.clear();
            let mut out = ctx.run_ui(input(), |ui| show(app, ui, &mut data));
            out.textures_delta.clear();
            ctx.run_ui(input(), |ui| header_actions(app, ui, &mut data)).textures_delta.clear();
            out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>()
        };
        let has = |t: &[String], what: &str| t.iter().any(|t| t.contains(what));
        let t = texts(&mut app, 0);
        assert!(has(&t, "Example Racing 4") && has(&t, "114 h · less than an hour ago") && has(&t, "Example Kart (with the family)") && has(&t, "Hidden (1)") && has(&t, "Steam + "), "{t:?}");
        // the one game without history shows none
        assert_eq!(t.iter().filter(|t| t.contains(" ago")).count(), 5, "{t:?}");
        assert!(has(&texts(&mut app, 1), "No games found"));
        assert!(has(&texts(&mut app, 2), "Looking for games"));
        let t = texts(&mut app, 3);
        assert!(has(&t, "Permission denied") && has(&t, "games.bad.json") && has(&t, "Example Racing 4"), "{t:?}");
        let t = texts(&mut app, 4);
        assert!(has(&t, "Add a game") && has(&t, "There's no folder or file at that path.") && has(&t, "example-chat"), "{t:?}");
        // with nothing running that the library doesn't know, the dialog says what it leaves out
        let empty = |app: &mut App| {
            let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 4000.0))), ..Default::default() };
            app.library_ui.add = Some(Add::default());
            ctx.run_ui(input(), |ui| show(app, ui, &mut Shared::default())).textures_delta.clear();
            let mut out = ctx.run_ui(input(), |ui| show(app, ui, &mut Shared::default()));
            out.textures_delta.clear();
            out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text().starts_with("None found yet.")))
        };
        assert!(empty(&mut app));
        let t = texts(&mut app, 5);
        assert!(has(&t, "Example Shooter") && !has(&t, "Example Tactics"), "{t:?}");
        let t = texts(&mut app, 6);
        assert!(has(&t, "Launcher") && !has(&t, "Show in library") && has(&t, "Hide") && has(&t, "Also counts as this game") && has(&t, "Example Kart Launcher"), "{t:?}");
        assert!(app.games.open.is_none());
    }
}
