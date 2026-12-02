//! Mixer: channel strips + master effects (SNES echo / FIR, NES output filter).

use super::theme::*;
use super::App;
use crate::chip::snes::FIR_PRESETS;
use crate::project::*;
use eframe::egui::{self, pos2, vec2, Align2, Rect, RichText, Sense, Stroke};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let meters: Vec<f32> = (0..app.project.channels.len()).map(|i| app.meter(i)).collect();
    let mut select: Option<u32> = None;
    ui.horizontal_top(|ui| {
        let strips = egui::ScrollArea::horizontal().id_salt("mixer").max_width(ui.available_width() - 300.0).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                for (i, ch) in app.project.channels.iter_mut().enumerate() {
                    let sel = ch.id == app.sel_chan;
                    if strip(ui, ch, meters[i], sel) {
                        select = Some(ch.id);
                    }
                }
            });
        });
        super::mark(ui, "mix_strips", strips.inner_rect);
        ui.separator();
        let fx = ui.vertical(|ui| {
            ui.set_width(290.0);
            master_fx(ui, &mut app.project);
        });
        super::mark(ui, "mix_fx", fx.response.rect);
    });
    if let Some(id) = select {
        app.select_channel(id);
    }
}

fn strip(ui: &mut egui::Ui, ch: &mut Channel, level: f32, selected: bool) -> bool {
    let mut clicked = false;
    egui::Frame::new()
        .fill(if selected { DARK_BLUE } else { DEEP })
        .stroke(Stroke::new(1.0, if selected { pico(ch.color) } else { DARK_BLUE }))
        .inner_margin(egui::Margin::same(4))
        .show(ui, |ui| {
            ui.set_width(86.0);
            ui.vertical_centered(|ui| {
                let (r, resp) = ui.allocate_exact_size(vec2(86.0, 16.0), Sense::click());
                ui.painter().rect_filled(r, 0.0, pico(ch.color));
                let font = ui.style().text_styles[&egui::TextStyle::Body].clone();
                ui.painter().with_clip_rect(r).text(r.center(), Align2::CENTER_CENTER, &ch.name, font, BLACK);
                if resp.clicked() {
                    clicked = true;
                }
                ui.label(RichText::new(if ch.is_drums() { "DRUMS" } else if ch.is_nes() { "NES" } else { "SNES" }).color(LAVENDER));
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    let (mr, _) = ui.allocate_exact_size(vec2(10.0, 140.0), Sense::hover());
                    draw_meter(ui.painter(), mr, level, true);
                    ui.spacing_mut().slider_width = 140.0;
                    ui.add(egui::Slider::new(&mut ch.volume, 0.0..=1.0).vertical().show_value(false).trailing_fill(true));
                });
                ui.label(format!("{:.0}%", ch.volume * 100.0));
                ui.label(RichText::new("PAN").color(LAVENDER));
                ui.spacing_mut().slider_width = 76.0;
                let pr = ui.add(egui::Slider::new(&mut ch.pan, -1.0..=1.0).show_value(false).trailing_fill(false)).on_hover_text("DOUBLE CLICK = CENTER");
                if pr.double_clicked() {
                    ch.pan = 0.0;
                }
                ui.label(RichText::new("ECHO SEND").color(LAVENDER));
                ui.add(egui::Slider::new(&mut ch.echo, 0.0..=1.0).show_value(false));
                ui.label(RichText::new("CRUSH").color(LAVENDER));
                ui.add(egui::Slider::new(&mut ch.crush, 1..=16).show_value(false)).on_hover_text("SAMPLE RATE REDUCTION");
                ui.label(RichText::new("BITS").color(LAVENDER));
                let mut lo = 17 - ch.bits;
                if ui.add(egui::Slider::new(&mut lo, 1..=14).show_value(false)).on_hover_text(format!("{} BITS", ch.bits)).changed() {
                    ch.bits = 17 - lo;
                }
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    if chip_button(ui, ch.mute, RED, "M").clicked() {
                        ch.mute = !ch.mute;
                    }
                    if chip_button(ui, ch.solo, YELLOW, "S").clicked() {
                        ch.solo = !ch.solo;
                    }
                });
            });
        });
    clicked
}

fn master_fx(ui: &mut egui::Ui, p: &mut Project) {
    header(ui, "MASTER", RED);
    ui.horizontal(|ui| {
        ui.add_sized([70.0, 14.0], egui::Label::new(RichText::new("VOLUME").color(LAVENDER)));
        ui.add(egui::Slider::new(&mut p.master, 0.0..=1.0).fixed_decimals(2));
    });
    ui.add_space(6.0);
    header(ui, "NES OUTPUT FILTER", ORANGE);
    ui.horizontal_wrapped(|ui| {
        for f in NesFilter::ALL {
            if chip_button(ui, p.nes_filter == f, ORANGE, f.label()).clicked() {
                p.nes_filter = f;
            }
        }
    });
    ui.label(RichText::new("THE HIGH-PASS / LOW-PASS STAGES OF\nTHE CONSOLE'S AUDIO OUTPUT.").color(DARK_GREY));
    ui.add_space(6.0);
    header(ui, "SNES ECHO (S-DSP)", BLUE);
    let e = &mut p.echo;
    ui.horizontal(|ui| {
        ui.add_sized([70.0, 14.0], egui::Label::new(RichText::new("DELAY").color(LAVENDER)));
        ui.add(egui::Slider::new(&mut e.delay, 0..=15).show_value(false));
        ui.label(format!("{}MS", e.delay as u32 * 16));
    });
    ui.horizontal(|ui| {
        ui.add_sized([70.0, 14.0], egui::Label::new(RichText::new("FEEDBACK").color(LAVENDER)));
        ui.add(egui::Slider::new(&mut e.feedback, -0.95..=0.95).fixed_decimals(2));
    });
    ui.horizontal(|ui| {
        ui.add_sized([70.0, 14.0], egui::Label::new(RichText::new("WET").color(LAVENDER)));
        ui.add(egui::Slider::new(&mut e.volume, 0.0..=1.0).fixed_decimals(2));
    });
    ui.label(RichText::new("FIR FILTER").color(LAVENDER));
    ui.horizontal_wrapped(|ui| {
        for (i, (name, fir)) in FIR_PRESETS.iter().enumerate() {
            if chip_button(ui, e.fir_preset == i as u8 && e.fir == *fir, BLUE, *name).clicked() {
                e.fir = *fir;
                e.fir_preset = i as u8;
            }
        }
    });
    // editable FIR taps: drag the bars
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width().min(280.0), 60.0), Sense::click_and_drag());
    let painter = ui.painter();
    painter.rect_filled(r, 0.0, BLACK);
    painter.line_segment([pos2(r.left(), r.center().y), pos2(r.right(), r.center().y)], Stroke::new(1.0, DARK_BLUE));
    let bw = r.width() / 8.0;
    for (i, &c) in e.fir.iter().enumerate() {
        let x = r.left() + i as f32 * bw;
        let h = c as f32 / 128.0 * (r.height() / 2.0 - 2.0);
        let bar = Rect::from_two_pos(pos2(x + 2.0, r.center().y), pos2(x + bw - 2.0, r.center().y - h));
        painter.rect_filled(bar, 0.0, BLUE);
    }
    if resp.dragged() || resp.clicked() {
        if let Some(pt) = resp.interact_pointer_pos() {
            let i = (((pt.x - r.left()) / bw) as usize).min(7);
            let v = ((r.center().y - pt.y) / (r.height() / 2.0 - 2.0) * 128.0).round().clamp(-128.0, 127.0) as i8;
            e.fir[i] = v;
        }
    }
    ui.label(RichText::new("DRAG THE TAPS. SEND CHANNELS TO\nTHE ECHO WITH 'ECHO SEND'.").color(DARK_GREY));
    let sum: i32 = e.fir.iter().map(|&c| c as i32).sum();
    if sum.abs() > 128 && e.feedback.abs() > 0.5 {
        ui.label(RichText::new("CAREFUL: FIR GAIN > 1 WITH HIGH\nFEEDBACK WILL BLOW UP (LIKE REAL HW)").color(ORANGE));
    }
    let _ = BAR;
}
