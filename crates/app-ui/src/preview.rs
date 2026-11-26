//! `rustmesh --render-preview DIR`: renders real UI states headlessly to PNG with the
//! tiny-skia CPU renderer (design QA, README screenshots). Uses two real local nodes in a
//! throwaway sandbox; nothing touches the user's profile or the network.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, layout, renderer};
use iced::{Color, Point, Rectangle, Size, mouse};

use crate::app::{App, FriendsTab, Message, Modal, Screen, SettingsPage, View};
use crate::theme::c;

const W: u32 = 1320;
const H: u32 = 820;

fn render(app: &App, path: &Path) -> Result<()> {
    let mut r = iced::Renderer::Secondary(iced_tiny_skia::Renderer::new(iced::Font::with_name("Fira Sans"), iced::Pixels(16.0)));
    let theme = crate::theme::theme();
    let mut element = crate::view::view(app);
    let mut tree = Tree::new(element.as_widget());
    let node = element.as_widget_mut().layout(&mut tree, &r, &layout::Limits::new(Size::ZERO, Size::new(W as f32, H as f32)));
    let viewport = Rectangle::with_size(Size::new(W as f32, H as f32));
    // Widgets compute hover/enabled status on the first redraw event.
    {
        let mut messages: Vec<Message> = Vec::new();
        let mut shell = iced::advanced::Shell::new(&mut messages);
        let mut clipboard = iced::advanced::clipboard::Null;
        let ev = iced::Event::Window(iced::window::Event::RedrawRequested(std::time::Instant::now()));
        element.as_widget_mut().update(
            &mut tree,
            &ev,
            Layout::new(&node),
            mouse::Cursor::Unavailable,
            &r,
            &mut clipboard,
            &mut shell,
            &viewport,
        );
    }
    element.as_widget().draw(
        &tree,
        &mut r,
        &theme,
        &renderer::Style { text_color: c::TEXT },
        Layout::new(&node),
        mouse::Cursor::Unavailable,
        &viewport,
    );
    let iced::Renderer::Secondary(tiny) = &mut r else { anyhow::bail!("renderer") };
    let rgba = iced_tiny_skia::window::compositor::screenshot(
        tiny,
        &iced_tiny_skia::graphics::Viewport::with_physical_size(Size::new(W, H), 1.0),
        c::CHAT,
    );
    image::RgbaImage::from_raw(W, H, rgba).context("frame")?.save(path)?;
    println!("  rendered {}", path.display());
    Ok(())
}

fn fresh_app() -> App {
    let (mut app, _) = App::new(None);
    app.lang = crate::i18n::Language::En;
    app
}

pub fn run(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let sandbox = std::env::temp_dir().join(format!("rustmesh-preview-{}", hex::encode(core_identity::crypto::random_array::<6>())));
    std::fs::create_dir_all(&sandbox)?;
    // SAFETY-free: environment change before any threads read it in this process path.
    unsafe { std::env::set_var("RUSTMESH_HOME", &sandbox) };

    // Onboarding.
    let mut app = fresh_app();
    app.screen = Screen::Welcome;
    render(&app, &dir.join("01-welcome.png"))?;
    let id = Arc::new(core_identity::Identity::generate());
    app.screen = Screen::ShowPhrase { identity: id.clone(), confirmed: true };
    render(&app, &dir.join("02-recovery-phrase.png"))?;
    app.lang = crate::i18n::Language::Tr;
    app.screen = Screen::Unlock { password: "secret".into(), error: false, working: false };
    render(&app, &dir.join("03-unlock-tr.png"))?;

    // Two real local nodes with demo content.
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().worker_threads(2).build()?;
    let _guard = rt.enter();
    let blobs: storage_vault::SharedBlobHost = Arc::new(storage_vault::LocalDirHost::new(sandbox.join("blobs"))?);
    let dht = net_p2p::MemoryDht::default();
    let start = |nick: &str, sub: &str| -> Result<net_p2p::RustMeshNode> {
        let identity = core_identity::Identity::generate();
        let key = identity.derive_subkey("sqlcipher database key v1");
        let db = local_db::Database::open(&sandbox.join(format!("{sub}.db")), &key)?;
        let (node, _) = rt.block_on(net_p2p::RustMeshNode::start(
            identity,
            nick,
            db,
            Arc::new(dht.clone()),
            blobs.clone(),
            net_p2p::NodeConfig::local(),
        ))?;
        Ok(node)
    };
    let a = start("Ada", "a")?;
    let b = start("Bora", "b")?;
    let gid = a.create_guild("Rust Club")?;
    let general = a.guild(&gid).and_then(|g| g.channels.values().find(|c| c.name == "general").map(|c| c.id.clone())).context("general")?;
    a.upsert_role(
        &gid,
        core_guild::Role {
            id: "mods".into(),
            name: "Moderators".into(),
            color: 0xD97757,
            permissions: core_guild::Permissions::MANAGE_MESSAGES,
            hoist: true,
            position: 5,
        },
    )?;
    a.create_channel(&gid, "mod-chat", core_guild::ChannelKind::Text, None, Some("mods".into()))?;
    a.create_channel(&gid, "announcements", core_guild::ChannelKind::Text, None, None)?;
    let code = rt.block_on(a.create_invite(&gid, None, None))?;
    rt.block_on(b.join_via_invite(&code))?;
    a.grant_role(&gid, b.me(), "mods")?;
    b.set_custom_status(Some("shipping p2p".into()))?;
    let send = |n: &net_p2p::RustMeshNode, t: &str| rt.block_on(n.send_message(&general, core_guild::MessageBody::text(t)));
    send(&a, "Welcome to **Rust Club**! Everything here is end-to-end encrypted and lives only on our devices.")?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    send(&b, "this is wild — no servers at all? 😮")?;
    send(&b, "how do I add someone?")?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    send(&a, &format!("@Bora just share an invite code like `{code}` or add friends by username like `@ada`"))?;
    send(&a, "```rust\nlet node = RustMeshNode::start(identity, \"Ada\", db, dht, blobs, cfg).await?;\n```")?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    send(&b, "> no servers were harmed in the making of this chat\ncount me in")?;
    let icon = crate::mascot::app_icon_png(256);
    let att_msg = rt.block_on(a.send_attachment(&general, "rustmesh-logo.png", &icon, "new logo just dropped"))?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    let last = a.messages(&general, 20)?.into_iter().find(|m| m.author == b.me()).map(|m| m.id).context("msg")?;
    let _ = b.react(&general, &last, "🔥", true);
    let _ = a.react(&general, &last, "🔥", true);
    let _ = a.react(&general, &last, "🦀", true);
    rt.block_on(async { a.send_friend_request(&b.profile()).await })?;
    std::thread::sleep(std::time::Duration::from_millis(800));
    b.set_status(core_identity::PresenceStatus::Idle);
    std::thread::sleep(std::time::Duration::from_millis(400));

    let mut app = fresh_app();
    app.screen = Screen::Main(Box::new(crate::app::MainState::new(a.clone())));
    let _ = app.select_scope(View::Guild { guild_id: gid.clone(), channel: Some(general.clone()) });
    let att = a
        .messages(&general, 50)?
        .into_iter()
        .find(|m| m.id == att_msg)
        .and_then(|m| m.body.and_then(|b| b.attachments.first().cloned()))
        .context("attachment")?;
    let _ = app.update(Message::MediaLoaded(att.id.clone(), Ok(Arc::new(icon.clone()))));
    if let Some(m) = app.main_mut() {
        m.composer = "can't wait for voice channels".into();
    }
    render(&app, &dir.join("04-guild-chat.png"))?;

    if let Some(m) = app.main_mut() {
        m.menu = Some((last.clone(), Point::new(720.0, 330.0)));
    }
    render(&app, &dir.join("05-context-menu.png"))?;
    if let Some(m) = app.main_mut() {
        m.menu = None;
        m.modal = Some(Modal::Invite { guild_id: gid.clone(), uses: 0, expiry: 2, working: false, code: Some(code.to_string()) });
    }
    render(&app, &dir.join("06-invite.png"))?;
    if let Some(m) = app.main_mut() {
        m.modal = Some(Modal::Source(att.clone()));
    }
    render(&app, &dir.join("07-storage-origin.png"))?;
    if let Some(m) = app.main_mut() {
        m.modal = Some(Modal::ServerSettings {
            guild_id: gid.clone(),
            tab: 1,
            rename: "Rust Club".into(),
            editing: None,
            role_name: "Helpers".into(),
            role_color: crate::app::ROLE_COLORS[3],
            perms: core_guild::Permissions::KICK_MEMBERS,
            hoist: true,
        });
    }
    render(&app, &dir.join("08-server-roles.png"))?;
    if let Some(m) = app.main_mut()
        && let Some(ch) = a.guild(&gid).and_then(|g| g.channels.get(&general).cloned())
    {
        let mut modal = crate::app::channel_settings_modal(gid.clone(), &ch);
        if let Modal::ChannelSettings { name, .. } = &mut modal {
            *name = "general-chat".into();
        }
        m.modal = Some(modal);
    }
    render(&app, &dir.join("08b-channel-settings.png"))?;
    if let Some(m) = app.main_mut() {
        m.modal = None;
        m.status_picker = true;
    }
    render(&app, &dir.join("09-status-picker.png"))?;

    // Bora's side: friends page with the pending request.
    let mut app_b = fresh_app();
    app_b.lang = crate::i18n::Language::Tr;
    app_b.screen = Screen::Main(Box::new(crate::app::MainState::new(b.clone())));
    let _ = app_b.select_scope(View::Home(FriendsTab::Pending));
    render(&app_b, &dir.join("10-friends-pending-tr.png"))?;
    let _ = app_b.select_scope(View::Home(FriendsTab::Online));
    render(&app_b, &dir.join("11-friends-empty-clawd.png"))?;

    if let Some(m) = app.main_mut() {
        m.status_picker = false;
        let p = m.node.profile().profile;
        m.modal = Some(Modal::Settings {
            page: SettingsPage::Account,
            nickname: p.display_name.clone(),
            username: p.username.as_str().to_string(),
            pronouns: String::new(),
            accent: None,
            custom_status: String::new(),
            bio: String::new(),
            reveal: false,
            port_range: String::new(),
        });
    }
    render(&app, &dir.join("12-settings-account.png"))?;
    for (page, file) in [
        (SettingsPage::Profiles, "12b-settings-profiles.png"),
        (SettingsPage::Privacy, "12c-settings-privacy.png"),
        (SettingsPage::Voice, "12d-settings-voice.png"),
        (SettingsPage::Notifications, "12e-settings-notifications.png"),
    ] {
        if let Some(Modal::Settings { page: p, .. }) = app.main_mut().and_then(|m| m.modal.as_mut()) {
            *p = page;
        }
        render(&app, &dir.join(file))?;
    }
    if let Some(Modal::Settings { page, .. }) = app.main_mut().and_then(|m| m.modal.as_mut()) {
        *page = SettingsPage::Advanced;
    }
    render(&app, &dir.join("13-settings-network.png"))?;
    if let Some(Modal::Settings { page, .. }) = app.main_mut().and_then(|m| m.modal.as_mut()) {
        *page = SettingsPage::About;
    }
    render(&app, &dir.join("14-settings-about.png"))?;

    // Easter eggs.
    if let Some(m) = app.main_mut() {
        m.modal = None;
    }
    app.easter.mascot_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
    render(&app, &dir.join("15-easter-clawd.png"))?;
    app.easter.mascot_until = None;
    app.easter.party_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
    app.easter.frame = 37;
    render(&app, &dir.join("16-easter-party.png"))?;

    rt.block_on(async {
        a.shutdown().await;
        b.shutdown().await;
    });
    let _ = std::fs::remove_dir_all(&sandbox);
    let _ = Color::BLACK;
    Ok(())
}
