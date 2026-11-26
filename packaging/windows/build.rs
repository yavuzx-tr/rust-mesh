//! Embeds `rustmesh.exe` (path in `RUSTMESH_EMBED_EXE`) zstd-compressed into the installer.
//! Without the variable an empty payload is embedded and the installer reports it.

use std::io::Write;

fn main() {
    println!("cargo:rerun-if-env-changed=RUSTMESH_EMBED_EXE");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("payload.zst");
    let payload = match std::env::var("RUSTMESH_EMBED_EXE") {
        Ok(path) if !path.is_empty() => {
            println!("cargo:rerun-if-changed={path}");
            let data = std::fs::read(&path).unwrap_or_else(|e| panic!("reading {path}: {e}"));
            zstd::bulk::compress(&data, 19).expect("zstd")
        }
        _ => Vec::new(),
    };
    std::fs::File::create(&out).and_then(|mut f| f.write_all(&payload)).expect("write payload");
}
