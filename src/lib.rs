//! # RustMesh
//!
//! Umbrella crate re-exporting the RustMesh building blocks. The desktop app lives in
//! `crates/app-ui` (binary `rustmesh`) and the blind seed node in `crates/headless-daemon`
//! (binary `rustmesh-daemon`). This crate hosts the multi-node end-to-end tests.
#![forbid(unsafe_code)]

pub use core_guild as guild;
pub use core_identity as identity;
pub use local_db as db;
pub use net_p2p as net;
pub use storage_vault as vault;
