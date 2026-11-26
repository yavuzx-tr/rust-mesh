# Contributing to RustMesh

Thanks for helping build a chat platform nobody can switch off!

## Getting started

```bash
git clone https://github.com/yavuzx-tr/rust-mesh rustmesh && cd rustmesh
cargo test --workspace
cargo run -p app-ui
```

Linux needs the ALSA headers (`alsa-lib-devel` on Fedora, `libasound2-dev` on Debian/Ubuntu), a C
compiler, CMake and Perl. `./scripts/build-linux.sh` can unpack the ALSA headers into a user-space
sysroot if you have no root access.

## Before you open a pull request

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

* Keep crate boundaries clean: lower crates (`core-identity`, `local-db`, `storage-vault`)
  must not depend on networking or UI.
* Anything security-relevant (crypto, signatures, authorization, parsing of peer input) needs
  tests, including negative tests (forged, tampered or unauthorized input).
* Every user-visible string goes through `crates/app-ui/src/i18n.rs` with **both** English and
  Turkish text. The compiler enforces completeness.
* UI changes: render before/after screenshots with `cargo run -p app-ui -- --render-preview out/`.
* No `unwrap()` on data that came from the network.

## Commit style

Use short imperative subjects ("Add invite revocation UI") and explain *why* in the body when it
is not obvious.

## Code of conduct

Be kind, assume good intent, and keep discussions technical. Harassment is not tolerated.

## License

By contributing, you agree that your contributions are dual-licensed under MIT and Apache-2.0.
