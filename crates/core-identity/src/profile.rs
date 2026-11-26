//! Signed, revisioned public profiles and presence status.

use serde::{Deserialize, Serialize};

use crate::identity::{Identity, IdentityError, PublicId, Username, validate_display_name};

/// Discord-style presence statuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum PresenceStatus {
    #[default]
    Online,
    Idle,
    DoNotDisturb,
    /// Appears offline to everyone; no heartbeats or typing indicators are sent.
    Invisible,
    /// Remote-only state: the peer has not sent a heartbeat recently.
    Offline,
}

impl PresenceStatus {
    /// Status color as `0xRRGGBB`.
    pub fn color(self) -> u32 {
        match self {
            PresenceStatus::Online => 0x23A55A,
            PresenceStatus::Idle => 0xF0B232,
            PresenceStatus::DoNotDisturb => 0xF23F43,
            PresenceStatus::Invisible | PresenceStatus::Offline => 0x80848E,
        }
    }

    /// Whether outgoing presence heartbeats and typing indicators should be sent.
    pub fn broadcasts(self) -> bool {
        !matches!(self, PresenceStatus::Invisible | PresenceStatus::Offline)
    }

    /// The status other peers should see.
    pub fn as_seen_by_others(self) -> PresenceStatus {
        match self {
            PresenceStatus::Invisible => PresenceStatus::Offline,
            s => s,
        }
    }

    /// Statuses a user can select in the picker.
    pub const SELECTABLE: [PresenceStatus; 4] =
        [PresenceStatus::Online, PresenceStatus::Idle, PresenceStatus::DoNotDisturb, PresenceStatus::Invisible];
}

/// Maximum size of a serialized signed profile (it must fit a BEP-44 DHT record).
pub const MAX_PROFILE_BYTES: usize = 900;

/// The public, unencrypted user profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub pubkey: PublicId,
    /// X25519 public key for DM key agreement.
    pub x25519: [u8; 32],
    /// Unique handle friends use to add you (`@name`).
    pub username: Username,
    /// Free-form name everyone sees.
    pub display_name: String,
    /// Public 128×128 WebP avatar URL, if any.
    pub avatar_url: Option<String>,
    /// Public profile banner URL, if any.
    #[serde(default)]
    pub banner_url: Option<String>,
    /// Profile accent color `0xRRGGBB` (banner fallback, popout theme).
    #[serde(default)]
    pub accent_color: Option<u32>,
    #[serde(default)]
    pub pronouns: Option<String>,
    pub custom_status: Option<String>,
    pub bio: Option<String>,
    /// Monotonic counter; peers keep only the highest revision.
    pub revision: u64,
    /// Unix milliseconds.
    pub updated_at: i64,
}

impl Profile {
    fn signing_bytes(&self) -> Vec<u8> {
        let mut out = b"rustmesh-profile-v2\0".to_vec();
        out.extend_from_slice(&serde_json::to_vec(self).expect("profile serializes"));
        out
    }

    fn check_fields(&self) -> Result<(), IdentityError> {
        validate_display_name(&self.display_name)?;
        let limit = |v: &Option<String>, max: usize, what: &'static str| match v {
            Some(s) if s.chars().count() > max => Err(IdentityError::InvalidNickname(what)),
            _ => Ok(()),
        };
        limit(&self.custom_status, 128, "custom status longer than 128 characters")?;
        limit(&self.bio, 190, "bio longer than 190 characters")?;
        limit(&self.pronouns, 32, "pronouns longer than 32 characters")?;
        limit(&self.avatar_url, 200, "avatar URL too long")?;
        limit(&self.banner_url, 200, "banner URL too long")?;
        Ok(())
    }
}

/// A profile together with the owner's Ed25519 signature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedProfile {
    pub profile: Profile,
    #[serde(with = "crate::serde_bytes64")]
    pub signature: [u8; 64],
}

impl SignedProfile {
    /// Create revision 1 of a profile.
    pub fn new(identity: &Identity, username: &Username, display_name: &str, now_ms: i64) -> Result<Self, IdentityError> {
        let profile = Profile {
            pubkey: identity.public_id(),
            x25519: identity.x25519_public(),
            username: username.clone(),
            display_name: display_name.to_string(),
            avatar_url: None,
            banner_url: None,
            accent_color: None,
            pronouns: None,
            custom_status: None,
            bio: None,
            revision: 1,
            updated_at: now_ms,
        };
        profile.check_fields()?;
        Ok(Self::sign(identity, profile))
    }

    fn sign(identity: &Identity, profile: Profile) -> Self {
        let signature = identity.sign(&profile.signing_bytes());
        SignedProfile { profile, signature }
    }

    /// Compact binary size (as published to the DHT).
    pub fn encoded_len(&self) -> usize {
        postcard::to_stdvec(self).map(|v| v.len()).unwrap_or(usize::MAX)
    }

    /// Apply an edit, bumping the revision and re-signing.
    pub fn update(&self, identity: &Identity, now_ms: i64, edit: impl FnOnce(&mut Profile)) -> Result<Self, IdentityError> {
        let mut p = self.profile.clone();
        edit(&mut p);
        p.pubkey = identity.public_id();
        p.x25519 = identity.x25519_public();
        p.revision = self.profile.revision + 1;
        p.updated_at = now_ms.max(self.profile.updated_at);
        p.check_fields()?;
        let signed = Self::sign(identity, p);
        if signed.encoded_len() > MAX_PROFILE_BYTES {
            return Err(IdentityError::InvalidNickname("profile is too long; shorten your bio or status"));
        }
        Ok(signed)
    }

    /// Verify the signature and field rules.
    pub fn verify(&self) -> Result<(), IdentityError> {
        self.profile.check_fields()?;
        self.profile.pubkey.verify(&self.profile.signing_bytes(), &self.signature)
    }

    /// Returns true if `other` is a valid, strictly newer revision of the same identity.
    pub fn is_superseded_by(&self, other: &SignedProfile) -> bool {
        other.profile.pubkey == self.profile.pubkey && other.profile.revision > self.profile.revision && other.verify().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uname(s: &str) -> Username {
        s.parse().unwrap()
    }

    #[test]
    fn rename_bumps_revision_and_keeps_username() {
        let id = Identity::generate();
        let p1 = SignedProfile::new(&id, &uname("ada"), "Ada", 1).unwrap();
        p1.verify().unwrap();
        let p2 = p1
            .update(&id, 2, |p| {
                p.display_name = "Jace".into();
                p.pronouns = Some("he/him".into());
                p.accent_color = Some(0xD97757);
            })
            .unwrap();
        p2.verify().unwrap();
        assert_eq!(p2.profile.username.as_str(), "ada");
        assert_eq!(p2.profile.revision, 2);
        assert!(p1.is_superseded_by(&p2));
        assert!(!p2.is_superseded_by(&p1));
    }

    #[test]
    fn forged_or_oversized_profile_fails() {
        let id = Identity::generate();
        let mut p = SignedProfile::new(&id, &uname("ada"), "Ada", 1).unwrap();
        p.profile.display_name = "Mallory".into();
        assert!(p.verify().is_err());
        let q = SignedProfile::new(&id, &uname("ada"), "Ada", 1).unwrap();
        let huge = "🦀".repeat(190);
        assert!(
            q.update(&id, 2, |p| {
                p.bio = Some(huge.clone());
                p.custom_status = Some("🦀".repeat(120))
            })
            .is_err()
        );
        assert!(q.update(&id, 2, |p| p.bio = Some("Rust enjoyer. P2P everything.".into())).is_ok());
    }

    #[test]
    fn invisible_appears_offline() {
        assert_eq!(PresenceStatus::Invisible.as_seen_by_others(), PresenceStatus::Offline);
        assert!(!PresenceStatus::Invisible.broadcasts());
        assert!(PresenceStatus::DoNotDisturb.broadcasts());
        assert_eq!(PresenceStatus::Online.color(), 0x23A55A);
    }
}
