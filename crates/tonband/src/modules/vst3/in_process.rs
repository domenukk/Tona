use std::ffi::{c_char, c_void};

use audio_engine_macros::audio_node;
use libloading::Symbol;
use vst3::{
    ComPtr,
    Steinberg::{
        IPluginBaseTrait, IPluginFactory, IPluginFactoryTrait, PClassInfo,
        Vst::{
            BusDirections_, IAudioProcessor, IAudioProcessor_iid, IAudioProcessorTrait, IComponent,
            IComponent_iid, IComponentTrait, ProcessData, ProcessModes_, ProcessSetup,
            SymbolicSampleSizes_,
        },
        kNotImplemented, kResultOk,
    },
};

use super::host_context::{
    LoadedVst3Library, VST3_FALSE, VST3_TRUE, Vst3AudioBusSet, configure_event_buses,
    static_host_context_ptr, vst3_i32,
};
use crate::{
    ProcessContext, buffer_pool::AudioBufferPool, graph::buffers::audio_buffer::AudioBuffer,
};

const VST3_FACTORY_SYMBOL: &[u8] = b"GetPluginFactory\0";
const AUDIO_MODULE_CLASS_CATEGORY: &str = "Audio Module Class";
const TUID_LEN: usize = 16;
const DEFAULT_MAX_FRAMES: usize = 8192;
const DEFAULT_SAMPLE_RATE: f64 = 44_100.0;
const MAX_VST3_BLOCK_FRAMES: usize = i32::MAX as usize;
const UNITY_GAIN: f32 = 1.0;

#[derive(Default)]
#[audio_node]
#[node(
    name = "InProcessVst3",
    doc = "docs/modules/vst3.md",
    leading = "source"
)]
#[inputs(audio_in(Audio, required, doc = "Audio Input"))]
#[outputs(audio_out(Audio, required, doc = "Main Audio Output"))]
pub struct Vst3Node {
    component: Option<ComPtr<IComponent>>,
    processor: Option<ComPtr<IAudioProcessor>>,
    library: Option<LoadedVst3Library>,
    input_buses: Vst3AudioBusSet,
    output_buses: Vst3AudioBusSet,
    component_initialized: bool,
    component_active: bool,
    processing_active: bool,
    sample_rate: f64,
    max_frames: usize,
}

impl Drop for Vst3Node {
    fn drop(&mut self) {
        self.deactivate_processing_if_needed();
        if self.component_initialized {
            if let Some(ref comp) = self.component {
                // SAFETY: `comp` is a valid VST3 component that returned `kResultOk` from
                // `IPluginBase::initialize` and has already been transitioned to inactive.
                let rc = unsafe { comp.terminate() };
                if rc != kResultOk {
                    crate::logging::warn!("VST3 IComponent::terminate returned status {rc}");
                }
            }
            self.component_initialized = false;
        }
        // Release all COM references strictly before `LoadedVst3Library::drop` invokes
        // `ModuleExit`/`bundleExit`/`ExitDll` and unloads the shared library.
        drop(self.processor.take());
        drop(self.component.take());
        drop(self.library.take());
    }
}

impl std::fmt::Debug for Vst3Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vst3Node")
            .field("component", &self.component.as_ref().map(|_| "ComPtr"))
            .field("processor", &self.processor.as_ref().map(|_| "ComPtr"))
            .field(
                "module_entered",
                &self
                    .library
                    .as_ref()
                    .is_some_and(LoadedVst3Library::module_entered),
            )
            .field("component_initialized", &self.component_initialized)
            .field("component_active", &self.component_active)
            .field("processing_active", &self.processing_active)
            .field("sample_rate", &self.sample_rate)
            .field("max_frames", &self.max_frames)
            .finish_non_exhaustive()
    }
}

// SAFETY: All raw pointers (`Vst3AudioBusSet` channel tables and COM `ComPtr`s) are exclusively
// owned by this `Vst3Node` instance and accessed through `&mut self` during activation, processing,
// and teardown; `_library` stays resident until after all COM pointers and buffers stop executing.
unsafe impl Send for Vst3Node {}
// SAFETY: Shared `&self` accessors never invoke mutable COM methods or dereference audio buffers;
// all mutation requires `&mut self`.
unsafe impl Sync for Vst3Node {}

impl Vst3Node {
    fn deactivate_processing_if_needed(&mut self) {
        if self.processing_active {
            if let Some(ref proc) = self.processor {
                // SAFETY: `proc` is a valid VST3 processor that returned `kResultOk` from `setProcessing(1)`.
                let rc = unsafe { proc.setProcessing(VST3_FALSE) };
                if rc != kResultOk && rc != kNotImplemented {
                    crate::logging::warn!("VST3 setProcessing(false) returned status {rc}");
                }
            }
            self.processing_active = false;
        }
        if self.component_active {
            if let Some(ref comp) = self.component {
                // SAFETY: `comp` is a valid VST3 component that returned `kResultOk` from `setActive(1)`.
                let rc = unsafe { comp.setActive(VST3_FALSE) };
                if rc != kResultOk {
                    crate::logging::warn!("VST3 setActive(false) returned status {rc}");
                }
            }
            self.component_active = false;
        }
    }

    /// Configures buses, pre-allocates separate input/output planar buffers sized to `block_frames`,
    /// verifies `setupProcessing` and `setActive(1)` return `kResultOk`, and starts processing.
    fn configure_and_activate(
        &mut self,
        sample_rate: f64,
        max_frames: usize,
    ) -> Result<(), String> {
        let sanitized_sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            DEFAULT_SAMPLE_RATE
        };
        let block_frames = max_frames.clamp(1, MAX_VST3_BLOCK_FRAMES);

        self.deactivate_processing_if_needed();

        let (Some(comp), Some(proc)) = (&self.component, &self.processor) else {
            return Err(String::from("VST3 component or processor missing"));
        };
        if !self.component_initialized {
            return Err(String::from("VST3 component is not initialized"));
        }

        // SAFETY: `comp` is initialized and inactive (deactivated above).
        unsafe {
            self.input_buses
                .configure(comp, vst3_i32(BusDirections_::kInput), block_frames)?;
            self.output_buses
                .configure(comp, vst3_i32(BusDirections_::kOutput), block_frames)?;
            configure_event_buses(comp);
        }

        let mut setup = ProcessSetup {
            processMode: vst3_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: vst3_i32(SymbolicSampleSizes_::kSample32),
            maxSamplesPerBlock: block_frames as i32,
            sampleRate: sanitized_sr,
        };
        // SAFETY: `proc` is a valid initialized `IAudioProcessor` in inactive state; `setup` is valid.
        let setup_rc = unsafe { proc.setupProcessing(&raw mut setup) };
        if setup_rc != kResultOk {
            return Err(format!(
                "VST3 IAudioProcessor::setupProcessing failed with status {setup_rc}"
            ));
        }

        // SAFETY: `comp` is initialized with configured buses and completed `setupProcessing`.
        let active_rc = unsafe { comp.setActive(VST3_TRUE) };
        if active_rc != kResultOk {
            return Err(format!(
                "VST3 IComponent::setActive(true) failed with status {active_rc}"
            ));
        }
        self.component_active = true;

        // SAFETY: `comp` is now active; starting real-time processing (`kNotImplemented` is
        // permitted by the Steinberg VST3 specification for stateless processors).
        let proc_rc = unsafe { proc.setProcessing(VST3_TRUE) };
        if proc_rc == kResultOk {
            self.processing_active = true;
        } else if proc_rc != kNotImplemented {
            self.deactivate_processing_if_needed();
            return Err(format!(
                "VST3 IAudioProcessor::setProcessing(true) failed with status {proc_rc}"
            ));
        }

        self.sample_rate = sanitized_sr;
        self.max_frames = block_frames;
        Ok(())
    }

    /// Instantiates a VST3 audio module class from `factory`, requiring both valid `IComponent`
    /// and `IAudioProcessor` COM interfaces.
    ///
    /// # Safety
    /// `factory` must be a valid `IPluginFactory` and `cid` a valid class TUID from `getClassInfo`.
    unsafe fn instantiate_audio_module(
        factory: &ComPtr<IPluginFactory>,
        cid: &[c_char; TUID_LEN],
    ) -> Result<(ComPtr<IComponent>, ComPtr<IAudioProcessor>), String> {
        let mut instance: *mut c_void = std::ptr::null_mut();
        // SAFETY: Standard VST3 COM factory call requesting `IAudioProcessor`, then requiring `IComponent`.
        let proc_res = unsafe {
            factory.createInstance(
                cid.as_ptr(),
                IAudioProcessor_iid.as_ptr(),
                &raw mut instance,
            )
        };
        if proc_res == kResultOk
            && !instance.is_null()
            // SAFETY: Non-null COM pointer returned with refcount 1 by `createInstance`.
            && let Some(processor) = unsafe { ComPtr::from_raw(instance.cast::<IAudioProcessor>()) }
        {
            let component = processor.cast::<IComponent>().ok_or_else(|| {
                String::from("VST3 IAudioProcessor does not implement IComponent")
            })?;
            return Ok((component, processor));
        }

        instance = std::ptr::null_mut();
        // SAFETY: Standard VST3 COM factory call requesting `IComponent`, then requiring `IAudioProcessor`.
        let comp_res = unsafe {
            factory.createInstance(cid.as_ptr(), IComponent_iid.as_ptr(), &raw mut instance)
        };
        if comp_res == kResultOk
            && !instance.is_null()
            // SAFETY: Non-null COM pointer returned with refcount 1 by `createInstance`.
            && let Some(component) = unsafe { ComPtr::from_raw(instance.cast::<IComponent>()) }
        {
            let processor = component
                .cast::<IAudioProcessor>()
                .ok_or_else(|| String::from("VST3 IComponent does not expose IAudioProcessor"))?;
            return Ok((component, processor));
        }

        Err(format!(
            "VST3 createInstance failed (IAudioProcessor={proc_res}, IComponent={comp_res})"
        ))
    }

    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        let sanitized_sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            DEFAULT_SAMPLE_RATE
        };
        let block_frames = max_frames.clamp(1, MAX_VST3_BLOCK_FRAMES);

        if self.component.is_none() || self.processor.is_none() || !self.component_initialized {
            self.sample_rate = sanitized_sr;
            self.max_frames = block_frames;
            return;
        }
        if self.component_active
            && (sanitized_sr - self.sample_rate).abs() <= f64::EPSILON
            && block_frames == self.max_frames
        {
            return;
        }
        if let Err(err) = self.configure_and_activate(sanitized_sr, block_frames) {
            crate::logging::warn!("Vst3Node::activate_impl failed: {err}");
        }
    }

    /// Loads, initializes, and activates a VST3 plugin from the given shared library path.
    ///
    /// # Errors
    ///
    /// Returns an error if the library cannot be loaded, its platform module entry fails,
    /// `GetPluginFactory` is missing or null, no valid `Audio Module Class` exposing both
    /// `IComponent` and `IAudioProcessor` is found, or `initialize`/`setupProcessing`/`setActive`
    /// fails.
    pub fn new(path: &str) -> Result<Self, String> {
        let loaded_lib = LoadedVst3Library::open(path)?;
        let (component, processor) = {
            let lib = loaded_lib
                .library()
                .ok_or_else(|| String::from("VST3 library handle unavailable"))?;
            let get_factory: Symbol<unsafe extern "system" fn() -> *mut IPluginFactory> =
                // SAFETY: Standard VST3 binary entry point `GetPluginFactory`.
                unsafe { lib.get(VST3_FACTORY_SYMBOL) }.map_err(|err| err.to_string())?;
            // SAFETY: `ModuleEntry`/`bundleEntry`/`InitDll` succeeded (if present); invoking factory getter.
            let raw_factory = unsafe { get_factory() };
            let factory =
                // SAFETY: `GetPluginFactory` returns a valid `IPluginFactory` COM reference (or null).
                unsafe { ComPtr::from_raw(raw_factory) }
                    .ok_or_else(|| String::from("GetPluginFactory returned null"))?;

            // SAFETY: FFI call to valid `IPluginFactory`.
            let count = unsafe { factory.countClasses() };
            let mut last_err: Option<String> = None;
            let mut found: Option<(ComPtr<IComponent>, ComPtr<IAudioProcessor>)> = None;

            for idx in 0..count {
                // SAFETY: `PClassInfo` is a POD `#[repr(C)]` struct valid when zero-initialized.
                let mut info: PClassInfo = unsafe { std::mem::zeroed() };
                // SAFETY: FFI call to populate `info` for class index `idx`.
                if unsafe { factory.getClassInfo(idx, &raw mut info) } != kResultOk {
                    continue;
                }
                if c_str_to_str(&info.category) != AUDIO_MODULE_CLASS_CATEGORY {
                    continue;
                }
                // SAFETY: `factory` is valid and `info.cid` was populated by `getClassInfo`.
                match unsafe { Self::instantiate_audio_module(&factory, &info.cid) } {
                    Ok(pair) => {
                        found = Some(pair);
                        break;
                    }
                    Err(err) => {
                        last_err = Some(err);
                    }
                }
            }
            // `factory` drops at the end of this block, releasing its COM ref before `loaded_lib`
            // could ever invoke `ModuleExit` on an early-return error.
            match found {
                Some(pair) => pair,
                None => {
                    return Err(last_err
                        .unwrap_or_else(|| String::from("No Audio Module Class found in plugin")));
                }
            }
        };

        // Construct `Vst3Node` before `initialize` so any subsequent failure runs `Vst3Node::drop`
        // in strict reverse COM order (`setActive(0)` -> `terminate()` -> COM release -> `ModuleExit`).
        let mut node = Self {
            component: Some(component),
            processor: Some(processor),
            library: Some(loaded_lib),
            input_buses: Vst3AudioBusSet::default(),
            output_buses: Vst3AudioBusSet::default(),
            component_initialized: false,
            component_active: false,
            processing_active: false,
            sample_rate: DEFAULT_SAMPLE_RATE,
            max_frames: DEFAULT_MAX_FRAMES,
        };

        let host_ctx = static_host_context_ptr();
        if let Some(ref comp) = node.component {
            // SAFETY: `comp` is a newly created uninitialized `IComponent`; `host_ctx` points to
            // our valid `'static` `IHostApplication` COM implementation.
            let init_rc = unsafe { comp.initialize(host_ctx) };
            if init_rc != kResultOk {
                return Err(format!(
                    "VST3 IComponent::initialize failed with status {init_rc}"
                ));
            }
            node.component_initialized = true;
        }

        node.configure_and_activate(DEFAULT_SAMPLE_RATE, DEFAULT_MAX_FRAMES)?;
        Ok(node)
    }

    pub(crate) fn process(
        &mut self,
        inputs: Vst3NodeInputs,
        outputs: &mut Vst3NodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        if !self.component_active || self.max_frames == 0 || self.processor.is_none() {
            let fallback = inputs
                .audio_in
                .unwrap_or_else(|| pool.get_audio_buffer_zeroed(frames, context.channels.max(1)));
            outputs.set_audio_out(fallback, pool);
            return;
        }

        let in_channels = inputs.audio_in.as_ref().map_or(0, AudioBuffer::channels);
        let out_channels = self
            .output_buses
            .resolve_output_channels(in_channels, context.channels);

        let can_reuse_input_for_output = inputs.audio_in.as_ref().is_some_and(|buf| {
            buf.channels() == out_channels
                && buf.frames() == frames
                && (buf.gain - UNITY_GAIN).abs() <= f32::EPSILON
        });

        let (mut out_buf, separate_in) =
            if can_reuse_input_for_output && let Some(buf) = inputs.audio_in {
                (buf, None)
            } else {
                (
                    pool.get_audio_buffer_zeroed(frames, out_channels),
                    inputs.audio_in,
                )
            };

        let total_frames = frames.min(out_buf.frames());
        let max_chunk = self.max_frames;
        let mut frame_offset = 0usize;

        while frame_offset < total_frames {
            let chunk_frames = (total_frames - frame_offset).min(max_chunk);
            if let Some(ref in_buf) = separate_in {
                self.input_buses.stage_input_chunk(
                    Some((
                        in_buf.as_raw(),
                        in_buf.channels(),
                        in_buf.frames(),
                        in_buf.gain,
                    )),
                    frame_offset,
                    chunk_frames,
                );
            } else if in_channels > 0 {
                // Read `[frame_offset..frame_offset + chunk_frames]` into the disjoint `input_buses`
                // buffers before `proc.process` runs and before writing the chunk back to `out_buf`.
                self.input_buses.stage_input_chunk(
                    Some((
                        out_buf.as_raw(),
                        out_buf.channels(),
                        out_buf.frames(),
                        out_buf.gain,
                    )),
                    frame_offset,
                    chunk_frames,
                );
            } else {
                self.input_buses
                    .stage_input_chunk(None, frame_offset, chunk_frames);
            }

            self.output_buses.prepare_output_chunk(chunk_frames);

            let (in_ptr, in_count) = self.input_buses.ffi_ptr_and_len();
            let (out_ptr, out_count) = self.output_buses.ffi_ptr_and_len();

            // SAFETY: `ProcessData` is a plain `#[repr(C)]` FFI struct valid when zero-initialized.
            let mut process_data: ProcessData = unsafe { std::mem::zeroed() };
            process_data.processMode = vst3_i32(ProcessModes_::kRealtime);
            process_data.symbolicSampleSize = vst3_i32(SymbolicSampleSizes_::kSample32);
            process_data.numSamples = chunk_frames as i32;
            process_data.numInputs = in_count;
            process_data.inputs = in_ptr;
            process_data.numOutputs = out_count;
            process_data.outputs = out_ptr;

            let process_succeeded = if let Some(ref proc) = self.processor {
                // SAFETY: `proc` is an activated VST3 processor; `inputs` and `outputs` point to
                // disjoint pre-allocated `AudioBusBuffers` arrays whose channel buffers each hold
                // at least `self.max_frames >= chunk_frames` initialized `f32` samples.
                unsafe { proc.process(&raw mut process_data) == kResultOk }
            } else {
                false
            };

            self.output_buses.interleave_output_chunk(
                &mut out_buf,
                frame_offset,
                chunk_frames,
                process_succeeded,
            );
            frame_offset += chunk_frames;
        }

        if let Some(in_buf) = separate_in {
            pool.return_audio_buffer(in_buf);
        }
        outputs.set_audio_out(out_buf, pool);
    }
}

fn c_str_to_str(arr: &[c_char]) -> &str {
    let len = arr.iter().position(|&c| c == 0).unwrap_or(arr.len());
    // SAFETY: `arr` is a valid `&[c_char]` slice and `len <= arr.len()`;
    // reinterpreting `c_char` as `u8` has identical size and alignment (1).
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(arr.as_ptr().cast::<u8>(), len) })
        .unwrap_or("")
}
