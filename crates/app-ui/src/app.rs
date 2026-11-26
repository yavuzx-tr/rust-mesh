//! Application state, messages and update logic.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use core_guild::{ChannelKind, GuildState, InviteCode, MessageBody, Permissions, Relationship, Role};
use core_identity::{Identity, PresenceStatus, PublicId, Username, VaultParams};
use iced::keyboard::{Key, key::Named};
use iced::widget::image::Handle as ImgHandle;
use iced::{Point, Subscription, Task};
use media_rtc::{Fps, Quality, StreamPreset};
use net_p2p::{DisplayMessage, NodeEvent, RustMeshNode};
use storage_vault::{AttachmentKind, AttachmentMeta};

use crate::i18n::{Language, S};
use crate::media::MediaSession;
use crate::notify::{Chime, Notifier};
use crate::settings::AppSettings;

/// Debug-friendly node handle for messages.
#[derive(Clone)]
pub struct NodeHandle(pub RustMeshNode);
impl std::fmt::Debug for NodeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "NodeHandle({})", self.0.me().short())
    }
}

#[derive(Clone)]
pub struct IdentityHandle(pub Arc<Identity>);
impl std::fmt::Debug for IdentityHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "IdentityHandle({})", self.0.public_id().short())
    }
}

pub enum Screen {
    Welcome,
    ShowPhrase {
        identity: Arc<Identity>,
        confirmed: bool,
    },
    Verify {
        identity: Arc<Identity>,
        positions: [usize; 3],
        inputs: [String; 3],
        error: bool,
    },
    Restore {
        phrase: String,
        error: bool,
    },
    Profile {
        identity: Arc<Identity>,
        nickname: String,
        username: String,
        username_edited: bool,
        password: String,
        confirm: String,
        error: Option<S>,
        working: bool,
    },
    Unlock {
        password: String,
        error: bool,
        working: bool,
    },
    Starting,
    StartError(String),
    Main(Box<MainState>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FriendsTab {
    Online,
    All,
    Pending,
    Blocked,
    Add,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum View {
    Home(FriendsTab),
    Dm(String),
    Guild { guild_id: String, channel: Option<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceMenu {
    Mic,
    Camera,
    Screen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Account,
    Profiles,
    Privacy,
    Appearance,
    Voice,
    Notifications,
    Keybinds,
    Storage,
    Advanced,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilePurpose {
    Attach,
    Avatar,
    Banner,
    GuildIcon,
}

pub enum Modal {
    AddServer,
    CreateServer {
        name: String,
    },
    JoinServer {
        code: String,
        working: bool,
        error: Option<String>,
    },
    Invite {
        guild_id: String,
        uses: usize,
        expiry: usize,
        working: bool,
        code: Option<String>,
    },
    CreateChannel {
        guild_id: String,
        name: String,
        voice: bool,
        category: Option<String>,
        hidden: bool,
        role: Option<String>,
    },
    CreateCategory {
        guild_id: String,
        name: String,
    },
    ServerSettings {
        guild_id: String,
        tab: usize,
        rename: String,
        /// Role being edited (`None` = creating a new role).
        editing: Option<String>,
        role_name: String,
        role_color: u32,
        perms: Permissions,
        hoist: bool,
    },
    ChannelSettings {
        guild_id: String,
        channel_id: String,
        /// 0 overview, 1 permissions, 2 invites, 3 delete.
        tab: usize,
        name: String,
        topic: iced::widget::text_editor::Content,
        slow_mode: u32,
        content: core_guild::ChannelContent,
        bitrate_kbps: u32,
        video_720: bool,
        user_limit: u32,
        confirm_delete: bool,
    },
    Profile(PublicId),
    Source(AttachmentMeta),
    ConfirmDelete {
        scope: String,
        id: String,
    },
    ConfirmLeave {
        guild_id: String,
    },
    FilePicker {
        dir: PathBuf,
        entries: Vec<(String, bool)>,
        purpose: FilePurpose,
    },
    ScreenPicker {
        sources: Vec<media_rtc::screen::CaptureSource>,
        selected: usize,
        quality: Quality,
        fps: Fps,
        error: Option<String>,
    },
    Settings {
        page: SettingsPage,
        nickname: String,
        username: String,
        pronouns: String,
        accent: Option<u32>,
        custom_status: String,
        bio: String,
        reveal: bool,
        port_range: String,
    },
    IncomingCall {
        dm_id: String,
        from: PublicId,
    },
    Lightbox {
        handle: Option<ImgHandle>,
    },
}

pub enum MediaState {
    Loading,
    Image { thumb: ImgHandle, w: u32, h: u32, bytes: Arc<Vec<u8>> },
    Video { poster: Option<ImgHandle>, bytes: Arc<Vec<u8>> },
    Ready { bytes: Arc<Vec<u8>> },
    Failed(String),
    TooLarge,
}

pub struct PlayerUi {
    pub player: media_player::VideoPlayer,
    pub frame: Option<ImgHandle>,
    pub last_pts: f64,
    pub volume: f32,
    pub muted: bool,
}

pub enum AvatarState {
    Loading,
    Ready(ImgHandle),
    Failed,
}

pub struct MainState {
    pub node: RustMeshNode,
    pub view: View,
    pub last_channel: HashMap<String, String>,
    pub guilds: Vec<GuildState>,
    pub messages: Vec<DisplayMessage>,
    pub local_notes: Vec<(i64, String)>,
    pub visible: usize,
    pub composer: String,
    pub reply_to: Option<String>,
    pub editing: Option<(String, String)>,
    pub add_friend: String,
    pub add_friend_result: Option<(bool, String)>,
    pub modal: Option<Modal>,
    pub menu: Option<(String, Point)>,
    pub guild_menu: bool,
    pub status_picker: bool,
    pub hovered: Option<String>,
    pub media: HashMap<String, MediaState>,
    pub players: HashMap<String, PlayerUi>,
    pub theater: Option<String>,
    pub avatars: HashMap<String, AvatarState>,
    pub voice: Option<MediaSession>,
    pub muted: bool,
    pub deafened: bool,
    pub drag_hover: bool,
    pub uploading: Vec<String>,
    pub emoji_open: bool,
    pub unread: HashSet<String>,
    /// Locked chats opened with the password during this run.
    pub unlocked_chats: HashSet<String>,
    pub settings_query: String,
    /// "+" role picker open in the profile card.
    pub role_picker: bool,
    /// Image pasted with Ctrl+V, waiting to be sent with the next message.
    pub pending_paste: Option<(PathBuf, ImgHandle)>,
    /// Open device chooser next to a call button, anchored at the click position.
    pub device_menu: Option<(DeviceMenu, Point)>,
    /// Spoiler / age-restricted channels the user chose to view this run.
    pub revealed_channels: HashSet<String>,
    /// Last message we sent per scope (slow mode).
    pub last_sent: HashMap<String, Instant>,
    pub chat_pw: String,
    pub chat_pw_error: bool,
    pub chat_pw_working: bool,
    pub mentions: HashMap<String, u32>,
    pub peer_volume: HashMap<PublicId, f32>,
    /// Webcam frames per voice participant (ours included).
    pub cam_frames: HashMap<PublicId, ImgHandle>,
    /// Screen-share frames per voice participant (ours included) — shown as separate tiles.
    pub screen_frames: HashMap<PublicId, ImgHandle>,
    /// Screen share shown large in the voice stage.
    pub focused_stream: Option<PublicId>,
    /// Who was sharing a screen at the last frame (for start/stop sounds).
    pub streaming_peers: std::collections::BTreeSet<PublicId>,
    pub collapsed: HashSet<String>,
    /// Participants of our voice channel last time we looked (join/leave sounds).
    pub voice_peers: std::collections::BTreeSet<PublicId>,
}

impl MainState {
    pub fn new(node: RustMeshNode) -> Self {
        let guilds = node.guilds();
        MainState {
            node,
            view: View::Home(FriendsTab::Online),
            last_channel: HashMap::new(),
            guilds,
            messages: vec![],
            local_notes: vec![],
            visible: 60,
            composer: String::new(),
            reply_to: None,
            editing: None,
            add_friend: String::new(),
            add_friend_result: None,
            modal: None,
            menu: None,
            guild_menu: false,
            status_picker: false,
            hovered: None,
            media: HashMap::new(),
            players: HashMap::new(),
            theater: None,
            avatars: HashMap::new(),
            voice: None,
            muted: false,
            deafened: false,
            drag_hover: false,
            uploading: vec![],
            emoji_open: false,
            unread: HashSet::new(),
            mentions: HashMap::new(),
            peer_volume: HashMap::new(),
            unlocked_chats: HashSet::new(),
            settings_query: String::new(),
            role_picker: false,
            pending_paste: None,
            device_menu: None,
            revealed_channels: HashSet::new(),
            last_sent: HashMap::new(),
            chat_pw: String::new(),
            chat_pw_error: false,
            chat_pw_working: false,
            cam_frames: HashMap::new(),
            screen_frames: HashMap::new(),
            focused_stream: None,
            streaming_peers: Default::default(),
            collapsed: HashSet::new(),
            voice_peers: Default::default(),
        }
    }
}

pub struct Easter {
    pub rail_clicks: Vec<Instant>,
    pub konami: usize,
    pub mascot_until: Option<Instant>,
    pub party_until: Option<Instant>,
    pub outfit: usize,
    pub frame: u64,
}

pub struct App {
    pub lang: Language,
    pub settings: AppSettings,
    pub screen: Screen,
    pub toasts: Vec<(u64, String, Instant)>,
    pub next_toast: u64,
    pub notifier: Notifier,
    pub focused: bool,
    pub cursor: Point,
    pub easter: Easter,
    pub pending_link: Option<String>,
    pub idle: core_guild::IdleDetector,
    pub auto_idle: bool,
}

#[derive(Clone, Debug)]
pub enum Toggle {
    NotifyDesktop,
    NotifyDm,
    NotifyMentions,
    NotifyFriends,
    NotifyCalls,
    NotifySounds,
    NotifyIdleSounds,
    NoiseSuppression,
    PushToTalk,
    HideLocalIp,
    UseRelays,
    MemberList,
    AskPassword,
    VoiceSounds,
}

#[derive(Clone, Debug)]
pub enum MenuAction {
    Reply,
    Edit,
    DeleteEveryone,
    DeleteMe,
    React(String),
    CopyText,
    Download(AttachmentMeta),
    Source(AttachmentMeta),
    CopyUrl(String),
    OpenUrl(String),
}

#[derive(Clone, Debug)]
pub enum Message {
    Noop,
    Tick,
    FrameTick,
    Key(Key, iced::keyboard::Modifiers, bool),
    WindowFocus(bool),
    CursorMoved(Point),
    FileHovered,
    FileHoverLeft,
    FileDropped(PathBuf),
    Link(String),
    Toast(String),
    Copy(String),
    OpenUrl(String),
    SetLanguage(Language),

    // onboarding
    GoWelcome,
    StartCreate,
    StartRestore,
    PhraseConfirmed(bool),
    PhraseNext,
    VerifyInput(usize, String),
    VerifySubmit,
    RestoreInput(String),
    RestoreSubmit,
    ProfileNick(String),
    ProfileUsername(String),
    ProfileChecked(S),
    ProfilePass(String),
    ProfileConfirm(String),
    ProfileSubmit,
    UnlockPass(String),
    UnlockSubmit,
    VaultReady(Result<(IdentityHandle, String), String>),
    AutoUnlock(Option<(IdentityHandle, String)>),
    NodeStarted(Result<NodeHandle, String>),

    // navigation
    OpenHome(FriendsTab),
    OpenDm(String),
    OpenGuild(String),
    OpenChannel(String),
    ToggleCategory(String),
    RailLogo,

    // composer & messages
    ComposerInput(String),
    ComposerSubmit,
    Sent(Result<String, String>),
    CancelReply,
    ReplyTo(String),
    ToggleEmoji,
    InsertEmoji(String),
    LoadOlder,
    Scrolled(f32),
    Hover(Option<String>),
    OpenMenu(String),
    CloseMenu,
    Menu(MenuAction),
    EditInput(String),
    EditSubmit,
    EditCancel,
    ConfirmDelete,
    React(String, String),
    Done(Result<(), String>),

    // attachments
    MediaLoaded(String, Result<Arc<Vec<u8>>, String>),
    LoadAttachment(AttachmentMeta),
    Downloaded(Result<String, String>),
    OpenLightbox(String),
    PlayerToggle(String),
    PlayerSeek(String, f32),
    PlayerVolume(String, f32),
    PlayerMute(String),
    Theater(Option<String>),
    OpenFilePicker(FilePurpose),
    PickerOpen(PathBuf),
    PickerChoose(PathBuf),

    // friends
    AddFriendInput(String),
    AddFriendSubmit,
    AddFriendResult(Result<String, String>),
    AcceptFriend(PublicId),
    RemoveFriend(PublicId),
    BlockUser(PublicId),
    UnblockUser(PublicId),
    DmUser(PublicId),
    AddFriendDirect(PublicId),

    // guild modals
    ShowAddServer,
    ShowCreateServer,
    ShowJoinServer,
    ShowInvite,
    ShowCreateChannel(Option<String>),
    ShowCreateCategory,
    ShowServerSettings,
    ShowLeave,
    ShowProfile(PublicId),
    CloseModal,
    ModalText(u8, String),
    ModalFlag(u8, bool),
    ModalPick(u8, usize),
    ModalRole(Option<String>),
    ModalCategory(Option<String>),
    CreateServerSubmit,
    JoinServerSubmit,
    Joined(Result<String, String>),
    InviteGenerate,
    InviteGenerated(Result<String, String>),
    CreateChannelSubmit,
    CreateCategorySubmit,
    LeaveConfirmed,
    RenameServer,
    CreateRoleSubmit,
    SetMemberRole(PublicId, String, bool),
    Kick(PublicId),
    Ban(PublicId),
    ToggleGuildMenu,
    ToggleMembers,

    // presence & dock
    ToggleStatusPicker,
    SetStatus(PresenceStatus),
    ToggleMute,
    ToggleDeafen,

    // voice & video
    JoinVoice(String),
    LeaveVoice,
    ToggleCamera,
    OpenScreenPicker,
    GoLive,
    ScreenReady(Result<crate::media::ScreenGrant, String>, media_rtc::StreamPreset),
    StopScreen,
    PeerVolume(PublicId, f32),
    StartCall(String),
    AcceptCall,

    // settings
    OpenSettings,
    SettingsPage(SettingsPage),
    SaveProfile,
    RevealPhrase(bool),
    SetToggle(Toggle, bool),
    SetVad(f32),
    SetGain(f32),
    SetSfxVolume(f32),
    SetOutputVolume(f32),
    SetBitrate(f32),
    SetDiskCap(u32),
    SavePortRange,
    TestNotification,
    FlushDeadDrops,
    PollDeadDrops,
    DeadDropsDone(Result<usize, String>),
    LockAndQuit,

    // network
    Node(NodeEvent),
    Ipc(String),
    AvatarLoaded(String, Result<ImgHandle, String>),
    ProfileSaveResult(Result<(), String>),
    BackupNow,
    LockChat(String),
    RelockChat(String),
    RemoveChatLock(String),
    MarkRead(String),
    ChatUnlockInput(String),
    ChatUnlockSubmit(String),
    ChatUnlockResult(String, bool),
    FocusStream(Option<PublicId>),
    BackupDone(usize),
    EditRole(Option<String>),
    DeleteRole(String),
    MoveRole(String, bool),
    Unban(PublicId),
    RevokeInviteId(String),
    ShowChannelSettings(String),
    ResetChannelSettings,
    ToggleRolePicker,
    EditMyProfile,
    PastedImage(Option<(PathBuf, ImgHandle)>),
    ClearPaste,
    OpenDeviceMenu(DeviceMenu),
    SetInputDevice(Option<String>),
    SetOutputDevice(Option<String>),
    SetCamera(String),
    SetStreamQuality(u8),
    SetStreamFps(u8),
    SettingsSearch(String),
    ChannelTab(usize),
    ChannelTopicEdit(iced::widget::text_editor::Action),
    ChannelSlowMode(u32),
    ChannelContentSet(core_guild::ChannelContent),
    ChannelVideo720(bool),
    RevealChannel(String),
    SaveChannel,
    DeleteChannelNow,
    SetAccent(Option<u32>),
    RemoveBanner,

    // easter eggs
    MascotClick,
}

const KONAMI: [&str; 10] = ["ArrowUp", "ArrowUp", "ArrowDown", "ArrowDown", "ArrowLeft", "ArrowRight", "ArrowLeft", "ArrowRight", "b", "a"];
pub const QUICK_REACTIONS: [&str; 8] = ["👍", "❤️", "😂", "😮", "😢", "🔥", "🎉", "✅"];
pub const EMOJIS: [&str; 12] = ["👍", "❤️", "😂", "😮", "😢", "🔥", "🎉", "✅", "🦀", "⭐", "⚡", "☕"];
pub fn channel_settings_modal(guild_id: String, ch: &core_guild::Channel) -> Modal {
    Modal::ChannelSettings {
        guild_id,
        channel_id: ch.id.clone(),
        tab: 0,
        name: ch.name.clone(),
        topic: iced::widget::text_editor::Content::with_text(ch.topic.as_deref().unwrap_or("")),
        slow_mode: ch.slow_mode_secs,
        content: ch.content,
        bitrate_kbps: ch.bitrate.map(|b| b / 1000).unwrap_or(64),
        video_720: ch.video_720,
        user_limit: ch.user_limit.unwrap_or(0),
        confirm_delete: false,
    }
}

pub const ROLE_COLORS: [u32; 12] =
    [0xD97757, 0xE0B04F, 0x7FB069, 0x56B6B0, 0x6A9BD1, 0x8E8BD6, 0xC97FC2, 0xD9655B, 0x3BA55C, 0x5865F2, 0xEB459E, 0x99AAB5];

/// Every role permission with its label, in display order (index + 1 = `ModalFlag` field).
pub const PERMISSION_TABLE: [(S, Permissions); 16] = [
    (S::PermAdmin, Permissions::ADMINISTRATOR),
    (S::PermManageGuild, Permissions::MANAGE_GUILD),
    (S::PermManageRoles, Permissions::MANAGE_ROLES),
    (S::PermManageChannels, Permissions::MANAGE_CHANNELS),
    (S::PermKick, Permissions::KICK_MEMBERS),
    (S::PermBan, Permissions::BAN_MEMBERS),
    (S::PermCreateInvite, Permissions::CREATE_INVITE),
    (S::PermViewChannels, Permissions::VIEW_CHANNELS),
    (S::PermSendMessages, Permissions::SEND_MESSAGES),
    (S::PermManageMessages, Permissions::MANAGE_MESSAGES),
    (S::PermAttachFiles, Permissions::ATTACH_FILES),
    (S::PermAddReactions, Permissions::ADD_REACTIONS),
    (S::PermMentionEveryone, Permissions::MENTION_EVERYONE),
    (S::PermConnect, Permissions::CONNECT_VOICE),
    (S::PermSpeak, Permissions::SPEAK),
    (S::PermStream, Permissions::STREAM),
];

fn now() -> i64 {
    core_identity::now_ms()
}

fn short_err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

async fn start_node(identity: Arc<Identity>, nickname: String, settings: AppSettings) -> Result<NodeHandle, String> {
    let identity = Identity::from_phrase(identity.phrase()).map_err(short_err)?;
    let key = identity.derive_subkey("sqlcipher database key v1");
    let path = core_identity::paths::database_path(&identity.public_id().short());
    let mut db = local_db::Database::open(&path, &key).map_err(short_err)?;
    db.set_disk_cap(settings.disk_cap_gb as u64 * 1024 * 1024 * 1024);
    let dht: net_p2p::SharedDht = match net_p2p::MainlineDht::public() {
        Ok(d) => Arc::new(d),
        Err(e) => {
            tracing::warn!(error = %e, "Mainline DHT unavailable; using an in-memory DHT for this session");
            Arc::new(net_p2p::MemoryDht::default())
        }
    };
    let blobs = Arc::new(storage_vault::HttpBlobHost::new().map_err(short_err)?);
    let transport = net_p2p::TransportConfig {
        use_relays: settings.use_relays,
        hide_local_ip: settings.hide_local_ip,
        ports: net_p2p::SmartPortAllocator::new(settings.port_range()),
        ..Default::default()
    };
    let config = net_p2p::NodeConfig { transport, ..Default::default() };
    // A fresh profile arrives as "username\ndisplay name"; later unlocks carry only the username.
    let (uname, display) = match nickname.split_once('\n') {
        Some((u, d)) => (u.to_string(), Some(d.to_string())),
        None => (nickname, None),
    };
    let (node, _rx) = RustMeshNode::start(identity, &uname, db, dht, blobs, config).await.map_err(short_err)?;
    if let Some(d) = display.filter(|d| *d != node.profile().profile.display_name) {
        let _ = node.set_display_name(&d);
    }
    node.set_status(settings.status);
    let n = node.clone();
    tokio::spawn(async move {
        n.publish_to_dht().await;
        let _ = n.poll_dead_drops().await;
    });
    Ok(NodeHandle(node))
}

fn list_dir(dir: &std::path::Path) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .map(|e| (e.file_name().to_string_lossy().to_string(), e.path().is_dir()))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|a| (!a.1, a.0.to_lowercase()));
    v
}

/// Circular-mask an avatar/icon image to 128×128.
/// Read an image from the system clipboard (Wayland or X11), save it as PNG in the temp
/// directory and return its path plus a preview thumbnail.
pub async fn clipboard_image() -> Option<(PathBuf, ImgHandle)> {
    tokio::task::spawn_blocking(|| {
        let mut cb = arboard::Clipboard::new().ok()?;
        let img = cb.get_image().ok()?;
        let (w, h) = (img.width as u32, img.height as u32);
        let buf = image::RgbaImage::from_raw(w, h, img.bytes.into_owned())?;
        let dir = std::env::temp_dir().join("rustmesh-paste");
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join(format!("pasted-{}.png", now()));
        buf.save_with_format(&path, image::ImageFormat::Png).ok()?;
        let thumb = image::DynamicImage::ImageRgba8(buf).thumbnail(240, 160).to_rgba8();
        let (tw, th) = thumb.dimensions();
        Some((path, ImgHandle::from_rgba(tw, th, thumb.into_raw())))
    })
    .await
    .ok()
    .flatten()
}

pub fn circle_image(bytes: &[u8], size: u32) -> Result<ImgHandle, String> {
    let img = image::load_from_memory(bytes).map_err(short_err)?;
    let img = img.resize_to_fill(size, size, image::imageops::FilterType::Lanczos3).to_rgba8();
    let mut out = img.clone();
    let r = size as f32 / 2.0;
    for (x, y, p) in out.enumerate_pixels_mut() {
        let d = ((x as f32 + 0.5 - r).powi(2) + (y as f32 + 0.5 - r).powi(2)).sqrt();
        let a = (r - d + 0.5).clamp(0.0, 1.0);
        p.0[3] = (p.0[3] as f32 * a) as u8;
    }
    Ok(ImgHandle::from_rgba(size, size, out.into_raw()))
}

fn thumbnail(bytes: &[u8], max_w: u32, max_h: u32) -> Option<(ImgHandle, u32, u32)> {
    let img = image::load_from_memory(bytes).ok()?;
    let t = img.thumbnail(max_w, max_h).to_rgba8();
    let (w, h) = t.dimensions();
    Some((ImgHandle::from_rgba(w, h, t.into_raw()), w, h))
}

fn downloads_dir() -> PathBuf {
    directories::UserDirs::new().and_then(|u| u.download_dir().map(|p| p.to_path_buf())).unwrap_or_else(std::env::temp_dir)
}

fn unique_path(dir: &std::path::Path, name: &str) -> PathBuf {
    let safe: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '\0') { '_' } else { c }).collect();
    let mut p = dir.join(&safe);
    let (stem, ext) = match safe.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (safe.clone(), String::new()),
    };
    let mut i = 1;
    while p.exists() {
        p = dir.join(format!("{stem} ({i}){ext}"));
        i += 1;
    }
    p
}

pub fn open_external(url: &str) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

impl App {
    pub fn new(pending_link: Option<String>) -> (Self, Task<Message>) {
        let settings = AppSettings::load();
        let screen = if core_identity::paths::vault_path().exists() {
            Screen::Unlock { password: String::new(), error: false, working: false }
        } else {
            Screen::Welcome
        };
        let notifier = Notifier::default();
        notifier.set_volume(settings.sfx_volume);
        let app = Self {
            lang: settings.language(),
            settings,
            screen,
            toasts: Vec::new(),
            next_toast: 1,
            notifier,
            focused: true,
            cursor: Point::ORIGIN,
            easter: Easter { rail_clicks: vec![], konami: 0, mascot_until: None, party_until: None, outfit: 0, frame: 0 },
            pending_link,
            idle: core_guild::IdleDetector::new(5 * 60_000, now()),
            auto_idle: false,
        };
        // Remembered device: unlock silently, falling back to the password screen.
        if matches!(app.screen, Screen::Unlock { .. }) && app.settings.remember_device && crate::device_unlock::is_remembered() {
            let mut app = app;
            app.screen = Screen::Starting;
            let task = Task::perform(crate::device_unlock::try_unlock(), |r| {
                Message::AutoUnlock(r.map(|u| (IdentityHandle(Arc::new(u.identity)), u.nickname)))
            });
            return (app, task);
        }
        let focus = iced::widget::operation::focus("unlock-password");
        (app, focus)
    }

    pub fn t(&self, s: S) -> &'static str {
        self.lang.t(s)
    }

    pub fn f(&self, s: S, args: &[(&str, &str)]) -> String {
        self.lang.f(s, args)
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        let id = self.next_toast;
        self.next_toast += 1;
        self.toasts.push((id, msg.into(), Instant::now()));
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn main(&self) -> Option<&MainState> {
        match &self.screen {
            Screen::Main(m) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn main_mut(&mut self) -> Option<&mut MainState> {
        match &mut self.screen {
            Screen::Main(m) => Some(m),
            _ => None,
        }
    }

    pub fn title(&self) -> String {
        match &self.screen {
            Screen::Main(m) => {
                let unread = m.unread.len();
                if unread > 0 { format!("({unread}) RustMesh") } else { "RustMesh".into() }
            }
            _ => "RustMesh".into(),
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            iced::time::every(Duration::from_secs(1)).map(|_| Message::Tick),
            iced::event::listen_with(|event, _status, _window| match event {
                iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }) => Some(Message::Key(key, modifiers, true)),
                iced::Event::Keyboard(iced::keyboard::Event::KeyReleased { key, modifiers, .. }) => {
                    Some(Message::Key(key, modifiers, false))
                }
                iced::Event::Window(iced::window::Event::Focused) => Some(Message::WindowFocus(true)),
                iced::Event::Window(iced::window::Event::Unfocused) => Some(Message::WindowFocus(false)),
                iced::Event::Window(iced::window::Event::FileHovered(_)) => Some(Message::FileHovered),
                iced::Event::Window(iced::window::Event::FilesHoveredLeft) => Some(Message::FileHoverLeft),
                iced::Event::Window(iced::window::Event::FileDropped(p)) => Some(Message::FileDropped(p)),
                iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => Some(Message::CursorMoved(position)),
                _ => None,
            }),
            Subscription::run(crate::ipc_stream),
        ];
        if let Screen::Main(m) = &self.screen {
            subs.push(Subscription::run_with(NodeKey(m.node.clone()), node_stream));
            let animating = !m.players.is_empty() && m.players.values().any(|p| p.player.is_playing());
            if animating || m.voice.is_some() || self.easter.party_until.is_some() || self.easter.mascot_until.is_some() {
                subs.push(iced::time::every(Duration::from_millis(40)).map(|_| Message::FrameTick));
            }
        }
        Subscription::batch(subs)
    }

    // ------------------------------------------------------------------ update

    pub fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Noop => Task::none(),
            Message::Toast(s) => {
                self.toast(s);
                Task::none()
            }
            Message::Copy(s) => {
                self.toast(self.t(S::Copied));
                iced::clipboard::write(s)
            }
            Message::OpenUrl(u) => {
                open_external(&u);
                Task::none()
            }
            Message::Link(u) => {
                open_external(&u);
                Task::none()
            }
            Message::SetLanguage(l) => {
                self.lang = l;
                self.settings.language = Some(l);
                self.settings.save();
                Task::none()
            }
            Message::WindowFocus(f) => {
                self.focused = f;
                Task::none()
            }
            Message::CursorMoved(p) => {
                self.cursor = p;
                self.idle.activity(now());
                Task::none()
            }
            Message::Tick => self.on_tick(),
            Message::FrameTick => self.on_frame(),
            Message::Key(key, mods, pressed) => self.on_key(key, mods, pressed),
            Message::MascotClick => {
                self.easter.outfit = (self.easter.outfit + 1).min(1000);
                Task::none()
            }
            Message::Ipc(line) => {
                self.pending_link = Some(line);
                self.apply_pending_link();
                Task::none()
            }
            m @ (Message::GoWelcome
            | Message::StartCreate
            | Message::StartRestore
            | Message::PhraseConfirmed(_)
            | Message::PhraseNext
            | Message::VerifyInput(..)
            | Message::VerifySubmit
            | Message::RestoreInput(_)
            | Message::RestoreSubmit
            | Message::ProfileNick(_)
            | Message::ProfileUsername(_)
            | Message::ProfileChecked(_)
            | Message::ProfilePass(_)
            | Message::ProfileConfirm(_)
            | Message::ProfileSubmit
            | Message::UnlockPass(_)
            | Message::UnlockSubmit
            | Message::VaultReady(_)
            | Message::AutoUnlock(_)
            | Message::NodeStarted(_)) => self.update_onboarding(m),
            other => self.update_main(other),
        }
    }

    fn update_onboarding(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::GoWelcome => self.screen = Screen::Welcome,
            Message::StartCreate => self.screen = Screen::ShowPhrase { identity: Arc::new(Identity::generate()), confirmed: false },
            Message::StartRestore => self.screen = Screen::Restore { phrase: String::new(), error: false },
            Message::PhraseConfirmed(v) => {
                if let Screen::ShowPhrase { confirmed, .. } = &mut self.screen {
                    *confirmed = v;
                }
            }
            Message::PhraseNext => {
                if let Screen::ShowPhrase { identity, confirmed: true } = &self.screen {
                    let r = core_identity::crypto::random_array::<3>();
                    let mut positions = [r[0] as usize % 4, 4 + r[1] as usize % 4, 8 + r[2] as usize % 4];
                    positions.sort();
                    self.screen = Screen::Verify { identity: identity.clone(), positions, inputs: Default::default(), error: false };
                }
            }
            Message::VerifyInput(i, s) => {
                if let Screen::Verify { inputs, error, .. } = &mut self.screen {
                    inputs[i] = s;
                    *error = false;
                }
            }
            Message::VerifySubmit => {
                if let Screen::Verify { identity, positions, inputs, error } = &mut self.screen {
                    let words = identity.words();
                    let ok = positions.iter().zip(inputs.iter()).all(|(p, w)| words[*p] == w.trim().to_lowercase());
                    if ok {
                        let identity = identity.clone();
                        self.screen = Screen::Profile {
                            identity,
                            nickname: String::new(),
                            username: String::new(),
                            username_edited: false,
                            password: String::new(),
                            confirm: String::new(),
                            error: None,
                            working: false,
                        };
                        return iced::widget::operation::focus("profile-nick");
                    }
                    *error = true;
                }
            }
            Message::RestoreInput(s) => {
                if let Screen::Restore { phrase, error } = &mut self.screen {
                    *phrase = s;
                    *error = false;
                }
            }
            Message::RestoreSubmit => {
                if let Screen::Restore { phrase, error } = &mut self.screen {
                    match Identity::from_phrase(phrase) {
                        Ok(id) => {
                            self.screen = Screen::Profile {
                                identity: Arc::new(id),
                                nickname: String::new(),
                                username: String::new(),
                                username_edited: false,
                                password: String::new(),
                                confirm: String::new(),
                                error: None,
                                working: false,
                            };
                        }
                        Err(_) => *error = true,
                    }
                }
            }
            Message::ProfileNick(s) => {
                if let Screen::Profile { nickname, username, username_edited, error, .. } = &mut self.screen {
                    if !*username_edited {
                        *username = if s.trim().is_empty() { String::new() } else { Username::suggest(&s) };
                    }
                    *nickname = s;
                    *error = None;
                }
            }
            Message::ProfileUsername(s) => {
                if let Screen::Profile { username, username_edited, error, .. } = &mut self.screen {
                    *username = s.trim().trim_start_matches('@').to_lowercase();
                    *username_edited = true;
                    *error = None;
                }
            }
            Message::ProfileChecked(err) => {
                if let Screen::Profile { error, working, .. } = &mut self.screen {
                    *working = false;
                    *error = Some(err);
                }
            }
            Message::ProfilePass(s) => {
                if let Screen::Profile { password, error, .. } = &mut self.screen {
                    *password = s;
                    *error = None;
                }
            }
            Message::ProfileConfirm(s) => {
                if let Screen::Profile { confirm, error, .. } = &mut self.screen {
                    *confirm = s;
                    *error = None;
                }
            }
            Message::ProfileSubmit => {
                if let Screen::Profile { identity, nickname, username, password, confirm, error, working, .. } = &mut self.screen {
                    if *working {
                        return Task::none();
                    }
                    let display = nickname.trim().to_string();
                    let parsed = username.parse::<Username>();
                    *error = if core_identity::validate_display_name(&display).is_err() {
                        Some(S::NicknameInvalid)
                    } else if parsed.is_err() {
                        Some(S::UsernameInvalid)
                    } else if password.chars().count() < 8 {
                        Some(S::PasswordTooShort)
                    } else if password != confirm {
                        Some(S::PasswordMismatch)
                    } else {
                        None
                    };
                    let Ok(user) = parsed else { return Task::none() };
                    if error.is_some() {
                        return Task::none();
                    }
                    *working = true;
                    let id = identity.clone();
                    let pw = password.clone();
                    return Task::perform(
                        async move {
                            // Best-effort availability check on the public DHT.
                            let me = id.public_id();
                            let u2 = user.clone();
                            let taken = tokio::time::timeout(std::time::Duration::from_secs(12), async move {
                                let dht = net_p2p::MainlineDht::public().ok()?;
                                let owner = net_p2p::dht::username_owner(&dht, &u2).await?;
                                Some(owner.profile.pubkey != me)
                            })
                            .await
                            .ok()
                            .flatten()
                            .unwrap_or(false);
                            if taken {
                                return Err(S::UsernameTaken);
                            }
                            let id2 = id.clone();
                            let uname = user.as_str().to_string();
                            let u3 = uname.clone();
                            tokio::task::spawn_blocking(move || {
                                core_identity::write_vault_file(&core_identity::paths::vault_path(), &id2, &u3, &pw, VaultParams::default())
                            })
                            .await
                            .map_err(|_| S::VaultWriteFailed)?
                            .map_err(|_| S::VaultWriteFailed)?;
                            Ok((IdentityHandle(id), format!("{uname}\n{display}")))
                        },
                        |r: Result<(IdentityHandle, String), S>| match r {
                            Ok(v) => Message::VaultReady(Ok(v)),
                            Err(e) => Message::ProfileChecked(e),
                        },
                    );
                }
            }
            Message::UnlockPass(s) => {
                if let Screen::Unlock { password, error, .. } = &mut self.screen {
                    *password = s;
                    *error = false;
                }
            }
            Message::UnlockSubmit => {
                if let Screen::Unlock { password, working, .. } = &mut self.screen {
                    if *working {
                        return Task::none();
                    }
                    *working = true;
                    let pw = password.clone();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || core_identity::read_vault_file(&core_identity::paths::vault_path(), &pw))
                                .await
                                .map_err(short_err)?
                                .map(|u| (IdentityHandle(Arc::new(u.identity)), u.nickname))
                                .map_err(short_err)
                        },
                        Message::VaultReady,
                    );
                }
            }
            Message::VaultReady(Ok((id, nick))) => {
                self.screen = Screen::Starting;
                let settings = self.settings.clone();
                let start = Task::perform(start_node(id.0.clone(), nick.clone(), settings), Message::NodeStarted);
                if !self.settings.remember_device {
                    return start;
                }
                let (identity, n) = (id.0, nick);
                let remember =
                    Task::perform(async move { crate::device_unlock::remember(&identity, &n).await.map_err(|e| e.to_string()) }, |r| {
                        if let Err(e) = r {
                            tracing::warn!(error = %e, "could not remember this device");
                        }
                        Message::Noop
                    });
                return Task::batch([start, remember]);
            }
            Message::AutoUnlock(Some((id, nick))) => {
                self.screen = Screen::Starting;
                let settings = self.settings.clone();
                return Task::perform(start_node(id.0, nick, settings), Message::NodeStarted);
            }
            Message::AutoUnlock(None) => {
                self.screen = Screen::Unlock { password: String::new(), error: false, working: false };
                return iced::widget::operation::focus("unlock-password");
            }
            Message::VaultReady(Err(_)) => match &mut self.screen {
                Screen::Unlock { error, working, .. } => {
                    *error = true;
                    *working = false;
                }
                Screen::Profile { working, .. } => {
                    *working = false;
                    self.toast(self.f(S::ErrorGeneric, &[("e", "vault")]));
                }
                _ => {}
            },
            Message::NodeStarted(Ok(NodeHandle(node))) => {
                self.screen = Screen::Main(Box::new(MainState::new(node)));
                self.idle = core_guild::IdleDetector::new(self.settings.auto_idle_minutes.max(1) as i64 * 60_000, now());
                self.apply_pending_link();
            }
            Message::NodeStarted(Err(e)) => self.screen = Screen::StartError(e),
            _ => {}
        }
        Task::none()
    }

    fn apply_pending_link(&mut self) {
        let Some(link) = self.pending_link.clone() else { return };
        if let Ok(code) = link.parse::<InviteCode>()
            && let Some(m) = self.main_mut()
        {
            m.modal = Some(Modal::JoinServer { code: code.to_string(), working: false, error: None });
            self.pending_link = None;
        }
    }

    fn on_tick(&mut self) -> Task<Message> {
        self.toasts.retain(|(_, _, at)| at.elapsed() < Duration::from_secs(5));
        if self.easter.mascot_until.is_some_and(|t| Instant::now() > t) {
            self.easter.mascot_until = None;
        }
        if self.easter.party_until.is_some_and(|t| Instant::now() > t) {
            self.easter.party_until = None;
        }
        let chosen = self.settings.status;
        let effective = self.idle.effective(chosen, now());
        let Screen::Main(m) = &mut self.screen else { return Task::none() };
        // Automatic Idle after inactivity (and back to Online on activity).
        if effective == PresenceStatus::Idle && chosen == PresenceStatus::Online && !self.auto_idle {
            self.auto_idle = true;
            m.node.set_status(PresenceStatus::Idle);
        } else if self.auto_idle && effective == PresenceStatus::Online {
            self.auto_idle = false;
            m.node.set_status(PresenceStatus::Online);
        }
        // Fetch public avatars and guild icons we have not loaded yet.
        let mut urls: Vec<String> = Vec::new();
        let mut pks: Vec<PublicId> = vec![m.node.me()];
        pks.extend(m.node.friends().entries.keys().copied());
        if let View::Guild { guild_id, .. } = &m.view
            && let Some(g) = m.guilds.iter().find(|g| &g.guild_id == guild_id)
        {
            pks.extend(g.members.keys().copied());
        }
        for d in m.node.dms() {
            pks.extend(d.peers);
        }
        let mut banners: Vec<String> = Vec::new();
        for pk in pks {
            if let Some(p) = m.node.known_profile(&pk) {
                urls.extend(p.profile.avatar_url);
                banners.extend(p.profile.banner_url);
            }
        }
        urls.extend(m.guilds.iter().filter_map(|g| g.icon_url.clone()));
        let mut tasks = Vec::new();
        for url in banners {
            if m.avatars.contains_key(&url) {
                continue;
            }
            m.avatars.insert(url.clone(), AvatarState::Loading);
            let u = url.clone();
            tasks.push(Task::perform(
                async move {
                    let host = storage_vault::HttpBlobHost::new().map_err(short_err)?;
                    let bytes = host.download(&u, 4 * 1024 * 1024).await.map_err(short_err)?;
                    tokio::task::spawn_blocking(move || {
                        let img = image::load_from_memory(&bytes).map_err(short_err)?.to_rgba8();
                        let (w, h) = img.dimensions();
                        Ok(ImgHandle::from_rgba(w, h, img.into_raw()))
                    })
                    .await
                    .map_err(short_err)?
                },
                move |r| Message::AvatarLoaded(url.clone(), r),
            ));
        }
        for url in urls {
            if m.avatars.contains_key(&url) || url.starts_with("rustmesh-local://") {
                continue;
            }
            m.avatars.insert(url.clone(), AvatarState::Loading);
            let u = url.clone();
            tasks.push(Task::perform(
                async move {
                    let host = storage_vault::HttpBlobHost::new().map_err(short_err)?;
                    let bytes = host.download(&u, 2 * 1024 * 1024).await.map_err(short_err)?;
                    tokio::task::spawn_blocking(move || circle_image(&bytes, 128)).await.map_err(short_err)?
                },
                move |r| Message::AvatarLoaded(url.clone(), r),
            ));
        }
        Task::batch(tasks)
    }

    fn on_frame(&mut self) -> Task<Message> {
        self.easter.frame = self.easter.frame.wrapping_add(1);
        let Screen::Main(m) = &mut self.screen else { return Task::none() };
        for p in m.players.values_mut() {
            if let Some(f) = p.player.current_frame()
                && ((f.pts - p.last_pts).abs() > 1e-6 || p.frame.is_none())
            {
                p.last_pts = f.pts;
                p.frame = Some(ImgHandle::from_rgba(f.width, f.height, f.rgba.as_ref().clone()));
            }
        }
        if let Some(v) = &m.voice {
            let members = m.node.voice_members(&v.channel);
            let me = m.node.me();
            let img = |f: &crate::media::VideoFrame| ImgHandle::from_rgba(f.width, f.height, f.rgba.as_ref().clone());
            let mut cams = HashMap::new();
            let mut screens = HashMap::new();
            for pk in members {
                if pk == me {
                    if let Some(f) = v.local_camera.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
                        cams.insert(pk, img(f));
                    }
                    if let Some(f) = v.local_screen.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
                        screens.insert(pk, img(f));
                    }
                    continue;
                }
                // Streams a peer turned off show nothing (the avatar comes back), not a frozen frame.
                let (cam_on, screen_on) = m.node.voice_media(&pk);
                if cam_on && let Some(f) = v.camera_frame(&pk) {
                    cams.insert(pk, img(&f));
                }
                if screen_on && let Some(f) = v.screen_frame(&pk) {
                    screens.insert(pk, img(&f));
                }
            }
            // Screen share start/stop sounds (ours and others').
            let now: std::collections::BTreeSet<PublicId> = screens.keys().copied().collect();
            let started = now.difference(&m.streaming_peers).count();
            let stopped = m.streaming_peers.difference(&now).count();
            let sounds = self.settings.voice_sounds;
            if !sounds {
            } else if started > 0 {
                self.notifier.play(Chime::StreamStart);
            } else if stopped > 0 {
                self.notifier.play(Chime::StreamStop);
            }
            if m.focused_stream.is_some_and(|f| !now.contains(&f)) {
                m.focused_stream = None;
            }
            m.streaming_peers = now;
            m.cam_frames = cams;
            m.screen_frames = screens;
        }
        Task::none()
    }

    fn on_key(&mut self, key: Key, mods: iced::keyboard::Modifiers, pressed: bool) -> Task<Message> {
        self.idle.activity(now());
        if pressed {
            let name = match &key {
                Key::Named(n) => format!("{n:?}"),
                Key::Character(c) => c.to_string().to_lowercase(),
                _ => String::new(),
            };
            if KONAMI[self.easter.konami] == name {
                self.easter.konami += 1;
                if self.easter.konami == KONAMI.len() {
                    self.easter.konami = 0;
                    self.easter.party_until = Some(Instant::now() + Duration::from_secs(12));
                    self.toast(self.t(S::MascotParty));
                    self.notifier.play(Chime::FriendRequest);
                }
            } else {
                self.easter.konami = usize::from(KONAMI[0] == name);
            }
        }
        if let Key::Named(Named::F9) = key {
            if let Some(v) = self.main().and_then(|m| m.voice.as_ref()) {
                v.set_ptt(pressed);
            }
            return Task::none();
        }
        if !pressed {
            return Task::none();
        }
        // Ctrl+V with an image on the clipboard attaches it (text paste is left to the input).
        if let Key::Character(c) = &key
            && c.as_str().eq_ignore_ascii_case("v")
            && mods.command()
            && self.main().is_some_and(|m| matches!(m.view, View::Dm(_) | View::Guild { channel: Some(_), .. }) && m.modal.is_none())
        {
            return Task::perform(clipboard_image(), Message::PastedImage);
        }
        if let Key::Named(Named::Escape) = key
            && let Some(m) = self.main_mut()
            && m.menu.take().is_none()
            && !std::mem::take(&mut m.status_picker)
            && !std::mem::take(&mut m.guild_menu)
            && !std::mem::take(&mut m.emoji_open)
            && m.theater.take().is_none()
        {
            m.modal = None;
            m.editing = None;
            m.reply_to = None;
        }
        if mods.control()
            && let Key::Character(c) = &key
            && c.as_str() == ","
        {
            return self.update(Message::OpenSettings);
        }
        Task::none()
    }

    pub(crate) fn refresh_messages(&mut self) -> Task<Message> {
        let Some(m) = self.main_mut() else { return Task::none() };
        let scope = match &m.view {
            View::Dm(d) => Some(d.clone()),
            View::Guild { channel: Some(c), .. } => Some(c.clone()),
            _ => None,
        };
        let Some(scope) = scope else {
            m.messages.clear();
            return Task::none();
        };
        m.messages = m.node.messages(&scope, m.visible).unwrap_or_default();
        // Kick off attachment downloads for inline media.
        let mut tasks = Vec::new();
        for msg in &m.messages {
            let Some(body) = &msg.body else { continue };
            for a in &body.attachments {
                if m.media.contains_key(&a.id) {
                    continue;
                }
                let inline = matches!(a.kind, AttachmentKind::Image | AttachmentKind::Video);
                if !inline {
                    continue;
                }
                if a.encrypted_size > 64 * 1024 * 1024 {
                    m.media.insert(a.id.clone(), MediaState::TooLarge);
                    continue;
                }
                m.media.insert(a.id.clone(), MediaState::Loading);
                let node = m.node.clone();
                let meta = a.clone();
                let id = a.id.clone();
                tasks
                    .push(Task::perform(async move { node.download_attachment(&meta).await.map(Arc::new).map_err(short_err) }, move |r| {
                        Message::MediaLoaded(id.clone(), r)
                    }));
            }
        }
        Task::batch(tasks)
    }

    fn current_scope(&self) -> Option<String> {
        let m = self.main()?;
        match &m.view {
            View::Dm(d) => Some(d.clone()),
            View::Guild { channel: Some(c), .. } => Some(c.clone()),
            _ => None,
        }
    }

    fn current_guild(&self) -> Option<String> {
        match &self.main()?.view {
            View::Guild { guild_id, .. } => Some(guild_id.clone()),
            _ => None,
        }
    }

    pub(crate) fn select_scope(&mut self, view: View) -> Task<Message> {
        if let Some(m) = self.main_mut() {
            let scope = match &view {
                View::Dm(d) => Some(d.clone()),
                View::Guild { channel: Some(c), .. } => Some(c.clone()),
                _ => None,
            };
            if let (View::Guild { guild_id, channel: Some(c) }, true) = (&view, true) {
                m.last_channel.insert(guild_id.clone(), c.clone());
            }
            if let Some(s) = &scope {
                m.unread.remove(s);
                m.mentions.remove(s);
            }
            m.view = view;
            m.visible = 60;
            m.reply_to = None;
            m.editing = None;
            m.menu = None;
            m.guild_menu = false;
            m.local_notes.clear();
            m.players.clear();
            m.theater = None;
        }
        Task::batch([self.refresh_messages(), iced::widget::operation::focus("composer"), iced::widget::operation::snap_to_end("chat")])
    }

    fn handle_node_event(&mut self, ev: NodeEvent) -> Task<Message> {
        let scope_now = self.current_scope();
        let focused = self.focused;
        let status = self.settings.status;
        let Some(m) = self.main_mut() else { return Task::none() };
        match ev {
            NodeEvent::MessagesChanged { scope } | NodeEvent::MessageDeleted { scope, .. } => {
                if scope_now.as_deref() == Some(scope.as_str()) {
                    return self.refresh_messages();
                }
                m.unread.insert(scope);
            }
            NodeEvent::GuildUpdated(_) | NodeEvent::GuildJoined(_) => {
                m.guilds = m.node.guilds();
                if let View::Guild { guild_id, channel } = &m.view {
                    if !m.guilds.iter().any(|g| &g.guild_id == guild_id) {
                        m.view = View::Home(FriendsTab::Online);
                    } else if let Some(c) = channel {
                        let exists = m.guilds.iter().any(|g| g.channels.contains_key(c));
                        if !exists {
                            m.view = View::Guild { guild_id: guild_id.clone(), channel: None };
                        }
                    }
                }
            }
            NodeEvent::Notify(n) => {
                let on_scope = focused && n.scope.is_some() && n.scope == scope_now;
                let (popup, chime) = Notifier::decide(n.kind, &self.settings, status, on_scope);
                if let Some(s) = &n.scope
                    && (n.kind == net_p2p::NotifyKind::Mention || n.kind == net_p2p::NotifyKind::DirectMessage)
                {
                    *self.main_mut().map(|m| m.mentions.entry(s.clone()).or_insert(0)).unwrap_or(&mut 0) += 1;
                }
                if let Some(c) = chime {
                    self.notifier.play(c);
                }
                if popup {
                    let title = match n.kind {
                        net_p2p::NotifyKind::DirectMessage => self.f(S::NewDm, &[("name", &n.title)]),
                        net_p2p::NotifyKind::Mention => self.f(S::Mentioned, &[("name", &n.title)]),
                        net_p2p::NotifyKind::FriendRequest => self.f(S::FriendRequestNotif, &[("name", &n.title)]),
                        net_p2p::NotifyKind::IncomingCall => self.f(S::IncomingCall, &[("name", &n.title)]),
                    };
                    let body = if n.scope.as_deref().is_some_and(|s| self.is_chat_locked(s)) {
                        self.t(S::LockedChatNotice).to_string()
                    } else {
                        n.body
                    };
                    return Task::perform(crate::notify::desktop(title, body), |_| Message::Noop);
                }
            }
            NodeEvent::IncomingCall { dm_id, from, .. } => {
                if m.modal.is_none() {
                    m.modal = Some(Modal::IncomingCall { dm_id, from });
                }
            }
            NodeEvent::DeadDropDelivered { bundles } => {
                let s = self.f(S::OfflineDelivered, &[("n", &bundles.to_string())]);
                self.toast(s);
            }
            // Join/leave sounds when others enter or leave *our* voice channel.
            NodeEvent::VoiceChanged { channel } if m.voice.as_ref().is_some_and(|v| v.channel == channel) => {
                let now: std::collections::BTreeSet<PublicId> = m.node.voice_members(&channel).into_iter().collect();
                let joined = now.difference(&m.voice_peers).count();
                let left = m.voice_peers.difference(&now).count();
                m.voice_peers = now;
                if status != PresenceStatus::DoNotDisturb && self.settings.voice_sounds {
                    if joined > 0 {
                        self.notifier.play(Chime::Join);
                    } else if left > 0 {
                        self.notifier.play(Chime::Leave);
                    }
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn update_main(&mut self, message: Message) -> Task<Message> {
        let lang = self.lang;
        if let Message::Node(ev) = message {
            return self.handle_node_event(ev);
        }
        if let Message::AvatarLoaded(url, r) = message {
            if let Some(m) = self.main_mut() {
                m.avatars.insert(url, r.map(AvatarState::Ready).unwrap_or(AvatarState::Failed));
            }
            return Task::none();
        }
        if matches!(message, Message::OpenSettings) {
            let port_range = self.settings.port_range.clone();
            if let Some(m) = self.main_mut() {
                let p = m.node.profile().profile;
                m.modal = Some(Modal::Settings {
                    page: SettingsPage::Account,
                    nickname: p.display_name.clone(),
                    username: p.username.as_str().to_string(),
                    pronouns: p.pronouns.clone().unwrap_or_default(),
                    accent: p.accent_color,
                    custom_status: p.custom_status.unwrap_or_default(),
                    bio: p.bio.unwrap_or_default(),
                    reveal: false,
                    port_range,
                });
            }
            return Task::none();
        }
        if let Message::SetToggle(t, v) = &message {
            let s = &mut self.settings;
            match t {
                Toggle::NotifyDesktop => s.notify_desktop = *v,
                Toggle::NotifyDm => s.notify_dm = *v,
                Toggle::NotifyMentions => s.notify_mentions = *v,
                Toggle::NotifyFriends => s.notify_friend_requests = *v,
                Toggle::NotifyCalls => s.notify_calls = *v,
                Toggle::NotifySounds => s.notify_sounds = *v,
                Toggle::NotifyIdleSounds => s.notify_idle_sounds = *v,
                Toggle::NoiseSuppression => s.voice.noise_suppression = *v,
                Toggle::PushToTalk => s.voice.push_to_talk = *v,
                Toggle::HideLocalIp => s.hide_local_ip = *v,
                Toggle::UseRelays => s.use_relays = *v,
                Toggle::MemberList => s.show_member_list = *v,
                Toggle::AskPassword => s.remember_device = !*v,
                Toggle::VoiceSounds => s.voice_sounds = *v,
            }
            s.save();
            if let Toggle::AskPassword = t {
                let ask = *v;
                let who =
                    self.main().map(|m| (m.node.identity().phrase().to_string(), m.node.profile().profile.username.as_str().to_string()));
                return Task::perform(
                    async move {
                        if ask {
                            crate::device_unlock::forget().await;
                        } else if let Some((phrase, nick)) = who
                            && let Ok(id) = Identity::from_phrase(&phrase)
                        {
                            let _ = crate::device_unlock::remember(&id, &nick).await;
                        }
                    },
                    |_| Message::Noop,
                );
            }
            let voice = s.voice.clone();
            if let Some(v) = self.main().and_then(|m| m.voice.as_ref()) {
                v.update_settings(voice);
            }
            return Task::none();
        }
        match message {
            Message::SetVad(db) => {
                self.settings.voice.vad_threshold_db = db;
                self.settings.save();
                let vs = self.settings.voice.clone();
                if let Some(v) = self.main().and_then(|m| m.voice.as_ref()) {
                    v.update_settings(vs);
                }
                return Task::none();
            }
            Message::SetSfxVolume(v) => {
                self.settings.sfx_volume = v;
                self.notifier.set_volume(v);
                self.settings.save();
                return Task::none();
            }
            Message::SetOutputVolume(v) => {
                self.settings.output_volume = v;
                self.settings.save();
                if let Some(s) = self.main().and_then(|m| m.voice.as_ref()) {
                    s.set_output_volume(v);
                }
                return Task::none();
            }
            Message::SetBitrate(kbps) => {
                self.settings.voice.bitrate = (kbps as i32) * 1000;
                self.settings.save();
                let vs = self.settings.voice.clone();
                if let Some(v) = self.main().and_then(|m| m.voice.as_ref()) {
                    v.update_settings(vs);
                }
                return Task::none();
            }
            Message::SetGain(g) => {
                self.settings.voice.input_gain = g;
                self.settings.save();
                let vs = self.settings.voice.clone();
                if let Some(v) = self.main().and_then(|m| m.voice.as_ref()) {
                    v.update_settings(vs);
                }
                return Task::none();
            }
            Message::SetDiskCap(gb) => {
                self.settings.disk_cap_gb = gb.clamp(1, 64);
                self.settings.save();
                return Task::none();
            }
            Message::SavePortRange => {
                if let Some(Modal::Settings { port_range, .. }) = self.main().and_then(|m| m.modal.as_ref()) {
                    self.settings.port_range = port_range.trim().to_string();
                    self.settings.save();
                    self.toast(self.t(S::RestartRequired));
                }
                return Task::none();
            }
            Message::TestNotification => {
                self.notifier.play(Chime::Mention);
                return Task::perform(crate::notify::desktop("RustMesh".into(), self.t(S::TestNotificationBody).into()), |_| Message::Noop);
            }
            Message::SetStatus(s) => {
                self.settings.status = s;
                self.settings.save();
                self.auto_idle = false;
                if let Some(m) = self.main_mut() {
                    m.node.set_status(s);
                    m.status_picker = false;
                }
                return Task::none();
            }
            Message::LockAndQuit => {
                if let Some(m) = self.main() {
                    let node = m.node.clone();
                    return Task::perform(async move { node.shutdown().await }, |_| Message::Noop).chain(iced::exit());
                }
                return iced::exit();
            }
            Message::RailLogo => {
                let now_i = Instant::now();
                self.easter.rail_clicks.retain(|t| now_i.duration_since(*t) < Duration::from_secs(3));
                self.easter.rail_clicks.push(now_i);
                if self.easter.rail_clicks.len() >= 7 {
                    self.easter.rail_clicks.clear();
                    self.easter.mascot_until = Some(now_i + Duration::from_secs(7));
                    self.notifier.play(Chime::Join);
                }
                return self.select_scope(View::Home(FriendsTab::Online));
            }
            _ => {}
        }

        // Remember the chosen stream quality for the next share and the dock menu.
        if matches!(message, Message::GoLive)
            && let Some((q, f)) = self.main().and_then(|m| match &m.modal {
                Some(Modal::ScreenPicker { quality, fps, .. }) => Some((*quality, *fps)),
                _ => None,
            })
        {
            self.settings.stream_quality = crate::settings::quality_index(q);
            self.settings.stream_fps = crate::settings::fps_index(f);
            self.settings.save();
        }
        if matches!(message, Message::EditMyProfile) {
            let t = self.update(Message::OpenSettings);
            if let Some(Modal::Settings { page, .. }) = self.main_mut().and_then(|m| m.modal.as_mut()) {
                *page = SettingsPage::Profiles;
            }
            return t;
        }
        // A pasted image is sent as an attachment with the composer text as its caption.
        if matches!(message, Message::ComposerSubmit)
            && let Some((path, _)) = self.main_mut().and_then(|m| m.pending_paste.take())
        {
            return self.use_file(path, FilePurpose::Attach);
        }
        // Device / stream choices touch both the settings and the live call.
        match &message {
            Message::SetInputDevice(_) | Message::SetOutputDevice(_) => {
                match message {
                    Message::SetInputDevice(d) => self.settings.voice.input_device = d,
                    Message::SetOutputDevice(d) => self.settings.voice.output_device = d,
                    _ => {}
                }
                self.settings.save();
                let vs = self.settings.voice.clone();
                let vol = self.settings.output_volume;
                let mut failed = false;
                if let Some(m) = self.main_mut() {
                    m.device_menu = None;
                    if let Some(v) = &m.voice {
                        failed = !v.restart_audio(vs, m.muted, m.deafened, vol, &m.peer_volume);
                    }
                }
                if failed {
                    let t = self.t(S::DeviceFailed).to_string();
                    self.toast(t);
                }
                return Task::none();
            }
            Message::SetCamera(path) => {
                self.settings.camera_device = Some(path.clone());
                self.settings.save();
                if let Some(m) = self.main_mut() {
                    m.device_menu = None;
                    if let Some(v) = &m.voice
                        && v.camera_on()
                    {
                        // Restart the webcam on the new device once the old one is released.
                        let _ = v.toggle_camera(None);
                        return Task::perform(tokio::time::sleep(Duration::from_millis(400)), |_| Message::ToggleCamera);
                    }
                }
                return Task::none();
            }
            Message::SetStreamQuality(q) => {
                self.settings.stream_quality = *q;
                self.settings.save();
                return Task::none();
            }
            Message::SetStreamFps(f) => {
                self.settings.stream_fps = *f;
                self.settings.save();
                return Task::none();
            }
            _ => {}
        }

        let me_status = self.settings.status;
        let cursor = self.cursor;
        let cam_dev = self.settings.camera_device.clone();
        let (stream_q, stream_f) = (self.settings.stream_quality, self.settings.stream_fps);
        let voice_defaults = self.settings.voice.clone();
        let out_vol = self.settings.output_volume;
        let cur_guild = self.current_guild();
        let modal_guild = match self.main().and_then(|m| m.modal.as_ref()) {
            Some(Modal::ServerSettings { guild_id, .. }) => Some(guild_id.clone()),
            _ => None,
        };
        let Some(m) = self.main_mut() else { return Task::none() };
        let node = m.node.clone();
        match message {
            Message::OpenHome(tab) => {
                m.add_friend_result = None;
                return self.select_scope(View::Home(tab));
            }
            Message::OpenDm(id) => return self.select_scope(View::Dm(id)),
            Message::OpenGuild(gid) => {
                let channel = m.last_channel.get(&gid).cloned().or_else(|| {
                    m.guilds.iter().find(|g| g.guild_id == gid).and_then(|g| {
                        g.channel_tree()
                            .into_iter()
                            .flat_map(|(_, chs)| chs)
                            .find(|c| c.kind == ChannelKind::Text && g.can_view_channel(&node.me(), &c.id))
                            .map(|c| c.id)
                    })
                });
                return self.select_scope(View::Guild { guild_id: gid, channel });
            }
            Message::OpenChannel(cid) => {
                if let View::Guild { guild_id, .. } = m.view.clone() {
                    return self.select_scope(View::Guild { guild_id, channel: Some(cid) });
                }
            }
            Message::ToggleCategory(id) => {
                if !m.collapsed.remove(&id) {
                    m.collapsed.insert(id);
                }
            }
            Message::ToggleGuildMenu => m.guild_menu = !m.guild_menu,
            Message::ToggleMembers => {
                self.settings.show_member_list = !self.settings.show_member_list;
                self.settings.save();
            }
            Message::ToggleStatusPicker => m.status_picker = !m.status_picker,
            Message::ComposerInput(s) => {
                let was_empty = m.composer.is_empty();
                m.composer = s;
                if was_empty && !m.composer.is_empty() && me_status.broadcasts() {
                    let scope = match &m.view {
                        View::Dm(d) => Some(d.clone()),
                        View::Guild { channel, .. } => channel.clone(),
                        _ => None,
                    };
                    m.node.set_typing(scope);
                } else if m.composer.is_empty() {
                    m.node.set_typing(None);
                }
            }
            Message::ComposerSubmit => {
                let text = m.composer.trim().to_string();
                if text.is_empty() {
                    return Task::none();
                }
                let scope = match &m.view {
                    View::Dm(d) => d.clone(),
                    View::Guild { channel: Some(c), .. } => c.clone(),
                    _ => return Task::none(),
                };
                // Slow mode (members without Manage Messages / Manage Channels).
                if let View::Guild { guild_id, .. } = &m.view
                    && let Some(g) = m.guilds.iter().find(|g| &g.guild_id == guild_id)
                    && let Some(ch) = g.channels.get(&scope)
                    && ch.slow_mode_secs > 0
                    && !g.has_permission(&m.node.me(), Permissions::MANAGE_MESSAGES)
                    && !g.has_permission(&m.node.me(), Permissions::MANAGE_CHANNELS)
                {
                    let wait = Duration::from_secs(ch.slow_mode_secs as u64);
                    if let Some(t) = m.last_sent.get(&scope)
                        && t.elapsed() < wait
                    {
                        let left = (wait - t.elapsed()).as_secs() + 1;
                        self.toast(lang.f(S::SlowModeWait, &[("s", &left.to_string())]));
                        return Task::none();
                    }
                }
                m.last_sent.insert(scope.clone(), Instant::now());
                m.composer.clear();
                m.node.set_typing(None);
                m.emoji_open = false;
                if text.eq_ignore_ascii_case("/clawd") {
                    m.local_notes.push((now(), lang.t(S::MascotCommand).into()));
                    return iced::widget::operation::snap_to_end("chat");
                }
                let body = MessageBody { text, reply_to: m.reply_to.take(), ..Default::default() };
                return Task::perform(async move { node.send_message(&scope, body).await.map_err(short_err) }, Message::Sent);
            }
            Message::Sent(r) => {
                if let Err(e) = r {
                    let s = lang.f(S::ErrorGeneric, &[("e", &e)]);
                    self.toast(s);
                }
                return Task::batch([self.refresh_messages(), iced::widget::operation::snap_to_end("chat")]);
            }
            Message::Done(r) => {
                if let Err(e) = r {
                    let s = lang.f(S::ErrorGeneric, &[("e", &e)]);
                    self.toast(s);
                }
                if let Some(m) = self.main_mut() {
                    m.guilds = m.node.guilds();
                }
                return self.refresh_messages();
            }
            Message::CancelReply => m.reply_to = None,
            Message::ReplyTo(id) => {
                m.reply_to = Some(id);
                return iced::widget::operation::focus("composer");
            }
            Message::ToggleEmoji => m.emoji_open = !m.emoji_open,
            Message::InsertEmoji(e) => {
                m.composer.push_str(&e);
                return iced::widget::operation::focus("composer");
            }
            Message::LoadOlder => {
                m.visible += 60;
                let scope = match &m.view {
                    View::Dm(d) => Some(d.clone()),
                    View::Guild { channel, .. } => channel.clone(),
                    _ => None,
                };
                if let Some(s) = scope
                    && m.messages.len() < m.visible
                {
                    let _ = m.node.load_older(&s);
                }
                return self.refresh_messages();
            }
            Message::Scrolled(rel) => {
                if rel <= 0.001 && m.messages.len() >= m.visible {
                    return self.update(Message::LoadOlder);
                }
            }
            Message::Hover(id) => m.hovered = id,
            Message::OpenMenu(id) => {
                m.menu = Some((id, cursor));
            }
            Message::CloseMenu => {
                m.device_menu = None;
                m.menu = None;
                m.status_picker = false;
                m.guild_menu = false;
                m.emoji_open = false;
            }
            Message::Menu(action) => {
                let Some((id, _)) = m.menu.take() else { return Task::none() };
                let scope = match &m.view {
                    View::Dm(d) => d.clone(),
                    View::Guild { channel: Some(c), .. } => c.clone(),
                    _ => return Task::none(),
                };
                let msg = m.messages.iter().find(|x| x.id == id).cloned();
                match action {
                    MenuAction::Reply => {
                        m.reply_to = Some(id);
                        return iced::widget::operation::focus("composer");
                    }
                    MenuAction::Edit => {
                        let t = msg.and_then(|x| x.body.map(|b| b.text)).unwrap_or_default();
                        m.editing = Some((id, t));
                        return iced::widget::operation::focus("edit-input");
                    }
                    MenuAction::DeleteEveryone => m.modal = Some(Modal::ConfirmDelete { scope, id }),
                    MenuAction::DeleteMe => {
                        let _ = m.node.delete_for_me(&scope, &id);
                        return self.refresh_messages();
                    }
                    MenuAction::React(e) => {
                        let mine = msg.as_ref().is_some_and(|x| x.reactions.get(&e).is_some_and(|v| v.contains(&node.me().to_hex())));
                        let _ = m.node.react(&scope, &id, &e, !mine);
                        return self.refresh_messages();
                    }
                    MenuAction::CopyText => {
                        let t = msg.and_then(|x| x.body.map(|b| b.text)).unwrap_or_default();
                        return self.update(Message::Copy(t));
                    }
                    MenuAction::Download(meta) => return self.download_original(meta),
                    MenuAction::Source(meta) => m.modal = Some(Modal::Source(meta)),
                    MenuAction::CopyUrl(u) => return self.update(Message::Copy(u)),
                    MenuAction::OpenUrl(u) => open_external(&u),
                }
            }
            Message::React(id, e) => {
                let scope = match &m.view {
                    View::Dm(d) => d.clone(),
                    View::Guild { channel: Some(c), .. } => c.clone(),
                    _ => return Task::none(),
                };
                let mine = m
                    .messages
                    .iter()
                    .find(|x| x.id == id)
                    .is_some_and(|x| x.reactions.get(&e).is_some_and(|v| v.contains(&node.me().to_hex())));
                let _ = m.node.react(&scope, &id, &e, !mine);
                return self.refresh_messages();
            }
            Message::EditInput(s) => {
                if let Some((_, t)) = &mut m.editing {
                    *t = s;
                }
            }
            Message::EditCancel => m.editing = None,
            Message::EditSubmit => {
                let Some((id, t)) = m.editing.take() else { return Task::none() };
                let scope = match &m.view {
                    View::Dm(d) => d.clone(),
                    View::Guild { channel: Some(c), .. } => c.clone(),
                    _ => return Task::none(),
                };
                return Task::perform(async move { node.edit_message(&scope, &id, &t).await.map_err(short_err) }, Message::Done);
            }
            Message::ConfirmDelete => {
                if let Some(Modal::ConfirmDelete { scope, id }) = m.modal.take() {
                    return Task::perform(async move { node.delete_message(&scope, &id).await.map_err(short_err) }, Message::Done);
                }
            }
            Message::MediaLoaded(id, r) => {
                let kind_of = |m: &MainState| {
                    m.messages
                        .iter()
                        .filter_map(|x| x.body.as_ref())
                        .flat_map(|b| b.attachments.iter())
                        .find(|a| a.id == id)
                        .map(|a| a.kind)
                };
                let kind = kind_of(m);
                let state = match r {
                    Err(e) => MediaState::Failed(e),
                    Ok(bytes) => match kind {
                        Some(AttachmentKind::Image) => match thumbnail(&bytes, 400, 320) {
                            Some((thumb, w, h)) => MediaState::Image { thumb, w, h, bytes },
                            None => MediaState::Ready { bytes },
                        },
                        Some(AttachmentKind::Video) => {
                            let poster = media_player::poster_frame(&bytes)
                                .ok()
                                .map(|f| ImgHandle::from_rgba(f.width, f.height, f.rgba.as_ref().clone()));
                            MediaState::Video { poster, bytes }
                        }
                        _ => MediaState::Ready { bytes },
                    },
                };
                m.media.insert(id, state);
            }
            Message::LoadAttachment(meta) => {
                m.media.insert(meta.id.clone(), MediaState::Loading);
                let id = meta.id.clone();
                return Task::perform(async move { node.download_attachment(&meta).await.map(Arc::new).map_err(short_err) }, move |r| {
                    Message::MediaLoaded(id.clone(), r)
                });
            }
            Message::Downloaded(r) => {
                let s = match r {
                    Ok(p) => lang.f(S::Saved, &[("path", &p)]),
                    Err(e) => lang.f(S::ErrorGeneric, &[("e", &e)]),
                };
                self.toast(s);
            }
            Message::OpenLightbox(id) => {
                let handle = match m.media.get(&id) {
                    Some(MediaState::Image { bytes, .. }) => image::load_from_memory(bytes).ok().map(|i| {
                        let i = i.to_rgba8();
                        let (w, h) = i.dimensions();
                        ImgHandle::from_rgba(w, h, i.into_raw())
                    }),
                    _ => None,
                };
                m.modal = Some(Modal::Lightbox { handle });
            }
            Message::PlayerToggle(id) => {
                if let Some(p) = m.players.get(&id) {
                    p.player.toggle();
                } else if let Some(MediaState::Video { bytes, .. }) = m.media.get(&id) {
                    match media_player::VideoPlayer::new(bytes.as_ref().clone(), true) {
                        Ok(player) => {
                            player.play();
                            m.players.insert(id, PlayerUi { player, frame: None, last_pts: -1.0, volume: 1.0, muted: false });
                        }
                        Err(e) => {
                            let s = lang.f(S::ErrorGeneric, &[("e", &e.to_string())]);
                            self.toast(s);
                        }
                    }
                }
            }
            Message::PlayerSeek(id, t) => {
                if let Some(p) = m.players.get(&id) {
                    p.player.seek(t as f64);
                }
            }
            Message::PlayerVolume(id, v) => {
                if let Some(p) = m.players.get_mut(&id) {
                    p.volume = v;
                    p.player.set_volume(v);
                }
            }
            Message::PlayerMute(id) => {
                if let Some(p) = m.players.get_mut(&id) {
                    p.muted = !p.muted;
                    p.player.set_muted(p.muted);
                }
            }
            Message::Theater(id) => m.theater = id,
            Message::OpenFilePicker(purpose) => {
                let dir = directories::UserDirs::new().map(|u| u.home_dir().to_path_buf()).unwrap_or_else(|| PathBuf::from("/"));
                let entries = list_dir(&dir);
                m.modal = Some(Modal::FilePicker { dir, entries, purpose });
            }
            Message::PickerOpen(dir) => {
                if let Some(Modal::FilePicker { dir: d, entries, .. }) = &mut m.modal {
                    *entries = list_dir(&dir);
                    *d = dir;
                }
            }
            Message::PickerChoose(path) => {
                let purpose = match &m.modal {
                    Some(Modal::FilePicker { purpose, .. }) => *purpose,
                    _ => FilePurpose::Attach,
                };
                m.modal = None;
                return self.use_file(path, purpose);
            }
            Message::FileHovered => m.drag_hover = true,
            Message::FileHoverLeft => m.drag_hover = false,
            Message::FileDropped(path) => {
                m.drag_hover = false;
                return self.use_file(path, FilePurpose::Attach);
            }
            Message::AddFriendInput(s) => {
                m.add_friend = s;
                m.add_friend_result = None;
            }
            Message::AddFriendSubmit => {
                let input = m.add_friend.trim().to_string();
                let Ok(username) = input.parse::<Username>() else {
                    m.add_friend_result = Some((false, lang.t(S::AddFriendHint).to_string()));
                    return Task::none();
                };
                return Task::perform(
                    async move {
                        node.add_friend_by_username(&username)
                            .await
                            .map(|p| format!("{} ({})", p.profile.display_name, p.profile.username))
                            .map_err(short_err)
                    },
                    Message::AddFriendResult,
                );
            }
            Message::AddFriendResult(r) => {
                m.add_friend_result = Some(match r {
                    Ok(h) => {
                        m.add_friend.clear();
                        (true, lang.f(S::RequestSent, &[("who", &h)]))
                    }
                    Err(e) => (false, e),
                });
            }
            Message::AddFriendDirect(pk) => {
                if let Some(p) = m.node.known_profile(&pk) {
                    return Task::perform(async move { node.send_friend_request(&p).await.map_err(short_err) }, Message::Done);
                }
            }
            Message::AcceptFriend(pk) => {
                return Task::perform(async move { node.accept_friend(&pk).await.map_err(short_err) }, Message::Done);
            }
            Message::RemoveFriend(pk) => {
                return Task::perform(async move { node.remove_friend(&pk).await.map_err(short_err) }, Message::Done);
            }
            Message::BlockUser(pk) => {
                let _ = m.node.block(&pk);
            }
            Message::UnblockUser(pk) => m.node.unblock(&pk),
            Message::DmUser(pk) => {
                if let Some(p) = m.node.known_profile(&pk)
                    && let Ok(id) = m.node.open_dm(&p)
                {
                    m.modal = None;
                    return self.select_scope(View::Dm(id));
                }
            }
            Message::ShowAddServer => m.modal = Some(Modal::AddServer),
            Message::ShowCreateServer => {
                m.modal = Some(Modal::CreateServer { name: format!("{}'s server", m.node.profile().profile.display_name) });
                return iced::widget::operation::focus("modal-input");
            }
            Message::ShowJoinServer => {
                m.modal = Some(Modal::JoinServer { code: String::new(), working: false, error: None });
                return iced::widget::operation::focus("modal-input");
            }
            Message::ShowInvite => {
                m.guild_menu = false;
                if let View::Guild { guild_id, .. } = &m.view {
                    m.modal = Some(Modal::Invite { guild_id: guild_id.clone(), uses: 0, expiry: 0, working: false, code: None });
                }
            }
            Message::ShowCreateChannel(category) => {
                m.guild_menu = false;
                if let View::Guild { guild_id, .. } = &m.view {
                    m.modal = Some(Modal::CreateChannel {
                        guild_id: guild_id.clone(),
                        name: String::new(),
                        voice: false,
                        category,
                        hidden: false,
                        role: None,
                    });
                    return iced::widget::operation::focus("modal-input");
                }
            }
            Message::ShowCreateCategory => {
                m.guild_menu = false;
                if let View::Guild { guild_id, .. } = &m.view {
                    m.modal = Some(Modal::CreateCategory { guild_id: guild_id.clone(), name: String::new() });
                    return iced::widget::operation::focus("modal-input");
                }
            }
            Message::ShowServerSettings => {
                m.guild_menu = false;
                if let View::Guild { guild_id, .. } = &m.view {
                    let name = m.guilds.iter().find(|g| &g.guild_id == guild_id).map(|g| g.name.clone()).unwrap_or_default();
                    m.modal = Some(Modal::ServerSettings {
                        guild_id: guild_id.clone(),
                        tab: 0,
                        rename: name,
                        editing: None,
                        role_name: String::new(),
                        role_color: ROLE_COLORS[0],
                        perms: Permissions::empty(),
                        hoist: true,
                    });
                }
            }
            Message::ShowLeave => {
                m.guild_menu = false;
                if let View::Guild { guild_id, .. } = &m.view {
                    m.modal = Some(Modal::ConfirmLeave { guild_id: guild_id.clone() });
                }
            }
            Message::ShowProfile(pk) => {
                m.role_picker = false;
                m.modal = Some(Modal::Profile(pk));
            }
            Message::ToggleRolePicker => m.role_picker = !m.role_picker,
            Message::CloseModal => {
                if let Some(Modal::Lightbox { .. }) = &m.modal {
                    // Evict the full-resolution decode.
                }
                m.modal = None;
            }
            Message::SettingsPage(p) => {
                if let Some(Modal::Settings { page, .. }) = &mut m.modal {
                    *page = p;
                }
            }
            Message::RevealPhrase(v) => {
                if let Some(Modal::Settings { reveal, .. }) = &mut m.modal {
                    *reveal = v;
                }
            }
            Message::SaveProfile => {
                if let Some(Modal::Settings { nickname, username, pronouns, accent, custom_status, bio, .. }) = &m.modal {
                    let (n, cs, b, pr) = (
                        nickname.trim().to_string(),
                        custom_status.trim().to_string(),
                        bio.trim().to_string(),
                        pronouns.trim().to_string(),
                    );
                    let accent = *accent;
                    let new_user = username.trim().trim_start_matches('@').to_lowercase();
                    let r = (|| -> Result<(), String> {
                        let p = node.profile().profile;
                        if p.display_name != n {
                            core_identity::validate_display_name(&n).map_err(|_| lang.t(S::NicknameInvalid).to_string())?;
                            node.set_display_name(&n).map_err(short_err)?;
                        }
                        if p.custom_status.unwrap_or_default() != cs {
                            node.set_custom_status((!cs.is_empty()).then_some(cs)).map_err(short_err)?;
                        }
                        if p.bio.unwrap_or_default() != b {
                            node.set_bio((!b.is_empty()).then_some(b)).map_err(short_err)?;
                        }
                        if p.pronouns.unwrap_or_default() != pr {
                            node.set_pronouns((!pr.is_empty()).then_some(pr)).map_err(short_err)?;
                        }
                        if p.accent_color != accent {
                            node.set_accent_color(accent).map_err(short_err)?;
                        }
                        Ok(())
                    })();
                    if let Err(e) = r {
                        self.toast(lang.f(S::ErrorGeneric, &[("e", &e)]));
                        return Task::none();
                    }
                    if new_user != node.profile().profile.username.as_str() {
                        let Ok(u) = new_user.parse::<Username>() else {
                            self.toast(lang.t(S::UsernameInvalid).to_string());
                            return Task::none();
                        };
                        return Task::perform(
                            async move {
                                node.change_username(u).await.map_err(short_err)?;
                                node.publish_to_dht().await;
                                Ok(())
                            },
                            Message::ProfileSaveResult,
                        );
                    }
                    self.toast(lang.t(S::ProfileSaved).to_string());
                }
            }
            Message::BackupNow => {
                self.toast(lang.t(S::BackingUp).to_string());
                return Task::perform(async move { node.backup_now().await }, Message::BackupDone);
            }
            Message::BackupDone(n) => {
                self.toast(if n == 0 { lang.t(S::BackupUpToDate).to_string() } else { lang.t(S::BackupDone).to_string() });
            }
            Message::ProfileSaveResult(r) => {
                let s = match r {
                    Ok(()) => lang.t(S::ProfileSaved).to_string(),
                    Err(e) if e.contains("already taken") => lang.t(S::UsernameTaken).to_string(),
                    Err(e) => lang.f(S::ErrorGeneric, &[("e", &e)]),
                };
                self.toast(s);
            }
            Message::SetAccent(c) => {
                if let Some(Modal::Settings { accent, .. }) = &mut m.modal {
                    *accent = c;
                }
            }
            Message::RemoveBanner => {
                let _ = node.set_banner_url(None);
            }
            Message::ModalText(field, s) => match &mut m.modal {
                Some(Modal::CreateServer { name }) | Some(Modal::CreateCategory { name, .. }) => *name = s,
                Some(Modal::JoinServer { code, error, .. }) => {
                    *code = s;
                    *error = None;
                }
                Some(Modal::CreateChannel { name, .. }) => *name = s.to_lowercase().replace(' ', "-"),
                Some(Modal::ServerSettings { rename, role_name, .. }) => {
                    if field == 0 {
                        *rename = s
                    } else {
                        *role_name = s
                    }
                }
                Some(Modal::ChannelSettings { name, guild_id, channel_id, .. }) => {
                    let voice = m
                        .guilds
                        .iter()
                        .find(|g| &g.guild_id == guild_id)
                        .and_then(|g| g.channels.get(channel_id))
                        .is_some_and(|c| c.kind == ChannelKind::Voice);
                    *name = if voice { s } else { s.to_lowercase().replace(' ', "-") };
                }
                Some(Modal::Settings { nickname, username, pronouns, custom_status, bio, port_range, .. }) => match field {
                    0 => *nickname = s,
                    1 => *custom_status = s,
                    2 => *bio = s,
                    4 => *username = s.trim().trim_start_matches('@').to_lowercase(),
                    5 => *pronouns = s,
                    _ => *port_range = s,
                },
                _ => {}
            },
            Message::ModalFlag(field, v) => match &mut m.modal {
                Some(Modal::CreateChannel { voice, hidden, .. }) => {
                    if field == 0 {
                        *voice = v
                    } else {
                        *hidden = v
                    }
                }
                Some(Modal::ServerSettings { perms, hoist, .. }) => {
                    if field == 0 {
                        *hoist = v;
                    } else if let Some((_, flag)) = PERMISSION_TABLE.get(field as usize - 1) {
                        perms.set(*flag, v);
                    }
                }
                Some(Modal::ChannelSettings { confirm_delete, .. }) => *confirm_delete = v,
                _ => {}
            },
            Message::ModalPick(field, i) => match &mut m.modal {
                Some(Modal::Invite { uses, expiry, .. }) => {
                    if field == 0 {
                        *uses = i
                    } else {
                        *expiry = i
                    }
                }
                Some(Modal::ServerSettings { tab, role_color, .. }) => {
                    if field == 0 {
                        *tab = i
                    } else {
                        *role_color = ROLE_COLORS[i.min(ROLE_COLORS.len() - 1)]
                    }
                }
                Some(Modal::ChannelSettings { bitrate_kbps, user_limit, .. }) => {
                    if field == 0 {
                        *bitrate_kbps = i as u32
                    } else {
                        *user_limit = i as u32
                    }
                }
                Some(Modal::ScreenPicker { selected, quality, fps, .. }) => match field {
                    0 => *selected = i,
                    1 => *quality = [Quality::P720, Quality::P1080, Quality::Native][i.min(2)],
                    _ => *fps = [Fps::F15, Fps::F30, Fps::F60][i.min(2)],
                },
                _ => {}
            },
            Message::ModalRole(r) => {
                if let Some(Modal::CreateChannel { role, .. }) = &mut m.modal {
                    *role = r;
                }
            }
            Message::ModalCategory(c) => {
                if let Some(Modal::CreateChannel { category, .. }) = &mut m.modal {
                    *category = c;
                }
            }
            Message::CreateServerSubmit => {
                if let Some(Modal::CreateServer { name }) = &m.modal {
                    let name = name.trim().to_string();
                    if name.is_empty() {
                        return Task::none();
                    }
                    match m.node.create_guild(&name) {
                        Ok(gid) => {
                            m.modal = None;
                            m.guilds = m.node.guilds();
                            return self.update(Message::OpenGuild(gid));
                        }
                        Err(e) => {
                            let s = lang.f(S::ErrorGeneric, &[("e", &e.to_string())]);
                            self.toast(s);
                        }
                    }
                }
            }
            Message::JoinServerSubmit => {
                if let Some(Modal::JoinServer { code, working, error }) = &mut m.modal {
                    match code.parse::<InviteCode>() {
                        Ok(c) => {
                            *working = true;
                            return Task::perform(async move { node.join_via_invite(&c).await.map_err(short_err) }, Message::Joined);
                        }
                        Err(e) => *error = Some(e.to_string()),
                    }
                }
            }
            Message::Joined(r) => match r {
                Ok(gid) => {
                    m.modal = None;
                    m.guilds = m.node.guilds();
                    let name = m.guilds.iter().find(|g| g.guild_id == gid).map(|g| g.name.clone()).unwrap_or_default();
                    let s = lang.f(S::JoinedServer, &[("name", &name)]);
                    self.toast(s);
                    return self.update(Message::OpenGuild(gid));
                }
                Err(e) => {
                    if let Some(Modal::JoinServer { working, error, .. }) = &mut m.modal {
                        *working = false;
                        *error = Some(e);
                    }
                }
            },
            Message::InviteGenerate => {
                if let Some(Modal::Invite { guild_id, uses, expiry, working, .. }) = &mut m.modal {
                    *working = true;
                    let gid = guild_id.clone();
                    let max_uses = core_guild::invite::MAX_USES_CHOICES[*uses];
                    let exp = core_guild::invite::EXPIRY_CHOICES[*expiry];
                    return Task::perform(
                        async move { node.create_invite(&gid, max_uses, exp).await.map(|c| c.to_string()).map_err(short_err) },
                        Message::InviteGenerated,
                    );
                }
            }
            Message::InviteGenerated(r) => match r {
                Ok(c) => {
                    if let Some(Modal::Invite { working, code, .. }) = &mut m.modal {
                        *working = false;
                        *code = Some(c);
                    }
                }
                Err(e) => {
                    if let Some(Modal::Invite { working, .. }) = &mut m.modal {
                        *working = false;
                    }
                    let s = lang.f(S::ErrorGeneric, &[("e", &e)]);
                    self.toast(s);
                }
            },
            Message::CreateChannelSubmit => {
                if let Some(Modal::CreateChannel { guild_id, name, voice, category, hidden, role }) = &m.modal {
                    let name = name.trim().trim_start_matches('#').to_string();
                    if name.is_empty() {
                        return Task::none();
                    }
                    let kind = if *voice { ChannelKind::Voice } else { ChannelKind::Text };
                    let role = if *hidden && !*voice { role.clone() } else { None };
                    let r = m.node.create_channel(guild_id, &name, kind, category.clone(), role);
                    m.modal = None;
                    m.guilds = m.node.guilds();
                    match r {
                        Ok(id) if kind == ChannelKind::Text => return self.update(Message::OpenChannel(id)),
                        Ok(_) => {}
                        Err(e) => {
                            let s = lang.f(S::ErrorGeneric, &[("e", &e.to_string())]);
                            self.toast(s);
                        }
                    }
                }
            }
            Message::CreateCategorySubmit => {
                if let Some(Modal::CreateCategory { guild_id, name }) = &m.modal {
                    let r = m.node.create_category(guild_id, name.trim());
                    m.modal = None;
                    m.guilds = m.node.guilds();
                    if let Err(e) = r {
                        let s = lang.f(S::ErrorGeneric, &[("e", &e.to_string())]);
                        self.toast(s);
                    }
                }
            }
            Message::LeaveConfirmed => {
                if let Some(Modal::ConfirmLeave { guild_id }) = m.modal.take() {
                    match m.node.leave_guild(&guild_id) {
                        Ok(()) => {
                            m.guilds = m.node.guilds();
                            return self.select_scope(View::Home(FriendsTab::Online));
                        }
                        Err(_) => {
                            let s = lang.t(S::OwnerCannotLeave).to_string();
                            self.toast(s);
                        }
                    }
                }
            }
            Message::RenameServer => {
                if let Some(Modal::ServerSettings { guild_id, rename, .. }) = &m.modal {
                    let r = m.node.rename_guild(guild_id, rename.trim());
                    m.guilds = m.node.guilds();
                    if let Err(e) = r {
                        let s = lang.f(S::ErrorGeneric, &[("e", &e.to_string())]);
                        self.toast(s);
                    }
                }
            }
            Message::CreateRoleSubmit => {
                if let Some(Modal::ServerSettings { guild_id, editing, role_name, role_color, perms, hoist, .. }) = &mut m.modal {
                    let name = role_name.trim().to_string();
                    if name.is_empty() {
                        return Task::none();
                    }
                    let Some(g) = m.guilds.iter().find(|g| &g.guild_id == guild_id) else { return Task::none() };
                    let existing = editing.as_ref().and_then(|id| g.roles.get(id)).cloned();
                    let role = match existing {
                        Some(r) => Role { name, color: *role_color, permissions: *perms, hoist: *hoist, ..r },
                        None => Role {
                            id: core_guild::new_id(),
                            name,
                            color: *role_color,
                            permissions: *perms,
                            hoist: *hoist,
                            // New roles go just above @everyone so the creator can always manage them.
                            position: g.roles.values().filter(|r| r.id != core_guild::EVERYONE_ROLE).map(|r| r.position).min().unwrap_or(2)
                                - 1,
                        },
                    };
                    let role = if role.position <= 0 && role.id != core_guild::EVERYONE_ROLE { Role { position: 1, ..role } } else { role };
                    let id = role.id.clone();
                    let r = m.node.upsert_role(guild_id, role);
                    *editing = Some(id);
                    m.guilds = m.node.guilds();
                    match r {
                        Ok(()) => self.toast(lang.t(S::RoleSaved).to_string()),
                        Err(e) => self.toast(lang.f(S::ErrorGeneric, &[("e", &e.to_string())])),
                    }
                }
            }
            Message::EditRole(id) => {
                if let Some(Modal::ServerSettings { guild_id, editing, role_name, role_color, perms, hoist, .. }) = &mut m.modal {
                    let role = id.as_ref().and_then(|id| m.guilds.iter().find(|g| &g.guild_id == guild_id)?.roles.get(id).cloned());
                    match role {
                        Some(r) => {
                            *role_name = r.name;
                            *role_color = r.color;
                            *perms = r.permissions;
                            *hoist = r.hoist;
                            *editing = Some(r.id);
                        }
                        None => {
                            role_name.clear();
                            *role_color = ROLE_COLORS[0];
                            *perms = Permissions::empty();
                            *hoist = true;
                            *editing = None;
                        }
                    }
                }
            }
            Message::DeleteRole(id) => {
                if let Some(Modal::ServerSettings { guild_id, editing, role_name, .. }) = &mut m.modal {
                    let r = m.node.guild_op(guild_id, core_guild::GuildOpKind::DeleteRole { id });
                    *editing = None;
                    role_name.clear();
                    m.guilds = m.node.guilds();
                    if let Err(e) = r {
                        self.toast(lang.f(S::ErrorGeneric, &[("e", &e.to_string())]));
                    }
                }
            }
            Message::MoveRole(id, up) => {
                if let Some(Modal::ServerSettings { guild_id, .. }) = &m.modal {
                    let gid = guild_id.clone();
                    let Some(g) = m.guilds.iter().find(|g| g.guild_id == gid) else { return Task::none() };
                    // Highest first; @everyone stays at the bottom.
                    let mut roles: Vec<Role> = g.roles_sorted().into_iter().filter(|r| r.id != core_guild::EVERYONE_ROLE).collect();
                    let Some(i) = roles.iter().position(|r| r.id == id) else { return Task::none() };
                    let j = if up { i.checked_sub(1) } else { (i + 1 < roles.len()).then_some(i + 1) };
                    let Some(j) = j else { return Task::none() };
                    roles.swap(i, j);
                    let n = roles.len() as i32;
                    let mut err = None;
                    for (k, r) in roles.into_iter().enumerate() {
                        let pos = n - k as i32;
                        if r.position != pos
                            && let Err(e) = m.node.upsert_role(&gid, Role { position: pos, ..r })
                        {
                            err = Some(e.to_string());
                        }
                    }
                    m.guilds = m.node.guilds();
                    if let Some(e) = err {
                        self.toast(lang.f(S::ErrorGeneric, &[("e", &e)]));
                    }
                }
            }
            Message::Unban(pk) => {
                if let Some(Modal::ServerSettings { guild_id, .. }) = &m.modal {
                    let r = m.node.guild_op(guild_id, core_guild::GuildOpKind::Unban { member: pk });
                    m.guilds = m.node.guilds();
                    if let Err(e) = r {
                        self.toast(lang.f(S::ErrorGeneric, &[("e", &e.to_string())]));
                    }
                }
            }
            Message::RevokeInviteId(id) => {
                if let Some(Modal::ServerSettings { guild_id, .. }) = &m.modal {
                    let r = m.node.revoke_invite(guild_id, &id);
                    m.guilds = m.node.guilds();
                    if let Err(e) = r {
                        self.toast(lang.f(S::ErrorGeneric, &[("e", &e.to_string())]));
                    }
                }
            }
            Message::ShowChannelSettings(cid) => {
                if let Some(gid) = cur_guild.clone()
                    && let Some(ch) = m.guilds.iter().find(|g| g.guild_id == gid).and_then(|g| g.channels.get(&cid)).cloned()
                {
                    m.modal = Some(channel_settings_modal(gid, &ch));
                }
            }
            Message::SettingsSearch(q) => m.settings_query = q,
            Message::PastedImage(Some(p)) => {
                m.pending_paste = Some(p);
                return iced::widget::operation::focus("composer");
            }
            Message::PastedImage(None) => {}
            Message::ClearPaste => {
                if let Some((p, _)) = m.pending_paste.take() {
                    let _ = std::fs::remove_file(p);
                }
            }
            Message::OpenDeviceMenu(kind) => {
                m.device_menu = if m.device_menu.as_ref().is_some_and(|(k, _)| *k == kind) { None } else { Some((kind, cursor)) };
            }
            Message::ResetChannelSettings => {
                if let Some(Modal::ChannelSettings { guild_id, channel_id, tab, .. }) = &m.modal
                    && let Some(ch) = m.guilds.iter().find(|g| &g.guild_id == guild_id).and_then(|g| g.channels.get(channel_id)).cloned()
                {
                    let t = *tab;
                    let mut fresh = channel_settings_modal(guild_id.clone(), &ch);
                    if let Modal::ChannelSettings { tab, .. } = &mut fresh {
                        *tab = t;
                    }
                    m.modal = Some(fresh);
                }
            }
            Message::ChannelTab(t) => {
                if let Some(Modal::ChannelSettings { tab, .. }) = &mut m.modal {
                    *tab = t;
                }
            }
            Message::ChannelTopicEdit(action) => {
                if let Some(Modal::ChannelSettings { topic, .. }) = &mut m.modal {
                    let is_edit = action.is_edit();
                    topic.perform(action);
                    if is_edit && topic.text().chars().count() > 1024 {
                        let t: String = topic.text().chars().take(1024).collect();
                        *topic = iced::widget::text_editor::Content::with_text(&t);
                    }
                }
            }
            Message::ChannelSlowMode(v) => {
                if let Some(Modal::ChannelSettings { slow_mode, .. }) = &mut m.modal {
                    *slow_mode = v;
                }
            }
            Message::ChannelContentSet(v) => {
                if let Some(Modal::ChannelSettings { content, .. }) = &mut m.modal {
                    *content = v;
                }
            }
            Message::ChannelVideo720(v) => {
                if let Some(Modal::ChannelSettings { video_720, .. }) = &mut m.modal {
                    *video_720 = v;
                }
            }
            Message::RevealChannel(cid) => {
                m.revealed_channels.insert(cid.clone());
                if m.guilds.iter().any(|g| g.channels.get(&cid).is_some_and(|c| c.content == core_guild::ChannelContent::AgeRestricted)) {
                    self.settings.age_confirmed.insert(cid);
                    self.settings.save();
                }
            }
            Message::SaveChannel => {
                if let Some(Modal::ChannelSettings {
                    guild_id,
                    channel_id,
                    name,
                    topic,
                    slow_mode,
                    content,
                    bitrate_kbps,
                    video_720,
                    user_limit,
                    ..
                }) = &m.modal
                    && let Some(ch) = m.guilds.iter().find(|g| &g.guild_id == guild_id).and_then(|g| g.channels.get(channel_id)).cloned()
                {
                    let voice = ch.kind == ChannelKind::Voice;
                    let topic = topic.text().trim().to_string();
                    let channel = core_guild::Channel {
                        name: name.trim().to_string(),
                        topic: (!voice && !topic.is_empty()).then_some(topic),
                        slow_mode_secs: if voice { 0 } else { *slow_mode },
                        content: if voice { core_guild::ChannelContent::Default } else { *content },
                        bitrate: (voice && *bitrate_kbps > 0).then_some(*bitrate_kbps * 1000),
                        user_limit: (voice && *user_limit > 0).then_some(*user_limit),
                        video_720: voice && *video_720,
                        ..ch
                    };
                    let r = m.node.guild_op(guild_id, core_guild::GuildOpKind::UpdateChannel { channel: channel.clone() });
                    m.guilds = m.node.guilds();
                    match r {
                        Ok(()) => {
                            let gid = guild_id.clone();
                            let t = if let Some(Modal::ChannelSettings { tab, .. }) = &m.modal { *tab } else { 0 };
                            let mut fresh = channel_settings_modal(gid, &channel);
                            if let Modal::ChannelSettings { tab, .. } = &mut fresh {
                                *tab = t;
                            }
                            m.modal = Some(fresh);
                            self.toast(lang.t(S::ChannelSaved).to_string());
                        }
                        Err(e) => self.toast(lang.f(S::ErrorGeneric, &[("e", &e.to_string())])),
                    }
                }
            }
            Message::DeleteChannelNow => {
                if let Some(Modal::ChannelSettings { guild_id, channel_id, confirm_delete: true, .. }) = &m.modal {
                    let gid = guild_id.clone();
                    let r = m.node.guild_op(&gid, core_guild::GuildOpKind::DeleteChannel { id: channel_id.clone() });
                    m.modal = None;
                    m.guilds = m.node.guilds();
                    if let Err(e) = r {
                        self.toast(lang.f(S::ErrorGeneric, &[("e", &e.to_string())]));
                    }
                }
            }
            Message::SetMemberRole(pk, role, on) => {
                if let Some(gid) = modal_guild.or(cur_guild) {
                    let r = if on { m.node.grant_role(&gid, pk, &role) } else { m.node.revoke_role(&gid, pk, &role) };
                    m.role_picker = false;
                    m.guilds = m.node.guilds();
                    if let Err(e) = r {
                        let s = lang.f(S::ErrorGeneric, &[("e", &e.to_string())]);
                        self.toast(s);
                    }
                }
            }
            Message::Kick(pk) | Message::Ban(pk) => {
                let Some(gid) = cur_guild else { return Task::none() };
                let r = if matches!(message, Message::Kick(_)) { m.node.kick(&gid, pk) } else { m.node.ban(&gid, pk) };
                m.modal = None;
                m.guilds = m.node.guilds();
                if let Err(e) = r {
                    let s = lang.f(S::ErrorGeneric, &[("e", &e.to_string())]);
                    self.toast(s);
                }
            }
            Message::ToggleMute => {
                m.muted = !m.muted;
                if let Some(v) = &m.voice {
                    v.set_muted(m.muted);
                }
            }
            Message::ToggleDeafen => {
                m.deafened = !m.deafened;
                if let Some(v) = &m.voice {
                    v.set_deafened(m.deafened);
                }
            }
            Message::JoinVoice(cid) => {
                if m.voice.as_ref().is_some_and(|v| v.channel == cid) {
                    if let View::Guild { guild_id, .. } = m.view.clone() {
                        return self.select_scope(View::Guild { guild_id, channel: Some(cid) });
                    }
                    return Task::none();
                }
                // Channel settings: user limit and bitrate override.
                let chan = m.guilds.iter().find_map(|g| g.channels.get(&cid).map(|c| (c.clone(), g.clone())));
                if let Some((c, g)) = &chan
                    && let Some(limit) = c.user_limit
                    && m.node.voice_members(&cid).len() as u32 >= limit
                    && !g.has_permission(&m.node.me(), Permissions::MANAGE_CHANNELS)
                {
                    let s = lang.t(S::ChannelFull).to_string();
                    self.toast(s);
                    return Task::none();
                }
                let mut vs = voice_defaults.clone();
                if let Some(b) = chan.as_ref().and_then(|(c, _)| c.bitrate) {
                    vs.bitrate = b as i32;
                }
                m.voice = None;
                m.node.join_voice(&cid, false, false);
                let session = MediaSession::start(m.node.clone(), cid.clone(), vs);
                let mic = session.mic_available;
                let m = self.main_mut().expect("main");
                session.set_muted(m.muted);
                session.set_deafened(m.deafened);
                session.set_output_volume(out_vol);
                m.voice_peers = m.node.voice_members(&cid).into_iter().collect();
                m.voice = Some(session);
                if self.settings.voice_sounds {
                    self.notifier.play(Chime::Join);
                }
                if !mic {
                    let s = lang.t(S::NoMicrophone).to_string();
                    self.toast(s);
                }
                let m = self.main_mut().expect("main");
                if let View::Guild { guild_id, .. } = m.view.clone() {
                    return self.select_scope(View::Guild { guild_id, channel: Some(cid) });
                }
            }
            Message::LeaveVoice => {
                m.voice = None;
                m.node.leave_voice();
                m.cam_frames.clear();
                m.screen_frames.clear();
                m.streaming_peers.clear();
                m.focused_stream = None;
                if self.settings.voice_sounds {
                    self.notifier.play(Chime::Leave);
                }
            }
            Message::ToggleCamera => {
                if let Some(v) = &m.voice
                    && let Err(e) = v.toggle_camera(cam_dev.as_deref())
                {
                    let s = format!("{} ({e})", lang.t(S::NoCamera));
                    self.toast(s);
                }
            }
            Message::OpenScreenPicker => {
                if m.voice.as_ref().is_some_and(|v| v.screen_on()) {
                    if let Some(v) = &m.voice {
                        v.stop_screen();
                    }
                    return Task::none();
                }
                let (sources, error) = match media_rtc::screen::ScreenCapture::connect().and_then(|c| c.sources()) {
                    Ok(s) => (s, None),
                    Err(e) => (vec![], Some(e.to_string())),
                };
                m.modal = Some(Modal::ScreenPicker {
                    sources,
                    selected: 0,
                    quality: crate::settings::quality_of(stream_q),
                    fps: crate::settings::fps_of(stream_f),
                    error,
                });
            }
            Message::GoLive => {
                if let Some(Modal::ScreenPicker { sources, selected, quality, fps, .. }) = m.modal.take() {
                    // A channel set to 720p caps everyone's stream.
                    let cap720 =
                        m.voice.as_ref().is_some_and(|v| m.guilds.iter().any(|g| g.channels.get(&v.channel).is_some_and(|c| c.video_720)));
                    let quality = if cap720 { Quality::P720 } else { quality };
                    let preset = StreamPreset { quality, fps };
                    if cfg!(target_os = "linux") {
                        // The desktop portal shows its own screen/window picker.
                        return Task::perform(crate::media::request_screen(), move |r| Message::ScreenReady(r, preset));
                    }
                    if let (Some(v), Some(src)) = (&m.voice, sources.get(selected))
                        && let Err(e) = v.start_screen(src.clone(), preset)
                    {
                        let s = lang.f(S::ErrorGeneric, &[("e", &e)]);
                        self.toast(s);
                    }
                }
            }
            Message::ScreenReady(r, preset) => match r {
                Ok(grant) => {
                    if let Some(v) = &m.voice {
                        v.start_granted_screen(grant, preset);
                    }
                }
                Err(e) => {
                    let s = lang.f(S::ErrorGeneric, &[("e", &e)]);
                    self.toast(s);
                }
            },
            Message::FocusStream(pk) => m.focused_stream = pk,
            Message::MarkRead(scope) => {
                m.menu = None;
                m.unread.remove(&scope);
                m.mentions.remove(&scope);
            }
            Message::LockChat(scope) => {
                m.menu = None;
                m.unlocked_chats.remove(&scope);
                m.chat_pw.clear();
                self.settings.locked_chats.insert(scope);
                self.settings.save();
                self.toast(lang.t(S::ChatLockedToast).to_string());
            }
            Message::RelockChat(scope) => {
                m.menu = None;
                m.unlocked_chats.remove(&scope);
                m.chat_pw.clear();
            }
            Message::RemoveChatLock(scope) => {
                m.menu = None;
                // Only reachable after unlocking it with the password in this run.
                if m.unlocked_chats.contains(&scope) {
                    self.settings.locked_chats.remove(&scope);
                    self.settings.save();
                    self.toast(lang.t(S::ChatLockRemoved).to_string());
                }
            }
            Message::ChatUnlockInput(s) => {
                m.chat_pw = s;
                m.chat_pw_error = false;
            }
            Message::ChatUnlockSubmit(scope) => {
                if m.chat_pw_working || m.chat_pw.is_empty() {
                    return Task::none();
                }
                m.chat_pw_working = true;
                let pw = std::mem::take(&mut m.chat_pw);
                return Task::perform(
                    async move {
                        let ok = tokio::task::spawn_blocking(move || {
                            core_identity::read_vault_file(&core_identity::paths::vault_path(), &pw).is_ok()
                        })
                        .await
                        .unwrap_or(false);
                        (scope, ok)
                    },
                    |(scope, ok)| Message::ChatUnlockResult(scope, ok),
                );
            }
            Message::ChatUnlockResult(scope, ok) => {
                m.chat_pw_working = false;
                m.chat_pw_error = !ok;
                if ok {
                    m.unlocked_chats.insert(scope);
                    return iced::widget::operation::focus("composer");
                }
                return iced::widget::operation::focus("chat-unlock");
            }
            Message::StopScreen => {
                if let Some(v) = &m.voice {
                    v.stop_screen();
                }
            }
            Message::PeerVolume(pk, vol) => {
                m.peer_volume.insert(pk, vol);
                if let Some(v) = &m.voice {
                    v.set_peer_volume(&pk, vol);
                }
            }
            Message::StartCall(dm) => {
                m.node.ring(&dm, false);
                let _ = dm;
            }
            Message::AcceptCall => {
                m.modal = None;
            }
            Message::FlushDeadDrops => {
                return Task::perform(async move { node.flush_dead_drops().await.map_err(short_err) }, Message::DeadDropsDone);
            }
            Message::PollDeadDrops => {
                return Task::perform(async move { node.poll_dead_drops().await.map_err(short_err) }, Message::DeadDropsDone);
            }
            Message::DeadDropsDone(r) => {
                let s = match r {
                    Ok(n) => lang.f(S::DeadDropsDone, &[("n", &n.to_string())]),
                    Err(e) => lang.f(S::ErrorGeneric, &[("e", &e)]),
                };
                self.toast(s);
            }
            _ => {}
        }
        Task::none()
    }

    fn download_original(&mut self, meta: AttachmentMeta) -> Task<Message> {
        let Some(m) = self.main() else { return Task::none() };
        let cached = match m.media.get(&meta.id) {
            Some(MediaState::Image { bytes, .. } | MediaState::Video { bytes, .. } | MediaState::Ready { bytes }) => Some(bytes.clone()),
            _ => None,
        };
        let node = m.node.clone();
        Task::perform(
            async move {
                let bytes = match cached {
                    Some(b) => b.as_ref().clone(),
                    None => node.download_attachment(&meta).await.map_err(short_err)?,
                };
                let path = unique_path(&downloads_dir(), &meta.filename);
                tokio::fs::write(&path, bytes).await.map_err(short_err)?;
                Ok(path.display().to_string())
            },
            Message::Downloaded,
        )
    }

    fn use_file(&mut self, path: PathBuf, purpose: FilePurpose) -> Task<Message> {
        let lang = self.lang;
        let scope = self.current_scope();
        let gid = self.current_guild();
        let Some(m) = self.main_mut() else { return Task::none() };
        let node = m.node.clone();
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
        match purpose {
            FilePurpose::Attach => {
                let Some(scope) = scope else { return Task::none() };
                let caption = std::mem::take(&mut m.composer);
                m.uploading.push(name.clone());
                let label = lang.f(S::Uploading, &[("name", &name)]);
                self.toast(label);
                Task::perform(
                    async move {
                        let data = tokio::fs::read(&path).await.map_err(short_err)?;
                        node.send_attachment(&scope, &name, &data, caption.trim()).await.map_err(short_err)
                    },
                    Message::Sent,
                )
            }
            FilePurpose::Avatar => Task::perform(
                async move {
                    let data = tokio::fs::read(&path).await.map_err(short_err)?;
                    node.upload_avatar(&data).await.map(|_| ()).map_err(short_err)
                },
                Message::Done,
            ),
            FilePurpose::Banner => Task::perform(
                async move {
                    let data = tokio::fs::read(&path).await.map_err(short_err)?;
                    node.upload_banner(&data).await.map(|_| ()).map_err(short_err)
                },
                Message::Done,
            ),
            FilePurpose::GuildIcon => {
                let Some(gid) = gid else { return Task::none() };
                Task::perform(
                    async move {
                        let data = tokio::fs::read(&path).await.map_err(short_err)?;
                        node.set_guild_icon(&gid, &data).await.map(|_| ()).map_err(short_err)
                    },
                    Message::Done,
                )
            }
        }
    }

    // ------------------------------------------------------------------ view helpers

    /// A chat that needs the password and has not been opened with it in this run.
    pub fn is_chat_locked(&self, scope: &str) -> bool {
        self.settings.locked_chats.contains(scope) && !self.main().is_some_and(|m| m.unlocked_chats.contains(scope))
    }

    pub fn avatar_handle(&self, pk: &PublicId) -> Option<ImgHandle> {
        let m = self.main()?;
        let url = m.node.known_profile(pk)?.profile.avatar_url?;
        match m.avatars.get(&url) {
            Some(AvatarState::Ready(h)) => Some(h.clone()),
            _ => None,
        }
    }

    pub fn banner_handle(&self, pk: &PublicId) -> Option<ImgHandle> {
        let m = self.main()?;
        let url = m.node.known_profile(pk)?.profile.banner_url?;
        match m.avatars.get(&url) {
            Some(AvatarState::Ready(h)) => Some(h.clone()),
            _ => None,
        }
    }

    pub fn guild_icon(&self, g: &GuildState) -> Option<ImgHandle> {
        let m = self.main()?;
        match m.avatars.get(g.icon_url.as_ref()?) {
            Some(AvatarState::Ready(h)) => Some(h.clone()),
            _ => None,
        }
    }

    pub fn friends_with(&self, rel: Relationship) -> Vec<(PublicId, core_identity::SignedProfile)> {
        let Some(m) = self.main() else { return vec![] };
        m.node.friends().entries.into_iter().filter(|(_, e)| e.relationship == rel).map(|(pk, e)| (pk, e.profile)).collect()
    }
}

/// Subscription key wrapper for the node event stream.
pub struct NodeKey(pub RustMeshNode);

impl std::hash::Hash for NodeKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.me().hash(state);
    }
}

fn node_stream(key: &NodeKey) -> impl futures::Stream<Item = Message> + use<> {
    let rx = key.0.subscribe();
    futures::stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(NodeEvent::MediaDatagram { .. }) => continue,
                Ok(ev) => return Some((Message::Node(ev), rx)),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    })
}
