//! Native desktop notifications (D-Bus `org.freedesktop.Notifications` / Windows toast)
//! and synthesized notification chimes, with presence-aware suppression rules.

use std::sync::{Arc, Mutex};

use core_identity::PresenceStatus;
use media_player::{AudioSink, PIPELINE_RATE};
use net_p2p::NotifyKind;

use crate::settings::AppSettings;

/// Synthesized sound effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chime {
    DmPop,
    Mention,
    Ring,
    Join,
    Leave,
    /// A screen share started (ours or someone's in our voice channel).
    StreamStart,
    StreamStop,
    FriendRequest,
}

fn tone(out: &mut Vec<f32>, freqs: &[f32], start: f32, dur: f32, amp: f32) {
    let s0 = (start * PIPELINE_RATE as f32) as usize;
    let n = (dur * PIPELINE_RATE as f32) as usize;
    if out.len() < s0 + n {
        out.resize(s0 + n, 0.0);
    }
    for i in 0..n {
        let t = i as f32 / PIPELINE_RATE as f32;
        // Fast attack, exponential decay: a soft "glass" bell.
        let env = (t * 400.0).min(1.0) * (-t * 9.0 / dur).exp();
        let v: f32 = freqs.iter().enumerate().map(|(k, f)| (2.0 * std::f32::consts::PI * f * t).sin() / (k as f32 + 1.0)).sum();
        out[s0 + i] += v * env * amp;
    }
}

/// Mono 48 kHz samples for a chime.
pub fn synth(chime: Chime) -> Vec<f32> {
    let mut v = Vec::new();
    match chime {
        Chime::DmPop => {
            tone(&mut v, &[880.0, 1760.0], 0.0, 0.12, 0.25);
            tone(&mut v, &[1318.5, 2637.0], 0.08, 0.22, 0.22);
        }
        Chime::Mention => {
            tone(&mut v, &[1046.5, 2093.0, 3139.5], 0.0, 0.18, 0.22);
            tone(&mut v, &[1568.0, 3136.0], 0.12, 0.35, 0.2);
        }
        Chime::Ring => {
            for k in 0..3 {
                let t = k as f32 * 0.6;
                tone(&mut v, &[440.0, 480.0], t, 0.4, 0.18);
            }
        }
        Chime::Join => {
            tone(&mut v, &[587.3, 1174.7], 0.0, 0.14, 0.5);
            tone(&mut v, &[880.0, 1760.0], 0.1, 0.26, 0.5);
        }
        Chime::Leave => {
            tone(&mut v, &[880.0, 1760.0], 0.0, 0.14, 0.5);
            tone(&mut v, &[587.3, 1174.7], 0.1, 0.26, 0.5);
        }
        Chime::StreamStart => {
            // Rising three-note sweep, distinct from join/leave.
            tone(&mut v, &[523.25, 1046.5], 0.0, 0.1, 0.45);
            tone(&mut v, &[659.25, 1318.5], 0.08, 0.1, 0.45);
            tone(&mut v, &[1046.5, 2093.0], 0.16, 0.3, 0.45);
        }
        Chime::StreamStop => {
            tone(&mut v, &[1046.5, 2093.0], 0.0, 0.1, 0.45);
            tone(&mut v, &[659.25, 1318.5], 0.08, 0.1, 0.45);
            tone(&mut v, &[523.25, 1046.5], 0.16, 0.3, 0.45);
        }
        Chime::FriendRequest => {
            tone(&mut v, &[783.99, 1567.98], 0.0, 0.14, 0.2);
            tone(&mut v, &[987.77, 1975.5], 0.1, 0.14, 0.2);
            tone(&mut v, &[1174.66, 2349.3], 0.2, 0.3, 0.2);
        }
    }
    v
}

/// Owns the (lazily opened) chime output device.
#[derive(Clone)]
pub struct Notifier {
    sink: Arc<Mutex<Option<Arc<AudioSink>>>>,
    /// Sound-effect volume (0.0 – 2.0), stored as f32 bits.
    volume: Arc<std::sync::atomic::AtomicU32>,
}

impl Default for Notifier {
    fn default() -> Self {
        Self { sink: Arc::default(), volume: Arc::new(std::sync::atomic::AtomicU32::new(1.0f32.to_bits())) }
    }
}

impl Notifier {
    pub fn set_volume(&self, v: f32) {
        self.volume.store(v.clamp(0.0, 2.0).to_bits(), std::sync::atomic::Ordering::Relaxed);
    }

    pub fn play(&self, chime: Chime) {
        let vol = f32::from_bits(self.volume.load(std::sync::atomic::Ordering::Relaxed));
        let sink = {
            let mut s = self.sink.lock().unwrap_or_else(|p| p.into_inner());
            if s.is_none() {
                *s = AudioSink::open().ok().map(Arc::new);
            }
            s.clone()
        };
        if let Some(sink) = sink {
            let samples: Vec<f32> = synth(chime).into_iter().map(|s| (s * vol).clamp(-1.0, 1.0)).collect();
            sink.push(&samples, 1);
        }
    }

    /// Decide whether to show a popup and/or play a sound.
    /// Returns `(popup, sound)`.
    pub fn decide(kind: NotifyKind, s: &AppSettings, status: PresenceStatus, focused_on_scope: bool) -> (bool, Option<Chime>) {
        if status == PresenceStatus::DoNotDisturb {
            return (false, None);
        }
        let enabled = match kind {
            NotifyKind::DirectMessage => s.notify_dm,
            NotifyKind::Mention => s.notify_mentions,
            NotifyKind::FriendRequest => s.notify_friend_requests,
            NotifyKind::IncomingCall => s.notify_calls,
        };
        if !enabled || focused_on_scope {
            return (false, None);
        }
        let idle_quiet = status == PresenceStatus::Idle && !s.notify_idle_sounds;
        let chime = match kind {
            NotifyKind::DirectMessage => Chime::DmPop,
            NotifyKind::Mention => Chime::Mention,
            NotifyKind::FriendRequest => Chime::FriendRequest,
            NotifyKind::IncomingCall => Chime::Ring,
        };
        (s.notify_desktop, (s.notify_sounds && !idle_quiet).then_some(chime))
    }
}

/// Show a native desktop notification.
pub async fn desktop(title: String, body: String) {
    let mut n = notify_rust::Notification::new();
    n.appname("RustMesh").summary(&title).body(&body).icon("rustmesh");
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Err(e) = n.show_async().await {
            tracing::debug!(error = %e, "desktop notification failed");
        }
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = tokio::task::spawn_blocking(move || n.show()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dnd_suppresses_everything_and_idle_is_quiet() {
        let s = AppSettings::default();
        assert_eq!(Notifier::decide(NotifyKind::DirectMessage, &s, PresenceStatus::DoNotDisturb, false), (false, None));
        assert_eq!(Notifier::decide(NotifyKind::Mention, &s, PresenceStatus::Online, false), (true, Some(Chime::Mention)));
        assert_eq!(Notifier::decide(NotifyKind::Mention, &s, PresenceStatus::Idle, false), (true, None));
        assert_eq!(Notifier::decide(NotifyKind::DirectMessage, &s, PresenceStatus::Online, true), (false, None));
        assert!(!synth(Chime::Ring).is_empty());
        assert!(synth(Chime::DmPop).iter().all(|v| v.abs() <= 1.0));
    }
}
