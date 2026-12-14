//! Pure-Rust VST3 COM factory, single-component processor/controller, and view wrapper
//! built on `vst3 = "0.3"` (`MIT OR Apache-2.0`, zero `vst3-sys` / GPL dependencies).

use std::{
    ffi::{CStr, c_void},
    sync::{Arc, Mutex},
};

use vst3::{
    Class, ComPtr, ComRef, ComWrapper,
    Steinberg::{
        FIDString, FUnknown, IBStream, IBStreamTrait, IPlugFrame, IPlugView, IPlugViewTrait,
        IPluginBaseTrait, IPluginFactory, IPluginFactory2, IPluginFactory2Trait, IPluginFactory3,
        IPluginFactory3Trait, IPluginFactoryTrait, PClassInfo, PClassInfo_, PClassInfo2,
        PClassInfoW, PFactoryInfo, PFactoryInfo_, TBool, TUID, ViewRect,
        Vst::{
            BusDirection, BusDirections_, BusInfo, BusInfo_, BusTypes_, Event, Event_,
            IAudioProcessor, IAudioProcessorTrait, IComponent, IComponentHandler, IComponentTrait,
            IEditController, IEditControllerTrait, IEventList, IEventListTrait, IParamValueQueue,
            IParamValueQueueTrait, IParameterChanges, IParameterChangesTrait, IoMode, MediaType,
            MediaTypes_, ParamID, ParamValue, ParameterInfo, ParameterInfo_, ProcessData,
            ProcessSetup, RoutingInfo, SpeakerArr, SpeakerArrangement, String128,
            SymbolicSampleSizes_, TChar,
        },
        char8, char16, int16, int32, kInvalidArgument, kNoInterface, kNotImplemented,
        kPlatformTypeHWND, kPlatformTypeNSView, kPlatformTypeX11EmbedWindowID, kResultFalse,
        kResultOk, kResultTrue, tresult, uint32,
    },
};

use super::{
    MAIN_INPUT_CHANNELS, MAIN_OUTPUT_CHANNELS, PARAM_COUNT, PluginBufferConfig, PluginNoteEvent,
    TonaRackParamId, TonaRackVst3Params, TonaRackVst3Plugin, VST3_CATEGORY, VST3_CLASS_ID,
    VST3_EMAIL, VST3_NAME, VST3_SDK_VERSION, VST3_SUBCATEGORIES, VST3_URL, VST3_VENDOR,
    VST3_VERSION,
};
use crate::plugin_ui::editor::{
    EDITOR_DEFAULT_HEIGHT, EDITOR_DEFAULT_WIDTH, EditorHandle, ParentWindowHandle,
    TonaRackPluginEditor,
};

const STATE_MAGIC: [u8; 4] = *b"TRV1";
const STATE_BYTES: usize = 4 + PARAM_COUNT * 8;
const MAX_RT_EVENTS: usize = 256;
const MAX_RT_PLANAR_CHANNELS: usize = 8;

fn copy_ascii_to_char8(src: &str, dst: &mut [char8]) {
    dst.fill(0);
    let max_bytes = dst.len().saturating_sub(1);
    for (slot, &byte) in dst.iter_mut().take(max_bytes).zip(src.as_bytes()) {
        *slot = byte as char8;
    }
}

fn copy_str_to_utf16(src: &str, dst: &mut [char16]) {
    dst.fill(0);
    let max_units = dst.len().saturating_sub(1);
    for (slot, unit) in dst.iter_mut().take(max_units).zip(src.encode_utf16()) {
        *slot = unit;
    }
}

fn class_id_as_tuid() -> TUID {
    VST3_CLASS_ID.map(|b| b as char8)
}

const fn c_str_bytes(ptr: FIDString) -> Option<&'static [u8]> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: Caller passes a valid NUL-terminated C string pointer per VST3 COM ABI.
    Some(unsafe { CStr::from_ptr(ptr) }.to_bytes())
}

/// Cross-platform width adapter for `vst3` C++ enum constants.
///
/// `vst3` bindgen emits C++ enum constants as `i32` on Windows/MSVC and `u32` on Unix/Darwin.
pub trait Vst3EnumWidth: Copy {
    /// Bit-preserving conversion to VST3 `int32` (`i32`).
    fn into_vst3_i32(self) -> int32;
    /// Bit-preserving conversion to VST3 `uint32` (`u32`).
    fn into_vst3_u32(self) -> uint32;
    /// Truncating conversion to VST3 `Event::type` (`u16`).
    fn into_vst3_u16(self) -> u16;
}

impl Vst3EnumWidth for i32 {
    #[inline]
    fn into_vst3_i32(self) -> int32 {
        self
    }

    #[inline]
    fn into_vst3_u32(self) -> uint32 {
        self.cast_unsigned()
    }

    #[inline]
    fn into_vst3_u16(self) -> u16 {
        self.cast_unsigned() as u16
    }
}

impl Vst3EnumWidth for u32 {
    #[inline]
    fn into_vst3_i32(self) -> int32 {
        self.cast_signed()
    }

    #[inline]
    fn into_vst3_u32(self) -> uint32 {
        self
    }

    #[inline]
    fn into_vst3_u16(self) -> u16 {
        self as u16
    }
}

/// Converts a `vst3` C++ enum constant to `int32` (`i32`) across Windows and Unix.
#[inline]
#[must_use]
pub fn vst3_i32(val: impl Vst3EnumWidth) -> int32 {
    val.into_vst3_i32()
}

/// Converts a `vst3` C++ enum constant to `uint32` (`u32`) across Windows and Unix.
#[inline]
#[must_use]
pub fn vst3_u32(val: impl Vst3EnumWidth) -> uint32 {
    val.into_vst3_u32()
}

/// Converts a `vst3` C++ enum constant to `u16` (`Event::type`) across Windows and Unix.
#[inline]
#[must_use]
pub fn vst3_u16(val: impl Vst3EnumWidth) -> u16 {
    val.into_vst3_u16()
}

/// VST3 `IPluginFactory` / `IPluginFactory2` / `IPluginFactory3` implementation for `TonaRack`.
#[derive(Debug)]
pub struct TonaRackVst3Factory;

impl Class for TonaRackVst3Factory {
    type Interfaces = (IPluginFactory, IPluginFactory2, IPluginFactory3);
}

impl IPluginFactoryTrait for TonaRackVst3Factory {
    // SAFETY: VST3 COM ABI method; `info` is validated non-null before writing factory metadata.
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        if info.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `info` is non-null and writable per `IPluginFactory::getFactoryInfo`.
        let out = unsafe { &mut *info };
        copy_ascii_to_char8(VST3_VENDOR, &mut out.vendor);
        copy_ascii_to_char8(VST3_URL, &mut out.url);
        copy_ascii_to_char8(VST3_EMAIL, &mut out.email);
        out.flags = vst3_i32(PFactoryInfo_::FactoryFlags_::kUnicode);
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; pure constant count with no raw pointer dereference.
    unsafe fn countClasses(&self) -> int32 {
        1
    }

    // SAFETY: VST3 COM ABI method; validates `index` and non-null `info` before writing.
    unsafe fn getClassInfo(&self, index: int32, info: *mut PClassInfo) -> tresult {
        if index != 0 || info.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `info` is non-null and writable per `IPluginFactory::getClassInfo`.
        let out = unsafe { &mut *info };
        out.cid = class_id_as_tuid();
        out.cardinality = vst3_i32(PClassInfo_::ClassCardinality_::kManyInstances);
        copy_ascii_to_char8(VST3_CATEGORY, &mut out.category);
        copy_ascii_to_char8(VST3_NAME, &mut out.name);
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; caller provides valid 16-byte `cid`/`iid` and writable `obj`.
    unsafe fn createInstance(
        &self,
        cid: FIDString,
        iid: FIDString,
        obj: *mut *mut c_void,
    ) -> tresult {
        if cid.is_null() || iid.is_null() || obj.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `obj` is non-null and writable.
        unsafe {
            *obj = core::ptr::null_mut();
        }
        // SAFETY: `cid` points to a 16-byte VST3 `TUID`.
        let requested_cid = unsafe { core::slice::from_raw_parts(cid.cast::<u8>(), 16) };
        if requested_cid != VST3_CLASS_ID {
            return kNoInterface;
        }

        let wrapper = ComWrapper::new(TonaRackVst3Component::new());
        let Some(unknown) = wrapper.to_com_ptr::<FUnknown>() else {
            return kNoInterface;
        };
        let raw_unk = unknown.as_ptr();
        // SAFETY: `raw_unk` is a live `FUnknown` COM object created by `ComWrapper`; `iid` points
        // to a 16-byte interface identifier and `obj` is a valid out-pointer.
        unsafe { ((*(*raw_unk).vtbl).queryInterface)(raw_unk, iid.cast::<TUID>(), obj) }
    }
}

impl IPluginFactory2Trait for TonaRackVst3Factory {
    // SAFETY: VST3 COM ABI method; validates `index` and non-null `info` before writing.
    unsafe fn getClassInfo2(&self, index: int32, info: *mut PClassInfo2) -> tresult {
        if index != 0 || info.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `info` is non-null and writable per `IPluginFactory2::getClassInfo2`.
        let out = unsafe { &mut *info };
        out.cid = class_id_as_tuid();
        out.cardinality = vst3_i32(PClassInfo_::ClassCardinality_::kManyInstances);
        copy_ascii_to_char8(VST3_CATEGORY, &mut out.category);
        copy_ascii_to_char8(VST3_NAME, &mut out.name);
        out.classFlags = 0;
        copy_ascii_to_char8(VST3_SUBCATEGORIES, &mut out.subCategories);
        copy_ascii_to_char8(VST3_VENDOR, &mut out.vendor);
        copy_ascii_to_char8(VST3_VERSION, &mut out.version);
        copy_ascii_to_char8(VST3_SDK_VERSION, &mut out.sdkVersion);
        kResultOk
    }
}

impl IPluginFactory3Trait for TonaRackVst3Factory {
    // SAFETY: VST3 COM ABI method; validates `index` and non-null `info` before writing.
    unsafe fn getClassInfoUnicode(&self, index: int32, info: *mut PClassInfoW) -> tresult {
        if index != 0 || info.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `info` is non-null and writable per `IPluginFactory3::getClassInfoUnicode`.
        let out = unsafe { &mut *info };
        out.cid = class_id_as_tuid();
        out.cardinality = vst3_i32(PClassInfo_::ClassCardinality_::kManyInstances);
        copy_ascii_to_char8(VST3_CATEGORY, &mut out.category);
        copy_str_to_utf16(VST3_NAME, &mut out.name);
        out.classFlags = 0;
        copy_ascii_to_char8(VST3_SUBCATEGORIES, &mut out.subCategories);
        copy_str_to_utf16(VST3_VENDOR, &mut out.vendor);
        copy_str_to_utf16(VST3_VERSION, &mut out.version);
        copy_str_to_utf16(VST3_SDK_VERSION, &mut out.sdkVersion);
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; ignores host context without dereferencing it.
    unsafe fn setHostContext(&self, _: *mut FUnknown) -> tresult {
        kResultOk
    }
}

#[derive(Debug)]
struct ProcessorRuntime {
    plugin: TonaRackVst3Plugin,
    event_scratch: Vec<PluginNoteEvent>,
}

/// Single-component VST3 plugin implementing `IComponent`, `IAudioProcessor`, and `IEditController`.
#[derive(Debug)]
pub struct TonaRackVst3Component {
    params: Arc<TonaRackVst3Params>,
    runtime: Mutex<ProcessorRuntime>,
}

impl TonaRackVst3Component {
    fn new() -> Self {
        let params = Arc::new(TonaRackVst3Params::default());
        let plugin = TonaRackVst3Plugin::with_params(params.clone());
        Self {
            params,
            runtime: Mutex::new(ProcessorRuntime {
                plugin,
                event_scratch: Vec::with_capacity(MAX_RT_EVENTS),
            }),
        }
    }

    fn serialize_state(&self) -> [u8; STATE_BYTES] {
        let mut bytes = [0u8; STATE_BYTES];
        bytes[..4].copy_from_slice(&STATE_MAGIC);
        let snap = self.params.snapshot_normalized();
        for (idx, val) in snap.iter().enumerate() {
            let offset = 4 + idx * 8;
            bytes[offset..offset + 8].copy_from_slice(&val.to_le_bytes());
        }
        bytes
    }

    fn deserialize_state(&self, bytes: &[u8]) -> bool {
        if bytes.len() < STATE_BYTES || bytes[..4] != STATE_MAGIC {
            return false;
        }
        let mut values = [0.0_f64; PARAM_COUNT];
        for (idx, slot) in values.iter_mut().enumerate() {
            let offset = 4 + idx * 8;
            let raw: [u8; 8] = [
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
                bytes[offset + 4],
                bytes[offset + 5],
                bytes[offset + 6],
                bytes[offset + 7],
            ];
            let parsed = f64::from_le_bytes(raw);
            if !parsed.is_finite() {
                return false;
            }
            *slot = parsed.clamp(0.0, 1.0);
        }
        self.params.restore_normalized(&values);
        true
    }
}

impl Class for TonaRackVst3Component {
    type Interfaces = (IComponent, IAudioProcessor, IEditController);
}

impl IPluginBaseTrait for TonaRackVst3Component {
    // SAFETY: VST3 COM ABI method; ignores host context without dereferencing it.
    unsafe fn initialize(&self, _: *mut FUnknown) -> tresult {
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; resets internal plugin state behind a safe `Mutex`.
    unsafe fn terminate(&self) -> tresult {
        match self.runtime.lock() {
            Ok(mut guard) => guard.plugin.reset(),
            Err(err) => bevy::log::error!("TonaRack VST3 terminate lock poisoned: {err}"),
        }
        kResultOk
    }
}

impl IComponentTrait for TonaRackVst3Component {
    // SAFETY: VST3 COM ABI method; checks `class_id` non-null before writing `TUID`.
    unsafe fn getControllerClassId(&self, class_id: *mut TUID) -> tresult {
        if class_id.is_null() {
            return kInvalidArgument;
        }
        // Single-component plugin: the component itself implements `IEditController`.
        // SAFETY: `class_id` is non-null and writable.
        unsafe {
            *class_id = class_id_as_tuid();
        }
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; no raw pointers dereferenced.
    unsafe fn setIoMode(&self, _: IoMode) -> tresult {
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; pure value match with no raw pointer dereference.
    unsafe fn getBusCount(&self, media_type: MediaType, dir: BusDirection) -> int32 {
        let audio: MediaType = vst3_i32(MediaTypes_::kAudio);
        let event: MediaType = vst3_i32(MediaTypes_::kEvent);
        let input: BusDirection = vst3_i32(BusDirections_::kInput);
        let output: BusDirection = vst3_i32(BusDirections_::kOutput);
        match (media_type, dir) {
            (m, d) if m == audio && (d == input || d == output) => 1,
            (m, d) if m == event && d == input => 1,
            _ => 0,
        }
    }

    // SAFETY: VST3 COM ABI method; validates `index` and non-null `bus` before writing.
    unsafe fn getBusInfo(
        &self,
        media_type: MediaType,
        dir: BusDirection,
        index: int32,
        bus: *mut BusInfo,
    ) -> tresult {
        if index != 0 || bus.is_null() {
            return kInvalidArgument;
        }
        let audio: MediaType = vst3_i32(MediaTypes_::kAudio);
        let event: MediaType = vst3_i32(MediaTypes_::kEvent);
        let input: BusDirection = vst3_i32(BusDirections_::kInput);
        let output: BusDirection = vst3_i32(BusDirections_::kOutput);
        // SAFETY: `bus` is non-null and writable per `IComponent::getBusInfo`.
        let out = unsafe { &mut *bus };
        out.mediaType = media_type;
        out.direction = dir;
        out.busType = vst3_i32(BusTypes_::kMain);
        out.flags = vst3_u32(BusInfo_::BusFlags_::kDefaultActive);
        if media_type == audio && dir == input {
            out.channelCount = MAIN_INPUT_CHANNELS as int32;
            copy_str_to_utf16("Audio In", &mut out.name);
            kResultOk
        } else if media_type == audio && dir == output {
            out.channelCount = MAIN_OUTPUT_CHANNELS as int32;
            copy_str_to_utf16("Audio Out", &mut out.name);
            kResultOk
        } else if media_type == event && dir == input {
            out.channelCount = 16;
            copy_str_to_utf16("Event In", &mut out.name);
            kResultOk
        } else {
            kInvalidArgument
        }
    }

    // SAFETY: VST3 COM ABI method; returns `kNotImplemented` without dereferencing pointers.
    unsafe fn getRoutingInfo(&self, _: *mut RoutingInfo, _: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }

    // SAFETY: VST3 COM ABI method; performs bounds check against `getBusCount`.
    unsafe fn activateBus(
        &self,
        media_type: MediaType,
        dir: BusDirection,
        index: int32,
        _: TBool,
    ) -> tresult {
        // SAFETY: Pure bounds validation against `getBusCount`.
        let count = unsafe { self.getBusCount(media_type, dir) };
        if index >= 0 && index < count {
            kResultOk
        } else {
            kInvalidArgument
        }
    }

    // SAFETY: VST3 COM ABI method; resets plugin state via `Mutex` when deactivated.
    unsafe fn setActive(&self, state: TBool) -> tresult {
        if state == 0 {
            match self.runtime.lock() {
                Ok(mut guard) => guard.plugin.reset(),
                Err(err) => bevy::log::error!("TonaRack VST3 setActive lock poisoned: {err}"),
            }
        }
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; caller supplies a valid or null `IBStream` COM pointer.
    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        // SAFETY: `state` is a host-supplied `IBStream` COM interface pointer (checked for null).
        let Some(stream) = (unsafe { ComRef::<IBStream>::from_raw(state) }) else {
            return kInvalidArgument;
        };
        let mut buf = [0u8; STATE_BYTES];
        let mut total = 0usize;
        while total < STATE_BYTES {
            let mut bytes_read: int32 = 0;
            let remaining = (STATE_BYTES - total) as int32;
            // SAFETY: `buf[total..]` is valid for `remaining` writes and `bytes_read` is writable.
            let rc = unsafe {
                stream.read(
                    buf.as_mut_ptr().add(total).cast::<c_void>(),
                    remaining,
                    &raw mut bytes_read,
                )
            };
            if rc != kResultOk || bytes_read <= 0 {
                return kResultFalse;
            }
            total = total.saturating_add(bytes_read as usize).min(STATE_BYTES);
        }
        if self.deserialize_state(&buf) {
            kResultOk
        } else {
            kResultFalse
        }
    }

    // SAFETY: VST3 COM ABI method; caller supplies a valid or null `IBStream` COM pointer.
    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        // SAFETY: `state` is a host-supplied `IBStream` COM interface pointer (checked for null).
        let Some(stream) = (unsafe { ComRef::<IBStream>::from_raw(state) }) else {
            return kInvalidArgument;
        };
        let mut buf = self.serialize_state();
        let mut total = 0usize;
        while total < STATE_BYTES {
            let mut written: int32 = 0;
            let remaining = (STATE_BYTES - total) as int32;
            // SAFETY: `buf[total..]` is valid for `remaining` reads and `written` is writable.
            let rc = unsafe {
                stream.write(
                    buf.as_mut_ptr().add(total).cast::<c_void>(),
                    remaining,
                    &raw mut written,
                )
            };
            if rc != kResultOk || written <= 0 {
                return kResultFalse;
            }
            total = total.saturating_add(written as usize).min(STATE_BYTES);
        }
        kResultOk
    }
}

impl IAudioProcessorTrait for TonaRackVst3Component {
    // SAFETY: VST3 COM ABI method; validates counts and non-null pointers before reading.
    unsafe fn setBusArrangements(
        &self,
        inputs: *mut SpeakerArrangement,
        num_ins: int32,
        outputs: *mut SpeakerArrangement,
        num_outs: int32,
    ) -> tresult {
        if num_ins == 1 && num_outs == 1 && !inputs.is_null() && !outputs.is_null() {
            // SAFETY: Both pointers are non-null and cover 1 `SpeakerArrangement` entry.
            let (in_arr, out_arr) = unsafe { (*inputs, *outputs) };
            if (in_arr == SpeakerArr::kStereo || in_arr == SpeakerArr::kMono)
                && (out_arr == SpeakerArr::kStereo || out_arr == SpeakerArr::kMono)
            {
                return kResultOk;
            }
        }
        kResultFalse
    }

    // SAFETY: VST3 COM ABI method; validates `index`, `dir`, and non-null `arr` before writing.
    unsafe fn getBusArrangement(
        &self,
        dir: BusDirection,
        index: int32,
        arr: *mut SpeakerArrangement,
    ) -> tresult {
        if index != 0 || arr.is_null() {
            return kInvalidArgument;
        }
        let input: BusDirection = vst3_i32(BusDirections_::kInput);
        let output: BusDirection = vst3_i32(BusDirections_::kOutput);
        if dir != input && dir != output {
            return kInvalidArgument;
        }
        // SAFETY: `arr` is non-null and writable.
        unsafe {
            *arr = SpeakerArr::kStereo;
        }
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; pure value comparison with no pointer dereference.
    unsafe fn canProcessSampleSize(&self, symbolic_sample_size: int32) -> tresult {
        if symbolic_sample_size == vst3_i32(SymbolicSampleSizes_::kSample32) {
            kResultTrue
        } else {
            kResultFalse
        }
    }

    // SAFETY: VST3 COM ABI method; pure constant return.
    unsafe fn getLatencySamples(&self) -> uint32 {
        0
    }

    // SAFETY: VST3 COM ABI method; validates `setup` non-null before reading processing config.
    unsafe fn setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        if setup.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `setup` is non-null and readable per `IAudioProcessor::setupProcessing`.
        let cfg = unsafe { &*setup };
        let Ok(mut guard) = self.runtime.lock() else {
            return kResultFalse;
        };
        let ok = guard.plugin.initialize(PluginBufferConfig {
            sample_rate: cfg.sampleRate as f32,
            max_buffer_size: cfg.maxSamplesPerBlock.max(1) as usize,
        });
        if ok { kResultOk } else { kResultFalse }
    }

    // SAFETY: VST3 COM ABI method; no raw pointers dereferenced.
    unsafe fn setProcessing(&self, _: TBool) -> tresult {
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; host guarantees `data` and its nested audio/event pointers obey VST3 `ProcessData` invariants.
    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        if data.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `data` is non-null per `IAudioProcessor::process`.
        let proc_data = unsafe { &*data };
        if proc_data.symbolicSampleSize != vst3_i32(SymbolicSampleSizes_::kSample32) {
            return kResultFalse;
        }

        // Apply incoming host parameter changes lock-free before DSP.
        let param_changes =
            // SAFETY: `inputParameterChanges` is either null or a valid `IParameterChanges` COM pointer.
            unsafe { ComRef::<IParameterChanges>::from_raw(proc_data.inputParameterChanges) };
        if let Some(changes) = param_changes {
            // SAFETY: `changes` is valid for the duration of `process`.
            let count = unsafe { changes.getParameterCount() };
            for i in 0..count {
                // SAFETY: `i` is within `0..count`.
                let queue_ptr = unsafe { changes.getParameterData(i) };
                // SAFETY: `queue_ptr` is null or a valid `IParamValueQueue`.
                if let Some(queue) = unsafe { ComRef::<IParamValueQueue>::from_raw(queue_ptr) } {
                    // SAFETY: Valid COM call on `queue`.
                    let raw_id = unsafe { queue.getParameterId() };
                    // SAFETY: Valid COM call on `queue`.
                    let pts = unsafe { queue.getPointCount() };
                    if pts > 0
                        && let Some(param_id) = TonaRackParamId::from_u32(raw_id)
                    {
                        let mut sample_offset: int32 = 0;
                        let mut value: ParamValue = 0.0;
                        // SAFETY: `pts - 1` is a valid point index; out-pointers are valid.
                        if unsafe {
                            queue.getPoint(pts - 1, &raw mut sample_offset, &raw mut value)
                        } == kResultOk
                        {
                            self.params.set_normalized(param_id, value);
                        }
                    }
                }
            }
        }

        let num_samples = proc_data.numSamples.max(0) as usize;
        if num_samples == 0 || proc_data.numOutputs <= 0 || proc_data.outputs.is_null() {
            return kResultOk;
        }

        let mut guard = match self.runtime.try_lock() {
            Ok(guard) => guard,
            Err(std::sync::TryLockError::WouldBlock) => {
                // Never block the real-time audio thread if lifecycle setup/terminate holds the lock.
                // Zero output buffers cleanly for this block.
                // SAFETY: `outputs` is checked non-null and `numOutputs > 0`.
                let out_bus = unsafe { &*proc_data.outputs };
                // SAFETY: `symbolicSampleSize == kSample32` activates `channelBuffers32`.
                let out_ch_ptrs = unsafe { out_bus.__field0.channelBuffers32 };
                let out_ch_len = out_bus
                    .numChannels
                    .clamp(0, MAX_RT_PLANAR_CHANNELS as int32)
                    as usize;
                if !out_ch_ptrs.is_null() {
                    for c in 0..out_ch_len {
                        // SAFETY: `c < out_ch_len` within host-provided `channelBuffers32`.
                        let ptr = unsafe { *out_ch_ptrs.add(c) };
                        if !ptr.is_null() {
                            // SAFETY: Host guarantees `num_samples` writable `f32` samples.
                            unsafe { core::slice::from_raw_parts_mut(ptr, num_samples) }.fill(0.0);
                        }
                    }
                }
                return kResultOk;
            }
            Err(std::sync::TryLockError::Poisoned(err)) => {
                bevy::log::error!("TonaRack VST3 process lock poisoned: {err}");
                return kResultFalse;
            }
        };
        guard.event_scratch.clear();

        // SAFETY: `inputEvents` is either null or a valid `IEventList` COM pointer.
        if let Some(event_list) = unsafe { ComRef::<IEventList>::from_raw(proc_data.inputEvents) } {
            // SAFETY: Valid COM call on `event_list`.
            let count = unsafe { event_list.getEventCount() }.clamp(0, MAX_RT_EVENTS as int32);
            let note_on_type = vst3_u16(Event_::EventTypes_::kNoteOnEvent);
            let note_off_type = vst3_u16(Event_::EventTypes_::kNoteOffEvent);
            for i in 0..count {
                // SAFETY: `Event` is a `#[repr(C)]` POD union valid when zeroed.
                let mut ev: Event = unsafe { core::mem::zeroed() };
                // SAFETY: `i` is within `0..count` and `ev` is writable.
                if unsafe { event_list.getEvent(i, &raw mut ev) } == kResultOk {
                    if ev.r#type == note_on_type {
                        // SAFETY: `ev.r#type == kNoteOnEvent` activates `noteOn`.
                        let note_on = unsafe { ev.__field0.noteOn };
                        let note = note_on.pitch.clamp(0, 127) as u8;
                        guard.event_scratch.push(PluginNoteEvent::NoteOn {
                            note,
                            velocity: note_on.velocity,
                        });
                    } else if ev.r#type == note_off_type {
                        // SAFETY: `ev.r#type == kNoteOffEvent` activates `noteOff`.
                        let note_off = unsafe { ev.__field0.noteOff };
                        let note = note_off.pitch.clamp(0, 127) as u8;
                        guard.event_scratch.push(PluginNoteEvent::NoteOff { note });
                    }
                }
            }
        }

        // Gather planar input slices on the stack (zero heap allocations on the RT thread).
        let mut in_slices: [&[f32]; MAX_RT_PLANAR_CHANNELS] = [&[]; MAX_RT_PLANAR_CHANNELS];
        let mut in_count = 0usize;
        if proc_data.numInputs > 0 && !proc_data.inputs.is_null() {
            // SAFETY: `inputs` points to at least 1 `AudioBusBuffers`.
            let in_bus = unsafe { &*proc_data.inputs };
            // SAFETY: `symbolicSampleSize == kSample32` activates `channelBuffers32`.
            let ch_ptrs = unsafe { in_bus.__field0.channelBuffers32 };
            let ch_len = in_bus.numChannels.clamp(0, MAX_RT_PLANAR_CHANNELS as int32) as usize;
            if !ch_ptrs.is_null() {
                for slot in in_slices.iter_mut().take(ch_len) {
                    // SAFETY: `in_count < ch_len` within host-provided `channelBuffers32`.
                    let ptr = unsafe { *ch_ptrs.add(in_count) };
                    if !ptr.is_null() {
                        // SAFETY: Host guarantees `num_samples` readable `f32` samples.
                        *slot = unsafe { core::slice::from_raw_parts(ptr, num_samples) };
                    }
                    in_count += 1;
                }
            }
        }

        // Gather planar output slices on the stack.
        // SAFETY: `outputs` is checked non-null and `numOutputs > 0`.
        let out_bus = unsafe { &*proc_data.outputs };
        // SAFETY: `symbolicSampleSize == kSample32` activates `channelBuffers32`.
        let out_ch_ptrs = unsafe { out_bus.__field0.channelBuffers32 };
        let out_ch_len = out_bus
            .numChannels
            .clamp(0, MAX_RT_PLANAR_CHANNELS as int32) as usize;
        if out_ch_ptrs.is_null() || out_ch_len == 0 {
            return kResultOk;
        }
        let mut out_slices: [&mut [f32]; MAX_RT_PLANAR_CHANNELS] =
            core::array::from_fn(|_| &mut [][..]);
        for (c, slot) in out_slices.iter_mut().take(out_ch_len).enumerate() {
            // SAFETY: `c < out_ch_len` within host-provided `channelBuffers32`.
            let ptr = unsafe { *out_ch_ptrs.add(c) };
            if ptr.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: Host guarantees disjoint writable `num_samples` `f32` buffers per channel.
            *slot = unsafe { core::slice::from_raw_parts_mut(ptr, num_samples) };
        }

        let ProcessorRuntime {
            plugin,
            event_scratch,
        } = &mut *guard;
        plugin.process_planar(
            &in_slices[..in_count],
            &mut out_slices[..out_ch_len],
            event_scratch,
        );
        drop(guard);
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; pure constant return.
    unsafe fn getTailSamples(&self) -> uint32 {
        0
    }
}

impl IEditControllerTrait for TonaRackVst3Component {
    // SAFETY: VST3 COM ABI method; delegates to `IComponentTrait::setState` which validates `state`.
    unsafe fn setComponentState(&self, state: *mut IBStream) -> tresult {
        // SAFETY: Forward to identical state deserialization routine.
        unsafe { IComponentTrait::setState(self, state) }
    }

    // SAFETY: VST3 COM ABI method; delegates to `IComponentTrait::setState` which validates `state`.
    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        // SAFETY: Single-component plugin shares one state blob.
        unsafe { IComponentTrait::setState(self, state) }
    }

    // SAFETY: VST3 COM ABI method; delegates to `IComponentTrait::getState` which validates `state`.
    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        // SAFETY: Single-component plugin shares one state blob.
        unsafe { IComponentTrait::getState(self, state) }
    }

    // SAFETY: VST3 COM ABI method; pure constant parameter count.
    unsafe fn getParameterCount(&self) -> int32 {
        PARAM_COUNT as int32
    }

    // SAFETY: VST3 COM ABI method; validates `param_index` and non-null `info` before writing.
    unsafe fn getParameterInfo(&self, param_index: int32, info: *mut ParameterInfo) -> tresult {
        if info.is_null() {
            return kInvalidArgument;
        }
        let Ok(idx) = usize::try_from(param_index) else {
            return kInvalidArgument;
        };
        let Some(&param_id) = TonaRackParamId::ALL.get(idx) else {
            return kInvalidArgument;
        };
        // SAFETY: `info` is non-null and writable per `IEditController::getParameterInfo`.
        let out = unsafe { &mut *info };
        out.id = param_id as ParamID;
        copy_str_to_utf16(param_id.title(), &mut out.title);
        copy_str_to_utf16(param_id.key(), &mut out.shortTitle);
        copy_str_to_utf16(param_id.units(), &mut out.units);
        out.stepCount = 0;
        out.defaultNormalizedValue = param_id.default_normalized();
        out.unitId = 0;
        out.flags = vst3_i32(ParameterInfo_::ParameterFlags_::kCanAutomate);
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; validates `id` and non-null `string` before writing UTF-16.
    unsafe fn getParamStringByValue(
        &self,
        id: ParamID,
        value_normalized: ParamValue,
        string: *mut String128,
    ) -> tresult {
        if string.is_null() {
            return kInvalidArgument;
        }
        let Some(param_id) = TonaRackParamId::from_u32(id) else {
            return kInvalidArgument;
        };
        let plain = param_id.normalized_to_plain(value_normalized);
        let formatted = format!("{plain:.3}");
        // SAFETY: `string` is non-null and points to `String128`.
        copy_str_to_utf16(&formatted, unsafe { &mut *string });
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; caller supplies NUL-terminated UTF-16 `string` and writable `value_normalized`.
    unsafe fn getParamValueByString(
        &self,
        id: ParamID,
        string: *mut TChar,
        value_normalized: *mut ParamValue,
    ) -> tresult {
        if string.is_null() || value_normalized.is_null() {
            return kInvalidArgument;
        }
        let Some(param_id) = TonaRackParamId::from_u32(id) else {
            return kInvalidArgument;
        };
        let mut units = Vec::new();
        for offset in 0..128usize {
            // SAFETY: `string` is a NUL-terminated UTF-16 `TChar` buffer up to 128 code units.
            let ch = unsafe { *string.add(offset) };
            if ch == 0 {
                break;
            }
            units.push(ch);
        }
        let text = String::from_utf16_lossy(&units);
        let trimmed = text.trim();
        let unit_suffix = param_id.units();
        let numeric = if !unit_suffix.is_empty() && trimmed.len() >= unit_suffix.len() {
            let split_at = trimmed.len() - unit_suffix.len();
            if trimmed.is_char_boundary(split_at)
                && trimmed[split_at..].eq_ignore_ascii_case(unit_suffix)
            {
                trimmed[..split_at].trim()
            } else {
                trimmed
            }
        } else {
            trimmed
        };
        let Ok(plain) = numeric.parse::<f64>() else {
            return kResultFalse;
        };
        if !plain.is_finite() {
            return kResultFalse;
        }
        // SAFETY: `value_normalized` is non-null and writable.
        unsafe {
            *value_normalized = param_id.plain_to_normalized(plain);
        }
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; pure value conversion with no pointer dereference.
    unsafe fn normalizedParamToPlain(
        &self,
        id: ParamID,
        value_normalized: ParamValue,
    ) -> ParamValue {
        TonaRackParamId::from_u32(id).map_or(value_normalized, |param_id| {
            param_id.normalized_to_plain(value_normalized)
        })
    }

    // SAFETY: VST3 COM ABI method; pure value conversion with no pointer dereference.
    unsafe fn plainParamToNormalized(&self, id: ParamID, plain_value: ParamValue) -> ParamValue {
        TonaRackParamId::from_u32(id).map_or(plain_value, |param_id| {
            param_id.plain_to_normalized(plain_value)
        })
    }

    // SAFETY: VST3 COM ABI method; reads atomic normalized parameter value without raw pointers.
    unsafe fn getParamNormalized(&self, id: ParamID) -> ParamValue {
        TonaRackParamId::from_u32(id).map_or(0.0, |param_id| self.params.get_normalized(param_id))
    }

    // SAFETY: VST3 COM ABI method; updates atomic normalized parameter value without raw pointers.
    unsafe fn setParamNormalized(&self, id: ParamID, value: ParamValue) -> tresult {
        let Some(param_id) = TonaRackParamId::from_u32(id) else {
            return kInvalidArgument;
        };
        self.params.set_normalized(param_id, value);
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; ignores component handler without dereferencing it.
    unsafe fn setComponentHandler(&self, _: *mut IComponentHandler) -> tresult {
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; `name` is checked for null via `c_str_bytes` per VST3 ABI.
    unsafe fn createView(&self, name: FIDString) -> *mut IPlugView {
        if c_str_bytes(name) != Some(b"editor") {
            return core::ptr::null_mut();
        }
        let view = ComWrapper::new(TonaRackPlugView::new(TonaRackVst3Plugin::editor()));
        view.to_com_ptr::<IPlugView>()
            .map_or(core::ptr::null_mut(), ComPtr::into_raw)
    }
}

/// VST3 `IPlugView` adapter hosting [`TonaRackPluginEditor`].
#[derive(Debug)]
pub struct TonaRackPlugView {
    editor: TonaRackPluginEditor,
    handle: Mutex<Option<EditorHandle>>,
}

impl TonaRackPlugView {
    const fn new(editor: TonaRackPluginEditor) -> Self {
        Self {
            editor,
            handle: Mutex::new(None),
        }
    }
}

impl Class for TonaRackPlugView {
    type Interfaces = (IPlugView,);
}

impl IPlugViewTrait for TonaRackPlugView {
    // SAFETY: VST3 COM ABI method; `platform_type` is null-checked in `c_str_bytes`.
    unsafe fn isPlatformTypeSupported(&self, platform_type: FIDString) -> tresult {
        let Some(req) = c_str_bytes(platform_type) else {
            return kInvalidArgument;
        };
        let supported = [
            c_str_bytes(kPlatformTypeX11EmbedWindowID),
            c_str_bytes(kPlatformTypeNSView),
            c_str_bytes(kPlatformTypeHWND),
        ]
        .contains(&Some(req));
        if supported { kResultTrue } else { kResultFalse }
    }

    // SAFETY: VST3 COM ABI method; host guarantees `parent` matches `platform_type` while attached.
    unsafe fn attached(&self, parent: *mut c_void, platform_type: FIDString) -> tresult {
        let Some(req) = c_str_bytes(platform_type) else {
            return kInvalidArgument;
        };
        let handle = if Some(req) == c_str_bytes(kPlatformTypeX11EmbedWindowID) {
            ParentWindowHandle::X11Window(parent as usize as u32)
        } else if Some(req) == c_str_bytes(kPlatformTypeNSView) {
            ParentWindowHandle::AppKitNsView(parent)
        } else if Some(req) == c_str_bytes(kPlatformTypeHWND) {
            ParentWindowHandle::Win32Hwnd(parent)
        } else {
            return kResultFalse;
        };
        let spawned = self.editor.spawn(handle);
        match self.handle.lock() {
            Ok(mut guard) => *guard = Some(spawned),
            Err(err) => bevy::log::error!("TonaRack VST3 view attach lock poisoned: {err}"),
        }
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; drops editor handle behind a safe `Mutex`.
    unsafe fn removed(&self) -> tresult {
        match self.handle.lock() {
            Ok(mut guard) => *guard = None,
            Err(err) => bevy::log::error!("TonaRack VST3 view remove lock poisoned: {err}"),
        }
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; no raw pointer dereference.
    unsafe fn onWheel(&self, _: f32) -> tresult {
        kResultFalse
    }

    // SAFETY: VST3 COM ABI method; no raw pointer dereference.
    unsafe fn onKeyDown(&self, _: char16, _: int16, _: int16) -> tresult {
        kResultFalse
    }

    // SAFETY: VST3 COM ABI method; no raw pointer dereference.
    unsafe fn onKeyUp(&self, _: char16, _: int16, _: int16) -> tresult {
        kResultFalse
    }

    // SAFETY: VST3 COM ABI method; validates `size` non-null before writing `ViewRect`.
    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        if size.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: `size` is non-null and writable per `IPlugView::getSize`.
        unsafe {
            *size = ViewRect {
                left: 0,
                top: 0,
                right: EDITOR_DEFAULT_WIDTH as int32,
                bottom: EDITOR_DEFAULT_HEIGHT as int32,
            };
        }
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; ignores new size without dereferencing it.
    unsafe fn onSize(&self, _: *mut ViewRect) -> tresult {
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; no raw pointer dereference.
    unsafe fn onFocus(&self, _: TBool) -> tresult {
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; ignores frame without dereferencing it.
    unsafe fn setFrame(&self, _: *mut IPlugFrame) -> tresult {
        kResultOk
    }

    // SAFETY: VST3 COM ABI method; pure constant return.
    unsafe fn canResize(&self) -> tresult {
        kResultFalse
    }

    // SAFETY: VST3 COM ABI method; ignores rect without dereferencing it.
    unsafe fn checkSizeConstraint(&self, _: *mut ViewRect) -> tresult {
        kResultOk
    }
}

/// VST3 dynamic-library entrypoint returning a freshly allocated `IPluginFactory` COM pointer.
// SAFETY: Exported VST3 C ABI entrypoint required by hosts; symbol name is unique in this cdylib.
#[unsafe(no_mangle)]
pub extern "system" fn GetPluginFactory() -> *mut c_void {
    let factory = ComWrapper::new(TonaRackVst3Factory);
    factory
        .to_com_ptr::<IPluginFactory>()
        .map_or(core::ptr::null_mut(), |ptr| ptr.into_raw().cast::<c_void>())
}

/// Linux VST3 module init symbol required by compliant hosts.
// SAFETY: Exported Linux VST3 module init symbol; no symbol collision in this cdylib.
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
pub const extern "C" fn ModuleEntry(_: *mut c_void) -> bool {
    true
}

/// Linux VST3 module teardown symbol required by compliant hosts.
// SAFETY: Exported Linux VST3 module teardown symbol; no symbol collision in this cdylib.
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
pub const extern "C" fn ModuleExit() -> bool {
    true
}

/// macOS VST3 bundle init symbol required by compliant hosts.
// SAFETY: Exported macOS VST3 bundle init symbol; no symbol collision in this cdylib.
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
pub const extern "C" fn bundleEntry(_: *mut c_void) -> bool {
    true
}

/// macOS VST3 bundle teardown symbol required by compliant hosts.
// SAFETY: Exported macOS VST3 bundle teardown symbol; no symbol collision in this cdylib.
#[cfg(target_os = "macos")]
#[unsafe(no_mangle)]
pub const extern "C" fn bundleExit() -> bool {
    true
}

/// Windows VST3 DLL init symbol required by compliant hosts.
// SAFETY: Exported Windows VST3 DLL init symbol; no symbol collision in this cdylib.
#[cfg(target_os = "windows")]
#[unsafe(no_mangle)]
pub const extern "system" fn InitDll() -> bool {
    true
}

/// Windows VST3 DLL teardown symbol required by compliant hosts.
// SAFETY: Exported Windows VST3 DLL teardown symbol; no symbol collision in this cdylib.
#[cfg(target_os = "windows")]
#[unsafe(no_mangle)]
pub const extern "system" fn ExitDll() -> bool {
    true
}
