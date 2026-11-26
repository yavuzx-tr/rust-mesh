//! Simulcast H.264 video (OpenH264): a high layer (e.g. 1080p60 for the pinned view) and a
//! low layer (360p15 for the grid), fragmented into datagrams, reassembled and decoded.

use openh264::OpenH264API;
use openh264::decoder::Decoder;
use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate};
use openh264::formats::{RgbSliceU8, YUVBuffer, YUVSource};
use serde::{Deserialize, Serialize};

use crate::packet::{MediaKind, MediaPacket, Reassembler, fragment};

#[derive(Debug, thiserror::Error)]
pub enum VideoError {
    #[error("codec error: {0}")]
    Codec(String),
}

/// Resolution choice in the pre-stream picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    P720,
    P1080,
    Native,
}

/// Frame-rate choice in the pre-stream picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fps {
    F15,
    F30,
    F60,
}

impl Fps {
    pub fn hz(self) -> u32 {
        match self {
            Fps::F15 => 15,
            Fps::F30 => 30,
            Fps::F60 => 60,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamPreset {
    pub quality: Quality,
    pub fps: Fps,
}

impl Default for StreamPreset {
    fn default() -> Self {
        Self { quality: Quality::P720, fps: Fps::F30 }
    }
}

/// Target dimensions for a source size, preserving aspect ratio, even-sized for H.264.
pub fn target_dims(src_w: usize, src_h: usize, q: Quality) -> (usize, usize) {
    let max_h = match q {
        Quality::P720 => 720,
        Quality::P1080 => 1080,
        // "Native" keeps the source size up to 1440p / 2560 px wide (the encoder's sweet spot).
        Quality::Native => src_h.min(1440),
    };
    let (mut w, mut h) = if src_h > max_h { (src_w * max_h / src_h, max_h) } else { (src_w, src_h) };
    if w > 2560 {
        h = h * 2560 / w;
        w = 2560;
    }
    ((w.max(2)) & !1, (h.max(2)) & !1)
}

/// Nearest-neighbour RGB24 scaler.
pub fn scale_rgb(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    if sw == dw && sh == dh {
        return src.to_vec();
    }
    let mut out = vec![0u8; dw * dh * 3];
    if dw == 0 || dh == 0 || sw == 0 || sh == 0 {
        return out;
    }
    if dw <= sw && dh <= sh {
        // Downscale: average every source pixel that falls into the destination pixel
        // (area filter). Keeps small text readable instead of dropping pixels.
        for y in 0..dh {
            let y0 = y * sh / dh;
            let y1 = ((y + 1) * sh / dh).max(y0 + 1).min(sh);
            for x in 0..dw {
                let x0 = x * sw / dw;
                let x1 = ((x + 1) * sw / dw).max(x0 + 1).min(sw);
                let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
                for sy in y0..y1 {
                    let row = sy * sw;
                    for sx in x0..x1 {
                        let i = (row + sx) * 3;
                        r += src[i] as u32;
                        g += src[i + 1] as u32;
                        b += src[i + 2] as u32;
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                let d = (y * dw + x) * 3;
                out[d] = (r / n) as u8;
                out[d + 1] = (g / n) as u8;
                out[d + 2] = (b / n) as u8;
            }
        }
    } else {
        // Upscale: bilinear.
        for y in 0..dh {
            let fy = ((y as f32 + 0.5) * sh as f32 / dh as f32 - 0.5).max(0.0);
            let y0 = (fy as usize).min(sh - 1);
            let y1 = (y0 + 1).min(sh - 1);
            let ty = fy - y0 as f32;
            for x in 0..dw {
                let fx = ((x as f32 + 0.5) * sw as f32 / dw as f32 - 0.5).max(0.0);
                let x0 = (fx as usize).min(sw - 1);
                let x1 = (x0 + 1).min(sw - 1);
                let tx = fx - x0 as f32;
                let d = (y * dw + x) * 3;
                for c in 0..3 {
                    let p = |xx: usize, yy: usize| src[(yy * sw + xx) * 3 + c] as f32;
                    let top = p(x0, y0) * (1.0 - tx) + p(x1, y0) * tx;
                    let bot = p(x0, y1) * (1.0 - tx) + p(x1, y1) * tx;
                    out[d + c] = (top * (1.0 - ty) + bot * ty).round() as u8;
                }
            }
        }
    }
    out
}

fn make_encoder(fps: u32, bitrate: u32) -> Result<Encoder, VideoError> {
    let cfg = EncoderConfig::new().bitrate(BitRate::from_bps(bitrate)).max_frame_rate(FrameRate::from_hz(fps as f32));
    Encoder::with_api_config(OpenH264API::from_source(), cfg).map_err(|e| VideoError::Codec(e.to_string()))
}

/// Two-layer simulcast encoder.
pub struct SimulcastEncoder {
    high: Encoder,
    low: Encoder,
    preset: StreamPreset,
    high_kind: MediaKind,
    low_kind: MediaKind,
    frame_id: u32,
    seq: u32,
    frames: u64,
    force_key: bool,
}

impl SimulcastEncoder {
    /// `screen` selects the screen-share kinds instead of camera kinds.
    pub fn new(screen: bool, preset: StreamPreset) -> Result<Self, VideoError> {
        let hz = preset.fps.hz();
        let high_rate = match preset.quality {
            Quality::P720 => 2_500_000,
            Quality::P1080 => 4_500_000,
            Quality::Native => 6_000_000,
        } * hz
            / 30;
        Ok(Self {
            high: make_encoder(hz, high_rate)?,
            low: make_encoder(15, 350_000)?,
            preset,
            high_kind: if screen { MediaKind::ScreenHigh } else { MediaKind::CameraHigh },
            low_kind: if screen { MediaKind::ScreenLow } else { MediaKind::CameraLow },
            frame_id: 0,
            seq: 0,
            frames: 0,
            force_key: true,
        })
    }

    pub fn preset(&self) -> StreamPreset {
        self.preset
    }

    /// Request a keyframe on the next frame (new viewer joined, packet loss).
    pub fn request_keyframe(&mut self) {
        self.force_key = true;
    }

    /// Encode one RGB24 frame into packets for both layers.
    pub fn encode(&mut self, rgb: &[u8], w: usize, h: usize, ts_ms: u32) -> Result<Vec<MediaPacket>, VideoError> {
        let mut out = Vec::new();
        if self.force_key {
            self.high.force_intra_frame();
            self.low.force_intra_frame();
            self.force_key = false;
        }
        let (hw, hh) = target_dims(w, h, self.preset.quality);
        let high_rgb = scale_rgb(rgb, w, h, hw, hh);
        let yuv = YUVBuffer::from_rgb8_source(RgbSliceU8::new(&high_rgb, (hw, hh)));
        let bs = self.high.encode(&yuv).map_err(|e| VideoError::Codec(e.to_string()))?.to_vec();
        let key = crate::is_keyframe(&bs);
        self.frame_id = self.frame_id.wrapping_add(1);
        out.extend(fragment(self.high_kind, self.frame_id, &mut self.seq, ts_ms, key, &bs));
        // Low layer at ≤15 fps.
        let ratio = (self.preset.fps.hz() / 15).max(1) as u64;
        if self.frames.is_multiple_of(ratio) {
            let (lw, lh) = target_dims(w, h, Quality::P720);
            let (lw, lh) = (640.min(lw) & !1, ((640.min(lw) * lh / lw.max(1)).max(2)) & !1);
            let low_rgb = scale_rgb(rgb, w, h, lw, lh);
            let yuv = YUVBuffer::from_rgb8_source(RgbSliceU8::new(&low_rgb, (lw, lh)));
            let bs = self.low.encode(&yuv).map_err(|e| VideoError::Codec(e.to_string()))?.to_vec();
            let key = crate::is_keyframe(&bs);
            self.frame_id = self.frame_id.wrapping_add(1);
            out.extend(fragment(self.low_kind, self.frame_id, &mut self.seq, ts_ms, key, &bs));
        }
        self.frames += 1;
        Ok(out)
    }
}

/// A decoded remote frame (RGBA).
#[derive(Clone, Debug)]
pub struct RemoteFrame {
    pub kind: MediaKind,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Receive side for one peer and one layer.
pub struct RemoteVideo {
    reassembler: Reassembler,
    decoder: Decoder,
    awaiting_key: bool,
}

impl RemoteVideo {
    pub fn new() -> Result<Self, VideoError> {
        Ok(Self {
            reassembler: Reassembler::default(),
            decoder: Decoder::new().map_err(|e| VideoError::Codec(e.to_string()))?,
            awaiting_key: true,
        })
    }

    /// Feed a packet; returns a frame when one decodes. Returns `Err` only on codec setup issues.
    pub fn push(&mut self, p: MediaPacket) -> Option<RemoteFrame> {
        let kind = p.kind;
        let (_, key, bytes) = self.reassembler.push(p)?;
        if self.awaiting_key && !key {
            return None;
        }
        self.awaiting_key = false;
        match self.decoder.decode(&bytes) {
            Ok(Some(yuv)) => {
                let (w, h) = yuv.dimensions();
                let mut rgba = vec![0u8; w * h * 4];
                yuv.write_rgba8(&mut rgba);
                Some(RemoteFrame { kind, width: w as u32, height: h as u32, rgba })
            }
            Ok(None) => None,
            Err(_) => {
                self.awaiting_key = true;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_frame(w: usize, h: usize, t: usize) -> Vec<u8> {
        (0..w * h).flat_map(|p| [((p % w + t * 3) % 256) as u8, ((p / w) % 256) as u8, 128]).collect()
    }

    #[test]
    fn simulcast_layers_decode() {
        let mut enc = SimulcastEncoder::new(false, StreamPreset { quality: Quality::P720, fps: Fps::F30 }).unwrap();
        let mut high = RemoteVideo::new().unwrap();
        let mut low = RemoteVideo::new().unwrap();
        let (mut got_high, mut got_low) = (None, None);
        for t in 0..6 {
            for p in enc.encode(&test_frame(1280, 720, t), 1280, 720, t as u32 * 33).unwrap() {
                let p = MediaPacket::decode(&p.encode()).unwrap();
                match p.kind {
                    MediaKind::CameraHigh => got_high = high.push(p).or(got_high),
                    MediaKind::CameraLow => got_low = low.push(p).or(got_low),
                    _ => unreachable!(),
                }
            }
        }
        let h = got_high.expect("high layer frame");
        let l = got_low.expect("low layer frame");
        assert_eq!((h.width, h.height), (1280, 720));
        assert_eq!((l.width, l.height), (640, 360));
    }

    #[test]
    fn dims() {
        assert_eq!(target_dims(1920, 1080, Quality::P720), (1280, 720));
        assert_eq!(target_dims(2560, 1440, Quality::P1080), (1920, 1080));
        assert_eq!(target_dims(1001, 501, Quality::Native), (1000, 500));
        assert_eq!(target_dims(3840, 2160, Quality::Native), (2560, 1440));
    }
}
