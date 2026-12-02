//! "BIT RUNNER": a pseudo NES platformer that plays itself to the music.

use super::fb::*;
use super::{Hit, Snapshot};

const GROUND: f32 = 200.0;
const PLAYER_X: f32 = 60.0;

const BIT_TOP: [&str; 13] = [
    "......kk........",
    ".......k........",
    ".....kkkkk......",
    "....kwwwwwk.....",
    "...kwcccccwk....",
    "...kwckcckwk....",
    "...kwcccccwk....",
    "...kwwwwwwwk....",
    "....kkkkkkk.....",
    "...kbbbbbbbk....",
    "..krbbyybbbrk...",
    "...kbbbbbbbk....",
    "....kkkkkkk.....",
];
const BIT_RUN1: [&str; 3] = ["....kb...kb.....", "...kbb....kbb...", "...kkk....kkk..."];
const BIT_RUN2: [&str; 3] = [".....kbkkbk.....", ".....kbbkbb.....", ".....kkkkkk....."];
const BIT_JUMP: [&str; 3] = ["...kbk...kbk....", "..kbk.....kbk...", "..kk.......kk..."];

const SLIME1: [&str; 10] = [
    "......kkkk......",
    "....kkggggkk....",
    "...kggggggggk...",
    "..kgggggggggk...",
    "..kgwkgggwkggk..",
    ".kggwkgggwkgggk.",
    ".kgggggggggggggk",
    "kgggggggggggggggk",
    "kgggggggggggggggk",
    ".kkkkkkkkkkkkkkk.",
];
const SLIME2: [&str; 10] = [
    "................",
    "................",
    ".....kkkkkk.....",
    "...kkggggggkk...",
    "..kgwkgggwkgggk.",
    ".kggwkgggwkggggk",
    "kgggggggggggggggk",
    "kgggggggggggggggk",
    "kgggggggggggggggk",
    ".kkkkkkkkkkkkkkk.",
];

const COIN: [[&str; 8]; 4] = [
    ["..kkkk..", ".kyyyyk.", "kyywwyyk", "kyywyyyk", "kyywyyyk", "kyyyyyyk", ".kyyyyk.", "..kkkk.."],
    ["...kk...", "..kyyk..", ".kywyyk.", ".kywyyk.", ".kywyyk.", ".kyyyyk.", "..kyyk..", "...kk..."],
    ["...kk...", "...kk...", "...kk...", "...kk...", "...kk...", "...kk...", "...kk...", "...kk..."],
    ["...kk...", "..kyyk..", ".kyywyk.", ".kyywyk.", ".kyywyk.", ".kyyyyk.", "..kyyk..", "...kk..."],
];

fn bit_colors(c: u8) -> Option<u8> {
    match c {
        b'k' => Some(BLACK),
        b'w' => Some(WHITE),
        b'c' => Some(CYAN),
        b'b' => Some(BLUE),
        b'r' => Some(REDPINK),
        b'y' => Some(GOLD),
        b'g' => Some(LGREEN),
        _ => None,
    }
}

struct Coin {
    x: f32,
    y: f32,
}
struct Enemy {
    x: f32,
    alive: bool,
    dead_t: f32,
}
struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    color: u8,
    kind: u8, // 0 dot, 1 star, 2 "+n" text
    text: u16,
}

pub struct Game {
    scroll: f32,
    py: f32,
    vy: f32,
    jump_buffer: f32,
    hurt: f32,
    shake: f32,
    flash: f32,
    ground_pulse: f32,
    coins: Vec<Coin>,
    enemies: Vec<Enemy>,
    parts: Vec<Particle>,
    score: u32,
    coin_count: u32,
    time: f32,
    rng: u32,
    stars: Vec<(i32, i32, f32)>,
    last_coin_t: f32,
    last_beat: i64,
}

impl Default for Game {
    fn default() -> Self {
        let mut g = Self {
            scroll: 0.0,
            py: GROUND,
            vy: 0.0,
            jump_buffer: 0.0,
            hurt: 0.0,
            shake: 0.0,
            flash: 0.0,
            ground_pulse: 0.0,
            coins: vec![],
            enemies: vec![],
            parts: vec![],
            score: 0,
            coin_count: 0,
            time: 0.0,
            rng: 0x1234_5678,
            stars: vec![],
            last_coin_t: 0.0,
            last_beat: -1,
        };
        g.stars = (0..40).map(|_| ((g.rand() % 256) as i32, (g.rand() % 150) as i32 + 12, (g.rand() % 100) as f32 / 100.0)).collect();
        g
    }
}

fn hash(n: i32) -> u32 {
    let mut x = n as u32 ^ 0x9E37_79B9;
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^ (x >> 16)
}

impl Game {
    fn rand(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng
    }

    fn burst(&mut self, x: f32, y: f32, n: usize, color: u8) {
        for _ in 0..n {
            let a = (self.rand() % 628) as f32 / 100.0;
            let s = 30.0 + (self.rand() % 60) as f32;
            self.parts.push(Particle { x, y, vx: a.cos() * s, vy: a.sin() * s - 30.0, life: 0.5, color, kind: 0, text: 0 });
        }
    }

    pub fn update(&mut self, snap: &Snapshot, hits: &[Hit], dt: f32) {
        self.time += dt;
        let speed = if snap.playing { snap.bpm / 60.0 * 48.0 } else { 0.0 };
        self.scroll += speed * dt;
        let has_kick = hits.iter().any(|h| matches!(h, Hit::Kick)) || snap.has_drums;

        // ---- react to the music
        for h in hits {
            match *h {
                Hit::Kick => self.jump_buffer = 0.12,
                Hit::Snare => {
                    self.shake = 0.12;
                    self.flash = 0.06;
                }
                Hit::Hat => {
                    let x = (self.rand() % 256) as f32;
                    let y = 20.0 + (self.rand() % 110) as f32;
                    self.parts.push(Particle { x, y, vx: 0.0, vy: 0.0, life: 0.35, color: WHITE, kind: 1, text: 0 });
                }
                Hit::Crash | Hit::Tom => {
                    if self.enemies.iter().filter(|e| e.alive).count() < 3 {
                        self.enemies.push(Enemy { x: 270.0, alive: true, dead_t: 0.0 });
                    }
                    if matches!(h, Hit::Crash) {
                        self.flash = 0.12;
                    }
                }
                Hit::Bass => self.ground_pulse = 0.15,
                Hit::Melody(pitch) => {
                    if self.time - self.last_coin_t > 0.04 && self.coins.len() < 24 {
                        self.last_coin_t = self.time;
                        let y = (190.0 - (pitch - 55.0) * 3.5).clamp(70.0, 180.0);
                        self.coins.push(Coin { x: 264.0, y });
                    }
                }
                Hit::Other => {
                    let x = 256.0 * ((self.rand() % 100) as f32 / 100.0);
                    self.burst(x, 40.0, 4, PINK);
                }
            }
        }
        // no drums at all: hop on every beat instead
        if snap.playing && !has_kick {
            let beat = (snap.pos / crate::project::PPQ as f64) as i64;
            if beat != self.last_beat {
                self.last_beat = beat;
                self.jump_buffer = 0.12;
            }
        }

        // ---- player physics
        let on_ground = self.py >= GROUND - 0.5;
        if self.jump_buffer > 0.0 && on_ground {
            self.vy = -265.0;
            self.jump_buffer = 0.0;
        }
        self.jump_buffer = (self.jump_buffer - dt).max(0.0);
        self.vy += 900.0 * dt;
        self.py += self.vy * dt;
        if self.py >= GROUND {
            self.py = GROUND;
            self.vy = 0.0;
        }

        // ---- coins
        let (px0, px1, py0, py1) = (PLAYER_X + 3.0, PLAYER_X + 13.0, self.py - 16.0, self.py);
        let mut got = vec![];
        for (i, c) in self.coins.iter_mut().enumerate() {
            c.x -= speed * dt + if snap.playing { 0.0 } else { 0.0 };
            if c.x + 8.0 > px0 && c.x < px1 && c.y + 8.0 > py0 && c.y < py1 {
                got.push(i);
            }
        }
        for &i in got.iter().rev() {
            let c = self.coins.remove(i);
            self.score += 10;
            self.coin_count += 1;
            self.burst(c.x + 4.0, c.y + 4.0, 5, GOLD);
            self.parts.push(Particle { x: c.x, y: c.y - 4.0, vx: 0.0, vy: -30.0, life: 0.5, color: WHITE, kind: 2, text: 10 });
        }
        self.coins.retain(|c| c.x > -10.0);

        // ---- enemies
        let mut stomped = vec![];
        for (i, e) in self.enemies.iter_mut().enumerate() {
            if e.alive {
                e.x -= speed * dt + 18.0 * dt;
                let (ex0, ex1) = (e.x + 1.0, e.x + 15.0);
                let overlap_x = px1 > ex0 && px0 < ex1;
                if overlap_x && self.py > GROUND - 12.0 {
                    if self.vy > 0.0 || self.py < GROUND - 1.0 {
                        stomped.push(i);
                    } else if self.hurt <= 0.0 {
                        self.hurt = 1.0;
                    }
                }
            } else {
                e.dead_t += dt;
                e.x -= speed * dt;
            }
        }
        for i in stomped {
            let e = &mut self.enemies[i];
            e.alive = false;
            let x = e.x;
            self.vy = -200.0;
            self.score += 100;
            self.burst(x + 8.0, GROUND - 6.0, 10, LGREEN);
            self.parts.push(Particle { x, y: GROUND - 24.0, vx: 0.0, vy: -30.0, life: 0.6, color: WHITE, kind: 2, text: 100 });
        }
        self.enemies.retain(|e| e.x > -20.0 && e.dead_t < 0.4);

        // ---- particles / timers
        for p in &mut self.parts {
            p.x += p.vx * dt - if p.kind == 1 { 0.0 } else { speed * dt * 0.5 };
            p.y += p.vy * dt;
            if p.kind == 0 {
                p.vy += 200.0 * dt;
            }
            p.life -= dt;
        }
        self.parts.retain(|p| p.life > 0.0);
        self.shake = (self.shake - dt).max(0.0);
        self.flash = (self.flash - dt).max(0.0);
        self.hurt = (self.hurt - dt).max(0.0);
        self.ground_pulse = (self.ground_pulse - dt).max(0.0);
    }

    pub fn draw(&mut self, fb: &mut Fb, snap: &Snapshot) {
        let bar = (snap.pos / crate::project::BAR as f64) as i64;
        let phase = if snap.playing { (bar / 8) % 3 } else { 0 };
        let (sky, hill_far, hill_near) = match phase {
            0 => (SKY, TEAL, GREEN),
            1 => (ORANGE, BRICK, BROWN),
            _ => (NAVY, DBLUE, DGREEN),
        };
        fb.clear(if self.flash > 0.0 { if phase == 2 { DBLUE } else { WHITE } } else { sky });
        let (ox, oy) = if self.shake > 0.0 { ((self.rand() % 5) as i32 - 2, (self.rand() % 5) as i32 - 2) } else { (0, 0) };

        // sky decorations
        if phase == 2 {
            for &(x, y, tw) in &self.stars {
                let on = ((self.time * 2.0 + tw * 6.28).sin()) > -0.3;
                if on {
                    fb.pset(x, y, if tw > 0.7 { GOLD } else { WHITE });
                }
            }
            fb.circle_fill(210, 40, 12, TAN);
            fb.circle_fill(215, 36, 10, NAVY);
        } else {
            let sun = if phase == 0 { GOLD } else { ORANGERED };
            fb.circle_fill(210, if phase == 0 { 40 } else { 120 }, 14, sun);
        }
        // clouds
        let cs = self.scroll * 0.15;
        let first = (cs / 90.0).floor() as i32 - 1;
        for k in first..first + 5 {
            let h = hash(k);
            if h % 3 == 0 {
                continue;
            }
            let x = (k as f32 * 90.0 - cs) as i32 + ox;
            let y = 24 + (h % 50) as i32 + oy;
            let c = if phase == 2 { DBLUE } else { WHITE };
            fb.circle_fill(x + 10, y, 8, c);
            fb.circle_fill(x + 22, y - 4, 10, c);
            fb.circle_fill(x + 34, y, 8, c);
            fb.rect(x + 10, y, 25, 8, c);
        }
        // far hills
        for x in 0..W {
            let wx = x as f32 + self.scroll * 0.25;
            let h = 34.0 + 18.0 * (wx * 0.021).sin() + 10.0 * (wx * 0.053 + 1.3).sin();
            fb.rect(x + ox, (GROUND - h) as i32 + oy, 1, h as i32 + 2, hill_far);
        }
        // near bushes
        for x in 0..W {
            let wx = x as f32 + self.scroll * 0.55;
            let h = 10.0 + 8.0 * (wx * 0.045).sin().abs() + 4.0 * (wx * 0.13).sin();
            fb.rect(x + ox, (GROUND - h) as i32 + oy, 1, h as i32 + 2, hill_near);
        }

        // ground bricks
        let gy = GROUND as i32 + oy;
        let gs = self.scroll as i32;
        let top = if self.ground_pulse > 0.0 { GOLD } else { TAN };
        fb.rect(0, gy, W, H - gy, BRICK);
        for x in 0..W {
            let wx = x + gs - ox;
            for row in 0..((H - gy) / 8 + 1) {
                let y = gy + row * 8;
                let off = if row % 2 == 0 { 0 } else { 8 };
                if (wx + off).rem_euclid(16) == 0 {
                    fb.rect(x, y, 1, 8, BROWN);
                }
            }
        }
        for row in 0..((H - gy) / 8 + 1) {
            fb.rect(0, gy + row * 8, W, 1, BROWN);
        }
        fb.rect(0, gy, W, 2, top);

        // coins
        let frame = ((self.time * 8.0) as usize) % 4;
        for c in &self.coins {
            fb.sprite(c.x as i32 + ox, c.y as i32 + oy, &COIN[frame], false, bit_colors);
        }
        // enemies
        for e in &self.enemies {
            let y = GROUND as i32 - 10 + oy;
            if e.alive {
                let art: &[&str] = if (self.time * 4.0) as i32 % 2 == 0 { &SLIME1 } else { &SLIME2 };
                fb.sprite(e.x as i32 + ox, y, art, false, bit_colors);
            } else {
                // squashed
                fb.rect(e.x as i32 + ox, GROUND as i32 - 3 + oy, 16, 3, LGREEN);
                fb.rect(e.x as i32 + ox, GROUND as i32 - 1 + oy, 16, 1, BLACK);
            }
        }
        // player
        let visible = self.hurt <= 0.0 || ((self.time * 20.0) as i32 % 2 == 0);
        if visible {
            let bob = if !snap.playing { ((self.time * 3.0).sin() * 1.5) as i32 } else { 0 };
            let px = PLAYER_X as i32 + ox;
            let py = self.py as i32 - 16 + oy + bob;
            fb.sprite(px, py, &BIT_TOP, false, bit_colors);
            let legs: &[&str] = if self.py < GROUND - 0.5 {
                &BIT_JUMP
            } else if snap.playing && (self.scroll / 10.0) as i32 % 2 == 0 {
                &BIT_RUN1
            } else {
                &BIT_RUN2
            };
            fb.sprite(px, py + 13, legs, false, bit_colors);
        }
        // particles
        for p in &self.parts {
            match p.kind {
                1 => {
                    let (x, y) = (p.x as i32, p.y as i32);
                    let r = if p.life > 0.2 { 2 } else { 1 };
                    fb.rect(x - r, y, 2 * r + 1, 1, WHITE);
                    fb.rect(x, y - r, 1, 2 * r + 1, WHITE);
                }
                2 => {
                    fb.text_shadow(p.x as i32, p.y as i32, &format!("{}", p.text), p.color, 1);
                }
                _ => fb.pset(p.x as i32, p.y as i32, p.color),
            }
        }

        // HUD
        fb.text_shadow(8, 8, "SCORE", WHITE, 1);
        fb.text_shadow(8, 15, &format!("{:06}", self.score), WHITE, 1);
        fb.sprite(98, 8, &COIN[0], false, bit_colors);
        fb.text_shadow(110, 11, &format!("x{:02}", self.coin_count % 100), WHITE, 1);
        let beat = ((snap.pos % crate::project::BAR as f64) / crate::project::PPQ as f64) as i64 + 1;
        fb.text_shadow(170, 8, "BAR", WHITE, 1);
        fb.text_shadow(170, 15, &format!("{:03}:{}", bar + 1, beat), WHITE, 1);
        fb.text_shadow(218, 8, "BPM", WHITE, 1);
        fb.text_shadow(218, 15, &format!("{:.0}", snap.bpm), WHITE, 1);
        if !snap.playing {
            fb.text_center(128, 86, "BIT RUNNER", WHITE, 3);
            if (self.time * 2.0) as i32 % 2 == 0 {
                fb.text_center(128, 116, "PRESS PLAY", GOLD, 2);
            }
        }
    }
}
