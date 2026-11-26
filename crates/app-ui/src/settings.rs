//! Non-secret, per-device UI settings (`settings.json`).

use core_identity::PresenceStatus;
use media_rtc::VoiceSettings;
use serde::{Deserialize, Serialize};

use crate::i18n::Language;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// `None` until chosen; then auto-detected from the OS locale.
    pub language: Option<Language>,
    pub status: PresenceStatus,
    pub notify_desktop: bool,
    pub notify_dm: bool,
    pub notify_mentions: bool,
    pub notify_friend_requests: bool,
    pub notify_calls: bool,
    pub notify_sounds: bool,
    pub notify_idle_sounds: bool,
    pub voice: VoiceSettings,
    pub hide_local_ip: bool,
    pub use_relays: bool,
    /// e.g. "42000-42100"; empty = OS-assigned.
    pub port_range: String,
    pub disk_cap_gb: u32,
    pub auto_idle_minutes: u32,
    pub show_member_list: bool,
    /// Unlock automatically on this device (device key in the OS keychain).
    pub remember_device: bool,
    /// Sound-effect volume (join/leave, notifications), 0.0 – 2.0.
    pub sfx_volume: f32,
    /// Voice output volume, 0.0 – 2.0.
    pub output_volume: f32,
    /// DMs / channels that need the vault password to open (ids only, no content).
    pub locked_chats: std::collections::BTreeSet<String>,
    /// Join/leave and screen-share sounds in voice channels.
    pub voice_sounds: bool,
    /// Age-restricted channels the user confirmed (ids only).
    pub age_confirmed: std::collections::BTreeSet<String>,
    /// Last screen-share quality: 0 = 720p, 1 = 1080p, 2 = native.
    pub stream_quality: u8,
    /// Last screen-share frame rate: 0 = 15, 1 = 30, 2 = 60.
    pub stream_fps: u8,
    /// Webcam device path (`None` = first camera).
    pub camera_device: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: None,
            status: PresenceStatus::Online,
            notify_desktop: true,
            notify_dm: true,
            notify_mentions: true,
            notify_friend_requests: true,
            notify_calls: true,
            notify_sounds: true,
            notify_idle_sounds: false,
            voice: VoiceSettings::default(),
            hide_local_ip: false,
            use_relays: true,
            port_range: String::new(),
            disk_cap_gb: 2,
            auto_idle_minutes: 5,
            show_member_list: true,
            remember_device: true,
            sfx_volume: 1.0,
            output_volume: 1.0,
            locked_chats: Default::default(),
            voice_sounds: true,
            age_confirmed: Default::default(),
            stream_quality: 1,
            stream_fps: 1,
            camera_device: None,
        }
    }
}

impl AppSettings {
    pub fn load() -> Self {
        std::fs::read(core_identity::paths::settings_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let path = core_identity::paths::settings_path();
        if let Some(p) = path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn language(&self) -> Language {
        self.language.unwrap_or_else(Language::detect)
    }

    /// Parse the preferred port range.
    pub fn port_range(&self) -> Option<(u16, u16)> {
        let (a, b) = self.port_range.split_once('-')?;
        let (a, b): (u16, u16) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        (a > 0 && b >= a).then_some((a, b))
    }
}

pub fn quality_of(i: u8) -> media_rtc::Quality {
    [media_rtc::Quality::P720, media_rtc::Quality::P1080, media_rtc::Quality::Native][(i as usize).min(2)]
}

pub fn fps_of(i: u8) -> media_rtc::Fps {
    [media_rtc::Fps::F15, media_rtc::Fps::F30, media_rtc::Fps::F60][(i as usize).min(2)]
}

pub fn quality_index(q: media_rtc::Quality) -> u8 {
    match q {
        media_rtc::Quality::P720 => 0,
        media_rtc::Quality::P1080 => 1,
        media_rtc::Quality::Native => 2,
    }
}

pub fn fps_index(f: media_rtc::Fps) -> u8 {
    match f {
        media_rtc::Fps::F15 => 0,
        media_rtc::Fps::F30 => 1,
        media_rtc::Fps::F60 => 2,
    }
}
