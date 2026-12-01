//! Pre-allocated, zero-RT-allocation VST3 plugin FFI backend for `tonband-plugin-host`.

use std::{ffi::c_void, sync::atomic::Ordering};

use audio_engine::modules::plugin_host_common::{
    DEFAULT_AUDIO_RATE_MOD_STRIDE, MAX_MOD_SLOTS, MAX_PLANAR_CHANNELS, MAX_PLANAR_FRAMES,
    MIDI_IN_RING_CAPACITY, MIDI_OUT_RING_CAPACITY, PARAM_ECHO_RING_CAPACITY,
    PARAM_IN_RING_CAPACITY, PluginControlStatus, PluginParamDescriptor, PluginShmDaemonView,
    ScannedParamInfo, ShmMidiEvent, ShmParamEcho, ShmParamEvent, ShmTransport,
};
use libloading::{Library, Symbol};
use vst3::{
    ComPtr,
    Steinberg::{
        FUnknown, IPluginBaseTrait, PClassInfo, TUID,
        Vst::{
            AudioBusBuffers, AudioBusBuffers__type0, BusDirections_, BusInfo, BusTypes_, Chord,
            Event, FrameRate, IAudioProcessor, IAudioProcessor_iid, IAudioProcessorTrait,
            IComponent, IComponent_iid, IComponentTrait, IEditController, IEditControllerTrait,
            IMidiMapping, IMidiMappingTrait, MediaTypes_, ParameterInfo, ProcessContext,
            ProcessData, ProcessModes_, ProcessSetup, SymbolicSampleSizes_, TChar,
        },
        kResultOk,
    },
};

use crate::{
    bstream::MemoryBStreamRaw,
    com_factory::{IPluginFactoryRaw, char_array_to_str},
    event_list::{
        EVENT_LIST_VTBL, IEventListRaw, make_note_off_event, make_note_on_event,
        make_poly_pressure_event,
    },
    host_app::{HOST_APP_VTBL, IHostApplicationRaw},
    param_changes::HostParamChangesPool,
};

const DEFAULT_SAMPLE_RATE_HZ: f64 = 48_000.0;
const MAX_VST3_BUSES: usize = 16;
const MIDI_STATUS_NOTE_OFF: u8 = 0x80;
const MIDI_STATUS_NOTE_ON: u8 = 0x90;
const MIDI_STATUS_POLY_PRESSURE: u8 = 0xA0;
const MIDI_STATUS_CONTROL_CHANGE: u8 = 0xB0;
const MIDI_STATUS_CHANNEL_PRESSURE: u8 = 0xD0;
const MIDI_STATUS_PITCH_BEND: u8 = 0xE0;
const VST3_CTRL_AFTERTOUCH: i16 = 128;
const VST3_CTRL_PITCH_BEND: i16 = 129;

const VST3_CTX_PLAYING: u32 = 1 << 1;
const VST3_CTX_CYCLE_ACTIVE: u32 = 1 << 2;
const VST3_CTX_RECORDING: u32 = 1 << 3;
const VST3_CTX_PROJECT_TIME_MUSIC_VALID: u32 = 1 << 9;
const VST3_CTX_TEMPO_VALID: u32 = 1 << 10;
const VST3_CTX_TIME_SIG_VALID: u32 = 1 << 11;
const VST3_CTX_CYCLE_VALID: u32 = 1 << 13;

const VST3_PARAM_FLAG_CAN_AUTOMATE: i32 = 1 << 0;

/// Converts a platform-dependent VST3 C enum value (`i32` on MSVC, `u32` on SysV/Darwin)
/// into the `i32` ABI value expected by Steinberg COM methods without trivial casts.
pub trait Vst3EnumI32 {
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
pub fn vst3_i32(value: impl Vst3EnumI32) -> i32 {
    value.into_i32()
}

/// Converts a VST3 UTF-16 `TChar` array into an owned Rust `String`.
#[must_use]
pub fn tchar_array_to_string(arr: &[TChar]) -> String {
    let len = arr.iter().position(|&c| c == 0).unwrap_or(arr.len());
    String::from_utf16_lossy(&arr[..len])
}

/// Converts a 16-byte VST3 TUID into a lowercase hex identifier string.
#[must_use]
pub fn cid_to_hex(cid: &TUID) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(32);
    for &b in cid {
        if let Err(err) = write!(out, "{:02x}", b as u8) {
            eprintln!("vst3_backend: failed to format cid hex: {err}");
        }
    }
    out
}

/// Metadata captured directly from the VST3 plugin factory class entry.
#[derive(Debug, Clone)]
pub struct Vst3FactoryClassMeta {
    pub id: String,
    pub name: String,
    pub category: String,
}

/// Converts engine [`ShmTransport`] into VST3 [`ProcessContext`].
#[must_use]
fn build_vst3_process_context(t: ShmTransport, sample_rate: f64) -> ProcessContext {
    let mut state =
        VST3_CTX_PROJECT_TIME_MUSIC_VALID | VST3_CTX_TEMPO_VALID | VST3_CTX_TIME_SIG_VALID;
    if t.is_playing() {
        state |= VST3_CTX_PLAYING;
    }
    if t.is_recording() {
        state |= VST3_CTX_RECORDING;
    }
    if t.is_loop_enabled() {
        state |= VST3_CTX_CYCLE_ACTIVE | VST3_CTX_CYCLE_VALID;
    }
    let beats = t.bar_beat();
    // SAFETY: `Chord` and `FrameRate` are POD `#[repr(C)]` VST3 structs valid when zeroed.
    let (zero_chord, zero_frame_rate): (Chord, FrameRate) = unsafe { std::mem::zeroed() };
    ProcessContext {
        state,
        sampleRate: sample_rate,
        projectTimeSamples: t.sample_pos as i64,
        systemTime: 0,
        continousTimeSamples: t.sample_pos as i64,
        projectTimeMusic: beats,
        barPositionMusic: beats.floor(),
        cycleStartMusic: t.loop_start_beats(),
        cycleEndMusic: t.loop_end_beats(),
        tempo: t.bpm().max(1.0),
        timeSigNumerator: t.time_sig_num.max(1) as i32,
        timeSigDenominator: t.time_sig_den.max(1) as i32,
        chord: zero_chord,
        smpteOffsetSubframes: 0,
        frameRate: zero_frame_rate,
        samplesToNextClock: 0,
    }
}

/// Configures VST3 buses, `setupProcessing`, `setActive(1)`, and `setProcessing(1)`.
///
/// # Safety
///
/// `comp` and `proc` must be valid initialized VST3 COM interfaces.
unsafe fn configure_vst3_processing(
    comp: &ComPtr<IComponent>,
    proc: &ComPtr<IAudioProcessor>,
    sample_rate: f64,
    max_block_size: usize,
    already_active: bool,
) {
    if already_active {
        // SAFETY: Deactivating valid VST3 interfaces before reconfiguring block size / sample rate.
        unsafe {
            let p_res = proc.setProcessing(0);
            let a_res = comp.setActive(0);
            if p_res != kResultOk || a_res != kResultOk {
                eprintln!(
                    "tonband-plugin-host: VST3 deactivate status proc={p_res} active={a_res}"
                );
            }
        }
    }
    let mut setup = ProcessSetup {
        processMode: vst3_i32(ProcessModes_::kRealtime),
        symbolicSampleSize: vst3_i32(SymbolicSampleSizes_::kSample32),
        maxSamplesPerBlock: max_block_size.max(1) as i32,
        sampleRate: sample_rate,
    };
    let audio_media = vst3_i32(MediaTypes_::kAudio);
    let event_media = vst3_i32(MediaTypes_::kEvent);
    let input_dir = vst3_i32(BusDirections_::kInput);
    let output_dir = vst3_i32(BusDirections_::kOutput);
    // SAFETY: `comp` and `proc` are valid VST3 COM pointers; `setup` is initialized.
    unsafe {
        let num_audio_in = comp.getBusCount(audio_media, input_dir);
        for idx in 0..num_audio_in {
            let rc = comp.activateBus(audio_media, input_dir, idx, 1);
            if rc != kResultOk {
                eprintln!("tonband-plugin-host: activate audio in bus {idx} returned {rc}");
            }
        }
        let num_audio_out = comp.getBusCount(audio_media, output_dir);
        for idx in 0..num_audio_out {
            let rc = comp.activateBus(audio_media, output_dir, idx, 1);
            if rc != kResultOk {
                eprintln!("tonband-plugin-host: activate audio out bus {idx} returned {rc}");
            }
        }
        let num_event_in = comp.getBusCount(event_media, input_dir);
        for idx in 0..num_event_in {
            let rc = comp.activateBus(event_media, input_dir, idx, 1);
            if rc != kResultOk {
                eprintln!("tonband-plugin-host: activate event in bus {idx} returned {rc}");
            }
        }
        let num_event_out = comp.getBusCount(event_media, output_dir);
        for idx in 0..num_event_out {
            let rc = comp.activateBus(event_media, output_dir, idx, 1);
            if rc != kResultOk {
                eprintln!("tonband-plugin-host: activate event out bus {idx} returned {rc}");
            }
        }
        let setup_rc = proc.setupProcessing(&raw mut setup);
        let act_rc = comp.setActive(1);
        let proc_rc = proc.setProcessing(1);
        if setup_rc != kResultOk || act_rc != kResultOk || proc_rc != kResultOk {
            eprintln!(
                "tonband-plugin-host: VST3 activation status setup={setup_rc} active={act_rc} proc={proc_rc}"
            );
        }
    }
}

/// Owned, pre-allocated real VST3 plugin backend with zero per-block heap allocations.
pub struct Vst3Backend {
    // Field drop order is critical: drop COM interfaces before `host_app` and `_lib`.
    processor: ComPtr<IAudioProcessor>,
    midi_mapping: Option<ComPtr<IMidiMapping>>,
    controller: Option<ComPtr<IEditController>>,
    component: Option<ComPtr<IComponent>>,
    _host_app: Box<IHostApplicationRaw>,
    _lib: Library,
    class_meta: Vst3FactoryClassMeta,
    sample_rate: f64,
    max_block_size: usize,
    num_plugin_in_buses: i32,
    num_plugin_out_buses: i32,
    in_planar: Vec<Vec<f32>>,
    out_planar: Vec<Vec<f32>>,
    in_ch_ptrs: Vec<*mut f32>,
    out_ch_ptrs: Vec<*mut f32>,
    input_buses: Vec<AudioBusBuffers>,
    output_buses: Vec<AudioBusBuffers>,
    in_events: Vec<Event>,
    out_midi_events: Vec<ShmMidiEvent>,
    out_param_echoes: Vec<ShmParamEcho>,
    param_pool: HostParamChangesPool,
    param_scratch: Vec<ShmParamEvent>,
    midi_scratch: Vec<ShmMidiEvent>,
}

/// Owned `Send` handle wrapping a heap-allocated [`Vst3Backend`] behind a `Mutex`.
#[derive(Debug)]
pub struct SendVst3Backend {
    raw: std::ptr::NonNull<Vst3Backend>,
}

// SAFETY: `SendVst3Backend` owns the `Vst3Backend` exclusively and is serialized behind a `Mutex`
// in `binary_ipc.rs` so COM interfaces and `_lib` are never accessed concurrently.
unsafe impl Send for SendVst3Backend {}

impl SendVst3Backend {
    /// Boxes `backend` into a `Send` handle.
    #[must_use]
    pub fn new(backend: Vst3Backend) -> Self {
        let ptr = Box::into_raw(Box::new(backend));
        // SAFETY: `Box::into_raw` is guaranteed non-null.
        let raw = unsafe { std::ptr::NonNull::new_unchecked(ptr) };
        Self { raw }
    }
}

impl std::ops::Deref for SendVst3Backend {
    type Target = Vst3Backend;

    fn deref(&self) -> &Self::Target {
        // SAFETY: `self.raw` points to a live, exclusively owned `Vst3Backend` until `Drop`.
        unsafe { self.raw.as_ref() }
    }
}

impl std::ops::DerefMut for SendVst3Backend {
    fn deref_mut(&mut self) -> &mut Self::Target {
        // SAFETY: `&mut self` guarantees exclusive mutable access to the live `Vst3Backend`.
        unsafe { self.raw.as_mut() }
    }
}

impl Drop for SendVst3Backend {
    fn drop(&mut self) {
        // SAFETY: `self.raw` was created via `Box::into_raw` and is dropped exactly once here.
        unsafe {
            drop(Box::from_raw(self.raw.as_ptr()));
        }
    }
}

impl std::fmt::Debug for Vst3Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vst3Backend")
            .field("class_meta", &self.class_meta)
            .field("sample_rate", &self.sample_rate)
            .field("max_block_size", &self.max_block_size)
            .finish_non_exhaustive()
    }
}

impl Drop for Vst3Backend {
    fn drop(&mut self) {
        if let Some(comp) = &self.component {
            // SAFETY: Deactivating VST3 processor and component before COM release and library unload.
            unsafe {
                let proc_res = self.processor.setProcessing(0);
                let act_res = comp.setActive(0);
                if proc_res != kResultOk || act_res != kResultOk {
                    eprintln!(
                        "tonband-plugin-host: VST3 shutdown status proc={proc_res} active={act_res}"
                    );
                }
            }
        }
    }
}

impl Vst3Backend {
    /// Loads and activates a VST3 plugin binary with all RT audio/MIDI/COM buffers pre-allocated.
    ///
    /// # Errors
    ///
    /// Returns an error string if library loading, factory lookup, or instance creation fails.
    pub fn open(path: &str, sample_rate: f64, max_block_size: usize) -> Result<Self, String> {
        let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            DEFAULT_SAMPLE_RATE_HZ
        };
        let max_bs = max_block_size.clamp(1, MAX_PLANAR_FRAMES);
        // SAFETY: Loading user-provided VST3 dynamic library.
        let lib =
            unsafe { Library::new(path) }.map_err(|err| format!("Library::new failed: {err}"))?;
        let mut host_app = Box::new(IHostApplicationRaw {
            vtbl: &raw const HOST_APP_VTBL,
        });

        let (processor, component, controller, class_meta) =
            // SAFETY: Looking up and invoking VST3 factory COM methods on loaded library.
            unsafe {
                let get_factory: Symbol<'_, extern "C" fn() -> *mut c_void> = lib
                    .get(b"GetPluginFactory\0")
                    .map_err(|err| format!("missing GetPluginFactory: {err}"))?;
                let factory_ptr = get_factory().cast::<IPluginFactoryRaw>();
                if factory_ptr.is_null() {
                    return Err("GetPluginFactory returned null".to_string());
                }
                let count = ((*(*factory_ptr).vtbl).count_classes)(factory_ptr.cast());
                let mut found = None;
                for idx in 0..count {
                    let mut info: PClassInfo = std::mem::zeroed();
                    let ci_res =
                        ((*(*factory_ptr).vtbl).get_class_info)(factory_ptr.cast(), idx, &raw mut info);
                    if ci_res != kResultOk {
                        continue;
                    }
                    let category = char_array_to_str(&info.category);
                    if category != "Audio Module Class" {
                        continue;
                    }
                    let mut instance: *mut c_void = std::ptr::null_mut();
                    let proc_iid = IAudioProcessor_iid;
                    let res = ((*(*factory_ptr).vtbl).create_instance)(
                        factory_ptr.cast(),
                        &raw const info.cid,
                        &raw const proc_iid,
                        &raw mut instance,
                    );
                    let instantiated = if res == kResultOk
                        && !instance.is_null()
                        && let Some(proc) = ComPtr::from_raw(instance.cast::<IAudioProcessor>())
                    {
                        let comp = proc.cast::<IComponent>();
                        Some((proc, comp))
                    } else {
                        instance = std::ptr::null_mut();
                        let comp_iid = IComponent_iid;
                        let cres = ((*(*factory_ptr).vtbl).create_instance)(
                            factory_ptr.cast(),
                            &raw const info.cid,
                            &raw const comp_iid,
                            &raw mut instance,
                        );
                        if cres == kResultOk
                            && !instance.is_null()
                            && let Some(comp) = ComPtr::from_raw(instance.cast::<IComponent>())
                            && let Some(proc) = comp.cast::<IAudioProcessor>()
                        {
                            Some((proc, Some(comp)))
                        } else {
                            None
                        }
                    };
                    if let Some((proc, comp)) = instantiated {
                        let mut ctrl = None;
                        if let Some(c) = &comp {
                            let _init_res = c.initialize((&raw mut *host_app).cast::<FUnknown>());
                            ctrl = c.cast::<IEditController>();
                            configure_vst3_processing(c, &proc, sr, max_bs, false);
                        }
                        let meta = Vst3FactoryClassMeta {
                            id: cid_to_hex(&info.cid),
                            name: char_array_to_str(&info.name).to_string(),
                            category: category.to_string(),
                        };
                        found = Some((proc, comp, ctrl, meta));
                        break;
                    }
                }
                found.ok_or_else(|| "no Audio Module Class found in VST3 binary".to_string())?
            };

        let midi_mapping = controller.as_ref().and_then(|c| c.cast::<IMidiMapping>());
        let (num_plugin_in_buses, num_plugin_out_buses) = if let Some(comp) = &component {
            // SAFETY: `comp` is a valid initialized `IComponent`.
            unsafe {
                (
                    comp.getBusCount(
                        vst3_i32(MediaTypes_::kAudio),
                        vst3_i32(BusDirections_::kInput),
                    )
                    .clamp(0, MAX_VST3_BUSES as i32),
                    comp.getBusCount(
                        vst3_i32(MediaTypes_::kAudio),
                        vst3_i32(BusDirections_::kOutput),
                    )
                    .clamp(0, MAX_VST3_BUSES as i32),
                )
            }
        } else {
            (1, 1)
        };

        Ok(Self {
            processor,
            midi_mapping,
            controller,
            component,
            _host_app: host_app,
            _lib: lib,
            class_meta,
            sample_rate: sr,
            max_block_size: max_bs,
            num_plugin_in_buses,
            num_plugin_out_buses,
            in_planar: vec![vec![0.0_f32; MAX_PLANAR_FRAMES]; MAX_PLANAR_CHANNELS],
            out_planar: vec![vec![0.0_f32; MAX_PLANAR_FRAMES]; MAX_PLANAR_CHANNELS],
            in_ch_ptrs: Vec::with_capacity(MAX_PLANAR_CHANNELS),
            out_ch_ptrs: Vec::with_capacity(MAX_PLANAR_CHANNELS),
            input_buses: Vec::with_capacity(MAX_VST3_BUSES),
            output_buses: Vec::with_capacity(MAX_VST3_BUSES),
            in_events: Vec::with_capacity(MIDI_IN_RING_CAPACITY),
            out_midi_events: Vec::with_capacity(MIDI_OUT_RING_CAPACITY),
            out_param_echoes: Vec::with_capacity(PARAM_ECHO_RING_CAPACITY),
            param_pool: HostParamChangesPool::new(),
            param_scratch: Vec::with_capacity(PARAM_IN_RING_CAPACITY),
            midi_scratch: Vec::with_capacity(MIDI_IN_RING_CAPACITY),
        })
    }

    #[must_use]
    pub const fn class_meta(&self) -> &Vst3FactoryClassMeta {
        &self.class_meta
    }

    /// Queries plugin latency in samples from `IAudioProcessor::getLatencySamples`.
    #[must_use]
    pub fn latency_samples(&self) -> u32 {
        // SAFETY: `self.processor` is a valid initialized `IAudioProcessor`.
        unsafe { self.processor.getLatencySamples() }
    }

    /// Queries plugin tail length in samples from `IAudioProcessor::getTailSamples`.
    #[must_use]
    pub fn tail_samples(&self) -> u32 {
        // SAFETY: `self.processor` is a valid initialized `IAudioProcessor`.
        unsafe { self.processor.getTailSamples() }
    }

    /// Queries parameter descriptors from `IEditController`.
    #[must_use]
    pub fn query_params(&self) -> Vec<PluginParamDescriptor> {
        let Some(ctrl) = &self.controller else {
            return Vec::new();
        };
        // SAFETY: `ctrl` is a valid `IEditController`.
        let count = unsafe { ctrl.getParameterCount() };
        if count <= 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(count as usize);
        for idx in 0..count {
            // SAFETY: `ParameterInfo` is POD and safely zeroed.
            let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
            // SAFETY: Calling `getParameterInfo` with valid pointer.
            if unsafe { ctrl.getParameterInfo(idx, &raw mut info) } == kResultOk {
                let raw = tchar_array_to_string(&info.title);
                let name = if raw.trim().is_empty() {
                    format!("param_{}", info.id)
                } else {
                    raw
                };
                out.push(PluginParamDescriptor::new(
                    info.id,
                    name,
                    0.0,
                    1.0,
                    info.defaultNormalizedValue,
                ));
            }
        }
        out
    }

    /// Queries rich scanned parameter metadata from `IEditController`.
    #[must_use]
    pub fn scan_params(&self) -> Vec<ScannedParamInfo> {
        let Some(ctrl) = &self.controller else {
            return Vec::new();
        };
        // SAFETY: `ctrl` is a valid `IEditController`.
        let count = unsafe { ctrl.getParameterCount() };
        if count <= 0 {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(count as usize);
        for idx in 0..count {
            // SAFETY: `ParameterInfo` is POD and safely zeroed.
            let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
            // SAFETY: Calling `getParameterInfo` with valid pointer.
            if unsafe { ctrl.getParameterInfo(idx, &raw mut info) } == kResultOk {
                let raw = tchar_array_to_string(&info.title);
                let name = if raw.trim().is_empty() {
                    format!("param_{}", info.id)
                } else {
                    raw
                };
                out.push(ScannedParamInfo {
                    id: info.id,
                    name,
                    module: String::new(),
                    min: 0.0,
                    max: 1.0,
                    default_value: info.defaultNormalizedValue,
                    step_count: info.stepCount.max(0) as u32,
                    automatable: (info.flags & VST3_PARAM_FLAG_CAN_AUTOMATE) != 0,
                });
            }
        }
        out
    }

    /// Queries `(audio_in_ch, audio_out_ch, aux_out_buses, sidechain_in_ch, has_midi_in, has_midi_out)`.
    #[must_use]
    pub fn query_bus_summary(&self) -> (usize, usize, usize, usize, bool, bool) {
        let Some(comp) = &self.component else {
            return (2, 2, 0, 0, true, false);
        };
        let mut total_in = 0usize;
        let mut sidechain_in = 0usize;
        let mut total_out = 0usize;
        let mut aux_out = 0usize;
        let audio_media = vst3_i32(MediaTypes_::kAudio);
        let event_media = vst3_i32(MediaTypes_::kEvent);
        let input_dir = vst3_i32(BusDirections_::kInput);
        let output_dir = vst3_i32(BusDirections_::kOutput);
        let aux_bus_type = vst3_i32(BusTypes_::kAux);
        // SAFETY: `comp` is a valid initialized `IComponent`.
        unsafe {
            let in_count = comp.getBusCount(audio_media, input_dir);
            for idx in 0..in_count {
                let mut info: BusInfo = std::mem::zeroed();
                if comp.getBusInfo(audio_media, input_dir, idx, &raw mut info) == kResultOk {
                    let ch = info.channelCount.max(0) as usize;
                    total_in += ch;
                    if info.busType == aux_bus_type {
                        sidechain_in += ch;
                    }
                }
            }
            let out_count = comp.getBusCount(audio_media, output_dir);
            for idx in 0..out_count {
                let mut info: BusInfo = std::mem::zeroed();
                if comp.getBusInfo(audio_media, output_dir, idx, &raw mut info) == kResultOk {
                    total_out += info.channelCount.max(0) as usize;
                    if info.busType == aux_bus_type {
                        aux_out += 1;
                    }
                }
            }
            let has_midi_in = comp.getBusCount(event_media, input_dir) > 0;
            let has_midi_out = comp.getBusCount(event_media, output_dir) > 0;
            (
                total_in,
                total_out,
                aux_out,
                sidechain_in,
                has_midi_in,
                has_midi_out,
            )
        }
    }

    #[must_use]
    pub const fn has_gui(&self) -> bool {
        self.controller.is_some()
    }

    /// Serializes VST3 component state via `IComponent::getState` (`MemoryBStreamRaw`).
    pub fn save_state(&self) -> Result<Vec<u8>, PluginControlStatus> {
        let Some(comp) = &self.component else {
            return Err(PluginControlStatus::Unsupported);
        };
        let mut stream = MemoryBStreamRaw::new(Vec::new());
        // SAFETY: `stream` stays pinned in stack frame throughout synchronous `getState` call.
        let res = unsafe { comp.getState(stream.as_ibstream_ptr()) };
        if res == kResultOk {
            Ok(stream.into_bytes())
        } else {
            Err(PluginControlStatus::Err)
        }
    }

    /// Restores VST3 component & edit controller state via `IComponent::setState`.
    #[must_use]
    pub fn load_state(&self, data: &[u8]) -> PluginControlStatus {
        let Some(comp) = &self.component else {
            return PluginControlStatus::Unsupported;
        };
        let mut stream = MemoryBStreamRaw::new(data.to_vec());
        // SAFETY: `stream` stays pinned in stack frame throughout synchronous `setState` call.
        let res = unsafe { comp.setState(stream.as_ibstream_ptr()) };
        if res != kResultOk {
            return PluginControlStatus::Err;
        }
        if let Some(ctrl) = &self.controller {
            stream.rewind();
            // SAFETY: `stream` remains pinned for synchronous `setComponentState` call.
            let _ctrl_res = unsafe { ctrl.setComponentState(stream.as_ibstream_ptr()) };
        }
        PluginControlStatus::Ok
    }

    fn normalize_param_value(&self, param_id: u32, raw_val: f64) -> f32 {
        if raw_val > 1.0 {
            if let Some(ctrl) = &self.controller {
                // SAFETY: `ctrl` is a valid `IEditController`.
                (unsafe { ctrl.plainParamToNormalized(param_id, raw_val) }).clamp(0.0, 1.0) as f32
            } else {
                ((raw_val - 20.0) / 19_980.0).clamp(0.0, 1.0) as f32
            }
        } else if raw_val < 0.0 {
            (0.5 + 0.5 * raw_val).clamp(0.0, 1.0) as f32
        } else {
            raw_val as f32
        }
    }

    /// Executes one zero-allocation planar audio block against the loaded VST3 plugin.
    pub fn process_shm_block(&mut self, view: &mut PluginShmDaemonView<'_>) {
        let header = view.header();
        let sample_rate = f64::from(header.sample_rate());
        let frames = (header.block_size.load(Ordering::Acquire) as usize)
            .min(view.layout().max_frames)
            .min(MAX_PLANAR_FRAMES);
        let num_in =
            (header.num_in_channels.load(Ordering::Acquire) as usize).min(MAX_PLANAR_CHANNELS);
        let num_out =
            (header.num_out_channels.load(Ordering::Acquire) as usize).min(MAX_PLANAR_CHANNELS);
        let aux_buses = header.aux_out_buses.load(Ordering::Acquire) as usize;
        let sidechain_ch =
            (header.sidechain_in_channels.load(Ordering::Acquire) as usize).min(num_in);
        let mod_slot_count =
            (header.mod_slot_count.load(Ordering::Acquire) as usize).min(MAX_MOD_SLOTS);
        let mod_stride = (header.mod_stride.load(Ordering::Acquire) as usize)
            .max(1)
            .min(DEFAULT_AUDIO_RATE_MOD_STRIDE as usize * 64);
        let transport = header.read_transport();

        if sample_rate.is_finite()
            && sample_rate > 0.0
            && ((sample_rate - self.sample_rate).abs() > f64::EPSILON
                || frames > self.max_block_size)
        {
            self.sample_rate = sample_rate;
            self.max_block_size = self
                .max_block_size
                .max(frames)
                .next_power_of_two()
                .min(MAX_PLANAR_FRAMES);
            if let Some(comp) = &self.component {
                // SAFETY: Reconfiguring valid VST3 component + processor.
                unsafe {
                    configure_vst3_processing(
                        comp,
                        &self.processor,
                        self.sample_rate,
                        self.max_block_size,
                        true,
                    );
                }
            }
        }

        if frames == 0 {
            return;
        }

        for (ch, in_buf) in self.in_planar.iter_mut().enumerate().take(num_in) {
            if let Some(src) = view.audio_in_channel(ch, frames) {
                in_buf[..frames].copy_from_slice(src);
            } else {
                in_buf[..frames].fill(0.0);
            }
        }
        for out_buf in self.out_planar.iter_mut().take(num_out) {
            out_buf[..frames].fill(0.0);
        }

        self.in_ch_ptrs.clear();
        for in_buf in self.in_planar.iter_mut().take(num_in) {
            self.in_ch_ptrs.push(in_buf.as_mut_ptr());
        }
        self.out_ch_ptrs.clear();
        for out_buf in self.out_planar.iter_mut().take(num_out) {
            self.out_ch_ptrs.push(out_buf.as_mut_ptr());
        }

        self.populate_buses(num_in, num_out, sidechain_ch, aux_buses);

        self.param_pool.begin_block();
        self.in_events.clear();
        self.out_midi_events.clear();
        self.stage_params_mods_and_midi(view, frames, mod_slot_count, mod_stride);

        let mut in_event_list = IEventListRaw {
            vtbl: &raw const EVENT_LIST_VTBL,
            events: if self.in_events.is_empty() {
                std::ptr::null()
            } else {
                self.in_events.as_ptr()
            },
            event_count: self.in_events.len() as i32,
            out_midi: std::ptr::null_mut(),
        };
        let mut out_event_list = IEventListRaw {
            vtbl: &raw const EVENT_LIST_VTBL,
            events: std::ptr::null(),
            event_count: 0,
            out_midi: &raw mut self.out_midi_events,
        };
        let mut proc_ctx = build_vst3_process_context(transport, self.sample_rate);
        let (in_param_ptr, out_param_ptr) = self.param_pool.as_vst_ptrs();

        // SAFETY: `ProcessData` is `#[repr(C)]` POD; all fields initialized immediately below.
        let mut process_data: ProcessData = unsafe { std::mem::zeroed() };
        process_data.processMode = vst3_i32(ProcessModes_::kRealtime);
        process_data.symbolicSampleSize = vst3_i32(SymbolicSampleSizes_::kSample32);
        process_data.numSamples = frames as i32;
        process_data.numInputs = self.input_buses.len() as i32;
        process_data.inputs = if self.input_buses.is_empty() {
            std::ptr::null_mut()
        } else {
            self.input_buses.as_mut_ptr()
        };
        process_data.numOutputs = self.output_buses.len() as i32;
        process_data.outputs = if self.output_buses.is_empty() {
            std::ptr::null_mut()
        } else {
            self.output_buses.as_mut_ptr()
        };
        process_data.inputParameterChanges = in_param_ptr;
        process_data.outputParameterChanges = out_param_ptr;
        process_data.inputEvents = in_event_list.as_vst_ptr();
        process_data.outputEvents = out_event_list.as_vst_ptr();
        process_data.processContext = &raw mut proc_ctx;

        // SAFETY: `self.processor` is valid and active; all pointers in `process_data` remain live.
        let _proc_status = unsafe { self.processor.process(&raw mut process_data) };

        for (ch, out_buf) in self.out_planar.iter().enumerate().take(num_out) {
            if let Some(dst) = view.audio_out_channel_mut(ch, frames) {
                dst.copy_from_slice(&out_buf[..frames]);
            }
        }

        HostParamChangesPool::drain_output_echoes(&mut self.out_param_echoes);
        let mut echo_tx = view.param_echo_producer();
        for &echo in &self.out_param_echoes {
            if echo_tx.try_push(echo).is_err() {
                break;
            }
        }
        let mut midi_tx = view.midi_out_producer();
        for &ev in &self.out_midi_events {
            if midi_tx.try_push(ev).is_err() {
                break;
            }
        }

        let lat = self.latency_samples();
        let tail = self.tail_samples();
        let hdr = view.header();
        hdr.latency_samples.store(lat, Ordering::Release);
        hdr.tail_samples.store(tail, Ordering::Release);
    }

    const fn make_audio_bus(num_channels: i32, channel_buffers: *mut *mut f32) -> AudioBusBuffers {
        AudioBusBuffers {
            numChannels: num_channels,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: channel_buffers,
            },
        }
    }

    fn populate_buses(
        &mut self,
        num_in: usize,
        num_out: usize,
        sidechain_ch: usize,
        aux_buses: usize,
    ) {
        self.input_buses.clear();
        let main_in_ch = num_in.saturating_sub(sidechain_ch);
        let in_bus_count = (self.num_plugin_in_buses as usize).min(MAX_VST3_BUSES);
        for bus_idx in 0..in_bus_count {
            if bus_idx == 0 && main_in_ch > 0 {
                self.input_buses.push(Self::make_audio_bus(
                    main_in_ch as i32,
                    self.in_ch_ptrs.as_mut_ptr(),
                ));
            } else if bus_idx == 1 && sidechain_ch > 0 && main_in_ch < self.in_ch_ptrs.len() {
                // SAFETY: `main_in_ch < self.in_ch_ptrs.len()` checked above.
                let ptr = unsafe { self.in_ch_ptrs.as_mut_ptr().add(main_in_ch) };
                self.input_buses
                    .push(Self::make_audio_bus(sidechain_ch as i32, ptr));
            } else {
                self.input_buses
                    .push(Self::make_audio_bus(0, std::ptr::null_mut()));
            }
        }

        self.output_buses.clear();
        let main_out_ch = if aux_buses > 0 {
            num_out / (1 + aux_buses)
        } else {
            num_out
        }
        .max(1)
        .min(num_out);
        let out_bus_count = (self.num_plugin_out_buses as usize).clamp(1, MAX_VST3_BUSES);
        for bus_idx in 0..out_bus_count {
            if bus_idx == 0 && main_out_ch > 0 && !self.out_ch_ptrs.is_empty() {
                self.output_buses.push(Self::make_audio_bus(
                    main_out_ch as i32,
                    self.out_ch_ptrs.as_mut_ptr(),
                ));
            } else if bus_idx > 0 && bus_idx <= aux_buses {
                let start = bus_idx * main_out_ch;
                if start + main_out_ch <= self.out_ch_ptrs.len() {
                    // SAFETY: `start + main_out_ch <= self.out_ch_ptrs.len()` checked above.
                    let ptr = unsafe { self.out_ch_ptrs.as_mut_ptr().add(start) };
                    self.output_buses
                        .push(Self::make_audio_bus(main_out_ch as i32, ptr));
                } else {
                    self.output_buses
                        .push(Self::make_audio_bus(0, std::ptr::null_mut()));
                }
            } else {
                self.output_buses
                    .push(Self::make_audio_bus(0, std::ptr::null_mut()));
            }
        }
    }

    fn stage_params_mods_and_midi(
        &mut self,
        view: &PluginShmDaemonView<'_>,
        frames: usize,
        mod_slot_count: usize,
        mod_stride: usize,
    ) {
        self.param_scratch.clear();
        let mut param_rx = view.param_in_consumer();
        while let Some(ev) = param_rx.try_pop() {
            if self.param_scratch.len() < self.param_scratch.capacity() {
                self.param_scratch.push(ev);
            }
        }
        for i in 0..self.param_scratch.len() {
            let ev = self.param_scratch[i];
            let norm = self.normalize_param_value(ev.param_id, ev.value);
            self.param_pool.push_single_point(ev.param_id, norm);
        }

        let point_count = frames.div_ceil(mod_stride).max(1);
        for slot in 0..mod_slot_count {
            let param_id = view.header().mod_slot_param_ids[slot].load(Ordering::Acquire);
            let Some(src) = view.mod_slot(slot, frames) else {
                continue;
            };
            for step in 0..point_count {
                let sample_off = (step * mod_stride).min(frames.saturating_sub(1));
                let norm = self.normalize_param_value(param_id, f64::from(src[sample_off]));
                if let Some(buf) = self.param_pool.mod_buffer_mut(slot)
                    && let Some(dst) = buf.get_mut(sample_off)
                {
                    *dst = norm;
                }
            }
            self.param_pool.push_mod_slot_queue(
                slot,
                param_id,
                point_count as i32,
                mod_stride as i32,
                frames as i32,
            );
        }

        self.midi_scratch.clear();
        let mut midi_rx = view.midi_in_consumer();
        while let Some(ev) = midi_rx.try_pop() {
            if self.midi_scratch.len() < self.midi_scratch.capacity() {
                self.midi_scratch.push(ev);
            }
        }
        for i in 0..self.midi_scratch.len() {
            let ev = self.midi_scratch[i];
            let timing = ev.sample_offset.min(frames.saturating_sub(1) as u32);
            let cmd = ev.status & 0xF0;
            let ch = ev.status & 0x0F;
            match cmd {
                MIDI_STATUS_NOTE_ON if ev.data2 > 0 => {
                    if self.in_events.len() < self.in_events.capacity() {
                        self.in_events.push(make_note_on_event(
                            timing,
                            ch,
                            ev.data1 & 0x7F,
                            f32::from(ev.data2) / 127.0,
                        ));
                    }
                }
                MIDI_STATUS_NOTE_ON | MIDI_STATUS_NOTE_OFF => {
                    if self.in_events.len() < self.in_events.capacity() {
                        self.in_events.push(make_note_off_event(
                            timing,
                            ch,
                            ev.data1 & 0x7F,
                            f32::from(ev.data2) / 127.0,
                        ));
                    }
                }
                MIDI_STATUS_POLY_PRESSURE => {
                    if self.in_events.len() < self.in_events.capacity() {
                        self.in_events.push(make_poly_pressure_event(
                            timing,
                            ch,
                            ev.data1 & 0x7F,
                            f32::from(ev.data2) / 127.0,
                        ));
                    }
                }
                MIDI_STATUS_CONTROL_CHANGE => {
                    self.map_midi_cc_to_param(
                        i16::from(ch),
                        i16::from(ev.data1 & 0x7F),
                        f32::from(ev.data2) / 127.0,
                    );
                }
                MIDI_STATUS_CHANNEL_PRESSURE => {
                    self.map_midi_cc_to_param(
                        i16::from(ch),
                        VST3_CTRL_AFTERTOUCH,
                        f32::from(ev.data1 & 0x7F) / 127.0,
                    );
                }
                MIDI_STATUS_PITCH_BEND => {
                    let raw14 = (u16::from(ev.data2 & 0x7F) << 7) | u16::from(ev.data1 & 0x7F);
                    self.map_midi_cc_to_param(
                        i16::from(ch),
                        VST3_CTRL_PITCH_BEND,
                        f32::from(raw14) / 16_383.0,
                    );
                }
                _ => {}
            }
        }
    }

    fn map_midi_cc_to_param(&mut self, channel: i16, ctrl_num: i16, normalized: f32) {
        let Some(mapping) = &self.midi_mapping else {
            return;
        };
        let mut param_id: u32 = 0;
        // SAFETY: `mapping` is a valid `IMidiMapping` COM pointer.
        if unsafe { mapping.getMidiControllerAssignment(0, channel, ctrl_num, &raw mut param_id) }
            == kResultOk
        {
            self.param_pool.push_single_point(param_id, normalized);
        }
    }
}
