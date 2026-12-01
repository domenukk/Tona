//! Self-contained strict VST3 C-ABI test plugin source compiled on-the-fly during
//! `vst3_real_plugin_test` to validate `ModuleEntry`/`ModuleExit`, `IHostApplication`
//! (`"tonband"` UTF-16 + `kNotImplemented` `createInstance`), auxiliary bus deactivation,
//! disjoint input/output planar buffers, stereo-out with `None`/mono input, `frames > max_frames`
//! chunking, and strict reverse-order COM teardown.

pub const STRICT_VST3_PLUGIN_SRC: &str = r#"
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};

const K_RESULT_OK: i32 = 0;
const K_NO_INTERFACE: i32 = -1;
const K_NOT_IMPLEMENTED: i32 = 3;
const FUNKNOWN_IID: [u8; 16] = [
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];
const IHOST_APP_IID: [u8; 16] = [
    0x58, 0xE5, 0x95, 0xCC, 0xDB, 0x2D, 0x49, 0x69,
    0x8B, 0x6A, 0xAF, 0x8C, 0x36, 0xA6, 0x64, 0xE5,
];
const ICOMPONENT_IID: [u8; 16] = [
    0xE8, 0x31, 0xFF, 0x31, 0xF2, 0xD5, 0x43, 0x01,
    0x92, 0x8E, 0xBB, 0xEE, 0x25, 0x69, 0x78, 0x02,
];
const IAUDIOPROC_IID: [u8; 16] = [
    0x42, 0x04, 0x3F, 0x99, 0xB7, 0xDA, 0x45, 0x3C,
    0xA5, 0x69, 0xE7, 0x9D, 0x9A, 0xAE, 0xC3, 0x3D,
];

static FAIL_MODE: AtomicI32 = AtomicI32::new(0);
static MODULE_ENTERED_COUNT: AtomicU32 = AtomicU32::new(0);
static MODULE_EXITED_COUNT: AtomicU32 = AtomicU32::new(0);
static INITIALIZED: AtomicBool = AtomicBool::new(false);
static TERMINATED_COUNT: AtomicU32 = AtomicU32::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static DEACTIVATED_COUNT: AtomicU32 = AtomicU32::new(0);
static HOST_CTX_VERIFIED: AtomicBool = AtomicBool::new(false);
static AUX_IN_DEACTIVATED: AtomicBool = AtomicBool::new(false);
static AUX_OUT_DEACTIVATED: AtomicBool = AtomicBool::new(false);
static ALIAS_OR_OOB_DETECTED: AtomicBool = AtomicBool::new(false);
static MAX_CONFIGURED_BLOCK: AtomicI32 = AtomicI32::new(0);
static MAX_SEEN_BLOCK: AtomicI32 = AtomicI32::new(0);
static EXIT_ORDER_OK: AtomicBool = AtomicBool::new(false);
static LIVE_COM_REFS: AtomicU32 = AtomicU32::new(0);

#[repr(C)]
struct HostAppVtbl {
    query_interface: unsafe extern "system" fn(*mut HostApp, *const [u8; 16], *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut HostApp) -> u32,
    release: unsafe extern "system" fn(*mut HostApp) -> u32,
    get_name: unsafe extern "system" fn(*mut HostApp, *mut [u16; 128]) -> i32,
    create_instance: unsafe extern "system" fn(*mut HostApp, *const [u8; 16], *const [u8; 16], *mut *mut c_void) -> i32,
}
#[repr(C)]
struct HostApp { vtbl: *const HostAppVtbl }

#[repr(C)]
struct BusInfo {
    media_type: i32,
    direction: i32,
    channel_count: i32,
    name: [u16; 128],
    bus_type: i32,
    flags: u32,
}

#[repr(C)]
struct ProcessSetup {
    process_mode: i32,
    symbolic_sample_size: i32,
    max_samples_per_block: i32,
    sample_rate: f64,
}

#[repr(C)]
struct AudioBusBuffers {
    num_channels: i32,
    silence_flags: u64,
    channel_buffers_32: *mut *mut f32,
}

#[repr(C)]
struct ProcessData {
    process_mode: i32,
    symbolic_sample_size: i32,
    num_samples: i32,
    num_inputs: i32,
    num_outputs: i32,
    inputs: *mut AudioBusBuffers,
    outputs: *mut AudioBusBuffers,
    input_param_changes: *mut c_void,
    output_param_changes: *mut c_void,
    input_events: *mut c_void,
    output_events: *mut c_void,
    process_context: *mut c_void,
}

#[repr(C)]
struct PClassInfo {
    cid: [u8; 16],
    cardinality: i32,
    category: [c_char; 32],
    name: [c_char; 64],
}

// SAFETY: VST3 COM `addRef` callback increments atomic reference counter without dereferencing `_this`.
unsafe extern "system" fn com_add_ref(_this: *mut c_void) -> u32 {
    LIVE_COM_REFS.fetch_add(1, Ordering::SeqCst) + 1
}
// SAFETY: VST3 COM `release` callback decrements atomic reference counter without dereferencing `_this`.
unsafe extern "system" fn com_release(_this: *mut c_void) -> u32 {
    LIVE_COM_REFS.fetch_sub(1, Ordering::SeqCst).saturating_sub(1)
}
// SAFETY: VST3 COM `queryInterface` callback; caller supplies valid 16-byte `iid` and writable `obj` out-pointer.
unsafe extern "system" fn com_qi(_this: *mut c_void, iid: *const [u8; 16], obj: *mut *mut c_void) -> i32 {
    // SAFETY: Test fixture COM `queryInterface` reads 16-byte IID and writes out-pointer per VST3 ABI.
    unsafe {
        let g = *iid;
        if g == ICOMPONENT_IID || g == FUNKNOWN_IID {
            LIVE_COM_REFS.fetch_add(1, Ordering::SeqCst);
            *obj = (&raw const COMP_OBJ).cast_mut().cast();
            return K_RESULT_OK;
        }
        if g == IAUDIOPROC_IID {
            if FAIL_MODE.load(Ordering::SeqCst) == 4 {
                *obj = std::ptr::null_mut();
                return K_NO_INTERFACE;
            }
            LIVE_COM_REFS.fetch_add(1, Ordering::SeqCst);
            *obj = (&raw const PROC_OBJ).cast_mut().cast();
            return K_RESULT_OK;
        }
        *obj = std::ptr::null_mut();
        K_NO_INTERFACE
    }
}

// SAFETY: VST3 `IComponent::initialize` callback; caller supplies a valid `IHostApplication` pointer or null.
unsafe extern "system" fn comp_init(_this: *mut c_void, ctx: *mut c_void) -> i32 {
    if FAIL_MODE.load(Ordering::SeqCst) == 2 {
        return 1;
    }
    if ctx.is_null() {
        return 2;
    }
    // SAFETY: `ctx` is non-null and points to the host's valid `IHostApplication` COM vtable.
    unsafe {
        let raw = ctx.cast::<HostApp>();
        let mut unk_out: *mut c_void = std::ptr::null_mut();
        let unk_rc = ((*(*raw).vtbl).query_interface)(raw, &FUNKNOWN_IID, &raw mut unk_out);
        let mut host_out: *mut c_void = std::ptr::null_mut();
        let qi_rc = ((*(*raw).vtbl).query_interface)(raw, &IHOST_APP_IID, &raw mut host_out);
        if unk_rc != K_RESULT_OK || qi_rc != K_RESULT_OK || host_out.is_null() {
            return 2;
        }
        let host = host_out.cast::<HostApp>();
        let add_rc = ((*(*host).vtbl).add_ref)(host);
        let mut name = [0_u16; 128];
        let name_rc = ((*(*host).vtbl).get_name)(host, &raw mut name);
        let expected: Vec<u16> = "tonband".encode_utf16().collect();
        let name_matches = add_rc >= 1
            && name_rc == K_RESULT_OK
            && name[..expected.len()] == expected[..]
            && name[expected.len()] == 0;
        let mut dummy_obj: *mut c_void = ctx;
        let ci_rc = ((*(*host).vtbl).create_instance)(host, &FUNKNOWN_IID, &FUNKNOWN_IID, &raw mut dummy_obj);
        let ci_ok = ci_rc == K_NOT_IMPLEMENTED && dummy_obj.is_null();
        let _r1 = ((*(*host).vtbl).release)(host);
        let _r2 = ((*(*raw).vtbl).release)(raw);
        if !name_matches || !ci_ok {
            return 2;
        }
    }
    HOST_CTX_VERIFIED.store(true, Ordering::SeqCst);
    INITIALIZED.store(true, Ordering::SeqCst);
    K_RESULT_OK
}

// SAFETY: VST3 `IComponent::terminate` callback only updates atomics without dereferencing `_this`.
unsafe extern "system" fn comp_terminate(_this: *mut c_void) -> i32 {
    INITIALIZED.store(false, Ordering::SeqCst);
    TERMINATED_COUNT.fetch_add(1, Ordering::SeqCst);
    K_RESULT_OK
}
// SAFETY: No-op VST3 COM vtable stub that does not dereference pointers.
unsafe extern "system" fn stub_i32_ptr(_this: *mut c_void, _p: *mut c_void) -> i32 { K_RESULT_OK }
// SAFETY: No-op VST3 COM vtable stub taking scalar arguments.
unsafe extern "system" fn stub_i32_i32(_this: *mut c_void, _v: i32) -> i32 { K_RESULT_OK }
// SAFETY: No-op VST3 COM routing stub that does not dereference pointers.
unsafe extern "system" fn stub_routing(_this: *mut c_void, _a: *mut c_void, _b: *mut c_void) -> i32 { K_NOT_IMPLEMENTED }

// SAFETY: Pure VST3 bus-count query taking scalar `media` and `dir` arguments.
unsafe extern "system" fn comp_get_bus_count(_this: *mut c_void, media: i32, dir: i32) -> i32 {
    if media == 0 {
        if dir == 0 || dir == 1 { 2 } else { 0 }
    } else if media == 1 && dir == 0 {
        1
    } else {
        0
    }
}

// SAFETY: VST3 `IComponent::getBusInfo` callback; caller supplies null or writable `BusInfo` pointer.
unsafe extern "system" fn comp_get_bus_info(
    _this: *mut c_void,
    media: i32,
    dir: i32,
    idx: i32,
    info: *mut BusInfo,
) -> i32 {
    if info.is_null() || !(0..2).contains(&idx) {
        return 2;
    }
    // SAFETY: `info` was verified non-null above and points to a caller-allocated `BusInfo`.
    unsafe {
        (*info).media_type = media;
        (*info).direction = dir;
        (*info).channel_count = if media == 0 { 2 } else { 1 };
        (*info).bus_type = if idx == 0 { 0 } else { 1 };
        (*info).flags = if idx == 0 { 1 } else { 0 };
    }
    K_RESULT_OK
}

// SAFETY: VST3 `IComponent::activateBus` callback only updates atomics from scalar arguments.
unsafe extern "system" fn comp_activate_bus(
    _this: *mut c_void,
    media: i32,
    dir: i32,
    idx: i32,
    state: u8,
) -> i32 {
    if media == 0 && idx == 1 && state == 0 {
        if dir == 0 {
            AUX_IN_DEACTIVATED.store(true, Ordering::SeqCst);
        } else {
            AUX_OUT_DEACTIVATED.store(true, Ordering::SeqCst);
        }
    }
    K_RESULT_OK
}

// SAFETY: VST3 `IComponent::setActive` callback only updates atomics from scalar `state`.
unsafe extern "system" fn comp_set_active(_this: *mut c_void, state: u8) -> i32 {
    if state != 0 {
        if FAIL_MODE.load(Ordering::SeqCst) == 3 {
            return 1;
        }
        ACTIVE.store(true, Ordering::SeqCst);
    } else {
        ACTIVE.store(false, Ordering::SeqCst);
        DEACTIVATED_COUNT.fetch_add(1, Ordering::SeqCst);
    }
    K_RESULT_OK
}

// SAFETY: No-op VST3 `IAudioProcessor::setBusArrangements` stub.
unsafe extern "system" fn proc_set_bus_arr(_t: *mut c_void, _i: *mut c_void, _ni: i32, _o: *mut c_void, _no: i32) -> i32 { K_RESULT_OK }
// SAFETY: No-op VST3 `IAudioProcessor::getBusArrangement` stub.
unsafe extern "system" fn proc_get_bus_arr(_t: *mut c_void, _d: i32, _i: i32, _a: *mut c_void) -> i32 { K_RESULT_OK }
// SAFETY: Pure VST3 `IAudioProcessor` zero-latency/tail stub.
unsafe extern "system" fn proc_u32(_t: *mut c_void) -> u32 { 0 }
// SAFETY: VST3 `IAudioProcessor::setupProcessing` callback; caller passes null or valid `ProcessSetup` pointer.
unsafe extern "system" fn proc_setup(_t: *mut c_void, setup: *mut ProcessSetup) -> i32 {
    if setup.is_null() { return 2; }
    // SAFETY: `setup` was verified non-null above.
    MAX_CONFIGURED_BLOCK.store(unsafe { (*setup).max_samples_per_block }, Ordering::SeqCst);
    K_RESULT_OK
}
// SAFETY: No-op VST3 `IAudioProcessor::setProcessing` stub.
unsafe extern "system" fn proc_set_processing(_t: *mut c_void, _state: u8) -> i32 { K_RESULT_OK }

// SAFETY: VST3 `IAudioProcessor::process` callback; caller passes a valid `ProcessData` pointer.
unsafe extern "system" fn proc_process(_t: *mut c_void, data: *mut ProcessData) -> i32 {
    // SAFETY: `data` and its non-aliasing audio bus buffers are validated before sample indexing.
    unsafe {
        let d = &*data;
        let n = d.num_samples;
        if n > MAX_SEEN_BLOCK.load(Ordering::SeqCst) {
            MAX_SEEN_BLOCK.store(n, Ordering::SeqCst);
        }
        if n > MAX_CONFIGURED_BLOCK.load(Ordering::SeqCst)
            || d.inputs.is_null()
            || d.outputs.is_null()
            || std::ptr::eq(d.inputs, d.outputs)
        {
            ALIAS_OR_OOB_DETECTED.store(true, Ordering::SeqCst);
            return 1;
        }
        let in_bus = &*d.inputs;
        let out_bus = &*d.outputs;
        if in_bus.num_channels != 2 || out_bus.num_channels != 2 {
            ALIAS_OR_OOB_DETECTED.store(true, Ordering::SeqCst);
            return 1;
        }
        let in_l = *in_bus.channel_buffers_32.add(0);
        let in_r = *in_bus.channel_buffers_32.add(1);
        let out_l = *out_bus.channel_buffers_32.add(0);
        let out_r = *out_bus.channel_buffers_32.add(1);
        if in_l == out_l || in_l == out_r || in_r == out_l || in_r == out_r || out_l == out_r {
            ALIAS_OR_OOB_DETECTED.store(true, Ordering::SeqCst);
            return 1;
        }
        for i in 0..(n as usize) {
            // Write sentinel to output BEFORE reading input to detect any pointer/buffer aliasing.
            *out_l.add(i) = 99.0;
            *out_r.add(i) = -99.0;
            let il = *in_l.add(i);
            let ir = *in_r.add(i);
            if il.abs() > 10.0 || ir.abs() > 10.0 {
                ALIAS_OR_OOB_DETECTED.store(true, Ordering::SeqCst);
                return 1;
            }
            *out_l.add(i) = 0.25 + 0.5 * il;
            *out_r.add(i) = -0.35 + 0.5 * ir;
        }
    }
    K_RESULT_OK
}

#[repr(C)]
struct CompVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const [u8; 16], *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    init: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    term: unsafe extern "system" fn(*mut c_void) -> i32,
    get_ctrl: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    set_io: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    get_bus_count: unsafe extern "system" fn(*mut c_void, i32, i32) -> i32,
    get_bus_info: unsafe extern "system" fn(*mut c_void, i32, i32, i32, *mut BusInfo) -> i32,
    get_routing: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32,
    activate_bus: unsafe extern "system" fn(*mut c_void, i32, i32, i32, u8) -> i32,
    set_active: unsafe extern "system" fn(*mut c_void, u8) -> i32,
    set_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    get_state: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
}
#[repr(C)]
struct ProcVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const [u8; 16], *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    set_bus_arr: unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut c_void, i32) -> i32,
    get_bus_arr: unsafe extern "system" fn(*mut c_void, i32, i32, *mut c_void) -> i32,
    can_sample: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    get_lat: unsafe extern "system" fn(*mut c_void) -> u32,
    setup: unsafe extern "system" fn(*mut c_void, *mut ProcessSetup) -> i32,
    set_proc: unsafe extern "system" fn(*mut c_void, u8) -> i32,
    process: unsafe extern "system" fn(*mut c_void, *mut ProcessData) -> i32,
    get_tail: unsafe extern "system" fn(*mut c_void) -> u32,
}
#[repr(C)]
struct FactoryVtbl {
    qi: unsafe extern "system" fn(*mut c_void, *const [u8; 16], *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_info: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
    count: unsafe extern "system" fn(*mut c_void) -> i32,
    class_info: unsafe extern "system" fn(*mut c_void, i32, *mut PClassInfo) -> i32,
    create: unsafe extern "system" fn(*mut c_void, *const [u8; 16], *const [u8; 16], *mut *mut c_void) -> i32,
}

#[repr(C)] struct StaticCom<V: 'static> { vtbl: &'static V }
// SAFETY: `StaticCom<V>` holds only an immutable `'static` reference to a `Sync` vtable.
unsafe impl<V: Sync + 'static> Sync for StaticCom<V> {}

static COMP_VTBL: CompVtbl = CompVtbl {
    qi: com_qi, add_ref: com_add_ref, release: com_release,
    init: comp_init, term: comp_terminate, get_ctrl: stub_i32_ptr, set_io: stub_i32_i32,
    get_bus_count: comp_get_bus_count, get_bus_info: comp_get_bus_info, get_routing: stub_routing,
    activate_bus: comp_activate_bus, set_active: comp_set_active, set_state: stub_i32_ptr, get_state: stub_i32_ptr,
};
static PROC_VTBL: ProcVtbl = ProcVtbl {
    qi: com_qi, add_ref: com_add_ref, release: com_release,
    set_bus_arr: proc_set_bus_arr, get_bus_arr: proc_get_bus_arr, can_sample: stub_i32_i32,
    get_lat: proc_u32, setup: proc_setup, set_proc: proc_set_processing, process: proc_process, get_tail: proc_u32,
};

// SAFETY: VST3 `IPluginFactory::countClasses` callback returning constant class count.
unsafe extern "system" fn fac_count(_t: *mut c_void) -> i32 { 1 }
// SAFETY: VST3 `IPluginFactory::getClassInfo` callback; caller passes null or writable `PClassInfo`.
unsafe extern "system" fn fac_class_info(_t: *mut c_void, idx: i32, info: *mut PClassInfo) -> i32 {
    if idx != 0 || info.is_null() { return 2; }
    let cat = b"Audio Module Class\0";
    // SAFETY: `info` is non-null and `cat.len() <= info.category.len()`.
    unsafe {
        for (i, &b) in cat.iter().enumerate() {
            (*info).category[i] = b as c_char;
        }
    }
    K_RESULT_OK
}
// SAFETY: VST3 `IPluginFactory::createInstance` callback; caller supplies valid `iid` and writable `obj`.
unsafe extern "system" fn fac_create(_t: *mut c_void, _cid: *const [u8; 16], iid: *const [u8; 16], obj: *mut *mut c_void) -> i32 {
    // SAFETY: Delegates to `com_qi` with caller-supplied `iid` and `obj`.
    unsafe { com_qi(std::ptr::null_mut(), iid, obj) }
}
static FAC_VTBL: FactoryVtbl = FactoryVtbl {
    qi: com_qi, add_ref: com_add_ref, release: com_release,
    get_info: stub_i32_ptr, count: fac_count, class_info: fac_class_info, create: fac_create,
};

static COMP_OBJ: StaticCom<CompVtbl> = StaticCom { vtbl: &COMP_VTBL };
static PROC_OBJ: StaticCom<ProcVtbl> = StaticCom { vtbl: &PROC_VTBL };
static FAC_OBJ: StaticCom<FactoryVtbl> = StaticCom { vtbl: &FAC_VTBL };

#[cfg(not(target_os = "macos"))]
// SAFETY: Exported VST3 Linux/Windows module entry symbol in isolated test cdylib.
#[unsafe(no_mangle)]
pub extern "C" fn ModuleEntry(handle: *mut c_void) -> bool {
    if FAIL_MODE.load(Ordering::SeqCst) == 1 || handle.is_null() {
        return false;
    }
    MODULE_ENTERED_COUNT.fetch_add(1, Ordering::SeqCst);
    true
}

#[cfg(not(target_os = "macos"))]
// SAFETY: Exported VST3 Linux/Windows module exit symbol in isolated test cdylib.
#[unsafe(no_mangle)]
pub extern "C" fn ModuleExit() -> bool {
    let clean = !ACTIVE.load(Ordering::SeqCst)
        && !INITIALIZED.load(Ordering::SeqCst)
        && LIVE_COM_REFS.load(Ordering::SeqCst) == 0;
    EXIT_ORDER_OK.store(clean, Ordering::SeqCst);
    MODULE_EXITED_COUNT.fetch_add(1, Ordering::SeqCst);
    true
}

#[cfg(target_os = "macos")]
// SAFETY: Exported VST3 macOS bundle entry symbol in isolated test cdylib.
#[unsafe(no_mangle)]
pub extern "C" fn bundleEntry(_bundle: *mut c_void) -> bool {
    if FAIL_MODE.load(Ordering::SeqCst) == 1 {
        return false;
    }
    MODULE_ENTERED_COUNT.fetch_add(1, Ordering::SeqCst);
    true
}

#[cfg(target_os = "macos")]
// SAFETY: Exported VST3 macOS bundle exit symbol in isolated test cdylib.
#[unsafe(no_mangle)]
pub extern "C" fn bundleExit() -> bool {
    let clean = !ACTIVE.load(Ordering::SeqCst)
        && !INITIALIZED.load(Ordering::SeqCst)
        && LIVE_COM_REFS.load(Ordering::SeqCst) == 0;
    EXIT_ORDER_OK.store(clean, Ordering::SeqCst);
    MODULE_EXITED_COUNT.fetch_add(1, Ordering::SeqCst);
    true
}

// SAFETY: Exported VST3 `GetPluginFactory` symbol in isolated test cdylib.
#[unsafe(no_mangle)]
pub extern "system" fn GetPluginFactory() -> *mut c_void {
    if MODULE_ENTERED_COUNT.load(Ordering::SeqCst) == 0 {
        return std::ptr::null_mut();
    }
    LIVE_COM_REFS.fetch_add(1, Ordering::SeqCst);
    (&raw const FAC_OBJ).cast_mut().cast()
}

// SAFETY: Exported test-control reset symbol in isolated test cdylib.
#[unsafe(no_mangle)]
pub extern "C" fn vst3_test_reset(fail_mode: i32) {
    FAIL_MODE.store(fail_mode, Ordering::SeqCst);
    MODULE_ENTERED_COUNT.store(0, Ordering::SeqCst);
    MODULE_EXITED_COUNT.store(0, Ordering::SeqCst);
    INITIALIZED.store(false, Ordering::SeqCst);
    TERMINATED_COUNT.store(0, Ordering::SeqCst);
    ACTIVE.store(false, Ordering::SeqCst);
    DEACTIVATED_COUNT.store(0, Ordering::SeqCst);
    HOST_CTX_VERIFIED.store(false, Ordering::SeqCst);
    AUX_IN_DEACTIVATED.store(false, Ordering::SeqCst);
    AUX_OUT_DEACTIVATED.store(false, Ordering::SeqCst);
    ALIAS_OR_OOB_DETECTED.store(false, Ordering::SeqCst);
    MAX_CONFIGURED_BLOCK.store(0, Ordering::SeqCst);
    MAX_SEEN_BLOCK.store(0, Ordering::SeqCst);
    EXIT_ORDER_OK.store(false, Ordering::SeqCst);
    LIVE_COM_REFS.store(0, Ordering::SeqCst);
}

// SAFETY: Exported test-telemetry readback symbol in isolated test cdylib.
#[unsafe(no_mangle)]
pub extern "C" fn vst3_test_read(out: *mut u32) {
    // SAFETY: Test harness passes a valid `[u32; 11]` buffer pointer.
    unsafe {
        *out.add(0) = MODULE_ENTERED_COUNT.load(Ordering::SeqCst);
        *out.add(1) = MODULE_EXITED_COUNT.load(Ordering::SeqCst);
        *out.add(2) = u32::from(HOST_CTX_VERIFIED.load(Ordering::SeqCst));
        *out.add(3) = u32::from(AUX_IN_DEACTIVATED.load(Ordering::SeqCst));
        *out.add(4) = u32::from(AUX_OUT_DEACTIVATED.load(Ordering::SeqCst));
        *out.add(5) = u32::from(ALIAS_OR_OOB_DETECTED.load(Ordering::SeqCst));
        *out.add(6) = MAX_SEEN_BLOCK.load(Ordering::SeqCst) as u32;
        *out.add(7) = TERMINATED_COUNT.load(Ordering::SeqCst);
        *out.add(8) = DEACTIVATED_COUNT.load(Ordering::SeqCst);
        *out.add(9) = u32::from(EXIT_ORDER_OK.load(Ordering::SeqCst));
        *out.add(10) = LIVE_COM_REFS.load(Ordering::SeqCst);
    }
}
"#;
