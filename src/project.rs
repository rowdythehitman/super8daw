//! Song data model. Everything here is plain data (serde) so projects can be
//! saved as JSON and cheaply snapshotted for undo / the audio thread.

use crate::chip::samples::{bank, midi_freq, SampleId};
use crate::chip::snes::{Adsr, BrrSample};
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Ticks per quarter note.
pub const PPQ: u32 = 96;
pub const STEP: u32 = PPQ / 4; // one 16th
pub const BAR: u32 = PPQ * 4;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub start: u32,
    pub len: u32,
    pub key: u8,
    pub vel: u8,
}

impl Note {
    pub fn end(&self) -> u32 {
        self.start + self.len
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub id: u32,
    pub name: String,
    pub color: u8,
    /// length in ticks
    pub len: u32,
    /// notes per channel id
    pub notes: BTreeMap<u32, Vec<Note>>,
    /// library folder this pattern lives in (None = loose)
    #[serde(default)]
    pub folder: Option<u32>,
}

/// A folder in the pattern library (purely organisational).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub id: u32,
    pub name: String,
    pub color: u8,
}

impl Pattern {
    pub fn notes_for(&self, chan: u32) -> &[Note] {
        self.notes.get(&chan).map(|v| v.as_slice()).unwrap_or(&[])
    }
    pub fn is_empty(&self) -> bool {
        self.notes.values().all(|v| v.is_empty())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub pattern: u32,
    pub lane: u32,
    pub start: u32,
    pub len: u32,
}

impl Clip {
    pub fn end(&self) -> u32 {
        self.start + self.len
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    /// NES 2A03 pulse wave, duty 0..3 (12.5 / 25 / 50 / 75 %)
    NesPulse { duty: u8 },
    /// NES triangle (no volume control on hardware!)
    NesTriangle,
    /// NES noise; `short` = metallic mode-1 noise
    NesNoise { short: bool },
    /// NES delta-modulation sample (drums)
    NesDpcm { sample: SampleId },
    /// SNES BRR sample with hardware ADSR
    Snes { sample: SampleId },
}

impl Source {
    pub fn is_nes(&self) -> bool {
        !matches!(self, Source::Snes { .. })
    }
    pub fn label(&self) -> String {
        match self {
            Source::NesPulse { duty } => format!("NES PULSE {}", ["12%", "25%", "50%", "75%"][*duty as usize & 3]),
            Source::NesTriangle => "NES TRIANGLE".into(),
            Source::NesNoise { short } => if *short { "NES NOISE (METAL)".into() } else { "NES NOISE".into() },
            Source::NesDpcm { sample } => format!("NES DPCM {}", sample.name()),
            Source::Snes { sample } => format!("SNES {}", sample.name()),
        }
    }
}

/// Software volume envelope (NES drivers run these at 60 Hz in 4-bit steps).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Env {
    pub attack_ms: f32,
    pub decay_ms: f32,
    pub sustain: f32,
    pub release_ms: f32,
}

impl Default for Env {
    fn default() -> Self {
        Self { attack_ms: 0.0, decay_ms: 200.0, sustain: 0.7, release_ms: 80.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Vibrato {
    /// depth in semitones
    pub depth: f32,
    pub rate_hz: f32,
    pub delay_ms: f32,
}

impl Default for Vibrato {
    fn default() -> Self {
        Self { depth: 0.0, rate_hz: 6.0, delay_ms: 250.0 }
    }
}

/// Pitch envelope: start `semis` away and slide to the note over `time_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Sweep {
    pub semis: f32,
    pub time_ms: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArpMode {
    Up,
    Down,
    UpDown,
    Random,
    AsPlayed,
}

impl ArpMode {
    pub const ALL: [ArpMode; 5] = [ArpMode::Up, ArpMode::Down, ArpMode::UpDown, ArpMode::Random, ArpMode::AsPlayed];
    pub fn label(self) -> &'static str {
        match self {
            ArpMode::Up => "UP",
            ArpMode::Down => "DOWN",
            ArpMode::UpDown => "UP/DOWN",
            ArpMode::Random => "RANDOM",
            ArpMode::AsPlayed => "AS PLAYED",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArpRate {
    /// N frames at 60 Hz (classic chiptune speed)
    Frames(u8),
    /// note value in ticks
    Ticks(u32),
}

impl ArpRate {
    pub const ALL: [ArpRate; 8] = [
        ArpRate::Frames(1),
        ArpRate::Frames(2),
        ArpRate::Frames(3),
        ArpRate::Frames(4),
        ArpRate::Ticks(PPQ / 4),
        ArpRate::Ticks(PPQ / 6),
        ArpRate::Ticks(PPQ / 8),
        ArpRate::Ticks(PPQ / 16),
    ];
    pub fn label(self) -> String {
        match self {
            ArpRate::Frames(n) => format!("{n} FRAME{}", if n > 1 { "S" } else { "" }),
            ArpRate::Ticks(t) => match PPQ / t.max(1) {
                4 => "1/16".into(),
                6 => "1/16T".into(),
                8 => "1/32".into(),
                16 => "1/64".into(),
                _ => format!("{t} TICKS"),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Chord {
    /// arpeggiate whatever notes are held
    Held,
    Major,
    Minor,
    Seventh,
    Minor7,
    Sus4,
    Power,
    Octave,
}

impl Chord {
    pub const ALL: [Chord; 8] = [
        Chord::Held,
        Chord::Major,
        Chord::Minor,
        Chord::Seventh,
        Chord::Minor7,
        Chord::Sus4,
        Chord::Power,
        Chord::Octave,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Chord::Held => "HELD NOTES",
            Chord::Major => "MAJOR",
            Chord::Minor => "MINOR",
            Chord::Seventh => "DOM 7",
            Chord::Minor7 => "MINOR 7",
            Chord::Sus4 => "SUS 4",
            Chord::Power => "POWER (5TH)",
            Chord::Octave => "OCTAVE",
        }
    }
    pub fn intervals(self) -> &'static [i32] {
        match self {
            Chord::Held => &[0],
            Chord::Major => &[0, 4, 7],
            Chord::Minor => &[0, 3, 7],
            Chord::Seventh => &[0, 4, 7, 10],
            Chord::Minor7 => &[0, 3, 7, 10],
            Chord::Sus4 => &[0, 5, 7],
            Chord::Power => &[0, 7],
            Chord::Octave => &[0, 12],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arp {
    pub enabled: bool,
    pub mode: ArpMode,
    pub rate: ArpRate,
    pub octaves: u8,
    pub chord: Chord,
}

impl Default for Arp {
    fn default() -> Self {
        Self { enabled: false, mode: ArpMode::Up, rate: ArpRate::Frames(2), octaves: 1, chord: Chord::Held }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Instrument {
    pub source: Source,
    /// NES software envelope
    pub env: Env,
    /// SNES hardware envelope
    pub adsr: Adsr,
    pub volume: f32,
    pub vibrato: Vibrato,
    pub sweep: Sweep,
    pub arp: Arp,
    /// portamento time between notes (forces mono)
    pub glide_ms: f32,
    pub mono: bool,
    pub transpose: i32,
    pub fine: f32,
    /// pulse only: switch to `duty2` after `duty_frames` frames (0 = off)
    pub duty2: u8,
    pub duty_frames: u8,
}

impl Default for Instrument {
    fn default() -> Self {
        Self {
            source: Source::NesPulse { duty: 2 },
            env: Env::default(),
            adsr: Adsr::default(),
            volume: 1.0,
            vibrato: Vibrato::default(),
            sweep: Sweep::default(),
            arp: Arp::default(),
            glide_ms: 0.0,
            mono: false,
            transpose: 0,
            fine: 0.0,
            duty2: 0,
            duty_frames: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PadLayer {
    pub inst: Instrument,
    pub key: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrumPad {
    pub name: String,
    pub layers: Vec<PadLayer>,
    pub volume: f32,
    pub pan: f32,
    /// pads in the same non-zero choke group cut each other off (open/closed hats)
    pub choke: u8,
    /// semitone tune applied to all layers
    pub tune: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DrumKit {
    pub pads: Vec<DrumPad>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ChannelKind {
    Synth(Instrument),
    Drums(DrumKit),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Channel {
    pub id: u32,
    pub name: String,
    pub color: u8,
    pub kind: ChannelKind,
    pub volume: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    /// amount sent to the SNES echo unit
    pub echo: f32,
    /// lo-fi: sample-rate reduction (1 = off)
    pub crush: u8,
    /// lo-fi: bit depth reduction (16 = off)
    pub bits: u8,
}

impl Channel {
    pub fn is_drums(&self) -> bool {
        matches!(self.kind, ChannelKind::Drums(_))
    }
    pub fn is_nes(&self) -> bool {
        match &self.kind {
            ChannelKind::Synth(i) => i.source.is_nes(),
            ChannelKind::Drums(k) => k.pads.iter().all(|p| p.layers.iter().all(|l| l.inst.source.is_nes())),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EchoSettings {
    /// EDL: delay in 16 ms steps (0..15)
    pub delay: u8,
    pub feedback: f32,
    pub volume: f32,
    pub fir: [i8; 8],
    pub fir_preset: u8,
}

impl Default for EchoSettings {
    fn default() -> Self {
        Self { delay: 6, feedback: 0.45, volume: 0.5, fir: crate::chip::snes::FIR_PRESETS[1].1, fir_preset: 1 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NesFilter {
    /// NES front-loader: 90 Hz + 440 Hz high-pass, 14 kHz low-pass
    Authentic,
    /// Famicom-ish: gentle 37 Hz high-pass, 14 kHz low-pass
    Warm,
    Off,
}

impl NesFilter {
    pub const ALL: [NesFilter; 3] = [NesFilter::Authentic, NesFilter::Warm, NesFilter::Off];
    pub fn label(self) -> &'static str {
        match self {
            NesFilter::Authentic => "NES (THIN)",
            NesFilter::Warm => "FAMICOM (WARM)",
            NesFilter::Off => "OFF (CLEAN)",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub bpm: f32,
    /// 0..0.5 — delays every second 16th
    pub swing: f32,
    pub channels: Vec<Channel>,
    pub patterns: Vec<Pattern>,
    #[serde(default)]
    pub folders: Vec<Folder>,
    pub clips: Vec<Clip>,
    pub echo: EchoSettings,
    pub master: f32,
    pub nes_filter: NesFilter,
    pub next_id: u32,
    /// playlist loop region (start, end) in ticks
    #[serde(default)]
    pub loop_region: Option<(u32, u32)>,
    #[serde(default)]
    pub loop_on: bool,
    /// piano roll scale helper
    #[serde(default)]
    pub scale: ScaleSettings,
    /// samples imported by the user (stored BRR-compressed inside the project)
    #[serde(default)]
    pub samples: Vec<UserSample>,
}

/// A user-imported sample. Serialized as base64 BRR data (what a real SNES would store).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(into = "UserSampleFile", try_from = "UserSampleFile")]
pub struct UserSample {
    pub id: u32,
    pub name: String,
    /// key at which the sample plays at its original speed
    pub root_key: u8,
    /// sample rate the audio was stored at (32000 = full SNES quality)
    pub rate: u32,
    pub data: Arc<BrrSample>,
}

impl UserSample {
    pub fn base_freq(root_key: u8, rate: u32) -> f64 {
        // at pitch 0x1000 the DSP plays 32000 samples/s
        midi_freq(root_key as f64) * 32000.0 / rate.max(1) as f64
    }
    /// Same sample with a new root key (no re-encoding needed).
    pub fn with_root(&self, root_key: u8) -> Self {
        let d = &self.data;
        let data = Arc::new(BrrSample::from_blocks(d.name.clone(), d.blocks.clone(), d.loop_start, Self::base_freq(root_key, self.rate)));
        Self { root_key, data, ..self.clone() }
    }
}

impl PartialEq for UserSample {
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id && self.name == o.name && self.root_key == o.root_key && self.rate == o.rate
            && (Arc::ptr_eq(&self.data, &o.data) || self.data.blocks == o.data.blocks)
    }
}

#[derive(Serialize, Deserialize)]
struct UserSampleFile {
    id: u32,
    name: String,
    root_key: u8,
    rate: u32,
    loop_start: Option<usize>,
    brr: String,
}

impl From<UserSample> for UserSampleFile {
    fn from(s: UserSample) -> Self {
        let bytes: Vec<u8> = s.data.blocks.iter().flatten().copied().collect();
        Self { id: s.id, name: s.name, root_key: s.root_key, rate: s.rate, loop_start: s.data.loop_start, brr: crate::b64::encode(&bytes) }
    }
}

impl TryFrom<UserSampleFile> for UserSample {
    type Error = String;
    fn try_from(f: UserSampleFile) -> Result<Self, String> {
        let bytes = crate::b64::decode(&f.brr)?;
        if bytes.len() % 9 != 0 {
            return Err(format!("sample '{}': BRR data is not a whole number of blocks", f.name));
        }
        let blocks: Vec<[u8; 9]> = bytes.chunks(9).map(|c| c.try_into().unwrap()).collect();
        let data = Arc::new(BrrSample::from_blocks(f.name.clone(), blocks, f.loop_start, UserSample::base_freq(f.root_key, f.rate)));
        Ok(Self { id: f.id, name: f.name, root_key: f.root_key, rate: f.rate, data })
    }
}

/// Look up the BRR data for a sample id (built-in bank or project sample).
pub fn resolve_brr(id: SampleId, samples: &[UserSample]) -> Arc<BrrSample> {
    match id {
        SampleId::User(uid) => samples.iter().find(|s| s.id == uid).map(|s| s.data.clone()).unwrap_or_else(|| bank().brr(SampleId::Square)),
        _ => bank().brr(id),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ScaleKind {
    #[default]
    Off,
    Major,
    Minor,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
    Dorian,
    HarmonicMinor,
}

impl ScaleKind {
    pub const ALL: [ScaleKind; 8] = [
        ScaleKind::Off,
        ScaleKind::Major,
        ScaleKind::Minor,
        ScaleKind::MajorPentatonic,
        ScaleKind::MinorPentatonic,
        ScaleKind::Blues,
        ScaleKind::Dorian,
        ScaleKind::HarmonicMinor,
    ];
    pub fn label(self) -> &'static str {
        match self {
            ScaleKind::Off => "NO SCALE",
            ScaleKind::Major => "MAJOR",
            ScaleKind::Minor => "MINOR",
            ScaleKind::MajorPentatonic => "MAJ PENTA",
            ScaleKind::MinorPentatonic => "MIN PENTA",
            ScaleKind::Blues => "BLUES",
            ScaleKind::Dorian => "DORIAN",
            ScaleKind::HarmonicMinor => "HARM MINOR",
        }
    }
    pub fn intervals(self) -> &'static [u8] {
        match self {
            ScaleKind::Off => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            ScaleKind::Major => &[0, 2, 4, 5, 7, 9, 11],
            ScaleKind::Minor => &[0, 2, 3, 5, 7, 8, 10],
            ScaleKind::MajorPentatonic => &[0, 2, 4, 7, 9],
            ScaleKind::MinorPentatonic => &[0, 3, 5, 7, 10],
            ScaleKind::Blues => &[0, 3, 5, 6, 7, 10],
            ScaleKind::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            ScaleKind::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ScaleSettings {
    /// 0 = C .. 11 = B
    pub root: u8,
    pub kind: ScaleKind,
    /// snap new / moved notes into the scale
    pub lock: bool,
}

impl ScaleSettings {
    pub fn contains(&self, key: u8) -> bool {
        let rel = (key as i32 - self.root as i32).rem_euclid(12) as u8;
        self.kind.intervals().contains(&rel)
    }
    pub fn is_root(&self, key: u8) -> bool {
        self.kind != ScaleKind::Off && (key as i32 - self.root as i32).rem_euclid(12) == 0
    }
    /// Nearest key in the scale (prefers rounding down on ties).
    pub fn snap(&self, key: u8) -> u8 {
        if self.kind == ScaleKind::Off || !self.lock {
            return key;
        }
        for d in 0..12i32 {
            for k in [key as i32 - d, key as i32 + d] {
                if (0..=127).contains(&k) && self.contains(k as u8) {
                    return k as u8;
                }
            }
        }
        key
    }
    /// Keys of the scale degree `steps` above `key` (diatonic), e.g. steps=2 is a third.
    pub fn degree_above(&self, key: u8, steps: usize) -> u8 {
        let mut k = key as i32;
        let mut n = 0;
        while n < steps && k < 127 {
            k += 1;
            if self.contains(k as u8) {
                n += 1;
            }
        }
        k.clamp(0, 127) as u8
    }
}

impl Project {
    /// Display name of a sample (built-in or user).
    pub fn sample_name(&self, id: SampleId) -> String {
        match id {
            SampleId::User(uid) => self.samples.iter().find(|s| s.id == uid).map(|s| s.name.clone()).unwrap_or_else(|| "MISSING".into()),
            _ => id.name().to_string(),
        }
    }

    /// Remove a user sample; instruments that used it fall back to a square wave.
    pub fn delete_sample(&mut self, uid: u32) {
        self.samples.retain(|s| s.id != uid);
        let fix = |inst: &mut Instrument| {
            if inst.source == (Source::Snes { sample: SampleId::User(uid) }) {
                inst.source = Source::Snes { sample: SampleId::Square };
            }
        };
        for ch in &mut self.channels {
            match &mut ch.kind {
                ChannelKind::Synth(i) => fix(i),
                ChannelKind::Drums(k) => k.pads.iter_mut().flat_map(|p| p.layers.iter_mut()).for_each(|l| fix(&mut l.inst)),
            }
        }
    }

    pub fn alloc_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    pub fn channel(&self, id: u32) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id == id)
    }
    pub fn channel_mut(&mut self, id: u32) -> Option<&mut Channel> {
        self.channels.iter_mut().find(|c| c.id == id)
    }
    pub fn pattern(&self, id: u32) -> Option<&Pattern> {
        self.patterns.iter().find(|p| p.id == id)
    }
    pub fn pattern_mut(&mut self, id: u32) -> Option<&mut Pattern> {
        self.patterns.iter_mut().find(|p| p.id == id)
    }

    pub fn new_pattern(&mut self) -> u32 {
        let id = self.alloc_id();
        let n = self.patterns.len() + 1;
        self.patterns.push(Pattern {
            id,
            name: format!("PATTERN {n}"),
            color: [12, 14, 11, 9, 13, 8, 10, 15][(n - 1) % 8],
            len: BAR,
            notes: BTreeMap::new(),
            folder: None,
        });
        id
    }

    pub fn new_folder(&mut self) -> u32 {
        let id = self.alloc_id();
        let n = self.folders.len() + 1;
        self.folders.push(Folder { id, name: format!("FOLDER {n}"), color: [9u8, 12, 14, 11, 13, 10, 8, 15][(n - 1) % 8] });
        id
    }

    /// End of the song in ticks (rounded up to whole bars).
    pub fn song_len(&self) -> u32 {
        let end = self.clips.iter().map(|c| c.end()).max().unwrap_or(0);
        end.div_ceil(BAR).max(1) * BAR
    }

    pub fn add_channel(&mut self, name: &str, kind: ChannelKind) -> u32 {
        let id = self.alloc_id();
        let color = [12u8, 8, 11, 9, 14, 10, 13, 15][self.channels.len() % 8];
        self.channels.push(Channel {
            id,
            name: name.to_string(),
            color,
            kind,
            volume: 0.8,
            pan: 0.0,
            mute: false,
            solo: false,
            echo: 0.0,
            crush: 1,
            bits: 16,
        });
        id
    }

    pub fn empty() -> Self {
        Self {
            name: "UNTITLED".into(),
            bpm: 140.0,
            swing: 0.0,
            channels: vec![],
            patterns: vec![],
            folders: vec![],
            clips: vec![],
            echo: EchoSettings::default(),
            master: 0.6,
            nes_filter: NesFilter::Warm,
            next_id: 0,
            loop_region: None,
            loop_on: false,
            scale: ScaleSettings::default(),
            samples: vec![],
        }
    }
}
