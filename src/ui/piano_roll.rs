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
    /// move mode: the selection follows the finger's movement from `from`, wherever it is on screen
    Relative { origin: Vec<(usize, Note)>, anchor: Note, from: Pos2, last_key: u8, moved: bool },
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
    preview: Vec<(u32, u8)>,
    pub brush: Brush,
    /// touch: hold a note to enter move mode (drag anywhere, tap to finish)
    pub move_mode: bool,
    /// touch: where/when a note was pressed (to detect a hold)
    hold: Option<(f64, Pos2)>,
    /// touch: notes before this gesture, restored if a second finger turns it into a pan/zoom
    touch_undo: Option<Vec<Note>>,
}

/// What a click in the piano roll draws: one note or a whole chord.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Brush {
    Single,
    Triad,
    Seventh,
    Major,
    Minor,
    Power,
    Octave,
}

impl Brush {
    pub const ALL: [Brush; 7] = [Brush::Single, Brush::Triad, Brush::Seventh, Brush::Major, Brush::Minor, Brush::Power, Brush::Octave];
    pub fn label(self) -> &'static str {
        match self {
            Brush::Single => "SINGLE NOTE",
            Brush::Triad => "TRIAD (IN SCALE)",
            Brush::Seventh => "7TH (IN SCALE)",
            Brush::Major => "MAJOR",
            Brush::Minor => "MINOR",
            Brush::Power => "POWER (5TH)",
            Brush::Octave => "OCTAVE",
        }
    }
    /// Keys to place when clicking `root`. Triad/7th follow the scale when one is set.
    pub fn keys(self, root: u8, scale: &ScaleSettings) -> Vec<u8> {
        let fixed = |iv: &[i32]| iv.iter().map(|i| (root as i32 + i).clamp(0, 127) as u8).collect::<Vec<u8>>();
        let in_scale = scale.kind != ScaleKind::Off;
        match self {
            Brush::Single => vec![root],
            Brush::Triad if in_scale => vec![root, scale.degree_above(root, 2), scale.degree_above(root, 4)],
            Brush::Seventh if in_scale => vec![root, scale.degree_above(root, 2), scale.degree_above(root, 4), scale.degree_above(root, 6)],
            Brush::Triad | Brush::Major => fixed(&[0, 4, 7]),
            Brush::Seventh => fixed(&[0, 4, 7, 10]),
            Brush::Minor => fixed(&[0, 3, 7]),
            Brush::Power => fixed(&[0, 7]),
            Brush::Octave => fixed(&[0, 12]),
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            scroll_x: 0.0,
            top_key: 88.0,
            zoom: 18.0 / STEP as f32,
            // finger-sized rows on touch screens (pinch to change)
            key_h: if crate::platform::mobile() { 20.0 } else { 12.0 },
            selection: HashSet::new(),
            drag: None,
            last_len: STEP * 2,
            last_vel: 100,
            clipboard: vec![],
            erasing: false,
            ghosts: true,
            preview: vec![],
            brush: Brush::Single,
            move_mode: false,
            hold: None,
            touch_undo: None,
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
    let scale = app.project.scale;
    let scale_on = scale.kind != ScaleKind::Off && !is_drums;
    let playing = app.is_playing();

    // ------------------------------------------------------------ toolbar
    let toolbar = super::toolbar_row(ui, "pr_toolbar", |ui| {
        super::mobile::tool_buttons(app, ui, false);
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
        if !is_drums {
            ui.separator();
            let sc = &mut app.project.scale;
            let label = if sc.kind == ScaleKind::Off { "SCALE: OFF".to_string() } else { format!("{} {}", NOTE_NAMES[sc.root as usize % 12], sc.kind.label()) };
            let r = egui::ComboBox::from_id_salt("scale").selected_text(label).width(120.0).show_ui(ui, |ui| {
                ui.label(egui::RichText::new("ROOT").color(LAVENDER));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                    for (i, n) in NOTE_NAMES.iter().enumerate() {
                        if chip_button(ui, sc.root as usize == i, YELLOW, *n).clicked() {
                            sc.root = i as u8;
                            if sc.kind == ScaleKind::Off {
                                sc.kind = ScaleKind::Major;
                            }
                        }
                    }
                });
                ui.label(egui::RichText::new("SCALE").color(LAVENDER));
                for k in ScaleKind::ALL {
                    ui.selectable_value(&mut sc.kind, k, k.label());
                }
            });
            super::mark(ui, "pr_scale", r.response.rect);
            r.response.on_hover_text("HIGHLIGHT THE NOTES OF A KEY IN THE PIANO ROLL");
            if sc.kind != ScaleKind::Off {
                let lock = chip_button(ui, sc.lock, YELLOW, "LOCK").on_hover_text("SNAP NEW AND MOVED NOTES INTO THE SCALE");
                super::mark(ui, "pr_scale", lock.rect);
                if lock.clicked() {
                    sc.lock = !sc.lock;
                }
            }
            let brush = &mut app.pr.brush;
            let r = egui::ComboBox::from_id_salt("brush")
                .selected_text(if *brush == Brush::Single { "CHORD: OFF".to_string() } else { format!("CHORD: {}", brush.label()) })
                .width(110.0)
                .show_ui(ui, |ui| {
                    for b in Brush::ALL {
                        ui.selectable_value(brush, b, b.label());
                    }
                });
            super::mark(ui, "pr_chord", r.response.rect);
            r.response.on_hover_text("CLICKING PLACES A WHOLE CHORD. TRIAD/7TH USE THE SCALE'S CHORDS");
        }
        ui.separator();
        ui.label(egui::RichText::new("VEL").color(LAVENDER));
        let mut v = app.pr.last_vel as i32;
        if ui.add(egui::DragValue::new(&mut v).range(1..=127)).on_hover_text("VELOCITY FOR NEW NOTES").changed() {
            app.pr.last_vel = v as u8;
        }
    });

    super::mark(ui, "pr_toolbar", toolbar);

    // ------------------------------------------------------------ layout
    let avail = ui.available_rect_before_wrap();
    let (full, resp) = ui.allocate_exact_size(avail.size(), Sense::click_and_drag());
    let kb_w = 46.0;
    let ruler_h = 16.0;
    let vel_h = if crate::platform::mobile() { 40.0 } else { 64.0 };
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
    if let Some(mt) = ui.input(|i| i.multi_touch()).filter(|_| resp.contains_pointer() || st.touch_undo.is_some()) {
        // two fingers: pan (and pinch, below) instead of editing
        st.scroll_x = (st.scroll_x - mt.translation_delta.x / st.zoom).max(0.0);
        st.top_key = (st.top_key + mt.translation_delta.y / kh).clamp(12.0, 127.0);
        // vertical pinch = taller / shorter rows
        st.key_h = (st.key_h * mt.zoom_delta_2d.y.clamp(0.8, 1.25)).clamp(8.0, 40.0);
    }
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
        let c = if is_drums {
            if k % 2 == 0 { NIGHT } else { BLACK }
        } else if scale_on {
            if scale.is_root(k) { mix(NIGHT, DARK_PURPLE, 0.55) } else if scale.contains(k) { mix(NIGHT, DARK_BLUE, 0.6) } else { BLACK }
        } else if is_black(k) {
            BLACK
        } else {
            NIGHT
        };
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
        } else {
            if is_black(k) {
                painter.rect_filled(r, 0.0, BLACK);
            } else {
                painter.rect_filled(r, 0.0, LIGHT_GREY);
                if k % 12 == 0 {
                    painter.text(pos2(r.right() - 6.0, r.center().y), Align2::RIGHT_CENTER, note_name(k), f.clone(), BLACK);
                }
            }
            if scale_on && scale.contains(k) {
                let m = Rect::from_min_max(pos2(r.right() - 4.0, r.top() + 1.0), pos2(r.right(), r.bottom() - 1.0));
                painter.rect_filled(m, 0.0, if scale.is_root(k) { PINK } else { GREEN });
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
    let (mut pressed1, mut pressed2, mut down1, mut down2, mut mods) = (pressed1, pressed2, down1, down2, mods);
    let touch = crate::platform::mobile();
    let mut new_notes: Option<Vec<Note>> = None;
    let mut previews: Vec<Cmd> = vec![];
    if touch && ui.input(|i| i.multi_touch()).is_some() {
        // a second finger landed: this is a pan/zoom, undo whatever the first one started
        if let Some(orig) = st.touch_undo.take() {
            new_notes = Some(orig);
        }
        if st.drag.is_some() {
            st.drag = None;
            for (c, k) in st.preview.drain(..) {
                previews.push(Cmd::NoteOff { chan: c, key: k });
            }
        }
        st.erasing = false;
        st.hold = None;
        (pressed1, pressed2, down1, down2) = (false, false, false, false);
    } else if touch && !down1 && !down2 {
        st.touch_undo = None;
    }
    if touch && pressed1 && hover.is_some_and(|p| full.contains(p)) && resp.hovered() {
        st.touch_undo = Some(notes.clone());
    }
    let over_grid = hover.is_some_and(|p| grid.contains(p));
    super::mobile::remap(app.mob.tool, touch && !st.move_mode && (over_grid || st.erasing), &mut pressed1, &mut pressed2, &mut down1, &mut down2, &mut mods);
    let in_rect = |r: Rect| hover.is_some_and(|p| r.contains(p)) && resp.hovered();
    let hit_note = |p: Pos2, st: &State| -> Option<usize> {
        let t = t_of(p.x, st);
        let k = k_of(p.y, st);
        notes.iter().enumerate().rev().find(|(_, n)| n.key == k && (n.start as f64) <= t && t < (n.end() as f64).max(n.start as f64 + 3.0 / st.zoom as f64)).map(|(i, _)| i)
    };
    // ------------------------------------------------------------ move mode (touch)
    if st.move_mode {
        if st.selection.is_empty() {
            st.move_mode = false;
        } else if pressed1 && hover.is_some_and(|p| full.contains(p)) && resp.hovered() {
            let p = hover.unwrap();
            let origin: Vec<(usize, Note)> = st.selection.iter().filter_map(|&j| notes.get(j).map(|n| (j, *n))).collect();
            if let Some(&(_, anchor)) = origin.first() {
                st.drag = Some(Drag::Relative { origin, anchor, from: p, last_key: anchor.key, moved: false });
                previews.push(Cmd::NoteOn { chan: chan_id, key: anchor.key, vel: anchor.vel });
                st.preview.push((chan_id, anchor.key));
            }
            pressed1 = false; // don't add notes while moving
        } else {
            pressed1 = false;
        }
    }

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
                        if touch {
                            st.hold = Some((ui.input(|i| i.time), p));
                        }
                        if x_of(n.end() as f64, st) - p.x < 6.0 {
                            st.drag = Some(Drag::Resize { origin, anchor: n });
                        } else {
                            st.drag = Some(Drag::Move { origin, anchor: n, grab_dt: t as i64 - n.start as i64, last_key: n.key });
                            st.last_len = n.len;
                            st.last_vel = n.vel;
                        }
                        previews.push(Cmd::NoteOn { chan: chan_id, key: n.key, vel: n.vel });
                        st.preview.push((chan_id, n.key));
                    }
                } else if mods.shift || mods.command {
                    st.drag = Some(Drag::Select { from: p });
                } else {
                    let start = snap_floor(t, snap);
                    if start < pat_len {
                        let len = if is_drums { snap.max(STEP).min(st.last_len) } else { st.last_len };
                        let root = if is_drums { k } else { scale.snap(k) };
                        let keys: Vec<u8> = if is_drums { vec![k] } else { st.brush.keys(root, &scale) };
                        let mut v = notes.clone();
                        let mut origin = vec![];
                        st.selection.clear();
                        for &key in &keys {
                            let n = Note { start, len, key, vel: st.last_vel };
                            v.push(n);
                            origin.push((v.len() - 1, n));
                            st.selection.insert(v.len() - 1);
                            previews.push(Cmd::NoteOn { chan: chan_id, key, vel: n.vel });
                            st.preview.push((chan_id, key));
                        }
                        let anchor = origin[0].1;
                        new_notes = Some(v);
                        st.drag = Some(Drag::Move { origin, anchor, grab_dt: t as i64 - start as i64, last_key: root });
                    }
                }
            } else if keys.contains(p) {
                let k = k_of(p.y, st);
                st.drag = Some(Drag::Keys(k));
                previews.push(Cmd::NoteOn { chan: chan_id, key: k, vel: 110 });
                st.preview.push((chan_id, k));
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

    // hold a note (without moving) to enter move mode
    if let (Some((t0, p0)), Some(p)) = (st.hold, hover) {
        if !down1 || (p - p0).length() > 10.0 {
            st.hold = None;
        } else if ui.input(|i| i.time) - t0 > 0.4 {
            st.hold = None;
            if let Some(Drag::Move { origin, anchor, .. } | Drag::Resize { origin, anchor }) = st.drag.clone() {
                // put the notes back where they were and follow the finger from here
                let mut v = new_notes.take().unwrap_or_else(|| notes.clone());
                for (i, n) in &origin {
                    if let Some(x) = v.get_mut(*i) {
                        *x = *n;
                    }
                }
                new_notes = Some(v);
                st.move_mode = true;
                st.drag = Some(Drag::Relative { origin, anchor, from: p, last_key: anchor.key, moved: true });
            }
        } else {
            ui.ctx().request_repaint();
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
                            x.key = if is_drums { (n.key as i32 + dk) as u8 } else { scale.snap((n.key as i32 + dk) as u8) };
                        }
                    }
                    let nk = if is_drums { (anchor.key as i32 + dk) as u8 } else { scale.snap((anchor.key as i32 + dk) as u8) };
                    if nk != last_key {
                        previews.push(Cmd::NoteOff { chan: chan_id, key: last_key });
                        previews.push(Cmd::NoteOn { chan: chan_id, key: nk, vel: anchor.vel });
                        st.preview.retain(|&(_, k)| k != last_key);
                        st.preview.push((chan_id, nk));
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
                Drag::Relative { origin, anchor, from, last_key, moved } => {
                    let moved = moved || (p - from).length() > 10.0;
                    let dt_raw = ((p.x - from.x) / st.zoom) as f64;
                    let mut dt = snap_round(anchor.start as f64 + dt_raw, snap) - anchor.start as i64;
                    let mut dk = (-(p.y - from.y) / kh).round() as i32;
                    for (_, n) in &origin {
                        dt = dt.max(-(n.start as i64));
                        dt = dt.min(pat_len as i64 - 1 - n.start as i64);
                        dk = dk.clamp(-(n.key as i32), 127 - n.key as i32);
                    }
                    let mut v = new_notes.take().unwrap_or_else(|| notes.clone());
                    for (i, n) in &origin {
                        if let Some(x) = v.get_mut(*i) {
                            x.start = (n.start as i64 + dt) as u32;
                            x.key = if is_drums { (n.key as i32 + dk) as u8 } else { scale.snap((n.key as i32 + dk) as u8) };
                        }
                    }
                    let nk = if is_drums { (anchor.key as i32 + dk) as u8 } else { scale.snap((anchor.key as i32 + dk) as u8) };
                    let mut lk = last_key;
                    if nk != last_key {
                        previews.push(Cmd::NoteOff { chan: chan_id, key: last_key });
                        previews.push(Cmd::NoteOn { chan: chan_id, key: nk, vel: anchor.vel });
                        st.preview.retain(|&(_, k)| k != last_key);
                        st.preview.push((chan_id, nk));
                        lk = nk;
                    }
                    st.drag = Some(Drag::Relative { origin, anchor, from, last_key: lk, moved });
                    new_notes = Some(v);
                }
                Drag::Keys(k) => {
                    let nk = k_of(p.y, st);
                    if nk != k && keys.contains(p) {
                        previews.push(Cmd::NoteOff { chan: chan_id, key: k });
                        previews.push(Cmd::NoteOn { chan: chan_id, key: nk, vel: 110 });
                        st.preview.retain(|&(_, x)| x != k);
                        st.preview.push((chan_id, nk));
                        st.drag = Some(Drag::Keys(nk));
                    }
                }
            }
        }
    }
    if released1 || (!down1 && st.drag.is_some()) {
        // a tap (no drag) in move mode finishes it
        if let Some(Drag::Relative { moved: false, .. }) = st.drag {
            st.move_mode = false;
        }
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
        for (c, k) in st.preview.drain(..) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chord_brush_follows_scale() {
        let mut s = ScaleSettings { root: 9, kind: ScaleKind::Minor, lock: true }; // A minor
        // D in A minor -> D F A (minor), C -> C E G (major)
        assert_eq!(Brush::Triad.keys(62, &s), vec![62, 65, 69]);
        assert_eq!(Brush::Triad.keys(60, &s), vec![60, 64, 67]);
        // lock snaps C# down to C
        assert_eq!(s.snap(61), 60);
        s.kind = ScaleKind::Off;
        assert_eq!(Brush::Triad.keys(62, &s), vec![62, 66, 69]); // no scale: major
        assert_eq!(s.snap(61), 61);
    }
}
