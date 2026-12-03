//! Touch-screen UI (phones / tablets, or `SUPER8_MOBILE=1` on desktop):
//!
//! * a floating button (bottom right) that opens a **radial menu**: tap it and
//!   tap an item, or press it and slide round the ring, releasing on an item
//! * big **pop-up sheets** for the menus (FILE, EDIT, VIEW, SETTINGS)
//! * an **on-screen keyboard** (KEYS) with real multi-touch
//! * **touch tools** (DRAW / ERASE / SELECT) standing in for right-click and shift
//! * the Android **back button**

use super::theme::*;
use super::{App, ExportDialog, View};
use crate::engine::Cmd;
use crate::export::Format;
use crate::input::{InputEvent, InputSource};
use crate::platform;
use crate::presets;
use crate::project::*;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Event, Id, Key, LayerId, Order, Pos2, Rect, RichText, Sense, Stroke, TouchPhase};

/// What a single finger does in the piano roll / playlist / drum grid.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tool {
    #[default]
    Draw,
    Erase,
    /// box-select (piano roll) / accent (drum grid)
    Select,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sheet {
    File,
    Recent,
    Demos,
    Edit,
    View,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Item {
    Play,
    Rec,
    Undo,
    Redo,
    PatSong,
    Keys,
    Tool,
    Library,
    View,
    Edit,
    File,
    Settings,
}

const ITEMS: [Item; 12] = [
    Item::Play,
    Item::Rec,
    Item::Undo,
    Item::Redo,
    Item::PatSong,
    Item::Keys,
    Item::Tool,
    Item::Library,
    Item::View,
    Item::Edit,
    Item::File,
    Item::Settings,
];

struct Ring {
    center: Pos2,
    hot: Option<usize>,
    /// a finger is down (opened by pressing the button, or pressed again on the ring)
    held: bool,
    press: Pos2,
    moved: bool,
}

#[derive(Default)]
pub struct State {
    pub tool: Tool,
    pub library: bool,
    pub keys: bool,
    pub sheet: Option<Sheet>,
    ring: Option<Ring>,
    /// synthetic key events (EDIT sheet: copy, paste...) for the next frame
    pub inject: Vec<Event>,
    /// where the floating button sits (bottom right of the editing area)
    pub anchor: Option<Rect>,
    // on-screen keyboard
    touches: Vec<(u64, u8)>,
    mouse_note: Option<u8>,
    saw_touch: bool,
    // platform state we only poke on change
    kb_visible: bool,
    screen_on: bool,
}

impl State {
    pub fn ring_open(&self) -> bool {
        self.ring.is_some()
    }
}

/// Bundled example songs (also in demo_projects/), so a phone has something to open.
pub const DEMO_SONGS: [(&str, &str); 4] = [
    ("OVERWORLD", include_str!("../../demo_projects/01_overworld.s8")),
    ("FOREST RUINS", include_str!("../../demo_projects/02_forest_ruins.s8")),
    ("BOSS RUSH", include_str!("../../demo_projects/03_boss_rush.s8")),
    ("LO-FI ARCADE", include_str!("../../demo_projects/04_lofi_arcade.s8")),
];

pub fn load_demo(app: &mut App, i: usize) {
    let Some((name, json)) = DEMO_SONGS.get(i) else { return };
    match serde_json::from_str::<Project>(json) {
        Ok(p) => {
            app.load_project(p, None);
            app.saved = None;
            app.set_status(format!("LOADED THE {name} DEMO - PRESS PLAY"));
        }
        Err(e) => app.set_status(format!("DEMO FAILED TO LOAD: {e}")),
    }
}

// ---------------------------------------------------------------- per-frame housekeeping

/// Start of the frame: replay injected events, keep the screen awake while
/// playing, show the soft keyboard when a text field wants it.
pub fn begin_frame(app: &mut App, ctx: &egui::Context) {
    if !app.mob.inject.is_empty() {
        let evs = std::mem::take(&mut app.mob.inject);
        ctx.input_mut(|i| i.events.extend(evs));
    }
    let playing = app.is_playing();
    if playing != app.mob.screen_on {
        app.mob.screen_on = playing;
        platform::set_keep_screen_on(playing);
    }
    let typing = ctx.egui_wants_keyboard_input();
    if typing != app.mob.kb_visible {
        app.mob.kb_visible = typing;
        platform::set_keyboard_visible(typing);
    }
    if ctx.input(|i| i.key_pressed(Key::BrowserBack)) {
        back(app);
    }
}

/// Android back button: close whatever is on top, otherwise offer to quit.
fn back(app: &mut App) {
    if app.mob.ring.take().is_some() {
        return;
    }
    if app.mob.sheet.take().is_some() {
        return;
    }
    if app.pr.move_mode {
        app.pr.move_mode = false;
        return;
    }
    if app.vis.open {
        app.vis.open = false;
        return;
    }
    if app.export_dialog.take().is_some() || app.midi_import.take().is_some() || app.sample_import.take().is_some() {
        return;
    }
    if app.show_help || app.confirm_new || app.confirm_quit {
        app.show_help = false;
        app.confirm_new = false;
        app.confirm_quit = false;
        return;
    }
    if app.tut.active {
        app.tut.active = false;
        return;
    }
    if app.mob.library {
        app.mob.library = false;
        return;
    }
    if app.is_dirty() {
        app.confirm_quit = true;
    } else {
        app.quit_requested = true;
    }
}

// ---------------------------------------------------------------- touch tools

/// DRAW / ERASE / SELECT chips for an editor toolbar. `accent` renames SELECT for the drum grid.
pub fn tool_buttons(app: &mut App, ui: &mut egui::Ui, accent: bool) {
    if !platform::mobile() {
        return;
    }
    for (t, label, col) in [(Tool::Draw, "DRAW", GREEN), (Tool::Erase, "ERASE", RED), (Tool::Select, if accent { "ACCENT" } else { "SELECT" }, YELLOW)] {
        if chip_button(ui, app.mob.tool == t, col, label).clicked() {
            app.mob.tool = t;
        }
    }
    ui.separator();
}

/// Apply the touch tool to raw pointer state: ERASE turns primary into
/// secondary (right-click), SELECT holds shift.
pub fn remap(tool: Tool, active: bool, pressed1: &mut bool, pressed2: &mut bool, down1: &mut bool, down2: &mut bool, mods: &mut egui::Modifiers) {
    if !active {
        return;
    }
    match tool {
        Tool::Draw => {}
        Tool::Erase => {
            *pressed2 |= *pressed1;
            *down2 |= *down1;
            *pressed1 = false;
            *down1 = false;
        }
        Tool::Select => mods.shift = true,
    }
}

// ---------------------------------------------------------------- floating button + radial menu

const FAB_R: f32 = 26.0;
const RING_R: f32 = 128.0;
const ITEM_R: f32 = 31.0;
const DEAD: f32 = 46.0;

fn fab_center(app: &App, ctx: &egui::Context) -> Pos2 {
    let area = app.mob.anchor.unwrap_or_else(|| ctx.content_rect());
    pos2(area.right() - FAB_R - 14.0, area.bottom() - FAB_R - 14.0)
}

fn item_pos(center: Pos2, i: usize) -> Pos2 {
    let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::TAU / ITEMS.len() as f32;
    center + vec2(a.cos(), a.sin()) * RING_R
}

fn item_at_angle(center: Pos2, p: Pos2) -> usize {
    let d = p - center;
    let a = d.y.atan2(d.x) + std::f32::consts::FRAC_PI_2;
    let step = std::f32::consts::TAU / ITEMS.len() as f32;
    ((a / step).round() as i32).rem_euclid(ITEMS.len() as i32) as usize
}

fn item_label(app: &App, it: Item) -> (String, Color32) {
    match it {
        Item::Play => (if app.is_playing() { "\u{25A0} STOP".into() } else { "\u{25B6} PLAY".into() }, GREEN),
        Item::Rec => (if app.recording { "STOP REC".into() } else { "\u{25CF} REC".into() }, RED),
        Item::Undo => ("UNDO".into(), LAVENDER),
        Item::Redo => ("REDO".into(), LAVENDER),
        Item::PatSong => (if app.song_mode { "SONG".into() } else { "PAT".into() }, if app.song_mode { BLUE } else { ORANGE }),
        Item::Keys => ("KEYS".into(), PINK),
        Item::Tool => (
            match app.mob.tool {
                Tool::Draw => "DRAW".into(),
                Tool::Erase => "ERASE".into(),
                Tool::Select => "SELECT".into(),
            },
            match app.mob.tool {
                Tool::Draw => GREEN,
                Tool::Erase => RED,
                Tool::Select => YELLOW,
            },
        ),
        Item::Library => ("LIB".into(), PEACH),
        Item::View => ("VIEW".into(), BLUE),
        Item::Edit => ("EDIT".into(), ORANGE),
        Item::File => ("FILE".into(), YELLOW),
        Item::Settings => ("SETUP".into(), LIGHT_GREY),
    }
}

fn activate(app: &mut App, it: Item) {
    match it {
        Item::Play => app.toggle_play(),
        Item::Rec => app.toggle_recording(),
        Item::Undo => app.undo(),
        Item::Redo => app.redo(),
        Item::PatSong => {
            let s = !app.song_mode;
            app.set_song_mode(s);
            app.set_status(if s { "PLAYING THE WHOLE SONG" } else { "PLAYING THE CURRENT PATTERN" });
        }
        Item::Keys => app.mob.keys = !app.mob.keys,
        Item::Tool => {
            app.mob.tool = match app.mob.tool {
                Tool::Draw => Tool::Erase,
                Tool::Erase => Tool::Select,
                Tool::Select => Tool::Draw,
            };
            app.set_status(match app.mob.tool {
                Tool::Draw => "DRAW: TAP TO ADD, DRAG TO MOVE, HOLD A NOTE FOR MOVE MODE",
                Tool::Erase => "ERASE: TAP OR DRAG OVER NOTES / CLIPS TO DELETE THEM",
                Tool::Select => "SELECT: DRAG A BOX AROUND NOTES (ACCENT IN THE DRUM GRID)",
            });
        }
        Item::Library => app.mob.library = !app.mob.library,
        Item::View => app.mob.sheet = Some(Sheet::View),
        Item::Edit => app.mob.sheet = Some(Sheet::Edit),
        Item::File => app.mob.sheet = Some(Sheet::File),
        Item::Settings => app.mob.sheet = Some(Sheet::Settings),
    }
}

/// The floating button and (when open) the radial menu. Call after the panels.
pub fn radial(app: &mut App, ctx: &egui::Context) {
    let fab = fab_center(app, ctx);
    let (ptr, pressed, released, down) = ctx.input(|i| (i.pointer.interact_pos(), i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.primary_down()));

    if app.mob.ring.is_none() {
        // the button: an interactable area so the editors underneath don't see the press
        let r = Rect::from_center_size(fab, vec2(FAB_R * 2.0, FAB_R * 2.0));
        egui::Area::new(Id::unique("super8_fab")).order(Order::Foreground).fixed_pos(r.min).show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(r.size(), Sense::click_and_drag());
            let p = ui.painter();
            let lit = resp.is_pointer_button_down_on();
            p.circle_filled(rect.center(), FAB_R, if lit { PINK } else { Color32::from_rgba_unmultiplied(29, 43, 83, 200) });
            p.circle_stroke(rect.center(), FAB_R, Stroke::new(2.0, if app.is_playing() { GREEN } else { LAVENDER }));
            // three dots, like a menu
            for dx in [-8.0, 0.0, 8.0] {
                p.rect_filled(Rect::from_center_size(rect.center() + vec2(dx, 0.0), vec2(4.0, 4.0)), 0.0, WHITE);
            }
            super::mark(ui, "fab", rect);
            if resp.is_pointer_button_down_on() && pressed {
                let m = RING_R + ITEM_R + 8.0;
                let screen = ctx.content_rect();
                let center = pos2(fab.x.clamp(screen.left() + m, (screen.right() - m).max(screen.left() + m)), fab.y.clamp(screen.top() + m, (screen.bottom() - m).max(screen.top() + m)));
                app.mob.ring = Some(Ring { center, hot: None, held: true, press: ptr.unwrap_or(fab), moved: false });
            }
        });
        return;
    }

    // ---- ring is open
    let mut fire: Option<Item> = None;
    let mut close = false;
    {
        let ring = app.mob.ring.as_mut().unwrap();
        if pressed {
            ring.held = true;
            ring.press = ptr.unwrap_or(ring.center);
            ring.moved = false;
            ring.hot = None;
        }
        if ring.held {
            if let Some(p) = ptr {
                if (p - ring.press).length() > 14.0 {
                    ring.moved = true;
                }
                // "circle to select": the angle of the finger picks the item
                let d = (p - ring.center).length();
                ring.hot = (d > DEAD && (ring.moved || d < RING_R + ITEM_R + 10.0)).then(|| item_at_angle(ring.center, p));
            }
            if released || !down {
                ring.held = false;
                let was_tap = !ring.moved;
                let d = ptr.map(|p| (p - ring.center).length()).unwrap_or(0.0);
                let from_button = (ring.press - fab).length() < FAB_R + 4.0;
                if was_tap && from_button {
                    // tapped the button: leave the ring open for a second tap
                    ring.hot = None;
                } else if let Some(h) = ring.hot.filter(|_| ring.moved || d < RING_R + ITEM_R + 10.0) {
                    fire = Some(ITEMS[h]);
                } else {
                    close = true;
                }
            }
        }
    }

    // ---- draw (full-screen interactable layer blocks the editors)
    let ring_center = app.mob.ring.as_ref().unwrap().center;
    let hot = app.mob.ring.as_ref().unwrap().hot;
    let labels: Vec<(String, Color32)> = ITEMS.iter().map(|&it| item_label(app, it)).collect();
    let screen = ctx.viewport_rect();
    let f = font(&app.sizes);
    egui::Area::new(Id::unique("super8_ring")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let _ = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
        let p = ui.painter();
        p.rect_filled(screen, 0.0, Color32::from_black_alpha(150));
        p.circle_stroke(ring_center, RING_R, Stroke::new(2.0, DARK_BLUE));
        for (i, (label, col)) in labels.iter().enumerate() {
            let c = item_pos(ring_center, i);
            let is_hot = hot == Some(i);
            let r = if is_hot { ITEM_R + 5.0 } else { ITEM_R };
            p.circle_filled(c, r, if is_hot { *col } else { NIGHT });
            p.circle_stroke(c, r, Stroke::new(2.0, *col));
            let galley = p.layout(label.clone(), f.clone(), if is_hot { BLACK } else { WHITE }, r * 2.0 - 6.0);
            p.galley(c - galley.size() / 2.0, galley, WHITE);
        }
        // centre: what releasing here would do
        p.circle_filled(ring_center, DEAD - 6.0, DEEP);
        p.circle_stroke(ring_center, DEAD - 6.0, Stroke::new(2.0, LAVENDER));
        let mid = hot.map(|h| labels[h].0.clone()).unwrap_or_else(|| "CLOSE".into());
        let galley = p.layout(mid, f.clone(), YELLOW, DEAD * 2.0 - 16.0);
        p.galley(ring_center - galley.size() / 2.0, galley, YELLOW);
    });
    ctx.request_repaint();

    if let Some(it) = fire {
        app.mob.ring = None;
        activate(app, it);
    } else if close {
        app.mob.ring = None;
    }
}

// ---------------------------------------------------------------- pop-up sheets

fn big(ui: &mut egui::Ui, text: impl Into<String>, color: Color32) -> bool {
    let w = ui.available_width();
    let h = ui.spacing().interact_size.y + 8.0;
    ui.add_sized(vec2(w, h), egui::Button::new(RichText::new(text.into()).color(color))).clicked()
}

fn chips<T: Copy + PartialEq>(ui: &mut egui::Ui, cur: &mut T, opts: &[(T, &str)], col: Color32) -> bool {
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for (v, label) in opts {
            if chip_button(ui, *cur == *v, col, *label).clicked() {
                *cur = *v;
                changed = true;
            }
        }
    });
    changed
}

fn key_event(key: Key, modifiers: egui::Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

pub fn sheets(app: &mut App, ctx: &egui::Context) {
    let Some(sheet) = app.mob.sheet else { return };
    let screen = ctx.content_rect();
    let w = (screen.width() - 40.0).clamp(240.0, 380.0);
    let title = match sheet {
        Sheet::File => "FILE",
        Sheet::Recent => "OPEN RECENT",
        Sheet::Demos => "DEMO SONGS",
        Sheet::Edit => "EDIT",
        Sheet::View => "VIEW",
        Sheet::Settings => "SETUP",
    };
    let mut close = false;
    let mut next: Option<Sheet> = None;
    // dim + block what's behind
    egui::Area::new(Id::unique("super8_sheet_dim")).order(Order::Middle).fixed_pos(screen.min).show(ctx, |ui| {
        let (_, r) = ui.allocate_exact_size(ctx.viewport_rect().size(), Sense::click());
        ui.painter().rect_filled(ctx.viewport_rect(), 0.0, Color32::from_black_alpha(120));
        if r.clicked() {
            close = true;
        }
    });
    egui::Window::new(title)
        .id(Id::unique("super8_sheet"))
        .collapsible(false)
        .resizable(false)
        .title_bar(true)
        .min_width(w)
        .max_width(w)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .order(Order::Foreground)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(screen.height() - 90.0).show(ui, |ui| {
                ui.set_width(w);
                match sheet {
                    Sheet::File => file_sheet(app, ui, &mut close, &mut next),
                    Sheet::Recent => {
                        let recent = app.settings.recent.clone();
                        if recent.is_empty() {
                            ui.label(RichText::new("NOTHING SAVED OR OPENED YET").color(LAVENDER));
                        }
                        for p in recent {
                            if big(ui, platform::display_name(&p).to_uppercase(), WHITE) {
                                app.open_path(p);
                                close = true;
                            }
                        }
                    }
                    Sheet::Demos => {
                        for i in 0..DEMO_SONGS.len() {
                            if big(ui, DEMO_SONGS[i].0, YELLOW) {
                                load_demo(app, i);
                                close = true;
                            }
                        }
                        if big(ui, "STARTER DEMO (THE ONE YOU SAW FIRST)", WHITE) {
                            app.load_project(presets::demo_project(), None);
                            close = true;
                        }
                    }
                    Sheet::Edit => edit_sheet(app, ui, &mut close),
                    Sheet::View => view_sheet(app, ui, &mut close),
                    Sheet::Settings => settings_sheet(app, ui),
                }
                ui.add_space(6.0);
                match sheet {
                    Sheet::Recent | Sheet::Demos => {
                        if big(ui, "< BACK", LAVENDER) {
                            next = Some(Sheet::File);
                        }
                    }
                    _ => {
                        if big(ui, "CLOSE", LAVENDER) {
                            close = true;
                        }
                    }
                }
            });
        });
    if let Some(n) = next {
        app.mob.sheet = Some(n);
    } else if close {
        app.mob.sheet = None;
    }
}

fn file_sheet(app: &mut App, ui: &mut egui::Ui, close: &mut bool, next: &mut Option<Sheet>) {
    if big(ui, "NEW PROJECT", WHITE) {
        app.confirm_new = true;
        *close = true;
    }
    if big(ui, "OPEN...", WHITE) {
        app.open();
        *close = true;
    }
    if big(ui, "OPEN RECENT  >", WHITE) {
        *next = Some(Sheet::Recent);
    }
    if big(ui, "DEMO SONGS  >", YELLOW) {
        *next = Some(Sheet::Demos);
    }
    ui.separator();
    if big(ui, "SAVE", GREEN) {
        app.save(false);
        *close = true;
    }
    if big(ui, "SAVE AS...", GREEN) {
        app.save(true);
        *close = true;
    }
    ui.separator();
    if big(ui, "IMPORT MIDI FILE...", WHITE) {
        app.pick_midi();
        *close = true;
    }
    if big(ui, "EXPORT AUDIO (WAV / MP3 / OGG)...", PINK) {
        app.export_dialog = Some(ExportDialog { format: Format::Mp3, song: app.song_mode, loops: 1 });
        *close = true;
    }
    ui.separator();
    if big(ui, "START TUTORIAL", YELLOW) {
        app.tut.start();
        *close = true;
    }
    if big(ui, "HELP", WHITE) {
        app.show_help = true;
        *close = true;
    }
    if platform::mobile() && big(ui, "QUIT", RED) {
        if app.is_dirty() {
            app.confirm_quit = true;
        } else {
            app.quit_requested = true;
        }
        *close = true;
    }
}

fn edit_sheet(app: &mut App, ui: &mut egui::Ui, close: &mut bool) {
    ui.horizontal(|ui| {
        let half = (ui.available_width() - 6.0) / 2.0;
        let h = ui.spacing().interact_size.y + 8.0;
        if ui.add_enabled(!app.undo.is_empty(), egui::Button::new("UNDO").min_size(vec2(half, h))).clicked() {
            app.undo();
        }
        if ui.add_enabled(!app.redo.is_empty(), egui::Button::new("REDO").min_size(vec2(half, h))).clicked() {
            app.redo();
        }
    });
    let roll = app.view == View::Pattern && !(app.project.channel(app.sel_chan).is_some_and(|c| c.is_drums()) && !app.dr.force_piano_roll);
    if roll {
        ui.separator();
        let n = app.pr.selection.len();
        ui.label(RichText::new(if n == 0 { "PIANO ROLL: NOTHING SELECTED".to_string() } else { format!("PIANO ROLL: {n} NOTE(S) SELECTED") }).color(LAVENDER));
        let cmd = egui::Modifiers::COMMAND;
        let mut send = |ev: Event| app.mob.inject.push(ev);
        if big(ui, "SELECT ALL", WHITE) {
            send(key_event(Key::A, cmd));
            *close = true;
        }
        if big(ui, "COPY", WHITE) {
            send(Event::Copy);
            *close = true;
        }
        if big(ui, "CUT", WHITE) {
            send(Event::Cut);
            *close = true;
        }
        if big(ui, "PASTE", WHITE) {
            send(Event::Paste(String::new()));
            *close = true;
        }
        if big(ui, "DUPLICATE", WHITE) {
            send(key_event(Key::D, cmd));
            *close = true;
        }
        ui.horizontal(|ui| {
            let q = (ui.available_width() - 18.0) / 4.0;
            let h = ui.spacing().interact_size.y + 8.0;
            for (label, key, m) in [("OCT -", Key::ArrowDown, egui::Modifiers::SHIFT), ("-1", Key::ArrowDown, egui::Modifiers::NONE), ("+1", Key::ArrowUp, egui::Modifiers::NONE), ("OCT +", Key::ArrowUp, egui::Modifiers::SHIFT)] {
                if ui.add(egui::Button::new(label).min_size(vec2(q, h))).clicked() {
                    send(key_event(key, m));
                }
            }
        });
        if big(ui, "DESELECT", WHITE) {
            send(key_event(Key::Escape, egui::Modifiers::NONE));
            *close = true;
        }
        if big(ui, "DELETE SELECTED", RED) {
            send(key_event(Key::Delete, egui::Modifiers::NONE));
            *close = true;
        }
    }
    ui.separator();
    if big(ui, "ALL NOTES OFF (PANIC)", ORANGE) {
        app.audio.send(Cmd::Panic);
        *close = true;
    }
}

fn view_sheet(app: &mut App, ui: &mut egui::Ui, close: &mut bool) {
    for (v, label, col) in [(View::Song, "PLAYLIST", BLUE), (View::Pattern, "PATTERN (PIANO ROLL / DRUMS)", PINK), (View::Sound, "SOUND", GREEN), (View::Mix, "MIXER", ORANGE)] {
        let label = if app.view == v { format!("> {label}") } else { label.to_string() };
        if big(ui, label, col) {
            app.view = v;
            *close = true;
        }
    }
    if big(ui, "VISUALIZER (FULL SCREEN)", YELLOW) {
        app.vis.open = true;
        *close = true;
    }
    ui.separator();
    ui.label(RichText::new("CHANNEL").color(LAVENDER));
    let chans: Vec<(u32, String, u8)> = app.project.channels.iter().map(|c| (c.id, c.name.clone(), c.color)).collect();
    ui.horizontal_wrapped(|ui| {
        for (id, name, color) in chans {
            if chip_button(ui, app.sel_chan == id, pico(color), name).clicked() {
                app.select_channel(id);
            }
        }
    });
    ui.label(RichText::new("PATTERN").color(LAVENDER));
    let pats: Vec<(u32, String, u8)> = app.project.patterns.iter().map(|p| (p.id, p.name.clone(), p.color)).collect();
    ui.horizontal_wrapped(|ui| {
        for (id, name, color) in pats {
            if chip_button(ui, app.sel_pattern == id, pico(color), name).clicked() {
                app.select_pattern(id);
            }
        }
    });
    if chip_button(ui, false, GREEN, "+ NEW PATTERN").clicked() {
        let id = app.project.new_pattern();
        app.select_pattern(id);
        app.view = View::Pattern;
        *close = true;
    }
}

fn settings_sheet(app: &mut App, ui: &mut egui::Ui) {
    ui.label(RichText::new("SCREEN SIZE").color(LAVENDER));
    let mut scale = app.settings.ui_scale.unwrap_or(1.0);
    if chips(ui, &mut scale, &[(0.75, "75%"), (0.85, "85%"), (1.0, "100%"), (1.15, "115%"), (1.3, "130%")], PINK) {
        app.settings.ui_scale = Some(scale);
        app.storage.save_settings(&app.settings);
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("BPM").color(LAVENDER));
        ui.add(egui::DragValue::new(&mut app.project.bpm).range(40.0..=300.0).speed(0.5).fixed_decimals(0));
        for d in [-5.0, -1.0, 1.0, 5.0] {
            if ui.button(format!("{d:+}")).clicked() {
                app.project.bpm = (app.project.bpm + d).clamp(40.0, 300.0);
            }
        }
    });
    ui.label(RichText::new("SNAP").color(LAVENDER));
    let opts: Vec<(super::Snap, &str)> = super::Snap::ALL.iter().map(|s| (*s, s.label())).collect();
    chips(ui, &mut app.snap, &opts, YELLOW);
    ui.separator();
    if chip_button(ui, app.settings.metronome, LAVENDER, "METRONOME").clicked() {
        app.settings.metronome = !app.settings.metronome;
        app.audio.send(Cmd::SetMetronome(app.settings.metronome));
        app.storage.save_settings(&app.settings);
    }
    if chip_button(ui, app.rec_quantize, LAVENDER, "SNAP RECORDED NOTES TO THE GRID").clicked() {
        app.rec_quantize = !app.rec_quantize;
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("KEYS OCTAVE {}", app.kb_octave - 1)).color(LAVENDER));
        if ui.button(" - ").clicked() {
            app.kb_octave = (app.kb_octave - 1).max(1);
        }
        if ui.button(" + ").clicked() {
            app.kb_octave = (app.kb_octave + 1).min(8);
        }
    });
}

// ---------------------------------------------------------------- on-screen keyboard

const WHITE_SEMIS: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];

pub fn keys_panel(app: &mut App, ui: &mut egui::Ui) {
    let chan = app.sel_chan;
    let drums = app.project.channel(chan).and_then(|c| match &c.kind {
        ChannelKind::Drums(k) => Some(k.pads.iter().map(|p| p.name.clone()).collect::<Vec<_>>()),
        _ => None,
    });
    let base = (app.kb_octave * 12).clamp(0, 115) as u8;
    let f = font(&app.sizes);
    let mut ev: Vec<InputEvent> = vec![];

    ui.horizontal(|ui| {
        // octave controls
        ui.vertical(|ui| {
            ui.set_width(64.0);
            let h = ui.spacing().interact_size.y;
            if ui.add_sized(vec2(60.0, h), egui::Button::new("OCT +")).clicked() {
                app.kb_octave = (app.kb_octave + 1).min(8);
            }
            ui.label(RichText::new(if drums.is_some() { "PADS".to_string() } else { format!("C{}", app.kb_octave - 1) }).color(YELLOW));
            if ui.add_sized(vec2(60.0, h), egui::Button::new("OCT -")).clicked() {
                app.kb_octave = (app.kb_octave - 1).max(1);
            }
        });
        let size = ui.available_size();
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
        super::mark(ui, "keys", rect);
        let p = ui.painter_at(rect);

        // layout: (rect, note) for every key, black keys first so they win hit tests
        let mut keys: Vec<(Rect, u8, bool)> = vec![];
        match &drums {
            Some(pads) => {
                let n = pads.len().max(1);
                let cols = if rect.width() / n as f32 >= 70.0 { n } else { n.div_ceil(2) };
                let rows = n.div_ceil(cols);
                let cw = rect.width() / cols as f32;
                let rh = rect.height() / rows as f32;
                for i in 0..n {
                    let (c, r) = (i % cols, i / cols);
                    let kr = Rect::from_min_size(pos2(rect.left() + c as f32 * cw, rect.top() + r as f32 * rh), vec2(cw, rh)).shrink(2.0);
                    keys.push((kr, base.saturating_add(i as u8), false));
                }
            }
            None => {
                let ww = 44.0_f32;
                let n_white = ((rect.width() / ww).floor() as usize).clamp(7, 36);
                let ww = rect.width() / n_white as f32;
                let mut whites = vec![];
                let mut blacks = vec![];
                for wi in 0..n_white {
                    let oct = wi / 7;
                    let semi = WHITE_SEMIS[wi % 7];
                    let note = base as i32 + oct as i32 * 12 + semi;
                    if note > 127 {
                        break;
                    }
                    let x = rect.left() + wi as f32 * ww;
                    whites.push((Rect::from_min_size(pos2(x, rect.top()), vec2(ww - 1.0, rect.height())), note as u8, false));
                    if matches!(semi, 0 | 2 | 5 | 7 | 9) && note < 127 && wi + 1 < n_white {
                        let bw = ww * 0.62;
                        blacks.push((Rect::from_min_size(pos2(x + ww - bw / 2.0, rect.top()), vec2(bw, rect.height() * 0.58)), note as u8 + 1, true));
                    }
                }
                keys.extend(blacks);
                keys.extend(whites);
            }
        }
        let hit = |pos: Pos2| keys.iter().find(|(r, _, _)| r.contains(pos)).map(|(r, n, _)| (*n, ((pos.y - r.top()) / r.height()).clamp(0.0, 1.0)));
        let vel_of = |t: f32| (70.0 + t * 57.0) as u8;

        // multi-touch: every finger is its own note
        let events = ui.input(|i| i.events.clone());
        let st = &mut app.mob;
        for e in &events {
            let Event::Touch { id, phase, pos, .. } = e else { continue };
            st.saw_touch = true;
            let id = id.0;
            match phase {
                TouchPhase::Start => {
                    if rect.contains(*pos) {
                        if let Some((n, t)) = hit(*pos) {
                            ev.push(InputEvent::NoteOn { note: n, vel: vel_of(t) });
                            st.touches.push((id, n));
                        }
                    }
                }
                TouchPhase::Move => {
                    if let Some(i) = st.touches.iter().position(|(t, _)| *t == id) {
                        let now = if rect.contains(*pos) { hit(*pos) } else { None };
                        let old = st.touches[i].1;
                        match now {
                            Some((n, t)) if n != old => {
                                ev.push(InputEvent::NoteOff { note: old });
                                ev.push(InputEvent::NoteOn { note: n, vel: vel_of(t) });
                                st.touches[i].1 = n;
                            }
                            None => {
                                ev.push(InputEvent::NoteOff { note: old });
                                st.touches.remove(i);
                            }
                            _ => {}
                        }
                    }
                }
                TouchPhase::End | TouchPhase::Cancel => {
                    if let Some(i) = st.touches.iter().position(|(t, _)| *t == id) {
                        ev.push(InputEvent::NoteOff { note: st.touches[i].1 });
                        st.touches.remove(i);
                    }
                }
            }
        }
        // mouse (desktop testing): one note, glissando while dragging
        if !st.saw_touch {
            let ptr = ui.input(|i| i.pointer.interact_pos());
            let now = if resp.is_pointer_button_down_on() { ptr.and_then(hit) } else { None };
            if now.map(|x| x.0) != st.mouse_note {
                if let Some(o) = st.mouse_note.take() {
                    ev.push(InputEvent::NoteOff { note: o });
                }
                if let Some((n, t)) = now {
                    ev.push(InputEvent::NoteOn { note: n, vel: vel_of(t) });
                    st.mouse_note = Some(n);
                }
            }
        }

        // draw
        let held: Vec<u8> = st.touches.iter().map(|(_, n)| *n).chain(st.mouse_note).collect();
        let col = app.project.channel(chan).map(|c| pico(c.color)).unwrap_or(PINK);
        p.rect_filled(rect, 0.0, BLACK);
        for (r, n, black) in keys.iter().rev() {
            let down = held.contains(n);
            match &drums {
                Some(pads) => {
                    let i = (*n - base) as usize;
                    p.rect_filled(*r, 0.0, if down { col } else { DARK_BLUE });
                    p.rect_stroke(*r, 0.0, Stroke::new(1.0, dim(col, 0.6)), egui::StrokeKind::Inside);
                    let name = pads.get(i).cloned().unwrap_or_default();
                    p.text(r.center(), Align2::CENTER_CENTER, name, f.clone(), if down { BLACK } else { WHITE });
                }
                None => {
                    let fill = if down { col } else if *black { BLACK } else { LIGHT_GREY };
                    p.rect_filled(*r, 0.0, fill);
                    if !*black {
                        p.rect_stroke(*r, 0.0, Stroke::new(1.0, DARK_GREY), egui::StrokeKind::Inside);
                        if *n % 12 == 0 {
                            p.text(pos2(r.center().x, r.bottom() - 10.0), Align2::CENTER_CENTER, note_name(*n), f.clone(), BLACK);
                        }
                    }
                }
            }
        }
    });

    let sender = app.input.sender();
    for e in ev {
        sender.send(InputSource::Touch, e);
    }
}

/// Screen-wide outline while the piano roll is in move mode.
pub fn move_mode_outline(ctx: &egui::Context, sizes: &Sizes) {
    let screen = ctx.viewport_rect();
    let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("super8_move_outline")));
    let t = ctx.input(|i| i.time);
    let col = if (t * 3.0) as i64 % 2 == 0 { YELLOW } else { ORANGE };
    p.rect_stroke(screen.shrink(3.0), 0.0, Stroke::new(6.0, col), egui::StrokeKind::Inside);
    let label = "MOVE MODE: DRAG ANYWHERE TO MOVE - TAP TO FINISH";
    let pos = pos2(screen.center().x, screen.top() + 22.0);
    let galley = p.layout_no_wrap(label.into(), font(sizes), BLACK);
    let r = Rect::from_center_size(pos, galley.size() + vec2(16.0, 8.0));
    p.rect_filled(r, 0.0, col);
    p.galley(r.center() - galley.size() / 2.0, galley, BLACK);
    ctx.request_repaint();
}

/// Uses `platform::mobile()` and remembers the last request so tests can check it.
pub fn wants_fab() -> bool {
    platform::mobile()
}

#[cfg(test)]
pub fn open_ring_for_test(app: &mut App) {
    let c = pos2(600.0, 200.0);
    app.mob.ring = Some(Ring { center: c, hot: Some(0), held: false, press: c, moved: true });
}
