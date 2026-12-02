//! 256x240 indexed-colour framebuffer (NES resolution) with tiny drawing
//! primitives, a 3x5 pixel font and string-art sprites.

pub const W: i32 = 256;
pub const H: i32 = 240;

/// A selection of the classic NES (2C02) palette.
pub const PAL: [u32; 24] = [
    0x000000, // 0 black
    0xFCFCFC, // 1 white
    0xBCBCBC, // 2 light grey
    0x7C7C7C, // 3 grey
    0x3CBCFC, // 4 sky blue
    0x0078F8, // 5 blue
    0x0000BC, // 6 dark blue
    0x000058, // 7 navy (night)
    0x6844FC, // 8 purple
    0xD800CC, // 9 magenta
    0xF878F8, // 10 pink
    0xE40058, // 11 red-pink
    0xD82800, // 12 red
    0xF83800, // 13 orange-red
    0xFCA044, // 14 orange
    0xF8B800, // 15 gold
    0xF8D878, // 16 tan
    0x881400, // 17 brown
    0xC84C0C, // 18 brick
    0x00A800, // 19 green
    0x58D854, // 20 light green
    0x005800, // 21 dark green
    0x00E8D8, // 22 cyan
    0x008888, // 23 teal
];

pub const BLACK: u8 = 0;
pub const WHITE: u8 = 1;
pub const LGREY: u8 = 2;
pub const GREY: u8 = 3;
pub const SKY: u8 = 4;
pub const BLUE: u8 = 5;
pub const DBLUE: u8 = 6;
pub const NAVY: u8 = 7;
pub const PURPLE: u8 = 8;
pub const MAGENTA: u8 = 9;
pub const PINK: u8 = 10;
pub const REDPINK: u8 = 11;
pub const RED: u8 = 12;
pub const ORANGERED: u8 = 13;
pub const ORANGE: u8 = 14;
pub const GOLD: u8 = 15;
pub const TAN: u8 = 16;
pub const BROWN: u8 = 17;
pub const BRICK: u8 = 18;
pub const GREEN: u8 = 19;
pub const LGREEN: u8 = 20;
pub const DGREEN: u8 = 21;
pub const CYAN: u8 = 22;
pub const TEAL: u8 = 23;

/// Map a PICO-8 colour index (used for channel colours) to the closest entry here.
pub fn from_pico(i: u8) -> u8 {
    [BLACK, NAVY, MAGENTA, DGREEN, BROWN, GREY, LGREY, WHITE, REDPINK, ORANGE, GOLD, LGREEN, SKY, PURPLE, PINK, TAN][(i & 15) as usize]
}

pub struct Fb {
    pub px: Vec<u8>,
}

impl Fb {
    pub fn new() -> Self {
        Self { px: vec![0; (W * H) as usize] }
    }

    pub fn clear(&mut self, c: u8) {
        self.px.iter_mut().for_each(|p| *p = c);
    }

    #[inline]
    pub fn pset(&mut self, x: i32, y: i32, c: u8) {
        if (0..W).contains(&x) && (0..H).contains(&y) {
            self.px[(y * W + x) as usize] = c;
        }
    }

    pub fn get(&self, x: i32, y: i32) -> u8 {
        if (0..W).contains(&x) && (0..H).contains(&y) { self.px[(y * W + x) as usize] } else { 0 }
    }

    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u8) {
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + w).min(W), (y + h).min(H));
        for yy in y0..y1 {
            let row = (yy * W) as usize;
            self.px[row + x0 as usize..row + x1.max(x0) as usize].iter_mut().for_each(|p| *p = c);
        }
    }

    pub fn frame(&mut self, x: i32, y: i32, w: i32, h: i32, c: u8) {
        self.rect(x, y, w, 1, c);
        self.rect(x, y + h - 1, w, 1, c);
        self.rect(x, y, 1, h, c);
        self.rect(x + w - 1, y, 1, h, c);
    }

    pub fn line(&mut self, mut x0: i32, mut y0: i32, x1: i32, y1: i32, c: u8) {
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            self.pset(x0, y0, c);
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }

    /// Dotted horizontal line.
    pub fn dots_h(&mut self, y: i32, step: i32, c: u8) {
        let mut x = 0;
        while x < W {
            self.pset(x, y, c);
            x += step;
        }
    }

    pub fn circle_fill(&mut self, cx: i32, cy: i32, r: i32, c: u8) {
        for y in -r..=r {
            let w = ((r * r - y * y) as f32).sqrt() as i32;
            self.rect(cx - w, cy + y, 2 * w + 1, 1, c);
        }
    }

    /// Draw text with the 3x5 font. Returns the width in pixels.
    pub fn text(&mut self, x: i32, y: i32, s: &str, c: u8) -> i32 {
        self.text_scaled(x, y, s, c, 1)
    }

    pub fn text_scaled(&mut self, x: i32, y: i32, s: &str, c: u8, scale: i32) -> i32 {
        let mut cx = x;
        for ch in s.chars() {
            let g = glyph(ch.to_ascii_uppercase());
            let w = g.first().map(|r| r.len()).unwrap_or(2) as i32;
            for (ry, row) in g.iter().enumerate() {
                for (rx, b) in row.bytes().enumerate() {
                    if b == b'#' {
                        self.rect(cx + rx as i32 * scale, y + ry as i32 * scale, scale, scale, c);
                    }
                }
            }
            cx += (w + 1) * scale;
        }
        cx - x - scale
    }

    pub fn text_width(s: &str, scale: i32) -> i32 {
        s.chars().map(|ch| (glyph(ch.to_ascii_uppercase()).first().map(|r| r.len()).unwrap_or(2) as i32 + 1) * scale).sum::<i32>() - scale
    }

    /// Text with a 1px drop shadow (NES HUD style).
    pub fn text_shadow(&mut self, x: i32, y: i32, s: &str, c: u8, scale: i32) -> i32 {
        self.text_scaled(x + scale, y + scale, s, BLACK, scale);
        self.text_scaled(x, y, s, c, scale)
    }

    pub fn text_center(&mut self, cx: i32, y: i32, s: &str, c: u8, scale: i32) {
        let w = Self::text_width(s, scale);
        self.text_shadow(cx - w / 2, y, s, c, scale);
    }

    /// Draw a string-art sprite. `map` converts a character to a colour (None = transparent).
    pub fn sprite(&mut self, x: i32, y: i32, art: &[&str], flip: bool, map: impl Fn(u8) -> Option<u8>) {
        for (ry, row) in art.iter().enumerate() {
            let n = row.len() as i32;
            for (rx, b) in row.bytes().enumerate() {
                if let Some(c) = map(b) {
                    let px = if flip { x + n - 1 - rx as i32 } else { x + rx as i32 };
                    self.pset(px, y + ry as i32, c);
                }
            }
        }
    }

    pub fn to_rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for &p in &self.px {
            let c = PAL[p as usize % PAL.len()];
            out.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8, 255]);
        }
        out
    }
}

fn glyph(c: char) -> &'static [&'static str] {
    match c {
        'A' => &[".#.", "#.#", "###", "#.#", "#.#"],
        'B' => &["##.", "#.#", "##.", "#.#", "##."],
        'C' => &[".##", "#..", "#..", "#..", ".##"],
        'D' => &["##.", "#.#", "#.#", "#.#", "##."],
        'E' => &["###", "#..", "##.", "#..", "###"],
        'F' => &["###", "#..", "##.", "#..", "#.."],
        'G' => &[".##", "#..", "#.#", "#.#", ".##"],
        'H' => &["#.#", "#.#", "###", "#.#", "#.#"],
        'I' => &["###", ".#.", ".#.", ".#.", "###"],
        'J' => &["..#", "..#", "..#", "#.#", ".#."],
        'K' => &["#.#", "#.#", "##.", "#.#", "#.#"],
        'L' => &["#..", "#..", "#..", "#..", "###"],
        'M' => &["#...#", "##.##", "#.#.#", "#...#", "#...#"],
        'N' => &["#..#", "##.#", "#.##", "#..#", "#..#"],
        'O' => &[".#.", "#.#", "#.#", "#.#", ".#."],
        'P' => &["##.", "#.#", "##.", "#..", "#.."],
        'Q' => &[".#.", "#.#", "#.#", "##.", ".##"],
        'R' => &["##.", "#.#", "##.", "#.#", "#.#"],
        'S' => &[".##", "#..", ".#.", "..#", "##."],
        'T' => &["###", ".#.", ".#.", ".#.", ".#."],
        'U' => &["#.#", "#.#", "#.#", "#.#", "###"],
        'V' => &["#.#", "#.#", "#.#", "#.#", ".#."],
        'W' => &["#...#", "#...#", "#.#.#", "##.##", "#...#"],
        'X' => &["#.#", "#.#", ".#.", "#.#", "#.#"],
        'Y' => &["#.#", "#.#", ".#.", ".#.", ".#."],
        'Z' => &["###", "..#", ".#.", "#..", "###"],
        '0' => &["###", "#.#", "#.#", "#.#", "###"],
        '1' => &[".#.", "##.", ".#.", ".#.", "###"],
        '2' => &["##.", "..#", ".#.", "#..", "###"],
        '3' => &["##.", "..#", ".#.", "..#", "##."],
        '4' => &["#.#", "#.#", "###", "..#", "..#"],
        '5' => &["###", "#..", "##.", "..#", "##."],
        '6' => &[".##", "#..", "###", "#.#", "###"],
        '7' => &["###", "..#", "..#", ".#.", ".#."],
        '8' => &["###", "#.#", "###", "#.#", "###"],
        '9' => &["###", "#.#", "###", "..#", "##."],
        '.' => &[".", ".", ".", ".", "#"],
        ':' => &[".", "#", ".", "#", "."],
        '-' => &["...", "...", "###", "...", "..."],
        '+' => &["...", ".#.", "###", ".#.", "..."],
        '/' => &["..#", "..#", ".#.", "#..", "#.."],
        '#' => &["#.#", "###", "#.#", "###", "#.#"],
        '%' => &["#.#", "..#", ".#.", "#..", "#.#"],
        '!' => &["#", "#", "#", ".", "#"],
        '?' => &["##.", "..#", ".#.", "...", ".#."],
        '(' => &[".#", "#.", "#.", "#.", ".#"],
        ')' => &["#.", ".#", ".#", ".#", "#."],
        'x' | '*' => &["...", "#.#", ".#.", "#.#", "..."],
        '<' => &["..#", ".#.", "#..", ".#.", "..#"],
        '>' => &["#..", ".#.", "..#", ".#.", "#.."],
        '\'' => &["#", "#", ".", ".", "."],
        ' ' => &["..", "..", "..", "..", ".."],
        _ => &["###", "#.#", "#.#", "#.#", "###"],
    }
}
