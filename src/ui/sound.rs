//! SOUND view: edit the selected channel's instrument or drum kit.

use super::theme::*;
use super::App;
use crate::chip::samples::SampleId;
use crate::project::{resolve_brr, UserSample};
use crate::chip::snes;
use crate::engine::Cmd;
use crate::presets;
use crate::project::*;
use crate::storage::UserPreset;
use eframe::egui::{self, pos2, vec2, Align2, Color32, PointerButton, Rect, RichText, Sense, Stroke};

#[derive(Default)]
pub struct State {
    pub sel_pad: usize,
    kb_held: Option<u8>,
    /// name being typed for "save as preset"
    saving: Option<String>,
}

/// What the source editor wants the app to do with user samples.
pub enum SampleAction {
    /// import a WAV into the instrument being edited (pad, layer for drum kits)
    Import(Option<(usize, usize)>),
    Delete(u32),
    SetRoot(u32, u8),
}

/// Shared context for the instrument editors.
pub struct EditCtx<'a> {
    pub samples: &'a [UserSample],
    pub action: Option<SampleAction>,
    /// which drum pad layer is being drawn (None for synth channels)
    pub layer: Option<(usize, usize)>,
}

enum PresetAction {
    Save(String),
    Delete(String),
}

fn card<R>(ui: &mut egui::Ui, title: &str, color: Color32, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let out = egui::Frame::new()
        .fill(DEEP)
        .stroke(Stroke::new(1.0, DARK_BLUE))
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.set_width(width);
                header(ui, title, color);
                ui.add_space(2.0);
                add(ui)
            })
            .inner
        });
    // the tutorial highlights cards by their title
    super::mark(ui, title, out.response.rect);
    out.inner
}

fn row_label(ui: &mut egui::Ui, text: &str) {
    ui.add_sized([62.0, 14.0], egui::Label::new(RichText::new(text).color(LAVENDER)));
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let chan_id = app.sel_chan;
    if app.project.channel(chan_id).is_none() {
        ui.label("NO CHANNEL SELECTED");
        return;
    }
    let mut cmds: Vec<Cmd> = vec![];
    let mut preset_action: Option<PresetAction> = None;
    let samples = app.project.samples.clone();
    let mut ectx = EditCtx { samples: &samples, action: None, layer: None };
    egui::ScrollArea::vertical().id_salt("sound").show(ui, |ui| {
        let sizes = app.sizes;
        let sel_pad = &mut app.snd.sel_pad;
        let saving = &mut app.snd.saving;
        let user = &app.user_presets;
        let ch = app.project.channel_mut(chan_id).unwrap();
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(10.0, ui.spacing().interact_size.y), Sense::hover());
            ui.painter().rect_filled(r, 0.0, pico(ch.color));
            let mut name = ch.name.clone();
            if ui.add(egui::TextEdit::singleline(&mut name).desired_width(160.0)).changed() {
                ch.name = name.to_uppercase();
            }
            ui.separator();
            match &mut ch.kind {
                ChannelKind::Synth(inst) => {
                    ui.label(RichText::new("LOAD PRESET").color(LAVENDER));
                    preset_menu(ui, inst, user, &mut preset_action);
                }
                ChannelKind::Drums(kit) => {
                    ui.label(RichText::new("LOAD KIT").color(LAVENDER));
                    let r = egui::ComboBox::from_id_salt("kitpreset").selected_text("CHOOSE...").width(140.0).show_ui(ui, |ui| {
                        for (name, k) in presets::kit_presets() {
                            if ui.selectable_label(false, name).clicked() {
                                *kit = k;
                                *sel_pad = 0;
                            }
                        }
                        let mine: Vec<&UserPreset> = user.iter().filter(|p| matches!(p.kind, ChannelKind::Drums(_))).collect();
                        if !mine.is_empty() {
                            ui.label(RichText::new("MY KITS").color(YELLOW));
                            for p in mine {
                                let r = ui.selectable_label(false, format!("  {}", p.name));
                                if r.clicked() {
                                    if let ChannelKind::Drums(k) = &p.kind {
                                        *kit = k.clone();
                                        *sel_pad = 0;
                                    }
                                }
                                r.context_menu(|ui| {
                                    if ui.button(RichText::new("DELETE PRESET").color(RED)).clicked() {
                                        preset_action = Some(PresetAction::Delete(p.name.clone()));
                                        ui.close();
                                    }
                                });
                            }
                        }
                    });
                    super::mark(ui, "snd_preset", r.response.rect);
                }
            }
            ui.separator();
            match saving {
                None => {
                    let r = ui.button(RichText::new("SAVE AS PRESET").color(YELLOW)).on_hover_text("ADD THIS SOUND TO 'MY SOUNDS' SO YOU CAN USE IT IN ANY PROJECT");
                    super::mark(ui, "snd_save_preset", r.rect);
                    if r.clicked() {
                        *saving = Some(ch.name.clone());
                    }
                }
                Some(name) => {
                    ui.label(RichText::new("NAME").color(LAVENDER));
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(140.0));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if chip_button(ui, true, GREEN, "SAVE").clicked() || enter {
                        let n = name.trim().to_uppercase();
                        if !n.is_empty() {
                            preset_action = Some(PresetAction::Save(n));
                        }
                        *saving = None;
                    } else if ui.button("CANCEL").clicked() {
                        *saving = None;
                    } else {
                        r.request_focus();
                    }
                }
            }
        });
        ui.add_space(4.0);
        match &mut ch.kind {
            ChannelKind::Synth(inst) => {
                instrument_editor(ui, inst, false, &sizes, &mut ectx);
            }
            ChannelKind::Drums(kit) => {
                drum_editor(ui, kit, sel_pad, chan_id, &mut cmds, &sizes, &mut ectx);
            }
        }
        ui.add_space(8.0);
        // audition keyboard
        let is_drums = ch.is_drums();
        if !is_drums {
            keyboard(ui, app.kb_octave, chan_id, &mut app.snd.kb_held, &mut cmds);
        }
    });
    match ectx.action.take() {
        Some(SampleAction::Import(layer)) => app.begin_sample_import(chan_id, layer, None),
        Some(SampleAction::Delete(id)) => {
            let name = app.project.sample_name(SampleId::User(id));
            app.project.delete_sample(id);
            app.set_status(format!("DELETED SAMPLE '{name}'"));
        }
        Some(SampleAction::SetRoot(id, key)) => {
            if let Some(s) = app.project.samples.iter_mut().find(|s| s.id == id) {
                *s = s.with_root(key);
            }
        }
        None => {}
    }
    match preset_action {
        Some(PresetAction::Save(name)) => {
            if let Some(ch) = app.project.channel(chan_id) {
                let p = UserPreset { name: name.clone(), kind: ch.kind.clone() };
                match app.storage.save_preset(&p) {
                    Ok(_) => {
                        app.user_presets = app.storage.load_presets();
                        app.set_status(format!("SAVED PRESET '{name}' - FIND IT UNDER 'MY SOUNDS'"));
                    }
                    Err(e) => app.set_status(format!("COULD NOT SAVE PRESET: {e}")),
                }
            }
        }
        Some(PresetAction::Delete(name)) => {
            app.storage.delete_preset(&name);
            app.user_presets = app.storage.load_presets();
            app.set_status(format!("DELETED PRESET '{name}'"));
        }
        None => {}
    }
    for c in cmds {
        app.audio.send(c);
    }
}

fn preset_menu(ui: &mut egui::Ui, inst: &mut Instrument, user: &[UserPreset], action: &mut Option<PresetAction>) {
    let r = egui::ComboBox::from_id_salt("preset").selected_text("CHOOSE...").width(150.0).height(500.0).show_ui(ui, |ui| {
        let mut cat = "";
        for p in presets::synth_presets() {
            if p.category != cat {
                cat = p.category;
                ui.label(RichText::new(cat).color(if cat == "NES" { RED } else { BLUE }));
            }
            if ui.selectable_label(false, format!("  {}", p.name)).clicked() {
                *inst = p.inst;
            }
        }
        let mine: Vec<&UserPreset> = user.iter().filter(|p| matches!(p.kind, ChannelKind::Synth(_))).collect();
        if !mine.is_empty() {
            ui.label(RichText::new("MY SOUNDS").color(YELLOW));
            for p in mine {
                let r = ui.selectable_label(false, format!("  {}", p.name)).on_hover_text("RIGHT CLICK TO DELETE");
                if r.clicked() {
                    if let ChannelKind::Synth(i) = &p.kind {
                        *inst = i.clone();
                    }
                }
                r.context_menu(|ui| {
                    if ui.button(RichText::new("DELETE PRESET").color(RED)).clicked() {
                        *action = Some(PresetAction::Delete(p.name.clone()));
                        ui.close();
                    }
                });
            }
        }
    });
    super::mark(ui, "snd_preset", r.response.rect);
}

pub fn instrument_editor(ui: &mut egui::Ui, inst: &mut Instrument, drum_layer: bool, sizes: &Sizes, ectx: &mut EditCtx) {
    let w = 250.0;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        card(ui, "SOURCE", if inst.source.is_nes() { RED } else { BLUE }, w, |ui| source_editor(ui, inst, sizes, ectx));
        card(ui, "VOLUME ENVELOPE", GREEN, w, |ui| envelope_editor(ui, inst));
        card(ui, "PITCH", ORANGE, w, |ui| pitch_editor(ui, inst, drum_layer));
        if !drum_layer {
            card(ui, "ARPEGGIATOR", PINK, w, |ui| arp_editor(ui, &mut inst.arp));
        }
    });
}

fn source_editor(ui: &mut egui::Ui, inst: &mut Instrument, sizes: &Sizes, ectx: &mut EditCtx) {
    ui.label(RichText::new("NINTENDO 2A03 (NES)").color(RED));
    ui.horizontal_wrapped(|ui| {
        let s = inst.source;
        if chip_button(ui, matches!(s, Source::NesPulse { .. }), RED, "PULSE").clicked() && !matches!(s, Source::NesPulse { .. }) {
            inst.source = Source::NesPulse { duty: 2 };
        }
        if chip_button(ui, matches!(s, Source::NesTriangle), RED, "TRIANGLE").clicked() {
            inst.source = Source::NesTriangle;
        }
        if chip_button(ui, matches!(s, Source::NesNoise { .. }), RED, "NOISE").clicked() && !matches!(s, Source::NesNoise { .. }) {
            inst.source = Source::NesNoise { short: false };
        }
        if chip_button(ui, matches!(s, Source::NesDpcm { .. }), RED, "DPCM").clicked() && !matches!(s, Source::NesDpcm { .. }) {
            inst.source = Source::NesDpcm { sample: SampleId::Kick };
        }
    });
    ui.label(RichText::new("SONY S-DSP (SNES)").color(BLUE));
    ui.horizontal(|ui| {
        if chip_button(ui, matches!(inst.source, Source::Snes { .. }), BLUE, "BRR SAMPLE").clicked() && !matches!(inst.source, Source::Snes { .. }) {
            inst.source = Source::Snes { sample: SampleId::Square };
        }
    });
    ui.separator();
    match &mut inst.source {
        Source::NesPulse { duty } => {
            ui.label(RichText::new("DUTY CYCLE").color(LAVENDER));
            ui.horizontal(|ui| {
                for d in 0..4u8 {
                    if duty_button(ui, *duty == d, d).clicked() {
                        *duty = d;
                    }
                }
            });
            ui.horizontal(|ui| {
                row_label(ui, "THEN DUTY");
                for d in 0..4u8 {
                    if chip_button(ui, inst.duty_frames > 0 && inst.duty2 == d, PINK, ["12", "25", "50", "75"][d as usize]).clicked() {
                        inst.duty2 = d;
                        if inst.duty_frames == 0 {
                            inst.duty_frames = 4;
                        }
                    }
                }
            });
            ui.horizontal(|ui| {
                row_label(ui, "AFTER");
                ui.add(egui::Slider::new(&mut inst.duty_frames, 0..=30).suffix(" FR"))
                    .on_hover_text("SWITCH DUTY AFTER N FRAMES (0 = OFF). CLASSIC 'WAH' ATTACK.");
            });
        }
        Source::NesTriangle => {
            ui.label(RichText::new("THE TRIANGLE HAS NO VOLUME\nCONTROL ON A REAL NES: IT\nCAN ONLY START AND STOP.\nGREAT FOR BASS + KICKS.").color(PEACH));
        }
        Source::NesNoise { short } => {
            ui.horizontal(|ui| {
                if chip_button(ui, !*short, RED, "HISS (32K)").clicked() {
                    *short = false;
                }
                if chip_button(ui, *short, RED, "METAL (93)").clicked() {
                    *short = true;
                }
            });
            ui.label(RichText::new("16 PITCHES: NOTES C3..D#4\n(LOW -> HIGH)").color(PEACH));
        }
        Source::NesDpcm { sample } => {
            ui.label(RichText::new("1-BIT DELTA SAMPLE").color(LAVENDER));
            sample_grid(ui, sample, &SampleId::DRUMS, RED);
            ui.label(RichText::new("C4 = FULL RATE, LOWER = SLOWER").color(PEACH));
        }
        Source::Snes { sample } => {
            ui.label(RichText::new("TONES").color(LAVENDER));
            sample_grid(ui, sample, &SampleId::TONAL, BLUE);
            ui.label(RichText::new("DRUMS").color(LAVENDER));
            sample_grid(ui, sample, &SampleId::DRUMS, BLUE);
            let my_label = ui.label(RichText::new("MY SAMPLES").color(YELLOW));
            super::mark(ui, "snd_my_samples", my_label.rect);
            let my = ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                for us in ectx.samples {
                    let id = SampleId::User(us.id);
                    let r = chip_button(ui, *sample == id, YELLOW, &us.name).on_hover_text(format!(
                        "{} KHZ, ROOT {}, {} BYTES. RIGHT CLICK FOR OPTIONS",
                        us.rate / 1000,
                        note_name(us.root_key),
                        us.data.brr_bytes
                    ));
                    if r.clicked() {
                        *sample = id;
                    }
                    r.context_menu(|ui| {
                        ui.horizontal(|ui| {
                            ui.label("ROOT NOTE");
                            let mut k = us.root_key;
                            if ui.add(egui::DragValue::new(&mut k).range(12..=108).custom_formatter(|v, _| note_name(v as u8))).changed() {
                                ectx.action = Some(SampleAction::SetRoot(us.id, k));
                            }
                        });
                        if ui.button(RichText::new("DELETE SAMPLE").color(RED)).clicked() {
                            ectx.action = Some(SampleAction::Delete(us.id));
                            ui.close();
                        }
                    });
                }
                if ui.button(RichText::new("+ IMPORT WAV...").color(GREEN)).on_hover_text("TURN ANY WAV INTO A REAL SNES (BRR) SAMPLE. YOU CAN ALSO DROP A WAV ON THE WINDOW").clicked() {
                    ectx.action = Some(SampleAction::Import(ectx.layer));
                }
            });
            super::mark(ui, "snd_my_samples", my.response.rect);
            let s = resolve_brr(*sample, ectx.samples);
            waveform(ui, &s.pcm, s.loop_start);
            let total: usize = ectx.samples.iter().map(|s| s.data.brr_bytes).sum();
            ui.label(RichText::new(format!("{} BYTES BRR{}", s.brr_bytes, if s.loop_start.is_some() { "  LOOPED" } else { "" })).color(LAVENDER));
            if total > 0 {
                let kb = total as f32 / 1024.0;
                ui.label(RichText::new(format!("MY SAMPLES: {kb:.0} KB  (REAL SNES: 64 KB)")).color(if kb > 64.0 { ORANGE } else { DARK_GREY }));
            }
        }
    }
    let _ = sizes;
}

fn duty_button(ui: &mut egui::Ui, selected: bool, duty: u8) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(52.0, 30.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(r, 0.0, if selected { RED } else if resp.hovered() { TRUE_BLUE } else { DARK_BLUE });
    let fg = if selected { BLACK } else { WHITE };
    let pct = [0.125, 0.25, 0.5, 0.75][duty as usize];
    let wave = Rect::from_min_max(pos2(r.left() + 4.0, r.top() + 4.0), pos2(r.right() - 4.0, r.top() + 16.0));
    let mut pts = vec![];
    for cyc in 0..2 {
        let cw = wave.width() / 2.0;
        let x0 = wave.left() + cyc as f32 * cw;
        pts.push(pos2(x0, wave.bottom()));
        pts.push(pos2(x0, wave.top()));
        pts.push(pos2(x0 + cw * pct, wave.top()));
        pts.push(pos2(x0 + cw * pct, wave.bottom()));
        pts.push(pos2(x0 + cw, wave.bottom()));
    }
    p.add(egui::Shape::line(pts, Stroke::new(1.0, fg)));
    let font = ui.style().text_styles[&egui::TextStyle::Body].clone();
    p.text(pos2(r.center().x, r.bottom() - 6.0), Align2::CENTER_CENTER, ["12.5%", "25%", "50%", "75%"][duty as usize], font, fg);
    resp
}

fn sample_grid(ui: &mut egui::Ui, sel: &mut SampleId, ids: &[SampleId], color: Color32) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
        for &id in ids {
            if chip_button(ui, *sel == id, color, id.name()).clicked() {
                *sel = id;
            }
        }
    });
}

fn waveform(ui: &mut egui::Ui, pcm: &[i16], loop_start: Option<usize>) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 0.0, BLACK);
    let n = pcm.len().min(4096);
    if n == 0 {
        return;
    }
    let mut pts = Vec::with_capacity(r.width() as usize);
    for i in 0..r.width() as usize {
        let idx = i * n / r.width() as usize;
        let v = pcm[idx] as f32 / 32768.0;
        pts.push(pos2(r.left() + i as f32, r.center().y - v * r.height() * 0.45));
    }
    p.add(egui::Shape::line(pts, Stroke::new(1.0, GREEN)));
    if let Some(ls) = loop_start {
        if ls < n {
            let x = r.left() + ls as f32 / n as f32 * r.width();
            p.line_segment([pos2(x, r.top()), pos2(x, r.bottom())], Stroke::new(1.0, YELLOW));
        }
    }
}

fn envelope_editor(ui: &mut egui::Ui, inst: &mut Instrument) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 0.0, BLACK);
    let total_ms = 1500.0;
    let hold_ms = 700.0;
    match inst.source {
        Source::Snes { .. } => {
            let pts = snes::simulate_adsr(inst.adsr, hold_ms, total_ms, r.width() as usize);
            let line: Vec<_> = pts.iter().enumerate().map(|(i, v)| pos2(r.left() + i as f32, r.bottom() - 2.0 - v * (r.height() - 4.0))).collect();
            p.add(egui::Shape::line(line, Stroke::new(1.0, GREEN)));
        }
        _ => {
            // 60 Hz frames, 16 volume steps: exactly what the NES driver will output
            let e = inst.env;
            let frames = (total_ms / 1000.0 * 60.0) as usize;
            let mut level;
            let mut rel_from = 0.0;
            let mut pts = vec![];
            for fr in 0..frames {
                let ms = fr as f32 * 1000.0 / 60.0;
                if ms < hold_ms {
                    level = if e.attack_ms > 0.0 && ms < e.attack_ms {
                        ms / e.attack_ms
                    } else {
                        let td = ms - e.attack_ms;
                        if e.decay_ms <= 0.0 { e.sustain } else if td < e.decay_ms { 1.0 - (1.0 - e.sustain) * td / e.decay_ms } else { e.sustain }
                    };
                    rel_from = level;
                } else {
                    let rms = ms - hold_ms;
                    level = if e.release_ms <= 0.0 { 0.0 } else { (rel_from * (1.0 - rms / e.release_ms)).max(0.0) };
                }
                let q = if matches!(inst.source, Source::NesTriangle) { if level > 0.0 { 1.0 } else { 0.0 } } else { (level * inst.volume * 15.0).round() / 15.0 };
                let x0 = r.left() + fr as f32 / frames as f32 * r.width();
                let x1 = r.left() + (fr + 1) as f32 / frames as f32 * r.width();
                let y = r.bottom() - 2.0 - q * (r.height() - 4.0);
                pts.push(pos2(x0, y));
                pts.push(pos2(x1, y));
            }
            p.add(egui::Shape::line(pts, Stroke::new(1.0, GREEN)));
        }
    }
    let kx = r.left() + hold_ms / total_ms * r.width();
    p.line_segment([pos2(kx, r.top()), pos2(kx, r.bottom())], Stroke::new(1.0, DARK_GREY));
    let f = ui.style().text_styles[&egui::TextStyle::Body].clone();
    p.text(pos2(kx + 2.0, r.top() + 5.0), Align2::LEFT_CENTER, "KEY UP", f, DARK_GREY);

    match inst.source {
        Source::Snes { .. } => {
            let a = &mut inst.adsr;
            ui.horizontal(|ui| {
                row_label(ui, "ATTACK");
                ui.add(egui::Slider::new(&mut a.attack, 0..=15).show_value(false));
                ui.label(format!("{:.0}MS", a.attack_ms()));
            });
            ui.horizontal(|ui| {
                row_label(ui, "DECAY");
                ui.add(egui::Slider::new(&mut a.decay, 0..=7).show_value(false));
                ui.label(format!("{:.0}MS", a.decay_ms()));
            });
            ui.horizontal(|ui| {
                row_label(ui, "SUSTAIN");
                ui.add(egui::Slider::new(&mut a.sustain_level, 0..=7).show_value(false));
                ui.label(format!("{}/8", a.sustain_level + 1));
            });
            ui.horizontal(|ui| {
                row_label(ui, "SUS FADE");
                ui.add(egui::Slider::new(&mut a.sustain_rate, 0..=31).show_value(false));
                ui.label(match a.sustain_ms() {
                    None => "HOLD".to_string(),
                    Some(ms) => format!("{:.1}S", ms / 1000.0),
                });
            });
            ui.horizontal(|ui| {
                row_label(ui, "RELEASE");
                let mut inv = 31 - a.release;
                if ui.add(egui::Slider::new(&mut inv, 0..=30).show_value(false)).changed() {
                    a.release = 31 - inv;
                }
                ui.label(format!("{:.0}MS", a.release_ms()));
            });
            ui.label(RichText::new("HARDWARE ADSR: REAL S-DSP RATE TABLE").color(DARK_GREY));
        }
        _ => {
            let e = &mut inst.env;
            ui.horizontal(|ui| {
                row_label(ui, "ATTACK");
                ui.add(egui::Slider::new(&mut e.attack_ms, 0.0..=2000.0).logarithmic(true).suffix("MS").fixed_decimals(0));
            });
            ui.horizontal(|ui| {
                row_label(ui, "DECAY");
                ui.add(egui::Slider::new(&mut e.decay_ms, 0.0..=3000.0).logarithmic(true).suffix("MS").fixed_decimals(0));
            });
            ui.horizontal(|ui| {
                row_label(ui, "SUSTAIN");
                ui.add(egui::Slider::new(&mut e.sustain, 0.0..=1.0).fixed_decimals(2));
            });
            ui.horizontal(|ui| {
                row_label(ui, "RELEASE");
                ui.add(egui::Slider::new(&mut e.release_ms, 0.0..=3000.0).logarithmic(true).suffix("MS").fixed_decimals(0));
            });
            ui.label(RichText::new("60HZ DRIVER, 4-BIT VOLUME STEPS").color(DARK_GREY));
        }
    }
    ui.horizontal(|ui| {
        row_label(ui, "VOLUME");
        ui.add(egui::Slider::new(&mut inst.volume, 0.0..=1.0).fixed_decimals(2));
    });
}

fn pitch_editor(ui: &mut egui::Ui, inst: &mut Instrument, drum_layer: bool) {
    if !drum_layer {
        ui.horizontal(|ui| {
            row_label(ui, "TRANSPOSE");
            ui.add(egui::Slider::new(&mut inst.transpose, -24..=24).suffix(" ST"));
        });
    }
    ui.horizontal(|ui| {
        row_label(ui, "FINE");
        ui.add(egui::Slider::new(&mut inst.fine, -100.0..=100.0).suffix(" CT").fixed_decimals(0));
    });
    ui.label(RichText::new("VIBRATO").color(YELLOW));
    ui.horizontal(|ui| {
        row_label(ui, "DEPTH");
        ui.add(egui::Slider::new(&mut inst.vibrato.depth, 0.0..=2.0).suffix(" ST").fixed_decimals(2));
    });
    ui.horizontal(|ui| {
        row_label(ui, "SPEED");
        ui.add(egui::Slider::new(&mut inst.vibrato.rate_hz, 0.5..=15.0).suffix(" HZ").fixed_decimals(1));
    });
    ui.horizontal(|ui| {
        row_label(ui, "DELAY");
        ui.add(egui::Slider::new(&mut inst.vibrato.delay_ms, 0.0..=1000.0).suffix("MS").fixed_decimals(0));
    });
    ui.label(RichText::new("PITCH SWEEP (START OFFSET)").color(YELLOW));
    ui.horizontal(|ui| {
        row_label(ui, "AMOUNT");
        ui.add(egui::Slider::new(&mut inst.sweep.semis, -48.0..=48.0).suffix(" ST").fixed_decimals(0));
    });
    ui.horizontal(|ui| {
        row_label(ui, "TIME");
        ui.add(egui::Slider::new(&mut inst.sweep.time_ms, 0.0..=1000.0).logarithmic(true).suffix("MS").fixed_decimals(0));
    });
    if !drum_layer {
        ui.label(RichText::new("GLIDE / MONO").color(YELLOW));
        ui.horizontal(|ui| {
            row_label(ui, "GLIDE");
            ui.add(egui::Slider::new(&mut inst.glide_ms, 0.0..=500.0).suffix("MS").fixed_decimals(0));
        });
        ui.horizontal(|ui| {
            row_label(ui, "");
            if chip_button(ui, inst.mono || inst.glide_ms > 0.0, YELLOW, "MONO (LEGATO)").clicked() {
                inst.mono = !inst.mono;
            }
        });
    }
}

fn arp_editor(ui: &mut egui::Ui, arp: &mut Arp) {
    ui.horizontal(|ui| {
        if chip_button(ui, arp.enabled, PINK, if arp.enabled { "ARP ON" } else { "ARP OFF" }).clicked() {
            arp.enabled = !arp.enabled;
        }
    });
    ui.add_enabled_ui(arp.enabled, |ui| {
        ui.label(RichText::new("CHORD").color(LAVENDER));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
            for c in Chord::ALL {
                if chip_button(ui, arp.chord == c, PINK, c.label()).clicked() {
                    arp.chord = c;
                }
            }
        });
        ui.label(RichText::new("DIRECTION").color(LAVENDER));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
            for m in ArpMode::ALL {
                if chip_button(ui, arp.mode == m, PINK, m.label()).clicked() {
                    arp.mode = m;
                }
            }
        });
        ui.label(RichText::new("SPEED").color(LAVENDER));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
            for r in ArpRate::ALL {
                if chip_button(ui, arp.rate == r, PINK, r.label()).clicked() {
                    arp.rate = r;
                }
            }
        });
        ui.horizontal(|ui| {
            row_label(ui, "OCTAVES");
            ui.add(egui::Slider::new(&mut arp.octaves, 1..=4));
        });
        ui.label(RichText::new(if arp.chord == Chord::Held {
            "DRAW CHORDS IN THE PIANO ROLL:\nTHE ARP CYCLES THROUGH THEM."
        } else {
            "EACH NOTE BECOMES A CHORD ARP."
        }).color(PEACH));
    });
}

fn drum_editor(ui: &mut egui::Ui, kit: &mut DrumKit, sel_pad: &mut usize, chan_id: u32, cmds: &mut Vec<Cmd>, sizes: &Sizes, ectx: &mut EditCtx) {
    if kit.pads.is_empty() {
        kit.pads.push(DrumPad { name: "PAD".into(), layers: vec![], volume: 1.0, pan: 0.0, choke: 0, tune: 0 });
    }
    *sel_pad = (*sel_pad).min(kit.pads.len() - 1);
    ui.horizontal(|ui| {
        ui.label(RichText::new("PADS").color(LAVENDER));
        for (i, pad) in kit.pads.iter().enumerate() {
            let r = chip_button(ui, *sel_pad == i, PINK, &pad.name);
            if r.is_pointer_button_down_on() && ui.input(|inp| inp.pointer.button_pressed(PointerButton::Primary)) {
                *sel_pad = i;
                cmds.push(Cmd::NoteOn { chan: chan_id, key: i as u8, vel: 100 });
                cmds.push(Cmd::NoteOff { chan: chan_id, key: i as u8 });
            }
        }
        if ui.button(RichText::new("+").color(GREEN)).on_hover_text("ADD PAD").clicked() && kit.pads.len() < 16 {
            let mut p = kit.pads[*sel_pad].clone();
            p.name = format!("PAD {}", kit.pads.len() + 1);
            kit.pads.push(p);
            *sel_pad = kit.pads.len() - 1;
        }
    });
    ui.add_space(4.0);
    let npads = kit.pads.len();
    let mut delete_pad = false;
    let pad = &mut kit.pads[*sel_pad];
    ui.horizontal(|ui| {
        let mut name = pad.name.clone();
        ui.label(RichText::new("NAME").color(LAVENDER));
        if ui.add(egui::TextEdit::singleline(&mut name).desired_width(100.0)).changed() {
            pad.name = name.to_uppercase();
        }
        ui.label(RichText::new("VOL").color(LAVENDER));
        ui.add(egui::Slider::new(&mut pad.volume, 0.0..=1.5).fixed_decimals(2));
        ui.label(RichText::new("PAN").color(LAVENDER));
        ui.add(egui::Slider::new(&mut pad.pan, -1.0..=1.0).fixed_decimals(2));
        ui.label(RichText::new("TUNE").color(LAVENDER));
        ui.add(egui::Slider::new(&mut pad.tune, -24..=24));
        ui.label(RichText::new("CHOKE").color(LAVENDER));
        ui.add(egui::DragValue::new(&mut pad.choke).range(0..=8)).on_hover_text("PADS WITH THE SAME NON-ZERO GROUP CUT EACH OTHER (OPEN/CLOSED HATS)");
        if npads > 1 && ui.button(RichText::new("DELETE PAD").color(RED)).clicked() {
            delete_pad = true;
        }
    });
    if delete_pad {
        kit.pads.remove(*sel_pad);
        *sel_pad = sel_pad.saturating_sub(1);
        return;
    }
    let pad = &mut kit.pads[*sel_pad];
    let mut remove: Option<usize> = None;
    for (li, layer) in pad.layers.iter_mut().enumerate() {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            header_inline(ui, &format!("LAYER {}", li + 1));
            ui.label(RichText::new("NOTE").color(LAVENDER));
            ui.add(egui::DragValue::new(&mut layer.key).range(0..=127).custom_formatter(|v, _| note_name(v as u8)));
            if ui.button(RichText::new("REMOVE LAYER").color(RED)).clicked() {
                remove = Some(li);
            }
        });
        ectx.layer = Some((*sel_pad, li));
        instrument_editor(ui, &mut layer.inst, true, sizes, ectx);
    }
    if let Some(i) = remove {
        pad.layers.remove(i);
    }
    if pad.layers.len() < 3 && ui.button(RichText::new("+ ADD LAYER").color(GREEN)).on_hover_text("STACK ANOTHER CHIP VOICE (E.G. TRIANGLE KICK + NOISE CLICK)").clicked() {
        pad.layers.push(PadLayer {
            inst: Instrument { source: Source::NesNoise { short: false }, env: Env { attack_ms: 0.0, decay_ms: 100.0, sustain: 0.0, release_ms: 10.0 }, ..Default::default() },
            key: 60,
        });
    }
}

fn header_inline(ui: &mut egui::Ui, text: &str) {
    let font = ui.style().text_styles[&egui::TextStyle::Body].clone();
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, BLACK);
    let (r, _) = ui.allocate_exact_size(vec2(galley.size().x + 12.0, ui.spacing().interact_size.y), Sense::hover());
    ui.painter().rect_filled(r, 0.0, ORANGE);
    ui.painter().galley(pos2(r.left() + 6.0, r.center().y - galley.size().y / 2.0), galley, BLACK);
}

fn keyboard(ui: &mut egui::Ui, octave: i32, chan: u32, held: &mut Option<u8>, cmds: &mut Vec<Cmd>) {
    header(ui, "AUDITION (OR USE YOUR COMPUTER KEYBOARD: Z-M, Q-P)", LAVENDER);
    let octaves = 3;
    let white_w = 22.0;
    let h = 70.0;
    let (r, resp) = ui.allocate_exact_size(vec2(white_w * 7.0 * octaves as f32, h), Sense::click_and_drag());
    super::mark(ui, "snd_keyboard", r);
    let p = ui.painter_at(r);
    let base = ((octave - 1).max(0) * 12) as u8;
    let whites = [0u8, 2, 4, 5, 7, 9, 11];
    let blacks = [(1u8, 0.65), (3, 1.75), (6, 3.65), (8, 4.7), (10, 5.75)];
    let mut key_rects: Vec<(u8, Rect, bool)> = vec![];
    for o in 0..octaves {
        for (i, &s) in whites.iter().enumerate() {
            let x = r.left() + (o * 7 + i) as f32 * white_w;
            key_rects.push((base + o as u8 * 12 + s, Rect::from_min_size(pos2(x, r.top()), vec2(white_w - 1.0, h)), false));
        }
    }
    for o in 0..octaves {
        for &(s, pos) in &blacks {
            let x = r.left() + (o as f32 * 7.0 + pos) * white_w;
            key_rects.push((base + o as u8 * 12 + s, Rect::from_min_size(pos2(x, r.top()), vec2(white_w * 0.6, h * 0.6)), true));
        }
    }
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let down = resp.is_pointer_button_down_on();
    let under = pointer.and_then(|pt| key_rects.iter().rev().find(|(_, kr, _)| kr.contains(pt)).map(|(k, _, _)| *k));
    let font = ui.style().text_styles[&egui::TextStyle::Body].clone();
    for (k, kr, black) in &key_rects {
        let active = *held == Some(*k);
        let c = if active { PINK } else if *black { BLACK } else { WHITE };
        p.rect_filled(*kr, 0.0, c);
        if !black && k % 12 == 0 {
            p.text(pos2(kr.center().x, kr.bottom() - 7.0), Align2::CENTER_CENTER, note_name(*k), font.clone(), DARK_GREY);
        }
    }
    if down {
        if under != *held {
            if let Some(k) = held.take() {
                cmds.push(Cmd::NoteOff { chan, key: k });
            }
            if let Some(k) = under {
                cmds.push(Cmd::NoteOn { chan, key: k, vel: 110 });
                *held = Some(k);
            }
        }
    } else if let Some(k) = held.take() {
        cmds.push(Cmd::NoteOff { chan, key: k });
    }
}
