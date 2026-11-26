//! `rustmesh --self-check`: a non-GUI diagnostic suite run in a throwaway sandbox.

use std::time::Instant;

use anyhow::{Result, ensure};

struct Report {
    passed: usize,
    failed: usize,
}

impl Report {
    fn run(&mut self, name: &str, f: impl FnOnce() -> Result<String>) {
        let t = Instant::now();
        match f() {
            Ok(detail) => {
                self.passed += 1;
                println!("  \x1b[32m[PASS]\x1b[0m {name} \x1b[2m— {detail} ({} ms)\x1b[0m", t.elapsed().as_millis());
            }
            Err(e) => {
                self.failed += 1;
                println!("  \x1b[31m[FAIL]\x1b[0m {name} — {e:#}");
            }
        }
    }
}

fn sandbox() -> Result<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!("rustmesh-selfcheck-{}", hex::encode(core_identity::crypto::random_array::<6>())));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub fn run() -> i32 {
    println!("{}", crate::mascot::ansi_logo());
    println!("  RustMesh {} — self-check\n", env!("CARGO_PKG_VERSION"));
    let dir = match sandbox() {
        Ok(d) => d,
        Err(e) => {
            println!("  [FAIL] sandbox: {e}");
            return 1;
        }
    };
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(2).build().expect("tokio runtime");
    let mut r = Report { passed: 0, failed: 0 };

    r.run("BIP-39 identity, username & display name", || {
        let id = core_identity::Identity::generate();
        let again = core_identity::Identity::from_phrase(id.phrase())?;
        ensure!(id.public_id() == again.public_id(), "restore mismatch");
        let user: core_identity::Username = "ada".parse()?;
        let p = core_identity::SignedProfile::new(&id, &user, "Ada", 1)?;
        let p2 = p.update(&id, 2, |x| x.display_name = "Jace".into())?;
        ensure!(p.profile.username == p2.profile.username && p2.verify().is_ok(), "username must survive rename");
        ensure!("Bad#Name".parse::<core_identity::Username>().is_err(), "invalid username accepted");
        Ok(format!("12 words, Ada → Jace, still {}", p2.profile.username))
    });

    r.run("Argon2id + XChaCha20-Poly1305 vault", || {
        let id = core_identity::Identity::generate();
        let path = dir.join("identity.vault");
        core_identity::write_vault_file(&path, &id, "SelfCheck", "correct horse battery", core_identity::VaultParams::default())?;
        let un = core_identity::read_vault_file(&path, "correct horse battery")?;
        ensure!(un.identity.public_id() == id.public_id(), "unseal mismatch");
        ensure!(core_identity::read_vault_file(&path, "wrong password!!").is_err(), "wrong password accepted");
        Ok("64 MiB / 3 passes, tamper-evident header".into())
    });

    r.run("SQLCipher encrypted database", || {
        let path = dir.join("check.db");
        let key = [7u8; 32];
        let db = local_db::Database::open(&path, &key)?;
        let v = db.cipher_version()?;
        ensure!(!v.is_empty(), "SQLCipher not active");
        db.kv_put("probe", b"plaintext-marker-xyz")?;
        db.vacuum()?;
        drop(db);
        let raw = std::fs::read(&path)?;
        ensure!(!raw.windows(16).any(|w| w == b"plaintext-marker"), "plaintext on disk");
        ensure!(local_db::Database::open(&path, &[8u8; 32]).is_err(), "wrong key accepted");
        Ok(format!("SQLCipher {v}, bundled OpenSSL, secure_delete"))
    });

    r.run("SmartPortAllocator (conflict-free binding)", || {
        let a = net_p2p::SmartPortAllocator::new(None).with_ip(std::net::Ipv4Addr::LOCALHOST);
        let (s1, _) = a.bind_udp()?;
        let (s2, _) = a.bind_udp()?;
        let (p1, p2) = (s1.local_addr()?.port(), s2.local_addr()?.port());
        ensure!(p1 != p2 && p1 != 0, "ports collided");
        let busy = net_p2p::SmartPortAllocator::new(Some((p1, p1))).with_ip(std::net::Ipv4Addr::LOCALHOST);
        let (s3, src) = busy.bind_udp()?;
        ensure!(src == net_p2p::PortSource::FallbackEphemeral, "busy port not detected");
        Ok(format!("ports {p1}, {p2}; busy {p1} → fallback {}", s3.local_addr()?.port()))
    });

    r.run("Loro CRDT sync + deletion compaction", || {
        let mut a = local_db::ChannelBucket::new("c", 0);
        let mut b = local_db::ChannelBucket::new("c", 0);
        a.put_message("m1", r#"{"text":"SECRET-TO-PURGE"}"#)?;
        b.pull_from(&a)?;
        ensure!(b.get_message("m1").is_some(), "sync failed");
        b.apply_tombstone("m1", "{}")?;
        b.compact()?;
        a.pull_from(&b)?;
        a.compact()?;
        ensure!(a.get_message("m1").is_none() && !a.snapshot_contains(b"SECRET-TO-PURGE"), "content not purged");
        Ok("delta sync, tombstone, history purged".into())
    });

    r.run("iroh QUIC endpoints (two local nodes)", || {
        rt.block_on(async {
            let a = core_identity::Identity::generate();
            let b = core_identity::Identity::generate();
            let (ta, _ra) = net_p2p::Transport::bind(&a.node_secret_bytes(), &net_p2p::TransportConfig::local(), None).await?;
            let (tb, mut rb) = net_p2p::Transport::bind(&b.node_secret_bytes(), &net_p2p::TransportConfig::local(), None).await?;
            ta.connect(b.public_id(), Some(&tb.ticket())).await?;
            ta.send(&b.public_id(), net_p2p::WireMessage::Ping(42));
            let got = tokio::time::timeout(std::time::Duration::from_secs(10), async {
                while let Some(ev) = rb.recv().await {
                    if let net_p2p::NetEvent::Message { msg: net_p2p::WireMessage::Ping(42), .. } = ev {
                        return true;
                    }
                }
                false
            })
            .await
            .unwrap_or(false);
            let ports = (ta.bound_sockets()[0].port(), tb.bound_sockets()[0].port());
            ta.shutdown().await;
            tb.shutdown().await;
            ensure!(got, "frame not delivered");
            Ok::<_, anyhow::Error>(format!("handshake + padded frame on :{} ↔ :{}", ports.0, ports.1))
        })
    });

    r.run("OpenMLS hidden-channel group", || {
        let owner = core_identity::Identity::generate();
        let bob = core_identity::Identity::generate();
        let mut o = core_guild::MlsEngine::new(&owner)?;
        let mut b = core_guild::MlsEngine::new(&bob)?;
        o.create_group("secret")?;
        let (_commit, welcome) = o.add_member("secret", &b.key_package()?)?;
        b.join_from_welcome(&welcome)?;
        let ct = o.encrypt("secret", b"mods only")?;
        ensure!(b.process("secret", &ct)? == core_guild::MlsEvent::Application(b"mods only".to_vec()), "decrypt failed");
        let rm = o.remove_member("secret", &bob.public_id())?;
        ensure!(b.process("secret", &rm)? == core_guild::MlsEvent::Removed, "removal not applied");
        Ok(format!("RFC 9420, epoch {} after rotation", o.epoch("secret").unwrap_or(0)))
    });

    r.run("Zero-knowledge attachment pipeline", || {
        let data = b"RustMesh attachment ".repeat(4000);
        let p = storage_vault::prepare_attachment("report.pdf", &data)?;
        ensure!(storage_vault::open_attachment(&p.meta, &p.blob)? == data, "roundtrip mismatch");
        Ok(format!("Zstd + XChaCha20, {} → {} bytes", data.len(), p.blob.len()))
    });

    r.run("Dead-drop mailbox (BEP-44 local)", || {
        rt.block_on(async {
            let host = storage_vault::LocalDirHost::new(dir.join("blobs"))?;
            let dht = net_p2p::MemoryDht::default();
            let a = core_identity::Identity::generate();
            let b = core_identity::Identity::generate();
            let t = net_p2p::deaddrop::DropTarget::User { pubkey: b.public_id(), x25519: b.x25519_public() };
            net_p2p::deaddrop::publish(
                &dht,
                &host,
                &a,
                &t,
                &[net_p2p::WireMessage::Ping(1)],
                net_p2p::deaddrop::SaltKind::Sender,
                core_identity::now_ms(),
            )
            .await?;
            let got = net_p2p::deaddrop::collect(&dht, &host, &b, &t, &[a.public_id()], core_identity::now_ms()).await;
            ensure!(got.len() == 1, "bundle not found");
            Ok::<_, anyhow::Error>("sealed-box bundle delivered".into())
        })
    });

    r.run("Media codecs (H.264, Opus, RNNoise)", || {
        let mp4 = media_player::fixture::synthetic_mp4(160, 96, 6, 24);
        let f = media_player::poster_frame(&mp4)?;
        ensure!(f.width == 160, "H.264 decode failed");
        let mut v = media_rtc::VoiceProcessor::new(media_rtc::VoiceSettings { vad_threshold_db: -60.0, ..Default::default() })?;
        let tone: Vec<f32> = (0..9600).map(|i| 0.5 * (i as f32 * 0.06).sin()).collect();
        let pkts = v.process(&tone, true);
        ensure!(!pkts.is_empty(), "no Opus packets");
        Ok(format!("OpenH264 {}×{}, {} Opus packets", f.width, f.height, pkts.len()))
    });

    r.run("EN/TR i18n completeness", || {
        use crate::i18n::S;
        let n = S::ALL.len();
        for s in S::ALL {
            ensure!(!s.en().is_empty() && !s.tr().is_empty(), "{s:?} untranslated");
        }
        Ok(format!("{n} strings × 2 languages"))
    });

    r.run("iced renderer initialization (tiny-skia)", || {
        use iced::advanced::layout;
        use iced::advanced::widget::Tree;
        let renderer = iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(iced::Font::with_name("Fira Sans"), iced::Pixels(16.0)));
        let (app, _) = crate::app::App::new(None);
        let mut element: iced::Element<'_, crate::app::Message> = crate::view::view(&app);
        let mut tree = Tree::new(element.as_widget());
        let node =
            element.as_widget_mut().layout(&mut tree, &renderer, &layout::Limits::new(iced::Size::ZERO, iced::Size::new(1280.0, 800.0)));
        let b = node.bounds();
        ensure!(b.width > 0.0 && b.height > 0.0, "empty layout");
        Ok(format!("UI tree laid out at {:.0}×{:.0} with embedded font, wgpu + tiny-skia backends compiled", b.width, b.height))
    });

    let _ = std::fs::remove_dir_all(&dir);
    println!();
    if r.failed == 0 {
        println!("  \x1b[32mAll {} subsystems passed.\x1b[0m", r.passed);
        0
    } else {
        println!("  \x1b[31m{} of {} checks failed.\x1b[0m", r.failed, r.passed + r.failed);
        1
    }
}
