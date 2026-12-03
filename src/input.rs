//! Live note input, independent of where the notes come from.
//!
//! Every note source (the computer keyboard today, a MIDI keyboard later)
//! turns its input into [`InputEvent`]s and sends them through an
//! [`InputSender`]. The UI drains them each frame and the [`Router`] decides
//! which channel plays them, which drum pad a note hits, and handles the
//! sustain pedal, pitch bend and mod wheel. Hardware MIDI lives in
//! `midi_in.rs` and uses the byte parser in [`midi`].
//!
//! Events carry a timestamp so a future "record" mode can place notes on the
//! timeline accurately even though they are routed once per UI frame.

use crate::engine::Cmd;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputSource {
    ComputerKeyboard,
    /// A MIDI input port (index into the list of connected ports).
    Midi(u8),
    /// The on-screen keyboard (touch screens).
    Touch,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InputEvent {
    NoteOn { note: u8, vel: u8 },
    NoteOff { note: u8 },
    /// Sustain (damper) pedal: notes released while it is down keep sounding.
    Sustain(bool),
    /// Release everything this source is holding.
    AllNotesOff,
    /// Pitch wheel, -1..1 (centre 0)
    PitchBend(f32),
    /// Mod wheel (CC 1), 0..1
    ModWheel(f32),
}

/// Pitch wheel range in semitones (the General MIDI default).
pub const BEND_RANGE: f32 = 2.0;

#[derive(Clone, Copy, Debug)]
pub struct TimedEvent {
    pub source: InputSource,
    pub event: InputEvent,
    pub time: Instant,
}

/// Cloneable handle that any thread (e.g. a MIDI callback) can use to send
/// input. It wakes the UI so events are handled immediately, not on the next
/// idle repaint.
#[derive(Clone)]
pub struct InputSender {
    tx: Sender<TimedEvent>,
    wake: Option<eframe::egui::Context>,
}

impl InputSender {
    pub fn send(&self, source: InputSource, event: InputEvent) {
        let _ = self.tx.send(TimedEvent { source, event, time: Instant::now() });
        if let Some(ctx) = &self.wake {
            ctx.request_repaint();
        }
    }
}

/// Where a source's notes should go right now.
#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub chan: u32,
    pub is_drums: bool,
    /// Incoming note that maps to drum pad 0.
    pub drum_base: u8,
}

#[derive(Clone, Copy, Debug)]
struct Held {
    source: InputSource,
    note: u8,
    chan: u32,
    key: u8,
    /// key is up but the sustain pedal is holding it
    sustained: bool,
}

/// Turns input events into engine note commands.
#[derive(Default)]
pub struct Router {
    held: Vec<Held>,
    pedal: Vec<InputSource>,
}

impl Router {
    pub fn is_holding(&self) -> bool {
        !self.held.is_empty()
    }

    pub fn route(&mut self, ev: &TimedEvent, target: Target) -> Vec<Cmd> {
        let mut out = vec![];
        let src = ev.source;
        match ev.event {
            InputEvent::NoteOn { note, vel } => {
                let key = if target.is_drums {
                    match note.checked_sub(target.drum_base) {
                        Some(pad) => pad,
                        None => return out,
                    }
                } else {
                    note
                };
                // re-striking a held/sustained note: release the old one first
                if let Some(i) = self.held.iter().position(|h| h.source == src && h.note == note) {
                    let h = self.held.remove(i);
                    out.push(Cmd::NoteOff { chan: h.chan, key: h.key });
                }
                self.held.push(Held { source: src, note, chan: target.chan, key, sustained: false });
                out.push(Cmd::NoteOn { chan: target.chan, key, vel: vel.max(1) });
            }
            InputEvent::NoteOff { note } => {
                let pedal = self.pedal.contains(&src);
                if let Some(i) = self.held.iter().position(|h| h.source == src && h.note == note && !h.sustained) {
                    if pedal {
                        self.held[i].sustained = true;
                    } else {
                        let h = self.held.remove(i);
                        out.push(Cmd::NoteOff { chan: h.chan, key: h.key });
                    }
                }
            }
            InputEvent::Sustain(down) => {
                if down {
                    if !self.pedal.contains(&src) {
                        self.pedal.push(src);
                    }
                } else {
                    self.pedal.retain(|s| *s != src);
                    self.release_where(&mut out, |h| h.source == src && h.sustained);
                }
            }
            InputEvent::AllNotesOff => {
                self.pedal.retain(|s| *s != src);
                self.release_where(&mut out, |h| h.source == src);
                out.push(Cmd::PitchBend { chan: target.chan, semis: 0.0 });
            }
            InputEvent::PitchBend(v) => out.push(Cmd::PitchBend { chan: target.chan, semis: v.clamp(-1.0, 1.0) * BEND_RANGE }),
            InputEvent::ModWheel(v) => out.push(Cmd::ModWheel { chan: target.chan, amount: v.clamp(0.0, 1.0) }),
        }
        out
    }

    fn release_where(&mut self, out: &mut Vec<Cmd>, pred: impl Fn(&Held) -> bool) {
        self.held.retain(|h| {
            if pred(h) {
                out.push(Cmd::NoteOff { chan: h.chan, key: h.key });
                false
            } else {
                true
            }
        });
    }
}

/// Receiving end owned by the UI.
pub struct InputHub {
    tx: Sender<TimedEvent>,
    rx: Receiver<TimedEvent>,
    wake: Option<eframe::egui::Context>,
    pub router: Router,
}

impl InputHub {
    pub fn new(wake: Option<eframe::egui::Context>) -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, wake, router: Router::default() }
    }

    /// Hand this to an input device (it can live on any thread).
    pub fn sender(&self) -> InputSender {
        InputSender { tx: self.tx.clone(), wake: self.wake.clone() }
    }

    pub fn drain(&self) -> Vec<TimedEvent> {
        self.rx.try_iter().collect()
    }
}

/// Raw MIDI message parsing — everything a MIDI backend needs besides the port.
///
/// To add hardware support, open a port with a crate such as `midir` and
/// forward each message:
///
/// ```ignore
/// let sender = app_input_hub.sender();
/// let conn = midir::MidiInput::new("super8")?.connect(&port, "super8-in",
///     move |_stamp, bytes, _| {
///         if let Some((_ch, ev)) = midi::parse(bytes) {
///             sender.send(InputSource::Midi(0), ev);
///         }
///     }, ())?;
/// ```
pub mod midi {
    use super::InputEvent;

    /// Parse one complete MIDI message. Returns (MIDI channel 0..15, event).
    pub fn parse(bytes: &[u8]) -> Option<(u8, InputEvent)> {
        let (&status, data) = bytes.split_first()?;
        let ch = status & 0x0F;
        let d = |i: usize| data.get(i).copied().filter(|b| *b < 0x80);
        match status & 0xF0 {
            0x90 => {
                let (note, vel) = (d(0)?, d(1)?);
                // note-on with velocity 0 is a note-off by convention
                Some((ch, if vel == 0 { InputEvent::NoteOff { note } } else { InputEvent::NoteOn { note, vel } }))
            }
            0x80 => Some((ch, InputEvent::NoteOff { note: d(0)? })),
            0xE0 => {
                let v = ((d(1)? as i32) << 7 | d(0)? as i32) - 8192;
                Some((ch, InputEvent::PitchBend(v as f32 / 8192.0)))
            }
            0xB0 => match (d(0)?, d(1)?) {
                (1, v) => Some((ch, InputEvent::ModWheel(v as f32 / 127.0))),
                (64, v) => Some((ch, InputEvent::Sustain(v >= 64))),
                (120, _) | (123, _) => Some((ch, InputEvent::AllNotesOff)),
                _ => None,
            },
            _ => None,
        }
    }

    /// General-MIDI-ish drum mapping: C1 (36) hits pad 0, like most pad controllers.
    pub const DRUM_BASE_NOTE: u8 = 36;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(source: InputSource, event: InputEvent) -> TimedEvent {
        TimedEvent { source, event, time: Instant::now() }
    }

    const SYNTH: Target = Target { chan: 7, is_drums: false, drum_base: 0 };

    #[test]
    fn midi_parse() {
        assert_eq!(midi::parse(&[0x91, 60, 100]), Some((1, InputEvent::NoteOn { note: 60, vel: 100 })));
        assert_eq!(midi::parse(&[0x90, 60, 0]), Some((0, InputEvent::NoteOff { note: 60 })));
        assert_eq!(midi::parse(&[0x80, 60, 64]), Some((0, InputEvent::NoteOff { note: 60 })));
        assert_eq!(midi::parse(&[0xB0, 64, 127]), Some((0, InputEvent::Sustain(true))));
        assert_eq!(midi::parse(&[0xB0, 123, 0]), Some((0, InputEvent::AllNotesOff)));
        assert_eq!(midi::parse(&[0xE0, 0x00, 0x40]), Some((0, InputEvent::PitchBend(0.0))));
        assert_eq!(midi::parse(&[0xE0, 0x7F, 0x7F]), Some((0, InputEvent::PitchBend(8191.0 / 8192.0))));
        assert_eq!(midi::parse(&[0xB0, 1, 127]), Some((0, InputEvent::ModWheel(1.0))));
        assert_eq!(midi::parse(&[0xF8]), None); // clock
        assert_eq!(midi::parse(&[0x90, 60]), None); // truncated
    }

    #[test]
    fn note_off_follows_note_even_after_channel_change() {
        let mut r = Router::default();
        let m = InputSource::Midi(0);
        r.route(&ev(m, InputEvent::NoteOn { note: 60, vel: 90 }), SYNTH);
        let other = Target { chan: 9, ..SYNTH };
        let off = r.route(&ev(m, InputEvent::NoteOff { note: 60 }), other);
        assert!(matches!(off[..], [Cmd::NoteOff { chan: 7, key: 60 }]));
        assert!(!r.is_holding());
    }

    #[test]
    fn sustain_pedal_defers_release() {
        let mut r = Router::default();
        let m = InputSource::Midi(0);
        r.route(&ev(m, InputEvent::Sustain(true)), SYNTH);
        r.route(&ev(m, InputEvent::NoteOn { note: 64, vel: 90 }), SYNTH);
        assert!(r.route(&ev(m, InputEvent::NoteOff { note: 64 }), SYNTH).is_empty());
        let up = r.route(&ev(m, InputEvent::Sustain(false)), SYNTH);
        assert!(matches!(up[..], [Cmd::NoteOff { chan: 7, key: 64 }]));
    }

    #[test]
    fn drum_mapping() {
        let mut r = Router::default();
        let drums = Target { chan: 1, is_drums: true, drum_base: midi::DRUM_BASE_NOTE };
        let on = r.route(&ev(InputSource::Midi(0), InputEvent::NoteOn { note: 38, vel: 100 }), drums);
        assert!(matches!(on[..], [Cmd::NoteOn { chan: 1, key: 2, .. }]));
        // below the base note: ignored
        assert!(r.route(&ev(InputSource::Midi(0), InputEvent::NoteOn { note: 20, vel: 100 }), drums).is_empty());
    }
}
