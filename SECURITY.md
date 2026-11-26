# Security Policy

## ⚠️ Irreversible ownership

RustMesh has **no accounts, no email, no phone number and no password reset**. Your 12-word
recovery phrase is your identity and the ownership key of every guild you create.

* If someone obtains your phrase, they **are** you.
* If you lose your phrase **and** forget your vault password, your identity and every guild you
  own are **permanently unrecoverable**. Nobody, including the developers, can help.

Write the phrase down on paper and keep it offline.

## Threat model

| Adversary | Protection |
|---|---|
| Network observer / ISP | All traffic is QUIC (TLS 1.3), authenticated by the peers' Ed25519 keys. Frames are padded to fixed size buckets. |
| Relay operators | Relays only forward end-to-end encrypted QUIC packets. |
| File hosts (Catbox, 0x0.st, x0.at, Litterbox, Bashupload) | They store opaque `blob.bin` ciphertext; filenames, types and keys travel only inside E2EE messages. Avatars and guild icons are deliberately public. |
| DHT participants | See only slot keys and encrypted pointers/manifests. Invite slots require knowing the code; enumerating 40-bit codes is slowed by Argon2id. |
| Device theft | Keys are sealed with Argon2id (64 MiB, 3 passes) + XChaCha20-Poly1305; the database is SQLCipher with a key derived from the seed. |
| Malicious guild members | Every guild operation, message, edit and deletion is signed and authorized against the deterministic guild state. Forged operations are ignored. Hidden channels use OpenMLS; removing a member rotates keys. |
| Spam / floods | Per-peer token buckets, frame size limits, join proof-of-work. |

## Known limitations

* **Usernames are first-come, not authenticated.** A `@username` resolves through a public DHT
  slot; availability is checked before claiming, but a determined attacker could race or squat a
  name while its owner is offline. After a friend request, compare the **key fingerprint** shown
  in the profile out of band. Once you are friends, the key is pinned.
* **Account backups and friends.** Friends hold the signing seed of your backup *pointer* slot so
  they can republish it. A malicious friend could overwrite the pointer (denial of service) but
  cannot read or forge the backup, which is sealed with a key only your 12 words derive.
* **Device unlock.** With "Ask for my password" off, a random device key sealed in the OS keychain
  (Secret Service) unlocks the vault. Anyone with access to your unlocked desktop session can open
  RustMesh; turn the option on for shared machines.
* **Mailbox metadata.** Mailbox slots are derived from public keys, so an observer can tell that a
  mailbox received *something* on a given day. Contents and senders stay hidden. Anyone can
  overwrite a stranger slot (denial of service) but cannot forge or read bundles.
* **Delete for me** hides a message locally. This device keeps its encrypted CRDT replica so it
  can still sync for other members; use *Delete for Everyone* to purge it everywhere.
* **Public avatars.** Avatars and guild icons are unencrypted by design.
* **Third-party infrastructure.** iroh's public relays/address lookup and the anonymous file
  hosts are external services. They see IP addresses and ciphertext sizes; turn relays off in
  Settings → Privacy & Network and enable "Hide local IP" if this matters to you.
* Hidden-channel history from before you were granted access is not readable, by design
  (forward secrecy).

## Cryptographic primitives

Ed25519 (`ed25519-dalek` 3), X25519 (`x25519-dalek` 3), XChaCha20-Poly1305 (RustCrypto),
Argon2id (RustCrypto), BLAKE3 (keyed hash, KDF and XOF), OpenMLS (RFC 9420), SQLCipher 4
(AES-256, built with vendored OpenSSL), TLS 1.3 via rustls/ring inside QUIC (iroh).

## Reporting a vulnerability

Please **do not open a public issue**. Report privately through GitHub Security Advisories
("Report a vulnerability" on the repository's Security tab). We aim to acknowledge reports within
72 hours and to ship a fix or mitigation within 30 days, and we credit reporters unless they
prefer otherwise.
