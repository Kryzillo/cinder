//! Windows' in-game overlay. MangoHud draws Linux's; Windows has nothing like it, so Cinder draws the same layout
//! itself: egui lays it out and tessellates it without a window, a small software rasterizer turns that into a
//! picture, and a click-through window above everything else shows it.
//!
//! Nothing is injected into the game, so anti-cheat has nothing to object to. The price: a game in exclusive
//! fullscreen covers the overlay (borderless and windowed games don't), and FPS and frame times come from Windows'
//! event trace (src/fps.rs), which needs a one-time permission.

use crate::fps::Frames;
use crate::overlay::Overlay;
use crate::sampler::Shared;
use egui::epaint::{Primitive, Vertex};
use egui::{Color32, FontProvider, Pos2, Rect, Vec2};

/// What the overlay window shows: the Game overlay page's layout as last applied, and whether it's switched on.
#[derive(Clone, Default)]
pub struct Cfg {
    pub on: bool,
    pub overlay: Overlay,
    pub fahrenheit: bool,
    /// What hides and shows it: Windows' modifiers and virtual key.
    pub hotkey: Option<(u32, u32)>,
}

/// Another program has the overlay's keys, so Windows doesn't give them to Cinder.
pub static KEY_TAKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The game last seen in exclusive fullscreen while the overlay was on, for the page to name. Windows then shows only
/// the game's own picture: tried on a real PC over Direct3D 11 (Counter-Strike 2 and a stand-in), with the overlay's
/// window above the game in Windows' order, as a plain, a layered and a composition window, and in the layer of
/// accessibility tools. Only drawing inside the game gets past that, which Cinder doesn't do.
pub static COVERED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// What `COVERED` becomes with `front` in front, `fullscreen` or not: a game that left exclusive fullscreen is no longer
/// named, and any other program in front changes nothing (the user switches to Cinder to read it).
#[cfg_attr(not(windows), allow(dead_code))]
fn covered(was: Option<String>, front: Option<String>, fullscreen: bool) -> Option<String> {
    if fullscreen { front.or(was) } else { was.filter(|w| front.as_ref() != Some(w)) }
}

/// A picture with premultiplied alpha, RGBA.
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 4]>,
}

/// Draws the overlay without a window.
pub struct Soft {
    ctx: egui::Context,
    /// egui's font texture: size and texels.
    tex: ([usize; 2], Vec<Color32>),
}

impl Soft {
    /// `system_fonts`: with this PC's fonts too (not in safe mode, as in Cinder's window).
    pub fn new(system_fonts: bool) -> Self {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx); // the app's fonts
        // and the system's for names in other scripts, which eframe adds to Cinder's window only. Asking for one here
        // waits until they're listed; lay would do that with the readings' lock held
        if system_fonts {
            let system = egui_system_font_provider::SystemFontProvider::new();
            system.font_for(&egui::FallbackRequest { cluster: "中", family: &egui::FontFamily::Proportional });
            ctx.add_font_provider(std::sync::Arc::new(system));
        }
        Soft { ctx, tex: ([0, 0], Vec::new()) }
    }

    /// Lays the overlay out for a screen of `screen` pixels, at its real size (one point is one pixel), from the current
    /// readings: quick, so the caller can hold the readings' lock just for this.
    fn lay(&mut self, o: &Overlay, data: &Shared, fahrenheit: bool, screen: Vec2, frames: &Frames) -> (Vec2, egui::FullOutput) {
        let mut size = Vec2::ZERO;
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen.max(Vec2::splat(64.0)))), ..Default::default() };
        let mut out = self.ctx.run_ui(input, |ui| size = crate::pages::overlay::draw(ui.ctx(), o, data, fahrenheit, screen, frames));
        // egui's only texture here is its font atlas: whole at first, then patches of new glyphs
        for delta in out.textures_delta.set.values().flatten() {
            let egui::ImageData::Color(img) = &delta.image;
            match delta.pos {
                None => self.tex = (img.resolution(), img.pixels().to_vec()),
                Some([x, y]) => {
                    for (row, line) in img.pixels().chunks(img.width().max(1)).enumerate() {
                        let at = (y + row) * self.tex.0[0] + x;
                        if let Some(dst) = self.tex.1.get_mut(at..at + line.len()) {
                            dst.copy_from_slice(line);
                        }
                    }
                }
            }
        }
        out.textures_delta.clear(); // applied above
        (size, out)
    }

    fn raster(&mut self, (size, out): (Vec2, egui::FullOutput)) -> Canvas {
        // shortcut: a picture as large as the overlay, capped at 4096 px a side; nothing sensible is larger
        let (w, h) = ((size.x.ceil() as usize).clamp(1, 4096), (size.y.ceil() as usize).clamp(1, 4096));
        let mut c = Canvas { w, h, px: vec![[0; 4]; w * h] };
        for p in self.ctx.tessellate(out.shapes, out.pixels_per_point) {
            if let Primitive::Mesh(mesh) = &p.primitive {
                for t in mesh.indices.chunks_exact(3) {
                    let v = [t[0], t[1], t[2]].map(|i| mesh.vertices[i as usize]);
                    triangle(&mut c, p.clip_rect, &v, &self.tex);
                }
            }
        }
        c
    }
}

/// Fills one triangle: vertex colors times the texture, blended over what's there.
fn triangle(c: &mut Canvas, clip: Rect, v: &[Vertex; 3], tex: &([usize; 2], Vec<Color32>)) {
    // The edge from a to b as seen from p, always computed from the same end: two triangles that share an edge get
    // the same number with opposite signs, so a pixel near it lands in exactly one of them.
    let edge = |a: Pos2, b: Pos2, p: Pos2| {
        let cross = |a: Pos2, b: Pos2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        if (a.x, a.y) <= (b.x, b.y) { cross(a, b) } else { -cross(b, a) }
    };
    let area = edge(v[0].pos, v[1].pos, v[2].pos);
    if area.abs() < 1e-6 {
        return;
    }
    // a pixel exactly on an edge belongs to the triangle that walks the edge in one direction only
    let owns = |a: Pos2, b: Pos2| ((a.x, a.y) <= (b.x, b.y)) != (area < 0.0);
    let sides = [(v[1].pos, v[2].pos), (v[2].pos, v[0].pos), (v[0].pos, v[1].pos)];
    let lo = |f: fn(&Vertex) -> f32, clip: f32| v.iter().map(f).fold(f32::INFINITY, f32::min).max(clip).max(0.0).floor() as usize;
    let hi = |f: fn(&Vertex) -> f32, clip: f32, max: usize| (v.iter().map(f).fold(f32::NEG_INFINITY, f32::max).min(clip).max(0.0).ceil() as usize).min(max);
    let (x0, x1) = (lo(|v| v.pos.x, clip.left()), hi(|v| v.pos.x, clip.right(), c.w));
    let (y0, y1) = (lo(|v| v.pos.y, clip.top()), hi(|v| v.pos.y, clip.bottom(), c.h));
    let col = v.map(|v| v.color.to_array().map(f32::from));
    for y in y0..y1 {
        for x in x0..x1 {
            let p = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);
            let e = sides.map(|(a, b)| edge(a, b, p) * area.signum());
            if (0..3).any(|i| e[i] < 0.0 || (e[i] == 0.0 && !owns(sides[i].0, sides[i].1))) {
                continue;
            }
            let w = e.map(|e| e / area.abs());
            let mix = |f: &dyn Fn(usize) -> f32| w[0] * f(0) + w[1] * f(1) + w[2] * f(2);
            let (tx, ty) = (mix(&|i| v[i].uv.x) * tex.0[0] as f32, mix(&|i| v[i].uv.y) * tex.0[1] as f32);
            let texel = tex.1.get((ty.max(0.0) as usize).min(tex.0[1].saturating_sub(1)) * tex.0[0] + (tx.max(0.0) as usize).min(tex.0[0].saturating_sub(1))).map_or([255; 4], |t| t.to_array());
            let src: [f32; 4] = std::array::from_fn(|k| mix(&|i| col[i][k]) * texel[k] as f32 / 255.0);
            let dst = &mut c.px[y * c.w + x];
            for k in 0..4 {
                dst[k] = (src[k] + dst[k] as f32 * (1.0 - src[3] / 255.0)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Whether the frame counter has to run: for the overlay while it shows frame rates or times on screen, and for a game
/// session that keeps them (`wanted`), with the overlay off or hidden too.
fn counts(c: &Cfg, hidden: bool, wanted: bool) -> bool {
    (c.on && !hidden && (c.overlay.shows("fps") || c.overlay.shows("frame_timing"))) || wanted
}

#[cfg(windows)]
pub use win::{ENDING, screen_px, spawn};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::sys::wide;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::{Arc, Mutex};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    /// The main screen's size in pixels, for the page's preview.
    pub fn screen_px() -> Vec2 {
        // SAFETY: plain calls
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        if w > 0 && h > 0 { Vec2::new(w as f32, h as f32) } else { Vec2::new(1920.0, 1080.0) }
    }

    /// Windows is signing out or shutting down: no new frame counter, and no new listening for the Network page.
    pub static ENDING: AtomicBool = AtomicBool::new(false);

    /// The overlay window's messages. A sign-out ends Cinder without closing it, and the frame counter would run on
    /// until the PC restarts: the next sign-in looks for one of another name.
    unsafe extern "system" fn on_message(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_ENDSESSION && w != 0 {
            ENDING.store(true, Relaxed);
            crate::fps::stop();
            crate::sys::net::stop();
            return 0;
        }
        // SAFETY: Windows' own arguments, passed on
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }

    #[test]
    fn a_sign_out_ends_the_frame_counter() {
        // (refused where this account may not count frames: then only the messages are checked)
        let trace = crate::fps::Trace::start();
        // SAFETY: the window procedure takes any window handle, also none
        let say = |w: WPARAM| unsafe { on_message(null_mut(), WM_ENDSESSION, w, 0) };
        say(0);
        assert!(!ENDING.load(Relaxed) && trace.as_ref().map_or(true, |t| !t.ended()), "the sign-out was called off");
        assert_eq!(say(1), 0);
        assert!(ENDING.load(Relaxed));
        println!("frame counter: {:?}", trace.as_ref().map(|_| "ran").map_err(|e| *e));
        if let Ok(t) = trace {
            let asked = std::time::Instant::now();
            while !t.ended() {
                assert!(asked.elapsed().as_secs() < 10, "still listening");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        // the Network page's list, looked at once more before Windows ends the process
        let known = crate::sys::net::Source::default().look(true).known;
        assert_eq!(known, crate::netprocs::Known::Counts(windows_sys::Win32::Foundation::ERROR_SHUTDOWN_IN_PROGRESS));
    }

    /// Starts the overlay's thread. It owns the window; `cfg` tells it what to show, and its keybind hides and
    /// shows it while it's switched on.
    pub fn spawn(shared: Arc<Mutex<Shared>>, cfg: Arc<Mutex<Cfg>>, safe: bool) {
        let run = move || {
            let (class, title) = (wide("CinderOverlay"), wide("Cinder overlay"));
            // SAFETY: plain window calls on this thread; the strings outlive them
            let hwnd = unsafe {
                let inst = GetModuleHandleW(null());
                let wc = WNDCLASSW { lpfnWndProc: Some(on_message), hInstance: inst, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
                RegisterClassW(&wc);
                // layered: per-pixel see-through; transparent: clicks fall through to the game; no-activate and
                // tool window: it never takes the keyboard or shows in the taskbar
                let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
                CreateWindowExW(style, class.as_ptr(), title.as_ptr(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), inst, null())
            };
            if hwnd.is_null() {
                crate::diag::log("game overlay: Windows refused its window");
                return;
            }
            let mut soft = Soft::new(!safe);
            let (mut on, mut held, mut hidden) = (false, None, false);
            // the frame counter, while the overlay shows FPS or a game session wants it; after a refusal it's tried
            // again every ten seconds
            let (mut trace, mut wait) = (None::<crate::fps::Trace>, 0u32);
            loop {
                let c = cfg.lock().map(|c| c.clone()).unwrap_or_default();
                // SAFETY: plain calls; the message struct is filled by Windows
                unsafe {
                    if c.on != on {
                        (on, hidden) = (c.on, false);
                    }
                    // the keys belong to Cinder only while the overlay is on
                    let want = c.hotkey.filter(|_| c.on);
                    if held != want {
                        if held.take().is_some() {
                            UnregisterHotKey(null_mut(), 1);
                        }
                        // refused while another program has them: asked again every time round
                        if let Some((mods, key)) = want
                            && RegisterHotKey(null_mut(), 1, mods | MOD_NOREPEAT, key) != 0
                        {
                            held = want;
                        }
                        let taken = want.is_some() && held.is_none();
                        if taken != KEY_TAKEN.swap(taken, Relaxed) && taken {
                            crate::diag::log("game overlay: another program has its keybind");
                        }
                    }
                    let mut msg: MSG = std::mem::zeroed();
                    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                        if msg.message == WM_HOTKEY {
                            hidden = !hidden;
                        }
                        DispatchMessageW(&msg);
                    }
                    // counted for the overlay, and for a game session that keeps its frame rates (with the overlay
                    // off too); the Games page may ask for one try, to learn whether Windows allows it
                    let ending = ENDING.load(Relaxed);
                    let probe = crate::fps::PROBE.swap(false, Relaxed) && !ending;
                    let fps = counts(&c, hidden, crate::fps::WANTED.load(Relaxed)) && !ending;
                    if !fps && !probe {
                        trace = None;
                        crate::fps::STATE.store(0, Relaxed);
                        wait = 0;
                    } else if trace.as_ref().is_none_or(|t| t.ended()) {
                        trace = None;
                        if wait == 0 || probe {
                            let started = crate::fps::Trace::start();
                            let state = *started.as_ref().err().unwrap_or(&crate::fps::RUNNING);
                            crate::fps::STATE.store(state, Relaxed);
                            crate::fps::TRIED.store(state, Relaxed);
                            trace = started.ok();
                        }
                        wait = (wait + 1) % 10;
                    }
                    if c.on && !hidden {
                        note_fullscreen();
                        show(hwnd, &mut soft, &shared, &c, trace.is_some());
                    } else {
                        ShowWindow(hwnd, SW_HIDE);
                    }
                    // a second, or sooner when the key is pressed
                    MsgWaitForMultipleObjects(0, null(), 0, 1000, QS_ALLINPUT);
                }
            }
        };
        if std::thread::Builder::new().name("overlay".into()).spawn(run).is_err() {
            crate::diag::log("game overlay: its thread didn't start");
        }
    }

    /// Keeps `COVERED` up to date.
    fn note_fullscreen() {
        use windows_sys::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
        let mut state = 0;
        // SAFETY: plain calls; Windows fills `state`
        let (ok, front) = unsafe { (SHQueryUserNotificationState(&mut state) == 0, GetForegroundWindow()) };
        let full = ok && state == QUNS_RUNNING_D3D_FULL_SCREEN;
        let mut g = COVERED.lock().unwrap_or_else(|e| e.into_inner());
        if !full && g.is_none() {
            return;
        }
        let was = g.take();
        *g = covered(was.clone(), crate::fps::program_name(crate::sys::gameprocs::program_of(front)), full);
        if *g != was && let Some(game) = &*g {
            crate::diag::log(&format!("game overlay: {game} is in exclusive fullscreen, which can hide it"));
        }
    }

    /// Draws the overlay and puts it on the screen the game (the window in front) is on.
    ///
    /// SAFETY: `hwnd` is this thread's window.
    unsafe fn show(hwnd: HWND, soft: &mut Soft, shared: &Mutex<Shared>, c: &Cfg, counting: bool) {
        unsafe {
            let front = GetForegroundWindow();
            // the frames of the program in front: the game
            let frames = if counting { crate::fps::of(crate::sys::gameprocs::program_of(front)) } else { Frames::none() };
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(MonitorFromWindow(front, MONITOR_DEFAULTTOPRIMARY), &mut mi) == 0 {
                mi.rcMonitor = RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: GetSystemMetrics(SM_CYSCREEN) };
            }
            let r = mi.rcMonitor;
            let screen = Rect::from_min_max(Pos2::new(r.left as f32, r.top as f32), Pos2::new(r.right as f32, r.bottom as f32));
            let Ok(data) = shared.lock() else { return };
            let laid = soft.lay(&c.overlay, &data, c.fahrenheit, screen.size(), &frames);
            drop(data); // the sampler and the window don't wait for the drawing
            let pic = soft.raster(laid);
            let at = crate::pages::overlay::place_px(&c.overlay, screen, Vec2::new(pic.w as f32, pic.h as f32));

            // a top-down 32-bit picture, blue first, as UpdateLayeredWindow wants it
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: pic.w as i32, biHeight: -(pic.h as i32), biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
            let screen_dc = GetDC(null_mut());
            let mem = CreateCompatibleDC(screen_dc);
            let mut bits: *mut core::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if !bmp.is_null() && !bits.is_null() {
                let dst = std::slice::from_raw_parts_mut(bits.cast::<[u8; 4]>(), pic.w * pic.h);
                for (d, s) in dst.iter_mut().zip(&pic.px) {
                    *d = [s[2], s[1], s[0], s[3]];
                }
                let old = SelectObject(mem, bmp);
                let (pos, size, zero) = (POINT { x: at.x.round() as i32, y: at.y.round() as i32 }, SIZE { cx: pic.w as i32, cy: pic.h as i32 }, POINT { x: 0, y: 0 });
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                UpdateLayeredWindow(hwnd, screen_dc, &pos, &size, mem, &zero, 0, &blend, ULW_ALPHA);
                SelectObject(mem, old);
                // above the game again, without taking the keyboard from it
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            if !bmp.is_null() {
                DeleteObject(bmp);
            }
            DeleteDC(mem);
            ReleaseDC(null_mut(), screen_dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Soft {
        /// The overlay as a picture.
        fn frame(&mut self, o: &Overlay, data: &Shared, fahrenheit: bool, screen: Vec2, frames: &Frames) -> Canvas {
            let laid = self.lay(o, data, fahrenheit, screen, frames);
            self.raster(laid)
        }
    }

    #[test]
    fn frames_are_counted_only_while_something_shows_or_keeps_them() {
        let c = |on: bool, overlay: Overlay| Cfg { on, overlay, fahrenheit: false, hotkey: None };
        let (with, mut without) = (Overlay::default(), Overlay::default());
        without.rows.clear();
        assert!(counts(&c(true, with.clone()), false, false));
        assert!(!counts(&c(true, with.clone()), true, false), "hidden with its keybind");
        assert!(!counts(&c(false, with.clone()), false, false) && !counts(&c(true, without), false, false));
        assert!(counts(&c(true, with.clone()), true, true) && counts(&c(false, with), false, true), "a game session keeps them");
    }

    #[test]
    fn a_game_in_exclusive_fullscreen_is_named_until_it_leaves_it() {
        let s = |t: &str| Some(t.to_string());
        assert_eq!(covered(None, s("game.exe"), true), s("game.exe"));
        assert_eq!(covered(s("game.exe"), s("cinder.exe"), false), s("game.exe"), "the user went to look");
        assert_eq!(covered(s("game.exe"), None, false), s("game.exe"));
        assert_eq!(covered(s("game.exe"), s("game.exe"), false), None, "it's borderless now");
        assert_eq!(covered(None, s("explorer.exe"), false), None);
    }

    #[test]
    fn the_overlay_is_drawn_into_a_picture() {
        let mut data = Shared::default();
        data.info.gpu_name = "Test card".into();
        let o = Overlay { background: 100, ..Overlay::default() };
        let pic = Soft::new(false).frame(&o, &data, false, Vec2::new(1920.0, 1080.0), &Frames::none());
        assert!(pic.w > 100 && pic.h > 40, "{}x{}", pic.w, pic.h);
        let at = |x: usize, y: usize| pic.px[y * pic.w + x];
        assert_eq!(at(0, 0)[3], 0, "outside the rounded corner: see-through");
        // the background: fully opaque at 100%, in the layout's color, with no seam where its triangles meet
        let bg = o.colors.background;
        assert_eq!(at(pic.w / 2, 3), [bg[0], bg[1], bg[2], 255]);
        assert!((0..pic.h.min(pic.w)).all(|i| at(i, i)[3] == 255 || i < 12 || i + 12 > pic.h.min(pic.w)), "a line along the diagonal");
        // text was drawn: some pixel is much brighter than the background
        assert!(pic.px.iter().any(|p| p[0] > 200 && p[1] > 200 && p[2] > 200), "no text");
        // half see-through background: alpha about half, colors premultiplied
        let half = Soft::new(false).frame(&Overlay { background: 50, outline: false, ..Overlay::default() }, &data, false, Vec2::new(1920.0, 1080.0), &Frames { fps: 60.0, ms: vec![16.0, 17.0, 16.5] });
        let p = half.px[3 * half.w + half.w / 2];
        assert!((120..=135).contains(&p[3]) && p[0] <= p[3], "{p:?}");
    }

    /// Labels in a script Cinder's own fonts don't have, drawn with the system's: without one, two of the same length
    /// are the same row of boxes.
    #[test]
    fn a_label_in_chinese_is_drawn_with_a_system_font() {
        let han = egui::FallbackRequest { cluster: "显", family: &egui::FontFamily::Proportional };
        if egui_system_font_provider::SystemFontProvider::new().font_for(&han).is_none() {
            eprintln!("skipped: this system has no Chinese font");
            return;
        }
        let [mut soft, mut safe] = [true, false].map(Soft::new);
        let draw = |soft: &mut Soft, label: &str| {
            let sensor = crate::overlay::SensorRef { label: label.into(), chip: String::new(), name: String::new(), path: String::new(), unit: "°C".into(), div: 1000.0 };
            let rows = vec![crate::overlay::Row { id: "sensor".into(), on: true, sensor: Some(sensor) }];
            soft.frame(&Overlay { rows, ..Overlay::default() }, &Shared::default(), false, Vec2::new(1920.0, 1080.0), &Frames::none()).px
        };
        assert!(draw(&mut soft, "显卡") != draw(&mut soft, "温度"), "boxes");
        assert!(draw(&mut safe, "显卡") == draw(&mut safe, "温度"), "safe mode loads none of the system's fonts");
    }

    #[test]
    fn triangles_that_share_an_edge_fill_every_pixel_once() {
        // a fan like the one egui makes for the background, with corners off the pixel grid, covering the whole picture
        let pts: Vec<Pos2> = (0..34).map(|k| (k as f32 * std::f32::consts::TAU / 34.0).sin_cos()).map(|(s, c)| Pos2::new(150.37 + 400.0 * c, 99.61 + 400.0 * s)).collect();
        let v = |pos| Vertex { pos, uv: Pos2::ZERO, color: Color32::from_rgba_premultiplied(0, 0, 0, 127) };
        let tex = ([1, 1], vec![Color32::WHITE]);
        for reversed in [false, true] {
            let mut c = Canvas { w: 300, h: 200, px: vec![[0; 4]; 300 * 200] };
            for k in 1..pts.len() - 1 {
                let t = if reversed { [v(pts[0]), v(pts[k + 1]), v(pts[k])] } else { [v(pts[0]), v(pts[k]), v(pts[k + 1])] };
                triangle(&mut c, Rect::EVERYTHING, &t, &tex);
            }
            let bad = c.px.iter().filter(|p| p[3] != 127).count();
            assert_eq!(bad, 0, "pixels drawn twice or not at all (reversed: {reversed})");
        }
    }
}
