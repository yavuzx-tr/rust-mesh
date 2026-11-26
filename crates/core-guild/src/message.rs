//! Chat messages, edits and cryptographic deletion tombstones.

use core_identity::crypto::{derive_key32, open, seal};
use core_identity::{Identity, PublicId, Signed};
use serde::{Deserialize, Serialize};
use storage_vault::AttachmentMeta;

use crate::guild::{GUILD_OP_DOMAIN, GuildOpKind, GuildState, RoleGrantCertificate};
use crate::permissions::Permissions;

/// Signature domain for message envelopes.
pub const MESSAGE_DOMAIN: &str = "message-v1";
/// Signature domain for deletion tombstones.
pub const TOMBSTONE_DOMAIN: &str = "tombstone-v1";
/// Maximum message length in characters.
pub const MAX_MESSAGE_CHARS: usize = 4000;

/// The decrypted content of a message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct MessageBody {
    pub text: String,
    #[serde(default)]
    pub attachments: Vec<AttachmentMeta>,
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub mentions: Vec<PublicId>,
    #[serde(default)]
    pub mention_everyone: bool,
}

impl MessageBody {
    pub fn text(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Default::default() }
    }

    /// Whether this body mentions `who` (directly or via `@everyone`).
    pub fn mentions_user(&self, who: &PublicId) -> bool {
        self.mention_everyone || self.mentions.contains(who)
    }
}

/// How the body is encrypted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "ct", rename_all = "snake_case")]
pub enum SealedBody {
    /// XChaCha20-Poly1305 with a key derived from the guild secret and the channel id.
    GuildKey(String),
    /// OpenMLS (RFC 9420) application message for a hidden channel.
    Mls(String),
    /// XChaCha20-Poly1305 with the X25519-derived DM key.
    Direct(String),
}

/// The signed envelope stored in the channel CRDT.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageEnvelope {
    pub id: String,
    /// Channel id or DM conversation id.
    pub scope: String,
    pub guild_id: Option<String>,
    pub author: PublicId,
    pub created_at: i64,
    pub edited_at: Option<i64>,
    pub revision: u32,
    pub body: SealedBody,
}

pub type SignedEnvelope = Signed<MessageEnvelope>;

/// What is stored in a CRDT bucket for each message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredMessage {
    /// Mirrors the envelope so the CRDT merge can compare revisions cheaply.
    pub edited_at: i64,
    pub signed: SignedEnvelope,
}

impl StoredMessage {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("serializable")
    }
    pub fn from_json(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok()
    }
}

/// Errors in message handling.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MessageError {
    #[error("invalid signature")]
    BadSignature,
    #[error("message is empty")]
    Empty,
    #[error("message is longer than {MAX_MESSAGE_CHARS} characters")]
    TooLong,
    #[error("only the author can edit a message")]
    NotAuthor,
    #[error("not authorized to delete this message")]
    NotAuthorized,
    #[error("decryption failed")]
    Decrypt,
    #[error("wrong encryption mode for this decryptor")]
    WrongMode,
}

/// Channel message key derived from the guild secret.
pub fn channel_key(guild_secret: &[u8; 32], channel_id: &str) -> zeroize::Zeroizing<[u8; 32]> {
    derive_key32(b"rustmesh channel key v1", guild_secret, channel_id.as_bytes())
}

fn aad(id: &str, scope: &str) -> Vec<u8> {
    format!("rustmesh-msg|{id}|{scope}").into_bytes()
}

fn validate_body(body: &MessageBody) -> Result<(), MessageError> {
    if body.text.trim().is_empty() && body.attachments.is_empty() {
        return Err(MessageError::Empty);
    }
    if body.text.chars().count() > MAX_MESSAGE_CHARS {
        return Err(MessageError::TooLong);
    }
    Ok(())
}

/// Symmetric seal of a body for `GuildKey`/`Direct` modes.
pub fn seal_body(key: &[u8; 32], id: &str, scope: &str, body: &MessageBody) -> String {
    let plain = serde_json::to_vec(body).expect("serializable");
    data_encoding::BASE64.encode(&seal(key, &plain, &aad(id, scope)))
}

/// Symmetric open of a `GuildKey`/`Direct` body.
pub fn open_body(key: &[u8; 32], env: &MessageEnvelope) -> Result<MessageBody, MessageError> {
    let ct = match &env.body {
        SealedBody::GuildKey(c) | SealedBody::Direct(c) => c,
        SealedBody::Mls(_) => return Err(MessageError::WrongMode),
    };
    let raw = data_encoding::BASE64.decode(ct.as_bytes()).map_err(|_| MessageError::Decrypt)?;
    let plain = open(key, &raw, &aad(&env.id, &env.scope)).map_err(|_| MessageError::Decrypt)?;
    serde_json::from_slice(&plain).map_err(|_| MessageError::Decrypt)
}

/// Build and sign a new message envelope. `seal_fn` encrypts the body given (id, scope).
pub fn compose(
    identity: &Identity,
    scope: &str,
    guild_id: Option<&str>,
    now: i64,
    body: &MessageBody,
    seal_fn: impl FnOnce(&str, &str, &MessageBody) -> SealedBody,
) -> Result<StoredMessage, MessageError> {
    validate_body(body)?;
    let id = crate::guild::new_id();
    let sealed = seal_fn(&id, scope, body);
    let env = MessageEnvelope {
        id,
        scope: scope.to_string(),
        guild_id: guild_id.map(str::to_string),
        author: identity.public_id(),
        created_at: now,
        edited_at: None,
        revision: 0,
        body: sealed,
    };
    Ok(StoredMessage { edited_at: 0, signed: Signed::sign(identity, MESSAGE_DOMAIN, &env) })
}

/// Produce a signed edit of an existing message. Only the original author may edit.
pub fn edit(
    identity: &Identity,
    original: &StoredMessage,
    now: i64,
    new_body: &MessageBody,
    seal_fn: impl FnOnce(&str, &str, &MessageBody) -> SealedBody,
) -> Result<StoredMessage, MessageError> {
    validate_body(new_body)?;
    let old = original.signed.verify(MESSAGE_DOMAIN).map_err(|_| MessageError::BadSignature)?;
    if old.author != identity.public_id() {
        return Err(MessageError::NotAuthor);
    }
    let edited_at = now.max(old.edited_at.unwrap_or(old.created_at) + 1);
    let env =
        MessageEnvelope { edited_at: Some(edited_at), revision: old.revision + 1, body: seal_fn(&old.id, &old.scope, new_body), ..old };
    Ok(StoredMessage { edited_at, signed: Signed::sign(identity, MESSAGE_DOMAIN, &env) })
}

/// Verify a stored message: valid signature, signer is the author, ids consistent.
pub fn verify_stored(stored: &StoredMessage, expected_id: Option<&str>) -> Result<MessageEnvelope, MessageError> {
    let env = stored.signed.verify(MESSAGE_DOMAIN).map_err(|_| MessageError::BadSignature)?;
    if env.author != stored.signed.signer {
        return Err(MessageError::BadSignature);
    }
    if expected_id.is_some_and(|id| id != env.id) {
        return Err(MessageError::BadSignature);
    }
    if stored.edited_at != env.edited_at.unwrap_or(0) {
        return Err(MessageError::BadSignature);
    }
    Ok(env)
}

/// Verify that `newer` is a legitimate replacement of `older` (same id, same author, higher revision).
pub fn is_valid_edit(older: &MessageEnvelope, newer: &MessageEnvelope) -> bool {
    older.id == newer.id && older.author == newer.author && newer.revision > older.revision && older.scope == newer.scope
}

/// The signed body of a "delete for everyone" tombstone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteTombstone {
    pub message_id: String,
    pub scope: String,
    pub guild_id: Option<String>,
    pub deleted_at: i64,
}

/// A tombstone plus the optional role certificate proving moderator rights.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageDeleteTombstone {
    pub signed: Signed<DeleteTombstone>,
    pub role_cert: Option<RoleGrantCertificate>,
}

impl MessageDeleteTombstone {
    pub fn create(
        identity: &Identity,
        message_id: &str,
        scope: &str,
        guild_id: Option<&str>,
        now: i64,
        role_cert: Option<RoleGrantCertificate>,
    ) -> Self {
        let body =
            DeleteTombstone { message_id: message_id.into(), scope: scope.into(), guild_id: guild_id.map(str::to_string), deleted_at: now };
        Self { signed: Signed::sign(identity, TOMBSTONE_DOMAIN, &body), role_cert }
    }

    pub fn deleter(&self) -> PublicId {
        self.signed.signer
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("serializable")
    }

    pub fn from_json(s: &str) -> Option<Self> {
        serde_json::from_str(s).ok()
    }

    /// Authorize the deletion. Allowed if the deleter authored the message, or holds
    /// `MANAGE_MESSAGES` / `ADMINISTRATOR` in the guild — either already visible in the local
    /// guild state, or proven by an attached role certificate issued by someone with
    /// `MANAGE_ROLES` for a role carrying `MANAGE_MESSAGES`.
    pub fn verify(&self, original_author: Option<&PublicId>, guild: Option<&GuildState>) -> Result<DeleteTombstone, MessageError> {
        let body = self.signed.verify(TOMBSTONE_DOMAIN).map_err(|_| MessageError::BadSignature)?;
        let deleter = self.signed.signer;
        if original_author == Some(&deleter) {
            return Ok(body);
        }
        let Some(state) = guild else { return Err(MessageError::NotAuthorized) };
        if body.guild_id.as_deref() != Some(state.guild_id.as_str()) {
            return Err(MessageError::NotAuthorized);
        }
        if state.is_member(&deleter) && state.has_permission(&deleter, Permissions::MANAGE_MESSAGES) {
            return Ok(body);
        }
        if let Some(cert) = &self.role_cert {
            let op = cert.verify(GUILD_OP_DOMAIN).map_err(|_| MessageError::NotAuthorized)?;
            if let GuildOpKind::GrantRole { member, role_id } = &op.kind {
                let role_ok = state.roles.get(role_id).is_some_and(|r| r.permissions.allows(Permissions::MANAGE_MESSAGES));
                let issuer_ok = state.has_permission(&cert.signer, Permissions::MANAGE_ROLES);
                if *member == deleter && op.guild_id == state.guild_id && role_ok && issuer_ok {
                    return Ok(body);
                }
            }
        }
        Err(MessageError::NotAuthorized)
    }
}

/// Extract `@Nick` / `@everyone` mentions from text given a resolver of known nicknames.
pub fn parse_mentions(text: &str, resolve: impl Fn(&str) -> Option<PublicId>) -> (Vec<PublicId>, bool) {
    let mut mentions = Vec::new();
    let mut everyone = false;
    for word in text.split_whitespace() {
        if let Some(name) = word.strip_prefix('@') {
            let name = name.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '#' && c != '_');
            if name.eq_ignore_ascii_case("everyone") || name.eq_ignore_ascii_case("here") {
                everyone = true;
            } else if let Some(pk) = resolve(name)
                && !mentions.contains(&pk)
            {
                mentions.push(pk);
            }
        }
    }
    (mentions, everyone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guild::{GuildOpKind, GuildState, Role, genesis_ops, sign_op};

    fn guild_seal<'a>(key: &'a [u8; 32]) -> impl FnOnce(&str, &str, &MessageBody) -> SealedBody + 'a {
        move |id, scope, body| SealedBody::GuildKey(seal_body(key, id, scope, body))
    }

    #[test]
    fn compose_edit_verify() {
        let alice = Identity::generate();
        let key = [9u8; 32];
        let m = compose(&alice, "chan", Some("g"), 100, &MessageBody::text("hello"), guild_seal(&key)).unwrap();
        let env = verify_stored(&m, None).unwrap();
        assert_eq!(open_body(&key, &env).unwrap().text, "hello");
        let e = edit(&alice, &m, 200, &MessageBody::text("hello (fixed)"), guild_seal(&key)).unwrap();
        let env2 = verify_stored(&e, Some(&env.id)).unwrap();
        assert!(is_valid_edit(&env, &env2));
        assert_eq!(env2.edited_at, Some(200));
        assert_eq!(open_body(&key, &env2).unwrap().text, "hello (fixed)");
        let bob = Identity::generate();
        assert_eq!(edit(&bob, &m, 300, &MessageBody::text("x"), guild_seal(&key)).unwrap_err(), MessageError::NotAuthor);
        assert!(open_body(&[1u8; 32], &env).is_err());
    }

    #[test]
    fn tombstone_authorization() {
        let owner = Identity::generate();
        let alice = Identity::generate();
        let moderator = Identity::generate();
        let rando = Identity::generate();
        let (gid, mut ops) = genesis_ops(&owner, "G", 1);
        ops.push(sign_op(
            &owner,
            &gid,
            2,
            GuildOpKind::UpsertRole {
                role: Role {
                    id: "mod".into(),
                    name: "Mod".into(),
                    color: 0,
                    permissions: Permissions::MANAGE_MESSAGES,
                    hoist: true,
                    position: 3,
                },
            },
        ));
        ops.push(sign_op(&owner, &gid, 3, GuildOpKind::CreateInvite { invite_id: "i".into(), max_uses: None, expires_at: None }));
        for p in [&alice, &moderator, &rando] {
            ops.push(sign_op(p, &gid, 4, GuildOpKind::Join { invite_id: Some("i".into()) }));
        }
        let cert = sign_op(&owner, &gid, 5, GuildOpKind::GrantRole { member: moderator.public_id(), role_id: "mod".into() });
        let state_without_grant = GuildState::from_ops(&gid, &ops).unwrap();
        ops.push(cert.clone());
        let state = GuildState::from_ops(&gid, &ops).unwrap();
        let author = alice.public_id();

        let own = MessageDeleteTombstone::create(&alice, "m", "c", Some(&gid), 10, None);
        assert!(own.verify(Some(&author), None).is_ok());
        let by_mod = MessageDeleteTombstone::create(&moderator, "m", "c", Some(&gid), 10, None);
        assert!(by_mod.verify(Some(&author), Some(&state)).is_ok());
        assert!(by_mod.verify(Some(&author), Some(&state_without_grant)).is_err());
        let by_mod_cert = MessageDeleteTombstone::create(&moderator, "m", "c", Some(&gid), 10, Some(cert));
        assert!(by_mod_cert.verify(Some(&author), Some(&state_without_grant)).is_ok());
        let by_rando = MessageDeleteTombstone::create(&rando, "m", "c", Some(&gid), 10, None);
        assert_eq!(by_rando.verify(Some(&author), Some(&state)).unwrap_err(), MessageError::NotAuthorized);
    }

    #[test]
    fn mentions() {
        let a = Identity::generate();
        let pk = a.public_id();
        let (m, all) = parse_mentions("hey @Ada and @everyone!", |n| (n == "Ada").then_some(pk));
        assert_eq!(m, vec![pk]);
        assert!(all);
    }
}
