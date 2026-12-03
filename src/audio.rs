//! Real-time audio output via cpal. The engine lives on the audio thread and
//! is driven by commands sent from the UI over a channel.

use crate::engine::{Cmd, Engine, Shared};
use crate::project::Project;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

pub struct Audio {
    _stream: Option<cpal::Stream>,
    tx: Sender<Cmd>,
    pub shared: Arc<Shared>,
    pub sample_rate: u32,
    pub error: Option<String>,
}

impl Audio {
    pub fn start(project: Arc<Project>) -> Self {
        let shared = Arc::new(Shared::new());
        let (tx, rx) = channel();
        match open_stream(project, shared.clone(), rx) {
            Ok((stream, sr)) => Self { _stream: Some(stream), tx, shared, sample_rate: sr, error: None },
            Err(e) => {
                eprintln!("audio output unavailable: {e}");
                Self { _stream: None, tx, shared, sample_rate: 0, error: Some(e) }
            }
        }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

fn open_stream(project: Arc<Project>, shared: Arc<Shared>, rx: Receiver<Cmd>) -> Result<(cpal::Stream, u32), String> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("no output device")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let mut config: cpal::StreamConfig = supported.into();
    // ask for a small buffer for responsive note previews, if the device allows it
    config.buffer_size = cpal::BufferSize::Fixed(512);
    let try_build = |config: cpal::StreamConfig, project: Arc<Project>, shared: Arc<Shared>, rx: Receiver<Cmd>| {
        match format {
            cpal::SampleFormat::F32 => build::<f32>(&device, config, project, shared, rx),
            cpal::SampleFormat::I16 => build::<i16>(&device, config, project, shared, rx),
            cpal::SampleFormat::I32 => build::<i32>(&device, config, project, shared, rx),
            cpal::SampleFormat::U16 => build::<u16>(&device, config, project, shared, rx),
            other => Err((format!("unsupported sample format {other}"), rx)),
        }
    };
    let sr = config.sample_rate;
    match try_build(config.clone(), project.clone(), shared.clone(), rx) {
        Ok(s) => Ok((s, sr)),
        Err((_, rx)) => {
            config.buffer_size = cpal::BufferSize::Default;
            try_build(config, project, shared, rx).map(|s| (s, sr)).map_err(|(e, _)| e)
        }
    }
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    project: Arc<Project>,
    shared: Arc<Shared>,
    rx: Receiver<Cmd>,
) -> Result<cpal::Stream, (String, Receiver<Cmd>)>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let sr = config.sample_rate as f64;
    // The receiver must move into the callback; keep a way to hand it back on failure.
    let rx_cell = Arc::new(std::sync::Mutex::new(Some(rx)));
    let rx_cb = rx_cell.clone();
    let mut engine = Engine::new(project, sr, shared);
    let mut scratch: Vec<f32> = vec![0.0; 8192];
    let mut local_rx: Option<Receiver<Cmd>> = None;
    let result = device.build_output_stream(
        config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            if local_rx.is_none() {
                local_rx = rx_cb.lock().ok().and_then(|mut g| g.take());
            }
            if let Some(rx) = &local_rx {
                while let Ok(cmd) = rx.try_recv() {
                    engine.handle(cmd);
                }
            }
            if crate::platform::audio_paused() {
                // app in the background: silence, and the song waits where it is
                for s in data.iter_mut() {
                    *s = T::from_sample(0.0);
                }
                return;
            }
            let frames = data.len() / channels.max(1);
            if scratch.len() < frames * 2 {
                scratch.resize(frames * 2, 0.0);
            }
            let buf = &mut scratch[..frames * 2];
            engine.render(buf);
            for (i, frame) in data.chunks_mut(channels).enumerate() {
                let l = buf[i * 2];
                let r = buf[i * 2 + 1];
                match frame.len() {
                    1 => frame[0] = T::from_sample((l + r) * 0.5),
                    _ => {
                        frame[0] = T::from_sample(l);
                        frame[1] = T::from_sample(r);
                        for s in frame.iter_mut().skip(2) {
                            *s = T::from_sample(0.0);
                        }
                    }
                }
            }
        },
        |err| eprintln!("audio stream error: {err}"),
        None,
    );
    match result {
        Ok(stream) => match stream.play() {
            Ok(()) => Ok(stream),
            Err(e) => Err((e.to_string(), take_back(&rx_cell))),
        },
        Err(e) => Err((e.to_string(), take_back(&rx_cell))),
    }
}

fn take_back(cell: &Arc<std::sync::Mutex<Option<Receiver<Cmd>>>>) -> Receiver<Cmd> {
    cell.lock().unwrap().take().unwrap_or_else(|| channel().1)
}
