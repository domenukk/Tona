use std::ffi::c_char;

use vst3::Steinberg::{PClassInfo, TUID};

#[must_use]
pub fn char_array_to_str(arr: &[c_char]) -> &str {
    let len = arr.iter().position(|&c| c == 0).unwrap_or(arr.len());
    // SAFETY: `arr` is a valid `&[c_char]` slice; reinterpreting as `u8` is
    // layout-compatible (size 1, align 1), and `len` is bounded by `arr.len()`.
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(arr.as_ptr().cast::<u8>(), len) })
        .unwrap_or("")
}

#[repr(C)]
pub struct IPluginFactoryVtbl {
    pub query_interface: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const TUID,
        *mut *mut std::ffi::c_void,
    ) -> i32,
    pub add_ref: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
    pub get_factory_info:
        unsafe extern "system" fn(*mut std::ffi::c_void, *mut std::ffi::c_void) -> i32,
    pub count_classes: unsafe extern "system" fn(*mut std::ffi::c_void) -> i32,
    pub get_class_info:
        unsafe extern "system" fn(*mut std::ffi::c_void, i32, *mut PClassInfo) -> i32,
    pub create_instance: unsafe extern "system" fn(
        *mut std::ffi::c_void,
        *const TUID,
        *const TUID,
        *mut *mut std::ffi::c_void,
    ) -> i32,
}

impl std::fmt::Debug for IPluginFactoryVtbl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IPluginFactoryVtbl").finish_non_exhaustive()
    }
}

#[repr(C)]
pub struct IPluginFactoryRaw {
    pub vtbl: *const IPluginFactoryVtbl,
}

impl std::fmt::Debug for IPluginFactoryRaw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IPluginFactoryRaw").finish_non_exhaustive()
    }
}
