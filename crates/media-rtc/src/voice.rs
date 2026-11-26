//! Voice: capture → resample → RNNoise (nnnoiseless) → VAD / push-to-talk gate → Opus,
//! and per-peer Opus decode → jitter buffer → mixer → output.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use media_player::{AudioSink, PIPELINE_RATE};
use nnnoiseless::DenoiseState;
use opus::{Application, Bitrate, Channels};
use serde::{Deserialize, Serialize};

use crate::packet::{MediaKind, MediaPacket};

/// RNNoise frame: 10 ms at 48 kHz.
pub const DENOISE_FRAME: usize = DenoiseState::FRAME_SIZE;
/// Opus frame: 20 ms at 48 kHz mono.
pub const OPUS_FRAME: usize = 960;

#[derive(Debug, thiserror::Error)]
pub enum VoiceError {
    #[error("no audio input device")]
    NoInput,
    #[error("audio device error: {0}")]
    Device(String),
    #[error("opus: {0}")]
    Opus(String),
}

/// User-tunable voice settings (Settings → Voice & Video).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    pub noise_suppression: bool,
    /// Voice activity threshold in dBFS (e.g. −50.0). Ignored with push-to-talk.
    pub vad_threshold_db: f32,
    pub push_to_talk: bool,
    pub input_gain: f32,
    pub bitrate: i32,
    /// Microphone by device name (`None` = system default).
    pub input_device: Option<String>,
    /// Speakers / headset by device name (`None` = system default).
    pub output_device: Option<String>,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            noise_suppression: true,
            vad_threshold_db: -50.0,
            push_to_talk: false,
            input_gain: 1.0,
            bitrate: 32_000,
            input_device: None,
            output_device: None,
        }
    }
}

/// RMS level in dBFS of samples in [-1, 1].
pub fn level_db(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return -120.0;
    }
    let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
    20.0 * rms.max(1e-6).log10()
}

/// The device-independent send-side DSP chain.
pub struct VoiceProcessor {
    pub settings: VoiceSettings,
    denoise: Box<DenoiseState<'static>>,
    encoder: opus::Encoder,
    pending: Vec<f32>,
    opus_buf: Vec<f32>,
    hangover: u32,
    seq: u32,
    ts_ms: u32,
    /// Last computed input level (dBFS) for the settings meter.
    pub last_level_db: f32,
    pub speaking: bool,
}

impl VoiceProcessor {
    pub fn new(settings: VoiceSettings) -> Result<Self, VoiceError> {
        let mut encoder =
            opus::Encoder::new(PIPELINE_RATE, Channels::Mono, Application::Voip).map_err(|e| VoiceError::Opus(e.to_string()))?;
        encoder.set_bitrate(Bitrate::Bits(settings.bitrate)).map_err(|e| VoiceError::Opus(e.to_string()))?;
        let _ = encoder.set_inband_fec(true);
        let _ = encoder.set_packet_loss_perc(10);
        Ok(Self {
            settings,
            denoise: DenoiseState::new(),
            encoder,
            pending: Vec::with_capacity(DENOISE_FRAME * 4),
            opus_buf: Vec::with_capacity(OPUS_FRAME),
            hangover: 0,
            seq: 0,
            ts_ms: 0,
            last_level_db: -120.0,
            speaking: false,
        })
    }

    /// Change the Opus bitrate (bits per second, clamped to 8–256 kbps).
    pub fn set_bitrate(&mut self, bps: i32) {
        let bps = bps.clamp(8_000, 256_000);
        if self.encoder.set_bitrate(Bitrate::Bits(bps)).is_ok() {
            self.settings.bitrate = bps;
        }
    }

    /// Feed 48 kHz mono samples. `transmit` is false while muted or PTT is released.
    /// Returns encoded audio packets ready to send.
    pub fn process(&mut self, input: &[f32], transmit: bool) -> Vec<MediaPacket> {
        self.pending.extend(input.iter().map(|s| (s * self.settings.input_gain).clamp(-1.0, 1.0)));
        let mut out = Vec::new();
        let mut scaled_in = [0.0f32; DENOISE_FRAME];
        let mut scaled_out = [0.0f32; DENOISE_FRAME];
        while self.pending.len() >= DENOISE_FRAME {
            let frame: Vec<f32> = self.pending.drain(..DENOISE_FRAME).collect();
            let (clean, vad_prob) = if self.settings.noise_suppression {
                for (d, s) in scaled_in.iter_mut().zip(&frame) {
                    *d = s * 32768.0;
                }
                let p = self.denoise.process_frame(&mut scaled_out, &scaled_in);
                (scaled_out.iter().map(|s| s / 32768.0).collect::<Vec<_>>(), p)
            } else {
                (frame, 1.0)
            };
            self.last_level_db = level_db(&clean);
            let active = if self.settings.push_to_talk {
                transmit
            } else {
                let voice = self.last_level_db > self.settings.vad_threshold_db && vad_prob > 0.15;
                if voice {
                    self.hangover = 20; // 200 ms
                } else {
                    self.hangover = self.hangover.saturating_sub(1);
                }
                transmit && (voice || self.hangover > 0)
            };
            self.speaking = active;
            self.opus_buf.extend_from_slice(&clean);
            if self.opus_buf.len() >= OPUS_FRAME {
                let frame: Vec<f32> = self.opus_buf.drain(..OPUS_FRAME).collect();
                self.ts_ms = self.ts_ms.wrapping_add(20);
                if active {
                    let mut buf = [0u8; 1500];
                    if let Ok(n) = self.encoder.encode_float(&frame, &mut buf) {
                        out.push(MediaPacket {
                            kind: MediaKind::Audio,
                            seq: self.seq,
                            ts_ms: self.ts_ms,
                            frame_id: self.seq,
                            frag_idx: 0,
                            frag_count: 1,
                            flags: 0,
                            payload: buf[..n].to_vec(),
                        });
                        self.seq = self.seq.wrapping_add(1);
                    }
                }
            }
        }
        out
    }
}

/// Per-peer receive state: Opus decoder + small reorder/jitter buffer.
pub struct PeerAudio {
    decoder: opus::Decoder,
    jitter: BTreeMap<u32, Vec<u8>>,
    next_seq: Option<u32>,
    pcm: VecDeque<f32>,
    pub volume: f32,
    pub last_voice: Option<Instant>,
}

impl PeerAudio {
    pub fn new() -> Result<Self, VoiceError> {
        Ok(Self {
            decoder: opus::Decoder::new(PIPELINE_RATE, Channels::Mono).map_err(|e| VoiceError::Opus(e.to_string()))?,
            jitter: BTreeMap::new(),
            next_seq: None,
            pcm: VecDeque::new(),
            volume: 1.0,
            last_voice: None,
        })
    }

    /// Insert a packet; decodes everything that is now in order (with PLC for gaps).
    pub fn push(&mut self, p: MediaPacket) {
        if self.next_seq.is_some_and(|n| p.seq < n && n - p.seq < 1000) {
            return; // late duplicate
        }
        self.jitter.insert(p.seq, p.payload);
        // Keep ~60 ms of reordering slack.
        while self.jitter.len() > 3 || self.next_seq.is_none() && !self.jitter.is_empty() {
            let (&seq, _) = self.jitter.iter().next().expect("non-empty");
            if let Some(expected) = self.next_seq
                && seq > expected
                && seq - expected < 50
            {
                for _ in expected..seq {
                    self.decode(None);
                }
            }
            let data = self.jitter.remove(&seq).expect("present");
            self.decode(Some(&data));
            self.next_seq = Some(seq.wrapping_add(1));
            if self.jitter.len() <= 2 {
                break;
            }
        }
    }

    fn decode(&mut self, data: Option<&[u8]>) {
        let mut out = [0f32; OPUS_FRAME * 3];
        let n = match data {
            Some(d) => self.decoder.decode_float(d, &mut out, false),
            None => self.decoder.decode_float(&[], &mut out, false),
        }
        .unwrap_or(0);
        if data.is_some() && level_db(&out[..n]) > -55.0 {
            self.last_voice = Some(Instant::now());
        }
        self.pcm.extend(out[..n].iter().map(|s| s * self.volume));
        let max = PIPELINE_RATE as usize / 2;
        if self.pcm.len() > max {
            let drop = self.pcm.len() - max;
            self.pcm.drain(..drop);
        }
    }

    /// Pull up to `n` mixed-ready samples (zero padded).
    pub fn pull(&mut self, n: usize, out: &mut [f32]) {
        for o in out.iter_mut().take(n) {
            *o += self.pcm.pop_front().unwrap_or(0.0);
        }
    }

    pub fn is_speaking(&self) -> bool {
        self.last_voice.is_some_and(|t| t.elapsed() < Duration::from_millis(300))
    }
}

struct EngineShared {
    muted: AtomicBool,
    deafened: AtomicBool,
    ptt: AtomicBool,
    speaking: AtomicBool,
    level_db_bits: AtomicU32,
    peers: Mutex<HashMap<[u8; 32], PeerAudio>>,
    alive: AtomicBool,
    settings: Mutex<VoiceSettings>,
}

/// Live voice engine bound to the default input/output devices.
pub struct VoiceEngine {
    shared: Arc<EngineShared>,
    sink: Option<Arc<AudioSink>>,
}

impl VoiceEngine {
    /// Start capture and playback. Encoded packets are handed to `on_packet`.
    pub fn start(settings: VoiceSettings, on_packet: impl Fn(Vec<u8>) + Send + 'static) -> Result<Self, VoiceError> {
        let shared = Arc::new(EngineShared {
            muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            ptt: AtomicBool::new(false),
            speaking: AtomicBool::new(false),
            level_db_bits: AtomicU32::new((-120.0f32).to_bits()),
            peers: Mutex::new(HashMap::new()),
            alive: AtomicBool::new(true),
            settings: Mutex::new(settings.clone()),
        });
        let sink = AudioSink::open_named(settings.output_device.as_deref()).ok().map(Arc::new);
        let input_name = settings.input_device.clone();
        // Capture thread: owns the cpal input stream and the DSP chain.
        let (raw_tx, raw_rx) = std::sync::mpsc::sync_channel::<Vec<f32>>(64);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), VoiceError>>();
        let cap_shared = shared.clone();
        std::thread::Builder::new()
            .name("rustmesh-voice-capture".into())
            .spawn(move || {
                let res = (|| {
                    let host = cpal::default_host();
                    let named = input_name
                        .as_deref()
                        .and_then(|want| host.input_devices().ok()?.find(|d| d.description().is_ok_and(|x| x.name() == want)));
                    let dev = match named {
                        Some(d) => d,
                        None => host.default_input_device().ok_or(VoiceError::NoInput)?,
                    };
                    let cfg = dev.default_input_config().map_err(|e| VoiceError::Device(e.to_string()))?;
                    let config = cfg.config();
                    let channels = config.channels as usize;
                    let rate = config.sample_rate;
                    let mut resampler = MonoResampler::new(rate);
                    let stream = dev
                        .build_input_stream::<f32, _, _>(
                            config,
                            move |data: &[f32], _| {
                                let mono: Vec<f32> = data.chunks(channels.max(1)).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
                                let _ = raw_tx.try_send(resampler.process(&mono));
                            },
                            |e| tracing::warn!(error = %e, "audio input error"),
                            None,
                        )
                        .map_err(|e| VoiceError::Device(e.to_string()))?;
                    stream.play().map_err(|e| VoiceError::Device(e.to_string()))?;
                    Ok(stream)
                })();
                match res {
                    Ok(stream) => {
                        let _ = ready_tx.send(Ok(()));
                        while cap_shared.alive.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        drop(stream);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })
            .map_err(|e| VoiceError::Device(e.to_string()))?;
        ready_rx.recv().map_err(|_| VoiceError::NoInput)??;
        // DSP thread.
        let dsp_shared = shared.clone();
        std::thread::Builder::new()
            .name("rustmesh-voice-dsp".into())
            .spawn(move || {
                let Ok(mut proc) = VoiceProcessor::new(settings) else { return };
                while dsp_shared.alive.load(Ordering::Relaxed) {
                    let Ok(chunk) = raw_rx.recv_timeout(Duration::from_millis(100)) else { continue };
                    let wanted = dsp_shared.settings.lock().unwrap_or_else(|p| p.into_inner()).clone();
                    if wanted.bitrate != proc.settings.bitrate {
                        proc.set_bitrate(wanted.bitrate);
                    }
                    proc.settings = wanted;
                    let transmit = !dsp_shared.muted.load(Ordering::Relaxed)
                        && !dsp_shared.deafened.load(Ordering::Relaxed)
                        && (!proc.settings.push_to_talk || dsp_shared.ptt.load(Ordering::Relaxed));
                    for p in proc.process(&chunk, transmit) {
                        on_packet(p.encode());
                    }
                    dsp_shared.speaking.store(proc.speaking, Ordering::Relaxed);
                    dsp_shared.level_db_bits.store(proc.last_level_db.to_bits(), Ordering::Relaxed);
                }
            })
            .map_err(|e| VoiceError::Device(e.to_string()))?;
        // Mixer thread: 10 ms cadence.
        if let Some(sink) = sink.clone() {
            let mix_shared = shared.clone();
            std::thread::Builder::new()
                .name("rustmesh-voice-mixer".into())
                .spawn(move || {
                    let mut mix = vec![0f32; DENOISE_FRAME];
                    while mix_shared.alive.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(10));
                        if sink.queued_seconds() > 0.12 {
                            continue;
                        }
                        mix.iter_mut().for_each(|s| *s = 0.0);
                        {
                            let mut peers = mix_shared.peers.lock().unwrap_or_else(|p| p.into_inner());
                            for p in peers.values_mut() {
                                p.pull(DENOISE_FRAME, &mut mix);
                            }
                        }
                        if !mix_shared.deafened.load(Ordering::Relaxed) {
                            sink.push(&mix, 1);
                        }
                    }
                })
                .map_err(|e| VoiceError::Device(e.to_string()))?;
        }
        Ok(Self { shared, sink })
    }

    /// Handle an incoming audio datagram from a peer.
    pub fn receive(&self, peer: [u8; 32], datagram: &[u8]) {
        let Some(p) = MediaPacket::decode(datagram) else { return };
        if p.kind != MediaKind::Audio {
            return;
        }
        let mut peers = self.shared.peers.lock().unwrap_or_else(|p| p.into_inner());
        if let std::collections::hash_map::Entry::Vacant(e) = peers.entry(peer) {
            match PeerAudio::new() {
                Ok(pa) => {
                    e.insert(pa);
                }
                Err(_) => return,
            }
        }
        if let Some(pa) = peers.get_mut(&peer) {
            pa.push(p);
        }
    }

    pub fn set_muted(&self, m: bool) {
        self.shared.muted.store(m, Ordering::Relaxed);
    }
    pub fn is_muted(&self) -> bool {
        self.shared.muted.load(Ordering::Relaxed)
    }
    pub fn set_deafened(&self, d: bool) {
        self.shared.deafened.store(d, Ordering::Relaxed);
        if let Some(s) = &self.sink {
            s.set_muted(d);
        }
    }
    pub fn is_deafened(&self) -> bool {
        self.shared.deafened.load(Ordering::Relaxed)
    }
    /// Push-to-talk key state.
    pub fn set_ptt(&self, pressed: bool) {
        self.shared.ptt.store(pressed, Ordering::Relaxed);
    }
    pub fn update_settings(&self, s: VoiceSettings) {
        *self.shared.settings.lock().unwrap_or_else(|p| p.into_inner()) = s;
    }
    pub fn is_speaking(&self) -> bool {
        self.shared.speaking.load(Ordering::Relaxed)
    }
    pub fn input_level_db(&self) -> f32 {
        f32::from_bits(self.shared.level_db_bits.load(Ordering::Relaxed))
    }
    pub fn peer_speaking(&self, peer: &[u8; 32]) -> bool {
        self.shared.peers.lock().unwrap_or_else(|p| p.into_inner()).get(peer).is_some_and(|p| p.is_speaking())
    }
    /// Overall voice output volume (0.0 – 2.0).
    pub fn set_output_volume(&self, v: f32) {
        if let Some(s) = &self.sink {
            s.set_volume(v);
        }
    }

    pub fn set_peer_volume(&self, peer: &[u8; 32], volume: f32) {
        if let Some(p) = self.shared.peers.lock().unwrap_or_else(|p| p.into_inner()).get_mut(peer) {
            p.volume = volume.clamp(0.0, 2.0);
        }
    }
    pub fn remove_peer(&self, peer: &[u8; 32]) {
        self.shared.peers.lock().unwrap_or_else(|p| p.into_inner()).remove(peer);
    }
}

impl Drop for VoiceEngine {
    fn drop(&mut self) {
        self.shared.alive.store(false, Ordering::Relaxed);
    }
}

/// Linear mono resampler from a device rate to 48 kHz.
pub struct MonoResampler {
    ratio: f64,
    pos: f64,
    last: f32,
}

impl MonoResampler {
    pub fn new(src_rate: u32) -> Self {
        Self { ratio: src_rate as f64 / PIPELINE_RATE as f64, pos: 0.0, last: 0.0 }
    }

    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if (self.ratio - 1.0).abs() < 1e-9 {
            return input.to_vec();
        }
        let mut out = Vec::with_capacity((input.len() as f64 / self.ratio) as usize + 2);
        while self.pos < input.len() as f64 {
            let i = self.pos.floor() as usize;
            let t = (self.pos - i as f64) as f32;
            let a = if i == 0 { self.last } else { input[i - 1] };
            out.push(a + (input[i] - a) * t);
            self.pos += self.ratio;
        }
        self.pos -= input.len() as f64;
        if let Some(l) = input.last() {
            self.last = *l;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, secs: f32, amp: f32) -> Vec<f32> {
        (0..(PIPELINE_RATE as f32 * secs) as usize)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq * i as f32 / PIPELINE_RATE as f32).sin())
            .collect()
    }

    #[test]
    fn opus_roundtrip_through_jitter_buffer() {
        let mut tx =
            VoiceProcessor::new(VoiceSettings { noise_suppression: false, vad_threshold_db: -60.0, ..Default::default() }).unwrap();
        let pkts = tx.process(&sine(440.0, 0.5, 0.5), true);
        assert!(pkts.len() >= 20, "0.5 s → ~25 packets, got {}", pkts.len());
        let mut rx = PeerAudio::new().unwrap();
        let mut shuffled = pkts.clone();
        shuffled.swap(3, 4);
        for p in shuffled {
            rx.push(MediaPacket::decode(&p.encode()).unwrap());
        }
        let mut out = vec![0f32; 9600];
        rx.pull(9600, &mut out);
        assert!(level_db(&out[2000..9600]) > -15.0, "decoded audio level {}", level_db(&out[2000..9600]));
        assert!(rx.is_speaking());
    }

    #[test]
    fn vad_gates_silence_and_ptt_overrides() {
        let mut p = VoiceProcessor::new(VoiceSettings { noise_suppression: true, vad_threshold_db: -40.0, ..Default::default() }).unwrap();
        assert!(p.process(&vec![0.0; 48_000], true).is_empty(), "silence must not transmit");
        let mut ptt = VoiceProcessor::new(VoiceSettings { push_to_talk: true, noise_suppression: false, ..Default::default() }).unwrap();
        assert!(ptt.process(&sine(300.0, 0.2, 0.5), false).is_empty(), "PTT released");
        assert!(!ptt.process(&sine(300.0, 0.2, 0.5), true).is_empty(), "PTT pressed");
    }

    #[test]
    fn resampler_ratio() {
        let mut r = MonoResampler::new(44_100);
        let out = r.process(&vec![0.5; 44_100]);
        assert!((out.len() as i64 - 48_000).abs() < 4);
    }
}
