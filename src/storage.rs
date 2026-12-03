//! Per-user app data: settings, recent files, autosave and user presets.
//!
//! Lives in `$XDG_DATA_HOME/super8` (or `~/.local/share/super8`), `%APPDATA%\super8`
//! on Windows and `~/Library/Application Support/super8` on macOS.

use crate::project::{ChannelKind, Project};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub fn data_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or(home)
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".local/share"))
    };
    base.join("super8")
}

/// Disk access is switched off in tests so they never touch the user's files.
#[derive(Clone, Debug)]
pub struct Storage {
    root: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub recent: Vec<PathBuf>,
    #[serde(default)]
    pub metronome: bool,
    /// MIDI devices the user switched off (everything else auto-connects)
    #[serde(default)]
    pub midi_disabled: Vec<String>,
    /// 0 = omni, 1..16 = listen to one MIDI channel
    #[serde(default)]
    pub midi_channel: u8,
    /// UI zoom (1.0 = normal); mostly for phones
    #[serde(default)]
    pub ui_scale: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserPreset {
    pub name: String,
    /// either a synth instrument or a whole drum kit
    pub kind: ChannelKind,
}

fn sanitize(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
    let s = s.trim().replace(' ', "_").to_lowercase();
    if s.is_empty() { "preset".into() } else { s }
}

impl Storage {
    pub fn real() -> Self {
        Self { root: Some(data_dir()) }
    }
    pub fn disabled() -> Self {
        Self { root: None }
    }
    /// Real storage is also the signal to use real hardware (MIDI).
    pub fn is_real(&self) -> bool {
        self.root.is_some()
    }
    #[cfg(test)]
    pub fn at(dir: PathBuf) -> Self {
        Self { root: Some(dir) }
    }

    fn path(&self, rel: &str) -> Option<PathBuf> {
        self.root.as_ref().map(|r| r.join(rel))
    }

    fn write(&self, rel: &str, data: &str) -> Result<PathBuf, String> {
        let p = self.path(rel).ok_or("storage disabled")?;
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        // write-then-rename so a crash mid-write never corrupts the old file
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
        Ok(p)
    }

    // ------------------------------------------------------------ settings
    pub fn load_settings(&self) -> Settings {
        self.path("settings.json")
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_settings(&self, s: &Settings) {
        if let Ok(json) = serde_json::to_string_pretty(s) {
            let _ = self.write("settings.json", &json);
        }
    }

    // ------------------------------------------------------------ autosave
    pub fn autosave_path(&self) -> Option<PathBuf> {
        self.path("autosave.s8")
    }

    pub fn write_autosave(&self, p: &Project) -> Result<(), String> {
        let json = serde_json::to_string(p).map_err(|e| e.to_string())?;
        self.write("autosave.s8", &json).map(|_| ())
    }

    pub fn read_autosave(&self) -> Option<Project> {
        let s = std::fs::read_to_string(self.autosave_path()?).ok()?;
        serde_json::from_str(&s).ok()
    }

    pub fn clear_autosave(&self) {
        if let Some(p) = self.autosave_path() {
            let _ = std::fs::remove_file(p);
        }
    }

    // ------------------------------------------------------------ presets
    pub fn load_presets(&self) -> Vec<UserPreset> {
        let Some(dir) = self.path("presets") else { return vec![] };
        let mut v: Vec<UserPreset> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| std::fs::read_to_string(e.path()).ok())
            .filter_map(|s| serde_json::from_str(&s).ok())
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    pub fn save_preset(&self, p: &UserPreset) -> Result<PathBuf, String> {
        let json = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
        self.write(&format!("presets/{}.json", sanitize(&p.name)), &json)
    }

    pub fn delete_preset(&self, name: &str) {
        if let Some(p) = self.path(&format!("presets/{}.json", sanitize(name))) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Push a file to the front of the recent list (no duplicates, max 8).
pub fn push_recent(list: &mut Vec<PathBuf>, path: &Path) {
    list.retain(|p| p != path);
    list.insert(0, path.to_path_buf());
    list.truncate(8);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets;

    fn tmp() -> Storage {
        let d = std::env::temp_dir().join(format!("super8_storage_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Storage::at(d)
    }

    #[test]
    fn presets_roundtrip() {
        let s = tmp();
        let p = UserPreset { name: "MY LEAD!".into(), kind: ChannelKind::Synth(presets::preset("PULSE LEAD")) };
        s.save_preset(&p).unwrap();
        assert_eq!(s.load_presets(), vec![p.clone()]);
        s.delete_preset(&p.name);
        assert!(s.load_presets().is_empty());
    }

    #[test]
    fn autosave_roundtrip() {
        let s = tmp();
        let p = presets::demo_project();
        s.write_autosave(&p).unwrap();
        assert!(s.read_autosave().unwrap() == p);
        s.clear_autosave();
        assert!(s.read_autosave().is_none());
    }

    #[test]
    fn recent_list() {
        let mut v = vec![];
        for i in 0..10 {
            push_recent(&mut v, Path::new(&format!("/x/{i}.s8")));
        }
        push_recent(&mut v, Path::new("/x/5.s8"));
        assert_eq!(v.len(), 8);
        assert_eq!(v[0], PathBuf::from("/x/5.s8"));
    }

    #[test]
    fn disabled_storage_is_inert() {
        let s = Storage::disabled();
        assert!(s.write_autosave(&presets::demo_project()).is_err());
        assert!(s.load_presets().is_empty());
    }
}
