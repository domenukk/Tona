//! Static `IHostApplication` COM implementation, platform VST3 module entry/exit lifecycle
//! wrapper, and separate pre-allocated multi-bus sample/pointer buffers for [`super::Vst3Node`].

use std::ffi::c_void;

use libloading::Library;
use vst3::{
    ComPtr,
    Steinberg::{
        FUnknown, FUnknown_iid, TBool, TUID,
        Vst::{
            AudioBusBuffers, AudioBusBuffers__type0, BusDirections_, BusInfo, BusTypes_,
            IComponent, IComponentTrait, IHostApplication_iid, MediaTypes_, String128, TChar,
        },
        kInvalidArgument, kNoInterface, kNotImplemented, kResultOk, tresult,
    },
};

use crate::graph::buffers::audio_buffer::AudioBuffer;

pub(super) const VST3_FALSE: TBool = 0;
pub(super) const VST3_TRUE: TBool = 1;

/// Converts a platform-dependent VST3 C enum value (`i32` on MSVC, `u32` on SysV/Darwin)
/// into the `i32` ABI value expected by Steinberg COM methods without trivial casts.
pub(super) trait Vst3EnumI32 {
    fn into_i32(self) -> i32;
}

impl Vst3EnumI32 for i32 {
    #[inline]
    fn into_i32(self) -> i32 {
        self
    }
}

impl Vst3EnumI32 for u32 {
    #[inline]
    fn into_i32(self) -> i32 {
        i32::from_ne_bytes(self.to_ne_bytes())
    }
}

/// Converts a VST3 C enum constant into the `i32` ABI parameter expected by Steinberg COM APIs.
#[inline]
#[must_use]
pub(super) fn vst3_i32(value: impl Vst3EnumI32) -> i32 {
    value.into_i32()
}

/// Maximum number of VST3 audio buses tracked per direction (`kInput` / `kOutput`).
pub(super) const MAX_VST3_BUSES: usize = 16;
/// Upper sanity bound on channels per single VST3 audio bus.
pub(super) const MAX_VST3_BUS_CHANNELS: usize = 64;
/// Default stereo channel count used when a minimal plugin leaves `BusInfo::channelCount` as `0`.
pub(super) const DEFAULT_MAIN_BUS_CHANNELS: usize = 2;

const STATIC_COM_REFCOUNT: u32 = 1;
const ALL_CHANNELS_SILENT_FLAGS: u64 = u64::MAX;
const STRING128_CAPACITY: usize = 128;
const HOST_APP_NAME_ASCII: &[u8] = b"tonband";

#[cfg(all(unix, not(target_os = "macos")))]
const UNIX_MODULE_ENTRY_SYMBOL: &[u8] = b"ModuleEntry\0";
#[cfg(all(unix, not(target_os = "macos")))]
const UNIX_MODULE_EXIT_SYMBOL: &[u8] = b"ModuleExit\0";

#[cfg(target_os = "macos")]
const MACOS_BUNDLE_ENTRY_SYMBOL: &[u8] = b"bundleEntry\0";
#[cfg(target_os = "macos")]
const MACOS_BUNDLE_EXIT_SYMBOL: &[u8] = b"bundleExit\0";

#[cfg(target_os = "windows")]
const WINDOWS_INIT_DLL_SYMBOL: &[u8] = b"InitDll\0";
#[cfg(target_os = "windows")]
const WINDOWS_EXIT_DLL_SYMBOL: &[u8] = b"ExitDll\0";

#[repr(C)]
struct HostApplicationVtbl {
    query_interface: unsafe extern "system" fn(
        *mut HostApplicationCom,
        *const TUID,
        *mut *mut c_void,
    ) -> tresult,
    add_ref: unsafe extern "system" fn(*mut HostApplicationCom) -> u32,
    release: unsafe extern "system" fn(*mut HostApplicationCom) -> u32,
    get_name: unsafe extern "system" fn(*mut HostApplicationCom, *mut String128) -> tresult,
    create_instance: unsafe extern "system" fn(
        *mut HostApplicationCom,
        *const TUID,
        *const TUID,
        *mut *mut c_void,
    ) -> tresult,
}

#[repr(C)]
struct HostApplicationCom {
    vtbl: *const HostApplicationVtbl,
}

struct SyncHostApplication(HostApplicationCom);

// SAFETY: `HostApplicationCom` stores only an immutable pointer to `HOST_APP_VTBL` with zero
// mutable state; every COM vtable function is stateless, re-entrant, and unwind-guarded.
unsafe impl Sync for SyncHostApplication {}

// SAFETY: VST3 COM `FUnknown::queryInterface` callback; pointers follow VST3 COM ABI preconditions.
unsafe extern "system" fn host_query_interface(
    this: *mut HostApplicationCom,
    iid: *const TUID,
    obj: *mut *mut c_void,
) -> tresult {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if obj.is_null() {
            return kInvalidArgument;
        }
        if this.is_null() || iid.is_null() {
            // SAFETY: `obj` was verified non-null above.
            unsafe {
                *obj = std::ptr::null_mut();
            }
            return kInvalidArgument;
        }
        // SAFETY: `iid` is a valid non-null pointer to a 16-byte `TUID` per VST3 COM contract.
        let requested = unsafe { &*iid };
        if requested == &FUnknown_iid || requested == &IHostApplication_iid {
            // SAFETY: `obj` is a valid non-null out-pointer; `this` points to the `'static` host singleton.
            unsafe {
                *obj = this.cast::<c_void>();
            }
            return kResultOk;
        }
        // SAFETY: `obj` is a valid non-null out-pointer per VST3 COM contract.
        unsafe {
            *obj = std::ptr::null_mut();
        }
        kNoInterface
    }))
    .unwrap_or(kNoInterface)
}

// SAFETY: Stateless `'static` VST3 COM `FUnknown::addRef` callback; does not dereference `_this`.
const unsafe extern "system" fn host_add_ref(_this: *mut HostApplicationCom) -> u32 {
    STATIC_COM_REFCOUNT
}

// SAFETY: Stateless `'static` VST3 COM `FUnknown::release` callback; does not dereference `_this`.
const unsafe extern "system" fn host_release(_this: *mut HostApplicationCom) -> u32 {
    STATIC_COM_REFCOUNT
}

// SAFETY: VST3 COM `IHostApplication::getName` callback; `name` is null-checked or valid `String128`.
unsafe extern "system" fn host_get_name(
    _this: *mut HostApplicationCom,
    name: *mut String128,
) -> tresult {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if name.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `name` points to a writable `String128` (`[TChar; 128]`) per `IHostApplication::getName`.
        let dst = unsafe { &mut *name };
        dst.fill(0);
        let copy_len = HOST_APP_NAME_ASCII
            .len()
            .min(STRING128_CAPACITY.saturating_sub(1));
        for (slot, &byte) in dst
            .iter_mut()
            .zip(HOST_APP_NAME_ASCII.iter())
            .take(copy_len)
        {
            *slot = TChar::from(byte);
        }
        dst[copy_len] = 0;
        kResultOk
    }))
    .unwrap_or(kInvalidArgument)
}

// SAFETY: VST3 COM `IHostApplication::createInstance` callback; `obj` is null-checked before write.
unsafe extern "system" fn host_create_instance(
    _this: *mut HostApplicationCom,
    _cid: *const TUID,
    _iid: *const TUID,
    obj: *mut *mut c_void,
) -> tresult {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if !obj.is_null() {
            // SAFETY: `obj` is non-null; clear out-pointer before returning `kNotImplemented`.
            unsafe {
                *obj = std::ptr::null_mut();
            }
        }
        kNotImplemented
    }))
    .unwrap_or(kNotImplemented)
}

static HOST_APP_VTBL: HostApplicationVtbl = HostApplicationVtbl {
    query_interface: host_query_interface,
    add_ref: host_add_ref,
    release: host_release,
    get_name: host_get_name,
    create_instance: host_create_instance,
};

static STATIC_HOST_APP: SyncHostApplication = SyncHostApplication(HostApplicationCom {
    vtbl: &raw const HOST_APP_VTBL,
});

/// Returns a `'static` VST3 `FUnknown*` pointer backed by our stateless `IHostApplication` object.
#[must_use]
pub(super) fn static_host_context_ptr() -> *mut FUnknown {
    (&raw const STATIC_HOST_APP.0).cast_mut().cast::<FUnknown>()
}

/// RAII wrapper around a dynamically loaded VST3 shared library ensuring optional platform
/// module entry/exit hooks (`ModuleEntry`/`ModuleExit`, `bundleEntry`/`bundleExit`,
/// `InitDll`/`ExitDll`) execute strictly symmetrically before `dlclose`/`FreeLibrary`.
pub(super) struct LoadedVst3Library {
    library: Option<Library>,
    module_entered: bool,
}

impl LoadedVst3Library {
    /// Loads `path` and invokes the optional platform VST3 module entry point if exported.
    pub(super) fn open(path: &str) -> Result<Self, String> {
        // SAFETY: Dynamic loading maps and runs plugin shared-library initialization code from
        // the caller-supplied VST3 library path.
        let lib = unsafe { Library::new(path) }.map_err(|err| err.to_string())?;
        let (lib, module_entered) = enter_platform_vst3_module(lib)?;
        Ok(Self {
            library: Some(lib),
            module_entered,
        })
    }

    #[must_use]
    pub(super) const fn library(&self) -> Option<&Library> {
        self.library.as_ref()
    }

    #[must_use]
    pub(super) const fn module_entered(&self) -> bool {
        self.module_entered
    }
}

impl Drop for LoadedVst3Library {
    fn drop(&mut self) {
        if self.module_entered {
            self.module_entered = false;
            if let Some(ref lib) = self.library {
                exit_platform_vst3_module(lib);
            }
        }
        drop(self.library.take());
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn enter_platform_vst3_module(lib: Library) -> Result<(Library, bool), String> {
    let unix_lib = libloading::os::unix::Library::from(lib);
    let raw_handle = unix_lib.into_raw();
    // SAFETY: `raw_handle` was yielded immediately above by `into_raw` with ownership transferred
    // back to a single `Library` instance here so it will still be `dlclose`d on drop/error.
    let lib = Library::from(unsafe { libloading::os::unix::Library::from_raw(raw_handle) });

    // SAFETY: Probing optional Steinberg Linux/Unix entry `bool ModuleEntry(void*)`.
    let maybe_entry =
        unsafe { lib.get::<unsafe extern "C" fn(*mut c_void) -> bool>(UNIX_MODULE_ENTRY_SYMBOL) };
    match maybe_entry {
        Ok(entry_fn) => {
            // SAFETY: Invoking exported VST3 `ModuleEntry` with the library's `dlopen` handle.
            let ok = unsafe { entry_fn(raw_handle) };
            if !ok {
                return Err(String::from("VST3 ModuleEntry returned false"));
            }
            Ok((lib, true))
        }
        Err(lookup_err) => {
            crate::logging::debug!("Optional VST3 ModuleEntry not exported: {lookup_err}");
            Ok((lib, false))
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn exit_platform_vst3_module(lib: &Library) {
    // SAFETY: Probing optional Steinberg Linux/Unix teardown `bool ModuleExit(void)`.
    match unsafe { lib.get::<unsafe extern "C" fn() -> bool>(UNIX_MODULE_EXIT_SYMBOL) } {
        Ok(exit_fn) => {
            // SAFETY: Called once after all COM interfaces are terminated and released, before `dlclose`.
            let ok = unsafe { exit_fn() };
            if !ok {
                crate::logging::warn!("VST3 ModuleExit returned false");
            }
        }
        Err(lookup_err) => {
            crate::logging::debug!("Optional VST3 ModuleExit not exported: {lookup_err}");
        }
    }
}

#[cfg(target_os = "macos")]
fn enter_platform_vst3_module(lib: Library) -> Result<(Library, bool), String> {
    // SAFETY: Probing optional Steinberg macOS entry `bool bundleEntry(CFBundleRef)`.
    let maybe_entry =
        unsafe { lib.get::<unsafe extern "C" fn(*mut c_void) -> bool>(MACOS_BUNDLE_ENTRY_SYMBOL) };
    match maybe_entry {
        Ok(entry_fn) => {
            // SAFETY: Calling exported `bundleEntry` with null bundle handle for direct dylib loads.
            let ok = unsafe { entry_fn(std::ptr::null_mut()) };
            if !ok {
                return Err(String::from("VST3 bundleEntry returned false"));
            }
            Ok((lib, true))
        }
        Err(lookup_err) => {
            crate::logging::debug!("Optional VST3 bundleEntry not exported: {lookup_err}");
            Ok((lib, false))
        }
    }
}

#[cfg(target_os = "macos")]
fn exit_platform_vst3_module(lib: &Library) {
    // SAFETY: Probing optional Steinberg macOS teardown `bool bundleExit(void)`.
    match unsafe { lib.get::<unsafe extern "C" fn() -> bool>(MACOS_BUNDLE_EXIT_SYMBOL) } {
        Ok(exit_fn) => {
            // SAFETY: Called once after all COM interfaces are released and before unloading the dylib.
            let ok = unsafe { exit_fn() };
            if !ok {
                crate::logging::warn!("VST3 bundleExit returned false");
            }
        }
        Err(lookup_err) => {
            crate::logging::debug!("Optional VST3 bundleExit not exported: {lookup_err}");
        }
    }
}

#[cfg(target_os = "windows")]
fn enter_platform_vst3_module(lib: Library) -> Result<(Library, bool), String> {
    // SAFETY: Probing optional Steinberg Windows entry `bool InitDll(void)`.
    let maybe_entry = unsafe { lib.get::<unsafe extern "C" fn() -> bool>(WINDOWS_INIT_DLL_SYMBOL) };
    match maybe_entry {
        Ok(init_fn) => {
            // SAFETY: Calling exported `InitDll` once immediately after `LoadLibrary`.
            let ok = unsafe { init_fn() };
            if !ok {
                return Err(String::from("VST3 InitDll returned false"));
            }
            Ok((lib, true))
        }
        Err(lookup_err) => {
            crate::logging::debug!("Optional VST3 InitDll not exported: {lookup_err}");
            Ok((lib, false))
        }
    }
}

#[cfg(target_os = "windows")]
fn exit_platform_vst3_module(lib: &Library) {
    // SAFETY: Probing optional Steinberg Windows teardown `bool ExitDll(void)`.
    match unsafe { lib.get::<unsafe extern "C" fn() -> bool>(WINDOWS_EXIT_DLL_SYMBOL) } {
        Ok(exit_fn) => {
            // SAFETY: Called once after all COM interfaces are released and before `FreeLibrary`.
            let ok = unsafe { exit_fn() };
            if !ok {
                crate::logging::warn!("VST3 ExitDll returned false");
            }
        }
        Err(lookup_err) => {
            crate::logging::debug!("Optional VST3 ExitDll not exported: {lookup_err}");
        }
    }
}

#[cfg(not(any(unix, target_os = "windows")))]
fn enter_platform_vst3_module(lib: Library) -> Result<(Library, bool), String> {
    Ok((lib, false))
}

#[cfg(not(any(unix, target_os = "windows")))]
fn exit_platform_vst3_module(_lib: &Library) {}

/// Pre-allocated planar storage and stable channel-pointer table for a single VST3 audio bus.
pub(super) struct Vst3BusStorage {
    pub(super) active: bool,
    pub(super) reported_channels: usize,
    pub(super) channels: Vec<Vec<f32>>,
    pub(super) channel_ptrs: Vec<*mut f32>,
}

// SAFETY: Every pointer in `channel_ptrs` references an exclusively owned `Vec<f32>` in `channels`.
unsafe impl Send for Vst3BusStorage {}
// SAFETY: Shared `&self` accessors never mutate `channel_ptrs` or `channels`.
unsafe impl Sync for Vst3BusStorage {}

impl Vst3BusStorage {
    fn new_active(reported_channels: usize, alloc_channels: usize, max_frames: usize) -> Self {
        let mut channels = Vec::with_capacity(alloc_channels);
        let mut channel_ptrs = Vec::with_capacity(alloc_channels);
        for _ in 0..alloc_channels {
            let mut buf = vec![0.0_f32; max_frames];
            channel_ptrs.push(buf.as_mut_ptr());
            channels.push(buf);
        }
        Self {
            active: true,
            reported_channels,
            channels,
            channel_ptrs,
        }
    }

    const fn new_inactive() -> Self {
        Self {
            active: false,
            reported_channels: 0,
            channels: Vec::new(),
            channel_ptrs: Vec::new(),
        }
    }
}

/// Separate pre-allocated VST3 `AudioBusBuffers` table for one direction (`kInput` or `kOutput`).
#[derive(Default)]
pub(super) struct Vst3AudioBusSet {
    pub(super) buses: Vec<Vst3BusStorage>,
    pub(super) ffi_buffers: Vec<AudioBusBuffers>,
    pub(super) primary_bus_idx: Option<usize>,
}

// SAFETY: Every pointer stored inside `channel_ptrs` and `ffi_buffers` points strictly into the
// heap allocations of `channels` / `channel_ptrs` exclusively owned by this `Vst3AudioBusSet`.
unsafe impl Send for Vst3AudioBusSet {}
// SAFETY: Shared `&self` accessors never mutate the owned channel buffers or pointer tables.
unsafe impl Sync for Vst3AudioBusSet {}

impl Vst3AudioBusSet {
    /// Queries `IComponent::getBusCount` / `getBusInfo` for `direction`, activates the main bus,
    /// deactivates unused auxiliary buses (or allocates scratch buffers if a plugin rejects
    /// deactivation), and pre-allocates all channel buffers and pointer tables for `max_frames`.
    ///
    /// # Safety
    /// `comp` must be a valid, initialized `IComponent` in the inactive state.
    pub(super) unsafe fn configure(
        &mut self,
        comp: &ComPtr<IComponent>,
        direction: i32,
        max_frames: usize,
    ) -> Result<(), String> {
        self.buses.clear();
        self.ffi_buffers.clear();
        self.primary_bus_idx = None;

        let audio_media = vst3_i32(MediaTypes_::kAudio);
        let main_type = vst3_i32(BusTypes_::kMain);
        // SAFETY: `comp` is a valid initialized `IComponent`.
        let raw_count = unsafe { comp.getBusCount(audio_media, direction) };
        if raw_count <= 0 {
            return Ok(());
        }
        let total_count = raw_count as usize;
        let tracked_count = total_count.min(MAX_VST3_BUSES);
        self.buses.reserve(tracked_count);
        self.ffi_buffers.reserve(tracked_count);

        for idx in 0..total_count {
            // SAFETY: `BusInfo` is a plain `#[repr(C)]` struct valid when zero-initialized.
            let mut info: BusInfo = unsafe { std::mem::zeroed() };
            // SAFETY: `comp` is valid and `idx < raw_count`.
            let info_rc =
                unsafe { comp.getBusInfo(audio_media, direction, idx as i32, &raw mut info) };
            let reported_ch = if info_rc == kResultOk && info.channelCount > 0 {
                info.channelCount as usize
            } else {
                0
            };
            let is_primary_main = idx < MAX_VST3_BUSES
                && self.primary_bus_idx.is_none()
                && (info_rc != kResultOk || info.busType == main_type);

            if is_primary_main {
                if reported_ch > MAX_VST3_BUS_CHANNELS {
                    return Err(format!(
                        "VST3 main audio bus {idx} requests {reported_ch} channels (max {MAX_VST3_BUS_CHANNELS})"
                    ));
                }
                // SAFETY: Activating the primary main audio bus before `setActive(1)`.
                let act_rc =
                    unsafe { comp.activateBus(audio_media, direction, idx as i32, VST3_TRUE) };
                if act_rc != kResultOk {
                    return Err(format!(
                        "VST3 activateBus(main, index={idx}) failed with status {act_rc}"
                    ));
                }
                let alloc_ch = if reported_ch > 0 {
                    reported_ch
                } else {
                    DEFAULT_MAIN_BUS_CHANNELS
                };
                self.buses.push(Vst3BusStorage::new_active(
                    reported_ch,
                    alloc_ch,
                    max_frames,
                ));
                self.primary_bus_idx = Some(idx);
            } else {
                // SAFETY: Explicitly deactivating unused auxiliary/secondary audio bus.
                let deact_rc =
                    unsafe { comp.activateBus(audio_media, direction, idx as i32, VST3_FALSE) };
                if idx < MAX_VST3_BUSES {
                    if deact_rc != kResultOk && reported_ch > 0 {
                        if reported_ch > MAX_VST3_BUS_CHANNELS {
                            return Err(format!(
                                "VST3 non-deactivatable aux bus {idx} requests {reported_ch} channels (max {MAX_VST3_BUS_CHANNELS})"
                            ));
                        }
                        self.buses.push(Vst3BusStorage::new_active(
                            reported_ch,
                            reported_ch,
                            max_frames,
                        ));
                    } else {
                        self.buses.push(Vst3BusStorage::new_inactive());
                    }
                } else if deact_rc != kResultOk && reported_ch > 0 {
                    return Err(format!(
                        "VST3 plugin refused to deactivate bus {idx} beyond MAX_VST3_BUSES ({MAX_VST3_BUSES})"
                    ));
                }
            }
        }

        for bus in &mut self.buses {
            let (num_channels, silence_flags, ptrs) = if bus.active && !bus.channel_ptrs.is_empty()
            {
                (
                    bus.channel_ptrs.len() as i32,
                    0_u64,
                    bus.channel_ptrs.as_mut_ptr(),
                )
            } else {
                (0_i32, ALL_CHANNELS_SILENT_FLAGS, std::ptr::null_mut())
            };
            self.ffi_buffers.push(AudioBusBuffers {
                numChannels: num_channels,
                silenceFlags: silence_flags,
                __field0: AudioBusBuffers__type0 {
                    channelBuffers32: ptrs,
                },
            });
        }
        Ok(())
    }

    #[must_use]
    pub(super) const fn ffi_ptr_and_len(&mut self) -> (*mut AudioBusBuffers, i32) {
        if self.ffi_buffers.is_empty() {
            (std::ptr::null_mut(), 0)
        } else {
            (self.ffi_buffers.as_mut_ptr(), self.ffi_buffers.len() as i32)
        }
    }

    /// Fills input bus channel buffers for `[frame_offset..frame_offset + chunk_frames]` with zero
    /// heap allocations and strict bounds checks against `source`.
    pub(super) fn stage_input_chunk(
        &mut self,
        source: Option<(&[f32], usize, usize, f32)>,
        frame_offset: usize,
        chunk_frames: usize,
    ) {
        let primary = self.primary_bus_idx;
        for (bus_idx, (bus, ffi)) in self
            .buses
            .iter_mut()
            .zip(self.ffi_buffers.iter_mut())
            .enumerate()
        {
            if !bus.active {
                ffi.silenceFlags = ALL_CHANNELS_SILENT_FLAGS;
                continue;
            }
            let mut silence_mask = 0_u64;
            let use_source = Some(bus_idx) == primary;
            for (ch_idx, ch_buf) in bus.channels.iter_mut().enumerate() {
                let dst = &mut ch_buf[..chunk_frames];
                if use_source
                    && let Some((src_raw, src_channels, src_frames, gain)) = source
                    && src_channels > 0
                    && ch_idx < src_channels
                    && gain != 0.0
                {
                    let mut all_zero = true;
                    for (i, slot) in dst.iter_mut().enumerate() {
                        let src_frame = frame_offset + i;
                        let val = if src_frame < src_frames
                            && let Some(&raw_sample) =
                                src_raw.get(src_frame * src_channels + ch_idx)
                        {
                            raw_sample * gain
                        } else {
                            0.0
                        };
                        *slot = val;
                        if val != 0.0 {
                            all_zero = false;
                        }
                    }
                    if all_zero && ch_idx < (u64::BITS as usize) {
                        silence_mask |= 1_u64 << ch_idx;
                    }
                } else {
                    dst.fill(0.0);
                    if ch_idx < (u64::BITS as usize) {
                        silence_mask |= 1_u64 << ch_idx;
                    }
                }
            }
            ffi.silenceFlags = silence_mask;
        }
    }

    /// Zeroes all active output bus channel buffers for `chunk_frames` prior to `IAudioProcessor::process`.
    pub(super) fn prepare_output_chunk(&mut self, chunk_frames: usize) {
        for (bus, ffi) in self.buses.iter_mut().zip(self.ffi_buffers.iter_mut()) {
            if !bus.active {
                ffi.silenceFlags = ALL_CHANNELS_SILENT_FLAGS;
                continue;
            }
            ffi.silenceFlags = 0;
            for ch_buf in &mut bus.channels {
                ch_buf[..chunk_frames].fill(0.0);
            }
        }
    }

    /// Interleaves `chunk_frames` from the primary output bus into `out_buf` starting at
    /// `frame_offset` with strict bounds checking and zero heap allocations.
    pub(super) fn interleave_output_chunk(
        &self,
        out_buf: &mut AudioBuffer,
        frame_offset: usize,
        chunk_frames: usize,
        process_succeeded: bool,
    ) {
        let out_channels = out_buf.channels();
        if out_channels == 0 {
            return;
        }
        let out_raw = out_buf.as_raw_mut();
        let primary_bus = if process_succeeded {
            self.primary_bus_idx.and_then(|idx| {
                let bus = self.buses.get(idx)?;
                let ffi = self.ffi_buffers.get(idx)?;
                bus.active.then_some((bus, ffi.silenceFlags))
            })
        } else {
            None
        };

        for i in 0..chunk_frames {
            let dst_base = (frame_offset + i) * out_channels;
            let Some(dst_frame) = out_raw.get_mut(dst_base..dst_base + out_channels) else {
                break;
            };
            if let Some((bus, silence_flags)) = primary_bus {
                for (ch_idx, slot) in dst_frame.iter_mut().enumerate() {
                    let flagged_silent =
                        ch_idx < (u64::BITS as usize) && ((silence_flags >> ch_idx) & 1_u64) != 0;
                    *slot = if !flagged_silent
                        && let Some(ch_buf) = bus.channels.get(ch_idx)
                        && let Some(&sample) = ch_buf.get(i)
                    {
                        sample
                    } else {
                        0.0
                    };
                }
            } else {
                dst_frame.fill(0.0);
            }
        }
    }

    #[must_use]
    pub(super) fn resolve_output_channels(
        &self,
        in_channels: usize,
        context_channels: usize,
    ) -> usize {
        if let Some(idx) = self.primary_bus_idx
            && let Some(bus) = self.buses.get(idx)
            && bus.active
        {
            if bus.reported_channels > 0 {
                return bus.reported_channels;
            }
            return context_channels
                .max(in_channels)
                .clamp(1, bus.channels.len().max(1));
        }
        context_channels.max(in_channels).max(1)
    }
}

/// Activates the main VST3 event input bus (if present) and deactivates auxiliary event input and
/// all event output buses.
///
/// # Safety
/// `comp` must be a valid, initialized `IComponent` in the inactive state.
pub(super) unsafe fn configure_event_buses(comp: &ComPtr<IComponent>) {
    let event_media = vst3_i32(MediaTypes_::kEvent);
    let input_dir = vst3_i32(BusDirections_::kInput);
    let output_dir = vst3_i32(BusDirections_::kOutput);
    let main_type = vst3_i32(BusTypes_::kMain);

    // SAFETY: `comp` is a valid initialized `IComponent`.
    unsafe {
        let num_event_in = comp.getBusCount(event_media, input_dir);
        let mut activated_main = false;
        for idx in 0..num_event_in {
            let mut info: BusInfo = std::mem::zeroed();
            let info_rc = comp.getBusInfo(event_media, input_dir, idx, &raw mut info);
            let activate = !activated_main && (info_rc != kResultOk || info.busType == main_type);
            let state = if activate {
                activated_main = true;
                VST3_TRUE
            } else {
                VST3_FALSE
            };
            let rc = comp.activateBus(event_media, input_dir, idx, state);
            if rc != kResultOk {
                crate::logging::debug!(
                    "VST3 event input activateBus(index={idx}, state={state}) returned {rc}"
                );
            }
        }
        let num_event_out = comp.getBusCount(event_media, output_dir);
        for idx in 0..num_event_out {
            let rc = comp.activateBus(event_media, output_dir, idx, VST3_FALSE);
            if rc != kResultOk {
                crate::logging::debug!(
                    "VST3 event output activateBus(index={idx}, false) returned {rc}"
                );
            }
        }
    }
}
