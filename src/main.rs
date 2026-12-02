//! SUPER8 — a tiny retro DAW for NES / SNES style music.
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
mod midi_in;
mod presets;
mod sample_import;
mod project;
mod storage;
mod ui;

fn main() -> eframe::Result {
    // Build the sample bank (BRR/DPCM encoding) before the window opens.
    let _ = chip::samples::bank();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("SUPER8 - retro chip DAW")
            .with_inner_size([1360.0, 820.0])
            .with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native("super8daw", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc)))))
}
