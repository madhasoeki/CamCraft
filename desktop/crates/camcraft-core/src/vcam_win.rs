//! Windows virtual camera sinks:
//! - Primary: standalone CamCraft DirectShow filter (`camcraft_vcam_dshow.dll` via Named Shared Memory `Local\CamCraftVirtualCameraVideo`)
//! - Fallback: OBS Virtual Camera shared memory (`OBSVirtualCamVideo`)

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use camcraft_vcam_dshow::shm::{
    CAMCRAFT_SHM_NAME, CAMCRAFT_VCAM_CLSID_STR, CAMCRAFT_VCAM_FRIENDLY_NAME, CamCraftShmHeader,
    MAX_HEIGHT, MAX_SLOT_BYTES, MAX_WIDTH, OBS_SHM_NAME, OBS_VCAM_CLSID_STR, SHM_MAGIC,
    SHM_VERSION, STATE_INACTIVE, STATE_LIVE, STATE_STANDBY, SlotMeta, TOTAL_SHM_BYTES,
    i420_to_nv12, slot_offset,
};
use tracing::{debug, info, warn};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    PAGE_READWRITE, UnmapViewOfFile,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CLASSES_ROOT, KEY_READ, RegCloseKey, RegOpenKeyExW,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::vcam::{VcamError, VirtualCameraSink};
use crate::{CoreError, VideoOutputSink};

const DSHOW_DLL_FILENAME: &str = "camcraft_vcam_dshow.dll";
const OBS_QUEUE_STATE_INVALID: u32 = 0;
const OBS_QUEUE_STATE_STARTING: u32 = 1;
const OBS_QUEUE_STATE_READY: u32 = 2;
const OBS_QUEUE_STATE_STOPPING: u32 = 3;
const OBS_QUEUE_TYPE_VIDEO: u32 = 0;
const OBS_FRAME_INTERVAL_60FPS_100NS: u64 = 166_667;

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn hkcr_key_exists(subkey: &str) -> bool {
    let wide = to_wide_null(subkey);
    let mut hkey = null_mut();
    // SAFETY: Queries read-only existence of `HKCR\<subkey>` in the Windows registry.
    let rc = unsafe { RegOpenKeyExW(HKEY_CLASSES_ROOT, wide.as_ptr(), 0, KEY_READ, &raw mut hkey) };
    if rc == 0 {
        // SAFETY: `hkey` was opened by a successful `RegOpenKeyExW` call.
        unsafe {
            RegCloseKey(hkey);
        }
        true
    } else {
        false
    }
}

/// Returns `true` if the standalone CamCraft DirectShow Virtual Camera COM filter is registered
/// both under `HKCR\CLSID` and under the DirectShow Video Input Device category.
#[must_use]
pub fn is_camcraft_dshow_registered() -> bool {
    hkcr_key_exists(&format!("CLSID\\{CAMCRAFT_VCAM_CLSID_STR}\\InprocServer32"))
        && hkcr_key_exists(&format!(
            "CLSID\\{{860BB310-5D01-11d0-BD3B-00A0C911CE86}}\\Instance\\{CAMCRAFT_VCAM_CLSID_STR}"
        ))
}

/// Returns `true` if OBS Virtual Camera's COM filter is registered on this Windows machine.
#[must_use]
pub fn is_obs_vcam_installed() -> bool {
    hkcr_key_exists(&format!("CLSID\\{OBS_VCAM_CLSID_STR}"))
}

/// Searches standard application locations for `camcraft_vcam_dshow.dll`.
#[must_use]
pub fn find_camcraft_dshow_dll() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join(DSHOW_DLL_FILENAME));
        candidates.push(dir.join("deps").join(DSHOW_DLL_FILENAME));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join(DSHOW_DLL_FILENAME));
        candidates.push(cwd.join("target").join("release").join(DSHOW_DLL_FILENAME));
        candidates.push(cwd.join("target").join("debug").join(DSHOW_DLL_FILENAME));
        candidates.push(
            cwd.join("desktop")
                .join("target")
                .join("release")
                .join(DSHOW_DLL_FILENAME),
        );
        candidates.push(
            cwd.join("desktop")
                .join("target")
                .join("debug")
                .join(DSHOW_DLL_FILENAME),
        );
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn run_elevated_regsvr32(dll_path: &Path, unregister: bool) -> Result<(), VcamError> {
    let verb = to_wide_null("runas");
    let file = to_wide_null("regsvr32.exe");
    let flag = if unregister { "/u /s" } else { "/s" };
    let params = to_wide_null(&format!("{flag} \"{}\"", dll_path.display()));
    // SAFETY: `ShellExecuteW` receives valid NUL-terminated UTF-16 buffers for `"runas"` UAC prompt.
    let res = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            params.as_ptr(),
            null(),
            SW_HIDE,
        )
    };
    if (res as isize) <= 32 {
        return Err(VcamError::DeviceOpen {
            path: dll_path.to_path_buf(),
            details: format!(
                "UAC regsvr32 launch failed or was cancelled (ShellExecuteW code {})",
                res as isize
            ),
        });
    }
    Ok(())
}

/// Registers `camcraft_vcam_dshow.dll` as a DirectShow camera via an elevated UAC `regsvr32` prompt.
pub fn register_camcraft_dshow_via_uac() -> Result<PathBuf, VcamError> {
    let dll_path = find_camcraft_dshow_dll().ok_or_else(|| VcamError::DeviceOpen {
        path: PathBuf::from(DSHOW_DLL_FILENAME),
        details: format!(
            "Could not find {DSHOW_DLL_FILENAME} beside the CamCraft executable. Build or extract the full Windows package first."
        ),
    })?;

    run_elevated_regsvr32(&dll_path, false)?;

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if is_camcraft_dshow_registered() {
            info!(dll = %dll_path.display(), "Registered CamCraft DirectShow Virtual Camera");
            return Ok(dll_path);
        }
        thread::sleep(Duration::from_millis(100));
    }

    Err(VcamError::DeviceOpen {
        path: dll_path,
        details: "Timed out waiting for CamCraft DirectShow registration (check UAC prompt or run register-vcam.bat as Administrator).".to_owned(),
    })
}

/// Unregisters `camcraft_vcam_dshow.dll` via an elevated UAC `regsvr32 /u` prompt.
pub fn unregister_camcraft_dshow_via_uac() -> Result<(), VcamError> {
    let dll_path = find_camcraft_dshow_dll().ok_or_else(|| VcamError::DeviceOpen {
        path: PathBuf::from(DSHOW_DLL_FILENAME),
        details: format!("Could not find {DSHOW_DLL_FILENAME} to unregister."),
    })?;

    run_elevated_regsvr32(&dll_path, true)?;

    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if !is_camcraft_dshow_registered() {
            info!(dll = %dll_path.display(), "Unregistered CamCraft DirectShow Virtual Camera");
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }

    Err(VcamError::DeviceOpen {
        path: dll_path,
        details: "Timed out waiting for CamCraft DirectShow unregistration.".to_owned(),
    })
}

fn validate_yuv420p_frame(
    path: &Path,
    width: u32,
    height: u32,
    data: &[u8],
) -> Result<(), VcamError> {
    if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return Err(VcamError::FormatError {
            path: path.to_path_buf(),
            width,
            height,
            details: "YUV420P dimensions must be positive and multiples of 2".to_owned(),
        });
    }
    if width > MAX_WIDTH || height > MAX_HEIGHT {
        return Err(VcamError::FormatError {
            path: path.to_path_buf(),
            width,
            height,
            details: format!(
                "Resolution {width}x{height} exceeds maximum {MAX_WIDTH}x{MAX_HEIGHT}"
            ),
        });
    }
    let expected = (width as usize) * (height as usize) * 3 / 2;
    if data.len() != expected {
        return Err(VcamError::WriteError {
            path: path.to_path_buf(),
            bytes: data.len(),
            details: format!(
                "invalid YUV420P frame buffer size: expected {expected} bytes for {width}x{height}, got {}",
                data.len()
            ),
        });
    }
    Ok(())
}

fn current_timestamp_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64)
}

// ---------------------------------------------------------------------------
// Primary Windows Sink: Standalone CamCraft DirectShow Shared-Memory Sink
// ---------------------------------------------------------------------------

/// Virtual camera sink pushing YUV420p frames to `Local\CamCraftVirtualCameraVideo`
/// consumed by `camcraft_vcam_dshow.dll`.
pub struct CamCraftDirectShowSink {
    device_path: PathBuf,
    mapping_handle: Option<HANDLE>,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    current_width: u32,
    current_height: u32,
    write_slot: u32,
    frame_seq: u64,
}

// SAFETY: The Win32 FileMapping handle and view pointer are owned exclusively by this sink and
// transferred only across `VirtualCameraSink: Send` worker ownership boundaries.
unsafe impl Send for CamCraftDirectShowSink {}

impl CamCraftDirectShowSink {
    /// Creates a new CamCraft DirectShow virtual camera sink.
    #[must_use]
    pub fn new() -> Self {
        Self {
            device_path: PathBuf::from(CAMCRAFT_VCAM_FRIENDLY_NAME),
            mapping_handle: None,
            view: MEMORY_MAPPED_VIEW_ADDRESS { Value: null_mut() },
            current_width: 0,
            current_height: 0,
            write_slot: 0,
            frame_seq: 0,
        }
    }

    fn write_with_state(
        &mut self,
        width: u32,
        height: u32,
        data: &[u8],
        state: u32,
    ) -> Result<(), VcamError> {
        validate_yuv420p_frame(&self.device_path, width, height, data)?;
        if self.mapping_handle.is_none() {
            self.open()?;
        }
        if self.view.Value.is_null() {
            return Err(VcamError::NotOpen);
        }

        let payload_len = data.len();
        if payload_len > MAX_SLOT_BYTES {
            return Err(VcamError::WriteError {
                path: self.device_path.clone(),
                bytes: payload_len,
                details: "frame exceeds shared-memory slot capacity".to_owned(),
            });
        }

        let next_slot = (self.write_slot + 1) & 1;
        // SAFETY: `self.view.Value` maps `TOTAL_SHM_BYTES` bytes starting with `CamCraftShmHeader`.
        unsafe {
            let base = self.view.Value.cast::<u8>();
            let dst_ptr = base.add(slot_offset(next_slot));
            std::ptr::copy_nonoverlapping(data.as_ptr(), dst_ptr, payload_len);

            let hdr = &mut *base.cast::<CamCraftShmHeader>();
            hdr.slots[next_slot as usize] = SlotMeta {
                width,
                height,
                payload_len: payload_len as u32,
                fps: 60,
                timestamp_us: current_timestamp_us(),
            };
            self.frame_seq = self.frame_seq.wrapping_add(1);
            hdr.active_slot.store(next_slot, Ordering::Release);
            hdr.frame_seq.store(self.frame_seq, Ordering::Release);
            hdr.state.store(state, Ordering::Release);
        }

        self.write_slot = next_slot;
        self.current_width = width;
        self.current_height = height;
        Ok(())
    }
}

impl Default for CamCraftDirectShowSink {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for CamCraftDirectShowSink {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

impl VirtualCameraSink for CamCraftDirectShowSink {
    fn open(&mut self) -> Result<(), VcamError> {
        if self.mapping_handle.is_some() {
            return Ok(());
        }
        if !is_camcraft_dshow_registered() {
            return Err(VcamError::DeviceOpen {
                path: self.device_path.clone(),
                details: "CamCraft Virtual Camera filter is not registered yet. Click 'Register CamCraft Virtual Camera' in the Connect tab (or run register-vcam.bat as Administrator).".to_owned(),
            });
        }

        let name_w = to_wide_null(CAMCRAFT_SHM_NAME);
        // SAFETY: Allocates a pagefile-backed Win32 named shared-memory section of `TOTAL_SHM_BYTES`.
        unsafe {
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                0,
                TOTAL_SHM_BYTES as u32,
                name_w.as_ptr(),
            );
            if handle.is_null() {
                return Err(VcamError::DeviceOpen {
                    path: self.device_path.clone(),
                    details: format!(
                        "CreateFileMappingW failed: {}",
                        std::io::Error::last_os_error()
                    ),
                });
            }

            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, TOTAL_SHM_BYTES);
            if view.Value.is_null() {
                let err = std::io::Error::last_os_error();
                CloseHandle(handle);
                return Err(VcamError::DeviceOpen {
                    path: self.device_path.clone(),
                    details: format!("MapViewOfFile failed: {err}"),
                });
            }

            let hdr = &mut *view.Value.cast::<CamCraftShmHeader>();
            hdr.magic = SHM_MAGIC;
            hdr.version = SHM_VERSION;
            hdr.state.store(STATE_STANDBY, Ordering::Release);
            hdr.active_slot.store(0, Ordering::Release);
            hdr.frame_seq.store(0, Ordering::Release);

            self.mapping_handle = Some(handle);
            self.view = view;
        }

        info!("Opened CamCraft DirectShow Virtual Camera shared memory");
        Ok(())
    }

    fn write_frame(&mut self, width: u32, height: u32, data: &[u8]) -> Result<(), VcamError> {
        self.write_with_state(width, height, data, STATE_LIVE)
    }

    fn write_standby_frame(&mut self, width: u32, height: u32) -> Result<(), VcamError> {
        let frame = crate::vcam::generate_standby_frame(width, height);
        self.write_with_state(width, height, &frame, STATE_STANDBY)
    }

    fn write_reconnecting_frame(&mut self, width: u32, height: u32) -> Result<(), VcamError> {
        let frame = crate::vcam::generate_reconnecting_frame(width, height);
        self.write_with_state(width, height, &frame, STATE_STANDBY)
    }

    fn current_dimensions(&self) -> Option<(u32, u32)> {
        if self.current_width > 0 && self.current_height > 0 {
            Some((self.current_width, self.current_height))
        } else {
            None
        }
    }

    fn close(&mut self) -> Result<(), VcamError> {
        if !self.view.Value.is_null() {
            // SAFETY: `self.view.Value` is valid until `UnmapViewOfFile`.
            unsafe {
                let hdr = &*self.view.Value.cast::<CamCraftShmHeader>();
                hdr.state.store(STATE_INACTIVE, Ordering::Release);
                UnmapViewOfFile(self.view);
            }
            self.view = MEMORY_MAPPED_VIEW_ADDRESS { Value: null_mut() };
        }
        if let Some(handle) = self.mapping_handle.take() {
            // SAFETY: `handle` was returned by `CreateFileMappingW`.
            unsafe {
                CloseHandle(handle);
            }
        }
        self.current_width = 0;
        self.current_height = 0;
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.mapping_handle.is_some() && !self.view.Value.is_null()
    }

    fn device_path(&self) -> &Path {
        &self.device_path
    }
}

impl VideoOutputSink for CamCraftDirectShowSink {
    fn write_frame(&mut self, width: u32, height: u32, data: &[u8]) -> Result<(), CoreError> {
        VirtualCameraSink::write_frame(self, width, height, data).map_err(CoreError::Vcam)
    }
}

// ---------------------------------------------------------------------------
// Fallback Windows Sink: OBS Virtual Camera Shared Memory (`OBSVirtualCamVideo`)
// ---------------------------------------------------------------------------

#[repr(C)]
struct ObsQueueHeader {
    write_idx: AtomicU32,
    read_idx: AtomicU32,
    state: AtomicU32,
    offsets: [u32; 3],
    queue_type: u32,
    cx: u32,
    cy: u32,
    interval: u64,
    reserved: [u32; 8],
}

const fn align_32(n: usize) -> usize {
    (n + 31) & !31
}

/// Fallback Windows virtual camera sink writing NV12 frames into OBS Studio's
/// `OBSVirtualCamVideo` shared-memory ring buffer.
pub struct ObsVirtualCamSink {
    device_path: PathBuf,
    mapping_handle: Option<HANDLE>,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    mapped_bytes: usize,
    current_width: u32,
    current_height: u32,
    write_idx: u32,
    offsets: [usize; 3],
}

// SAFETY: Win32 FileMapping handle and view pointer are owned exclusively by `ObsVirtualCamSink`.
unsafe impl Send for ObsVirtualCamSink {}

impl ObsVirtualCamSink {
    /// Creates a new OBS Virtual Camera shared-memory sink.
    #[must_use]
    pub fn new() -> Self {
        Self {
            device_path: PathBuf::from("OBS Virtual Camera"),
            mapping_handle: None,
            view: MEMORY_MAPPED_VIEW_ADDRESS { Value: null_mut() },
            mapped_bytes: 0,
            current_width: 0,
            current_height: 0,
            write_idx: 0,
            offsets: [0; 3],
        }
    }

    fn init_mapping_for(&mut self, width: u32, height: u32) -> Result<(), VcamError> {
        self.close_mapping_only();

        let header_size = align_32(std::mem::size_of::<ObsQueueHeader>());
        let frame_header_size = 32usize; // u64 timestamp aligned to 32 bytes
        let nv12_size = (width as usize) * (height as usize) * 3 / 2;
        let slot_stride = align_32(frame_header_size + nv12_size);
        let total_bytes = header_size + slot_stride * 3;
        let offsets = [
            header_size,
            header_size + slot_stride,
            header_size + slot_stride * 2,
        ];

        let name_w = to_wide_null(OBS_SHM_NAME);
        // SAFETY: Allocates pagefile-backed `OBSVirtualCamVideo` shared memory sized for 3 NV12 slots.
        unsafe {
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                0,
                total_bytes as u32,
                name_w.as_ptr(),
            );
            if handle.is_null() {
                return Err(VcamError::DeviceOpen {
                    path: self.device_path.clone(),
                    details: format!(
                        "CreateFileMappingW(OBSVirtualCamVideo) failed: {}",
                        std::io::Error::last_os_error()
                    ),
                });
            }

            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, total_bytes);
            if view.Value.is_null() {
                let err = std::io::Error::last_os_error();
                CloseHandle(handle);
                return Err(VcamError::DeviceOpen {
                    path: self.device_path.clone(),
                    details: format!("MapViewOfFile(OBSVirtualCamVideo) failed: {err}"),
                });
            }

            std::ptr::write_bytes(view.Value.cast::<u8>(), 0, header_size);
            let hdr = &mut *view.Value.cast::<ObsQueueHeader>();
            hdr.state.store(OBS_QUEUE_STATE_STARTING, Ordering::Release);
            hdr.offsets = [offsets[0] as u32, offsets[1] as u32, offsets[2] as u32];
            hdr.queue_type = OBS_QUEUE_TYPE_VIDEO;
            hdr.cx = width;
            hdr.cy = height;
            hdr.interval = OBS_FRAME_INTERVAL_60FPS_100NS;
            hdr.write_idx.store(0, Ordering::Release);
            hdr.read_idx.store(0, Ordering::Release);
            hdr.state.store(OBS_QUEUE_STATE_READY, Ordering::Release);

            self.mapping_handle = Some(handle);
            self.view = view;
            self.mapped_bytes = total_bytes;
            self.current_width = width;
            self.current_height = height;
            self.write_idx = 0;
            self.offsets = offsets;
        }

        debug!(
            width,
            height, "Initialized OBS Virtual Camera shared-memory queue"
        );
        Ok(())
    }

    fn close_mapping_only(&mut self) {
        if !self.view.Value.is_null() {
            // SAFETY: `self.view.Value` maps `ObsQueueHeader` at offset 0.
            unsafe {
                let hdr = &*self.view.Value.cast::<ObsQueueHeader>();
                if hdr.state.load(Ordering::Acquire) != OBS_QUEUE_STATE_INVALID {
                    hdr.state.store(OBS_QUEUE_STATE_STOPPING, Ordering::Release);
                }
                UnmapViewOfFile(self.view);
            }
            self.view = MEMORY_MAPPED_VIEW_ADDRESS { Value: null_mut() };
        }
        if let Some(handle) = self.mapping_handle.take() {
            // SAFETY: `handle` was created by `CreateFileMappingW`.
            unsafe {
                CloseHandle(handle);
            }
        }
        self.mapped_bytes = 0;
        self.current_width = 0;
        self.current_height = 0;
    }
}

impl Default for ObsVirtualCamSink {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ObsVirtualCamSink {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

impl VirtualCameraSink for ObsVirtualCamSink {
    fn open(&mut self) -> Result<(), VcamError> {
        if self.is_open() {
            return Ok(());
        }
        if !is_obs_vcam_installed() {
            return Err(VcamError::DeviceOpen {
                path: self.device_path.clone(),
                details: "OBS Virtual Camera COM filter is not registered on this system."
                    .to_owned(),
            });
        }
        self.init_mapping_for(1920, 1080)?;
        info!("Opened OBS Virtual Camera fallback sink");
        Ok(())
    }

    fn write_frame(&mut self, width: u32, height: u32, data: &[u8]) -> Result<(), VcamError> {
        validate_yuv420p_frame(&self.device_path, width, height, data)?;
        if !self.is_open() || self.current_width != width || self.current_height != height {
            if !is_obs_vcam_installed() {
                return Err(VcamError::DeviceOpen {
                    path: self.device_path.clone(),
                    details: "OBS Virtual Camera COM filter is not registered on this system."
                        .to_owned(),
                });
            }
            self.init_mapping_for(width, height)?;
        }

        let slot_idx = (self.write_idx % 3) as usize;
        let offset = self.offsets[slot_idx];
        let nv12_len = (width as usize) * (height as usize) * 3 / 2;
        if offset + 32 + nv12_len > self.mapped_bytes || self.view.Value.is_null() {
            return Err(VcamError::NotOpen);
        }

        // SAFETY: `offset + 32 + nv12_len <= self.mapped_bytes` within `self.view.Value`.
        unsafe {
            let base = self.view.Value.cast::<u8>();
            let ts_ptr = base.add(offset).cast::<u64>();
            std::ptr::write_unaligned(ts_ptr, current_timestamp_us().saturating_mul(10));
            let dst_slice = std::slice::from_raw_parts_mut(base.add(offset + 32), nv12_len);
            if !i420_to_nv12(data, width, height, dst_slice, width, height) {
                return Err(VcamError::WriteError {
                    path: self.device_path.clone(),
                    bytes: data.len(),
                    details: "I420 -> NV12 conversion failed".to_owned(),
                });
            }

            self.write_idx = self.write_idx.wrapping_add(1);
            let hdr = &*base.cast::<ObsQueueHeader>();
            hdr.write_idx.store(self.write_idx, Ordering::Release);
            hdr.state.store(OBS_QUEUE_STATE_READY, Ordering::Release);
        }

        Ok(())
    }

    fn current_dimensions(&self) -> Option<(u32, u32)> {
        if self.current_width > 0 && self.current_height > 0 {
            Some((self.current_width, self.current_height))
        } else {
            None
        }
    }

    fn close(&mut self) -> Result<(), VcamError> {
        self.close_mapping_only();
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.mapping_handle.is_some() && !self.view.Value.is_null()
    }

    fn device_path(&self) -> &Path {
        &self.device_path
    }
}

impl VideoOutputSink for ObsVirtualCamSink {
    fn write_frame(&mut self, width: u32, height: u32, data: &[u8]) -> Result<(), CoreError> {
        VirtualCameraSink::write_frame(self, width, height, data).map_err(CoreError::Vcam)
    }
}

pub(crate) fn open_windows_virtual_camera(
    mode: crate::vcam::VcamBackendMode,
) -> Result<crate::vcam::OpenedVcam, VcamError> {
    use crate::vcam::VcamBackendMode;

    match mode {
        VcamBackendMode::DirectShow => {
            let mut sink = CamCraftDirectShowSink::new();
            sink.open()?;
            Ok(crate::vcam::OpenedVcam {
                sink: Box::new(sink),
                backend: VcamBackendMode::DirectShow,
                display_name: CAMCRAFT_VCAM_FRIENDLY_NAME.to_owned(),
            })
        }
        VcamBackendMode::ObsVirtualCam => {
            let mut sink = ObsVirtualCamSink::new();
            sink.open()?;
            Ok(crate::vcam::OpenedVcam {
                sink: Box::new(sink),
                backend: VcamBackendMode::ObsVirtualCam,
                display_name: "OBS Virtual Camera".to_owned(),
            })
        }
        VcamBackendMode::Auto => {
            let mut dshow = CamCraftDirectShowSink::new();
            match dshow.open() {
                Ok(()) => Ok(crate::vcam::OpenedVcam {
                    sink: Box::new(dshow),
                    backend: VcamBackendMode::DirectShow,
                    display_name: CAMCRAFT_VCAM_FRIENDLY_NAME.to_owned(),
                }),
                Err(dshow_err) => {
                    warn!(error = %dshow_err, "CamCraft DirectShow unavailable; trying OBS Virtual Camera fallback");
                    let mut obs = ObsVirtualCamSink::new();
                    match obs.open() {
                        Ok(()) => Ok(crate::vcam::OpenedVcam {
                            sink: Box::new(obs),
                            backend: VcamBackendMode::ObsVirtualCam,
                            display_name: "OBS Virtual Camera".to_owned(),
                        }),
                        Err(_) => Err(dshow_err),
                    }
                }
            }
        }
        VcamBackendMode::PipeWire | VcamBackendMode::V4l2 => Err(VcamError::DeviceOpen {
            path: PathBuf::from(CAMCRAFT_VCAM_FRIENDLY_NAME),
            details: format!(
                "{} virtual camera backend is only supported on Linux; use Auto, DirectShow, or OBS Virtual Cam on Windows.",
                mode.label()
            ),
        }),
    }
}

/// Helper check returning true if `sink` pointer is unused on Windows (`_c_void` keepalive).
#[allow(dead_code)]
fn _unused_ptr_check(_: *mut c_void) {}
