//! Guided tour. UI code registers the screen rectangles of important widgets
//! with [`mark`]; the tour highlights them one step at a time and explains
//! them in a box on the right.

use super::theme::*;
use super::{App, View};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, LayerId, Order, Rect, RichText, Stroke, StrokeKind};

/// Register where a widget is this frame (cheap; call it unconditionally).
/// Calling it several times with the same name unions the rectangles.
pub fn mark(ui: &egui::Ui, name: &str, rect: Rect) {
    let ctx = ui.ctx();
    let pass = ctx.cumulative_pass_nr();
    let id = Id::unique(("tutorial_anchor", name));
    ctx.data_mut(|d| {
        let r = match d.get_temp::<(u64, Rect)>(id) {
            Some((p, old)) if p == pass => old.union(rect),
            _ => rect,
        };
        d.insert_temp(id, (pass, r));
    });
}

fn anchor(ctx: &egui::Context, name: &str) -> Option<Rect> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<(u64, Rect)>(Id::unique(("tutorial_anchor", name))))
        .filter(|(p, r)| *p == pass && r.is_positive())
        .map(|(_, r)| r)
}

#[derive(Clone, Copy, PartialEq)]
enum Setup {
    None,
    View(View),
    /// piano roll with a melodic channel selected
    PianoRoll,
    /// pattern view with a drum channel selected
    Drums,
    /// sound view with a melodic channel selected
    SoundSynth,
    /// sound view with an SNES sample channel selected (falls back to any synth)
    SoundSnes,
}

struct Step {
    title: &'static str,
    body: &'static str,
    tip: &'static str,
    targets: &'static [&'static str],
    setup: Setup,
}

const STEPS: &[Step] = &[
    Step {
        title: "WELCOME TO SUPER8!",
        body: "A TINY DAW FOR MAKING NES AND SNES STYLE MUSIC. EVERY SOUND COMES FROM EMULATED CONSOLE SOUND CHIPS.\n\nTHIS TOUR SHOWS YOU AROUND IN A FEW MINUTES. THE APP STAYS LIVE, SO TRY THINGS AS YOU GO.",
        tip: "USE NEXT / PREV BELOW. YOU CAN RESTART THE TOUR FROM THE FILE MENU.",
        targets: &[],
        setup: Setup::View(View::Song),
    },
    Step {
        title: "PLAY + STOP",
        body: "PLAY STARTS FROM THE PLAY MARKER. STOP JUMPS BACK TO IT. MET TURNS ON A METRONOME CLICK (IT'S NEVER EXPORTED).",
        tip: "PRESS SPACE ANYWHERE TO PLAY / STOP.",
        targets: &["transport", "metronome"],
        setup: Setup::None,
    },
    Step {
        title: "RECORDING",
        body: "REC (CTRL+R) LOOPS THE CURRENT PATTERN WITH A METRONOME AND RECORDS WHAT YOU PLAY ON YOUR COMPUTER KEYBOARD INTO THE SELECTED CHANNEL. NOTES SNAP TO THE GRID.",
        tip: "EACH PASS ADDS NOTES (OVERDUB). ONE CTRL+Z UNDOES A WHOLE TAKE. RIGHT CLICK REC TO TURN SNAPPING OFF.",
        targets: &["record"],
        setup: Setup::None,
    },
    Step {
        title: "MIDI KEYBOARD",
        body: "PLUG IN A USB MIDI KEYBOARD AND IT CONNECTS BY ITSELF - THIS BUTTON TURNS GREEN AND BLINKS WHEN YOU PLAY. NOTES PLAY THE SELECTED CHANNEL AND RECORD WITH REC. SUSTAIN PEDAL, PITCH BEND AND MOD WHEEL WORK TOO.",
        tip: "CLICK IT TO PICK DEVICES OR LISTEN TO ONE MIDI CHANNEL. ON DRUM CHANNELS, C1 HITS PAD 1.",
        targets: &["midi"],
        setup: Setup::None,
    },
    Step {
        title: "PATTERN OR SONG",
        body: "PAT LOOPS ONLY THE PATTERN YOU ARE EDITING - GREAT WHILE WRITING.\nSONG PLAYS THE WHOLE PLAYLIST ARRANGEMENT.",
        tip: "TAB SWITCHES BETWEEN THEM.",
        targets: &["pat_song"],
        setup: Setup::None,
    },
    Step {
        title: "TEMPO + TIME",
        body: "THE YELLOW COUNTER IS BAR : BEAT : STEP.\nDRAG BPM TO CHANGE TEMPO. SWING DELAYS EVERY SECOND 16TH NOTE FOR A SHUFFLED GROOVE.",
        tip: "DRAG LEFT/RIGHT ON A NUMBER, OR DOUBLE CLICK TO TYPE.",
        targets: &["tempo"],
        setup: Setup::None,
    },
    Step {
        title: "SNAP",
        body: "THE GRID THAT NOTES AND CLIPS SNAP TO. 1/16 IS A GOOD DEFAULT. USE 1/16T FOR TRIPLETS, OR OFF FOR FREE TIMING.",
        tip: "",
        targets: &["snap"],
        setup: Setup::None,
    },
    Step {
        title: "THE FOUR SCREENS",
        body: "PLAYLIST (F2): ARRANGE THE SONG.\nPATTERN (F1): WRITE NOTES AND DRUMS.\nSOUND (F3): DESIGN INSTRUMENTS.\nMIXER (F4): LEVELS AND EFFECTS.",
        tip: "THE F-KEYS JUMP STRAIGHT TO EACH SCREEN.",
        targets: &["tabs"],
        setup: Setup::None,
    },
    Step {
        title: "CHANNELS",
        body: "EACH CHANNEL IS ONE INSTRUMENT.\nN = NES CHIP   S = SNES CHIP   \u{25CF} = DRUM MACHINE.\nCLICK TO SELECT IT. DOUBLE CLICK TO EDIT ITS SOUND. M = MUTE, S = SOLO.\n\u{266A} MEANS IT HAS NOTES IN THE CURRENT PATTERN.",
        tip: "RIGHT CLICK A CHANNEL TO RENAME, RECOLOUR, DUPLICATE OR DELETE IT.",
        targets: &["channels"],
        setup: Setup::None,
    },
    Step {
        title: "ADD A CHANNEL",
        body: "PICK FROM BUILT-IN NES TONES, SNES TONES OR A DRUM KIT.",
        tip: "THE PRESET NAMES DESCRIBE THE SOUND - TRY 'ARP MAJOR' OR 'STRINGS'.",
        targets: &["add_channel"],
        setup: Setup::None,
    },
    Step {
        title: "PATTERNS",
        body: "A PATTERN IS A CHUNK OF MUSIC (E.G. A 4 BAR GROOVE). LIKE FL STUDIO, ONE PATTERN CAN HOLD NOTES FOR ANY NUMBER OF CHANNELS.\nCLICK TO SELECT IT. DOUBLE CLICK TO OPEN IT IN THE EDITOR.",
        tip: "",
        targets: &["patterns"],
        setup: Setup::None,
    },
    Step {
        title: "ORGANISING PATTERNS",
        body: "+ NEW MAKES A PATTERN, CLONE COPIES ONE, + FOLDER MAKES A FOLDER.\nDRAG PATTERNS ONTO FOLDERS TO FILE THEM, OR STRAIGHT ONTO THE PLAYLIST. FIND FILTERS BY NAME.",
        tip: "CLONE A PATTERN TO MAKE VARIATIONS (VERSE A / VERSE B).",
        targets: &["pattern_find", "pattern_tools"],
        setup: Setup::None,
    },
    Step {
        title: "THE PLAYLIST",
        body: "ARRANGE YOUR SONG HERE. CLICK AN EMPTY SPOT TO PLACE THE SELECTED PATTERN. DRAG CLIPS TO MOVE THEM, DRAG A CLIP'S RIGHT EDGE TO LOOP IT.\nRIGHT CLICK = DELETE, CTRL+DRAG = COPY, DOUBLE CLICK = EDIT.",
        tip: "ANY PATTERN CAN GO ON ANY LANE. LANES ARE JUST FOR TIDINESS.",
        targets: &["pl_canvas"],
        setup: Setup::View(View::Song),
    },
    Step {
        title: "THE RULER + LOOPS",
        body: "CLICK THE RULER TO SET WHERE PLAYBACK STARTS. DRAG ACROSS IT TO LOOP A SECTION WHILE YOU WORK ON IT. THE LOOP BUTTON (OR A RIGHT CLICK ON THE RULER) TURNS IT ON AND OFF.",
        tip: "EXPORTS ALWAYS INCLUDE THE WHOLE SONG, LOOP OR NOT.",
        targets: &["pl_ruler", "pl_loop"],
        setup: Setup::View(View::Song),
    },
    Step {
        title: "PIANO ROLL",
        body: "CLICK TO ADD A NOTE, DRAG IT TO MOVE, DRAG ITS END TO RESIZE. RIGHT-DRAG ERASES.\nSHIFT+DRAG BOX-SELECTS. ARROWS MOVE THE SELECTION. CTRL+C / V / D COPY, PASTE AND DUPLICATE.",
        tip: "FAINT OUTLINES ARE 'GHOST' NOTES FROM OTHER CHANNELS IN THIS PATTERN.",
        targets: &["pr_grid"],
        setup: Setup::PianoRoll,
    },
    Step {
        title: "KEYS + VELOCITY",
        body: "CLICK THE KEYBOARD TO HEAR NOTES. DRAG IN THE VELOCITY LANE AT THE BOTTOM TO SET HOW HARD NOTES PLAY (SHIFT = ALL SELECTED NOTES).",
        tip: "",
        targets: &["pr_keys", "pr_vel"],
        setup: Setup::PianoRoll,
    },
    Step {
        title: "PATTERN TOOLS",
        body: "SET THE PATTERN LENGTH, TOGGLE GHOST NOTES, QUANTIZE TO THE GRID, CLEAR THIS CHANNEL, OR SET THE VELOCITY FOR NEW NOTES.",
        tip: "",
        targets: &["pr_toolbar"],
        setup: Setup::PianoRoll,
    },
    Step {
        title: "SCALES + CHORDS",
        body: "PICK A KEY (E.G. A MINOR) AND THE PIANO ROLL SHADES THE NOTES THAT FIT. PURPLE ROWS ARE THE ROOT. LOCK SNAPS EVERY NOTE YOU DRAW OR MOVE INTO THE SCALE - NO WRONG NOTES.\nTHE CHORD BRUSH PLACES A WHOLE CHORD WITH ONE CLICK.",
        tip: "SCALE + 'TRIAD (IN SCALE)' = INSTANT CHORDS THAT FIT THE SONG. PAIR THEM WITH AN ARP CHANNEL!",
        targets: &["pr_scale", "pr_chord"],
        setup: Setup::PianoRoll,
    },
    Step {
        title: "DRUM MACHINE",
        body: "SELECT A DRUM CHANNEL AND THE PATTERN SCREEN BECOMES A STEP SEQUENCER. CLICK TO ADD HITS (DRAG TO PAINT). SHIFT+CLICK = ACCENT. RIGHT CLICK = ERASE.",
        tip: "THE ... BUTTON ON EACH ROW HAS QUICK FILLS LIKE 'EVERY BEAT' AND 'BACKBEAT'.",
        targets: &["dr_grid"],
        setup: Setup::Drums,
    },
    Step {
        title: "SOUND: THE CHIP",
        body: "NES: PULSE (4 DUTY CYCLES), TRIANGLE (BASS - ON/OFF ONLY, LIKE REAL HARDWARE), NOISE (DRUMS, WIND), DPCM (CRUNCHY SAMPLES).\nSNES: BRR SAMPLES - STRINGS, CHOIR, PIANO AND MORE.",
        tip: "PICK BRR SAMPLE, THEN '+ IMPORT WAV' (OR DROP A WAV ON THE WINDOW) TO TURN YOUR OWN SOUNDS INTO SNES SAMPLES.",
        targets: &["SOURCE"],
        setup: Setup::SoundSynth,
    },
    Step {
        title: "VOLUME ENVELOPE",
        body: "SHAPES EACH NOTE OVER TIME: ATTACK, DECAY, SUSTAIN, RELEASE. THE GRAPH SHOWS THE REAL STEPPED OUTPUT THE CHIP WILL PLAY.",
        tip: "SHORT DECAY + ZERO SUSTAIN = PLUCKS. SLOW ATTACK = PADS.",
        targets: &["VOLUME ENVELOPE"],
        setup: Setup::SoundSynth,
    },
    Step {
        title: "PITCH EFFECTS",
        body: "VIBRATO ADDS WOBBLE (USE DELAY SO IT KICKS IN LATE). SWEEP STARTS THE NOTE OFF-PITCH AND SLIDES IN - LASERS, ZAPS AND DRUMS. GLIDE SLIDES BETWEEN NOTES.",
        tip: "",
        targets: &["PITCH"],
        setup: Setup::SoundSynth,
    },
    Step {
        title: "ARPEGGIATOR",
        body: "THE CLASSIC CHIPTUNE TRICK: ONE VOICE CYCLES THROUGH A CHORD SO FAST IT SOUNDS LIKE ONE SHIMMERING SOUND.\n'HELD NOTES' ARPEGGIATES THE CHORDS YOU DRAW. THE OTHER CHORD BUTTONS TURN EVERY NOTE INTO A CHORD.",
        tip: "1-2 FRAMES IS THE AUTHENTIC 60HZ SPEED.",
        targets: &["ARPEGGIATOR"],
        setup: Setup::SoundSynth,
    },
    Step {
        title: "PRESETS + AUDITION",
        body: "LOAD A PRESET AS A STARTING POINT, THEN TWEAK IT. PLAY THE KEYBOARD - OR YOUR COMPUTER KEYS: Z TO M AND Q TO P. - AND = CHANGE OCTAVE.",
        tip: "",
        targets: &["snd_preset", "snd_keyboard"],
        setup: Setup::SoundSynth,
    },
    Step {
        title: "SAVE YOUR SOUNDS",
        body: "MADE SOMETHING YOU LIKE? SAVE AS PRESET KEEPS IT (OR A WHOLE DRUM KIT) UNDER 'MY SOUNDS', READY IN EVERY PROJECT - IN LOAD PRESET AND + ADD CHANNEL.",
        tip: "RIGHT CLICK A SAVED SOUND IN THE PRESET LIST TO DELETE IT.",
        targets: &["snd_save_preset"],
        setup: Setup::SoundSynth,
    },
    Step {
        title: "YOUR OWN SAMPLES",
        body: "SNES CHANNELS CAN PLAY YOUR OWN AUDIO. '+ IMPORT WAV' (OR DROPPING A WAV ON THE WINDOW) CONVERTS IT INTO A REAL SNES BRR SAMPLE - PICK THE ROOT NOTE, QUALITY (8 KHZ = EXTRA CRUNCHY) AND A LOOP POINT.",
        tip: "SAMPLES ARE SAVED INSIDE YOUR PROJECT. THEY WORK ON DRUM PADS TOO - MAKE YOUR OWN KIT!",
        targets: &["snd_my_samples"],
        setup: Setup::SoundSnes,
    },
    Step {
        title: "MIXER",
        body: "ONE STRIP PER CHANNEL: VOLUME, PAN, ECHO SEND, AND LO-FI CRUSH / BITS FOR EXTRA GRIT.",
        tip: "SEND LEADS AND PADS TO THE ECHO. KEEP DRUMS AND BASS DRY.",
        targets: &["mix_strips"],
        setup: Setup::View(View::Mix),
    },
    Step {
        title: "MASTER EFFECTS",
        body: "THE NES FILTER CHOOSES HOW BRIGHT OR WARM THE NES CHANNELS SOUND. THE SNES ECHO IS THE CONSOLE'S FAMOUS REVERB: DELAY, FEEDBACK AND AN 8-TAP FILTER YOU CAN DRAW.",
        tip: "",
        targets: &["mix_fx"],
        setup: Setup::View(View::Mix),
    },
    Step {
        title: "VISUALIZER",
        body: "POPS OUT AN NES-RESOLUTION WINDOW WITH SCOPES, SPECTRUM, CHANNEL VIEWS - AND BIT RUNNER, A LITTLE GAME THAT PLAYS ITSELF TO YOUR MUSIC.",
        tip: "F5 TOGGLES IT. DRAG THE WINDOW BIGGER.",
        targets: &["vis"],
        setup: Setup::None,
    },
    Step {
        title: "FILE + EDIT",
        body: "FILE: NEW, OPEN, RECENT FILES, SAVE (.S8 PROJECTS), IMPORT MIDI FILES, EXPORT WAV / MP3 / OGG, THE DEMO SONG AND THIS TOUR. YOUR WORK IS AUTOSAVED EVERY MINUTE IN CASE OF A CRASH.\nEDIT: UNDO / REDO AND 'ALL NOTES OFF'.",
        tip: "CTRL+S SAVES. CTRL+E EXPORTS. CTRL+Z UNDOES ALMOST ANYTHING.",
        targets: &["file", "edit"],
        setup: Setup::None,
    },
    Step {
        title: "IMPORTING",
        body: "FILE > IMPORT MIDI FILE TURNS A .MID INTO CHANNELS AND 4-BAR PATTERNS (REPEATS SHARED, DRUMS MAPPED TO PADS), FILED IN THEIR OWN FOLDER.\nOR JUST DRAG FILES ONTO THE WINDOW: .MID = IMPORT, .WAV = NEW SAMPLE, .S8 = OPEN PROJECT.",
        tip: "PICK NES, SNES OR MIXED STYLE IN THE IMPORT BOX - OR CHOOSE EACH TRACK'S SOUND.",
        targets: &["file"],
        setup: Setup::View(View::Song),
    },
    Step {
        title: "HELP",
        body: "THE ? BUTTON LISTS EVERY SHORTCUT. THE STATUS BAR AT THE BOTTOM SHOWS WHAT JUST HAPPENED, PLUS YOUR KEYBOARD OCTAVE.",
        tip: "",
        targets: &["help", "status"],
        setup: Setup::None,
    },
    Step {
        title: "A GOOD WORKFLOW",
        body: "1. ADD CHANNELS: DRUMS, TRIANGLE BASS, AN ARP, A LEAD.\n2. MAKE A 1 BAR DRUM PATTERN AND A 4 BAR GROOVE.\n3. WRITE A MELODY IN ITS OWN PATTERN.\n4. ARRANGE THEM IN THE PLAYLIST.\n5. MIX: ECHO ON THE LEAD, PAN THE ARP.\n6. EXPORT AND SHARE!",
        tip: "REAL NES SONGS USED JUST 5 VOICES - LIMITS SPARK IDEAS. HAVE FUN!",
        targets: &[],
        setup: Setup::None,
    },
];

#[derive(Default)]
pub struct Tutorial {
    pub active: bool,
    step: usize,
    applied: Option<usize>,
    box_rect: Option<Rect>,
    /// whether the current step's highlight was found on screen (for tests)
    pub target_found: bool,
}

impl Tutorial {
    pub fn start(&mut self) {
        self.active = true;
        self.step = 0;
        self.applied = None;
    }
}

fn apply_setup(app: &mut App, setup: Setup) {
    let synth_with_notes = || {
        let pat = app.project.pattern(app.sel_pattern);
        app.project
            .channels
            .iter()
            .filter(|c| !c.is_drums())
            .max_by_key(|c| pat.map(|p| p.notes_for(c.id).len()).unwrap_or(0))
            .map(|c| c.id)
    };
    match setup {
        Setup::None => {}
        Setup::View(v) => app.view = v,
        Setup::PianoRoll => {
            app.view = View::Pattern;
            app.dr.force_piano_roll = false;
            if app.project.channel(app.sel_chan).is_none_or(|c| c.is_drums()) {
                if let Some(id) = synth_with_notes() {
                    app.select_channel(id);
                }
            }
        }
        Setup::Drums => {
            app.view = View::Pattern;
            app.dr.force_piano_roll = false;
            if let Some(id) = app.project.channels.iter().find(|c| c.is_drums()).map(|c| c.id) {
                app.select_channel(id);
            }
        }
        Setup::SoundSnes => {
            app.view = View::Sound;
            let snes = app.project.channels.iter().find(|c| matches!(&c.kind, crate::project::ChannelKind::Synth(i) if !i.source.is_nes())).map(|c| c.id);
            if let Some(id) = snes.or_else(synth_with_notes) {
                app.select_channel(id);
            }
        }
        Setup::SoundSynth => {
            app.view = View::Sound;
            if app.project.channel(app.sel_chan).is_none_or(|c| c.is_drums()) {
                if let Some(id) = synth_with_notes() {
                    app.select_channel(id);
                }
            }
        }
    }
}

/// Draw the spotlight + guide box. Call after the rest of the UI so this frame's anchors exist.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.tut.active {
        return;
    }
    let step_i = app.tut.step.min(STEPS.len() - 1);
    let step = &STEPS[step_i];
    if app.tut.applied != Some(step_i) {
        app.tut.applied = Some(step_i);
        apply_setup(app, step.setup);
        ctx.request_repaint(); // the view may have changed: anchors arrive next frame
    }
    let t = ctx.input(|i| i.time) as f32;
    let screen = ctx.content_rect();
    let target = step.targets.iter().filter_map(|n| anchor(ctx, n)).reduce(|a, b| a.union(b));
    app.tut.target_found = step.targets.is_empty() || target.is_some();

    // ---- spotlight
    let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("tutorial_overlay")));
    let dim = Color32::from_black_alpha(120);
    match target {
        Some(r) => {
            let r = r.expand(3.0);
            painter.rect_filled(Rect::from_min_max(screen.min, pos2(screen.right(), r.top())), 0.0, dim);
            painter.rect_filled(Rect::from_min_max(pos2(screen.left(), r.bottom()), screen.max), 0.0, dim);
            painter.rect_filled(Rect::from_min_max(pos2(screen.left(), r.top()), pos2(r.left(), r.bottom())), 0.0, dim);
            painter.rect_filled(Rect::from_min_max(pos2(r.right(), r.top()), pos2(screen.right(), r.bottom())), 0.0, dim);
            let pulse = 2.0 + 2.0 * (t * 5.0).sin().abs();
            painter.rect_stroke(r.expand(pulse), 0.0, Stroke::new(2.0, YELLOW), StrokeKind::Outside);
            painter.rect_stroke(r.expand(pulse + 3.0), 0.0, Stroke::new(1.0, PINK), StrokeKind::Outside);
            // corner brackets
            let c = r.expand(pulse + 6.0);
            let l = 8.0;
            for (p, dx, dy) in [(c.left_top(), 1.0, 1.0), (c.right_top(), -1.0, 1.0), (c.left_bottom(), 1.0, -1.0), (c.right_bottom(), -1.0, -1.0)] {
                painter.line_segment([p, p + vec2(l * dx, 0.0)], Stroke::new(2.0, WHITE));
                painter.line_segment([p, p + vec2(0.0, l * dy)], Stroke::new(2.0, WHITE));
            }
            // bouncing pointer
            let bounce = (t * 6.0).sin().abs() * 5.0;
            let font = egui::FontId::proportional(app.sizes.big);
            if r.top() > screen.top() + 60.0 {
                painter.text(pos2(r.center().x, r.top() - 14.0 - bounce), Align2::CENTER_BOTTOM, "\u{25BC}", font, YELLOW);
            } else {
                painter.text(pos2(r.center().x, r.bottom() + 14.0 + bounce), Align2::CENTER_TOP, "\u{25B2}", font, YELLOW);
            };
        }
        None if !step.targets.is_empty() => {
            painter.rect_filled(screen, 0.0, Color32::from_black_alpha(60));
        }
        None => {
            painter.rect_filled(screen, 0.0, dim);
        }
    }

    // ---- guide box (right side; hops to the top if it would cover the target)
    let w = 330.0;
    let bottom_anchor = (Align2::RIGHT_BOTTOM, vec2(-14.0, -34.0));
    let top_anchor = (Align2::RIGHT_TOP, vec2(-14.0, 44.0));
    let (align, offset) = match (target, app.tut.box_rect) {
        (Some(tr), Some(br)) => {
            let at_bottom = Rect::from_min_size(pos2(screen.right() - 14.0 - br.width(), screen.bottom() - 34.0 - br.height()), br.size());
            if at_bottom.expand(8.0).intersects(tr) { top_anchor } else { bottom_anchor }
        }
        _ => bottom_anchor,
    };
    let mut action = 0i32;
    let resp = egui::Area::new(Id::unique("tutorial_box")).order(Order::Tooltip).anchor(align, offset).show(ctx, |ui| {
        egui::Frame::new().fill(DEEP).stroke(Stroke::new(2.0, YELLOW)).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
            ui.set_width(w);
            header(ui, &format!("TUTORIAL  {}/{}", step_i + 1, STEPS.len()), YELLOW);
            ui.add_space(4.0);
            ui.label(RichText::new(step.title).color(WHITE).size(app.sizes.big));
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new(step.body).color(LIGHT_GREY)).wrap());
            if !step.tip.is_empty() {
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(format!("TIP: {}", step.tip)).color(GREEN)).wrap());
            }
            if !step.targets.is_empty() && target.is_none() {
                ui.add(egui::Label::new(RichText::new("(NOT ON SCREEN RIGHT NOW - E.G. ADD A DRUM CHANNEL TO SEE THE DRUM MACHINE)").color(ORANGE)).wrap());
            }
            ui.add_space(6.0);
            // progress pips
            let (pr, _) = ui.allocate_exact_size(vec2(w, 4.0), egui::Sense::hover());
            let pw = w / STEPS.len() as f32;
            for i in 0..STEPS.len() {
                let r = Rect::from_min_size(pos2(pr.left() + i as f32 * pw, pr.top()), vec2(pw - 1.0, 4.0));
                ui.painter().rect_filled(r, 0.0, if i <= step_i { YELLOW } else { DARK_BLUE });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(step_i > 0, egui::Button::new("\u{25C0} PREV")).clicked() {
                    action = -1;
                }
                let last = step_i + 1 == STEPS.len();
                if chip_button(ui, true, GREEN, if last { "FINISH \u{2715}" } else { "NEXT \u{25B6}" }).clicked() {
                    action = 1;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(RichText::new("END TOUR").color(LAVENDER)).clicked() {
                        action = 2;
                    }
                });
            });
        });
    });
    app.tut.box_rect = Some(resp.response.rect);
    match action {
        -1 => app.tut.step = step_i.saturating_sub(1),
        1 if step_i + 1 >= STEPS.len() => {
            app.tut.active = false;
            app.set_status("TOUR COMPLETE - HAVE FUN MAKING MUSIC!");
        }
        1 => app.tut.step = step_i + 1,
        2 => app.tut.active = false,
        _ => {}
    }
    ctx.request_repaint();
}

#[cfg(test)]
pub fn step_count() -> usize {
    STEPS.len()
}

#[cfg(test)]
pub fn step_title(i: usize) -> &'static str {
    STEPS[i].title
}

#[cfg(test)]
impl Tutorial {
    pub fn goto(&mut self, i: usize) {
        self.step = i;
    }
}
