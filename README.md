<p align="center">
  <img src="assets/icon.png" width="128" alt="RustMesh crab logo">
</p>

<h1 align="center">RustMesh</h1>

<p align="center">
  <b>A Discord-style chat, voice and video app with zero servers, zero accounts and zero port forwarding.</b><br>
  Pure Rust · end-to-end encrypted · one statically linked binary · English &amp; Türkçe
</p>

<p align="center">
  <a href="../../releases/latest"><img alt="Download" src="https://img.shields.io/badge/download-latest-D97757?style=for-the-badge"></a>
  <a href="../../actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/badge/CI-GitHub%20Actions-2b2a27?style=for-the-badge"></a>
  <img alt="License" src="https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-2b2a27?style=for-the-badge">
</p>

<p align="center">
  <a href="#install"><b>Install</b></a> ·
  <a href="#kurulum-türkçe"><b>Kurulum (Türkçe)</b></a> ·
  <a href="ARCHITECTURE.md">Architecture</a> ·
  <a href="SECURITY.md">Security</a>
</p>

<p align="center">
  <img src="docs/screenshots/guild-chat.png" width="860" alt="RustMesh guild chat">
</p>

<p align="center">
  <img src="docs/screenshots/channel-settings.png" width="420" alt="Channel settings">
  <img src="docs/screenshots/profiles.png" width="420" alt="Profile settings">
</p>

---

## Why

Every message you send on a centralized platform lives on someone else's computer. RustMesh
keeps your guilds, channels, DMs and files **only on the devices of the people in them**.
There is no RustMesh server to hack, subpoena, monetize or shut down — peers find each other
through the BitTorrent Mainline DHT and connect directly with QUIC hole punching.

## Features

| | |
|---|---|
| **Identity** | 12-word BIP-39 recovery phrase → Ed25519 (signing + node id) and X25519 (DMs). Unique **@username** for friend requests plus a free-form **display name**, pronouns, profile color, avatar and banner. Argon2id + XChaCha20-Poly1305 password vault; optional per-device unlock via the OS keychain (no password on every start). |
| **Guilds** | Categories, text & voice channels, a full role editor (16 permissions, colors, hoist, ordering), per-channel settings (rename, topic, voice bitrate and user limit), kick/ban with a ban list, invite management, owner crown. Every change is a signed operation; all peers converge deterministically. |
| **Hidden channels** | Role-gated channels encrypted with **OpenMLS (RFC 9420)**. Removing the role rotates the group epoch: the member loses read access immediately. |
| **Invites** | Short codes like `RM-8F9A-2K7P` with max uses (∞/1/5/25/100) and expiry (never/1h/24h/7d). The code derives (via Argon2id + HKDF-BLAKE3) a DHT slot and the key of an encrypted, signed manifest. |
| **Messages** | Markdown, code blocks, replies, mentions, reactions, edit (author-only, `(edited)`), **delete for everyone** (author or `MANAGE_MESSAGES`, signed tombstone, CRDT history compacted, SQLCipher `VACUUM` with `secure_delete`) and **delete for me**. |
| **Sync** | Loro CRDT documents in weekly buckets: newest 5,000 messages on join, older history on scroll-up, snapshot compaction, 2 GB LRU disk cap, SQLCipher at rest. |
| **Offline delivery** | Guild members replicate for each other. When nobody is online, an encrypted bundle is uploaded anonymously and a signed **BEP-44** pointer is published in the recipient's rotating DHT mailbox. Peers keep that pointer alive for **48 hours**, so the recipient gets the message even if you have gone offline. |
| **Files** | EXIF/GPS stripped, BlurHash, Zstd, encrypted in RAM, uploaded as opaque `blob.bin` (Catbox → 0x0.st → x0.at → Litterbox → Bashupload by size). Inline images, an inline **H.264/MP4 player**, *Download Original*, and *View Source / Storage Origin*. |
| **Voice & video** | Opus with RNNoise suppression, VAD threshold, push-to-talk (F9), per-user volume, V4L2 webcam, screen/window share on X11 and **Wayland** (xdg-desktop-portal + PipeWire) with a resolution/FPS picker (Native ≤ 1440p), two-layer simulcast. |
| **Backups** | Your profile, friends, DMs and server memberships, and each server's signed op log (roles, channels, **bans**), are encrypted and stored on the anonymous hosts. Encrypted BEP-44 pointers are kept alive by friends and server members, so restoring your 12 words on a new device brings everything back. |
| **Presence** | Online, Idle (auto after 5 min), Do Not Disturb (silences every popup and sound) and Invisible (no heartbeats, appear offline). |
| **Desktop** | Native notifications (D-Bus / Windows toast) with synthesized chimes, single-instance `rustmesh://invite/…` links, live English ⇄ Türkçe switch. |

## Install

**One command** — Linux (Fedora, Ubuntu, Mint, Debian, Arch…), no root:

```bash
curl -fsSL https://raw.githubusercontent.com/yavuzx-tr/rust-mesh/main/install.sh | bash
```

**One command** — Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/yavuzx-tr/rust-mesh/main/install.ps1 | iex
```

Or download the files yourself from the **[latest release](../../releases/latest)**.

| System | File |
|---|---|
| Windows 10 / 11 (64-bit) | `rustmesh-setup-windows-x86_64.exe` (installer) or `rustmesh-windows-x86_64.zip` (portable) |
| Linux x86_64: Fedora 40+, Ubuntu 24.04+, Linux Mint 22+, Debian 13+, Arch, openSUSE Tumbleweed | `rustmesh-linux-x86_64.tar.gz` |
| macOS | not packaged yet (see [Build from source](#build-from-source)) |

### Windows

1. Download **`rustmesh-setup-windows-x86_64.exe`** and run it.
2. Windows SmartScreen may say *"Windows protected your PC"* because the installer is not code-signed.
   Click **More info → Run anyway**.
3. RustMesh installs per user into `%LOCALAPPDATA%\RustMesh` and adds Start Menu and Desktop
   shortcuts, an *Apps & features* entry (uninstall from there) and the `rustmesh://` link handler.
   No administrator rights, no VC++ redistributable, no WebView2.
4. Allow RustMesh through the Windows firewall when asked (needed for direct peer-to-peer calls).

Prefer no installer? Unzip `rustmesh-windows-x86_64.zip` anywhere and run `rustmesh.exe`.

### Linux (any distribution, no root)

```bash
tar xzf rustmesh-linux-x86_64.tar.gz
cd rustmesh-linux-x86_64 && ./install.sh
```

RustMesh appears in your application menu (GNOME, KDE, Cinnamon, XFCE…). Everything goes into your
home directory:

| What | Where |
|---|---|
| App and daemon | `~/.local/bin/rustmesh`, `~/.local/bin/rustmesh-daemon` |
| Launcher | `~/.local/share/applications/rustmesh.desktop` |
| Icons, AppStream | `~/.local/share/icons/hicolor/…`, `~/.local/share/metainfo/` |

`~/.local/bin` should be on your `PATH` (it is by default on Fedora, Ubuntu and Mint).

The app needs PipeWire and ALSA, which every current desktop already ships. Screen sharing works on
Wayland and X11 through your desktop's own picker (xdg-desktop-portal).

**Update:** download the new release and run `./install.sh` again. Your identity and chats stay.

**Uninstall:**

```bash
rm -f ~/.local/bin/rustmesh ~/.local/bin/rustmesh-daemon ~/.local/share/applications/rustmesh.desktop
```

Your encrypted data lives in `~/.local/share/rustmesh`. Delete it only if you have your 12 words.

### First start

1. **Create a new identity** and write down the 12 recovery words. They are the only way to get
   your account back. There is no "forgot password".
2. Pick a **display name** and a unique **username**. Friends add you by username, e.g. `@ada`.
3. Join a server with an invite code like `RM-8F9A-2K7P`, or create your own and share its code.

Already have an account? Choose **Restore** and type your 12 words. Your friends, DMs and servers
come back from the encrypted backup.

### Build from source

```bash
git clone https://github.com/yavuzx-tr/rust-mesh rustmesh && cd rustmesh
./scripts/build-linux.sh && ./dist/install.sh      # Linux
pwsh ./scripts/build-windows.ps1                    # Windows (PowerShell)
```

You need stable Rust ([rustup.rs](https://rustup.rs)), a C compiler, CMake and Perl, plus:

| System | Packages |
|---|---|
| Fedora | `sudo dnf install gcc cmake perl clang-devel alsa-lib-devel pipewire-devel` |
| Ubuntu / Debian / Mint | `sudo apt install build-essential cmake perl libclang-dev libasound2-dev libpipewire-0.3-dev pkg-config` |
| Arch | `sudo pacman -S base-devel cmake perl clang alsa-lib pipewire` |
| Windows | Visual Studio Build Tools (C++), CMake, [Strawberry Perl](https://strawberryperl.com) |

On Fedora without root, `build-linux.sh` unpacks the ALSA and PipeWire headers into a user-space
sysroot automatically.

## Kurulum (Türkçe)

**Tek komutla kurulum** — Linux (Fedora, Ubuntu, Mint, Debian, Arch), root gerekmez. Terminale yapıştır:

```bash
curl -fsSL https://raw.githubusercontent.com/yavuzx-tr/rust-mesh/main/install.sh | bash
```

Windows'ta PowerShell'e yapıştır:

```powershell
irm https://raw.githubusercontent.com/yavuzx-tr/rust-mesh/main/install.ps1 | iex
```

Elle kurmak istersen dosyaları **[son sürüm](../../releases/latest)** sayfasından indir.

**Windows 10/11:** `rustmesh-setup-windows-x86_64.exe` dosyasını indirip çalıştır. SmartScreen
"Windows bilgisayarınızı korudu" derse **Ek bilgi → Yine de çalıştır**'a tıkla (kurulum dosyası
imzalı değil). Yönetici izni gerekmez; Başlat menüsü ve masaüstü kısayolu oluşur, kaldırmak için
*Uygulamalar ve özellikler*'i kullan. Güvenlik duvarı sorarsa izin ver.

**Linux (Fedora 40+, Ubuntu 24.04+, Mint 22+, Debian 13+, Arch):** `rustmesh-linux-x86_64.tar.gz`
dosyasını indir, indirdiğin klasörde terminal aç:

```bash
tar xzf rustmesh-linux-x86_64.tar.gz
cd rustmesh-linux-x86_64 && ./install.sh
```

RustMesh uygulama menüsünde görünür. Root gerekmez. Güncellemek için yeni sürümü indirip
`./install.sh`'i tekrar çalıştır; kimliğin ve sohbetlerin korunur.

**İlk açılış:** *Yeni kimlik oluştur* de ve 12 kelimeyi bir yere yaz (hesabını geri almanın tek
yolu bu). Görünen adını ve benzersiz kullanıcı adını seç. Arkadaşların seni `@kullaniciadi` ile
ekler; sunuculara `RM-XXXX-XXXX` davet koduyla katılırsın.

## Command line

```text
rustmesh                         start the app
rustmesh --install               install into the current user's desktop
rustmesh --self-check            run the subsystem diagnostics (exits 0 when everything passes)
rustmesh --version
rustmesh rustmesh://invite/RM-8F9A-2K7P
rustmesh-daemon init|join|run|status   optional always-on blind seed node
```

## Workspace

| Crate | Purpose |
|---|---|
| `core-identity` | Seed, keys, tags, signed profiles, vault, avatars, generic signed records |
| `storage-vault` | Attachment packaging and the anonymous upload router |
| `local-db` | SQLCipher store and Loro CRDT channel buckets |
| `core-guild` | Guild state machine, permissions, messages, invites, friends, presence, OpenMLS |
| `net-p2p` | iroh transport, wire protocol, DHT, dead-drops and the `RustMeshNode` engine |
| `media-player` | MP4 demux + OpenH264 + Symphonia inline player |
| `media-rtc` | Voice, webcam, screen share, simulcast, media packets |
| `app-ui` | iced 0.14 desktop app (`rustmesh`) |
| `headless-daemon` | `rustmesh-daemon` seed node |
| `packaging/windows` | `rustmesh-setup.exe` single-file installer |

Read [ARCHITECTURE.md](ARCHITECTURE.md) for the design and [SECURITY.md](SECURITY.md) for the
threat model.

## Known limitations

* **Windows builds** are not code-signed yet, so SmartScreen warns on first run.
* **Webcams** are supported on Linux (V4L2). Camera capture on Windows is not implemented yet;
  voice, screen viewing and everything else work.
* **Inline video** plays H.264 in MP4/MOV/M4V. WebM/MKV (VP8/VP9/AV1) attachments show a
  download card instead.
* **Color emoji** inside message text depends on system fonts; reactions and the picker use
  built-in pixel sprites so they render everywhere.
* **Offline delivery window: 48 hours.** Mainline DHT nodes forget BEP-44 records after about two
  hours, so every peer that saw a dead-drop keeps a custody copy of its pointer and republishes it
  every 30 minutes for 48 hours (and hands it over directly on connect). At least one RustMesh peer
  (a friend, a guild member or your own `rustmesh-daemon`) must be online at some point during
  that window. Undelivered messages also stay in the sender's outbox and go out the next time both
  sides are online.
* Hidden-channel membership changes are committed by the guild owner's device, so they wait
  until the owner is online.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
