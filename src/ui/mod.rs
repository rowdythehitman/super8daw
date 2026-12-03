//! User interface (egui). `App` owns the project; every frame we diff the
//! project against the previous frame to drive undo and to push snapshots to
//! the audio thread.

mod drums;
mod mixer;
pub(crate) mod mobile;
mod piano_roll;
mod playlist;
mod sound;
pub mod theme;
pub mod tutorial;
mod vis;
use tutorial::mark;

use crate::audio::Audio;
use crate::engine::{Cmd, PlayMode};
use crate::export::{self, Format};
use crate::input::{midi, InputEvent, InputHub, InputSource, Target};
use crate::midi_file;
use crate::sample_import::{self, Quality};
use crate::chip::samples::SampleId;
use crate::platform;
use crate::presets;
use crate::storage::{self, Settings, Storage, UserPreset};
use crate::project::*;
use eframe::egui::{self, Key, RichText};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use theme::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Pattern,
    Song,
    Sound,
    Mix,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Snap {
    Bar,
    Beat,
    Eighth,
    Step,
    Triplet,
    ThirtySecond,
    Off,
}

impl Snap {
    pub const ALL: [Snap; 7] = [Snap::Bar, Snap::Beat, Snap::Eighth, Snap::Step, Snap::Triplet, Snap::ThirtySecond, Snap::Off];
    pub fn ticks(self) -> u32 {
        match self {
            Snap::Bar => BAR,
            Snap::Beat => PPQ,
            Snap::Eighth => PPQ / 2,
            Snap::Step => STEP,
            Snap::Triplet => PPQ / 6,
            Snap::ThirtySecond => PPQ / 8,
            Snap::Off => 1,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Snap::Bar => "BAR",
            Snap::Beat => "BEAT",
            Snap::Eighth => "1/8",
            Snap::Step => "1/16",
            Snap::Triplet => "1/16T",
            Snap::ThirtySecond => "1/32",
            Snap::Off => "OFF",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RenameTarget {
    Channel(u32),
    Pattern(u32),
    Folder(u32),
}

/// Drag-and-drop payload: a pattern being dragged out of the library.
#[derive(Clone, Copy, Debug)]
pub struct PatternDrag(pub u32);

enum LibAction {
    Select(u32),
    Open(u32),
    RenameStart(RenameTarget),
    RenameFolder(u32, String),
    NewIn(Option<u32>),
    Clone(u32),
    Delete(u32),
    NewFolder,
    ToggleFolder(u32),
    FolderColor(u32, u8),
    Move(u32, Option<u32>),
    MoveToNewFolder(u32),
    DeleteFolder(u32, bool),
}

struct ExportJob {
    progress: Arc<AtomicU32>,
    handle: Option<std::thread::JoinHandle<Result<PathBuf, String>>>,
}

struct MidiImport {
    name: String,
    song: midi_file::MidiSong,
    choices: Vec<midi_file::PartChoice>,
    style: midi_file::Style,
    new_project: bool,
    set_tempo: bool,
}

impl MidiImport {
    fn guess_all(&mut self) {
        for (i, (part, c)) in self.song.parts.iter().zip(self.choices.iter_mut()).enumerate() {
            c.preset = midi_file::guess_preset(part, self.style, i).to_string();
        }
    }
}

/// A note being held while recording.
struct OpenRec {
    chan: u32,
    key: u8,
    vel: u8,
    start: f64,
}

struct SampleImport {
    wav: sample_import::Wav,
    opts: sample_import::Options,
    loop_pct: f32,
    chan: u32,
    /// drum pad + layer to put the sample on (None = synth channel)
    layer: Option<(usize, usize)>,
}

/// What to do with a file once the user has picked it.
#[derive(Clone, Copy, Debug)]
enum FileJob {
    Open,
    Save { quit_after: bool },
    ImportWav { chan: u32, layer: Option<(usize, usize)> },
    ImportMidi,
    Export { fmt: Format, song: bool, loops: u32 },
}

struct ExportDialog {
    format: Format,
    song: bool,
    loops: u32,
}

pub struct App {
    pub project: Project,
    audio: Audio,
    pub sizes: Sizes,
    pub view: View,
    pub sel_chan: u32,
    pub sel_pattern: u32,
    pub song_mode: bool,
    pub snap: Snap,
    pub play_from: f64,
    pub pr: piano_roll::State,
    pub pl: playlist::State,
    pub dr: drums::State,
    pub snd: sound::State,
    undo: Vec<Project>,
    redo: Vec<Project>,
    undo_armed: bool,
    saved: Option<Project>,
    path: Option<PathBuf>,
    status: String,
    status_time: f64,
    export_job: Option<ExportJob>,
    export_dialog: Option<ExportDialog>,
    kb_octave: i32,
    /// computer-keyboard keys currently down and the note each one sent
    kb_held: Vec<(Key, u8)>,
    /// live note input from every source (computer keyboard, later MIDI)
    pub input: InputHub,
    /// pop-out NES-resolution visualizer
    pub(crate) vis: vis::Vis,
    /// hardware MIDI inputs (None in tests)
    midi: Option<crate::midi_in::MidiDevices>,
    midi_seen: u32,
    midi_flash: f64,
    /// guided tour (FILE > START TUTORIAL)
    pub(crate) tut: tutorial::Tutorial,
    rename: Option<(RenameTarget, String)>,
    /// library folders the user has collapsed (view state, not saved)
    closed_folders: std::collections::HashSet<u32>,
    lib_filter: String,
    storage: Storage,
    pub settings: Settings,
    pub user_presets: Vec<UserPreset>,
    autosave_snapshot: Project,
    autosave_timer: f64,
    /// project found in the autosave file at startup (offer to recover it)
    recover: Option<Project>,
    midi_import: Option<MidiImport>,
    sample_import: Option<SampleImport>,
    /// live recording into the current pattern
    pub recording: bool,
    rec_open: Vec<OpenRec>,
    pub rec_quantize: bool,
    confirm_new: bool,
    confirm_quit: bool,
    allow_close: bool,
    show_help: bool,
    /// file picker requests waiting for an answer
    file_jobs: Vec<(u32, FileJob)>,
    next_job: u32,
    /// close the app at the end of this frame (after SAVE + QUIT)
    quit_requested: bool,
    /// touch-screen UI state (radial menu, sheets, on-screen keys)
    pub(crate) mob: mobile::State,
}

const KEYMAP: [(Key, i32); 29] = [
    (Key::Z, 0), (Key::S, 1), (Key::X, 2), (Key::D, 3), (Key::C, 4), (Key::V, 5), (Key::G, 6), (Key::B, 7),
    (Key::H, 8), (Key::N, 9), (Key::J, 10), (Key::M, 11), (Key::Comma, 12),
    (Key::Q, 12), (Key::Num2, 13), (Key::W, 14), (Key::Num3, 15), (Key::E, 16), (Key::R, 17), (Key::Num5, 18),
    (Key::T, 19), (Key::Num6, 20), (Key::Y, 21), (Key::Num7, 22), (Key::U, 23), (Key::I, 24), (Key::Num9, 25),
    (Key::O, 26), (Key::P, 28),
];

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::with_storage(cc, Storage::real(), true)
    }

    /// App that never reads or writes the user's data folder (for tests).
    #[cfg(test)]
    pub fn new_test(cc: &eframe::CreationContext<'_>) -> Self {
        Self::with_storage(cc, Storage::disabled(), false)
    }

    /// Test app with real MIDI hardware access (but no user files).
    #[cfg(test)]
    pub fn new_test_midi(cc: &eframe::CreationContext<'_>) -> Self {
        Self::with_storage(cc, Storage::disabled(), true)
    }

    fn with_storage(cc: &eframe::CreationContext<'_>, storage: Storage, use_midi: bool) -> Self {
        install_fonts(&cc.egui_ctx);
        platform::set_waker(&cc.egui_ctx);
        let sizes = sizes_for(cc.egui_ctx.pixels_per_point());
        apply_style(&cc.egui_ctx, &sizes);
        let project = presets::demo_project();
        let audio = Audio::start(Arc::new(project.clone()));
        let status = match &audio.error {
            Some(e) => format!("NO AUDIO OUTPUT ({e}) - EXPORT STILL WORKS"),
            None if platform::mobile() => "TAP \u{25B6} (OR THE ROUND MENU BUTTON) TO PLAY THE DEMO SONG".to_string(),
            None => format!("AUDIO OK {} HZ - PRESS SPACE TO PLAY THE DEMO SONG", audio.sample_rate),
        };
        let sel_chan = project.channels.get(3).map(|c| c.id).unwrap_or(0);
        let sel_pattern = project.patterns.get(2).map(|p| p.id).unwrap_or(0);
        let settings = storage.load_settings();
        audio.send(Cmd::SetMetronome(settings.metronome));
        let recover = storage.read_autosave();
        let user_presets = storage.load_presets();
        let input = InputHub::new(Some(cc.egui_ctx.clone()));
        let midi = use_midi.then(|| {
            let m = crate::midi_in::MidiDevices::new(input.sender());
            m.channel.store(settings.midi_channel.min(16), Ordering::Relaxed);
            m
        });
        Self {
            autosave_snapshot: project.clone(),
            autosave_timer: 0.0,
            recover,
            storage,
            settings,
            user_presets,
            saved: Some(project.clone()),
            project,
            audio,
            sizes,
            view: View::Song,
            sel_chan,
            sel_pattern,
            song_mode: true,
            snap: Snap::Step,
            play_from: 0.0,
            pr: piano_roll::State::default(),
            pl: playlist::State::default(),
            dr: drums::State::default(),
            snd: sound::State::default(),
            undo: vec![],
            redo: vec![],
            undo_armed: false,
            path: None,
            status,
            status_time: 0.0,
            export_job: None,
            export_dialog: None,
            kb_octave: 5,
            kb_held: vec![],
            input,
            midi,
            midi_seen: 0,
            midi_flash: 0.0,
            vis: vis::Vis::default(),
            tut: tutorial::Tutorial::default(),
            rename: None,
            closed_folders: Default::default(),
            lib_filter: String::new(),
            midi_import: None,
            sample_import: None,
            recording: false,
            rec_open: vec![],
            rec_quantize: true,
            confirm_new: false,
            confirm_quit: false,
            allow_close: false,
            show_help: false,
            file_jobs: vec![],
            next_job: 1,
            quit_requested: false,
            mob: mobile::State::default(),
        }
    }

    pub fn set_status(&mut self, s: impl Into<String>) {
        self.status = s.into();
        self.status_time = 0.0;
    }

    pub fn is_playing(&self) -> bool {
        self.audio.shared.playing.load(Ordering::Relaxed)
    }

    pub fn play_pos(&self) -> f64 {
        self.audio.shared.pos()
    }

    pub fn meter(&self, chan_index: usize) -> f32 {
        self.audio.shared.meter(chan_index)
    }

    pub fn play_mode(&self) -> PlayMode {
        if self.song_mode { PlayMode::Song } else { PlayMode::Pattern(self.sel_pattern) }
    }

    pub fn toggle_play(&mut self) {
        if self.is_playing() {
            self.stop();
        } else {
            self.audio.send(Cmd::Play { mode: self.play_mode(), from: self.play_from });
        }
    }

    pub fn stop(&mut self) {
        if self.recording {
            self.stop_recording();
        }
        self.audio.send(Cmd::Stop);
        self.audio.send(Cmd::Seek(self.play_from));
    }

    /// Arm recording: plays the current pattern (looping) and captures what you play.
    pub fn toggle_recording(&mut self) {
        if self.recording {
            self.stop_recording();
            return;
        }
        if self.project.channel(self.sel_chan).is_none() {
            self.set_status("SELECT A CHANNEL TO RECORD INTO");
            return;
        }
        self.recording = true;
        self.rec_open.clear();
        self.set_song_mode(false);
        self.audio.send(Cmd::SetMetronome(true));
        if !self.is_playing() {
            self.play_from = 0.0;
            self.audio.send(Cmd::Play { mode: self.play_mode(), from: 0.0 });
        }
        let pat = self.project.pattern(self.sel_pattern).map(|p| p.name.clone()).unwrap_or_default();
        let ch = self.project.channel(self.sel_chan).map(|c| c.name.clone()).unwrap_or_default();
        self.set_status(format!("\u{25CF} RECORDING INTO {pat} / {ch} - PLAY SOME NOTES!"));
    }

    fn stop_recording(&mut self) {
        let pos = self.audio.shared.pos();
        for o in std::mem::take(&mut self.rec_open) {
            self.write_recorded(o, pos);
        }
        self.recording = false;
        self.audio.send(Cmd::SetMetronome(self.settings.metronome));
        self.set_status("RECORDING STOPPED - CTRL+Z UNDOES THE WHOLE TAKE");
    }

    /// Current playback position (in ticks) when an input event happened.
    fn rec_tick(&self, when: std::time::Instant) -> f64 {
        let tps = self.project.bpm as f64 * PPQ as f64 / 60.0;
        let age = when.elapsed().as_secs_f64();
        let len = self.project.pattern(self.sel_pattern).map(|p| p.len as f64).unwrap_or(BAR as f64).max(1.0);
        (self.audio.shared.pos() - age * tps).rem_euclid(len)
    }

    fn capture(&mut self, cmd: &Cmd, when: std::time::Instant) {
        match *cmd {
            Cmd::NoteOn { chan, key, vel } => {
                let start = self.rec_tick(when);
                self.rec_open.push(OpenRec { chan, key, vel, start });
            }
            Cmd::NoteOff { chan, key } => {
                if let Some(i) = self.rec_open.iter().position(|o| o.chan == chan && o.key == key) {
                    let o = self.rec_open.remove(i);
                    let end = self.rec_tick(when);
                    self.write_recorded(o, end);
                }
            }
            _ => {}
        }
    }

    fn write_recorded(&mut self, o: OpenRec, end: f64) {
        let snap = if self.rec_quantize { self.snap.ticks().max(1) } else { 1 };
        let is_drums = self.project.channel(o.chan).is_some_and(|c| c.is_drums());
        let Some(pat) = self.project.pattern_mut(self.sel_pattern) else { return };
        let plen = pat.len.max(1);
        let mut start = ((o.start / snap as f64).round() as u32 * snap) % plen;
        let raw_len = if end >= o.start { end - o.start } else { plen as f64 - o.start + end };
        let mut len = ((raw_len / snap as f64).round() as u32 * snap).max(snap);
        if is_drums {
            len = STEP;
        }
        if start >= plen {
            start = 0;
        }
        len = len.min(plen - start).max(1);
        let notes = pat.notes.entry(o.chan).or_default();
        // replace an identical note instead of stacking duplicates on repeated passes
        notes.retain(|n| !(n.start == start && n.key == o.key));
        notes.push(Note { start, len, key: o.key, vel: o.vel });
    }

    pub fn seek(&mut self, ticks: f64) {
        self.play_from = ticks.max(0.0);
        self.audio.send(Cmd::Seek(self.play_from));
    }

    pub fn set_song_mode(&mut self, song: bool) {
        if self.song_mode != song {
            self.song_mode = song;
            self.play_from = 0.0;
            self.audio.send(Cmd::SetMode(self.play_mode()));
        }
    }

    pub fn select_pattern(&mut self, id: u32) {
        if self.sel_pattern != id {
            self.sel_pattern = id;
            self.pr.selection.clear();
            if !self.song_mode {
                self.audio.send(Cmd::SetMode(self.play_mode()));
            }
        }
    }

    pub fn select_channel(&mut self, id: u32) {
        if self.sel_chan != id {
            self.sel_chan = id;
            self.pr.selection.clear();
            self.snd.sel_pad = 0;
        }
    }

    pub fn preview_on(&self, chan: u32, key: u8, vel: u8) {
        self.audio.send(Cmd::NoteOn { chan, key, vel });
    }

    pub fn preview_off(&self, chan: u32, key: u8) {
        self.audio.send(Cmd::NoteOff { chan, key });
    }

    fn push_project_to_audio(&self) {
        self.audio.send(Cmd::SetProject(Arc::new(self.project.clone())));
    }

    fn undo(&mut self) {
        if let Some(p) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.project, p));
            self.after_history_change();
            self.set_status("UNDO");
        }
    }

    fn redo(&mut self) {
        if let Some(p) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.project, p));
            self.after_history_change();
            self.set_status("REDO");
        }
    }

    fn after_history_change(&mut self) {
        self.fix_selection();
        self.pr.selection.clear();
        self.push_project_to_audio();
    }

    fn fix_selection(&mut self) {
        if self.project.channel(self.sel_chan).is_none() {
            self.sel_chan = self.project.channels.first().map(|c| c.id).unwrap_or(0);
        }
        if self.project.pattern(self.sel_pattern).is_none() {
            if self.project.patterns.is_empty() {
                self.project.new_pattern();
            }
            self.sel_pattern = self.project.patterns[0].id;
        }
    }

    /// Replace the whole project (new/open) and reset history.
    fn load_project(&mut self, p: Project, path: Option<PathBuf>) {
        self.audio.send(Cmd::Stop);
        self.audio.send(Cmd::Panic);
        self.project = p;
        self.undo.clear();
        self.redo.clear();
        self.path = path;
        self.saved = Some(self.project.clone());
        self.play_from = 0.0;
        self.sel_chan = 0;
        self.sel_pattern = 0;
        self.fix_selection();
        self.pr = piano_roll::State::default();
        self.pl = playlist::State::default();
        self.push_project_to_audio();
        self.audio.send(Cmd::Seek(0.0));
    }

    fn is_dirty(&self) -> bool {
        self.saved.as_ref() != Some(&self.project)
    }

    // ---------------------------------------------------------------- files

    /// Ask for a file through the platform picker; the answer arrives in `poll_files`.
    fn request_file(&mut self, job: FileJob) {
        let id = self.next_job;
        self.next_job += 1;
        let base = |s: &str| s.to_lowercase().replace(' ', "_");
        match &job {
            FileJob::Open => platform::pick_open(id, &platform::PROJECT),
            FileJob::Save { .. } => platform::pick_save(id, &platform::PROJECT, &format!("{}.s8", base(&self.project.name))),
            FileJob::ImportWav { .. } => platform::pick_open(id, &platform::WAV),
            FileJob::ImportMidi => platform::pick_open(id, &platform::MIDI),
            FileJob::Export { fmt, song, .. } => {
                let name = if *song { self.project.name.clone() } else { self.project.pattern(self.sel_pattern).map(|p| p.name.clone()).unwrap_or_default() };
                let filter = match fmt {
                    Format::Wav => platform::WAV,
                    Format::Mp3 => platform::MP3,
                    Format::Ogg => platform::OGG,
                };
                platform::pick_save(id, &filter, &format!("{}.{}", base(&name), fmt.ext()));
            }
        }
        self.file_jobs.push((id, job));
    }

    /// Handle files the user picked (desktop: last frame; Android: whenever the picker returns).
    fn poll_files(&mut self) {
        for (id, path) in platform::take_results() {
            let Some(i) = self.file_jobs.iter().position(|(j, _)| *j == id) else { continue };
            let (_, job) = self.file_jobs.remove(i);
            let Some(path) = path else { continue };
            match job {
                FileJob::Open => self.open_path(path),
                FileJob::Save { quit_after } => {
                    if self.write_project(path) && quit_after {
                        self.quit_requested = true;
                    }
                }
                FileJob::ImportWav { chan, layer } => self.begin_sample_import(chan, layer, Some(path)),
                FileJob::ImportMidi => self.load_midi(path),
                FileJob::Export { fmt, song, loops } => self.run_export(fmt, song, loops, path),
            }
        }
    }

    fn save(&mut self, save_as: bool) {
        self.save_then(save_as, false);
    }

    /// Save (asking for a file if needed); `quit_after` closes the app once it's saved.
    fn save_then(&mut self, save_as: bool, quit_after: bool) {
        match self.path.clone() {
            Some(p) if !save_as => {
                if self.write_project(p) && quit_after {
                    self.quit_requested = true;
                }
            }
            _ => self.request_file(FileJob::Save { quit_after }),
        }
    }

    fn write_project(&mut self, mut path: PathBuf) -> bool {
        if !platform::is_uri(&path) && path.extension().is_none() {
            path.set_extension("s8");
        }
        match serde_json::to_string_pretty(&self.project).map_err(|e| e.to_string()).and_then(|s| platform::write_file(&path, s.as_bytes())) {
            Ok(()) => {
                self.set_status(format!("SAVED {}", platform::display_name(&path).to_uppercase()));
                self.remember_recent(&path);
                self.path = Some(path);
                self.saved = Some(self.project.clone());
                true
            }
            Err(e) => {
                self.set_status(format!("SAVE FAILED: {e}"));
                false
            }
        }
    }

    fn open(&mut self) {
        self.request_file(FileJob::Open);
    }

    /// Ask for a WAV (unless `path` is given) and open the sample import dialog.
    pub fn begin_sample_import(&mut self, chan: u32, layer: Option<(usize, usize)>, path: Option<PathBuf>) {
        let Some(path) = path else {
            self.request_file(FileJob::ImportWav { chan, layer });
            return;
        };
        match platform::local_copy(&path).and_then(|p| sample_import::read_wav(&p)) {
            Ok(wav) => {
                let is_drums = self.project.channel(chan).is_some_and(|c| c.is_drums());
                let stem = platform::display_stem(&path).to_uppercase();
                let name: String = if stem.is_empty() { "SAMPLE".into() } else { stem }.chars().take(12).collect();
                let opts = sample_import::Options {
                    name,
                    max_secs: if is_drums { 2.0 } else { 6.0 },
                    ..Default::default()
                };
                self.sample_import = Some(SampleImport { wav, opts, loop_pct: 50.0, chan, layer });
            }
            Err(e) => self.set_status(format!("SAMPLE IMPORT FAILED: {e}")),
        }
    }

    fn finish_sample_import(&mut self, si: SampleImport) {
        let id = self.project.alloc_id();
        let s = sample_import::build(id, &si.wav, &si.opts);
        let (name, bytes, root) = (s.name.clone(), s.data.brr_bytes, s.root_key);
        self.project.samples.push(s);
        let src = Source::Snes { sample: SampleId::User(id) };
        if let Some(ch) = self.project.channel_mut(si.chan) {
            match (&mut ch.kind, si.layer) {
                (ChannelKind::Synth(inst), _) => {
                    inst.source = src;
                    inst.arp.enabled = false;
                }
                (ChannelKind::Drums(kit), Some((p, l))) => {
                    if let Some(layer) = kit.pads.get_mut(p).and_then(|pad| pad.layers.get_mut(l)) {
                        layer.inst.source = src;
                        layer.inst.adsr = crate::chip::snes::Adsr { attack: 15, decay: 7, sustain_level: 7, sustain_rate: 0, release: 31 };
                        layer.key = root;
                    }
                }
                (ChannelKind::Drums(kit), None) => {
                    // dropped on a drum channel: put it on the selected pad
                    let p = self.snd.sel_pad.min(kit.pads.len().saturating_sub(1));
                    if let Some(pad) = kit.pads.get_mut(p) {
                        let mut inst = Instrument { source: src, ..Default::default() };
                        inst.adsr = crate::chip::snes::Adsr { attack: 15, decay: 7, sustain_level: 7, sustain_rate: 0, release: 31 };
                        pad.layers = vec![PadLayer { inst, key: root }];
                    }
                }
            }
        }
        self.view = View::Sound;
        self.set_status(format!("IMPORTED '{name}' ({} KB BRR) - PLAY IT WITH YOUR KEYBOARD", bytes.div_ceil(1024)));
    }

    /// Files dragged onto the window: WAV = sample, MIDI = import, .s8 = open.
    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let files = ctx.input(|i| i.raw.dropped_files.clone());
        for f in files {
            let path = f.path().to_path_buf();
            if path.as_os_str().is_empty() {
                continue;
            }
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            match ext.as_str() {
                "wav" | "wave" => {
                    let chan = self.sel_chan;
                    self.begin_sample_import(chan, None, Some(path));
                }
                "mid" | "midi" | "smf" => self.load_midi(path),
                "s8" | "json" => self.open_path(path),
                _ => self.set_status(format!("CAN'T IMPORT .{} FILES (TRY WAV, MID OR S8)", ext.to_uppercase())),
            }
        }
    }

    /// Hot-plug scan for MIDI devices (every 2 s) and activity light.
    fn poll_midi(&mut self, ctx: &egui::Context) {
        let Some(m) = &mut self.midi else { return };
        let before: Vec<String> = m.connected().map(|p| p.name.clone()).collect();
        m.poll(&self.settings.midi_disabled, std::time::Duration::from_secs(2));
        let new: Vec<String> = m.connected().map(|p| p.name.clone()).filter(|n| !before.contains(n)).collect();
        let lost = before.iter().find(|n| !m.is_connected(n)).cloned();
        let act = m.activity.load(Ordering::Relaxed);
        if act != self.midi_seen {
            self.midi_seen = act;
            self.midi_flash = ctx.input(|i| i.time);
        }
        if let Some(n) = new.first() {
            self.set_status(format!("MIDI: {} CONNECTED - PLAY AWAY!", short_port(n)));
        } else if let Some(n) = lost {
            self.set_status(format!("MIDI: {} DISCONNECTED", short_port(&n)));
        }
        // keep scanning for hot-plugged devices even when idle
        ctx.request_repaint_after(std::time::Duration::from_secs(2));
    }

    fn midi_menu(&mut self, ui: &mut egui::Ui) {
        let Some(m) = &mut self.midi else {
            ui.label("MIDI IS OFF IN THIS MODE");
            return;
        };
        ui.label(RichText::new("MIDI INPUT").color(YELLOW));
        if let Some(e) = &m.error {
            ui.label(RichText::new(e).color(ORANGE));
        }
        let devices: Vec<String> = m.available.iter().map(|p| p.name.clone()).filter(|n| !n.to_uppercase().starts_with("SUPER8") && !n.to_uppercase().contains("MIDI THROUGH")).collect();
        if devices.is_empty() {
            ui.label(RichText::new("NO MIDI DEVICES FOUND.\nPLUG ONE IN - IT CONNECTS BY ITSELF.").color(LAVENDER));
        }
        let mut changed = false;
        for d in devices {
            let mut on = m.is_connected(&d);
            if ui.checkbox(&mut on, short_port(&d)).on_hover_text(&d).changed() {
                if on {
                    self.settings.midi_disabled.retain(|x| x != &d);
                    if let Err(e) = m.connect(&d) {
                        self.status = format!("MIDI: COULD NOT OPEN {} ({e})", short_port(&d));
                    }
                } else {
                    m.disconnect(&d);
                    if !self.settings.midi_disabled.contains(&d) {
                        self.settings.midi_disabled.push(d.clone());
                    }
                }
                changed = true;
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new("LISTEN ON").color(LAVENDER));
            let mut ch = m.channel.load(Ordering::Relaxed);
            let label = if ch == 0 { "ALL CHANNELS".to_string() } else { format!("CHANNEL {ch}") };
            egui::ComboBox::from_id_salt("midi_ch").selected_text(label).show_ui(ui, |ui| {
                if ui.selectable_value(&mut ch, 0, "ALL CHANNELS").clicked() {
                    changed = true;
                }
                for c in 1..=16u8 {
                    if ui.selectable_value(&mut ch, c, format!("CHANNEL {c}")).clicked() {
                        changed = true;
                    }
                }
            });
            m.channel.store(ch, Ordering::Relaxed);
            self.settings.midi_channel = ch;
        });
        if ui.button("RESCAN").clicked() {
            m.force_rescan();
        }
        ui.label(RichText::new("NOTES PLAY THE SELECTED CHANNEL (AND RECORD WITH REC).\nDRUM CHANNELS: C1 = PAD 1, D1 = PAD 2...\nSUSTAIN PEDAL, PITCH BEND (+/-2) AND MOD WHEEL (VIBRATO) WORK TOO.").color(DARK_GREY));
        if changed {
            self.storage.save_settings(&self.settings);
        }
    }

    fn pick_midi(&mut self) {
        self.request_file(FileJob::ImportMidi);
    }

    fn load_midi(&mut self, path: PathBuf) {
        let res = platform::read_file(&path).and_then(|d| midi_file::parse(&d));
        match res {
            Ok(song) if song.parts.is_empty() => self.set_status("THAT MIDI FILE HAS NO NOTES"),
            Ok(song) => {
                let stem = platform::display_stem(&path).to_uppercase();
                let name = if stem.is_empty() { "MIDI".into() } else { stem };
                let choices = song.parts.iter().map(|_| midi_file::PartChoice { include: true, preset: String::new() }).collect();
                let mut imp = MidiImport { name, song, choices, style: midi_file::Style::Mixed, new_project: true, set_tempo: true };
                imp.guess_all();
                self.midi_import = Some(imp);
            }
            Err(e) => self.set_status(format!("MIDI IMPORT FAILED: {e}")),
        }
    }

    fn finish_midi_import(&mut self, imp: MidiImport) {
        let parts = imp.choices.iter().filter(|c| c.include).count();
        if imp.new_project {
            let mut p = Project::empty();
            p.name = imp.name.clone();
            midi_file::import(&mut p, &imp.song, &imp.choices, &imp.name, imp.set_tempo);
            self.load_project(p, None);
            self.saved = None;
        } else {
            let first_new = self.project.channels.len();
            midi_file::import(&mut self.project, &imp.song, &imp.choices, &imp.name, imp.set_tempo);
            if let Some(c) = self.project.channels.get(first_new) {
                self.sel_chan = c.id;
            }
        }
        if let Some(p) = self.project.patterns.iter().rev().find(|p| p.folder.is_some()) {
            self.sel_pattern = p.id;
        }
        self.set_song_mode(true);
        self.view = View::Song;
        self.set_status(format!("IMPORTED {} PARTS FROM {}", parts, imp.name));
    }

    fn remember_recent(&mut self, path: &std::path::Path) {
        storage::push_recent(&mut self.settings.recent, path);
        self.storage.save_settings(&self.settings);
    }

    /// Open a project given on the command line (skips the autosave recovery prompt).
    pub fn open_from_cli(&mut self, path: PathBuf) {
        self.recover = None;
        self.open_path(path);
    }

    fn open_path(&mut self, path: PathBuf) {
        let text = platform::read_file(&path).and_then(|b| String::from_utf8(b).map_err(|_| "not a SUPER8 project".to_string()));
        match text.and_then(|s| serde_json::from_str::<Project>(&s).map_err(|e| e.to_string())) {
            Ok(p) => {
                self.load_project(p, Some(path.clone()));
                self.remember_recent(&path);
                self.set_status(format!("OPENED {}", platform::display_name(&path).to_uppercase()));
            }
            Err(e) => {
                if platform::is_uri(&path) || !path.exists() {
                    self.settings.recent.retain(|p| p != &path);
                    self.storage.save_settings(&self.settings);
                }
                self.set_status(format!("OPEN FAILED: {e}"));
            }
        }
    }

    fn start_export(&mut self, fmt: Format, song: bool, loops: u32) {
        self.request_file(FileJob::Export { fmt, song, loops });
    }

    fn run_export(&mut self, fmt: Format, song: bool, loops: u32, dest: PathBuf) {
        let project = Arc::new(self.project.clone());
        let mode = if song { PlayMode::Song } else { PlayMode::Pattern(self.sel_pattern) };
        let progress = Arc::new(AtomicU32::new(0));
        let pr = progress.clone();
        let handle = std::thread::spawn(move || {
            let report = |f: f32| pr.store(f.to_bits(), Ordering::Relaxed);
            if platform::is_uri(&dest) {
                // render to a temp file, then hand it to Android's storage
                let tmp = platform::temp_dir().join(format!("super8_export.{}", fmt.ext()));
                let r = export::export(project, mode, loops, fmt, &tmp, report).and_then(|_| platform::copy_file_to(&tmp, &dest));
                let _ = std::fs::remove_file(&tmp);
                r.map(|_| dest)
            } else {
                export::export(project, mode, loops, fmt, &dest, report).map(|_| dest)
            }
        });
        self.export_job = Some(ExportJob { progress, handle: Some(handle) });
        self.set_status("EXPORTING...");
    }

    // ---------------------------------------------------------------- input

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let events = ctx.input(|i| i.events.clone());
        if !typing {
            ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, Key::Space);
                i.consume_key(egui::Modifiers::NONE, Key::Tab);
            });
        }
        for ev in events {
            let egui::Event::Key { key, pressed, repeat, modifiers, .. } = ev else { continue };
            if typing {
                continue;
            }
            let cmd = modifiers.command;
            if pressed && !repeat {
                if cmd {
                    match key {
                        Key::Z if modifiers.shift => self.redo(),
                        Key::Z => self.undo(),
                        Key::Y => self.redo(),
                        Key::S => self.save(modifiers.shift),
                        Key::O => self.open(),
                        Key::E => self.export_dialog = Some(ExportDialog { format: Format::Wav, song: self.song_mode, loops: 1 }),
                        Key::R => self.toggle_recording(),
                        _ => {}
                    }
                    continue;
                }
                match key {
                    Key::Space => {
                        self.toggle_play();
                        continue;
                    }
                    Key::F1 => self.view = View::Pattern,
                    Key::F2 => self.view = View::Song,
                    Key::F3 => self.view = View::Sound,
                    Key::F4 => self.view = View::Mix,
                    Key::Tab => self.set_song_mode(!self.song_mode),
                    Key::Minus => self.kb_octave = (self.kb_octave - 1).max(1),
                    Key::Equals => self.kb_octave = (self.kb_octave + 1).min(8),
                    Key::F12 => self.audio.send(Cmd::Panic),
                    Key::F5 => self.vis.open = !self.vis.open,
                    _ => {}
                }
            }
            // computer keyboard piano (only when not editing notes with arrow keys etc.)
            if modifiers.command || modifiers.alt || repeat {
                continue;
            }
            if let Some(&(_, semi)) = KEYMAP.iter().find(|(k, _)| *k == key) {
                let kb = self.input.sender();
                if pressed {
                    if !self.kb_held.iter().any(|(k, _)| *k == key) {
                        let note = (self.kb_octave * 12 + semi).clamp(0, 127) as u8;
                        self.kb_held.push((key, note));
                        kb.send(InputSource::ComputerKeyboard, InputEvent::NoteOn { note, vel: 110 });
                    }
                } else if let Some(i) = self.kb_held.iter().position(|(k, _)| *k == key) {
                    let (_, note) = self.kb_held.remove(i);
                    kb.send(InputSource::ComputerKeyboard, InputEvent::NoteOff { note });
                }
            }
        }
        // focus loss etc: release everything if no keys are down
        if !self.kb_held.is_empty() && ctx.input(|i| i.keys_down.is_empty()) {
            self.kb_held.clear();
            self.input.sender().send(InputSource::ComputerKeyboard, InputEvent::AllNotesOff);
        }
    }

    /// Route live input from all sources (keyboard now, MIDI later) to the selected channel.
    fn process_input(&mut self) {
        for ev in self.input.drain() {
            let target = Target {
                chan: self.sel_chan,
                is_drums: self.project.channel(self.sel_chan).is_some_and(|c| c.is_drums()),
                drum_base: match ev.source {
                    // Z, S, X... hit pads 0, 1, 2... regardless of octave
                    InputSource::ComputerKeyboard | InputSource::Touch => (self.kb_octave * 12).clamp(0, 127) as u8,
                    InputSource::Midi(_) => midi::DRUM_BASE_NOTE,
                },
            };
            for cmd in self.input.router.route(&ev, target) {
                if self.recording && self.is_playing() {
                    self.capture(&cmd, ev.time);
                }
                self.audio.send(cmd);
            }
        }
    }

    // ---------------------------------------------------------------- panels

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        if platform::mobile() {
            // a phone is too narrow for everything: swipe the bar sideways
            egui::ScrollArea::horizontal()
                .id_salt("topbar")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| ui.horizontal(|ui| self.top_bar_items(ui)));
        } else {
            ui.horizontal_centered(|ui| self.top_bar_items(ui));
        }
    }

    fn top_bar_items(&mut self, ui: &mut egui::Ui) {
        let mobile = platform::mobile();
        {
            if mobile {
                let lib = chip_button(ui, self.mob.library, PEACH, "LIB").on_hover_text("CHANNELS + PATTERN LIBRARY");
                mark(ui, "library", lib.rect);
                if lib.clicked() {
                    self.mob.library = !self.mob.library;
                }
            } else {
                // logo tile
                let (r, _) = ui.allocate_exact_size(egui::vec2(self.sizes.body * 6.5, ui.spacing().interact_size.y), egui::Sense::hover());
                ui.painter().rect_filled(r, 0.0, RED);
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "SUPER8", font(&self.sizes), WHITE);
            }

            let file_menu = ui.menu_button("FILE", |ui| {
                if ui.button("NEW PROJECT").clicked() {
                    self.confirm_new = true;
                    ui.close();
                }
                if ui.button("OPEN...  CTRL+O").clicked() {
                    ui.close();
                    self.open();
                }
                let recent = self.settings.recent.clone();
                ui.add_enabled_ui(!recent.is_empty(), |ui| {
                    ui.menu_button("OPEN RECENT", |ui| {
                        for p in recent {
                            let name = platform::display_name(&p).to_uppercase();
                            if ui.button(name).on_hover_text(p.display().to_string()).clicked() {
                                ui.close();
                                self.open_path(p);
                            }
                        }
                    });
                });
                if ui.button("SAVE  CTRL+S").clicked() {
                    ui.close();
                    self.save(false);
                }
                if ui.button("SAVE AS...  CTRL+SHIFT+S").clicked() {
                    ui.close();
                    self.save(true);
                }
                ui.separator();
                if ui.button("IMPORT MIDI FILE...").clicked() {
                    ui.close();
                    self.pick_midi();
                }
                if ui.button("EXPORT AUDIO...  CTRL+E").clicked() {
                    ui.close();
                    self.export_dialog = Some(ExportDialog { format: Format::Wav, song: self.song_mode, loops: 1 });
                }
                ui.separator();
                if ui.button("LOAD DEMO SONG").clicked() {
                    ui.close();
                    self.load_project(presets::demo_project(), None);
                }
                ui.menu_button("DEMO SONGS", |ui| {
                    for (i, (name, _)) in mobile::DEMO_SONGS.iter().enumerate() {
                        if ui.button(*name).clicked() {
                            ui.close();
                            mobile::load_demo(self, i);
                        }
                    }
                });
                ui.separator();
                if ui.button(RichText::new("START TUTORIAL").color(YELLOW)).clicked() {
                    ui.close();
                    self.tut.start();
                }
            });
            mark(ui, "file", file_menu.response.rect);
            let edit_menu = ui.menu_button("EDIT", |ui| {
                if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("UNDO  CTRL+Z")).clicked() {
                    self.undo();
                }
                if ui.add_enabled(!self.redo.is_empty(), egui::Button::new("REDO  CTRL+Y")).clicked() {
                    self.redo();
                }
                ui.separator();
                if ui.button("ALL NOTES OFF  F12").clicked() {
                    self.audio.send(Cmd::Panic);
                }
            });
            mark(ui, "edit", edit_menu.response.rect);
            let help = ui.button("?").on_hover_text("HELP / SHORTCUTS");
            mark(ui, "help", help.rect);
            if help.clicked() {
                self.show_help = !self.show_help;
            }
            ui.separator();

            // transport
            let playing = self.is_playing();
            let play = chip_button(ui, playing, GREEN, " \u{25B6} ").on_hover_text("PLAY / STOP (SPACE)");
            mark(ui, "transport", play.rect);
            if play.clicked() {
                self.toggle_play();
            }
            let stop = chip_button(ui, false, RED, " \u{25A0} ").on_hover_text("STOP + BACK TO THE PLAY MARKER");
            mark(ui, "transport", stop.rect);
            if stop.clicked() {
                self.stop();
            }
            let blink = self.recording && (ui.input(|i| i.time) * 2.0) as i64 % 2 == 0;
            let rec = chip_button(ui, self.recording, if blink { RED } else { DARK_RED }, " \u{25CF} ")
                .on_hover_text("RECORD WHAT YOU PLAY INTO THE CURRENT PATTERN (CTRL+R)");
            mark(ui, "record", rec.rect);
            if rec.clicked() {
                self.toggle_recording();
            }
            rec.context_menu(|ui| {
                ui.checkbox(&mut self.rec_quantize, "SNAP RECORDED NOTES TO THE GRID");
            });
            if !cfg!(target_os = "android") {
                let n_midi = self.midi.as_ref().map(|m| m.connected().count()).unwrap_or(0);
                let lit = ui.input(|i| i.time) - self.midi_flash < 0.08;
                let midi_col = if lit { WHITE } else if n_midi > 0 { GREEN } else { LAVENDER };
                let midi_btn = ui.menu_button(RichText::new(if n_midi > 0 { "\u{25CF} MIDI" } else { "MIDI" }).color(midi_col), |ui| self.midi_menu(ui));
                mark(ui, "midi", midi_btn.response.rect);
                midi_btn.response.on_hover_text(if n_midi > 0 { "MIDI KEYBOARD CONNECTED" } else { "PLUG IN A MIDI KEYBOARD - IT CONNECTS AUTOMATICALLY" });
                if lit {
                    ui.ctx().request_repaint();
                }
            }
            let met = chip_button(ui, self.settings.metronome, LAVENDER, "MET").on_hover_text("METRONOME CLICK (NEVER EXPORTED)");
            mark(ui, "metronome", met.rect);
            if met.clicked() {
                self.settings.metronome = !self.settings.metronome;
                self.audio.send(Cmd::SetMetronome(self.settings.metronome));
                self.storage.save_settings(&self.settings);
            }
            ui.add_space(4.0);
            let pat = chip_button(ui, !self.song_mode, ORANGE, "PAT").on_hover_text("PLAY CURRENT PATTERN (TAB)");
            mark(ui, "pat_song", pat.rect);
            if pat.clicked() {
                self.set_song_mode(false);
            }
            let song = chip_button(ui, self.song_mode, BLUE, "SONG").on_hover_text("PLAY THE PLAYLIST (TAB)");
            mark(ui, "pat_song", song.rect);
            if song.clicked() {
                self.set_song_mode(true);
            }
            ui.add_space(4.0);

            // position display
            let pos = self.play_pos();
            let bar = (pos / BAR as f64).floor() as u32 + 1;
            let beat = ((pos % BAR as f64) / PPQ as f64).floor() as u32 + 1;
            let step = ((pos % PPQ as f64) / STEP as f64).floor() as u32 + 1;
            let (r, _) = ui.allocate_exact_size(egui::vec2(self.sizes.body * 5.5, ui.spacing().interact_size.y), egui::Sense::hover());
            ui.painter().rect_filled(r, 0.0, BLACK);
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, format!("{bar:03}:{beat}:{step}"), font(&self.sizes), YELLOW);
            mark(ui, "tempo", r);

            ui.label(RichText::new("BPM").color(LAVENDER));
            ui.add(egui::DragValue::new(&mut self.project.bpm).range(40.0..=300.0).speed(0.5).fixed_decimals(0));
            ui.label(RichText::new("SWING").color(LAVENDER));
            let mut sw = (self.project.swing * 200.0).round();
            let swr = ui.add(egui::DragValue::new(&mut sw).range(0.0..=100.0).speed(0.5).suffix("%"));
            mark(ui, "tempo", swr.rect);
            if swr.changed() {
                self.project.swing = sw / 200.0;
            }
            let snap_label = ui.label(RichText::new("SNAP").color(LAVENDER));
            mark(ui, "snap", snap_label.rect);
            let snap = egui::ComboBox::from_id_salt("snap").width(60.0).selected_text(self.snap.label()).show_ui(ui, |ui| {
                for s in Snap::ALL {
                    ui.selectable_value(&mut self.snap, s, s.label());
                }
            });
            mark(ui, "snap", snap.response.rect);
            ui.separator();

            // view tabs
            for (v, label, key, col) in [
                (View::Song, "PLAYLIST", "F2", BLUE),
                (View::Pattern, "PATTERN", "F1", PINK),
                (View::Sound, "SOUND", "F3", GREEN),
                (View::Mix, "MIXER", "F4", ORANGE),
            ] {
                let tab = chip_button(ui, self.view == v, col, label).on_hover_text(key);
                mark(ui, "tabs", tab.rect);
                if tab.clicked() {
                    self.view = v;
                }
            }

            let visb = chip_button(ui, self.vis.open, YELLOW, "VIS").on_hover_text("POP-OUT VISUALIZER (F5)");
            mark(ui, "vis", visb.rect);
            if visb.clicked() {
                self.vis.open = !self.vis.open;
            }
            if mobile {
                let keys = chip_button(ui, self.mob.keys, PINK, "KEYS").on_hover_text("ON-SCREEN KEYBOARD");
                mark(ui, "keys_btn", keys.rect);
                if keys.clicked() {
                    self.mob.keys = !self.mob.keys;
                }
            }

            let layout = if mobile { egui::Layout::left_to_right(egui::Align::Center) } else { egui::Layout::right_to_left(egui::Align::Center) };
            ui.with_layout(layout, |ui| {
                let (l, r) = self.audio.shared.master_meter();
                let (rect, _) = ui.allocate_exact_size(egui::vec2(80.0, 14.0), egui::Sense::hover());
                let top = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.center().y - 1.0));
                let bot = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.center().y + 1.0), rect.max);
                draw_meter(ui.painter(), top, l, false);
                draw_meter(ui.painter(), bot, r, false);
                ui.spacing_mut().slider_width = 70.0;
                ui.add(egui::Slider::new(&mut self.project.master, 0.0..=1.0).show_value(false))
                    .on_hover_text("MASTER VOLUME");
            });
        }
    }

    fn channel_rack(&mut self, ui: &mut egui::Ui) {
        header(ui, "CHANNELS", PINK);
        let mut action: Option<(u32, &str)> = None;
        let rack = egui::ScrollArea::vertical().id_salt("rack").max_height(ui.available_height() * 0.55).show(ui, |ui| {
            let used_in_pattern: Vec<u32> = self.project.pattern(self.sel_pattern).map(|p| p.notes.iter().filter(|(_, v)| !v.is_empty()).map(|(k, _)| *k).collect()).unwrap_or_default();
            for (ci, ch) in self.project.channels.iter_mut().enumerate() {
                let selected = ch.id == self.sel_chan;
                let lvl = self.audio.shared.meter(ci);
                ui.horizontal(|ui| {
                    let h = ui.spacing().interact_size.y;
                    let (sw, _) = ui.allocate_exact_size(egui::vec2(6.0, h), egui::Sense::hover());
                    ui.painter().rect_filled(sw, 0.0, pico(ch.color));
                    if self.rename.as_ref().is_some_and(|(t, _)| *t == RenameTarget::Channel(ch.id)) {
                        let (_, text) = self.rename.as_mut().unwrap();
                        let r = ui.add(egui::TextEdit::singleline(text).desired_width(100.0));
                        r.request_focus();
                        if r.lost_focus() {
                            ch.name = text.to_uppercase();
                            self.rename = None;
                        }
                    } else {
                        let tag = if ch.is_drums() { "\u{25CF}" } else if ch.is_nes() { "N" } else { "S" };
                        let used = used_in_pattern.contains(&ch.id);
                        let label = format!("{tag} {}{}", ch.name, if used { " \u{266A}" } else { "" });
                        let r = ui.add_sized(
                            egui::vec2(120.0, h),
                            egui::Button::selectable(selected, RichText::new(label).color(if selected { BLACK } else { WHITE }))
                                .fill(if selected { pico(ch.color) } else { DARK_BLUE }),
                        );
                        if r.clicked() {
                            action = Some((ch.id, "select"));
                        }
                        if r.double_clicked() {
                            action = Some((ch.id, "open"));
                        }
                        r.context_menu(|ui| {
                            if ui.button("RENAME").clicked() {
                                action = Some((ch.id, "rename"));
                                ui.close();
                            }
                            if ui.button("DUPLICATE").clicked() {
                                action = Some((ch.id, "dup"));
                                ui.close();
                            }
                            if ui.button("MOVE UP").clicked() {
                                action = Some((ch.id, "up"));
                                ui.close();
                            }
                            if ui.button("MOVE DOWN").clicked() {
                                action = Some((ch.id, "down"));
                                ui.close();
                            }
                            ui.horizontal(|ui| {
                                for c in 8..16u8 {
                                    let (cr, resp) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::click());
                                    ui.painter().rect_filled(cr, 0.0, pico(c));
                                    if resp.clicked() {
                                        ch.color = c;
                                    }
                                }
                            });
                            ui.separator();
                            if ui.button(RichText::new("DELETE").color(RED)).clicked() {
                                action = Some((ch.id, "delete"));
                                ui.close();
                            }
                        });
                    }
                    if chip_button(ui, ch.mute, RED, "M").on_hover_text("MUTE").clicked() {
                        ch.mute = !ch.mute;
                    }
                    if chip_button(ui, ch.solo, YELLOW, "S").on_hover_text("SOLO").clicked() {
                        ch.solo = !ch.solo;
                    }
                    meter(ui, lvl, 24.0);
                });
            }
        });
        mark(ui, "channels", egui::Rect::from_min_size(rack.inner_rect.min, rack.content_size).intersect(rack.inner_rect));
        ui.horizontal(|ui| {
            let add = ui.menu_button(RichText::new("+ ADD CHANNEL").color(GREEN), |ui| {
                self.add_channel_menu(ui);
            });
            mark(ui, "add_channel", add.response.rect);
        });
        if let Some((id, what)) = action {
            match what {
                "select" => self.select_channel(id),
                "open" => {
                    self.select_channel(id);
                    self.view = View::Sound;
                }
                "rename" => {
                    let name = self.project.channel(id).map(|c| c.name.clone()).unwrap_or_default();
                    self.rename = Some((RenameTarget::Channel(id), name));
                }
                "dup" => {
                    if let Some(c) = self.project.channel(id).cloned() {
                        let nid = self.project.alloc_id();
                        let i = self.project.channels.iter().position(|x| x.id == id).unwrap();
                        let mut c2 = c.clone();
                        c2.id = nid;
                        c2.name = format!("{} 2", c.name);
                        self.project.channels.insert(i + 1, c2);
                        self.select_channel(nid);
                    }
                }
                "up" | "down" => {
                    let i = self.project.channels.iter().position(|x| x.id == id).unwrap();
                    let j = if what == "up" { i.checked_sub(1) } else { (i + 1 < self.project.channels.len()).then_some(i + 1) };
                    if let Some(j) = j {
                        self.project.channels.swap(i, j);
                    }
                }
                "delete" => {
                    self.project.channels.retain(|c| c.id != id);
                    for p in &mut self.project.patterns {
                        p.notes.remove(&id);
                    }
                    self.fix_selection();
                }
                _ => {}
            }
        }
    }

    fn add_channel_menu(&mut self, ui: &mut egui::Ui) {
        let mut add: Option<(String, ChannelKind)> = None;
        ui.menu_button("NES TONES", |ui| {
            for p in presets::synth_presets().into_iter().filter(|p| p.category == "NES") {
                if ui.button(p.name).clicked() {
                    add = Some((p.name.into(), ChannelKind::Synth(p.inst)));
                    ui.close();
                }
            }
        });
        ui.menu_button("SNES TONES", |ui| {
            for p in presets::synth_presets().into_iter().filter(|p| p.category == "SNES") {
                if ui.button(p.name).clicked() {
                    add = Some((p.name.into(), ChannelKind::Synth(p.inst)));
                    ui.close();
                }
            }
        });
        ui.menu_button("DRUM MACHINE", |ui| {
            for (name, kit) in presets::kit_presets() {
                if ui.button(name).clicked() {
                    add = Some((name.into(), ChannelKind::Drums(kit)));
                    ui.close();
                }
            }
        });
        if !self.user_presets.is_empty() {
            ui.menu_button(RichText::new("MY SOUNDS").color(YELLOW), |ui| {
                for p in &self.user_presets {
                    let tag = if matches!(p.kind, ChannelKind::Drums(_)) { "\u{25CF} " } else { "" };
                    if ui.button(format!("{tag}{}", p.name)).clicked() {
                        add = Some((p.name.clone(), p.kind.clone()));
                        ui.close();
                    }
                }
            });
        }
        if let Some((name, kind)) = add {
            let id = self.project.add_channel(&name, kind);
            self.select_channel(id);
            ui.close();
        }
    }

    fn pattern_list(&mut self, ui: &mut egui::Ui) {
        header(ui, "PATTERNS", BLUE);
        let find_row = ui.horizontal(|ui| {
            ui.label(RichText::new("FIND").color(LAVENDER));
            ui.add(egui::TextEdit::singleline(&mut self.lib_filter).desired_width(ui.available_width() - 20.0).hint_text("NAME..."));
            if !self.lib_filter.is_empty() && ui.small_button("\u{2715}").clicked() {
                self.lib_filter.clear();
            }
        });
        mark(ui, "pattern_find", find_row.response.rect);
        let filter = self.lib_filter.to_uppercase();
        let matches = |p: &Pattern| filter.is_empty() || p.name.to_uppercase().contains(&filter);

        let mut act: Option<LibAction> = None;
        let dragging = egui::DragAndDrop::has_payload_of_type::<PatternDrag>(ui.ctx());
        let pats = egui::ScrollArea::vertical().id_salt("pats").show(ui, |ui| {
            let folders = self.project.folders.clone();
            for f in &folders {
                let count = self.project.patterns.iter().filter(|p| p.folder == Some(f.id)).count();
                let shown: Vec<usize> = (0..self.project.patterns.len())
                    .filter(|&i| self.project.patterns[i].folder == Some(f.id) && matches(&self.project.patterns[i]))
                    .collect();
                if !filter.is_empty() && shown.is_empty() {
                    continue;
                }
                let open = !filter.is_empty() || !self.closed_folders.contains(&f.id);
                // ---- folder header row (also a drop target)
                let h = ui.spacing().interact_size.y;
                if self.rename.as_ref().is_some_and(|(t, _)| *t == RenameTarget::Folder(f.id)) {
                    let (_, text) = self.rename.as_mut().unwrap();
                    let r = ui.add(egui::TextEdit::singleline(text).desired_width(ui.available_width()));
                    r.request_focus();
                    if r.lost_focus() {
                        act = Some(LibAction::RenameFolder(f.id, text.to_uppercase()));
                    }
                } else {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::click());
                    let hovered_drop = resp.dnd_hover_payload::<PatternDrag>().is_some();
                    let p = ui.painter();
                    p.rect_filled(rect, 0.0, if hovered_drop { TRUE_BLUE } else if resp.hovered() { DARK_BLUE } else { NIGHT });
                    p.rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(3.0, h)), 0.0, pico(f.color));
                    let fnt = font(&self.sizes);
                    p.text(rect.left_center() + egui::vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, if open { "\u{25BC}" } else { "\u{25B6}" }, fnt.clone(), pico(f.color));
                    p.text(rect.left_center() + egui::vec2(26.0, 0.0), egui::Align2::LEFT_CENTER, format!("{}  ({count})", f.name), fnt, if hovered_drop { WHITE } else { pico(f.color) });
                    if let Some(pd) = resp.dnd_release_payload::<PatternDrag>() {
                        act = Some(LibAction::Move(pd.0, Some(f.id)));
                    }
                    if resp.double_clicked() {
                        act = Some(LibAction::RenameStart(RenameTarget::Folder(f.id)));
                    } else if resp.clicked() && filter.is_empty() {
                        act = Some(LibAction::ToggleFolder(f.id));
                    }
                    resp.on_hover_text("CLICK: OPEN/CLOSE  DOUBLE CLICK: RENAME  RIGHT CLICK: MORE\nDRAG PATTERNS HERE TO FILE THEM").context_menu(|ui| {
                        if ui.button("NEW PATTERN HERE").clicked() {
                            act = Some(LibAction::NewIn(Some(f.id)));
                            ui.close();
                        }
                        if ui.button("RENAME").clicked() {
                            act = Some(LibAction::RenameStart(RenameTarget::Folder(f.id)));
                            ui.close();
                        }
                        ui.horizontal(|ui| {
                            for c in 8..16u8 {
                                let (cr, r2) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::click());
                                ui.painter().rect_filled(cr, 0.0, pico(c));
                                if r2.clicked() {
                                    act = Some(LibAction::FolderColor(f.id, c));
                                }
                            }
                        });
                        ui.separator();
                        if ui.button("DELETE FOLDER (KEEP PATTERNS)").clicked() {
                            act = Some(LibAction::DeleteFolder(f.id, false));
                            ui.close();
                        }
                        if ui.button(RichText::new("DELETE FOLDER + ITS PATTERNS").color(RED)).clicked() {
                            act = Some(LibAction::DeleteFolder(f.id, true));
                            ui.close();
                        }
                    });
                }
                if open {
                    for i in shown {
                        self.pattern_row(ui, i, 12.0, &mut act);
                    }
                }
            }

            // ---- loose patterns
            let loose: Vec<usize> = (0..self.project.patterns.len())
                .filter(|&i| self.project.patterns[i].folder.is_none() && matches(&self.project.patterns[i]))
                .collect();
            if !self.project.folders.is_empty() && (dragging || !loose.is_empty()) {
                let h = ui.spacing().interact_size.y;
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
                let hov = resp.dnd_hover_payload::<PatternDrag>().is_some();
                ui.painter().rect_filled(rect, 0.0, if hov { TRUE_BLUE } else { NIGHT });
                ui.painter().text(rect.left_center() + egui::vec2(8.0, 0.0), egui::Align2::LEFT_CENTER, "NOT IN A FOLDER", font(&self.sizes), LAVENDER);
                if let Some(pd) = resp.dnd_release_payload::<PatternDrag>() {
                    act = Some(LibAction::Move(pd.0, None));
                }
            }
            for i in loose {
                self.pattern_row(ui, i, 0.0, &mut act);
            }

            let tools = ui.horizontal(|ui| {
                if ui.button(RichText::new("+ NEW").color(GREEN)).on_hover_text("NEW PATTERN (IN THE SAME FOLDER AS THE SELECTED ONE)").clicked() {
                    let folder = self.project.pattern(self.sel_pattern).and_then(|p| p.folder);
                    act = Some(LibAction::NewIn(folder));
                }
                if ui.button("CLONE").clicked() {
                    act = Some(LibAction::Clone(self.sel_pattern));
                }
                if ui.button(RichText::new("+ FOLDER").color(ORANGE)).clicked() {
                    act = Some(LibAction::NewFolder);
                }
            });
            mark(ui, "pattern_tools", tools.response.rect);
        });
        mark(ui, "patterns", egui::Rect::from_min_size(pats.inner_rect.min, pats.content_size).intersect(pats.inner_rect));

        // floating label while dragging a pattern
        if let Some(pd) = egui::DragAndDrop::payload::<PatternDrag>(ui.ctx()) {
            if let (Some(pos), Some(p)) = (ui.ctx().pointer_interact_pos(), self.project.pattern(pd.0)) {
                let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("pat_drag")));
                let r = painter.text(pos + egui::vec2(12.0, 4.0), egui::Align2::LEFT_TOP, &p.name, font(&self.sizes), BLACK);
                painter.rect_filled(r.expand(3.0), 0.0, pico(p.color));
                painter.text(pos + egui::vec2(12.0, 4.0), egui::Align2::LEFT_TOP, &p.name, font(&self.sizes), BLACK);
            }
        }

        if let Some(a) = act {
            self.apply_lib_action(a);
        }
    }

    fn pattern_row(&mut self, ui: &mut egui::Ui, i: usize, indent: f32, act: &mut Option<LibAction>) {
        let folders: Vec<(u32, String)> = self.project.folders.iter().map(|f| (f.id, f.name.clone())).collect();
        let pat = &mut self.project.patterns[i];
        let selected = pat.id == self.sel_pattern;
        ui.horizontal(|ui| {
            ui.add_space(indent);
            let h = ui.spacing().interact_size.y;
            let (sw, _) = ui.allocate_exact_size(egui::vec2(6.0, h), egui::Sense::hover());
            ui.painter().rect_filled(sw, 0.0, pico(pat.color));
            if self.rename.as_ref().is_some_and(|(t, _)| *t == RenameTarget::Pattern(pat.id)) {
                let (_, text) = self.rename.as_mut().unwrap();
                let r = ui.add(egui::TextEdit::singleline(text).desired_width(ui.available_width()));
                r.request_focus();
                if r.lost_focus() {
                    pat.name = text.to_uppercase();
                    self.rename = None;
                }
                return;
            }
            let bars = pat.len as f32 / BAR as f32;
            let r = ui.add_sized(
                egui::vec2(ui.available_width(), h),
                egui::Button::selectable(selected, RichText::new(format!("{}  ({}B)", pat.name, bars)).color(if selected { BLACK } else { WHITE }))
                    .fill(if selected { pico(pat.color) } else { DARK_BLUE })
                    .sense(egui::Sense::click_and_drag()),
            );
            r.dnd_set_drag_payload(PatternDrag(pat.id));
            // dropping another pattern onto this one files it into the same folder
            if let Some(pd) = r.dnd_release_payload::<PatternDrag>() {
                if pd.0 != pat.id {
                    *act = Some(LibAction::Move(pd.0, pat.folder));
                }
            }
            if r.double_clicked() {
                *act = Some(LibAction::Open(pat.id));
            } else if r.clicked() {
                *act = Some(LibAction::Select(pat.id));
            }
            r.on_hover_text("DRAG ONTO A FOLDER TO FILE IT, OR ONTO THE PLAYLIST TO PLACE IT").context_menu(|ui| {
                if ui.button("RENAME").clicked() {
                    *act = Some(LibAction::RenameStart(RenameTarget::Pattern(pat.id)));
                    ui.close();
                }
                if ui.button("CLONE").clicked() {
                    *act = Some(LibAction::Clone(pat.id));
                    ui.close();
                }
                ui.menu_button("MOVE TO FOLDER", |ui| {
                    for (fid, name) in &folders {
                        if ui.selectable_label(pat.folder == Some(*fid), name).clicked() {
                            *act = Some(LibAction::Move(pat.id, Some(*fid)));
                            ui.close();
                        }
                    }
                    if !folders.is_empty() {
                        ui.separator();
                    }
                    if ui.selectable_label(pat.folder.is_none(), "(NO FOLDER)").clicked() {
                        *act = Some(LibAction::Move(pat.id, None));
                        ui.close();
                    }
                    if ui.button(RichText::new("+ NEW FOLDER").color(ORANGE)).clicked() {
                        *act = Some(LibAction::MoveToNewFolder(pat.id));
                        ui.close();
                    }
                });
                ui.horizontal(|ui| {
                    for c in 8..16u8 {
                        let (cr, resp) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::click());
                        ui.painter().rect_filled(cr, 0.0, pico(c));
                        if resp.clicked() {
                            pat.color = c;
                        }
                    }
                });
                ui.separator();
                if ui.button(RichText::new("DELETE").color(RED)).clicked() {
                    *act = Some(LibAction::Delete(pat.id));
                    ui.close();
                }
            });
        });
    }

    fn apply_lib_action(&mut self, a: LibAction) {
        match a {
            LibAction::Select(id) => self.select_pattern(id),
            LibAction::Open(id) => {
                self.select_pattern(id);
                self.view = View::Pattern;
            }
            LibAction::RenameStart(t) => {
                let name = match t {
                    RenameTarget::Pattern(id) => self.project.pattern(id).map(|p| p.name.clone()),
                    RenameTarget::Folder(id) => self.project.folders.iter().find(|f| f.id == id).map(|f| f.name.clone()),
                    RenameTarget::Channel(id) => self.project.channel(id).map(|c| c.name.clone()),
                };
                self.rename = Some((t, name.unwrap_or_default()));
            }
            LibAction::RenameFolder(id, name) => {
                if let Some(f) = self.project.folders.iter_mut().find(|f| f.id == id) {
                    f.name = name;
                }
                self.rename = None;
            }
            LibAction::NewIn(folder) => {
                let id = self.project.new_pattern();
                self.project.pattern_mut(id).unwrap().folder = folder;
                if let Some(f) = folder {
                    self.closed_folders.remove(&f);
                }
                self.select_pattern(id);
            }
            LibAction::Clone(id) => {
                if let Some(p) = self.project.pattern(id).cloned() {
                    let nid = self.project.alloc_id();
                    let i = self.project.patterns.iter().position(|x| x.id == id).unwrap();
                    let mut p2 = p.clone();
                    p2.id = nid;
                    p2.name = format!("{} B", p.name);
                    self.project.patterns.insert(i + 1, p2);
                    self.select_pattern(nid);
                }
            }
            LibAction::Delete(id) => {
                self.project.patterns.retain(|p| p.id != id);
                self.project.clips.retain(|c| c.pattern != id);
                self.fix_selection();
            }
            LibAction::NewFolder => {
                let id = self.project.new_folder();
                self.rename = Some((RenameTarget::Folder(id), self.project.folders.last().unwrap().name.clone()));
            }
            LibAction::ToggleFolder(id) => {
                if !self.closed_folders.remove(&id) {
                    self.closed_folders.insert(id);
                }
            }
            LibAction::FolderColor(id, c) => {
                if let Some(f) = self.project.folders.iter_mut().find(|f| f.id == id) {
                    f.color = c;
                }
            }
            LibAction::Move(pid, folder) => {
                if let Some(p) = self.project.pattern_mut(pid) {
                    p.folder = folder;
                }
                if let Some(f) = folder {
                    self.closed_folders.remove(&f);
                }
            }
            LibAction::MoveToNewFolder(pid) => {
                let fid = self.project.new_folder();
                if let Some(p) = self.project.pattern_mut(pid) {
                    p.folder = Some(fid);
                }
                self.rename = Some((RenameTarget::Folder(fid), self.project.folders.last().unwrap().name.clone()));
            }
            LibAction::DeleteFolder(fid, with_patterns) => {
                if with_patterns {
                    let doomed: Vec<u32> = self.project.patterns.iter().filter(|p| p.folder == Some(fid)).map(|p| p.id).collect();
                    self.project.patterns.retain(|p| p.folder != Some(fid));
                    self.project.clips.retain(|c| !doomed.contains(&c.pattern));
                } else {
                    for p in &mut self.project.patterns {
                        if p.folder == Some(fid) {
                            p.folder = None;
                        }
                    }
                }
                self.project.folders.retain(|f| f.id != fid);
                self.fix_selection();
            }
        }
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        mark(ui, "status", ui.max_rect());
        ui.horizontal_centered(|ui| {
            let name = self.path.as_ref().map(|p| platform::display_name(p)).unwrap_or_else(|| "UNSAVED".into());
            ui.label(RichText::new(format!("{}{}", name.to_uppercase(), if self.is_dirty() { " *" } else { "" })).color(PEACH));
            ui.separator();
            ui.label(RichText::new(&self.status).color(YELLOW));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !platform::mobile() {
                    ui.label(RichText::new(format!("KEYS: Z-M / Q-P PLAY NOTES  OCT {} (-/=)", self.kb_octave)).color(LAVENDER));
                }
            });
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if self.recover.is_some() {
            egui::Window::new("RECOVER").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label("SUPER8 DIDN'T CLOSE CLEANLY LAST TIME.");
                ui.label("RECOVER THE AUTOSAVED PROJECT?");
                ui.horizontal(|ui| {
                    if chip_button(ui, true, GREEN, "RECOVER").clicked() {
                        let p = self.recover.take().unwrap();
                        self.load_project(p, None);
                        self.saved = None; // recovered work is unsaved
                        self.set_status("RECOVERED AUTOSAVE - SAVE IT SOMEWHERE SAFE (CTRL+S)");
                    }
                    if ui.button("DISCARD").clicked() {
                        self.recover = None;
                        self.storage.clear_autosave();
                    }
                });
            });
        }
        if ctx.input(|i| i.viewport().close_requested()) && self.is_dirty() && !self.allow_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_quit = true;
        }
        if self.confirm_quit {
            egui::Window::new("QUIT").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label("YOU HAVE UNSAVED CHANGES.");
                ui.horizontal(|ui| {
                    if chip_button(ui, true, GREEN, "SAVE + QUIT").clicked() {
                        self.save_then(false, true);
                        self.confirm_quit = false;
                    }
                    if chip_button(ui, true, RED, "QUIT").clicked() {
                        self.quit_requested = true;
                        self.confirm_quit = false;
                    }
                    if ui.button("CANCEL").clicked() {
                        self.confirm_quit = false;
                    }
                });
            });
        }
        if self.quit_requested {
            self.quit_requested = false;
            self.allow_close = true;
            // a clean exit: nothing to recover next time
            self.storage.clear_autosave();
            if !platform::quit() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if self.confirm_new {
            egui::Window::new("NEW PROJECT").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(if self.is_dirty() { "DISCARD UNSAVED CHANGES?" } else { "START A NEW PROJECT?" });
                ui.horizontal(|ui| {
                    if chip_button(ui, true, GREEN, "NEW").clicked() {
                        self.load_project(presets::new_project(), None);
                        self.confirm_new = false;
                        self.view = View::Pattern;
                    }
                    if ui.button("CANCEL").clicked() {
                        self.confirm_new = false;
                    }
                });
            });
        }
        let mut close_export = false;
        let mut start: Option<(Format, bool, u32)> = None;
        if let Some(d) = &mut self.export_dialog {
            egui::Window::new("EXPORT AUDIO").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("FORMAT");
                    for f in Format::ALL {
                        if chip_button(ui, d.format == f, PINK, f.label()).clicked() {
                            d.format = f;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("WHAT");
                    if chip_button(ui, d.song, BLUE, "WHOLE SONG").clicked() {
                        d.song = true;
                    }
                    if chip_button(ui, !d.song, ORANGE, "CURRENT PATTERN").clicked() {
                        d.song = false;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("LOOPS");
                    ui.add(egui::DragValue::new(&mut d.loops).range(1..=16));
                });
                ui.label(RichText::new("44.1 KHZ STEREO. RELEASE + ECHO TAILS ARE INCLUDED.").color(LAVENDER));
                ui.horizontal(|ui| {
                    if chip_button(ui, true, GREEN, "EXPORT...").clicked() {
                        start = Some((d.format, d.song, d.loops));
                        close_export = true;
                    }
                    if ui.button("CANCEL").clicked() {
                        close_export = true;
                    }
                });
            });
        }
        if close_export {
            self.export_dialog = None;
        }
        if let Some((f, s, l)) = start {
            self.start_export(f, s, l);
        }
        let mut do_sample: Option<bool> = None;
        if let Some(si) = &mut self.sample_import {
            egui::Window::new("IMPORT SAMPLE").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                let w = &si.wav;
                ui.label(RichText::new(format!("{} HZ {}  {:.2} S", w.rate, if w.channels > 1 { "STEREO -> MONO" } else { "MONO" }, w.secs())).color(LAVENDER));
                egui::Grid::new("sample_opts").spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label(RichText::new("NAME").color(LAVENDER));
                    let mut n = si.opts.name.clone();
                    if ui.add(egui::TextEdit::singleline(&mut n).desired_width(160.0)).changed() {
                        si.opts.name = n.to_uppercase();
                    }
                    ui.end_row();
                    ui.label(RichText::new("ROOT NOTE").color(LAVENDER));
                    ui.add(egui::DragValue::new(&mut si.opts.root_key).range(12..=108).custom_formatter(|v, _| note_name(v as u8)))
                        .on_hover_text("THE NOTE THAT PLAYS THE SAMPLE AT ITS ORIGINAL PITCH");
                    ui.end_row();
                    ui.label(RichText::new("QUALITY").color(LAVENDER));
                    ui.horizontal(|ui| {
                        for q in Quality::ALL {
                            if chip_button(ui, si.opts.quality == q, BLUE, q.label()).clicked() {
                                si.opts.quality = q;
                            }
                        }
                    });
                    ui.end_row();
                    ui.label(RichText::new("LOOP").color(LAVENDER));
                    ui.horizontal(|ui| {
                        let mut on = si.opts.loop_from.is_some();
                        if ui.checkbox(&mut on, "LOOP FROM").changed() {
                            si.opts.loop_from = on.then_some(si.loop_pct / 100.0);
                        }
                        if ui.add_enabled(on, egui::Slider::new(&mut si.loop_pct, 0.0..=95.0).suffix("%").fixed_decimals(0)).changed() {
                            si.opts.loop_from = Some(si.loop_pct / 100.0);
                        }
                    });
                    ui.end_row();
                    ui.label(RichText::new("MAX LENGTH").color(LAVENDER));
                    ui.add(egui::Slider::new(&mut si.opts.max_secs, 0.1..=10.0).suffix(" S").fixed_decimals(1));
                    ui.end_row();
                    ui.label("");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut si.opts.trim, "TRIM SILENCE");
                        ui.checkbox(&mut si.opts.normalize, "NORMALIZE");
                    });
                    ui.end_row();
                });
                let kb = sample_import::estimate_bytes(&si.wav, &si.opts) as f32 / 1024.0;
                ui.label(RichText::new(format!("ABOUT {kb:.0} KB OF BRR DATA  (A REAL SNES HAS 64 KB FOR ALL SOUNDS)")).color(if kb > 64.0 { ORANGE } else { GREEN }));
                ui.horizontal(|ui| {
                    if chip_button(ui, true, GREEN, "IMPORT").clicked() {
                        do_sample = Some(true);
                    }
                    if ui.button("CANCEL").clicked() {
                        do_sample = Some(false);
                    }
                });
            });
        }
        match do_sample {
            Some(true) => {
                let si = self.sample_import.take().unwrap();
                self.finish_sample_import(si);
            }
            Some(false) => self.sample_import = None,
            None => {}
        }
        let mut do_import: Option<bool> = None;
        if let Some(imp) = &mut self.midi_import {
            egui::Window::new("IMPORT MIDI").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(RichText::new(format!("{}  -  {} PARTS{}", imp.name, imp.song.parts.len(), imp.song.bpm.map(|b| format!(", {:.0} BPM", b)).unwrap_or_default())).color(WHITE));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("SOUND STYLE").color(LAVENDER));
                    let mut changed = false;
                    for s in midi_file::Style::ALL {
                        if chip_button(ui, imp.style == s, PINK, s.label()).clicked() {
                            imp.style = s;
                            changed = true;
                        }
                    }
                    if changed {
                        imp.guess_all();
                    }
                });
                ui.separator();
                let synth_names: Vec<&'static str> = presets::synth_presets().into_iter().map(|p| p.name).collect();
                let kit_names: Vec<&'static str> = presets::kit_presets().into_iter().map(|(n, _)| n).collect();
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    egui::Grid::new("midi_parts").spacing([8.0, 4.0]).show(ui, |ui| {
                        for (i, (part, c)) in imp.song.parts.iter().zip(imp.choices.iter_mut()).enumerate() {
                            ui.checkbox(&mut c.include, "");
                            ui.label(RichText::new(&part.name).color(if c.include { WHITE } else { DARK_GREY }));
                            let (lo, hi) = part.key_range();
                            let info = if part.is_drums() { format!("{} HITS", part.notes.len()) } else { format!("{} NOTES {}-{}", part.notes.len(), note_name(lo), note_name(hi)) };
                            ui.label(RichText::new(info).color(LAVENDER));
                            let names = if part.is_drums() { &kit_names } else { &synth_names };
                            egui::ComboBox::from_id_salt(("midi_preset", i)).selected_text(&c.preset).width(150.0).show_ui(ui, |ui| {
                                for n in names {
                                    ui.selectable_value(&mut c.preset, n.to_string(), *n);
                                }
                            });
                            ui.end_row();
                        }
                    });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("INTO").color(LAVENDER));
                    if chip_button(ui, imp.new_project, BLUE, "NEW PROJECT").clicked() {
                        imp.new_project = true;
                    }
                    if chip_button(ui, !imp.new_project, ORANGE, "THIS PROJECT").clicked() {
                        imp.new_project = false;
                    }
                    if imp.song.bpm.is_some() {
                        ui.checkbox(&mut imp.set_tempo, "USE FILE TEMPO");
                    }
                });
                ui.label(RichText::new("TRACKS ARE CUT INTO 4-BAR PATTERNS (REPEATS ARE SHARED) IN A NEW FOLDER.").color(DARK_GREY));
                ui.horizontal(|ui| {
                    if chip_button(ui, true, GREEN, "IMPORT").clicked() {
                        do_import = Some(true);
                    }
                    if ui.button("CANCEL").clicked() {
                        do_import = Some(false);
                    }
                });
            });
        }
        match do_import {
            Some(true) => {
                let imp = self.midi_import.take().unwrap();
                self.finish_midi_import(imp);
            }
            Some(false) => self.midi_import = None,
            None => {}
        }
        if self.show_help {
            egui::Window::new("HELP").collapsible(false).default_width(420.0).open(&mut self.show_help).show(ctx, |ui| {
                for (k, v) in HELP {
                    ui.horizontal(|ui| {
                        ui.add_sized([150.0, 12.0], egui::Label::new(RichText::new(*k).color(YELLOW)));
                        ui.label(*v);
                    });
                }
            });
        }
        // export progress
        if let Some(job) = &mut self.export_job {
            let f = f32::from_bits(job.progress.load(Ordering::Relaxed));
            egui::Window::new("EXPORTING").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.add(egui::ProgressBar::new(f).desired_width(240.0).fill(PINK));
            });
            if job.handle.as_ref().is_some_and(|h| h.is_finished()) {
                let res = job.handle.take().unwrap().join().unwrap_or_else(|_| Err("export thread crashed".into()));
                self.export_job = None;
                match res {
                    Ok(p) => self.set_status(format!("EXPORTED {}", platform::display_name(&p).to_uppercase())),
                    Err(e) => self.set_status(format!("EXPORT FAILED: {e}")),
                }
            } else {
                ctx.request_repaint();
            }
        }
    }
}

const HELP: &[(&str, &str)] = &[
    ("SPACE", "PLAY / STOP"),
    ("TAB", "SWITCH PATTERN / SONG PLAYBACK"),
    ("F1 F2 F3 F4", "PATTERN / PLAYLIST / SOUND / MIXER"),
    ("Z..M  Q..P", "PLAY NOTES ON THE SELECTED CHANNEL"),
    ("- / =", "KEYBOARD OCTAVE DOWN / UP"),
    ("CTRL+Z / CTRL+Y", "UNDO / REDO"),
    ("CTRL+S / CTRL+O", "SAVE / OPEN"),
    ("CTRL+R", "RECORD INTO THE CURRENT PATTERN"),
    ("CTRL+E", "EXPORT WAV / MP3 / OGG"),
    ("PIANO ROLL", ""),
    ("LEFT CLICK", "ADD NOTE / SELECT + DRAG TO MOVE"),
    ("DRAG NOTE END", "RESIZE"),
    ("RIGHT CLICK", "DELETE NOTE (DRAG TO ERASE)"),
    ("SHIFT/CTRL+DRAG", "BOX SELECT"),
    ("ARROWS", "MOVE SELECTION (SHIFT = OCTAVE)"),
    ("CTRL+C/V/D", "COPY / PASTE / DUPLICATE"),
    ("DEL", "DELETE SELECTION"),
    ("WHEEL", "SCROLL  (SHIFT = SIDEWAYS, CTRL = ZOOM)"),
    ("PLAYLIST", ""),
    ("LEFT CLICK", "PLACE SELECTED PATTERN / DRAG CLIPS"),
    ("RIGHT CLICK", "DELETE CLIP"),
    ("DOUBLE CLICK CLIP", "EDIT ITS PATTERN"),
    ("CLICK RULER", "SET PLAY START"),
    ("PATTERN LIBRARY", ""),
    ("+ FOLDER", "NEW FOLDER (DOUBLE CLICK TO RENAME)"),
    ("DRAG PATTERN", "ONTO A FOLDER TO FILE IT / ONTO PLAYLIST"),
    ("RIGHT CLICK", "MOVE TO FOLDER, RENAME, COLOUR, DELETE"),
    ("FIND", "FILTER PATTERNS BY NAME"),
    ("F5", "POP-OUT VISUALIZER (CLICK SCREEN = NEXT MODE)"),
    ("F12", "PANIC: ALL NOTES OFF"),
];

/// An editor toolbar: one row, swipeable sideways on phones. Returns its rect.
pub(crate) fn toolbar_row(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    if platform::mobile() {
        egui::ScrollArea::horizontal()
            .id_salt(id)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| ui.horizontal(add).response.rect)
            .inner
    } else {
        ui.horizontal(add).response.rect
    }
}

/// "Arturia KeyStep 37:Arturia KeyStep 37 MIDI 1 24:0" -> "ARTURIA KEYSTEP 37"
fn short_port(name: &str) -> String {
    let base = name.split(':').next().unwrap_or(name).trim();
    base.to_uppercase().chars().take(28).collect()
}

impl Drop for App {
    fn drop(&mut self) {
        // a clean exit: nothing to recover next time
        if self.recover.is_none() {
            self.storage.clear_autosave();
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let zoom = self.settings.ui_scale.unwrap_or(1.0).clamp(0.5, 2.0);
        if (ctx.zoom_factor() - zoom).abs() > 1e-3 {
            ctx.set_zoom_factor(zoom);
        }
        let ppp = ctx.pixels_per_point();
        if (ppp - self.sizes.ppp).abs() > 1e-3 {
            self.sizes = sizes_for(ppp);
            apply_style(&ctx, &self.sizes);
        }
        let before = self.project.clone();
        self.status_time += ctx.input(|i| i.stable_dt) as f64;

        let mobile = platform::mobile();
        if mobile {
            mobile::begin_frame(self, &ctx);
        }
        self.handle_keys(&ctx);
        self.handle_dropped_files(&ctx);
        self.poll_files();
        self.poll_midi(&ctx);
        self.process_input();
        if self.recording {
            ctx.request_repaint();
        }

        egui::Panel::top("top").frame(egui::Frame::new().fill(DARK_BLUE).inner_margin(egui::Margin::symmetric(4, 4))).show(ui, |ui| {
            self.top_bar(ui);
        });
        egui::Panel::bottom("status").frame(egui::Frame::new().fill(NIGHT).inner_margin(egui::Margin::symmetric(6, 2))).show(ui, |ui| {
            self.status_bar(ui);
        });
        if mobile && self.mob.keys {
            let h = (ctx.content_rect().height() * 0.3).clamp(90.0, 200.0);
            egui::Panel::bottom("keys").exact_size(h).frame(egui::Frame::new().fill(DEEP).inner_margin(egui::Margin::same(4))).show(ui, |ui| {
                mobile::keys_panel(self, ui);
            });
        }
        if !mobile || self.mob.library {
            egui::Panel::left("left").resizable(true).default_size(if mobile { 260.0 } else { 230.0 }).frame(egui::Frame::new().fill(DEEP).inner_margin(egui::Margin::same(4))).show(ui, |ui| {
                self.channel_rack(ui);
                ui.add_space(6.0);
                self.pattern_list(ui);
            });
        }
        let central = egui::CentralPanel::default().frame(egui::Frame::new().fill(NIGHT).inner_margin(egui::Margin::same(4))).show(ui, |ui| match self.view {
            View::Pattern => {
                let drums = self.project.channel(self.sel_chan).is_some_and(|c| c.is_drums());
                if drums && !self.dr.force_piano_roll {
                    drums::show(self, ui);
                } else {
                    piano_roll::show(self, ui);
                }
            }
            View::Song => playlist::show(self, ui),
            View::Sound => sound::show(self, ui),
            View::Mix => mixer::show(self, ui),
        });
        self.mob.anchor = Some(central.response.rect);
        self.dialogs(&ctx);
        tutorial::show(self, &ctx);
        vis::show(self, &ctx);
        if mobile {
            mobile::sheets(self, &ctx);
            mobile::radial(self, &ctx);
        }
        if self.pr.move_mode {
            if self.view == View::Pattern {
                mobile::move_mode_outline(&ctx, &self.sizes);
            } else {
                self.pr.move_mode = false;
            }
        }

        // ---- history + audio sync
        if self.project != before {
            if !self.undo_armed {
                self.undo.push(before);
                if self.undo.len() > 200 {
                    self.undo.remove(0);
                }
                self.redo.clear();
                self.undo_armed = true;
            }
            self.push_project_to_audio();
        }
        // ---- autosave (once a minute, only when something changed)
        self.autosave_timer += ctx.input(|i| i.stable_dt) as f64;
        // phones kill background apps without warning: save more often there
        if self.autosave_timer > if mobile { 15.0 } else { 60.0 } {
            self.autosave_timer = 0.0;
            if self.project != self.autosave_snapshot && self.recover.is_none() {
                if self.storage.write_autosave(&self.project).is_ok() {
                    self.autosave_snapshot = self.project.clone();
                }
            }
        }
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input() || self.recording;
        if !busy {
            self.undo_armed = false;
        }
        if self.is_playing() || self.input.router.is_holding() {
            ctx.request_repaint();
        } else {
            // keep meters / release tails animating for a bit
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod screenshots {
    //! Offscreen screenshots of every view: `cargo test screenshots -- --ignored`
    use super::*;
    use egui_kittest::Harness;

    fn test_midi() -> Vec<u8> {
        let q = 480;
        let mut drums = vec![];
        let mut lead = vec![];
        for bar in 0..16u32 {
            for s in 0..8u32 {
                let t = bar * 4 * q + s * q / 2;
                drums.push((t, q / 4, if s % 4 == 0 { 36 } else if s % 4 == 2 { 38 } else { 42 }, 100));
            }
            if bar >= 4 {
                for s in 0..4u32 {
                    lead.push((bar * 4 * q + s * q, q / 2, 72 + ((bar + s) % 5) as u8 * 2, 100));
                }
            }
        }
        let bass: Vec<_> = (0..32).map(|i| (i * 2 * q, q * 2, 36 + [0u8, 5, 7, 3][(i / 2 % 4) as usize], 100)).collect();
        crate::midi_file::tests::write_smf(q as u16, 128.0, &[("DRUMS", 9, None, drums), ("FINGER BASS", 0, Some(33), bass), ("LEAD", 1, Some(80), lead)])
    }

    fn shoot(name: &str, setup: impl FnOnce(&mut App)) {
        shoot_scaled(name, 1.0, setup)
    }

    fn shoot_scaled(name: &str, ppp: f32, setup: impl FnOnce(&mut App)) {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1360.0, 820.0))
            .with_pixels_per_point(ppp)
            .with_accessibility_check(false)
            .wgpu()
            .build_eframe(|cc| App::new_test(cc));
        setup(h.state_mut());
        h.run_steps(4);
        let img = h.render().expect("render");
        let dir = std::path::Path::new("/tmp/s8shots");
        std::fs::create_dir_all(dir).unwrap();
        img.save(dir.join(format!("{name}.png"))).unwrap();
    }

    /// Phone-sized shots of the touch UI: `SUPER8_MOBILE=1 cargo test phone_views -- --ignored`
    #[test]
    #[ignore]
    fn phone_views() {
        assert!(platform::mobile(), "run with SUPER8_MOBILE=1");
        let phone = |name: &str, setup: &dyn Fn(&mut App)| {
            let mut h = Harness::builder()
                .with_size(egui::vec2(873.0, 393.0))
                .with_pixels_per_point(2.75)
                .with_accessibility_check(false)
                .wgpu()
                .build_eframe(|cc| App::new_test(cc));
            setup(h.state_mut());
            h.run_steps(4);
            let img = h.render().expect("render");
            let dir = std::path::Path::new("/tmp/s8shots");
            std::fs::create_dir_all(dir).unwrap();
            img.save(dir.join(format!("phone_{name}.png"))).unwrap();
        };
        phone("playlist", &|_| {});
        phone("piano", &|a| a.view = View::Pattern);
        phone("piano_keys", &|a| {
            a.view = View::Pattern;
            a.mob.keys = true;
        });
        phone("drums_keys", &|a| {
            a.view = View::Pattern;
            a.sel_chan = a.project.channels.iter().find(|c| c.is_drums()).unwrap().id;
            a.mob.keys = true;
        });
        phone("library", &|a| a.mob.library = true);
        phone("sound", &|a| a.view = View::Sound);
        phone("mixer", &|a| a.view = View::Mix);
        phone("ring", &|a| mobile::open_ring_for_test(a));
        phone("file_sheet", &|a| a.mob.sheet = Some(mobile::Sheet::File));
        phone("edit_sheet", &|a| {
            a.view = View::Pattern;
            a.mob.sheet = Some(mobile::Sheet::Edit);
        });
        phone("setup_sheet", &|a| a.mob.sheet = Some(mobile::Sheet::Settings));
        phone("vis", &|a| a.vis.open = true);
        phone("move_mode", &|a| {
            a.view = View::Pattern;
            a.pr.move_mode = true;
            a.pr.selection.insert(0);
        });
    }

    #[test]
    #[ignore]
    fn visualizer_modes() {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1360.0, 820.0))
            .with_pixels_per_point(1.0)
            .with_accessibility_check(false)
            .wgpu()
            .build_eframe(|cc| App::new_test(cc));
        h.state_mut().vis.open = true;
        h.state_mut().toggle_play();
        let dir = std::path::Path::new("/tmp/s8shots");
        std::fs::create_dir_all(dir).unwrap();
        for (i, m) in vis::Mode::ALL.iter().enumerate() {
            h.state_mut().vis.mode = *m;
            // let the real audio thread play for a while (the game needs time to react)
            let frames = if *m == vis::Mode::Game { 150 } else { 40 };
            for _ in 0..frames {
                std::thread::sleep(std::time::Duration::from_millis(16));
                h.step();
            }
            let img = h.render().expect("render");
            img.save(dir.join(format!("vis_{i}.png"))).unwrap();
        }
        h.state_mut().stop();
    }

    #[test]
    #[ignore]
    fn tutorial_tour() {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1360.0, 820.0))
            .with_pixels_per_point(1.0)
            .with_accessibility_check(false)
            .wgpu()
            .build_eframe(|cc| App::new_test(cc));
        h.state_mut().tut.start();
        let dir = std::path::Path::new("/tmp/s8shots/tutorial");
        std::fs::create_dir_all(dir).unwrap();
        let mut missing = vec![];
        for i in 0..tutorial::step_count() {
            h.state_mut().tut.goto(i);
            h.run_steps(4);
            if !h.state().tut.target_found {
                missing.push(tutorial::step_title(i));
            }
            h.render().expect("render").save(dir.join(format!("step_{i:02}.png"))).unwrap();
        }
        assert!(missing.is_empty(), "highlight not found for: {missing:?}");
    }

    #[test]
    #[ignore]
    fn all_views() {
        shoot("playlist", |a| a.view = View::Song);
        shoot("piano_roll", |a| a.view = View::Pattern);
        shoot("drums", |a| {
            a.view = View::Pattern;
            a.sel_chan = a.project.channels[0].id;
            a.sel_pattern = a.project.patterns[0].id;
        });
        shoot("sound_nes", |a| a.view = View::Sound);
        shoot("sound_snes", |a| {
            a.view = View::Sound;
            a.sel_chan = a.project.channels[4].id;
        });
        shoot("sound_drums", |a| {
            a.view = View::Sound;
            a.sel_chan = a.project.channels[0].id;
        });
        shoot("mixer", |a| a.view = View::Mix);
        shoot_scaled("hidpi_sound", 1.5, |a| a.view = View::Sound);
        shoot("midi_dialog", |a| {
            let song = midi_file::parse(&test_midi()).unwrap();
            let choices = song.parts.iter().map(|_| midi_file::PartChoice { include: true, preset: String::new() }).collect();
            let mut imp = MidiImport { name: "MY SONG".into(), song, choices, style: midi_file::Style::Mixed, new_project: true, set_tempo: true };
            imp.guess_all();
            a.midi_import = Some(imp);
        });
        shoot("midi_imported", |a| {
            let song = midi_file::parse(&test_midi()).unwrap();
            let choices = song.parts.iter().map(|_| midi_file::PartChoice { include: true, preset: String::new() }).collect();
            let mut imp = MidiImport { name: "MY SONG".into(), song, choices, style: midi_file::Style::Mixed, new_project: true, set_tempo: true };
            imp.guess_all();
            a.finish_midi_import(imp);
        });
        shoot("sample_dialog", |a| {
            let wav = sample_import::Wav { pcm: (0..44100).map(|i| ((i as f32) * 0.05).sin() * (1.0 - i as f32 / 44100.0)).collect(), rate: 44100, channels: 2 };
            a.view = View::Sound;
            a.sample_import = Some(SampleImport { wav, opts: sample_import::Options { name: "VOX".into(), ..Default::default() }, loop_pct: 50.0, chan: a.sel_chan, layer: None });
        });
        shoot("my_samples", |a| {
            let wav = sample_import::Wav { pcm: (0..30000).map(|i| ((i as f32) * 0.06).sin() * (1.0 - i as f32 / 30000.0)).collect(), rate: 32000, channels: 1 };
            a.view = View::Sound;
            let chan = a.sel_chan;
            a.finish_sample_import(SampleImport { wav, opts: sample_import::Options { name: "VOX".into(), loop_from: Some(0.5), ..Default::default() }, loop_pct: 50.0, chan, layer: None });
        });
        for (file, p) in crate::demos::all() {
            shoot(&format!("demo_{file}"), move |a| {
                a.load_project(p, None);
                a.view = View::Song;
            });
        }
        shoot("loop_scale", |a| {
            a.view = View::Song;
            a.project.loop_region = Some((4 * BAR, 8 * BAR));
            a.project.loop_on = true;
        });
        shoot("scale_roll", |a| {
            a.view = View::Pattern;
            a.project.scale = ScaleSettings { root: 9, kind: ScaleKind::Minor, lock: true };
            a.pr.brush = piano_roll::Brush::Triad;
        });
        shoot("folders", |a| {
            a.view = View::Song;
            let f1 = a.project.new_folder();
            a.project.folders[0].name = "VERSE IDEAS".into();
            let f2 = a.project.new_folder();
            a.project.folders[1].name = "DRUM LOOPS".into();
            a.project.patterns[1].folder = Some(f1);
            a.project.patterns[2].folder = Some(f1);
            a.project.patterns[0].folder = Some(f2);
            a.closed_folders.insert(f2);
            let id = a.project.new_pattern();
            a.project.pattern_mut(id).unwrap().name = "SKETCH".into();
        });
    }
}

#[cfg(test)]
mod interaction_tests {
    //! Simulated mouse/keyboard interaction: `cargo test interaction -- --ignored`
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2};
    use egui_kittest::Harness;

    fn harness(setup: impl FnOnce(&mut App)) -> Harness<'static, App> {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1360.0, 820.0))
            .with_pixels_per_point(1.0)
            .with_accessibility_check(false)
            .build_eframe(|cc| App::new_test(cc));
        setup(h.state_mut());
        h.run_steps(3);
        h
    }

    fn click(h: &mut Harness<'static, App>, pos: Pos2, button: PointerButton) {
        h.hover_at(pos);
        h.run_steps(1);
        h.event(Event::PointerButton { pos, button, pressed: true, modifiers: Modifiers::NONE });
        h.run_steps(1);
        h.event(Event::PointerButton { pos, button, pressed: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }

    fn lead_notes(a: &App) -> usize {
        let lead = a.project.channels[3].id;
        a.project.pattern(a.sel_pattern).unwrap().notes_for(lead).len()
    }

    #[test]
    #[ignore]
    fn piano_roll_add_delete_undo() {
        let mut h = harness(|a| a.view = View::Pattern);
        let before = lead_notes(h.state());
        click(&mut h, egui::pos2(700.0, 600.0), PointerButton::Primary);
        assert_eq!(lead_notes(h.state()), before + 1, "left click adds a note");
        click(&mut h, egui::pos2(702.0, 600.0), PointerButton::Secondary);
        assert_eq!(lead_notes(h.state()), before, "right click deletes it");
        h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(2);
        assert_eq!(lead_notes(h.state()), before + 1, "undo restores the deleted note");
        h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(2);
        assert_eq!(lead_notes(h.state()), before, "undo again removes the added note");
    }

    #[test]
    #[ignore]
    fn chord_brush_places_a_chord() {
        let mut h = harness(|a| {
            a.view = View::Pattern;
            a.pr.brush = piano_roll::Brush::Triad;
            a.project.scale = ScaleSettings { root: 9, kind: ScaleKind::Minor, lock: true };
        });
        let before = lead_notes(h.state());
        click(&mut h, egui::pos2(700.0, 600.0), PointerButton::Primary);
        assert_eq!(lead_notes(h.state()), before + 3, "a triad is three notes");
    }

    #[test]
    #[ignore]
    fn record_a_note_from_the_keyboard() {
        let mut h = harness(|a| {
            a.view = View::Pattern;
            // record into an empty pattern on the lead channel
            let id = a.project.new_pattern();
            a.select_pattern(id);
        });
        let lead = h.state().project.channels[3].id;
        h.state_mut().select_channel(lead);
        h.state_mut().toggle_recording();
        assert!(h.state().recording);
        let wait = |h: &mut Harness<'static, App>, ms: u64| {
            for _ in 0..ms / 16 {
                std::thread::sleep(std::time::Duration::from_millis(16));
                h.step();
            }
        };
        wait(&mut h, 300);
        h.key_down(egui::Key::Z);
        wait(&mut h, 400);
        h.key_up(egui::Key::Z);
        wait(&mut h, 100);
        h.state_mut().stop();
        h.run_steps(2);
        assert!(!h.state().recording);
        let a = h.state();
        let notes = a.project.pattern(a.sel_pattern).unwrap().notes_for(lead).to_vec();
        assert_eq!(notes.len(), 1, "one recorded note: {notes:?}");
        assert_eq!(notes[0].key, 60);
        // ~0.4 s at 140 bpm = ~90 ticks -> snapped to 1/16 steps (24 ticks)
        assert!(notes[0].len >= 48 && notes[0].len <= 120, "len {}", notes[0].len);
        assert_eq!(notes[0].start % STEP, 0);
        let pat = a.sel_pattern;
        h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(2);
        assert!(h.state().project.pattern(pat).unwrap().notes_for(lead).is_empty(), "one undo removes the take");
    }

    #[test]
    #[ignore]
    fn import_wav_sample() {
        let dir = std::env::temp_dir().join("super8_wav_test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("my_voice.wav");
        let spec = hound::WavSpec { channels: 2, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..22050 {
            let s = ((i as f32 / 44100.0 * 330.0 * std::f32::consts::TAU).sin() * 12000.0) as i16;
            w.write_sample(s).unwrap();
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
        let mut h = harness(|a| a.view = View::Sound);
        let lead = h.state().project.channels[3].id;
        h.state_mut().select_channel(lead);
        h.state_mut().begin_sample_import(lead, None, Some(path));
        assert!(h.state().sample_import.is_some());
        h.run_steps(2);
        let si = h.state_mut().sample_import.take().unwrap();
        h.state_mut().finish_sample_import(si);
        h.run_steps(3);
        let a = h.state();
        assert_eq!(a.project.samples.len(), 1);
        assert_eq!(a.project.samples[0].name, "MY_VOICE");
        let uid = a.project.samples[0].id;
        match &a.project.channel(lead).unwrap().kind {
            ChannelKind::Synth(i) => assert_eq!(i.source, Source::Snes { sample: SampleId::User(uid) }),
            _ => panic!(),
        }
    }

    #[test]
    #[ignore]
    #[cfg(target_os = "linux")]
    fn midi_keyboard_plays_and_records() {
        use midir::os::unix::VirtualOutput;
        let _turn = crate::midi_in::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let out = midir::MidiOutput::new("TEST KEYS").unwrap();
        let mut kb = out.create_virtual("APP TEST KEYBOARD").unwrap();
        let mut h = Harness::builder()
            .with_size(egui::vec2(1360.0, 820.0))
            .with_pixels_per_point(1.0)
            .with_accessibility_check(false)
            .build_eframe(|cc| App::new_test_midi(cc));
        let wait = |h: &mut Harness<'static, App>, ms: u64| {
            for _ in 0..ms / 16 {
                std::thread::sleep(std::time::Duration::from_millis(16));
                h.step();
            }
        };
        h.run_steps(2);
        let connected = h.state().midi.as_ref().unwrap().connected().any(|p| p.name.contains("APP TEST KEYBOARD"));
        assert!(connected, "virtual keyboard auto-connected");
        assert!(h.state().status.contains("CONNECTED"), "status: {}", h.state().status);

        // play a note: the router holds it and the engine sounds it
        let lead = h.state().project.channels[3].id;
        h.state_mut().select_channel(lead);
        kb.send(&[0x90, 67, 110]).unwrap();
        wait(&mut h, 200);
        assert!(h.state().input.router.is_holding());
        assert!(h.state().meter(3) > 0.01, "lead channel is sounding");
        kb.send(&[0xE0, 0x00, 0x60]).unwrap(); // bend up
        kb.send(&[0x80, 67, 0]).unwrap();
        wait(&mut h, 100);
        assert!(!h.state().input.router.is_holding());

        // record from MIDI into a fresh pattern
        let id = h.state_mut().project.new_pattern();
        h.state_mut().select_pattern(id);
        h.state_mut().toggle_recording();
        wait(&mut h, 200);
        kb.send(&[0x90, 64, 90]).unwrap();
        wait(&mut h, 300);
        kb.send(&[0x80, 64, 0]).unwrap();
        wait(&mut h, 100);
        h.state_mut().stop();
        h.run_steps(2);
        let notes = h.state().project.pattern(id).unwrap().notes_for(lead).to_vec();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!((notes[0].key, notes[0].vel), (64, 90));
        drop(kb);
    }

    #[test]
    #[ignore]
    fn drum_step_toggle() {
        let mut h = harness(|a| {
            a.view = View::Pattern;
            a.sel_chan = a.project.channels[0].id;
            a.sel_pattern = a.project.patterns[0].id;
        });
        let count = |a: &App| a.project.patterns[0].notes_for(a.project.channels[0].id).iter().filter(|n| n.key == 4).count();
        assert_eq!(count(h.state()), 0);
        click(&mut h, egui::pos2(374.0, 214.0), PointerButton::Primary);
        assert_eq!(count(h.state()), 1, "click adds a tom hit");
        click(&mut h, egui::pos2(374.0, 214.0), PointerButton::Primary);
        assert_eq!(count(h.state()), 0, "click again removes it");
    }

    #[test]
    #[ignore]
    fn playlist_place_and_delete_clip() {
        let mut h = harness(|a| a.view = View::Song);
        let n = h.state().project.clips.len();
        click(&mut h, egui::pos2(1000.0, 240.0), PointerButton::Primary);
        assert_eq!(h.state().project.clips.len(), n + 1, "click places a clip");
        let c = *h.state().project.clips.last().unwrap();
        assert_eq!(c.lane, 4);
        click(&mut h, egui::pos2(1002.0, 240.0), PointerButton::Secondary);
        assert_eq!(h.state().project.clips.len(), n, "right click deletes it");
    }

    #[test]
    #[ignore]
    fn computer_keyboard_goes_through_input_router() {
        let mut h = harness(|a| a.view = View::Pattern);
        h.key_down(egui::Key::Z);
        h.run_steps(2);
        assert!(h.state().input.router.is_holding(), "Z key should hold a note");
        h.key_up(egui::Key::Z);
        h.run_steps(2);
        assert!(!h.state().input.router.is_holding(), "releasing Z should release it");
    }

    #[test]
    #[ignore]
    fn folders_move_and_delete() {
        let mut h = harness(|a| a.view = View::Song);
        let a = h.state_mut();
        let pid = a.project.patterns[1].id;
        a.apply_lib_action(LibAction::NewFolder);
        let fid = a.project.folders[0].id;
        a.rename = None;
        a.apply_lib_action(LibAction::Move(pid, Some(fid)));
        assert_eq!(a.project.pattern(pid).unwrap().folder, Some(fid));
        a.apply_lib_action(LibAction::DeleteFolder(fid, false));
        assert!(a.project.folders.is_empty());
        assert_eq!(a.project.pattern(pid).unwrap().folder, None, "patterns survive");
        // delete a folder together with its patterns (and their clips)
        a.apply_lib_action(LibAction::NewFolder);
        let fid = a.project.folders[0].id;
        a.rename = None;
        a.apply_lib_action(LibAction::Move(pid, Some(fid)));
        a.apply_lib_action(LibAction::DeleteFolder(fid, true));
        assert!(a.project.pattern(pid).is_none());
        assert!(a.project.clips.iter().all(|c| c.pattern != pid));
        h.run_steps(2);
    }

    #[test]
    #[ignore]
    fn drag_pattern_onto_folder() {
        let mut h = harness(|a| {
            a.view = View::Song;
            a.project.new_folder();
        });
        h.run_steps(2);
        // library rows: folder header first, then the loose patterns
        let fid = h.state().project.folders[0].id;
        let beat = h.state().project.patterns[0].id;
        let from = egui::pos2(120.0, 335.0); // "BEAT" row
        let to = egui::pos2(120.0, 283.0); // folder header
        h.hover_at(from);
        h.run_steps(1);
        h.drag_at(from);
        h.run_steps(1);
        for k in 1..=10 {
            h.hover_at(from + (to - from) * (k as f32 / 10.0));
            h.run_steps(1);
        }
        h.drop_at(to);
        h.run_steps(3);
        assert_eq!(h.state().project.pattern(beat).unwrap().folder, Some(fid));
    }

    #[test]
    fn old_projects_without_folders_still_load() {
        let mut v: serde_json::Value = serde_json::to_value(crate::presets::demo_project()).unwrap();
        v.as_object_mut().unwrap().remove("folders");
        for p in v["patterns"].as_array_mut().unwrap() {
            p.as_object_mut().unwrap().remove("folder");
        }
        let p: Project = serde_json::from_value(v).unwrap();
        assert!(p.folders.is_empty() && p.patterns.iter().all(|p| p.folder.is_none()));
    }

    #[test]
    fn save_load_roundtrip() {
        let p = crate::presets::demo_project();
        let s = serde_json::to_string(&p).unwrap();
        let q: Project = serde_json::from_str(&s).unwrap();
        assert!(p == q);
    }
}
