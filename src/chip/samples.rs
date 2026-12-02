//! Built-in sample bank. Every sample is synthesised at startup, then pushed
//! through the real BRR encoder/decoder (SNES) or DPCM encoder (NES) so it
//! carries the authentic compression artefacts.

use super::nes::{dpcm_encode, DMC_PERIODS, CPU_CLOCK};
use super::snes::{BrrSample, DSP_RATE};
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SampleId {
    // tonal
    Square,
    Pulse25,
    Pulse12,
    Saw,
    Triangle,
    Sine,
    Organ,
    Strings,
    Choir,
    Brass,
    EPiano,
    Pluck,
    Bell,
    Marimba,
    Flute,
    Bass,
    SuperSaw,
    Harp,
    // drums
    Kick,
    Snare,
    Clap,
    HatClosed,
    HatOpen,
    Crash,
    Tom,
    Rim,
    Cowbell,
    Shaker,
    /// a sample imported by the user, stored in the project (see `project::UserSample`)
    User(u32),
}

impl SampleId {
    pub const TONAL: [SampleId; 18] = [
        SampleId::Square,
        SampleId::Pulse25,
        SampleId::Pulse12,
        SampleId::Saw,
        SampleId::Triangle,
        SampleId::Sine,
        SampleId::Organ,
        SampleId::Strings,
        SampleId::Choir,
        SampleId::Brass,
        SampleId::EPiano,
        SampleId::Pluck,
        SampleId::Bell,
        SampleId::Marimba,
        SampleId::Flute,
        SampleId::Bass,
        SampleId::SuperSaw,
        SampleId::Harp,
    ];
    pub const DRUMS: [SampleId; 10] = [
        SampleId::Kick,
        SampleId::Snare,
        SampleId::Clap,
        SampleId::HatClosed,
        SampleId::HatOpen,
        SampleId::Crash,
        SampleId::Tom,
        SampleId::Rim,
        SampleId::Cowbell,
        SampleId::Shaker,
    ];

    pub fn all() -> impl Iterator<Item = SampleId> {
        Self::TONAL.into_iter().chain(Self::DRUMS)
    }

    pub fn name(self) -> &'static str {
        match self {
            SampleId::Square => "SQUARE",
            SampleId::Pulse25 => "PULSE 25",
            SampleId::Pulse12 => "PULSE 12",
            SampleId::Saw => "SAW",
            SampleId::Triangle => "TRIANGLE",
            SampleId::Sine => "SINE",
            SampleId::Organ => "ORGAN",
            SampleId::Strings => "STRINGS",
            SampleId::Choir => "CHOIR",
            SampleId::Brass => "BRASS",
            SampleId::EPiano => "E.PIANO",
            SampleId::Pluck => "PLUCK",
            SampleId::Bell => "BELL",
            SampleId::Marimba => "MARIMBA",
            SampleId::Flute => "FLUTE",
            SampleId::Bass => "BASS",
            SampleId::SuperSaw => "SUPERSAW",
            SampleId::Harp => "HARP",
            SampleId::Kick => "KICK",
            SampleId::Snare => "SNARE",
            SampleId::Clap => "CLAP",
            SampleId::HatClosed => "HAT CL",
            SampleId::HatOpen => "HAT OP",
            SampleId::Crash => "CRASH",
            SampleId::Tom => "TOM",
            SampleId::Rim => "RIM",
            SampleId::Cowbell => "COWBELL",
            SampleId::Shaker => "SHAKER",
            SampleId::User(_) => "MY SAMPLE",
        }
    }

    pub fn is_drum(self) -> bool {
        Self::DRUMS.contains(&self)
    }
}

pub struct SampleBank {
    brr: Vec<(SampleId, Arc<BrrSample>)>,
    dpcm: Vec<(SampleId, Arc<Vec<u8>>)>,
}

impl SampleBank {
    pub fn brr(&self, id: SampleId) -> Arc<BrrSample> {
        self.brr.iter().find(|(i, _)| *i == id).map(|(_, s)| s.clone()).unwrap_or_else(|| self.brr[0].1.clone())
    }
    pub fn dpcm(&self, id: SampleId) -> Arc<Vec<u8>> {
        self.dpcm
            .iter()
            .find(|(i, _)| *i == id)
            .map(|(_, s)| s.clone())
            .unwrap_or_else(|| self.dpcm[0].1.clone())
    }
    pub fn total_brr_bytes(&self) -> usize {
        self.brr.iter().map(|(_, s)| s.brr_bytes).sum()
    }
}

pub fn bank() -> &'static SampleBank {
    static B: OnceLock<SampleBank> = OnceLock::new();
    B.get_or_init(build_bank)
}

/// Pitch at which drum samples play back unmodified.
pub const DRUM_BASE_KEY: u8 = 60;

pub fn midi_freq(key: f64) -> f64 {
    440.0 * 2f64.powf((key - 69.0) / 12.0)
}

fn build_bank() -> SampleBank {
    let ids: Vec<SampleId> = SampleId::all().collect();
    // Encode in parallel threads: BRR brute-force encoding is the slow part.
    let handles: Vec<_> = ids
        .iter()
        .map(|&id| std::thread::spawn(move || (id, Arc::new(make_brr(id)))))
        .collect();
    let brr = handles.into_iter().map(|h| h.join().unwrap()).collect();

    let dpcm_rate = CPU_CLOCK / DMC_PERIODS[15] as f64;
    let dpcm = SampleId::DRUMS
        .iter()
        .map(|&id| {
            let pcm = drum_pcm(id, dpcm_rate);
            (id, Arc::new(dpcm_encode(&pcm, 64)))
        })
        .collect();
    SampleBank { brr, dpcm }
}

// ---------------------------------------------------------------------------
// synthesis helpers
// ---------------------------------------------------------------------------

/// One cycle (or `cycles` cycles) of an additive waveform of length `len`.
fn additive(len: usize, cycles: f64, harmonics: &dyn Fn(usize) -> f64) -> Vec<f64> {
    let maxh = (len as f64 / cycles / 2.0).floor() as usize - 1;
    let mut out = vec![0.0; len];
    for h in 1..=maxh {
        let a = harmonics(h);
        if a == 0.0 {
            continue;
        }
        for (i, o) in out.iter_mut().enumerate() {
            *o += a * (TAU * h as f64 * cycles * i as f64 / len as f64).sin();
        }
    }
    out
}

fn normalize(v: &mut [f64], peak: f64) {
    let m = v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    if m > 0.0 {
        v.iter_mut().for_each(|x| *x *= peak / m);
    }
}

fn to_f32(v: &[f64]) -> Vec<f32> {
    v.iter().map(|&x| x as f32).collect()
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    }
}

fn pulse_harm(duty: f64) -> impl Fn(usize) -> f64 {
    move |h| (std::f64::consts::PI * h as f64 * duty).sin() / h as f64
}

/// Looping single-cycle sample.
fn single_cycle(name: &'static str, len: usize, h: &dyn Fn(usize) -> f64) -> BrrSample {
    let mut w = additive(len, 1.0, h);
    normalize(&mut w, 0.9);
    BrrSample::from_f32(name, &to_f32(&w), Some(0), DSP_RATE / len as f64)
}

/// Multi-cycle loop of `len` samples where the base cycle is `cycle` samples:
/// layers of the same wave at slightly different integer cycle counts give a chorus.
fn ensemble(name: &'static str, len: usize, cycle: usize, layers: &[(f64, f64)], h: &dyn Fn(usize) -> f64) -> BrrSample {
    let base_cycles = (len / cycle) as f64;
    let mut out = vec![0.0; len];
    for &(dc, gain) in layers {
        let w = additive(len, base_cycles + dc, h);
        for (o, x) in out.iter_mut().zip(w) {
            *o += x * gain;
        }
    }
    normalize(&mut out, 0.9);
    BrrSample::from_f32(name, &to_f32(&out), Some(0), DSP_RATE / cycle as f64)
}

/// Decaying sample with an evolving spectrum, ending in a looped cycle.
/// `amp(h, t)` gives the amplitude of harmonic `h` at time `t` seconds.
fn evolving(name: &'static str, cycle: usize, attack_cycles: usize, loop_tail: bool, amp: &dyn Fn(f64, f64) -> f64, partials: &[f64]) -> BrrSample {
    let len = cycle * attack_cycles;
    let mut out = vec![0.0; len];
    let f0 = 1.0 / cycle as f64; // cycles per sample
    for (i, o) in out.iter_mut().enumerate() {
        let t = i as f64 / DSP_RATE;
        let mut s = 0.0;
        for &p in partials {
            if p * f0 >= 0.48 {
                continue;
            }
            s += amp(p, t) * (TAU * p * f0 * i as f64).sin();
        }
        *o = s;
    }
    normalize(&mut out, 0.92);
    let loop_start = if loop_tail { Some(len - cycle) } else { None };
    BrrSample::from_f32(name, &to_f32(&out), loop_start, DSP_RATE / cycle as f64)
}

fn make_brr(id: SampleId) -> BrrSample {
    let name = id.name();
    match id {
        SampleId::Square => single_cycle(name, 64, &pulse_harm(0.5)),
        SampleId::Pulse25 => single_cycle(name, 64, &pulse_harm(0.25)),
        SampleId::Pulse12 => single_cycle(name, 64, &pulse_harm(0.125)),
        SampleId::Saw => single_cycle(name, 64, &|h| 1.0 / h as f64),
        SampleId::Triangle => single_cycle(name, 64, &|h| {
            if h % 2 == 0 { 0.0 } else { let s = if (h / 2) % 2 == 0 { 1.0 } else { -1.0 }; s / (h * h) as f64 }
        }),
        SampleId::Sine => single_cycle(name, 32, &|h| if h == 1 { 1.0 } else { 0.0 }),
        SampleId::Organ => single_cycle(name, 64, &|h| match h {
            1 => 1.0,
            2 => 0.8,
            3 => 0.6,
            4 => 0.5,
            6 => 0.3,
            8 => 0.35,
            10 => 0.12,
            12 => 0.1,
            _ => 0.0,
        }),
        SampleId::Strings => ensemble(name, 4096, 64, &[(0.0, 1.0), (1.0, 0.8), (-1.0, 0.6)], &|h| {
            1.0 / (h as f64).powf(1.35)
        }),
        SampleId::Choir => ensemble(name, 4096, 64, &[(0.0, 1.0), (1.0, 0.7)], &|h| {
            // "aah" formant-ish spectral envelope relative to the harmonic number
            let f = h as f64;
            let fm = |c: f64, w: f64| (-((f - c) * (f - c)) / (2.0 * w * w)).exp();
            0.6 * fm(1.5, 1.0) + 1.0 * fm(3.0, 1.2) + 0.5 * fm(6.0, 1.5) + 0.15 * fm(11.0, 2.0)
        }),
        SampleId::Brass => evolving(name, 64, 160, true, &|h, t| {
            let bright = 1.0 + 1.8 * (-t * 9.0).exp();
            let swell = (t * 60.0).min(1.0);
            swell * (1.0 / h).powf(2.2 / bright)
        }, &(1..=24).map(|x| x as f64).collect::<Vec<_>>()),
        SampleId::EPiano => evolving(name, 64, 600, true, &|h, t| {
            let env = (-t * 2.2).exp() * 0.9 + 0.1;
            let tine = if h == 1.0 { 1.0 } else if h == 2.0 { 0.25 * (-t * 3.0).exp() } else if h == 7.0 { 0.35 * (-t * 25.0).exp() } else if h == 3.0 { 0.1 * (-t * 5.0).exp() } else { 0.0 };
            env * tine
        }, &[1.0, 2.0, 3.0, 7.0]),
        SampleId::Pluck => evolving(name, 64, 500, true, &|h, t| {
            (1.0 / h) * (-t * (1.5 + h * h * 0.9)).exp() * 0.95 + if h == 1.0 { 0.04 } else { 0.0 }
        }, &(1..=28).map(|x| x as f64).collect::<Vec<_>>()),
        SampleId::Harp => evolving(name, 64, 700, true, &|h, t| {
            (1.0 / (h * h)) * (-t * (1.2 + h * 0.6)).exp() + if h == 1.0 { 0.02 } else { 0.0 }
        }, &(1..=12).map(|x| x as f64).collect::<Vec<_>>()),
        SampleId::Bell => evolving(name, 64, 900, false, &|h, t| {
            let (a, d) = match h {
                x if x < 1.5 => (1.0, 1.3),
                x if x < 2.5 => (0.6, 2.0),
                x if x < 3.0 => (0.5, 2.5),
                x if x < 5.5 => (0.35, 4.0),
                _ => (0.25, 7.0),
            };
            a * (-t * d).exp()
        }, &[1.0, 2.0, 2.76, 5.40, 8.93]),
        SampleId::Marimba => evolving(name, 64, 300, false, &|h, t| {
            if h < 1.5 { (-t * 7.0).exp() } else if h < 5.0 { 0.35 * (-t * 25.0).exp() } else { 0.15 * (-t * 60.0).exp() }
        }, &[1.0, 3.93, 9.2]),
        SampleId::Flute => {
            // 64 cycles of a soft wave with baked-in breath noise
            let len = 4096;
            let mut w = additive(len, 64.0, &|h| match h { 1 => 1.0, 2 => 0.18, 3 => 0.06, _ => 0.0 });
            let mut rng = Rng(0x1234_5678);
            let mut lp = 0.0;
            for x in w.iter_mut() {
                lp += 0.25 * (rng.next() - lp);
                *x += lp * 0.18;
            }
            normalize(&mut w, 0.9);
            BrrSample::from_f32(name, &to_f32(&w), Some(0), DSP_RATE / 64.0)
        }
        SampleId::Bass => single_cycle(name, 128, &|h| {
            let saw = 1.0 / h as f64;
            saw * (-(h as f64) / 9.0).exp() + if h == 1 { 0.6 } else { 0.0 }
        }),
        SampleId::SuperSaw => ensemble(name, 4096, 64, &[(0.0, 1.0), (1.0, 0.8), (-1.0, 0.8), (2.0, 0.4)], &|h| {
            1.0 / h as f64
        }),
        _ => {
            let pcm = drum_pcm(id, DSP_RATE);
            BrrSample::from_f32(name, &pcm, None, midi_freq(DRUM_BASE_KEY as f64))
        }
    }
}

/// Synthesised drum sounds at an arbitrary sample rate.
pub fn drum_pcm(id: SampleId, sr: f64) -> Vec<f32> {
    let seed = SampleId::all().position(|x| x == id).unwrap_or(0) as u64;
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 ^ seed);
    let secs = match id {
        SampleId::Kick => 0.35,
        SampleId::Snare => 0.25,
        SampleId::Clap => 0.3,
        SampleId::HatClosed => 0.06,
        SampleId::HatOpen => 0.35,
        SampleId::Crash => 1.1,
        SampleId::Tom => 0.4,
        SampleId::Rim => 0.05,
        SampleId::Cowbell => 0.25,
        SampleId::Shaker => 0.12,
        _ => 0.2,
    };
    let n = (secs * sr) as usize;
    let mut out = vec![0.0f64; n];
    let mut phase = 0.0;
    let mut phase2 = 0.0;
    let mut hp_prev_in = 0.0;
    let mut hp_prev_out = 0.0;
    let mut lp = 0.0;
    for (i, o) in out.iter_mut().enumerate() {
        let t = i as f64 / sr;
        let noise = rng.next();
        // simple highpassed noise for metallic sounds
        let hp = 0.85 * (hp_prev_out + noise - hp_prev_in);
        hp_prev_in = noise;
        hp_prev_out = hp;
        *o = match id {
            SampleId::Kick => {
                let f = 45.0 + 130.0 * (-t * 28.0).exp();
                phase += TAU * f / sr;
                phase.sin() * (-t * 9.0).exp() + noise * 0.25 * (-t * 180.0).exp()
            }
            SampleId::Snare => {
                let f = 185.0 + 60.0 * (-t * 40.0).exp();
                phase += TAU * f / sr;
                lp += 0.5 * (noise - lp);
                phase.sin() * 0.55 * (-t * 22.0).exp() + lp * 0.9 * (-t * 13.0).exp()
            }
            SampleId::Clap => {
                let burst = [0.0, 0.011, 0.022, 0.034];
                let mut e = 0.0f64;
                for b in burst {
                    if t >= b {
                        e = e.max((-(t - b) * if b > 0.03 { 14.0 } else { 120.0 }).exp());
                    }
                }
                lp += 0.6 * (hp - lp);
                lp * e * 1.4
            }
            SampleId::HatClosed => hp * (-t * 70.0).exp(),
            SampleId::HatOpen => hp * (-t * 9.0).exp(),
            SampleId::Crash => {
                phase += TAU * 3200.0 / sr;
                phase2 += TAU * 4870.0 / sr;
                (hp * 0.9 + 0.12 * phase.sin().signum() * phase2.sin().signum()) * (-t * 3.5).exp()
            }
            SampleId::Tom => {
                let f = 110.0 + 70.0 * (-t * 18.0).exp();
                phase += TAU * f / sr;
                phase.sin() * (-t * 8.0).exp() + noise * 0.1 * (-t * 60.0).exp()
            }
            SampleId::Rim => {
                phase += TAU * 1700.0 / sr;
                phase2 += TAU * 480.0 / sr;
                (phase.sin() * 0.6 + phase2.sin() * 0.6 + hp * 0.3) * (-t * 90.0).exp()
            }
            SampleId::Cowbell => {
                phase += TAU * 540.0 / sr;
                phase2 += TAU * 800.0 / sr;
                let sq = |p: f64| if p.sin() >= 0.0 { 1.0 } else { -1.0 };
                lp += 0.35 * ((sq(phase) + sq(phase2)) * 0.5 - lp);
                lp * ((-t * 30.0).exp() * 0.6 + (-t * 8.0).exp() * 0.4)
            }
            SampleId::Shaker => {
                let env = (t * 60.0).min(1.0) * (-t * 30.0).exp();
                hp * env
            }
            _ => 0.0,
        };
    }
    let mut v = out;
    normalize(&mut v, 0.95);
    to_f32(&v)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bank_builds() {
        let b = bank();
        for id in SampleId::all() {
            let s = b.brr(id);
            assert!(!s.pcm.is_empty(), "{:?}", id);
            assert!(s.pcm.iter().any(|&x| x.abs() > 1000), "{:?} silent", id);
        }
        // a real SNES has 64 KB of ARAM; we're a bit more generous but should be in the ballpark
        assert!(b.total_brr_bytes() < 256 * 1024, "{}", b.total_brr_bytes());
    }
}
