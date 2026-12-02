//! Offline rendering to WAV / MP3 / OGG.

use crate::engine::{render_offline, PlayMode};
use crate::project::Project;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::num::{NonZeroU32, NonZeroU8};
use std::path::Path;
use std::sync::Arc;

pub const EXPORT_RATE: u32 = 44100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Wav,
    Mp3,
    Ogg,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Wav, Format::Mp3, Format::Ogg];
    pub fn ext(self) -> &'static str {
        match self {
            Format::Wav => "wav",
            Format::Mp3 => "mp3",
            Format::Ogg => "ogg",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Format::Wav => "WAV (16-BIT)",
            Format::Mp3 => "MP3 (320K)",
            Format::Ogg => "OGG VORBIS",
        }
    }
}

pub fn export(project: Arc<Project>, mode: PlayMode, loops: u32, fmt: Format, path: &Path, progress: impl FnMut(f32)) -> Result<(), String> {
    let audio = render_offline(project, EXPORT_RATE as f64, mode, loops, progress);
    match fmt {
        Format::Wav => write_wav(&audio, path),
        Format::Mp3 => write_mp3(&audio, path),
        Format::Ogg => write_ogg(&audio, path),
    }
}

fn to_i16(x: f32) -> i16 {
    (x.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

fn write_wav(audio: &[f32], path: &Path) -> Result<(), String> {
    let spec = hound::WavSpec { channels: 2, sample_rate: EXPORT_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).map_err(|e| e.to_string())?;
    for &s in audio {
        w.write_sample(to_i16(s)).map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())
}

fn write_mp3(audio: &[f32], path: &Path) -> Result<(), String> {
    use mp3lame_encoder::{Bitrate, Builder, DualPcm, FlushNoGap, Quality};
    let mut b = Builder::new().ok_or("could not create LAME encoder")?;
    b.set_num_channels(2).map_err(|e| format!("{e:?}"))?;
    b.set_sample_rate(EXPORT_RATE).map_err(|e| format!("{e:?}"))?;
    b.set_brate(Bitrate::Kbps320).map_err(|e| format!("{e:?}"))?;
    b.set_quality(Quality::Best).map_err(|e| format!("{e:?}"))?;
    let mut enc = b.build().map_err(|e| format!("{e:?}"))?;
    let left: Vec<i16> = audio.iter().step_by(2).map(|&x| to_i16(x)).collect();
    let right: Vec<i16> = audio.iter().skip(1).step_by(2).map(|&x| to_i16(x)).collect();
    let mut out = Vec::new();
    for (l, r) in left.chunks(8192).zip(right.chunks(8192)) {
        out.reserve(mp3lame_encoder::max_required_buffer_size(l.len()));
        enc.encode_to_vec(DualPcm { left: l, right: r }, &mut out).map_err(|e| format!("{e:?}"))?;
    }
    out.reserve(8192);
    enc.flush_to_vec::<FlushNoGap>(&mut out).map_err(|e| format!("{e:?}"))?;
    let mut f = File::create(path).map_err(|e| e.to_string())?;
    f.write_all(&out).map_err(|e| e.to_string())
}

fn write_ogg(audio: &[f32], path: &Path) -> Result<(), String> {
    use vorbis_rs::{VorbisBitrateManagementStrategy, VorbisEncoderBuilder};
    let f = BufWriter::new(File::create(path).map_err(|e| e.to_string())?);
    let mut b = VorbisEncoderBuilder::new(NonZeroU32::new(EXPORT_RATE).unwrap(), NonZeroU8::new(2).unwrap(), f)
        .map_err(|e| e.to_string())?;
    b.bitrate_management_strategy(VorbisBitrateManagementStrategy::QualityVbr { target_quality: 0.8 });
    let mut enc = b.build().map_err(|e| e.to_string())?;
    let left: Vec<f32> = audio.iter().step_by(2).copied().collect();
    let right: Vec<f32> = audio.iter().skip(1).step_by(2).copied().collect();
    for (l, r) in left.chunks(4096).zip(right.chunks(4096)) {
        enc.encode_audio_block([l, r]).map_err(|e| e.to_string())?;
    }
    enc.finish().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets;

    #[test]
    fn export_all_formats() {
        let p = Arc::new(presets::demo_project());
        let dir = std::env::temp_dir().join("super8daw_test");
        std::fs::create_dir_all(&dir).unwrap();
        for f in Format::ALL {
            let path = dir.join(format!("demo.{}", f.ext()));
            export(p.clone(), PlayMode::Song, 1, f, &path, |_| {}).unwrap();
            let size = std::fs::metadata(&path).unwrap().len();
            assert!(size > 50_000, "{:?} too small: {size}", f);
        }
    }
}
