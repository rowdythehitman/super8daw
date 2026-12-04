//! Playback engine shared by real-time audio output and offline export.
//!
//! Like a real NES/SNES sound driver, instrument logic (software envelopes,
//! vibrato, pitch sweeps, arpeggios, glide) runs at 60 Hz "frames" and writes
//! chip registers; the chip emulation itself runs at audio rate.

use crate::chip::nes::{self, Dmc, Noise, OnePole, Pulse, Triangle, CPU_CLOCK};
use crate::chip::samples::{bank, midi_freq};
use crate::chip::snes::{Echo, SnesVoice};
use crate::project::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Frames of recent output kept for the visualizer.
pub const SCOPE_LEN: usize = 4096;

/// Ring buffer of the most recent output (written by the audio thread with try_lock).
pub struct Scope {
    pub buf: Vec<[f32; 2]>,
    pub pos: usize,
    /// total frames ever written (lets readers detect new data)
    pub written: u64,
}

impl Scope {
    /// Copy the latest `n` frames, oldest first.
    pub fn latest(&self, n: usize) -> Vec<[f32; 2]> {
        let n = n.min(SCOPE_LEN);
        (0..n).map(|i| self.buf[(self.pos + SCOPE_LEN - n + i) % SCOPE_LEN]).collect()
    }
}

const FRAME_HZ: f64 = 60.0;
const MAX_POLY: usize = 8;
pub const MAX_METERS: usize = 64;
/// Output scaling so NES (DAC ~0..0.25 per voice) and SNES voices sit at similar loudness.
const NES_GAIN: f32 = 3.6;
const SNES_GAIN: f32 = 0.42;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayMode {
    Pattern(u32),
    Song,
}

pub enum Cmd {
    SetProject(Arc<Project>),
    Play { mode: PlayMode, from: f64 },
    Stop,
    Seek(f64),
    SetMode(PlayMode),
    NoteOn { chan: u32, key: u8, vel: u8 },
    NoteOff { chan: u32, key: u8 },
    /// live pitch bend in semitones for a channel (MIDI keyboards)
    PitchBend { chan: u32, semis: f32 },
    /// mod wheel 0..1: adds vibrato to a channel
    ModWheel { chan: u32, amount: f32 },
    Panic,
    SetMetronome(bool),
}

/// Values the audio thread publishes for the UI.
pub struct Shared {
    pub pos_ticks: AtomicU64,
    pub playing: AtomicBool,
    pub meters: Vec<AtomicU32>,
    pub master: [AtomicU32; 2],
    pub scope: Mutex<Scope>,
    /// per channel: f32 bits of the sounding pitch (semitones), NaN when silent
    pub chan_pitch: Vec<AtomicU32>,
    /// per channel: (note-on count << 8) | last key — lets the UI see every hit
    pub chan_trig: Vec<AtomicU32>,
    pub sample_rate: AtomicU32,
}

impl Shared {
    pub fn new() -> Self {
        Self {
            pos_ticks: AtomicU64::new(0),
            playing: AtomicBool::new(false),
            meters: (0..MAX_METERS).map(|_| AtomicU32::new(0)).collect(),
            master: [AtomicU32::new(0), AtomicU32::new(0)],
            scope: Mutex::new(Scope { buf: vec![[0.0; 2]; SCOPE_LEN], pos: 0, written: 0 }),
            chan_pitch: (0..MAX_METERS).map(|_| AtomicU32::new(f32::NAN.to_bits())).collect(),
            chan_trig: (0..MAX_METERS).map(|_| AtomicU32::new(0)).collect(),
            sample_rate: AtomicU32::new(48000),
        }
    }
    pub fn pos(&self) -> f64 {
        f64::from_bits(self.pos_ticks.load(Ordering::Relaxed))
    }
    pub fn meter(&self, i: usize) -> f32 {
        self.meters.get(i).map(|m| f32::from_bits(m.load(Ordering::Relaxed))).unwrap_or(0.0)
    }
    pub fn master_meter(&self) -> (f32, f32) {
        (
            f32::from_bits(self.master[0].load(Ordering::Relaxed)),
            f32::from_bits(self.master[1].load(Ordering::Relaxed)),
        )
    }
}

// ---------------------------------------------------------------------------
// Voice
// ---------------------------------------------------------------------------

enum Chip {
    Pulse(Pulse),
    Tri(Triangle),
    Noise(Noise),
    Dmc(Dmc),
    Snes(SnesVoice),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Src {
    Seq,
    Preview,
}

struct Voice {
    chip: Chip,
    /// which drum pad / layer this voice belongs to
    pad: Option<(usize, usize)>,
    /// key / pad index that triggered this voice (for note-off matching)
    trig: u8,
    key: u8,
    src: Src,
    end_tick: f64,
    pitch: f32,
    target: f32,
    glide_step: f32,
    vel: f32,
    gate: bool,
    frames: u32,
    rel_frames: u32,
    level: f32,
    rel_from: f32,
    gain: f32,
    pan: f32,
    age: u64,
    /// drum hits ring out regardless of note length
    one_shot: bool,
    finished: bool,
    /// fade-out of the last output after the chip finished (de-click)
    fade: f32,
    fading: bool,
    last_out: f32,
    dmc_center: f32,
}

fn make_chip(inst: &Instrument, key: u8, sr: f64, samples: &[UserSample]) -> Chip {
    match inst.source {
        Source::NesPulse { duty } => {
            let mut p = Pulse::default();
            p.duty = duty;
            p.restart_phase();
            Chip::Pulse(p)
        }
        Source::NesTriangle => Chip::Tri(Triangle::default()),
        Source::NesNoise { short } => {
            let mut n = Noise::default();
            n.short_mode = short;
            Chip::Noise(n)
        }
        Source::NesDpcm { sample } => {
            let rate = (15 - (60 - key as i32)).clamp(0, 15) as u8;
            Chip::Dmc(Dmc::new(bank().dpcm(sample), rate, 64))
        }
        Source::Snes { sample } => Chip::Snes(SnesVoice::new(resolve_brr(sample, samples), inst.adsr, sr)),
    }
}

fn chip_matches(chip: &Chip, src: &Source) -> bool {
    matches!(
        (chip, src),
        (Chip::Pulse(_), Source::NesPulse { .. })
            | (Chip::Tri(_), Source::NesTriangle)
            | (Chip::Noise(_), Source::NesNoise { .. })
            | (Chip::Dmc(_), Source::NesDpcm { .. })
            | (Chip::Snes(_), Source::Snes { .. })
    )
}

impl Voice {
    #[allow(clippy::too_many_arguments)]
    fn new(inst: &Instrument, key: u8, vel: u8, src: Src, end_tick: f64, sr: f64, age: u64, start_pitch: Option<f32>, samples: &[UserSample]) -> Self {
        let mut chip = make_chip(inst, key, sr, samples);
        let dmc_center = if let Chip::Dmc(d) = &mut chip { d.run(1.0) } else { 0.0 };
        let target = key as f32;
        let pitch = start_pitch.unwrap_or(target);
        let mut v = Self {
            chip,
            pad: None,
            trig: key,
            key,
            src,
            end_tick,
            pitch,
            target,
            glide_step: 0.0,
            vel: vel as f32 / 127.0,
            gate: true,
            frames: 0,
            rel_frames: 0,
            level: 0.0,
            rel_from: 0.0,
            gain: 1.0,
            pan: 0.0,
            age,
            one_shot: false,
            finished: false,
            fade: 0.0,
            fading: false,
            last_out: 0.0,
            dmc_center,
        };
        if start_pitch.is_some() {
            v.retarget(key as f32, inst.glide_ms);
        }
        v
    }

    fn retarget(&mut self, target: f32, glide_ms: f32) {
        self.target = target;
        let frames = (glide_ms / (1000.0 / FRAME_HZ as f32)).max(1.0);
        self.glide_step = (self.target - self.pitch).abs() / frames;
        if glide_ms <= 0.0 {
            self.pitch = target;
        }
    }

    fn release(&mut self) {
        if self.gate && !self.one_shot {
            self.gate = false;
            self.rel_from = self.level;
            self.rel_frames = 0;
            if let Chip::Snes(s) = &mut self.chip {
                s.key_off();
            }
        }
    }

    fn kill(&mut self) {
        self.gate = false;
        self.finished = true;
    }

    /// 60 Hz driver update: envelopes, pitch effects, register writes.
    fn frame(&mut self, inst: &Instrument, live: Live) {
        let ms = self.frames as f32 * 1000.0 / FRAME_HZ as f32;
        let e = &inst.env;
        // --- volume envelope
        if self.gate {
            self.level = if e.attack_ms > 0.0 && ms < e.attack_ms {
                ms / e.attack_ms
            } else {
                let td = ms - e.attack_ms.max(0.0);
                if e.decay_ms <= 0.0 {
                    e.sustain
                } else if td < e.decay_ms {
                    1.0 - (1.0 - e.sustain) * td / e.decay_ms
                } else {
                    e.sustain
                }
            };
        } else {
            let rms = self.rel_frames as f32 * 1000.0 / FRAME_HZ as f32;
            self.level = if e.release_ms <= 0.0 { 0.0 } else { (self.rel_from * (1.0 - rms / e.release_ms)).max(0.0) };
            self.rel_frames += 1;
        }
        // --- pitch
        if self.pitch != self.target {
            if self.pitch < self.target {
                self.pitch = (self.pitch + self.glide_step).min(self.target);
            } else {
                self.pitch = (self.pitch - self.glide_step).max(self.target);
            }
        }
        let mut p = self.pitch + inst.transpose as f32 + live.bend + inst.fine / 100.0;
        if live.modw > 0.0 {
            // mod wheel: up to 0.6 semitone vibrato at 6 Hz
            p += live.modw * 0.6 * (ms / 1000.0 * 6.0 * std::f32::consts::TAU).sin();
        }
        if inst.sweep.time_ms > 0.0 && ms < inst.sweep.time_ms {
            p += inst.sweep.semis * (1.0 - ms / inst.sweep.time_ms);
        }
        let v = &inst.vibrato;
        if v.depth > 0.0 && ms > v.delay_ms {
            let t = (ms - v.delay_ms) / 1000.0;
            // fade vibrato in over 200ms like many drivers do
            let fade = ((ms - v.delay_ms) / 200.0).min(1.0);
            p += v.depth * fade * (t * v.rate_hz * std::f32::consts::TAU).sin();
        }
        let freq = midi_freq(p as f64);
        let vol4 = (self.level * self.vel * inst.volume * 15.0).round().clamp(0.0, 15.0) as u8;
        let env_done = !self.gate && self.level <= 0.0
            || (self.gate && self.level <= 0.0 && e.sustain <= 0.0 && ms > e.attack_ms + e.decay_ms);
        match &mut self.chip {
            Chip::Pulse(c) => {
                if let Source::NesPulse { duty } = inst.source {
                    c.duty = if inst.duty_frames > 0 && self.frames >= inst.duty_frames as u32 { inst.duty2 } else { duty };
                }
                c.period = nes::pulse_period(freq);
                c.volume = vol4;
                if env_done {
                    self.finished = true;
                }
            }
            Chip::Tri(c) => {
                c.period = nes::tri_period(freq);
                if self.level > 0.0 {
                    c.running = true;
                } else if env_done || !self.gate {
                    // the triangle can't change volume: it just stops
                    c.running = false;
                    self.finished = true;
                }
            }
            Chip::Noise(c) => {
                if let Source::NesNoise { short } = inst.source {
                    c.short_mode = short;
                }
                let value = (p.round() as i32 - 48).clamp(0, 15);
                c.period_index = (15 - value) as u8;
                c.volume = vol4;
                if env_done {
                    self.finished = true;
                }
            }
            Chip::Dmc(c) => {
                if !c.playing || (!self.gate && self.level <= 0.0) {
                    self.finished = true;
                }
            }
            Chip::Snes(c) => {
                c.set_pitch_for_freq(freq);
                c.volume = (self.vel * inst.volume * 127.0).round() as i32;
                if c.finished {
                    self.finished = true;
                }
            }
        }
        self.frames += 1;
    }

    #[inline]
    fn render(&mut self, cps: f64) -> f32 {
        if self.finished {
            if !self.fading {
                self.fading = true;
                self.fade = self.last_out;
            }
            self.fade *= 0.992;
            return self.fade;
        }
        let out = match &mut self.chip {
            Chip::Pulse(c) => c.run(cps) * NES_GAIN,
            Chip::Tri(c) => c.run(cps) * NES_GAIN * (0.35 + 0.65 * self.vel),
            Chip::Noise(c) => c.run(cps) * NES_GAIN,
            Chip::Dmc(c) => (c.run(cps) - self.dmc_center) * NES_GAIN * self.vel,
            Chip::Snes(c) => {
                let o = c.run() * SNES_GAIN;
                if c.finished {
                    self.finished = true;
                }
                o
            }
        } * self.gain;
        self.last_out = out;
        out
    }

    fn dead(&self) -> bool {
        self.finished && self.fading && self.fade.abs() < 1e-4
    }
}

// ---------------------------------------------------------------------------
// Channel runtime
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Held {
    key: u8,
    vel: u8,
    end_tick: f64,
    src: Src,
    order: u64,
}

#[derive(Default)]
struct ChanRt {
    voices: Vec<Voice>,
    held: Vec<Held>,
    arp_step: usize,
    arp_timer: f64,
    arp_frames: u32,
    arp_rng: u32,
    last_pitch: Option<f32>,
    filt_l: [OnePole; 3],
    filt_r: [OnePole; 3],
    crush_count: u32,
    crush_val: (f32, f32),
    peak: f32,
    trig_count: u32,
    last_key: u8,
    live: Live,
}

/// Live performance controls applied on top of a channel's instrument.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Live {
    bend: f32,
    modw: f32,
}

#[derive(Clone, Copy)]
struct Ev {
    tick: f64,
    chan: usize,
    key: u8,
    vel: u8,
    len: f64,
}

pub struct Engine {
    pub sr: f64,
    project: Arc<Project>,
    chans: Vec<ChanRt>,
    playing: bool,
    mode: PlayMode,
    pos: f64,
    /// end of the playable range (pattern length / song end / loop end)
    loop_len: f64,
    /// where playback wraps back to (loop region start, else 0)
    loop_start: f64,
    /// export ignores the playlist loop region
    pub ignore_loop_region: bool,
    metronome: bool,
    click_env: f32,
    click_phase: f32,
    click_freq: f32,
    last_beat: i64,
    events: Vec<Ev>,
    ev_idx: usize,
    frame_timer: f64,
    echo: Echo,
    age: u64,
    hp_coefs: (f32, f32, f32),
    shared: Arc<Shared>,
    /// when set, stop instead of looping at the end of the song (export)
    pub one_shot: bool,
    pub reached_end: bool,
}

fn rate_ticks_per_sample(bpm: f32, sr: f64) -> f64 {
    bpm as f64 * PPQ as f64 / 60.0 / sr
}

impl Engine {
    pub fn new(project: Arc<Project>, sr: f64, shared: Arc<Shared>) -> Self {
        let mut e = Self {
            sr,
            chans: Vec::new(),
            project: project.clone(),
            playing: false,
            mode: PlayMode::Song,
            pos: 0.0,
            loop_len: BAR as f64,
            loop_start: 0.0,
            ignore_loop_region: false,
            metronome: false,
            click_env: 0.0,
            click_phase: 0.0,
            click_freq: 1000.0,
            last_beat: -1,
            events: Vec::new(),
            ev_idx: 0,
            frame_timer: 0.0,
            echo: Echo::new(sr),
            age: 0,
            hp_coefs: (0.0, 0.0, 0.0),
            shared,
            one_shot: false,
            reached_end: false,
        };
        e.set_project(project);
        e
    }

    pub fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::SetProject(p) => self.set_project(p),
            Cmd::Play { mode, from } => {
                self.mode = mode;
                self.release_seq(true);
                self.playing = true;
                self.reached_end = false;
                self.rebuild_events();
                self.seek(from);
            }
            Cmd::Stop => {
                self.playing = false;
                self.release_seq(false);
            }
            Cmd::Seek(t) => {
                self.release_seq(false);
                self.seek(t);
            }
            Cmd::SetMode(m) => {
                if m != self.mode {
                    self.mode = m;
                    self.release_seq(false);
                    self.rebuild_events();
                    let p = self.pos % self.loop_len.max(1.0);
                    self.seek(p);
                }
            }
            Cmd::NoteOn { chan, key, vel } => {
                if let Some(ci) = self.project.channels.iter().position(|c| c.id == chan) {
                    self.note_on(ci, key, vel, f64::INFINITY, Src::Preview);
                }
            }
            Cmd::PitchBend { chan, semis } => {
                if let Some(ci) = self.project.channels.iter().position(|c| c.id == chan) {
                    self.chans[ci].live.bend = semis;
                }
            }
            Cmd::ModWheel { chan, amount } => {
                if let Some(ci) = self.project.channels.iter().position(|c| c.id == chan) {
                    self.chans[ci].live.modw = amount;
                }
            }
            Cmd::NoteOff { chan, key } => {
                if let Some(ci) = self.project.channels.iter().position(|c| c.id == chan) {
                    self.note_off_preview(ci, key);
                }
            }
            Cmd::SetMetronome(on) => self.metronome = on,
            Cmd::Panic => {
                for c in &mut self.chans {
                    c.held.clear();
                    for v in &mut c.voices {
                        v.kill();
                    }
                }
                self.echo.clear();
            }
        }
    }

    fn set_project(&mut self, p: Arc<Project>) {
        // keep runtime state for channels that still exist
        let mut old: HashMap<u32, ChanRt> = HashMap::new();
        for (c, rt) in self.project.channels.iter().zip(self.chans.drain(..)) {
            old.insert(c.id, rt);
        }
        self.chans = p.channels.iter().map(|c| old.remove(&c.id).unwrap_or_default()).collect();
        self.project = p;
        let sr = self.sr as f32;
        self.hp_coefs = match self.project.nes_filter {
            NesFilter::Authentic => (nes::hp_coef(90.0, sr), nes::hp_coef(440.0, sr), nes::lp_coef(14000.0, sr)),
            NesFilter::Warm => (nes::hp_coef(37.0, sr), nes::hp_coef(5.0, sr), nes::lp_coef(14000.0, sr)),
            NesFilter::Off => (nes::hp_coef(8.0, sr), nes::hp_coef(5.0, sr), 1.0),
        };
        self.rebuild_events();
        // resync the event pointer to the current position
        let pos = self.pos;
        self.ev_idx = self.events.partition_point(|e| e.tick < pos);
    }

    fn rebuild_events(&mut self) {
        let p = &self.project;
        let mut evs = Vec::new();
        let swing = (p.swing.clamp(0.0, 0.5) * STEP as f32) as f64;
        let chan_idx: HashMap<u32, usize> = p.channels.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        let push_pattern = |pat: &Pattern, offset: u32, limit: u32, evs: &mut Vec<Ev>| {
            for (cid, notes) in &pat.notes {
                let Some(&ci) = chan_idx.get(cid) else { continue };
                for n in notes {
                    if n.start >= pat.len {
                        continue;
                    }
                    let t = offset + n.start;
                    if t >= limit {
                        continue;
                    }
                    let len = n.len.min(pat.len - n.start).min(limit - t);
                    let sw = if (n.start / STEP) % 2 == 1 && n.start % STEP == 0 { swing } else { 0.0 };
                    evs.push(Ev { tick: t as f64 + sw, chan: ci, key: n.key, vel: n.vel, len: len as f64 });
                }
            }
        };
        match self.mode {
            PlayMode::Pattern(id) => {
                if let Some(pat) = p.pattern(id) {
                    push_pattern(pat, 0, pat.len, &mut evs);
                    self.loop_len = pat.len.max(STEP) as f64;
                } else {
                    self.loop_len = BAR as f64;
                }
            }
            PlayMode::Song => {
                for clip in &p.clips {
                    let Some(pat) = p.pattern(clip.pattern) else { continue };
                    let plen = pat.len.max(STEP);
                    let mut rep = clip.start;
                    while rep < clip.end() {
                        push_pattern(pat, rep, clip.end(), &mut evs);
                        rep += plen;
                    }
                }
                self.loop_len = p.song_len() as f64;
            }
        }
        self.loop_start = 0.0;
        if let (PlayMode::Song, Some((a, b)), true, false) = (self.mode, p.loop_region, p.loop_on, self.ignore_loop_region) {
            if b > a + STEP / 2 {
                self.loop_start = a as f64;
                self.loop_len = b as f64;
            }
        }
        evs.sort_by(|a, b| a.tick.partial_cmp(&b.tick).unwrap());
        self.events = evs;
        self.ev_idx = self.events.partition_point(|e| e.tick < self.pos);
    }

    fn seek(&mut self, t: f64) {
        self.pos = t.clamp(0.0, self.loop_len.max(1.0) - 1e-6);
        self.last_beat = (self.pos / PPQ as f64).floor() as i64 - 1;
        self.ev_idx = self.events.partition_point(|e| e.tick < self.pos);
    }

    fn release_seq(&mut self, hard: bool) {
        for c in &mut self.chans {
            c.held.retain(|h| h.src != Src::Seq);
            for v in &mut c.voices {
                if v.src == Src::Seq {
                    if hard {
                        v.kill()
                    } else {
                        v.release()
                    }
                }
            }
        }
    }

    fn note_on(&mut self, ci: usize, key: u8, vel: u8, end_tick: f64, src: Src) {
        let project = self.project.clone();
        let Some(ch) = project.channels.get(ci) else { return };
        self.age += 1;
        let age = self.age;
        let sr = self.sr;
        let rt = &mut self.chans[ci];
        rt.trig_count = rt.trig_count.wrapping_add(1);
        rt.last_key = key;
        match &ch.kind {
            ChannelKind::Drums(kit) => {
                let Some(pad) = kit.pads.get(key as usize) else { return };
                // choke: same pad, or same choke group
                for v in &mut rt.voices {
                    if let Some((pi, _)) = v.pad {
                        let same = pi == key as usize
                            || (pad.choke != 0 && kit.pads.get(pi).is_some_and(|p| p.choke == pad.choke));
                        if same {
                            v.kill();
                        }
                    }
                }
                for (li, layer) in pad.layers.iter().enumerate() {
                    let k = (layer.key as i32 + pad.tune).clamp(0, 127) as u8;
                    let mut v = Voice::new(&layer.inst, k, vel, src, end_tick, sr, age, None, &project.samples);
                    v.pad = Some((key as usize, li));
                    v.trig = key;
                    v.one_shot = match layer.inst.source {
                        Source::NesDpcm { .. } | Source::Snes { .. } => true,
                        _ => layer.inst.env.sustain <= 0.0,
                    };
                    v.gain = pad.volume;
                    v.pan = pad.pan;
                    v.frame(&layer.inst, Live::default());
                    rt.voices.push(v);
                }
            }
            ChannelKind::Synth(inst) => {
                let held = Held { key, vel, end_tick, src, order: age };
                if inst.arp.enabled {
                    rt.held.retain(|h| h.key != key);
                    rt.held.push(held);
                    let active = rt.voices.iter().any(|v| v.gate && !v.finished);
                    if !active {
                        rt.arp_step = 0;
                        rt.arp_frames = 0;
                        rt.arp_timer = 0.0;
                        let notes = arp_notes(&rt.held, &inst.arp);
                        let first = notes.first().copied().unwrap_or(key as i32).clamp(0, 127) as u8;
                        for v in &mut rt.voices {
                            v.kill();
                        }
                        let mut v = Voice::new(inst, first, vel, src, f64::INFINITY, sr, age, None, &project.samples);
                        v.frame(inst, Live::default());
                        rt.voices.push(v);
                        rt.arp_step = 1;
                    } else if let Some(v) = rt.voices.iter_mut().find(|v| v.gate) {
                        // louder note wins
                        v.vel = v.vel.max(vel as f32 / 127.0);
                    }
                } else if inst.mono || inst.glide_ms > 0.0 {
                    rt.held.retain(|h| h.key != key);
                    rt.held.push(held);
                    let glide = inst.glide_ms;
                    if let Some(v) = rt.voices.iter_mut().find(|v| v.gate && !v.finished) {
                        // legato: no retrigger
                        v.retarget(key as f32, glide);
                        v.key = key;
                        v.vel = vel as f32 / 127.0;
                        v.end_tick = end_tick;
                        v.src = src;
                    } else {
                        for v in &mut rt.voices {
                            v.kill();
                        }
                        let start = if glide > 0.0 { rt.last_pitch } else { None };
                        let mut v = Voice::new(inst, key, vel, src, end_tick, sr, age, start, &project.samples);
                        v.frame(inst, Live::default());
                        rt.voices.push(v);
                    }
                    rt.last_pitch = Some(key as f32);
                } else {
                    // polyphonic; same key retriggers
                    for v in &mut rt.voices {
                        if v.key == key && v.gate {
                            v.kill();
                        }
                    }
                    let alive: Vec<usize> = (0..rt.voices.len()).filter(|&i| !rt.voices[i].finished).collect();
                    if alive.len() >= MAX_POLY {
                        // steal the oldest (prefer released voices)
                        let steal = alive
                            .iter()
                            .copied()
                            .min_by_key(|&i| (rt.voices[i].gate, rt.voices[i].age))
                            .unwrap();
                        rt.voices[steal].kill();
                    }
                    let mut v = Voice::new(inst, key, vel, src, end_tick, sr, age, None, &project.samples);
                    v.frame(inst, Live::default());
                    rt.voices.push(v);
                }
            }
        }
    }

    fn note_off_preview(&mut self, ci: usize, key: u8) {
        let uses_held = matches!(&self.project.channels[ci].kind,
            ChannelKind::Synth(i) if i.arp.enabled || i.mono || i.glide_ms > 0.0);
        let rt = &mut self.chans[ci];
        if uses_held {
            // removed (and voices released) by the render loop
            for h in &mut rt.held {
                if h.key == key && h.src == Src::Preview {
                    h.end_tick = f64::NEG_INFINITY;
                }
            }
        } else {
            for v in &mut rt.voices {
                if v.trig == key && v.src == Src::Preview {
                    v.release();
                }
            }
        }
    }

    /// Render interleaved stereo.
    pub fn render(&mut self, out: &mut [f32]) {
        let tps = rate_ticks_per_sample(self.project.bpm, self.sr);
        let frame_len = self.sr / FRAME_HZ;
        let cps = CPU_CLOCK / self.sr;
        let project = self.project.clone();
        let any_solo = project.channels.iter().any(|c| c.solo);
        let (hp1, hp2, lp) = self.hp_coefs;
        let echo_cfg = project.echo;
        let mut mpeak = (0.0f32, 0.0f32);

        for frame in out.chunks_mut(2) {
            // ---- sequencer
            if self.playing {
                while self.ev_idx < self.events.len() && self.events[self.ev_idx].tick <= self.pos {
                    let e = self.events[self.ev_idx];
                    self.ev_idx += 1;
                    self.note_on(e.chan, e.key, e.vel, e.tick + e.len, Src::Seq);
                }
                self.pos += tps;
                if self.pos >= self.loop_len {
                    if self.one_shot {
                        self.playing = false;
                        self.reached_end = true;
                        self.release_seq(false);
                    } else {
                        self.pos = self.loop_start + (self.pos - self.loop_len).min(1.0);
                        self.release_seq(false);
                        // search from the loop start, not the (slightly overshot)
                        // new pos: a note exactly on the loop start would
                        // otherwise count as already played and be skipped
                        let start = self.loop_start;
                        self.ev_idx = self.events.partition_point(|e| e.tick < start);
                    }
                }
            }
            let now = if self.playing { self.pos } else { f64::MAX / 2.0 };

            // ---- 60 Hz driver frame
            self.frame_timer -= 1.0;
            let do_frame = self.frame_timer <= 0.0;
            if do_frame {
                self.frame_timer += frame_len;
            }

            let mut mix_l = 0.0f32;
            let mut mix_r = 0.0f32;
            let mut send_l = 0.0f32;
            let mut send_r = 0.0f32;

            for (ci, ch) in project.channels.iter().enumerate() {
                let rt = &mut self.chans[ci];
                if rt.voices.is_empty() && rt.held.is_empty() && rt.peak < 1e-5 && rt.crush_val == (0.0, 0.0) {
                    continue;
                }
                // ---- note ends
                let is_preview_end = |t: f64| t == f64::NEG_INFINITY;
                match &ch.kind {
                    ChannelKind::Synth(inst) if inst.arp.enabled || inst.mono || inst.glide_ms > 0.0 => {
                        let before = rt.held.len();
                        rt.held.retain(|h| !(is_preview_end(h.end_tick) || (h.src == Src::Seq && h.end_tick <= now)));
                        if rt.held.len() != before {
                            if rt.held.is_empty() {
                                for v in &mut rt.voices {
                                    v.release();
                                }
                            } else if !inst.arp.enabled {
                                // mono: fall back to the most recent held note
                                let last = *rt.held.iter().max_by_key(|h| h.order).unwrap();
                                if let Some(v) = rt.voices.iter_mut().find(|v| v.gate) {
                                    if v.key != last.key {
                                        v.retarget(last.key as f32, inst.glide_ms);
                                        v.key = last.key;
                                    }
                                }
                            }
                        }
                        if inst.arp.enabled && !rt.held.is_empty() {
                            let step_now = match inst.arp.rate {
                                ArpRate::Frames(n) => {
                                    if do_frame {
                                        rt.arp_frames += 1;
                                        if rt.arp_frames >= n.max(1) as u32 {
                                            rt.arp_frames = 0;
                                            true
                                        } else {
                                            false
                                        }
                                    } else {
                                        false
                                    }
                                }
                                ArpRate::Ticks(t) => {
                                    rt.arp_timer += tps;
                                    if rt.arp_timer >= t as f64 {
                                        rt.arp_timer -= t as f64;
                                        true
                                    } else {
                                        false
                                    }
                                }
                            };
                            if step_now {
                                let notes = arp_notes(&rt.held, &inst.arp);
                                if !notes.is_empty() {
                                    let n = notes.len();
                                    let i = rt.arp_step;
                                    let idx = match inst.arp.mode {
                                        ArpMode::Up | ArpMode::AsPlayed => i % n,
                                        ArpMode::Down => n - 1 - (i % n),
                                        ArpMode::UpDown => {
                                            if n < 2 {
                                                0
                                            } else {
                                                let p = 2 * n - 2;
                                                let k = i % p;
                                                if k < n { k } else { p - k }
                                            }
                                        }
                                        ArpMode::Random => {
                                            rt.arp_rng = rt.arp_rng.wrapping_mul(1103515245).wrapping_add(12345);
                                            (rt.arp_rng >> 16) as usize % n
                                        }
                                    };
                                    rt.arp_step = rt.arp_step.wrapping_add(1);
                                    let k = notes[idx].clamp(0, 127) as f32;
                                    // like real drivers: change pitch only, envelope keeps running
                                    if let Some(v) = rt.voices.iter_mut().find(|v| v.gate) {
                                        v.pitch = k;
                                        v.target = k;
                                    }
                                }
                            }
                        }
                    }
                    _ => {
                        for v in &mut rt.voices {
                            if v.gate && v.src == Src::Seq && v.end_tick <= now {
                                v.release();
                            }
                        }
                    }
                }

                // ---- frame updates + render
                let mut l = 0.0f32;
                let mut r = 0.0f32;
                let live = rt.live;
                for v in &mut rt.voices {
                    if do_frame && !v.finished {
                        let inst = match (&ch.kind, v.pad) {
                            (ChannelKind::Synth(i), None) => Some(i),
                            (ChannelKind::Drums(k), Some((p, li))) => k.pads.get(p).and_then(|p| p.layers.get(li)).map(|l| &l.inst),
                            _ => None,
                        };
                        match inst {
                            Some(inst) if chip_matches(&v.chip, &inst.source) => v.frame(inst, live),
                            _ => v.kill(),
                        }
                    }
                    let s = v.render(cps);
                    if v.pan == 0.0 {
                        l += s;
                        r += s;
                    } else {
                        let (gl, gr) = pan_gains(v.pan);
                        l += s * gl * std::f32::consts::SQRT_2;
                        r += s * gr * std::f32::consts::SQRT_2;
                    }
                }
                rt.voices.retain(|v| !v.dead());

                // ---- channel effects
                if ch.crush > 1 {
                    if rt.crush_count == 0 {
                        rt.crush_val = (l, r);
                    }
                    rt.crush_count = (rt.crush_count + 1) % ch.crush as u32;
                    (l, r) = rt.crush_val;
                }
                if ch.bits < 16 {
                    let q = (1u32 << (ch.bits.max(1) - 1)) as f32;
                    l = (l * q).round() / q;
                    r = (r * q).round() / q;
                }
                if ch.is_nes() {
                    l = rt.filt_l[0].highpass(l, hp1);
                    l = rt.filt_l[1].highpass(l, hp2);
                    r = rt.filt_r[0].highpass(r, hp1);
                    r = rt.filt_r[1].highpass(r, hp2);
                    if lp < 1.0 {
                        l = rt.filt_l[2].lowpass(l, lp);
                        r = rt.filt_r[2].lowpass(r, lp);
                    }
                }
                let audible = !ch.mute && (!any_solo || ch.solo);
                let (pl, pr) = pan_gains(ch.pan);
                let g = if audible { ch.volume * ch.volume } else { 0.0 };
                let ol = l * g * pl * std::f32::consts::SQRT_2;
                let or = r * g * pr * std::f32::consts::SQRT_2;
                rt.peak = (rt.peak * 0.9995).max(ol.abs().max(or.abs()));
                mix_l += ol;
                mix_r += or;
                send_l += ol * ch.echo;
                send_r += or * ch.echo;
            }

            let (el, er) = self.echo.run(send_l, send_r, echo_cfg.delay, echo_cfg.feedback, &echo_cfg.fir);
            let m = project.master;
            let mut l = soft_clip((mix_l + el * echo_cfg.volume) * m);
            let mut r = soft_clip((mix_r + er * echo_cfg.volume) * m);
            // ---- metronome (monitoring only: never part of exports)
            if self.playing && self.metronome {
                let beat = (self.pos / PPQ as f64).floor() as i64;
                if beat != self.last_beat {
                    self.last_beat = beat;
                    self.click_env = 1.0;
                    self.click_phase = 0.0;
                    self.click_freq = if (beat as u32 * PPQ) % BAR == 0 { 1760.0 } else { 1175.0 };
                }
            }
            if self.click_env > 1e-3 {
                self.click_phase += self.click_freq / self.sr as f32;
                let sq = if self.click_phase.fract() < 0.5 { 1.0 } else { -1.0 };
                let c = sq * self.click_env * 0.18;
                self.click_env *= (-1.0 / (0.012 * self.sr as f32)).exp();
                l = (l + c).clamp(-1.0, 1.0);
                r = (r + c).clamp(-1.0, 1.0);
            }
            mpeak.0 = mpeak.0.max(l.abs());
            mpeak.1 = mpeak.1.max(r.abs());
            frame[0] = l;
            if frame.len() > 1 {
                frame[1] = r;
            }
        }

        // ---- publish state for the UI
        self.shared.pos_ticks.store(self.pos.to_bits(), Ordering::Relaxed);
        self.shared.playing.store(self.playing, Ordering::Relaxed);
        for (i, rt) in self.chans.iter().enumerate().take(MAX_METERS) {
            self.shared.meters[i].store(rt.peak.to_bits(), Ordering::Relaxed);
            let pitch = rt.voices.iter().find(|v| v.gate && !v.finished).map(|v| v.pitch).unwrap_or(f32::NAN);
            self.shared.chan_pitch[i].store(pitch.to_bits(), Ordering::Relaxed);
            self.shared.chan_trig[i].store((rt.trig_count << 8) | rt.last_key as u32, Ordering::Relaxed);
        }
        self.shared.sample_rate.store(self.sr as u32, Ordering::Relaxed);
        // never block the audio thread: skip this block if the UI holds the lock
        if let Ok(mut sc) = self.shared.scope.try_lock() {
            for f in out.chunks(2) {
                let p = sc.pos;
                sc.buf[p] = [f[0], *f.get(1).unwrap_or(&f[0])];
                sc.pos = (p + 1) % SCOPE_LEN;
            }
            sc.written += (out.len() / 2) as u64;
        }
        self.shared.master[0].store(mpeak.0.to_bits(), Ordering::Relaxed);
        self.shared.master[1].store(mpeak.1.to_bits(), Ordering::Relaxed);
    }

    pub fn is_silent(&self) -> bool {
        self.chans.iter().all(|c| c.voices.is_empty())
    }
}

fn arp_notes(held: &[Held], arp: &Arp) -> Vec<i32> {
    let mut base: Vec<Held> = held.to_vec();
    if arp.mode == ArpMode::AsPlayed {
        base.sort_by_key(|h| h.order);
    } else {
        base.sort_by_key(|h| h.key);
    }
    let mut notes = Vec::new();
    for o in 0..arp.octaves.max(1) as i32 {
        for h in &base {
            for &iv in arp.chord.intervals() {
                notes.push(h.key as i32 + iv + 12 * o);
            }
        }
    }
    if arp.mode != ArpMode::AsPlayed {
        notes.sort();
        notes.dedup();
    }
    notes
}

fn pan_gains(pan: f32) -> (f32, f32) {
    let a = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    (a.cos(), a.sin())
}

#[inline]
fn soft_clip(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.85 {
        x
    } else {
        x.signum() * (0.85 + 0.15 * ((a - 0.85) / 0.15).tanh())
    }
}

/// Render a whole project offline (for export). Returns interleaved stereo.
pub fn render_offline(project: Arc<Project>, sr: f64, mode: PlayMode, loops: u32, mut progress: impl FnMut(f32)) -> Vec<f32> {
    let shared = Arc::new(Shared::new());
    let mut e = Engine::new(project.clone(), sr, shared);
    e.one_shot = false;
    e.ignore_loop_region = true;
    e.handle(Cmd::Play { mode, from: 0.0 });
    let tps = rate_ticks_per_sample(project.bpm, sr);
    let len_ticks = e.loop_len * loops.max(1) as f64;
    let body = (len_ticks / tps).ceil() as usize;
    let mut out = Vec::with_capacity((body + sr as usize * 4) * 2);
    let block = 1024;
    let mut buf = vec![0.0f32; block * 2];
    let mut done = 0usize;
    while done < body {
        let n = block.min(body - done);
        e.render(&mut buf[..n * 2]);
        out.extend_from_slice(&buf[..n * 2]);
        done += n;
        progress(done as f32 / body as f32 * 0.9);
    }
    // tail: let releases and echo ring out (max 4 s)
    e.handle(Cmd::Stop);
    let mut tail = 0usize;
    let mut quiet = 0usize;
    while tail < sr as usize * 4 {
        e.render(&mut buf);
        let peak = buf.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        out.extend_from_slice(&buf);
        tail += block;
        if peak < 1e-4 && e.is_silent() {
            quiet += block;
            if quiet > sr as usize / 4 {
                break;
            }
        } else {
            quiet = 0;
        }
    }
    progress(1.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets;

    #[test]
    fn demo_renders_audio() {
        let p = Arc::new(presets::demo_project());
        let out = render_offline(p, 48000.0, PlayMode::Song, 1, |_| {});
        assert!(out.len() > 48000 * 2 * 10);
        let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let rms = (out.iter().map(|x| x * x).sum::<f32>() / out.len() as f32).sqrt();
        assert!(peak > 0.2 && peak <= 1.0, "peak {peak}");
        assert!(rms > 0.03, "rms {rms}");
        assert!(out.iter().all(|x| x.is_finite()));
    }

    fn measure_freq(inst: Instrument, key: u8) -> f64 {
        let mut p = Project::empty();
        let id = p.add_channel("T", ChannelKind::Synth(inst));
        let shared = Arc::new(Shared::new());
        let sr = 48000.0;
        let mut e = Engine::new(Arc::new(p), sr, shared);
        e.handle(Cmd::NoteOn { chan: id, key, vel: 127 });
        let mut buf = vec![0.0; 48000 * 2];
        e.render(&mut buf);
        let mono: Vec<f32> = buf.chunks(2).map(|f| f[0]).skip(4800).collect();
        let mean = mono.iter().sum::<f32>() / mono.len() as f32;
        let mut crossings = 0;
        for w in mono.windows(2) {
            if (w[0] - mean) < 0.0 && (w[1] - mean) >= 0.0 {
                crossings += 1;
            }
        }
        crossings as f64 / (mono.len() as f64 / sr)
    }

    #[test]
    fn pitch_is_accurate() {
        let pulse = Instrument { env: Env { attack_ms: 0.0, decay_ms: 0.0, sustain: 1.0, release_ms: 0.0 }, ..Default::default() };
        let f = measure_freq(pulse, 69);
        assert!((f - 440.0).abs() < 3.0, "pulse A4 = {f}");
        let tri = Instrument { source: Source::NesTriangle, env: Env { attack_ms: 0.0, decay_ms: 0.0, sustain: 1.0, release_ms: 0.0 }, ..Default::default() };
        let f = measure_freq(tri, 57);
        assert!((f - 220.0).abs() < 2.0, "tri A3 = {f}");
        let sine = presets::preset("SINE PAD");
        let f = measure_freq(sine, 69);
        assert!((f - 440.0).abs() < 3.0, "snes sine A4 = {f}");
    }

    #[test]
    fn user_sample_plays_in_tune() {
        use crate::sample_import::{build, Options, Quality, Wav};
        let rate = 44100;
        let wav = Wav { pcm: (0..rate / 2).map(|i| (i as f32 / rate as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5).collect(), rate: rate as u32, channels: 1 };
        let s = build(99, &wav, &Options { root_key: 69, quality: Quality::Mid, loop_from: Some(0.3), ..Default::default() });
        let mut p = Project::empty();
        p.samples.push(s);
        let inst = Instrument { source: Source::Snes { sample: crate::chip::samples::SampleId::User(99) }, ..Default::default() };
        let id = p.add_channel("T", ChannelKind::Synth(inst));
        let shared = Arc::new(Shared::new());
        let mut e = Engine::new(Arc::new(p), 48000.0, shared);
        // play one octave up: should be 880 Hz
        e.handle(Cmd::NoteOn { chan: id, key: 81, vel: 127 });
        let mut buf = vec![0.0; 48000 * 2];
        e.render(&mut buf);
        let mono: Vec<f32> = buf.chunks(2).map(|f| f[0]).skip(4800).collect();
        let crossings = mono.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f64 / (mono.len() as f64 / 48000.0);
        assert!((crossings - 880.0).abs() < 10.0, "{crossings}");
    }

    #[test]
    fn pitch_bend_bends() {
        let mut p = Project::empty();
        let inst = presets::preset("SINE PAD");
        let id = p.add_channel("T", ChannelKind::Synth(inst));
        let shared = Arc::new(Shared::new());
        let mut e = Engine::new(Arc::new(p), 48000.0, shared);
        e.handle(Cmd::NoteOn { chan: id, key: 69, vel: 127 });
        e.handle(Cmd::PitchBend { chan: id, semis: 2.0 });
        let mut buf = vec![0.0; 48000 * 2];
        e.render(&mut buf);
        let mono: Vec<f32> = buf.chunks(2).map(|f| f[0]).skip(4800).collect();
        let f = mono.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f64 / (mono.len() as f64 / 48000.0);
        let want = 440.0 * 2f64.powf(2.0 / 12.0);
        assert!((f - want).abs() < 4.0, "{f} vs {want}");
    }

    #[test]
    fn loop_region_wraps() {
        let mut p = presets::demo_project();
        p.loop_region = Some((4 * BAR, 5 * BAR));
        p.loop_on = true;
        let shared = Arc::new(Shared::new());
        let mut e = Engine::new(Arc::new(p), 48000.0, shared.clone());
        e.handle(Cmd::Play { mode: PlayMode::Song, from: 4.5 * BAR as f64 });
        let mut buf = vec![0.0; 1024 * 2];
        let mut min_seen = f64::MAX;
        // ~3 seconds: more than one bar at 140 bpm
        for _ in 0..140 {
            e.render(&mut buf);
            let pos = shared.pos();
            assert!(pos < 5.0 * BAR as f64, "pos {pos} escaped the loop");
            min_seen = min_seen.min(pos);
        }
        assert!(min_seen < 4.2 * BAR as f64, "never wrapped back to the loop start");
    }

    #[test]
    fn note_on_loop_start_retriggers_every_loop() {
        let mut p = Project::empty();
        let id = p.add_channel("T", ChannelKind::Synth(Instrument::default()));
        let mut notes = std::collections::BTreeMap::new();
        notes.insert(id, vec![Note { start: 0, len: STEP, key: 60, vel: 100 }]);
        p.patterns.push(Pattern { id: 1000, name: "P".into(), color: 0, len: BAR, notes, folder: None });
        let shared = Arc::new(Shared::new());
        let mut e = Engine::new(Arc::new(p), 48000.0, shared);
        e.handle(Cmd::Play { mode: PlayMode::Pattern(1000), from: 0.0 });
        // one bar at 140 bpm is ~1.71 s; render ~6 s => at least 3 full loops
        let mut buf = vec![0.0; 1000 * 2];
        for _ in 0..288 {
            e.render(&mut buf);
        }
        assert!(e.chans[0].trig_count >= 4, "only {} triggers: loop-start note skipped", e.chans[0].trig_count);
    }

    #[test]
    fn preview_note_on_off() {
        let p = Arc::new(presets::demo_project());
        let shared = Arc::new(Shared::new());
        let ch = p.channels[3].id;
        let mut e = Engine::new(p, 48000.0, shared);
        e.handle(Cmd::NoteOn { chan: ch, key: 72, vel: 100 });
        let mut buf = vec![0.0; 4800 * 2];
        e.render(&mut buf);
        assert!(buf.iter().any(|x| x.abs() > 0.05));
        e.handle(Cmd::NoteOff { chan: ch, key: 72 });
        for _ in 0..20 {
            e.render(&mut buf);
        }
        assert!(e.is_silent(), "voice should have ended after note off");
    }
}
