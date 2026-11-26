//! # media-rtc
//!
//! RAM-to-RAM real-time media for RustMesh voice channels and calls.
//!
//! * [`voice`] — cpal capture, RNNoise suppression (nnnoiseless), VAD / push-to-talk,
//!   Opus with in-band FEC, per-peer jitter buffers and mixing.
//! * [`video`] — OpenH264 simulcast (high layer for the pinned view, 360p15 for the grid).
//! * [`webcam`] — V4L2 webcam capture (Linux).
//! * [`screen`] — X11/XWayland screen and window capture with a pre-stream picker.
//! * [`packet`] — the datagram format carried over the peer's iroh QUIC connection.
//!
//! Transport: instead of a second ICE/DTLS stack, media rides QUIC datagrams on the
//! already hole-punched, TLS 1.3-encrypted iroh connection to each peer. This keeps a
//! single NAT traversal path and a single identity binding (the Ed25519 node key).

pub mod packet;
#[cfg(target_os = "linux")]
pub mod portal;
pub mod screen;
pub mod video;
pub mod voice;
pub mod webcam;

pub use packet::{MediaKind, MediaPacket};
pub use video::{Fps, Quality, RemoteFrame, RemoteVideo, SimulcastEncoder, StreamPreset};
pub use voice::{VoiceEngine, VoiceError, VoiceProcessor, VoiceSettings};

/// Whether an Annex-B H.264 access unit contains an IDR slice.
pub fn is_keyframe(annexb: &[u8]) -> bool {
    media_player::h264::split_annexb(annexb).iter().any(|n| media_player::h264::nal_type(n) == 5)
}

/// Names of available audio input and output devices (Settings → Voice & Video).
pub fn audio_devices() -> (Vec<String>, Vec<String>) {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let names = |it: Option<Box<dyn Iterator<Item = cpal::Device>>>| -> Vec<String> {
        it.map(|i| i.filter_map(|d| d.description().ok().map(|x| x.name().to_string())).collect()).unwrap_or_default()
    };
    let inputs = names(host.input_devices().ok().map(|i| Box::new(i) as Box<dyn Iterator<Item = _>>));
    let outputs = names(host.output_devices().ok().map(|i| Box::new(i) as Box<dyn Iterator<Item = _>>));
    (inputs, outputs)
}
