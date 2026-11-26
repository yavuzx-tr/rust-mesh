//! OpenMLS (RFC 9420) group encryption for role-gated hidden channels.
//!
//! Each hidden channel is one MLS group whose id is the channel id. The guild owner's
//! device (the *committer*) is the single writer of commits for the group, which gives
//! MLS the total ordering of handshake messages it requires without a server. Adding a
//! member produces a Commit (for existing members) and a Welcome (for the newcomer);
//! removing a member produces a Commit that advances the epoch, after which the removed
//! member can no longer decrypt anything.
//!
//! Application messages can be decrypted exactly once (forward secrecy deletes the
//! per-generation secret), so callers cache plaintext in the encrypted local database.

use std::collections::BTreeMap;

use core_identity::{Identity, PublicId};
use openmls::prelude::tls_codec::{Deserialize as TlsDeserialize, Serialize as TlsSerialize};
use openmls::prelude::*;
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::OpenMlsRustCrypto;
use serde::{Deserialize, Serialize};

/// Ciphersuite: X25519 + ChaCha20-Poly1305 + SHA-256 + Ed25519.
pub const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_128_DHKEMX25519_CHACHA20POLY1305_SHA256_Ed25519;

/// Errors from the MLS engine.
#[derive(Debug, thiserror::Error)]
pub enum MlsError {
    #[error("MLS error: {0}")]
    Protocol(String),
    #[error("not a member of MLS group {0}")]
    NoGroup(String),
    #[error("member not found in group")]
    UnknownMember,
    #[error("malformed MLS message")]
    Malformed,
    #[error("state persistence error: {0}")]
    State(String),
}

fn perr(e: impl std::fmt::Debug) -> MlsError {
    MlsError::Protocol(format!("{e:?}"))
}

/// Result of processing an incoming MLS message.
#[derive(Debug, PartialEq, Eq)]
pub enum MlsEvent {
    /// Decrypted application payload.
    Application(Vec<u8>),
    /// A commit was merged; the epoch advanced.
    EpochAdvanced { epoch: u64 },
    /// We were removed from the group; local group state was deleted.
    Removed,
    /// Proposals or other handshake traffic that needs no action.
    Other,
}

#[derive(Serialize, Deserialize)]
struct PersistedState {
    /// The signature key pair itself lives in `storage`; it is looked up by public key.
    signer_public: Vec<u8>,
    storage: Vec<(Vec<u8>, Vec<u8>)>,
    groups: Vec<String>,
}

/// Per-device MLS state: crypto provider + storage, signature key and loaded groups.
pub struct MlsEngine {
    provider: OpenMlsRustCrypto,
    signer: SignatureKeyPair,
    credential: CredentialWithKey,
    groups: BTreeMap<String, MlsGroup>,
}

fn create_config() -> MlsGroupCreateConfig {
    MlsGroupCreateConfig::builder()
        .ciphersuite(CIPHERSUITE)
        .use_ratchet_tree_extension(true)
        .max_past_epochs(3)
        .sender_ratchet_configuration(SenderRatchetConfiguration::new(64, 1000))
        .build()
}

fn join_config() -> MlsGroupJoinConfig {
    MlsGroupJoinConfig::builder()
        .use_ratchet_tree_extension(true)
        .max_past_epochs(3)
        .sender_ratchet_configuration(SenderRatchetConfiguration::new(64, 1000))
        .build()
}

impl MlsEngine {
    /// Create a fresh engine for this identity. The MLS credential carries the Ed25519
    /// identity public key so group members map leaves to RustMesh users.
    pub fn new(identity: &Identity) -> Result<Self, MlsError> {
        let provider = OpenMlsRustCrypto::default();
        let signer = SignatureKeyPair::new(CIPHERSUITE.signature_algorithm()).map_err(perr)?;
        signer.store(provider.storage()).map_err(perr)?;
        Ok(Self::assemble(identity, provider, signer))
    }

    fn assemble(identity: &Identity, provider: OpenMlsRustCrypto, signer: SignatureKeyPair) -> Self {
        let credential = CredentialWithKey {
            credential: BasicCredential::new(identity.public_id().as_bytes().to_vec()).into(),
            signature_key: signer.public().into(),
        };
        Self { provider, signer, credential, groups: BTreeMap::new() }
    }

    /// Serialize all MLS state (to be stored inside the SQLCipher database).
    pub fn export_state(&self) -> Result<Vec<u8>, MlsError> {
        let values = self.provider.storage().values.read().map_err(|e| MlsError::State(e.to_string()))?;
        let state = PersistedState {
            signer_public: self.signer.public().to_vec(),
            storage: values.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            groups: self.groups.keys().cloned().collect(),
        };
        serde_json::to_vec(&state).map_err(|e| MlsError::State(e.to_string()))
    }

    /// Restore an engine from [`Self::export_state`] output.
    pub fn restore(identity: &Identity, bytes: &[u8]) -> Result<Self, MlsError> {
        let state: PersistedState = serde_json::from_slice(bytes).map_err(|e| MlsError::State(e.to_string()))?;
        let provider = OpenMlsRustCrypto::default();
        {
            let mut values = provider.storage().values.write().map_err(|e| MlsError::State(e.to_string()))?;
            values.extend(state.storage);
        }
        let signer = SignatureKeyPair::read(provider.storage(), &state.signer_public, CIPHERSUITE.signature_algorithm())
            .ok_or_else(|| MlsError::State("signature key missing from MLS storage".into()))?;
        let mut engine = Self::assemble(identity, provider, signer);
        for gid in state.groups {
            if let Some(g) = MlsGroup::load(engine.provider.storage(), &GroupId::from_slice(gid.as_bytes())).map_err(perr)? {
                engine.groups.insert(gid, g);
            }
        }
        Ok(engine)
    }

    /// A fresh serialized KeyPackage that a committer can use to add us to a group.
    pub fn key_package(&self) -> Result<Vec<u8>, MlsError> {
        let bundle = KeyPackage::builder().build(CIPHERSUITE, &self.provider, &self.signer, self.credential.clone()).map_err(perr)?;
        bundle.key_package().tls_serialize_detached().map_err(perr)
    }

    pub fn has_group(&self, channel_id: &str) -> bool {
        self.groups.contains_key(channel_id)
    }

    pub fn epoch(&self, channel_id: &str) -> Option<u64> {
        self.groups.get(channel_id).map(|g| g.epoch().as_u64())
    }

    /// RustMesh identities of the current group members.
    pub fn members(&self, channel_id: &str) -> Vec<PublicId> {
        let Some(g) = self.groups.get(channel_id) else { return vec![] };
        g.members().filter_map(|m| member_identity(&m)).collect()
    }

    /// Create a new group for a hidden channel (committer only).
    pub fn create_group(&mut self, channel_id: &str) -> Result<(), MlsError> {
        let group = MlsGroup::new_with_group_id(
            &self.provider,
            &self.signer,
            &create_config(),
            GroupId::from_slice(channel_id.as_bytes()),
            self.credential.clone(),
        )
        .map_err(perr)?;
        self.groups.insert(channel_id.to_string(), group);
        Ok(())
    }

    /// Add a member given their serialized KeyPackage. Returns `(commit, welcome)`.
    /// The commit must be delivered to existing members, the welcome to the newcomer.
    pub fn add_member(&mut self, channel_id: &str, key_package: &[u8]) -> Result<(Vec<u8>, Vec<u8>), MlsError> {
        let kp_in = KeyPackageIn::tls_deserialize(&mut &key_package[..]).map_err(|_| MlsError::Malformed)?;
        let kp = kp_in.validate(self.provider.crypto(), ProtocolVersion::Mls10).map_err(perr)?;
        let group = self.groups.get_mut(channel_id).ok_or_else(|| MlsError::NoGroup(channel_id.into()))?;
        let (commit, welcome, _info) = group.add_members(&self.provider, &self.signer, core::slice::from_ref(&kp)).map_err(perr)?;
        group.merge_pending_commit(&self.provider).map_err(perr)?;
        Ok((commit.tls_serialize_detached().map_err(perr)?, welcome.tls_serialize_detached().map_err(perr)?))
    }

    /// Remove a member (by RustMesh identity). Returns the commit for remaining members.
    /// The epoch advances immediately: the removed member cannot decrypt new messages.
    pub fn remove_member(&mut self, channel_id: &str, member: &PublicId) -> Result<Vec<u8>, MlsError> {
        let group = self.groups.get_mut(channel_id).ok_or_else(|| MlsError::NoGroup(channel_id.into()))?;
        let leaf = group.members().find(|m| member_identity(m).as_ref() == Some(member)).map(|m| m.index).ok_or(MlsError::UnknownMember)?;
        let (commit, _welcome, _info) = group.remove_members(&self.provider, &self.signer, &[leaf]).map_err(perr)?;
        group.merge_pending_commit(&self.provider).map_err(perr)?;
        commit.tls_serialize_detached().map_err(perr)
    }

    /// Join a group from a Welcome message.
    pub fn join_from_welcome(&mut self, welcome: &[u8]) -> Result<String, MlsError> {
        let msg = MlsMessageIn::tls_deserialize(&mut &welcome[..]).map_err(|_| MlsError::Malformed)?;
        let MlsMessageBodyIn::Welcome(w) = msg.extract() else { return Err(MlsError::Malformed) };
        let staged = StagedWelcome::new_from_welcome(&self.provider, &join_config(), w, None).map_err(perr)?;
        let group = staged.into_group(&self.provider).map_err(perr)?;
        let id = String::from_utf8(group.group_id().as_slice().to_vec()).map_err(|_| MlsError::Malformed)?;
        self.groups.insert(id.clone(), group);
        Ok(id)
    }

    /// Encrypt an application message for the group.
    pub fn encrypt(&mut self, channel_id: &str, plaintext: &[u8]) -> Result<Vec<u8>, MlsError> {
        let group = self.groups.get_mut(channel_id).ok_or_else(|| MlsError::NoGroup(channel_id.into()))?;
        let out = group.create_message(&self.provider, &self.signer, plaintext).map_err(perr)?;
        out.tls_serialize_detached().map_err(perr)
    }

    /// Process an incoming MLS message (application or commit).
    pub fn process(&mut self, channel_id: &str, bytes: &[u8]) -> Result<MlsEvent, MlsError> {
        let group = self.groups.get_mut(channel_id).ok_or_else(|| MlsError::NoGroup(channel_id.into()))?;
        let msg = MlsMessageIn::tls_deserialize(&mut &bytes[..]).map_err(|_| MlsError::Malformed)?;
        let protocol = msg.try_into_protocol_message().map_err(|_| MlsError::Malformed)?;
        let processed = group.process_message(&self.provider, protocol).map_err(perr)?;
        match processed.into_content() {
            ProcessedMessageContent::ApplicationMessage(app) => Ok(MlsEvent::Application(app.into_bytes())),
            ProcessedMessageContent::StagedCommitMessage(staged) => {
                let removed = staged.self_removed();
                group.merge_staged_commit(&self.provider, *staged).map_err(perr)?;
                if removed {
                    let mut g = self.groups.remove(channel_id).expect("group exists");
                    let _ = g.delete(self.provider.storage());
                    Ok(MlsEvent::Removed)
                } else {
                    Ok(MlsEvent::EpochAdvanced { epoch: group.epoch().as_u64() })
                }
            }
            _ => Ok(MlsEvent::Other),
        }
    }
}

fn member_identity(m: &Member) -> Option<PublicId> {
    let basic = BasicCredential::try_from(m.credential.clone()).ok()?;
    let bytes: [u8; 32] = basic.identity().try_into().ok()?;
    PublicId::from_bytes(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_channel_lifecycle_with_removal() {
        let owner = Identity::generate();
        let bob = Identity::generate();
        let carol = Identity::generate();
        let mut o = MlsEngine::new(&owner).unwrap();
        let mut b = MlsEngine::new(&bob).unwrap();
        let mut c = MlsEngine::new(&carol).unwrap();

        o.create_group("secret").unwrap();
        let (_commit, welcome) = o.add_member("secret", &b.key_package().unwrap()).unwrap();
        assert_eq!(b.join_from_welcome(&welcome).unwrap(), "secret");
        let (commit2, welcome2) = o.add_member("secret", &c.key_package().unwrap()).unwrap();
        assert!(matches!(b.process("secret", &commit2).unwrap(), MlsEvent::EpochAdvanced { .. }));
        c.join_from_welcome(&welcome2).unwrap();
        assert_eq!(o.members("secret").len(), 3);

        let ct = o.encrypt("secret", b"mods only").unwrap();
        assert_eq!(b.process("secret", &ct).unwrap(), MlsEvent::Application(b"mods only".to_vec()));
        assert_eq!(c.process("secret", &ct).unwrap(), MlsEvent::Application(b"mods only".to_vec()));

        // Persist and restore Bob mid-conversation.
        let saved = b.export_state().unwrap();
        let mut b = MlsEngine::restore(&bob, &saved).unwrap();
        assert!(b.has_group("secret"));

        // Remove Carol: epoch rotates, Carol is locked out.
        let rm = o.remove_member("secret", &carol.public_id()).unwrap();
        assert!(matches!(b.process("secret", &rm).unwrap(), MlsEvent::EpochAdvanced { .. }));
        assert_eq!(c.process("secret", &rm).unwrap(), MlsEvent::Removed);
        let ct2 = o.encrypt("secret", b"after rotation").unwrap();
        assert_eq!(b.process("secret", &ct2).unwrap(), MlsEvent::Application(b"after rotation".to_vec()));
        assert!(c.process("secret", &ct2).is_err(), "removed member must not decrypt");
        assert!(!c.has_group("secret"));
    }
}
