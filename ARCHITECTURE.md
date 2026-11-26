# RustMesh Architecture

RustMesh is a layered workspace. Lower crates know nothing about the ones above them; the
`RustMeshNode` engine in `net-p2p` ties them together and is shared by the desktop app, the
headless daemon and the end-to-end tests.

```text
            ┌──────────────┐   ┌───────────────────┐
            │   app-ui     │   │  headless-daemon  │
            │  (iced GUI)  │   │ (rustmesh-daemon) │
            └──────┬───────┘   └─────────┬─────────┘
                   │      RustMeshNode   │
     ┌─────────────┴─────────────────────┴─────────────┐
     │                    net-p2p                       │
     │ transport (iroh QUIC) · wire · dht · deaddrop   │
     └──┬──────────────┬───────────────┬───────────────┘
        │              │               │
  ┌─────┴────┐   ┌─────┴─────┐   ┌─────┴────────┐   ┌───────────┐  ┌─────────────┐
  │core-guild│   │ local-db  │   │storage-vault │   │ media-rtc │  │media-player │
  └─────┬────┘   └─────┬─────┘   └──────────────┘   └───────────┘  └─────────────┘
        └──────┬───────┘
         ┌─────┴────────┐
         │core-identity │
         └──────────────┘
```

## 1. Identity

* A 12-word BIP-39 mnemonic (128-bit entropy) is the only root secret.
* `HKDF-BLAKE3(salt = "rustmesh identity v1", ikm = BIP-39 seed)` derives the Ed25519
  signing key, the X25519 DM key and purpose-specific subkeys (e.g. the SQLCipher key).
  HKDF-BLAKE3 means extract = keyed BLAKE3 over the input, expand = keyed BLAKE3 XOF over `info`.
* The Ed25519 key **is** the iroh node key, so a user's network address and identity are one
  and the same; QUIC/TLS authenticates it on every connection.
* Profiles (`rustmesh-profile-v2`, ≤ 900 bytes) carry a unique `@username` (3–32 of `a-z0-9_.`,
  claimed in the DHT slot `BLAKE3("user-lookup:" + name)`), a free-form display name, pronouns,
  accent color, avatar/banner URLs and a monotonic `revision`; peers keep the highest valid one.
  The key fingerprint (`PublicId::fingerprint`) is what users compare out of band.
* Generic `Signed<T>` records sign `domain || exact JSON bytes`, so verification never depends on
  re-serialization being byte-identical across versions.

## 2. Networking

### Ports

`SmartPortAllocator` never hardcodes a port. By default iroh binds `0.0.0.0:0` / `[::]:0` and the
kernel assigns a free port atomically. A preferred range from Settings is probed with `UdpSocket`
binds; occupied ports (`AddrInUse`) are skipped and a fully busy range falls back to an
OS-assigned port. A per-profile Unix socket / Windows named pipe enforces a single instance,
forwards `rustmesh://` links and cleans up stale sockets after a crash.

### Transport

iroh 1.x QUIC with hole punching, iroh's pkarr/DNS address lookup and its encrypted relays as a
fallback (relays forward end-to-end encrypted QUIC and cannot read it). Each node also publishes
its address as a BEP-44 record **signed by its own identity key** in the Mainline DHT.

The ALPN is `rustmesh/1`. Both sides exchange a `Hello { major, minor, profile }` frame and a
peer with another major version gets a clean `UpgradeRequired`.

Every control frame is `outer_len u32 | inner_len u32 | postcard payload | random padding`,
padded to 512 B, 2 KiB, 8 KiB or 32 KiB (then multiples of 32 KiB) to blunt traffic analysis.
Inbound frames pass a per-peer token bucket (burst 400, 100 frames/s); abusive peers are
disconnected. Guild joins carry a 16-bit BLAKE3 proof-of-work.

Duplicate connections (both sides dialing at once) are resolved deterministically: the connection
initiated by the lexicographically smaller public key wins.

### Media

Voice and video ride **QUIC datagrams on the same iroh connection** rather than a second
WebRTC/ICE/DTLS stack. The original spec called for webrtc-rs; reusing the already hole-punched,
TLS 1.3-authenticated connection gives one NAT traversal path, one identity binding and a much
smaller binary. Media packets are 19-byte headers with fragmentation for video frames.

## 3. Guild state

A guild is a grow-only set of signed `GuildOp`s (`Create`, `CreateChannel`, `UpsertRole`,
`GrantRole`, `CreateInvite`, `Join`, `Kick`, `Ban`, …). State is a pure fold over ops sorted by
`(created_at, op_id)`, and each op is applied only if its signer was authorized **at that point in
the fold**. Forged or unauthorized ops are ignored, so honest peers converge regardless of delivery
order. A signed `GrantRole` op doubles as a portable *RoleGrantCertificate*, for example to prove
moderator rights on a deletion tombstone before the receiver has synced the grant.

## 4. Messages and storage

* A message is a signed `MessageEnvelope` whose body is sealed one of three ways:
  * guild key: XChaCha20-Poly1305 with `HKDF(guild_secret, channel_id)`;
  * DM key: X25519 + HKDF;
  * OpenMLS ciphertext for hidden channels.
* Each channel's history is split into **weekly Loro CRDT buckets** stored as snapshots in
  SQLCipher. Peers exchange version vectors and send deltas. When both sides compacted
  independently, a delta that depends on missing history yields `NeedSnapshot` and the bucket
  is merged semantically from a snapshot (tombstones always win).
* On join, peers request the newest buckets until they hold 5,000 messages; older buckets are
  fetched when the user scrolls up.
* **Delete for everyone** emits a signed `MessageDeleteTombstone`. Every peer:
  1. verifies the deleter is the author or holds `MANAGE_MESSAGES`;
  2. removes the body and its reactions;
  3. rebuilds the bucket from a shallow snapshot, discarding the CRDT history;
  4. runs `VACUUM` with `secure_delete = ON`, so the ciphertext is gone from disk too.
* **Delete for me** is a local hide marker.
* Inactive buckets are evicted LRU-first above the 2 GB cap and can be refetched from peers.

## 5. Hidden channels (OpenMLS)

Each role-gated channel is an RFC 9420 group whose id is the channel id (ciphersuite
X25519 / ChaCha20-Poly1305 / SHA-256 / Ed25519). MLS needs a total order of handshake messages, so
the guild **owner's device is the single committer**. It reconciles the group with the role-based
audience:

* missing members are asked for KeyPackages, then added with a Commit and a Welcome;
* members whose role was revoked are removed, which rotates the epoch.

Commits are logged per epoch so members who were offline can replay them. Application messages can
be decrypted exactly once (forward secrecy), so decrypted bodies are cached in SQLCipher. Messages
from epochs before a member joined stay sealed for them.

## 6. Invites

`RM-XXXX-XXXX` codes come from a 32-character alphabet without look-alike characters (40 bits).
`Argon2id(code)` is expanded with HKDF-BLAKE3 into:

* the seed of the Ed25519 key that signs the BEP-44 DHT pointer;
* the XChaCha20-Poly1305 key of the manifest.

The manifest holds the guild id, name, icon URL, guild secret, the signed `CreateInvite` op, the
inviter and bootstrap tickets. It is signed, encrypted and uploaded to Catbox (permanent) or
Litterbox (codes expiring within 72 h). Use counts and revocations are part of the guild op set.

## 7. Offline dead-drops

Mailbox slot seed: `BLAKE3(target || epoch_day || "dead-drop-v1")`, rotating daily. Senders write
under a per-sender salt `BLAKE3("rustmesh-sender-hint" || sender || target)[0..8]`, so several
senders never overwrite each other; first-contact friend requests use one of eight shared
"stranger" salts.

* User bundles are sealed to the recipient's static X25519 key with an ephemeral key (sealed box).
* Guild bundles use a key derived from the guild secret.
* Every bundle is signed by the sender inside the encryption.

Recipients query the last three days' slots for every known contact, concurrently.

### Keeping drops alive for 48 hours

Mainline DHT nodes drop BEP-44 items after roughly two hours. A slot key is derived only from public
data (target + day), so any peer can re-sign a pointer. Each published drop therefore becomes a
`CustodyRecord` (`material, day, salt, value, seq, expires_at = +48 h`):

* the sender hands it to every connected peer, which forward it up to three hops;
* every peer exchanges its records on connect;
* each holder republishes its records into the DHT every 30 minutes until they expire;
* a recipient that receives a record addressed to itself fetches the bundle immediately, without
  any DHT lookup.

Custodians see only the encrypted pointer. The Litterbox bundle itself lives for 72 hours.

## 7b. Encrypted backups

`net-p2p::backup` stores two kinds of backup on the permanent anonymous hosts:

* **Guild**: the full signed op log, sealed with `HKDF(guild secret, "guild-backup-key:<id>")`.
  Owners and moderators upload on change; other members only when the newest backup is stale
  (> 6 h) or less complete. Restored ops are signature-checked like any other op.
* **Account**: signed profile, friend book, DM list, tickets, known profiles, guild secrets and the
  newest guild backup pointers, sealed with a subkey of the master seed.

Each backup has a BEP-44 slot whose signing seed derives from the same secret; the pointer value
is encrypted too. Backup pointers travel as `WireMessage::BackupCustody` to friends (account) and
co-members (guilds), who republish them every 30 min. A fresh device restores the account at
startup when it has no friends and no guilds, then merges every guild log.

## 8. Desktop application

`app-ui` is an Elm-style iced 0.14 program. Node events arrive as a subscription. Media datagrams
bypass the UI loop entirely: `MediaSession` routes them straight to the Opus mixer and H.264
decoders, and the UI samples the latest frames at 25 fps. Rendering uses wgpu with an automatic
tiny-skia CPU fallback, so machines without Vulkan/DX12 still get a smooth UI. The Fira Sans font
is embedded.

`rustmesh --render-preview DIR` renders real UI states headlessly with tiny-skia (used for design
QA and the README screenshots).
