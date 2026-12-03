//! Hardware MIDI isn't wired up on Android yet: same API as `midi_in.rs`, no devices.

use crate::input::InputSender;
use std::sync::atomic::{AtomicU32, AtomicU8};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct PortInfo {
    pub name: String,
    pub id: String,
}

pub struct MidiDevices {
    pub available: Vec<PortInfo>,
    pub activity: Arc<AtomicU32>,
    pub channel: Arc<AtomicU8>,
    pub error: Option<String>,
}

impl MidiDevices {
    pub fn new(_sender: InputSender) -> Self {
        Self {
            available: vec![],
            activity: Arc::new(AtomicU32::new(0)),
            channel: Arc::new(AtomicU8::new(0)),
            error: Some("USB MIDI KEYBOARDS AREN'T SUPPORTED ON ANDROID YET".into()),
        }
    }
    pub fn connected(&self) -> impl Iterator<Item = &PortInfo> {
        self.available.iter().take(0)
    }
    pub fn is_connected(&self, _name: &str) -> bool {
        false
    }
    pub fn poll(&mut self, _disabled: &[String], _interval: Duration) {}
    pub fn force_rescan(&mut self) {}
    pub fn connect(&mut self, _name: &str) -> Result<(), String> {
        Err("not supported on Android".into())
    }
    pub fn disconnect(&mut self, _name: &str) {}
}
