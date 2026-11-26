//! Generic signed records.
//!
//! The signature covers a domain tag plus the **exact JSON bytes transmitted**, so
//! verification never depends on re-serialization being byte-identical across versions.

use std::marker::PhantomData;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::identity::{Identity, IdentityError, PublicId};

/// A JSON payload of type `T` signed by `signer`.
#[derive(Serialize, Deserialize)]
#[serde(bound = "")]
pub struct Signed<T> {
    /// Domain-separation tag (e.g. `"guild-op"`), part of the signed bytes.
    pub domain: String,
    pub payload: String,
    pub signer: PublicId,
    #[serde(with = "crate::serde_bytes64")]
    pub signature: [u8; 64],
    #[serde(skip)]
    _t: PhantomData<fn() -> T>,
}

impl<T> Clone for Signed<T> {
    fn clone(&self) -> Self {
        Self { domain: self.domain.clone(), payload: self.payload.clone(), signer: self.signer, signature: self.signature, _t: PhantomData }
    }
}

impl<T> std::fmt::Debug for Signed<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signed").field("domain", &self.domain).field("signer", &self.signer).finish_non_exhaustive()
    }
}

impl<T> PartialEq for Signed<T> {
    fn eq(&self, other: &Self) -> bool {
        self.domain == other.domain && self.payload == other.payload && self.signer == other.signer && self.signature == other.signature
    }
}
impl<T> Eq for Signed<T> {}

fn signing_bytes(domain: &str, payload: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(domain.len() + payload.len() + 16);
    out.extend_from_slice(b"rustmesh-signed-v1\0");
    out.extend_from_slice(domain.as_bytes());
    out.push(0);
    out.extend_from_slice(payload.as_bytes());
    out
}

impl<T: Serialize + DeserializeOwned> Signed<T> {
    /// Serialize and sign `body`.
    pub fn sign(identity: &Identity, domain: &str, body: &T) -> Self {
        let payload = serde_json::to_string(body).expect("signed bodies are serializable");
        let signature = identity.sign(&signing_bytes(domain, &payload));
        Self { domain: domain.to_string(), payload, signer: identity.public_id(), signature, _t: PhantomData }
    }

    /// Verify the signature and the expected domain, then parse the body.
    pub fn verify(&self, expected_domain: &str) -> Result<T, IdentityError> {
        if self.domain != expected_domain {
            return Err(IdentityError::InvalidSignature);
        }
        self.signer.verify(&signing_bytes(&self.domain, &self.payload), &self.signature)?;
        serde_json::from_str(&self.payload).map_err(|_| IdentityError::InvalidSignature)
    }

    /// Parse the body **without** verifying. Only for data already verified on ingest.
    pub fn body_unverified(&self) -> Option<T> {
        serde_json::from_str(&self.payload).ok()
    }

    /// Stable content id: BLAKE3 over domain, payload and signer.
    pub fn content_id(&self) -> String {
        let mut h = blake3::Hasher::new();
        h.update(&signing_bytes(&self.domain, &self.payload));
        h.update(self.signer.as_bytes());
        h.finalize().to_hex()[..32].to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Body {
        a: u32,
    }

    #[test]
    fn sign_verify_and_domain_separation() {
        let id = Identity::generate();
        let s = Signed::sign(&id, "test", &Body { a: 7 });
        assert_eq!(s.verify("test").unwrap(), Body { a: 7 });
        assert!(s.verify("other").is_err());
        let json = serde_json::to_string(&s).unwrap();
        let back: Signed<Body> = serde_json::from_str(&json).unwrap();
        assert_eq!(back.verify("test").unwrap(), Body { a: 7 });
        let mut forged = back.clone();
        forged.payload = r#"{"a":8}"#.into();
        assert!(forged.verify("test").is_err());
    }
}
