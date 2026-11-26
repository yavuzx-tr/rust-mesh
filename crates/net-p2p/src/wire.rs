//! Wire protocol: versioned ALPN, padded length-prefixed frames, join proof-of-work and
//! per-peer token-bucket rate limiting.

use core_guild::{SignedFriendMessage, SignedGuildOp, SignedHeartbeat};
use core_identity::SignedProfile;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// ALPN of the current major protocol version.
pub const ALPN_V1: &[u8] = b"rustmesh/1";
/// Major version: peers with a different major refuse with `UpgradeRequired`.
pub const PROTOCOL_MAJOR: u16 = 1;
/// Minor version: additive, backwards-compatible changes.
pub const PROTOCOL_MINOR: u16 = 0;
/// Fixed padding buckets against traffic analysis.
pub const PAD_BUCKETS: [usize; 4] = [512, 2048, 8192, 32768];
/// Hard frame limit (16 MiB) – larger content goes through storage-vault.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;
/// Leading zero bits required for the guild-join proof-of-work (~50 ms on a laptop).
pub const JOIN_POW_BITS: u32 = 16;

/// Everything peers exchange over the control stream.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum WireMessage {
    Hello {
        major: u16,
        minor: u16,
        app_version: String,
        profile: Option<SignedProfile>,
    },
    /// Sent instead of continuing when the peer speaks an incompatible major version.
    UpgradeRequired {
        our_major: u16,
    },
    Ping(u64),
    Pong(u64),
    Profile(SignedProfile),
    /// The sender's dialable address (serialized iroh `EndpointAddr`), for later reconnects.
    AddressHint(String),
    Presence(SignedHeartbeat),
    Friend(SignedFriendMessage),
    /// Request a peer's profile (e.g. after a DHT lookup of `Nick#XXXX`).
    ProfileRequest,
    /// The complete (or incremental) op set of a guild.
    GuildOps {
        guild_id: String,
        ops: Vec<SignedGuildOp>,
    },
    GuildOpsRequest {
        guild_id: String,
        known: Vec<String>,
    },
    /// Proof-of-work gated join handshake.
    JoinRequest {
        guild_id: String,
        join_op: SignedGuildOp,
        pow_nonce: u64,
    },
    JoinAccepted {
        guild_id: String,
    },
    /// Advertise the buckets (scope → [(bucket, message_count)]) a peer holds.
    BucketList {
        scope: String,
        buckets: Vec<(i64, i64)>,
    },
    /// Ask for a delta (empty version = full snapshot).
    BucketSyncRequest {
        scope: String,
        bucket: i64,
        version: Vec<u8>,
    },
    BucketSync {
        scope: String,
        bucket: i64,
        payload: local_db::SyncPayload,
    },
    /// A live new or edited message (StoredMessage JSON).
    MessagePush {
        scope: String,
        bucket: i64,
        stored: String,
        outbox_id: String,
    },
    Tombstone {
        scope: String,
        bucket: i64,
        tombstone: String,
        outbox_id: String,
    },
    Reaction {
        scope: String,
        bucket: i64,
        message_id: String,
        emoji: String,
        on: bool,
    },
    /// Acknowledge receipt of outbox items so the sender can drop them.
    Ack {
        outbox_ids: Vec<String>,
    },
    /// MLS: ask a member for a fresh KeyPackage.
    MlsKeyPackageRequest {
        channel_id: String,
    },
    MlsKeyPackage {
        channel_id: String,
        key_package: Vec<u8>,
    },
    MlsWelcome {
        channel_id: String,
        welcome: Vec<u8>,
    },
    /// A commit produced at `epoch` (the epoch *before* applying it).
    MlsCommit {
        channel_id: String,
        epoch: u64,
        commit: Vec<u8>,
    },
    /// A member reports its epoch so the committer can replay missed commits.
    MlsSyncRequest {
        channel_id: String,
        epoch: Option<u64>,
    },
    /// Voice channel membership changes (media flows as QUIC datagrams).
    Voice {
        channel_id: String,
        joined: bool,
        video: bool,
        screen: bool,
    },
    /// Direct call ring for DMs.
    CallRing {
        dm_id: String,
        video: bool,
    },
    /// Dead-drop pointer copies that peers keep republishing for up to 48 h (see
    /// [`crate::deaddrop::CustodyRecord`]). `hops` limits how far they spread.
    Custody {
        records: Vec<crate::deaddrop::CustodyRecord>,
        hops: u8,
    },
    Goodbye,
    /// Encrypted backup pointers (see [`crate::backup::BackupCustody`]) for friends and
    /// guild co-members to keep republishing.
    BackupCustody {
        records: Vec<crate::backup::BackupCustody>,
    },
}

/// Errors on the wire.
#[derive(Debug, thiserror::Error)]
pub enum WireError {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("frame too large: {0} bytes")]
    TooLarge(usize),
    #[error("malformed frame: {0}")]
    Malformed(String),
}

/// The padded size for a payload of `len` bytes (including the 4-byte inner length).
pub fn padded_len(len: usize) -> usize {
    let needed = len + 4;
    for b in PAD_BUCKETS {
        if needed <= b {
            return b;
        }
    }
    let top = *PAD_BUCKETS.last().expect("non-empty");
    needed.div_ceil(top) * top
}

/// Encode a message into a padded frame: `outer_len u32 | inner_len u32 | payload | random pad`.
pub fn encode_frame(msg: &WireMessage) -> Result<Vec<u8>, WireError> {
    let payload = postcard::to_stdvec(msg).map_err(|e| WireError::Malformed(e.to_string()))?;
    if payload.len() > MAX_FRAME {
        return Err(WireError::TooLarge(payload.len()));
    }
    let total = padded_len(payload.len());
    let mut out = Vec::with_capacity(total + 4);
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    let pad = total - 4 - payload.len();
    let start = out.len();
    out.resize(start + pad, 0);
    getrandom::fill(&mut out[start..]).expect("OS RNG");
    Ok(out)
}

/// Write one frame.
pub async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, msg: &WireMessage) -> Result<(), WireError> {
    let frame = encode_frame(msg)?;
    w.write_all(&frame).await?;
    w.flush().await?;
    Ok(())
}

/// Read one frame.
pub async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> Result<WireMessage, WireError> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len).await?;
    let total = u32::from_le_bytes(len) as usize;
    if total > padded_len(MAX_FRAME) || total < 4 {
        return Err(WireError::TooLarge(total));
    }
    let mut buf = vec![0u8; total];
    r.read_exact(&mut buf).await?;
    let inner = u32::from_le_bytes(buf[..4].try_into().expect("4 bytes")) as usize;
    if inner + 4 > total {
        return Err(WireError::Malformed("inner length exceeds frame".into()));
    }
    postcard::from_bytes(&buf[4..4 + inner]).map_err(|e| WireError::Malformed(e.to_string()))
}

fn pow_hash(guild_id: &str, pubkey: &[u8; 32], nonce: u64) -> blake3::Hash {
    let mut h = blake3::Hasher::new();
    h.update(b"rustmesh-join-pow-v1");
    h.update(guild_id.as_bytes());
    h.update(pubkey);
    h.update(&nonce.to_le_bytes());
    h.finalize()
}

fn leading_zero_bits(h: &blake3::Hash) -> u32 {
    let mut bits = 0;
    for b in h.as_bytes() {
        if *b == 0 {
            bits += 8;
        } else {
            bits += b.leading_zeros();
            break;
        }
    }
    bits
}

/// Solve the join proof-of-work.
pub fn solve_join_pow(guild_id: &str, pubkey: &[u8; 32], bits: u32) -> u64 {
    let mut nonce: u64 = u64::from_le_bytes(core_identity::crypto::random_array::<8>()) >> 8;
    loop {
        if leading_zero_bits(&pow_hash(guild_id, pubkey, nonce)) >= bits {
            return nonce;
        }
        nonce = nonce.wrapping_add(1);
    }
}

/// Verify the join proof-of-work.
pub fn verify_join_pow(guild_id: &str, pubkey: &[u8; 32], nonce: u64, bits: u32) -> bool {
    leading_zero_bits(&pow_hash(guild_id, pubkey, nonce)) >= bits
}

/// Classic token bucket.
#[derive(Clone, Debug)]
pub struct TokenBucket {
    capacity: f64,
    tokens: f64,
    refill_per_sec: f64,
    last: std::time::Instant,
}

impl TokenBucket {
    pub fn new(capacity: u32, refill_per_sec: u32) -> Self {
        Self { capacity: capacity as f64, tokens: capacity as f64, refill_per_sec: refill_per_sec as f64, last: std::time::Instant::now() }
    }

    /// Per-peer default: bursts of 400 frames, 100 frames/s sustained.
    pub fn per_peer() -> Self {
        Self::new(400, 100)
    }

    /// Take one token; false means the frame must be dropped.
    pub fn try_take(&mut self) -> bool {
        let now = std::time::Instant::now();
        let dt = now.duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + dt * self.refill_per_sec).min(self.capacity);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_buckets() {
        assert_eq!(padded_len(1), 512);
        assert_eq!(padded_len(508), 512);
        assert_eq!(padded_len(509), 2048);
        assert_eq!(padded_len(9000), 32768);
        assert_eq!(padded_len(40_000), 65536);
    }

    #[tokio::test]
    async fn frame_roundtrip_is_padded() {
        let msg = WireMessage::Ping(42);
        let frame = encode_frame(&msg).unwrap();
        assert_eq!(frame.len(), 4 + 512);
        let mut cursor = std::io::Cursor::new(frame);
        match read_frame(&mut cursor).await.unwrap() {
            WireMessage::Ping(42) => {}
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn pow_solve_and_verify() {
        let pk = [5u8; 32];
        let n = solve_join_pow("g", &pk, 12);
        assert!(verify_join_pow("g", &pk, n, 12));
        assert!(!verify_join_pow("other-guild", &pk, n, 24));
    }

    #[test]
    fn token_bucket_limits_bursts() {
        let mut b = TokenBucket::new(3, 0);
        assert!(b.try_take() && b.try_take() && b.try_take());
        assert!(!b.try_take());
    }
}
