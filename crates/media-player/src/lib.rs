//! # media-player
//!
//! Pure-Rust, statically linked inline media playback for RustMesh chat bubbles:
//! MP4/MOV/M4V demuxing (`mp4`), H.264 decoding (OpenH264, built from source), audio
//! decoding (Symphonia: AAC, MP3, FLAC, Vorbis, WAV) and output through `cpal`.
//! No FFmpeg, no system codecs.

pub mod audio_out;
pub mod h264;
pub mod player;

pub use audio_out::{AudioError, AudioSink, PIPELINE_RATE};
pub use player::{Frame, MediaInfo, PlayerError, RING_FRAMES, VideoPlayer, poster_frame, probe};

/// File extensions the inline player attempts.
pub fn is_inline_playable_ext(filename: &str) -> bool {
    let ext = filename.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "mp4" | "m4v" | "mov")
}

/// Test/fixture helper: encode synthetic RGB frames to H.264 and mux them into an MP4.
pub mod fixture {
    use std::io::Cursor;

    use mp4::{AvcConfig, MediaConfig, Mp4Config, Mp4Sample, Mp4Writer, TrackConfig, TrackType};
    use openh264::OpenH264API;
    use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate};
    use openh264::formats::{RgbSliceU8, YUVBuffer};

    use crate::h264::{nal_type, nals_to_avcc, split_annexb};

    /// Build a `frames`-long `w×h` MP4 at `fps` with a moving gradient.
    pub fn synthetic_mp4(w: usize, h: usize, frames: usize, fps: u32) -> Vec<u8> {
        let config = EncoderConfig::new().bitrate(BitRate::from_bps(800_000)).max_frame_rate(FrameRate::from_hz(fps as f32));
        let mut enc = Encoder::with_api_config(OpenH264API::from_source(), config).expect("encoder");
        let mut sps = Vec::new();
        let mut pps = Vec::new();
        let mut samples = Vec::new();
        for i in 0..frames {
            let rgb: Vec<u8> = (0..w * h)
                .flat_map(|p| {
                    let (x, y) = (p % w, p / w);
                    [((x + i * 4) % 256) as u8, ((y * 2) % 256) as u8, ((i * 9) % 256) as u8]
                })
                .collect();
            let yuv = YUVBuffer::from_rgb8_source(RgbSliceU8::new(&rgb, (w, h)));
            let bs = enc.encode(&yuv).expect("encode").to_vec();
            let nals = split_annexb(&bs);
            let mut is_sync = false;
            for n in &nals {
                match nal_type(n) {
                    7 => sps = n.to_vec(),
                    8 => pps = n.to_vec(),
                    5 => is_sync = true,
                    _ => {}
                }
            }
            samples.push((nals_to_avcc(&nals), is_sync));
        }
        let mut cursor = Cursor::new(Vec::new());
        let cfg = Mp4Config {
            major_brand: str::parse("isom").expect("fourcc"),
            minor_version: 512,
            compatible_brands: vec![str::parse("isom").expect("fourcc"), str::parse("avc1").expect("fourcc")],
            timescale: 1000,
        };
        let mut writer = Mp4Writer::write_start(&mut cursor, &cfg).expect("mp4 start");
        writer
            .add_track(&TrackConfig {
                track_type: TrackType::Video,
                timescale: fps * 100,
                language: "und".into(),
                media_conf: MediaConfig::AvcConfig(AvcConfig { width: w as u16, height: h as u16, seq_param_set: sps, pic_param_set: pps }),
            })
            .expect("track");
        for (i, (bytes, is_sync)) in samples.into_iter().enumerate() {
            writer
                .write_sample(
                    1,
                    &Mp4Sample { start_time: (i as u64) * 100, duration: 100, rendering_offset: 0, is_sync, bytes: bytes.into() },
                )
                .expect("sample");
        }
        writer.write_end().expect("end");
        drop(writer);
        cursor.into_inner()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_and_poster_frame_from_real_h264_mp4() {
        let mp4 = fixture::synthetic_mp4(160, 96, 12, 24);
        let info = probe(&mp4).unwrap();
        assert!(info.has_video && info.video_playable && !info.has_audio);
        assert_eq!((info.width, info.height), (160, 96));
        assert!((info.duration - 0.5).abs() < 0.1, "duration {}", info.duration);
        let f = poster_frame(&mp4).unwrap();
        assert_eq!((f.width, f.height), (160, 96));
        assert_eq!(f.rgba.len(), 160 * 96 * 4);
        assert!(f.rgba.iter().any(|b| *b > 20), "decoded frame must not be blank");
    }

    #[test]
    fn player_buffers_bounded_ring_and_plays() {
        let mp4 = fixture::synthetic_mp4(128, 72, 48, 24);
        let p = VideoPlayer::new(mp4, false).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(p.buffered() <= RING_FRAMES);
        assert!(p.current_frame().is_some());
        p.play();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(p.position() > 0.15);
        let f = p.current_frame().unwrap();
        assert!(f.pts > 0.0);
        p.seek(1.5);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(p.position() >= 1.5);
        p.pause();
        let pos = p.position();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!((p.position() - pos).abs() < 1e-6);
    }

    #[test]
    fn rejects_non_mp4() {
        assert!(matches!(probe(b"\x1aE\xdf\xa3webm...."), Err(PlayerError::UnsupportedContainer)));
        assert!(is_inline_playable_ext("clip.MOV"));
        assert!(!is_inline_playable_ext("clip.webm"));
    }
}
