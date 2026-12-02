//! Hardware MIDI input (via `midir`: ALSA on Linux, CoreMIDI, WinMM).
//!
//! Plug-and-play: every MIDI input that appears is connected automatically
//! unless the user switched it off. Messages are parsed on midir's thread and
//! forwarded into the app's input hub, so MIDI keyboards play, record and
//! use the sustain pedal / pitch bend / mod wheel exactly like built-in input.

use crate::input::{midi, InputEvent, InputSender, InputSource};
use midir::{MidiInput, MidiInputConnection};
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CLIENT: &str = "SUPER8";

#[derive(Clone, Debug, PartialEq)]
pub struct PortInfo {
    pub name: String,
    pub id: String,
}

struct Conn {
    port: PortInfo,
    source: u8,
    _conn: MidiInputConnection<()>,
}

pub struct MidiDevices {
    sender: InputSender,
    conns: Vec<Conn>,
    pub available: Vec<PortInfo>,
    /// incremented on every message (drives the activity light)
    pub activity: Arc<AtomicU32>,
    /// 0 = omni (all channels), 1..16 = only that MIDI channel
    pub channel: Arc<AtomicU8>,
    pub error: Option<String>,
    last_scan: Option<Instant>,
    next_source: u8,
}

/// Ports we never auto-connect: our own client and ALSA's loopback.
fn is_internal(name: &str) -> bool {
    let n = name.to_uppercase();
    n.starts_with(CLIENT) || n.contains("MIDI THROUGH")
}

impl MidiDevices {
    pub fn new(sender: InputSender) -> Self {
        Self {
            sender,
            conns: vec![],
            available: vec![],
            activity: Arc::new(AtomicU32::new(0)),
            channel: Arc::new(AtomicU8::new(0)),
            error: None,
            last_scan: None,
            next_source: 0,
        }
    }

    pub fn connected(&self) -> impl Iterator<Item = &PortInfo> {
        self.conns.iter().map(|c| &c.port)
    }

    pub fn is_connected(&self, name: &str) -> bool {
        self.conns.iter().any(|c| c.port.name == name)
    }

    /// Re-scan ports (at most every `interval`), drop vanished devices and
    /// connect new ones that aren't in `disabled`.
    pub fn poll(&mut self, disabled: &[String], interval: Duration) {
        if self.last_scan.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.last_scan = Some(Instant::now());
        self.rescan();
        let wanted: Vec<PortInfo> = self
            .available
            .iter()
            .filter(|p| !is_internal(&p.name) && !disabled.contains(&p.name) && !self.is_connected(&p.name))
            .cloned()
            .collect();
        for p in wanted {
            let _ = self.connect(&p.name);
        }
    }

    pub fn force_rescan(&mut self) {
        self.last_scan = None;
    }

    fn rescan(&mut self) {
        let inp = match MidiInput::new(&format!("{CLIENT} SCAN")) {
            Ok(i) => i,
            Err(e) => {
                self.error = Some(format!("MIDI UNAVAILABLE: {e}"));
                self.available.clear();
                return;
            }
        };
        self.error = None;
        self.available = inp
            .ports()
            .iter()
            .filter_map(|p| inp.port_name(p).ok().map(|name| PortInfo { name, id: p.id() }))
            .collect();
        // unplugged devices: release their notes and drop the connection
        let gone: Vec<usize> = (0..self.conns.len()).filter(|&i| !self.available.iter().any(|p| p.name == self.conns[i].port.name)).collect();
        for &i in gone.iter().rev() {
            let c = self.conns.remove(i);
            self.sender.send(InputSource::Midi(c.source), InputEvent::AllNotesOff);
        }
    }

    pub fn connect(&mut self, name: &str) -> Result<(), String> {
        if self.is_connected(name) {
            return Ok(());
        }
        let mut inp = MidiInput::new(&format!("{CLIENT} IN")).map_err(|e| e.to_string())?;
        inp.ignore(midir::Ignore::All); // sysex, clock, active sensing
        let port = inp.ports().into_iter().find(|p| inp.port_name(p).ok().as_deref() == Some(name)).ok_or("device not found")?;
        let id = port.id();
        let source = self.next_source;
        self.next_source = self.next_source.wrapping_add(1);
        let sender = self.sender.clone();
        let activity = self.activity.clone();
        let channel = self.channel.clone();
        let conn = inp
            .connect(
                &port,
                "super8-in",
                move |_stamp, bytes, _| {
                    if let Some((ch, ev)) = midi::parse(bytes) {
                        let want = channel.load(Ordering::Relaxed);
                        if want == 0 || want == ch + 1 {
                            activity.fetch_add(1, Ordering::Relaxed);
                            sender.send(InputSource::Midi(source), ev);
                        }
                    }
                },
                (),
            )
            .map_err(|e| e.to_string())?;
        self.conns.push(Conn { port: PortInfo { name: name.to_string(), id }, source, _conn: conn });
        Ok(())
    }

    pub fn disconnect(&mut self, name: &str) {
        if let Some(i) = self.conns.iter().position(|c| c.port.name == name) {
            let c = self.conns.remove(i);
            self.sender.send(InputSource::Midi(c.source), InputEvent::AllNotesOff);
        }
    }
}

/// MIDI tests create virtual devices that every test's auto-connect would see:
/// they take turns.
#[cfg(test)]
pub static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::InputHub;

    /// Uses a real virtual ALSA port, so it only runs where a MIDI system exists.
    #[test]
    #[ignore]
    #[cfg(target_os = "linux")]
    fn virtual_keyboard_end_to_end() {
        use midir::os::unix::VirtualOutput;
        let _turn = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let hub = InputHub::new(None);
        let mut dev = MidiDevices::new(hub.sender());
        let out = midir::MidiOutput::new("TEST KEYS").unwrap();
        let mut kb = out.create_virtual("TEST KEYBOARD").unwrap();
        dev.poll(&[], Duration::ZERO);
        let name = dev.available.iter().find(|p| p.name.contains("TEST KEYBOARD")).expect("virtual port visible").name.clone();
        assert!(dev.is_connected(&name), "auto-connected");
        kb.send(&[0x90, 60, 100]).unwrap();
        kb.send(&[0xE0, 0x7F, 0x7F]).unwrap();
        kb.send(&[0x80, 60, 0]).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let evs: Vec<InputEvent> = hub.drain().into_iter().map(|e| e.event).collect();
        assert_eq!(evs[0], InputEvent::NoteOn { note: 60, vel: 100 });
        assert!(matches!(evs[1], InputEvent::PitchBend(b) if b > 0.99));
        assert_eq!(evs[2], InputEvent::NoteOff { note: 60 });
        assert_eq!(dev.activity.load(Ordering::Relaxed), 3);

        // channel filter: only channel 2 -> this channel-1 note is ignored
        dev.channel.store(2, Ordering::Relaxed);
        kb.send(&[0x90, 62, 100]).unwrap();
        kb.send(&[0x91, 64, 100]).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let evs: Vec<InputEvent> = hub.drain().into_iter().map(|e| e.event).collect();
        assert_eq!(evs, vec![InputEvent::NoteOn { note: 64, vel: 100 }]);

        // unplug: connection dropped and held notes released
        drop(kb);
        std::thread::sleep(Duration::from_millis(100));
        dev.poll(&[], Duration::ZERO);
        assert!(!dev.is_connected(&name));
        let evs: Vec<InputEvent> = hub.drain().into_iter().map(|e| e.event).collect();
        assert!(evs.contains(&InputEvent::AllNotesOff));

        // a device the user switched off is not auto-connected
        let out = midir::MidiOutput::new("TEST KEYS").unwrap();
        let _kb2 = out.create_virtual("TEST KEYBOARD").unwrap();
        let name2 = {
            dev.poll(&[], Duration::ZERO);
            let n = dev.available.iter().find(|p| p.name.contains("TEST KEYBOARD")).unwrap().name.clone();
            dev.disconnect(&n);
            n
        };
        dev.poll(std::slice::from_ref(&name2), Duration::ZERO);
        assert!(!dev.is_connected(&name2));
    }
}
