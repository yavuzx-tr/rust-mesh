//! Type-safe bilingual localization (English / Türkçe).
//!
//! Every UI string is a variant of [`S`]. Each variant must provide both translations in
//! the table below, so a missing translation is a compile error, not a runtime surprise.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Language {
    #[default]
    En,
    Tr,
}

impl Language {
    /// Detect from the OS locale (`tr*` → Türkçe, otherwise English).
    pub fn detect() -> Self {
        match sys_locale::get_locale() {
            Some(l) if l.to_lowercase().starts_with("tr") => Language::Tr,
            _ => Language::En,
        }
    }

    pub fn native_name(self) -> &'static str {
        match self {
            Language::En => "English",
            Language::Tr => "Türkçe",
        }
    }

    pub const ALL: [Language; 2] = [Language::En, Language::Tr];

    pub fn t(self, s: S) -> &'static str {
        match self {
            Language::En => s.en(),
            Language::Tr => s.tr(),
        }
    }

    /// Translate and substitute `{key}` placeholders.
    pub fn f(self, s: S, args: &[(&str, &str)]) -> String {
        let mut out = self.t(s).to_string();
        for (k, v) in args {
            out = out.replace(&format!("{{{k}}}"), v);
        }
        out
    }
}

macro_rules! strings {
    ($($key:ident => $en:expr, $tr:expr;)*) => {
        /// A localizable UI string.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum S { $($key),* }
        impl S {
            pub const ALL: &'static [S] = &[$(S::$key),*];
            pub fn en(self) -> &'static str { match self { $(S::$key => $en),* } }
            pub fn tr(self) -> &'static str { match self { $(S::$key => $tr),* } }
        }
    };
}

strings! {
    // ------------------------------------------------------------------ onboarding
    AppName => "RustMesh", "RustMesh";
    Tagline => "Peer-to-peer chat. No servers. No accounts. Just you.", "Eşler arası sohbet. Sunucu yok. Hesap yok. Sadece sen.";
    Welcome => "Welcome to RustMesh", "RustMesh'a hoş geldin";
    CreateIdentity => "Create a new identity", "Yeni kimlik oluştur";
    RestoreIdentity => "Restore from recovery phrase", "Kurtarma ifadesinden geri yükle";
    Language => "Language", "Dil";
    YourPhrase => "Your 12-word recovery phrase", "12 kelimelik kurtarma ifaden";
    PhraseWarning => "These words ARE your account. There is no email, no phone number and no password reset. Anyone holding them owns your identity and your servers. If you lose them and forget your vault password, your account is gone forever.", "Bu kelimeler hesabının TA KENDİSİ. E-posta, telefon numarası veya parola sıfırlama yok. Bu kelimelere sahip olan herkes kimliğine ve sunucularına sahip olur. Kaybedersen ve kasa parolanı unutursan hesabın sonsuza dek gider.";
    CopyPhrase => "Copy words", "Kelimeleri kopyala";
    CopyPhraseHint => "Paste them into an offline note, then clear your clipboard.", "Çevrimdışı bir nota yapıştır, sonra panonu temizle.";
    IWroteItDown => "I wrote these words down somewhere safe and offline", "Bu kelimeleri güvenli ve çevrimdışı bir yere yazdım";
    Continue => "Continue", "Devam";
    Back => "Back", "Geri";
    VerifyPhrase => "Verify your recovery phrase", "Kurtarma ifadeni doğrula";
    VerifyHint => "Type the requested words to prove you saved them.", "Kaydettiğini kanıtlamak için istenen kelimeleri yaz.";
    WordN => "Word #{n}", "{n}. kelime";
    VerifyFailed => "Those words don't match. Check your notes.", "Kelimeler eşleşmiyor. Notlarını kontrol et.";
    SetupProfile => "Set up your profile", "Profilini oluştur";
    Nickname => "Display name", "Görünen ad";
    NicknameHint => "Shown to everyone. You can change it any time.", "Herkese görünür. İstediğin zaman değiştirebilirsin.";
    Username => "Username", "Kullanıcı adı";
    UsernameHint => "Unique. Friends add you with it: 3–32 of a–z, 0–9, _ and .", "Benzersiz. Arkadaşların seni bununla ekler: 3–32 karakter a–z, 0–9, _ ve .";
    UsernameInvalid => "Username must be 3–32 characters: a–z, 0–9, _ or .", "Kullanıcı adı 3–32 karakter olmalı: a–z, 0–9, _ veya .";
    UsernameTaken => "That username is already taken", "Bu kullanıcı adı zaten alınmış";
    VaultWriteFailed => "Could not save the encrypted vault on this device", "Şifreli kasa bu cihaza kaydedilemedi";
    VaultPassword => "Vault password", "Kasa parolası";
    ConfirmPassword => "Confirm password", "Parolayı doğrula";
    PasswordHint => "Encrypts your keys on this device with Argon2id. At least 8 characters.", "Anahtarlarını bu cihazda Argon2id ile şifreler. En az 8 karakter.";
    PasswordMismatch => "Passwords do not match", "Parolalar eşleşmiyor";
    PasswordTooShort => "Password must be at least 8 characters", "Parola en az 8 karakter olmalı";
    NicknameInvalid => "Display name must be 1–32 characters without # or @", "Görünen ad # veya @ içermeden 1–32 karakter olmalı";
    CreateAccount => "Create my identity", "Kimliğimi oluştur";
    EnterPhrase => "Enter your 12 words separated by spaces", "12 kelimeni boşlukla ayırarak gir";
    InvalidPhrase => "Invalid recovery phrase — check spelling and word count", "Geçersiz kurtarma ifadesi — yazımı ve kelime sayısını kontrol et";
    Working => "Working…", "İşleniyor…";
    UnlockTitle => "Welcome back", "Tekrar hoş geldin";
    Unlock => "Unlock", "Kilidi aç";
    WrongPassword => "Wrong password", "Yanlış parola";
    ForgotRestore => "Forgot your password? Restore with your recovery phrase", "Parolanı mı unuttun? Kurtarma ifadenle geri yükle";
    StartingNode => "Joining the peer-to-peer network…", "Eşler arası ağa katılınıyor…";
    StartFailed => "Could not start the network node: {e}", "Ağ düğümü başlatılamadı: {e}";

    // ------------------------------------------------------------------ rail & servers
    Home => "Direct Messages", "Direkt Mesajlar";
    AddServer => "Add a Server", "Sunucu Ekle";
    CreateServer => "Create a Server", "Sunucu Oluştur";
    CreateServerHint => "Your server lives on its members' devices. No one else can read it.", "Sunucun üyelerinin cihazlarında yaşar. Başka kimse okuyamaz.";
    JoinServer => "Join a Server", "Sunucuya Katıl";
    ServerName => "Server name", "Sunucu adı";
    Create => "Create", "Oluştur";
    Join => "Join", "Katıl";
    Cancel => "Cancel", "İptal";
    Close => "Close", "Kapat";
    Save => "Save", "Kaydet";
    InviteCode => "Invite code", "Davet kodu";
    JoinHint => "Enter an invite code such as RM-8F9A-2K7P", "RM-8F9A-2K7P gibi bir davet kodu gir";
    Joining => "Resolving the invite through the DHT…", "Davet DHT üzerinden çözümleniyor…";
    JoinedServer => "Joined {name}", "{name} sunucusuna katıldın";

    // ------------------------------------------------------------------ friends & DMs
    Friends => "Friends", "Arkadaşlar";
    Online => "Online", "Çevrimiçi";
    All => "All", "Tümü";
    Pending => "Pending", "Bekleyen";
    Blocked => "Blocked", "Engellenen";
    AddFriend => "Add Friend", "Arkadaş Ekle";
    AddFriendHint => "Add friends by their username, e.g. @ferris.", "Arkadaşlarını kullanıcı adıyla ekle, ör. @ferris.";
    DisplayNamePlaceholder => "How others will see you", "Başkalarının seni nasıl göreceği";
    UsernamePlaceholder => "username", "kullaniciadi";
    SendRequest => "Send Friend Request", "Arkadaşlık İsteği Gönder";
    RequestSent => "Friend request sent to {who}", "{who} kullanıcısına arkadaşlık isteği gönderildi";
    Accept => "Accept", "Kabul et";
    Decline => "Decline", "Reddet";
    Remove => "Remove", "Kaldır";
    Unblock => "Unblock", "Engeli kaldır";
    Block => "Block", "Engelle";
    Message => "Message", "Mesaj";
    IncomingRequest => "Incoming friend request", "Gelen arkadaşlık isteği";
    OutgoingRequest => "Outgoing friend request", "Giden arkadaşlık isteği";
    NoFriendsHere => "No one's around right now.", "Şu an kimse yok.";
    DirectMessages => "Direct Messages", "Direkt Mesajlar";
    NoDms => "No conversations yet", "Henüz sohbet yok";
    FriendsCount => "{n} friends", "{n} arkadaş";

    // ------------------------------------------------------------------ guild sidebar
    CreateInvite => "Invite People", "İnsanları Davet Et";
    ServerSettings => "Server Settings", "Sunucu Ayarları";
    CreateChannel => "Create Channel", "Kanal Oluştur";
    CreateCategory => "Create Category", "Kategori Oluştur";
    LeaveServer => "Leave Server", "Sunucudan Ayrıl";
    TextChannel => "Text", "Metin";
    VoiceChannel => "Voice", "Ses";
    ChannelName => "Channel name", "Kanal adı";
    CategoryName => "Category name", "Kategori adı";
    Category => "Category", "Kategori";
    NoCategory => "No category", "Kategori yok";
    PrivateChannel => "Private channel — OpenMLS end-to-end encrypted for one role", "Özel kanal — tek bir rol için OpenMLS uçtan uca şifreli";
    RequiredRole => "Visible to role", "Görebilecek rol";
    NoRolesYet => "Create a role in Server Settings first", "Önce Sunucu Ayarları'nda bir rol oluştur";
    Live => "LIVE", "CANLI";
    MaxUses => "Max uses", "Maks. kullanım";
    Unlimited => "Unlimited", "Sınırsız";
    ExpireAfter => "Expire after", "Geçerlilik süresi";
    Never => "Never", "Asla";
    Hours1 => "1 hour", "1 saat";
    Hours24 => "24 hours", "24 saat";
    Days7 => "7 days", "7 gün";
    Generate => "Generate Code", "Kod Oluştur";
    InviteReady => "Share this code. Anyone who has it can join:", "Bu kodu paylaş. Koda sahip olan herkes katılabilir:";
    Copy => "Copy", "Kopyala";
    Copied => "Copied to clipboard", "Panoya kopyalandı";
    PublishingInvite => "Encrypting and publishing the invite…", "Davet şifrelenip yayınlanıyor…";
    LeaveConfirm => "Leave {name}? You will need a new invite to come back.", "{name} sunucusundan ayrılınsın mı? Geri dönmek için yeni bir davet gerekir.";
    OwnerCannotLeave => "Owners cannot leave their own server", "Sahipler kendi sunucularından ayrılamaz";

    // ------------------------------------------------------------------ chat
    MessagePlaceholder => "Message {name}", "{name} kanalına mesaj gönder";
    Edited => "(edited)", "(düzenlendi)";
    Reply => "Reply", "Yanıtla";
    EditMessage => "Edit Message", "Mesajı Düzenle";
    DeleteForEveryone => "Delete for Everyone", "Herkesten Sil";
    DeleteForMe => "Delete for Me", "Benden Sil";
    AddReaction => "Add Reaction", "Tepki Ekle";
    CopyText => "Copy Text", "Metni Kopyala";
    DownloadOriginal => "Download Original", "Orijinali İndir";
    ViewSource => "View Source / Storage Origin", "Kaynağı Gör / Depo Kaynağı";
    CopyRawUrl => "Copy Raw URL", "Ham URL'yi Kopyala";
    OpenRawUrl => "Open Raw Encrypted Blob in Browser", "Ham Şifreli Blobu Tarayıcıda Aç";
    ReplyingTo => "Replying to {name}", "{name} kişisine yanıt veriliyor";
    Locked => "🔒 Encrypted for this private channel's members. Keys arrive when the owner grants you the role.", "🔒 Bu özel kanalın üyeleri için şifreli. Sahip sana rolü verdiğinde anahtarlar gelir.";
    DropToUpload => "Drop to upload — encrypted before it leaves your device", "Yüklemek için bırak — cihazından çıkmadan önce şifrelenir";
    Uploading => "Encrypting & uploading {name}…", "{name} şifrelenip yükleniyor…";
    ConfirmDeleteTitle => "Delete message?", "Mesaj silinsin mi?";
    ConfirmDeleteBody => "It will be removed for everyone and purged from every peer's disk. This cannot be undone.", "Mesaj herkesten kaldırılacak ve tüm eşlerin diskinden temizlenecek. Bu işlem geri alınamaz.";
    Delete => "Delete", "Sil";
    Typing => "{name} is typing…", "{name} yazıyor…";
    WelcomeChannel => "Welcome to #{name}!", "#{name} kanalına hoş geldin!";
    WelcomeChannelBody => "This is the start of #{name}. Messages sync peer-to-peer and are end-to-end encrypted.", "#{name} kanalının başlangıcı. Mesajlar eşler arasında senkronize edilir ve uçtan uca şifrelidir.";
    DmStart => "This is the beginning of your direct message history with {name}.", "{name} ile direkt mesaj geçmişinin başlangıcı.";
    LoadOlder => "Load older messages", "Eski mesajları yükle";
    AttachFile => "Attach a file", "Dosya ekle";
    Emoji => "Emoji", "Emoji";
    SelectFile => "Choose a file", "Bir dosya seç";
    Up => "Up", "Yukarı";
    StorageHost => "Storage host", "Depo sunucusu";
    RawUrl => "Raw encrypted URL", "Ham şifreli URL";
    Cipher => "Cipher", "Şifreleme";
    OriginalSize => "Original size", "Orijinal boyut";
    EncryptedSize => "Encrypted size", "Şifreli boyut";
    Checksum => "SHA-256 (original)", "SHA-256 (orijinal)";
    Saved => "Saved to {path}", "{path} konumuna kaydedildi";
    Decrypting => "Decrypting…", "Şifre çözülüyor…";
    TheaterMode => "Theater mode", "Sinema modu";
    NotInlinePlayable => "This format can't play inline — download it to watch.", "Bu biçim sohbet içinde oynatılamaz — izlemek için indir.";
    OnlyYou => "Only you can see this", "Bunu yalnızca sen görebilirsin";
    NoTextYet => "Pick a channel to start chatting", "Sohbet etmek için bir kanal seç";

    // ------------------------------------------------------------------ members & profiles
    Members => "Members", "Üyeler";
    OfflineGroup => "Offline", "Çevrimdışı";
    OnlineGroup => "Online", "Çevrimiçi";
    Owner => "Server Owner", "Sunucu Sahibi";
    SendDm => "Send Message", "Mesaj Gönder";
    UserVolume => "User Volume", "Kullanıcı Sesi";
    Roles => "Roles", "Roller";
    Kick => "Kick", "At";
    Ban => "Ban", "Yasakla";
    Fingerprint => "Key fingerprint", "Anahtar parmak izi";
    FingerprintHint => "Compare this with your friend in person to rule out impersonation.", "Taklidi önlemek için bunu arkadaşınla yüz yüze karşılaştır.";

    // ------------------------------------------------------------------ presence & dock
    StatusOnline => "Online", "Çevrimiçi";
    StatusIdle => "Idle", "Boşta";
    StatusDnd => "Do Not Disturb", "Rahatsız Etmeyin";
    StatusDndHint => "You will not receive desktop notifications or sounds.", "Masaüstü bildirimi veya ses almayacaksın.";
    StatusInvisible => "Invisible", "Görünmez";
    StatusInvisibleHint => "You will appear offline but keep full access.", "Çevrimdışı görünürsün ama tam erişimin olur.";
    StatusOffline => "Offline", "Çevrimdışı";
    ClickToCopy => "Click to copy", "Kopyalamak için tıkla";
    Mute => "Mute", "Sessize al";
    Deafen => "Deafen", "Sağırlaştır";
    UserSettings => "User Settings", "Kullanıcı Ayarları";

    // ------------------------------------------------------------------ voice & video
    VoiceConnected => "Voice Connected", "Sese Bağlanıldı";
    Disconnect => "Disconnect", "Bağlantıyı Kes";
    Camera => "Camera", "Kamera";
    ShareScreen => "Share Your Screen", "Ekranını Paylaş";
    StopSharing => "Stop Sharing", "Paylaşımı Durdur";
    NoMicrophone => "No microphone available — listen-only mode", "Mikrofon yok — yalnızca dinleme modu";
    ScreenPicker => "Choose what to share", "Neyi paylaşacağını seç";
    Resolution => "Resolution", "Çözünürlük";
    FrameRate => "Frame rate", "Kare hızı";
    GoLive => "Go Live", "Yayına Geç";
    PortalHint => "Your desktop will ask which screen or window to share.", "Masaüstün hangi ekranı veya pencereyi paylaşacağını soracak.";
    WaylandWarning => "Wayland session: only XWayland windows can be captured in this build.", "Wayland oturumu: bu sürümde yalnızca XWayland pencereleri yakalanabilir.";
    NoCapture => "Screen capture is not available in this session.", "Bu oturumda ekran yakalama kullanılamıyor.";
    NoCamera => "No camera found", "Kamera bulunamadı";
    StartCall => "Start Voice Call", "Sesli Arama Başlat";
    IncomingCall => "Incoming call from {name}", "{name} seni arıyor";
    InVoice => "In voice", "Seste";

    // ------------------------------------------------------------------ settings
    SettingsMyAccount => "My Account", "Hesabım";
    SettingsAppearance => "Appearance & Language", "Görünüm ve Dil";
    SettingsNotifications => "Notifications", "Bildirimler";
    SettingsVoice => "Voice & Video", "Ses ve Görüntü";
    SettingsPrivacy => "Privacy & Safety", "Gizlilik ve Güvenlik";
    SettingsStorage => "Storage", "Depolama";
    SettingsAbout => "About", "Hakkında";
    ChangeAvatar => "Change Avatar", "Avatarı Değiştir";
    AvatarPublicNote => "Avatars are public: resized to 128×128 WebP and uploaded unencrypted so every peer can show them.", "Avatarlar herkese açıktır: 128×128 WebP'ye küçültülür ve her eş gösterebilsin diye şifresiz yüklenir.";
    CustomStatus => "Custom status", "Özel durum";
    AboutMe => "About me", "Hakkımda";
    YourTag => "Your username — share it so friends can add you", "Kullanıcı adın — arkadaşların seni eklesin diye paylaş";
    Default => "Default", "Varsayılan";
    AddRole => "Add role", "Rol ekle";
    PastedImage => "Pasted image", "Yapıştırılan görsel";
    PastedImageHint => "Press Enter to send. Text you type becomes its caption.", "Göndermek için Enter'a bas. Yazdığın metin açıklaması olur.";
    AudioDevices => "Microphone & speakers", "Mikrofon ve hoparlör";
    CameraDevices => "Choose camera", "Kamera seç";
    StreamOptions => "Stream quality", "Yayın kalitesi";
    StreamOptionsHint => "Applies the next time you share your screen.", "Bir sonraki ekran paylaşımında uygulanır.";
    DeviceFailed => "Could not open that audio device; check that it is connected.", "Bu ses cihazı açılamadı; bağlı olduğundan emin ol.";
    Search => "Search", "Ara";
    EditProfiles => "Edit profiles", "Profilleri düzenle";
    NoResults => "No matching settings", "Eşleşen ayar yok";
    Off => "Off", "Kapalı";
    Seconds => "{n} seconds", "{n} saniye";
    Minutes => "{n} minutes", "{n} dakika";
    Hours => "{n} hours", "{n} saat";
    Auto => "Auto", "Otomatik";
    Reset => "Reset", "Sıfırla";
    SaveChanges => "Save changes", "Değişiklikleri kaydet";
    UnsavedChanges => "Careful — you have unsaved changes!", "Dikkat — kaydedilmemiş değişikliklerin var!";
    ManageRoles => "Manage roles", "Rolleri yönet";
    TopicPlaceholder => "Let everyone know how to use this channel!", "Bu kanalın nasıl kullanılacağını anlat!";
    SlowMode => "Slow mode", "Yavaş mod";
    SlowModeHint => "Members without Manage Messages or Manage Channels can send one message per this interval.", "Mesajları Yönet veya Kanalları Yönet yetkisi olmayan üyeler bu sürede yalnızca bir mesaj gönderebilir.";
    SlowModeWait => "Slow mode is on. Wait {s} s.", "Yavaş mod açık. {s} sn bekle.";
    ContentVisibility => "Content visibility", "İçerik görünürlüğü";
    ContentDefaultHint => "Channel content is always visible.", "Kanal içeriği her zaman görünür.";
    SpoilerChannel => "Spoiler channel", "Spoiler kanalı";
    SpoilerChannelHint => "Plot twists, heavy topics or other sensitive talk stay hidden until each viewer chooses to see them.", "Olay örgüsü, ağır konular veya diğer hassas sohbetler, kullanıcı görmeyi seçene kadar gizli kalır.";
    AgeRestricted => "Age-restricted channel", "Yaş sınırlı kanal";
    AgeRestrictedHint => "Viewers must confirm they are of legal age before seeing this channel.", "Kullanıcılar bu kanalı görmek için yasal yaşın üstünde olduklarını onaylamalıdır.";
    SpoilerGateTitle => "This channel may contain spoilers", "Bu kanal spoiler içerebilir";
    SpoilerGateBody => "The server marked it as sensitive. Show it only if you are fine with that.", "Sunucu bu kanalı hassas olarak işaretledi. Sorun yoksa göster.";
    ShowChannel => "Show channel", "Kanalı göster";
    AgeGateTitle => "Age-restricted channel", "Yaş sınırlı kanal";
    AgeGateBody => "This channel may contain content for adults only. Confirm that you are of legal age to continue.", "Bu kanal yalnızca yetişkinlere yönelik içerik barındırabilir. Devam etmek için yasal yaşta olduğunu onayla.";
    AgeGateContinue => "I am of legal age — continue", "Yasal yaştayım — devam et";
    ChannelBitrateValue => "Bitrate — {k} kbps", "Bit hızı — {k} kbps";
    ChannelBitrateHint => "Everyone in this channel sends voice at this quality. Above 64 kbps can hurt people on weak connections.", "Bu kanaldaki herkes sesi bu kalitede gönderir. 64 kbps üstü zayıf bağlantılı kişileri olumsuz etkileyebilir.";
    VideoQuality => "Video quality", "Görüntü kalitesi";
    VideoQualityHint => "Sets camera and screen share quality for everyone in the channel. Auto gives the best result.", "Kanaldaki herkes için kamera ve ekran paylaşımı kalitesini belirler. En iyi sonuç için Otomatik seç.";
    UserLimitHint => "Limits how many people can join this voice channel.", "Bu ses kanalına katılabilecek kişi sayısını sınırlar.";
    PrivateChannelRole => "Private — only @{role} can see it", "Özel — yalnızca @{role} görebilir";
    PrivateChannelHint => "Messages are end-to-end encrypted with OpenMLS for holders of this role. Losing the role removes access immediately.", "Mesajlar bu role sahip olanlar için OpenMLS ile uçtan uca şifrelenir. Rol alınınca erişim hemen kesilir.";
    PublicChannel => "Visible to every member", "Her üye görebilir";
    PublicChannelHint => "Anyone whose roles include View Channels can read it. Encrypted with the server key.", "Rolleri Kanalları Görüntüle içeren herkes okuyabilir. Sunucu anahtarıyla şifrelidir.";
    CanView => "Can view", "Görebilir";
    CannotView => "Hidden", "Gizli";
    CanSend => "· can send", "· yazabilir";
    ChannelInvitesHint => "Active invites to this server. Invites open the whole server, not a single channel.", "Bu sunucunun aktif davetleri. Davetler tek bir kanalı değil tüm sunucuyu açar.";
    DeleteChannelWarn => "Deleting #{name} removes it and its history for everyone. This cannot be undone.", "#{name} silinirse kanal ve geçmişi herkes için kaldırılır. Bu geri alınamaz.";
    AboutMeHint => "Visible to everyone who opens your profile. Up to a few sentences.", "Profilini açan herkes görür. Birkaç cümle yeterli.";
    AppSettings => "App settings", "Uygulama ayarları";
    Avatar => "Avatar", "Avatar";
    BannerHint => "Wide image (5:2) at the top of your profile. Public, like your avatar.", "Profilinin üstündeki geniş görsel (5:2). Avatar gibi herkese açıktır.";
    Desktop => "Desktop", "Masaüstü";
    Diagnostics => "Diagnostics", "Tanılama";
    E2eMessages => "End-to-end encrypted messages", "Uçtan uca şifreli mesajlar";
    E2eMessagesHint => "DMs use X25519 keys, server channels the server key, hidden channels OpenMLS. Nobody in between can read them.", "DM'ler X25519, sunucu kanalları sunucu anahtarı, gizli kanallar OpenMLS kullanır. Aradaki kimse okuyamaz.";
    Edit => "Edit", "Düzenle";
    EditProfile => "Edit profile", "Profili düzenle";
    Encryption => "Encryption", "Şifreleme";
    InputGainPct => "Input volume — {v}%", "Giriş sesi — %{v}";
    InputMode => "Input mode", "Giriş modu";
    KbClose => "Close dialogs and menus", "Pencereleri ve menüleri kapat";
    KbMenu => "Message and chat options", "Mesaj ve sohbet seçenekleri";
    KbSend => "Send message", "Mesaj gönder";
    Keybinds => "Shortcuts", "Kısayollar";
    KeybindsHint => "Keyboard and mouse shortcuts available in RustMesh.", "RustMesh'te kullanılabilen klavye ve fare kısayolları.";
    Layout => "Layout", "Düzen";
    LocalStorage => "Local storage", "Yerel depolama";
    LockedChatsCount => "{n} locked — right-click any chat to lock it", "{n} kilitli — kilitlemek için bir sohbete sağ tıkla";
    LockedChats => "Locked chats", "Kilitli sohbetler";
    LockedState => "Locked", "Kilitli";
    Manage => "Manage", "Yönet";
    MeterJoinHint => "Join a voice channel to see your live input level.", "Canlı giriş seviyeni görmek için bir ses kanalına katıl.";
    MeterLive => "Speak: the bar must pass the white line for others to hear you.", "Konuş: başkalarının seni duyması için çubuk beyaz çizgiyi geçmeli.";
    Network => "Network", "Ağ";
    NetworkPrivacy => "Network privacy", "Ağ gizliliği";
    NoiseSuppressionHint => "RNNoise removes keyboard clicks, fans and background noise.", "RNNoise klavye, fan ve arka plan gürültüsünü temizler.";
    NoLockedChats => "No locked chats. Right-click a DM or channel and choose “Lock chat”.", "Kilitli sohbet yok. Bir DM'e veya kanala sağ tıklayıp “Sohbeti kilitle”yi seç.";
    NotifyCallsHint => "Ring when someone calls you in a DM.", "Biri seni DM'den aradığında çal.";
    NotifyDesktopHint => "Show system notifications while RustMesh is in the background.", "RustMesh arka plandayken sistem bildirimleri göster.";
    NotifyDmHint => "Every new direct message.", "Her yeni özel mesaj.";
    NotifyMentionsHint => "When someone @mentions you or @everyone in a server.", "Biri sunucuda seni veya @everyone'ı etiketlediğinde.";
    NotifyFriendsHint => "Incoming friend requests and accepted requests.", "Gelen ve kabul edilen arkadaşlık istekleri.";
    NotifyIdleHint => "Keep playing sounds while you are idle.", "Boşta olduğunda da sesleri çal.";
    NotifySoundsHint => "Short chimes for messages, mentions and requests.", "Mesaj, etiket ve istekler için kısa sesler.";
    NotifyWhat => "Notify me about", "Bana bildir";
    OfflineDelivery => "Offline delivery", "Çevrim dışı teslim";
    OutboxHint => "{n} messages waiting for recipients who are offline. They are kept until delivered.", "{n} mesaj çevrim dışı alıcıları bekliyor. Teslim edilene kadar saklanır.";
    PasswordAndAuth => "Password and authentication", "Parola ve kimlik doğrulama";
    Preview => "Preview", "Önizleme";
    ProfileBanner => "Profile banner", "Profil bannerı";
    ProfilesHint => "How you appear to friends and in servers. Changes are signed and shared with your peers.", "Arkadaşlarına ve sunuculara nasıl göründüğün. Değişiklikler imzalanıp eşlerine iletilir.";
    PronounsPlaceholder => "e.g. they/them", "ör. o";
    PttKey => "Shortcut", "Kısayol";
    PttKeyHint => "Hold the key to talk.", "Konuşmak için tuşu basılı tut.";
    RecoveryPhrase => "Recovery phrase", "Kurtarma ifadesi";
    RightClick => "Right click", "Sağ tık";
    ScreenShare => "Screen share", "Ekran paylaşımı";
    ScreenShareHint => "Your desktop's own picker opens (works on Wayland and X11). Shares appear as a separate tile next to your camera.", "Masaüstünün kendi seçicisi açılır (Wayland ve X11'de çalışır). Paylaşım kameranın yanında ayrı bir kutu olarak görünür.";
    SeedAtRest => "Keys encrypted on this device", "Anahtarlar bu cihazda şifreli";
    SeedAtRestHint => "Your 12 words are stored only as an Argon2id + XChaCha20 vault. The password is asked for locked chats and when “Ask for my password” is on.", "12 kelimen yalnızca Argon2id + XChaCha20 kasası olarak saklanır. Parola kilitli sohbetlerde ve “Parolamı sor” açıkken istenir.";
    SettingsAdvanced => "Advanced", "Gelişmiş";
    SettingsKeybinds => "Shortcuts", "Kısayollar";
    SettingsProfiles => "Profiles", "Profiller";
    SfxVolumeHint => "Join, leave, screen share and notification sounds.", "Katılma, ayrılma, ekran paylaşımı ve bildirim sesleri.";
    ShowMemberList => "Show member list", "Üye listesini göster";
    ShowMemberListHint => "The member column on the right side of servers.", "Sunucuların sağındaki üye sütunu.";
    Sounds => "Sounds", "Sesler";
    StorageHint => "Encrypted messages and media cached on this computer. The oldest history is trimmed first.", "Bu bilgisayarda önbelleğe alınan şifreli mesajlar ve medya. Önce en eski geçmiş silinir.";
    Test => "Test", "Dene";
    TestNotificationHint => "Send yourself a sample notification.", "Kendine örnek bir bildirim gönder.";
    Theme => "Theme", "Tema";
    ThemeHint => "RustMesh Dark — warm, low-glare colors built around the Rust orange.", "RustMesh Koyu — Rust turuncusu etrafında sıcak, göz yormayan renkler.";
    VideoSettings => "Video", "Video";
    VoiceActivity => "Voice activity", "Ses etkinliği";
    VoiceProcessing => "Voice processing", "Ses işleme";
    VoiceSettings => "Voice settings", "Ses ayarları";
    VoiceSounds => "Voice channel sounds", "Ses kanalı sesleri";
    VoiceSoundsHint => "Chimes when people join, leave or start a screen share.", "Biri katıldığında, ayrıldığında veya ekran paylaşınca çalan sesler.";
    ChatLockedTitle => "{name} is locked", "{name} kilitli";
    ChatLockedBody => "Enter your vault password to open this chat. It locks again when RustMesh restarts.", "Bu sohbeti açmak için kasa parolanı gir. RustMesh yeniden başlayınca tekrar kilitlenir.";
    LockChat => "Lock chat", "Sohbeti kilitle";
    LockNow => "Lock now", "Şimdi kilitle";
    RemoveChatLock => "Remove lock", "Kilidi kaldır";
    ChatLockedMenuHint => "Open the chat and enter your password to manage its lock.", "Kilidi yönetmek için sohbeti aç ve parolanı gir.";
    ChatLockedToast => "Chat locked. Your password is needed to open it.", "Sohbet kilitlendi. Açmak için parolan gerekecek.";
    ChatLockRemoved => "Lock removed", "Kilit kaldırıldı";
    LockedChatNotice => "New message in a locked chat", "Kilitli bir sohbette yeni mesaj";
    CopyId => "Copy ID", "Kimliği kopyala";
    MarkAsRead => "Mark as read", "Okundu işaretle";
    ScreenOf => "{name}'s screen", "{name} — ekran";
    FocusStream => "Focus this stream", "Bu yayını büyüt";
    ExitFocus => "Back to grid", "Izgaraya dön";
    BackupTitle => "Encrypted backup", "Şifreli yedek";
    BackupHint => "Your profile, friends, DMs and servers (including roles and bans) are encrypted with keys from your 12 words and stored on anonymous hosts. Friends and server members keep the pointers alive. Restoring your words on a new device brings everything back.", "Profilin, arkadaşların, DM'lerin ve sunucuların (roller ve yasaklar dahil) 12 kelimenden türetilen anahtarlarla şifrelenip anonim sunuculara konur. Arkadaşların ve sunucu üyeleri işaretçileri canlı tutar. Kelimelerini yeni bir cihazda girince her şey geri gelir.";
    BackupNow => "Back up now", "Şimdi yedekle";
    BackingUp => "Backing up…", "Yedekleniyor…";
    BackupDone => "Encrypted backup uploaded", "Şifreli yedek yüklendi";
    BackupUpToDate => "Backup is already up to date", "Yedek zaten güncel";
    Pronouns => "Pronouns", "Zamirler";
    AccentColor => "Profile color", "Profil rengi";
    AccentColorHint => "Used for your banner when you have no banner image.", "Banner görselin yoksa bannerında kullanılır.";
    ChangeBanner => "Change banner", "Banner değiştir";
    RemoveBanner => "Remove banner", "Banner'ı kaldır";
    RevealPhrase => "Reveal recovery phrase", "Kurtarma ifadesini göster";
    HidePhrase => "Hide recovery phrase", "Kurtarma ifadesini gizle";
    AskPassword => "Ask for my vault password when RustMesh starts", "RustMesh açılırken kasa parolamı sor";
    AskPasswordHint => "When off, this device unlocks automatically with a key kept in your system keychain. Your password is never stored.", "Kapalıyken bu cihaz, sistem anahtarlığında tutulan bir anahtarla otomatik açılır. Parolan asla saklanmaz.";
    DangerZone => "Irreversible-loss warning", "Geri alınamaz kayıp uyarısı";
    DangerBody => "There is no account recovery. If you lose your 12 words AND forget your vault password, this identity and every server you own are permanently unrecoverable.", "Hesap kurtarma yoktur. 12 kelimeni kaybeder VE kasa parolanı unutursan bu kimlik ve sahibi olduğun tüm sunucular kalıcı olarak kurtarılamaz.";
    ProfileSaved => "Profile updated", "Profil güncellendi";
    NotifyDm => "Direct messages", "Direkt mesajlar";
    NotifyMentions => "Mentions (@you, @everyone)", "Bahsetmeler (@sen, @everyone)";
    NotifyFriendRequests => "Friend requests", "Arkadaşlık istekleri";
    NotifyCalls => "Incoming calls", "Gelen aramalar";
    NotifySounds => "Play notification sounds", "Bildirim sesleri çal";
    NotifyIdleSounds => "Play sounds while Idle", "Boştayken ses çal";
    NotifyDesktop => "Desktop notifications", "Masaüstü bildirimleri";
    TestNotification => "Send a test notification", "Test bildirimi gönder";
    TestNotificationBody => "Notifications are working.", "Bildirimler çalışıyor.";
    DndActive => "Do Not Disturb is on — all popups and sounds are suppressed.", "Rahatsız Etmeyin açık — tüm açılır bildirimler ve sesler bastırılıyor.";
    InputDevice => "Input device", "Giriş cihazı";
    OutputDevice => "Output device", "Çıkış cihazı";
    NoiseSuppression => "AI noise suppression (RNNoise)", "Yapay zekâ gürültü engelleme (RNNoise)";
    PushToTalk => "Push-to-talk (hold F9)", "Bas-konuş (F9'u basılı tut)";
    VadThreshold => "Input sensitivity: {db} dB", "Giriş hassasiyeti: {db} dB";
    OutputVolume => "Output volume: {v}%", "Çıkış sesi: %{v}";
    SfxVolume => "Sound effects volume (join/leave, notifications): {v}%", "Efekt sesi (giriş/çıkış, bildirimler): %{v}";
    VoiceBitrate => "Voice quality: {k} kbps", "Ses kalitesi: {k} kbps";
    VoiceBitrateHint => "Higher sounds better but uses more bandwidth. A channel's own bitrate overrides this.", "Yüksek değer daha iyi ses verir ama daha fazla bant genişliği kullanır. Kanalın kendi ayarı bunu geçersiz kılar.";
    ChannelFull => "This voice channel is full", "Bu ses kanalı dolu";
    InputGain => "Input volume", "Giriş sesi";
    DefaultDevice => "System default", "Sistem varsayılanı";
    HideLocalIp => "Hide local IP addresses", "Yerel IP adreslerini gizle";
    HideLocalIpHint => "Never publish LAN addresses; peers reach you via public addresses or relays.", "LAN adreslerini asla yayınlama; eşler sana genel adresler veya aktarıcılar üzerinden ulaşır.";
    UseRelays => "Encrypted relay fallback", "Şifreli aktarıcı yedeği";
    UseRelaysHint => "Used only when hole punching fails. Relays forward end-to-end encrypted QUIC traffic and cannot read it.", "Yalnızca delik açma başarısız olursa kullanılır. Aktarıcılar uçtan uca şifreli QUIC trafiğini iletir, okuyamaz.";
    PortRange => "Preferred UDP port range (optional)", "Tercih edilen UDP port aralığı (isteğe bağlı)";
    PortRangeHint => "Leave empty to let the OS pick a free port. Busy ports fall back automatically.", "İşletim sisteminin boş port seçmesi için boş bırak. Dolu portlar otomatik olarak değiştirilir.";
    RestartRequired => "Takes effect after restart", "Yeniden başlatınca etkinleşir";
    NodeId => "Node ID", "Düğüm kimliği";
    BoundSockets => "Bound sockets", "Bağlı soketler";
    PortSourceLabel => "Port source", "Port kaynağı";
    PortEphemeral => "OS-assigned (conflict-free)", "İşletim sistemi atadı (çakışmasız)";
    PortPreferred => "Preferred range", "Tercih edilen aralık";
    PortFallback => "Preferred range busy → OS-assigned", "Tercih edilen aralık dolu → işletim sistemi atadı";
    Peers => "Connected peers", "Bağlı eşler";
    DiskCap => "Local cache limit", "Yerel önbellek sınırı";
    DiskUsage => "Encrypted database size", "Şifreli veritabanı boyutu";
    Outbox => "Undelivered messages (outbox)", "Teslim edilmemiş mesajlar (giden kutusu)";
    FlushNow => "Publish dead-drops now", "Ölü-bırakmaları şimdi yayınla";
    PollNow => "Check offline mailboxes now", "Çevrimdışı posta kutularını şimdi kontrol et";
    DeadDropsDone => "Dead-drop sync complete ({n})", "Ölü-bırakma senkronizasyonu tamamlandı ({n})";
    Version => "Version", "Sürüm";
    AboutBody => "RustMesh is free, open-source, serverless software. Your messages live only on your devices and your friends' devices.", "RustMesh özgür, açık kaynaklı, sunucusuz bir yazılımdır. Mesajların yalnızca senin ve arkadaşlarının cihazlarında yaşar.";
    License => "License", "Lisans";
    LockAndQuit => "Lock & Quit", "Kilitle ve Çık";

    // ------------------------------------------------------------------ server settings
    Overview => "Overview", "Genel Bakış";
    CreateRole => "Create Role", "Rol Oluştur";
    RoleName => "Role name", "Rol adı";
    RoleColor => "Color", "Renk";
    Hoist => "Display members separately", "Üyeleri ayrı göster";
    PermManageMessages => "Manage Messages", "Mesajları Yönet";
    PermAdmin => "Administrator", "Yönetici";
    PermKick => "Kick Members", "Üyeleri At";
    PermBan => "Ban Members", "Üyeleri Yasakla";
    PermManageChannels => "Manage Channels", "Kanalları Yönet";
    PermManageRoles => "Manage Roles", "Rolleri Yönet";
    PermManageGuild => "Manage Server", "Sunucuyu Yönet";
    PermCreateInvite => "Create Invite", "Davet Oluştur";
    PermViewChannels => "View Channels", "Kanalları Görüntüle";
    PermSendMessages => "Send Messages", "Mesaj Gönder";
    PermAttachFiles => "Attach Files", "Dosya Ekle";
    PermAddReactions => "Add Reactions", "Tepki Ekle";
    PermMentionEveryone => "Mention @everyone", "@everyone Bahset";
    PermConnect => "Connect to voice", "Sese Bağlan";
    PermSpeak => "Speak", "Konuş";
    PermStream => "Video & screen share", "Video ve ekran paylaşımı";
    PermAdminHint => "Members with this role have every permission and bypass channel restrictions.", "Bu role sahip üyeler tüm izinlere sahiptir ve kanal kısıtlamalarını aşar.";
    RoleSaved => "Role saved", "Rol kaydedildi";
    NewRole => "New role", "Yeni rol";
    SaveRole => "Save role", "Rolü kaydet";
    DeleteRole => "Delete role", "Rolü sil";
    EditRole => "Edit role", "Rolü düzenle";
    Permissions => "Permissions", "İzinler";
    RolesHint => "Roles higher in the list outrank the ones below. You can only edit roles below your own.", "Listede yukarıdaki roller alttakilerden üstündür. Yalnızca kendi rolünün altındakileri düzenleyebilirsin.";
    EveryoneHint => "@everyone applies to all members.", "@everyone tüm üyelere uygulanır.";
    MoveUp => "Move up", "Yukarı taşı";
    MoveDown => "Move down", "Aşağı taşı";
    Bans => "Bans", "Yasaklar";
    NoBans => "No banned members.", "Yasaklanmış üye yok.";
    Unban => "Revoke ban", "Yasağı kaldır";
    BansHint => "Bans are part of the signed server log, replicated by every member and backed up encrypted.", "Yasaklar imzalı sunucu kaydının parçasıdır; her üyede çoğaltılır ve şifreli yedeklenir.";
    Invites => "Invites", "Davetler";
    NoInvites => "No active invites.", "Aktif davet yok.";
    Revoked => "Revoked", "İptal edildi";
    InviteUses => "{n} uses", "{n} kullanım";
    InviteUsesMax => "{n}/{max} uses", "{n}/{max} kullanım";
    Expires => "Expires {t}", "Bitiş {t}";
    NeverExpires => "Never expires", "Süresiz";
    InviteExpired => "Expired", "Süresi doldu";
    CreatedBy => "by {who}", "oluşturan {who}";
    ChannelSettings => "Channel settings", "Kanal ayarları";
    ChannelTopic => "Topic", "Konu";
    ChannelSaved => "Channel saved", "Kanal kaydedildi";
    ChannelBitrate => "Bitrate", "Bit hızı";
    ChannelBitrateDefault => "Each listener's own setting", "Her dinleyicinin kendi ayarı";
    UserLimit => "User limit", "Kullanıcı sınırı";
    DeleteChannel => "Delete channel", "Kanalı sil";
    DeleteChannelConfirm => "Yes, delete this channel and its history for everyone", "Evet, bu kanalı ve geçmişini herkes için sil";
    ServerIcon => "Server icon", "Sunucu simgesi";
    ChangeIcon => "Change Icon", "Simgeyi Değiştir";
    Grant => "Grant", "Ver";
    Revoke => "Revoke", "Geri al";

    // ------------------------------------------------------------------ notifications
    NewDm => "{name}", "{name}";
    Mentioned => "{name} mentioned you", "{name} senden bahsetti";
    FriendRequestNotif => "{name} sent you a friend request", "{name} sana arkadaşlık isteği gönderdi";
    OfflineDelivered => "{n} offline deliveries received", "{n} çevrimdışı teslimat alındı";
    ErrorGeneric => "Something went wrong: {e}", "Bir şeyler ters gitti: {e}";

    // ------------------------------------------------------------------ easter eggs
    MascotHello => "Beep boop! I'm Clawd, your pixel pal. No servers were harmed in the making of this chat.", "Bip bop! Ben Clawd, piksel dostun. Bu sohbetin yapımında hiçbir sunucuya zarar verilmedi.";
    MascotParty => "Party mode unlocked! ↑↑↓↓←→←→BA", "Parti modu açıldı! ↑↑↓↓←→←→BA";
    MascotCommand => "Clawd waves from your RAM. Nothing was sent to anyone.", "Clawd RAM'inden el sallıyor. Kimseye hiçbir şey gönderilmedi.";
    MascotAbout => "Click me to change my outfit.", "Kıyafetimi değiştirmek için bana tıkla.";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_string_is_translated() {
        assert!(S::ALL.len() > 200);
        for s in S::ALL {
            assert!(!s.en().trim().is_empty(), "{s:?} missing English");
            assert!(!s.tr().trim().is_empty(), "{s:?} missing Turkish");
        }
    }

    #[test]
    fn placeholders_match_between_languages() {
        let ph = |t: &str| {
            let mut v: Vec<String> = t.split('{').skip(1).filter_map(|p| p.split_once('}').map(|x| x.0.to_string())).collect();
            v.sort();
            v
        };
        for s in S::ALL {
            assert_eq!(ph(s.en()), ph(s.tr()), "{s:?} placeholder mismatch");
        }
        assert_eq!(Language::Tr.f(S::WordN, &[("n", "3")]), "3. kelime");
    }
}
