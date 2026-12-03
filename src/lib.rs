//! SUPER8 — a tiny retro DAW for NES / SNES style music.
//!
//! The app lives in this library so it can be started two ways: by the desktop
//! binary (`main.rs` -> [`desktop_main`]) and on Android, where the system loads
//! `libsuper8daw.so` and calls [`android_main`].
#![allow(dead_code)]

mod audio;
mod b64;
mod chip;
#[cfg(test)]
mod demos;
mod engine;
mod export;
mod input;
mod midi_file;
#[cfg_attr(target_os = "android", path = "midi_in_stub.rs")]
mod midi_in;
pub mod platform;
mod presets;
mod sample_import;
mod project;
mod storage;
mod ui;

pub const APP_ID: &str = "io.github.super8daw.Super8";

/// `super8daw --check`: test audio + MIDI without opening a window.
fn self_check() {
    println!("SUPER8 {}", env!("CARGO_PKG_VERSION"));
    let t = std::time::Instant::now();
    let b = chip::samples::bank();
    println!("sample bank: {} KB of BRR in {:?}", b.total_brr_bytes() / 1024, t.elapsed());
    let audio = audio::Audio::start(std::sync::Arc::new(presets::demo_project()));
    match &audio.error {
        None => println!("audio: OK ({} Hz)", audio.sample_rate),
        Some(e) => println!("audio: FAILED ({e})"),
    }
    let hub = input::InputHub::new(None);
    let mut midi = midi_in::MidiDevices::new(hub.sender());
    midi.poll(&[], std::time::Duration::ZERO);
    match &midi.error {
        Some(e) => println!("midi: {e}"),
        None => {
            println!("midi: {} input port(s)", midi.available.len());
            for p in &midi.available {
                println!("  - {}{}", p.name, if midi.is_connected(&p.name) { "  [connected]" } else { "" });
            }
        }
    }
    println!("data folder: {}", storage::data_dir().display());
}

#[cfg(not(target_os = "android"))]
pub fn desktop_main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--check") {
        self_check();
        return Ok(());
    }
    if args.iter().any(|a| a == "--version") {
        println!("super8daw {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    // a project to open (e.g. double-clicked in the file manager)
    let open = args.into_iter().find(|a| !a.starts_with("--")).map(std::path::PathBuf::from);
    // Build the sample bank (BRR/DPCM encoding) before the window opens.
    let _ = chip::samples::bank();
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("SUPER8 - retro chip DAW")
        // must match the .desktop file name so the desktop shows the right icon
        .with_app_id(APP_ID)
        .with_inner_size([1360.0, 820.0])
        .with_min_inner_size([900.0, 560.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon_256.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native("super8daw", options, Box::new(move |cc| {
        let mut app = ui::App::new(cc);
        if let Some(p) = open {
            app.open_from_cli(p);
        }
        Ok(Box::new(app))
    }))
}

/// Entry point on Android (called by the NativeActivity glue).
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("super8"));
    std::panic::set_hook(Box::new(|info| {
        log::error!("PANIC: {info}");
    }));
    platform::android::init(&app);
    let _ = chip::samples::bank();
    let options = eframe::NativeOptions { android_app: Some(app), ..Default::default() };
    let res = eframe::run_native("super8daw", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc)))));
    if let Err(e) = res {
        log::error!("eframe stopped: {e}");
    }
    // The event loop can't be created twice in one process: when the activity
    // goes away, end the process so the next launch starts fresh.
    std::process::exit(0);
}
