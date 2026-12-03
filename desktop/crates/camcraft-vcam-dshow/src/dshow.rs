//! Windows DirectShow source filter (`IBaseFilter` + `IPin` + `IAMStreamConfig` +
//! `IKsPropertySet`) reading frames from `Local\CamCraftVirtualCameraVideo`.

#![allow(
    non_snake_case,
    non_camel_case_types,
    clippy::missing_safety_doc,
    clippy::upper_case_acronyms
)]

use core::ffi::c_void;
use std::cell::UnsafeCell;
use std::mem::offset_of;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_OUTOFMEMORY,
    E_POINTER, FALSE, HANDLE, HINSTANCE, MAX_PATH, S_FALSE, S_OK, TRUE,
};
use windows_sys::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemAlloc, CoTaskMemFree, CoUninitialize,
};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows_sys::Win32::System::Memory::{
    FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CLASSES_ROOT, REG_SZ, RegCloseKey, RegCreateKeyW, RegDeleteTreeW, RegSetValueExW,
};

use crate::shm::{
    CAMCRAFT_SHM_NAME, CAMCRAFT_VCAM_CLSID_STR, CAMCRAFT_VCAM_FRIENDLY_NAME, CamCraftShmHeader,
    MAX_SLOT_BYTES, SHM_MAGIC, SHM_VERSION, STATE_INACTIVE, TOTAL_SHM_BYTES,
    generate_dshow_standby_i420, i420_to_i420_scaled, i420_to_nv12, i420_to_yuy2, slot_offset,
};

type HRESULT = i32;
type BOOL = i32;
type ULONG = u32;
type DWORD = u32;
type LONG = i32;
type LONGLONG = i64;

const DLL_PROCESS_ATTACH: u32 = 1;
const VFW_E_NOT_CONNECTED: HRESULT = -2147220983_i32; // 0x80040209
const VFW_E_TYPE_NOT_ACCEPTED: HRESULT = -2147220950_i32; // 0x8004022A
const VFW_E_NOT_FOUND: HRESULT = -2147220970_i32; // 0x80040216
const VFW_E_ALREADY_CONNECTED: HRESULT = -2147220988_i32; // 0x80040204
const E_PROP_SET_UNSUPPORTED: HRESULT = -2147023726_i32; // 0x80070492
const RPC_E_CHANGED_MODE: HRESULT = -2147417850_i32; // 0x80010106
const AM_FILTER_MISC_FLAGS_IS_SOURCE: ULONG = 1;
const MERIT_DO_NOT_USE: DWORD = 0x0020_0000;
const KSPROPERTY_SUPPORT_GET: DWORD = 1;
const BI_NV12: u32 = u32::from_le_bytes(*b"NV12");
const BI_I420: u32 = u32::from_le_bytes(*b"I420");
const BI_YUY2: u32 = u32::from_le_bytes(*b"YUY2");

static MODULE_HINSTANCE: AtomicIsize = AtomicIsize::new(0);
static OBJECT_COUNT: AtomicUsize = AtomicUsize::new(0);
static LOCK_COUNT: AtomicUsize = AtomicUsize::new(0);

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl GUID {
    const fn from_parts(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Self {
        Self {
            data1: d1,
            data2: d2,
            data3: d3,
            data4: d4,
        }
    }
}

static CLSID_CAMCRAFT_VCAM: GUID = GUID::from_parts(
    0x7C4A_2F91,
    0x8E3B,
    0x4D15,
    [0x9A, 0x62, 0x3F, 0x81, 0xE5, 0xC0, 0x4B, 0x2D],
);

static IID_IUNKNOWN: GUID = GUID::from_parts(0x0000_0000, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
static IID_ICLASS_FACTORY: GUID =
    GUID::from_parts(0x0000_0001, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
static IID_IPERSIST: GUID = GUID::from_parts(0x0000_010C, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
static IID_IMEDIA_FILTER: GUID = GUID::from_parts(
    0x56A8_6899,
    0x0AD4,
    0x11CE,
    [0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70],
);
static IID_IBASE_FILTER: GUID = GUID::from_parts(
    0x56A8_6895,
    0x0AD4,
    0x11CE,
    [0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70],
);
static IID_IPIN: GUID = GUID::from_parts(
    0x56A8_6891,
    0x0AD4,
    0x11CE,
    [0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70],
);
static IID_IENUM_PINS: GUID = GUID::from_parts(
    0x56A8_6892,
    0x0AD4,
    0x11CE,
    [0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70],
);
static IID_IENUM_MEDIA_TYPES: GUID = GUID::from_parts(
    0x89C3_1040,
    0x846B,
    0x11CE,
    [0x97, 0xD3, 0x00, 0xAA, 0x00, 0x55, 0x59, 0x5A],
);
static IID_IMEM_INPUT_PIN: GUID = GUID::from_parts(
    0x56A8_689D,
    0x0AD4,
    0x11CE,
    [0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70],
);
static IID_IMEM_ALLOCATOR: GUID = GUID::from_parts(
    0x56A8_689C,
    0x0AD4,
    0x11CE,
    [0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70],
);
static IID_IAM_STREAM_CONFIG: GUID = GUID::from_parts(
    0xC6E1_3340,
    0x30AC,
    0x11D0,
    [0xA1, 0x8C, 0x00, 0xA0, 0xC9, 0x11, 0x89, 0x56],
);
static IID_IAM_FILTER_MISC_FLAGS: GUID = GUID::from_parts(
    0x2DD7_4950,
    0xA890,
    0x11D1,
    [0xAB, 0xE8, 0x00, 0xA0, 0xC9, 0x05, 0xF3, 0x75],
);
static IID_IKS_PROPERTY_SET: GUID = GUID::from_parts(
    0x31EF_AC30,
    0x515C,
    0x11D0,
    [0xA9, 0xAA, 0x00, 0xAA, 0x00, 0x61, 0xBE, 0x93],
);
static IID_IQUALITY_CONTROL: GUID = GUID::from_parts(
    0x56A8_68A5,
    0x0AD4,
    0x11CE,
    [0xB0, 0x3A, 0x00, 0x20, 0xAF, 0x0B, 0xA7, 0x70],
);
static IID_IFILTER_MAPPER2: GUID = GUID::from_parts(
    0xB79B_B0B0,
    0x33C1,
    0x11D1,
    [0xAB, 0xE1, 0x00, 0xA0, 0xC9, 0x05, 0xF3, 0x75],
);
static CLSID_FILTER_MAPPER2: GUID = GUID::from_parts(
    0xCDA4_2200,
    0xBD88,
    0x11D0,
    [0xBD, 0x4E, 0x00, 0xA0, 0xC9, 0x11, 0xCE, 0x86],
);
static CLSID_VIDEO_INPUT_DEVICE_CATEGORY: GUID = GUID::from_parts(
    0x860B_B310,
    0x5D01,
    0x11D0,
    [0xBD, 0x3B, 0x00, 0xA0, 0xC9, 0x11, 0xCE, 0x86],
);
static CLSID_MEMORY_ALLOCATOR: GUID = GUID::from_parts(
    0x1E65_1CC0,
    0xB199,
    0x11D0,
    [0x82, 0x12, 0x00, 0xC0, 0x4F, 0xC3, 0x2C, 0x45],
);
static MEDIATYPE_VIDEO: GUID = GUID::from_parts(
    0x7364_6976,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
);
static MEDIASUBTYPE_NV12: GUID = GUID::from_parts(
    0x3231_564E,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
);
static MEDIASUBTYPE_I420: GUID = GUID::from_parts(
    0x3032_3449,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
);
static MEDIASUBTYPE_IYUV: GUID = GUID::from_parts(
    0x5655_5949,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
);
static MEDIASUBTYPE_YUY2: GUID = GUID::from_parts(
    0x3259_5559,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
);
static FORMAT_VIDEO_INFO: GUID = GUID::from_parts(
    0x0558_9F80,
    0xC356,
    0x11CE,
    [0xBF, 0x01, 0x00, 0xAA, 0x00, 0x55, 0x59, 0x5A],
);
static AMPROPSETID_PIN: GUID = GUID::from_parts(
    0x9B00_F101,
    0x1567,
    0x11D1,
    [0xB3, 0xF1, 0x00, 0xAA, 0x00, 0x37, 0x61, 0xC5],
);
static PIN_CATEGORY_CAPTURE: GUID = GUID::from_parts(
    0xFB6C_4281,
    0x0353,
    0x11D1,
    [0x90, 0x5F, 0x00, 0x00, 0xC0, 0xCC, 0x16, 0xBA],
);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RECT {
    left: LONG,
    top: LONG,
    right: LONG,
    bottom: LONG,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SIZE {
    cx: LONG,
    cy: LONG,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AM_MEDIA_TYPE {
    majortype: GUID,
    subtype: GUID,
    bFixedSizeSamples: BOOL,
    bTemporalCompression: BOOL,
    lSampleSize: ULONG,
    formattype: GUID,
    pUnk: *mut c_void,
    cbFormat: ULONG,
    pbFormat: *mut u8,
}

impl Default for AM_MEDIA_TYPE {
    fn default() -> Self {
        Self {
            majortype: GUID::default(),
            subtype: GUID::default(),
            bFixedSizeSamples: FALSE,
            bTemporalCompression: FALSE,
            lSampleSize: 0,
            formattype: GUID::default(),
            pUnk: null_mut(),
            cbFormat: 0,
            pbFormat: null_mut(),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BITMAPINFOHEADER {
    biSize: DWORD,
    biWidth: LONG,
    biHeight: LONG,
    biPlanes: u16,
    biBitCount: u16,
    biCompression: DWORD,
    biSizeImage: DWORD,
    biXPelsPerMeter: LONG,
    biYPelsPerMeter: LONG,
    biClrUsed: DWORD,
    biClrImportant: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VIDEOINFOHEADER {
    rcSource: RECT,
    rcTarget: RECT,
    dwBitRate: DWORD,
    dwBitErrorRate: DWORD,
    AvgTimePerFrame: LONGLONG,
    bmiHeader: BITMAPINFOHEADER,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VIDEO_STREAM_CONFIG_CAPS {
    guid: GUID,
    VideoStandard: ULONG,
    InputSize: SIZE,
    MinCroppingSize: SIZE,
    MaxCroppingSize: SIZE,
    CropGranularityX: i32,
    CropGranularityY: i32,
    CropAlignX: i32,
    CropAlignY: i32,
    MinOutputSize: SIZE,
    MaxOutputSize: SIZE,
    OutputGranularityX: i32,
    OutputGranularityY: i32,
    StretchTapsX: i32,
    StretchTapsY: i32,
    ShrinkTapsX: i32,
    ShrinkTapsY: i32,
    MinFrameInterval: LONGLONG,
    MaxFrameInterval: LONGLONG,
    MinBitsPerSecond: LONG,
    MaxBitsPerSecond: LONG,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ALLOCATOR_PROPERTIES {
    cBuffers: LONG,
    cbBuffer: LONG,
    cbAlign: LONG,
    cbPrefix: LONG,
}

#[repr(C)]
struct PIN_INFO {
    pFilter: *mut c_void,
    dir: u32,
    achName: [u16; 128],
}

#[repr(C)]
struct FILTER_INFO {
    achName: [u16; 128],
    pGraph: *mut c_void,
}

#[repr(C)]
struct REGPINTYPES {
    clsMajorType: *const GUID,
    clsMinorType: *const GUID,
}

#[repr(C)]
struct REGFILTERPINS2 {
    dwFlags: DWORD,
    cInstances: u32,
    nMediaTypes: u32,
    lpMediaType: *const REGPINTYPES,
    nMediums: u32,
    lpMedium: *const c_void,
    clsPinCategory: *const GUID,
}

#[repr(C)]
struct REGFILTER2 {
    dwVersion: DWORD,
    dwMerit: DWORD,
    cPins2: ULONG,
    rgPins2: *const REGFILTERPINS2,
}

#[repr(C)]
struct IUnknownVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
}

#[repr(C)]
struct IClassFactoryVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    CreateInstance: unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const GUID,
        *mut *mut c_void,
    ) -> HRESULT,
    LockServer: unsafe extern "system" fn(*mut c_void, BOOL) -> HRESULT,
}

#[repr(C)]
struct IBaseFilterVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    GetClassID: unsafe extern "system" fn(*mut c_void, *mut GUID) -> HRESULT,
    Stop: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    Pause: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    Run: unsafe extern "system" fn(*mut c_void, LONGLONG) -> HRESULT,
    GetState: unsafe extern "system" fn(*mut c_void, DWORD, *mut u32) -> HRESULT,
    SetSyncSource: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
    GetSyncSource: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    EnumPins: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    FindPin: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HRESULT,
    QueryFilterInfo: unsafe extern "system" fn(*mut c_void, *mut FILTER_INFO) -> HRESULT,
    JoinFilterGraph: unsafe extern "system" fn(*mut c_void, *mut c_void, *const u16) -> HRESULT,
    QueryVendorInfo: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT,
}

#[repr(C)]
struct IAMFilterMiscFlagsVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    GetMiscFlags: unsafe extern "system" fn(*mut c_void) -> ULONG,
}

#[repr(C)]
struct IPinVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Connect: unsafe extern "system" fn(*mut c_void, *mut c_void, *const AM_MEDIA_TYPE) -> HRESULT,
    ReceiveConnection:
        unsafe extern "system" fn(*mut c_void, *mut c_void, *const AM_MEDIA_TYPE) -> HRESULT,
    Disconnect: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    ConnectedTo: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    ConnectionMediaType: unsafe extern "system" fn(*mut c_void, *mut AM_MEDIA_TYPE) -> HRESULT,
    QueryPinInfo: unsafe extern "system" fn(*mut c_void, *mut PIN_INFO) -> HRESULT,
    QueryDirection: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT,
    QueryId: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT,
    QueryAccept: unsafe extern "system" fn(*mut c_void, *const AM_MEDIA_TYPE) -> HRESULT,
    EnumMediaTypes: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    QueryInternalConnections:
        unsafe extern "system" fn(*mut c_void, *mut *mut c_void, *mut ULONG) -> HRESULT,
    EndOfStream: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    BeginFlush: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    EndFlush: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    NewSegment: unsafe extern "system" fn(*mut c_void, LONGLONG, LONGLONG, f64) -> HRESULT,
}

#[repr(C)]
struct IAMStreamConfigVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    SetFormat: unsafe extern "system" fn(*mut c_void, *const AM_MEDIA_TYPE) -> HRESULT,
    GetFormat: unsafe extern "system" fn(*mut c_void, *mut *mut AM_MEDIA_TYPE) -> HRESULT,
    GetNumberOfCapabilities: unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32) -> HRESULT,
    GetStreamCaps:
        unsafe extern "system" fn(*mut c_void, i32, *mut *mut AM_MEDIA_TYPE, *mut u8) -> HRESULT,
}

#[repr(C)]
struct IKsPropertySetVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Set: unsafe extern "system" fn(
        *mut c_void,
        *const GUID,
        DWORD,
        *mut c_void,
        DWORD,
        *mut c_void,
        DWORD,
    ) -> HRESULT,
    Get: unsafe extern "system" fn(
        *mut c_void,
        *const GUID,
        DWORD,
        *mut c_void,
        DWORD,
        *mut c_void,
        DWORD,
        *mut DWORD,
    ) -> HRESULT,
    QuerySupported:
        unsafe extern "system" fn(*mut c_void, *const GUID, DWORD, *mut DWORD) -> HRESULT,
}

#[repr(C)]
struct IQualityControlVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Notify: unsafe extern "system" fn(*mut c_void, *mut c_void, QualityMsg) -> HRESULT,
    SetSink: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
}

#[repr(C)]
struct QualityMsg {
    _type: i32,
    _proportion: LONG,
    _late: LONGLONG,
    _timestamp: LONGLONG,
}

#[repr(C)]
struct IEnumVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Next: unsafe extern "system" fn(*mut c_void, ULONG, *mut *mut c_void, *mut ULONG) -> HRESULT,
    Skip: unsafe extern "system" fn(*mut c_void, ULONG) -> HRESULT,
    Reset: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    Clone: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
}

#[repr(C)]
struct IFilterMapper2Vtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    CreateCategory:
        unsafe extern "system" fn(*mut c_void, *const GUID, DWORD, *const u16) -> HRESULT,
    UnregisterFilter:
        unsafe extern "system" fn(*mut c_void, *const GUID, *const u16, *const GUID) -> HRESULT,
    RegisterFilter: unsafe extern "system" fn(
        *mut c_void,
        *const GUID,
        *const u16,
        *mut *mut c_void,
        *const GUID,
        *const u16,
        *const REGFILTER2,
    ) -> HRESULT,
}

#[repr(C)]
struct IMemInputPinVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    GetAllocator: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    NotifyAllocator: unsafe extern "system" fn(*mut c_void, *mut c_void, BOOL) -> HRESULT,
    GetAllocatorRequirements:
        unsafe extern "system" fn(*mut c_void, *mut ALLOCATOR_PROPERTIES) -> HRESULT,
    Receive: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
}

#[repr(C)]
struct IMemAllocatorVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    SetProperties: unsafe extern "system" fn(
        *mut c_void,
        *const ALLOCATOR_PROPERTIES,
        *mut ALLOCATOR_PROPERTIES,
    ) -> HRESULT,
    GetProperties: unsafe extern "system" fn(*mut c_void, *mut ALLOCATOR_PROPERTIES) -> HRESULT,
    Commit: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    Decommit: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    GetBuffer: unsafe extern "system" fn(
        *mut c_void,
        *mut *mut c_void,
        *mut LONGLONG,
        *mut LONGLONG,
        DWORD,
    ) -> HRESULT,
    ReleaseBuffer: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
}

#[repr(C)]
struct IMediaSampleVtbl {
    QueryInterface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    AddRef: unsafe extern "system" fn(*mut c_void) -> ULONG,
    Release: unsafe extern "system" fn(*mut c_void) -> ULONG,
    GetPointer: unsafe extern "system" fn(*mut c_void, *mut *mut u8) -> HRESULT,
    GetSize: unsafe extern "system" fn(*mut c_void) -> LONG,
    GetTime: unsafe extern "system" fn(*mut c_void, *mut LONGLONG, *mut LONGLONG) -> HRESULT,
    SetTime: unsafe extern "system" fn(*mut c_void, *const LONGLONG, *const LONGLONG) -> HRESULT,
    IsSyncPoint: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    SetSyncPoint: unsafe extern "system" fn(*mut c_void, BOOL) -> HRESULT,
    IsPreroll: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    SetPreroll: unsafe extern "system" fn(*mut c_void, BOOL) -> HRESULT,
    GetActualDataLength: unsafe extern "system" fn(*mut c_void) -> LONG,
    SetActualDataLength: unsafe extern "system" fn(*mut c_void, LONG) -> HRESULT,
}

#[inline]
unsafe fn com_add_ref(obj: *mut c_void) {
    if !obj.is_null() {
        // SAFETY: Caller guarantees `obj` points to a valid COM object whose first field is a vtable.
        unsafe {
            let vtbl = *(obj as *const *const IUnknownVtbl);
            ((*vtbl).AddRef)(obj);
        }
    }
}

#[inline]
unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        // SAFETY: Caller guarantees `obj` points to a valid COM object whose first field is a vtable.
        unsafe {
            let vtbl = *(obj as *const *const IUnknownVtbl);
            ((*vtbl).Release)(obj);
        }
    }
}

#[inline]
unsafe fn com_query_interface(obj: *mut c_void, iid: &GUID) -> Result<*mut c_void, HRESULT> {
    if obj.is_null() {
        return Err(E_POINTER);
    }
    let mut out = null_mut();
    // SAFETY: Caller guarantees `obj` points to a valid COM object.
    let hr = unsafe {
        let vtbl = *(obj as *const *const IUnknownVtbl);
        ((*vtbl).QueryInterface)(obj, iid, &raw mut out)
    };
    if hr >= 0 && !out.is_null() {
        Ok(out)
    } else {
        Err(hr)
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide_into(dst: &mut [u16], s: &str) {
    dst.fill(0);
    let max_chars = dst.len().saturating_sub(1);
    for (slot, ch) in dst.iter_mut().take(max_chars).zip(s.encode_utf16()) {
        *slot = ch;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PixelKind {
    Nv12,
    I420,
    Yuy2,
}

#[derive(Clone, Copy)]
struct VideoFormatSpec {
    pixel: PixelKind,
    width: u32,
    height: u32,
    fps: u32,
}

impl VideoFormatSpec {
    const fn subtype(self) -> GUID {
        match self.pixel {
            PixelKind::Nv12 => MEDIASUBTYPE_NV12,
            PixelKind::I420 => MEDIASUBTYPE_I420,
            PixelKind::Yuy2 => MEDIASUBTYPE_YUY2,
        }
    }

    const fn fourcc(self) -> DWORD {
        match self.pixel {
            PixelKind::Nv12 => BI_NV12,
            PixelKind::I420 => BI_I420,
            PixelKind::Yuy2 => BI_YUY2,
        }
    }

    const fn bit_count(self) -> u16 {
        match self.pixel {
            PixelKind::Nv12 | PixelKind::I420 => 12,
            PixelKind::Yuy2 => 16,
        }
    }

    const fn sample_size(self) -> u32 {
        let px = self.width * self.height;
        match self.pixel {
            PixelKind::Nv12 | PixelKind::I420 => px * 3 / 2,
            PixelKind::Yuy2 => px * 2,
        }
    }

    const fn frame_interval_100ns(self) -> LONGLONG {
        10_000_000_i64 / (self.fps as i64)
    }
}

const SUPPORTED_CAPS: &[VideoFormatSpec] = &[
    VideoFormatSpec {
        pixel: PixelKind::Nv12,
        width: 1920,
        height: 1080,
        fps: 60,
    },
    VideoFormatSpec {
        pixel: PixelKind::Nv12,
        width: 1920,
        height: 1080,
        fps: 30,
    },
    VideoFormatSpec {
        pixel: PixelKind::Nv12,
        width: 1280,
        height: 720,
        fps: 60,
    },
    VideoFormatSpec {
        pixel: PixelKind::Nv12,
        width: 1280,
        height: 720,
        fps: 30,
    },
    VideoFormatSpec {
        pixel: PixelKind::Nv12,
        width: 3840,
        height: 2160,
        fps: 30,
    },
    VideoFormatSpec {
        pixel: PixelKind::I420,
        width: 1920,
        height: 1080,
        fps: 60,
    },
    VideoFormatSpec {
        pixel: PixelKind::I420,
        width: 1280,
        height: 720,
        fps: 60,
    },
    VideoFormatSpec {
        pixel: PixelKind::Yuy2,
        width: 1920,
        height: 1080,
        fps: 30,
    },
    VideoFormatSpec {
        pixel: PixelKind::Yuy2,
        width: 1280,
        height: 720,
        fps: 60,
    },
    VideoFormatSpec {
        pixel: PixelKind::Nv12,
        width: 1440,
        height: 1080,
        fps: 60,
    },
    VideoFormatSpec {
        pixel: PixelKind::Nv12,
        width: 1440,
        height: 1080,
        fps: 30,
    },
    VideoFormatSpec {
        pixel: PixelKind::Nv12,
        width: 1280,
        height: 960,
        fps: 60,
    },
    VideoFormatSpec {
        pixel: PixelKind::Nv12,
        width: 1080,
        height: 1920,
        fps: 60,
    },
    VideoFormatSpec {
        pixel: PixelKind::Nv12,
        width: 720,
        height: 1280,
        fps: 60,
    },
];

unsafe fn init_media_type(mt: &mut AM_MEDIA_TYPE, spec: VideoFormatSpec) -> HRESULT {
    let vih_size = std::mem::size_of::<VIDEOINFOHEADER>();
    // SAFETY: CoTaskMemAlloc allocates `vih_size` bytes for DirectShow `pbFormat`.
    let pb = unsafe { CoTaskMemAlloc(vih_size).cast::<u8>() };
    if pb.is_null() {
        return E_OUTOFMEMORY;
    }
    // SAFETY: `pb` is non-null, aligned for `u8`, and holds `vih_size` allocated bytes.
    unsafe {
        std::ptr::write_bytes(pb, 0, vih_size);
        let sample_size = spec.sample_size();
        let vih = &mut *pb.cast::<VIDEOINFOHEADER>();
        vih.rcSource = RECT {
            left: 0,
            top: 0,
            right: spec.width as LONG,
            bottom: spec.height as LONG,
        };
        vih.rcTarget = vih.rcSource;
        vih.dwBitRate = sample_size.saturating_mul(8).saturating_mul(spec.fps);
        vih.AvgTimePerFrame = spec.frame_interval_100ns();
        vih.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as DWORD,
            biWidth: spec.width as LONG,
            biHeight: spec.height as LONG,
            biPlanes: 1,
            biBitCount: spec.bit_count(),
            biCompression: spec.fourcc(),
            biSizeImage: sample_size,
            ..Default::default()
        };
    }

    mt.majortype = MEDIATYPE_VIDEO;
    mt.subtype = spec.subtype();
    mt.bFixedSizeSamples = TRUE;
    mt.bTemporalCompression = FALSE;
    mt.lSampleSize = spec.sample_size();
    mt.formattype = FORMAT_VIDEO_INFO;
    mt.pUnk = null_mut();
    mt.cbFormat = vih_size as ULONG;
    mt.pbFormat = pb;
    S_OK
}

unsafe fn alloc_media_type(spec: VideoFormatSpec) -> Result<*mut AM_MEDIA_TYPE, HRESULT> {
    // SAFETY: Allocates an `AM_MEDIA_TYPE` with COM task allocator as required by DirectShow.
    unsafe {
        let mt_ptr = CoTaskMemAlloc(std::mem::size_of::<AM_MEDIA_TYPE>()).cast::<AM_MEDIA_TYPE>();
        if mt_ptr.is_null() {
            return Err(E_OUTOFMEMORY);
        }
        std::ptr::write(mt_ptr, AM_MEDIA_TYPE::default());
        let hr = init_media_type(&mut *mt_ptr, spec);
        if hr < 0 {
            CoTaskMemFree(mt_ptr.cast());
            return Err(hr);
        }
        Ok(mt_ptr)
    }
}

unsafe fn free_media_type_contents(mt: &mut AM_MEDIA_TYPE) {
    // SAFETY: Frees `pbFormat` allocated by `CoTaskMemAlloc` and releases optional `pUnk`.
    unsafe {
        if !mt.pbFormat.is_null() {
            CoTaskMemFree(mt.pbFormat.cast());
            mt.pbFormat = null_mut();
        }
        mt.cbFormat = 0;
        if !mt.pUnk.is_null() {
            com_release(mt.pUnk);
            mt.pUnk = null_mut();
        }
    }
}

unsafe fn parse_media_type(pmt: *const AM_MEDIA_TYPE) -> Option<VideoFormatSpec> {
    if pmt.is_null() {
        return None;
    }
    // SAFETY: Caller passed a valid `AM_MEDIA_TYPE` pointer.
    let mt = unsafe { &*pmt };
    if mt.majortype != MEDIATYPE_VIDEO || mt.formattype != FORMAT_VIDEO_INFO {
        return None;
    }
    if mt.pbFormat.is_null() || (mt.cbFormat as usize) < std::mem::size_of::<VIDEOINFOHEADER>() {
        return None;
    }

    let pixel = if mt.subtype == MEDIASUBTYPE_NV12 {
        PixelKind::Nv12
    } else if mt.subtype == MEDIASUBTYPE_I420 || mt.subtype == MEDIASUBTYPE_IYUV {
        PixelKind::I420
    } else if mt.subtype == MEDIASUBTYPE_YUY2 {
        PixelKind::Yuy2
    } else {
        return None;
    };

    // SAFETY: `cbFormat >= size_of::<VIDEOINFOHEADER>()`, read unaligned in case pbFormat is packed.
    let vih = unsafe { std::ptr::read_unaligned(mt.pbFormat.cast::<VIDEOINFOHEADER>()) };
    let w = vih.bmiHeader.biWidth;
    let h = vih.bmiHeader.biHeight.unsigned_abs();
    if w <= 0
        || h == 0
        || (w as u32) > 3840
        || h > 2160
        || !(w as u32).is_multiple_of(2)
        || !h.is_multiple_of(2)
    {
        return None;
    }

    let fps = if vih.AvgTimePerFrame > 0 {
        (10_000_000_i64 / vih.AvgTimePerFrame).clamp(1, 120) as u32
    } else {
        30
    };

    Some(VideoFormatSpec {
        pixel,
        width: w as u32,
        height: h,
        fps,
    })
}

// ---------- Class Factory ----------

#[repr(C)]
struct CamCraftClassFactory {
    vtbl: *const IClassFactoryVtbl,
    ref_count: AtomicU32,
}

static CLASS_FACTORY_VTBL: IClassFactoryVtbl = IClassFactoryVtbl {
    QueryInterface: cf_query_interface,
    AddRef: cf_add_ref,
    Release: cf_release,
    CreateInstance: cf_create_instance,
    LockServer: cf_lock_server,
};

unsafe extern "system" fn cf_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_POINTER;
    }
    // SAFETY: Valid COM QueryInterface out-pointer and GUID pointer from caller.
    unsafe {
        *ppv = null_mut();
        if *riid == IID_IUNKNOWN || *riid == IID_ICLASS_FACTORY {
            *ppv = this;
            cf_add_ref(this);
            S_OK
        } else {
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn cf_add_ref(this: *mut c_void) -> ULONG {
    // SAFETY: `this` is a valid `CamCraftClassFactory`.
    let cf = unsafe { &*(this as *const CamCraftClassFactory) };
    cf.ref_count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn cf_release(this: *mut c_void) -> ULONG {
    // SAFETY: `this` is a heap-allocated `CamCraftClassFactory`.
    unsafe {
        let cf = &*(this as *const CamCraftClassFactory);
        let prev = cf.ref_count.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            drop(Box::from_raw(this as *mut CamCraftClassFactory));
            OBJECT_COUNT.fetch_sub(1, Ordering::Relaxed);
            return 0;
        }
        prev - 1
    }
}

unsafe extern "system" fn cf_create_instance(
    _this: *mut c_void,
    p_unk_outer: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_POINTER;
    }
    // SAFETY: Creates `CamCraftFilter` and queries the requested COM interface.
    unsafe {
        *ppv = null_mut();
        if !p_unk_outer.is_null() {
            return -2147221232_i32; // CLASS_E_NOAGGREGATION
        }

        let filter = CamCraftFilter::new_raw();
        let hr = filter_query_interface(filter.cast(), riid, ppv);
        filter_release(filter.cast());
        hr
    }
}

unsafe extern "system" fn cf_lock_server(_this: *mut c_void, f_lock: BOOL) -> HRESULT {
    if f_lock != FALSE {
        LOCK_COUNT.fetch_add(1, Ordering::Relaxed);
    } else {
        LOCK_COUNT.fetch_sub(1, Ordering::Relaxed);
    }
    S_OK
}

// ---------- Filter & Pin ----------

#[repr(C)]
struct CamCraftFilter {
    vtbl_base_filter: *const IBaseFilterVtbl,
    vtbl_misc_flags: *const IAMFilterMiscFlagsVtbl,
    ref_count: AtomicU32,
    state: UnsafeCell<u32>,
    graph: UnsafeCell<*mut c_void>,
    sync_source: UnsafeCell<*mut c_void>,
    pin: Box<CamCraftOutputPin>,
}

#[repr(C)]
struct CamCraftOutputPin {
    vtbl_pin: *const IPinVtbl,
    vtbl_stream_config: *const IAMStreamConfigVtbl,
    vtbl_ks_prop: *const IKsPropertySetVtbl,
    vtbl_quality: *const IQualityControlVtbl,
    parent_filter: *mut CamCraftFilter,
    connected_pin: UnsafeCell<*mut c_void>,
    mem_input_pin: UnsafeCell<*mut c_void>,
    allocator: UnsafeCell<*mut c_void>,
    format: UnsafeCell<VideoFormatSpec>,
    stop_flag: UnsafeCell<Option<Arc<AtomicBool>>>,
    worker: UnsafeCell<Option<JoinHandle<()>>>,
}

impl Drop for CamCraftOutputPin {
    fn drop(&mut self) {
        // SAFETY: Stop delivery thread and release connected COM references on teardown.
        unsafe {
            stop_pin_worker(self);
            release_pin_connections(self);
        }
    }
}

impl Drop for CamCraftFilter {
    fn drop(&mut self) {
        // SAFETY: Release optional clock reference when the filter's refcount reaches 0.
        unsafe {
            let sync = *self.sync_source.get();
            if !sync.is_null() {
                com_release(sync);
                *self.sync_source.get() = null_mut();
            }
        }
        OBJECT_COUNT.fetch_sub(1, Ordering::Relaxed);
    }
}

static BASE_FILTER_VTBL: IBaseFilterVtbl = IBaseFilterVtbl {
    QueryInterface: filter_query_interface,
    AddRef: filter_add_ref,
    Release: filter_release,
    GetClassID: filter_get_class_id,
    Stop: filter_stop,
    Pause: filter_pause,
    Run: filter_run,
    GetState: filter_get_state,
    SetSyncSource: filter_set_sync_source,
    GetSyncSource: filter_get_sync_source,
    EnumPins: filter_enum_pins,
    FindPin: filter_find_pin,
    QueryFilterInfo: filter_query_filter_info,
    JoinFilterGraph: filter_join_filter_graph,
    QueryVendorInfo: filter_query_vendor_info,
};

static MISC_FLAGS_VTBL: IAMFilterMiscFlagsVtbl = IAMFilterMiscFlagsVtbl {
    QueryInterface: misc_query_interface,
    AddRef: misc_add_ref,
    Release: misc_release,
    GetMiscFlags: misc_get_misc_flags,
};

static PIN_VTBL: IPinVtbl = IPinVtbl {
    QueryInterface: pin_query_interface,
    AddRef: pin_add_ref,
    Release: pin_release,
    Connect: pin_connect,
    ReceiveConnection: pin_receive_connection,
    Disconnect: pin_disconnect,
    ConnectedTo: pin_connected_to,
    ConnectionMediaType: pin_connection_media_type,
    QueryPinInfo: pin_query_pin_info,
    QueryDirection: pin_query_direction,
    QueryId: pin_query_id,
    QueryAccept: pin_query_accept,
    EnumMediaTypes: pin_enum_media_types,
    QueryInternalConnections: pin_query_internal_connections,
    EndOfStream: pin_end_of_stream,
    BeginFlush: pin_begin_flush,
    EndFlush: pin_end_flush,
    NewSegment: pin_new_segment,
};

static STREAM_CONFIG_VTBL: IAMStreamConfigVtbl = IAMStreamConfigVtbl {
    QueryInterface: sc_query_interface,
    AddRef: sc_add_ref,
    Release: sc_release,
    SetFormat: sc_set_format,
    GetFormat: sc_get_format,
    GetNumberOfCapabilities: sc_get_num_caps,
    GetStreamCaps: sc_get_stream_caps,
};

static KS_PROP_VTBL: IKsPropertySetVtbl = IKsPropertySetVtbl {
    QueryInterface: ks_query_interface,
    AddRef: ks_add_ref,
    Release: ks_release,
    Set: ks_set,
    Get: ks_get,
    QuerySupported: ks_query_supported,
};

static QUALITY_VTBL: IQualityControlVtbl = IQualityControlVtbl {
    QueryInterface: qc_query_interface,
    AddRef: qc_add_ref,
    Release: qc_release,
    Notify: qc_notify,
    SetSink: qc_set_sink,
};

impl CamCraftFilter {
    fn new_raw() -> *mut Self {
        OBJECT_COUNT.fetch_add(1, Ordering::Relaxed);
        let pin = Box::new(CamCraftOutputPin {
            vtbl_pin: &PIN_VTBL,
            vtbl_stream_config: &STREAM_CONFIG_VTBL,
            vtbl_ks_prop: &KS_PROP_VTBL,
            vtbl_quality: &QUALITY_VTBL,
            parent_filter: null_mut(),
            connected_pin: UnsafeCell::new(null_mut()),
            mem_input_pin: UnsafeCell::new(null_mut()),
            allocator: UnsafeCell::new(null_mut()),
            format: UnsafeCell::new(SUPPORTED_CAPS[0]),
            stop_flag: UnsafeCell::new(None),
            worker: UnsafeCell::new(None),
        });
        let mut filter = Box::new(Self {
            vtbl_base_filter: &BASE_FILTER_VTBL,
            vtbl_misc_flags: &MISC_FLAGS_VTBL,
            ref_count: AtomicU32::new(1),
            state: UnsafeCell::new(0),
            graph: UnsafeCell::new(null_mut()),
            sync_source: UnsafeCell::new(null_mut()),
            pin,
        });
        let raw_filter: *mut Self = &raw mut *filter;
        filter.pin.parent_filter = raw_filter;
        Box::into_raw(filter)
    }
}

#[inline]
unsafe fn filter_from_misc(this: *mut c_void) -> *mut CamCraftFilter {
    // SAFETY: Caller passes the `vtbl_misc_flags` sub-object pointer inside `CamCraftFilter`.
    unsafe {
        (this as *mut u8)
            .sub(offset_of!(CamCraftFilter, vtbl_misc_flags))
            .cast()
    }
}

#[inline]
unsafe fn pin_from_sc(this: *mut c_void) -> *mut CamCraftOutputPin {
    // SAFETY: Caller passes the `vtbl_stream_config` sub-object pointer inside `CamCraftOutputPin`.
    unsafe {
        (this as *mut u8)
            .sub(offset_of!(CamCraftOutputPin, vtbl_stream_config))
            .cast()
    }
}

#[inline]
unsafe fn pin_from_ks(this: *mut c_void) -> *mut CamCraftOutputPin {
    // SAFETY: Caller passes the `vtbl_ks_prop` sub-object pointer inside `CamCraftOutputPin`.
    unsafe {
        (this as *mut u8)
            .sub(offset_of!(CamCraftOutputPin, vtbl_ks_prop))
            .cast()
    }
}

#[inline]
unsafe fn pin_from_qc(this: *mut c_void) -> *mut CamCraftOutputPin {
    // SAFETY: Caller passes the `vtbl_quality` sub-object pointer inside `CamCraftOutputPin`.
    unsafe {
        (this as *mut u8)
            .sub(offset_of!(CamCraftOutputPin, vtbl_quality))
            .cast()
    }
}

unsafe extern "system" fn filter_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_POINTER;
    }
    // SAFETY: Valid `CamCraftFilter` pointer and COM out-pointer.
    unsafe {
        *ppv = null_mut();
        let f = this.cast::<CamCraftFilter>();
        if *riid == IID_IUNKNOWN
            || *riid == IID_IPERSIST
            || *riid == IID_IMEDIA_FILTER
            || *riid == IID_IBASE_FILTER
        {
            *ppv = this;
            filter_add_ref(this);
            S_OK
        } else if *riid == IID_IAM_FILTER_MISC_FLAGS {
            *ppv = (&raw mut (*f).vtbl_misc_flags).cast();
            filter_add_ref(this);
            S_OK
        } else {
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn filter_add_ref(this: *mut c_void) -> ULONG {
    // SAFETY: `this` points to an initialized `CamCraftFilter`.
    let f = unsafe { &*(this as *const CamCraftFilter) };
    f.ref_count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn filter_release(this: *mut c_void) -> ULONG {
    // SAFETY: `this` points to a heap-allocated `CamCraftFilter`.
    unsafe {
        let f = &*(this as *const CamCraftFilter);
        let prev = f.ref_count.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            drop(Box::from_raw(this as *mut CamCraftFilter));
            return 0;
        }
        prev - 1
    }
}

unsafe extern "system" fn misc_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: Delegates to `filter_query_interface` from sub-object pointer.
    unsafe { filter_query_interface(filter_from_misc(this).cast(), riid, ppv) }
}

unsafe extern "system" fn misc_add_ref(this: *mut c_void) -> ULONG {
    // SAFETY: Delegates to `filter_add_ref`.
    unsafe { filter_add_ref(filter_from_misc(this).cast()) }
}

unsafe extern "system" fn misc_release(this: *mut c_void) -> ULONG {
    // SAFETY: Delegates to `filter_release`.
    unsafe { filter_release(filter_from_misc(this).cast()) }
}

unsafe extern "system" fn misc_get_misc_flags(_this: *mut c_void) -> ULONG {
    AM_FILTER_MISC_FLAGS_IS_SOURCE
}

unsafe extern "system" fn filter_get_class_id(_this: *mut c_void, p_clsid: *mut GUID) -> HRESULT {
    if p_clsid.is_null() {
        return E_POINTER;
    }
    // SAFETY: Caller passed a valid `GUID` out-pointer.
    unsafe {
        *p_clsid = CLSID_CAMCRAFT_VCAM;
    }
    S_OK
}

unsafe extern "system" fn filter_stop(this: *mut c_void) -> HRESULT {
    // SAFETY: DirectShow serializes filter state transitions on the filter graph thread.
    unsafe {
        let f = &mut *(this as *mut CamCraftFilter);
        *f.state.get() = 0;
        stop_pin_worker(&mut f.pin);
        let alloc = *f.pin.allocator.get();
        if !alloc.is_null() {
            let vtbl = *(alloc as *const *const IMemAllocatorVtbl);
            ((*vtbl).Decommit)(alloc);
        }
    }
    S_OK
}

unsafe extern "system" fn filter_pause(this: *mut c_void) -> HRESULT {
    // SAFETY: Commits downstream allocator and starts delivery thread when transitioning from Stopped.
    unsafe {
        let f = &mut *(this as *mut CamCraftFilter);
        let prev_state = *f.state.get();
        *f.state.get() = 1;
        if prev_state == 0 {
            let alloc = *f.pin.allocator.get();
            if !alloc.is_null() {
                let vtbl = *(alloc as *const *const IMemAllocatorVtbl);
                let hr = ((*vtbl).Commit)(alloc);
                if hr < 0 {
                    return hr;
                }
            }
            start_pin_worker(&mut f.pin);
        }
    }
    S_OK
}

unsafe extern "system" fn filter_run(this: *mut c_void, _t_start: LONGLONG) -> HRESULT {
    // SAFETY: Commits downstream allocator and starts delivery thread if not already running.
    unsafe {
        let f = &mut *(this as *mut CamCraftFilter);
        let prev_state = *f.state.get();
        *f.state.get() = 2;
        if prev_state == 0 {
            let alloc = *f.pin.allocator.get();
            if !alloc.is_null() {
                let vtbl = *(alloc as *const *const IMemAllocatorVtbl);
                let hr = ((*vtbl).Commit)(alloc);
                if hr < 0 {
                    return hr;
                }
            }
            start_pin_worker(&mut f.pin);
        }
    }
    S_OK
}

unsafe extern "system" fn filter_get_state(
    this: *mut c_void,
    _dw_milli_secs_timeout: DWORD,
    state: *mut u32,
) -> HRESULT {
    if state.is_null() {
        return E_POINTER;
    }
    // SAFETY: Caller passed a valid state pointer.
    unsafe {
        let f = &*(this as *const CamCraftFilter);
        *state = *f.state.get();
    }
    S_OK
}

unsafe extern "system" fn filter_set_sync_source(
    this: *mut c_void,
    p_clock: *mut c_void,
) -> HRESULT {
    // SAFETY: Updates reference-counted `IReferenceClock` pointer.
    unsafe {
        let f = &*(this as *const CamCraftFilter);
        let old = *f.sync_source.get();
        if !p_clock.is_null() {
            com_add_ref(p_clock);
        }
        *f.sync_source.get() = p_clock;
        if !old.is_null() {
            com_release(old);
        }
    }
    S_OK
}

unsafe extern "system" fn filter_get_sync_source(
    this: *mut c_void,
    pp_clock: *mut *mut c_void,
) -> HRESULT {
    if pp_clock.is_null() {
        return E_POINTER;
    }
    // SAFETY: Returns AddRef'd clock pointer if present.
    unsafe {
        let f = &*(this as *const CamCraftFilter);
        let clock = *f.sync_source.get();
        if !clock.is_null() {
            com_add_ref(clock);
        }
        *pp_clock = clock;
    }
    S_OK
}

unsafe extern "system" fn filter_enum_pins(
    this: *mut c_void,
    pp_enum: *mut *mut c_void,
) -> HRESULT {
    if pp_enum.is_null() {
        return E_POINTER;
    }
    // SAFETY: Returns new `IEnumPins` referencing `this` and its owned pin.
    unsafe {
        let f = this.cast::<CamCraftFilter>();
        let pin_ptr: *mut c_void = (&raw mut *(*f).pin).cast();
        *pp_enum = CamCraftEnumPins::new_raw(this, pin_ptr, 0);
    }
    S_OK
}

unsafe extern "system" fn filter_find_pin(
    this: *mut c_void,
    id: *const u16,
    pp_pin: *mut *mut c_void,
) -> HRESULT {
    if pp_pin.is_null() || id.is_null() {
        return E_POINTER;
    }
    // SAFETY: Reads NUL-terminated UTF-16 `id` up to 64 chars and returns AddRef'd pin if matched.
    unsafe {
        *pp_pin = null_mut();
        let mut len = 0usize;
        while *id.add(len) != 0 && len < 64 {
            len += 1;
        }
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(id, len));
        if name == "Capture" {
            let f = this.cast::<CamCraftFilter>();
            *pp_pin = (&raw mut *(*f).pin).cast();
            filter_add_ref(this);
            S_OK
        } else {
            VFW_E_NOT_FOUND
        }
    }
}

unsafe extern "system" fn filter_query_filter_info(
    this: *mut c_void,
    p_info: *mut FILTER_INFO,
) -> HRESULT {
    if p_info.is_null() {
        return E_POINTER;
    }
    // SAFETY: Caller passed a valid `FILTER_INFO` struct; AddRefs `pGraph` per DirectShow spec.
    unsafe {
        let f = &*(this as *const CamCraftFilter);
        copy_wide_into(&mut (*p_info).achName, CAMCRAFT_VCAM_FRIENDLY_NAME);
        let graph = *f.graph.get();
        (*p_info).pGraph = graph;
        if !graph.is_null() {
            com_add_ref(graph);
        }
    }
    S_OK
}

unsafe extern "system" fn filter_join_filter_graph(
    this: *mut c_void,
    p_graph: *mut c_void,
    _p_name: *const u16,
) -> HRESULT {
    // SAFETY: Stores weak `IFilterGraph` pointer without AddRef per DirectShow specification.
    unsafe {
        let f = &*(this as *const CamCraftFilter);
        *f.graph.get() = p_graph;
    }
    S_OK
}

unsafe extern "system" fn filter_query_vendor_info(
    _this: *mut c_void,
    p_vendor_info: *mut *mut u16,
) -> HRESULT {
    if p_vendor_info.is_null() {
        return E_POINTER;
    }
    // SAFETY: Clears output pointer and returns `E_NOTIMPL`.
    unsafe {
        *p_vendor_info = null_mut();
    }
    E_NOTIMPL
}

// --- Pin methods ---

unsafe extern "system" fn pin_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_POINTER;
    }
    // SAFETY: Valid `CamCraftOutputPin` pointer and COM out-pointer.
    unsafe {
        *ppv = null_mut();
        let p = this.cast::<CamCraftOutputPin>();
        if *riid == IID_IUNKNOWN || *riid == IID_IPIN {
            *ppv = this;
            pin_add_ref(this);
            S_OK
        } else if *riid == IID_IAM_STREAM_CONFIG {
            *ppv = (&raw mut (*p).vtbl_stream_config).cast();
            pin_add_ref(this);
            S_OK
        } else if *riid == IID_IKS_PROPERTY_SET {
            *ppv = (&raw mut (*p).vtbl_ks_prop).cast();
            pin_add_ref(this);
            S_OK
        } else if *riid == IID_IQUALITY_CONTROL {
            *ppv = (&raw mut (*p).vtbl_quality).cast();
            pin_add_ref(this);
            S_OK
        } else {
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn pin_add_ref(this: *mut c_void) -> ULONG {
    // SAFETY: Delegates pin refcount to owning `CamCraftFilter`.
    unsafe {
        let p = &*(this as *const CamCraftOutputPin);
        filter_add_ref(p.parent_filter.cast())
    }
}

unsafe extern "system" fn pin_release(this: *mut c_void) -> ULONG {
    // SAFETY: Delegates pin refcount to owning `CamCraftFilter`.
    unsafe {
        let p = &*(this as *const CamCraftOutputPin);
        filter_release(p.parent_filter.cast())
    }
}

unsafe extern "system" fn sc_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: Delegates from `IAMStreamConfig` sub-object pointer to `pin_query_interface`.
    unsafe { pin_query_interface(pin_from_sc(this).cast(), riid, ppv) }
}

unsafe extern "system" fn sc_add_ref(this: *mut c_void) -> ULONG {
    // SAFETY: Delegates to `pin_add_ref`.
    unsafe { pin_add_ref(pin_from_sc(this).cast()) }
}

unsafe extern "system" fn sc_release(this: *mut c_void) -> ULONG {
    // SAFETY: Delegates to `pin_release`.
    unsafe { pin_release(pin_from_sc(this).cast()) }
}

unsafe extern "system" fn ks_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: Delegates from `IKsPropertySet` sub-object pointer to `pin_query_interface`.
    unsafe { pin_query_interface(pin_from_ks(this).cast(), riid, ppv) }
}

unsafe extern "system" fn ks_add_ref(this: *mut c_void) -> ULONG {
    // SAFETY: Delegates to `pin_add_ref`.
    unsafe { pin_add_ref(pin_from_ks(this).cast()) }
}

unsafe extern "system" fn ks_release(this: *mut c_void) -> ULONG {
    // SAFETY: Delegates to `pin_release`.
    unsafe { pin_release(pin_from_ks(this).cast()) }
}

unsafe extern "system" fn qc_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: Delegates from `IQualityControl` sub-object pointer to `pin_query_interface`.
    unsafe { pin_query_interface(pin_from_qc(this).cast(), riid, ppv) }
}

unsafe extern "system" fn qc_add_ref(this: *mut c_void) -> ULONG {
    // SAFETY: Delegates to `pin_add_ref`.
    unsafe { pin_add_ref(pin_from_qc(this).cast()) }
}

unsafe extern "system" fn qc_release(this: *mut c_void) -> ULONG {
    // SAFETY: Delegates to `pin_release`.
    unsafe { pin_release(pin_from_qc(this).cast()) }
}

unsafe fn release_pin_connections(pin: &CamCraftOutputPin) {
    // SAFETY: Releases stored COM interfaces on disconnect or drop.
    unsafe {
        let alloc = *pin.allocator.get();
        if !alloc.is_null() {
            com_release(alloc);
            *pin.allocator.get() = null_mut();
        }
        let mip = *pin.mem_input_pin.get();
        if !mip.is_null() {
            com_release(mip);
            *pin.mem_input_pin.get() = null_mut();
        }
        let conn = *pin.connected_pin.get();
        if !conn.is_null() {
            com_release(conn);
            *pin.connected_pin.get() = null_mut();
        }
    }
}

unsafe fn try_connect_with_spec(
    this: *mut c_void,
    p: &CamCraftOutputPin,
    p_receive_pin: *mut c_void,
    mem_input_pin: *mut c_void,
    spec: VideoFormatSpec,
) -> HRESULT {
    // SAFETY: Negotiates media type via `ReceiveConnection` and allocator via `IMemInputPin`.
    unsafe {
        let mut mt = AM_MEDIA_TYPE::default();
        let hr = init_media_type(&mut mt, spec);
        if hr < 0 {
            return hr;
        }

        let recv_vtbl = *(p_receive_pin as *const *const IPinVtbl);
        let hr = ((*recv_vtbl).ReceiveConnection)(p_receive_pin, this, &raw const mt);
        free_media_type_contents(&mut mt);
        if hr < 0 {
            return hr;
        }

        let mip_vtbl = *(mem_input_pin as *const *const IMemInputPinVtbl);
        let mut alloc: *mut c_void = null_mut();
        let _ = ((*mip_vtbl).GetAllocator)(mem_input_pin, &raw mut alloc);
        if alloc.is_null() {
            let hr = CoCreateInstance(
                (&raw const CLSID_MEMORY_ALLOCATOR).cast(),
                null_mut(),
                CLSCTX_INPROC_SERVER,
                (&raw const IID_IMEM_ALLOCATOR).cast(),
                &raw mut alloc,
            );
            if hr < 0 || alloc.is_null() {
                return if hr < 0 { hr } else { E_FAIL };
            }
        }

        let req = ALLOCATOR_PROPERTIES {
            cBuffers: 2,
            cbBuffer: spec.sample_size() as LONG,
            cbAlign: 1,
            cbPrefix: 0,
        };
        let mut actual = ALLOCATOR_PROPERTIES::default();
        let alloc_vtbl = *(alloc as *const *const IMemAllocatorVtbl);
        let hr = ((*alloc_vtbl).SetProperties)(alloc, &raw const req, &raw mut actual);
        if hr < 0 {
            com_release(alloc);
            return hr;
        }

        let hr = ((*mip_vtbl).NotifyAllocator)(mem_input_pin, alloc, FALSE);
        if hr < 0 {
            com_release(alloc);
            return hr;
        }

        *p.format.get() = spec;
        com_add_ref(p_receive_pin);
        *p.connected_pin.get() = p_receive_pin;
        *p.mem_input_pin.get() = mem_input_pin;
        *p.allocator.get() = alloc;
        S_OK
    }
}

unsafe extern "system" fn pin_connect(
    this: *mut c_void,
    p_receive_pin: *mut c_void,
    pmt: *const AM_MEDIA_TYPE,
) -> HRESULT {
    if p_receive_pin.is_null() {
        return E_POINTER;
    }
    // SAFETY: Caller passed a valid downstream `IPin` pointer and optional `AM_MEDIA_TYPE`.
    unsafe {
        let p = &*(this as *const CamCraftOutputPin);
        if !(*p.connected_pin.get()).is_null() {
            return VFW_E_ALREADY_CONNECTED;
        }

        let Ok(mem_input_pin) = com_query_interface(p_receive_pin, &IID_IMEM_INPUT_PIN) else {
            return E_NOINTERFACE;
        };

        if !pmt.is_null() {
            if let Some(spec) = parse_media_type(pmt) {
                let hr = try_connect_with_spec(this, p, p_receive_pin, mem_input_pin, spec);
                if hr >= 0 {
                    return S_OK;
                }
            }
            com_release(mem_input_pin);
            return VFW_E_TYPE_NOT_ACCEPTED;
        }

        let current = *p.format.get();
        if try_connect_with_spec(this, p, p_receive_pin, mem_input_pin, current) >= 0 {
            return S_OK;
        }
        for &spec in SUPPORTED_CAPS {
            if try_connect_with_spec(this, p, p_receive_pin, mem_input_pin, spec) >= 0 {
                return S_OK;
            }
        }

        com_release(mem_input_pin);
        VFW_E_TYPE_NOT_ACCEPTED
    }
}

unsafe extern "system" fn pin_receive_connection(
    _this: *mut c_void,
    _p_connector: *mut c_void,
    _pmt: *const AM_MEDIA_TYPE,
) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn pin_disconnect(this: *mut c_void) -> HRESULT {
    // SAFETY: Releases connected pin/allocator references if currently connected.
    unsafe {
        let p = &*(this as *const CamCraftOutputPin);
        if (*p.connected_pin.get()).is_null() {
            return S_FALSE;
        }
        release_pin_connections(p);
    }
    S_OK
}

unsafe extern "system" fn pin_connected_to(this: *mut c_void, pp_pin: *mut *mut c_void) -> HRESULT {
    if pp_pin.is_null() {
        return E_POINTER;
    }
    // SAFETY: Returns AddRef'd peer pin pointer if connected.
    unsafe {
        let p = &*(this as *const CamCraftOutputPin);
        let conn = *p.connected_pin.get();
        if conn.is_null() {
            *pp_pin = null_mut();
            return VFW_E_NOT_CONNECTED;
        }
        com_add_ref(conn);
        *pp_pin = conn;
    }
    S_OK
}

unsafe extern "system" fn pin_connection_media_type(
    this: *mut c_void,
    pmt: *mut AM_MEDIA_TYPE,
) -> HRESULT {
    if pmt.is_null() {
        return E_POINTER;
    }
    // SAFETY: Initializes caller-provided `AM_MEDIA_TYPE` with the connected format.
    unsafe {
        let p = &*(this as *const CamCraftOutputPin);
        if (*p.connected_pin.get()).is_null() {
            return VFW_E_NOT_CONNECTED;
        }
        init_media_type(&mut *pmt, *p.format.get())
    }
}

unsafe extern "system" fn pin_query_pin_info(this: *mut c_void, p_info: *mut PIN_INFO) -> HRESULT {
    if p_info.is_null() {
        return E_POINTER;
    }
    // SAFETY: Populates caller-provided `PIN_INFO` and AddRefs owning `pFilter`.
    unsafe {
        let p = &*(this as *const CamCraftOutputPin);
        (*p_info).pFilter = p.parent_filter.cast();
        filter_add_ref(p.parent_filter.cast());
        (*p_info).dir = 1; // PINDIR_OUTPUT
        copy_wide_into(&mut (*p_info).achName, "Capture");
    }
    S_OK
}

unsafe extern "system" fn pin_query_direction(_this: *mut c_void, p_pin_dir: *mut u32) -> HRESULT {
    if p_pin_dir.is_null() {
        return E_POINTER;
    }
    // SAFETY: Caller passed a valid `PIN_DIRECTION` out-pointer.
    unsafe {
        *p_pin_dir = 1; // PINDIR_OUTPUT
    }
    S_OK
}

unsafe extern "system" fn pin_query_id(_this: *mut c_void, id: *mut *mut u16) -> HRESULT {
    if id.is_null() {
        return E_POINTER;
    }
    let wide = to_wide_null("Capture");
    let bytes = wide.len() * 2;
    // SAFETY: DirectShow `IPin::QueryId` requires `CoTaskMemAlloc` for the returned string.
    unsafe {
        let buf = CoTaskMemAlloc(bytes).cast::<u16>();
        if buf.is_null() {
            return E_OUTOFMEMORY;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), buf, wide.len());
        *id = buf;
    }
    S_OK
}

unsafe extern "system" fn pin_query_accept(
    _this: *mut c_void,
    pmt: *const AM_MEDIA_TYPE,
) -> HRESULT {
    // SAFETY: Validates media type fields if `pmt` is non-null.
    if unsafe { parse_media_type(pmt) }.is_some() {
        S_OK
    } else {
        S_FALSE
    }
}

unsafe extern "system" fn pin_enum_media_types(
    _this: *mut c_void,
    pp_enum: *mut *mut c_void,
) -> HRESULT {
    if pp_enum.is_null() {
        return E_POINTER;
    }
    // SAFETY: Caller passed a valid `IEnumMediaTypes**` out-pointer.
    unsafe {
        *pp_enum = CamCraftEnumMediaTypes::new_raw(0);
    }
    S_OK
}

unsafe extern "system" fn pin_query_internal_connections(
    _this: *mut c_void,
    _ap_pin: *mut *mut c_void,
    _n_pin: *mut ULONG,
) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn pin_end_of_stream(_this: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn pin_begin_flush(_this: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn pin_end_flush(_this: *mut c_void) -> HRESULT {
    S_OK
}

unsafe extern "system" fn pin_new_segment(
    _this: *mut c_void,
    _t_start: LONGLONG,
    _t_stop: LONGLONG,
    _d_rate: f64,
) -> HRESULT {
    S_OK
}

// --- IAMStreamConfig ---

unsafe extern "system" fn sc_set_format(this: *mut c_void, pmt: *const AM_MEDIA_TYPE) -> HRESULT {
    // SAFETY: Parses `AM_MEDIA_TYPE` and updates active pin format if supported.
    unsafe {
        let Some(spec) = parse_media_type(pmt) else {
            return VFW_E_TYPE_NOT_ACCEPTED;
        };
        let p = &*(pin_from_sc(this));
        *p.format.get() = spec;
    }
    S_OK
}

unsafe extern "system" fn sc_get_format(
    this: *mut c_void,
    ppmt: *mut *mut AM_MEDIA_TYPE,
) -> HRESULT {
    if ppmt.is_null() {
        return E_POINTER;
    }
    // SAFETY: Allocates a copy of the active `AM_MEDIA_TYPE`.
    unsafe {
        let p = &*(pin_from_sc(this));
        match alloc_media_type(*p.format.get()) {
            Ok(mt) => {
                *ppmt = mt;
                S_OK
            }
            Err(hr) => hr,
        }
    }
}

unsafe extern "system" fn sc_get_num_caps(
    _this: *mut c_void,
    pi_count: *mut i32,
    pi_size: *mut i32,
) -> HRESULT {
    if pi_count.is_null() || pi_size.is_null() {
        return E_POINTER;
    }
    // SAFETY: Caller passed valid `i32` out-pointers.
    unsafe {
        *pi_count = SUPPORTED_CAPS.len() as i32;
        *pi_size = std::mem::size_of::<VIDEO_STREAM_CONFIG_CAPS>() as i32;
    }
    S_OK
}

unsafe extern "system" fn sc_get_stream_caps(
    _this: *mut c_void,
    i_index: i32,
    ppmt: *mut *mut AM_MEDIA_TYPE,
    p_scc: *mut u8,
) -> HRESULT {
    if ppmt.is_null() || p_scc.is_null() {
        return E_POINTER;
    }
    if i_index < 0 || (i_index as usize) >= SUPPORTED_CAPS.len() {
        return S_FALSE;
    }
    let spec = SUPPORTED_CAPS[i_index as usize];
    // SAFETY: Writes allocated `AM_MEDIA_TYPE` and `VIDEO_STREAM_CONFIG_CAPS` to caller buffers.
    unsafe {
        match alloc_media_type(spec) {
            Ok(mt) => *ppmt = mt,
            Err(hr) => return hr,
        }

        let caps = VIDEO_STREAM_CONFIG_CAPS {
            guid: FORMAT_VIDEO_INFO,
            VideoStandard: 0,
            InputSize: SIZE {
                cx: spec.width as LONG,
                cy: spec.height as LONG,
            },
            MinCroppingSize: SIZE {
                cx: spec.width as LONG,
                cy: spec.height as LONG,
            },
            MaxCroppingSize: SIZE {
                cx: spec.width as LONG,
                cy: spec.height as LONG,
            },
            CropGranularityX: 2,
            CropGranularityY: 2,
            CropAlignX: 0,
            CropAlignY: 0,
            MinOutputSize: SIZE { cx: 320, cy: 240 },
            MaxOutputSize: SIZE { cx: 3840, cy: 2160 },
            OutputGranularityX: 2,
            OutputGranularityY: 2,
            StretchTapsX: 0,
            StretchTapsY: 0,
            ShrinkTapsX: 0,
            ShrinkTapsY: 0,
            MinFrameInterval: 10_000_000 / 60,
            MaxFrameInterval: 10_000_000 / 15,
            MinBitsPerSecond: 1_000_000,
            MaxBitsPerSecond: 500_000_000,
        };
        std::ptr::write_unaligned(p_scc.cast::<VIDEO_STREAM_CONFIG_CAPS>(), caps);
    }
    S_OK
}

// --- IKsPropertySet ---

unsafe extern "system" fn ks_set(
    _this: *mut c_void,
    _guid_prop_set: *const GUID,
    _dw_prop_id: DWORD,
    _p_instance_data: *mut c_void,
    _cb_instance_data: DWORD,
    _p_prop_data: *mut c_void,
    _cb_prop_data: DWORD,
) -> HRESULT {
    E_NOTIMPL
}

unsafe extern "system" fn ks_get(
    _this: *mut c_void,
    guid_prop_set: *const GUID,
    dw_prop_id: DWORD,
    _p_instance_data: *mut c_void,
    _cb_instance_data: DWORD,
    p_prop_data: *mut c_void,
    cb_prop_data: DWORD,
    pcb_returned: *mut DWORD,
) -> HRESULT {
    if guid_prop_set.is_null() {
        return E_POINTER;
    }
    // SAFETY: Responds to `AMPROPSETID_PIN` property 0 with `PIN_CATEGORY_CAPTURE`.
    unsafe {
        if *guid_prop_set != AMPROPSETID_PIN || dw_prop_id != 0 {
            return E_PROP_SET_UNSUPPORTED;
        }
        if !pcb_returned.is_null() {
            *pcb_returned = std::mem::size_of::<GUID>() as DWORD;
        }
        if p_prop_data.is_null() || (cb_prop_data as usize) < std::mem::size_of::<GUID>() {
            return E_INVALIDARG;
        }
        std::ptr::write_unaligned(p_prop_data.cast::<GUID>(), PIN_CATEGORY_CAPTURE);
    }
    S_OK
}

unsafe extern "system" fn ks_query_supported(
    _this: *mut c_void,
    guid_prop_set: *const GUID,
    dw_prop_id: DWORD,
    p_type_support: *mut DWORD,
) -> HRESULT {
    if guid_prop_set.is_null() || p_type_support.is_null() {
        return E_POINTER;
    }
    // SAFETY: Caller passed valid GUID and DWORD pointers.
    unsafe {
        if *guid_prop_set == AMPROPSETID_PIN && dw_prop_id == 0 {
            *p_type_support = KSPROPERTY_SUPPORT_GET;
            S_OK
        } else {
            E_PROP_SET_UNSUPPORTED
        }
    }
}

// --- IQualityControl ---

unsafe extern "system" fn qc_notify(
    _this: *mut c_void,
    _p_self: *mut c_void,
    _q: QualityMsg,
) -> HRESULT {
    S_OK
}

unsafe extern "system" fn qc_set_sink(_this: *mut c_void, _piqc: *mut c_void) -> HRESULT {
    S_OK
}

// ---------- Enumerators ----------

#[repr(C)]
struct CamCraftEnumPins {
    vtbl: *const IEnumVtbl,
    ref_count: AtomicU32,
    filter: *mut c_void,
    pin: *mut c_void,
    pos: UnsafeCell<usize>,
}

static ENUM_PINS_VTBL: IEnumVtbl = IEnumVtbl {
    QueryInterface: ep_query_interface,
    AddRef: ep_add_ref,
    Release: ep_release,
    Next: ep_next,
    Skip: ep_skip,
    Reset: ep_reset,
    Clone: ep_clone,
};

impl CamCraftEnumPins {
    unsafe fn new_raw(filter: *mut c_void, pin: *mut c_void, pos: usize) -> *mut c_void {
        // SAFETY: `filter` is a valid `CamCraftFilter`; AddRefs it for the enumerator's lifetime.
        unsafe { com_add_ref(filter) };
        let b = Box::new(Self {
            vtbl: &ENUM_PINS_VTBL,
            ref_count: AtomicU32::new(1),
            filter,
            pin,
            pos: UnsafeCell::new(pos),
        });
        Box::into_raw(b).cast()
    }
}

unsafe extern "system" fn ep_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_POINTER;
    }
    // SAFETY: Valid `CamCraftEnumPins` pointer and COM out-pointer.
    unsafe {
        *ppv = null_mut();
        if *riid == IID_IUNKNOWN || *riid == IID_IENUM_PINS {
            *ppv = this;
            ep_add_ref(this);
            S_OK
        } else {
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn ep_add_ref(this: *mut c_void) -> ULONG {
    // SAFETY: `this` points to an initialized `CamCraftEnumPins`.
    let e = unsafe { &*(this as *const CamCraftEnumPins) };
    e.ref_count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn ep_release(this: *mut c_void) -> ULONG {
    // SAFETY: Frees `CamCraftEnumPins` and releases its filter reference on count 0.
    unsafe {
        let e = &*(this as *const CamCraftEnumPins);
        let prev = e.ref_count.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            let filter = e.filter;
            drop(Box::from_raw(this as *mut CamCraftEnumPins));
            com_release(filter);
            return 0;
        }
        prev - 1
    }
}

unsafe extern "system" fn ep_next(
    this: *mut c_void,
    c_pins: ULONG,
    pp_pins: *mut *mut c_void,
    pc_fetched: *mut ULONG,
) -> HRESULT {
    if pp_pins.is_null() {
        return E_POINTER;
    }
    if c_pins > 1 && pc_fetched.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: Writes at most 1 pin pointer into `pp_pins` and AddRefs the owning filter.
    unsafe {
        let e = &*(this as *const CamCraftEnumPins);
        let mut fetched = 0;
        let pos = *e.pos.get();
        if c_pins > 0 && pos == 0 {
            com_add_ref(e.filter);
            *pp_pins = e.pin;
            *e.pos.get() = 1;
            fetched = 1;
        }
        if !pc_fetched.is_null() {
            *pc_fetched = fetched;
        }
        if fetched == c_pins { S_OK } else { S_FALSE }
    }
}

unsafe extern "system" fn ep_skip(this: *mut c_void, c_pins: ULONG) -> HRESULT {
    // SAFETY: Advances enumerator cursor within `[0, 1]`.
    unsafe {
        let e = &*(this as *const CamCraftEnumPins);
        let pos = *e.pos.get();
        let new_pos = (pos + c_pins as usize).min(1);
        *e.pos.get() = new_pos;
        if pos + (c_pins as usize) <= 1 {
            S_OK
        } else {
            S_FALSE
        }
    }
}

unsafe extern "system" fn ep_reset(this: *mut c_void) -> HRESULT {
    // SAFETY: Resets enumerator cursor to `0`.
    unsafe {
        let e = &*(this as *const CamCraftEnumPins);
        *e.pos.get() = 0;
    }
    S_OK
}

unsafe extern "system" fn ep_clone(this: *mut c_void, pp_enum: *mut *mut c_void) -> HRESULT {
    if pp_enum.is_null() {
        return E_POINTER;
    }
    // SAFETY: Clones `CamCraftEnumPins` at its current position.
    unsafe {
        let e = &*(this as *const CamCraftEnumPins);
        *pp_enum = CamCraftEnumPins::new_raw(e.filter, e.pin, *e.pos.get());
    }
    S_OK
}

#[repr(C)]
struct CamCraftEnumMediaTypes {
    vtbl: *const IEnumVtbl,
    ref_count: AtomicU32,
    pos: UnsafeCell<usize>,
}

static ENUM_MT_VTBL: IEnumVtbl = IEnumVtbl {
    QueryInterface: emt_query_interface,
    AddRef: emt_add_ref,
    Release: emt_release,
    Next: emt_next,
    Skip: emt_skip,
    Reset: emt_reset,
    Clone: emt_clone,
};

impl CamCraftEnumMediaTypes {
    fn new_raw(pos: usize) -> *mut c_void {
        let b = Box::new(Self {
            vtbl: &ENUM_MT_VTBL,
            ref_count: AtomicU32::new(1),
            pos: UnsafeCell::new(pos),
        });
        Box::into_raw(b).cast()
    }
}

unsafe extern "system" fn emt_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_POINTER;
    }
    // SAFETY: Valid `CamCraftEnumMediaTypes` pointer and COM out-pointer.
    unsafe {
        *ppv = null_mut();
        if *riid == IID_IUNKNOWN || *riid == IID_IENUM_MEDIA_TYPES {
            *ppv = this;
            emt_add_ref(this);
            S_OK
        } else {
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn emt_add_ref(this: *mut c_void) -> ULONG {
    // SAFETY: `this` points to an initialized `CamCraftEnumMediaTypes`.
    let e = unsafe { &*(this as *const CamCraftEnumMediaTypes) };
    e.ref_count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn emt_release(this: *mut c_void) -> ULONG {
    // SAFETY: Frees `CamCraftEnumMediaTypes` on refcount 0.
    unsafe {
        let e = &*(this as *const CamCraftEnumMediaTypes);
        let prev = e.ref_count.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            drop(Box::from_raw(this as *mut CamCraftEnumMediaTypes));
            return 0;
        }
        prev - 1
    }
}

unsafe extern "system" fn emt_next(
    this: *mut c_void,
    c_types: ULONG,
    pp_types: *mut *mut c_void,
    pc_fetched: *mut ULONG,
) -> HRESULT {
    if pp_types.is_null() {
        return E_POINTER;
    }
    if c_types > 1 && pc_fetched.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: Populates caller array with CoTaskMemAlloc'd `AM_MEDIA_TYPE` pointers.
    unsafe {
        let e = &*(this as *const CamCraftEnumMediaTypes);
        let mut fetched = 0;
        while fetched < c_types {
            let idx = *e.pos.get();
            if idx >= SUPPORTED_CAPS.len() {
                break;
            }
            match alloc_media_type(SUPPORTED_CAPS[idx]) {
                Ok(mt) => {
                    *pp_types.add(fetched as usize) = mt.cast();
                    *e.pos.get() = idx + 1;
                    fetched += 1;
                }
                Err(hr) => return hr,
            }
        }
        if !pc_fetched.is_null() {
            *pc_fetched = fetched;
        }
        if fetched == c_types { S_OK } else { S_FALSE }
    }
}

unsafe extern "system" fn emt_skip(this: *mut c_void, c_types: ULONG) -> HRESULT {
    // SAFETY: Advances enumerator cursor within `SUPPORTED_CAPS`.
    unsafe {
        let e = &*(this as *const CamCraftEnumMediaTypes);
        let pos = *e.pos.get();
        let next = pos + (c_types as usize);
        *e.pos.get() = next.min(SUPPORTED_CAPS.len());
        if next <= SUPPORTED_CAPS.len() {
            S_OK
        } else {
            S_FALSE
        }
    }
}

unsafe extern "system" fn emt_reset(this: *mut c_void) -> HRESULT {
    // SAFETY: Resets enumerator cursor to `0`.
    unsafe {
        let e = &*(this as *const CamCraftEnumMediaTypes);
        *e.pos.get() = 0;
    }
    S_OK
}

unsafe extern "system" fn emt_clone(this: *mut c_void, pp_enum: *mut *mut c_void) -> HRESULT {
    if pp_enum.is_null() {
        return E_POINTER;
    }
    // SAFETY: Clones `CamCraftEnumMediaTypes` at its current position.
    unsafe {
        let e = &*(this as *const CamCraftEnumMediaTypes);
        *pp_enum = CamCraftEnumMediaTypes::new_raw(*e.pos.get());
    }
    S_OK
}

// ---------- Frame Delivery Worker ----------

struct ShmReader {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

impl ShmReader {
    unsafe fn try_open() -> Option<Self> {
        let name_w = to_wide_null(CAMCRAFT_SHM_NAME);
        // SAFETY: Opens read-only named file mapping created by CamCraft desktop if present.
        unsafe {
            let handle = OpenFileMappingW(FILE_MAP_READ, FALSE, name_w.as_ptr());
            if handle.is_null() {
                return None;
            }
            let view = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, TOTAL_SHM_BYTES);
            if view.Value.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(handle);
                return None;
            }
            Some(Self { handle, view })
        }
    }

    unsafe fn read_latest_i420(&self, out_buf: &mut Vec<u8>) -> Option<(u32, u32)> {
        // SAFETY: `self.view.Value` maps `TOTAL_SHM_BYTES` bytes starting with `CamCraftShmHeader`.
        unsafe {
            let hdr = &*(self.view.Value.cast::<CamCraftShmHeader>());
            if hdr.magic != SHM_MAGIC || hdr.version != SHM_VERSION {
                return None;
            }
            if hdr.state.load(Ordering::Acquire) == STATE_INACTIVE {
                return None;
            }
            let slot_idx = hdr.active_slot.load(Ordering::Acquire) & 1;
            let meta = hdr.slots[slot_idx as usize];
            let payload_len = meta.payload_len as usize;
            if meta.width == 0
                || meta.height == 0
                || payload_len == 0
                || payload_len > MAX_SLOT_BYTES
            {
                return None;
            }
            let src_ptr = self.view.Value.cast::<u8>().add(slot_offset(slot_idx));
            let src_slice = std::slice::from_raw_parts(src_ptr, payload_len);
            out_buf.resize(payload_len, 0);
            out_buf.copy_from_slice(src_slice);
            Some((meta.width, meta.height))
        }
    }
}

impl Drop for ShmReader {
    fn drop(&mut self) {
        // SAFETY: `self.view` and `self.handle` were created by MapViewOfFile/OpenFileMappingW.
        unsafe {
            if !self.view.Value.is_null() {
                UnmapViewOfFile(self.view);
            }
            if !self.handle.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

struct SendPtr(*mut c_void);
// SAFETY: DirectShow COM pointers are accessed from the single dedicated delivery thread
// while the filter is in Paused/Running state and joined before Disconnect/Stop completes.
unsafe impl Send for SendPtr {}

unsafe fn start_pin_worker(pin: &mut CamCraftOutputPin) {
    // SAFETY: Starts the single delivery thread if not already running.
    unsafe {
        if (*pin.worker.get()).is_some() {
            return;
        }
        let mem_input = *pin.mem_input_pin.get();
        let alloc = *pin.allocator.get();
        if mem_input.is_null() || alloc.is_null() {
            return;
        }
        let spec = *pin.format.get();
        let stop = Arc::new(AtomicBool::new(false));
        *pin.stop_flag.get() = Some(stop.clone());

        let mip_send = SendPtr(mem_input);
        let alloc_send = SendPtr(alloc);
        com_add_ref(mem_input);
        com_add_ref(alloc);

        let handle = thread::Builder::new()
            .name("camcraft-dshow-src".to_owned())
            .spawn(move || {
                delivery_thread_main(mip_send, alloc_send, spec, stop);
            })
            .ok();
        *pin.worker.get() = handle;
    }
}

unsafe fn stop_pin_worker(pin: &mut CamCraftOutputPin) {
    // SAFETY: Signals the delivery thread to exit and joins it.
    unsafe {
        if let Some(flag) = (*pin.stop_flag.get()).take() {
            flag.store(true, Ordering::Release);
        }
        if let Some(handle) = (*pin.worker.get()).take() {
            let _ = handle.join();
        }
    }
}

fn delivery_thread_main(
    mip: SendPtr,
    alloc: SendPtr,
    spec: VideoFormatSpec,
    stop: Arc<AtomicBool>,
) {
    let mip_ptr = mip.0;
    let alloc_ptr = alloc.0;

    let frame_period = Duration::from_nanos((spec.frame_interval_100ns() as u64) * 100);
    let mut shm_reader: Option<ShmReader> = None;
    let mut last_probe = Instant::now() - Duration::from_secs(5);
    let mut i420_scratch = Vec::new();
    let mut standby_scratch = Vec::new();
    generate_dshow_standby_i420(spec.width, spec.height, &mut standby_scratch);

    let mut media_time: LONGLONG = 0;
    let mut next_tick = Instant::now();

    while !stop.load(Ordering::Acquire) {
        if shm_reader.is_none() && last_probe.elapsed() >= Duration::from_millis(250) {
            last_probe = Instant::now();
            // SAFETY: Safe Win32 file mapping open.
            shm_reader = unsafe { ShmReader::try_open() };
        }

        // SAFETY: Reads latest I420 frame from shared memory if producer is active.
        let got_frame = unsafe {
            if let Some(ref reader) = shm_reader {
                reader.read_latest_i420(&mut i420_scratch)
            } else {
                None
            }
        };

        let (src_slice, src_w, src_h) = match got_frame {
            Some((w, h)) => (i420_scratch.as_slice(), w, h),
            None => (standby_scratch.as_slice(), spec.width, spec.height),
        };

        // SAFETY: `alloc_ptr` and `mip_ptr` are valid AddRef'd COM pointers owned for this loop.
        unsafe {
            let alloc_vtbl = *(alloc_ptr as *const *const IMemAllocatorVtbl);
            let mut sample: *mut c_void = null_mut();
            let hr =
                ((*alloc_vtbl).GetBuffer)(alloc_ptr, &raw mut sample, null_mut(), null_mut(), 0);
            if hr >= 0 && !sample.is_null() {
                let sample_vtbl = *(sample as *const *const IMediaSampleVtbl);
                let mut ptr: *mut u8 = null_mut();
                let size = ((*sample_vtbl).GetSize)(sample) as usize;
                let needed = spec.sample_size() as usize;
                if ((*sample_vtbl).GetPointer)(sample, &raw mut ptr) >= 0
                    && !ptr.is_null()
                    && size >= needed
                {
                    let dst = std::slice::from_raw_parts_mut(ptr, needed);
                    let ok = match spec.pixel {
                        PixelKind::Nv12 => {
                            i420_to_nv12(src_slice, src_w, src_h, dst, spec.width, spec.height)
                        }
                        PixelKind::I420 => i420_to_i420_scaled(
                            src_slice,
                            src_w,
                            src_h,
                            dst,
                            spec.width,
                            spec.height,
                        ),
                        PixelKind::Yuy2 => {
                            i420_to_yuy2(src_slice, src_w, src_h, dst, spec.width, spec.height)
                        }
                    };
                    if ok {
                        let _ = ((*sample_vtbl).SetActualDataLength)(sample, needed as LONG);
                        let t_start = media_time;
                        let t_end = media_time + spec.frame_interval_100ns();
                        media_time = t_end;
                        let _ =
                            ((*sample_vtbl).SetTime)(sample, &raw const t_start, &raw const t_end);
                        let _ = ((*sample_vtbl).SetSyncPoint)(sample, TRUE);

                        let mip_vtbl = *(mip_ptr as *const *const IMemInputPinVtbl);
                        let recv_hr = ((*mip_vtbl).Receive)(mip_ptr, sample);
                        if recv_hr < 0 {
                            com_release(sample);
                            break;
                        }
                    }
                }
                com_release(sample);
            }
        }

        next_tick += frame_period;
        let now = Instant::now();
        if next_tick > now {
            thread::sleep(next_tick - now);
        } else {
            next_tick = now;
        }
    }

    // SAFETY: Release thread-owned COM references.
    unsafe {
        com_release(alloc_ptr);
        com_release(mip_ptr);
    }
}

// ---------- Registry & FilterMapper2 Registration ----------

unsafe fn set_reg_sz(subkey: &str, value_name: Option<&str>, data: &str) -> Result<(), HRESULT> {
    let subkey_w = to_wide_null(subkey);
    let mut hkey = null_mut();
    // SAFETY: Creates/opens `HKCR\<subkey>` and writes a NUL-terminated `REG_SZ` string.
    unsafe {
        let status = RegCreateKeyW(HKEY_CLASSES_ROOT, subkey_w.as_ptr(), &raw mut hkey);
        if status != 0 {
            return Err(E_FAIL);
        }

        let val_w = value_name.map(to_wide_null);
        let data_w = to_wide_null(data);
        let byte_len = (data_w.len() * 2) as DWORD;
        let set_status = RegSetValueExW(
            hkey,
            val_w.as_ref().map_or(null(), |v| v.as_ptr()),
            0,
            REG_SZ,
            data_w.as_ptr().cast(),
            byte_len,
        );
        RegCloseKey(hkey);
        if set_status != 0 {
            return Err(E_FAIL);
        }
    }
    Ok(())
}

unsafe fn current_dll_path() -> Result<String, HRESULT> {
    let mut hmod = MODULE_HINSTANCE.load(Ordering::Acquire) as HINSTANCE;
    if hmod.is_null() {
        let mut fetched = null_mut();
        // SAFETY: Queries module handle owning `DllRegisterServer` with `UNCHANGED_REFCOUNT`.
        let ok = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                    | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                (DllRegisterServer as *const ()).cast(),
                &raw mut fetched,
            )
        };
        if ok != 0 && !fetched.is_null() {
            hmod = fetched;
        }
    }
    let mut buf = [0u16; MAX_PATH as usize];
    // SAFETY: Queries module file path for the `HINSTANCE` of this DLL.
    let len = unsafe { GetModuleFileNameW(hmod, buf.as_mut_ptr(), buf.len() as DWORD) };
    if len == 0 {
        return Err(E_FAIL);
    }
    Ok(String::from_utf16_lossy(&buf[..len as usize]))
}

// ---------- DLL Export Entrypoints ----------

#[unsafe(no_mangle)]
pub extern "system" fn DllMain(
    hinst_dll: HINSTANCE,
    fdw_reason: DWORD,
    _lpv_reserved: *mut c_void,
) -> BOOL {
    if fdw_reason == DLL_PROCESS_ATTACH {
        MODULE_HINSTANCE.store(hinst_dll as isize, Ordering::Release);
    }
    TRUE
}

#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if OBJECT_COUNT.load(Ordering::Acquire) == 0 && LOCK_COUNT.load(Ordering::Acquire) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || rclsid.is_null() || riid.is_null() {
        return E_POINTER;
    }
    // SAFETY: Caller passed valid GUID pointers and COM out-pointer.
    unsafe {
        *ppv = null_mut();
        if *rclsid != CLSID_CAMCRAFT_VCAM {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        OBJECT_COUNT.fetch_add(1, Ordering::Relaxed);
        let cf = Box::into_raw(Box::new(CamCraftClassFactory {
            vtbl: &CLASS_FACTORY_VTBL,
            ref_count: AtomicU32::new(1),
        }));
        let hr = cf_query_interface(cf.cast(), riid, ppv);
        cf_release(cf.cast());
        hr
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn DllRegisterServer() -> HRESULT {
    // SAFETY: Standard COM server registration writing HKCR\CLSID and IFilterMapper2 entry.
    unsafe {
        let dll_path = match current_dll_path() {
            Ok(p) => p,
            Err(hr) => return hr,
        };
        let clsid_key = format!("CLSID\\{CAMCRAFT_VCAM_CLSID_STR}");
        let inproc_key = format!("{clsid_key}\\InprocServer32");
        if let Err(hr) = set_reg_sz(&clsid_key, None, CAMCRAFT_VCAM_FRIENDLY_NAME) {
            return hr;
        }
        if let Err(hr) = set_reg_sz(&inproc_key, None, &dll_path) {
            return hr;
        }
        if let Err(hr) = set_reg_sz(&inproc_key, Some("ThreadingModel"), "Both") {
            return hr;
        }

        let coinit_hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as DWORD);
        let should_uninit = coinit_hr == S_OK || coinit_hr == S_FALSE;
        if coinit_hr < 0 && coinit_hr != RPC_E_CHANGED_MODE {
            return coinit_hr;
        }

        let mut mapper: *mut c_void = null_mut();
        let hr = CoCreateInstance(
            (&raw const CLSID_FILTER_MAPPER2).cast(),
            null_mut(),
            CLSCTX_INPROC_SERVER,
            (&raw const IID_IFILTER_MAPPER2).cast(),
            &raw mut mapper,
        );
        if hr < 0 || mapper.is_null() {
            if should_uninit {
                CoUninitialize();
            }
            return if hr < 0 { hr } else { E_FAIL };
        }

        let pin_types = [
            REGPINTYPES {
                clsMajorType: &raw const MEDIATYPE_VIDEO,
                clsMinorType: &raw const MEDIASUBTYPE_NV12,
            },
            REGPINTYPES {
                clsMajorType: &raw const MEDIATYPE_VIDEO,
                clsMinorType: &raw const MEDIASUBTYPE_I420,
            },
            REGPINTYPES {
                clsMajorType: &raw const MEDIATYPE_VIDEO,
                clsMinorType: &raw const MEDIASUBTYPE_YUY2,
            },
        ];
        let pin_reg = REGFILTERPINS2 {
            dwFlags: 0x08, // REG_PINFLAG_B_OUTPUT
            cInstances: 1,
            nMediaTypes: pin_types.len() as u32,
            lpMediaType: pin_types.as_ptr(),
            nMediums: 0,
            lpMedium: null(),
            clsPinCategory: &raw const PIN_CATEGORY_CAPTURE,
        };
        let rf2 = REGFILTER2 {
            dwVersion: 2,
            dwMerit: MERIT_DO_NOT_USE,
            cPins2: 1,
            rgPins2: &raw const pin_reg,
        };
        let name_w = to_wide_null(CAMCRAFT_VCAM_FRIENDLY_NAME);
        let mapper_vtbl = *(mapper as *const *const IFilterMapper2Vtbl);
        let _ = ((*mapper_vtbl).UnregisterFilter)(
            mapper,
            &raw const CLSID_VIDEO_INPUT_DEVICE_CATEGORY,
            null(),
            &raw const CLSID_CAMCRAFT_VCAM,
        );
        let mut moniker: *mut c_void = null_mut();
        let reg_hr = ((*mapper_vtbl).RegisterFilter)(
            mapper,
            &raw const CLSID_CAMCRAFT_VCAM,
            name_w.as_ptr(),
            &raw mut moniker,
            &raw const CLSID_VIDEO_INPUT_DEVICE_CATEGORY,
            null(),
            &raw const rf2,
        );
        if !moniker.is_null() {
            com_release(moniker);
        }
        com_release(mapper);
        if should_uninit {
            CoUninitialize();
        }
        reg_hr
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn DllUnregisterServer() -> HRESULT {
    // SAFETY: Standard COM server unregistration removing IFilterMapper2 and HKCR\CLSID entries.
    unsafe {
        let coinit_hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as DWORD);
        let should_uninit = coinit_hr == S_OK || coinit_hr == S_FALSE;
        if coinit_hr >= 0 || coinit_hr == RPC_E_CHANGED_MODE {
            let mut mapper: *mut c_void = null_mut();
            let hr = CoCreateInstance(
                (&raw const CLSID_FILTER_MAPPER2).cast(),
                null_mut(),
                CLSCTX_INPROC_SERVER,
                (&raw const IID_IFILTER_MAPPER2).cast(),
                &raw mut mapper,
            );
            if hr >= 0 && !mapper.is_null() {
                let mapper_vtbl = *(mapper as *const *const IFilterMapper2Vtbl);
                let _ = ((*mapper_vtbl).UnregisterFilter)(
                    mapper,
                    &raw const CLSID_VIDEO_INPUT_DEVICE_CATEGORY,
                    null(),
                    &raw const CLSID_CAMCRAFT_VCAM,
                );
                com_release(mapper);
            }
            if should_uninit {
                CoUninitialize();
            }
        }

        let clsid_key_w = to_wide_null(&format!("CLSID\\{CAMCRAFT_VCAM_CLSID_STR}"));
        let _ = RegDeleteTreeW(HKEY_CLASSES_ROOT, clsid_key_w.as_ptr());
        S_OK
    }
}
