//! Drum machine: classic step-sequencer grid. Drum hits are stored as normal
//! notes (key = pad index), so the piano roll can edit them too.

use super::theme::*;
use super::App;
use crate::engine::Cmd;
use crate::project::*;
use eframe::egui::{self, pos2, vec2, Align2, PointerButton, Rect, Sense, Stroke, StrokeKind};

#[derive(Default)]
pub struct State {
    pub force_piano_roll: bool,
    /// paint mode while dragging: Some(true) = adding, Some(false) = erasing
    paint: Option<bool>,
    accent: bool,
    preview: Option<(u32, u8)>,
}

const ACCENT: u8 = 127;
const NORMAL: u8 = 100;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let chan_id = app.sel_chan;
    let Some(chan) = app.project.channel(chan_id).cloned() else { return };
    let ChannelKind::Drums(kit) = &chan.kind else { return };
    let pat_id = app.sel_pattern;
    let Some(pat) = app.project.pattern(pat_id).cloned() else { return };
    let f = font(&app.sizes);
    let steps = (pat.len / STEP).max(1) as usize;

    super::toolbar_row(ui, "dr_toolbar", |ui| {
        super::mobile::tool_buttons(app, ui, true);
        let (r, _) = ui.allocate_exact_size(vec2(8.0, ui.spacing().interact_size.y), Sense::hover());
        ui.painter().rect_filled(r, 0.0, pico(pat.color));
        ui.label(egui::RichText::new(&pat.name).color(WHITE));
        ui.label(egui::RichText::new("\u{2192}").color(LAVENDER));
        ui.label(egui::RichText::new(&chan.name).color(pico(chan.color)));
        ui.separator();
        super::piano_roll::pattern_length_control(app, ui);
        ui.separator();
        if ui.button("PIANO ROLL").on_hover_text("EDIT THESE DRUMS IN THE PIANO ROLL (OFF-GRID TIMING, VELOCITY LANE)").clicked() {
            app.dr.force_piano_roll = true;
        }
        if ui.button("EDIT SOUNDS").clicked() {
            app.view = super::View::Sound;
        }
        ui.separator();
        if !crate::platform::mobile() {
            ui.label(egui::RichText::new("CLICK = HIT   SHIFT+CLICK = ACCENT   RIGHT = ERASE").color(LAVENDER));
        }
    });
    ui.add_space(4.0);

    let name_w = 120.0;
    let tool_w = 48.0;
    let row_h = if crate::platform::mobile() { 36.0 } else { 24.0 };
    let avail_w = ui.available_width() - name_w - tool_w - 8.0;
    let cell_w = (avail_w / steps as f32).clamp(14.0, 34.0).floor();
    let grid_w = cell_w * steps as f32;

    let notes = pat.notes_for(chan_id).to_vec();
    let mut new_notes: Option<Vec<Note>> = None;
    let mut cmds: Vec<Cmd> = vec![];
    let (pressed1, pressed2, down, shift, hover) = ui.input(|i| {
        (
            i.pointer.button_pressed(PointerButton::Primary),
            i.pointer.button_pressed(PointerButton::Secondary),
            i.pointer.any_down(),
            i.modifiers.shift,
            i.pointer.hover_pos(),
        )
    });
    let (mut pressed1, mut pressed2, mut shift) = (pressed1, pressed2, shift);
    if crate::platform::mobile() {
        let (mut d1, mut d2, mut m) = (false, false, egui::Modifiers { shift, ..Default::default() });
        super::mobile::remap(app.mob.tool, true, &mut pressed1, &mut pressed2, &mut d1, &mut d2, &mut m);
        shift = m.shift;
    }
    if !down {
        app.dr.paint = None;
        if let Some((c, k)) = app.dr.preview.take() {
            cmds.push(Cmd::NoteOff { chan: c, key: k });
        }
    }

    // current step for the playhead
    let pos = app.audio.shared.pos();
    let play_step: Option<usize> = if app.is_playing() {
        let local = if app.song_mode {
            app.project
                .clips
                .iter()
                .find(|c| c.pattern == pat_id && (c.start as f64) <= pos && pos < c.end() as f64)
                .map(|c| (pos - c.start as f64) % pat.len.max(1) as f64)
        } else {
            Some(pos)
        };
        local.map(|t| (t / STEP as f64) as usize)
    } else {
        None
    };

    let grid_out = egui::ScrollArea::both().id_salt("drumgrid").show(ui, |ui| {
        // step numbers
        ui.horizontal(|ui| {
            ui.add_space(name_w + 4.0);
            let (r, _) = ui.allocate_exact_size(vec2(grid_w, 12.0), Sense::hover());
            for s in 0..steps {
                if s % 4 == 0 {
                    let x = r.left() + s as f32 * cell_w;
                    let label = if s % 16 == 0 { format!("{}", s / 16 + 1) } else { format!("{}", s % 16 + 1) };
                    ui.painter().text(pos2(x + 2.0, r.center().y), Align2::LEFT_CENTER, label, f.clone(), if s % 16 == 0 { PEACH } else { LAVENDER });
                }
            }
        });
        for (pi, pad) in kit.pads.iter().enumerate() {
            ui.horizontal(|ui| {
                // pad name: click to audition
                let sel = app.snd.sel_pad == pi;
                let r = ui.add_sized(
                    vec2(name_w, row_h),
                    egui::Button::new(egui::RichText::new(&pad.name).color(if sel { BLACK } else { WHITE }))
                        .fill(if sel { pico(chan.color) } else { DARK_BLUE }),
                );
                if r.is_pointer_button_down_on() && app.dr.preview.is_none() {
                    cmds.push(Cmd::NoteOn { chan: chan_id, key: pi as u8, vel: NORMAL });
                    app.dr.preview = Some((chan_id, pi as u8));
                    app.snd.sel_pad = pi;
                }
                let (row, row_resp) = ui.allocate_exact_size(vec2(grid_w, row_h), Sense::click_and_drag());
                let p = ui.painter_at(row);
                for s in 0..steps {
                    let cell = Rect::from_min_size(pos2(row.left() + s as f32 * cell_w, row.top()), vec2(cell_w - 2.0, row_h - 2.0));
                    let group = (s / 4) % 2 == 0;
                    let base = if group { DARK_BLUE } else { DEEP };
                    let hit = notes.iter().find(|n| n.key as usize == pi && n.start / STEP == s as u32);
                    let fill = match hit {
                        Some(n) => mix(dim(pico(chan.color), 0.5), pico(chan.color), n.vel as f32 / 127.0),
                        None => base,
                    };
                    p.rect_filled(cell, 0.0, fill);
                    if let Some(n) = hit {
                        if n.vel >= ACCENT {
                            p.rect_filled(Rect::from_center_size(cell.center(), vec2(4.0, 4.0)), 0.0, WHITE);
                        }
                    }
                    if play_step == Some(s) {
                        p.rect_stroke(cell, 0.0, Stroke::new(1.0, YELLOW), StrokeKind::Inside);
                    }
                }
                // painting
                if let Some(hp) = hover {
                    if row.contains(hp) && (row_resp.contains_pointer() || app.dr.paint.is_some()) {
                        let s = ((hp.x - row.left()) / cell_w) as usize;
                        if s < steps {
                            let cur = new_notes.clone().unwrap_or_else(|| notes.clone());
                            let idx = cur.iter().position(|n| n.key as usize == pi && n.start / STEP == s as u32);
                            if pressed1 && row_resp.contains_pointer() {
                                app.dr.paint = Some(idx.is_none() || shift);
                                app.dr.accent = shift;
                                if shift && idx.is_some() {
                                    // toggle accent on existing hit
                                    let mut v = cur.clone();
                                    let n = &mut v[idx.unwrap()];
                                    n.vel = if n.vel >= ACCENT { NORMAL } else { ACCENT };
                                    new_notes = Some(v);
                                    app.dr.paint = None;
                                }
                            }
                            if pressed2 && row_resp.contains_pointer() {
                                app.dr.paint = Some(false);
                            }
                            match (app.dr.paint, idx) {
                                (Some(true), None) => {
                                    let mut v = cur.clone();
                                    let vel = if app.dr.accent { ACCENT } else { NORMAL };
                                    v.push(Note { start: s as u32 * STEP, len: STEP, key: pi as u8, vel });
                                    new_notes = Some(v);
                                    cmds.push(Cmd::NoteOn { chan: chan_id, key: pi as u8, vel });
                                    cmds.push(Cmd::NoteOff { chan: chan_id, key: pi as u8 });
                                }
                                (Some(false), Some(i)) => {
                                    let mut v = cur.clone();
                                    v.remove(i);
                                    new_notes = Some(v);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                // row tools
                ui.menu_button("\u{2026}", |ui| {
                    let fill = |every: u32, offset: u32| {
                        let mut v: Vec<Note> = notes.iter().filter(|n| n.key as usize != pi).copied().collect();
                        let mut s = offset;
                        while (s as usize) < steps {
                            v.push(Note { start: s * STEP, len: STEP, key: pi as u8, vel: NORMAL });
                            s += every;
                        }
                        v
                    };
                    for (label, every, off) in [("EVERY STEP", 1, 0), ("EVERY 2 STEPS", 2, 0), ("OFFBEAT 8THS", 4, 2), ("EVERY BEAT", 4, 0), ("BACKBEAT", 8, 4), ("EVERY BAR", 16, 0)] {
                        if ui.button(label).clicked() {
                            new_notes = Some(fill(every, off));
                            ui.close();
                        }
                    }
                    ui.separator();
                    let shift_row = |d: i64| -> Vec<Note> {
                        notes
                            .iter()
                            .map(|n| {
                                if n.key as usize == pi {
                                    let s = (n.start as i64 + d * STEP as i64).rem_euclid(pat.len as i64);
                                    Note { start: s as u32, ..*n }
                                } else {
                                    *n
                                }
                            })
                            .collect()
                    };
                    if ui.button("SHIFT LEFT").clicked() {
                        new_notes = Some(shift_row(-1));
                        ui.close();
                    }
                    if ui.button("SHIFT RIGHT").clicked() {
                        new_notes = Some(shift_row(1));
                        ui.close();
                    }
                    if ui.button(egui::RichText::new("CLEAR ROW").color(RED)).clicked() {
                        new_notes = Some(notes.iter().filter(|n| n.key as usize != pi).copied().collect());
                        ui.close();
                    }
                });
            });
        }
    });
    super::mark(ui, "dr_grid", grid_out.inner_rect.intersect(egui::Rect::from_min_size(grid_out.inner_rect.min, grid_out.content_size)));

    if let Some(v) = new_notes {
        if let Some(p) = app.project.pattern_mut(pat_id) {
            p.notes.insert(chan_id, v);
        }
    }
    for c in cmds {
        app.audio.send(c);
    }
}
