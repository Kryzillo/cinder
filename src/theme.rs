//! Design tokens: palette, type, and the egui style built from them.
//!
//! Series colours are the dark steps of a categorical palette validated for colour-blind separation
//! on the CARD surface (adjacent-pair ΔE ≥ 10, contrast ≥ 3:1). CPU is always blue, GPU always orange.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Shadow, Stroke, vec2};
use std::sync::Arc;

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

// surfaces
pub const BG: Color32 = rgb(0x101113);
pub const SIDEBAR: Color32 = rgb(0x0C0D0F);
pub const CARD: Color32 = rgb(0x191A1D);
pub const RAISED: Color32 = rgb(0x24262A);
pub const RAISED_HI: Color32 = rgb(0x2D3035);
pub const WELL: Color32 = rgb(0x121315);
pub const HOVER: Color32 = rgb(0x1E2023);
pub const BORDER: Color32 = rgb(0x27292D);
pub const BORDER_HI: Color32 = rgb(0x383B41);
pub const GRID: Color32 = rgb(0x2A2C30);

// ink
pub const TEXT: Color32 = rgb(0xEFEFEF);
pub const TEXT2: Color32 = rgb(0x9C9C9C);
pub const TEXT3: Color32 = rgb(0x86888D);

// interaction: ACCENT fills carry white text at ≥ 4.5:1; ACCENT_FG is for icons and focus on dark
pub const ACCENT: Color32 = rgb(0x2E6FDB);
pub const ACCENT_FG: Color32 = rgb(0x6AA6FF);

// series
pub const BLUE: Color32 = rgb(0x338CED);
pub const ORANGE: Color32 = rgb(0xE76624);
pub const AQUA: Color32 = rgb(0x00A888);
pub const YELLOW: Color32 = rgb(0xD28E05);
pub const MAGENTA: Color32 = rgb(0xE24D8B);
pub const GREEN: Color32 = rgb(0x0AAC23);
pub const VIOLET: Color32 = rgb(0x9887EF);
pub const CPU: Color32 = BLUE;
pub const GPU: Color32 = ORANGE;

// status: always shown with an icon and a label, never colour alone
pub const GOOD: Color32 = rgb(0x0AAC23);
pub const WARN: Color32 = rgb(0xFBB315);
pub const CRIT: Color32 = rgb(0xDC3C3D);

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

/// The bundled Inter faces have U+002D remapped to Inter's own U+2010 hyphen glyph: this build's default
/// hyphen is figure-width, and egui can't apply the OpenType features that would narrow it.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let faces: [(&str, &'static [u8]); 3] = [
        ("inter", include_bytes!("../assets/fonts/Inter-Regular.ttf")),
        ("inter-medium", include_bytes!("../assets/fonts/Inter-Medium.ttf")),
        ("inter-semibold", include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
    ];
    for (name, bytes) in faces {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let fallback: Vec<String> = ["phosphor", "NotoEmoji-Regular", "emoji-icon-font"]
        .iter()
        .filter(|n| fonts.font_data.contains_key(**n))
        .map(|n| n.to_string())
        .collect();
    for (family, face) in [(FontFamily::Proportional, "inter"), (FontFamily::Name("medium".into()), "inter-medium"), (FontFamily::Name("semibold".into()), "inter-semibold")] {
        fonts.families.insert(family, std::iter::once(face.to_string()).chain(fallback.iter().cloned()).collect());
    }
    ctx.set_fonts(fonts);
    ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::Dark);
    ctx.style_mut_of(egui::Theme::Dark, style);
}

fn style(s: &mut egui::Style) {
    use egui::TextStyle::*;
    s.text_styles = [(Small, regular(12.0)), (Body, regular(13.5)), (Button, medium(13.5)), (Heading, semibold(22.0)), (Monospace, FontId::monospace(12.5))].into();
    s.spacing.item_spacing = vec2(8.0, ITEM_GAP);
    s.spacing.button_padding = vec2(12.0, 6.0);
    s.spacing.interact_size = vec2(40.0, 30.0);
    s.spacing.combo_height = 320.0;
    s.spacing.menu_margin = Margin::same(6);
    s.spacing.scroll = egui::style::ScrollStyle::floating();
    s.interaction.selectable_labels = false;
    s.animation_time = 0.12;

    let v = &mut s.visuals;
    v.dark_mode = true;
    v.panel_fill = BG;
    v.window_fill = RAISED;
    v.extreme_bg_color = WELL;
    v.faint_bg_color = CARD;
    v.window_stroke = Stroke::new(1.0, BORDER_HI);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = Shadow { offset: [0, 10], blur: 28, spread: 0, color: Color32::from_black_alpha(120) };
    v.popup_shadow = Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(110) };
    v.selection.bg_fill = ACCENT.gamma_multiply(0.55);
    v.selection.stroke = Stroke::new(1.0, ACCENT_FG);
    v.hyperlink_color = ACCENT_FG;
    v.text_cursor.stroke = Stroke::new(2.0, ACCENT_FG);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;

    let r = CornerRadius::same(8);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = CARD;
    w.noninteractive.weak_bg_fill = CARD;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    w.noninteractive.corner_radius = r;
    for (wv, fill, stroke) in [(&mut w.inactive, RAISED, BORDER), (&mut w.hovered, RAISED_HI, BORDER_HI), (&mut w.active, rgb(0x34373D), BORDER_HI), (&mut w.open, RAISED_HI, BORDER_HI)] {
        wv.bg_fill = fill;
        wv.weak_bg_fill = fill;
        wv.bg_stroke = Stroke::new(1.0, stroke);
        wv.fg_stroke = Stroke::new(1.0, TEXT);
        wv.corner_radius = r;
        wv.expansion = 0.0;
    }
}
