//! Generates the example songs in `demo_projects/` (not part of the app).
//!
//!     cargo test generate_demo_projects -- --ignored
//!
//! Songs are written with a tiny text notation so they're easy to tweak:
//! `mel("E5/2 G5/2 -/4 C6/8!")` = E5 for 2 sixteenths, G5 for 2, rest 4,
//! accented C6 for 8. `~` after a note = soft. Drum lines are 16 steps per bar:
//! `x` hit, `X` accent, `o` soft, `.` rest.

use crate::chip::snes::FIR_PRESETS;
use crate::presets::{kit, preset};
use crate::project::*;
use crate::sample_import::{self, Quality, Wav};
use std::path::Path;

fn key(name: &str) -> u8 {
    let b = name.as_bytes();
    let base = match b[0] {
        b'C' => 0,
        b'D' => 2,
        b'E' => 4,
        b'F' => 5,
        b'G' => 7,
        b'A' => 9,
        b'B' => 11,
        _ => panic!("bad note {name}"),
    };
    let (acc, rest) = match b.get(1) {
        Some(b'#') => (1, &name[2..]),
        Some(b'b') => (-1, &name[2..]),
        _ => (0, &name[1..]),
    };
    let oct: i32 = rest.parse().unwrap_or_else(|_| panic!("bad octave in {name}"));
    ((oct + 1) * 12 + base + acc) as u8
}

/// Melody notation -> notes (starting at step 0).
fn mel(s: &str) -> Vec<Note> {
    let mut t = 0u32;
    let mut out = vec![];
    for tok in s.split_whitespace() {
        let (body, vel) = if let Some(b) = tok.strip_suffix('!') {
            (b, 122)
        } else if let Some(b) = tok.strip_suffix('~') {
            (b, 72)
        } else {
            (tok, 100)
        };
        let (n, len) = body.split_once('/').unwrap_or_else(|| panic!("bad token {tok}"));
        let len: u32 = len.parse().unwrap();
        if n != "-" {
            out.push(Note { start: t * STEP, len: len * STEP, key: key(n), vel });
        }
        t += len;
    }
    out
}

/// Drum lines: (pad, 16 chars per bar).
fn drums(lines: &[(u8, &str)]) -> Vec<Note> {
    let mut out = vec![];
    for &(pad, line) in lines {
        for (i, c) in line.chars().filter(|c| !c.is_whitespace()).enumerate() {
            let vel = match c {
                'x' => 100,
                'X' => 125,
                'o' => 68,
                _ => continue,
            };
            out.push(Note { start: i as u32 * STEP, len: STEP, key: pad, vel });
        }
    }
    out
}

/// One chord per bar, each note held for the bar.
fn pad_chords(chords: &[&[u8]], vel: u8) -> Vec<Note> {
    chords
        .iter()
        .enumerate()
        .flat_map(|(bar, c)| c.iter().map(move |&k| Note { start: bar as u32 * BAR, len: BAR, key: k, vel }))
        .collect()
}

/// Repeat a one-bar rhythm per chord. `f(chord, step_notes)` builds each bar.
fn per_bar(chords: &[&[u8]], f: impl Fn(&[u8]) -> Vec<Note>) -> Vec<Note> {
    chords
        .iter()
        .enumerate()
        .flat_map(|(bar, c)| f(c).into_iter().map(move |n| Note { start: n.start + bar as u32 * BAR, ..n }))
        .collect()
}

fn shift(notes: &[Note], steps: i32, semis: i32, vel_scale: f32) -> Vec<Note> {
    notes
        .iter()
        .map(|n| Note {
            start: (n.start as i32 + steps * STEP as i32).max(0) as u32,
            key: (n.key as i32 + semis) as u8,
            vel: ((n.vel as f32 * vel_scale) as u8).max(1),
            ..*n
        })
        .collect()
}

fn n(step: u32, len: u32, key: u8, vel: u8) -> Note {
    Note { start: step * STEP, len: len * STEP, key, vel }
}

struct Song {
    p: Project,
}

impl Song {
    fn new(name: &str, bpm: f32) -> Self {
        let mut p = Project::empty();
        p.name = name.into();
        p.bpm = bpm;
        Self { p }
    }
    fn chan(&mut self, name: &str, kind: ChannelKind, vol: f32, pan: f32, echo: f32) -> u32 {
        let id = self.p.add_channel(name, kind);
        let c = self.p.channel_mut(id).unwrap();
        c.volume = vol;
        c.pan = pan;
        c.echo = echo;
        id
    }
    fn folder(&mut self, name: &str) -> u32 {
        let id = self.p.new_folder();
        self.p.folders.iter_mut().find(|f| f.id == id).unwrap().name = name.into();
        id
    }
    fn pattern(&mut self, name: &str, bars: u32, folder: u32, color: u8, parts: Vec<(u32, Vec<Note>)>) -> u32 {
        let id = self.p.new_pattern();
        let pat = self.p.pattern_mut(id).unwrap();
        pat.name = name.into();
        pat.len = bars * BAR;
        pat.folder = Some(folder);
        pat.color = color;
        for (c, notes) in parts {
            let notes: Vec<Note> = notes.into_iter().filter(|n| n.start < pat.len).map(|n| Note { len: n.len.min(pat.len - n.start), ..n }).collect();
            pat.notes.entry(c).or_default().extend(notes);
        }
        id
    }
    fn place(&mut self, pattern: u32, lane: u32, bar: u32) {
        let len = self.p.pattern(pattern).unwrap().len;
        self.p.clips.push(Clip { pattern, lane, start: bar * BAR, len });
    }
    fn place_many(&mut self, pattern: u32, lane: u32, bars: &[u32]) {
        for &b in bars {
            self.place(pattern, lane, b);
        }
    }
}

// ---------------------------------------------------------------------------
// 1. OVERWORLD — pure NES, C major, 150 bpm
// ---------------------------------------------------------------------------

pub fn overworld() -> Project {
    let mut s = Song::new("OVERWORLD", 150.0);
    s.p.scale = ScaleSettings { root: 0, kind: ScaleKind::Major, lock: false };
    s.p.nes_filter = NesFilter::Warm;
    let dr = s.chan("DRUMS", ChannelKind::Drums(kit("NES KIT")), 0.8, 0.0, 0.0);
    let lead = s.chan("LEAD", ChannelKind::Synth(preset("PULSE LEAD")), 0.75, -0.1, 0.15);
    let echo = s.chan("FAKE ECHO", ChannelKind::Synth(preset("THIN LEAD 25%")), 0.42, 0.45, 0.0);
    let arp = s.chan("ARP", ChannelKind::Synth(preset("ARP HELD CHORDS")), 0.45, -0.4, 0.1);
    let bass = s.chan("TRI BASS", ChannelKind::Synth(preset("TRIANGLE BASS")), 0.95, 0.0, 0.0);
    let f_dr = s.folder("DRUMS");
    let f_a = s.folder("VERSE");
    let f_b = s.folder("BRIDGE + END");

    let beat = s.pattern("BEAT", 1, f_dr, 12, vec![(dr, drums(&[(0, "x.......x.x....."), (1, "....x.......x..."), (2, "x.x.x.x.x.x.x..."), (3, "..............x.")]))]);
    let crash = s.pattern("BEAT + CRASH", 1, f_dr, 12, vec![(dr, drums(&[(0, "X.......x.x....."), (1, "....x.......x..."), (2, "..x.x.x.x.x.x..."), (3, "..............x."), (5, "x...............")]))]);
    let fill = s.pattern("FILL", 1, f_dr, 14, vec![(dr, drums(&[(0, "x.......x......."), (1, "....x.......xxXX"), (2, "x.x.x.x.x.x....."), (4, "........o.x.....")]))]);

    let c = |n: &str| key(n);
    let ch_a: [&[u8]; 4] = [&[c("C4"), c("E4"), c("G4")], &[c("A3"), c("C4"), c("E4")], &[c("F3"), c("A3"), c("C4")], &[c("G3"), c("B3"), c("D4")]];
    let ch_b: [&[u8]; 4] = [&[c("F3"), c("A3"), c("C4")], &[c("G3"), c("B3"), c("D4")], &[c("E3"), c("G3"), c("B3")], &[c("A3"), c("C4"), c("E4")]];
    let bass_bar = |root: u8| (0..8).map(|i| n(i * 2, 2, if i % 2 == 0 { root } else { root + 12 }, 110)).collect::<Vec<_>>();
    let roots = |chs: &[&[u8]]| chs.iter().map(|c| c[0] % 12 + 36 + if c[0] % 12 < 4 { 12 } else { 0 }).collect::<Vec<u8>>();

    let mut bass_a = vec![];
    for (i, r) in roots(&ch_a).into_iter().enumerate() {
        bass_a.extend(shift(&bass_bar(r), i as i32 * 16, 0, 1.0));
    }
    let mut bass_b = vec![];
    for (i, r) in roots(&ch_b).into_iter().enumerate() {
        bass_b.extend(shift(&bass_bar(r), i as i32 * 16, 0, 1.0));
    }
    let harm_a = s.pattern("CHORDS A", 4, f_a, 9, vec![(arp, pad_chords(&ch_a, 95)), (bass, bass_a.clone())]);
    let harm_b = s.pattern("CHORDS B", 4, f_b, 10, vec![(arp, pad_chords(&ch_b, 95)), (bass, bass_b)]);

    let mel_a = mel("E5/2 G5/2 C6/4 B5/2 G5/2 E5/4  A5/4 G5/2 E5/2 C5/4 E5/4  F5/2 A5/2 C6/4 D6/2 C6/2 A5/4  B5/4 A5/2 G5/2 D5/8");
    let mel_a2 = mel("E5/2 G5/2 C6/4 B5/2 G5/2 E5/4  A5/4 G5/2 E5/2 C5/4 E5/4  F5/2 A5/2 C6/4 D6/2 C6/2 A5/4  G5/2 A5/2 B5/2 D6/2 C6/8!");
    let mel_b = mel("A5/6 G5/2 F5/4 A5/4  B5/6 A5/2 G5/4 D6/4  E6/4! D6/4 B5/4 G5/4  A5/8 -/4 E5/2 G5/2");
    // the classic NES "fake echo": same line on a second channel, 3 steps late and quieter
    let with_echo = |m: &[Note]| vec![(lead, m.to_vec()), (echo, shift(m, 3, 0, 0.8))];
    let melody_a = s.pattern("MELODY A", 4, f_a, 11, with_echo(&mel_a));
    let melody_a2 = s.pattern("MELODY A (END)", 4, f_a, 11, with_echo(&mel_a2));
    let melody_b = s.pattern("MELODY B", 4, f_b, 15, with_echo(&mel_b));
    let outro_mel = mel("C6/4 A5/4 F5/4 A5/4  D6/4 B5/4 G5/4 B5/4  C6/16!");
    let outro = s.pattern(
        "OUTRO",
        4,
        f_b,
        8,
        vec![
            (lead, outro_mel.clone()),
            (echo, shift(&outro_mel, 3, 0, 0.8)),
            (arp, pad_chords(&[&[c("F3"), c("A3"), c("C4")], &[c("G3"), c("B3"), c("D4")], &[c("C4"), c("E4"), c("G4")]], 95)),
            (bass, [bass_bar(41), shift(&bass_bar(43), 16, 0, 1.0), vec![n(32, 16, 36, 120)]].concat()),
            (dr, [drums(&[(0, "x.......x.x....."), (1, "....x.......x..."), (2, "x.x.x.x.x.x.x...")]), shift(&drums(&[(0, "x.......x......."), (1, "....x...xxxxXXXX")]), 16, 0, 1.0), shift(&drums(&[(0, "X..............."), (5, "X...............")]), 32, 0, 1.0)].concat()),
        ],
    );

    // arrangement: 4 bar intro, verse x2, bridge, verse, outro
    for bar in 0..20 {
        let p = if bar % 4 == 3 { fill } else if bar % 4 == 0 && bar > 0 { crash } else { beat };
        s.place(p, 0, bar);
    }
    s.place_many(harm_a, 1, &[0, 4, 8, 16]);
    s.place(harm_b, 1, 12);
    s.place(melody_a, 2, 4);
    s.place(melody_a2, 2, 8);
    s.place(melody_b, 2, 12);
    s.place(melody_a2, 2, 16);
    s.place(outro, 3, 20);
    s.p.loop_region = Some((4 * BAR, 12 * BAR));
    s.p.loop_on = false;
    s.p.master = 0.52;
    s.p
}

// ---------------------------------------------------------------------------
// 2. FOREST RUINS — pure SNES, D minor, 84 bpm, lots of echo
// ---------------------------------------------------------------------------

pub fn forest_ruins() -> Project {
    let mut s = Song::new("FOREST RUINS", 84.0);
    s.p.scale = ScaleSettings { root: 2, kind: ScaleKind::Minor, lock: false };
    s.p.echo = EchoSettings { delay: 9, feedback: 0.5, volume: 0.55, fir: FIR_PRESETS[1].1, fir_preset: 1 };
    let dr = s.chan("SNES KIT", ChannelKind::Drums(kit("SNES KIT")), 0.6, 0.0, 0.1);
    let harp = s.chan("HARP", ChannelKind::Synth(preset("HARP")), 0.55, -0.3, 0.45);
    let strings = s.chan("STRINGS", ChannelKind::Synth(preset("STRINGS")), 0.45, 0.1, 0.3);
    let flute = s.chan("FLUTE", ChannelKind::Synth(preset("FLUTE")), 0.8, 0.0, 0.5);
    let bass = s.chan("BASS", ChannelKind::Synth(preset("SYNTH BASS")), 0.75, 0.0, 0.0);
    let choir = s.chan("CHOIR", ChannelKind::Synth(preset("CHOIR")), 0.38, 0.25, 0.55);
    let f_dr = s.folder("RHYTHM");
    let f_h = s.folder("HARMONY");
    let f_m = s.folder("FLUTE");

    let c = |n: &str| key(n);
    let a: [&[u8]; 4] = [&[c("D3"), c("F3"), c("A3")], &[c("Bb2"), c("D3"), c("F3")], &[c("F3"), c("A3"), c("C4")], &[c("C3"), c("E3"), c("G3")]];
    let b: [&[u8]; 4] = [&[c("G3"), c("Bb3"), c("D4")], &[c("D3"), c("F3"), c("A3")], &[c("Bb2"), c("D3"), c("F3")], &[c("A3"), c("C#4"), c("E4")]];
    let harp_bar = |ch: &[u8]| {
        let tones = [ch[0] + 12, ch[1] + 12, ch[2] + 12, ch[0] + 24, ch[1] + 24];
        [0usize, 1, 2, 3, 4, 3, 2, 1].iter().enumerate().map(|(i, &t)| n(i as u32 * 2, 3, tones[t], if i == 0 { 105 } else { 80 })).collect::<Vec<_>>()
    };
    let bass_bar = |ch: &[u8]| {
        let r = ch[0] % 12 + 36;
        vec![n(0, 6, r, 110), n(6, 2, r, 80), n(8, 4, r + 7, 95), n(12, 4, r + 12, 90)]
    };
    let groove = s.pattern("GROOVE", 1, f_dr, 3, vec![(dr, drums(&[(0, "x.........x....."), (7, "....x.......x..."), (9, "o.o.o.o.o.o.o.oo")]))]);
    let groove_b = s.pattern("GROOVE + TOMS", 1, f_dr, 3, vec![(dr, drums(&[(0, "x.........x....."), (7, "....x.......x..."), (9, "o.o.o.o.o.o.o.oo"), (4, "............x.xx")]))]);
    let intro = s.pattern("INTRO", 4, f_h, 13, vec![(harp, per_bar(&a, harp_bar)), (strings, pad_chords(&a, 80))]);
    let harm_a = s.pattern("HARMONY A", 4, f_h, 13, vec![(harp, per_bar(&a, harp_bar)), (strings, pad_chords(&a, 85)), (bass, per_bar(&a, bass_bar))]);
    let harm_b = s.pattern(
        "HARMONY B",
        4,
        f_h,
        14,
        vec![(harp, per_bar(&b, harp_bar)), (strings, pad_chords(&b, 85)), (bass, per_bar(&b, bass_bar)), (choir, pad_chords(&b, 90).into_iter().map(|n| Note { key: n.key + 12, ..n }).collect())],
    );
    let fl_a = s.pattern("THEME A", 4, f_m, 11, vec![(flute, mel("D5/4 F5/4 A5/6 G5/2  F5/6 D5/2 Bb4/8  C5/4 F5/4 A5/4 C6/4  Bb5/4 A5/4 G5/8"))]);
    let fl_a2 = s.pattern("THEME A (HIGH)", 4, f_m, 11, vec![(flute, mel("D6/4 C6/4 A5/6 G5/2  F5/6 G5/2 D5/8  C5/4 F5/4 A5/4 C6/4  E6/4! D6/4 C6/8"))]);
    let fl_b = s.pattern("THEME B", 4, f_m, 10, vec![(flute, mel("G5/6 Bb5/2 D6/8!  C6/4 A5/4 F5/8  D6/4 Bb5/4 F5/4 D5/4  C#6/8 E6/4 A5/4"))]);
    let end = s.pattern(
        "ENDING",
        2,
        f_h,
        8,
        vec![
            (harp, harp_bar(&[c("D3"), c("F3"), c("A3")])),
            (strings, vec![n(0, 32, c("D3"), 85), n(0, 32, c("F3"), 85), n(0, 32, c("A3"), 85)]),
            (choir, vec![n(0, 32, c("D4"), 85), n(0, 32, c("A4"), 80)]),
            (bass, vec![n(0, 32, 38, 110)]),
            (flute, mel("D6/16")),
        ],
    );
    s.place(intro, 1, 0);
    s.place_many(harm_a, 1, &[4, 8, 16]);
    s.place(harm_b, 1, 12);
    s.place(end, 1, 20);
    for bar in 4..20 {
        s.place(if bar % 4 == 3 { groove_b } else { groove }, 0, bar);
    }
    s.place(fl_a, 2, 4);
    s.place(fl_a2, 2, 8);
    s.place(fl_b, 2, 12);
    s.place(fl_a, 2, 16);
    s.p.master = 1.0;
    s.p
}

// ---------------------------------------------------------------------------
// 3. BOSS RUSH — NES + SNES mixed, E harmonic minor, 168 bpm
// ---------------------------------------------------------------------------

pub fn boss_rush() -> Project {
    let mut s = Song::new("BOSS RUSH", 168.0);
    s.p.scale = ScaleSettings { root: 4, kind: ScaleKind::HarmonicMinor, lock: false };
    s.p.echo = EchoSettings { delay: 5, feedback: 0.35, volume: 0.4, fir: FIR_PRESETS[2].1, fir_preset: 2 };
    let dr = s.chan("DPCM DRUMS", ChannelKind::Drums(kit("NES DPCM KIT")), 0.85, 0.0, 0.0);
    let bass = s.chan("TRI BASS", ChannelKind::Synth(preset("TRIANGLE BASS")), 0.95, 0.0, 0.0);
    let brass = s.chan("BRASS", ChannelKind::Synth(preset("BRASS")), 0.5, 0.2, 0.15);
    let lead = s.chan("LEAD", ChannelKind::Synth(preset("SLIDE LEAD")), 0.7, -0.1, 0.25);
    let arp = s.chan("ARP", ChannelKind::Synth(preset("ARP HELD CHORDS")), 0.38, 0.4, 0.1);
    let laser = s.chan("LASER", ChannelKind::Synth(preset("LASER")), 0.45, -0.4, 0.3);
    let f_dr = s.folder("DRUMS");
    let f_r = s.folder("RIFFS");
    let f_l = s.folder("LEADS");

    let c = |n: &str| key(n);
    let a: [&[u8]; 4] = [&[c("E4"), c("G4"), c("B4")], &[c("C4"), c("E4"), c("G4")], &[c("D4"), c("F#4"), c("A4")], &[c("B3"), c("D#4"), c("F#4")]];
    let b: [&[u8]; 4] = [&[c("A3"), c("C4"), c("E4")], &[c("E4"), c("G4"), c("B4")], &[c("C4"), c("E4"), c("G4")], &[c("B3"), c("D#4"), c("F#4")]];
    let bass_bar = |ch: &[u8]| {
        let r = ch[0] % 12 + 28 + if ch[0] % 12 < 4 { 12 } else { 0 };
        [0u8, 0, 12, 0, 0, 12, 0, 12].iter().enumerate().map(|(i, &o)| n(i as u32 * 2, 2, r + o, if i % 2 == 0 { 115 } else { 90 })).collect::<Vec<_>>()
    };
    let stabs = |ch: &[u8]| ch.iter().flat_map(|&k| [n(0, 3, k + 12, 115), n(6, 3, k + 12, 100), n(12, 4, k + 12, 110)]).collect::<Vec<_>>();
    let beat = s.pattern("BEAT", 1, f_dr, 8, vec![(dr, drums(&[(0, "x..x....x.x....."), (1, "....x.......x..."), (2, "oxoxoxoxoxoxoxox")]))]);
    let crash = s.pattern("BEAT + CRASH", 1, f_dr, 8, vec![(dr, drums(&[(0, "X..x....x.x....."), (1, "....x.......x..."), (2, "..oxoxoxoxoxoxox"), (5, "x...............")]))]);
    let fill = s.pattern("TOM FILL", 1, f_dr, 9, vec![(dr, drums(&[(0, "x..x....x......."), (1, "....x.......x..x"), (4, "........xxx.xx.X")]))]);
    let intro = s.pattern("INTRO", 4, f_r, 12, vec![(bass, per_bar(&a, bass_bar))]);
    let riff_a = s.pattern("RIFF A", 4, f_r, 12, vec![(bass, per_bar(&a, bass_bar)), (brass, per_bar(&a, stabs)), (arp, pad_chords(&a, 90))]);
    let riff_b = s.pattern("RIFF B", 4, f_r, 13, vec![(bass, per_bar(&b, bass_bar)), (brass, per_bar(&b, stabs)), (arp, pad_chords(&b, 90))]);
    let lead_a = s.pattern("LEAD A", 4, f_l, 11, vec![(lead, mel("E5/2 F#5/2 G5/4 B5/4 A5/2 G5/2  E5/6 G5/2 C6/4 B5/4  A5/2 B5/2 A5/2 F#5/2 D5/4 F#5/4  D#5/4 F#5/4 B5/8!"))]);
    let lead_b = s.pattern(
        "LEAD B + LASERS",
        4,
        f_l,
        10,
        vec![
            (lead, mel("C6/4! B5/2 A5/2 E5/8  G5/4 F#5/2 E5/2 B4/8  E5/2 G5/2 C6/2 E6/2 D6/4 C6/4  B5/8 D#6/4 F#6/4!")),
            (laser, vec![n(0, 4, c("C6"), 110), n(16, 4, c("C6"), 110), n(32, 4, c("C6"), 110), n(48, 2, c("C6"), 110), n(52, 2, c("C6"), 110), n(56, 2, c("C6"), 120)]),
        ],
    );
    let hit = s.pattern("FINAL HIT", 1, f_r, 8, vec![(dr, drums(&[(0, "X..............."), (5, "X...............")])), (bass, vec![n(0, 8, 40, 127)]), (brass, a[0].iter().map(|&k| n(0, 8, k + 12, 127)).collect()), (laser, vec![n(0, 6, c("E6"), 120)])]);
    for bar in 0..20 {
        let p = if bar % 4 == 3 { fill } else if bar % 4 == 0 && bar >= 4 { crash } else { beat };
        s.place(p, 0, bar);
    }
    s.place(intro, 1, 0);
    s.place_many(riff_a, 1, &[4, 8, 16]);
    s.place(riff_b, 1, 12);
    s.place(hit, 1, 20);
    s.place_many(lead_a, 2, &[4, 8, 16]);
    s.place(lead_b, 2, 12);
    s.p.loop_region = Some((12 * BAR, 16 * BAR));
    s.p.master = 0.52;
    s.p
}

// ---------------------------------------------------------------------------
// 4. LO-FI ARCADE — swing, crushed drums, 7th chords and a custom sample
// ---------------------------------------------------------------------------

/// A synthesised "ooh" vocal (formant synthesis) at 220 Hz, 44.1 kHz.
pub fn ooh_vocal() -> Wav {
    let rate = 44100u32;
    let secs = 1.6;
    let n = (rate as f32 * secs) as usize;
    let f0 = 220.0f32;
    let formants = [(330.0f32, 1.0f32, 90.0f32), (870.0, 0.35, 120.0), (2300.0, 0.08, 200.0)];
    let mut rng = 0x1234_5678u32;
    let mut lp = 0.0f32;
    let mut phase = 0.0f32;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / rate as f32;
        let vib = 1.0 + 0.006 * (t * 5.2 * std::f32::consts::TAU).sin() * (t / 0.4).min(1.0);
        phase += f0 * vib / rate as f32;
        let mut s = 0.0;
        for h in 1..40 {
            let f = f0 * h as f32;
            if f > 8000.0 {
                break;
            }
            let amp: f32 = formants.iter().map(|&(fc, g, bw)| g * (-((f - fc) / bw).powi(2) / 2.0).exp()).sum::<f32>() + 0.02 / h as f32;
            s += amp * (phase * h as f32 * std::f32::consts::TAU).sin();
        }
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        lp += 0.1 * ((rng as f32 / u32::MAX as f32 - 0.5) - lp);
        let env = (t / 0.08).min(1.0) * if t > secs - 0.2 { (secs - t) / 0.2 } else { 1.0 };
        out.push((s * 0.5 + lp * 0.15) * env);
    }
    Wav { pcm: out, rate, channels: 1 }
}

pub fn lofi_arcade() -> Project {
    let mut s = Song::new("LO-FI ARCADE", 80.0);
    s.p.swing = 0.32;
    s.p.scale = ScaleSettings { root: 5, kind: ScaleKind::Major, lock: false };
    s.p.echo = EchoSettings { delay: 12, feedback: 0.45, volume: 0.5, fir: FIR_PRESETS[3].1, fir_preset: 3 };
    // a home-made sample, converted to SNES BRR at 16 kHz just like an import
    let vox_id = s.p.alloc_id();
    let vox_sample = sample_import::build(
        vox_id,
        &ooh_vocal(),
        &sample_import::Options { name: "OOH VOX".into(), root_key: 57, quality: Quality::Mid, loop_from: Some(0.4), ..Default::default() },
    );
    s.p.samples.push(vox_sample);

    let dr = s.chan("DUSTY DRUMS", ChannelKind::Drums(kit("SNES KIT")), 0.75, 0.0, 0.05);
    s.p.channel_mut(dr).unwrap().crush = 3;
    s.p.channel_mut(dr).unwrap().bits = 7;
    let keys = s.chan("E.PIANO", ChannelKind::Synth(preset("E.PIANO")), 0.5, -0.15, 0.35);
    let bass = s.chan("TRI BASS", ChannelKind::Synth(preset("TRIANGLE BASS")), 0.8, 0.0, 0.0);
    let mut vox_inst = Instrument { source: Source::Snes { sample: crate::chip::samples::SampleId::User(vox_id) }, ..Default::default() };
    vox_inst.adsr = crate::chip::snes::Adsr { attack: 10, decay: 5, sustain_level: 6, sustain_rate: 0, release: 14 };
    let vox = s.chan("OOH VOX", ChannelKind::Synth(vox_inst), 0.5, 0.3, 0.55);
    let lead = s.chan("SOFT LEAD", ChannelKind::Synth(preset("SOFT PAD")), 0.42, 0.1, 0.5);
    let f_dr = s.folder("BEATS");
    let f_k = s.folder("CHORDS");
    let f_m = s.folder("TOPLINE");

    let c = |n: &str| key(n);
    let a: [&[u8]; 4] = [&[c("F3"), c("A3"), c("C4"), c("E4")], &[c("A3"), c("C4"), c("E4"), c("G4")], &[c("D3"), c("F3"), c("A3"), c("C4")], &[c("Bb2"), c("D3"), c("F3"), c("A3")]];
    let b: [&[u8]; 4] = [&[c("G3"), c("Bb3"), c("D4"), c("F4")], &[c("C3"), c("E3"), c("G3"), c("Bb3")], &[c("F3"), c("A3"), c("C4"), c("E4")], &[c("F3"), c("A3"), c("C4"), c("E4")]];
    let comp = |ch: &[u8]| ch.iter().flat_map(|&k| [n(0, 6, k, 85), n(10, 5, k, 70)]).collect::<Vec<_>>();
    let bass_bar = |ch: &[u8]| {
        let r = ch[0] % 12 + 36;
        vec![n(0, 6, r, 110), n(7, 2, r, 80), n(10, 2, r + 12, 90), n(12, 4, r + 7, 95)]
    };
    let beat = s.pattern("DUSTY BEAT", 1, f_dr, 5, vec![(dr, drums(&[(0, "x......x..x....."), (1, "....x.......x..."), (2, "o.o.o.o.o.o.o.o."), (7, "..........o.....")]))]);
    let beat2 = s.pattern("DUSTY BEAT 2", 1, f_dr, 5, vec![(dr, drums(&[(0, "x......x..x..x.."), (1, "....x.......x..o"), (2, "o.o.o.o.o.o.o.o."), (3, "..............o.")]))]);
    let ch_a = s.pattern("CHORDS A", 4, f_k, 14, vec![(keys, per_bar(&a, comp)), (bass, per_bar(&a, bass_bar))]);
    let ch_b = s.pattern("CHORDS B", 4, f_k, 15, vec![(keys, per_bar(&b, comp)), (bass, per_bar(&b, bass_bar))]);
    let vox_line = |notes: &[(&str, u32, u32)]| notes.iter().map(|&(k, at, len)| n(at, len, c(k), 95)).collect::<Vec<_>>();
    let vox_a = s.pattern("VOX A", 4, f_m, 13, vec![(vox, vox_line(&[("A4", 0, 12), ("G4", 16, 12), ("F4", 32, 12), ("D4", 48, 8), ("F4", 56, 8)]))]);
    let vox_b = s.pattern("VOX B", 4, f_m, 13, vec![(vox, vox_line(&[("D5", 0, 14), ("C5", 16, 14), ("A4", 32, 30)]))]);
    let top_a = s.pattern("TOPLINE A", 4, f_m, 11, vec![(lead, mel("-/4 A5/2 C6/2 E6/4 C6/4  G5/6 E5/2 C5/8  -/4 F5/2 A5/2 C6/4 A5/4  D6/8 C6/4 A5/4"))]);
    let top_b = s.pattern("TOPLINE B", 4, f_m, 10, vec![(lead, mel("Bb5/6 A5/2 G5/8  E5/4 G5/4 Bb5/8  A5/16  -/16"))]);
    s.place(ch_a, 1, 0);
    s.place(vox_a, 2, 0);
    for bar in 4..20 {
        s.place(if bar % 4 == 3 { beat2 } else { beat }, 0, bar);
    }
    s.place_many(ch_a, 1, &[4, 8, 16]);
    s.place(ch_b, 1, 12);
    s.place_many(vox_a, 2, &[8, 16]);
    s.place(vox_b, 2, 12);
    s.place_many(top_a, 3, &[4, 8, 16]);
    s.place(top_b, 3, 12);
    s.place(ch_a, 1, 20);
    s.place(vox_b, 2, 20);
    s.p.master = 0.95;
    s.p
}

// ---------------------------------------------------------------------------
// files for trying the importers
// ---------------------------------------------------------------------------

/// Flatten a project's arrangement into MIDI tracks (GM programs + drums on ch 10).
pub fn to_midi(p: &Project, programs: &[(u32, u8)]) -> Vec<u8> {
    let gm_drum = [36u8, 38, 42, 46, 45, 49, 39, 56];
    let mut tracks: Vec<(String, u8, Option<u8>, Vec<(u32, u32, u8, u8)>)> = vec![];
    let mut next_ch = 0u8;
    for ch in &p.channels {
        let drums = ch.is_drums();
        let midi_ch = if drums { 9 } else {
            let c = next_ch;
            next_ch += if next_ch == 8 { 2 } else { 1 };
            c
        };
        let mut notes = vec![];
        for clip in &p.clips {
            let Some(pat) = p.pattern(clip.pattern) else { continue };
            for nn in pat.notes_for(ch.id) {
                let start = clip.start + nn.start;
                if start < clip.end() {
                    let key = if drums { gm_drum[(nn.key as usize).min(7)] } else { nn.key };
                    notes.push((start, nn.len.min(clip.end() - start), key, nn.vel));
                }
            }
        }
        let prog = programs.iter().find(|(c, _)| *c == ch.id).map(|(_, p)| *p);
        tracks.push((ch.name.clone(), midi_ch, prog, notes));
    }
    let refs: Vec<(&str, u8, Option<u8>, Vec<(u32, u32, u8, u8)>)> = tracks.iter().map(|(n, c, p, v)| (n.as_str(), *c, *p, v.clone())).collect();
    crate::midi_file::tests::write_smf(PPQ as u16, p.bpm, &refs)
}

fn write_wav(path: &Path, w: &Wav) {
    let spec = hound::WavSpec { channels: 1, sample_rate: w.rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut wr = hound::WavWriter::create(path, spec).unwrap();
    for &s in &w.pcm {
        wr.write_sample((s.clamp(-1.0, 1.0) * 30000.0) as i16).unwrap();
    }
    wr.finalize().unwrap();
}

pub fn all() -> Vec<(&'static str, Project)> {
    vec![("01_overworld", overworld()), ("02_forest_ruins", forest_ruins()), ("03_boss_rush", boss_rush()), ("04_lofi_arcade", lofi_arcade())]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{render_offline, PlayMode};
    use std::sync::Arc;

    fn root() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("demo_projects")
    }

    #[test]
    fn notation() {
        assert_eq!(key("C4"), 60);
        assert_eq!(key("A4"), 69);
        assert_eq!(key("Bb2"), 46);
        assert_eq!(key("C#6"), 85);
        let m = mel("E5/2 -/2 G5/4!");
        assert_eq!(m.len(), 2);
        assert_eq!((m[1].start, m[1].len, m[1].vel), (4 * STEP, 4 * STEP, 122));
        assert_eq!(drums(&[(1, "x...X...")]).len(), 2);
    }

    /// Every demo must render loud enough, without clipping or going silent.
    #[test]
    fn demos_sound_sane() {
        for (name, p) in all() {
            assert!(!p.clips.is_empty(), "{name}");
            let audio = render_offline(Arc::new(p), 22050.0, PlayMode::Song, 1, |_| {});
            let peak = audio.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            let rms = (audio.iter().map(|x| x * x).sum::<f32>() / audio.len() as f32).sqrt();
            let hot = audio.iter().filter(|x| x.abs() > 0.95).count() as f32 / audio.len() as f32;
            assert!(rms > 0.04, "{name}: too quiet (rms {rms})");
            assert!(peak <= 1.0 && hot < 0.002, "{name}: clipping ({hot})");
            // no long silent gaps in the middle of the song
            let block = 22050 / 2 * 2;
            let blocks: Vec<f32> = audio.chunks(block).map(|b| b.iter().fold(0.0f32, |m, x| m.max(x.abs()))).collect();
            let n = blocks.len();
            assert!(blocks[1..n.saturating_sub(4)].iter().all(|&b| b > 0.01), "{name}: silent gap");
        }
    }

    /// The committed files open with the app's real loaders.
    #[test]
    fn committed_demo_files_load() {
        let dir = root();
        for (file, p) in all() {
            let text = std::fs::read_to_string(dir.join(format!("{file}.s8"))).expect("run generate_demo_projects");
            let loaded: Project = serde_json::from_str(&text).unwrap();
            assert!(loaded == p, "{file}.s8 is out of date: regenerate it");
        }
        let song = crate::midi_file::parse(&std::fs::read(dir.join("import_me/boss_rush.mid")).unwrap()).unwrap();
        assert_eq!(song.parts.len(), 6);
        assert!(song.parts.iter().any(|p| p.is_drums()));
        assert_eq!(song.bpm.map(|b| b.round()), Some(168.0));
        let wav = crate::sample_import::read_wav(&dir.join("import_me/ooh_vocal.wav")).unwrap();
        assert!((wav.secs() - 1.6).abs() < 0.01);
    }

    /// MP3 previews for listening away from the app (not committed).
    #[test]
    #[ignore]
    fn render_demo_previews() {
        let dir = std::path::PathBuf::from("/tmp/super8_previews");
        std::fs::create_dir_all(&dir).unwrap();
        for (file, p) in all() {
            crate::export::export(Arc::new(p), PlayMode::Song, 1, crate::export::Format::Mp3, &dir.join(format!("{file}.mp3")), |_| {}).unwrap();
        }
    }

    #[test]
    #[ignore]
    fn generate_demo_projects() {
        let dir = root();
        std::fs::create_dir_all(dir.join("import_me")).unwrap();
        for (file, p) in all() {
            let json = serde_json::to_string_pretty(&p).unwrap();
            std::fs::write(dir.join(format!("{file}.s8")), json).unwrap();
        }
        // a MIDI file to try FILE > IMPORT MIDI with (the boss theme as General MIDI)
        let boss = boss_rush();
        let id = |name: &str| boss.channels.iter().find(|c| c.name == name).unwrap().id;
        let progs = [(id("TRI BASS"), 33), (id("BRASS"), 61), (id("LEAD"), 81), (id("ARP"), 4), (id("LASER"), 98)];
        std::fs::write(dir.join("import_me/boss_rush.mid"), to_midi(&boss, &progs)).unwrap();
        // a WAV to try + IMPORT WAV with
        write_wav(&dir.join("import_me/ooh_vocal.wav"), &ooh_vocal());
    }
}
