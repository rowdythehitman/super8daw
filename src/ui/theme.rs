//! PICO-8 inspired look: the 16 colour palette (+ a few "secret palette"
//! shades), flat square widgets and a crisp integer-scaled pixel font.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use std::sync::Arc;

pub const PICO: [Color32; 16] = [
    Color32::from_rgb(0x00, 0x00, 0x00),
    Color32::from_rgb(0x1D, 0x2B, 0x53),
    Color32::from_rgb(0x7E, 0x25, 0x53),
    Color32::from_rgb(0x00, 0x87, 0x51),
    Color32::from_rgb(0xAB, 0x52, 0x36),
    Color32::from_rgb(0x5F, 0x57, 0x4F),
    Color32::from_rgb(0xC2, 0xC3, 0xC7),
    Color32::from_rgb(0xFF, 0xF1, 0xE8),
    Color32::from_rgb(0xFF, 0x00, 0x4D),
    Color32::from_rgb(0xFF, 0xA3, 0x00),
    Color32::from_rgb(0xFF, 0xEC, 0x27),
    Color32::from_rgb(0x00, 0xE4, 0x36),
    Color32::from_rgb(0x29, 0xAD, 0xFF),
    Color32::from_rgb(0x83, 0x76, 0x9C),
    Color32::from_rgb(0xFF, 0x77, 0xA8),
    Color32::from_rgb(0xFF, 0xCC, 0xAA),
];

pub const BLACK: Color32 = PICO[0];
pub const DARK_BLUE: Color32 = PICO[1];
pub const DARK_PURPLE: Color32 = PICO[2];
pub const DARK_GREEN: Color32 = PICO[3];
pub const DARK_GREY: Color32 = PICO[5];
pub const LIGHT_GREY: Color32 = PICO[6];
pub const WHITE: Color32 = PICO[7];
pub const RED: Color32 = PICO[8];
pub const ORANGE: Color32 = PICO[9];
pub const YELLOW: Color32 = PICO[10];
pub const GREEN: Color32 = PICO[11];
pub const BLUE: Color32 = PICO[12];
pub const LAVENDER: Color32 = PICO[13];
pub const PINK: Color32 = PICO[14];
pub const PEACH: Color32 = PICO[15];
// "secret palette" shades
pub const DEEP: Color32 = Color32::from_rgb(0x11, 0x1D, 0x35);
pub const NIGHT: Color32 = Color32::from_rgb(0x0A, 0x10, 0x20);
pub const TRUE_BLUE: Color32 = Color32::from_rgb(0x06, 0x5A, 0xB5);
pub const DARK_RED: Color32 = Color32::from_rgb(0xBE, 0x12, 0x50);

pub fn pico(i: u8) -> Color32 {
    PICO[(i & 15) as usize]
}

pub fn dim(c: Color32, f: f32) -> Color32 {
    Color32::from_rgb((c.r() as f32 * f) as u8, (c.g() as f32 * f) as u8, (c.b() as f32 * f) as u8)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Text sizes chosen so each font pixel maps to a whole number of screen pixels.
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    pub body: f32,
    pub big: f32,
    pub ppp: f32,
}

pub fn sizes_for(ppp: f32) -> Sizes {
    let k = (2.0 * ppp).round().max(1.0);
    Sizes { body: 8.0 * k / ppp, big: 16.0 * k / ppp, ppp }
}

pub fn font(s: &Sizes) -> FontId {
    FontId::new(s.body, FontFamily::Proportional)
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let mut data = FontData::from_static(include_bytes!("../../assets/pixel8.ttf"));
    data.tweak.subpixel_binning = Some(false);
    fonts.font_data.insert("pixel8".into(), Arc::new(data));
    for fam in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.entry(fam).or_default().insert(0, "pixel8".into());
    }
    ctx.set_fonts(fonts);
}

pub fn apply_style(ctx: &egui::Context, s: &Sizes) {
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::new(s.body, FontFamily::Proportional)),
            (TextStyle::Body, FontId::new(s.body, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(s.body, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(s.body, FontFamily::Monospace)),
            (TextStyle::Heading, FontId::new(s.big, FontFamily::Proportional)),
        ]
        .into();
        let line = s.body; // one em = 8 font pixels = the line height
        let sp = &mut style.spacing;
        sp.item_spacing = egui::vec2(4.0, 4.0);
        sp.button_padding = egui::vec2(5.0, 3.0);
        sp.interact_size = egui::vec2(24.0, line + 6.0);
        sp.slider_width = 110.0;
        sp.combo_width = 110.0;
        sp.icon_width = line * 0.75;
        sp.icon_width_inner = line * 0.4;
        sp.window_margin = egui::Margin::same(6);
        sp.menu_margin = egui::Margin::same(4);
        sp.scroll.bar_width = 8.0;
        sp.scroll.floating = false;
        if crate::platform::mobile() {
            // finger-sized targets: taller buttons, more room between them
            sp.item_spacing = egui::vec2(6.0, 6.0);
            sp.button_padding = egui::vec2(8.0, 6.0);
            sp.interact_size = egui::vec2(32.0, (line + 14.0).max(30.0));
            sp.slider_width = 130.0;
            sp.icon_width = line * 1.1;
            sp.icon_width_inner = line * 0.6;
            sp.window_margin = egui::Margin::same(10);
            sp.menu_margin = egui::Margin::same(8);
            sp.scroll.bar_width = 14.0;
            style.interaction.tooltip_delay = 10.0; // no hover on a touch screen
        }

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.panel_fill = DEEP;
        v.window_fill = DEEP;
        v.faint_bg_color = DARK_BLUE;
        v.extreme_bg_color = BLACK;
        v.window_stroke = Stroke::new(1.0, LAVENDER);
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        v.selection.bg_fill = DARK_RED;
        v.selection.stroke = Stroke::new(1.0, WHITE);
        v.hyperlink_color = BLUE;
        v.warn_fg_color = ORANGE;
        v.error_fg_color = RED;
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.6 };

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = DEEP;
        w.noninteractive.weak_bg_fill = DEEP;
        w.noninteractive.bg_stroke = Stroke::new(1.0, DARK_BLUE);
        w.noninteractive.fg_stroke = Stroke::new(1.0, LIGHT_GREY);
        w.inactive.bg_fill = DARK_BLUE;
        w.inactive.weak_bg_fill = DARK_BLUE;
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0, WHITE);
        w.hovered.bg_fill = TRUE_BLUE;
        w.hovered.weak_bg_fill = TRUE_BLUE;
        w.hovered.bg_stroke = Stroke::new(1.0, BLUE);
        w.hovered.fg_stroke = Stroke::new(1.0, WHITE);
        w.active.bg_fill = PINK;
        w.active.weak_bg_fill = PINK;
        w.active.bg_stroke = Stroke::new(1.0, WHITE);
        w.active.fg_stroke = Stroke::new(1.0, BLACK);
        w.open.bg_fill = TRUE_BLUE;
        w.open.weak_bg_fill = TRUE_BLUE;
        w.open.bg_stroke = Stroke::new(1.0, BLUE);
        w.open.fg_stroke = Stroke::new(1.0, WHITE);
        for wv in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            wv.corner_radius = CornerRadius::ZERO;
            wv.expansion = 0.0;
        }
    });
}

// ---------------------------------------------------------------------------
// small custom widgets
// ---------------------------------------------------------------------------

/// A flat toggle-able button: filled with `on_color` when selected.
pub fn chip_button(ui: &mut egui::Ui, selected: bool, on_color: Color32, text: impl Into<String>) -> egui::Response {
    let text = text.into();
    let fg = if selected { BLACK } else { WHITE };
    let b = egui::Button::new(egui::RichText::new(text).color(fg))
        .fill(if selected { on_color } else { DARK_BLUE })
        .corner_radius(CornerRadius::ZERO);
    ui.add(b)
}

/// Section header bar (like PICO-8's editor title strips).
pub fn header(ui: &mut egui::Ui, text: &str, color: Color32) {
    let h = ui.spacing().interact_size.y;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, color);
    let font = ui.style().text_styles[&TextStyle::Body].clone();
    ui.painter().text(rect.left_center() + egui::vec2(6.0, 0.0), egui::Align2::LEFT_CENTER, text, font, BLACK);
}

/// Horizontal level meter.
pub fn meter(ui: &mut egui::Ui, level: f32, width: f32) {
    let h = 6.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::hover());
    draw_meter(ui.painter(), rect, level, false);
}

pub fn draw_meter(p: &egui::Painter, rect: egui::Rect, level: f32, vertical: bool) {
    p.rect_filled(rect, 0.0, BLACK);
    let db = if level > 1e-5 { 20.0 * level.log10() } else { -60.0 };
    let t = ((db + 48.0) / 48.0).clamp(0.0, 1.0);
    let segs = if vertical { (rect.height() / 4.0) as usize } else { (rect.width() / 4.0) as usize };
    let lit = (t * segs as f32).round() as usize;
    for i in 0..lit.min(segs) {
        let f = i as f32 / segs as f32;
        let c = if f > 0.9 { RED } else if f > 0.7 { YELLOW } else { GREEN };
        let r = if vertical {
            let y = rect.bottom() - (i as f32 + 1.0) * 4.0;
            egui::Rect::from_min_size(egui::pos2(rect.left(), y + 1.0), egui::vec2(rect.width(), 3.0))
        } else {
            let x = rect.left() + i as f32 * 4.0;
            egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(3.0, rect.height()))
        };
        p.rect_filled(r, 0.0, c);
    }
}

pub const NOTE_NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

pub fn note_name(key: u8) -> String {
    format!("{}{}", NOTE_NAMES[(key % 12) as usize], key as i32 / 12 - 1)
}

pub fn is_black(key: u8) -> bool {
    matches!(key % 12, 1 | 3 | 6 | 8 | 10)
}
