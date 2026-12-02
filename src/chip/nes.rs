//! Ricoh 2A03 (NES APU) channel emulation.
//!
//! Each channel is clocked in CPU cycles exactly like the hardware timers, so
//! pitches are quantised to the real period registers (high notes go slightly
//! out of tune just like on a real NES). Output is box-filtered (averaged)
//! over each output sample, and passed through the 2A03's non-linear DAC
//! curves.

pub const CPU_CLOCK: f64 = 1_789_773.0;

const DUTY: [[u8; 8]; 4] = [
    [0, 1, 0, 0, 0, 0, 0, 0], // 12.5%
    [0, 1, 1, 0, 0, 0, 0, 0], // 25%
    [0, 1, 1, 1, 1, 0, 0, 0], // 50%
    [1, 0, 0, 1, 1, 1, 1, 1], // 75% (25% inverted)
];

const TRI_SEQ: [u8; 32] = [
    15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11,
    12, 13, 14, 15,
];

/// NTSC noise timer periods in CPU cycles.
pub const NOISE_PERIODS: [u16; 16] = [
    4, 8, 16, 32, 64, 96, 128, 160, 202, 254, 380, 508, 762, 1016, 2034, 4068,
];

/// NTSC DMC rates in CPU cycles per output bit.
pub const DMC_PERIODS: [u16; 16] = [
    428, 380, 340, 320, 286, 254, 226, 214, 190, 160, 142, 128, 106, 84, 72, 54,
];

/// Pulse DAC: 95.88 / (8128 / n + 100)
fn pulse_dac(n: f32) -> f32 {
    if n <= 0.0 { 0.0 } else { 95.88 / (8128.0 / n + 100.0) }
}

/// Triangle/noise/DMC DAC with only one input active.
fn tnd_dac(weighted: f32) -> f32 {
    if weighted <= 0.0 { 0.0 } else { 159.79 / (1.0 / weighted + 100.0) }
}

// Precomputed DAC tables so the inner loops stay cheap.
struct Dac {
    pulse: [f32; 16],
    tri: [f32; 16],
    noise: [f32; 16],
    dmc: [f32; 128],
}

fn dac() -> &'static Dac {
    use std::sync::OnceLock;
    static D: OnceLock<Dac> = OnceLock::new();
    D.get_or_init(|| {
        let mut d = Dac { pulse: [0.0; 16], tri: [0.0; 16], noise: [0.0; 16], dmc: [0.0; 128] };
        for i in 0..16 {
            d.pulse[i] = pulse_dac(i as f32);
            d.tri[i] = tnd_dac(i as f32 / 8227.0);
            d.noise[i] = tnd_dac(i as f32 / 12241.0);
        }
        for i in 0..128 {
            d.dmc[i] = tnd_dac(i as f32 / 22638.0);
        }
        d
    })
}

/// Convert a frequency to a pulse timer period (11 bit).
pub fn pulse_period(freq: f64) -> u16 {
    let p = (CPU_CLOCK / (16.0 * freq) - 1.0).round();
    p.clamp(0.0, 2047.0) as u16
}

/// Convert a frequency to a triangle timer period (11 bit). Triangle is one octave lower.
pub fn tri_period(freq: f64) -> u16 {
    let p = (CPU_CLOCK / (32.0 * freq) - 1.0).round();
    p.clamp(0.0, 2047.0) as u16
}

#[derive(Clone, Debug)]
pub struct Pulse {
    pub period: u16,
    pub duty: u8,
    pub volume: u8,
    step: u8,
    counter: f64,
}

impl Default for Pulse {
    fn default() -> Self {
        Self { period: 400, duty: 2, volume: 0, step: 0, counter: 1.0 }
    }
}

impl Pulse {
    /// Writing the high period byte on hardware resets the sequencer phase.
    pub fn restart_phase(&mut self) {
        self.step = 0;
        self.counter = (self.period as f64 + 1.0) * 2.0;
    }

    #[inline]
    pub fn run(&mut self, cycles: f64) -> f32 {
        let d = dac();
        // Periods < 8 are silenced by the sweep unit on hardware.
        if self.period < 8 || self.volume == 0 {
            // keep timer running so phase stays continuous
            self.advance_silent(cycles);
            return 0.0;
        }
        let per = (self.period as f64 + 1.0) * 2.0;
        if self.counter > per {
            self.counter = per;
        }
        let on = d.pulse[self.volume.min(15) as usize];
        let duty = &DUTY[(self.duty & 3) as usize];
        let mut rem = cycles;
        let mut acc = 0.0f64;
        while rem > 0.0 {
            let c = self.counter.min(rem);
            if duty[self.step as usize] != 0 {
                acc += c;
            }
            self.counter -= c;
            rem -= c;
            if self.counter <= 1e-9 {
                self.counter += per;
                self.step = (self.step + 1) & 7;
            }
        }
        (acc / cycles) as f32 * on
    }

    fn advance_silent(&mut self, cycles: f64) {
        let per = (self.period.max(8) as f64 + 1.0) * 2.0;
        self.counter -= cycles;
        while self.counter <= 0.0 {
            self.counter += per;
            self.step = (self.step + 1) & 7;
        }
    }
}

#[derive(Clone, Debug)]
pub struct Triangle {
    pub period: u16,
    /// Triangle has no volume control on hardware: it is either running or halted.
    pub running: bool,
    step: u8,
    counter: f64,
}

impl Default for Triangle {
    fn default() -> Self {
        Self { period: 400, running: false, step: 0, counter: 1.0 }
    }
}

impl Triangle {
    #[inline]
    pub fn run(&mut self, cycles: f64) -> f32 {
        let d = dac();
        // Halted (or ultrasonic periods, which games avoid): output holds its level.
        if !self.running || self.period < 2 {
            return d.tri[TRI_SEQ[self.step as usize] as usize];
        }
        let per = self.period as f64 + 1.0;
        if self.counter > per {
            self.counter = per;
        }
        let mut rem = cycles;
        let mut acc = 0.0f64;
        while rem > 0.0 {
            let c = self.counter.min(rem);
            acc += c * d.tri[TRI_SEQ[self.step as usize] as usize] as f64;
            self.counter -= c;
            rem -= c;
            if self.counter <= 1e-9 {
                self.counter += per;
                self.step = (self.step + 1) & 31;
            }
        }
        (acc / cycles) as f32
    }
}

#[derive(Clone, Debug)]
pub struct Noise {
    /// Index into NOISE_PERIODS (0 = highest pitch).
    pub period_index: u8,
    /// "Mode 1": short 93-step sequence, metallic/tonal.
    pub short_mode: bool,
    pub volume: u8,
    lfsr: u16,
    counter: f64,
}

impl Default for Noise {
    fn default() -> Self {
        Self { period_index: 8, short_mode: false, volume: 0, lfsr: 1, counter: 4.0 }
    }
}

impl Noise {
    #[inline]
    fn clock_lfsr(&mut self) {
        let tap = if self.short_mode { 6 } else { 1 };
        let fb = (self.lfsr ^ (self.lfsr >> tap)) & 1;
        self.lfsr = (self.lfsr >> 1) | (fb << 14);
    }

    #[inline]
    pub fn run(&mut self, cycles: f64) -> f32 {
        let d = dac();
        let per = NOISE_PERIODS[(self.period_index & 15) as usize] as f64;
        if self.counter > per {
            self.counter = per;
        }
        let on = d.noise[self.volume.min(15) as usize] as f64;
        let mut rem = cycles;
        let mut acc = 0.0f64;
        while rem > 0.0 {
            let c = self.counter.min(rem);
            if self.lfsr & 1 == 0 {
                acc += c;
            }
            self.counter -= c;
            rem -= c;
            if self.counter <= 1e-9 {
                self.counter += per;
                self.clock_lfsr();
            }
        }
        (acc / cycles * on) as f32
    }
}

/// Delta modulation channel playing 1-bit delta encoded samples.
#[derive(Clone, Debug)]
pub struct Dmc {
    pub rate_index: u8,
    pub data: std::sync::Arc<Vec<u8>>,
    pub looping: bool,
    pub level: u8,
    byte_pos: usize,
    bit_pos: u8,
    pub playing: bool,
    counter: f64,
}

impl Dmc {
    pub fn new(data: std::sync::Arc<Vec<u8>>, rate_index: u8, start_level: u8) -> Self {
        Self {
            rate_index,
            data,
            looping: false,
            level: start_level.min(127),
            byte_pos: 0,
            bit_pos: 0,
            playing: true,
            counter: 1.0,
        }
    }

    #[inline]
    pub fn run(&mut self, cycles: f64) -> f32 {
        let d = dac();
        if !self.playing {
            return d.dmc[self.level as usize];
        }
        let per = DMC_PERIODS[(self.rate_index & 15) as usize] as f64;
        let mut rem = cycles;
        let mut acc = 0.0f64;
        while rem > 0.0 {
            let c = self.counter.min(rem);
            acc += c * d.dmc[self.level as usize] as f64;
            self.counter -= c;
            rem -= c;
            if self.counter <= 1e-9 {
                self.counter += per;
                self.clock_bit();
            }
        }
        (acc / cycles) as f32
    }

    fn clock_bit(&mut self) {
        if !self.playing {
            return;
        }
        let Some(&byte) = self.data.get(self.byte_pos) else {
            self.playing = false;
            return;
        };
        if (byte >> self.bit_pos) & 1 == 1 {
            if self.level <= 125 {
                self.level += 2;
            }
        } else if self.level >= 2 {
            self.level -= 2;
        }
        self.bit_pos += 1;
        if self.bit_pos == 8 {
            self.bit_pos = 0;
            self.byte_pos += 1;
            if self.byte_pos >= self.data.len() {
                if self.looping {
                    self.byte_pos = 0;
                } else {
                    self.playing = false;
                }
            }
        }
    }
}

/// Encode PCM (-1..1, already at the DMC playback rate) into 1-bit delta bytes.
pub fn dpcm_encode(pcm: &[f32], start_level: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(pcm.len() / 8 + 1);
    let mut level = start_level as i32;
    let mut byte = 0u8;
    let mut bit = 0;
    for &s in pcm {
        let target = (64.0 + s * 60.0).round() as i32;
        let up = target > level;
        if up {
            if level <= 125 {
                level += 2;
            }
            byte |= 1 << bit;
        } else if level >= 2 {
            level -= 2;
        }
        bit += 1;
        if bit == 8 {
            out.push(byte);
            byte = 0;
            bit = 0;
        }
    }
    if bit > 0 {
        out.push(byte);
    }
    out
}

/// One-pole filters modelling the NES output stage.
#[derive(Clone, Copy, Debug, Default)]
pub struct OnePole {
    prev_in: f32,
    prev_out: f32,
}

impl OnePole {
    #[inline]
    pub fn highpass(&mut self, x: f32, coef: f32) -> f32 {
        let y = coef * (self.prev_out + x - self.prev_in);
        self.prev_in = x;
        self.prev_out = y;
        y
    }
    #[inline]
    pub fn lowpass(&mut self, x: f32, coef: f32) -> f32 {
        let y = self.prev_out + coef * (x - self.prev_out);
        self.prev_out = y;
        y
    }
}

pub fn hp_coef(cutoff: f32, sr: f32) -> f32 {
    let rc = 1.0 / (2.0 * std::f32::consts::PI * cutoff);
    let dt = 1.0 / sr;
    rc / (rc + dt)
}

pub fn lp_coef(cutoff: f32, sr: f32) -> f32 {
    let rc = 1.0 / (2.0 * std::f32::consts::PI * cutoff);
    let dt = 1.0 / sr;
    dt / (rc + dt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a440_pulse_period() {
        // A4 on NES pulse is period 253 (well-known value)
        assert_eq!(pulse_period(440.0), 253);
    }

    #[test]
    fn pulse_produces_signal() {
        let mut p = Pulse::default();
        p.volume = 15;
        p.period = 253;
        let cps = CPU_CLOCK / 48000.0;
        let s: Vec<f32> = (0..4800).map(|_| p.run(cps)).collect();
        let max = s.iter().cloned().fold(0.0, f32::max);
        assert!(max > 0.1);
    }

    #[test]
    fn noise_lfsr_long_period() {
        let mut n = Noise::default();
        let start = n.lfsr;
        let mut steps = 0;
        loop {
            n.clock_lfsr();
            steps += 1;
            if n.lfsr == start {
                break;
            }
        }
        assert_eq!(steps, 32767);
    }
}
