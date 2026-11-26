//! Wayland (and X11) screen capture through the XDG Desktop Portal ScreenCast interface.
//!
//! The portal shows the desktop's own picker (screen / window), then hands us a PipeWire remote
//! fd and node id. A PipeWire stream thread receives raw video frames, converts them to RGB24
//! and keeps the latest one for the encoder. Works on KDE Plasma, GNOME and wlroots desktops.

use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ashpd::desktop::PersistMode;
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use pipewire as pw;
use pw::properties::properties;
use pw::spa;

use crate::screen::ScreenError;

/// Latest captured frame (RGB24).
#[derive(Clone)]
pub struct RgbFrame {
    pub width: usize,
    pub height: usize,
    pub rgb: Arc<Vec<u8>>,
    pub seq: u64,
}

/// A running portal screen capture.
pub struct PortalCapture {
    latest: Arc<Mutex<Option<RgbFrame>>>,
    alive: Arc<AtomicBool>,
    stop_tx: Mutex<Option<pw::channel::Sender<()>>>,
}

impl PortalCapture {
    /// Ask the desktop for a screen or window (shows the system picker) and start streaming.
    pub async fn start() -> Result<Self, ScreenError> {
        let err = |e: ashpd::Error| ScreenError::X11(format!("screen-cast portal: {e}"));
        let proxy = Screencast::new().await.map_err(err)?;
        let session = proxy.create_session(Default::default()).await.map_err(err)?;
        proxy
            .select_sources(
                &session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(CursorMode::EMBEDDED)
                    .set_sources(SourceType::MONITOR | SourceType::WINDOW)
                    .set_multiple(false)
                    .set_persist_mode(PersistMode::DoNot),
            )
            .await
            .map_err(err)?;
        let response = proxy.start(&session, None, Default::default()).await.map_err(err)?.response().map_err(err)?;
        let stream = response.streams().first().cloned().ok_or_else(|| ScreenError::X11("no screen or window was selected".into()))?;
        let fd = proxy.open_pipe_wire_remote(&session, Default::default()).await.map_err(err)?;
        let node_id = stream.pipe_wire_node_id();

        let latest = Arc::new(Mutex::new(None));
        let alive = Arc::new(AtomicBool::new(true));
        let (stop_tx, stop_rx) = pw::channel::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let (l, a) = (latest.clone(), alive.clone());
        std::thread::Builder::new()
            .name("rustmesh-pipewire".into())
            .spawn(move || {
                // Keep the portal session alive for as long as the stream runs.
                let _session = session;
                if let Err(e) = run_stream(node_id, fd, l, stop_rx, &ready_tx) {
                    let _ = ready_tx.send(Err(e.to_string()));
                }
                a.store(false, Ordering::SeqCst);
            })
            .map_err(|e| ScreenError::X11(e.to_string()))?;
        match ready_rx.recv_timeout(std::time::Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(Self { latest, alive, stop_tx: Mutex::new(Some(stop_tx)) }),
            Ok(Err(e)) => Err(ScreenError::X11(format!("PipeWire: {e}"))),
            Err(_) => Err(ScreenError::X11("PipeWire stream did not start".into())),
        }
    }

    /// The most recent frame, if any arrived yet.
    pub fn latest(&self) -> Option<RgbFrame> {
        self.latest.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// Whether the stream is still running (the user can stop sharing from the desktop too).
    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn stop(&self) {
        if let Some(tx) = self.stop_tx.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for PortalCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

struct UserData {
    format: spa::param::video::VideoInfoRaw,
    seq: u64,
}

fn to_rgb(src: &[u8], width: usize, height: usize, stride: usize, format: spa::param::video::VideoFormat) -> Option<Vec<u8>> {
    use spa::param::video::VideoFormat as F;
    let (bpp, order): (usize, [usize; 3]) = match format {
        F::BGRx | F::BGRA => (4, [2, 1, 0]),
        F::RGBx | F::RGBA => (4, [0, 1, 2]),
        F::xBGR | F::ABGR => (4, [3, 2, 1]),
        F::xRGB | F::ARGB => (4, [1, 2, 3]),
        F::RGB => (3, [0, 1, 2]),
        F::BGR => (3, [2, 1, 0]),
        _ => return None,
    };
    let stride = if stride == 0 { width * bpp } else { stride };
    if src.len() < stride * height.saturating_sub(1) + width * bpp {
        return None;
    }
    let mut out = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        let row = &src[y * stride..y * stride + width * bpp];
        for px in row.chunks_exact(bpp) {
            out.extend_from_slice(&[px[order[0]], px[order[1]], px[order[2]]]);
        }
    }
    Some(out)
}

fn run_stream(
    node_id: u32,
    fd: OwnedFd,
    latest: Arc<Mutex<Option<RgbFrame>>>,
    stop_rx: pw::channel::Receiver<()>,
    ready: &std::sync::mpsc::Sender<Result<(), String>>,
) -> Result<(), pw::Error> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextBox::new(mainloop.loop_(), None)?;
    let core = context.connect_fd(fd, None)?;
    let stream = pw::stream::StreamBox::new(
        &core,
        "rustmesh-screen",
        properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )?;
    let _listener = stream
        .add_local_listener_with_user_data(UserData { format: Default::default(), seq: 0 })
        .param_changed(|_, ud, id, param| {
            let Some(param) = param else { return };
            if id != pw::spa::param::ParamType::Format.as_raw() {
                return;
            }
            if let Ok((pw::spa::param::format::MediaType::Video, pw::spa::param::format::MediaSubtype::Raw)) =
                pw::spa::param::format_utils::parse_format(param)
            {
                let _ = ud.format.parse(param);
            }
        })
        .process(move |stream, ud| {
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let datas = buffer.datas_mut();
            let Some(data) = datas.first_mut() else { return };
            let size = ud.format.size();
            let (w, h) = (size.width as usize, size.height as usize);
            if w == 0 || h == 0 {
                return;
            }
            let stride = data.chunk().stride().max(0) as usize;
            let format = ud.format.format();
            let Some(bytes) = data.data() else { return };
            if let Some(rgb) = to_rgb(bytes, w, h, stride, format) {
                ud.seq += 1;
                *latest.lock().unwrap_or_else(|p| p.into_inner()) = Some(RgbFrame { width: w, height: h, rgb: Arc::new(rgb), seq: ud.seq });
            }
        })
        .register()?;

    let obj = pw::spa::pod::object!(
        pw::spa::utils::SpaTypes::ObjectParamFormat,
        pw::spa::param::ParamType::EnumFormat,
        pw::spa::pod::property!(pw::spa::param::format::FormatProperties::MediaType, Id, pw::spa::param::format::MediaType::Video),
        pw::spa::pod::property!(pw::spa::param::format::FormatProperties::MediaSubtype, Id, pw::spa::param::format::MediaSubtype::Raw),
        pw::spa::pod::property!(
            pw::spa::param::format::FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            pw::spa::param::video::VideoFormat::BGRx,
            pw::spa::param::video::VideoFormat::BGRx,
            pw::spa::param::video::VideoFormat::BGRA,
            pw::spa::param::video::VideoFormat::RGBx,
            pw::spa::param::video::VideoFormat::RGBA,
            pw::spa::param::video::VideoFormat::RGB,
            pw::spa::param::video::VideoFormat::BGR,
        ),
        pw::spa::pod::property!(
            pw::spa::param::format::FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            pw::spa::utils::Rectangle { width: 1920, height: 1080 },
            pw::spa::utils::Rectangle { width: 1, height: 1 },
            pw::spa::utils::Rectangle { width: 8192, height: 8192 }
        ),
        pw::spa::pod::property!(
            pw::spa::param::format::FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            pw::spa::utils::Fraction { num: 30, denom: 1 },
            pw::spa::utils::Fraction { num: 0, denom: 1 },
            pw::spa::utils::Fraction { num: 144, denom: 1 }
        ),
    );
    let values: Vec<u8> =
        pw::spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &pw::spa::pod::Value::Object(obj))
            .map_err(|_| pw::Error::CreationFailed)?
            .0
            .into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&values).ok_or(pw::Error::CreationFailed)?];
    stream.connect(
        spa::utils::Direction::Input,
        Some(node_id),
        pw::stream::StreamFlags::AUTOCONNECT | pw::stream::StreamFlags::MAP_BUFFERS,
        &mut params,
    )?;
    let ml = mainloop.clone();
    let _stop = stop_rx.attach(mainloop.loop_(), move |_| ml.quit());
    let _ = ready.send(Ok(()));
    mainloop.run();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bgrx_to_rgb_with_stride() {
        // 2×1 BGRx frame with 4 bytes of row padding.
        let src = [10, 20, 30, 0, 40, 50, 60, 0, 9, 9, 9, 9];
        let rgb = to_rgb(&src, 2, 1, 12, spa::param::video::VideoFormat::BGRx).unwrap();
        assert_eq!(rgb, vec![30, 20, 10, 60, 50, 40]);
    }
}
