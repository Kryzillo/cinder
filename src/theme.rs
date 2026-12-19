//! Design tokens: two palettes (dark and light), the type scale, and the egui styles built from them.
//!
//! Series colours are max-chroma steps validated for colour-blind separation on each mode's CARD surface
//! (adjacent-pair ΔE ≥ 8, contrast ≥ 3:1). CPU is always blue, GPU always orange.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, vec2};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub struct Palette {
    // surfaces
    pub bg: Color32,
    pub sidebar: Color32,
    pub card: Color32,
    pub raised: Color32,
    pub raised_hi: Color32,
    pub pressed: Color32,
    /// The selected sidebar page.
    pub selected: Color32,
    /// Dialogs, menus, toasts and tooltips.
    pub popup: Color32,
    pub well: Color32,
    pub hover: Color32,
    pub border: Color32,
    pub border_hi: Color32,
    pub grid: Color32,
    /// A switch's track while off and hovered.
    pub track_hover: Color32,
    // ink
    pub text: Color32,
    pub text2: Color32,
    pub text3: Color32,
    /// Fills that carry white text at ≥ 4.5:1.
    pub accent: Color32,
    /// The accent for icons and text on a card.
    pub accent_fg: Color32,
    // series
    pub aqua: Color32,
    pub yellow: Color32,
    pub magenta: Color32,
    pub green: Color32,
    /// CPU series: blue.
    pub cpu: Color32,
    /// GPU series: orange.
    pub gpu: Color32,
    // status: always shown with an icon and a label, never colour alone
    pub good: Color32,
    pub warn: Color32,
    /// Red text and icons: a part that is thermal throttling, errors.
    pub crit: Color32,
    /// Red fills that carry white text.
    pub danger: Color32,
    /// Shadow strength (black alpha) under windows and popups.
    pub shadow: u8,
    /// How much a dialog dims the page behind it.
    pub scrim: u8,
}

pub static DARK: Palette = Palette {
    bg: rgb(0x0B0B0D),
    sidebar: rgb(0x08080A),
    card: rgb(0x131416),
    raised: rgb(0x1C1D20),
    raised_hi: rgb(0x25272A),
    pressed: rgb(0x2C2E32),
    selected: rgb(0x25272A),
    popup: rgb(0x1C1D20),
    well: rgb(0x0E0F11),
    hover: rgb(0x18191B),
    border: rgb(0x212225),
    border_hi: rgb(0x303236),
    grid: rgb(0x222326),
    track_hover: rgb(0x3F4248),
    text: rgb(0xF2F2F3),
    text2: rgb(0xA0A2A7),
    text3: rgb(0x85878C),
    accent: rgb(0x7457E0),
    accent_fg: rgb(0xA78BFA),
    aqua: rgb(0x00B6A0),
    yellow: rgb(0xCD8F00),
    magenta: rgb(0xFF50A1),
    green: rgb(0x00BD3D),
    cpu: rgb(0x3E8FFF),
    gpu: rgb(0xFA6B00),
    good: rgb(0x00BD3D),
    warn: rgb(0xFBB315),
    crit: rgb(0xF25555),
    danger: rgb(0xD23B3B),
    shadow: 120,
    scrim: 150,
};

pub static LIGHT: Palette = Palette {
    bg: rgb(0xF4F5F7),
    sidebar: rgb(0xECEDF0),
    card: rgb(0xFFFFFF),
    raised: rgb(0xF1F2F4),
    raised_hi: rgb(0xE7E9EC),
    pressed: rgb(0xDDE0E4),
    selected: rgb(0xDEE1E6),
    popup: rgb(0xFFFFFF),
    well: rgb(0xF4F5F7),
    hover: rgb(0xE9EBEE),
    border: rgb(0xE3E5E8),
    border_hi: rgb(0xD3D6DB),
    grid: rgb(0xECEDEF),
    track_hover: rgb(0xB4B9C1),
    text: rgb(0x16181C),
    text2: rgb(0x55585E),
    text3: rgb(0x6A6D74),
    accent: rgb(0x6D4FE0),
    accent_fg: rgb(0x6D4FE0),
    aqua: rgb(0x008E7D),
    yellow: rgb(0xA46E00),
    magenta: rgb(0xDA007F),
    green: rgb(0x00942E),
    cpu: rgb(0x0072F6),
    gpu: rgb(0xD25800),
    good: rgb(0x0A8A1F),
    warn: rgb(0xB45309),
    crit: rgb(0xC62828),
    danger: rgb(0xC62828),
    shadow: 40,
    scrim: 77,
};

static LIGHT_ON: AtomicBool = AtomicBool::new(false);

/// The palette for the current appearance.
pub fn pal() -> &'static Palette {
    if LIGHT_ON.load(Relaxed) { &LIGHT } else { &DARK }
}

/// Follows Settings → Appearance (0 the desktop, 1 light, 2 dark) with egui's widgets and Cinder's palette
/// together; call every frame. Cinder asks the desktop itself (the portal on Linux, the registry on Windows),
/// as the window seldom knows on Linux and lags a change behind on Windows. Unknown falls back to what the
/// window reports, then to dark, Cinder's original look.
pub fn follow(ctx: &egui::Context, appearance: u8) {
    use egui::ThemePreference as P;
    let desktop = crate::sys::desktop_light();
    let want = match appearance {
        1 => P::Light,
        2 => P::Dark,
        _ => match desktop {
            Some(true) => P::Light,
            Some(false) => P::Dark,
            None => P::System,
        },
    };
    if ctx.options(|o| o.theme_preference) != want {
        ctx.set_theme(want);
        // this pass was laid out in the old colours: run it again rather than show a mix
        ctx.request_discard("appearance changed");
    }
    LIGHT_ON.store(ctx.theme() == egui::Theme::Light, Relaxed);
    #[cfg(windows)]
    hold_title_bar(ctx, (desktop, appearance));
}

/// On every settings broadcast Windows' title bar is redrawn from winit's idea of the theme, which lags a change
/// behind, and that can land after Cinder set it. So for 5 s after the desktop's theme or the appearance setting
/// changes (and at start), the title bar is set again once a second.
/// shortcut: other broadcasts (a new wallpaper) can still reset a forced Light or Dark window's title bar; watch
/// WM_SETTINGCHANGE through a window subclass if testers notice
#[cfg(windows)]
fn hold_title_bar(ctx: &egui::Context, state: (Option<bool>, u8)) {
    use std::time::{Duration, Instant};
    static LAST: std::sync::Mutex<Option<((Option<bool>, u8), Instant, Option<Instant>)>> = std::sync::Mutex::new(None);
    let now = Instant::now();
    let mut last = LAST.lock().unwrap();
    let (seen, changed, sent) = last.get_or_insert((state, now, None));
    if *seen != state {
        (*seen, *changed) = (state, now);
    }
    // with System (the registry unreadable) winit's own handling is all there is
    if now - *changed > Duration::from_secs(5) || ctx.options(|o| o.theme_preference) == egui::ThemePreference::System {
        return;
    }
    if sent.is_none_or(|t| now - t >= Duration::from_secs(1)) {
        *sent = Some(now);
        let theme = if ctx.theme() == egui::Theme::Light { egui::SystemTheme::Light } else { egui::SystemTheme::Dark };
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(theme));
    }
    ctx.request_repaint_after(Duration::from_secs(1));
}

// the type scale: four text sizes and two figure sizes
pub const SMALL: f32 = 12.0;
pub const BODY: f32 = 13.5;
pub const TITLE: f32 = 15.0;
pub const PAGE: f32 = 22.0;
pub const FIGURE: f32 = 26.0;
pub const HERO: f32 = 34.0;

pub const RADIUS: u8 = 14;
pub const GAP: f32 = 16.0;
/// Default vertical space between widgets. Pages set it to 0 and space cards with GAP; cards restore it.
pub const PAD: f32 = 20.0;
pub const ITEM_GAP: f32 = 8.0;

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// Fonts and both styles; `follow` picks the appearance.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let faces: [(&str, &'static [u8]); 3] = [
        ("geist", include_bytes!("../assets/fonts/Geist-Regular.ttf")),
        ("geist-medium", include_bytes!("../assets/fonts/Geist-Medium.ttf")),
        ("geist-semibold", include_bytes!("../assets/fonts/Geist-SemiBold.ttf")),
    ];
    for (name, bytes) in faces {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    // Geist has Latin only: egui's Ubuntu covers Greek and Cyrillic in process, fan and adapter names
    let fallback: Vec<String> = ["phosphor", "Ubuntu-Light", "NotoEmoji-Regular", "emoji-icon-font"]
        .iter()
        .filter(|n| fonts.font_data.contains_key(**n))
        .map(|n| n.to_string())
        .collect();
    for (family, face) in [(FontFamily::Proportional, "geist"), (FontFamily::Name("medium".into()), "geist-medium"), (FontFamily::Name("semibold".into()), "geist-semibold")] {
        fonts.families.insert(family, std::iter::once(face.to_string()).chain(fallback.iter().cloned()).collect());
    }
    ctx.set_fonts(fonts);
    ctx.style_mut_of(egui::Theme::Dark, |s| style(s, &DARK, true));
    ctx.style_mut_of(egui::Theme::Light, |s| style(s, &LIGHT, false));
}

fn style(s: &mut egui::Style, p: &Palette, dark: bool) {
    use egui::TextStyle::*;
    s.text_styles = [(Small, regular(SMALL)), (Body, regular(BODY)), (Button, medium(BODY)), (Heading, semibold(PAGE)), (Monospace, FontId::monospace(12.5))].into();
    s.spacing.item_spacing = vec2(8.0, ITEM_GAP);
    s.spacing.button_padding = vec2(12.0, 6.0);
    s.spacing.interact_size = vec2(40.0, 30.0);
    s.spacing.combo_height = 320.0;
    s.spacing.menu_margin = Margin::same(6);
    s.spacing.scroll = egui::style::ScrollStyle::floating();
    s.interaction.selectable_labels = false;
    s.animation_time = 0.12;

    let v = &mut s.visuals;
    *v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = p.bg;
    v.window_fill = p.popup;
    v.extreme_bg_color = p.well;
    v.faint_bg_color = p.card;
    v.window_stroke = Stroke::new(1.0, p.border_hi);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(p.shadow) };
    v.popup_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(p.shadow.saturating_sub(10)) };
    v.selection.bg_fill = p.accent.gamma_multiply(if dark { 0.55 } else { 0.3 });
    v.selection.stroke = Stroke::new(1.0, p.accent_fg);
    v.hyperlink_color = p.accent_fg;
    v.text_cursor.stroke = Stroke::new(2.0, p.accent_fg);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;

    let r = CornerRadius::same(8);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.card;
    w.noninteractive.weak_bg_fill = p.card;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = r;
    for (wv, fill, stroke) in [(&mut w.inactive, p.raised, p.border), (&mut w.hovered, p.raised_hi, p.border_hi), (&mut w.active, p.pressed, p.border_hi), (&mut w.open, p.raised_hi, p.border_hi)] {
        wv.bg_fill = fill;
        wv.weak_bg_fill = fill;
        wv.bg_stroke = Stroke::new(1.0, stroke);
        wv.fg_stroke = Stroke::new(1.0, p.text);
        wv.corner_radius = r;
        wv.expansion = 0.0;
    }
}
