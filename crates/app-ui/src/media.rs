//! A live voice/video session: routes media datagrams between the node and the
//! media-rtc pipelines without going through the UI event loop.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use core_identity::PublicId;
use media_player::AudioSink;
use media_rtc::voice::PeerAudio;
use media_rtc::{MediaKind, MediaPacket, RemoteVideo, SimulcastEncoder, StreamPreset, VoiceEngine, VoiceSettings};
use net_p2p::{NodeEvent, RustMeshNode};

/// A screen-capture stream granted by the desktop portal (Linux), ready to be shared.
#[derive(Clone)]
pub struct ScreenGrant {
    #[cfg(target_os = "linux")]
    cap: std::sync::Arc<media_rtc::portal::PortalCapture>,
}

impl std::fmt::Debug for ScreenGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ScreenGrant")
    }
}

/// Ask the desktop (XDG portal) for a screen or window to share.
pub async fn request_screen() -> Result<ScreenGrant, String> {
    #[cfg(target_os = "linux")]
    {
        media_rtc::portal::PortalCapture::start().await.map(|c| ScreenGrant { cap: std::sync::Arc::new(c) }).map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("screen sharing through the desktop portal is only available on Linux in this build".into())
    }
}

/// Latest decoded frame of a remote (or local) video stream.
#[derive(Clone)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
    pub at: Instant,
}

/// Receive-only audio path used when no microphone is available.
struct ListenOnly {
    peers: Mutex<HashMap<[u8; 32], PeerAudio>>,
    sink: Option<AudioSink>,
}

pub struct MediaSession {
    pub channel: String,
    node: RustMeshNode,
    /// Swappable so the microphone / speakers can change mid-call.
    voice: Arc<std::sync::RwLock<Option<Arc<VoiceEngine>>>>,
    listen: Option<Arc<ListenOnly>>,
    pub frames: Arc<Mutex<HashMap<(PublicId, u8), VideoFrame>>>,
    /// Our own webcam preview.
    pub local_camera: Arc<Mutex<Option<VideoFrame>>>,
    /// Our own screen-share preview (a separate tile, never mixed with the camera).
    pub local_screen: Arc<Mutex<Option<VideoFrame>>>,
    alive: Arc<AtomicBool>,
    camera_on: Arc<AtomicBool>,
    screen_on: Arc<AtomicBool>,
    pub mic_available: bool,
}

impl MediaSession {
    /// Start voice for `channel`. Never fails: without a microphone it runs listen-only.
    pub fn start(node: RustMeshNode, channel: String, settings: VoiceSettings) -> Self {
        let voice = Self::open_engine(&node, settings);
        let listen = if voice.is_none() {
            Some(Arc::new(ListenOnly { peers: Mutex::new(HashMap::new()), sink: AudioSink::open().ok() }))
        } else {
            None
        };
        let s = Self {
            mic_available: voice.is_some(),
            channel,
            node: node.clone(),
            voice: Arc::new(std::sync::RwLock::new(voice)),
            listen,
            frames: Arc::new(Mutex::new(HashMap::new())),
            local_camera: Arc::new(Mutex::new(None)),
            local_screen: Arc::new(Mutex::new(None)),
            alive: Arc::new(AtomicBool::new(true)),
            camera_on: Arc::new(AtomicBool::new(false)),
            screen_on: Arc::new(AtomicBool::new(false)),
        };
        s.spawn_router();
        if let Some(l) = &s.listen {
            let l = l.clone();
            let alive = s.alive.clone();
            std::thread::spawn(move || {
                let mut mix = vec![0f32; 480];
                while alive.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(10));
                    let Some(sink) = &l.sink else { continue };
                    if sink.queued_seconds() > 0.12 {
                        continue;
                    }
                    mix.iter_mut().for_each(|v| *v = 0.0);
                    for p in l.peers.lock().unwrap_or_else(|p| p.into_inner()).values_mut() {
                        p.pull(480, &mut mix);
                    }
                    sink.push(&mix, 1);
                }
            });
        }
        s
    }

    fn open_engine(node: &RustMeshNode, settings: VoiceSettings) -> Option<Arc<VoiceEngine>> {
        let send_node = node.clone();
        VoiceEngine::start(settings, move |pkt| {
            send_node.send_media(Bytes::from(pkt));
        })
        .map(Arc::new)
        .map_err(|e| tracing::info!(error = %e, "voice capture unavailable; listen-only"))
        .ok()
    }

    fn engine(&self) -> Option<Arc<VoiceEngine>> {
        self.voice.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Reopen the microphone and speakers (after a device change) without leaving the call.
    pub fn restart_audio(&self, settings: VoiceSettings, muted: bool, deafened: bool, volume: f32, peers: &HashMap<PublicId, f32>) -> bool {
        // Drop the old engine first so the devices are free.
        *self.voice.write().unwrap_or_else(|p| p.into_inner()) = None;
        let Some(e) = Self::open_engine(&self.node, settings) else { return false };
        e.set_muted(muted);
        e.set_deafened(deafened);
        e.set_output_volume(volume);
        for (pk, v) in peers {
            e.set_peer_volume(pk.as_bytes(), *v);
        }
        *self.voice.write().unwrap_or_else(|p| p.into_inner()) = Some(e);
        true
    }

    fn spawn_router(&self) {
        let mut rx = self.node.subscribe();
        let voice = self.voice.clone();
        let listen = self.listen.clone();
        let frames = self.frames.clone();
        let alive = self.alive.clone();
        tokio::spawn(async move {
            let mut decoders: HashMap<(PublicId, u8), RemoteVideo> = HashMap::new();
            while alive.load(Ordering::Relaxed) {
                let ev = match tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
                    Ok(Ok(ev)) => ev,
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) | Err(_) => continue,
                    Ok(Err(_)) => break,
                };
                let NodeEvent::MediaDatagram { peer, data } = ev else { continue };
                let Some(pkt) = MediaPacket::decode(&data) else { continue };
                if pkt.kind == MediaKind::Audio {
                    let engine = voice.read().unwrap_or_else(|p| p.into_inner()).clone();
                    if let Some(v) = &engine {
                        v.receive(*peer.as_bytes(), &data);
                    } else if let Some(l) = &listen {
                        let mut peers = l.peers.lock().unwrap_or_else(|p| p.into_inner());
                        if let std::collections::hash_map::Entry::Vacant(e) = peers.entry(*peer.as_bytes())
                            && let Ok(pa) = PeerAudio::new()
                        {
                            e.insert(pa);
                        }
                        if let Some(pa) = peers.get_mut(peer.as_bytes()) {
                            pa.push(pkt);
                        }
                    }
                    continue;
                }
                let key = (peer, pkt.kind as u8);
                let dec = match decoders.entry(key) {
                    std::collections::hash_map::Entry::Occupied(o) => o.into_mut(),
                    std::collections::hash_map::Entry::Vacant(v) => match RemoteVideo::new() {
                        Ok(d) => v.insert(d),
                        Err(_) => continue,
                    },
                };
                if let Some(f) = dec.push(pkt) {
                    frames
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .insert(key, VideoFrame { width: f.width, height: f.height, rgba: Arc::new(f.rgba), at: Instant::now() });
                }
            }
        });
    }

    pub fn set_muted(&self, m: bool) {
        if let Some(v) = self.engine() {
            v.set_muted(m);
        }
    }

    pub fn set_deafened(&self, d: bool) {
        if let Some(v) = self.engine() {
            v.set_deafened(d);
        }
        if let Some(l) = &self.listen
            && let Some(s) = &l.sink
        {
            s.set_muted(d);
        }
    }

    pub fn set_output_volume(&self, v: f32) {
        if let Some(e) = self.engine() {
            e.set_output_volume(v);
        }
        if let Some(l) = &self.listen
            && let Some(s) = &l.sink
        {
            s.set_volume(v);
        }
    }

    pub fn set_ptt(&self, down: bool) {
        if let Some(v) = self.engine() {
            v.set_ptt(down);
        }
    }

    pub fn update_settings(&self, s: VoiceSettings) {
        if let Some(v) = self.engine() {
            v.update_settings(s);
        }
    }

    pub fn is_speaking(&self, who: &PublicId, me: &PublicId) -> bool {
        if who == me {
            return self.engine().is_some_and(|v| v.is_speaking());
        }
        if let Some(v) = self.engine() {
            return v.peer_speaking(who.as_bytes());
        }
        self.listen
            .as_ref()
            .is_some_and(|l| l.peers.lock().unwrap_or_else(|p| p.into_inner()).get(who.as_bytes()).is_some_and(|p| p.is_speaking()))
    }

    pub fn input_level_db(&self) -> f32 {
        self.engine().map(|v| v.input_level_db()).unwrap_or(-120.0)
    }

    pub fn set_peer_volume(&self, who: &PublicId, vol: f32) {
        if let Some(v) = self.engine() {
            v.set_peer_volume(who.as_bytes(), vol);
        }
    }

    fn fresh(&self, who: &PublicId, kinds: [MediaKind; 2]) -> Option<VideoFrame> {
        let frames = self.frames.lock().unwrap_or_else(|p| p.into_inner());
        kinds.iter().find_map(|k| frames.get(&(*who, *k as u8)).filter(|f| f.at.elapsed() < Duration::from_millis(1500)).cloned())
    }

    /// A peer's current webcam frame (high layer preferred).
    pub fn camera_frame(&self, who: &PublicId) -> Option<VideoFrame> {
        self.fresh(who, [MediaKind::CameraHigh, MediaKind::CameraLow])
    }

    /// A peer's current screen-share frame (high layer preferred).
    pub fn screen_frame(&self, who: &PublicId) -> Option<VideoFrame> {
        self.fresh(who, [MediaKind::ScreenHigh, MediaKind::ScreenLow])
    }

    pub fn camera_on(&self) -> bool {
        self.camera_on.load(Ordering::Relaxed)
    }

    pub fn screen_on(&self) -> bool {
        self.screen_on.load(Ordering::Relaxed)
    }

    /// Toggle the webcam. Returns an error message if no camera can be opened.
    pub fn toggle_camera(&self, device: Option<&str>) -> Result<(), String> {
        if self.camera_on.swap(false, Ordering::SeqCst) {
            *self.local_camera.lock().unwrap_or_else(|p| p.into_inner()) = None;
            self.announce_media();
            return Ok(());
        }
        let cams = media_rtc::webcam::list_cameras();
        let cam = device.and_then(|d| cams.iter().find(|c| c.path == d)).or(cams.first()).ok_or("no camera")?.clone();
        let mut camera = media_rtc::webcam::Camera::open(&cam.path, 1280, 720).map_err(|e| e.to_string())?;
        self.camera_on.store(true, Ordering::SeqCst);
        let on = self.camera_on.clone();
        let alive = self.alive.clone();
        let node = self.node.clone();
        let preview = self.local_camera.clone();
        self.announce_media();
        let screen_on = self.screen_on.clone();
        std::thread::spawn(move || {
            let Ok(mut enc) = SimulcastEncoder::new(false, StreamPreset::default()) else { return };
            let start = Instant::now();
            while on.load(Ordering::Relaxed) && alive.load(Ordering::Relaxed) {
                let Ok(rgb) = camera.next_rgb() else { break };
                let (w, h) = camera.dimensions();
                set_preview(&preview, &rgb, w, h, PREVIEW_W);
                if let Ok(pkts) = enc.encode(&rgb, w, h, start.elapsed().as_millis() as u32) {
                    for p in pkts {
                        node.send_media(Bytes::from(p.encode()));
                    }
                }
            }
            on.store(false, Ordering::SeqCst);
            // Clear the last frame so the avatar comes back instead of a frozen picture.
            *preview.lock().unwrap_or_else(|p| p.into_inner()) = None;
            node.set_voice_media(false, screen_on.load(Ordering::SeqCst));
        });
        Ok(())
    }

    /// Tell peers whether our camera / screen share is on (they show the avatar otherwise).
    fn announce_media(&self) {
        self.node.set_voice_media(self.camera_on(), self.screen_on());
    }

    pub fn stop_screen(&self) {
        self.screen_on.store(false, Ordering::SeqCst);
        *self.local_screen.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.announce_media();
    }

    /// Share a screen or window chosen through the desktop portal (Wayland and X11 desktops).
    pub fn start_granted_screen(&self, grant: ScreenGrant, preset: StreamPreset) {
        #[cfg(target_os = "linux")]
        self.start_portal_screen(grant.cap, preset);
        #[cfg(not(target_os = "linux"))]
        let _ = (grant, preset);
    }

    #[cfg(target_os = "linux")]
    fn start_portal_screen(&self, cap: std::sync::Arc<media_rtc::portal::PortalCapture>, preset: StreamPreset) {
        self.screen_on.store(true, Ordering::SeqCst);
        self.announce_media();
        let on = self.screen_on.clone();
        let cam = self.camera_on.clone();
        let alive = self.alive.clone();
        let node = self.node.clone();
        let preview = self.local_screen.clone();
        std::thread::spawn(move || {
            let Ok(mut enc) = SimulcastEncoder::new(true, preset) else { return };
            let interval = Duration::from_secs_f64(1.0 / preset.fps.hz() as f64);
            let start = Instant::now();
            let mut last_seq = 0;
            while on.load(Ordering::Relaxed) && alive.load(Ordering::Relaxed) && cap.is_alive() {
                let t0 = Instant::now();
                if let Some(f) = cap.latest() {
                    // Re-send the last frame now and then even when the screen is static.
                    if f.seq != last_seq || t0.duration_since(start).as_millis() % 1000 < interval.as_millis() {
                        last_seq = f.seq;
                        set_preview(&preview, &f.rgb, f.width, f.height, SCREEN_PREVIEW_W);
                        if let Ok(pkts) = enc.encode(&f.rgb, f.width, f.height, start.elapsed().as_millis() as u32) {
                            for p in pkts {
                                node.send_media(Bytes::from(p.encode()));
                            }
                        }
                    }
                }
                if let Some(rest) = interval.checked_sub(t0.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
            cap.stop();
            on.store(false, Ordering::SeqCst);
            *preview.lock().unwrap_or_else(|p| p.into_inner()) = None;
            node.set_voice_media(cam.load(Ordering::SeqCst), false);
        });
    }

    /// Start sharing a capture source.
    pub fn start_screen(&self, source: media_rtc::screen::CaptureSource, preset: StreamPreset) -> Result<(), String> {
        let cap = media_rtc::screen::ScreenCapture::connect().map_err(|e| e.to_string())?;
        self.screen_on.store(true, Ordering::SeqCst);
        self.announce_media();
        let on = self.screen_on.clone();
        let cam = self.camera_on.clone();
        let alive = self.alive.clone();
        let node = self.node.clone();
        let preview = self.local_screen.clone();
        std::thread::spawn(move || {
            let Ok(mut enc) = SimulcastEncoder::new(true, preset) else { return };
            let interval = Duration::from_secs_f64(1.0 / preset.fps.hz() as f64);
            let start = Instant::now();
            while on.load(Ordering::Relaxed) && alive.load(Ordering::Relaxed) {
                let t0 = Instant::now();
                let Ok((w, h, rgb)) = cap.grab(&source) else { break };
                set_preview(&preview, &rgb, w, h, SCREEN_PREVIEW_W);
                if let Ok(pkts) = enc.encode(&rgb, w, h, start.elapsed().as_millis() as u32) {
                    for p in pkts {
                        node.send_media(Bytes::from(p.encode()));
                    }
                }
                if let Some(rest) = interval.checked_sub(t0.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
            on.store(false, Ordering::SeqCst);
            *preview.lock().unwrap_or_else(|p| p.into_inner()) = None;
            node.set_voice_media(cam.load(Ordering::SeqCst), false);
        });
        Ok(())
    }
}

/// Max width of the local camera preview.
const PREVIEW_W: usize = 640;
/// Max width of the local screen-share preview.
const SCREEN_PREVIEW_W: usize = 1920;

fn set_preview(slot: &Arc<Mutex<Option<VideoFrame>>>, rgb: &[u8], w: usize, h: usize, max_w: usize) {
    // Camera previews stay small; screen previews keep enough pixels for readable text.
    let (pw, ph) = if w > max_w { (max_w, h * max_w / w.max(1)) } else { (w, h) };
    let scaled = media_rtc::video::scale_rgb(rgb, w, h, pw, ph);
    let mut rgba = Vec::with_capacity(pw * ph * 4);
    for px in scaled.as_chunks::<3>().0 {
        rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
    }
    *slot.lock().unwrap_or_else(|p| p.into_inner()) =
        Some(VideoFrame { width: pw as u32, height: ph as u32, rgba: Arc::new(rgba), at: Instant::now() });
}

impl Drop for MediaSession {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        self.camera_on.store(false, Ordering::SeqCst);
        self.screen_on.store(false, Ordering::SeqCst);
    }
}
