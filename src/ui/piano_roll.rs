//! FL-style piano roll.

use super::theme::*;
use super::App;
use crate::engine::Cmd;
use crate::project::*;
use eframe::egui::{self, pos2, vec2, Align2, CursorIcon, Event, Key, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind};
use std::collections::HashSet;

#[derive(Clone)]
enum Drag {
    Move { origin: Vec<(usize, Note)>, anchor: Note, grab_dt: i64, last_key: u8 },
    Resize { origin: Vec<(usize, Note)>, anchor: Note },
    Select { from: Pos2 },
    Velocity,
    Keys(u8),
}

pub struct State {
    pub scroll_x: f32,
    pub top_key: f32,
    pub zoom: f32,
    pub key_h: f32,
    pub selection: HashSet<usize>,
    drag: Option<Drag>,
    pub last_len: u32,
    pub last_vel: u8,
    clipboard: Vec<Note>,
    erasing: bool,
    pub ghosts: bool,
    preview: Option<(u32, u8)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            scroll_x: 0.0,
            top_key: 88.0,
            zoom: 18.0 / STEP as f32,
            key_h: 12.0,
            selection: HashSet::new(),
            drag: None,
            last_len: STEP * 2,
            last_vel: 100,
            clipboard: vec![],
            erasing: false,
            ghosts: true,
            preview: None,
        }
    }
}

fn snap_floor(t: f64, s: u32) -> u32 {
    let s = s.max(1) as f64;
    ((t.max(0.0) / s).floor() * s) as u32
}

fn snap_round(t: f64, s: u32) -> i64 {
    let s = s.max(1) as f64;
    ((t / s).round() * s) as i64
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let chan_id = app.sel_chan;
    let Some(chan) = app.project.channel(chan_id).cloned() else {
        ui.label("ADD A CHANNEL FIRST (LEFT PANEL)");
        return;
    };
    let pat_id = app.sel_pattern;
    let Some(pat_len) = app.project.pattern(pat_id).map(|p| p.len) else { return };
    let f = font(&app.sizes);
    let snap = app.snap.ticks();
    let ch_color = pico(chan.color);
    let is_drums = chan.is_drums();
    let playing = app.is_playing();

    // ------------------------------------------------------------ toolbar
    let toolbar = ui.horizontal(|ui| {
        let pat = app.project.pattern(pat_id).unwrap();
        let (r, _) = ui.allocate_exact_size(vec2(8.0, ui.spacing().interact_size.y), Sense::hover());
        ui.painter().rect_filled(r, 0.0, pico(pat.color));
        ui.label(egui::RichText::new(&pat.name).color(WHITE));
        ui.label(egui::RichText::new("\u{2192}").color(LAVENDER));
        let (r, _) = ui.allocate_exact_size(vec2(8.0, ui.spacing().interact_size.y), Sense::hover());
        ui.painter().rect_filled(r, 0.0, ch_color);
        ui.label(egui::RichText::new(&chan.name).color(ch_color));
        ui.separator();
        pattern_length_control(app, ui);
        ui.separator();
        if chip_button(ui, app.pr.ghosts, LAVENDER, "GHOSTS").on_hover_text("SHOW OTHER CHANNELS' NOTES IN THIS PATTERN").clicked() {
            app.pr.ghosts = !app.pr.ghosts;
        }
        if ui.button("QUANTIZE").on_hover_text("SNAP NOTE STARTS TO THE GRID (SELECTION OR ALL)").clicked() {
            let sel = app.pr.selection.clone();
            if let Some(notes) = app.project.pattern_mut(pat_id).and_then(|p| p.notes.get_mut(&chan_id)) {
                for (i, n) in notes.iter_mut().enumerate() {
                    if sel.is_empty() || sel.contains(&i) {
                        n.start = snap_round(n.start as f64, snap).max(0) as u32;
                    }
                }
            }
        }
        if ui.button("CLEAR").on_hover_text("DELETE ALL NOTES OF THIS CHANNEL IN THIS PATTERN").clicked() {
            if let Some(p) = app.project.pattern_mut(pat_id) {
                p.notes.remove(&chan_id);
            }
            app.pr.selection.clear();
        }
        if is_drums && chip_button(ui, true, PINK, "STEP VIEW").on_hover_text("BACK TO THE DRUM STEP SEQUENCER").clicked() {
            app.dr.force_piano_roll = false;
        }
        ui.separator();
        ui.label(egui::RichText::new("VEL").color(LAVENDER));
        let mut v = app.pr.last_vel as i32;
        if ui.add(egui::DragValue::new(&mut v).range(1..=127)).on_hover_text("VELOCITY FOR NEW NOTES").changed() {
            app.pr.last_vel = v as u8;
        }
    });

    super::mark(ui, "pr_toolbar", toolbar.response.rect);

    // ------------------------------------------------------------ layout
    let avail = ui.available_rect_before_wrap();
    let (full, resp) = ui.allocate_exact_size(avail.size(), Sense::click_and_drag());
    let kb_w = 46.0;
    let ruler_h = 16.0;
    let vel_h = 64.0;
    let grid = Rect::from_min_max(pos2(full.left() + kb_w, full.top() + ruler_h), pos2(full.right(), full.bottom() - vel_h - 4.0));
    let ruler = Rect::from_min_max(pos2(grid.left(), full.top()), pos2(grid.right(), grid.top()));
    let keys = Rect::from_min_max(pos2(full.left(), grid.top()), pos2(grid.left(), grid.bottom()));
    let vel = Rect::from_min_max(pos2(grid.left(), grid.bottom() + 4.0), pos2(grid.right(), full.bottom()));
    super::mark(ui, "pr_grid", grid);
    super::mark(ui, "pr_keys", keys);
    super::mark(ui, "pr_vel", vel);
    let painter = ui.painter_at(full);

    let st = &mut app.pr;
    let kh = st.key_h;

    // ------------------------------------------------------------ scrolling / zoom
    if resp.hovered() {
        let (scroll, zoom, shift) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers.shift));
        if zoom != 1.0 {
            let px = ui.input(|i| i.pointer.hover_pos()).map(|p| p.x).unwrap_or(grid.center().x);
            let t_at = (px - grid.left()) / st.zoom + st.scroll_x;
            st.zoom = (st.zoom * zoom).clamp(0.05, 4.0);
            st.scroll_x = (t_at - (px - grid.left()) / st.zoom).max(0.0);
        } else {
            let (dx, dy) = if shift && scroll.x == 0.0 { (scroll.y, 0.0) } else { (scroll.x, scroll.y) };
            st.scroll_x = (st.scroll_x - dx / st.zoom).max(0.0);
            st.top_key = (st.top_key + dy / kh).clamp(12.0, 127.0);
        }
    }
    let visible_keys = grid.height() / kh;
    st.top_key = st.top_key.max(visible_keys.min(127.0));

    let x_of = |t: f64, st: &State| grid.left() + ((t as f32) - st.scroll_x) * st.zoom;
    let t_of = |x: f32, st: &State| (((x - grid.left()) / st.zoom) + st.scroll_x) as f64;
    let y_of = |k: u8, st: &State| grid.top() + (st.top_key - k as f32) * kh;
    let k_of = |y: f32, st: &State| (st.top_key - (y - grid.top()) / kh).ceil().clamp(0.0, 127.0) as u8;

    // ------------------------------------------------------------ background grid
    painter.rect_filled(grid, 0.0, BLACK);
    let k_lo = k_of(grid.bottom() - 0.1, st);
    let k_hi = k_of(grid.top() + 0.1, st);
    for k in k_lo..=k_hi {
        let y = y_of(k, st);
        let row = Rect::from_min_size(pos2(grid.left(), y), vec2(grid.width(), kh));
        let c = if is_drums { if k % 2 == 0 { NIGHT } else { BLACK } } else if is_black(k) { BLACK } else { NIGHT };
        painter.rect_filled(row.intersect(grid), 0.0, c);
        if k % 12 == 0 && !is_drums {
            painter.line_segment([pos2(grid.left(), y + kh), pos2(grid.right(), y + kh)], Stroke::new(1.0, DARK_BLUE));
        }
    }
    let t0 = st.scroll_x as f64;
    let t1 = t_of(grid.right(), st);
    let line_step = if st.zoom * STEP as f32 >= 6.0 { STEP } else if st.zoom * PPQ as f32 >= 6.0 { PPQ } else { BAR };
    let mut t = (t0 as u32 / line_step) * line_step;
    while (t as f64) <= t1 {
        let x = x_of(t as f64, st);
        let c = if t % BAR == 0 { DARK_GREY } else if t % PPQ == 0 { DARK_BLUE } else { mix(BLACK, DARK_BLUE, 0.45) };
        painter.line_segment([pos2(x, grid.top()), pos2(x, grid.bottom())], Stroke::new(1.0, c));
        t += line_step;
    }
    // beyond pattern end
    let end_x = x_of(pat_len as f64, st);
    if end_x < grid.right() {
        let r = Rect::from_min_max(pos2(end_x.max(grid.left()), grid.top()), grid.max);
        painter.rect_filled(r, 0.0, egui::Color32::from_black_alpha(150));
        painter.line_segment([pos2(end_x, grid.top()), pos2(end_x, grid.bottom())], Stroke::new(2.0, PINK));
    }

    // ------------------------------------------------------------ ruler
    painter.rect_filled(ruler, 0.0, DEEP);
    let mut b = (t0 as u32 / BAR) * BAR;
    while (b as f64) <= t1 {
        let x = x_of(b as f64, st);
        painter.line_segment([pos2(x, ruler.top()), pos2(x, ruler.bottom())], Stroke::new(1.0, LAVENDER));
        painter.text(pos2(x + 3.0, ruler.center().y), Align2::LEFT_CENTER, format!("{}", b / BAR + 1), f.clone(), PEACH);
        b += BAR;
    }

    // ------------------------------------------------------------ keyboard
    painter.rect_filled(keys, 0.0, DEEP);
    let pad_names: Vec<String> = match &chan.kind {
        ChannelKind::Drums(k) => k.pads.iter().map(|p| p.name.clone()).collect(),
        _ => vec![],
    };
    for k in k_lo..=k_hi {
        let y = y_of(k, st);
        let r = Rect::from_min_size(pos2(keys.left(), y), vec2(keys.width() - 1.0, kh - 1.0)).intersect(keys);
        if is_drums {
            let name = pad_names.get(k as usize);
            painter.rect_filled(r, 0.0, if name.is_some() { DARK_BLUE } else { NIGHT });
            if let Some(n) = name {
                painter.text(pos2(r.left() + 2.0, r.center().y), Align2::LEFT_CENTER, n, f.clone(), WHITE);
            }
        } else if is_black(k) {
            painter.rect_filled(r, 0.0, BLACK);
        } else {
            painter.rect_filled(r, 0.0, LIGHT_GREY);
            if k % 12 == 0 {
                painter.text(pos2(r.right() - 2.0, r.center().y), Align2::RIGHT_CENTER, note_name(k), f.clone(), BLACK);
            }
        }
    }
    if let Some(Drag::Keys(k)) = &st.drag {
        let r = Rect::from_min_size(pos2(keys.left(), y_of(*k, st)), vec2(keys.width() - 1.0, kh - 1.0));
        painter.rect_filled(r, 0.0, PINK);
    }

    // ------------------------------------------------------------ notes
    let pattern = app.project.pattern(pat_id).unwrap();
    if st.ghosts {
        for (cid, notes) in &pattern.notes {
            if *cid == chan_id {
                continue;
            }
            let Some(gc) = app.project.channel(*cid) else { continue };
            if gc.is_drums() != is_drums {
                continue;
            }
            for n in notes {
                if n.key < k_lo || n.key > k_hi {
                    continue;
                }
                let r = Rect::from_min_max(pos2(x_of(n.start as f64, st), y_of(n.key, st) + 1.0), pos2(x_of(n.end() as f64, st), y_of(n.key, st) + kh - 1.0));
                painter.rect_stroke(r.intersect(grid), 0.0, Stroke::new(1.0, dim(pico(gc.color), 0.5)), StrokeKind::Inside);
            }
        }
    }
    let notes: Vec<Note> = pattern.notes_for(chan_id).to_vec();
    for (i, n) in notes.iter().enumerate() {
        if n.key < k_lo || n.key > k_hi {
            continue;
        }
        let x0 = x_of(n.start as f64, st);
        let x1 = x_of(n.end() as f64, st).max(x0 + 3.0);
        if x1 < grid.left() || x0 > grid.right() {
            continue;
        }
        let y = y_of(n.key, st);
        let r = Rect::from_min_max(pos2(x0, y + 1.0), pos2(x1 - 1.0, y + kh - 1.0));
        let sel = st.selection.contains(&i);
        let body = mix(dim(ch_color, 0.45), ch_color, n.vel as f32 / 127.0);
        painter.rect_filled(r.intersect(grid), 0.0, if sel { mix(body, WHITE, 0.45) } else { body });
        painter.rect_stroke(r.intersect(grid), 0.0, Stroke::new(1.0, if sel { WHITE } else { dim(ch_color, 0.3) }), StrokeKind::Inside);
        if r.width() > 26.0 && r.left() >= grid.left() {
            let label = if is_drums { pad_names.get(n.key as usize).cloned().unwrap_or_default() } else { note_name(n.key) };
            painter.with_clip_rect(r).text(pos2(r.left() + 3.0, r.center().y), Align2::LEFT_CENTER, label, f.clone(), BLACK);
        }
    }

    // ------------------------------------------------------------ velocity lane
    painter.rect_filled(vel, 0.0, BLACK);
    painter.text(pos2(full.left() + 4.0, vel.center().y), Align2::LEFT_CENTER, "VEL", f.clone(), LAVENDER);
    for (i, n) in notes.iter().enumerate() {
        let x = x_of(n.start as f64, st);
        if x < vel.left() || x > vel.right() {
            continue;
        }
        let h = (vel.height() - 4.0) * n.vel as f32 / 127.0;
        let sel = st.selection.contains(&i);
        let c = if sel { WHITE } else { ch_color };
        painter.line_segment([pos2(x + 1.0, vel.bottom()), pos2(x + 1.0, vel.bottom() - h)], Stroke::new(2.0, c));
        painter.rect_filled(Rect::from_center_size(pos2(x + 1.0, vel.bottom() - h), vec2(5.0, 3.0)), 0.0, c);
    }

    // ------------------------------------------------------------ playhead
    let pos = app.audio.shared.pos();
    if playing {
        let local = if app.song_mode {
            app.project
                .clips
                .iter()
                .find(|c| c.pattern == pat_id && (c.start as f64) <= pos && pos < c.end() as f64)
                .map(|c| (pos - c.start as f64) % pat_len.max(1) as f64)
        } else {
            Some(pos)
        };
        if let Some(lp) = local {
            let mut x = x_of(lp, st);
            if (x > grid.right() - 10.0 || x < grid.left()) && st.drag.is_none() {
                st.scroll_x = (lp as f32 - STEP as f32).max(0.0);
                x = x_of(lp, st);
            }
            if x >= grid.left() && x <= grid.right() {
                painter.line_segment([pos2(x, ruler.top()), pos2(x, vel.bottom())], Stroke::new(1.0, YELLOW));
            }
        }
    } else if !app.song_mode {
        let x = x_of(app.play_from, st);
        if x >= grid.left() {
            painter.text(pos2(x, ruler.center().y), Align2::CENTER_CENTER, "\u{25BC}", f.clone(), YELLOW);
        }
    }

    // ------------------------------------------------------------ interaction
    let st = &mut app.pr;
    let (hover, pressed1, pressed2, down1, down2, released1, mods) = ui.input(|i| {
        (
            i.pointer.hover_pos(),
            i.pointer.button_pressed(PointerButton::Primary),
            i.pointer.button_pressed(PointerButton::Secondary),
            i.pointer.button_down(PointerButton::Primary),
            i.pointer.button_down(PointerButton::Secondary),
            i.pointer.button_released(PointerButton::Primary),
            i.modifiers,
        )
    });
    let in_rect = |r: Rect| hover.is_some_and(|p| r.contains(p)) && resp.hovered();
    let hit_note = |p: Pos2, st: &State| -> Option<usize> {
        let t = t_of(p.x, st);
        let k = k_of(p.y, st);
        notes.iter().enumerate().rev().find(|(_, n)| n.key == k && (n.start as f64) <= t && t < (n.end() as f64).max(n.start as f64 + 3.0 / st.zoom as f64)).map(|(i, _)| i)
    };
    let mut new_notes: Option<Vec<Note>> = None;
    let mut previews: Vec<Cmd> = vec![];

    // cursor feedback
    if let Some(p) = hover {
        if in_rect(grid) && st.drag.is_none() {
            if let Some(i) = hit_note(p, st) {
                let n = notes[i];
                let x1 = x_of(n.end() as f64, st);
                ui.ctx().set_cursor_icon(if x1 - p.x < 6.0 { CursorIcon::ResizeHorizontal } else { CursorIcon::Grab });
            }
        }
    }

    if pressed1 {
        if let Some(p) = hover.filter(|_| resp.hovered()) {
            if grid.contains(p) {
                let t = t_of(p.x, st);
                let k = k_of(p.y, st);
                if let Some(i) = hit_note(p, st) {
                    if mods.command {
                        if !st.selection.remove(&i) {
                            st.selection.insert(i);
                        }
                    } else {
                        if !st.selection.contains(&i) {
                            st.selection.clear();
                            st.selection.insert(i);
                        }
                        let n = notes[i];
                        let origin: Vec<(usize, Note)> = st.selection.iter().map(|&j| (j, notes[j])).collect();
                        if x_of(n.end() as f64, st) - p.x < 6.0 {
                            st.drag = Some(Drag::Resize { origin, anchor: n });
                        } else {
                            st.drag = Some(Drag::Move { origin, anchor: n, grab_dt: t as i64 - n.start as i64, last_key: n.key });
                            st.last_len = n.len;
                            st.last_vel = n.vel;
                        }
                        previews.push(Cmd::NoteOn { chan: chan_id, key: n.key, vel: n.vel });
                        st.preview = Some((chan_id, n.key));
                    }
                } else if mods.shift || mods.command {
                    st.drag = Some(Drag::Select { from: p });
                } else {
                    let start = snap_floor(t, snap);
                    if start < pat_len {
                        let len = if is_drums { snap.max(STEP).min(st.last_len) } else { st.last_len };
                        let n = Note { start, len, key: k, vel: st.last_vel };
                        let mut v = notes.clone();
                        v.push(n);
                        let idx = v.len() - 1;
                        new_notes = Some(v);
                        st.selection.clear();
                        st.selection.insert(idx);
                        st.drag = Some(Drag::Move { origin: vec![(idx, n)], anchor: n, grab_dt: t as i64 - start as i64, last_key: k });
                        previews.push(Cmd::NoteOn { chan: chan_id, key: k, vel: n.vel });
                        st.preview = Some((chan_id, k));
                    }
                }
            } else if keys.contains(p) {
                let k = k_of(p.y, st);
                st.drag = Some(Drag::Keys(k));
                previews.push(Cmd::NoteOn { chan: chan_id, key: k, vel: 110 });
                st.preview = Some((chan_id, k));
            } else if vel.contains(p) {
                st.drag = Some(Drag::Velocity);
            } else if ruler.contains(p) && !app.song_mode {
                let t = snap_floor(t_of(p.x, st), snap) as f64;
                previews.push(Cmd::Seek(t));
                app.play_from = t;
            }
        }
    }
    let st = &mut app.pr;
    if pressed2 && hover.is_some_and(|p| grid.contains(p)) && resp.hovered() {
        st.erasing = true;
        st.selection.clear();
    }
    if st.erasing {
        if down2 {
            if let Some(i) = hover.and_then(|p| hit_note(p, st)) {
                let mut v = notes.clone();
                v.remove(i);
                new_notes = Some(v);
            }
        } else {
            st.erasing = false;
        }
    }

    // drags
    if down1 {
        if let (Some(p), Some(drag)) = (hover, st.drag.clone()) {
            match drag {
                Drag::Move { origin, anchor, grab_dt, last_key } => {
                    let t = t_of(p.x, st) - grab_dt as f64;
                    let new_start = snap_round(t, snap).max(0);
                    let mut dt = new_start - anchor.start as i64;
                    let mut dk = k_of(p.y, st) as i32 - anchor.key as i32;
                    // keep everything inside the pattern / key range
                    for (_, n) in &origin {
                        dt = dt.max(-(n.start as i64));
                        dt = dt.min(pat_len as i64 - 1 - n.start as i64);
                        dk = dk.clamp(-(n.key as i32), 127 - n.key as i32);
                    }
                    let mut v = new_notes.take().unwrap_or_else(|| notes.clone());
                    for (i, n) in &origin {
                        if let Some(x) = v.get_mut(*i) {
                            x.start = (n.start as i64 + dt) as u32;
                            x.key = (n.key as i32 + dk) as u8;
                        }
                    }
                    let nk = (anchor.key as i32 + dk) as u8;
                    if nk != last_key {
                        previews.push(Cmd::NoteOff { chan: chan_id, key: last_key });
                        previews.push(Cmd::NoteOn { chan: chan_id, key: nk, vel: anchor.vel });
                        st.preview = Some((chan_id, nk));
                        st.drag = Some(Drag::Move { origin, anchor, grab_dt, last_key: nk });
                    }
                    new_notes = Some(v);
                }
                Drag::Resize { origin, anchor } => {
                    let end = snap_round(t_of(p.x, st), snap);
                    let new_len = (end - anchor.start as i64).max(snap.max(1) as i64);
                    let dl = new_len - anchor.len as i64;
                    let mut v = notes.clone();
                    for (i, n) in &origin {
                        if let Some(x) = v.get_mut(*i) {
                            x.len = (n.len as i64 + dl).max(1) as u32;
                        }
                    }
                    st.last_len = new_len as u32;
                    new_notes = Some(v);
                }
                Drag::Select { from } => {
                    let r = Rect::from_two_pos(from, p);
                    painter.rect_stroke(r, 0.0, Stroke::new(1.0, YELLOW), StrokeKind::Inside);
                    painter.rect_filled(r, 0.0, egui::Color32::from_rgba_unmultiplied(255, 236, 39, 20));
                }
                Drag::Velocity => {
                    let v = ((vel.bottom() - p.y) / (vel.height() - 4.0) * 127.0).round().clamp(1.0, 127.0) as u8;
                    let mut out = notes.clone();
                    let mut any = false;
                    for (i, n) in out.iter_mut().enumerate() {
                        let x = x_of(n.start as f64, st);
                        let near = (x - p.x).abs() < 4.0;
                        let target = if st.selection.is_empty() {
                            near
                        } else if mods.shift {
                            st.selection.contains(&i)
                        } else {
                            near && st.selection.contains(&i)
                        };
                        if target {
                            n.vel = v;
                            any = true;
                        }
                    }
                    if any {
                        st.last_vel = v;
                        new_notes = Some(out);
                    }
                }
                Drag::Keys(k) => {
                    let nk = k_of(p.y, st);
                    if nk != k && keys.contains(p) {
                        previews.push(Cmd::NoteOff { chan: chan_id, key: k });
                        previews.push(Cmd::NoteOn { chan: chan_id, key: nk, vel: 110 });
                        st.preview = Some((chan_id, nk));
                        st.drag = Some(Drag::Keys(nk));
                    }
                }
            }
        }
    }
    if released1 || (!down1 && st.drag.is_some()) {
        if let Some(Drag::Select { from }) = st.drag.clone() {
            if let Some(p) = hover {
                let r = Rect::from_two_pos(from, p);
                if !mods.command {
                    st.selection.clear();
                }
                for (i, n) in notes.iter().enumerate() {
                    let nr = Rect::from_min_max(pos2(x_of(n.start as f64, st), y_of(n.key, st)), pos2(x_of(n.end() as f64, st), y_of(n.key, st) + kh));
                    if nr.intersects(r) {
                        st.selection.insert(i);
                    }
                }
            }
        }
        st.drag = None;
        if let Some((c, k)) = st.preview.take() {
            previews.push(Cmd::NoteOff { chan: c, key: k });
        }
    }

    // ------------------------------------------------------------ keyboard shortcuts
    let focused = !ui.ctx().egui_wants_keyboard_input();
    if focused {
        let events = ui.input(|i| i.events.clone());
        for ev in events {
            let st = &mut app.pr;
            let cur = new_notes.clone().unwrap_or_else(|| notes.clone());
            match ev {
                Event::Copy | Event::Cut => {
                    st.clipboard = cur.iter().enumerate().filter(|(i, _)| st.selection.contains(i)).map(|(_, n)| *n).collect();
                    if matches!(ev, Event::Cut) && !st.selection.is_empty() {
                        let sel = std::mem::take(&mut st.selection);
                        new_notes = Some(cur.iter().enumerate().filter(|(i, _)| !sel.contains(i)).map(|(_, n)| *n).collect());
                    }
                }
                Event::Paste(_) => {
                    if !st.clipboard.is_empty() {
                        let min = st.clipboard.iter().map(|n| n.start).min().unwrap();
                        // paste right after the current selection, or at the play start
                        let at = cur.iter().enumerate().filter(|(i, _)| st.selection.contains(i)).map(|(_, n)| n.end()).max()
                            .map(|e| e.div_ceil(snap.max(1)) * snap.max(1))
                            .unwrap_or(app.play_from as u32);
                        let mut v = cur.clone();
                        st.selection.clear();
                        for n in st.clipboard.clone() {
                            let s = at + (n.start - min);
                            if s < pat_len {
                                v.push(Note { start: s, ..n });
                                st.selection.insert(v.len() - 1);
                            }
                        }
                        new_notes = Some(v);
                    }
                }
                Event::Key { key, pressed: true, modifiers, .. } => {
                    let sel: Vec<usize> = st.selection.iter().copied().collect();
                    match key {
                        Key::Delete | Key::Backspace if !sel.is_empty() => {
                            let s = std::mem::take(&mut st.selection);
                            new_notes = Some(cur.iter().enumerate().filter(|(i, _)| !s.contains(i)).map(|(_, n)| *n).collect());
                        }
                        Key::A if modifiers.command => {
                            st.selection = (0..cur.len()).collect();
                        }
                        Key::D if modifiers.command && !sel.is_empty() => {
                            let lo = sel.iter().map(|&i| cur[i].start).min().unwrap();
                            let hi = sel.iter().map(|&i| cur[i].end()).max().unwrap();
                            let span = (hi - lo).div_ceil(snap.max(1)) * snap.max(1);
                            let mut v = cur.clone();
                            st.selection.clear();
                            for &i in &sel {
                                let n = cur[i];
                                if n.start + span < pat_len {
                                    v.push(Note { start: n.start + span, ..n });
                                    st.selection.insert(v.len() - 1);
                                }
                            }
                            new_notes = Some(v);
                        }
                        Key::Escape => st.selection.clear(),
                        Key::ArrowUp | Key::ArrowDown if !sel.is_empty() => {
                            let d: i32 = if modifiers.shift { 12 } else { 1 } * if key == Key::ArrowUp { 1 } else { -1 };
                            let mut v = cur.clone();
                            for &i in &sel {
                                v[i].key = (v[i].key as i32 + d).clamp(0, 127) as u8;
                            }
                            if let Some(&i) = sel.first() {
                                previews.push(Cmd::NoteOn { chan: chan_id, key: v[i].key, vel: v[i].vel });
                                previews.push(Cmd::NoteOff { chan: chan_id, key: v[i].key });
                            }
                            new_notes = Some(v);
                        }
                        Key::ArrowLeft | Key::ArrowRight if !sel.is_empty() => {
                            let d = snap.max(1) as i64 * if key == Key::ArrowRight { 1 } else { -1 };
                            let mut v = cur.clone();
                            let ok = sel.iter().all(|&i| {
                                let s = v[i].start as i64 + d;
                                s >= 0 && s < pat_len as i64
                            });
                            if ok {
                                for &i in &sel {
                                    v[i].start = (v[i].start as i64 + d) as u32;
                                }
                                new_notes = Some(v);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }

    if let Some(v) = new_notes {
        if let Some(p) = app.project.pattern_mut(pat_id) {
            p.notes.insert(chan_id, v);
        }
    }
    for c in previews {
        app.audio.send(c);
    }
}

pub fn pattern_length_control(app: &mut App, ui: &mut egui::Ui) {
    let pat_id = app.sel_pattern;
    let Some(p) = app.project.pattern_mut(pat_id) else { return };
    ui.label(egui::RichText::new("LENGTH").color(LAVENDER));
    let mut beats = p.len / PPQ;
    if ui.button("-").clicked() && beats > 1 {
        beats = if beats > 4 { beats - 4 } else { beats - 1 };
    }
    let r = ui.add(egui::DragValue::new(&mut beats).range(1..=256).speed(0.2).custom_formatter(|v, _| {
        let b = v as u32;
        if b % 4 == 0 { format!("{} BAR{}", b / 4, if b == 4 { "" } else { "S" }) } else { format!("{b} BEATS") }
    }));
    let _ = r;
    if ui.button("+").clicked() {
        beats = if beats >= 4 { beats + 4 } else { beats + 1 };
    }
    p.len = beats.max(1) * PPQ;
}
