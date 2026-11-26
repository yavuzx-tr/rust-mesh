//! # core-guild
//!
//! The RustMesh domain model:
//!
//! * [`guild`] — guilds, channels, categories, roles and members as a deterministic fold
//!   over signed operations (role grants double as portable `RoleGrantCertificate`s).
//! * [`message`] — signed message envelopes, author-only edits and
//!   author/moderator-authorized deletion tombstones.
//! * [`invite`] — `RM-XXXX-XXXX` invite codes with encrypted, signed manifests.
//! * [`social`] — `Nick#XXXX` friends, DMs, group DMs and presence heartbeats.
//! * [`mls`] — OpenMLS hidden-channel encryption with key rotation on removal.
#![forbid(unsafe_code)]

pub mod guild;
pub mod invite;
pub mod message;
pub mod mls;
pub mod permissions;
pub mod social;

pub use guild::{
    Category, Channel, ChannelContent, ChannelKind, EVERYONE_ROLE, GUILD_OP_DOMAIN, GuildError, GuildOp, GuildOpKind, GuildState,
    InviteRecord, Member, Role, RoleGrantCertificate, SignedGuildOp, genesis_ops, new_id, sign_op,
};
pub use invite::{InviteCode, InviteError, InviteManifest, open_manifest, seal_manifest};
pub use message::{
    MessageBody, MessageDeleteTombstone, MessageEnvelope, MessageError, SealedBody, StoredMessage, channel_key, compose, edit, open_body,
    parse_mentions, seal_body, verify_stored,
};
pub use mls::{MlsEngine, MlsError, MlsEvent};
pub use permissions::Permissions;
pub use social::{
    FriendBook, FriendEntry, FriendMessage, IdleDetector, PresenceHeartbeat, PresenceTracker, Relationship, SignedFriendMessage,
    SignedHeartbeat, dm_id, dm_key, heartbeat,
};
