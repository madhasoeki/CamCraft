//! Windows DirectShow virtual camera COM filter (`camcraft_vcam_dshow.dll`) and
//! shared-memory pixel conversion helpers for CamCraft.

pub mod shm;

#[cfg(target_os = "windows")]
mod dshow;

#[cfg(target_os = "windows")]
pub use dshow::{
    DllCanUnloadNow, DllGetClassObject, DllMain, DllRegisterServer, DllUnregisterServer,
};
