//! Standard MIDI File (.mid) reading and import into a project.
//!
//! Each track/channel becomes a SUPER8 channel. Its notes are cut into 4-bar
//! patterns; identical sections are shared (a repeating drum loop becomes one
//! pattern placed many times), and everything is placed in the playlist on
//! its own lane, with the patterns filed into a folder named after the file.

use crate::presets;
use crate::project::*;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct MidiNote {
    pub start: u64,
    pub len: u64,
    pub key: u8,
    pub vel: u8,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    /// MIDI channel 0..15 (9 = General MIDI drums)
    pub channel: u8,
    pub program: Option<u8>,
    pub notes: Vec<MidiNote>,
}

impl Part {
    pub fn is_drums(&self) -> bool {
        self.channel == 9
    }
    pub fn key_range(&self) -> (u8, u8) {
        let lo = self.notes.iter().map(|n| n.key).min().unwrap_or(60);
        let hi = self.notes.iter().map(|n| n.key).max().unwrap_or(60);
        (lo, hi)
    }
}

#[derive(Clone, Debug)]
pub struct MidiSong {
    pub ticks_per_quarter: u16,
    pub bpm: Option<f32>,
    pub parts: Vec<Part>,
}

// ---------------------------------------------------------------------------
// parsing
// ---------------------------------------------------------------------------

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn u8(&mut self) -> Result<u8, String> {
        let b = *self.d.get(self.p).ok_or("unexpected end of file")?;
        self.p += 1;
        Ok(b)
    }
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.d.get(self.p..self.p + n).ok_or("unexpected end of file")?;
        self.p += n;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, String> {
        let b = self.bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let b = self.bytes(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn varlen(&mut self) -> Result<u32, String> {
        let mut v = 0u32;
        for _ in 0..4 {
            let b = self.u8()?;
            v = (v << 7) | (b & 0x7F) as u32;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err("bad variable-length number".into())
    }
}

pub fn parse(data: &[u8]) -> Result<MidiSong, String> {
    let mut r = Reader { d: data, p: 0 };
    if r.bytes(4)? != b"MThd" {
        return Err("not a MIDI file (missing MThd header)".into());
    }
    let hlen = r.u32()? as usize;
    let _format = r.u16()?;
    let ntracks = r.u16()?;
    let division = r.u16()?;
    if hlen > 6 {
        r.bytes(hlen - 6)?;
    }
    if division & 0x8000 != 0 {
        return Err("SMPTE-timed MIDI files aren't supported".into());
    }
    let tpq = division.max(1);
    let mut bpm = None;
    // (track index, channel) -> part
    let mut parts: BTreeMap<(usize, u8), Part> = BTreeMap::new();

    for ti in 0..ntracks as usize {
        if r.p + 8 > data.len() {
            break;
        }
        let id = r.bytes(4)?;
        let len = r.u32()? as usize;
        if id != b"MTrk" {
            r.bytes(len)?; // unknown chunk
            continue;
        }
        let end = (r.p + len).min(data.len());
        let mut t: u64 = 0;
        let mut running = 0u8;
        let mut track_name = String::new();
        // per channel: key -> stack of (start, vel)
        let mut active: BTreeMap<(u8, u8), Vec<(u64, u8)>> = BTreeMap::new();
        let mut programs: BTreeMap<u8, u8> = BTreeMap::new();
        let mut finished: Vec<(u8, MidiNote)> = vec![];
        while r.p < end {
            t += r.varlen()? as u64;
            let mut status = r.u8()?;
            if status < 0x80 {
                // running status: this byte is the first data byte
                if running == 0 {
                    return Err("bad running status".into());
                }
                r.p -= 1;
                status = running;
            }
            match status {
                0xFF => {
                    let ty = r.u8()?;
                    let l = r.varlen()? as usize;
                    let body = r.bytes(l)?;
                    match ty {
                        0x51 if l == 3 && bpm.is_none() => {
                            let us = ((body[0] as u32) << 16) | ((body[1] as u32) << 8) | body[2] as u32;
                            if us > 0 {
                                bpm = Some(60_000_000.0 / us as f32);
                            }
                        }
                        0x03 if track_name.is_empty() => track_name = String::from_utf8_lossy(body).trim().to_string(),
                        0x2F => break,
                        _ => {}
                    }
                }
                0xF0 | 0xF7 => {
                    let l = r.varlen()? as usize;
                    r.bytes(l)?;
                }
                _ => {
                    running = status;
                    let ch = status & 0x0F;
                    match status & 0xF0 {
                        0x90 | 0x80 => {
                            let key = r.u8()? & 0x7F;
                            let vel = r.u8()? & 0x7F;
                            if status & 0xF0 == 0x90 && vel > 0 {
                                active.entry((ch, key)).or_default().push((t, vel));
                            } else if let Some(stack) = active.get_mut(&(ch, key)) {
                                if !stack.is_empty() {
                                    let (s, v) = stack.remove(0);
                                    finished.push((ch, MidiNote { start: s, len: (t - s).max(1), key, vel: v }));
                                }
                            }
                        }
                        0xA0 | 0xB0 | 0xE0 => {
                            r.bytes(2)?;
                        }
                        0xC0 => {
                            let p = r.u8()?;
                            programs.entry(ch).or_insert(p & 0x7F);
                        }
                        0xD0 => {
                            r.u8()?;
                        }
                        _ => return Err(format!("unknown MIDI status byte {status:#x}")),
                    }
                }
            }
        }
        // notes still held at the end of the track
        for ((ch, key), stack) in active {
            for (s, v) in stack {
                finished.push((ch, MidiNote { start: s, len: (t.saturating_sub(s)).max(1), key, vel: v }));
            }
        }
        r.p = end;
        for (ch, n) in finished {
            let part = parts.entry((ti, ch)).or_insert_with(|| Part {
                name: String::new(),
                channel: ch,
                program: programs.get(&ch).copied(),
                notes: vec![],
            });
            part.notes.push(n);
        }
        for ((pti, ch), part) in parts.iter_mut() {
            if *pti == ti && part.name.is_empty() {
                part.name = if !track_name.is_empty() { track_name.clone() } else { String::new() };
                if part.program.is_none() {
                    part.program = programs.get(ch).copied();
                }
            }
        }
    }

    let mut out: Vec<Part> = parts.into_values().filter(|p| !p.notes.is_empty()).collect();
    for (i, p) in out.iter_mut().enumerate() {
        p.notes.sort_by_key(|n| (n.start, n.key));
        if p.name.is_empty() {
            p.name = if p.is_drums() { "DRUMS".into() } else { format!("{} {}", gm_family(p.program), i + 1) };
        }
        p.name = p.name.to_uppercase().chars().take(16).collect();
    }
    Ok(MidiSong { ticks_per_quarter: tpq, bpm, parts: out })
}

fn gm_family(program: Option<u8>) -> &'static str {
    match program {
        None => "PART",
        Some(p) => match p / 8 {
            0 => "PIANO",
            1 => "BELLS",
            2 => "ORGAN",
            3 => "GUITAR",
            4 => "BASS",
            5 | 6 => "STRINGS",
            7 => "BRASS",
            8 | 9 => "WIND",
            10 => "LEAD",
            11 => "PAD",
            _ => "FX",
        },
    }
}

// ---------------------------------------------------------------------------
// instrument guessing
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Nes,
    Snes,
    Mixed,
}

impl Style {
    pub const ALL: [Style; 3] = [Style::Nes, Style::Mixed, Style::Snes];
    pub fn label(self) -> &'static str {
        match self {
            Style::Nes => "NES ONLY",
            Style::Snes => "SNES ONLY",
            Style::Mixed => "MIXED",
        }
    }
}

/// Name of the built-in preset (or kit) to use for a part.
pub fn guess_preset(part: &Part, style: Style, index: usize) -> &'static str {
    if part.is_drums() {
        return match style {
            Style::Snes => "SNES KIT",
            _ => "NES KIT",
        };
    }
    let (lo, hi) = part.key_range();
    let avg = (lo as f32 + hi as f32) / 2.0;
    let family = part.program.map(|p| p / 8);
    let bassy = family == Some(4) || (family.is_none() && avg < 50.0);
    match style {
        Style::Nes => {
            if bassy {
                "TRIANGLE BASS"
            } else {
                match family {
                    Some(0) | Some(3) => "PLUCK",
                    Some(5) | Some(6) | Some(11) => "SOFT PAD",
                    Some(1) => "OCTAVE ARP",
                    _ => ["PULSE LEAD", "THIN LEAD 25%", "NASAL 12%"][index % 3],
                }
            }
        }
        Style::Snes | Style::Mixed => {
            if bassy {
                return if style == Style::Snes { "SYNTH BASS" } else { "TRIANGLE BASS" };
            }
            match part.program {
                Some(p) => match p {
                    0..=7 => "E.PIANO",
                    8..=15 => "MARIMBA",
                    16..=23 => "ORGAN",
                    24..=31 => "PLUCK GUITAR",
                    46 => "HARP",
                    52..=54 => "CHOIR",
                    40..=55 => "STRINGS",
                    56..=63 => "BRASS",
                    64..=79 => "FLUTE",
                    80..=87 if style == Style::Mixed => "PULSE LEAD",
                    80..=87 => "SQUARE LEAD",
                    88..=95 => "SINE PAD",
                    _ => "SUPERSAW LEAD",
                },
                None if style == Style::Mixed => ["PULSE LEAD", "STRINGS", "THIN LEAD 25%"][index % 3],
                None => ["SQUARE LEAD", "STRINGS", "E.PIANO"][index % 3],
            }
        }
    }
}

/// General MIDI drum note -> pad index of the built-in kits.
pub fn gm_drum_pad(key: u8) -> u8 {
    match key {
        35 | 36 => 0,                     // kick
        37 | 38 | 40 => 1,                // snare / side stick
        42 | 44 => 2,                     // closed / pedal hat
        46 | 51 | 53 | 59 => 3,           // open hat / ride
        41 | 43 | 45 | 47 | 48 | 50 => 4, // toms
        49 | 52 | 55 | 57 => 5,           // crashes
        39 => 6,                          // clap
        _ => 7,                           // everything else: metal / perc
    }
}

// ---------------------------------------------------------------------------
// import
// ---------------------------------------------------------------------------

pub struct PartChoice {
    pub include: bool,
    /// preset (synth) or kit (drums) name
    pub preset: String,
}

const CHUNK_BARS: u32 = 4;

/// Add the song to `project`: new channels, a folder of patterns and playlist clips.
/// Returns the folder id.
pub fn import(project: &mut Project, song: &MidiSong, choices: &[PartChoice], name: &str, set_tempo: bool) -> u32 {
    if set_tempo {
        if let Some(b) = song.bpm {
            project.bpm = b.round().clamp(40.0, 300.0);
        }
    }
    let folder = project.new_folder();
    if let Some(f) = project.folders.iter_mut().find(|f| f.id == folder) {
        f.name = name.to_uppercase().chars().take(20).collect();
    }
    let tpq = song.ticks_per_quarter.max(1) as u64;
    let conv = |t: u64| ((t * PPQ as u64 + tpq / 2) / tpq) as u32;
    let chunk = BAR * CHUNK_BARS;
    let mut lane = project.clips.iter().map(|c| c.lane + 1).max().unwrap_or(0);

    for (part, choice) in song.parts.iter().zip(choices) {
        if !choice.include {
            continue;
        }
        let kind = if part.is_drums() {
            ChannelKind::Drums(presets::kit_presets().into_iter().find(|(n, _)| *n == choice.preset).map(|(_, k)| k).unwrap_or_else(|| presets::kit("NES KIT")))
        } else {
            ChannelKind::Synth(presets::preset(&choice.preset))
        };
        let chan = project.add_channel(&part.name, kind);
        let color = project.channel(chan).map(|c| c.color).unwrap_or(12);

        // notes in SUPER8 ticks, drum keys mapped to pads; long notes are split at chunk edges
        let mut chunks: BTreeMap<u32, Vec<Note>> = BTreeMap::new();
        for n in &part.notes {
            let key = if part.is_drums() { gm_drum_pad(n.key) } else { n.key };
            let mut start = conv(n.start);
            let end = conv(n.start + n.len).max(start + 1);
            let len_drum = STEP.min(end - start);
            let end = if part.is_drums() { start + len_drum } else { end };
            while start < end {
                let c = start / chunk;
                let local = start - c * chunk;
                let seg = (end - start).min(chunk - local);
                chunks.entry(c).or_default().push(Note { start: local, len: seg, key, vel: n.vel.max(1) });
                start += seg;
            }
        }
        // one pattern per unique chunk
        let mut unique: Vec<(Vec<Note>, u32)> = vec![];
        let mut number = 0;
        for (c, mut notes) in chunks {
            notes.sort_by_key(|n| (n.start, n.key));
            let pid = match unique.iter().find(|(v, _)| *v == notes) {
                Some((_, id)) => *id,
                None => {
                    number += 1;
                    let id = project.new_pattern();
                    let p = project.pattern_mut(id).unwrap();
                    p.name = format!("{} {}", part.name, number).chars().take(20).collect();
                    p.len = chunk;
                    p.color = color;
                    p.folder = Some(folder);
                    p.notes.insert(chan, notes.clone());
                    unique.push((notes, id));
                    id
                }
            };
            project.clips.push(Clip { pattern: pid, lane, start: c * chunk, len: chunk });
        }
        lane += 1;
    }
    folder
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Tiny SMF writer for tests: (track name, channel, program, [(start, len, key, vel)]).
    pub fn write_smf(tpq: u16, bpm: f32, tracks: &[(&str, u8, Option<u8>, Vec<(u32, u32, u8, u8)>)]) -> Vec<u8> {
        fn varlen(mut v: u32, out: &mut Vec<u8>) {
            let mut buf = vec![(v & 0x7F) as u8];
            v >>= 7;
            while v > 0 {
                buf.push((v & 0x7F) as u8 | 0x80);
                v >>= 7;
            }
            buf.reverse();
            out.extend(buf);
        }
        let mut f = b"MThd".to_vec();
        f.extend(6u32.to_be_bytes());
        f.extend(1u16.to_be_bytes());
        f.extend((tracks.len() as u16 + 1).to_be_bytes());
        f.extend(tpq.to_be_bytes());
        // tempo track
        let us = (60_000_000.0 / bpm) as u32;
        let mut t0 = vec![0, 0xFF, 0x51, 3, (us >> 16) as u8, (us >> 8) as u8, us as u8, 0, 0xFF, 0x2F, 0];
        f.extend(b"MTrk");
        f.extend((t0.len() as u32).to_be_bytes());
        f.append(&mut t0);
        for (name, ch, prog, notes) in tracks {
            let mut ev: Vec<(u32, Vec<u8>)> = vec![];
            ev.push((0, [vec![0xFF, 0x03, name.len() as u8], name.as_bytes().to_vec()].concat()));
            if let Some(p) = prog {
                ev.push((0, vec![0xC0 | ch, *p]));
            }
            for &(s, l, k, v) in notes {
                ev.push((s, vec![0x90 | ch, k, v]));
                ev.push((s + l, vec![0x90 | ch, k, 0])); // note-on vel 0 = off
            }
            ev.sort_by_key(|(t, e)| (*t, e[0] == 0x90 | ch && e.get(2) != Some(&0)));
            let mut body = vec![];
            let mut last = 0;
            for (t, e) in ev {
                varlen(t - last, &mut body);
                body.extend(e);
                last = t;
            }
            body.extend([0, 0xFF, 0x2F, 0]);
            f.extend(b"MTrk");
            f.extend((body.len() as u32).to_be_bytes());
            f.extend(body);
        }
        f
    }

    fn sample_song() -> Vec<u8> {
        let q = 480;
        let mut drums = vec![];
        for bar in 0..8 {
            for beat in 0..4 {
                let t = (bar * 4 + beat) * q;
                drums.push((t, q / 4, if beat % 2 == 0 { 36 } else { 38 }, 100));
                drums.push((t, q / 4, 42, 80));
            }
        }
        let bass: Vec<_> = (0..16).map(|i| (i * 2 * q, q * 2, 40 + (i % 4) as u8, 100)).collect();
        let pad = vec![(0, q * 4 * 8, 64, 90)]; // one note held for 8 bars
        write_smf(q as u16, 120.0, &[("DRUMS", 9, None, drums), ("BASS", 0, Some(33), bass), ("PAD", 1, Some(48), pad)])
    }

    #[test]
    fn parse_basic_file() {
        let s = parse(&sample_song()).unwrap();
        assert_eq!(s.ticks_per_quarter, 480);
        assert!((s.bpm.unwrap() - 120.0).abs() < 0.01);
        assert_eq!(s.parts.len(), 3);
        assert_eq!(s.parts[0].notes.len(), 64);
        assert!(s.parts[0].is_drums());
        assert_eq!(s.parts[1].program, Some(33));
        assert_eq!(s.parts[2].notes[0].len, 480 * 32);
    }

    #[test]
    fn import_dedupes_and_maps() {
        let s = parse(&sample_song()).unwrap();
        let mut p = Project::empty();
        let choices: Vec<PartChoice> = s.parts.iter().enumerate().map(|(i, part)| PartChoice { include: true, preset: guess_preset(part, Style::Mixed, i).into() }).collect();
        assert_eq!(choices[1].preset, "TRIANGLE BASS");
        assert_eq!(choices[2].preset, "STRINGS");
        let folder = import(&mut p, &s, &choices, "test", true);
        assert_eq!(p.channels.len(), 3);
        assert!(p.channels[0].is_drums());
        // 8 bars of the same drum beat = 1 unique 4-bar pattern used twice
        let drum_pats: Vec<_> = p.patterns.iter().filter(|pt| pt.notes.contains_key(&p.channels[0].id)).collect();
        assert_eq!(drum_pats.len(), 1);
        assert_eq!(p.clips.iter().filter(|c| c.pattern == drum_pats[0].id).count(), 2);
        // kick -> pad 0, snare -> pad 1, hat -> pad 2
        let keys: std::collections::BTreeSet<u8> = drum_pats[0].notes_for(p.channels[0].id).iter().map(|n| n.key).collect();
        assert_eq!(keys.into_iter().collect::<Vec<_>>(), vec![0, 1, 2]);
        // the 8 bar pad note is split into two 4 bar notes
        let pad_notes: usize = p.patterns.iter().map(|pt| pt.notes_for(p.channels[2].id).len()).sum();
        assert_eq!(pad_notes, 1, "both halves are identical so they share a pattern");
        assert!(p.patterns.iter().all(|pt| pt.folder == Some(folder)));
        assert_eq!(p.bpm, 120.0);
        // separate lanes per part
        let lanes: std::collections::BTreeSet<u32> = p.clips.iter().map(|c| c.lane).collect();
        assert_eq!(lanes.len(), 3);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse(b"hello").is_err());
        assert!(parse(&[]).is_err());
    }
}
