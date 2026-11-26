//! Cross-platform audio output (cpal) with a lock-light ring buffer, linear resampling
//! from 48 kHz stereo to the device format, volume and mute.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

/// Internal sample rate of every RustMesh audio pipeline.
pub const PIPELINE_RATE: u32 = 48_000;

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("no audio output device available")]
    NoDevice,
    #[error("audio device error: {0}")]
    Device(String),
}

struct Shared {
    buf: Mutex<VecDeque<[f32; 2]>>,
    volume: AtomicU32,
    muted: AtomicBool,
    played: AtomicU64,
    alive: AtomicBool,
    max_queue: usize,
}

/// A running audio output. Dropping it stops playback.
pub struct AudioSink {
    shared: Arc<Shared>,
    device_name: String,
    device_rate: u32,
}

impl AudioSink {
    /// Open the default output device. The stream lives on its own thread because cpal
    /// streams are not `Send` on every platform.
    pub fn open() -> Result<Self, AudioError> {
        Self::open_named(None)
    }

    /// Open a specific output device by name (falls back to the system default).
    pub fn open_named(device_name: Option<&str>) -> Result<Self, AudioError> {
        let want = device_name.map(str::to_string);
        let shared = Arc::new(Shared {
            buf: Mutex::new(VecDeque::with_capacity(PIPELINE_RATE as usize)),
            volume: AtomicU32::new(1.0f32.to_bits()),
            muted: AtomicBool::new(false),
            played: AtomicU64::new(0),
            alive: AtomicBool::new(true),
            max_queue: PIPELINE_RATE as usize * 2,
        });
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(String, u32), AudioError>>();
        let thread_shared = shared.clone();
        std::thread::Builder::new()
            .name("rustmesh-audio-out".into())
            .spawn(move || {
                let result = (|| {
                    let host = cpal::default_host();
                    let named =
                        want.as_deref().and_then(|w| host.output_devices().ok()?.find(|d| d.description().is_ok_and(|x| x.name() == w)));
                    let device = match named {
                        Some(d) => d,
                        None => host.default_output_device().ok_or(AudioError::NoDevice)?,
                    };
                    let name = device.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "default".into());
                    let supported = device.default_output_config().map_err(|e| AudioError::Device(e.to_string()))?;
                    let config = supported.config();
                    let rate = config.sample_rate;
                    let stream = match supported.sample_format() {
                        SampleFormat::F32 => build::<f32>(&device, config, thread_shared.clone()),
                        SampleFormat::I16 => build::<i16>(&device, config, thread_shared.clone()),
                        SampleFormat::U16 => build::<u16>(&device, config, thread_shared.clone()),
                        SampleFormat::I32 => build::<i32>(&device, config, thread_shared.clone()),
                        other => Err(AudioError::Device(format!("unsupported sample format {other:?}"))),
                    }?;
                    stream.play().map_err(|e| AudioError::Device(e.to_string()))?;
                    Ok((stream, name, rate))
                })();
                match result {
                    Ok((stream, name, rate)) => {
                        let _ = ready_tx.send(Ok((name, rate)));
                        while thread_shared.alive.load(Ordering::Relaxed) {
                            std::thread::sleep(std::time::Duration::from_millis(50));
                        }
                        drop(stream);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })
            .map_err(|e| AudioError::Device(e.to_string()))?;
        let (device_name, device_rate) = ready_rx.recv().map_err(|_| AudioError::NoDevice)??;
        Ok(Self { shared, device_name, device_rate })
    }

    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    pub fn device_rate(&self) -> u32 {
        self.device_rate
    }

    /// Queue interleaved stereo samples at [`PIPELINE_RATE`]. Mono input: pass `channels = 1`.
    pub fn push(&self, samples: &[f32], channels: usize) {
        let mut buf = self.shared.buf.lock().unwrap_or_else(|p| p.into_inner());
        match channels {
            1 => buf.extend(samples.iter().map(|s| [*s, *s])),
            _ => buf.extend(samples.chunks_exact(channels).map(|c| [c[0], c[1]])),
        }
        let excess = buf.len().saturating_sub(self.shared.max_queue);
        buf.drain(..excess);
    }

    /// Frames waiting to be played.
    pub fn queued_frames(&self) -> usize {
        self.shared.buf.lock().unwrap_or_else(|p| p.into_inner()).len()
    }

    pub fn queued_seconds(&self) -> f64 {
        self.queued_frames() as f64 / PIPELINE_RATE as f64
    }

    pub fn clear(&self) {
        self.shared.buf.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    pub fn set_volume(&self, v: f32) {
        self.shared.volume.store(v.clamp(0.0, 2.0).to_bits(), Ordering::Relaxed);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.shared.volume.load(Ordering::Relaxed))
    }

    pub fn set_muted(&self, m: bool) {
        self.shared.muted.store(m, Ordering::Relaxed);
    }

    pub fn is_muted(&self) -> bool {
        self.shared.muted.load(Ordering::Relaxed)
    }

    /// Seconds of pipeline audio actually played.
    pub fn played_seconds(&self) -> f64 {
        self.shared.played.load(Ordering::Relaxed) as f64 / PIPELINE_RATE as f64
    }
}

impl Drop for AudioSink {
    fn drop(&mut self) {
        self.shared.alive.store(false, Ordering::Relaxed);
    }
}

fn build<T: SizedSample + FromSample<f32> + Send + 'static>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: Arc<Shared>,
) -> Result<cpal::Stream, AudioError> {
    let channels = config.channels as usize;
    let step = PIPELINE_RATE as f64 / config.sample_rate as f64;
    let mut frac = 0.0f64;
    let mut cur = [0.0f32; 2];
    let mut next = [0.0f32; 2];
    device
        .build_output_stream::<T, _, _>(
            config,
            move |out: &mut [T], _| {
                let vol = if shared.muted.load(Ordering::Relaxed) { 0.0 } else { f32::from_bits(shared.volume.load(Ordering::Relaxed)) };
                let mut buf = shared.buf.lock().unwrap_or_else(|p| p.into_inner());
                let mut consumed = 0u64;
                for frame in out.chunks_mut(channels.max(1)) {
                    let t = frac as f32;
                    let l = (cur[0] + (next[0] - cur[0]) * t) * vol;
                    let r = (cur[1] + (next[1] - cur[1]) * t) * vol;
                    for (i, s) in frame.iter_mut().enumerate() {
                        let v = match i {
                            0 => l,
                            1 => r,
                            _ => (l + r) * 0.5,
                        };
                        *s = T::from_sample(v.clamp(-1.0, 1.0));
                    }
                    frac += step;
                    while frac >= 1.0 {
                        frac -= 1.0;
                        cur = next;
                        next = match buf.pop_front() {
                            Some(f) => {
                                consumed += 1;
                                f
                            }
                            None => [0.0, 0.0],
                        };
                    }
                }
                shared.played.fetch_add(consumed, Ordering::Relaxed);
            },
            |e| tracing::warn!(error = %e, "audio output stream error"),
            None,
        )
        .map_err(|e| AudioError::Device(e.to_string()))
}
