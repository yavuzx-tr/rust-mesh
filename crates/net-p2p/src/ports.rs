//! Conflict-free port allocation and per-profile IPC endpoints.
//!
//! RustMesh never hardcodes a listening port. By default the OS assigns a free ephemeral
//! port (`0.0.0.0:0`), so any number of instances — and busy gaming/VPN/torrent machines —
//! never hit `AddrInUse`. A user-preferred range is honored when free and silently falls
//! back to an OS-assigned port otherwise.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::path::PathBuf;

/// How a port was obtained (shown in Settings → Network telemetry).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortSource {
    /// The kernel picked a free ephemeral port.
    Ephemeral,
    /// A port from the user's preferred range.
    Preferred,
    /// The preferred range was fully occupied; fell back to an ephemeral port.
    FallbackEphemeral,
}

/// The result of allocating a UDP bind address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortChoice {
    pub addr: SocketAddrV4,
    pub source: PortSource,
}

/// Picks UDP bind addresses that are guaranteed free at probe time.
#[derive(Clone, Debug, Default)]
pub struct SmartPortAllocator {
    /// Optional inclusive preferred port range from Settings.
    pub preferred: Option<(u16, u16)>,
    /// Bind interface (defaults to all IPv4 interfaces).
    pub ip: Option<Ipv4Addr>,
}

impl SmartPortAllocator {
    pub fn new(preferred: Option<(u16, u16)>) -> Self {
        Self { preferred, ip: None }
    }

    /// Restrict binding to one interface (e.g. `127.0.0.1` for local tests).
    pub fn with_ip(mut self, ip: Ipv4Addr) -> Self {
        self.ip = Some(ip);
        self
    }

    fn ip(&self) -> Ipv4Addr {
        self.ip.unwrap_or(Ipv4Addr::UNSPECIFIED)
    }

    /// Whether a UDP port is currently free on the configured interface.
    pub fn is_free(&self, port: u16) -> bool {
        UdpSocket::bind(SocketAddrV4::new(self.ip(), port)).is_ok()
    }

    /// Choose a bind address. With no preference this returns port `0` (the endpoint's own
    /// bind lets the kernel choose atomically, so there is no probe/bind race at all).
    pub fn allocate(&self) -> PortChoice {
        let ip = self.ip();
        let Some((lo, hi)) = self.preferred else {
            return PortChoice { addr: SocketAddrV4::new(ip, 0), source: PortSource::Ephemeral };
        };
        let (lo, hi) = (lo.min(hi).max(1), lo.max(hi));
        for port in lo..=hi {
            match UdpSocket::bind(SocketAddrV4::new(ip, port)) {
                Ok(sock) => {
                    drop(sock);
                    return PortChoice { addr: SocketAddrV4::new(ip, port), source: PortSource::Preferred };
                }
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                    tracing::debug!(port, "preferred port occupied, probing next");
                }
                Err(e) => {
                    tracing::debug!(port, error = %e, "preferred port unusable, probing next");
                }
            }
        }
        tracing::info!(lo, hi, "preferred port range exhausted, falling back to OS ephemeral port");
        PortChoice { addr: SocketAddrV4::new(ip, 0), source: PortSource::FallbackEphemeral }
    }

    /// Bind a UDP socket with the same policy (used by media sockets and the self-check).
    pub fn bind_udp(&self) -> std::io::Result<(UdpSocket, PortSource)> {
        let choice = self.allocate();
        match UdpSocket::bind(choice.addr) {
            Ok(s) => Ok((s, choice.source)),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                Ok((UdpSocket::bind(SocketAddrV4::new(self.ip(), 0))?, PortSource::FallbackEphemeral))
            }
            Err(e) => Err(e),
        }
    }
}

/// Whether a bound address is IPv4 loopback/any; helper for telemetry formatting.
pub fn describe(addr: &SocketAddr) -> String {
    format!("{}:{}", addr.ip(), addr.port())
}

/// Per-profile IPC endpoint path: a Unix socket on Unix, a named pipe on Windows.
pub fn ipc_path(data_dir: &std::path::Path, pubkey_prefix: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!(r"\\.\pipe\rustmesh-{pubkey_prefix}"))
    } else {
        data_dir.join(format!("ipc-{pubkey_prefix}.sock"))
    }
}

/// Outcome of claiming the single-instance IPC endpoint.
pub enum IpcClaim {
    /// We own the endpoint; incoming lines (e.g. `rustmesh://invite/...` links) arrive here.
    Primary(tokio::sync::mpsc::UnboundedReceiver<String>),
    /// Another instance of this profile is running; the message was forwarded to it.
    Forwarded,
}

/// Claim the IPC endpoint, cleaning up stale sockets left by a crashed instance.
#[cfg(unix)]
pub async fn claim_ipc(path: &std::path::Path, forward: Option<String>) -> std::io::Result<IpcClaim> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{UnixListener, UnixStream};

    if path.exists() {
        match UnixStream::connect(path).await {
            Ok(mut s) => {
                if let Some(msg) = forward {
                    s.write_all(msg.as_bytes()).await?;
                    s.write_all(b"\n").await?;
                }
                return Ok(IpcClaim::Forwarded);
            }
            Err(_) => {
                tracing::info!(path = %path.display(), "removing stale IPC socket");
                std::fs::remove_file(path)?;
            }
        }
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let listener = UnixListener::bind(path)?;
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stream).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if line.len() <= 4096 && tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
    });
    Ok(IpcClaim::Primary(rx))
}

/// Claim the IPC endpoint (Windows named pipe).
#[cfg(windows)]
pub async fn claim_ipc(path: &std::path::Path, forward: Option<String>) -> std::io::Result<IpcClaim> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

    let name = path.to_string_lossy().to_string();
    if let Ok(mut client) = ClientOptions::new().open(&name) {
        if let Some(msg) = forward {
            client.write_all(msg.as_bytes()).await?;
            client.write_all(b"\n").await?;
        }
        return Ok(IpcClaim::Forwarded);
    }
    let mut server = ServerOptions::new().first_pipe_instance(true).create(&name)?;
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            if server.connect().await.is_err() {
                break;
            }
            let connected = server;
            server = match ServerOptions::new().create(&name) {
                Ok(s) => s,
                Err(_) => break,
            };
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(connected).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if line.len() <= 4096 && tx.send(line).is_err() {
                        break;
                    }
                }
            });
        }
    });
    Ok(IpcClaim::Primary(rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_ephemeral() {
        let c = SmartPortAllocator::default().allocate();
        assert_eq!(c.addr.port(), 0);
        assert_eq!(c.source, PortSource::Ephemeral);
    }

    #[test]
    fn occupied_preferred_port_is_skipped() {
        let alloc = SmartPortAllocator::new(None).with_ip(Ipv4Addr::LOCALHOST);
        let (blocker, _) = alloc.bind_udp().unwrap();
        let busy = blocker.local_addr().unwrap().port();
        let alloc = SmartPortAllocator::new(Some((busy, busy.saturating_add(20)))).with_ip(Ipv4Addr::LOCALHOST);
        let choice = alloc.allocate();
        assert_ne!(choice.addr.port(), busy);
        assert!(matches!(choice.source, PortSource::Preferred | PortSource::FallbackEphemeral));
        // A fully occupied single-port range falls back to the OS.
        let only_busy = SmartPortAllocator::new(Some((busy, busy))).with_ip(Ipv4Addr::LOCALHOST);
        assert_eq!(only_busy.allocate().source, PortSource::FallbackEphemeral);
        let (_s, src) = only_busy.bind_udp().unwrap();
        assert_eq!(src, PortSource::FallbackEphemeral);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ipc_single_instance_and_stale_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let path = ipc_path(dir.path(), "abcd1234");
        // A stale socket file from a crashed instance.
        {
            let _l = std::os::unix::net::UnixListener::bind(&path).unwrap();
        }
        assert!(path.exists());
        let IpcClaim::Primary(mut rx) = claim_ipc(&path, None).await.unwrap() else { panic!("expected primary") };
        let IpcClaim::Forwarded = claim_ipc(&path, Some("rustmesh://invite/RM-AAAA-BBBB".into())).await.unwrap() else {
            panic!("expected forward")
        };
        let got = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv()).await.unwrap().unwrap();
        assert_eq!(got, "rustmesh://invite/RM-AAAA-BBBB");
    }
}
