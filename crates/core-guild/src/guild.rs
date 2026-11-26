//! Guild state as a deterministic fold over a grow-only set of signed operations.
//!
//! Every mutation (creating channels, granting roles, kicking, joining…) is a
//! [`SignedGuildOp`]. Peers exchange the *set* of ops; the state is recomputed by
//! sorting ops by `(created_at, op_id)` and applying each one only if its signer was
//! authorized **at that point in the fold**. Unauthorized or forged ops are ignored, so
//! all honest peers converge on the same state regardless of delivery order.

use std::collections::{BTreeMap, BTreeSet};

use core_identity::{Identity, PublicId, Signed};
use serde::{Deserialize, Serialize};

use crate::permissions::Permissions;

/// Signature domain for guild operations.
pub const GUILD_OP_DOMAIN: &str = "guild-op-v1";
/// Id of the implicit `@everyone` role.
pub const EVERYONE_ROLE: &str = "everyone";

/// A signed guild operation. A `GrantRole` op doubles as a portable *RoleGrantCertificate*.
pub type SignedGuildOp = Signed<GuildOp>;
/// Alias emphasising the certificate use of a signed `GrantRole` op.
pub type RoleGrantCertificate = SignedGuildOp;

/// Text or voice channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelKind {
    Text,
    Voice,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub kind: ChannelKind,
    pub category_id: Option<String>,
    pub topic: Option<String>,
    /// When set, the channel is hidden and end-to-end encrypted with OpenMLS for holders of this role.
    pub required_role: Option<String>,
    pub position: i32,
    /// Voice channels: Opus bitrate in bits per second (`None` = each user's own setting).
    #[serde(default)]
    pub bitrate: Option<u32>,
    /// Voice channels: maximum participants (`None` = unlimited).
    #[serde(default)]
    pub user_limit: Option<u32>,
    /// Text channels: seconds members must wait between messages (0 = off).
    #[serde(default)]
    pub slow_mode_secs: u32,
    /// Text channels: spoiler / age-restricted gate.
    #[serde(default)]
    pub content: ChannelContent,
    /// Voice channels: cap camera and screen share at 720p for everyone.
    #[serde(default)]
    pub video_720: bool,
}

/// Content visibility of a text channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelContent {
    #[default]
    Default,
    /// Hidden behind a "show" click until each viewer chooses to see it.
    Spoiler,
    /// Viewers confirm they are of legal age before seeing it.
    AgeRestricted,
}

impl Channel {
    pub fn is_hidden(&self) -> bool {
        self.required_role.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub position: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Role {
    pub id: String,
    pub name: String,
    /// `0xRRGGBB`; 0 means default color.
    pub color: u32,
    pub permissions: Permissions,
    /// Show members with this role in a separate member-list section.
    pub hoist: bool,
    pub position: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub pubkey: PublicId,
    pub joined_at: i64,
    pub roles: BTreeSet<String>,
}

/// Invite bookkeeping replicated in the guild state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteRecord {
    pub invite_id: String,
    pub creator: PublicId,
    pub max_uses: Option<u32>,
    pub expires_at: Option<i64>,
    pub uses: u32,
    pub revoked: bool,
}

/// Guild operations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GuildOpKind {
    Create { name: String },
    Rename { name: String },
    SetIcon { url: Option<String> },
    CreateCategory { id: String, name: String, position: i32 },
    DeleteCategory { id: String },
    CreateChannel { channel: Channel },
    UpdateChannel { channel: Channel },
    DeleteChannel { id: String },
    UpsertRole { role: Role },
    DeleteRole { id: String },
    GrantRole { member: PublicId, role_id: String },
    RevokeRole { member: PublicId, role_id: String },
    CreateInvite { invite_id: String, max_uses: Option<u32>, expires_at: Option<i64> },
    RevokeInvite { invite_id: String },
    Join { invite_id: Option<String> },
    Leave,
    Kick { member: PublicId },
    Ban { member: PublicId },
    Unban { member: PublicId },
}

/// The signed body of a guild operation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildOp {
    pub guild_id: String,
    /// Random 128-bit id (hex), unique per op.
    pub op_id: String,
    pub created_at: i64,
    #[serde(flatten)]
    pub kind: GuildOpKind,
}

/// Errors when creating or applying guild operations.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GuildError {
    #[error("invalid signature on guild operation")]
    BadSignature,
    #[error("operation belongs to a different guild")]
    WrongGuild,
    #[error("missing permission: {0:?}")]
    Forbidden(Permissions),
    #[error("not a member of this guild")]
    NotMember,
    #[error("guild has no creation operation")]
    NoGenesis,
    #[error("invalid name")]
    InvalidName,
    #[error("unknown channel")]
    UnknownChannel,
    #[error("invite is invalid, expired, revoked or exhausted")]
    InviteInvalid,
    #[error("banned from this guild")]
    Banned,
}

/// Generate a random 128-bit hex id.
pub fn new_id() -> String {
    hex::encode(core_identity::crypto::random_array::<16>())
}

/// Sign a new guild operation.
pub fn sign_op(identity: &Identity, guild_id: &str, created_at: i64, kind: GuildOpKind) -> SignedGuildOp {
    Signed::sign(identity, GUILD_OP_DOMAIN, &GuildOp { guild_id: guild_id.to_string(), op_id: new_id(), created_at, kind })
}

/// Materialized guild state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct GuildState {
    pub guild_id: String,
    pub name: String,
    pub icon_url: Option<String>,
    pub owner: Option<PublicId>,
    pub created_at: i64,
    pub categories: BTreeMap<String, Category>,
    pub channels: BTreeMap<String, Channel>,
    pub roles: BTreeMap<String, Role>,
    pub members: BTreeMap<PublicId, Member>,
    pub bans: BTreeSet<PublicId>,
    pub invites: BTreeMap<String, InviteRecord>,
    /// Ids of ops that were applied (others were rejected).
    pub applied_ops: BTreeSet<String>,
}

impl GuildState {
    /// Rebuild state from an unordered collection of ops. Invalid ops are skipped.
    pub fn from_ops<'a>(guild_id: &str, ops: impl IntoIterator<Item = &'a SignedGuildOp>) -> Result<Self, GuildError> {
        let mut verified: Vec<(GuildOp, PublicId)> = ops
            .into_iter()
            .filter_map(|s| s.verify(GUILD_OP_DOMAIN).ok().map(|op| (op, s.signer)))
            .filter(|(op, _)| op.guild_id == guild_id)
            .collect();
        verified.sort_by(|a, b| (a.0.created_at, &a.0.op_id).cmp(&(b.0.created_at, &b.0.op_id)));
        // Genesis: the earliest `Create` op defines the owner; later Create ops are ignored.
        let genesis_idx = verified.iter().position(|(op, _)| matches!(op.kind, GuildOpKind::Create { .. })).ok_or(GuildError::NoGenesis)?;
        let mut state = GuildState { guild_id: guild_id.to_string(), ..Default::default() };
        let (genesis, owner) = verified.remove(genesis_idx);
        state.apply_genesis(&genesis, owner);
        for (op, signer) in verified {
            if op.created_at < state.created_at {
                continue;
            }
            if state.apply(&op, signer).is_ok() {
                state.applied_ops.insert(op.op_id.clone());
            }
        }
        Ok(state)
    }

    fn apply_genesis(&mut self, op: &GuildOp, owner: PublicId) {
        if let GuildOpKind::Create { name } = &op.kind {
            self.name = name.clone();
        }
        self.owner = Some(owner);
        self.created_at = op.created_at;
        self.roles.insert(
            EVERYONE_ROLE.to_string(),
            Role {
                id: EVERYONE_ROLE.into(),
                name: "@everyone".into(),
                color: 0,
                permissions: Permissions::everyone_default(),
                hoist: false,
                position: 0,
            },
        );
        self.members.insert(owner, Member { pubkey: owner, joined_at: op.created_at, roles: BTreeSet::new() });
        self.applied_ops.insert(op.op_id.clone());
    }

    /// Effective guild-level permissions of a member.
    pub fn permissions_of(&self, who: &PublicId) -> Permissions {
        if self.owner.as_ref() == Some(who) {
            return Permissions::all();
        }
        let Some(member) = self.members.get(who) else { return Permissions::empty() };
        let mut perms = self.roles.get(EVERYONE_ROLE).map(|r| r.permissions).unwrap_or_else(Permissions::empty);
        for rid in &member.roles {
            if let Some(role) = self.roles.get(rid) {
                perms |= role.permissions;
            }
        }
        perms
    }

    pub fn has_permission(&self, who: &PublicId, needed: Permissions) -> bool {
        self.permissions_of(who).allows(needed)
    }

    pub fn is_member(&self, who: &PublicId) -> bool {
        self.members.contains_key(who)
    }

    /// Highest role position of a member (owner is above everything).
    fn rank(&self, who: &PublicId) -> i32 {
        if self.owner.as_ref() == Some(who) {
            return i32::MAX;
        }
        self.members.get(who).map(|m| m.roles.iter().filter_map(|r| self.roles.get(r)).map(|r| r.position).max().unwrap_or(0)).unwrap_or(-1)
    }

    /// Whether `who` may read a channel (hidden channels need the required role).
    pub fn can_view_channel(&self, who: &PublicId, channel_id: &str) -> bool {
        let Some(ch) = self.channels.get(channel_id) else { return false };
        if !self.has_permission(who, Permissions::VIEW_CHANNELS) {
            return false;
        }
        match &ch.required_role {
            None => true,
            Some(role) => {
                self.owner.as_ref() == Some(who)
                    || self.has_permission(who, Permissions::ADMINISTRATOR)
                    || self.members.get(who).is_some_and(|m| m.roles.contains(role))
            }
        }
    }

    /// Members allowed to read a hidden channel (the target MLS group membership).
    pub fn hidden_channel_audience(&self, channel_id: &str) -> BTreeSet<PublicId> {
        self.members.keys().filter(|m| self.can_view_channel(m, channel_id)).copied().collect()
    }

    fn require(&self, who: &PublicId, needed: Permissions) -> Result<(), GuildError> {
        if !self.is_member(who) {
            return Err(GuildError::NotMember);
        }
        if self.has_permission(who, needed) { Ok(()) } else { Err(GuildError::Forbidden(needed)) }
    }

    fn valid_name(name: &str) -> Result<(), GuildError> {
        let n = name.chars().count();
        if n == 0 || n > 100 || name.trim().is_empty() { Err(GuildError::InvalidName) } else { Ok(()) }
    }

    /// Apply a single verified op signed by `signer`.
    pub fn apply(&mut self, op: &GuildOp, signer: PublicId) -> Result<(), GuildError> {
        if op.guild_id != self.guild_id {
            return Err(GuildError::WrongGuild);
        }
        if self.applied_ops.contains(&op.op_id) {
            return Ok(());
        }
        match &op.kind {
            GuildOpKind::Create { .. } => return Err(GuildError::Forbidden(Permissions::ADMINISTRATOR)),
            GuildOpKind::Rename { name } => {
                self.require(&signer, Permissions::MANAGE_GUILD)?;
                Self::valid_name(name)?;
                self.name = name.clone();
            }
            GuildOpKind::SetIcon { url } => {
                self.require(&signer, Permissions::MANAGE_GUILD)?;
                self.icon_url = url.clone();
            }
            GuildOpKind::CreateCategory { id, name, position } => {
                self.require(&signer, Permissions::MANAGE_CHANNELS)?;
                Self::valid_name(name)?;
                self.categories.insert(id.clone(), Category { id: id.clone(), name: name.clone(), position: *position });
            }
            GuildOpKind::DeleteCategory { id } => {
                self.require(&signer, Permissions::MANAGE_CHANNELS)?;
                self.categories.remove(id);
                for ch in self.channels.values_mut() {
                    if ch.category_id.as_deref() == Some(id) {
                        ch.category_id = None;
                    }
                }
            }
            GuildOpKind::CreateChannel { channel } | GuildOpKind::UpdateChannel { channel } => {
                self.require(&signer, Permissions::MANAGE_CHANNELS)?;
                Self::valid_name(&channel.name)?;
                if matches!(op.kind, GuildOpKind::UpdateChannel { .. }) && !self.channels.contains_key(&channel.id) {
                    return Err(GuildError::UnknownChannel);
                }
                self.channels.insert(channel.id.clone(), channel.clone());
            }
            GuildOpKind::DeleteChannel { id } => {
                self.require(&signer, Permissions::MANAGE_CHANNELS)?;
                self.channels.remove(id).ok_or(GuildError::UnknownChannel)?;
            }
            GuildOpKind::UpsertRole { role } => {
                self.require(&signer, Permissions::MANAGE_ROLES)?;
                Self::valid_name(&role.name)?;
                // Only administrators may mint administrator roles; roles cannot be placed above the editor.
                if role.permissions.contains(Permissions::ADMINISTRATOR) && !self.has_permission(&signer, Permissions::ADMINISTRATOR) {
                    return Err(GuildError::Forbidden(Permissions::ADMINISTRATOR));
                }
                if role.id != EVERYONE_ROLE && role.position >= self.rank(&signer) {
                    return Err(GuildError::Forbidden(Permissions::MANAGE_ROLES));
                }
                self.roles.insert(role.id.clone(), role.clone());
            }
            GuildOpKind::DeleteRole { id } => {
                self.require(&signer, Permissions::MANAGE_ROLES)?;
                if id == EVERYONE_ROLE {
                    return Err(GuildError::Forbidden(Permissions::MANAGE_ROLES));
                }
                self.roles.remove(id);
                for m in self.members.values_mut() {
                    m.roles.remove(id);
                }
            }
            GuildOpKind::GrantRole { member, role_id } | GuildOpKind::RevokeRole { member, role_id } => {
                self.require(&signer, Permissions::MANAGE_ROLES)?;
                let role = self.roles.get(role_id).ok_or(GuildError::Forbidden(Permissions::MANAGE_ROLES))?;
                if role.position >= self.rank(&signer) {
                    return Err(GuildError::Forbidden(Permissions::MANAGE_ROLES));
                }
                let grant = matches!(op.kind, GuildOpKind::GrantRole { .. });
                let m = self.members.get_mut(member).ok_or(GuildError::NotMember)?;
                if grant {
                    m.roles.insert(role_id.clone());
                } else {
                    m.roles.remove(role_id);
                }
            }
            GuildOpKind::CreateInvite { invite_id, max_uses, expires_at } => {
                self.require(&signer, Permissions::CREATE_INVITE)?;
                self.invites.entry(invite_id.clone()).or_insert(InviteRecord {
                    invite_id: invite_id.clone(),
                    creator: signer,
                    max_uses: *max_uses,
                    expires_at: *expires_at,
                    uses: 0,
                    revoked: false,
                });
            }
            GuildOpKind::RevokeInvite { invite_id } => {
                let rec = self.invites.get(invite_id).ok_or(GuildError::InviteInvalid)?;
                if rec.creator != signer {
                    self.require(&signer, Permissions::MANAGE_GUILD)?;
                }
                if let Some(r) = self.invites.get_mut(invite_id) {
                    r.revoked = true;
                }
            }
            GuildOpKind::Join { invite_id } => {
                if self.bans.contains(&signer) {
                    return Err(GuildError::Banned);
                }
                if self.is_member(&signer) {
                    return Ok(());
                }
                let id = invite_id.as_ref().ok_or(GuildError::InviteInvalid)?;
                let rec = self.invites.get_mut(id).ok_or(GuildError::InviteInvalid)?;
                let exhausted = rec.max_uses.is_some_and(|m| rec.uses >= m);
                let expired = rec.expires_at.is_some_and(|e| op.created_at > e);
                if rec.revoked || exhausted || expired {
                    return Err(GuildError::InviteInvalid);
                }
                rec.uses += 1;
                self.members.insert(signer, Member { pubkey: signer, joined_at: op.created_at, roles: BTreeSet::new() });
            }
            GuildOpKind::Leave => {
                if self.owner.as_ref() == Some(&signer) {
                    return Err(GuildError::Forbidden(Permissions::ADMINISTRATOR));
                }
                self.members.remove(&signer).ok_or(GuildError::NotMember)?;
            }
            GuildOpKind::Kick { member } | GuildOpKind::Ban { member } => {
                let is_ban = matches!(op.kind, GuildOpKind::Ban { .. });
                self.require(&signer, if is_ban { Permissions::BAN_MEMBERS } else { Permissions::KICK_MEMBERS })?;
                if self.owner.as_ref() == Some(member) || self.rank(member) >= self.rank(&signer) {
                    return Err(GuildError::Forbidden(Permissions::KICK_MEMBERS));
                }
                self.members.remove(member);
                if is_ban {
                    self.bans.insert(*member);
                }
            }
            GuildOpKind::Unban { member } => {
                self.require(&signer, Permissions::BAN_MEMBERS)?;
                self.bans.remove(member);
            }
        }
        Ok(())
    }

    /// Channels sorted for display: (category or None, channels in position order).
    pub fn channel_tree(&self) -> Vec<(Option<Category>, Vec<Channel>)> {
        let mut cats: Vec<Category> = self.categories.values().cloned().collect();
        cats.sort_by_key(|c| (c.position, c.id.clone()));
        let mut out = Vec::new();
        let sorted = |filter: Option<&str>| {
            let mut v: Vec<Channel> = self.channels.values().filter(|c| c.category_id.as_deref() == filter).cloned().collect();
            v.sort_by_key(|c| (c.kind == ChannelKind::Voice, c.position, c.name.clone()));
            v
        };
        let uncategorized = sorted(None);
        if !uncategorized.is_empty() {
            out.push((None, uncategorized));
        }
        for c in cats {
            let chans = sorted(Some(&c.id));
            out.push((Some(c), chans));
        }
        out
    }

    /// Roles sorted from highest to lowest position.
    pub fn roles_sorted(&self) -> Vec<Role> {
        let mut v: Vec<Role> = self.roles.values().cloned().collect();
        v.sort_by_key(|r| std::cmp::Reverse(r.position));
        v
    }

    /// The highest hoisted role of a member (for member-list grouping).
    pub fn hoisted_role_of(&self, who: &PublicId) -> Option<Role> {
        let m = self.members.get(who)?;
        m.roles.iter().filter_map(|r| self.roles.get(r)).filter(|r| r.hoist).max_by_key(|r| r.position).cloned()
    }

    /// Display color of a member's name: their highest colored role.
    pub fn color_of(&self, who: &PublicId) -> Option<u32> {
        let m = self.members.get(who)?;
        m.roles.iter().filter_map(|r| self.roles.get(r)).filter(|r| r.color != 0).max_by_key(|r| r.position).map(|r| r.color)
    }
}

/// Convenience: the ops needed to bootstrap a new guild with a `#general` text channel
/// and a `General` voice channel.
pub fn genesis_ops(identity: &Identity, name: &str, now: i64) -> (String, Vec<SignedGuildOp>) {
    let guild_id = new_id();
    let mut ops = vec![sign_op(identity, &guild_id, now, GuildOpKind::Create { name: name.to_string() })];
    let text_cat = new_id();
    let voice_cat = new_id();
    ops.push(sign_op(
        identity,
        &guild_id,
        now + 1,
        GuildOpKind::CreateCategory { id: text_cat.clone(), name: "Text Channels".into(), position: 0 },
    ));
    ops.push(sign_op(
        identity,
        &guild_id,
        now + 1,
        GuildOpKind::CreateCategory { id: voice_cat.clone(), name: "Voice Channels".into(), position: 1 },
    ));
    ops.push(sign_op(
        identity,
        &guild_id,
        now + 2,
        GuildOpKind::CreateChannel {
            channel: Channel {
                id: new_id(),
                name: "general".into(),
                kind: ChannelKind::Text,
                category_id: Some(text_cat),
                topic: None,
                required_role: None,
                position: 0,
                bitrate: None,
                user_limit: None,
                slow_mode_secs: 0,
                content: ChannelContent::Default,
                video_720: false,
            },
        },
    ));
    ops.push(sign_op(
        identity,
        &guild_id,
        now + 2,
        GuildOpKind::CreateChannel {
            channel: Channel {
                id: new_id(),
                name: "General".into(),
                kind: ChannelKind::Voice,
                category_id: Some(voice_cat),
                topic: None,
                required_role: None,
                position: 0,
                bitrate: None,
                user_limit: None,
                slow_mode_secs: 0,
                content: ChannelContent::Default,
                video_720: false,
            },
        },
    ));
    (guild_id, ops)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(id: &str, perms: Permissions, position: i32) -> Role {
        Role { id: id.into(), name: id.into(), color: 0xff0000, permissions: perms, hoist: true, position }
    }

    #[test]
    fn genesis_and_permissions() {
        let owner = Identity::generate();
        let (gid, ops) = genesis_ops(&owner, "Rust Club", 1000);
        let s = GuildState::from_ops(&gid, &ops).unwrap();
        assert_eq!(s.name, "Rust Club");
        assert_eq!(s.owner, Some(owner.public_id()));
        assert_eq!(s.channels.len(), 2);
        assert!(s.has_permission(&owner.public_id(), Permissions::BAN_MEMBERS));
    }

    #[test]
    fn join_requires_valid_invite_and_counts_uses() {
        let owner = Identity::generate();
        let a = Identity::generate();
        let b = Identity::generate();
        let (gid, mut ops) = genesis_ops(&owner, "G", 1000);
        ops.push(sign_op(&owner, &gid, 2000, GuildOpKind::CreateInvite { invite_id: "inv".into(), max_uses: Some(1), expires_at: None }));
        ops.push(sign_op(&a, &gid, 3000, GuildOpKind::Join { invite_id: Some("inv".into()) }));
        ops.push(sign_op(&b, &gid, 3001, GuildOpKind::Join { invite_id: Some("inv".into()) }));
        let s = GuildState::from_ops(&gid, &ops).unwrap();
        assert!(s.is_member(&a.public_id()));
        assert!(!s.is_member(&b.public_id()), "max_uses = 1 must reject the second join");
        assert_eq!(s.invites["inv"].uses, 1);
    }

    #[test]
    fn unauthorized_ops_are_ignored_and_order_independent() {
        let owner = Identity::generate();
        let mallory = Identity::generate();
        let (gid, mut ops) = genesis_ops(&owner, "G", 1000);
        ops.push(sign_op(&owner, &gid, 2000, GuildOpKind::CreateInvite { invite_id: "i".into(), max_uses: None, expires_at: None }));
        ops.push(sign_op(&mallory, &gid, 2100, GuildOpKind::Join { invite_id: Some("i".into()) }));
        ops.push(sign_op(&mallory, &gid, 2200, GuildOpKind::Rename { name: "pwned".into() }));
        ops.push(sign_op(&mallory, &gid, 2300, GuildOpKind::Kick { member: owner.public_id() }));
        let s1 = GuildState::from_ops(&gid, &ops).unwrap();
        ops.reverse();
        let s2 = GuildState::from_ops(&gid, &ops).unwrap();
        assert_eq!(s1, s2);
        assert_eq!(s1.name, "G");
        assert!(s1.is_member(&owner.public_id()));
    }

    #[test]
    fn hidden_channel_audience_follows_roles() {
        let owner = Identity::generate();
        let m = Identity::generate();
        let (gid, mut ops) = genesis_ops(&owner, "G", 1000);
        ops.push(sign_op(&owner, &gid, 1500, GuildOpKind::UpsertRole { role: role("mods", Permissions::MANAGE_MESSAGES, 5) }));
        ops.push(sign_op(
            &owner,
            &gid,
            1600,
            GuildOpKind::CreateChannel {
                channel: Channel {
                    id: "secret".into(),
                    name: "mod-chat".into(),
                    kind: ChannelKind::Text,
                    category_id: None,
                    topic: None,
                    required_role: Some("mods".into()),
                    position: 1,
                    bitrate: None,
                    user_limit: None,
                    slow_mode_secs: 0,
                    content: ChannelContent::Default,
                    video_720: false,
                },
            },
        ));
        ops.push(sign_op(&owner, &gid, 2000, GuildOpKind::CreateInvite { invite_id: "i".into(), max_uses: None, expires_at: None }));
        ops.push(sign_op(&m, &gid, 2100, GuildOpKind::Join { invite_id: Some("i".into()) }));
        let s = GuildState::from_ops(&gid, &ops).unwrap();
        assert!(!s.can_view_channel(&m.public_id(), "secret"));
        ops.push(sign_op(&owner, &gid, 2200, GuildOpKind::GrantRole { member: m.public_id(), role_id: "mods".into() }));
        let s = GuildState::from_ops(&gid, &ops).unwrap();
        assert!(s.can_view_channel(&m.public_id(), "secret"));
        assert!(s.has_permission(&m.public_id(), Permissions::MANAGE_MESSAGES));
        assert_eq!(s.hidden_channel_audience("secret").len(), 2);
        assert_eq!(s.color_of(&m.public_id()), Some(0xff0000));
    }

    #[test]
    fn ban_blocks_rejoin() {
        let owner = Identity::generate();
        let m = Identity::generate();
        let (gid, mut ops) = genesis_ops(&owner, "G", 1000);
        ops.push(sign_op(&owner, &gid, 2000, GuildOpKind::CreateInvite { invite_id: "i".into(), max_uses: None, expires_at: None }));
        ops.push(sign_op(&m, &gid, 2100, GuildOpKind::Join { invite_id: Some("i".into()) }));
        ops.push(sign_op(&owner, &gid, 2200, GuildOpKind::Ban { member: m.public_id() }));
        ops.push(sign_op(&m, &gid, 2300, GuildOpKind::Join { invite_id: Some("i".into()) }));
        let s = GuildState::from_ops(&gid, &ops).unwrap();
        assert!(!s.is_member(&m.public_id()));
        assert!(s.bans.contains(&m.public_id()));
    }
}
