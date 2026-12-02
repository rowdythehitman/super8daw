//! WAV -> SNES BRR sample conversion.

use crate::chip::snes::BrrSample;
use crate::project::UserSample;
use std::path::Path;
use std::sync::Arc;

pub struct Wav {
    /// mono, -1..1
    pub pcm: Vec<f32>,
    pub rate: u32,
    pub channels: u16,
}

impl Wav {
    pub fn secs(&self) -> f32 {
        self.pcm.len() as f32 / self.rate.max(1) as f32
    }
}

pub fn read_wav(path: &Path) -> Result<Wav, String> {
    let mut r = hound::WavReader::open(path).map_err(|e| format!("can't read WAV: {e}"))?;
    let spec = r.spec();
    let ch = spec.channels.max(1) as usize;
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>().map_err(|e| e.to_string())?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample.clamp(1, 32) - 1)) as f32;
            r.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>().map_err(|e| e.to_string())?
        }
    };
    let pcm = interleaved.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect::<Vec<_>>();
    if pcm.is_empty() {
        return Err("the WAV file is empty".into());
    }
    Ok(Wav { pcm, rate: spec.sample_rate, channels: spec.channels })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    /// full S-DSP rate
    Hi,
    /// half rate: a lot of SNES games stored samples like this
    Mid,
    /// crunchy
    Lo,
}

impl Quality {
    pub const ALL: [Quality; 3] = [Quality::Hi, Quality::Mid, Quality::Lo];
    pub fn rate(self) -> u32 {
        match self {
            Quality::Hi => 32000,
            Quality::Mid => 16000,
            Quality::Lo => 8000,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Quality::Hi => "32 KHZ (CLEAN)",
            Quality::Mid => "16 KHZ (CLASSIC)",
            Quality::Lo => "8 KHZ (CRUNCHY)",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub name: String,
    pub root_key: u8,
    pub quality: Quality,
    pub trim: bool,
    pub normalize: bool,
    pub max_secs: f32,
    /// loop from this fraction of the sample to the end (None = one-shot)
    pub loop_from: Option<f32>,
}

impl Default for Options {
    fn default() -> Self {
        Self { name: "SAMPLE".into(), root_key: 60, quality: Quality::Mid, trim: true, normalize: true, max_secs: 6.0, loop_from: None }
    }
}

/// Windowed-sinc resampler (anti-aliased when going down in rate).
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let n_out = ((x.len() as f64) / ratio).floor() as usize;
    let fc = (1.0 / ratio).min(1.0) * 0.95; // cutoff relative to the input Nyquist
    let taps = 16i64;
    let mut out = Vec::with_capacity(n_out);
    for j in 0..n_out {
        let t = j as f64 * ratio;
        let c = t.floor() as i64;
        let mut acc = 0.0f64;
        let mut wsum = 0.0f64;
        for k in (c - taps + 1)..=(c + taps) {
            if k < 0 || k as usize >= x.len() {
                continue;
            }
            let d = t - k as f64;
            let sinc = if d.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * fc * d).sin() / (std::f64::consts::PI * fc * d) };
            let w = 0.5 + 0.5 * (std::f64::consts::PI * d / taps as f64).cos(); // Hann window
            let h = fc * sinc * w;
            acc += x[k as usize] as f64 * h;
            wsum += h;
        }
        out.push(if wsum.abs() > 1e-9 { (acc / wsum) as f32 } else { 0.0 });
    }
    out
}

/// Prepare the PCM that will be encoded: trimmed, resampled, normalised, cut to length.
/// Returns (pcm at the target rate, loop start).
pub fn prepare(wav: &Wav, o: &Options) -> (Vec<f32>, Option<usize>) {
    let mut pcm: &[f32] = &wav.pcm;
    if o.trim {
        let peak = pcm.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let thr = peak * 0.004;
        let a = pcm.iter().position(|s| s.abs() > thr).unwrap_or(0);
        let b = pcm.iter().rposition(|s| s.abs() > thr).map(|i| i + 1).unwrap_or(pcm.len());
        pcm = &pcm[a..b.max(a + 1).min(pcm.len())];
    }
    let max_in = (o.max_secs.max(0.05) * wav.rate as f32) as usize;
    let pcm = &pcm[..pcm.len().min(max_in)];
    let mut out = resample(pcm, wav.rate, o.quality.rate());
    if o.normalize {
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        if peak > 1e-6 {
            out.iter_mut().for_each(|s| *s *= 0.95 / peak);
        }
    }
    // BRR works in blocks of 16 samples
    while out.len() % 16 != 0 {
        out.push(0.0);
    }
    let loop_start = o.loop_from.map(|f| {
        let ls = (f.clamp(0.0, 0.98) * out.len() as f32) as usize / 16 * 16;
        ls.min(out.len().saturating_sub(16))
    });
    if loop_start.is_none() {
        // short fade-out so one-shots end without a click
        let n = out.len().min(64);
        let len = out.len();
        for (i, s) in out[len - n..].iter_mut().enumerate() {
            *s *= 1.0 - i as f32 / n as f32;
        }
    }
    (out, loop_start)
}

/// Bytes of BRR data the sample will take (9 bytes per 16 samples).
pub fn estimate_bytes(wav: &Wav, o: &Options) -> usize {
    let secs = wav.secs().min(o.max_secs);
    ((secs * o.quality.rate() as f32) as usize).div_ceil(16) * 9
}

pub fn build(id: u32, wav: &Wav, o: &Options) -> UserSample {
    let (pcm, loop_start) = prepare(wav, o);
    let rate = o.quality.rate();
    let data = Arc::new(BrrSample::from_f32(o.name.clone(), &pcm, loop_start, UserSample::base_freq(o.root_key, rate)));
    UserSample { id, name: o.name.clone(), root_key: o.root_key, rate, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, freq: f32, secs: f32) -> Wav {
        let n = (rate as f32 * secs) as usize;
        Wav { pcm: (0..n).map(|i| (i as f32 / rate as f32 * freq * std::f32::consts::TAU).sin() * 0.5).collect(), rate, channels: 1 }
    }

    #[test]
    fn resample_keeps_pitch_and_length() {
        let w = sine(44100, 441.0, 1.0);
        let out = resample(&w.pcm, 44100, 16000);
        assert!((out.len() as i64 - 16000).abs() < 4);
        let crossings = out.windows(2).filter(|p| p[0] < 0.0 && p[1] >= 0.0).count();
        assert!((crossings as i64 - 441).abs() <= 2, "{crossings}");
    }

    #[test]
    fn build_plays_at_root_key() {
        // a 440 Hz sine imported with root A4 should play at 440 Hz on A4
        let w = sine(44100, 440.0, 0.5);
        let s = build(1, &w, &Options { root_key: 69, quality: Quality::Hi, loop_from: Some(0.5), ..Default::default() });
        assert!((s.data.base_freq - 440.0).abs() < 0.01);
        assert_eq!(s.data.loop_start.unwrap() % 16, 0);
        assert!(s.data.pcm.iter().any(|&x| x.abs() > 20000), "normalised");
        // 16 kHz stores half the data, and compensates the pitch
        let s16 = build(2, &w, &Options { root_key: 69, quality: Quality::Mid, ..Default::default() });
        assert!((s16.data.base_freq - 880.0).abs() < 0.01);
        assert!(s16.data.brr_bytes < s.data.brr_bytes);
    }

    #[test]
    fn trim_removes_silence() {
        let mut w = sine(32000, 300.0, 0.25);
        let mut padded = vec![0.0; 16000];
        padded.append(&mut w.pcm);
        padded.extend(vec![0.0; 16000]);
        w.pcm = padded;
        let (pcm, _) = prepare(&w, &Options { quality: Quality::Hi, ..Default::default() });
        assert!(pcm.len() < 9000, "{}", pcm.len());
    }

    #[test]
    fn user_sample_survives_save_load() {
        let w = sine(22050, 220.0, 0.3);
        let s = build(7, &w, &Options { name: "VOX".into(), root_key: 57, loop_from: Some(0.25), ..Default::default() });
        let mut p = crate::project::Project::empty();
        p.samples.push(s.clone());
        let json = serde_json::to_string(&p).unwrap();
        let q: crate::project::Project = serde_json::from_str(&json).unwrap();
        assert!(q.samples[0] == s);
        assert_eq!(q.samples[0].data.pcm, s.data.pcm);
        assert_eq!(q.samples[0].data.loop_start, s.data.loop_start);
    }
}
