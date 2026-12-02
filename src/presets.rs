//! Built-in tones, drum kits and the demo song.

use crate::chip::samples::{SampleId, DRUM_BASE_KEY};
use crate::chip::snes::Adsr;
use crate::project::*;

pub struct Preset {
    pub category: &'static str,
    pub name: &'static str,
    pub inst: Instrument,
}

fn env(a: f32, d: f32, s: f32, r: f32) -> Env {
    Env { attack_ms: a, decay_ms: d, sustain: s, release_ms: r }
}

fn adsr(attack: u8, decay: u8, sustain_level: u8, sustain_rate: u8, release: u8) -> Adsr {
    Adsr { attack, decay, sustain_level, sustain_rate, release }
}

fn vib(depth: f32, rate_hz: f32, delay_ms: f32) -> Vibrato {
    Vibrato { depth, rate_hz, delay_ms }
}

fn snes(sample: SampleId, a: Adsr) -> Instrument {
    Instrument { source: Source::Snes { sample }, adsr: a, ..Default::default() }
}

pub fn synth_presets() -> Vec<Preset> {
    let pulse = |duty: u8| Instrument { source: Source::NesPulse { duty }, ..Default::default() };
    let mut v = vec![];
    let mut add = |category, name, inst| v.push(Preset { category, name, inst });

    // ---------------- NES ----------------
    add("NES", "PULSE LEAD", Instrument { env: env(0.0, 400.0, 0.6, 60.0), vibrato: vib(0.25, 6.0, 280.0), ..pulse(2) });
    add("NES", "THIN LEAD 25%", Instrument { env: env(0.0, 300.0, 0.55, 80.0), vibrato: vib(0.2, 5.5, 300.0), ..pulse(1) });
    add("NES", "NASAL 12%", Instrument { env: env(0.0, 200.0, 0.5, 50.0), ..pulse(0) });
    add("NES", "DUTY SWEEP", Instrument { env: env(0.0, 500.0, 0.5, 80.0), duty2: 1, duty_frames: 3, vibrato: vib(0.2, 6.0, 300.0), ..pulse(2) });
    add("NES", "PLUCK", Instrument { env: env(0.0, 180.0, 0.0, 30.0), ..pulse(1) });
    add("NES", "SOFT PAD", Instrument { env: env(180.0, 600.0, 0.45, 300.0), vibrato: vib(0.15, 4.5, 400.0), ..pulse(2) });
    add("NES", "ARP MAJOR", Instrument {
        env: env(0.0, 250.0, 0.55, 40.0),
        arp: Arp { enabled: true, chord: Chord::Major, rate: ArpRate::Frames(2), ..Default::default() },
        ..pulse(1)
    });
    add("NES", "ARP MINOR", Instrument {
        env: env(0.0, 250.0, 0.55, 40.0),
        arp: Arp { enabled: true, chord: Chord::Minor, rate: ArpRate::Frames(2), ..Default::default() },
        ..pulse(1)
    });
    add("NES", "ARP HELD CHORDS", Instrument {
        env: env(0.0, 300.0, 0.5, 40.0),
        arp: Arp { enabled: true, chord: Chord::Held, rate: ArpRate::Frames(2), ..Default::default() },
        ..pulse(0)
    });
    add("NES", "SLIDE LEAD", Instrument { env: env(0.0, 300.0, 0.7, 60.0), glide_ms: 70.0, mono: true, vibrato: vib(0.3, 6.0, 200.0), ..pulse(2) });
    add("NES", "LASER", Instrument { env: env(0.0, 250.0, 0.0, 30.0), sweep: Sweep { semis: 30.0, time_ms: 160.0 }, ..pulse(0) });
    add("NES", "OCTAVE ARP", Instrument {
        env: env(0.0, 400.0, 0.3, 30.0),
        arp: Arp { enabled: true, chord: Chord::Octave, rate: ArpRate::Frames(3), ..Default::default() },
        ..pulse(1)
    });
    add("NES", "PULSE BASS", Instrument { env: env(0.0, 150.0, 0.6, 30.0), ..pulse(2) });
    add("NES", "TRIANGLE BASS", Instrument { source: Source::NesTriangle, env: env(0.0, 0.0, 1.0, 10.0), ..Default::default() });
    add("NES", "TRIANGLE FLUTE", Instrument { source: Source::NesTriangle, env: env(0.0, 0.0, 1.0, 10.0), vibrato: vib(0.2, 5.0, 250.0), ..Default::default() });
    add("NES", "NOISE WIND", Instrument { source: Source::NesNoise { short: false }, env: env(300.0, 500.0, 0.4, 500.0), ..Default::default() });
    add("NES", "NOISE METAL", Instrument { source: Source::NesNoise { short: true }, env: env(0.0, 300.0, 0.0, 50.0), ..Default::default() });

    // ---------------- SNES ----------------
    add("SNES", "STRINGS", snes(SampleId::Strings, adsr(10, 4, 5, 0, 14)));
    add("SNES", "CHOIR", snes(SampleId::Choir, adsr(9, 4, 5, 0, 12)));
    add("SNES", "BRASS", Instrument { vibrato: vib(0.15, 5.5, 350.0), ..snes(SampleId::Brass, adsr(13, 5, 5, 8, 20)) });
    add("SNES", "E.PIANO", snes(SampleId::EPiano, adsr(15, 7, 7, 0, 16)));
    add("SNES", "PLUCK GUITAR", snes(SampleId::Pluck, adsr(15, 7, 7, 0, 18)));
    add("SNES", "HARP", snes(SampleId::Harp, adsr(15, 7, 7, 0, 12)));
    add("SNES", "BELL", snes(SampleId::Bell, adsr(15, 7, 7, 0, 10)));
    add("SNES", "MARIMBA", snes(SampleId::Marimba, adsr(15, 7, 7, 0, 18)));
    add("SNES", "FLUTE", Instrument { vibrato: vib(0.2, 5.0, 300.0), ..snes(SampleId::Flute, adsr(12, 5, 6, 0, 18)) });
    add("SNES", "ORGAN", snes(SampleId::Organ, adsr(15, 7, 7, 0, 24)));
    add("SNES", "SYNTH BASS", snes(SampleId::Bass, adsr(15, 3, 5, 10, 24)));
    add("SNES", "SUPERSAW LEAD", Instrument { vibrato: vib(0.2, 6.0, 300.0), ..snes(SampleId::SuperSaw, adsr(15, 5, 5, 0, 18)) });
    add("SNES", "SQUARE LEAD", Instrument { vibrato: vib(0.25, 6.0, 250.0), ..snes(SampleId::Square, adsr(15, 4, 5, 0, 22)) });
    add("SNES", "SAW LEAD", Instrument { glide_ms: 50.0, mono: true, ..snes(SampleId::Saw, adsr(15, 5, 6, 0, 22)) });
    add("SNES", "SINE PAD", snes(SampleId::Sine, adsr(8, 3, 5, 0, 10)));
    add("SNES", "ARP PULSE", Instrument {
        arp: Arp { enabled: true, chord: Chord::Held, rate: ArpRate::Ticks(PPQ / 8), ..Default::default() },
        ..snes(SampleId::Pulse25, adsr(15, 6, 4, 0, 24))
    });
    v
}

// ---------------- drums ----------------

/// Key giving NES noise period index `idx` (0 = highest pitch, 15 = lowest).
pub fn noise_key(idx: u8) -> u8 {
    48 + (15 - idx.min(15))
}

fn layer(inst: Instrument, key: u8) -> PadLayer {
    PadLayer { inst, key }
}

fn pad(name: &str, layers: Vec<PadLayer>) -> DrumPad {
    DrumPad { name: name.into(), layers, volume: 1.0, pan: 0.0, choke: 0, tune: 0 }
}

fn noise(short: bool, decay: f32) -> Instrument {
    Instrument { source: Source::NesNoise { short }, env: env(0.0, decay, 0.0, 10.0), ..Default::default() }
}

fn tri_drum(decay: f32, sweep: f32, sweep_ms: f32) -> Instrument {
    Instrument {
        source: Source::NesTriangle,
        env: env(0.0, decay, 0.0, 5.0),
        sweep: Sweep { semis: sweep, time_ms: sweep_ms },
        ..Default::default()
    }
}

fn dpcm(sample: SampleId) -> Instrument {
    Instrument { source: Source::NesDpcm { sample }, env: env(0.0, 0.0, 1.0, 5.0), ..Default::default() }
}

fn snes_drum(sample: SampleId) -> Instrument {
    Instrument { source: Source::Snes { sample }, adsr: adsr(15, 7, 7, 0, 31), ..Default::default() }
}

pub fn kit_presets() -> Vec<(&'static str, DrumKit)> {
    let nes = DrumKit {
        pads: vec![
            pad("KICK", vec![layer(tri_drum(110.0, 24.0, 70.0), 36), layer(noise(false, 25.0), noise_key(9))]),
            pad("SNARE", vec![layer(noise(false, 160.0), noise_key(6)), layer(Instrument { env: env(0.0, 60.0, 0.0, 5.0), sweep: Sweep { semis: 7.0, time_ms: 50.0 }, ..Instrument { source: Source::NesPulse { duty: 2 }, ..Default::default() } }, 55)]),
            DrumPad { choke: 1, ..pad("HAT CL", vec![layer(noise(false, 35.0), noise_key(1))]) },
            DrumPad { choke: 1, ..pad("HAT OP", vec![layer(noise(false, 280.0), noise_key(1))]) },
            pad("TOM", vec![layer(tri_drum(200.0, 10.0, 150.0), 45)]),
            pad("CRASH", vec![layer(noise(false, 900.0), noise_key(3))]),
            pad("CLAP", vec![layer(noise(false, 110.0), noise_key(4))]),
            pad("METAL", vec![layer(noise(true, 120.0), noise_key(5))]),
        ],
    };
    let dpcm_kit = DrumKit {
        pads: vec![
            pad("DMC KICK", vec![layer(dpcm(SampleId::Kick), 60)]),
            pad("DMC SNARE", vec![layer(dpcm(SampleId::Snare), 60)]),
            DrumPad { choke: 1, ..pad("HAT CL", vec![layer(noise(false, 35.0), noise_key(1))]) },
            DrumPad { choke: 1, ..pad("HAT OP", vec![layer(noise(false, 280.0), noise_key(1))]) },
            pad("DMC TOM", vec![layer(dpcm(SampleId::Tom), 60)]),
            pad("CRASH", vec![layer(noise(false, 900.0), noise_key(3))]),
            pad("DMC CLAP", vec![layer(dpcm(SampleId::Clap), 60)]),
            pad("DMC COWBELL", vec![layer(dpcm(SampleId::Cowbell), 60)]),
        ],
    };
    let s = |name: &str, id: SampleId| pad(name, vec![layer(snes_drum(id), DRUM_BASE_KEY)]);
    let snes_kit = DrumKit {
        pads: vec![
            s("KICK", SampleId::Kick),
            s("SNARE", SampleId::Snare),
            DrumPad { choke: 1, ..s("HAT CL", SampleId::HatClosed) },
            DrumPad { choke: 1, ..s("HAT OP", SampleId::HatOpen) },
            s("TOM", SampleId::Tom),
            s("CRASH", SampleId::Crash),
            s("CLAP", SampleId::Clap),
            s("RIM", SampleId::Rim),
            s("COWBELL", SampleId::Cowbell),
            s("SHAKER", SampleId::Shaker),
        ],
    };
    vec![("NES KIT", nes), ("NES DPCM KIT", dpcm_kit), ("SNES KIT", snes_kit)]
}

pub fn preset(name: &str) -> Instrument {
    synth_presets().into_iter().find(|p| p.name == name).map(|p| p.inst).unwrap_or_default()
}

pub fn kit(name: &str) -> DrumKit {
    kit_presets().into_iter().find(|(n, _)| *n == name).map(|(_, k)| k).unwrap()
}

// ---------------- demo song ----------------

fn n(start_step: u32, len_steps: u32, key: u8, vel: u8) -> Note {
    Note { start: start_step * STEP, len: len_steps * STEP, key, vel }
}

pub fn demo_project() -> Project {
    let mut p = Project::empty();
    p.name = "DEMO".into();
    p.bpm = 140.0;

    let drums = p.add_channel("NES DRUMS", ChannelKind::Drums(kit("NES KIT")));
    let bass = p.add_channel("TRI BASS", ChannelKind::Synth(preset("TRIANGLE BASS")));
    let arp = p.add_channel("ARP", ChannelKind::Synth(preset("ARP HELD CHORDS")));
    let lead = p.add_channel("LEAD", ChannelKind::Synth(preset("PULSE LEAD")));
    let pad = p.add_channel("SNES STRINGS", ChannelKind::Synth(preset("STRINGS")));
    p.channel_mut(arp).unwrap().volume = 0.5;
    p.channel_mut(arp).unwrap().pan = -0.3;
    p.channel_mut(lead).unwrap().echo = 0.35;
    p.channel_mut(lead).unwrap().pan = 0.15;
    p.channel_mut(pad).unwrap().echo = 0.5;
    p.channel_mut(pad).unwrap().volume = 0.55;
    p.channel_mut(bass).unwrap().volume = 0.9;

    // Drum beat (1 bar)
    let beat = p.new_pattern();
    {
        let pat = p.pattern_mut(beat).unwrap();
        pat.name = "BEAT".into();
        let mut d = vec![];
        for s in [0, 6, 8] {
            d.push(n(s, 1, 0, 120));
        }
        for s in [4, 12] {
            d.push(n(s, 1, 1, 115));
        }
        for s in (0..16).step_by(2) {
            if s != 14 {
                d.push(n(s, 1, 2, if s % 4 == 0 { 100 } else { 70 }));
            }
        }
        d.push(n(14, 2, 3, 90));
        pat.notes.insert(drums, d);
    }

    let chords: [[u8; 3]; 4] = [[69, 72, 76], [65, 69, 72], [67, 72, 76], [67, 71, 74]];
    let roots = [45u8, 41, 48, 43];

    // Bass + arp (4 bars)
    let groove = p.new_pattern();
    {
        let pat = p.pattern_mut(groove).unwrap();
        pat.name = "GROOVE".into();
        pat.len = BAR * 4;
        let mut b = vec![];
        let mut a = vec![];
        for (bar, (&root, chord)) in roots.iter().zip(chords.iter()).enumerate() {
            let o = bar as u32 * 16;
            for e in 0..8 {
                let key = if e % 2 == 0 { root } else { root + 12 };
                b.push(n(o + e * 2, 2, key, 110));
            }
            for &k in chord {
                a.push(n(o, 16, k, 100));
            }
        }
        pat.notes.insert(bass, b);
        pat.notes.insert(arp, a);
    }

    // Lead melody (4 bars)
    let melody = p.new_pattern();
    {
        let pat = p.pattern_mut(melody).unwrap();
        pat.name = "MELODY".into();
        pat.len = BAR * 4;
        let m = vec![
            n(0, 4, 76, 110),
            n(4, 2, 74, 100),
            n(6, 2, 72, 100),
            n(8, 4, 74, 110),
            n(12, 4, 76, 105),
            n(16, 6, 81, 115),
            n(22, 2, 79, 100),
            n(24, 4, 77, 105),
            n(28, 4, 76, 100),
            n(32, 4, 76, 110),
            n(36, 4, 79, 105),
            n(40, 6, 84, 120),
            n(46, 2, 83, 100),
            n(48, 4, 86, 115),
            n(52, 4, 83, 105),
            n(56, 8, 79, 110),
        ];
        pat.notes.insert(lead, m);
        let mut s = vec![];
        for (bar, chord) in chords.iter().enumerate() {
            for &k in chord {
                s.push(n(bar as u32 * 16, 16, k - 12, 90));
            }
        }
        pat.notes.insert(pad, s);
    }

    let mut clips = vec![];
    for bar in 0..12 {
        clips.push(Clip { pattern: beat, lane: 0, start: bar * BAR, len: BAR });
    }
    for start in [0, 4, 8] {
        clips.push(Clip { pattern: groove, lane: 1, start: start * BAR, len: 4 * BAR });
    }
    for start in [4, 8] {
        clips.push(Clip { pattern: melody, lane: 2, start: start * BAR, len: 4 * BAR });
    }
    p.clips = clips;
    p
}

/// A fresh, mostly empty project with a sensible starting rack.
pub fn new_project() -> Project {
    let mut p = Project::empty();
    p.add_channel("NES DRUMS", ChannelKind::Drums(kit("NES KIT")));
    p.add_channel("PULSE 1", ChannelKind::Synth(preset("PULSE LEAD")));
    p.add_channel("PULSE 2", ChannelKind::Synth(preset("THIN LEAD 25%")));
    p.add_channel("TRIANGLE", ChannelKind::Synth(preset("TRIANGLE BASS")));
    p.new_pattern();
    p
}
