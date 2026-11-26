//! Webcam capture.
//!
//! Linux: direct V4L2 (`/dev/video*`) with memory-mapped buffers, YUYV or MJPEG.
//! Other platforms: not available in this build (reported as `Unsupported`).

/// A capture device found on the system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraInfo {
    pub path: String,
    pub name: String,
}

#[derive(Debug, thiserror::Error)]
pub enum CameraError {
    #[error("camera capture is not supported on this platform in this build")]
    Unsupported,
    #[error("camera I/O error: {0}")]
    Io(String),
    #[error("camera format not supported: {0}")]
    Format(String),
}

/// Convert packed YUYV (YUV 4:2:2) to RGB24.
pub fn yuyv_to_rgb(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 3);
    for px in src.as_chunks::<4>().0.iter().take(w * h / 2) {
        let (y0, u, y1, v) = (px[0] as f32, px[1] as f32 - 128.0, px[2] as f32, px[3] as f32 - 128.0);
        for y in [y0, y1] {
            let r = y + 1.402 * v;
            let g = y - 0.344_136 * u - 0.714_136 * v;
            let b = y + 1.772 * u;
            out.extend_from_slice(&[r.clamp(0.0, 255.0) as u8, g.clamp(0.0, 255.0) as u8, b.clamp(0.0, 255.0) as u8]);
        }
    }
    out
}

#[cfg(target_os = "linux")]
mod v4l2 {
    //! Minimal V4L2 bindings (64-bit Linux layouts from `linux/videodev2.h`).
    #![allow(unsafe_code)]

    use std::fs::{File, OpenOptions};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;

    use super::{CameraError, CameraInfo};

    const fn ioc(dir: u64, nr: u64, size: u64) -> u64 {
        (dir << 30) | (size << 16) | ((b'V' as u64) << 8) | nr
    }
    const READ: u64 = 2;
    const WRITE: u64 = 1;
    const VIDIOC_QUERYCAP: u64 = ioc(READ, 0, 104);
    const VIDIOC_S_FMT: u64 = ioc(READ | WRITE, 5, 208);
    const VIDIOC_REQBUFS: u64 = ioc(READ | WRITE, 8, 20);
    const VIDIOC_QUERYBUF: u64 = ioc(READ | WRITE, 9, 88);
    const VIDIOC_QBUF: u64 = ioc(READ | WRITE, 15, 88);
    const VIDIOC_DQBUF: u64 = ioc(READ | WRITE, 17, 88);
    const VIDIOC_STREAMON: u64 = ioc(WRITE, 18, 4);
    const VIDIOC_STREAMOFF: u64 = ioc(WRITE, 19, 4);
    const BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
    const MEMORY_MMAP: u32 = 1;
    const CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
    const fn fourcc(s: &[u8; 4]) -> u32 {
        (s[0] as u32) | ((s[1] as u32) << 8) | ((s[2] as u32) << 16) | ((s[3] as u32) << 24)
    }
    pub const YUYV: u32 = fourcc(b"YUYV");
    pub const MJPG: u32 = fourcc(b"MJPG");

    #[repr(C)]
    struct Capability {
        driver: [u8; 16],
        card: [u8; 32],
        bus_info: [u8; 32],
        version: u32,
        capabilities: u32,
        device_caps: u32,
        reserved: [u32; 3],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PixFormat {
        width: u32,
        height: u32,
        pixelformat: u32,
        field: u32,
        bytesperline: u32,
        sizeimage: u32,
        colorspace: u32,
        priv_: u32,
        flags: u32,
        enc: u32,
        quantization: u32,
        xfer_func: u32,
    }

    #[repr(C, align(8))]
    struct Format {
        type_: u32,
        _pad: u32,
        pix: PixFormat,
        _raw: [u8; 200 - 48],
    }

    #[repr(C)]
    struct RequestBuffers {
        count: u32,
        type_: u32,
        memory: u32,
        capabilities: u32,
        flags: u8,
        reserved: [u8; 3],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Buffer {
        index: u32,
        type_: u32,
        bytesused: u32,
        flags: u32,
        field: u32,
        _pad0: u32,
        timestamp: [i64; 2],
        timecode: [u32; 4],
        sequence: u32,
        memory: u32,
        offset: u64,
        length: u32,
        reserved2: u32,
        request_fd: u32,
        _pad1: u32,
    }

    const _: () = assert!(std::mem::size_of::<Capability>() == 104);
    const _: () = assert!(std::mem::size_of::<Format>() == 208);
    const _: () = assert!(std::mem::size_of::<RequestBuffers>() == 20);
    const _: () = assert!(std::mem::size_of::<Buffer>() == 88);

    fn xioctl<T>(fd: i32, req: u64, arg: &mut T) -> std::io::Result<()> {
        loop {
            // SAFETY: `arg` points to a properly sized, initialized `#[repr(C)]` struct whose
            // size is encoded in `req`, exactly as the V4L2 ABI requires.
            let r = unsafe { libc::ioctl(fd, req as _, arg as *mut T) };
            if r == -1 {
                let e = std::io::Error::last_os_error();
                if e.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(e);
            }
            return Ok(());
        }
    }

    fn cstr(b: &[u8]) -> String {
        let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..end]).trim().to_string()
    }

    pub fn list() -> Vec<CameraInfo> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir("/dev") else { return out };
        let mut paths: Vec<String> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path().to_string_lossy().to_string())
            .filter(|p| p.starts_with("/dev/video"))
            .collect();
        paths.sort();
        for path in paths {
            let Ok(f) = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(&path) else { continue };
            // SAFETY: Capability is plain old data; all-zero is a valid initial value.
            let mut cap: Capability = unsafe { std::mem::zeroed() };
            if xioctl(f.as_raw_fd(), VIDIOC_QUERYCAP, &mut cap).is_ok() && cap.device_caps & CAP_VIDEO_CAPTURE != 0 {
                out.push(CameraInfo { path: path.clone(), name: cstr(&cap.card) });
            }
        }
        out
    }

    struct Mapped {
        ptr: *mut libc::c_void,
        len: usize,
    }

    /// An open, streaming capture device.
    pub struct Capture {
        file: File,
        buffers: Vec<Mapped>,
        pub width: usize,
        pub height: usize,
        pub format: u32,
    }

    // SAFETY: the mapped buffers are only accessed through `&mut self`.
    unsafe impl Send for Capture {}

    impl Capture {
        pub fn open(path: &str, width: u32, height: u32) -> Result<Self, CameraError> {
            let file = OpenOptions::new().read(true).write(true).open(path).map_err(|e| CameraError::Io(e.to_string()))?;
            let fd = file.as_raw_fd();
            let io = |e: std::io::Error| CameraError::Io(e.to_string());
            let mut negotiated = None;
            for pf in [YUYV, MJPG] {
                // SAFETY: Format is plain old data; all-zero is valid.
                let mut fmt: Format = unsafe { std::mem::zeroed() };
                fmt.type_ = BUF_TYPE_VIDEO_CAPTURE;
                fmt.pix.width = width;
                fmt.pix.height = height;
                fmt.pix.pixelformat = pf;
                fmt.pix.field = 1; // V4L2_FIELD_NONE
                if xioctl(fd, VIDIOC_S_FMT, &mut fmt).is_ok() && fmt.pix.pixelformat == pf {
                    negotiated = Some(fmt.pix);
                    break;
                }
            }
            let pix = negotiated.ok_or_else(|| CameraError::Format("neither YUYV nor MJPEG accepted".into()))?;
            let mut req = RequestBuffers {
                count: 4,
                type_: BUF_TYPE_VIDEO_CAPTURE,
                memory: MEMORY_MMAP,
                capabilities: 0,
                flags: 0,
                reserved: [0; 3],
            };
            xioctl(fd, VIDIOC_REQBUFS, &mut req).map_err(io)?;
            let mut buffers = Vec::new();
            for i in 0..req.count {
                // SAFETY: Buffer is plain old data; all-zero is valid.
                let mut b: Buffer = unsafe { std::mem::zeroed() };
                b.type_ = BUF_TYPE_VIDEO_CAPTURE;
                b.memory = MEMORY_MMAP;
                b.index = i;
                xioctl(fd, VIDIOC_QUERYBUF, &mut b).map_err(io)?;
                // SAFETY: mapping a driver-provided buffer of `length` bytes at `offset`.
                let ptr = unsafe {
                    libc::mmap(
                        std::ptr::null_mut(),
                        b.length as usize,
                        libc::PROT_READ | libc::PROT_WRITE,
                        libc::MAP_SHARED,
                        fd,
                        b.offset as libc::off_t,
                    )
                };
                if ptr == libc::MAP_FAILED {
                    return Err(CameraError::Io("mmap failed".into()));
                }
                buffers.push(Mapped { ptr, len: b.length as usize });
                xioctl(fd, VIDIOC_QBUF, &mut b).map_err(io)?;
            }
            let mut ty: i32 = BUF_TYPE_VIDEO_CAPTURE as i32;
            xioctl(fd, VIDIOC_STREAMON, &mut ty).map_err(io)?;
            Ok(Self { file, buffers, width: pix.width as usize, height: pix.height as usize, format: pix.pixelformat })
        }

        /// Block until the next frame and return it as RGB24.
        pub fn next_rgb(&mut self) -> Result<Vec<u8>, CameraError> {
            let fd = self.file.as_raw_fd();
            // SAFETY: Buffer is plain old data; all-zero is valid.
            let mut b: Buffer = unsafe { std::mem::zeroed() };
            b.type_ = BUF_TYPE_VIDEO_CAPTURE;
            b.memory = MEMORY_MMAP;
            xioctl(fd, VIDIOC_DQBUF, &mut b).map_err(|e| CameraError::Io(e.to_string()))?;
            let m = &self.buffers[b.index as usize];
            let used = (b.bytesused as usize).min(m.len);
            // SAFETY: the driver filled `used` bytes of this mapped buffer before DQBUF returned.
            let data = unsafe { std::slice::from_raw_parts(m.ptr as *const u8, used) }.to_vec();
            xioctl(fd, VIDIOC_QBUF, &mut b).map_err(|e| CameraError::Io(e.to_string()))?;
            match self.format {
                YUYV => Ok(super::yuyv_to_rgb(&data, self.width, self.height)),
                MJPG => super::mjpeg_to_rgb(&data),
                other => Err(CameraError::Format(format!("pixel format {other:#x}"))),
            }
        }
    }

    impl Drop for Capture {
        fn drop(&mut self) {
            let mut ty: i32 = BUF_TYPE_VIDEO_CAPTURE as i32;
            let _ = xioctl(self.file.as_raw_fd(), VIDIOC_STREAMOFF, &mut ty);
            for m in &self.buffers {
                // SAFETY: unmapping exactly the regions mapped in `open`.
                unsafe { libc::munmap(m.ptr, m.len) };
            }
        }
    }
}

/// MJPEG frame → RGB24 via the pure-Rust JPEG decoder.
pub fn mjpeg_to_rgb(data: &[u8]) -> Result<Vec<u8>, CameraError> {
    let img = image::load_from_memory_with_format(data, image::ImageFormat::Jpeg).map_err(|e| CameraError::Format(e.to_string()))?;
    Ok(img.to_rgb8().into_raw())
}

/// Enumerate cameras.
pub fn list_cameras() -> Vec<CameraInfo> {
    #[cfg(target_os = "linux")]
    {
        v4l2::list()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

/// An open camera producing RGB24 frames.
pub struct Camera {
    #[cfg(target_os = "linux")]
    inner: v4l2::Capture,
}

impl Camera {
    pub fn open(path: &str, width: u32, height: u32) -> Result<Self, CameraError> {
        #[cfg(target_os = "linux")]
        {
            Ok(Self { inner: v4l2::Capture::open(path, width, height)? })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (path, width, height);
            Err(CameraError::Unsupported)
        }
    }

    pub fn dimensions(&self) -> (usize, usize) {
        #[cfg(target_os = "linux")]
        {
            (self.inner.width, self.inner.height)
        }
        #[cfg(not(target_os = "linux"))]
        {
            (0, 0)
        }
    }

    pub fn next_rgb(&mut self) -> Result<Vec<u8>, CameraError> {
        #[cfg(target_os = "linux")]
        {
            self.inner.next_rgb()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err(CameraError::Unsupported)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuyv_gray_and_listing_does_not_panic() {
        let rgb = yuyv_to_rgb(&[128, 128, 128, 128], 2, 1);
        assert_eq!(rgb, vec![128, 128, 128, 128, 128, 128]);
        let _ = list_cameras();
    }
}
