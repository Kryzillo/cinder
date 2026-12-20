//! The window's own title bar on Linux, so it matches Cinder in both modes (KWin drew its bar in the desktop's
//! colours, with the app's icon in it): the header strip moves the window, thin edges resize it, and the window
//! controls sit at the right end of the page header (widgets::window_controls). Windows keeps its own title bar.

use crate::theme::pal;
use egui::{CursorIcon, Id, PointerButton, Pos2, Rect, ResizeDirection, Sense, Stroke, StrokeKind, Ui, ViewportCommand, vec2};

pub const OWN: bool = cfg!(target_os = "linux");
/// The header strip across the whole window, the sidebar's logo included.
const BAR_H: f32 = 60.0;
/// Narrow, so the right edge leaves most of the 10 px floating scrollbar alone.
const BORDER: f32 = 4.0;

/// Drag to move, double-click to maximize or restore. Call before the panels, so the widgets on top keep their clicks.
pub fn drag_area(ui: &Ui) {
    if !OWN {
        return;
    }
    let ctx = ui.ctx().clone();
    let win = ctx.viewport_rect();
    // not focusable: an invisible Tab stop would only confuse keyboard users
    let r = ui.interact(Rect::from_min_size(win.min, vec2(win.width(), BAR_H)), Id::unique("title_bar"), Sense::CLICK | Sense::DRAG);
    if r.double_clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!ctx.input(|i| i.viewport().maximized.unwrap_or(false))));
    } else if r.drag_started_by(PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// Resize edges and a 1 px outline (KWin's border and shadow went with its title bar), unless the window is maximized
/// or fullscreen. Call after the panels, so the edges sit on top.
pub fn edges(ui: &Ui) {
    let ctx = ui.ctx().clone();
    if !OWN || ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    let win = ctx.viewport_rect();
    ui.painter().rect_stroke(win, 0, Stroke::new(1.0, pal().border), StrokeKind::Inside);
    let strips = [
        Rect::from_min_max(win.min, Pos2::new(win.right(), win.top() + BORDER)),
        Rect::from_min_max(Pos2::new(win.left(), win.bottom() - BORDER), win.max),
        Rect::from_min_max(win.min, Pos2::new(win.left() + BORDER, win.bottom())),
        Rect::from_min_max(Pos2::new(win.right() - BORDER, win.top()), win.max),
    ];
    for (i, strip) in strips.into_iter().enumerate() {
        let r = ui.interact(strip, Id::unique("resize_edge").with(i), Sense::DRAG);
        if let Some(dir) = r.hover_pos().and_then(|p| resize_dir(win, p, BORDER)) {
            ctx.set_cursor_icon(cursor(dir));
        }
        // where the press began: by the time a drag is recognised the pointer may have left the strip
        if r.drag_started_by(PointerButton::Primary)
            && let Some(dir) = ctx.input(|i| i.pointer.press_origin()).and_then(|p| resize_dir(win, p, BORDER))
        {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

/// The edge or corner of `win` that `pos` is within `border` of. Corners reach 4× as far along each edge, so they're
/// easier to hit than a `border`-sized square.
pub fn resize_dir(win: Rect, pos: Pos2, border: f32) -> Option<ResizeDirection> {
    use ResizeDirection::*;
    let (w, e, n, s) = (pos.x - win.left(), win.right() - pos.x, pos.y - win.top(), win.bottom() - pos.y);
    if !win.contains(pos) || w.min(e).min(n).min(s) >= border {
        return None;
    }
    let reach = 4.0 * border;
    Some(match (n < reach, s < reach, w < reach, e < reach) {
        (true, _, true, _) => NorthWest,
        (true, _, _, true) => NorthEast,
        (_, true, true, _) => SouthWest,
        (_, true, _, true) => SouthEast,
        _ if n < border => North,
        _ if s < border => South,
        _ if w < border => West,
        _ => East,
    })
}

fn cursor(dir: ResizeDirection) -> CursorIcon {
    match dir {
        ResizeDirection::North => CursorIcon::ResizeNorth,
        ResizeDirection::South => CursorIcon::ResizeSouth,
        ResizeDirection::East => CursorIcon::ResizeEast,
        ResizeDirection::West => CursorIcon::ResizeWest,
        ResizeDirection::NorthEast => CursorIcon::ResizeNorthEast,
        ResizeDirection::NorthWest => CursorIcon::ResizeNorthWest,
        ResizeDirection::SouthEast => CursorIcon::ResizeSouthEast,
        ResizeDirection::SouthWest => CursorIcon::ResizeSouthWest,
    }
}

/// The app icon for the sidebar, decoded and uploaded once per window.
pub fn logo(ctx: &egui::Context) -> egui::TextureHandle {
    let id = Id::unique("logo");
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return t;
    }
    let png = eframe::icon_data::from_png_bytes(include_bytes!("../assets/cinder-256.png")).unwrap_or_default();
    let img = egui::ColorImage::from_rgba_unmultiplied([png.width as usize, png.height as usize], &png.rgba);
    // drawn at about 36 px: mipmaps keep the downscaled edges smooth
    let t = ctx.load_texture("logo", img, egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)));
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

#[test]
fn resize_edges_and_corners() {
    use ResizeDirection::*;
    let win = Rect::from_min_size(Pos2::new(100.0, 50.0), vec2(800.0, 600.0));
    let at = |x: f32, y: f32| resize_dir(win, Pos2::new(100.0 + x, 50.0 + y), 4.0);
    // edges
    assert_eq!(at(400.0, 1.0), Some(North));
    assert_eq!(at(400.0, 598.0), Some(South));
    assert_eq!(at(1.0, 300.0), Some(West));
    assert_eq!(at(798.0, 300.0), Some(East));
    // corners, and how far they reach along each edge
    assert_eq!(at(0.0, 0.0), Some(NorthWest));
    assert_eq!(at(10.0, 2.0), Some(NorthWest));
    assert_eq!(at(2.0, 10.0), Some(NorthWest));
    assert_eq!(at(799.0, 3.0), Some(NorthEast));
    assert_eq!(at(1.0, 590.0), Some(SouthWest));
    assert_eq!(at(790.0, 599.0), Some(SouthEast));
    assert_eq!(at(20.0, 1.0), Some(North));
    // the middle, just inside the border, and outside the window
    assert_eq!(at(400.0, 300.0), None);
    assert_eq!(at(4.0, 300.0), None);
    assert_eq!(at(10.0, 10.0), None);
    assert_eq!(at(-1.0, 300.0), None);
    assert_eq!(at(400.0, 601.0), None);
}

#[test]
fn logo_decodes() {
    let png = eframe::icon_data::from_png_bytes(include_bytes!("../assets/cinder-256.png")).unwrap();
    assert_eq!((png.width, png.height, png.rgba.len()), (256, 256, 256 * 256 * 4));
}
