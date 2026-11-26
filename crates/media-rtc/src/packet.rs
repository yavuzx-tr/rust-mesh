//! Compact media datagram format with fragmentation for video frames.
//!
//! ```text
//! 0      1      2      6      10        14        16        18     19
//! | ver  | kind | seq  | ts   | frame_id| frag_idx| frag_cnt| flags | payload…
//! ```
//! Datagrams travel inside the peer's iroh QUIC connection (TLS 1.3, end-to-end
//! between peers even when relayed), so no extra SRTP layer is needed.

use std::collections::HashMap;

pub const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 19;
/// Conservative payload size that fits typical QUIC datagram limits.
pub const MAX_PAYLOAD: usize = 1100;

/// Media stream kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MediaKind {
    Audio = 1,
    /// Webcam, high simulcast layer.
    CameraHigh = 2,
    /// Webcam, low simulcast layer.
    CameraLow = 3,
    /// Screen share, high layer.
    ScreenHigh = 4,
    /// Screen share, low layer.
    ScreenLow = 5,
}

impl MediaKind {
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::Audio,
            2 => Self::CameraHigh,
            3 => Self::CameraLow,
            4 => Self::ScreenHigh,
            5 => Self::ScreenLow,
            _ => return None,
        })
    }

    pub fn is_video(self) -> bool {
        self != MediaKind::Audio
    }
}

pub const FLAG_KEYFRAME: u8 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaPacket {
    pub kind: MediaKind,
    pub seq: u32,
    pub ts_ms: u32,
    pub frame_id: u32,
    pub frag_idx: u16,
    pub frag_count: u16,
    pub flags: u8,
    pub payload: Vec<u8>,
}

impl MediaPacket {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len());
        out.push(VERSION);
        out.push(self.kind as u8);
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.ts_ms.to_le_bytes());
        out.extend_from_slice(&self.frame_id.to_le_bytes());
        out.extend_from_slice(&self.frag_idx.to_le_bytes());
        out.extend_from_slice(&self.frag_count.to_le_bytes());
        out.push(self.flags);
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn decode(b: &[u8]) -> Option<Self> {
        if b.len() < HEADER_LEN || b[0] != VERSION {
            return None;
        }
        let u32_at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().expect("4 bytes"));
        let u16_at = |i: usize| u16::from_le_bytes(b[i..i + 2].try_into().expect("2 bytes"));
        let p = Self {
            kind: MediaKind::from_u8(b[1])?,
            seq: u32_at(2),
            ts_ms: u32_at(6),
            frame_id: u32_at(10),
            frag_idx: u16_at(14),
            frag_count: u16_at(16),
            flags: b[18],
            payload: b[HEADER_LEN..].to_vec(),
        };
        if p.frag_count == 0 || p.frag_idx >= p.frag_count {
            return None;
        }
        Some(p)
    }
}

/// Split an encoded video frame into datagram-sized packets.
pub fn fragment(kind: MediaKind, frame_id: u32, seq_start: &mut u32, ts_ms: u32, keyframe: bool, data: &[u8]) -> Vec<MediaPacket> {
    let chunks: Vec<&[u8]> = if data.is_empty() { vec![&[][..]] } else { data.chunks(MAX_PAYLOAD).collect() };
    let count = chunks.len().min(u16::MAX as usize) as u16;
    chunks
        .into_iter()
        .take(count as usize)
        .enumerate()
        .map(|(i, c)| {
            let p = MediaPacket {
                kind,
                seq: *seq_start,
                ts_ms,
                frame_id,
                frag_idx: i as u16,
                frag_count: count,
                flags: if keyframe { FLAG_KEYFRAME } else { 0 },
                payload: c.to_vec(),
            };
            *seq_start = seq_start.wrapping_add(1);
            p
        })
        .collect()
}

/// Reassembles fragmented frames; incomplete frames older than the newest completed one
/// are discarded.
/// (fragment count, fragments, keyframe) of a partially received frame.
type PendingFrame = (u16, Vec<Option<Vec<u8>>>, bool);

#[derive(Default)]
pub struct Reassembler {
    pending: HashMap<u32, PendingFrame>,
    last_complete: Option<u32>,
}

impl Reassembler {
    /// Feed a packet; returns `(frame_id, keyframe, bytes)` when a frame completes.
    pub fn push(&mut self, p: MediaPacket) -> Option<(u32, bool, Vec<u8>)> {
        if self.last_complete.is_some_and(|l| p.frame_id <= l && l - p.frame_id < u32::MAX / 2) {
            return None;
        }
        let entry = self
            .pending
            .entry(p.frame_id)
            .or_insert_with(|| (p.frag_count, vec![None; p.frag_count as usize], p.flags & FLAG_KEYFRAME != 0));
        if entry.0 != p.frag_count {
            return None;
        }
        entry.1[p.frag_idx as usize] = Some(p.payload);
        if entry.1.iter().all(Option::is_some) {
            let (_, parts, key) = self.pending.remove(&p.frame_id).expect("present");
            self.last_complete = Some(p.frame_id);
            self.pending.retain(|id, _| *id > p.frame_id);
            let bytes = parts.into_iter().flatten().flatten().collect();
            return Some((p.frame_id, key, bytes));
        }
        if self.pending.len() > 32 {
            let oldest = *self.pending.keys().min().expect("non-empty");
            self.pending.remove(&oldest);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode() {
        let p = MediaPacket {
            kind: MediaKind::Audio,
            seq: 7,
            ts_ms: 20,
            frame_id: 0,
            frag_idx: 0,
            frag_count: 1,
            flags: 0,
            payload: vec![1, 2, 3],
        };
        assert_eq!(MediaPacket::decode(&p.encode()).unwrap(), p);
        assert!(MediaPacket::decode(&[9; 30]).is_none());
    }

    #[test]
    fn fragmentation_out_of_order() {
        let data: Vec<u8> = (0..5000u32).map(|i| i as u8).collect();
        let mut seq = 0;
        let mut pkts = fragment(MediaKind::CameraHigh, 3, &mut seq, 0, true, &data);
        assert_eq!(pkts.len(), 5);
        pkts.reverse();
        let mut r = Reassembler::default();
        let mut out = None;
        for p in pkts {
            let wire = p.encode();
            out = r.push(MediaPacket::decode(&wire).unwrap()).or(out);
        }
        let (id, key, bytes) = out.unwrap();
        assert_eq!((id, key), (3, true));
        assert_eq!(bytes, data);
        // Stale fragments of older frames are ignored.
        let mut seq = 0;
        let old = fragment(MediaKind::CameraHigh, 2, &mut seq, 0, false, b"x");
        assert!(r.push(old[0].clone()).is_none());
    }
}
