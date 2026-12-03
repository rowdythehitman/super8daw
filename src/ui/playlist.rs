//! Playlist: arrange pattern clips on a timeline (FL style: any pattern on any lane).

use super::theme::*;
use super::App;
use crate::engine::Cmd;
use crate::project::*;
use eframe::egui::{self, pos2, vec2, Align2, CursorIcon, PointerButton, Rect, Sense, Stroke, StrokeKind};

#[derive(Clone, Copy)]
struct ClipDrag {
    idx: usize,
    grab_dt: i64,
    grab_lane: i64,
    orig: Clip,
    resize: bool,
}

pub struct State {
    scroll_x: f32,
    scroll_y: f32,
    zoom: f32,
    lane_h: f32,
    drag: Option<ClipDrag>,
    erasing: bool,
    /// ruler press: (anchor tick, press x) — a click seeks, a drag draws the loop region
    ruler_drag: Option<(u32, f32)>,
}

impl Default for State {
    fn default() -> Self {
        Self { scroll_x: 0.0, scroll_y: 0.0, zoom: 48.0 / BAR as f32, lane_h: 36.0, drag: None, erasing: false, ruler_drag: None }
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let f = font(&app.sizes);
    let snap = app.snap.ticks().max(PPQ);
    let playing = app.is_playing();

    super::toolbar_row(ui, "pl_toolbar", |ui| {
        super::mobile::tool_buttons(app, ui, false);
        ui.label(egui::RichText::new("PLAYLIST").color(BLUE));
        ui.separator();
        let sel = app.project.pattern(app.sel_pattern);
        if let Some(p) = sel {
            ui.label(egui::RichText::new("CLICK TO PLACE:").color(LAVENDER));
            let (r, _) = ui.allocate_exact_size(vec2(8.0, ui.spacing().interact_size.y), Sense::hover());
            ui.painter().rect_filled(r, 0.0, pico(p.color));
            ui.label(egui::RichText::new(&p.name).color(WHITE));
        }
        ui.separator();
        let len = app.project.song_len();
        ui.label(egui::RichText::new(format!("SONG: {} BARS", len / BAR)).color(LAVENDER));
        let secs = len as f32 / PPQ as f32 * 60.0 / app.project.bpm;
        ui.label(egui::RichText::new(format!("({}:{:02})", (secs / 60.0) as u32, secs as u32 % 60)).color(LAVENDER));
        ui.separator();
        if ui.button("-").on_hover_text("ZOOM OUT (CTRL+WHEEL)").clicked() {
            app.pl.zoom = (app.pl.zoom / 1.25).max(4.0 / BAR as f32);
        }
        if ui.button("+").on_hover_text("ZOOM IN").clicked() {
            app.pl.zoom = (app.pl.zoom * 1.25).min(400.0 / BAR as f32);
        }
        ui.separator();
        let has_loop = app.project.loop_region.is_some();
        let lr = chip_button(ui, app.project.loop_on && has_loop, YELLOW, "LOOP")
            .on_hover_text("DRAG ACROSS THE RULER TO SET A LOOP REGION. CLICK HERE TO TURN IT ON/OFF");
        if lr.clicked() {
            if has_loop {
                app.project.loop_on = !app.project.loop_on;
            } else {
                app.set_status("DRAG ACROSS THE PLAYLIST RULER TO MAKE A LOOP REGION");
            }
        }
        super::mark(ui, "pl_loop", lr.rect);
        if has_loop && ui.button("CLEAR").on_hover_text("REMOVE THE LOOP REGION").clicked() {
            app.project.loop_region = None;
            app.project.loop_on = false;
        }
        ui.separator();
        if crate::platform::mobile() {
            ui.label(egui::RichText::new("TAP = PLACE  DOUBLE TAP = EDIT  TWO FINGERS = SCROLL / ZOOM").color(LAVENDER));
        } else {
            ui.label(egui::RichText::new("RIGHT CLICK = DELETE  CTRL+DRAG = COPY  DOUBLE CLICK = EDIT").color(LAVENDER));
        }
    });

    let avail = ui.available_rect_before_wrap();
    let (full, resp) = ui.allocate_exact_size(avail.size(), Sense::click_and_drag());
    let head_w = 54.0;
    let ruler_h = 18.0;
    let area = Rect::from_min_max(pos2(full.left() + head_w, full.top() + ruler_h), full.max);
    let ruler = Rect::from_min_max(pos2(area.left(), full.top()), pos2(full.right(), area.top()));
    super::mark(ui, "pl_canvas", area);
    super::mark(ui, "pl_ruler", ruler);
    let heads = Rect::from_min_max(pos2(full.left(), area.top()), pos2(area.left(), full.bottom()));
    let painter = ui.painter_at(full);
    let st = &mut app.pl;
    let lh = st.lane_h;

    // scrolling / zoom
    if let Some(mt) = ui.input(|i| i.multi_touch()).filter(|_| resp.contains_pointer()) {
        st.scroll_x = (st.scroll_x - mt.translation_delta.x / st.zoom).max(0.0);
        st.scroll_y = (st.scroll_y - mt.translation_delta.y).max(0.0);
    }
    if resp.hovered() {
        let (scroll, zoom, shift) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.modifiers.shift));
        if zoom != 1.0 {
            let px = ui.input(|i| i.pointer.hover_pos()).map(|p| p.x).unwrap_or(area.center().x);
            let t_at = (px - area.left()) / st.zoom + st.scroll_x;
            st.zoom = (st.zoom * zoom).clamp(4.0 / BAR as f32, 400.0 / BAR as f32);
            st.scroll_x = (t_at - (px - area.left()) / st.zoom).max(0.0);
        } else {
            let (dx, dy) = if shift && scroll.x == 0.0 { (scroll.y, 0.0) } else { (scroll.x, scroll.y) };
            st.scroll_x = (st.scroll_x - dx / st.zoom).max(0.0);
            st.scroll_y = (st.scroll_y - dy).max(0.0);
        }
    }
    let max_lane = app.project.clips.iter().map(|c| c.lane).max().unwrap_or(0);
    let lanes = (max_lane + 4).max(((area.height() + st.scroll_y) / lh) as u32 + 1);

    let x_of = |t: f64, st: &State| area.left() + (t as f32 - st.scroll_x) * st.zoom;
    let t_of = |x: f32, st: &State| ((x - area.left()) / st.zoom + st.scroll_x) as f64;
    let y_of = |lane: u32, st: &State| area.top() + lane as f32 * lh - st.scroll_y;
    let lane_of = |y: f32, st: &State| ((y - area.top() + st.scroll_y) / lh).floor().max(0.0) as i64;

    // background
    painter.rect_filled(area, 0.0, BLACK);
    for l in 0..lanes {
        let y = y_of(l, st);
        if y > area.bottom() || y + lh < area.top() {
            continue;
        }
        let r = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), lh));
        painter.rect_filled(r.intersect(area), 0.0, if l % 2 == 0 { NIGHT } else { BLACK });
        let hr = Rect::from_min_size(pos2(heads.left(), y), vec2(heads.width() - 2.0, lh - 1.0)).intersect(heads);
        painter.rect_filled(hr, 0.0, DARK_BLUE);
        painter.with_clip_rect(heads).text(pos2(hr.left() + 4.0, y + lh / 2.0), Align2::LEFT_CENTER, format!("TRK {}", l + 1), f.clone(), LAVENDER);
    }
    let t0 = st.scroll_x as f64;
    let t1 = t_of(area.right(), st);
    let beat_px = st.zoom * PPQ as f32;
    let mut t = (t0 as u32 / PPQ) * PPQ;
    while (t as f64) <= t1 {
        let x = x_of(t as f64, st);
        if t % BAR == 0 || beat_px > 10.0 {
            let c = if t % (BAR * 4) == 0 { DARK_GREY } else if t % BAR == 0 { DARK_BLUE } else { mix(BLACK, DARK_BLUE, 0.4) };
            painter.line_segment([pos2(x, area.top()), pos2(x, area.bottom())], Stroke::new(1.0, c));
        }
        t += PPQ;
    }
    // ruler
    painter.rect_filled(ruler, 0.0, DEEP);
    let label_every = if st.zoom * BAR as f32 >= 28.0 { 1 } else if st.zoom * BAR as f32 >= 10.0 { 4 } else { 8 };
    let mut b = (t0 as u32 / BAR) * BAR;
    while (b as f64) <= t1 {
        let bar = b / BAR;
        let x = x_of(b as f64, st);
        if bar % label_every == 0 {
            painter.line_segment([pos2(x, ruler.top() + 4.0), pos2(x, ruler.bottom())], Stroke::new(1.0, LAVENDER));
            painter.text(pos2(x + 3.0, ruler.center().y), Align2::LEFT_CENTER, format!("{}", bar + 1), f.clone(), PEACH);
        }
        b += BAR;
    }
    if let Some((a, b)) = app.project.loop_region {
        let (xa, xb) = (x_of(a as f64, st), x_of(b as f64, st));
        let on = app.project.loop_on;
        let band = Rect::from_min_max(pos2(xa.max(ruler.left()), ruler.top()), pos2(xb.min(ruler.right()), ruler.bottom()));
        if band.width() > 0.0 {
            painter.rect_filled(band, 0.0, if on { egui::Color32::from_rgba_unmultiplied(255, 236, 39, 90) } else { egui::Color32::from_rgba_unmultiplied(131, 118, 156, 70) });
            let col = if on { YELLOW } else { LAVENDER };
            painter.line_segment([pos2(xa, ruler.top()), pos2(xa, area.bottom())], Stroke::new(1.0, dim(col, if on { 0.8 } else { 0.4 })));
            painter.line_segment([pos2(xb, ruler.top()), pos2(xb, area.bottom())], Stroke::new(1.0, dim(col, if on { 0.8 } else { 0.4 })));
            if on {
                painter.rect_filled(Rect::from_min_max(pos2(xa.max(area.left()), area.top()), pos2(xb.min(area.right()), area.bottom())), 0.0, egui::Color32::from_rgba_unmultiplied(255, 236, 39, 10));
            }
        }
    }
    let song_end = app.project.song_len();
    let ex = x_of(song_end as f64, st);
    if ex > area.left() && ex < area.right() {
        painter.line_segment([pos2(ex, ruler.top()), pos2(ex, area.bottom())], Stroke::new(1.0, DARK_RED));
    }

    // clips
    let clips = app.project.clips.clone();
    for (ci, c) in clips.iter().enumerate() {
        let Some(pat) = app.project.pattern(c.pattern) else { continue };
        let x0 = x_of(c.start as f64, st);
        let x1 = x_of(c.end() as f64, st);
        let y = y_of(c.lane, st);
        if x1 < area.left() || x0 > area.right() || y > area.bottom() || y + lh < area.top() {
            continue;
        }
        let r = Rect::from_min_max(pos2(x0, y + 1.0), pos2(x1 - 1.0, y + lh - 1.0));
        let col = pico(pat.color);
        let dragging = st.drag.is_some_and(|d| d.idx == ci);
        let p = painter.with_clip_rect(area);
        p.rect_filled(r, 0.0, dim(col, 0.35));
        let head = Rect::from_min_size(r.min, vec2(r.width(), 11.0));
        p.rect_filled(head, 0.0, col);
        p.with_clip_rect(r.intersect(area)).text(pos2(r.left() + 3.0, head.center().y + 0.5), Align2::LEFT_CENTER, &pat.name, f.clone(), BLACK);
        // mini note preview (repeats if the clip is longer than the pattern)
        let body = Rect::from_min_max(pos2(r.left(), head.bottom() + 1.0), pos2(r.right(), r.bottom() - 1.0));
        let all: Vec<&Note> = pat.notes.values().flatten().collect();
        if !all.is_empty() && body.height() > 4.0 {
            let lo = all.iter().map(|n| n.key).min().unwrap() as f32;
            let hi = all.iter().map(|n| n.key).max().unwrap() as f32;
            let span = (hi - lo).max(1.0);
            let plen = pat.len.max(1);
            let mut rep = 0u32;
            while c.start + rep < c.end() {
                for n in &all {
                    let s = c.start + rep + n.start;
                    if s >= c.end() || n.start >= plen {
                        continue;
                    }
                    let e = (s + n.len.min(plen - n.start)).min(c.end());
                    let ny = body.bottom() - 2.0 - (n.key as f32 - lo) / span * (body.height() - 4.0);
                    p.with_clip_rect(body.intersect(area)).line_segment([pos2(x_of(s as f64, st), ny), pos2(x_of(e as f64, st).max(x_of(s as f64, st) + 1.0), ny)], Stroke::new(1.0, mix(col, WHITE, 0.4)));
                }
                rep += plen;
            }
            // repeat markers
            let mut m = plen;
            while c.start + m < c.end() {
                let mx = x_of((c.start + m) as f64, st);
                p.line_segment([pos2(mx, body.top()), pos2(mx, body.bottom())], Stroke::new(1.0, dim(col, 0.7)));
                m += plen;
            }
        }
        let outline = if dragging { WHITE } else if c.pattern == app.sel_pattern { mix(col, WHITE, 0.6) } else { dim(col, 0.6) };
        p.rect_stroke(r, 0.0, Stroke::new(1.0, outline), StrokeKind::Inside);
    }

    // playhead (+ follow while playing)
    let pos = app.audio.shared.pos();
    if app.song_mode && playing && st.drag.is_none() {
        let x = x_of(pos, st);
        if x > area.right() - 20.0 || x < area.left() {
            st.scroll_x = (pos as f32 - 2.0 * BAR as f32).max(0.0);
        }
    }
    if app.song_mode {
        let ph = if playing { pos } else { app.play_from };
        let x = x_of(ph, st);
        if x >= area.left() && x <= area.right() {
            painter.line_segment([pos2(x, ruler.top()), pos2(x, area.bottom())], Stroke::new(1.0, YELLOW));
            painter.text(pos2(x, ruler.top() + 4.0), Align2::CENTER_CENTER, "\u{25BC}", f.clone(), YELLOW);
        }
    }

    // ------------------------------------------------------------ interaction
    let (hover, pressed1, pressed2, down1, down2, dbl, mods) = ui.input(|i| {
        (
            i.pointer.hover_pos(),
            i.pointer.button_pressed(PointerButton::Primary),
            i.pointer.button_pressed(PointerButton::Secondary),
            i.pointer.button_down(PointerButton::Primary),
            i.pointer.button_down(PointerButton::Secondary),
            i.pointer.button_double_clicked(PointerButton::Primary),
            i.modifiers,
        )
    });
    let (mut pressed1, mut pressed2, mut down1, mut down2, mut mods) = (pressed1, pressed2, down1, down2, mods);
    let touch = crate::platform::mobile();
    if touch && ui.input(|i| i.multi_touch()).is_some() {
        // two fingers = scroll/zoom, never place or move clips
        st.drag = None;
        st.erasing = false;
        (pressed1, pressed2, down1, down2) = (false, false, false, false);
    }
    let over = hover.is_some_and(|p| area.contains(p));
    super::mobile::remap(app.mob.tool, touch && (over || st.erasing), &mut pressed1, &mut pressed2, &mut down1, &mut down2, &mut mods);
    let hit = |p: egui::Pos2, st: &State, clips: &[Clip]| -> Option<usize> {
        let t = t_of(p.x, st);
        let l = lane_of(p.y, st);
        clips.iter().enumerate().rev().find(|(_, c)| c.lane as i64 == l && (c.start as f64) <= t && t < c.end() as f64).map(|(i, _)| i)
    };
    let mut cmds = vec![];
    let mut new_clips: Option<Vec<Clip>> = None;
    let mut select_pat: Option<u32> = None;
    let mut open_pat: Option<u32> = None;

    if let Some(p) = hover.filter(|_| resp.hovered()) {
        if area.contains(p) && st.drag.is_none() {
            if let Some(i) = hit(p, st, &clips) {
                let near_end = x_of(clips[i].end() as f64, st) - p.x < 6.0;
                ui.ctx().set_cursor_icon(if near_end { CursorIcon::ResizeHorizontal } else { CursorIcon::Grab });
            }
        }
        if dbl && area.contains(p) {
            if let Some(i) = hit(p, st, &clips) {
                open_pat = Some(clips[i].pattern);
            }
        }
        if pressed1 {
            if area.contains(p) {
                let t = t_of(p.x, st);
                let lane = lane_of(p.y, st);
                if let Some(i) = hit(p, st, &clips) {
                    let c = clips[i];
                    select_pat = Some(c.pattern);
                    let near_end = x_of(c.end() as f64, st) - p.x < 6.0;
                    let mut idx = i;
                    if mods.command && !near_end {
                        let mut v = clips.clone();
                        v.push(c);
                        idx = v.len() - 1;
                        new_clips = Some(v);
                    }
                    st.drag = Some(ClipDrag { idx, grab_dt: t as i64 - c.start as i64, grab_lane: lane - c.lane as i64, orig: c, resize: near_end });
                } else if let Some(pat) = app.project.pattern(app.sel_pattern) {
                    let start = ((t.max(0.0) as u32) / snap) * snap;
                    let c = Clip { pattern: pat.id, lane: lane as u32, start, len: pat.len.max(STEP) };
                    let mut v = clips.clone();
                    v.push(c);
                    let idx = v.len() - 1;
                    new_clips = Some(v);
                    st.drag = Some(ClipDrag { idx, grab_dt: t as i64 - start as i64, grab_lane: 0, orig: c, resize: false });
                }
            } else if ruler.contains(p) {
                let t = (t_of(p.x, st).max(0.0) as u32) / PPQ * PPQ;
                st.ruler_drag = Some((t, p.x));
            }
        }
        if pressed2 && area.contains(p) {
            st.erasing = true;
        }
        if pressed2 && ruler.contains(p) && app.project.loop_region.is_some() {
            app.project.loop_on = !app.project.loop_on;
        }
    }
    if let Some((anchor, x0)) = st.ruler_drag {
        let px = hover.map(|p| p.x).unwrap_or(x0);
        let dragged = (px - x0).abs() > 4.0;
        if down1 {
            if dragged {
                let t = ((t_of(px, st).max(0.0) / PPQ as f64).round() as u32) * PPQ;
                let (a, b) = (anchor.min(t), anchor.max(t));
                if b > a {
                    app.project.loop_region = Some((a, b));
                    app.project.loop_on = true;
                }
            }
        } else {
            if !dragged {
                app.play_from = anchor as f64;
                if !app.song_mode {
                    app.song_mode = true;
                    cmds.push(Cmd::SetMode(crate::engine::PlayMode::Song));
                }
                cmds.push(Cmd::Seek(anchor as f64));
            }
            st.ruler_drag = None;
        }
    }
    if st.erasing {
        if down2 {
            if let Some(i) = hover.and_then(|p| hit(p, st, &clips)) {
                let mut v = clips.clone();
                v.remove(i);
                new_clips = Some(v);
            }
        } else {
            st.erasing = false;
        }
    }
    if let Some(d) = st.drag {
        if down1 {
            if let Some(p) = hover {
                let mut v = new_clips.clone().unwrap_or_else(|| clips.clone());
                if let Some(c) = v.get_mut(d.idx) {
                    let t = t_of(p.x, st);
                    if d.resize {
                        let end = ((t / snap as f64).round() as i64 * snap as i64).max(d.orig.start as i64 + snap as i64);
                        c.len = (end - d.orig.start as i64) as u32;
                    } else {
                        let s = (((t - d.grab_dt as f64) / snap as f64).round() as i64 * snap as i64).max(0);
                        c.start = s as u32;
                        c.lane = (lane_of(p.y, st) - d.grab_lane).max(0) as u32;
                    }
                }
                if v != clips {
                    new_clips = Some(v);
                }
            }
        } else {
            st.drag = None;
        }
    }

    // patterns dragged in from the library
    if let Some(pd) = resp.dnd_hover_payload::<super::PatternDrag>() {
        if let (Some(p), Some(pat)) = (hover, app.project.pattern(pd.0)) {
            if area.contains(p) {
                let start = ((t_of(p.x, st).max(0.0) as u32) / snap) * snap;
                let lane = lane_of(p.y, st).max(0) as u32;
                let r = Rect::from_min_max(pos2(x_of(start as f64, st), y_of(lane, st) + 1.0), pos2(x_of((start + pat.len) as f64, st), y_of(lane, st) + lh - 1.0));
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, pico(pat.color)), StrokeKind::Inside);
            }
        }
    }
    if let Some(pd) = resp.dnd_release_payload::<super::PatternDrag>() {
        if let (Some(p), Some(pat)) = (hover, app.project.pattern(pd.0)) {
            if area.contains(p) {
                let start = ((t_of(p.x, st).max(0.0) as u32) / snap) * snap;
                let lane = lane_of(p.y, st).max(0) as u32;
                let mut v = new_clips.take().unwrap_or_else(|| clips.clone());
                v.push(Clip { pattern: pat.id, lane, start, len: pat.len.max(STEP) });
                new_clips = Some(v);
                select_pat = Some(pat.id);
            }
        }
    }

    if let Some(v) = new_clips {
        app.project.clips = v;
    }
    if let Some(id) = select_pat {
        app.select_pattern(id);
    }
    if let Some(id) = open_pat {
        app.select_pattern(id);
        // pick a channel that actually has notes in this pattern
        if let Some(p) = app.project.pattern(id) {
            if p.notes_for(app.sel_chan).is_empty() {
                if let Some((&cid, _)) = p.notes.iter().find(|(_, n)| !n.is_empty()) {
                    app.select_channel(cid);
                }
            }
        }
        app.view = super::View::Pattern;
    }
    for c in cmds {
        app.audio.send(c);
    }
}
