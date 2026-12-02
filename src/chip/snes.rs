//! Sony S-DSP (SNES sound) emulation.
//!
//! * Samples are stored BRR-compressed (9-byte blocks, 4-bit ADPCM with the
//!   four hardware prediction filters) and decoded exactly like the DSP does,
//!   so they carry the characteristic BRR quantisation grit.
//! * Voices run at the native 32 kHz rate with the 14-bit pitch register and
//!   4-point Gaussian interpolation (the famous "muffled" SNES sound).
//! * Hardware ADSR envelope with the real rate table.
//! * Echo unit with 16 ms delay steps, feedback and the 8-tap FIR filter.

use std::sync::{Arc, OnceLock};

pub const DSP_RATE: f64 = 32000.0;

/// Hardware rate table: number of 32 kHz samples between envelope steps.
/// Index 0 = never.
pub const RATE_TABLE: [u32; 32] = [
    0, 2048, 1536, 1280, 1024, 768, 640, 512, 384, 320, 256, 192, 160, 128, 96, 80, 64, 48, 40,
    32, 24, 20, 16, 12, 10, 8, 6, 5, 4, 3, 2, 1,
];

/// 512-entry Gaussian interpolation table (11-bit fixed point).
/// Generated to closely match the DSP ROM table (peak 0x519, taps sum ~2048).
pub fn gauss_table() -> &'static [i32; 512] {
    static T: OnceLock<[i32; 512]> = OnceLock::new();
    T.get_or_init(|| {
        let sigma = 0.6305f64;
        let mut raw = [0f64; 512];
        for (j, r) in raw.iter_mut().enumerate() {
            // distance (in samples) from the interpolation point
            let d = (512.0 - j as f64) / 256.0;
            let g = (-(d * d) / (2.0 * sigma * sigma)).exp();
            let floor = (-(4.0) / (2.0 * sigma * sigma)).exp();
            *r = (g - floor).max(0.0);
        }
        // normalise so that the 4 taps at fractional position 0 sum to 2048
        let sum0 = raw[255] + raw[511] + raw[256] + raw[0];
        let k = 2040.0 / sum0;
        let mut t = [0i32; 512];
        for j in 0..512 {
            t[j] = (raw[j] * k).round() as i32;
        }
        t
    })
}

// ---------------------------------------------------------------------------
// BRR
// ---------------------------------------------------------------------------

#[inline]
fn clamp16(v: i32) -> i32 {
    v.clamp(-32768, 32767)
}

/// Apply BRR prediction exactly as the DSP does. Returns the new 15-bit-wrapped sample.
#[inline]
fn brr_predict(nibble_scaled: i32, filter: u8, p1: i32, p2: i32) -> i32 {
    let mut s = nibble_scaled;
    match filter {
        0 => {}
        1 => s += p1 + ((-p1) >> 4),
        2 => s += (p1 << 1) + ((-((p1 << 1) + p1)) >> 5) - p2 + (p2 >> 4),
        _ => s += (p1 << 1) + ((-(p1 + (p1 << 2) + (p1 << 3))) >> 6) - p2 + (((p2 << 1) + p2) >> 4),
    }
    let s = clamp16(s);
    // the DSP keeps 15 bits: clip then shift left (wraps)
    ((s << 1) as i16 as i32) >> 1
}

#[inline]
fn scale_nibble(n: i32, shift: u8) -> i32 {
    // n is a signed 4-bit value
    if shift <= 12 {
        (n << shift) >> 1
    } else {
        // invalid shift ranges produce -2048 or 0 on hardware
        if n < 0 { -2048 } else { 0 }
    }
}

/// Encode PCM (i16 range, as i32) into BRR blocks. `len` must be a multiple of 16.
/// Brute-forces the best shift/filter per block using the real decoder.
pub fn brr_encode(pcm: &[i32], loop_start: Option<usize>) -> Vec<[u8; 9]> {
    let mut blocks = Vec::new();
    let mut p1 = 0i32;
    let mut p2 = 0i32;
    let nblocks = pcm.len() / 16;
    for b in 0..nblocks {
        let src = &pcm[b * 16..b * 16 + 16];
        // filter 0 is forced on the first block and on the loop block for clean restarts
        let force0 = b == 0 || loop_start == Some(b * 16);
        let mut best: Option<(i64, [u8; 9], i32, i32)> = None;
        for filter in 0u8..4 {
            if force0 && filter != 0 {
                continue;
            }
            for shift in 0u8..=12 {
                let mut q1 = p1;
                let mut q2 = p2;
                let mut err = 0i64;
                let mut block = [0u8; 9];
                block[0] = (shift << 4) | (filter << 2);
                for (i, &target) in src.iter().enumerate() {
                    // prediction without the nibble
                    let pred = brr_predict(0, filter, q1, q2);
                    let wanted = (target >> 1) - pred; // samples are stored 15-bit
                    // find nibble whose scaled value best approximates `wanted`
                    let step = if shift == 0 { 1 } else { 1i32 << (shift - 1) };
                    let mut n = if shift == 0 { (wanted * 2).clamp(-8, 7) } else {
                        ((wanted as f64) / step as f64).round() as i32
                    };
                    n = n.clamp(-8, 7);
                    // evaluate n and neighbours (wrap/clip makes this non-monotonic)
                    let mut best_n = n;
                    let mut best_e = i64::MAX;
                    for cand in [n - 1, n, n + 1] {
                        if !(-8..=7).contains(&cand) {
                            continue;
                        }
                        let s = brr_predict(scale_nibble(cand, shift), filter, q1, q2);
                        let e = ((s << 1) - target) as i64;
                        let e = e * e;
                        if e < best_e {
                            best_e = e;
                            best_n = cand;
                        }
                    }
                    let s = brr_predict(scale_nibble(best_n, shift), filter, q1, q2);
                    err += best_e;
                    q2 = q1;
                    q1 = s;
                    let nib = (best_n & 0xF) as u8;
                    if i % 2 == 0 {
                        block[1 + i / 2] |= nib << 4;
                    } else {
                        block[1 + i / 2] |= nib;
                    }
                }
                if best.as_ref().is_none_or(|(e, ..)| err < *e) {
                    best = Some((err, block, q1, q2));
                }
            }
        }
        let (_, mut block, q1, q2) = best.unwrap();
        p1 = q1;
        p2 = q2;
        if b == nblocks - 1 {
            block[0] |= 1; // end flag
            if loop_start.is_some() {
                block[0] |= 2; // loop flag
            }
        }
        blocks.push(block);
    }
    blocks
}

/// Decode BRR blocks to 16-bit PCM exactly like the DSP (output is the 15-bit value << 1).
pub fn brr_decode(blocks: &[[u8; 9]]) -> Vec<i16> {
    let mut out = Vec::with_capacity(blocks.len() * 16);
    let mut p1 = 0i32;
    let mut p2 = 0i32;
    for block in blocks {
        let shift = block[0] >> 4;
        let filter = (block[0] >> 2) & 3;
        for i in 0..16 {
            let byte = block[1 + i / 2];
            let nib = if i % 2 == 0 { byte >> 4 } else { byte & 0xF };
            let n = ((nib as i8) << 4 >> 4) as i32;
            let s = brr_predict(scale_nibble(n, shift), filter, p1, p2);
            p2 = p1;
            p1 = s;
            out.push((s << 1) as i16);
        }
    }
    out
}

/// A sample stored in "ARAM": BRR blocks plus the decoded result used for playback.
#[derive(Debug)]
pub struct BrrSample {
    pub name: String,
    pub pcm: Vec<i16>,
    pub loop_start: Option<usize>,
    /// Frequency (Hz) produced at pitch register 0x1000.
    pub base_freq: f64,
    pub brr_bytes: usize,
    /// the compressed data itself (what a real SNES stores in ARAM)
    pub blocks: Vec<[u8; 9]>,
}

impl BrrSample {
    /// Build from float PCM (-1..1) sampled at 32 kHz. Length is padded to 16.
    pub fn from_f32(name: impl Into<String>, pcm: &[f32], loop_start: Option<usize>, base_freq: f64) -> Self {
        let mut v: Vec<i32> = pcm.iter().map(|s| (s.clamp(-1.0, 1.0) * 30000.0) as i32).collect();
        while v.len() % 16 != 0 {
            v.push(0);
        }
        // a few blocks of silence for non-looping samples so the voice ends cleanly
        if loop_start.is_none() {
            v.extend(std::iter::repeat_n(0, 32));
        }
        let blocks = brr_encode(&v, loop_start);
        Self::from_blocks(name, blocks, loop_start, base_freq)
    }

    /// Rebuild from stored BRR blocks (e.g. when loading a project).
    pub fn from_blocks(name: impl Into<String>, blocks: Vec<[u8; 9]>, loop_start: Option<usize>, base_freq: f64) -> Self {
        let pcm = brr_decode(&blocks);
        Self { name: name.into(), pcm, loop_start, base_freq, brr_bytes: blocks.len() * 9, blocks }
    }
}

// ---------------------------------------------------------------------------
// Voice
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EnvMode {
    Attack,
    Decay,
    Sustain,
    Release,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Adsr {
    /// 0..15
    pub attack: u8,
    /// 0..7
    pub decay: u8,
    /// 0..7 (level = (sl+1)/8)
    pub sustain_level: u8,
    /// 0..31 (0 = hold forever)
    pub sustain_rate: u8,
    /// 0..31 linear release rate used at key-off (31 = hardware instant ~2ms)
    pub release: u8,
}

impl Default for Adsr {
    fn default() -> Self {
        Self { attack: 15, decay: 7, sustain_level: 7, sustain_rate: 0, release: 20 }
    }
}

impl Adsr {
    pub fn attack_ms(&self) -> f32 {
        if self.attack == 15 {
            return 2.0 * 1000.0 / 32000.0;
        }
        let rate = RATE_TABLE[(self.attack * 2 + 1) as usize] as f32;
        rate * 64.0 / 32.0 // 64 steps of +32, in ms
    }
    pub fn decay_ms(&self) -> f32 {
        let rate = RATE_TABLE[(self.decay * 2 + 16) as usize] as f32;
        // approx steps needed for exponential decay from 0x7FF to sustain level
        let target = (self.sustain_level as f32 + 1.0) / 8.0;
        let steps = (-(target.ln()) * 256.0).max(1.0);
        rate * steps / 32.0
    }
    pub fn sustain_ms(&self) -> Option<f32> {
        let r = RATE_TABLE[self.sustain_rate as usize];
        if r == 0 { None } else { Some(r as f32 * 256.0 * 7.6 / 32.0) }
    }
    pub fn release_ms(&self) -> f32 {
        let r = RATE_TABLE[self.release.max(1) as usize] as f32;
        r * 64.0 / 32.0
    }
}

#[derive(Clone, Debug)]
pub struct SnesVoice {
    sample: Arc<BrrSample>,
    pub pitch: u16,
    /// 0..127
    pub volume: i32,
    pos: usize,
    frac: u32,
    env: i32,
    env_mode: EnvMode,
    env_counter: u32,
    adsr: Adsr,
    // 32 kHz -> output rate conversion
    clock: f64,
    step: f64,
    prev_out: f32,
    cur_out: f32,
    /// optional sample-and-hold "crunch": hold each 32k sample this many extra ticks
    pub finished: bool,
}

impl SnesVoice {
    pub fn new(sample: Arc<BrrSample>, adsr: Adsr, output_rate: f64) -> Self {
        Self {
            sample,
            pitch: 0x1000,
            volume: 127,
            pos: 0,
            frac: 0,
            env: 0,
            env_mode: EnvMode::Attack,
            env_counter: 0,
            adsr,
            clock: 0.0,
            step: DSP_RATE / output_rate,
            prev_out: 0.0,
            cur_out: 0.0,
            finished: false,
        }
    }

    pub fn set_pitch_for_freq(&mut self, freq: f64) {
        let p = (freq / self.sample.base_freq * 4096.0).round();
        self.pitch = p.clamp(1.0, 0x3FFF as f64) as u16;
    }

    pub fn key_off(&mut self) {
        if self.env_mode != EnvMode::Off {
            self.env_mode = EnvMode::Release;
        }
    }

    pub fn envelope(&self) -> f32 {
        self.env as f32 / 2047.0
    }

    #[inline]
    fn sample_at(&self, idx: isize) -> i32 {
        let pcm = &self.sample.pcm;
        if idx < 0 {
            return 0;
        }
        let idx = idx as usize;
        if idx < pcm.len() {
            pcm[idx] as i32
        } else if let Some(ls) = self.sample.loop_start {
            let ll = pcm.len() - ls;
            if ll == 0 { 0 } else { pcm[ls + (idx - ls) % ll] as i32 }
        } else {
            0
        }
    }

    fn tick_envelope(&mut self) {
        let rate_index = match self.env_mode {
            EnvMode::Attack => {
                if self.adsr.attack >= 15 {
                    31
                } else {
                    (self.adsr.attack * 2 + 1) as usize
                }
            }
            EnvMode::Decay => (self.adsr.decay * 2 + 16) as usize,
            EnvMode::Sustain => self.adsr.sustain_rate as usize,
            EnvMode::Release => self.adsr.release.max(1) as usize,
            EnvMode::Off => return,
        };
        let period = RATE_TABLE[rate_index & 31];
        if period == 0 {
            return;
        }
        self.env_counter += 1;
        if self.env_counter < period {
            return;
        }
        self.env_counter = 0;
        match self.env_mode {
            EnvMode::Attack => {
                self.env += if self.adsr.attack >= 15 { 1024 } else { 32 };
                if self.env >= 0x7E0 {
                    self.env = self.env.min(0x7FF);
                    self.env_mode = EnvMode::Decay;
                }
            }
            EnvMode::Decay => {
                self.env -= ((self.env - 1) >> 8) + 1;
                if (self.env >> 8) <= self.adsr.sustain_level as i32 {
                    self.env_mode = EnvMode::Sustain;
                }
            }
            EnvMode::Sustain => {
                self.env -= ((self.env - 1) >> 8) + 1;
            }
            EnvMode::Release => {
                self.env -= 32;
            }
            EnvMode::Off => {}
        }
        if self.env <= 0 {
            self.env = 0;
            if matches!(self.env_mode, EnvMode::Release | EnvMode::Sustain) {
                self.env_mode = EnvMode::Off;
                self.finished = true;
            }
        }
    }

    /// Produce one 32 kHz DSP sample (float, roughly -1..1).
    fn dsp_tick(&mut self) -> f32 {
        self.tick_envelope();
        if self.env_mode == EnvMode::Off && self.env == 0 {
            self.finished = true;
            return 0.0;
        }
        let g = gauss_table();
        let i = (self.frac >> 4) as usize & 0xFF;
        let p = self.pos as isize;
        let s0 = self.sample_at(p - 3);
        let s1 = self.sample_at(p - 2);
        let s2 = self.sample_at(p - 1);
        let s3 = self.sample_at(p);
        let mut out = (g[255 - i] * s0) >> 11;
        out += (g[511 - i] * s1) >> 11;
        out += (g[256 + i] * s2) >> 11;
        out = clamp16(out);
        out += (g[i] * s3) >> 11;
        out = clamp16(out) & !1;
        let out = (out * self.env) >> 11;
        let out = (out * self.volume) >> 7;

        // advance pitch counter
        self.frac += self.pitch as u32;
        let adv = (self.frac >> 12) as usize;
        self.frac &= 0xFFF;
        self.pos += adv;
        let len = self.sample.pcm.len();
        if self.pos >= len + 3 {
            match self.sample.loop_start {
                Some(ls) => {
                    let ll = len - ls;
                    if ll > 0 {
                        while self.pos >= len {
                            self.pos -= ll;
                        }
                    }
                }
                None => {
                    self.finished = true;
                    self.env_mode = EnvMode::Off;
                    self.env = 0;
                }
            }
        }
        out as f32 / 32768.0
    }

    /// Render one output-rate sample (resampled from 32 kHz by linear interpolation).
    #[inline]
    pub fn run(&mut self) -> f32 {
        self.clock += self.step;
        while self.clock >= 1.0 {
            self.clock -= 1.0;
            self.prev_out = self.cur_out;
            self.cur_out = self.dsp_tick();
        }
        let t = self.clock as f32;
        self.prev_out + (self.cur_out - self.prev_out) * t
    }
}

// ---------------------------------------------------------------------------
// Echo
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Echo {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    pos: usize,
    len: usize,
    hist_l: [f32; 8],
    hist_r: [f32; 8],
    hist_pos: usize,
    clock: f64,
    step: f64,
    in_acc_l: f32,
    in_acc_r: f32,
    in_n: u32,
    prev: (f32, f32),
    cur: (f32, f32),
}

impl Echo {
    pub fn new(output_rate: f64) -> Self {
        let max = 15 * 512 + 16;
        Self {
            buf_l: vec![0.0; max],
            buf_r: vec![0.0; max],
            pos: 0,
            len: 4,
            hist_l: [0.0; 8],
            hist_r: [0.0; 8],
            hist_pos: 0,
            clock: 0.0,
            step: DSP_RATE / output_rate,
            in_acc_l: 0.0,
            in_acc_r: 0.0,
            in_n: 0,
            prev: (0.0, 0.0),
            cur: (0.0, 0.0),
        }
    }

    pub fn clear(&mut self) {
        self.buf_l.iter_mut().for_each(|x| *x = 0.0);
        self.buf_r.iter_mut().for_each(|x| *x = 0.0);
        self.hist_l = [0.0; 8];
        self.hist_r = [0.0; 8];
    }

    /// `delay` = EDL (0..15, 16 ms steps), `feedback` -1..1, `fir` 8 coefficients (/128).
    /// Input is the echo send, output is the wet echo signal.
    #[inline]
    pub fn run(&mut self, in_l: f32, in_r: f32, delay: u8, feedback: f32, fir: &[i8; 8]) -> (f32, f32) {
        self.in_acc_l += in_l;
        self.in_acc_r += in_r;
        self.in_n += 1;
        self.clock += self.step;
        while self.clock >= 1.0 {
            self.clock -= 1.0;
            let n = self.in_n.max(1) as f32;
            let (il, ir) = (self.in_acc_l / n, self.in_acc_r / n);
            self.in_acc_l = 0.0;
            self.in_acc_r = 0.0;
            self.in_n = 0;
            self.prev = self.cur;
            self.cur = self.dsp_tick(il, ir, delay, feedback, fir);
        }
        let t = self.clock as f32;
        (
            self.prev.0 + (self.cur.0 - self.prev.0) * t,
            self.prev.1 + (self.cur.1 - self.prev.1) * t,
        )
    }

    fn dsp_tick(&mut self, il: f32, ir: f32, delay: u8, feedback: f32, fir: &[i8; 8]) -> (f32, f32) {
        let want = if delay == 0 { 4 } else { delay.min(15) as usize * 512 };
        if want != self.len {
            self.len = want;
            if self.pos >= self.len {
                self.pos = 0;
            }
        }
        // read oldest sample from the ring buffer into FIR history
        let rl = self.buf_l[self.pos];
        let rr = self.buf_r[self.pos];
        self.hist_pos = (self.hist_pos + 1) & 7;
        self.hist_l[self.hist_pos] = rl;
        self.hist_r[self.hist_pos] = rr;
        let mut fl = 0.0;
        let mut fr = 0.0;
        for (k, &c) in fir.iter().enumerate() {
            // coefficient 0 applies to the oldest sample, 7 to the newest
            let h = (self.hist_pos + 1 + k) & 7;
            fl += self.hist_l[h] * c as f32 / 128.0;
            fr += self.hist_r[h] * c as f32 / 128.0;
        }
        // write input + feedback, with hardware-style clipping
        self.buf_l[self.pos] = (il + fl * feedback).clamp(-1.0, 1.0);
        self.buf_r[self.pos] = (ir + fr * feedback).clamp(-1.0, 1.0);
        self.pos += 1;
        if self.pos >= self.len {
            self.pos = 0;
        }
        (fl, fr)
    }
}

/// Classic FIR presets used by SNES games.
pub const FIR_PRESETS: [(&str, [i8; 8]); 4] = [
    ("FLAT", [127, 0, 0, 0, 0, 0, 0, 0]),
    ("SOFT", [0x0C, 0x21, 0x2B, 0x2B, 0x13, -2, -13, -7]),
    ("BRIGHT", [0x58, -65, -37, -16, -2, 7, 12, 12]),
    ("DARK", [0x18, 0x18, 0x18, 0x18, 0x10, 0x08, 0x04, 0x00]),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brr_roundtrip_is_close() {
        let pcm: Vec<i32> = (0..256)
            .map(|i| ((i as f64 / 32.0 * std::f64::consts::TAU).sin() * 20000.0) as i32)
            .collect();
        let blocks = brr_encode(&pcm, Some(0));
        let dec = brr_decode(&blocks);
        let err: f64 = pcm
            .iter()
            .zip(dec.iter())
            .map(|(a, b)| ((*a - *b as i32) as f64).powi(2))
            .sum::<f64>()
            / pcm.len() as f64;
        assert!(err.sqrt() < 600.0, "rms error too high: {}", err.sqrt());
    }

    #[test]
    fn gauss_sums() {
        let g = gauss_table();
        for i in 0..256 {
            let s = g[255 - i] + g[511 - i] + g[256 + i] + g[i];
            assert!((1900..=2100).contains(&s), "sum {s} at {i}");
        }
    }
}

/// Simulate the hardware envelope (for drawing). Key is held for `hold_ms`,
/// returns `points` evenly spaced values over `total_ms`.
pub fn simulate_adsr(adsr: Adsr, hold_ms: f32, total_ms: f32, points: usize) -> Vec<f32> {
    let sample = std::sync::Arc::new(BrrSample { name: "sim".into(), pcm: vec![1; 16], loop_start: Some(0), base_freq: 1.0, brr_bytes: 0, blocks: vec![] });
    let mut v = SnesVoice::new(sample, adsr, DSP_RATE);
    let total = (total_ms / 1000.0 * DSP_RATE as f32) as usize;
    let hold = (hold_ms / 1000.0 * DSP_RATE as f32) as usize;
    let every = (total / points.max(1)).max(1);
    let mut out = Vec::with_capacity(points);
    for i in 0..total {
        if i == hold {
            v.key_off();
        }
        v.tick_envelope();
        if i % every == 0 {
            out.push(v.env as f32 / 2047.0);
        }
    }
    out
}
