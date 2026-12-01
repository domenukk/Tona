use vst3::Steinberg::{
    TUID,
    Vst::{String128, TChar},
    kNoInterface, kNotImplemented, kResultFalse, kResultOk, tresult,
};

const HOST_APP_NAME: &[u8] = b"Tona DAW\0";

#[repr(C)]
pub struct IHostApplicationVtbl {
    pub query_interface: unsafe extern "system" fn(
        *mut IHostApplicationRaw,
        *const TUID,
        *mut *mut std::ffi::c_void,
    ) -> tresult,
    pub add_ref: unsafe extern "system" fn(*mut IHostApplicationRaw) -> u32,
    pub release: unsafe extern "system" fn(*mut IHostApplicationRaw) -> u32,
    pub get_name: unsafe extern "system" fn(*mut IHostApplicationRaw, *mut String128) -> tresult,
    pub create_instance: unsafe extern "system" fn(
        *mut IHostApplicationRaw,
        *const TUID,
        *const TUID,
        *mut *mut std::ffi::c_void,
    ) -> tresult,
}

impl std::fmt::Debug for IHostApplicationVtbl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IHostApplicationVtbl")
            .finish_non_exhaustive()
    }
}

#[repr(C)]
pub struct IHostApplicationRaw {
    pub vtbl: *const IHostApplicationVtbl,
}

impl std::fmt::Debug for IHostApplicationRaw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IHostApplicationRaw")
            .finish_non_exhaustive()
    }
}

// SAFETY: VST3 COM vtable callback — `obj` is a valid pointer; sets it to null (no interface supported).
unsafe extern "system" fn host_query_interface(
    _this: *mut IHostApplicationRaw,
    _iid: *const TUID,
    obj: *mut *mut std::ffi::c_void,
) -> tresult {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if obj.is_null() {
            return kResultFalse;
        }
        // SAFETY: `obj` is a valid pointer per COM contract.
        unsafe { *obj = std::ptr::null_mut() };
        kNoInterface
    }))
    .unwrap_or(kNoInterface)
}

// SAFETY: VST3 COM vtable callback — no-op ref counting for static host application.
unsafe extern "system" fn host_add_ref(_this: *mut IHostApplicationRaw) -> u32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| 1)).unwrap_or(1)
}

// SAFETY: VST3 COM vtable callback — no-op ref counting for static host application.
unsafe extern "system" fn host_release(_this: *mut IHostApplicationRaw) -> u32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| 1)).unwrap_or(1)
}

// SAFETY: VST3 COM vtable callback — `name` is a valid writable `String128` buffer per COM contract.
unsafe extern "system" fn host_get_name(
    _this: *mut IHostApplicationRaw,
    name: *mut String128,
) -> tresult {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if name.is_null() {
            return kResultFalse;
        }
        // SAFETY: `name` is a valid writable `String128` buffer per COM contract.
        unsafe {
            for (i, &b) in HOST_APP_NAME.iter().enumerate() {
                (*name)[i] = TChar::from(b);
            }
            (*name)[HOST_APP_NAME.len()] = 0;
        }
        kResultOk
    }))
    .unwrap_or(kResultFalse)
}

// SAFETY: VST3 COM vtable callback — `obj` is a valid pointer; sets it to null (not implemented).
unsafe extern "system" fn host_create_instance(
    _this: *mut IHostApplicationRaw,
    _cid: *const TUID,
    _iid: *const TUID,
    obj: *mut *mut std::ffi::c_void,
) -> tresult {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if obj.is_null() {
            return kResultFalse;
        }
        // SAFETY: `obj` is a valid pointer per COM contract.
        unsafe { *obj = std::ptr::null_mut() };
        kNotImplemented
    }))
    .unwrap_or(kResultFalse)
}

pub static HOST_APP_VTBL: IHostApplicationVtbl = IHostApplicationVtbl {
    query_interface: host_query_interface,
    add_ref: host_add_ref,
    release: host_release,
    get_name: host_get_name,
    create_instance: host_create_instance,
};
