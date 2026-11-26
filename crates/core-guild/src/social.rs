//! Friends (`Nick#XXXX`), direct messages and presence heartbeats.

use std::collections::BTreeMap;

use core_identity::crypto::random_array;
use core_identity::{Identity, PresenceStatus, PublicId, Signed, SignedProfile, dm_conversation_key};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Signature domain for friend requests / responses.
pub const FRIEND_DOMAIN: &str = "friend-v1";
/// Signature domain for presence heartbeats.
pub const PRESENCE_DOMAIN: &str = "presence-v1";
/// Signature domain for group-DM key distribution.
pub const GROUP_DM_DOMAIN: &str = "group-dm-v1";
/// Heartbeat interval.
pub const HEARTBEAT_INTERVAL_MS: i64 = 30_000;
/// A peer with no heartbeat for this long is shown as offline.
pub const PRESENCE_TIMEOUT_MS: i64 = 95_000;
/// Default inactivity before switching to Idle automatically.
pub const DEFAULT_AUTO_IDLE_MS: i64 = 5 * 60_000;

// ------------------------------------------------------------------ friends

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FriendAction {
    Request { note: Option<String> },
    Accept,
    Decline,
    Remove,
}

/// A friend request or response, carrying the sender's signed profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendMessage {
    pub to: PublicId,
    pub profile: SignedProfile,
    pub action: FriendAction,
    pub created_at: i64,
}

pub type SignedFriendMessage = Signed<FriendMessage>;

/// Relationship to another user.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Relationship {
    Friend,
    IncomingRequest,
    OutgoingRequest,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendEntry {
    pub relationship: Relationship,
    pub profile: SignedProfile,
    pub since: i64,
}

/// The local friend book.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendBook {
    pub entries: BTreeMap<PublicId, FriendEntry>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SocialError {
    #[error("invalid signature")]
    BadSignature,
    #[error("message not addressed to us")]
    WrongRecipient,
    #[error("cannot befriend yourself")]
    SelfFriend,
    #[error("user is blocked")]
    Blocked,
}

impl FriendBook {
    /// Record an outgoing request and return the signed message to deliver.
    pub fn send_request(
        &mut self,
        me: &Identity,
        my_profile: &SignedProfile,
        target: &SignedProfile,
        now: i64,
    ) -> Result<SignedFriendMessage, SocialError> {
        let to = target.profile.pubkey;
        if to == me.public_id() {
            return Err(SocialError::SelfFriend);
        }
        let rel = match self.entries.get(&to).map(|e| e.relationship) {
            Some(Relationship::IncomingRequest) | Some(Relationship::Friend) => Relationship::Friend,
            _ => Relationship::OutgoingRequest,
        };
        let action = if rel == Relationship::Friend { FriendAction::Accept } else { FriendAction::Request { note: None } };
        self.entries.insert(to, FriendEntry { relationship: rel, profile: target.clone(), since: now });
        Ok(Signed::sign(me, FRIEND_DOMAIN, &FriendMessage { to, profile: my_profile.clone(), action, created_at: now }))
    }

    /// Accept an incoming request.
    pub fn accept(&mut self, me: &Identity, my_profile: &SignedProfile, from: &PublicId, now: i64) -> Option<SignedFriendMessage> {
        let e = self.entries.get_mut(from)?;
        if e.relationship != Relationship::IncomingRequest {
            return None;
        }
        e.relationship = Relationship::Friend;
        e.since = now;
        Some(Signed::sign(
            me,
            FRIEND_DOMAIN,
            &FriendMessage { to: *from, profile: my_profile.clone(), action: FriendAction::Accept, created_at: now },
        ))
    }

    /// Decline / cancel / unfriend.
    pub fn remove(&mut self, me: &Identity, my_profile: &SignedProfile, who: &PublicId, now: i64) -> Option<SignedFriendMessage> {
        let e = self.entries.remove(who)?;
        let action = if e.relationship == Relationship::IncomingRequest { FriendAction::Decline } else { FriendAction::Remove };
        Some(Signed::sign(me, FRIEND_DOMAIN, &FriendMessage { to: *who, profile: my_profile.clone(), action, created_at: now }))
    }

    pub fn block(&mut self, who: &SignedProfile, now: i64) {
        self.entries.insert(who.profile.pubkey, FriendEntry { relationship: Relationship::Blocked, profile: who.clone(), since: now });
    }

    pub fn unblock(&mut self, who: &PublicId) {
        if self.entries.get(who).is_some_and(|e| e.relationship == Relationship::Blocked) {
            self.entries.remove(who);
        }
    }

    pub fn is_blocked(&self, who: &PublicId) -> bool {
        self.entries.get(who).is_some_and(|e| e.relationship == Relationship::Blocked)
    }

    /// Process an incoming friend message. Returns the resulting relationship (if any).
    pub fn receive(&mut self, me: &PublicId, msg: &SignedFriendMessage) -> Result<Option<Relationship>, SocialError> {
        let body = msg.verify(FRIEND_DOMAIN).map_err(|_| SocialError::BadSignature)?;
        if body.to != *me {
            return Err(SocialError::WrongRecipient);
        }
        body.profile.verify().map_err(|_| SocialError::BadSignature)?;
        let from = msg.signer;
        if body.profile.profile.pubkey != from {
            return Err(SocialError::BadSignature);
        }
        if self.is_blocked(&from) {
            return Err(SocialError::Blocked);
        }
        let current = self.entries.get(&from).map(|e| e.relationship);
        let next = match (&body.action, current) {
            (FriendAction::Request { .. }, Some(Relationship::OutgoingRequest)) => Some(Relationship::Friend),
            (FriendAction::Request { .. }, Some(Relationship::Friend)) => Some(Relationship::Friend),
            (FriendAction::Request { .. }, _) => Some(Relationship::IncomingRequest),
            (FriendAction::Accept, Some(Relationship::OutgoingRequest) | Some(Relationship::Friend)) => Some(Relationship::Friend),
            (FriendAction::Accept, _) => current,
            (FriendAction::Decline | FriendAction::Remove, _) => None,
        };
        match next {
            Some(rel) => {
                let profile = match self.entries.get(&from) {
                    Some(e) if e.profile.profile.revision > body.profile.profile.revision => e.profile.clone(),
                    _ => body.profile.clone(),
                };
                self.entries.insert(from, FriendEntry { relationship: rel, profile, since: body.created_at });
            }
            None => {
                self.entries.remove(&from);
            }
        }
        Ok(next)
    }

    /// Update a stored profile if the new one is a valid newer revision.
    pub fn update_profile(&mut self, p: &SignedProfile) -> bool {
        if let Some(e) = self.entries.get_mut(&p.profile.pubkey)
            && e.profile.is_superseded_by(p)
        {
            e.profile = p.clone();
            return true;
        }
        false
    }

    pub fn with(&self, rel: Relationship) -> impl Iterator<Item = (&PublicId, &FriendEntry)> {
        self.entries.iter().filter(move |(_, e)| e.relationship == rel)
    }
}

// ------------------------------------------------------------------ DMs

/// Deterministic id of a 1-on-1 DM conversation.
pub fn dm_id(a: &PublicId, b: &PublicId) -> String {
    let (x, y) = if a < b { (a, b) } else { (b, a) };
    let mut h = blake3::Hasher::new();
    h.update(b"rustmesh-dm-id-v1");
    h.update(x.as_bytes());
    h.update(y.as_bytes());
    format!("dm-{}", &h.finalize().to_hex()[..32])
}

/// Key for a 1-on-1 DM conversation.
pub fn dm_key(me: &Identity, peer: &SignedProfile) -> Zeroizing<[u8; 32]> {
    dm_conversation_key(me, &peer.profile.pubkey, &peer.profile.x25519)
}

/// Group DM key distribution: the creator seals the random group key for each member
/// with the pairwise DM key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupDmInvite {
    pub group_id: String,
    pub name: String,
    pub members: Vec<PublicId>,
    pub to: PublicId,
    /// Base64 of the group key sealed with the pairwise DM key.
    pub sealed_key: String,
    pub created_at: i64,
}

/// Create a new group DM key and one signed invite per member.
pub fn create_group_dm(
    me: &Identity,
    name: &str,
    members: &[SignedProfile],
    now: i64,
) -> (String, Zeroizing<[u8; 32]>, Vec<Signed<GroupDmInvite>>) {
    let group_id = format!("gdm-{}", hex::encode(random_array::<16>()));
    let key = Zeroizing::new(random_array::<32>());
    let mut ids: Vec<PublicId> = members.iter().map(|m| m.profile.pubkey).collect();
    ids.push(me.public_id());
    ids.sort();
    ids.dedup();
    let invites = members
        .iter()
        .map(|m| {
            let pair = dm_key(me, m);
            let sealed = core_identity::crypto::seal(&pair, key.as_ref(), group_id.as_bytes());
            Signed::sign(
                me,
                GROUP_DM_DOMAIN,
                &GroupDmInvite {
                    group_id: group_id.clone(),
                    name: name.to_string(),
                    members: ids.clone(),
                    to: m.profile.pubkey,
                    sealed_key: data_encoding::BASE64.encode(&sealed),
                    created_at: now,
                },
            )
        })
        .collect();
    (group_id, key, invites)
}

/// Open a group DM invite addressed to us, returning `(invite, group_key)`.
pub fn open_group_dm(
    me: &Identity,
    sender: &SignedProfile,
    inv: &Signed<GroupDmInvite>,
) -> Result<(GroupDmInvite, Zeroizing<[u8; 32]>), SocialError> {
    let body = inv.verify(GROUP_DM_DOMAIN).map_err(|_| SocialError::BadSignature)?;
    if body.to != me.public_id() || inv.signer != sender.profile.pubkey {
        return Err(SocialError::WrongRecipient);
    }
    let pair = dm_key(me, sender);
    let raw = data_encoding::BASE64.decode(body.sealed_key.as_bytes()).map_err(|_| SocialError::BadSignature)?;
    let key = core_identity::crypto::open(&pair, &raw, body.group_id.as_bytes()).map_err(|_| SocialError::BadSignature)?;
    let arr: [u8; 32] = key.try_into().map_err(|_| SocialError::BadSignature)?;
    Ok((body, Zeroizing::new(arr)))
}

// ------------------------------------------------------------------ presence

/// A signed presence heartbeat. Never sent while Invisible.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceHeartbeat {
    pub status: PresenceStatus,
    pub custom_status: Option<String>,
    pub profile_revision: u64,
    pub at: i64,
    /// Channel id the user is currently typing in, if any.
    pub typing_in: Option<String>,
    /// Voice channel the user is connected to, if any.
    pub voice_channel: Option<String>,
}

pub type SignedHeartbeat = Signed<PresenceHeartbeat>;

/// Build a heartbeat, or `None` when the status must not broadcast (Invisible).
pub fn heartbeat(
    me: &Identity,
    status: PresenceStatus,
    custom_status: Option<String>,
    profile_revision: u64,
    now: i64,
    typing_in: Option<String>,
    voice_channel: Option<String>,
) -> Option<SignedHeartbeat> {
    if !status.broadcasts() {
        return None;
    }
    Some(Signed::sign(
        me,
        PRESENCE_DOMAIN,
        &PresenceHeartbeat { status, custom_status, profile_revision, at: now, typing_in, voice_channel },
    ))
}

/// Tracks the last heartbeat of every peer.
#[derive(Clone, Debug, Default)]
pub struct PresenceTracker {
    last: BTreeMap<PublicId, PresenceHeartbeat>,
}

impl PresenceTracker {
    /// Ingest a heartbeat. Returns false if invalid or stale.
    pub fn ingest(&mut self, hb: &SignedHeartbeat, now: i64) -> bool {
        let Ok(body) = hb.verify(PRESENCE_DOMAIN) else { return false };
        if body.at > now + 60_000 {
            return false; // clock skew guard
        }
        if self.last.get(&hb.signer).is_some_and(|p| p.at >= body.at) {
            return false;
        }
        self.last.insert(hb.signer, body);
        true
    }

    /// Mark a peer offline immediately (e.g. on graceful disconnect).
    pub fn forget(&mut self, who: &PublicId) {
        self.last.remove(who);
    }

    pub fn status_of(&self, who: &PublicId, now: i64) -> PresenceStatus {
        match self.last.get(who) {
            Some(hb) if now - hb.at <= PRESENCE_TIMEOUT_MS => hb.status.as_seen_by_others(),
            _ => PresenceStatus::Offline,
        }
    }

    pub fn heartbeat_of(&self, who: &PublicId) -> Option<&PresenceHeartbeat> {
        self.last.get(who)
    }

    pub fn is_typing(&self, who: &PublicId, channel: &str, now: i64) -> bool {
        self.last.get(who).is_some_and(|h| h.typing_in.as_deref() == Some(channel) && now - h.at < 8_000)
    }
}

/// Automatic Idle after inactivity.
#[derive(Clone, Debug)]
pub struct IdleDetector {
    pub timeout_ms: i64,
    last_activity: i64,
}

impl IdleDetector {
    pub fn new(timeout_ms: i64, now: i64) -> Self {
        Self { timeout_ms, last_activity: now }
    }
    pub fn activity(&mut self, now: i64) {
        self.last_activity = now;
    }
    /// The effective status given the user's chosen one.
    pub fn effective(&self, chosen: PresenceStatus, now: i64) -> PresenceStatus {
        if chosen == PresenceStatus::Online && now - self.last_activity >= self.timeout_ms { PresenceStatus::Idle } else { chosen }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &Identity, name: &str) -> SignedProfile {
        SignedProfile::new(id, &name.to_lowercase().parse().unwrap(), name, 1).unwrap()
    }

    #[test]
    fn friend_request_flow() {
        let a = Identity::generate();
        let b = Identity::generate();
        let (pa, pb) = (profile(&a, "Alice"), profile(&b, "Bob"));
        let mut book_a = FriendBook::default();
        let mut book_b = FriendBook::default();
        let req = book_a.send_request(&a, &pa, &pb, 10).unwrap();
        assert_eq!(book_b.receive(&b.public_id(), &req).unwrap(), Some(Relationship::IncomingRequest));
        let acc = book_b.accept(&b, &pb, &a.public_id(), 20).unwrap();
        assert_eq!(book_a.receive(&a.public_id(), &acc).unwrap(), Some(Relationship::Friend));
        assert_eq!(book_a.with(Relationship::Friend).count(), 1);
        assert_eq!(book_b.with(Relationship::Friend).count(), 1);
        let c = Identity::generate();
        assert_eq!(book_b.receive(&c.public_id(), &req).unwrap_err(), SocialError::WrongRecipient);
        let rm = book_a.remove(&a, &pa, &b.public_id(), 30).unwrap();
        assert_eq!(book_b.receive(&b.public_id(), &rm).unwrap(), None);
        assert!(book_b.entries.is_empty());
    }

    #[test]
    fn blocked_users_cannot_request() {
        let a = Identity::generate();
        let b = Identity::generate();
        let (pa, pb) = (profile(&a, "Alice"), profile(&b, "Bob"));
        let mut book_b = FriendBook::default();
        book_b.block(&pa, 1);
        let req = FriendBook::default().send_request(&a, &pa, &pb, 2).unwrap();
        assert_eq!(book_b.receive(&b.public_id(), &req).unwrap_err(), SocialError::Blocked);
    }

    #[test]
    fn dm_ids_and_group_keys() {
        let a = Identity::generate();
        let b = Identity::generate();
        assert_eq!(dm_id(&a.public_id(), &b.public_id()), dm_id(&b.public_id(), &a.public_id()));
        let (pa, pb) = (profile(&a, "Alice"), profile(&b, "Bob"));
        let (_gid, key, invites) = create_group_dm(&a, "squad", std::slice::from_ref(&pb), 1);
        let (inv, k) = open_group_dm(&b, &pa, &invites[0]).unwrap();
        assert_eq!(*k, *key);
        assert_eq!(inv.members.len(), 2);
    }

    #[test]
    fn presence_rules() {
        let a = Identity::generate();
        assert!(heartbeat(&a, PresenceStatus::Invisible, None, 1, 0, None, None).is_none());
        let mut t = PresenceTracker::default();
        let hb = heartbeat(&a, PresenceStatus::DoNotDisturb, None, 1, 1000, None, None).unwrap();
        assert!(t.ingest(&hb, 1000));
        assert!(!t.ingest(&hb, 1000), "replay rejected");
        assert_eq!(t.status_of(&a.public_id(), 2000), PresenceStatus::DoNotDisturb);
        assert_eq!(t.status_of(&a.public_id(), 1000 + PRESENCE_TIMEOUT_MS + 1), PresenceStatus::Offline);
        let mut idle = IdleDetector::new(DEFAULT_AUTO_IDLE_MS, 0);
        assert_eq!(idle.effective(PresenceStatus::Online, DEFAULT_AUTO_IDLE_MS), PresenceStatus::Idle);
        assert_eq!(idle.effective(PresenceStatus::DoNotDisturb, DEFAULT_AUTO_IDLE_MS), PresenceStatus::DoNotDisturb);
        idle.activity(DEFAULT_AUTO_IDLE_MS);
        assert_eq!(idle.effective(PresenceStatus::Online, DEFAULT_AUTO_IDLE_MS + 10), PresenceStatus::Online);
    }
}
