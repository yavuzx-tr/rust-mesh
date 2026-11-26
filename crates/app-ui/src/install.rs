//! `rustmesh --install`: user-space installation (no root needed).
//!
//! Linux: binary → `~/.local/bin/rustmesh`, hicolor PNG + SVG icons, a `.desktop` entry
//! with the `rustmesh://` URL handler and an AppStream metainfo file, then refreshes the
//! desktop, MIME and icon caches so the launcher / app center picks RustMesh up at once.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

pub const APP_ID: &str = "io.github.rustmesh.RustMesh";

/// Write the icon set into `dir` (`icon.png` 256×256 and `icon.svg`).
pub fn export_icons(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("icon.png"), crate::mascot::app_icon_png(256))?;
    std::fs::write(dir.join("icon.svg"), crate::mascot::app_icon_svg())?;
    Ok(())
}

pub fn desktop_entry(exec: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.5\n\
         Name=RustMesh\n\
         GenericName=Peer-to-Peer Chat\n\
         GenericName[tr]=Eşler Arası Sohbet\n\
         Comment=Serverless, end-to-end encrypted chat, voice and video\n\
         Comment[tr]=Sunucusuz, uçtan uca şifreli sohbet, ses ve görüntü\n\
         Exec={} %u\n\
         TryExec={}\n\
         Icon=rustmesh\n\
         Terminal=false\n\
         StartupNotify=true\n\
         StartupWMClass=rustmesh\n\
         Categories=Network;InstantMessaging;Chat;\n\
         Keywords=chat;voice;video;p2p;discord;sohbet;\n\
         MimeType=x-scheme-handler/rustmesh;\n",
        exec.display(),
        exec.display()
    )
}

pub fn metainfo() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<component type="desktop-application">
  <id>{APP_ID}</id>
  <metadata_license>CC0-1.0</metadata_license>
  <project_license>MIT OR Apache-2.0</project_license>
  <name>RustMesh</name>
  <summary>Serverless peer-to-peer chat, voice and video</summary>
  <summary xml:lang="tr">Sunucusuz eşler arası sohbet, ses ve görüntü</summary>
  <description>
    <p>RustMesh is a Discord-style communication app with zero servers: guilds, channels,
    roles, DMs, voice and screen sharing run directly between peers, end-to-end encrypted.</p>
    <p xml:lang="tr">RustMesh sıfır sunuculu, Discord tarzı bir iletişim uygulamasıdır: sunucular,
    kanallar, roller, DM'ler, ses ve ekran paylaşımı doğrudan eşler arasında, uçtan uca şifreli çalışır.</p>
  </description>
  <launchable type="desktop-id">rustmesh.desktop</launchable>
  <icon type="stock">rustmesh</icon>
  <categories><category>Network</category><category>InstantMessaging</category><category>Chat</category></categories>
  <url type="homepage">https://github.com/yavuzx-tr/rust-mesh</url>
  <releases><release version="{}" date="2026-11-26"/></releases>
  <content_rating type="oars-1.1"/>
</component>
"#,
        env!("CARGO_PKG_VERSION")
    )
}

fn run_quiet(cmd: &str, args: &[&str]) {
    match std::process::Command::new(cmd).args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status() {
        Ok(s) if s.success() => println!("  [ok] {cmd}"),
        Ok(_) => println!("  [skip] {cmd} returned an error (harmless)"),
        Err(_) => println!("  [skip] {cmd} not installed (harmless)"),
    }
}

/// Perform the user-space installation. Returns the installed binary path.
#[cfg(not(windows))]
pub fn install() -> Result<PathBuf> {
    let home = directories::BaseDirs::new().context("no home directory")?;
    let home_dir = home.home_dir().to_path_buf();
    let bin_dir = home_dir.join(".local/bin");
    let data = home.data_dir().to_path_buf(); // ~/.local/share
    std::fs::create_dir_all(&bin_dir)?;
    let src = std::env::current_exe()?.canonicalize()?;
    let dest = bin_dir.join("rustmesh");
    if src != dest.canonicalize().unwrap_or_default() {
        let tmp = bin_dir.join(".rustmesh.new");
        std::fs::copy(&src, &tmp).with_context(|| format!("copying {}", src.display()))?;
        std::fs::rename(&tmp, &dest)?;
    }
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755))?;
    }
    println!("  [ok] binary   → {}", dest.display());
    for size in [16u32, 32, 48, 64, 128, 256, 512] {
        let dir = data.join(format!("icons/hicolor/{size}x{size}/apps"));
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("rustmesh.png"), crate::mascot::app_icon_png(size))?;
    }
    let svg_dir = data.join("icons/hicolor/scalable/apps");
    std::fs::create_dir_all(&svg_dir)?;
    std::fs::write(svg_dir.join("rustmesh.svg"), crate::mascot::app_icon_svg())?;
    println!("  [ok] icons    → {}", data.join("icons/hicolor").display());
    let apps = data.join("applications");
    std::fs::create_dir_all(&apps)?;
    let desktop = apps.join("rustmesh.desktop");
    std::fs::write(&desktop, desktop_entry(&dest))?;
    println!("  [ok] launcher → {}", desktop.display());
    let meta_dir = data.join("metainfo");
    std::fs::create_dir_all(&meta_dir)?;
    std::fs::write(meta_dir.join(format!("{APP_ID}.metainfo.xml")), metainfo())?;
    println!("  [ok] appstream→ {}", meta_dir.join(format!("{APP_ID}.metainfo.xml")).display());
    let apps_s = apps.to_string_lossy().to_string();
    let icons_s = data.join("icons/hicolor").to_string_lossy().to_string();
    run_quiet("update-desktop-database", &[&apps_s]);
    run_quiet("gtk-update-icon-cache", &["-f", "-t", &icons_s]);
    run_quiet("xdg-mime", &["default", "rustmesh.desktop", "x-scheme-handler/rustmesh"]);
    run_quiet("kbuildsycoca6", &["--noincremental"]);
    let path_ok = std::env::var("PATH").unwrap_or_default().split(':').any(|p| Path::new(p) == bin_dir);
    if !path_ok {
        println!("  [note] {} is not on PATH; the launcher entry works regardless.", bin_dir.display());
    }
    Ok(dest)
}

/// Windows: copy into `%LOCALAPPDATA%\RustMesh` (shortcuts are created by rustmesh-setup.exe).
#[cfg(windows)]
pub fn install() -> Result<PathBuf> {
    let base = directories::BaseDirs::new().context("no profile directory")?;
    let dir = base.data_local_dir().join("RustMesh");
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join("rustmesh.exe");
    let src = std::env::current_exe()?;
    if src != dest {
        std::fs::copy(&src, &dest)?;
    }
    std::fs::write(dir.join("rustmesh.png"), crate::mascot::app_icon_png(256))?;
    println!("  [ok] binary → {}", dest.display());
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_is_valid() {
        let d = desktop_entry(Path::new("/home/u/.local/bin/rustmesh"));
        assert!(d.starts_with("[Desktop Entry]"));
        assert!(d.contains("Exec=/home/u/.local/bin/rustmesh %u"));
        assert!(d.contains("Categories=Network;InstantMessaging;Chat;"));
        assert!(d.contains("Icon=rustmesh"));
        assert!(metainfo().contains("rustmesh.desktop"));
    }
}
