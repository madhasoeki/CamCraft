//! Runtime-dynamically-loaded PipeWire 0.3 native virtual camera sink.
//!
//! Loads `libpipewire-0.3.so.0` (with `libpipewire-0.3.so` fallback) at runtime via
//! `libc::dlopen` / `libc::dlsym`, requiring zero compile-time `pipewire-devel`
//! headers and zero `DT_NEEDED` link dependency on `libpipewire`.
//!
//! Exposes a `Video/Source` camera node (`"CamCraft Virtual Camera"`) outputting
//! contiguous `I420` (`YUV420P`) frames compatible with OBS, Firefox, Chromium/WebRTC,
//! PipeWire camera portal (`xdg-desktop-portal`), and Discord/Vesktop.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicI32, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};

use super::{StandbyKind, VcamError, VirtualCameraSink, fill_standby_frame};
use crate::{CoreError, VideoOutputSink};

/// Synthetic device path identifier returned by [`PipeWireCameraSink::device_path`].
pub const PIPEWIRE_DEVICE_PATH: &str = "pipewire:camcraft_virtual_camera";

/// PipeWire output direction (`PW_DIRECTION_OUTPUT`).
pub const PW_DIRECTION_OUTPUT: u32 = 1;
/// Wildcard PipeWire node/port ID (`PW_ID_ANY`).
pub const PW_ID_ANY: u32 = u32::MAX;
/// PipeWire `pw_stream_events` struct ABI version (`PW_VERSION_STREAM_EVENTS`).
pub const PW_VERSION_STREAM_EVENTS: u32 = 2;

/// Stream flag requesting automatic mmap of shared buffers (`PW_STREAM_FLAG_MAP_BUFFERS`).
pub const PW_STREAM_FLAG_MAP_BUFFERS: u32 = 1 << 2;
/// Stream flag marking this source as a PipeWire graph driver (`PW_STREAM_FLAG_DRIVER`).
pub const PW_STREAM_FLAG_DRIVER: u32 = 1 << 3;

/// `enum pw_stream_state`: error state (`PW_STREAM_STATE_ERROR`).
pub const PW_STREAM_STATE_ERROR: i32 = -1;
/// `enum pw_stream_state`: disconnected (`PW_STREAM_STATE_UNCONNECTED`).
pub const PW_STREAM_STATE_UNCONNECTED: i32 = 0;
/// `enum pw_stream_state`: connecting (`PW_STREAM_STATE_CONNECTING`).
pub const PW_STREAM_STATE_CONNECTING: i32 = 1;
/// `enum pw_stream_state`: connected and paused (`PW_STREAM_STATE_PAUSED`).
pub const PW_STREAM_STATE_PAUSED: i32 = 2;
/// `enum pw_stream_state`: actively streaming (`PW_STREAM_STATE_STREAMING`).
pub const PW_STREAM_STATE_STREAMING: i32 = 3;

/// SPA primitive/compound type IDs (`<spa/utils/type.h>`).
pub const SPA_TYPE_ID: u32 = 3;
pub const SPA_TYPE_INT: u32 = 4;
pub const SPA_TYPE_RECTANGLE: u32 = 10;
pub const SPA_TYPE_FRACTION: u32 = 11;
pub const SPA_TYPE_OBJECT: u32 = 15;
pub const SPA_TYPE_CHOICE: u32 = 19;

/// SPA object type IDs (`<spa/utils/type.h>`).
pub const SPA_TYPE_OBJECT_FORMAT: u32 = 0x40003;
pub const SPA_TYPE_OBJECT_PARAM_BUFFERS: u32 = 0x40004;

/// SPA parameter IDs (`<spa/param/param.h>`).
pub const SPA_PARAM_ENUM_FORMAT: u32 = 3;
pub const SPA_PARAM_FORMAT: u32 = 4;
pub const SPA_PARAM_BUFFERS: u32 = 5;

/// SPA format keys & media values (`<spa/param/format.h>`).
pub const SPA_FORMAT_MEDIA_TYPE: u32 = 1;
pub const SPA_FORMAT_MEDIA_SUBTYPE: u32 = 2;
pub const SPA_MEDIA_TYPE_VIDEO: u32 = 2;
pub const SPA_MEDIA_SUBTYPE_RAW: u32 = 1;
pub const SPA_FORMAT_VIDEO_FORMAT: u32 = 0x20001;
pub const SPA_FORMAT_VIDEO_SIZE: u32 = 0x20003;
pub const SPA_FORMAT_VIDEO_FRAMERATE: u32 = 0x20004;

/// Planar YUV 4:2:0 (`YU12` / `I420`) SPA video format (`SPA_VIDEO_FORMAT_I420`).
pub const SPA_VIDEO_FORMAT_I420: u32 = 2;
/// Packed YUV 4:2:2 (`YUYV` / `YUY2`) SPA video format (`SPA_VIDEO_FORMAT_YUY2`).
pub const SPA_VIDEO_FORMAT_YUY2: u32 = 4;
/// Packed 32-bit RGBA SPA video format (`SPA_VIDEO_FORMAT_RGBA`).
pub const SPA_VIDEO_FORMAT_RGBA: u32 = 11;
/// Ordered list of pixel formats advertised on `SPA_PARAM_EnumFormat`
/// (`YUY2` for OBS camera-portal & WebRTC, `RGBA` for OBS sync/`obs-pwvideo`, `I420` for WebRTC/GStreamer).
pub const SUPPORTED_VIDEO_FORMATS: [u32; 3] = [
    SPA_VIDEO_FORMAT_YUY2,
    SPA_VIDEO_FORMAT_RGBA,
    SPA_VIDEO_FORMAT_I420,
];
/// SPA choice range (`SPA_CHOICE_Range`).
pub const SPA_CHOICE_RANGE: u32 = 1;
/// SPA choice enum (`SPA_CHOICE_Enum`).
pub const SPA_CHOICE_ENUM: u32 = 3;
/// SPA chunk empty flag (`SPA_CHUNK_FLAG_EMPTY`).
pub const SPA_CHUNK_FLAG_EMPTY: i32 = 1 << 1;

/// SPA buffer parameter property keys (`<spa/param/buffers.h>`).
pub const SPA_PARAM_BUFFERS_BUFFERS: u32 = 1;
pub const SPA_PARAM_BUFFERS_BLOCKS: u32 = 2;
pub const SPA_PARAM_BUFFERS_SIZE: u32 = 3;
pub const SPA_PARAM_BUFFERS_STRIDE: u32 = 4;
pub const SPA_PARAM_BUFFERS_DATA_TYPE: u32 = 6;

/// SPA data memory flags (`<spa/buffer/buffer.h>`).
pub const SPA_DATA_MEM_PTR: u32 = 1;
pub const SPA_DATA_MEM_FD: u32 = 2;

const DEFAULT_WIDTH: u32 = 1920;
const DEFAULT_HEIGHT: u32 = 1080;
const DEFAULT_FPS: u32 = 30;
const MAX_FPS: u32 = 60;
const CONNECT_POLL_STEPS: usize = 15;
const CONNECT_POLL_STEP_MS: u64 = 10;
/// Sizes offered next to the size of the incoming video: the default size and the size in use.
const MAX_OFFERED_SIZES: usize = 3;
const MAX_ENUM_FORMATS: usize = SUPPORTED_VIDEO_FORMATS.len() * MAX_OFFERED_SIZES;
/// First and longest wait between attempts to reopen a stream that failed.
const REOPEN_DELAY_MIN: Duration = Duration::from_millis(500);
const REOPEN_DELAY_MAX: Duration = Duration::from_secs(15);

/// Opaque PipeWire threaded loop handle (`struct pw_thread_loop`).
#[repr(C)]
pub struct PwThreadLoop {
    _private: [u8; 0],
}

/// Opaque PipeWire event loop handle (`struct pw_loop`).
#[repr(C)]
pub struct PwLoop {
    _private: [u8; 0],
}

/// Opaque PipeWire properties dictionary (`struct pw_properties`).
#[repr(C)]
pub struct PwProperties {
    _private: [u8; 0],
}

/// Opaque PipeWire stream handle (`struct pw_stream`).
#[repr(C)]
pub struct PwStream {
    _private: [u8; 0],
}

/// SPA Pod 8-byte header (`struct spa_pod`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaPod {
    pub size: u32,
    pub type_: u32,
}

/// SPA buffer chunk metadata (`struct spa_chunk`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaChunk {
    pub offset: u32,
    pub size: u32,
    pub stride: i32,
    pub flags: i32,
}

/// SPA buffer data plane descriptor (`struct spa_data`).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SpaData {
    pub type_: u32,
    pub flags: u32,
    pub fd: i64,
    pub mapoffset: u32,
    pub maxsize: u32,
    pub data: *mut c_void,
    pub chunk: *mut SpaChunk,
}

/// SPA buffer descriptor (`struct spa_buffer`).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SpaBuffer {
    pub n_metas: u32,
    pub n_datas: u32,
    pub metas: *mut c_void,
    pub datas: *mut SpaData,
}

/// PipeWire dequeued stream buffer (`struct pw_buffer`).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PwBuffer {
    pub buffer: *mut SpaBuffer,
    pub user_data: *mut c_void,
    pub size: u64,
    pub requested: u64,
    pub time: u64,
}

/// PipeWire `pw_stream_events` v2 callback table (`struct pw_stream_events`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PwStreamEvents {
    pub version: u32,
    pub destroy: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub state_changed:
        Option<unsafe extern "C" fn(data: *mut c_void, old: i32, state: i32, error: *const c_char)>,
    pub control_info:
        Option<unsafe extern "C" fn(data: *mut c_void, id: u32, control: *const c_void)>,
    pub io_changed:
        Option<unsafe extern "C" fn(data: *mut c_void, id: u32, area: *mut c_void, size: u32)>,
    pub param_changed:
        Option<unsafe extern "C" fn(data: *mut c_void, id: u32, param: *const SpaPod)>,
    pub add_buffer: Option<unsafe extern "C" fn(data: *mut c_void, buffer: *mut PwBuffer)>,
    pub remove_buffer: Option<unsafe extern "C" fn(data: *mut c_void, buffer: *mut PwBuffer)>,
    pub process: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub drained: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub command: Option<unsafe extern "C" fn(data: *mut c_void, command: *const c_void)>,
    pub trigger_done: Option<unsafe extern "C" fn(data: *mut c_void)>,
}

static STREAM_EVENTS: PwStreamEvents = PwStreamEvents {
    version: PW_VERSION_STREAM_EVENTS,
    destroy: None,
    state_changed: Some(on_state_changed),
    control_info: None,
    io_changed: None,
    param_changed: Some(on_param_changed),
    add_buffer: None,
    remove_buffer: None,
    process: Some(on_process),
    drained: None,
    command: None,
    trigger_done: None,
};

type PwInitFn = unsafe extern "C" fn(argc: *mut c_int, argv: *mut *mut *mut c_char);
type PwGetLibraryVersionFn = unsafe extern "C" fn() -> *const c_char;
type PwThreadLoopNewFn =
    unsafe extern "C" fn(name: *const c_char, props: *const c_void) -> *mut PwThreadLoop;
type PwThreadLoopDestroyFn = unsafe extern "C" fn(loop_: *mut PwThreadLoop);
type PwThreadLoopGetLoopFn = unsafe extern "C" fn(loop_: *mut PwThreadLoop) -> *mut PwLoop;
type PwThreadLoopStartFn = unsafe extern "C" fn(loop_: *mut PwThreadLoop) -> c_int;
type PwThreadLoopStopFn = unsafe extern "C" fn(loop_: *mut PwThreadLoop);
type PwThreadLoopLockFn = unsafe extern "C" fn(loop_: *mut PwThreadLoop);
type PwThreadLoopUnlockFn = unsafe extern "C" fn(loop_: *mut PwThreadLoop);
type PwPropertiesNewFn = unsafe extern "C" fn(key: *const c_char, ...) -> *mut PwProperties;
type PwPropertiesSetFn = unsafe extern "C" fn(
    props: *mut PwProperties,
    key: *const c_char,
    value: *const c_char,
) -> c_int;
type PwPropertiesFreeFn = unsafe extern "C" fn(props: *mut PwProperties);
type PwStreamNewSimpleFn = unsafe extern "C" fn(
    loop_: *mut PwLoop,
    name: *const c_char,
    props: *mut PwProperties,
    events: *const PwStreamEvents,
    data: *mut c_void,
) -> *mut PwStream;
type PwStreamDestroyFn = unsafe extern "C" fn(stream: *mut PwStream);
type PwStreamConnectFn = unsafe extern "C" fn(
    stream: *mut PwStream,
    direction: u32,
    target_id: u32,
    flags: u32,
    params: *mut *const SpaPod,
    n_params: u32,
) -> c_int;
type PwStreamDisconnectFn = unsafe extern "C" fn(stream: *mut PwStream) -> c_int;
type PwStreamUpdateParamsFn =
    unsafe extern "C" fn(stream: *mut PwStream, params: *mut *const SpaPod, n_params: u32) -> c_int;
type PwStreamDequeueBufferFn = unsafe extern "C" fn(stream: *mut PwStream) -> *mut PwBuffer;
type PwStreamQueueBufferFn =
    unsafe extern "C" fn(stream: *mut PwStream, buffer: *mut PwBuffer) -> c_int;
type PwStreamTriggerProcessFn = unsafe extern "C" fn(stream: *mut PwStream) -> c_int;
type PwStreamGetStateFn =
    unsafe extern "C" fn(stream: *mut PwStream, error: *mut *const c_char) -> i32;

struct PipeWireApi {
    _lib_handle: *mut c_void,
    pw_get_library_version: PwGetLibraryVersionFn,
    pw_thread_loop_new: PwThreadLoopNewFn,
    pw_thread_loop_destroy: PwThreadLoopDestroyFn,
    pw_thread_loop_get_loop: PwThreadLoopGetLoopFn,
    pw_thread_loop_start: PwThreadLoopStartFn,
    pw_thread_loop_stop: PwThreadLoopStopFn,
    pw_thread_loop_lock: PwThreadLoopLockFn,
    pw_thread_loop_unlock: PwThreadLoopUnlockFn,
    pw_properties_new: PwPropertiesNewFn,
    pw_properties_set: PwPropertiesSetFn,
    pw_properties_free: PwPropertiesFreeFn,
    pw_stream_new_simple: PwStreamNewSimpleFn,
    pw_stream_destroy: PwStreamDestroyFn,
    pw_stream_connect: PwStreamConnectFn,
    pw_stream_disconnect: PwStreamDisconnectFn,
    pw_stream_update_params: PwStreamUpdateParamsFn,
    pw_stream_dequeue_buffer: PwStreamDequeueBufferFn,
    pw_stream_queue_buffer: PwStreamQueueBufferFn,
    pw_stream_trigger_process: PwStreamTriggerProcessFn,
    pw_stream_get_state: PwStreamGetStateFn,
}

// SAFETY: `PipeWireApi` holds an immutable `dlopen` handle kept resident for the process
// lifetime inside `PW_API` and plain C function pointers; PipeWire calls are serialized
// through `pw_thread_loop_lock` or `PW_INIT_ONCE`.
unsafe impl Send for PipeWireApi {}
// SAFETY: Same invariants as `Send` above; all fields are read-only after initialization.
unsafe impl Sync for PipeWireApi {}

static PW_INIT_ONCE: Once = Once::new();
static PW_API: OnceLock<Result<Arc<PipeWireApi>, String>> = OnceLock::new();

fn last_dlerror() -> String {
    // SAFETY: `dlerror()` returns either null or a TLS/static NUL-terminated error string.
    let err_ptr = unsafe { libc::dlerror() };
    if err_ptr.is_null() {
        "unknown dynamic linker error".to_owned()
    } else {
        // SAFETY: `err_ptr` was checked non-null and points to a valid C string from `dlerror()`.
        unsafe { CStr::from_ptr(err_ptr) }
            .to_string_lossy()
            .into_owned()
    }
}

/// Resolves symbol `name` from `handle` and reinterprets it as C function pointer `T`.
///
/// # Safety
/// `handle` must be a valid non-null handle returned by `libc::dlopen`, and `T` must be a
/// `Copy` C ABI function pointer whose signature matches `name` in `libpipewire-0.3`.
unsafe fn load_sym<T: Copy>(handle: *mut c_void, name: &CStr) -> Result<T, String> {
    const {
        assert!(size_of::<T>() == size_of::<*mut c_void>());
    }
    // SAFETY: Clearing prior TLS `dlerror` state before `dlsym` requires no invariants.
    unsafe {
        libc::dlerror();
    }
    // SAFETY: `handle` is valid and `name` is a NUL-terminated C string literal.
    let sym = unsafe { libc::dlsym(handle, name.as_ptr()) };
    if sym.is_null() {
        return Err(format!(
            "missing PipeWire symbol '{}': {}",
            name.to_string_lossy(),
            last_dlerror()
        ));
    }
    // SAFETY: `sym` is non-null, `size_of::<T>() == size_of::<*mut c_void>()` is statically
    // asserted above, and the caller guarantees `T` matches the exported C function signature.
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&sym) })
}

impl PipeWireApi {
    fn get() -> Result<Arc<Self>, VcamError> {
        let cached = PW_API.get_or_init(Self::load_uncached);
        cached.clone().map_err(|details| VcamError::DeviceOpen {
            path: PathBuf::from(PIPEWIRE_DEVICE_PATH),
            details,
        })
    }

    fn load_uncached() -> Result<Arc<Self>, String> {
        let candidates = [c"libpipewire-0.3.so.0", c"libpipewire-0.3.so"];
        let mut handle: *mut c_void = ptr::null_mut();
        let mut last_err = String::new();

        for soname in candidates {
            // SAFETY: Clearing prior TLS `dlerror` state before `dlopen`.
            unsafe {
                libc::dlerror();
            }
            // SAFETY: `soname` is a static NUL-terminated C string and flags are valid `dlopen` flags.
            let candidate =
                unsafe { libc::dlopen(soname.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
            if !candidate.is_null() {
                handle = candidate;
                break;
            }
            last_err = format!("{}: {}", soname.to_string_lossy(), last_dlerror());
        }

        if handle.is_null() {
            return Err(format!(
                "failed to load libpipewire-0.3 runtime library ({last_err})"
            ));
        }

        // SAFETY: `handle` is a non-null `dlopen` handle for `libpipewire-0.3`, and each function
        // pointer type matches the PipeWire 0.3 C ABI specification.
        let loaded = unsafe { Self::resolve_all(handle) };
        match loaded {
            Ok(api) => {
                // SAFETY: `api.pw_get_library_version` is valid and returns a static version string.
                let ver_ptr = unsafe { (api.pw_get_library_version)() };
                let version = if ver_ptr.is_null() {
                    "unknown".to_owned()
                } else {
                    // SAFETY: `ver_ptr` is non-null and points to a static NUL-terminated string.
                    unsafe { CStr::from_ptr(ver_ptr) }
                        .to_string_lossy()
                        .into_owned()
                };
                debug!(%version, "Loaded PipeWire 0.3 runtime library");
                Ok(Arc::new(api))
            }
            Err(err) => {
                // SAFETY: `handle` was opened above and `Self::resolve_all` failed before
                // `pw_init` or storing the handle anywhere.
                unsafe {
                    libc::dlclose(handle);
                }
                Err(err)
            }
        }
    }

    /// Resolves all required PipeWire 0.3 symbols and runs `pw_init` once.
    ///
    /// # Safety
    /// `handle` must be a valid non-null handle to `libpipewire-0.3.so*`.
    unsafe fn resolve_all(handle: *mut c_void) -> Result<Self, String> {
        // SAFETY: Each `load_sym` call uses the matching PipeWire 0.3 C ABI signature.
        unsafe {
            let pw_init: PwInitFn = load_sym(handle, c"pw_init")?;
            let pw_get_library_version: PwGetLibraryVersionFn =
                load_sym(handle, c"pw_get_library_version")?;
            let pw_thread_loop_new: PwThreadLoopNewFn = load_sym(handle, c"pw_thread_loop_new")?;
            let pw_thread_loop_destroy: PwThreadLoopDestroyFn =
                load_sym(handle, c"pw_thread_loop_destroy")?;
            let pw_thread_loop_get_loop: PwThreadLoopGetLoopFn =
                load_sym(handle, c"pw_thread_loop_get_loop")?;
            let pw_thread_loop_start: PwThreadLoopStartFn =
                load_sym(handle, c"pw_thread_loop_start")?;
            let pw_thread_loop_stop: PwThreadLoopStopFn = load_sym(handle, c"pw_thread_loop_stop")?;
            let pw_thread_loop_lock: PwThreadLoopLockFn = load_sym(handle, c"pw_thread_loop_lock")?;
            let pw_thread_loop_unlock: PwThreadLoopUnlockFn =
                load_sym(handle, c"pw_thread_loop_unlock")?;
            let pw_properties_new: PwPropertiesNewFn = load_sym(handle, c"pw_properties_new")?;
            let pw_properties_set: PwPropertiesSetFn = load_sym(handle, c"pw_properties_set")?;
            let pw_properties_free: PwPropertiesFreeFn = load_sym(handle, c"pw_properties_free")?;
            let pw_stream_new_simple: PwStreamNewSimpleFn =
                load_sym(handle, c"pw_stream_new_simple")?;
            let pw_stream_destroy: PwStreamDestroyFn = load_sym(handle, c"pw_stream_destroy")?;
            let pw_stream_connect: PwStreamConnectFn = load_sym(handle, c"pw_stream_connect")?;
            let pw_stream_disconnect: PwStreamDisconnectFn =
                load_sym(handle, c"pw_stream_disconnect")?;
            let pw_stream_update_params: PwStreamUpdateParamsFn =
                load_sym(handle, c"pw_stream_update_params")?;
            let pw_stream_dequeue_buffer: PwStreamDequeueBufferFn =
                load_sym(handle, c"pw_stream_dequeue_buffer")?;
            let pw_stream_queue_buffer: PwStreamQueueBufferFn =
                load_sym(handle, c"pw_stream_queue_buffer")?;
            let pw_stream_trigger_process: PwStreamTriggerProcessFn =
                load_sym(handle, c"pw_stream_trigger_process")?;
            let pw_stream_get_state: PwStreamGetStateFn = load_sym(handle, c"pw_stream_get_state")?;

            PW_INIT_ONCE.call_once(|| {
                pw_init(ptr::null_mut(), ptr::null_mut());
            });

            Ok(Self {
                _lib_handle: handle,
                pw_get_library_version,
                pw_thread_loop_new,
                pw_thread_loop_destroy,
                pw_thread_loop_get_loop,
                pw_thread_loop_start,
                pw_thread_loop_stop,
                pw_thread_loop_lock,
                pw_thread_loop_unlock,
                pw_properties_new,
                pw_properties_set,
                pw_properties_free,
                pw_stream_new_simple,
                pw_stream_destroy,
                pw_stream_connect,
                pw_stream_disconnect,
                pw_stream_update_params,
                pw_stream_dequeue_buffer,
                pw_stream_queue_buffer,
                pw_stream_trigger_process,
                pw_stream_get_state,
            })
        }
    }
}

/// Pure-Rust SPA 0.2 pod builder backed by `Vec<u64>` for guaranteed 8-byte alignment.
#[derive(Debug, Default)]
pub struct SpaPodBuilder {
    words: Vec<u64>,
    pending_lo: Option<u32>,
}

impl SpaPodBuilder {
    /// Creates an empty builder with pre-reserved 8-byte word capacity.
    #[must_use]
    pub fn with_capacity_words(words: usize) -> Self {
        Self {
            words: Vec::with_capacity(words),
            pending_lo: None,
        }
    }

    /// Resets the builder while retaining its allocated capacity.
    pub fn clear(&mut self) {
        self.words.clear();
        self.pending_lo = None;
    }

    /// Current unpadded byte length written so far.
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.words.len() * 8 + usize::from(self.pending_lo.is_some()) * 4
    }

    /// Returns the underlying `u64` words (8-byte aligned).
    #[must_use]
    pub fn as_words(&self) -> &[u64] {
        &self.words
    }

    /// Returns an 8-byte aligned pointer to the root [`SpaPod`].
    #[must_use]
    pub fn as_pod_ptr(&self) -> *const SpaPod {
        self.words.as_ptr().cast::<SpaPod>()
    }

    /// Copies the serialized pod words into host-endian bytes for inspection/testing.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.byte_len());
        for word in &self.words {
            out.extend_from_slice(&word.to_ne_bytes());
        }
        if let Some(lo) = self.pending_lo {
            out.extend_from_slice(&lo.to_ne_bytes());
        }
        out
    }

    fn push_u32(&mut self, value: u32) {
        if let Some(first) = self.pending_lo.take() {
            let b0 = first.to_ne_bytes();
            let b1 = value.to_ne_bytes();
            self.words.push(u64::from_ne_bytes([
                b0[0], b0[1], b0[2], b0[3], b1[0], b1[1], b1[2], b1[3],
            ]));
        } else {
            self.pending_lo = Some(value);
        }
    }

    fn pad_to_8(&mut self) {
        if self.pending_lo.is_some() {
            self.push_u32(0);
        }
    }

    fn set_u32_at_byte(&mut self, byte_offset: usize, value: u32) {
        let word_idx = byte_offset / 8;
        let is_high = (byte_offset % 8) == 4;
        if let Some(word) = self.words.get_mut(word_idx) {
            let mut bytes = word.to_ne_bytes();
            let val_bytes = value.to_ne_bytes();
            if is_high {
                bytes[4..8].copy_from_slice(&val_bytes);
            } else {
                bytes[0..4].copy_from_slice(&val_bytes);
            }
            *word = u64::from_ne_bytes(bytes);
        }
    }

    fn start_object(&mut self, object_type: u32, param_id: u32) -> usize {
        self.pad_to_8();
        let header_pos = self.byte_len();
        self.push_u32(0);
        self.push_u32(SPA_TYPE_OBJECT);
        self.push_u32(object_type);
        self.push_u32(param_id);
        header_pos
    }

    fn finish_object(&mut self, header_pos: usize) {
        self.pad_to_8();
        let body_size = (self.byte_len() - header_pos - 8) as u32;
        self.set_u32_at_byte(header_pos, body_size);
    }

    fn add_prop_id(&mut self, key: u32, id_value: u32) {
        self.push_u32(key);
        self.push_u32(0);
        self.push_u32(4);
        self.push_u32(SPA_TYPE_ID);
        self.push_u32(id_value);
        self.pad_to_8();
    }

    fn add_prop_int(&mut self, key: u32, value: i32) {
        self.push_u32(key);
        self.push_u32(0);
        self.push_u32(4);
        self.push_u32(SPA_TYPE_INT);
        self.push_u32(value as u32);
        self.pad_to_8();
    }

    fn add_prop_rectangle(&mut self, key: u32, width: u32, height: u32) {
        self.push_u32(key);
        self.push_u32(0);
        self.push_u32(8);
        self.push_u32(SPA_TYPE_RECTANGLE);
        self.push_u32(width);
        self.push_u32(height);
        self.pad_to_8();
    }

    fn add_prop_choice_fraction_enum(
        &mut self,
        key: u32,
        default: (u32, u32),
        options: &[(u32, u32)],
    ) {
        self.push_u32(key);
        self.push_u32(0);
        let choice_pos = self.byte_len();
        self.push_u32(0);
        self.push_u32(SPA_TYPE_CHOICE);
        self.push_u32(SPA_CHOICE_ENUM);
        self.push_u32(0);
        self.push_u32(8);
        self.push_u32(SPA_TYPE_FRACTION);
        self.push_u32(default.0);
        self.push_u32(default.1);
        for &(num, denom) in options {
            self.push_u32(num);
            self.push_u32(denom);
        }
        let body_size = (self.byte_len() - choice_pos - 8) as u32;
        self.set_u32_at_byte(choice_pos, body_size);
        self.pad_to_8();
    }

    fn add_prop_choice_int_range(&mut self, key: u32, default: i32, min: i32, max: i32) {
        self.push_u32(key);
        self.push_u32(0);
        let choice_pos = self.byte_len();
        self.push_u32(0);
        self.push_u32(SPA_TYPE_CHOICE);
        self.push_u32(SPA_CHOICE_RANGE);
        self.push_u32(0);
        self.push_u32(4);
        self.push_u32(SPA_TYPE_INT);
        for val in [default, min, max] {
            self.push_u32(val as u32);
        }
        let body_size = (self.byte_len() - choice_pos - 8) as u32;
        self.set_u32_at_byte(choice_pos, body_size);
        self.pad_to_8();
    }
}

/// Populates `builder` with an `SPA_TYPE_OBJECT_Format` / `SPA_PARAM_EnumFormat` pod for
/// `format` raw video at `width x height` and enumerated framerates (`60/1`, `30/1`) defaulting to `fps/1`.
pub fn build_video_enum_format_pod_for_format_into(
    builder: &mut SpaPodBuilder,
    format: u32,
    width: u32,
    height: u32,
    fps: u32,
) {
    builder.clear();
    let obj = builder.start_object(SPA_TYPE_OBJECT_FORMAT, SPA_PARAM_ENUM_FORMAT);
    builder.add_prop_id(SPA_FORMAT_MEDIA_TYPE, SPA_MEDIA_TYPE_VIDEO);
    builder.add_prop_id(SPA_FORMAT_MEDIA_SUBTYPE, SPA_MEDIA_SUBTYPE_RAW);
    builder.add_prop_id(SPA_FORMAT_VIDEO_FORMAT, format);
    builder.add_prop_rectangle(SPA_FORMAT_VIDEO_SIZE, width, height);
    builder.add_prop_choice_fraction_enum(
        SPA_FORMAT_VIDEO_FRAMERATE,
        (fps, 1),
        &[(MAX_FPS, 1), (DEFAULT_FPS, 1)],
    );
    builder.finish_object(obj);
}

/// Builds a standalone `SPA_TYPE_OBJECT_Format` / `SPA_PARAM_EnumFormat` pod for `format`.
#[must_use]
pub fn build_video_enum_format_pod_for_format(
    format: u32,
    width: u32,
    height: u32,
    fps: u32,
) -> SpaPodBuilder {
    let mut builder = SpaPodBuilder::with_capacity_words(24);
    build_video_enum_format_pod_for_format_into(&mut builder, format, width, height, fps);
    builder
}

/// Populates `builder` with an `SPA_TYPE_OBJECT_Format` / `SPA_PARAM_EnumFormat` pod for
/// default `YUY2` raw video at `width x height`.
pub fn build_video_enum_format_pod_into(
    builder: &mut SpaPodBuilder,
    width: u32,
    height: u32,
    fps: u32,
) {
    build_video_enum_format_pod_for_format_into(builder, SPA_VIDEO_FORMAT_YUY2, width, height, fps);
}

/// Builds a standalone `SPA_TYPE_OBJECT_Format` / `SPA_PARAM_EnumFormat` pod for default `YUY2`.
#[must_use]
pub fn build_video_enum_format_pod(width: u32, height: u32, fps: u32) -> SpaPodBuilder {
    build_video_enum_format_pod_for_format(SPA_VIDEO_FORMAT_YUY2, width, height, fps)
}

/// Returns `(stride_bytes, total_frame_bytes)` for a supported PipeWire video pixel format.
#[must_use]
pub fn video_format_stride_and_size(format: u32, width: u32, height: u32) -> Option<(u32, usize)> {
    match format {
        SPA_VIDEO_FORMAT_YUY2 => {
            let stride = width.checked_mul(2)?;
            let size = (stride as usize).checked_mul(height as usize)?;
            Some((stride, size))
        }
        SPA_VIDEO_FORMAT_RGBA => {
            let stride = width.checked_mul(4)?;
            let size = (stride as usize).checked_mul(height as usize)?;
            Some((stride, size))
        }
        SPA_VIDEO_FORMAT_I420 => {
            let pixels = (width as usize).checked_mul(height as usize)?;
            let size = pixels.checked_mul(3)? / 2;
            Some((width, size))
        }
        _ => None,
    }
}

/// Populates `builder` with an `SPA_TYPE_OBJECT_ParamBuffers` / `SPA_PARAM_Buffers` pod
/// sized for the specified `format` (`YUY2`, `RGBA`, or `I420`).
pub fn build_video_buffers_pod_for_format_into(
    builder: &mut SpaPodBuilder,
    format: u32,
    width: u32,
    height: u32,
) {
    builder.clear();
    let (stride_u32, size_usize) = video_format_stride_and_size(format, width, height)
        .or_else(|| video_format_stride_and_size(SPA_VIDEO_FORMAT_YUY2, width, height))
        .unwrap_or((0, 0));
    let frame_size = i32::try_from(size_usize).unwrap_or(i32::MAX);
    let stride = i32::try_from(stride_u32).unwrap_or(i32::MAX);
    let data_types = ((1_u32 << SPA_DATA_MEM_PTR) | (1_u32 << SPA_DATA_MEM_FD)) as i32;

    let obj = builder.start_object(SPA_TYPE_OBJECT_PARAM_BUFFERS, SPA_PARAM_BUFFERS);
    builder.add_prop_choice_int_range(SPA_PARAM_BUFFERS_BUFFERS, 4, 2, 8);
    builder.add_prop_int(SPA_PARAM_BUFFERS_BLOCKS, 1);
    builder.add_prop_int(SPA_PARAM_BUFFERS_SIZE, frame_size);
    builder.add_prop_int(SPA_PARAM_BUFFERS_STRIDE, stride);
    builder.add_prop_int(SPA_PARAM_BUFFERS_DATA_TYPE, data_types);
    builder.finish_object(obj);
}

/// Builds a standalone `SPA_TYPE_OBJECT_ParamBuffers` / `SPA_PARAM_Buffers` pod for `format`.
#[must_use]
pub fn build_video_buffers_pod_for_format(format: u32, width: u32, height: u32) -> SpaPodBuilder {
    let mut builder = SpaPodBuilder::with_capacity_words(24);
    build_video_buffers_pod_for_format_into(&mut builder, format, width, height);
    builder
}

/// Populates `builder` with an `SPA_TYPE_OBJECT_ParamBuffers` / `SPA_PARAM_Buffers` pod
/// sized for default `YUY2` frames.
pub fn build_video_buffers_pod_into(builder: &mut SpaPodBuilder, width: u32, height: u32) {
    build_video_buffers_pod_for_format_into(builder, SPA_VIDEO_FORMAT_YUY2, width, height);
}

/// Builds a standalone `SPA_TYPE_OBJECT_ParamBuffers` / `SPA_PARAM_Buffers` pod.
#[must_use]
pub fn build_video_buffers_pod(width: u32, height: u32) -> SpaPodBuilder {
    build_video_buffers_pod_for_format(SPA_VIDEO_FORMAT_YUY2, width, height)
}

fn read_pod_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset.checked_add(4)?)?;
    let arr: [u8; 4] = slice.try_into().ok()?;
    Some(u32::from_ne_bytes(arr))
}

/// Parses `SPA_FORMAT_VIDEO_FORMAT` (`Id`) and `SPA_FORMAT_VIDEO_SIZE` (`Rectangle`) from a
/// serialized `SPA_TYPE_OBJECT_Format` pod.
#[must_use]
pub fn parse_video_format_and_size_from_pod(pod_bytes: &[u8]) -> (Option<u32>, Option<(u32, u32)>) {
    if pod_bytes.len() < 16 {
        return (None, None);
    }
    let Some(pod_size) = read_pod_u32(pod_bytes, 0).map(|s| s as usize) else {
        return (None, None);
    };
    let Some(pod_type) = read_pod_u32(pod_bytes, 4) else {
        return (None, None);
    };
    let Some(obj_type) = read_pod_u32(pod_bytes, 8) else {
        return (None, None);
    };
    if pod_type != SPA_TYPE_OBJECT || obj_type != SPA_TYPE_OBJECT_FORMAT || pod_size < 8 {
        return (None, None);
    }

    let Some(total_end) = 8usize
        .checked_add(pod_size)
        .map(|end| end.min(pod_bytes.len()))
    else {
        return (None, None);
    };
    let mut format = None;
    let mut size = None;
    let mut offset = 16usize;
    while offset.checked_add(16).is_some_and(|end| end <= total_end) {
        let Some(key) = read_pod_u32(pod_bytes, offset) else {
            break;
        };
        let Some(val_size) = read_pod_u32(pod_bytes, offset + 8).map(|s| s as usize) else {
            break;
        };
        let Some(val_type) = read_pod_u32(pod_bytes, offset + 12) else {
            break;
        };
        let Some(prop_end) = offset.checked_add(16).and_then(|o| o.checked_add(val_size)) else {
            break;
        };
        if prop_end > total_end {
            break;
        }
        // PipeWire may wrap a fixed value in a choice: its type and flags, then the size and type
        // of its values, then the values. The first one is the value to use.
        let (value, val_size, val_type) = if val_type == SPA_TYPE_CHOICE && val_size >= 16 {
            (
                offset + 32,
                val_size - 16,
                read_pod_u32(pod_bytes, offset + 28).unwrap_or_default(),
            )
        } else {
            (offset + 16, val_size, val_type)
        };
        if key == SPA_FORMAT_VIDEO_FORMAT && val_type == SPA_TYPE_ID && val_size >= 4 {
            format = read_pod_u32(pod_bytes, value);
        } else if key == SPA_FORMAT_VIDEO_SIZE
            && val_type == SPA_TYPE_RECTANGLE
            && val_size >= 8
            && let (Some(w), Some(h)) = (
                read_pod_u32(pod_bytes, value),
                read_pod_u32(pod_bytes, value + 4),
            )
        {
            size = Some((w, h));
        }
        let Some(prop_total) = prop_end.checked_sub(offset) else {
            break;
        };
        let Some(padded_total) = prop_total.checked_add(7).map(|p| p & !7usize) else {
            break;
        };
        let Some(next_offset) = offset.checked_add(padded_total) else {
            break;
        };
        offset = next_offset;
    }
    (format, size)
}

/// Parses `SPA_FORMAT_VIDEO_FORMAT` (`Id`) from a serialized `SPA_TYPE_OBJECT_Format` pod.
#[must_use]
pub fn parse_video_format_from_pod(pod_bytes: &[u8]) -> Option<u32> {
    parse_video_format_and_size_from_pod(pod_bytes).0
}

/// Converts a contiguous planar `YUV420P` frame directly into packed `YUY2` (`YUYV`) bytes.
///
/// Returns `Some(written_bytes)` on success or `None` if dimensions are invalid or buffers mismatch.
pub fn convert_yuv420p_to_yuy2(
    src: &[u8],
    dst: &mut [u8],
    width: usize,
    height: usize,
) -> Option<usize> {
    if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return None;
    }
    let y_len = width.checked_mul(height)?;
    let uv_w = width / 2;
    let uv_h = height / 2;
    let uv_len = uv_w.checked_mul(uv_h)?;
    let expected_src = y_len.checked_add(uv_len.checked_mul(2)?)?;
    let expected_dst = y_len.checked_mul(2)?;
    if src.len() != expected_src || dst.len() < expected_dst {
        return None;
    }

    let (y_plane, uv_planes) = src.split_at(y_len);
    let (u_plane, v_plane) = uv_planes.split_at(uv_len);
    let dst_row_bytes = width * 2;

    for (y, (y_row, dst_row)) in y_plane
        .chunks_exact(width)
        .zip(dst[..expected_dst].chunks_exact_mut(dst_row_bytes))
        .enumerate()
    {
        let uv_start = (y / 2) * uv_w;
        let u_row = u_plane.get(uv_start..uv_start + uv_w)?;
        let v_row = v_plane.get(uv_start..uv_start + uv_w)?;
        let (dst_chunks, _) = dst_row.as_chunks_mut::<4>();
        let (y_pairs, _) = y_row.as_chunks::<2>();
        for (out_px, ((y_pair, &u), &v)) in dst_chunks
            .iter_mut()
            .zip(y_pairs.iter().zip(u_row.iter()).zip(v_row.iter()))
        {
            *out_px = [y_pair[0], u, y_pair[1], v];
        }
    }

    Some(expected_dst)
}

/// Converts a contiguous planar BT.601 `YUV420P` frame directly into 32-bit packed `RGBA` bytes.
///
/// Returns `Some(written_bytes)` on success or `None` if dimensions are invalid or buffers mismatch.
pub fn convert_yuv420p_to_rgba(
    src: &[u8],
    dst: &mut [u8],
    width: usize,
    height: usize,
) -> Option<usize> {
    if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
        return None;
    }
    let y_len = width.checked_mul(height)?;
    let uv_w = width / 2;
    let uv_h = height / 2;
    let uv_len = uv_w.checked_mul(uv_h)?;
    let expected_src = y_len.checked_add(uv_len.checked_mul(2)?)?;
    let expected_dst = y_len.checked_mul(4)?;
    if src.len() != expected_src || dst.len() < expected_dst {
        return None;
    }

    let (y_plane, uv_planes) = src.split_at(y_len);
    let (u_plane, v_plane) = uv_planes.split_at(uv_len);
    let dst_row_bytes = width * 4;

    for (y, (y_row, dst_row)) in y_plane
        .chunks_exact(width)
        .zip(dst[..expected_dst].chunks_exact_mut(dst_row_bytes))
        .enumerate()
    {
        let uv_start = (y / 2) * uv_w;
        let u_row = u_plane.get(uv_start..uv_start + uv_w)?;
        let v_row = v_plane.get(uv_start..uv_start + uv_w)?;
        let (dst_chunks, _) = dst_row.as_chunks_mut::<8>();
        let (y_pairs, _) = y_row.as_chunks::<2>();
        for (out_pair, ((y_pair, &u), &v)) in dst_chunks
            .iter_mut()
            .zip(y_pairs.iter().zip(u_row.iter()).zip(v_row.iter()))
        {
            let d = (u as i32) - 128;
            let e = (v as i32) - 128;
            let r_delta = 409 * e + 128;
            let g_delta = -100 * d - 208 * e + 128;
            let b_delta = 516 * d + 128;

            let c0 = 298 * ((y_pair[0] as i32) - 16);
            let c1 = 298 * ((y_pair[1] as i32) - 16);
            *out_pair = [
                ((c0 + r_delta) >> 8).clamp(0, 255) as u8,
                ((c0 + g_delta) >> 8).clamp(0, 255) as u8,
                ((c0 + b_delta) >> 8).clamp(0, 255) as u8,
                255,
                ((c1 + r_delta) >> 8).clamp(0, 255) as u8,
                ((c1 + g_delta) >> 8).clamp(0, 255) as u8,
                ((c1 + b_delta) >> 8).clamp(0, 255) as u8,
                255,
            ];
        }
    }

    Some(expected_dst)
}

struct LatestFrame {
    width: u32,
    height: u32,
    data: Vec<u8>,
    /// `data` fitted to the negotiated size, reused between frames.
    fitted: Vec<u8>,
    scaler: PlaneScaler,
}

struct SharedState {
    api: Arc<PipeWireApi>,
    stream: AtomicPtr<PwStream>,
    state: AtomicI32,
    negotiated_width: AtomicU32,
    negotiated_height: AtomicU32,
    negotiated_format: AtomicU32,
    latest_frame: Mutex<LatestFrame>,
}

impl SharedState {
    fn negotiated_size(&self) -> (u32, u32) {
        (
            self.negotiated_width.load(Ordering::Acquire),
            self.negotiated_height.load(Ordering::Acquire),
        )
    }

    /// Asks PipeWire to run `on_process`, which sends the latest frame.
    ///
    /// # Safety
    /// `stream` must be this state's live stream, with the thread loop lock held or from inside
    /// a thread-loop callback.
    unsafe fn trigger_process(&self, stream: *mut PwStream) {
        // SAFETY: The caller guarantees a live stream and exclusive access to the thread loop.
        let rc = unsafe { (self.api.pw_stream_trigger_process)(stream) };
        if rc < 0 {
            debug!(rc, "pw_stream_trigger_process failed");
        }
    }
}

/// Lists the sizes to offer for `video`-sized frames, best first.
///
/// Apps such as OBS accept only the size they first connected with. Without that size in the
/// list, PipeWire breaks the link as soon as the video changes size (resolution or rotation).
fn offered_sizes(
    video: (u32, u32),
    in_use: (u32, u32),
) -> ([(u32, u32); MAX_OFFERED_SIZES], usize) {
    let mut sizes = [video; MAX_OFFERED_SIZES];
    let mut count = 1;
    for size in [in_use, (DEFAULT_WIDTH, DEFAULT_HEIGHT)] {
        if size.0 > 0 && size.1 > 0 && !sizes[..count].contains(&size) {
            sizes[count] = size;
            count += 1;
        }
    }
    (sizes, count)
}

/// Largest even-sized rectangle with the aspect ratio of `src` that fits in `dst`, centered at
/// even offsets: `(x, y, width, height)`.
fn fit_rect(src: (usize, usize), dst: (usize, usize)) -> (usize, usize, usize, usize) {
    let (width, height) = if src.0 * dst.1 > dst.0 * src.1 {
        (dst.0, dst.0 * src.1 / src.0)
    } else {
        (dst.1 * src.0 / src.1, dst.1)
    };
    let (width, height) = ((width & !1).max(2), (height & !1).max(2));
    (
        ((dst.0 - width) / 2) & !1,
        ((dst.1 - height) / 2) & !1,
        width,
        height,
    )
}

/// Source position of output sample `i` as `(index, next index, weight of next in 1/256)`.
fn sample_position(i: usize, src_len: usize, dst_len: usize) -> (usize, usize, u32) {
    // Sample centers are aligned, so halving the size averages pairs of pixels.
    let pos = ((2 * i + 1) * src_len * 128 / dst_len).saturating_sub(128);
    let index = (pos >> 8).min(src_len - 1);
    (index, (index + 1).min(src_len - 1), (pos & 255) as u32)
}

/// Scales 8-bit planes with bilinear filtering, reusing its buffers between frames.
#[derive(Default)]
pub(super) struct PlaneScaler {
    columns: Vec<(usize, usize, u32)>,
    /// Two source rows scaled to the output width, and which source rows they are.
    rows: [Vec<u16>; 2],
    cached: [Option<usize>; 2],
}

impl PlaneScaler {
    /// Scales `src` into a `(x, y, width, height)` rectangle of `dst`.
    fn scale(
        &mut self,
        src: &[u8],
        (src_width, src_height): (usize, usize),
        dst: &mut [u8],
        dst_stride: usize,
        (x, y, width, height): (usize, usize, usize, usize),
    ) {
        let out_rows = dst
            .chunks_exact_mut(dst_stride)
            .skip(y)
            .take(height)
            .map(|row| &mut row[x..x + width]);

        // Exactly half the size (4K to 1080p): average each 2x2 block.
        if (src_width, src_height) == (width * 2, height * 2) {
            for (out, pair) in out_rows.zip(src.chunks_exact(src_width * 2)) {
                let (top, bottom) = pair.split_at(src_width);
                let (top, _) = top.as_chunks::<2>();
                let (bottom, _) = bottom.as_chunks::<2>();
                for (out, (a, b)) in out.iter_mut().zip(top.iter().zip(bottom)) {
                    let sum = u16::from(a[0]) + u16::from(a[1]) + u16::from(b[0]) + u16::from(b[1]);
                    *out = ((sum + 2) >> 2) as u8;
                }
            }
            return;
        }

        self.columns.clear();
        self.columns
            .extend((0..width).map(|col| sample_position(col, src_width, width)));
        self.cached = [None; 2];
        for (row, out) in out_rows.enumerate() {
            let (top, bottom, weight) = sample_position(row, src_height, height);
            if self.cached[1] == Some(top) {
                self.rows.swap(0, 1);
                self.cached.swap(0, 1);
            }
            for (slot, source) in [top, bottom].into_iter().enumerate() {
                if self.cached[slot] != Some(source) {
                    let line = &src[source * src_width..][..src_width];
                    self.rows[slot].clear();
                    self.rows[slot].extend(self.columns.iter().map(|&(left, right, weight)| {
                        (u32::from(line[left]) * (256 - weight) + u32::from(line[right]) * weight)
                            as u16
                    }));
                    self.cached[slot] = Some(source);
                }
            }
            for (out, (&upper, &lower)) in
                out.iter_mut().zip(self.rows[0].iter().zip(&self.rows[1]))
            {
                let sum = u32::from(upper) * (256 - weight) + u32::from(lower) * weight;
                *out = ((sum + (1 << 15)) >> 16) as u8;
            }
        }
    }
}

/// Fits a `YUV420P` frame into `dst_size`, keeping its aspect ratio and filling the rest with
/// black. Returns `false` if a size is not positive and even or `src` has the wrong length.
pub(super) fn fit_yuv420p(
    scaler: &mut PlaneScaler,
    src: &[u8],
    src_size: (u32, u32),
    dst: &mut Vec<u8>,
    dst_size: (u32, u32),
) -> bool {
    let valid = |(w, h): (u32, u32)| w > 0 && h > 0 && w % 2 == 0 && h % 2 == 0;
    let (Some((_, src_len)), Some((_, dst_len))) = (
        video_format_stride_and_size(SPA_VIDEO_FORMAT_I420, src_size.0, src_size.1),
        video_format_stride_and_size(SPA_VIDEO_FORMAT_I420, dst_size.0, dst_size.1),
    ) else {
        return false;
    };
    if !valid(src_size) || !valid(dst_size) || src.len() != src_len {
        return false;
    }

    let src_size = (src_size.0 as usize, src_size.1 as usize);
    let dst_size = (dst_size.0 as usize, dst_size.1 as usize);
    let (x, y, width, height) = fit_rect(src_size, dst_size);
    let luma_len = dst_size.0 * dst_size.1;
    dst.resize(dst_len, 0);
    if (width, height) != dst_size {
        dst[..luma_len].fill(16);
        dst[luma_len..].fill(128);
    }

    let (src_y, src_uv) = src.split_at(src_size.0 * src_size.1);
    let (dst_y, dst_uv) = dst.split_at_mut(luma_len);
    scaler.scale(src_y, src_size, dst_y, dst_size.0, (x, y, width, height));
    let half = (src_size.0 / 2, src_size.1 / 2);
    for (src_plane, dst_plane) in src_uv
        .chunks_exact(half.0 * half.1)
        .zip(dst_uv.chunks_exact_mut(luma_len / 4))
    {
        scaler.scale(
            src_plane,
            half,
            dst_plane,
            dst_size.0 / 2,
            (x / 2, y / 2, width / 2, height / 2),
        );
    }
    true
}

#[derive(Clone, Copy)]
struct PwStreamFrameSpec {
    format: u32,
    width: u32,
    height: u32,
}

struct ThreadLoopLockGuard<'a> {
    api: &'a PipeWireApi,
    thread_loop: *mut PwThreadLoop,
}

impl<'a> ThreadLoopLockGuard<'a> {
    fn lock(api: &'a PipeWireApi, thread_loop: *mut PwThreadLoop) -> Self {
        // SAFETY: `thread_loop` is a live `PwThreadLoop` owned by `PipeWireCameraSink`.
        unsafe {
            (api.pw_thread_loop_lock)(thread_loop);
        }
        Self { api, thread_loop }
    }
}

impl Drop for ThreadLoopLockGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: Matches the `pw_thread_loop_lock` call in `ThreadLoopLockGuard::lock`.
        unsafe {
            (self.api.pw_thread_loop_unlock)(self.thread_loop);
        }
    }
}

/// Converts `frame` (YUV420P) into `format` inside `pw_buf` if pointers and buffer capacity
/// are valid, marking empty/mismatched buffers with `SPA_CHUNK_FLAG_EMPTY`, then queues `pw_buf`.
///
/// # Safety
/// Must be called while holding the PipeWire thread loop lock (or inside a thread-loop
/// callback). `stream` and `pw_buf` must be valid non-null pointers from PipeWire.
unsafe fn fill_and_queue_pw_buffer(
    api: &PipeWireApi,
    stream: *mut PwStream,
    pw_buf: *mut PwBuffer,
    frame: &[u8],
    spec: PwStreamFrameSpec,
) {
    // SAFETY: `pw_buf` is a non-null buffer returned by `pw_stream_dequeue_buffer`.
    let spa_buf = unsafe { (*pw_buf).buffer };
    if !spa_buf.is_null() {
        // SAFETY: `spa_buf` points to a valid `SpaBuffer` owned by `pw_buf` until queued.
        let (n_datas, datas_ptr) = unsafe { ((*spa_buf).n_datas, (*spa_buf).datas) };
        if n_datas > 0 && !datas_ptr.is_null() {
            // SAFETY: `n_datas >= 1` guarantees `datas_ptr[0]` is a valid `SpaData`.
            let d0 = unsafe { &mut *datas_ptr };
            let dst_ptr = d0.data.cast::<u8>();
            let maxsize = d0.maxsize as usize;
            let chunk_ptr = d0.chunk;

            if !dst_ptr.is_null() && !chunk_ptr.is_null() {
                let mut written = None;
                if let Some((stride, req_size)) =
                    video_format_stride_and_size(spec.format, spec.width, spec.height)
                    && maxsize >= req_size
                {
                    // SAFETY: `dst_ptr` points to a mapped PipeWire buffer of at least `maxsize`
                    // bytes (`>= req_size`) and does not overlap with Rust-owned `frame`.
                    let dst_slice = unsafe { std::slice::from_raw_parts_mut(dst_ptr, maxsize) };
                    let converted = match spec.format {
                        SPA_VIDEO_FORMAT_YUY2 => convert_yuv420p_to_yuy2(
                            frame,
                            dst_slice,
                            spec.width as usize,
                            spec.height as usize,
                        ),
                        SPA_VIDEO_FORMAT_RGBA => convert_yuv420p_to_rgba(
                            frame,
                            dst_slice,
                            spec.width as usize,
                            spec.height as usize,
                        ),
                        SPA_VIDEO_FORMAT_I420 => {
                            if frame.len() == req_size {
                                dst_slice[..req_size].copy_from_slice(frame);
                                Some(req_size)
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    if let Some(len) = converted {
                        written = Some((len as u32, i32::try_from(stride).unwrap_or(i32::MAX)));
                    }
                }

                if let Some((size, stride)) = written {
                    // SAFETY: `chunk_ptr` is non-null and points to `pw_buf`'s `SpaChunk`.
                    unsafe {
                        (*chunk_ptr).offset = 0;
                        (*chunk_ptr).size = size;
                        (*chunk_ptr).stride = stride;
                        (*chunk_ptr).flags = 0;
                    }
                } else {
                    // SAFETY: `chunk_ptr` is non-null; mark chunk empty rather than overflowing.
                    unsafe {
                        (*chunk_ptr).offset = 0;
                        (*chunk_ptr).size = 0;
                        (*chunk_ptr).stride = 0;
                        (*chunk_ptr).flags = SPA_CHUNK_FLAG_EMPTY;
                    }
                }
            }
        }
    }

    // SAFETY: `stream` is valid and `pw_buf` was dequeued from it and must be queued back.
    unsafe {
        (api.pw_stream_queue_buffer)(stream, pw_buf);
    }
}

unsafe extern "C" fn on_state_changed(
    data: *mut c_void,
    _old: i32,
    state: i32,
    error: *const c_char,
) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` is the boxed `SharedState` pointer which outlives `pw_stream_destroy`
    // and `pw_thread_loop_stop`.
    let shared = unsafe { &*data.cast::<SharedState>() };
    shared.state.store(state, Ordering::Release);

    if state == PW_STREAM_STATE_ERROR {
        let msg = if error.is_null() {
            "unknown PipeWire stream error".to_owned()
        } else {
            // SAFETY: `error` was checked non-null and points to PipeWire's error C string.
            unsafe { CStr::from_ptr(error) }
                .to_string_lossy()
                .into_owned()
        };
        warn!(error = %msg, "PipeWire virtual camera stream entered ERROR state");
    } else {
        debug!(state, "PipeWire virtual camera stream state changed");
    }

    if state == PW_STREAM_STATE_STREAMING {
        let stream = shared.stream.load(Ordering::Acquire);
        if !stream.is_null() {
            // A size change can pause the stream. Send the frame that arrived in the meantime, as
            // the next one may take a while.
            // SAFETY: `stream` is live and this callback runs inside PipeWire's thread loop.
            unsafe { shared.trigger_process(stream) };
        }
    }
}

unsafe extern "C" fn on_param_changed(data: *mut c_void, id: u32, param: *const SpaPod) {
    if data.is_null() || param.is_null() || id != SPA_PARAM_FORMAT {
        return;
    }
    // SAFETY: `data` is the boxed `SharedState` pointer kept alive until after loop stop.
    let shared = unsafe { &*data.cast::<SharedState>() };
    let stream = shared.stream.load(Ordering::Acquire);
    if stream.is_null() {
        return;
    }

    // SAFETY: `param` is non-null when `id == SPA_PARAM_FORMAT`, starting with an 8-byte `SpaPod`.
    let pod_size = unsafe { (*param).size } as usize;
    if (8..=64 * 1024).contains(&pod_size) {
        let total_len = 8usize.saturating_add(pod_size);
        // SAFETY: PipeWire guarantees `param` points to `8 + pod.size` readable bytes.
        let pod_bytes = unsafe { std::slice::from_raw_parts(param.cast::<u8>(), total_len) };
        let (fmt_opt, size_opt) = parse_video_format_and_size_from_pod(pod_bytes);
        if let Some((width, height)) = size_opt {
            shared.negotiated_width.store(width, Ordering::Release);
            shared.negotiated_height.store(height, Ordering::Release);
            debug!(width, height, "Negotiated PipeWire virtual camera size");
        }
        if let Some(fmt) = fmt_opt
            && SUPPORTED_VIDEO_FORMATS.contains(&fmt)
        {
            shared.negotiated_format.store(fmt, Ordering::Release);
            debug!(format = fmt, "Negotiated PipeWire virtual camera format");
        }
    }

    let width = shared.negotiated_width.load(Ordering::Acquire);
    let height = shared.negotiated_height.load(Ordering::Acquire);
    if width == 0 || height == 0 {
        return;
    }

    let negotiated_format = shared.negotiated_format.load(Ordering::Acquire);
    let buffers_pod = build_video_buffers_pod_for_format(negotiated_format, width, height);
    let mut param_ptr: *const SpaPod = buffers_pod.as_pod_ptr();
    // SAFETY: `stream` is valid, callback runs inside PipeWire's thread loop with its lock held,
    // and `param_ptr` points to an 8-byte aligned `ParamBuffers` SPA pod alive for this call.
    let rc = unsafe { (shared.api.pw_stream_update_params)(stream, &raw mut param_ptr, 1) };
    if rc < 0 {
        warn!(
            rc,
            negotiated_format, width, height, "pw_stream_update_params(SPA_PARAM_Buffers) failed"
        );
    }
}

unsafe extern "C" fn on_process(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` is the boxed `SharedState` pointer kept alive until after loop stop.
    let shared = unsafe { &*data.cast::<SharedState>() };
    let stream = shared.stream.load(Ordering::Acquire);
    if stream.is_null() {
        return;
    }

    // SAFETY: `stream` is non-null and callback executes on the PipeWire thread loop.
    let pw_buf = unsafe { (shared.api.pw_stream_dequeue_buffer)(stream) };
    if pw_buf.is_null() {
        return;
    }

    let spec = PwStreamFrameSpec {
        format: shared.negotiated_format.load(Ordering::Acquire),
        width: shared.negotiated_width.load(Ordering::Acquire),
        height: shared.negotiated_height.load(Ordering::Acquire),
    };
    let mut latest = shared
        .latest_frame
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let LatestFrame {
        width,
        height,
        data,
        fitted,
        scaler,
    } = &mut *latest;
    let frame: &[u8] = if (*width, *height) == (spec.width, spec.height) {
        data
    } else if fit_yuv420p(
        scaler,
        data,
        (*width, *height),
        fitted,
        (spec.width, spec.height),
    ) {
        fitted
    } else {
        &[]
    };

    // SAFETY: `stream` and `pw_buf` are valid and we are inside PipeWire's process callback.
    unsafe {
        fill_and_queue_pw_buffer(&shared.api, stream, pw_buf, frame, spec);
    }
}

/// Native PipeWire `Video/Source` virtual camera sink loaded dynamically at runtime.
pub struct PipeWireCameraSink {
    thread_loop: Option<NonNull<PwThreadLoop>>,
    shared_ptr: *mut SharedState,
    configured_width: u32,
    configured_height: u32,
    enum_format_pods: [SpaPodBuilder; MAX_ENUM_FORMATS],
    /// Size last negotiated with an app. It outlives the stream, because apps such as OBS accept
    /// only this size when they reconnect.
    receiver_size: (u32, u32),
    standby_scratch: Vec<u8>,
    /// Earliest time and next delay for reopening a failed stream; `None` while it works.
    reopen: Option<(Instant, Duration)>,
}

// SAFETY: `PipeWireCameraSink` has exclusive ownership of `thread_loop` and the owner-side
// lifecycle of `shared_ptr`. PipeWire's background thread only accesses `Sync` fields inside
// `SharedState` and is joined via `pw_thread_loop_stop` before `shared_ptr` is freed.
unsafe impl Send for PipeWireCameraSink {}

impl PipeWireCameraSink {
    /// Creates an unopened PipeWire virtual camera sink.
    #[must_use]
    pub fn new() -> Self {
        Self {
            thread_loop: None,
            shared_ptr: ptr::null_mut(),
            configured_width: 0,
            configured_height: 0,
            enum_format_pods: std::array::from_fn(|_| SpaPodBuilder::with_capacity_words(24)),
            receiver_size: (DEFAULT_WIDTH, DEFAULT_HEIGHT),
            standby_scratch: Vec::new(),
            reopen: None,
        }
    }

    /// Builds the `EnumFormat` pods for `video`-sized frames: every pixel format at the size of the
    /// video first, then at the other offered sizes. Returns the pods and how many are valid.
    fn build_enum_format_ptrs(
        &mut self,
        video: (u32, u32),
        in_use: (u32, u32),
    ) -> ([*const SpaPod; MAX_ENUM_FORMATS], u32) {
        let mut ptrs = [ptr::null(); MAX_ENUM_FORMATS];
        let (sizes, size_count) = offered_sizes(video, in_use);
        let formats = sizes[..size_count]
            .iter()
            .flat_map(|&size| SUPPORTED_VIDEO_FORMATS.map(|format| (format, size)));
        let mut count = 0;
        for ((pod_builder, slot), (format, (width, height))) in self
            .enum_format_pods
            .iter_mut()
            .zip(ptrs.iter_mut())
            .zip(formats)
        {
            build_video_enum_format_pod_for_format_into(
                pod_builder,
                format,
                width,
                height,
                DEFAULT_FPS,
            );
            *slot = pod_builder.as_pod_ptr();
            count += 1;
        }
        (ptrs, count)
    }

    /// Reopens the stream after PipeWire reported an error, waiting longer after each attempt.
    /// Apps see the camera disappear and come back, and most of them reconnect by themselves.
    fn reopen_if_failed(&mut self) -> Result<(), VcamError> {
        // SAFETY: `shared_ptr` is valid while it is non-null; it is freed only in `close_stream`.
        let state = (!self.shared_ptr.is_null())
            .then(|| unsafe { (*self.shared_ptr).state.load(Ordering::Acquire) });
        match state {
            Some(PW_STREAM_STATE_STREAMING) => {
                self.reopen = None;
                return Ok(());
            }
            Some(PW_STREAM_STATE_ERROR) => {}
            None if self.reopen.is_some() => {}
            _ => return Ok(()),
        }

        let now = Instant::now();
        let delay = match self.reopen {
            Some((at, _)) if now < at => {
                return Err(VcamError::DeviceOpen {
                    path: PathBuf::from(PIPEWIRE_DEVICE_PATH),
                    details: "PipeWire virtual camera stream failed; waiting to reopen it"
                        .to_owned(),
                });
            }
            Some((_, delay)) => delay,
            None => REOPEN_DELAY_MIN,
        };
        self.reopen = Some((now + delay, (delay * 2).min(REOPEN_DELAY_MAX)));
        info!("Reopening the PipeWire virtual camera after a stream error");
        self.close_stream();
        self.open()
    }

    fn write_frame_validated(
        &mut self,
        width: u32,
        height: u32,
        data: &[u8],
    ) -> Result<(), VcamError> {
        let dev_path = Path::new(PIPEWIRE_DEVICE_PATH);
        if width == 0 || height == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) {
            return Err(VcamError::FormatError {
                path: dev_path.to_path_buf(),
                width,
                height,
                details: "YUV420P dimensions must be positive and multiples of 2".to_owned(),
            });
        }

        let Some(expected_len) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(3))
            .map(|total| total / 2)
        else {
            return Err(VcamError::FormatError {
                path: dev_path.to_path_buf(),
                width,
                height,
                details: "frame dimensions overflow buffer size".to_owned(),
            });
        };

        if data.len() != expected_len {
            return Err(VcamError::WriteError {
                path: dev_path.to_path_buf(),
                bytes: data.len(),
                details: format!(
                    "invalid YUV420P frame buffer size: expected {expected_len} bytes for {width}x{height}, got {}",
                    data.len()
                ),
            });
        }

        self.reopen_if_failed()?;
        let Some(tl) = self.thread_loop else {
            return Err(VcamError::NotOpen);
        };
        if self.shared_ptr.is_null() {
            return Err(VcamError::NotOpen);
        }

        // SAFETY: `self.shared_ptr` is non-null while `self.thread_loop` is open and is only
        // freed inside `close_stream()` after `pw_thread_loop_stop`.
        let shared = unsafe { &*self.shared_ptr };

        // Lock `latest_frame` strictly outside `pw_thread_loop_lock` to avoid lock-order
        // inversion with `on_process` (which runs under PipeWire's thread loop lock).
        {
            let mut latest = shared
                .latest_frame
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            latest.width = width;
            latest.height = height;
            latest.data.clear();
            latest.data.extend_from_slice(data);
        }

        let dims_changed = self.configured_width != width || self.configured_height != height;
        let state = shared.state.load(Ordering::Acquire);

        if !dims_changed && state != PW_STREAM_STATE_STREAMING {
            return Ok(());
        }

        let _lock = ThreadLoopLockGuard::lock(&shared.api, tl.as_ptr());
        let stream = shared.stream.load(Ordering::Acquire);
        if stream.is_null() {
            return Err(VcamError::NotOpen);
        }

        if dims_changed {
            let (mut param_ptrs, param_count) =
                self.build_enum_format_ptrs((width, height), shared.negotiated_size());
            // SAFETY: `stream` is valid, loop lock is held by `_lock`, and `param_ptrs` point to
            // 8-byte aligned `EnumFormat` SPA pods alive for the duration of this call.
            let rc = unsafe {
                (shared.api.pw_stream_update_params)(stream, param_ptrs.as_mut_ptr(), param_count)
            };
            if rc < 0 {
                return Err(VcamError::FormatError {
                    path: dev_path.to_path_buf(),
                    width,
                    height,
                    details: format!("pw_stream_update_params failed with code {rc}"),
                });
            }
            self.configured_width = width;
            self.configured_height = height;
        }

        // If a size change pauses the stream, `on_state_changed` sends the frame afterwards.
        if shared.state.load(Ordering::Acquire) == PW_STREAM_STATE_STREAMING {
            // SAFETY: `stream` is valid and loop lock is held; trigger graph processing so
            // `on_process` dequeues and queues the latest frame cleanly without double-dequeueing.
            unsafe { shared.trigger_process(stream) };
        }

        Ok(())
    }

    /// Destroys the stream and joins its thread, if open.
    fn close_stream(&mut self) {
        let Some(thread_loop) = self.thread_loop.take() else {
            self.shared_ptr = ptr::null_mut();
            self.configured_width = 0;
            self.configured_height = 0;
            return;
        };

        let shared_ptr = self.shared_ptr;
        self.shared_ptr = ptr::null_mut();
        self.configured_width = 0;
        self.configured_height = 0;

        if shared_ptr.is_null() {
            return;
        }

        // SAFETY: `shared_ptr` remains valid until after `pw_stream_destroy` and
        // `pw_thread_loop_stop` complete below.
        let api = unsafe { Arc::clone(&(*shared_ptr).api) };

        {
            let _lock = ThreadLoopLockGuard::lock(&api, thread_loop.as_ptr());
            // SAFETY: `shared_ptr` is valid and loop lock is held.
            let stream = unsafe { (*shared_ptr).stream.swap(ptr::null_mut(), Ordering::AcqRel) };
            if !stream.is_null() {
                // SAFETY: `stream` is valid and loop lock is held while disconnecting and destroying.
                unsafe {
                    (api.pw_stream_disconnect)(stream);
                    (api.pw_stream_destroy)(stream);
                }
            }
        }

        // SAFETY: Thread loop lock has been released; `pw_thread_loop_stop` joins the thread
        // so no PipeWire callbacks can reference `shared_ptr` afterwards.
        unsafe {
            (api.pw_thread_loop_stop)(thread_loop.as_ptr());
            (api.pw_thread_loop_destroy)(thread_loop.as_ptr());
            self.receiver_size = Box::from_raw(shared_ptr).negotiated_size();
        }

        info!(
            device = PIPEWIRE_DEVICE_PATH,
            "PipeWire virtual camera sink closed"
        );
    }

    fn build_stream_properties(api: &PipeWireApi) -> Result<*mut PwProperties, VcamError> {
        let dev_path = PathBuf::from(PIPEWIRE_DEVICE_PATH);
        // SAFETY: Passing `ptr::null()` invokes `pw_properties_new` with no trailing varargs.
        let props = unsafe { (api.pw_properties_new)(ptr::null()) };
        if props.is_null() {
            return Err(VcamError::DeviceOpen {
                path: dev_path,
                details: "pw_properties_new returned null".to_owned(),
            });
        }

        let entries: [(&CStr, &CStr); 7] = [
            (c"media.type", c"Video"),
            (c"media.category", c"Source"),
            (c"media.role", c"Camera"),
            (c"media.class", c"Video/Source"),
            (c"node.name", c"camcraft_virtual_camera"),
            (c"node.nick", c"CamCraft Virtual Camera"),
            (c"node.description", c"CamCraft Virtual Camera"),
        ];

        for (key, val) in entries {
            // SAFETY: `props` is a valid `PwProperties`, and `key`/`val` are static C strings.
            let rc = unsafe { (api.pw_properties_set)(props, key.as_ptr(), val.as_ptr()) };
            if rc < 0 {
                // SAFETY: `props` has not yet been transferred to `pw_stream_new_simple`.
                unsafe {
                    (api.pw_properties_free)(props);
                }
                return Err(VcamError::DeviceOpen {
                    path: dev_path,
                    details: format!(
                        "pw_properties_set('{}') failed with code {rc}",
                        key.to_string_lossy()
                    ),
                });
            }
        }

        Ok(props)
    }

    fn stream_error_details(api: &PipeWireApi, stream: *mut PwStream) -> String {
        let mut err_ptr: *const c_char = ptr::null();
        // SAFETY: `stream` is valid and `err_ptr` is a valid stack pointer.
        let state = unsafe { (api.pw_stream_get_state)(stream, &raw mut err_ptr) };
        if !err_ptr.is_null() {
            // SAFETY: `err_ptr` was populated by `pw_stream_get_state` and is NUL-terminated.
            let msg = unsafe { CStr::from_ptr(err_ptr) }.to_string_lossy();
            format!("PipeWire stream error (state {state}): {msg}")
        } else {
            format!("PipeWire daemon unreachable or stream entered error state ({state})")
        }
    }
}

impl Default for PipeWireCameraSink {
    fn default() -> Self {
        Self::new()
    }
}

impl VirtualCameraSink for PipeWireCameraSink {
    fn open(&mut self) -> Result<(), VcamError> {
        if self.is_open() {
            return Ok(());
        }

        let dev_path = PathBuf::from(PIPEWIRE_DEVICE_PATH);
        let api = PipeWireApi::get()?;

        // SAFETY: `c"camcraft-pw"` is a static C string and `props` may be null.
        let raw_loop = unsafe { (api.pw_thread_loop_new)(c"camcraft-pw".as_ptr(), ptr::null()) };
        let Some(thread_loop) = NonNull::new(raw_loop) else {
            return Err(VcamError::DeviceOpen {
                path: dev_path,
                details: "pw_thread_loop_new returned null".to_owned(),
            });
        };

        // SAFETY: `thread_loop` is a valid newly created `PwThreadLoop`.
        let pw_loop = unsafe { (api.pw_thread_loop_get_loop)(thread_loop.as_ptr()) };
        if pw_loop.is_null() {
            // SAFETY: Loop was not started; destroy it cleanly before returning.
            unsafe {
                (api.pw_thread_loop_destroy)(thread_loop.as_ptr());
            }
            return Err(VcamError::DeviceOpen {
                path: dev_path,
                details: "pw_thread_loop_get_loop returned null".to_owned(),
            });
        }

        let props = match Self::build_stream_properties(&api) {
            Ok(p) => p,
            Err(err) => {
                // SAFETY: `thread_loop` has not been started and owns no stream yet.
                unsafe {
                    (api.pw_thread_loop_destroy)(thread_loop.as_ptr());
                }
                return Err(err);
            }
        };

        let mut initial_standby = Vec::new();
        fill_standby_frame(
            &mut initial_standby,
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            StandbyKind::Standby,
        );

        let shared_ptr = Box::into_raw(Box::new(SharedState {
            api: Arc::clone(&api),
            stream: AtomicPtr::new(ptr::null_mut()),
            state: AtomicI32::new(PW_STREAM_STATE_UNCONNECTED),
            negotiated_width: AtomicU32::new(self.receiver_size.0),
            negotiated_height: AtomicU32::new(self.receiver_size.1),
            negotiated_format: AtomicU32::new(SPA_VIDEO_FORMAT_YUY2),
            latest_frame: Mutex::new(LatestFrame {
                width: DEFAULT_WIDTH,
                height: DEFAULT_HEIGHT,
                data: initial_standby,
                fitted: Vec::new(),
                scaler: PlaneScaler::default(),
            }),
        }));

        // SAFETY: `pw_loop` is valid, `props` ownership transfers to `pw_stream_new_simple`
        // (freed by PipeWire even on failure), `STREAM_EVENTS` is `'static`, and `shared_ptr`
        // remains alive until after `pw_stream_destroy` and `pw_thread_loop_stop`.
        let stream = unsafe {
            (api.pw_stream_new_simple)(
                pw_loop,
                c"CamCraft Virtual Camera".as_ptr(),
                props,
                &raw const STREAM_EVENTS,
                shared_ptr.cast::<c_void>(),
            )
        };

        if stream.is_null() {
            // SAFETY: `pw_stream_new_simple` failed before spawning callbacks and already freed `props`.
            unsafe {
                (api.pw_thread_loop_destroy)(thread_loop.as_ptr());
                drop(Box::from_raw(shared_ptr));
            }
            return Err(VcamError::DeviceOpen {
                path: dev_path,
                details: "pw_stream_new_simple failed".to_owned(),
            });
        }

        // SAFETY: `shared_ptr` was just allocated and is exclusively owned here before loop start.
        unsafe {
            (*shared_ptr).stream.store(stream, Ordering::Release);
        }

        let (mut param_ptrs, param_count) =
            self.build_enum_format_ptrs((DEFAULT_WIDTH, DEFAULT_HEIGHT), self.receiver_size);

        // SAFETY: `stream` is valid, thread loop is not yet running, and `param_ptrs` point to
        // 8-byte aligned `EnumFormat` SPA pods alive for the duration of `pw_stream_connect`.
        let connect_rc = unsafe {
            (api.pw_stream_connect)(
                stream,
                PW_DIRECTION_OUTPUT,
                PW_ID_ANY,
                PW_STREAM_FLAG_DRIVER | PW_STREAM_FLAG_MAP_BUFFERS,
                param_ptrs.as_mut_ptr(),
                param_count,
            )
        };

        if connect_rc < 0 {
            // SAFETY: Loop has not started yet, so we destroy stream, then loop, then `SharedState`.
            unsafe {
                (*shared_ptr)
                    .stream
                    .store(ptr::null_mut(), Ordering::Release);
                (api.pw_stream_destroy)(stream);
                (api.pw_thread_loop_destroy)(thread_loop.as_ptr());
                drop(Box::from_raw(shared_ptr));
            }
            return Err(VcamError::DeviceOpen {
                path: dev_path,
                details: format!("pw_stream_connect failed with code {connect_rc}"),
            });
        }

        // SAFETY: `thread_loop` is valid and configured with the connected stream.
        let start_rc = unsafe { (api.pw_thread_loop_start)(thread_loop.as_ptr()) };
        if start_rc < 0 {
            // SAFETY: `pw_thread_loop_start` failed so no background thread is running.
            unsafe {
                (*shared_ptr)
                    .stream
                    .store(ptr::null_mut(), Ordering::Release);
                (api.pw_stream_disconnect)(stream);
                (api.pw_stream_destroy)(stream);
                (api.pw_thread_loop_destroy)(thread_loop.as_ptr());
                drop(Box::from_raw(shared_ptr));
            }
            return Err(VcamError::DeviceOpen {
                path: dev_path,
                details: format!("pw_thread_loop_start failed with code {start_rc}"),
            });
        }

        self.thread_loop = Some(thread_loop);
        self.shared_ptr = shared_ptr;
        self.configured_width = DEFAULT_WIDTH;
        self.configured_height = DEFAULT_HEIGHT;

        for _ in 0..CONNECT_POLL_STEPS {
            // SAFETY: `self.shared_ptr` is alive while `self.thread_loop` is running.
            let state = unsafe { (*shared_ptr).state.load(Ordering::Acquire) };
            match state {
                PW_STREAM_STATE_ERROR => {
                    let details = {
                        let _lock = ThreadLoopLockGuard::lock(&api, thread_loop.as_ptr());
                        Self::stream_error_details(&api, stream)
                    };
                    self.close_stream();
                    return Err(VcamError::DeviceOpen {
                        path: dev_path,
                        details,
                    });
                }
                PW_STREAM_STATE_PAUSED | PW_STREAM_STATE_STREAMING => {
                    info!(
                        device = PIPEWIRE_DEVICE_PATH,
                        state, "PipeWire virtual camera stream opened"
                    );
                    return Ok(());
                }
                _ => std::thread::sleep(Duration::from_millis(CONNECT_POLL_STEP_MS)),
            }
        }

        // Verify final stream state directly under lock in case `state_changed` raced or erred.
        let final_state = {
            let _lock = ThreadLoopLockGuard::lock(&api, thread_loop.as_ptr());
            // SAFETY: `stream` is live under `ThreadLoopLockGuard`.
            let st = unsafe { (api.pw_stream_get_state)(stream, ptr::null_mut()) };
            if st == PW_STREAM_STATE_ERROR {
                Err(Self::stream_error_details(&api, stream))
            } else {
                Ok(st)
            }
        };

        match final_state {
            Ok(state) => {
                info!(
                    device = PIPEWIRE_DEVICE_PATH,
                    state, "PipeWire virtual camera stream opened"
                );
                Ok(())
            }
            Err(details) => {
                self.close_stream();
                Err(VcamError::DeviceOpen {
                    path: dev_path,
                    details,
                })
            }
        }
    }

    fn write_frame(&mut self, width: u32, height: u32, data: &[u8]) -> Result<(), VcamError> {
        self.write_frame_validated(width, height, data)
    }

    fn write_standby_frame(&mut self, width: u32, height: u32) -> Result<(), VcamError> {
        let mut buf = std::mem::take(&mut self.standby_scratch);
        fill_standby_frame(&mut buf, width, height, StandbyKind::Standby);
        let res = self.write_frame_validated(width, height, &buf);
        self.standby_scratch = buf;
        res
    }

    fn write_reconnecting_frame(&mut self, width: u32, height: u32) -> Result<(), VcamError> {
        let mut buf = std::mem::take(&mut self.standby_scratch);
        fill_standby_frame(&mut buf, width, height, StandbyKind::Reconnecting);
        let res = self.write_frame_validated(width, height, &buf);
        self.standby_scratch = buf;
        res
    }

    fn current_dimensions(&self) -> Option<(u32, u32)> {
        if self.is_open() && self.configured_width > 0 && self.configured_height > 0 {
            Some((self.configured_width, self.configured_height))
        } else {
            None
        }
    }

    fn close(&mut self) -> Result<(), VcamError> {
        self.reopen = None;
        self.close_stream();
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.thread_loop.is_some() && !self.shared_ptr.is_null()
    }

    fn device_path(&self) -> &Path {
        Path::new(PIPEWIRE_DEVICE_PATH)
    }
}

impl Drop for PipeWireCameraSink {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

impl VideoOutputSink for PipeWireCameraSink {
    fn write_frame(&mut self, width: u32, height: u32, data: &[u8]) -> Result<(), CoreError> {
        VirtualCameraSink::write_frame(self, width, height, data).map_err(CoreError::Vcam)
    }
}

#[cfg(test)]
mod tests {
    use std::mem::{offset_of, size_of};

    use super::*;

    fn read_u32_ne(bytes: &[u8], offset: usize) -> u32 {
        let arr: [u8; 4] = bytes[offset..offset + 4]
            .try_into()
            .expect("4-byte aligned u32 slice");
        u32::from_ne_bytes(arr)
    }

    fn read_i32_ne(bytes: &[u8], offset: usize) -> i32 {
        let arr: [u8; 4] = bytes[offset..offset + 4]
            .try_into()
            .expect("4-byte aligned i32 slice");
        i32::from_ne_bytes(arr)
    }

    #[test]
    fn test_abi_struct_sizes_and_offsets() {
        assert_eq!(size_of::<SpaPod>(), 8);
        assert_eq!(offset_of!(SpaPod, size), 0);
        assert_eq!(offset_of!(SpaPod, type_), 4);

        assert_eq!(size_of::<SpaChunk>(), 16);
        assert_eq!(offset_of!(SpaChunk, offset), 0);
        assert_eq!(offset_of!(SpaChunk, size), 4);
        assert_eq!(offset_of!(SpaChunk, stride), 8);
        assert_eq!(offset_of!(SpaChunk, flags), 12);

        let ptr_sz = size_of::<*mut c_void>();
        assert_eq!(offset_of!(SpaData, type_), 0);
        assert_eq!(offset_of!(SpaData, flags), 4);
        assert_eq!(offset_of!(SpaData, fd), 8);
        assert_eq!(offset_of!(SpaData, mapoffset), 16);
        assert_eq!(offset_of!(SpaData, maxsize), 20);
        assert_eq!(offset_of!(SpaData, data), 24);
        assert_eq!(offset_of!(SpaData, chunk), 24 + ptr_sz);
        assert_eq!(size_of::<SpaData>(), 24 + 2 * ptr_sz);

        assert_eq!(offset_of!(SpaBuffer, n_metas), 0);
        assert_eq!(offset_of!(SpaBuffer, n_datas), 4);
        assert_eq!(offset_of!(SpaBuffer, metas), 8);
        assert_eq!(offset_of!(SpaBuffer, datas), 8 + ptr_sz);
        assert_eq!(size_of::<SpaBuffer>(), 8 + 2 * ptr_sz);

        assert_eq!(offset_of!(PwBuffer, buffer), 0);
        assert_eq!(offset_of!(PwBuffer, user_data), ptr_sz);
        assert_eq!(offset_of!(PwBuffer, size), 2 * ptr_sz);
        assert_eq!(offset_of!(PwBuffer, requested), 2 * ptr_sz + 8);
        assert_eq!(offset_of!(PwBuffer, time), 2 * ptr_sz + 16);
        assert_eq!(size_of::<PwBuffer>(), 2 * ptr_sz + 24);

        assert_eq!(offset_of!(PwStreamEvents, version), 0);
        assert_eq!(offset_of!(PwStreamEvents, destroy), ptr_sz);
        assert_eq!(offset_of!(PwStreamEvents, state_changed), 2 * ptr_sz);
        assert_eq!(offset_of!(PwStreamEvents, control_info), 3 * ptr_sz);
        assert_eq!(offset_of!(PwStreamEvents, io_changed), 4 * ptr_sz);
        assert_eq!(offset_of!(PwStreamEvents, param_changed), 5 * ptr_sz);
        assert_eq!(offset_of!(PwStreamEvents, add_buffer), 6 * ptr_sz);
        assert_eq!(offset_of!(PwStreamEvents, remove_buffer), 7 * ptr_sz);
        assert_eq!(offset_of!(PwStreamEvents, process), 8 * ptr_sz);
        assert_eq!(offset_of!(PwStreamEvents, drained), 9 * ptr_sz);
        assert_eq!(offset_of!(PwStreamEvents, command), 10 * ptr_sz);
        assert_eq!(offset_of!(PwStreamEvents, trigger_done), 11 * ptr_sz);
        assert_eq!(size_of::<PwStreamEvents>(), 12 * ptr_sz);
    }

    #[test]
    fn test_enum_format_pod_layout_and_alignment() {
        let pod = build_video_enum_format_pod(1920, 1080, 30);
        assert_eq!((pod.as_pod_ptr() as usize) % 8, 0);
        let bytes = pod.to_bytes();
        assert_eq!(bytes.len(), 168);
        assert_eq!(bytes.len() % 8, 0);

        // Root SPA_TYPE_Object header
        assert_eq!(read_u32_ne(&bytes, 0), 160);
        assert_eq!(read_u32_ne(&bytes, 4), SPA_TYPE_OBJECT);
        assert_eq!(read_u32_ne(&bytes, 8), SPA_TYPE_OBJECT_FORMAT);
        assert_eq!(SPA_TYPE_OBJECT_FORMAT, 0x40003);
        assert_eq!(read_u32_ne(&bytes, 12), SPA_PARAM_ENUM_FORMAT);

        // Property 1: mediaType = video
        assert_eq!(read_u32_ne(&bytes, 16), SPA_FORMAT_MEDIA_TYPE);
        assert_eq!(read_u32_ne(&bytes, 24), 4);
        assert_eq!(read_u32_ne(&bytes, 28), SPA_TYPE_ID);
        assert_eq!(read_u32_ne(&bytes, 32), SPA_MEDIA_TYPE_VIDEO);

        // Property 2: mediaSubtype = raw
        assert_eq!(read_u32_ne(&bytes, 40), SPA_FORMAT_MEDIA_SUBTYPE);
        assert_eq!(read_u32_ne(&bytes, 48), 4);
        assert_eq!(read_u32_ne(&bytes, 52), SPA_TYPE_ID);
        assert_eq!(read_u32_ne(&bytes, 56), SPA_MEDIA_SUBTYPE_RAW);

        // Property 3: VIDEO_format = YUY2 (OBS-compatible default)
        assert_eq!(read_u32_ne(&bytes, 64), SPA_FORMAT_VIDEO_FORMAT);
        assert_eq!(read_u32_ne(&bytes, 72), 4);
        assert_eq!(read_u32_ne(&bytes, 76), SPA_TYPE_ID);
        assert_eq!(read_u32_ne(&bytes, 80), SPA_VIDEO_FORMAT_YUY2);

        // Property 4: VIDEO_size = Rectangle(1920, 1080)
        assert_eq!(read_u32_ne(&bytes, 88), SPA_FORMAT_VIDEO_SIZE);
        assert_eq!(read_u32_ne(&bytes, 96), 8);
        assert_eq!(read_u32_ne(&bytes, 100), SPA_TYPE_RECTANGLE);
        assert_eq!(read_u32_ne(&bytes, 104), 1920);
        assert_eq!(read_u32_ne(&bytes, 108), 1080);

        // Property 5: VIDEO_framerate = Choice(Enum, Fraction: 30/1 [default], 60/1, 30/1)
        assert_eq!(read_u32_ne(&bytes, 112), SPA_FORMAT_VIDEO_FRAMERATE);
        assert_eq!(read_u32_ne(&bytes, 120), 40);
        assert_eq!(read_u32_ne(&bytes, 124), SPA_TYPE_CHOICE);
        assert_eq!(read_u32_ne(&bytes, 128), SPA_CHOICE_ENUM);
        assert_eq!(read_u32_ne(&bytes, 132), 0);
        assert_eq!(read_u32_ne(&bytes, 136), 8);
        assert_eq!(read_u32_ne(&bytes, 140), SPA_TYPE_FRACTION);
        assert_eq!(read_u32_ne(&bytes, 144), 30);
        assert_eq!(read_u32_ne(&bytes, 148), 1);
        assert_eq!(read_u32_ne(&bytes, 152), 60);
        assert_eq!(read_u32_ne(&bytes, 156), 1);
        assert_eq!(read_u32_ne(&bytes, 160), 30);
        assert_eq!(read_u32_ne(&bytes, 164), 1);
    }

    #[test]
    fn test_buffers_pod_layout_and_alignment() {
        let pod = build_video_buffers_pod(1920, 1080);
        assert_eq!((pod.as_pod_ptr() as usize) % 8, 0);
        let bytes = pod.to_bytes();
        assert_eq!(bytes.len(), 160);
        assert_eq!(bytes.len() % 8, 0);

        // Root SPA_TYPE_Object header
        assert_eq!(read_u32_ne(&bytes, 0), 152);
        assert_eq!(read_u32_ne(&bytes, 4), SPA_TYPE_OBJECT);
        assert_eq!(read_u32_ne(&bytes, 8), SPA_TYPE_OBJECT_PARAM_BUFFERS);
        assert_eq!(SPA_TYPE_OBJECT_PARAM_BUFFERS, 0x40004);
        assert_eq!(read_u32_ne(&bytes, 12), SPA_PARAM_BUFFERS);

        // Property 1: buffers = Choice(Range, Int: 4, 2, 8)
        assert_eq!(read_u32_ne(&bytes, 16), SPA_PARAM_BUFFERS_BUFFERS);
        assert_eq!(read_u32_ne(&bytes, 24), 28);
        assert_eq!(read_u32_ne(&bytes, 28), SPA_TYPE_CHOICE);
        assert_eq!(read_u32_ne(&bytes, 32), SPA_CHOICE_RANGE);
        assert_eq!(read_u32_ne(&bytes, 40), 4);
        assert_eq!(read_u32_ne(&bytes, 44), SPA_TYPE_INT);
        assert_eq!(read_i32_ne(&bytes, 48), 4);
        assert_eq!(read_i32_ne(&bytes, 52), 2);
        assert_eq!(read_i32_ne(&bytes, 56), 8);
        assert_eq!(read_u32_ne(&bytes, 60), 0);

        // Property 2: blocks = 1
        assert_eq!(read_u32_ne(&bytes, 64), SPA_PARAM_BUFFERS_BLOCKS);
        assert_eq!(read_u32_ne(&bytes, 72), 4);
        assert_eq!(read_u32_ne(&bytes, 76), SPA_TYPE_INT);
        assert_eq!(read_i32_ne(&bytes, 80), 1);

        // Property 3: size = 1920 * 1080 * 2 (YUY2)
        assert_eq!(read_u32_ne(&bytes, 88), SPA_PARAM_BUFFERS_SIZE);
        assert_eq!(read_u32_ne(&bytes, 96), 4);
        assert_eq!(read_u32_ne(&bytes, 100), SPA_TYPE_INT);
        assert_eq!(read_i32_ne(&bytes, 104), 1920 * 1080 * 2);

        // Property 4: stride = 1920 * 2 (YUY2)
        assert_eq!(read_u32_ne(&bytes, 112), SPA_PARAM_BUFFERS_STRIDE);
        assert_eq!(read_u32_ne(&bytes, 120), 4);
        assert_eq!(read_u32_ne(&bytes, 124), SPA_TYPE_INT);
        assert_eq!(read_i32_ne(&bytes, 128), 1920 * 2);

        // Property 5: dataType = (1 << MemPtr) | (1 << MemFd)
        assert_eq!(read_u32_ne(&bytes, 136), SPA_PARAM_BUFFERS_DATA_TYPE);
        assert_eq!(read_u32_ne(&bytes, 144), 4);
        assert_eq!(read_u32_ne(&bytes, 148), SPA_TYPE_INT);
        assert_eq!(read_i32_ne(&bytes, 152), 6);

        let rgba_bytes =
            build_video_buffers_pod_for_format(SPA_VIDEO_FORMAT_RGBA, 1920, 1080).to_bytes();
        assert_eq!(read_i32_ne(&rgba_bytes, 104), 1920 * 1080 * 4);
        assert_eq!(read_i32_ne(&rgba_bytes, 128), 1920 * 4);

        let i420_bytes =
            build_video_buffers_pod_for_format(SPA_VIDEO_FORMAT_I420, 1920, 1080).to_bytes();
        assert_eq!(read_i32_ne(&i420_bytes, 104), 1920 * 1080 * 3 / 2);
        assert_eq!(read_i32_ne(&i420_bytes, 128), 1920);
    }

    #[test]
    fn test_parse_video_format_from_pod_round_trip() {
        for fmt in SUPPORTED_VIDEO_FORMATS {
            let pod = build_video_enum_format_pod_for_format(fmt, 1280, 720, 30);
            let bytes = pod.to_bytes();
            assert_eq!(parse_video_format_from_pod(&bytes), Some(fmt));
        }

        let buf_pod = build_video_buffers_pod(1280, 720);
        assert_eq!(parse_video_format_from_pod(&buf_pod.to_bytes()), None);
        assert_eq!(parse_video_format_from_pod(&[]), None);
        assert_eq!(parse_video_format_from_pod(&[0u8; 12]), None);
    }

    #[test]
    fn test_yuv420p_to_yuy2_and_rgba_conversion() {
        let w = 4;
        let h = 4;
        let mut yuv = Vec::with_capacity(w * h * 3 / 2);
        // Y plane: first row bright white (235), second row mid-high (180), bottom half black (16)
        yuv.extend_from_slice(&[235, 235, 235, 235]);
        yuv.extend_from_slice(&[180, 180, 180, 180]);
        yuv.extend_from_slice(&[16; 8]);
        // U plane (2x2): distinct values per 2x2 block
        yuv.extend_from_slice(&[128, 128, 80, 128]);
        // V plane (2x2)
        yuv.extend_from_slice(&[128, 128, 180, 128]);

        let mut yuy2 = vec![0u8; w * h * 2];
        assert_eq!(
            convert_yuv420p_to_yuy2(&yuv, &mut yuy2, w, h),
            Some(w * h * 2)
        );
        // Row 0: [235, 128, 235, 128, 235, 128, 235, 128]
        assert_eq!(&yuy2[0..8], &[235, 128, 235, 128, 235, 128, 235, 128]);
        // Row 2, first 2 pixels (Y=16, U=80, V=180)
        assert_eq!(&yuy2[16..20], &[16, 80, 16, 180]);
        // Row 2, next 2 pixels (Y=16, U=128, V=128)
        assert_eq!(&yuy2[20..24], &[16, 128, 16, 128]);

        let mut rgba = vec![0u8; w * h * 4];
        assert_eq!(
            convert_yuv420p_to_rgba(&yuv, &mut rgba, w, h),
            Some(w * h * 4)
        );
        // Row 0 pixel 0: studio white -> [255, 255, 255, 255]
        assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);
        // Row 3 pixel 2 (neutral black Y=16, U=128, V=128) -> [0, 0, 0, 255]
        assert_eq!(&rgba[(3 * w + 2) * 4..(3 * w + 3) * 4], &[0, 0, 0, 255]);

        // Reject invalid dimensions or undersized destination buffers
        assert_eq!(convert_yuv420p_to_yuy2(&yuv, &mut yuy2, 3, 4), None);
        assert_eq!(convert_yuv420p_to_yuy2(&yuv, &mut [0u8; 4], w, h), None);
        assert_eq!(convert_yuv420p_to_rgba(&yuv[..8], &mut rgba, w, h), None);
    }

    #[test]
    fn test_pipewire_sink_unopened_validation_and_close() {
        let mut sink = PipeWireCameraSink::new();
        assert!(!sink.is_open());
        assert_eq!(sink.device_path(), Path::new(PIPEWIRE_DEVICE_PATH));
        assert_eq!(sink.current_dimensions(), None);

        let bad_dims = VirtualCameraSink::write_frame(&mut sink, 0, 1080, &[]);
        assert!(matches!(bad_dims, Err(VcamError::FormatError { .. })));

        let odd_dims = VirtualCameraSink::write_frame(&mut sink, 63, 64, &[0u8; 63 * 64 * 3 / 2]);
        assert!(matches!(odd_dims, Err(VcamError::FormatError { .. })));

        let bad_size = VirtualCameraSink::write_frame(&mut sink, 64, 64, &[0u8; 100]);
        assert!(matches!(bad_size, Err(VcamError::WriteError { .. })));

        let not_open = VirtualCameraSink::write_frame(&mut sink, 64, 64, &[0u8; 64 * 64 * 3 / 2]);
        assert!(matches!(not_open, Err(VcamError::NotOpen)));

        let video_sink_not_open =
            VideoOutputSink::write_frame(&mut sink, 64, 64, &[0u8; 64 * 64 * 3 / 2]);
        assert!(matches!(
            video_sink_not_open,
            Err(CoreError::Vcam(VcamError::NotOpen))
        ));

        assert!(sink.close().is_ok());
    }

    #[test]
    fn test_pod_builder_720p60_and_capacity_reuse() {
        let mut builder = SpaPodBuilder::with_capacity_words(32);
        let initial_cap = builder.words.capacity();
        let initial_ptr = builder.as_pod_ptr();

        build_video_enum_format_pod_into(&mut builder, 1280, 720, 60);
        let bytes = builder.to_bytes();
        assert_eq!(bytes.len(), 168);
        assert_eq!(read_u32_ne(&bytes, 104), 1280);
        assert_eq!(read_u32_ne(&bytes, 108), 720);
        assert_eq!(read_u32_ne(&bytes, 144), 60);
        assert_eq!(read_u32_ne(&bytes, 152), 60);
        assert_eq!(read_u32_ne(&bytes, 160), 30);

        build_video_buffers_pod_into(&mut builder, 1280, 720);
        let buf_bytes = builder.to_bytes();
        assert_eq!(buf_bytes.len(), 160);
        assert_eq!(read_i32_ne(&buf_bytes, 104), 1280 * 720 * 2);
        assert_eq!(read_i32_ne(&buf_bytes, 128), 1280 * 2);
        assert_eq!(builder.words.capacity(), initial_cap);
        assert_eq!(builder.as_pod_ptr(), initial_ptr);
    }

    #[test]
    fn test_pipewire_sink_open_and_close_lifecycle() {
        let pw_socket_present = std::env::var_os("XDG_RUNTIME_DIR")
            .map(|dir| Path::new(&dir).join("pipewire-0").exists())
            .unwrap_or(false);

        let mut sink = PipeWireCameraSink::new();
        match sink.open() {
            Ok(()) => {
                assert!(sink.is_open());
                assert_eq!(sink.current_dimensions(), Some((1920, 1080)));
                let standby_res = sink.write_standby_frame(1280, 720);
                assert!(standby_res.is_ok(), "standby write failed: {standby_res:?}");
                assert_eq!(sink.current_dimensions(), Some((1280, 720)));
                assert!(sink.close().is_ok());
                assert!(!sink.is_open());
            }
            Err(VcamError::DeviceOpen { path, details }) => {
                assert!(
                    !pw_socket_present,
                    "PipeWire socket exists yet sink.open() failed: {details}"
                );
                assert!(
                    !details.contains("code -71") && !details.contains("pw_stream_connect failed"),
                    "unexpected PipeWire protocol error: {details}"
                );
                assert_eq!(path, Path::new(PIPEWIRE_DEVICE_PATH));
                assert!(!sink.is_open());
            }
            Err(other) => panic!("unexpected PipeWire open error: {other:?}"),
        }
    }

    #[test]
    fn test_reopen_offers_the_newly_negotiated_size() {
        const NEGOTIATED: (u32, u32) = (1280, 720);
        // Offers from an earlier call stay in unused builders, so clear them before each check.
        let clear_offers = |sink: &mut PipeWireCameraSink| {
            sink.enum_format_pods
                .iter_mut()
                .for_each(SpaPodBuilder::clear);
        };
        let offers_negotiated = |sink: &PipeWireCameraSink| {
            sink.enum_format_pods.iter().any(|pod| {
                parse_video_format_and_size_from_pod(&pod.to_bytes()).1 == Some(NEGOTIATED)
            })
        };
        let mut sink = PipeWireCameraSink::new();
        if sink.open().is_err() {
            // No PipeWire server here; the lifecycle test checks that this is the reason.
            return;
        }
        assert_ne!(sink.receiver_size, NEGOTIATED);

        {
            // SAFETY: `shared_ptr` is valid while the sink is open.
            let shared = unsafe { &*sink.shared_ptr };
            shared
                .negotiated_width
                .store(NEGOTIATED.0, Ordering::Release);
            shared
                .negotiated_height
                .store(NEGOTIATED.1, Ordering::Release);
            shared.state.store(PW_STREAM_STATE_ERROR, Ordering::Release);
        }
        clear_offers(&mut sink);
        sink.reopen_if_failed().expect("reopen");
        assert_eq!(sink.receiver_size, NEGOTIATED);
        assert!(offers_negotiated(&sink), "missing while reopening");

        clear_offers(&mut sink);
        let frame = vec![0u8; 640 * 360 * 3 / 2];
        VirtualCameraSink::write_frame(&mut sink, 640, 360, &frame).expect("write");
        assert!(offers_negotiated(&sink), "missing after a size change");
    }

    #[test]
    fn test_failed_reopen_keeps_the_receiver_size() {
        const RECEIVER: (u32, u32) = (1280, 720);
        let frame = vec![0u8; 640 * 360 * 3 / 2];
        let mut sink = PipeWireCameraSink::new();
        sink.receiver_size = RECEIVER;

        // Without a PipeWire server every attempt fails; with one, they reopen the stream.
        for _ in 0..2 {
            sink.reopen = Some((Instant::now(), Duration::ZERO));
            let reopened = VirtualCameraSink::write_frame(&mut sink, 640, 360, &frame).is_ok();
            assert_eq!(reopened, sink.is_open());
            sink.close_stream();
            assert_eq!(sink.receiver_size, RECEIVER);
        }
    }

    #[test]
    fn test_variadic_pw_properties_abi() {
        assert_eq!(size_of::<PwPropertiesNewFn>(), size_of::<*const c_void>());
        let _vararg_null_caller: unsafe fn(PwPropertiesNewFn) -> *mut PwProperties =
            |f| unsafe { f(ptr::null()) };
    }

    #[test]
    fn test_parse_video_format_and_size_plain_and_wrapped_in_choice() {
        let pod = build_video_enum_format_pod_for_format(SPA_VIDEO_FORMAT_I420, 1280, 720, 60);
        assert_eq!(
            parse_video_format_and_size_from_pod(&pod.to_bytes()),
            (Some(SPA_VIDEO_FORMAT_I420), Some((1280, 720)))
        );

        let mut wrapped = SpaPodBuilder::with_capacity_words(24);
        let obj = wrapped.start_object(SPA_TYPE_OBJECT_FORMAT, SPA_PARAM_FORMAT);
        for (key, type_, values) in [
            (
                SPA_FORMAT_VIDEO_FORMAT,
                SPA_TYPE_ID,
                &[SPA_VIDEO_FORMAT_RGBA][..],
            ),
            (SPA_FORMAT_VIDEO_SIZE, SPA_TYPE_RECTANGLE, &[1080, 1920][..]),
        ] {
            let value_size = 4 * values.len() as u32;
            for word in [
                key,
                0,
                16 + value_size,
                SPA_TYPE_CHOICE,
                0,
                0,
                value_size,
                type_,
            ] {
                wrapped.push_u32(word);
            }
            for &value in values {
                wrapped.push_u32(value);
            }
            wrapped.pad_to_8();
        }
        wrapped.finish_object(obj);
        assert_eq!(
            parse_video_format_and_size_from_pod(&wrapped.to_bytes()),
            (Some(SPA_VIDEO_FORMAT_RGBA), Some((1080, 1920)))
        );
    }

    #[test]
    fn test_offered_sizes_keep_the_size_in_use() {
        let offered = |video, in_use| {
            let (sizes, count) = offered_sizes(video, in_use);
            sizes[..count].to_vec()
        };
        let (hd, uhd, portrait) = ((1920, 1080), (3840, 2160), (1080, 1920));
        assert_eq!(offered(hd, hd), [hd]);
        assert_eq!(offered(uhd, hd), [uhd, hd]);
        assert_eq!(offered(portrait, hd), [portrait, hd]);
        assert_eq!(offered(hd, uhd), [hd, uhd]);
        assert_eq!(offered(portrait, uhd), [portrait, uhd, hd]);
        assert_eq!(offered(uhd, (0, 0)), [uhd, hd]);
    }

    #[test]
    fn test_fit_yuv420p_scales_and_adds_bars() {
        // Halving the size averages pairs of pixels and leaves no bars.
        let mut src = vec![128u8; 8 * 4 * 3 / 2];
        for (i, luma) in src[..32].iter_mut().enumerate() {
            *luma = if i % 2 == 0 { 100 } else { 200 };
        }
        let (mut scaler, mut out) = (PlaneScaler::default(), Vec::new());
        assert!(fit_yuv420p(&mut scaler, &src, (8, 4), &mut out, (4, 2)));
        assert_eq!(out, [[150u8; 8].as_slice(), &[128; 4]].concat());

        // Other scales keep a flat area flat and a ramp rising.
        let ramp: Vec<u8> = (0..64 * 36).map(|i| (i % 64 * 4) as u8).collect();
        let src = [ramp, vec![77; 64 * 36 / 2]].concat();
        assert!(fit_yuv420p(&mut scaler, &src, (64, 36), &mut out, (96, 54)));
        for row in out[..96 * 54].as_chunks::<96>().0 {
            assert!(row.is_sorted() && row[0] == 0 && row[95] == 252);
        }
        assert!(out[96 * 54..].iter().all(|&chroma| chroma == 77));

        // A portrait frame stands in the middle of a landscape one, between black bars.
        let src = [vec![200u8; 90 * 160], vec![60; 90 * 160 / 2]].concat();
        assert!(fit_yuv420p(
            &mut scaler,
            &src,
            (90, 160),
            &mut out,
            (160, 90)
        ));
        assert_eq!(out.len(), 160 * 90 * 3 / 2);
        for row in out[..160 * 90].as_chunks::<160>().0 {
            assert!(row[..54].iter().chain(&row[104..]).all(|&luma| luma == 16));
            assert!(row[54..104].iter().all(|&luma| luma == 200));
        }
        for row in out[160 * 90..].as_chunks::<80>().0 {
            assert!(
                row[..27]
                    .iter()
                    .chain(&row[52..])
                    .all(|&chroma| chroma == 128)
            );
            assert!(row[27..52].iter().all(|&chroma| chroma == 60));
        }

        // Extreme shapes stay inside the frame; bad input is refused.
        let src = vec![90u8; 4000 * 2 * 3 / 2];
        assert!(fit_yuv420p(&mut scaler, &src, (4000, 2), &mut out, (2, 2)));
        assert!(!fit_yuv420p(
            &mut scaler,
            &src,
            (4000, 4),
            &mut out,
            (64, 64)
        ));
        assert!(!fit_yuv420p(
            &mut scaler,
            &src,
            (4000, 2),
            &mut out,
            (63, 64)
        ));
        assert!(!fit_yuv420p(&mut scaler, &[], (0, 0), &mut out, (64, 64)));
    }
}
