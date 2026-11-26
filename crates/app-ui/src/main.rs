//! RustMesh desktop application.
//!
//! ```text
//! rustmesh                 launch the GUI
//! rustmesh --install       install into the user's desktop (no root)
//! rustmesh --self-check    run the diagnostic suite and exit
//! rustmesh --version       print the version
//! rustmesh --export-icons DIR
//! rustmesh rustmesh://invite/RM-XXXX-XXXX
//! ```
#![windows_subsystem = "windows"]

mod app;
mod device_unlock;
mod i18n;
mod icons;
mod install;
mod markdown;
mod mascot;
mod media;
mod notify;
mod preview;
mod selfcheck;
mod settings;
mod theme;
mod ui;
mod view;
mod view_modals;

use std::sync::{Mutex, OnceLock};

use futures::Stream;

/// IPC lines (e.g. invite links) forwarded from secondary instances.
static IPC_RX: OnceLock<Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<String>>>> = OnceLock::new();

pub fn ipc_stream() -> impl Stream<Item = app::Message> {
    let rx = IPC_RX.get().and_then(|m| m.lock().ok().and_then(|mut g| g.take()));
    futures::stream::unfold(rx, |rx| async move {
        let mut rx = rx?;
        let line = rx.recv().await?;
        Some((app::Message::Ipc(line), Some(rx)))
    })
}

fn print_help() {
    println!("RustMesh {}\n", env!("CARGO_PKG_VERSION"));
    println!("Usage: rustmesh [--install | --self-check | --version | --export-icons DIR | rustmesh://invite/RM-XXXX-XXXX]");
}

#[cfg(windows)]
fn attach_console() {
    // The GUI subsystem has no console; attach to the parent's for CLI flags.
    unsafe extern "system" {
        fn AttachConsole(pid: u32) -> i32;
    }
    // SAFETY: AttachConsole has no memory-safety preconditions.
    unsafe {
        AttachConsole(u32::MAX);
    }
}

fn main() -> std::process::ExitCode {
    ui::clock::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first().map(String::as_str);
    if matches!(first, Some("--install" | "--self-check" | "--version" | "-V" | "--help" | "-h" | "--export-icons")) {
        #[cfg(windows)]
        attach_console();
    }
    match first {
        Some("--version" | "-V") => {
            println!("{}", mascot::ansi_logo());
            println!("  RustMesh {}", env!("CARGO_PKG_VERSION"));
            return std::process::ExitCode::SUCCESS;
        }
        Some("--help" | "-h") => {
            print_help();
            return std::process::ExitCode::SUCCESS;
        }
        Some("--self-check") => {
            return if selfcheck::run() == 0 { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE };
        }
        Some("--render-preview") => {
            let dir = args.get(1).map(std::path::PathBuf::from).unwrap_or_else(|| "preview".into());
            return match preview::run(&dir) {
                Ok(()) => std::process::ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("preview failed: {e:#}");
                    std::process::ExitCode::FAILURE
                }
            };
        }
        Some("--export-icons") => {
            let dir = args.get(1).map(std::path::PathBuf::from).unwrap_or_else(|| "assets".into());
            return match install::export_icons(&dir) {
                Ok(()) => {
                    println!("icons written to {}", dir.display());
                    std::process::ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("error: {e:#}");
                    std::process::ExitCode::FAILURE
                }
            };
        }
        Some("--install") => {
            println!("{}", mascot::ansi_logo());
            println!("  Installing RustMesh {} …", env!("CARGO_PKG_VERSION"));
            return match install::install() {
                Ok(path) => {
                    println!("\n  Done. Launch RustMesh from your application menu or run: {}", path.display());
                    std::process::ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("  install failed: {e:#}");
                    std::process::ExitCode::FAILURE
                }
            };
        }
        Some(s) if s.starts_with("--") => {
            print_help();
            return std::process::ExitCode::FAILURE;
        }
        _ => {}
    }
    let link = first.map(str::to_string);
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn,rustmesh=info".into()))
        .init();

    // Single-instance: forward invite links to an already running instance.
    {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let data = core_identity::paths::data_dir();
        let path = net_p2p::ports::ipc_path(&data, "main");
        match rt.block_on(async { net_p2p::ports::claim_ipc(&path, link.clone()).await }) {
            Ok(net_p2p::ports::IpcClaim::Forwarded) => return std::process::ExitCode::SUCCESS,
            Ok(net_p2p::ports::IpcClaim::Primary(rx)) => {
                let _ = IPC_RX.set(Mutex::new(Some(rx)));
                // The listener task lives on this runtime; keep it running on a thread.
                std::thread::spawn(move || rt.block_on(std::future::pending::<()>()));
            }
            Err(e) => tracing::warn!(error = %e, "IPC endpoint unavailable"),
        }
    }

    let icon = {
        let img = mascot::app_icon(128);
        iced::window::icon::from_rgba(img.into_raw(), 128, 128).ok()
    };
    let result = iced::application(move || app::App::new(link.clone()), app::App::update, view::view)
        .title(app::App::title)
        .theme(theme::theme())
        .subscription(app::App::subscription)
        .default_font(iced::Font::with_name("Fira Sans"))
        .antialiasing(true)
        .window(iced::window::Settings {
            size: iced::Size::new(1320.0, 820.0),
            min_size: Some(iced::Size::new(960.0, 600.0)),
            icon,
            platform_specific: iced::window::settings::PlatformSpecific {
                #[cfg(target_os = "linux")]
                application_id: "rustmesh".into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .run();
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("RustMesh failed to start the GUI: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
