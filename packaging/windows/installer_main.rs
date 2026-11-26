//! `rustmesh-setup-windows-x86_64.exe` — a dependency-free, per-user Windows installer.
//!
//! Double-click: extracts the embedded `rustmesh.exe` to `%LOCALAPPDATA%\RustMesh`, creates
//! Start Menu and Desktop shortcuts, registers the `rustmesh://` URL handler and an
//! Add/Remove Programs entry (all under HKCU, no admin rights), then launches RustMesh.
//! `rustmesh-setup.exe --uninstall` reverses everything.
#![cfg_attr(windows, windows_subsystem = "windows")]

/// zstd-compressed `rustmesh.exe` embedded at build time (see build.rs).
static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.zst"));

fn decompress() -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    anyhow::ensure!(!PAYLOAD.is_empty(), "this installer was built without an embedded rustmesh.exe");
    let mut decoder = ruzstd::decoding::StreamingDecoder::new(PAYLOAD).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut out = Vec::new();
    decoder.read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(windows)]
mod win {
    use std::path::PathBuf;

    use anyhow::{Context, Result};
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\RustMesh";

    fn env_dir(var: &str) -> Result<PathBuf> {
        std::env::var_os(var).map(PathBuf::from).with_context(|| format!("%{var}% not set"))
    }

    fn install_dir() -> Result<PathBuf> {
        Ok(env_dir("LOCALAPPDATA")?.join("RustMesh"))
    }

    fn start_menu_lnk() -> Result<PathBuf> {
        Ok(env_dir("APPDATA")?.join(r"Microsoft\Windows\Start Menu\Programs\RustMesh.lnk"))
    }

    fn desktop_lnk() -> Result<PathBuf> {
        Ok(env_dir("USERPROFILE")?.join(r"Desktop\RustMesh.lnk"))
    }

    pub fn message(text: &str, error: bool) {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn MessageBoxW(hwnd: *mut core::ffi::c_void, text: *const u16, caption: *const u16, utype: u32) -> i32;
        }
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (t, c) = (wide(text), wide("RustMesh Setup"));
        // SAFETY: both pointers reference NUL-terminated UTF-16 buffers alive for the call.
        unsafe {
            MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), if error { 0x10 } else { 0x40 });
        }
    }

    pub fn install(exe_bytes: &[u8]) -> Result<PathBuf> {
        let dir = install_dir()?;
        std::fs::create_dir_all(&dir)?;
        let exe = dir.join("rustmesh.exe");
        let tmp = dir.join("rustmesh.exe.new");
        std::fs::write(&tmp, exe_bytes)?;
        if exe.exists() {
            let _ = std::fs::remove_file(&exe);
        }
        std::fs::rename(&tmp, &exe)?;
        let setup_copy = dir.join("rustmesh-setup.exe");
        let _ = std::fs::copy(std::env::current_exe()?, &setup_copy);
        for lnk in [start_menu_lnk()?, desktop_lnk()?] {
            if let Some(p) = lnk.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut link = mslnk::ShellLink::new(&exe).map_err(|e| anyhow::anyhow!("{e}"))?;
            link.set_working_dir(Some(dir.to_string_lossy().to_string()));
            link.set_icon_location(Some(exe.to_string_lossy().to_string()));
            link.create_lnk(&lnk).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu.create_subkey(UNINSTALL_KEY)?;
        key.set_value("DisplayName", &"RustMesh")?;
        key.set_value("DisplayVersion", &env!("CARGO_PKG_VERSION"))?;
        key.set_value("Publisher", &"RustMesh Contributors")?;
        key.set_value("DisplayIcon", &exe.to_string_lossy().to_string())?;
        key.set_value("InstallLocation", &dir.to_string_lossy().to_string())?;
        key.set_value("UninstallString", &format!("\"{}\" --uninstall", setup_copy.display()))?;
        key.set_value("NoModify", &1u32)?;
        key.set_value("NoRepair", &1u32)?;
        let size_kb = (exe_bytes.len() / 1024) as u32;
        key.set_value("EstimatedSize", &size_kb)?;
        let (proto, _) = hkcu.create_subkey(r"Software\Classes\rustmesh")?;
        proto.set_value("", &"URL:RustMesh Invite")?;
        proto.set_value("URL Protocol", &"")?;
        let (cmd, _) = hkcu.create_subkey(r"Software\Classes\rustmesh\shell\open\command")?;
        cmd.set_value("", &format!("\"{}\" \"%1\"", exe.display()))?;
        Ok(exe)
    }

    pub fn uninstall() -> Result<()> {
        for lnk in [start_menu_lnk()?, desktop_lnk()?] {
            let _ = std::fs::remove_file(lnk);
        }
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let _ = hkcu.delete_subkey_all(UNINSTALL_KEY);
        let _ = hkcu.delete_subkey_all(r"Software\Classes\rustmesh");
        let dir = install_dir()?;
        let _ = std::fs::remove_file(dir.join("rustmesh.exe"));
        // The running uninstaller cannot delete itself; schedule removal via cmd.
        let _ = std::process::Command::new("cmd")
            .args(["/C", "timeout", "/T", "2", "/NOBREAK", ">", "NUL", "&", "rmdir", "/S", "/Q"])
            .arg(&dir)
            .spawn();
        Ok(())
    }
}

#[cfg(windows)]
fn main() {
    if std::env::args().any(|a| a == "--uninstall") {
        match win::uninstall() {
            Ok(()) => win::message(
                "RustMesh was removed. Your identity vault and data in %LOCALAPPDATA%\\RustMesh\\data are kept unless you delete them.",
                false,
            ),
            Err(e) => win::message(&format!("Uninstall failed: {e:#}"), true),
        }
        return;
    }
    let result = decompress().and_then(|bytes| win::install(&bytes));
    match result {
        Ok(exe) => {
            let _ = std::process::Command::new(&exe).spawn();
        }
        Err(e) => win::message(&format!("Installation failed: {e:#}"), true),
    }
}

#[cfg(not(windows))]
fn main() {
    let payload = match decompress() {
        Ok(p) => format!("{} bytes embedded", p.len()),
        Err(e) => e.to_string(),
    };
    println!("rustmesh-setup is the Windows installer ({payload}). On Linux use packaging/linux/install.sh or `rustmesh --install`.");
}
