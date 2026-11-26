//! Inline chat video/audio player: MP4/MOV demux (`mp4`), H.264 decode (OpenH264),
//! audio decode (Symphonia), a bounded 8-frame RGBA ring and a shared playback clock.

use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mp4::{Mp4Reader, TrackType};
use openh264::decoder::Decoder;
use openh264::formats::YUVSource;

use crate::audio_out::{AudioSink, PIPELINE_RATE};
use crate::h264::avcc_to_annexb;

/// Ring capacity in frames.
pub const RING_FRAMES: usize = 8;
/// Frames larger than this are downscaled (keeps the ring under ~30 MB).
pub const MAX_W: usize = 1280;
pub const MAX_H: usize = 720;

#[derive(Debug, thiserror::Error)]
pub enum PlayerError {
    #[error("unsupported container (only MP4/MOV/M4V play inline)")]
    UnsupportedContainer,
    #[error("no playable H.264 video track")]
    NoVideo,
    #[error("demux error: {0}")]
    Demux(String),
    #[error("decode error: {0}")]
    Decode(String),
}

/// A decoded RGBA frame.
#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
    /// Presentation time in seconds.
    pub pts: f64,
}

/// Probed media information.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaInfo {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub has_video: bool,
    pub has_audio: bool,
    /// Video can be decoded inline (H.264). Other codecs fall back to a download card.
    pub video_playable: bool,
}

fn is_mp4(bytes: &[u8]) -> bool {
    bytes.len() > 12 && &bytes[4..8] == b"ftyp"
}

struct VideoTrack {
    reader: Mp4Reader<Cursor<ArcBytes>>,
    track_id: u32,
    timescale: f64,
    samples: u32,
    sps: Vec<u8>,
    pps: Vec<u8>,
    sync_samples: Vec<(u32, f64)>,
}

struct ArcBytes(Arc<Vec<u8>>);
impl AsRef<[u8]> for ArcBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

fn open_reader(bytes: &Arc<Vec<u8>>) -> Result<Mp4Reader<Cursor<ArcBytes>>, PlayerError> {
    if !is_mp4(bytes) {
        return Err(PlayerError::UnsupportedContainer);
    }
    let size = bytes.len() as u64;
    Mp4Reader::read_header(Cursor::new(ArcBytes(bytes.clone())), size).map_err(|e| PlayerError::Demux(e.to_string()))
}

impl VideoTrack {
    fn open(bytes: &Arc<Vec<u8>>) -> Result<Self, PlayerError> {
        let mut reader = open_reader(bytes)?;
        let (track_id, timescale, samples, sps, pps) = {
            let track = reader
                .tracks()
                .values()
                .find(|t| matches!(t.track_type(), Ok(TrackType::Video)) && t.sequence_parameter_set().is_ok())
                .ok_or(PlayerError::NoVideo)?;
            (
                track.track_id(),
                track.timescale() as f64,
                track.sample_count(),
                track.sequence_parameter_set().map_err(|e| PlayerError::Demux(e.to_string()))?.to_vec(),
                track.picture_parameter_set().map_err(|e| PlayerError::Demux(e.to_string()))?.to_vec(),
            )
        };
        let mut sync_samples = Vec::new();
        for id in 1..=samples {
            if let Ok(Some(s)) = reader.read_sample(track_id, id)
                && s.is_sync
            {
                sync_samples.push((id, s.start_time as f64 / timescale));
            }
        }
        if sync_samples.is_empty() {
            sync_samples.push((1, 0.0));
        }
        Ok(Self { reader, track_id, timescale, samples, sps, pps, sync_samples })
    }

    /// Sample id of the last keyframe at or before `t`.
    fn keyframe_before(&self, t: f64) -> u32 {
        self.sync_samples.iter().rev().find(|(_, ts)| *ts <= t).map(|(id, _)| *id).unwrap_or(1)
    }
}

fn downscale(rgba: Vec<u8>, w: usize, h: usize) -> (Vec<u8>, usize, usize) {
    if w <= MAX_W && h <= MAX_H {
        return (rgba, w, h);
    }
    let scale = (MAX_W as f64 / w as f64).min(MAX_H as f64 / h as f64);
    let (nw, nh) = (((w as f64 * scale) as usize).max(1), ((h as f64 * scale) as usize).max(1));
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        let sy = (y * h) / nh;
        for x in 0..nw {
            let sx = (x * w) / nw;
            let si = (sy * w + sx) * 4;
            let di = (y * nw + x) * 4;
            out[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
        }
    }
    (out, nw, nh)
}

fn decode_sample(decoder: &mut Decoder, track: &mut VideoTrack, id: u32, annexb: &mut Vec<u8>) -> Result<Option<Frame>, PlayerError> {
    let Some(sample) = track.reader.read_sample(track.track_id, id).map_err(|e| PlayerError::Demux(e.to_string()))? else {
        return Ok(None);
    };
    annexb.clear();
    if sample.is_sync {
        annexb.extend_from_slice(&[0, 0, 0, 1]);
        annexb.extend_from_slice(&track.sps);
        annexb.extend_from_slice(&[0, 0, 0, 1]);
        annexb.extend_from_slice(&track.pps);
    }
    avcc_to_annexb(&sample.bytes, annexb);
    let pts = (sample.start_time as f64 + sample.rendering_offset as f64) / track.timescale;
    match decoder.decode(annexb) {
        Ok(Some(yuv)) => {
            let (w, h) = yuv.dimensions();
            let mut rgba = vec![0u8; w * h * 4];
            yuv.write_rgba8(&mut rgba);
            let (rgba, w, h) = downscale(rgba, w, h);
            Ok(Some(Frame { width: w as u32, height: h as u32, rgba: Arc::new(rgba), pts }))
        }
        Ok(None) => Ok(None),
        Err(e) => Err(PlayerError::Decode(e.to_string())),
    }
}

fn audio_present(bytes: &Arc<Vec<u8>>) -> bool {
    open_reader(bytes).is_ok_and(|r| r.tracks().values().any(|t| matches!(t.track_type(), Ok(TrackType::Audio))))
}

/// Probe a media file.
pub fn probe(bytes: &[u8]) -> Result<MediaInfo, PlayerError> {
    let data = Arc::new(bytes.to_vec());
    let reader = open_reader(&data)?;
    let duration = reader.duration().as_secs_f64();
    let video = reader.tracks().values().find(|t| matches!(t.track_type(), Ok(TrackType::Video)));
    let (width, height, playable) = match video {
        Some(t) => (t.width() as u32, t.height() as u32, t.sequence_parameter_set().is_ok()),
        None => (0, 0, false),
    };
    Ok(MediaInfo { duration, width, height, has_video: video.is_some(), has_audio: audio_present(&data), video_playable: playable })
}

/// Decode the first displayable frame (inline poster / thumbnail).
pub fn poster_frame(bytes: &[u8]) -> Result<Frame, PlayerError> {
    let data = Arc::new(bytes.to_vec());
    let mut track = VideoTrack::open(&data)?;
    let mut decoder = Decoder::new().map_err(|e| PlayerError::Decode(e.to_string()))?;
    let mut buf = Vec::new();
    for id in 1..=track.samples.min(120) {
        if let Some(f) = decode_sample(&mut decoder, &mut track, id, &mut buf)? {
            return Ok(f);
        }
    }
    Err(PlayerError::NoVideo)
}

#[derive(Default)]
struct Clock {
    base: f64,
    started: Option<Instant>,
}

impl Clock {
    fn now(&self) -> f64 {
        self.base + self.started.map(|s| s.elapsed().as_secs_f64()).unwrap_or(0.0)
    }
}

struct Shared {
    frames: Mutex<VecDeque<Frame>>,
    current: Mutex<Option<Frame>>,
    clock: Mutex<Clock>,
    seek_gen: AtomicU64,
    seek_target: Mutex<f64>,
    stop: AtomicBool,
    duration: f64,
}

impl Shared {
    fn position(&self) -> f64 {
        self.clock.lock().unwrap_or_else(|p| p.into_inner()).now().min(self.duration)
    }
}

/// An embedded player instance for one chat attachment.
pub struct VideoPlayer {
    shared: Arc<Shared>,
    info: MediaInfo,
    audio: Option<Arc<AudioSink>>,
}

impl VideoPlayer {
    /// Create a paused player. Audio output is optional (no device → silent video).
    pub fn new(bytes: Vec<u8>, with_audio: bool) -> Result<Self, PlayerError> {
        let info = probe(&bytes)?;
        if !info.video_playable {
            return Err(PlayerError::NoVideo);
        }
        let data = Arc::new(bytes);
        let shared = Arc::new(Shared {
            frames: Mutex::new(VecDeque::with_capacity(RING_FRAMES)),
            current: Mutex::new(None),
            clock: Mutex::new(Clock::default()),
            seek_gen: AtomicU64::new(0),
            seek_target: Mutex::new(0.0),
            stop: AtomicBool::new(false),
            duration: info.duration,
        });
        spawn_video_thread(data.clone(), shared.clone())?;
        let audio = if with_audio && info.has_audio {
            match AudioSink::open() {
                Ok(sink) => {
                    let sink = Arc::new(sink);
                    spawn_audio_thread(data, shared.clone(), sink.clone());
                    Some(sink)
                }
                Err(e) => {
                    tracing::info!(error = %e, "no audio output; playing video silently");
                    None
                }
            }
        } else {
            None
        };
        Ok(Self { shared, info, audio })
    }

    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    pub fn duration(&self) -> f64 {
        self.info.duration
    }

    pub fn position(&self) -> f64 {
        self.shared.position()
    }

    pub fn is_playing(&self) -> bool {
        self.shared.clock.lock().unwrap_or_else(|p| p.into_inner()).started.is_some()
    }

    pub fn play(&self) {
        let mut c = self.shared.clock.lock().unwrap_or_else(|p| p.into_inner());
        if c.started.is_none() {
            if c.base >= self.info.duration - 0.05 {
                drop(c);
                self.seek(0.0);
                c = self.shared.clock.lock().unwrap_or_else(|p| p.into_inner());
            }
            c.started = Some(Instant::now());
        }
    }

    pub fn pause(&self) {
        let mut c = self.shared.clock.lock().unwrap_or_else(|p| p.into_inner());
        c.base = c.now();
        c.started = None;
    }

    pub fn toggle(&self) {
        if self.is_playing() { self.pause() } else { self.play() }
    }

    pub fn seek(&self, secs: f64) {
        let t = secs.clamp(0.0, self.info.duration);
        {
            let mut c = self.shared.clock.lock().unwrap_or_else(|p| p.into_inner());
            c.base = t;
            if c.started.is_some() {
                c.started = Some(Instant::now());
            }
        }
        *self.shared.seek_target.lock().unwrap_or_else(|p| p.into_inner()) = t;
        self.shared.frames.lock().unwrap_or_else(|p| p.into_inner()).clear();
        self.shared.seek_gen.fetch_add(1, Ordering::SeqCst);
        if let Some(a) = &self.audio {
            a.clear();
        }
    }

    pub fn set_volume(&self, v: f32) {
        if let Some(a) = &self.audio {
            a.set_volume(v);
        }
    }

    pub fn set_muted(&self, m: bool) {
        if let Some(a) = &self.audio {
            a.set_muted(m);
        }
    }

    pub fn has_audio_output(&self) -> bool {
        self.audio.is_some()
    }

    /// The frame to show now (advances through the ring according to the clock).
    pub fn current_frame(&self) -> Option<Frame> {
        let pos = self.position();
        if pos >= self.info.duration && self.is_playing() {
            self.pause();
        }
        let mut frames = self.shared.frames.lock().unwrap_or_else(|p| p.into_inner());
        let mut current = self.shared.current.lock().unwrap_or_else(|p| p.into_inner());
        while frames.front().is_some_and(|f| f.pts <= pos + 0.001) {
            *current = frames.pop_front();
        }
        if current.is_none() {
            *current = frames.front().cloned();
        }
        current.clone()
    }

    /// Frames buffered in the ring (diagnostics/tests).
    pub fn buffered(&self) -> usize {
        self.shared.frames.lock().unwrap_or_else(|p| p.into_inner()).len()
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
    }
}

fn spawn_video_thread(data: Arc<Vec<u8>>, shared: Arc<Shared>) -> Result<(), PlayerError> {
    let mut track = VideoTrack::open(&data)?;
    let mut decoder = Decoder::new().map_err(|e| PlayerError::Decode(e.to_string()))?;
    std::thread::Builder::new()
        .name("rustmesh-video-decode".into())
        .spawn(move || {
            let mut next_id = 1u32;
            let mut drop_until = 0.0f64;
            let mut seek_gen = shared.seek_gen.load(Ordering::SeqCst);
            let mut buf = Vec::new();
            while !shared.stop.load(Ordering::SeqCst) {
                let g = shared.seek_gen.load(Ordering::SeqCst);
                if g != seek_gen {
                    seek_gen = g;
                    let target = *shared.seek_target.lock().unwrap_or_else(|p| p.into_inner());
                    next_id = track.keyframe_before(target);
                    drop_until = target - 0.001;
                    if let Ok(d) = Decoder::new() {
                        decoder = d;
                    }
                    *shared.current.lock().unwrap_or_else(|p| p.into_inner()) = None;
                }
                if next_id > track.samples || shared.frames.lock().unwrap_or_else(|p| p.into_inner()).len() >= RING_FRAMES {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                match decode_sample(&mut decoder, &mut track, next_id, &mut buf) {
                    Ok(Some(frame)) if frame.pts >= drop_until => {
                        if shared.seek_gen.load(Ordering::SeqCst) == seek_gen {
                            shared.frames.lock().unwrap_or_else(|p| p.into_inner()).push_back(frame);
                        }
                    }
                    Ok(_) => {}
                    Err(e) => tracing::debug!(error = %e, "video decode error"),
                }
                next_id += 1;
            }
        })
        .map_err(|e| PlayerError::Decode(e.to_string()))?;
    Ok(())
}

/// Linear resampler to the pipeline rate.
struct Resampler {
    ratio: f64,
    pos: f64,
    last: [f32; 2],
}

impl Resampler {
    fn new(src_rate: u32) -> Self {
        Self { ratio: src_rate as f64 / PIPELINE_RATE as f64, pos: 0.0, last: [0.0; 2] }
    }

    fn process(&mut self, input: &[f32], channels: usize, out: &mut Vec<f32>) {
        let frames: Vec<[f32; 2]> =
            input.chunks_exact(channels.max(1)).map(|c| if channels == 1 { [c[0], c[0]] } else { [c[0], c[1]] }).collect();
        if frames.is_empty() {
            return;
        }
        while self.pos < frames.len() as f64 {
            let i = self.pos.floor() as usize;
            let t = (self.pos - i as f64) as f32;
            let a = if i == 0 { self.last } else { frames[i - 1] };
            let b = frames[i];
            out.push(a[0] + (b[0] - a[0]) * t);
            out.push(a[1] + (b[1] - a[1]) * t);
            self.pos += self.ratio;
        }
        self.pos -= frames.len() as f64;
        self.last = *frames.last().expect("non-empty");
    }
}

fn spawn_audio_thread(data: Arc<Vec<u8>>, shared: Arc<Shared>, sink: Arc<AudioSink>) {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
    use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;
    use symphonia::core::units::Time;

    let _ = std::thread::Builder::new().name("rustmesh-audio-decode".into()).spawn(move || {
        let mss = MediaSourceStream::new(Box::new(Cursor::new(ArcBytes(data))), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("mp4");
        let Ok(probed) = symphonia::default::get_probe().format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default()) else {
            return;
        };
        let mut format = probed.format;
        let Some(track) = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL) else { return };
        let track_id = track.id;
        let rate = track.codec_params.sample_rate.unwrap_or(PIPELINE_RATE);
        let tb = track.codec_params.time_base;
        let Ok(mut decoder) = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()) else { return };
        let mut resampler = Resampler::new(rate);
        let mut seek_gen = shared.seek_gen.load(Ordering::SeqCst);
        let mut out = Vec::new();
        while !shared.stop.load(Ordering::SeqCst) {
            let g = shared.seek_gen.load(Ordering::SeqCst);
            if g != seek_gen {
                seek_gen = g;
                let target = *shared.seek_target.lock().unwrap_or_else(|p| p.into_inner());
                let _ = format.seek(SeekMode::Coarse, SeekTo::Time { time: Time::from(target), track_id: Some(track_id) });
                decoder.reset();
                sink.clear();
            }
            let playing = shared.clock.lock().unwrap_or_else(|p| p.into_inner()).started.is_some();
            if !playing || sink.queued_seconds() > 0.25 {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            let Ok(packet) = format.next_packet() else {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            };
            if packet.track_id() != track_id {
                continue;
            }
            let ts = tb.map(|tb| {
                let t = tb.calc_time(packet.ts());
                t.seconds as f64 + t.frac
            });
            if ts.is_some_and(|t| t < shared.position() - 0.25) {
                continue; // behind the clock: drop to resync
            }
            let Ok(decoded) = decoder.decode(&packet) else { continue };
            let spec = *decoded.spec();
            let mut sb = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            sb.copy_interleaved_ref(decoded);
            out.clear();
            resampler.process(sb.samples(), spec.channels.count(), &mut out);
            sink.push(&out, 2);
        }
    });
}
