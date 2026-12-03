//! Everything that differs between desktop and Android: file pickers, reading
//! and writing the files they return, the soft keyboard and app lifecycle.
//!
//! File pickers are asynchronous on Android (the system picker is another
//! activity), so both platforms use the same model: `pick_open`/`pick_save`
//! start a request with an id, and `take_results` hands back finished ones.
//! On desktop the (blocking) rfd dialog runs immediately and its result is
//! queued for the next frame.
//!
//! Paths returned by the pickers may be Android `content://` URIs. Always use
//! [`local_copy`], [`write_file`] and [`display_name`] on them, not `std::fs`.

#[cfg(target_os = "android")]
pub mod android;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// True on phones/tablets: touch-first layout, no hover, no hardware keys.
/// `SUPER8_MOBILE=1` turns the mobile UI on for desktop testing.
pub fn mobile() -> bool {
    static M: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *M.get_or_init(|| cfg!(target_os = "android") || std::env::var_os("SUPER8_MOBILE").is_some_and(|v| v != "0"))
}

#[derive(Clone, Copy, Debug)]
pub struct Filter {
    pub name: &'static str,
    pub exts: &'static [&'static str],
    pub mime: &'static str,
}

pub const PROJECT: Filter = Filter { name: "SUPER8 project", exts: &["s8", "json"], mime: "application/octet-stream" };
pub const WAV: Filter = Filter { name: "WAV audio", exts: &["wav", "wave"], mime: "audio/x-wav" };
pub const MIDI: Filter = Filter { name: "MIDI file", exts: &["mid", "midi", "smf"], mime: "audio/midi" };
pub const MP3: Filter = Filter { name: "MP3 audio", exts: &["mp3"], mime: "audio/mpeg" };
pub const OGG: Filter = Filter { name: "OGG Vorbis audio", exts: &["ogg"], mime: "audio/ogg" };

static RESULTS: Mutex<Vec<(u32, Option<PathBuf>)>> = Mutex::new(Vec::new());
static WAKER: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

/// Lets finished picker requests wake the UI.
pub fn set_waker(ctx: &eframe::egui::Context) {
    *WAKER.lock().unwrap() = Some(ctx.clone());
}

pub(crate) fn push_result(id: u32, path: Option<PathBuf>) {
    RESULTS.lock().unwrap().push((id, path));
    if let Some(ctx) = WAKER.lock().unwrap().as_ref() {
        ctx.request_repaint();
    }
}

/// Finished picker requests: (request id, chosen path or None if cancelled).
pub fn take_results() -> Vec<(u32, Option<PathBuf>)> {
    std::mem::take(&mut *RESULTS.lock().unwrap())
}

/// Ask the user for a file to open.
pub fn pick_open(id: u32, filter: &Filter) {
    #[cfg(target_os = "android")]
    android::pick_open(id, filter);
    #[cfg(not(target_os = "android"))]
    push_result(id, rfd::FileDialog::new().add_filter(filter.name, filter.exts).pick_file());
}

/// Ask the user where to save a file.
pub fn pick_save(id: u32, filter: &Filter, suggested_name: &str) {
    #[cfg(target_os = "android")]
    android::pick_save(id, filter, suggested_name);
    #[cfg(not(target_os = "android"))]
    {
        let p = rfd::FileDialog::new().add_filter(filter.name, filter.exts).set_file_name(suggested_name).save_file();
        let p = p.map(|mut p| {
            if p.extension().is_none() {
                if let Some(e) = filter.exts.first() {
                    p.set_extension(e);
                }
            }
            p
        });
        push_result(id, p);
    }
}

pub fn is_uri(path: &Path) -> bool {
    path.to_string_lossy().starts_with("content://")
}

/// A real file with the contents of `path` (copies Android URIs into the cache).
pub fn local_copy(path: &Path) -> Result<PathBuf, String> {
    if !is_uri(path) {
        return Ok(path.to_path_buf());
    }
    #[cfg(target_os = "android")]
    return android::copy_uri_to_cache(path, &display_name(path));
    #[cfg(not(target_os = "android"))]
    Err("content URIs only work on Android".into())
}

pub fn read_file(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(local_copy(path)?).map_err(|e| e.to_string())
}

pub fn write_file(path: &Path, data: &[u8]) -> Result<(), String> {
    if !is_uri(path) {
        return std::fs::write(path, data).map_err(|e| e.to_string());
    }
    let tmp = temp_dir().join("super8_write.tmp");
    std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
    let r = copy_file_to(&tmp, path);
    let _ = std::fs::remove_file(&tmp);
    r
}

/// Copy a local file to `dst` (a path or an Android URI).
pub fn copy_file_to(src: &Path, dst: &Path) -> Result<(), String> {
    if !is_uri(dst) {
        return std::fs::copy(src, dst).map(|_| ()).map_err(|e| e.to_string());
    }
    #[cfg(target_os = "android")]
    return android::copy_file_to_uri(src, dst);
    #[cfg(not(target_os = "android"))]
    Err("content URIs only work on Android".into())
}

/// The file name to show the user ("song.s8"), also for Android URIs.
pub fn display_name(path: &Path) -> String {
    if is_uri(path) {
        #[cfg(target_os = "android")]
        if let Some(n) = android::display_name(path) {
            return n;
        }
        // content://.../document/primary%3AMusic%2Fsong.s8 -> song.s8
        let s = path.to_string_lossy();
        let last = s.rsplit(['/', ':']).next().unwrap_or(&s);
        return last.replace("%2F", "/").replace("%3A", ":").rsplit(['/', ':']).next().unwrap_or(last).to_string();
    }
    path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

/// File name without extension, for naming imports.
pub fn display_stem(path: &Path) -> String {
    let n = display_name(path);
    match n.rfind('.') {
        Some(i) if i > 0 => n[..i].to_string(),
        _ => n,
    }
}

pub fn display_ext(path: &Path) -> String {
    let n = display_name(path);
    n.rfind('.').map(|i| n[i + 1..].to_lowercase()).unwrap_or_default()
}

/// Scratch folder for temporary files (exports before they're copied out).
pub fn temp_dir() -> PathBuf {
    let d = std::env::temp_dir();
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Show/hide the on-screen keyboard (no-op on desktop).
pub fn set_keyboard_visible(_visible: bool) {
    #[cfg(target_os = "android")]
    android::set_keyboard_visible(_visible);
}

/// Keep the phone screen awake (while playing).
pub fn set_keep_screen_on(_on: bool) {
    #[cfg(target_os = "android")]
    android::set_keep_screen_on(_on);
}

/// The app is in the background: the audio thread stays silent (and the song
/// doesn't advance) until it comes back.
pub fn audio_paused() -> bool {
    #[cfg(target_os = "android")]
    return android::PAUSED.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(target_os = "android"))]
    false
}

/// Close the app (Android: finish the activity). Returns false if the caller
/// should close the window itself.
pub fn quit() -> bool {
    #[cfg(target_os = "android")]
    {
        android::finish();
        return true;
    }
    #[cfg(not(target_os = "android"))]
    false
}
