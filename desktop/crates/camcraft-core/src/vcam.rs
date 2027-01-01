//! Linux virtual camera sinks (`PipeWire` native + `v4l2loopback` fallback) and abstraction traits.
//!
//! Follows `docs/DESIGN.md` §3.1 and `docs/PLAN.md` (Stage 4):
//! - Provides the cross-platform [`VirtualCameraSink`] trait.
//! - Exposes [`PipeWireCameraSink`] via runtime-dlopen `libpipewire-0.3` ([`pipewire`]).
//! - Implements [`V4l2LoopbackSink`] for Linux `/dev/video*` devices.
//! - Auto-discovers devices with card label `"CamCraft"`.
//! - Dynamically reconfigures `V4L2_BUF_TYPE_VIDEO_OUTPUT` formats (`YU12` / `YUV420P`).
//! - Emits standalone standby frames when the phone is not streaming or reconnecting.

#[cfg(target_os = "linux")]
#[path = "vcam_pw.rs"]
pub mod pipewire;

#[cfg(target_os = "linux")]
pub use pipewire::PipeWireCameraSink;
#[cfg(target_os = "linux")]
use pipewire::{PlaneScaler, fit_yuv420p};

#[cfg(target_os = "windows")]
#[path = "vcam_win.rs"]
pub mod windows;

#[cfg(target_os = "windows")]
pub use windows::{
    CamCraftDirectShowSink, ObsVirtualCamSink, find_camcraft_dshow_dll,
    is_camcraft_dshow_registered, is_obs_vcam_installed, register_camcraft_dshow_via_uac,
    unregister_camcraft_dshow_via_uac,
};

use std::fmt;
#[cfg(target_os = "linux")]
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::Command;
use std::str::FromStr;
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};
use thiserror::Error;
#[cfg(target_os = "linux")]
use tracing::{debug, info, warn};
#[cfg(target_os = "linux")]
use v4l::FourCC;
#[cfg(target_os = "linux")]
use v4l::capability::Flags as CapFlags;
#[cfg(target_os = "linux")]
use v4l::format::Format;
#[cfg(target_os = "linux")]
use v4l::video::traits::Output;

#[cfg(target_os = "linux")]
use crate::{CoreError, VideoOutputSink};

/// Errors encountered in virtual camera device interactions.
#[derive(Debug, Error)]
pub enum VcamError {
    /// Device node could not be opened or initialized.
    #[error("Failed to open V4L2 device '{path}': {details}")]
    DeviceOpen { path: PathBuf, details: String },

    /// Querying device capabilities failed or device lacks video output capabilities.
    #[error("Device '{path}' is not a valid V4L2 video output device: {details}")]
    InvalidCapabilities { path: PathBuf, details: String },

    /// Format negotiation (VIDIOC_S_FMT) failed.
    #[error("Failed to set video format on '{path}' ({width}x{height}): {details}")]
    FormatError {
        path: PathBuf,
        width: u32,
        height: u32,
        details: String,
    },

    /// Writing frame bytes to the device failed.
    #[error("Failed to write {bytes} bytes to '{path}': {details}")]
    WriteError {
        path: PathBuf,
        bytes: usize,
        details: String,
    },

    /// Standard I/O error.
    #[error("I/O error on virtual camera device: {0}")]
    Io(#[from] std::io::Error),

    /// Device is not currently open.
    #[error("Virtual camera device is not opened")]
    NotOpen,
}

/// Visual mode for generated standby patterns on `/dev/video*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandbyKind {
    /// Initial idle standby before a phone connects.
    Standby,
    /// Active reconnect standby after an unexpected connection loss.
    Reconnecting,
}

/// Platform-independent virtual camera sink abstraction.
pub trait VirtualCameraSink: Send {
    /// Opens or connects to the virtual camera device.
    fn open(&mut self) -> Result<(), VcamError>;

    /// Writes one raw video frame in contiguous YUV420P format.
    ///
    /// Dynamically reconfigures the virtual camera if dimensions differ from the current format.
    fn write_frame(&mut self, width: u32, height: u32, data: &[u8]) -> Result<(), VcamError>;

    /// Generates and writes one standby pattern frame at the given resolution.
    fn write_standby_frame(&mut self, width: u32, height: u32) -> Result<(), VcamError> {
        let frame = generate_standby_frame(width, height);
        self.write_frame(width, height, &frame)
    }

    /// Generates and writes one reconnecting pattern frame at the given resolution.
    fn write_reconnecting_frame(&mut self, width: u32, height: u32) -> Result<(), VcamError> {
        let frame = generate_reconnecting_frame(width, height);
        self.write_frame(width, height, &frame)
    }

    /// Returns the most recently configured `(width, height)`, if known.
    fn current_dimensions(&self) -> Option<(u32, u32)> {
        None
    }

    /// Closes and releases the virtual camera device.
    fn close(&mut self) -> Result<(), VcamError>;

    /// Returns true if the device is open and ready to receive frames.
    fn is_open(&self) -> bool;

    /// Returns the target device path or name.
    fn device_path(&self) -> &Path;
}

#[cfg(target_os = "linux")]
fn video_device_priority(path: &Path) -> (u8, u32) {
    match path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|s| s.strip_prefix("video"))
        .and_then(|s| s.parse::<u32>().ok())
    {
        Some(10) => (0, 10),
        Some(n) => (1, n),
        None => (2, u32::MAX),
    }
}

/// Scans `/dev/video*` for an existing `v4l2loopback` node with card label `"CamCraft"`.
#[cfg(target_os = "linux")]
#[must_use]
pub fn find_camcraft_v4l2_device_existing() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Ok(entries) = fs::read_dir("/dev") {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(file_name) = path.file_name().and_then(|n| n.to_str())
                && file_name.starts_with("video")
            {
                candidates.push(path);
            }
        }
    }

    // Prioritize /dev/video10 first, then ascending numeric index, then non-numeric names
    candidates.sort_by_key(|path| video_device_priority(path));

    for path in &candidates {
        if let Ok(dev) = v4l::Device::with_path(path)
            && let Ok(caps) = dev.query_caps()
            && caps.card.contains("CamCraft")
        {
            info!(
                path = %path.display(),
                card = %caps.card,
                "Auto-detected CamCraft Virtual Camera device"
            );
            return Some(path.clone());
        }
    }

    None
}

/// Scans `/dev/video*` to automatically discover a `v4l2loopback` node with card label `"CamCraft"`.
///
/// Falls back to `/dev/video10` if no matching device is found.
#[cfg(target_os = "linux")]
#[must_use]
pub fn find_camcraft_v4l2_device() -> PathBuf {
    if let Some(path) = find_camcraft_v4l2_device_existing() {
        return path;
    }

    let default_path = PathBuf::from("/dev/video10");
    if default_path.exists() {
        debug!(
            path = %default_path.display(),
            "Found default CamCraft loopback node /dev/video10"
        );
        default_path
    } else {
        warn!(
            path = %default_path.display(),
            "CamCraft Virtual Camera not auto-detected; falling back to /dev/video10"
        );
        default_path
    }
}

/// Populates `buf` in place with a sleek dark standby or reconnecting pattern frame in
/// contiguous YUV420P format, reusing `buf`'s existing heap capacity when possible.
///
/// Ensures `/dev/video10` continuously streams a valid video signal even when the phone
/// is disconnected or changing resolutions, preventing calling apps (OBS, Discord) from failing.
pub fn fill_standby_frame(buf: &mut Vec<u8>, width: u32, height: u32, kind: StandbyKind) {
    let w = width as usize;
    let h = height as usize;
    let half_w = w / 2;
    let half_h = h / 2;
    let total_size = w * h + 2 * (half_w * half_h);

    buf.resize(total_size, 0);
    if w == 0 || h == 0 {
        return;
    }

    // Y plane: default dark charcoal background (Y = 32)
    buf[..w * h].fill(32);

    // U (Cb) and V (Cr) planes: default neutral chroma (128)
    let u_start = w * h;
    let v_start = u_start + half_w * half_h;
    buf[u_start..u_start + half_w * half_h].fill(128);
    buf[v_start..v_start + half_w * half_h].fill(128);

    let label = match kind {
        StandbyKind::Standby => "CAMCRAFT - STANDBY",
        StandbyKind::Reconnecting => "CAMCRAFT - RECONNECTING...",
    };

    let scale = (w / 320).clamp(1, 5);
    let text_w = (label.len() * 6).saturating_sub(1) * scale;
    let text_h = 7 * scale;
    let text_fits = w >= text_w + 24 && h >= text_h + 48;

    let dot_radius = (h / 40).clamp(6, 16);
    let box_w = if text_fits {
        (w / 4)
            .max(text_w + 24 * scale)
            .min(w.saturating_sub(4).max(1))
    } else {
        (w / 4).clamp(120, 360).min(w)
    };
    let box_h = if text_fits {
        (h / 5).max(text_h + dot_radius * 4 + 16 * scale).min(h)
    } else {
        (h / 5).clamp(80, 240).min(h)
    };

    let start_x = (w - box_w) / 2;
    let end_x = start_x + box_w;
    let start_y = (h - box_h) / 2;
    let end_y = start_y + box_h;

    // Draw box outline with light border (Y = 160)
    if box_w >= 4 && box_h >= 4 {
        for y in start_y..end_y {
            for x in start_x..end_x {
                let is_border = y == start_y
                    || y == start_y + 1
                    || y == end_y - 1
                    || y == end_y - 2
                    || x == start_x
                    || x == start_x + 1
                    || x == end_x - 1
                    || x == end_x - 2;

                if is_border {
                    buf[y * w + x] = 160;
                }
            }
        }
    }

    // Draw status dot (Y = 220, subtle ArtCraft amber chroma U = 80, V = 180)
    let center_x = w / 2;
    let dot_center_y = if text_fits {
        start_y + box_h / 3
    } else {
        h / 2
    };

    for dy in -(dot_radius as isize)..=(dot_radius as isize) {
        for dx in -(dot_radius as isize)..=(dot_radius as isize) {
            if dx * dx + dy * dy <= (dot_radius * dot_radius) as isize {
                let py = dot_center_y as isize + dy;
                let px = center_x as isize + dx;
                if py >= 0 && px >= 0 {
                    let py_u = py as usize;
                    let px_u = px as usize;
                    if py_u < h && px_u < w {
                        buf[py_u * w + px_u] = 220;
                    }
                }
            }
        }
    }

    let uv_center_x = center_x / 2;
    let uv_center_y = dot_center_y / 2;
    let uv_radius = dot_radius / 2;

    for dy in -(uv_radius as isize)..=(uv_radius as isize) {
        for dx in -(uv_radius as isize)..=(uv_radius as isize) {
            if dx * dx + dy * dy <= (uv_radius * uv_radius) as isize {
                let py = uv_center_y as isize + dy;
                let px = uv_center_x as isize + dx;
                if py >= 0 && px >= 0 {
                    let py_u = py as usize;
                    let px_u = px as usize;
                    if py_u < half_h && px_u < half_w {
                        buf[u_start + py_u * half_w + px_u] = 80;
                        buf[v_start + py_u * half_w + px_u] = 180;
                    }
                }
            }
        }
    }

    if text_fits {
        let text_x = (w - text_w) / 2;
        let text_y = (start_y + (box_h * 2) / 3).saturating_sub(text_h / 2);
        if text_y + text_h <= h {
            let mut canvas = YPlaneCanvas {
                buf,
                width: w,
                height: h,
            };
            draw_bitmap_text_y(&mut canvas, (text_x, text_y), scale, label, 225);
        }
    }
}

/// Generates a sleek dark standby pattern frame in contiguous YUV420P format.
#[must_use]
pub fn generate_standby_frame(width: u32, height: u32) -> Vec<u8> {
    generate_standby_frame_for(width, height, StandbyKind::Standby)
}

/// Generates a dark `"CAMCRAFT - RECONNECTING..."` standby frame in contiguous YUV420P format.
#[must_use]
pub fn generate_reconnecting_frame(width: u32, height: u32) -> Vec<u8> {
    generate_standby_frame_for(width, height, StandbyKind::Reconnecting)
}

/// Generates a standby pattern frame for the requested [`StandbyKind`].
#[must_use]
pub fn generate_standby_frame_for(width: u32, height: u32, kind: StandbyKind) -> Vec<u8> {
    let mut buf = Vec::new();
    fill_standby_frame(&mut buf, width, height, kind);
    buf
}

struct YPlaneCanvas<'a> {
    buf: &'a mut [u8],
    width: usize,
    height: usize,
}

fn draw_bitmap_text_y(
    canvas: &mut YPlaneCanvas<'_>,
    origin: (usize, usize),
    scale: usize,
    text: &str,
    luma: u8,
) {
    let (start_x, start_y) = origin;
    for (char_idx, ch) in text.chars().enumerate() {
        let glyph = glyph_5x7(ch);
        let char_x = start_x + char_idx * 6 * scale;
        for (row_idx, &row_bits) in glyph.iter().enumerate() {
            for col_idx in 0..5 {
                if (row_bits & (1 << (4 - col_idx))) != 0 {
                    for sy in 0..scale {
                        let py = start_y + row_idx * scale + sy;
                        if py >= canvas.height {
                            continue;
                        }
                        for sx in 0..scale {
                            let px = char_x + col_idx * scale + sx;
                            if px < canvas.width {
                                canvas.buf[py * canvas.width + px] = luma;
                            }
                        }
                    }
                }
            }
        }
    }
}

const fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'D' => [
            0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'J' => [
            0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100,
        ],
        'K' => [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'Q' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'W' => [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'Z' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b00001, 0b00001, 0b11110,
        ],
        '6' => [
            0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        '.' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100,
        ],
        ':' => [
            0b00000, 0b01100, 0b01100, 0b00000, 0b01100, 0b01100, 0b00000,
        ],
        _ => [0b00000; 7],
    }
}

/// How often to ask the driver for the video size again while it keeps another one.
#[cfg(target_os = "linux")]
const SIZE_RETRY_INTERVAL: Duration = Duration::from_secs(2);

/// Linux `v4l2loopback` virtual camera sink writing directly to `/dev/videoX`.
#[cfg(target_os = "linux")]
pub struct V4l2LoopbackSink {
    device_path: PathBuf,
    device: Option<v4l::Device>,
    current_width: u32,
    current_height: u32,
    /// Size of the device. It differs from the video while an app keeps the camera open, because
    /// the driver does not change the size under a reader.
    device_size: (u32, u32),
    /// When the driver was last asked for the video size.
    negotiated_at: Option<Instant>,
    /// The frame fitted to `device_size`, reused between frames.
    fitted: Vec<u8>,
    scaler: PlaneScaler,
}

#[cfg(target_os = "linux")]
impl V4l2LoopbackSink {
    /// Creates a new sink pointing to the given device path.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            device_path: path.into(),
            device: None,
            current_width: 0,
            current_height: 0,
            device_size: (0, 0),
            negotiated_at: None,
            fitted: Vec::new(),
            scaler: PlaneScaler::default(),
        }
    }

    /// Auto-detects the CamCraft virtual camera device and initializes the sink.
    #[must_use]
    pub fn auto_detect() -> Self {
        let path = find_camcraft_v4l2_device();
        Self::new(path)
    }

    /// Returns whether a frame of this size needs a format negotiation: the video size changed, or
    /// the device still has another size and the app that held it may have closed by now.
    fn needs_negotiation(&self, width: u32, height: u32, now: Instant) -> bool {
        (width, height) != (self.current_width, self.current_height)
            || ((width, height) != self.device_size
                && self
                    .negotiated_at
                    .is_none_or(|at| now.saturating_duration_since(at) >= SIZE_RETRY_INTERVAL))
    }

    /// Sets the V4L2 output format (VIDIOC_S_FMT) to YUV420P (`YU12`).
    ///
    /// While an app reads the camera, the driver reports success but keeps the old size. Frames are
    /// then fitted to that size.
    pub fn configure_format(&mut self, width: u32, height: u32) -> Result<(), VcamError> {
        let previous = (self.current_width, self.current_height, self.device_size);
        // Once frames were written, v4l2loopback answers VIDIOC_S_FMT on the same handle with EBUSY
        // (os error 16), even after the last reader has closed. Only a new handle can negotiate.
        let reopen = self.device.is_some() && self.current_width != 0;
        if reopen {
            debug!(
                path = %self.device_path.display(),
                old_width = self.current_width,
                old_height = self.current_height,
                new_width = width,
                new_height = height,
                "Reopening V4L2 device to negotiate the format again"
            );
            self.device = None;
        }
        // Forget the old size first: if a step below fails, the next frame negotiates again.
        self.current_width = 0;
        self.current_height = 0;
        if reopen {
            self.open()?;
        }

        let dev = self.device.as_ref().ok_or(VcamError::NotOpen)?;

        debug!(
            path = %self.device_path.display(),
            width,
            height,
            "Configuring V4L2 loopback format to YU12"
        );

        let fmt = Format::new(width, height, FourCC::new(b"YU12"));
        let actual = match Output::set_format(dev, &fmt) {
            Ok(actual) => actual,
            Err(e) => {
                warn!(
                    path = %self.device_path.display(),
                    error = %e,
                    "VIDIOC_S_FMT negotiation failed; reopening device node to reset driver state"
                );
                self.device = None;
                self.open()?;
                let new_dev = self.device.as_ref().ok_or(VcamError::NotOpen)?;
                Output::set_format(new_dev, &fmt).map_err(|e2| VcamError::FormatError {
                    path: self.device_path.clone(),
                    width,
                    height,
                    details: e2.to_string(),
                })?
            }
        };
        if actual.fourcc != fmt.fourcc {
            return Err(VcamError::FormatError {
                path: self.device_path.clone(),
                width,
                height,
                details: format!(
                    "another app keeps the camera in the {} format; close it and connect again",
                    actual.fourcc
                ),
            });
        }

        self.current_width = width;
        self.current_height = height;
        self.device_size = (actual.width, actual.height);
        self.negotiated_at = Some(Instant::now());
        // A retry that changes nothing would otherwise fill the log.
        if previous != (width, height, self.device_size) {
            info!(
                path = %self.device_path.display(),
                width,
                height,
                device_width = actual.width,
                device_height = actual.height,
                "V4L2 format successfully configured (YU12 / Planar YUV 4:2:0)"
            );
        }

        Ok(())
    }
}

#[cfg(unix)]
fn set_cloexec(fd: std::os::raw::c_int) -> Result<(), std::io::Error> {
    // SAFETY: `fd` is a valid open file descriptor owned by the caller; `F_GETFD` only reads
    // descriptor flags without mutating or closing the descriptor.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if (flags & libc::FD_CLOEXEC) == 0 {
        // SAFETY: `fd` is a valid open file descriptor and `F_SETFD` with `FD_CLOEXEC`
        // atomically prevents child processes (`pacat`, `pactl`, `adb`) from inheriting `/dev/video*`.
        let rc = unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
        if rc < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
impl VirtualCameraSink for V4l2LoopbackSink {
    fn open(&mut self) -> Result<(), VcamError> {
        if self.device.is_some() {
            return Ok(());
        }

        debug!(path = %self.device_path.display(), "Opening V4L2 loopback device");

        let dev = v4l::Device::with_path(&self.device_path).map_err(|e| VcamError::DeviceOpen {
            path: self.device_path.clone(),
            details: e.to_string(),
        })?;

        #[cfg(unix)]
        set_cloexec(dev.handle().fd()).map_err(|e| VcamError::DeviceOpen {
            path: self.device_path.clone(),
            details: format!("failed to set FD_CLOEXEC: {e}"),
        })?;

        let caps = dev
            .query_caps()
            .map_err(|e| VcamError::InvalidCapabilities {
                path: self.device_path.clone(),
                details: e.to_string(),
            })?;

        if !caps.capabilities.contains(CapFlags::VIDEO_OUTPUT) {
            return Err(VcamError::InvalidCapabilities {
                path: self.device_path.clone(),
                details: format!(
                    "device '{}' (caps: {}) does not support VIDEO_OUTPUT",
                    caps.card, caps.capabilities
                ),
            });
        }

        debug!(
            path = %self.device_path.display(),
            card = %caps.card,
            driver = %caps.driver,
            caps = ?caps.capabilities,
            "V4L2 virtual camera opened successfully"
        );

        self.device = Some(dev);
        Ok(())
    }

    fn write_frame(&mut self, width: u32, height: u32, data: &[u8]) -> Result<(), VcamError> {
        if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(VcamError::FormatError {
                path: self.device_path.clone(),
                width,
                height,
                details: "YUV420P dimensions must be positive and multiples of 2".to_string(),
            });
        }

        let expected_len = (width as usize) * (height as usize) * 3 / 2;
        if data.len() != expected_len {
            return Err(VcamError::WriteError {
                path: self.device_path.clone(),
                bytes: data.len(),
                details: format!(
                    "invalid YUV420P frame buffer size: expected {expected_len} bytes for {width}x{height}, got {}",
                    data.len()
                ),
            });
        }

        if self.device.is_none() {
            self.open()?;
        }

        if self.needs_negotiation(width, height, Instant::now()) {
            self.configure_format(width, height)?;
        }

        let data = if (width, height) == self.device_size {
            data
        } else if fit_yuv420p(
            &mut self.scaler,
            data,
            (width, height),
            &mut self.fitted,
            self.device_size,
        ) {
            &self.fitted
        } else {
            return Err(VcamError::FormatError {
                path: self.device_path.clone(),
                width,
                height,
                details: format!("cannot fit the frame to {:?}", self.device_size),
            });
        };

        let dev = self.device.as_ref().ok_or(VcamError::NotOpen)?;
        let fd = dev.handle().fd();

        let mut written_total = 0;
        while written_total < data.len() {
            // SAFETY: `fd` is a valid, open file descriptor owned by `self.device`.
            // `data` is a valid continuous byte slice of size `data.len()`.
            let n = unsafe {
                libc::write(
                    fd,
                    data[written_total..].as_ptr() as *const libc::c_void,
                    data.len() - written_total,
                )
            };

            if n < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(VcamError::WriteError {
                    path: self.device_path.clone(),
                    bytes: data.len(),
                    details: err.to_string(),
                });
            }

            if n == 0 {
                return Err(VcamError::WriteError {
                    path: self.device_path.clone(),
                    bytes: data.len(),
                    details: "write returned 0 bytes (unexpected zero-length write)".to_string(),
                });
            }

            written_total += n as usize;
        }

        Ok(())
    }

    fn write_standby_frame(&mut self, width: u32, height: u32) -> Result<(), VcamError> {
        let frame = generate_standby_frame(width, height);
        VirtualCameraSink::write_frame(self, width, height, &frame)
    }

    fn write_reconnecting_frame(&mut self, width: u32, height: u32) -> Result<(), VcamError> {
        let frame = generate_reconnecting_frame(width, height);
        VirtualCameraSink::write_frame(self, width, height, &frame)
    }

    fn current_dimensions(&self) -> Option<(u32, u32)> {
        if self.current_width > 0 && self.current_height > 0 {
            Some((self.current_width, self.current_height))
        } else {
            None
        }
    }

    fn close(&mut self) -> Result<(), VcamError> {
        if self.device.is_some() {
            info!(path = %self.device_path.display(), "Closing V4L2 virtual camera sink");
            self.device = None;
            self.current_width = 0;
            self.current_height = 0;
        }
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.device.is_some()
    }

    fn device_path(&self) -> &Path {
        &self.device_path
    }
}

#[cfg(target_os = "linux")]
impl VideoOutputSink for V4l2LoopbackSink {
    fn write_frame(&mut self, width: u32, height: u32, data: &[u8]) -> Result<(), CoreError> {
        VirtualCameraSink::write_frame(self, width, height, data).map_err(CoreError::Vcam)
    }
}

#[cfg(target_os = "linux")]
const PIPEWIRE_DISPLAY_NAME: &str = "PipeWire (CamCraft Virtual Camera)";

/// Error returned when parsing a [`VcamBackendMode`] from a string fails.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error(
    "unknown virtual camera backend '{0}' (expected 'auto', 'pipewire', 'v4l2', 'directshow', or 'obs')"
)]
pub struct ParseVcamBackendModeError(pub String);

/// Preferred desktop virtual camera backend selection mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VcamBackendMode {
    /// Automatically choose the best native backend on the current OS.
    #[default]
    Auto,
    /// Require the native Linux PipeWire `Video/Source` sink.
    PipeWire,
    /// Require the Linux `v4l2loopback` `/dev/video*` sink.
    V4l2,
    /// Require the standalone Windows CamCraft DirectShow Virtual Camera filter.
    DirectShow,
    /// Require the Windows OBS Virtual Camera shared-memory sink.
    ObsVirtualCam,
}

impl VcamBackendMode {
    /// Returns a concise human-readable label for UI display and logging.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::PipeWire => "PipeWire",
            Self::V4l2 => "V4L2",
            Self::DirectShow => "DirectShow",
            Self::ObsVirtualCam => "OBS Virtual Cam",
        }
    }
}

impl fmt::Display for VcamBackendMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl FromStr for VcamBackendMode {
    type Err = ParseVcamBackendModeError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "pipewire" | "pw" => Ok(Self::PipeWire),
            "v4l2" | "v4l2loopback" => Ok(Self::V4l2),
            "directshow" | "dshow" => Ok(Self::DirectShow),
            "obs" | "obs-vcam" | "obsvirtualcam" => Ok(Self::ObsVirtualCam),
            _ => Err(ParseVcamBackendModeError(s.to_owned())),
        }
    }
}

/// An opened virtual camera sink along with its active backend and display label.
pub struct OpenedVcam {
    pub sink: Box<dyn VirtualCameraSink>,
    pub backend: VcamBackendMode,
    pub display_name: String,
}

#[cfg(target_os = "linux")]
fn resolve_v4l2_path(v4l2_path_hint: &str) -> PathBuf {
    let trimmed = v4l2_path_hint.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("auto")
        || trimmed.starts_with("pipewire:")
        || trimmed == PIPEWIRE_DISPLAY_NAME
    {
        find_camcraft_v4l2_device()
    } else {
        PathBuf::from(trimmed)
    }
}

#[cfg(target_os = "linux")]
fn open_pipewire_vcam() -> Result<OpenedVcam, VcamError> {
    let mut pw_sink = PipeWireCameraSink::new();
    pw_sink.open()?;
    Ok(OpenedVcam {
        sink: Box::new(pw_sink),
        backend: VcamBackendMode::PipeWire,
        display_name: PIPEWIRE_DISPLAY_NAME.to_owned(),
    })
}

#[cfg(target_os = "linux")]
fn open_v4l2_vcam(v4l2_path_hint: &str) -> Result<OpenedVcam, VcamError> {
    let path = resolve_v4l2_path(v4l2_path_hint);
    let display_name = path.display().to_string();
    let mut v4l2_sink = V4l2LoopbackSink::new(path);
    v4l2_sink.open()?;
    Ok(OpenedVcam {
        sink: Box::new(v4l2_sink),
        backend: VcamBackendMode::V4l2,
        display_name,
    })
}

/// Opens a virtual camera sink according to `mode` and the host OS.
pub fn open_virtual_camera(
    mode: VcamBackendMode,
    v4l2_path_hint: &str,
) -> Result<OpenedVcam, VcamError> {
    #[cfg(target_os = "linux")]
    {
        match mode {
            VcamBackendMode::PipeWire => open_pipewire_vcam(),
            VcamBackendMode::V4l2 => open_v4l2_vcam(v4l2_path_hint),
            VcamBackendMode::Auto => match open_pipewire_vcam() {
                Ok(opened) => Ok(opened),
                Err(pw_err) => {
                    info!(
                        error = %pw_err,
                        "PipeWire virtual camera unavailable; falling back to V4L2 loopback"
                    );
                    open_v4l2_vcam(v4l2_path_hint)
                }
            },
            VcamBackendMode::DirectShow | VcamBackendMode::ObsVirtualCam => {
                Err(VcamError::DeviceOpen {
                    path: PathBuf::from(v4l2_path_hint),
                    details: format!("{} backend is only supported on Windows", mode.label()),
                })
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        let _ = v4l2_path_hint;
        windows::open_windows_virtual_camera(mode)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (mode, v4l2_path_hint);
        Err(VcamError::DeviceOpen {
            path: PathBuf::from("CamCraft Virtual Camera"),
            details: "Virtual camera output is not supported on this OS".to_owned(),
        })
    }
}

#[cfg(target_os = "linux")]
fn find_in_path(binary: &str) -> Option<PathBuf> {
    let standard_dirs = ["/usr/bin", "/usr/sbin", "/usr/local/bin", "/usr/local/sbin"];
    for dir in standard_dirs {
        let candidate = Path::new(dir).join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(binary))
            .find(|candidate| candidate.is_file())
    })
}

/// Parses the newly created `/dev/videoN` device path printed by `v4l2loopback-ctl add`.
#[cfg(target_os = "linux")]
#[must_use]
pub fn parse_v4l2loopback_ctl_add_output(stdout: &str) -> Option<PathBuf> {
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("/dev/video") {
            return Some(PathBuf::from(trimmed));
        }
    }
    None
}

/// Formats a shell-ready `sudo` recovery command from the selected binary and arguments.
#[cfg(target_os = "linux")]
#[must_use]
pub fn format_sudo_recovery_command(program: &str, args: &[&str]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 2);
    parts.push("sudo".to_owned());
    parts.push(program.to_owned());
    for arg in args {
        if arg.contains(char::is_whitespace) {
            parts.push(format!("\"{arg}\""));
        } else {
            parts.push((*arg).to_owned());
        }
    }
    parts.join(" ")
}

/// Selects the privileged command and arguments to provision a CamCraft V4L2 loopback device.
#[cfg(target_os = "linux")]
#[must_use]
pub fn build_v4l2_enable_command(
    module_loaded: bool,
    video10_occupied: bool,
) -> (&'static str, Vec<&'static str>) {
    if !module_loaded {
        (
            "modprobe",
            vec![
                "v4l2loopback",
                "devices=1",
                "video_nr=10",
                "card_label=CamCraft Virtual Camera",
                "exclusive_caps=1",
            ],
        )
    } else if !video10_occupied {
        (
            "v4l2loopback-ctl",
            vec![
                "add",
                "-n",
                "CamCraft Virtual Camera",
                "-x",
                "1",
                "/dev/video10",
            ],
        )
    } else {
        (
            "v4l2loopback-ctl",
            vec!["add", "-n", "CamCraft Virtual Camera", "-x", "1"],
        )
    }
}

/// Provisions a `"CamCraft Virtual Camera"` `v4l2loopback` node via `pkexec` and returns its path.
///
/// Uses `modprobe v4l2loopback` when the kernel module is unloaded, or falls back to
/// `v4l2loopback-ctl add` when another app (such as OBS Virtual Camera) already loaded it.
#[cfg(target_os = "linux")]
pub fn enable_v4l2loopback_via_pkexec() -> Result<PathBuf, VcamError> {
    if let Some(existing) = find_camcraft_v4l2_device_existing() {
        info!(
            path = %existing.display(),
            "CamCraft V4L2 loopback device is already present; skipping pkexec"
        );
        return Ok(existing);
    }

    let module_loaded = Path::new("/sys/module/v4l2loopback").exists();
    let video10_occupied = Path::new("/dev/video10").exists();
    let (program, args) = build_v4l2_enable_command(module_loaded, video10_occupied);

    let resolved_program = find_in_path(program);
    if module_loaded && resolved_program.is_none() {
        return Err(VcamError::DeviceOpen {
            path: PathBuf::from("/dev/video10"),
            details: "v4l2loopback kernel module is already loaded by another app (e.g. OBS Virtual Camera), and 'v4l2loopback-ctl' was not found. Install 'v4l2loopback' tools or use PipeWire mode.".to_owned(),
        });
    }
    let exec_path = resolved_program.unwrap_or_else(|| PathBuf::from(program));

    info!(
        exec_path = %exec_path.display(),
        ?args,
        "Provisioning CamCraft V4L2 virtual camera via pkexec"
    );
    let output = Command::new("pkexec")
        .arg(&exec_path)
        .args(&args)
        .output()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                let recovery = format_sudo_recovery_command(program, &args);
                VcamError::DeviceOpen {
                    path: PathBuf::from("/dev/video10"),
                    details: format!(
                        "'pkexec' was not found on PATH; run '{recovery}' or use PipeWire mode."
                    ),
                }
            } else {
                VcamError::Io(err)
            }
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let details = if stderr.is_empty() {
            format!("pkexec {program} exited with status {}", output.status)
        } else {
            stderr
        };
        return Err(VcamError::DeviceOpen {
            path: PathBuf::from("/dev/video10"),
            details,
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let allocated_path = parse_v4l2loopback_ctl_add_output(&stdout)
        .or_else(find_camcraft_v4l2_device_existing)
        .unwrap_or_else(|| PathBuf::from("/dev/video10"));

    info!(
        program,
        path = %allocated_path.display(),
        "Provisioned CamCraft V4L2 virtual camera via pkexec"
    );
    Ok(allocated_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_standby_frame_size() {
        let frame_1080p = generate_standby_frame(1920, 1080);
        assert_eq!(frame_1080p.len(), 1920 * 1080 * 3 / 2);

        let frame_720p = generate_standby_frame(1280, 720);
        assert_eq!(frame_720p.len(), 1280 * 720 * 3 / 2);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_auto_detect_device() {
        let path = find_camcraft_v4l2_device();
        assert!(path.to_str().unwrap().starts_with("/dev/video"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_v4l2_loopback_sink_lifecycle() {
        let path = "/dev/video10";
        if Path::new(path).exists() {
            let Ok(caps) = v4l::Device::with_path(path).and_then(|d| d.query_caps()) else {
                return;
            };
            if !caps.capabilities.contains(CapFlags::VIDEO_OUTPUT) {
                // Live CamCraft/OBS session holds exclusive_caps=1 device; skip safely.
                return;
            }

            let mut sink = V4l2LoopbackSink::new(path);
            assert!(sink.open().is_ok());
            assert!(sink.is_open());

            #[cfg(unix)]
            if let Some(ref dev) = sink.device {
                // SAFETY: `dev.handle().fd()` is an open descriptor owned by `sink`.
                let fd_flags = unsafe { libc::fcntl(dev.handle().fd(), libc::F_GETFD) };
                assert!(fd_flags >= 0);
                assert_ne!(
                    fd_flags & libc::FD_CLOEXEC,
                    0,
                    "V4L2 loopback fd must have FD_CLOEXEC set"
                );
            }

            // Write 1 standby frame
            let res = sink.write_standby_frame(1920, 1080);
            assert!(res.is_ok(), "Writing standby frame failed: {:?}", res.err());

            assert!(sink.close().is_ok());
            assert!(!sink.is_open());
        }
    }

    #[cfg(unix)]
    #[test]
    fn test_set_cloexec_marks_fd_close_on_exec() {
        struct PipeGuard([libc::c_int; 2]);
        impl Drop for PipeGuard {
            fn drop(&mut self) {
                for fd in self.0 {
                    if fd >= 0 {
                        // SAFETY: Each valid descriptor in `self.0` was opened by `pipe(2)`
                        // and is closed once when the guard drops.
                        unsafe {
                            libc::close(fd);
                        }
                    }
                }
            }
        }

        let mut fds = [-1 as libc::c_int; 2];
        // SAFETY: `fds` is a valid 2-element `c_int` array passed to `pipe(2)`.
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let guard = PipeGuard(fds);
        let read_fd = guard.0[0];

        // SAFETY: `read_fd` is an open pipe descriptor owned by `guard`.
        let initial_flags = unsafe { libc::fcntl(read_fd, libc::F_GETFD) };
        assert!(initial_flags >= 0);
        assert_eq!(initial_flags & libc::FD_CLOEXEC, 0);

        set_cloexec(read_fd).expect("set_cloexec should succeed on valid pipe fd");

        // SAFETY: `read_fd` remains open and valid until `guard` drops.
        let updated_flags = unsafe { libc::fcntl(read_fd, libc::F_GETFD) };
        assert!(updated_flags >= 0);
        assert_ne!(updated_flags & libc::FD_CLOEXEC, 0);
    }

    #[test]
    fn test_standby_frame_tiny_resolutions_no_panic() {
        for (w, h) in [(2, 2), (16, 16), (64, 64)] {
            for kind in [StandbyKind::Standby, StandbyKind::Reconnecting] {
                let frame = generate_standby_frame_for(w, h, kind);
                assert_eq!(frame.len(), (w * h * 3 / 2) as usize);
            }
        }
    }

    #[test]
    fn test_reconnecting_frame_renders_text_and_reuses_buffer() {
        let standby = generate_standby_frame(1280, 720);
        let reconnecting = generate_reconnecting_frame(1280, 720);
        assert_eq!(reconnecting.len(), 1280 * 720 * 3 / 2);
        assert_ne!(standby, reconnecting);
        assert_eq!(reconnecting[0], 32);
        assert!(reconnecting[..1280 * 720].contains(&225));

        let mut reused = Vec::with_capacity(1280 * 720 * 3 / 2);
        fill_standby_frame(&mut reused, 1280, 720, StandbyKind::Reconnecting);
        let ptr_before = reused.as_ptr();
        let cap_before = reused.capacity();
        fill_standby_frame(&mut reused, 1280, 720, StandbyKind::Standby);
        assert_eq!(reused.as_ptr(), ptr_before);
        assert_eq!(reused.capacity(), cap_before);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_write_frame_rejects_invalid_dimensions_and_size() {
        let mut sink = V4l2LoopbackSink::new("/dev/nonexistent_camcraft_video");

        let zero_res = VirtualCameraSink::write_frame(&mut sink, 0, 1080, &[]);
        assert!(matches!(zero_res, Err(VcamError::FormatError { .. })));

        let odd_res = VirtualCameraSink::write_frame(&mut sink, 63, 64, &[0u8; 63 * 64 * 3 / 2]);
        assert!(matches!(odd_res, Err(VcamError::FormatError { .. })));

        let bad_size = VirtualCameraSink::write_frame(&mut sink, 64, 64, &[0u8; 100]);
        assert!(matches!(bad_size, Err(VcamError::WriteError { .. })));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_failed_format_change_forgets_the_old_size() {
        let mut sink = V4l2LoopbackSink::new("/dev/nonexistent_camcraft_video");
        (sink.current_width, sink.current_height) = (1920, 1080);

        assert!(sink.configure_format(1280, 720).is_err());

        // Otherwise the next 1920x1080 frame would skip the negotiation.
        assert_eq!(sink.current_dimensions(), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_kept_device_size_is_negotiated_again_at_a_limited_rate() {
        let now = Instant::now();
        let later = now + SIZE_RETRY_INTERVAL;
        let mut sink = V4l2LoopbackSink::new("/dev/nonexistent_camcraft_video");
        (sink.current_width, sink.current_height) = (1920, 1080);
        sink.negotiated_at = Some(now);

        sink.device_size = (1280, 720);
        assert!(!sink.needs_negotiation(1920, 1080, now));
        assert!(sink.needs_negotiation(1920, 1080, later));
        assert!(sink.needs_negotiation(1280, 720, now), "new video size");

        sink.device_size = (1920, 1080);
        assert!(!sink.needs_negotiation(1920, 1080, later));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_open_capture_only_device_rejected_if_present() {
        let path = "/dev/video0";
        if let Ok(dev) = v4l::Device::with_path(path)
            && let Ok(caps) = dev.query_caps()
            && !caps.capabilities.contains(CapFlags::VIDEO_OUTPUT)
        {
            let mut sink = V4l2LoopbackSink::new(path);
            let res = sink.open();
            assert!(
                matches!(res, Err(VcamError::InvalidCapabilities { .. })),
                "Expected InvalidCapabilities for capture-only device, got: {res:?}"
            );
        }
    }

    #[test]
    fn test_vcam_backend_mode_parse_and_labels() {
        assert_eq!(VcamBackendMode::default(), VcamBackendMode::Auto);
        assert_eq!(VcamBackendMode::Auto.label(), "Auto");
        assert_eq!(VcamBackendMode::PipeWire.label(), "PipeWire");
        assert_eq!(VcamBackendMode::V4l2.label(), "V4L2");
        assert_eq!(VcamBackendMode::DirectShow.label(), "DirectShow");
        assert_eq!(VcamBackendMode::ObsVirtualCam.label(), "OBS Virtual Cam");

        assert_eq!("auto".parse::<VcamBackendMode>(), Ok(VcamBackendMode::Auto));
        assert_eq!(
            "  AUTO ".parse::<VcamBackendMode>(),
            Ok(VcamBackendMode::Auto)
        );
        assert_eq!(
            "pipewire".parse::<VcamBackendMode>(),
            Ok(VcamBackendMode::PipeWire)
        );
        assert_eq!(
            "PW".parse::<VcamBackendMode>(),
            Ok(VcamBackendMode::PipeWire)
        );
        assert_eq!("v4l2".parse::<VcamBackendMode>(), Ok(VcamBackendMode::V4l2));
        assert_eq!(
            "v4l2loopback".parse::<VcamBackendMode>(),
            Ok(VcamBackendMode::V4l2)
        );
        assert_eq!(
            "directshow".parse::<VcamBackendMode>(),
            Ok(VcamBackendMode::DirectShow)
        );
        assert_eq!(
            "obs".parse::<VcamBackendMode>(),
            Ok(VcamBackendMode::ObsVirtualCam)
        );
        assert!("unknown".parse::<VcamBackendMode>().is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_open_virtual_camera_fallback_and_path_resolution() {
        assert_eq!(
            resolve_v4l2_path("/dev/video12"),
            PathBuf::from("/dev/video12")
        );
        let auto_resolved = resolve_v4l2_path("auto");
        assert!(auto_resolved.to_string_lossy().starts_with("/dev/video"));
        let pw_display_resolved = resolve_v4l2_path(PIPEWIRE_DISPLAY_NAME);
        assert!(
            pw_display_resolved
                .to_string_lossy()
                .starts_with("/dev/video")
        );

        // Explicit V4L2 against a nonexistent path must fail immediately with DeviceOpen for that path.
        let missing = "/dev/nonexistent_camcraft_vcam_test";
        let v4l2_res = open_virtual_camera(VcamBackendMode::V4l2, missing);
        assert!(matches!(
            v4l2_res,
            Err(VcamError::DeviceOpen { ref path, .. }) if path == Path::new(missing)
        ));

        // Auto falls back to V4L2 using `v4l2_path_hint` if PipeWire daemon is unreachable.
        let auto_res = open_virtual_camera(VcamBackendMode::Auto, missing);
        match auto_res {
            Ok(mut opened) => {
                assert_eq!(opened.backend, VcamBackendMode::PipeWire);
                assert!(opened.sink.is_open());
                assert!(opened.sink.close().is_ok());
            }
            Err(VcamError::DeviceOpen { ref path, .. }) => {
                assert_eq!(path, Path::new(missing));
            }
            Err(other) => panic!("unexpected open_virtual_camera(Auto) error: {other:?}"),
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_build_v4l2_enable_command_variants() {
        assert_eq!(
            build_v4l2_enable_command(false, false),
            (
                "modprobe",
                vec![
                    "v4l2loopback",
                    "devices=1",
                    "video_nr=10",
                    "card_label=CamCraft Virtual Camera",
                    "exclusive_caps=1",
                ]
            )
        );
        assert_eq!(
            build_v4l2_enable_command(false, true),
            (
                "modprobe",
                vec![
                    "v4l2loopback",
                    "devices=1",
                    "video_nr=10",
                    "card_label=CamCraft Virtual Camera",
                    "exclusive_caps=1",
                ]
            )
        );
        assert_eq!(
            build_v4l2_enable_command(true, false),
            (
                "v4l2loopback-ctl",
                vec![
                    "add",
                    "-n",
                    "CamCraft Virtual Camera",
                    "-x",
                    "1",
                    "/dev/video10",
                ]
            )
        );
        assert_eq!(
            build_v4l2_enable_command(true, true),
            (
                "v4l2loopback-ctl",
                vec!["add", "-n", "CamCraft Virtual Camera", "-x", "1"]
            )
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_parse_v4l2loopback_ctl_add_output() {
        assert_eq!(
            parse_v4l2loopback_ctl_add_output("/dev/video10\n"),
            Some(PathBuf::from("/dev/video10"))
        );
        assert_eq!(
            parse_v4l2loopback_ctl_add_output("\n  /dev/video3  \n"),
            Some(PathBuf::from("/dev/video3"))
        );
        assert_eq!(parse_v4l2loopback_ctl_add_output(""), None);
        assert_eq!(
            parse_v4l2loopback_ctl_add_output("created virtual device\n"),
            None
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_format_sudo_recovery_command() {
        let (mod_prog, mod_args) = build_v4l2_enable_command(false, false);
        assert_eq!(
            format_sudo_recovery_command(mod_prog, &mod_args),
            "sudo modprobe v4l2loopback devices=1 video_nr=10 \"card_label=CamCraft Virtual Camera\" exclusive_caps=1"
        );

        let (ctl_prog, ctl_args) = build_v4l2_enable_command(true, false);
        assert_eq!(
            format_sudo_recovery_command(ctl_prog, &ctl_args),
            "sudo v4l2loopback-ctl add -n \"CamCraft Virtual Camera\" -x 1 /dev/video10"
        );

        let (ctl_dyn_prog, ctl_dyn_args) = build_v4l2_enable_command(true, true);
        assert_eq!(
            format_sudo_recovery_command(ctl_dyn_prog, &ctl_dyn_args),
            "sudo v4l2loopback-ctl add -n \"CamCraft Virtual Camera\" -x 1"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_video_device_priority_ordering_and_non_numeric_safety() {
        let mut paths = vec![
            PathBuf::from("/dev/video"),
            PathBuf::from("/dev/video_custom"),
            PathBuf::from("/dev/video4294967295"),
            PathBuf::from("/dev/video2"),
            PathBuf::from("/dev/video0"),
            PathBuf::from("/dev/video10"),
        ];
        paths.sort_by_key(|path| video_device_priority(path));
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/dev/video10"),
                PathBuf::from("/dev/video0"),
                PathBuf::from("/dev/video2"),
                PathBuf::from("/dev/video4294967295"),
                PathBuf::from("/dev/video"),
                PathBuf::from("/dev/video_custom"),
            ]
        );
    }
}
