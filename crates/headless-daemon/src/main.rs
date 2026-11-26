//! `rustmesh-daemon` — an optional zero-UI blind seed node.
//!
//! Run it on an always-on machine (old PC, VPS). It joins your guilds with its own
//! identity, replicates encrypted CRDT buckets for offline members (guild custody), keeps
//! republishing invite and address records to the DHT, and polls dead-drop mailboxes.
//! It never renders or notifies, and holds only what any guild member holds.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use core_identity::{Identity, VaultParams, read_vault_file, write_vault_file};
use local_db::Database;
use net_p2p::{MainlineDht, NodeConfig, NodeEvent, RustMeshNode, SmartPortAllocator, TransportConfig};

#[derive(Parser)]
#[command(name = "rustmesh-daemon", version, about = "RustMesh headless blind seed node")]
struct Cli {
    /// Data directory (default: platform data dir / daemon).
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    /// Environment variable holding the vault password.
    #[arg(long, global = true, default_value = "RUSTMESH_DAEMON_PASSWORD")]
    password_env: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create a new daemon identity (prints the 12-word recovery phrase once).
    Init {
        #[arg(long, default_value = "SeedNode")]
        nickname: String,
    },
    /// Join a guild with an invite code, then exit.
    Join { code: String },
    /// Run the seed node until interrupted.
    Run {
        /// Preferred UDP port range, e.g. 42000-42100 (falls back to an OS port if busy).
        #[arg(long)]
        port_range: Option<String>,
        /// Disable the public encrypted relay fallback.
        #[arg(long)]
        no_relay: bool,
    },
    /// Print identity and guild summary.
    Status,
}

fn home(cli: &Cli) -> PathBuf {
    cli.home.clone().unwrap_or_else(|| core_identity::paths::data_dir().join("daemon"))
}

fn password(cli: &Cli) -> Result<String> {
    std::env::var(&cli.password_env).with_context(|| format!("set the vault password in ${}", cli.password_env))
}

fn parse_range(s: &str) -> Result<(u16, u16)> {
    let (a, b) = s.split_once('-').context("expected START-END")?;
    Ok((a.trim().parse()?, b.trim().parse()?))
}

async fn open_node(cli: &Cli, transport: TransportConfig) -> Result<RustMeshNode> {
    let dir = home(cli);
    let unlocked = read_vault_file(&dir.join("identity.vault"), &password(cli)?).context("unlocking daemon vault (run `init` first?)")?;
    let identity = unlocked.identity;
    let key = identity.derive_subkey("sqlcipher database key v1");
    let db = Database::open(&dir.join(format!("rustmesh-{}.db", identity.public_id().short())), &key)?;
    let dht = Arc::new(MainlineDht::public()?);
    let blobs = Arc::new(storage_vault::HttpBlobHost::new()?);
    let config = NodeConfig { transport, background_tasks: true, headless: true, ..Default::default() };
    let (node, _rx) = RustMeshNode::start(identity, &unlocked.nickname, db, dht, blobs, config).await?;
    Ok(node)
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let cli = Cli::parse();
    match &cli.cmd {
        Cmd::Init { nickname } => {
            let dir = home(&cli);
            let vault = dir.join("identity.vault");
            if vault.exists() {
                bail!("{} already exists", vault.display());
            }
            let id = Identity::generate();
            write_vault_file(&vault, &id, nickname, &password(&cli)?, VaultParams::default())?;
            println!("Daemon identity created: {nickname}");
            println!("Node id: {}", id.public_id());
            println!();
            println!("RECOVERY PHRASE (shown once, store it offline — losing it is irreversible):");
            println!("  {}", id.phrase());
        }
        Cmd::Join { code } => {
            let node = open_node(&cli, TransportConfig::default()).await?;
            let code: core_guild::InviteCode = code.parse()?;
            let gid = node.join_via_invite(&code).await?;
            println!("Joined guild {gid}");
            node.shutdown().await;
        }
        Cmd::Status => {
            let node = open_node(&cli, TransportConfig { address_lookup: false, use_relays: false, ..Default::default() }).await?;
            println!("{} ({})", node.username(), node.me());
            for g in node.guilds() {
                println!("  guild {} — {} members, {} channels", g.name, g.members.len(), g.channels.len());
            }
            node.shutdown().await;
        }
        Cmd::Run { port_range, no_relay } => {
            let preferred = port_range.as_deref().map(parse_range).transpose()?;
            let transport = TransportConfig { use_relays: !no_relay, ports: SmartPortAllocator::new(preferred), ..Default::default() };
            let node = open_node(&cli, transport).await?;
            let info = node.net_info();
            tracing::info!(node = %info.node_id, bound = ?info.bound, source = ?info.port_source, "seed node online");
            node.publish_to_dht().await;
            let mut events = node.subscribe();
            loop {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => break,
                    ev = events.recv() => match ev {
                        Ok(NodeEvent::PeerConnected(p)) => tracing::info!(peer = %p.short(), "peer connected"),
                        Ok(NodeEvent::PeerDisconnected(p)) => tracing::info!(peer = %p.short(), "peer disconnected"),
                        Ok(NodeEvent::GuildUpdated(g)) => tracing::debug!(guild = %g, "guild updated"),
                        Ok(NodeEvent::DeadDropDelivered { bundles }) => tracing::info!(bundles, "dead-drop bundles ingested"),
                        Ok(_) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(_) => break,
                    }
                }
            }
            tracing::info!("shutting down");
            node.shutdown().await;
        }
    }
    Ok(())
}
