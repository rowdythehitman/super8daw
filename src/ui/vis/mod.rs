//! Pop-out visualizer rendered at NES resolution (256x240) and scaled up
//! with nearest-neighbour filtering. Lives in its own OS window (falls back
//! to an in-app window where multiple windows aren't supported).

mod fb;
mod game;

use super::theme;
use crate::engine::Shared;
use crate::project::{ChannelKind, Project, BAR, PPQ};
use eframe::egui::{self, Color32, TextureHandle, TextureOptions, ViewportBuilder, ViewportClass, ViewportId};
use fb::*;
use std::collections::VecDeque;
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Scope,
    Stereo,
    Spectrum,
    Waterfall,
    Channels,
    Game,
}

impl Mode {
    pub const ALL: [Mode; 6] = [Mode::Scope, Mode::Stereo, Mode::Spectrum, Mode::Waterfall, Mode::Channels, Mode::Game];
    pub fn short(self) -> &'static str {
        match self {
            Mode::Scope => "SCOPE",
            Mode::Stereo => "STEREO",
            Mode::Spectrum => "SPECTRUM",
            Mode::Waterfall => "WATERFALL",
            Mode::Channels => "CHANNELS",
            Mode::Game => "GAME",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Mode::Scope => "SCOPE",
            Mode::Stereo => "STEREO",
            Mode::Spectrum => "SPECTRUM",
            Mode::Waterfall => "WATERFALL",
            Mode::Channels => "CHANNELS",
            Mode::Game => "BIT RUNNER",
        }
    }
}

/// Musical events the visualizer reacts to.
#[derive(Clone, Copy, Debug)]
pub enum Hit {
    Kick,
    Snare,
    Hat,
    Crash,
    Tom,
    Bass,
    Melody(f32),
    Other,
}

pub struct ChanInfo {
    pub name: String,
    pub color: u8,
    pub is_drums: bool,
    pub level: f32,
    pub pitch: Option<f32>,
    pub pads: Vec<String>,
}

pub struct Snapshot {
    pub samples: Vec<[f32; 2]>,
    pub chans: Vec<ChanInfo>,
    pub playing: bool,
    pub pos: f64,
    pub bpm: f32,
    pub sr: f32,
    pub has_drums: bool,
}

pub struct Vis {
    pub open: bool,
    pub mode: Mode,
    pub pixel_perfect: bool,
    fullscreen: bool,
    fb: Fb,
    tex: Option<TextureHandle>,
    prev_trig: Vec<u32>,
    spec_peak: Vec<f32>,
    spec_smooth: Vec<f32>,
    waterfall: Vec<u8>,
    hist: Vec<VecDeque<Option<f32>>>,
    pad_flash: Vec<Vec<f32>>,
    game: game::Game,
}

impl Default for Vis {
    fn default() -> Self {
        Self {
            open: false,
            mode: Mode::Game,
            pixel_perfect: true,
            fullscreen: false,
            fb: Fb::new(),
            tex: None,
            prev_trig: vec![],
            spec_peak: vec![0.0; 32],
            spec_smooth: vec![0.0; 64],
            waterfall: vec![0; (W * WF_H) as usize],
            hist: vec![],
            pad_flash: vec![],
            game: game::Game::default(),
        }
    }
}

const WF_H: i32 = 200;

fn classify_pad(name: &str, idx: usize) -> Hit {
    let n = name.to_uppercase();
    if n.contains("KICK") || n.contains("BD") || n.contains("BASS DRUM") {
        Hit::Kick
    } else if n.contains("SNARE") || n.contains("CLAP") || n.contains("RIM") {
        Hit::Snare
    } else if n.contains("HAT") || n.contains("SHAKER") || n.contains("HH") {
        Hit::Hat
    } else if n.contains("CRASH") || n.contains("CYM") || n.contains("RIDE") {
        Hit::Crash
    } else if n.contains("TOM") {
        Hit::Tom
    } else {
        match idx {
            0 => Hit::Kick,
            1 => Hit::Snare,
            2 | 3 => Hit::Hat,
            _ => Hit::Other,
        }
    }
}

impl Vis {
    fn gather(&mut self, project: &Project, shared: &Shared, playing: bool) -> (Snapshot, Vec<Hit>, Vec<(usize, u8)>) {
        let samples = shared.scope.lock().map(|s| s.latest(crate::engine::SCOPE_LEN)).unwrap_or_default();
        let n = project.channels.len().min(crate::engine::MAX_METERS);
        // new channels (or first open): start from the current counters, don't replay old hits
        let known = self.prev_trig.len();
        self.prev_trig.truncate(n);
        for i in known..n {
            self.prev_trig.push(shared.chan_trig[i].load(Ordering::Relaxed));
        }
        let mut hits = vec![];
        let mut chan_hits = vec![];
        let mut chans = vec![];
        for (i, ch) in project.channels.iter().take(n).enumerate() {
            let trig = shared.chan_trig[i].load(Ordering::Relaxed);
            let pitch = f32::from_bits(shared.chan_pitch[i].load(Ordering::Relaxed));
            let pads: Vec<String> = match &ch.kind {
                ChannelKind::Drums(k) => k.pads.iter().map(|p| p.name.clone()).collect(),
                _ => vec![],
            };
            if trig >> 8 != self.prev_trig[i] >> 8 {
                let key = (trig & 0xFF) as u8;
                chan_hits.push((i, key));
                if !ch.mute {
                    hits.push(match &ch.kind {
                        ChannelKind::Drums(_) => classify_pad(pads.get(key as usize).map(|s| s.as_str()).unwrap_or(""), key as usize),
                        _ if key < 55 => Hit::Bass,
                        _ => Hit::Melody(key as f32),
                    });
                }
            }
            self.prev_trig[i] = trig;
            chans.push(ChanInfo {
                name: ch.name.clone(),
                color: from_pico(ch.color),
                is_drums: ch.is_drums(),
                level: shared.meter(i),
                pitch: if pitch.is_nan() { None } else { Some(pitch) },
                pads,
            });
        }
        let snap = Snapshot {
            samples,
            has_drums: chans.iter().any(|c| c.is_drums),
            chans,
            playing,
            pos: shared.pos(),
            bpm: project.bpm,
            sr: shared.sample_rate.load(Ordering::Relaxed) as f32,
        };
        (snap, hits, chan_hits)
    }

    fn render(&mut self, snap: &Snapshot, hits: &[Hit], chan_hits: &[(usize, u8)], dt: f32) {
        // channel history is tracked in every mode so switching is seamless
        self.hist.resize_with(snap.chans.len(), VecDeque::new);
        self.pad_flash.resize_with(snap.chans.len(), Vec::new);
        for (i, c) in snap.chans.iter().enumerate() {
            let h = &mut self.hist[i];
            h.push_back(c.pitch);
            while h.len() > 120 {
                h.pop_front();
            }
            let f = &mut self.pad_flash[i];
            f.resize(c.pads.len().max(1), 0.0);
            f.iter_mut().for_each(|x| *x = (*x - dt * 4.0).max(0.0));
        }
        for &(ci, key) in chan_hits {
            if let Some(f) = self.pad_flash.get_mut(ci) {
                if (key as usize) < f.len() {
                    f[key as usize] = 1.0;
                } else if !f.is_empty() {
                    f[0] = 1.0;
                }
            }
        }
        self.game.update(snap, hits, dt);
        match self.mode {
            Mode::Scope => self.draw_scope(snap),
            Mode::Stereo => self.draw_stereo(snap),
            Mode::Spectrum => self.draw_spectrum(snap, dt),
            Mode::Waterfall => self.draw_waterfall(snap),
            Mode::Channels => self.draw_channels(snap),
            Mode::Game => self.game.draw(&mut self.fb, snap),
        }
    }

    fn hud(&mut self, title: &str, snap: &Snapshot) {
        let f = &mut self.fb;
        f.rect(0, 0, W, 11, DBLUE);
        f.text(4, 3, title, WHITE);
        let bar = (snap.pos / BAR as f64) as i64 + 1;
        let beat = ((snap.pos % BAR as f64) / PPQ as f64) as i64 + 1;
        let s = format!("{:03}:{}  {:.0} BPM", bar, beat, snap.bpm);
        let w = Fb::text_width(&s, 1);
        f.text(W - 4 - w, 3, &s, if snap.playing { GOLD } else { LGREY });
    }

    fn draw_scope(&mut self, snap: &Snapshot) {
        self.fb.clear(BLACK);
        let f = &mut self.fb;
        for y in (24..H).step_by(24) {
            f.dots_h(y, 4, NAVY);
        }
        for x in (0..W).step_by(32) {
            let mut y = 12;
            while y < H {
                f.pset(x, y, NAVY);
                y += 4;
            }
        }
        let mid = 128;
        f.dots_h(mid, 2, DBLUE);
        let mono: Vec<f32> = snap.samples.iter().map(|s| (s[0] + s[1]) * 0.5).collect();
        let show = 512usize;
        if mono.len() >= show * 2 {
            // trigger on a rising zero crossing so the waveform stands still
            let end = mono.len() - show;
            let mut start = end;
            for i in (1..end).rev() {
                if mono[i - 1] < 0.0 && mono[i] >= 0.0 {
                    start = i;
                    break;
                }
                if end - i > show {
                    break;
                }
            }
            let mut prev: Option<(i32, i32)> = None;
            for x in 0..W {
                let s = mono[start + (x as usize * show / W as usize)];
                let y = (mid as f32 - s * 100.0).round() as i32;
                if let Some((px, py)) = prev {
                    f.line(px, py, x, y, LGREEN);
                }
                prev = Some((x, y));
            }
        }
        self.hud("SCOPE", snap);
    }

    fn draw_stereo(&mut self, snap: &Snapshot) {
        self.fb.clear(BLACK);
        let n = snap.samples.len();
        let show = 512.min(n);
        let tail = &snap.samples[n - show..];
        for (ch, top, col, label) in [(0usize, 16, REDPINK, "L"), (1, 84, SKY, "R")] {
            let f = &mut self.fb;
            let mid = top + 30;
            f.dots_h(mid, 2, NAVY);
            f.text(4, top + 2, label, col);
            let mut prev = None;
            for x in 0..W {
                let s = tail.get(x as usize * show / W as usize).map(|v| v[ch]).unwrap_or(0.0);
                let y = (mid as f32 - s * 28.0).round() as i32;
                if let Some((px, py)) = prev {
                    f.line(px, py, x, y, col);
                }
                prev = Some((x, y));
            }
        }
        // goniometer (mid/side rotated 45 degrees)
        let f = &mut self.fb;
        let (cx, cy, r) = (128, 192, 44);
        f.frame(cx - r - 1, cy - r - 1, 2 * r + 3, 2 * r + 3, NAVY);
        f.line(cx - r, cy, cx + r, cy, NAVY);
        f.line(cx, cy - r, cx, cy + r, NAVY);
        let mut corr_num = 0.0f32;
        let (mut el, mut er) = (0.0f32, 0.0f32);
        for s in tail {
            let (l, rr) = (s[0], s[1]);
            corr_num += l * rr;
            el += l * l;
            er += rr * rr;
            let x = cx + ((rr - l) * 0.707 * r as f32 * 1.4) as i32;
            let y = cy - ((l + rr) * 0.707 * r as f32 * 1.4) as i32;
            if (x - cx).abs() <= r && (y - cy).abs() <= r {
                f.pset(x, y, GOLD);
            }
        }
        let corr = if el * er > 1e-9 { corr_num / (el * er).sqrt() } else { 0.0 };
        // L/R level bars
        let rms = |e: f32| (e / show.max(1) as f32).sqrt();
        for (i, e) in [el, er].into_iter().enumerate() {
            let h = ((rms(e) * 3.0).min(1.0) * 88.0) as i32;
            let x = if i == 0 { 40 } else { 208 };
            f.frame(x - 1, cy - r - 1, 10, 2 * r + 3, NAVY);
            for y in 0..h {
                if y % 3 != 2 {
                    let c = if y > 75 { RED } else if y > 55 { GOLD } else { LGREEN };
                    f.rect(x, cy + r - y, 8, 1, c);
                }
            }
            f.text(x + 2, cy + r + 4, if i == 0 { "L" } else { "R" }, LGREY);
        }
        f.text(4, 148, "CORR", LGREY);
        f.text(4, 155, &format!("{:+.2}", corr), if corr < 0.0 { RED } else { LGREEN });
        f.text(cx - 20, cy - r - 9, "M", LGREY);
        f.text(cx + r - 4, cy - 3, "S", LGREY);
        self.hud("STEREO", snap);
    }

    fn bands(&self, snap: &Snapshot, count: usize) -> Vec<f32> {
        // 4096 points = ~12 Hz bins, enough to separate bass notes
        let n = 4096;
        let len = snap.samples.len();
        if len < n {
            return vec![0.0; count];
        }
        let mut re: Vec<f32> = (0..n)
            .map(|i| {
                let s = snap.samples[len - n + i];
                let w = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (n - 1) as f32).cos();
                (s[0] + s[1]) * 0.5 * w
            })
            .collect();
        let mut im = vec![0.0f32; n];
        fft(&mut re, &mut im);
        let sr = snap.sr.max(8000.0);
        let (f_lo, f_hi) = (40.0f32, (sr / 2.0).min(16000.0));
        (0..count)
            .map(|b| {
                let a = f_lo * (f_hi / f_lo).powf(b as f32 / count as f32);
                let z = f_lo * (f_hi / f_lo).powf((b + 1) as f32 / count as f32);
                let i0 = ((a / sr * n as f32) as usize).max(1);
                let i1 = ((z / sr * n as f32) as usize).max(i0 + 1).min(n / 2);
                let mut m = 0.0f32;
                for i in i0..i1 {
                    m = m.max((re[i] * re[i] + im[i] * im[i]).sqrt());
                }
                let db = 20.0 * (m / (n as f32 / 4.0) + 1e-9).log10();
                ((db + 66.0) / 66.0).clamp(0.0, 1.0)
            })
            .collect()
    }

    fn draw_spectrum(&mut self, snap: &Snapshot, dt: f32) {
        let b = self.bands(snap, 32);
        self.fb.clear(BLACK);
        let f = &mut self.fb;
        let base = 224;
        let max_h = 196;
        for (i, &v) in b.iter().enumerate() {
            let x = i as i32 * 8;
            let h = (v * max_h as f32) as i32;
            let mut y = 0;
            while y < h {
                let t = y as f32 / max_h as f32;
                let c = if t > 0.85 { RED } else if t > 0.65 { GOLD } else if t > 0.4 { LGREEN } else { GREEN };
                f.rect(x + 1, base - y - 3, 6, 3, c);
                y += 4;
            }
            let pk = &mut self.spec_peak[i];
            *pk = if v > *pk { v } else { (*pk - dt * 0.5).max(0.0) };
            let py = base - (*pk * max_h as f32) as i32 - 4;
            f.rect(x + 1, py, 6, 1, WHITE);
        }
        for (label, hz) in [("100", 100.0f32), ("1K", 1000.0), ("10K", 10000.0)] {
            let sr = snap.sr.max(8000.0);
            let t = (hz / 40.0).ln() / ((sr / 2.0).min(16000.0) / 40.0).ln();
            let x = (t * 256.0) as i32;
            f.text(x - 4, 230, label, LGREY);
        }
        self.hud("SPECTRUM", snap);
    }

    fn draw_waterfall(&mut self, snap: &Snapshot) {
        let b = self.bands(snap, 64);
        // smooth a little so it reads like a spectrogram, not noise
        for (s, v) in self.spec_smooth.iter_mut().zip(&b) {
            *s = *s * 0.3 + v * 0.7;
        }
        let ramp = [BLACK, NAVY, DBLUE, PURPLE, MAGENTA, REDPINK, ORANGERED, ORANGE, GOLD, TAN, WHITE];
        // scroll up one row
        let w = W as usize;
        self.waterfall.copy_within(w.., 0);
        let last = (WF_H as usize - 1) * w;
        for (i, &v) in self.spec_smooth.iter().enumerate() {
            let c = ramp[((v * v * (ramp.len() - 1) as f32).round() as usize).min(ramp.len() - 1)];
            for k in 0..4 {
                self.waterfall[last + i * 4 + k] = c;
            }
        }
        self.fb.clear(BLACK);
        let top = 16;
        for y in 0..WF_H {
            let row = (y as usize) * w;
            let dst = ((top + y) * W) as usize;
            self.fb.px[dst..dst + w].copy_from_slice(&self.waterfall[row..row + w]);
        }
        for (i, &c) in ramp.iter().enumerate() {
            self.fb.rect(4 + i as i32 * 8, 226, 8, 6, c);
        }
        self.fb.text(100, 227, "LOW", LGREY);
        self.fb.text(232, 227, "HIGH", LGREY);
        self.hud("WATERFALL", snap);
    }

    fn draw_channels(&mut self, snap: &Snapshot) {
        self.fb.clear(BLACK);
        let rows = snap.chans.len().clamp(1, 10) as i32;
        let row_h = ((H - 16) / rows).min(30);
        for (i, c) in snap.chans.iter().take(10).enumerate() {
            let y = 14 + i as i32 * row_h;
            let f = &mut self.fb;
            f.rect(0, y, 3, row_h - 2, c.color);
            let name: String = c.name.chars().take(10).collect();
            f.text(6, y + 2, &name, c.color);
            // level bar
            let lvl = (c.level * 2.0).min(1.0);
            let segs = (lvl * 15.0) as i32;
            for s in 0..15 {
                let col = if s < segs { if s > 12 { RED } else if s > 9 { GOLD } else { LGREEN } } else { NAVY };
                f.rect(6 + s * 4, y + 10, 3, 4, col);
            }
            if c.is_drums {
                // pad lights
                let flashes = self.pad_flash.get(i).cloned().unwrap_or_default();
                for (p, fl) in flashes.iter().enumerate().take(12) {
                    let x = 74 + p as i32 * 15;
                    let col = if *fl > 0.5 { WHITE } else if *fl > 0.05 { c.color } else { NAVY };
                    f.rect(x, y + 2, 13, 8, col);
                    if let Some(n) = c.pads.get(p) {
                        let short: String = n.chars().take(3).collect();
                        f.text(x, y + 12, &short, if *fl > 0.05 { WHITE } else { GREY });
                    }
                }
            } else {
                let note = c.pitch.map(|p| theme::note_name(p.round().clamp(0.0, 127.0) as u8)).unwrap_or_else(|| "---".into());
                f.text(74, y + 2, &note, if c.pitch.is_some() { WHITE } else { GREY });
                // pitch history trail
                let (x0, x1) = (100, 252);
                let hist = &self.hist[i];
                let vals: Vec<f32> = hist.iter().flatten().copied().collect();
                let (lo, hi) = vals.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
                let span = (hi - lo).max(6.0);
                let mid = (hi + lo) / 2.0;
                f.rect(x0, y, x1 - x0, row_h - 3, NAVY);
                let n = hist.len().max(1) as i32;
                let mut prev: Option<(i32, i32)> = None;
                for (k, v) in hist.iter().enumerate() {
                    let x = x0 + (k as i32 * (x1 - x0)) / n;
                    match v {
                        Some(p) => {
                            let t = (p - mid) / span;
                            let yy = y + (row_h - 4) / 2 - (t * (row_h - 6) as f32) as i32;
                            if let Some((px, py)) = prev {
                                f.line(px, py, x, yy, c.color);
                            } else {
                                f.pset(x, yy, c.color);
                            }
                            prev = Some((x, yy));
                        }
                        None => prev = None,
                    }
                }
            }
        }
        self.hud("CHANNELS", snap);
    }

    fn upload(&mut self, ctx: &egui::Context) -> egui::TextureId {
        let img = egui::ColorImage::from_rgba_unmultiplied([W as usize, H as usize], &self.fb.to_rgba());
        match &mut self.tex {
            Some(t) => t.set(img, TextureOptions::NEAREST),
            None => self.tex = Some(ctx.load_texture("super8_vis", img, TextureOptions::NEAREST)),
        }
        self.tex.as_ref().unwrap().id()
    }

    /// Draw the window contents: the scaled screen plus a small control strip.
    fn window_ui(&mut self, ui: &mut egui::Ui, tex: egui::TextureId) {
        let strip_h = ui.spacing().interact_size.y + 6.0;
        let avail = ui.available_rect_before_wrap();
        let screen_area = egui::Rect::from_min_max(avail.min, egui::pos2(avail.right(), avail.bottom() - strip_h));
        ui.painter().rect_filled(screen_area, 0.0, Color32::BLACK);
        let s = (screen_area.width() / W as f32).min(screen_area.height() / H as f32);
        // integer scaling keeps every NES pixel the same size
        let ppp = ui.ctx().pixels_per_point();
        let scale = if self.pixel_perfect && s * ppp >= 1.0 { (s * ppp).floor() / ppp } else { s };
        let size = egui::vec2(W as f32 * scale, H as f32 * scale);
        let min = ((screen_area.center() - size / 2.0) * ppp).round() / ppp;
        let rect = egui::Rect::from_min_size(min, size);
        ui.painter().image(tex, rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        let resp = ui.interact(screen_area, ui.scope_id().with("vis_screen"), egui::Sense::click());
        if resp.double_clicked() {
            self.fullscreen = !self.fullscreen;
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        }
        if resp.clicked() {
            // click the screen to cycle modes
            let i = Mode::ALL.iter().position(|m| *m == self.mode).unwrap_or(0);
            self.mode = Mode::ALL[(i + 1) % Mode::ALL.len()];
        }
        resp.on_hover_text("CLICK: NEXT MODE   DOUBLE CLICK: FULLSCREEN   1-6 / ARROWS: PICK MODE");

        let strip = egui::Rect::from_min_max(egui::pos2(avail.left(), avail.bottom() - strip_h), avail.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(strip.shrink2(egui::vec2(4.0, 3.0))), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(2.0, 3.0);
                ui.spacing_mut().button_padding = egui::vec2(3.0, 3.0);
                for (i, m) in Mode::ALL.iter().enumerate() {
                    if theme::chip_button(ui, self.mode == *m, theme::PINK, m.short()).on_hover_text(format!("{}  (KEY {})", m.label(), i + 1)).clicked() {
                        self.mode = *m;
                    }
                }
                ui.add_space(4.0);
                let label = if self.pixel_perfect { format!("{:.0}X", scale * ppp) } else { "FIT".to_string() };
                if theme::chip_button(ui, self.pixel_perfect, theme::LAVENDER, label)
                    .on_hover_text("PIXEL PERFECT (WHOLE-NUMBER SCALE) OR STRETCH TO FIT THE WINDOW")
                    .clicked()
                {
                    self.pixel_perfect = !self.pixel_perfect;
                }
            });
        });
        ui.input(|i| {
            for (k, key) in [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5, egui::Key::Num6].iter().enumerate() {
                if i.key_pressed(*key) {
                    self.mode = Mode::ALL[k];
                }
            }
            let i0 = Mode::ALL.iter().position(|m| *m == self.mode).unwrap_or(0);
            if i.key_pressed(egui::Key::ArrowRight) {
                self.mode = Mode::ALL[(i0 + 1) % Mode::ALL.len()];
            }
            if i.key_pressed(egui::Key::ArrowLeft) {
                self.mode = Mode::ALL[(i0 + Mode::ALL.len() - 1) % Mode::ALL.len()];
            }
        });
    }
}

/// Render + show the visualizer window (call once per frame from the root viewport).
pub fn show(app: &mut super::App, ctx: &egui::Context) {
    if !app.vis.open {
        return;
    }
    let playing = app.is_playing();
    let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.05);
    let (snap, hits, chan_hits) = app.vis.gather(&app.project, &app.audio.shared, playing);
    let vis = &mut app.vis;
    vis.render(&snap, &hits, &chan_hits, dt);
    let tex = vis.upload(ctx);
    if crate::platform::mobile() {
        // phones: the visualizer takes over the whole screen
        let screen = ctx.viewport_rect();
        egui::Area::new(egui::Id::unique("super8_vis_full")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            ui.set_min_size(screen.size());
            ui.painter().rect_filled(screen, 0.0, theme::NIGHT);
            let inner = ctx.content_rect().shrink(4.0);
            ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| vis.window_ui(ui, tex));
            let h = ui.spacing().interact_size.y + 8.0;
            let close = egui::Rect::from_min_size(egui::pos2(inner.right() - 110.0, inner.top() + 4.0), egui::vec2(106.0, h));
            if ui.put(close, egui::Button::new(egui::RichText::new("X CLOSE").color(theme::BLACK)).fill(theme::YELLOW)).clicked() {
                vis.open = false;
            }
        });
        ctx.request_repaint();
        return;
    }
    ctx.show_viewport_immediate(
        ViewportId::from_hash_of("super8_visualizer"),
        ViewportBuilder::default()
            .with_title("SUPER8 VISUALIZER")
            .with_inner_size([528.0, 520.0])
            .with_min_inner_size([272.0, 290.0]),
        |ui, class| {
            if class == ViewportClass::EmbeddedWindow {
                ui.set_min_size(egui::vec2(512.0, 510.0));
                vis.window_ui(ui, tex);
            } else {
                egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::NIGHT)).show(ui, |ui| vis.window_ui(ui, tex));
                if ui.input(|i| i.viewport().close_requested()) {
                    vis.open = false;
                }
            }
        },
    );
    ctx.request_repaint();
}

/// In-place iterative radix-2 FFT (n must be a power of two).
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let nr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = nr;
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fft_finds_a_sine() {
        let n = 1024;
        let mut re: Vec<f32> = (0..n).map(|i| (std::f32::consts::TAU * 64.0 * i as f32 / n as f32).sin()).collect();
        let mut im = vec![0.0; n];
        fft(&mut re, &mut im);
        let mags: Vec<f32> = (0..n / 2).map(|i| (re[i] * re[i] + im[i] * im[i]).sqrt()).collect();
        let peak = mags.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).unwrap().0;
        assert_eq!(peak, 64);
    }

    #[test]
    fn pad_classification() {
        assert!(matches!(classify_pad("KICK", 5), Hit::Kick));
        assert!(matches!(classify_pad("DMC SNARE", 0), Hit::Snare));
        assert!(matches!(classify_pad("HAT OP", 0), Hit::Hat));
        assert!(matches!(classify_pad("PAD 7", 0), Hit::Kick));
    }
}
