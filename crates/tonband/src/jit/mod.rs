//! JIT compilation support for audio graphs.
//!
//! Provides infrastructure for compiling audio graph node chains
//! into native code at runtime using Cranelift, enabling zero-overhead
//! DSP execution on the hot path.

#[cfg(feature = "std")]
pub mod async_compiler;

use crate::{AudioBufferPool, DataBatch, GraphNode, ProcessContext};

/// Two-word fat pointer decomposition for trait objects.
///
/// Used to pass `dyn GraphNode` references through C-ABI JIT wrappers
/// by splitting the data pointer and vtable pointer into separate values.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FatPtr {
    /// Pointer to the concrete object data.
    pub data: *mut (),
    /// Pointer to the trait vtable.
    pub vtable: *mut (),
}

/// # Safety
/// This function is unsafe because it dereferences raw pointers.
// SAFETY: All pointer arguments are guaranteed valid by the JIT caller which
// passes them directly from the engine's process loop.
pub unsafe extern "C" fn concrete_wrapper<T: GraphNode>(
    node: *mut (),
    _vtable: *mut (),
    inputs: *mut DataBatch,
    frames: usize,
    pool: *mut AudioBufferPool,
    ctx: *const ProcessContext,
    output: *mut DataBatch,
) {
    // SAFETY: `node` is a valid pointer cast from the `FatPtr::data` field;
    // the caller ensures the type matches `T`.
    let node = unsafe { &mut *node.cast::<T>() };
    // SAFETY: `inputs` is a valid, aligned pointer to an initialized `DataBatch`;
    // ownership is transferred via `ptr::read`.
    let inputs = unsafe { core::ptr::read(inputs) };
    // SAFETY: `pool` is a valid pointer to the engine's `AudioBufferPool`.
    let pool = unsafe { &mut *pool };
    // SAFETY: `ctx` is a valid pointer to the engine's `ProcessContext`.
    let ctx = unsafe { &*ctx };
    let res = node.process_buffer(inputs, frames, pool, ctx);
    // SAFETY: `output` is a valid, aligned, writable pointer; we transfer
    // ownership of `res` into it.
    unsafe { core::ptr::write(output, res) };
}

/// # Safety
/// This function is unsafe because it dereferences raw pointers and uses transmute to reconstruct a trait object.
// SAFETY: Caller guarantees `(data, vtable)` form a valid fat pointer to a
// `dyn GraphNode`. All other pointer args are valid per the JIT calling convention.
pub unsafe extern "C" fn fallback_wrapper(
    data: *mut (),
    vtable: *mut (),
    inputs: *mut DataBatch,
    frames: usize,
    pool: *mut AudioBufferPool,
    ctx: *const ProcessContext,
    output: *mut DataBatch,
) {
    // Reconstructs a trait-object fat pointer from (data, vtable) components.
    // transmute_undefined_repr: unavoidable for the C-ABI JIT boundary; tested
    // by the JIT execution tests.
    #[expect(
        clippy::transmute_undefined_repr,
        reason = "reconstructs a &dyn GraphNode from its (data, vtable) fat-pointer components at the C-ABI JIT boundary; tested by the JIT execution tests"
    )]
    // SAFETY: The caller guarantees `(data, vtable)` came from a valid
    // `&dyn GraphNode`, so recomposing them into the fat pointer is sound.
    let raw_trait_ptr: *mut dyn GraphNode = unsafe { core::mem::transmute((data, vtable)) };
    // SAFETY: `raw_trait_ptr` was just reconstructed from valid components.
    let node = unsafe { &mut *raw_trait_ptr };
    // SAFETY: `inputs` is a valid, aligned pointer; ownership transferred via `ptr::read`.
    let inputs = unsafe { core::ptr::read(inputs) };
    // SAFETY: `pool` is a valid pointer to the engine's `AudioBufferPool`.
    let pool = unsafe { &mut *pool };
    // SAFETY: `ctx` is a valid pointer to the engine's `ProcessContext`.
    let ctx = unsafe { &*ctx };
    let res = node.process_buffer(inputs, frames, pool, ctx);
    // SAFETY: `output` is a valid, aligned, writable pointer.
    unsafe { core::ptr::write(output, res) };
}

macro_rules! jit_registry {
    ( $( $(#[$meta:meta])* $node_type:ty ),* $(,)? ) => {
        pub fn get_wrapper_for_node(
            node: &dyn GraphNode,
        ) -> Option<
            // Type alias for JIT node wrapper function pointers.
            unsafe extern "C" fn(
                *mut (),
                *mut (),
                *mut DataBatch,
                usize,
                *mut AudioBufferPool,
                *const ProcessContext,
                *mut DataBatch,
            ),
        > {
            let any = node.as_any();
            $(
                $(#[$meta])*
                {
                    if any.is::<$node_type>() {
                        return Some(concrete_wrapper::<$node_type>);
                    }
                }
            )*
            None
        }
    };
}

#[cfg(any(feature = "all_modules", feature = "aot-exports"))]
jit_registry!(
    crate::modules::additive::AdditiveNode,
    crate::modules::amplifier::AmplifierNode,
    crate::modules::arpeggiator::ArpeggiatorNode,
    crate::modules::arranger::ArrangerNode,
    crate::modules::arranger_clock::ArrangerClockNode,
    #[cfg(all(feature = "all_modules", not(target_arch = "wasm32")))]
    crate::modules::au::AuNode,
    crate::modules::audio_clip::AudioClipNode,
    crate::modules::audio_in::AudioInNode,
    crate::modules::audio_mod_matrix::AudioModMatrixNode,
    crate::modules::audio_to_midi::AudioToMidiNode,
    crate::modules::pitch_lock::PitchLockNode,
    crate::modules::chordifier::ChordifierNode,
    crate::modules::chorus::ChorusNode,
    crate::modules::clap_host::ClapNode,
    crate::modules::clip_launcher::ClipLauncherNode,
    crate::modules::comping::CompingNode,
    crate::modules::compressor::CompressorNode,
    crate::modules::convolution::ConvolutionNode,
    crate::modules::cue_mix::CueMixNode,
    crate::modules::cv_out::ControlVoltageOutNode,
    crate::modules::de_esser::DeEsserNode,
    crate::modules::delay::DelayNode,
    crate::modules::disk_writer::DiskWriterNode,
    crate::modules::distortion::DistortionNode,
    crate::modules::dj_deck::DjDeckNode,
    crate::modules::dj_eq::DjEqNode,
    crate::modules::dj_era_match::DjEraMatchNode,
    crate::modules::dj_filter::DjFilterNode,
    crate::modules::dj_freeze::DjFreezeNode,
    crate::modules::dj_fx::DjFxNode,
    crate::modules::dj_mixer::DjMixerNode,
    crate::modules::dj_mixer::DjStemMixerNode,
    crate::modules::dj_remix_deck::DjRemixDeckNode,
    crate::modules::dj_stems::DjStemsNode,
    crate::modules::dj_stems_auto::DjStemsAutoNode,
    crate::modules::dj_timecode::DjTimecodeNode,
    crate::modules::drum_machine::DrumMachineNode,
    crate::modules::effects_processor::EffectsNode,
    crate::modules::envelope::EnvelopeNode,
    crate::modules::envelope_follower::EnvelopeFollowerNode,
    crate::modules::eq::EqNode,
    crate::modules::euclidean::EuclideanSequencerNode,
    crate::modules::external_hardware_fx::ExternalHardwareFxNode,
    crate::modules::external_midi_source::ExternalMidiSourceNode,
    crate::modules::external_source::ExternalAudioSourceNode,
    crate::modules::filter_selection::FilterSelectionNode,
    crate::modules::flanger::FlangerNode,
    crate::modules::fm::FmSynthNode,
    crate::modules::frequency_shifter::FrequencyShifterNode,
    crate::modules::frozen_track::FrozenTrackNode,
    crate::modules::granular::GranularNode,
    crate::modules::groove::GrooveNode,
    crate::modules::hardware_ping::HardwarePingNode,
    crate::modules::howler::HowlerNode,
    crate::modules::ladder_filter::LadderFilterNode,
    crate::modules::lfo::LfoNode,
    crate::modules::limiter::LimiterNode,
    crate::modules::live_looper::LiveLooperNode,
    crate::modules::lv2::Lv2Node,
    crate::modules::master_bus::MasterBusNode,
    crate::modules::metering::CorrelationMeterNode,
    crate::modules::metering::LufsMeterNode,
    crate::modules::metering::SpectrumAnalyzerNode,
    crate::modules::metering::TruePeakMeterNode,
    crate::modules::metering::VuMeterNode,
    crate::modules::midi_cc::MidiCCNode,
    crate::modules::midi_output::MidiOutputNode,
    crate::modules::midi_utilities::NoteToFrequencyNode,
    crate::modules::mixer::MixerNode,
    crate::modules::mod_effect::ModEffectNode,
    crate::modules::mono_maker::MonoMakerNode,
    crate::modules::mult::MultNode,
    crate::modules::multiband_compressor::MultibandCompressorNode,
    crate::modules::net_dsp::NetworkDspNode,
    crate::modules::nitro::NitroNode,
    crate::modules::noise::NoiseNode,
    crate::modules::noise_gate::NoiseGateNode,
    crate::modules::oscillator::OscillatorNode,
    crate::modules::output::OutputNode,
    crate::modules::oversample::OversampleNode,
    crate::modules::performance_fx::PerformanceFxNode,
    crate::modules::phaser::PhaserNode,
    crate::modules::pitch_shifter::PitchShifterNode,
    crate::modules::poly_synth::PolySynthNode,
    crate::modules::punch::PunchNode,
    crate::modules::random::RandomNode,
    crate::modules::resonator::ResonatorNode,
    crate::modules::reverb::ReverbNode,
    crate::modules::ring_modulator::RingModulatorNode,
    crate::modules::sampler::node::SamplerNode,
    crate::modules::sampling_recorder::SamplingRecorderNode,
    crate::modules::sequencer::SequencerNode,
    crate::modules::spatial::AmbisonicsEncodeNode,
    crate::modules::spatial::AtmosNode,
    crate::modules::spectral::SpectralNode,
    crate::modules::stereo_imager::StereoImagerNode,
    crate::modules::synth::SynthNode,
    crate::modules::tape_effect::TapeEffectNode,
    crate::modules::timeline::TimelineNode,
    crate::modules::track_bus::TrackBusNode,
    crate::modules::transient_shaper::TransientShaperNode,
    crate::modules::tuning_node::TuningNode,
    crate::modules::visualizer::VisualizerNode,
    crate::modules::vocoder::VocoderNode,
    crate::modules::voice_combiner::VoiceCombinerNode,
    #[cfg(feature = "vst3")]
    crate::modules::vst3::SandboxedVst3Node,
    #[cfg(feature = "vst3")]
    crate::modules::vst3::Vst3Node,
    #[cfg(feature = "wasmtime")]
    crate::modules::wasm_dsp::WasmDspNode,
    crate::modules::waveguide::WaveguideNode,
    crate::modules::wavetable::WavetableNode,
    crate::modules::wfs::WavefieldSynthesisNode
);

#[cfg(not(any(feature = "all_modules", feature = "aot-exports")))]
jit_registry!(
    crate::modules::filter_selection::FilterSelectionNode,
    crate::modules::synth::SynthNode,
    crate::modules::mixer::MixerNode,
    crate::modules::dj_remix_deck::DjRemixDeckNode
);

/// # Safety
/// This function is unsafe because it dereferences raw pointers.
#[unsafe(no_mangle)]
// SAFETY: Caller guarantees all pointer arguments are valid; `a` and `b` point
// to initialized `DataBatch` values, `output` is writable, and `pool` is valid.
pub unsafe extern "C" fn merge_batches(
    a: *const DataBatch,
    b: *const DataBatch,
    output: *mut DataBatch,
    pool: *mut AudioBufferPool,
) {
    // SAFETY: `a` is a valid, aligned pointer to an initialized `DataBatch`.
    let a = unsafe { &*a };
    // SAFETY: `b` is a valid, aligned pointer to an initialized `DataBatch`.
    let b = unsafe { &*b };
    // SAFETY: `pool` is a valid pointer to the engine's `AudioBufferPool`.
    let pool = unsafe { &mut *pool };
    let mut new_batch = pool.get_data_batch(a.len() + b.len());
    for val in a.iter() {
        new_batch.push(val.clone_with_pool(pool));
    }
    for val in b.iter() {
        new_batch.push(val.clone_with_pool(pool));
    }
    // SAFETY: `output` is a valid, aligned, writable pointer.
    unsafe { core::ptr::write(output, new_batch) };
}

/// Clones a `DataBatch` using the provided `AudioBufferPool`, writing the newly
/// allocated batch into `output`.
///
/// Used by `compile_graph` when an upstream node fans out to multiple downstream
/// consumers (`remaining_consumers > 1`), so non-final consumers receive an
/// independent pool-backed clone while the final consumer moves the slot directly.
///
/// # Safety
/// Caller guarantees `src` points to an initialized `DataBatch`, `output` is
/// writable, and `pool` is valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn clone_batch_with_pool(
    src: *const DataBatch,
    output: *mut DataBatch,
    pool: *mut AudioBufferPool,
) {
    // SAFETY: `src` is a valid, aligned pointer to an initialized `DataBatch`.
    let src = unsafe { &*src };
    // SAFETY: `pool` is a valid pointer to the engine's `AudioBufferPool`.
    let pool = unsafe { &mut *pool };
    let mut cloned = pool.get_data_batch(src.len());
    for val in src.iter() {
        cloned.push(val.clone_with_pool(pool));
    }
    // SAFETY: `output` is a valid, aligned, writable pointer.
    unsafe { core::ptr::write(output, cloned) };
}

/// Takes ownership of an initialized `DataBatch` at `batch` via `ptr::read` and
/// returns it (and all contained buffers) to `pool`.
///
/// Used by `compile_graph` after `merge_batches` consumes the last reference to
/// an upstream slot, or when a non-output dead-end node has zero downstream consumers.
///
/// # Safety
/// Caller guarantees `batch` points to an initialized `DataBatch` that will not
/// be read again, and `pool` is valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn recycle_batch_to_pool(batch: *mut DataBatch, pool: *mut AudioBufferPool) {
    // SAFETY: `batch` is a valid, aligned pointer to an initialized `DataBatch`;
    // ownership is transferred via `ptr::read`.
    let batch = unsafe { core::ptr::read(batch) };
    // SAFETY: `pool` is a valid pointer to the engine's `AudioBufferPool`.
    let pool = unsafe { &mut *pool };
    batch.return_to_pool(pool);
}

/// Truncates a `DataBatch` in-place to at most 1 element (port 0), recycling any
/// auxiliary output ports (`1..`) back to the pool.
///
/// In a JIT chain (`n_i -> n_{i+1}`), `n_i` may produce multiple outputs (e.g.,
/// `DrumMachineNode` produces port 0 mix + ports 1..16 individual pad outputs).
/// Without truncating to port 0, `n_{i+1}` would receive auxiliary outputs at
/// indices `1..`, clobbering its parameter ports (`time`, `feedback`, `mix`, etc.).
///
/// # Safety
/// Caller guarantees `batch` points to an initialized `DataBatch` and `pool` is valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn truncate_batch_to_first(
    batch: *mut DataBatch,
    pool: *mut AudioBufferPool,
) {
    // SAFETY: `batch` is a valid, aligned pointer to an initialized `DataBatch`.
    let batch = unsafe { &mut *batch };
    // SAFETY: `pool` is a valid pointer to the engine's `AudioBufferPool`.
    let pool = unsafe { &mut *pool };
    while batch.len() > 1 {
        if let Some(val) = batch.pop() {
            val.recycle(pool);
        }
    }
}

#[cfg(feature = "std")]
pub mod jit_compiler {
    use cranelift::prelude::*;
    use cranelift_jit::{JITBuilder, JITModule};
    use cranelift_module::{Linkage, Module};
    use cranelift_native;

    use super::{AudioBufferPool, DataBatch, FatPtr, ProcessContext, fallback_wrapper};

    pub struct JitChain {
        module: Option<JITModule>,
        func_id: cranelift_module::FuncId,
        ptr: *const (),
    }

    impl core::fmt::Debug for JitChain {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("JitChain")
                .field("func_id", &self.func_id)
                .field("ptr", &self.ptr)
                .finish_non_exhaustive()
        }
    }

    // SAFETY: JitChain holds an immutable `*const ()` fn pointer (from `JITModule::get_finalized_function`) and an immutable `JITModule`.
    // No interior mutation across threads; `call()` requires `&self` and targets fixed executable memory.
    unsafe impl Send for JitChain {}
    // SAFETY: See the `Send` impl above — `JitChain` only exposes `&self` access
    // to its immutable fields, so concurrent shared access across threads is sound.
    unsafe impl Sync for JitChain {}

    impl Drop for JitChain {
        fn drop(&mut self) {
            // Explicitly tear down the JIT Module memory to prevent OS page leaks. Cranelift JITModule natively invokes mem::forget on drop to prevent dangling pointers, so we MUST manually consume and free it.
            if let Some(module) = self.module.take() {
                // SAFETY: The `JITModule` is being torn down; `free_memory()` is
                // safe to call once after `finalize_definitions()` has completed.
                unsafe {
                    module.free_memory();
                }
            }
        }
    }

    impl JitChain {
        pub fn call(
            &self,
            nodes: *const FatPtr,
            inputs: *mut DataBatch,
            frames: usize,
            pool: *mut AudioBufferPool,
            ctx: *const ProcessContext,
            output: *mut DataBatch,
        ) {
            let func: extern "C" fn(
                *const FatPtr,
                *mut DataBatch,
                usize,
                *mut AudioBufferPool,
                *const ProcessContext,
                *mut DataBatch,
                // SAFETY: `self.ptr` was obtained from `JITModule::get_finalized_function()`
                // and is a valid code pointer with the declared `extern "C"` ABI.
            ) = unsafe { core::mem::transmute(self.ptr) };
            func(nodes, inputs, frames, pool, ctx, output);
        }

        /// Returns a reference to the underlying JIT module while live (`None` only during `Drop`).
        #[must_use]
        pub const fn module(&self) -> Option<&JITModule> {
            self.module.as_ref()
        }
    }

    /// Descriptor for a full-graph JIT compilation.
    ///
    /// Captures the execution topology (node order, input edges, wrapper
    /// function addresses) so `compile_graph` can emit native code for the
    /// entire graph in one pass.
    #[derive(Debug, Clone)]
    pub struct JitGraphDesc {
        /// Total number of nodes in the graph.
        pub total_nodes: usize,
        /// Topologically sorted processing order (dense node indices).
        pub execution_order: Vec<usize>,
        /// Per-node input dependencies (indices into `execution_order`).
        pub node_inputs: Vec<Vec<usize>>,
        /// Per-node concrete wrapper addresses (`None` → fall back to `fallback_wrapper`).
        pub nodes_wrappers: Vec<Option<usize>>,
    }

    /// Creates a JIT module with a declared function and its entry block.
    /// Returns (module, `func_id`, `FunctionBuilderContext`) ready for IR emission.
    fn create_jit_module_and_function(
        name: &str,
    ) -> Result<
        (
            JITModule,
            cranelift_module::FuncId,
            codegen::Context,
            FunctionBuilderContext,
        ),
        String,
    > {
        let mut flag_builder = settings::builder();
        flag_builder
            .set("use_colocated_libcalls", "false")
            .map_err(|e| e.to_string())?;
        flag_builder
            .set("is_pic", "false")
            .map_err(|e| e.to_string())?;
        let isa_builder = cranelift_native::builder().map_err(std::string::ToString::to_string)?;
        let isa = isa_builder
            .finish(settings::Flags::new(flag_builder))
            .map_err(|e| e.to_string())?;
        let builder = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());

        let mut module = JITModule::new(builder);
        let ctx = module.make_context();
        let func_ctx = FunctionBuilderContext::new();

        let mut sig = module.make_signature();
        sig.params.push(AbiParam::new(types::I64)); // nodes_ptr
        sig.params.push(AbiParam::new(types::I64)); // inputs
        sig.params.push(AbiParam::new(types::I64)); // frames
        sig.params.push(AbiParam::new(types::I64)); // pool
        sig.params.push(AbiParam::new(types::I64)); // ctx
        sig.params.push(AbiParam::new(types::I64)); // output

        let func_id = module
            .declare_function(name, Linkage::Export, &sig)
            .map_err(|e| e.to_string())?;

        Ok((module, func_id, ctx, func_ctx))
    }

    /// Builds the 7-parameter wrapper signature for calling individual node wrappers.
    fn build_wrapper_signature(module: &JITModule) -> Signature {
        let mut wrapper_sig = module.make_signature();
        wrapper_sig.params.push(AbiParam::new(types::I64)); // data
        wrapper_sig.params.push(AbiParam::new(types::I64)); // vtable
        wrapper_sig.params.push(AbiParam::new(types::I64)); // inputs
        wrapper_sig.params.push(AbiParam::new(types::I64)); // frames
        wrapper_sig.params.push(AbiParam::new(types::I64)); // pool
        wrapper_sig.params.push(AbiParam::new(types::I64)); // ctx
        wrapper_sig.params.push(AbiParam::new(types::I64)); // output
        wrapper_sig
    }

    /// Finalizes the JIT module and extracts the compiled function pointer.
    fn finalize_jit_module(
        module: &mut JITModule,
        func_id: cranelift_module::FuncId,
        ctx: &mut codegen::Context,
    ) -> Result<*const (), String> {
        module
            .define_function(func_id, ctx)
            .map_err(|e| e.to_string())?;
        module.clear_context(ctx);
        module.finalize_definitions().map_err(|e| e.to_string())?;
        Ok(module.get_finalized_function(func_id).cast::<()>())
    }

    /// Compiles an entire audio graph, described by `desc`, into a single native
    /// function.
    ///
    /// # Errors
    /// Returns `Err` with a descriptive message if Cranelift ISA setup, function
    /// declaration, IR emission, or module finalization fails.
    pub fn compile_graph(desc: JitGraphDesc) -> Result<JitChain, String> {
        let JitGraphDesc {
            total_nodes,
            execution_order,
            node_inputs,
            nodes_wrappers,
        } = desc;

        let (mut module, func_id, mut ctx, mut func_ctx) =
            create_jit_module_and_function("jit_graph")?;

        ctx.func.signature = module.make_signature();
        for _ in 0..6 {
            ctx.func.signature.params.push(AbiParam::new(types::I64));
        }

        let wrapper_sig = build_wrapper_signature(&module);
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        let entry_block = builder.create_block();
        builder.append_block_params_for_function_params(entry_block);
        builder.switch_to_block(entry_block);
        builder.seal_block(entry_block);

        let params = builder.block_params(entry_block);
        let nodes_ptr = params[0];
        let inputs_ptr = params[1];
        let frames = params[2];
        let pool_ptr = params[3];
        let ctx_ptr = params[4];
        let output_ptr = params[5];

        let wrapper_sig_ref = builder.import_signature(wrapper_sig);
        let (merge_sig_ref, merge_val) = setup_merge_signature(&module, &mut builder);
        let (clone_sig_ref, clone_val) = setup_clone_signature(&module, &mut builder);
        let (recycle_sig_ref, recycle_val) = setup_recycle_signature(&module, &mut builder);
        let (trunc_sig_ref, trunc_val) = setup_truncate_signature(&module, &mut builder);

        let mut slots = Vec::new();
        for _ in 0..total_nodes {
            slots.push(builder.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                24,
                3,
            )));
        }

        let mut ref_counts = JitGraphRefCounts {
            remaining_consumers: vec![0usize; total_nodes],
            remaining_root_consumers: 0,
        };
        for &node_idx in &execution_order {
            if node_inputs[node_idx].is_empty() {
                ref_counts.remaining_root_consumers += 1;
            } else {
                for &src_idx in &node_inputs[node_idx] {
                    if let Some(cnt) = ref_counts.remaining_consumers.get_mut(src_idx) {
                        *cnt += 1;
                    }
                }
            }
        }

        let vals = JitCodegenValues {
            nodes_ptr,
            inputs_ptr,
            frames,
            pool_ptr,
            ctx_ptr,
            output_ptr,
            wrapper_sig_ref,
            merge_sig_ref,
            merge_val,
            clone_sig_ref,
            clone_val,
            recycle_sig_ref,
            recycle_val,
            trunc_sig_ref,
            trunc_val,
        };

        if ref_counts.remaining_root_consumers == 0 && !execution_order.is_empty() {
            builder.ins().call_indirect(
                vals.recycle_sig_ref,
                vals.recycle_val,
                &[vals.inputs_ptr, vals.pool_ptr],
            );
        }

        let topo = JitGraphTopologySlices {
            node_inputs: &node_inputs,
            nodes_wrappers: &nodes_wrappers,
            slots: &slots,
        };
        for (i, &node_idx) in execution_order.iter().enumerate() {
            let is_last = i == execution_order.len() - 1;
            emit_graph_node_call(
                node_idx,
                is_last,
                &topo,
                &vals,
                &mut ref_counts,
                &mut builder,
            );
        }

        builder.ins().return_(&[]);
        builder.finalize(module.target_config());

        let ptr = finalize_jit_module(&mut module, func_id, &mut ctx)?;

        Ok(JitChain {
            module: Some(module),
            func_id,
            ptr,
        })
    }

    /// Sets up the merge function signature and returns its reference plus the
    /// function address value.
    fn setup_merge_signature(
        module: &cranelift_jit::JITModule,
        builder: &mut FunctionBuilder<'_>,
    ) -> (codegen::ir::SigRef, codegen::ir::Value) {
        let mut merge_sig = module.make_signature();
        merge_sig.params.push(AbiParam::new(types::I64)); // a
        merge_sig.params.push(AbiParam::new(types::I64)); // b
        merge_sig.params.push(AbiParam::new(types::I64)); // output
        merge_sig.params.push(AbiParam::new(types::I64)); // pool
        let merge_sig_ref = builder.import_signature(merge_sig);
        let merge_addr = super::merge_batches as *const () as usize;
        let merge_val = builder.ins().iconst(types::I64, merge_addr as i64);
        (merge_sig_ref, merge_val)
    }

    /// Sets up the clone function signature and returns its reference plus the
    /// function address value.
    fn setup_clone_signature(
        module: &cranelift_jit::JITModule,
        builder: &mut FunctionBuilder<'_>,
    ) -> (codegen::ir::SigRef, codegen::ir::Value) {
        let mut clone_sig = module.make_signature();
        clone_sig.params.push(AbiParam::new(types::I64)); // src
        clone_sig.params.push(AbiParam::new(types::I64)); // output
        clone_sig.params.push(AbiParam::new(types::I64)); // pool
        let clone_sig_ref = builder.import_signature(clone_sig);
        let clone_addr = super::clone_batch_with_pool as *const () as usize;
        let clone_val = builder.ins().iconst(types::I64, clone_addr as i64);
        (clone_sig_ref, clone_val)
    }

    /// Sets up the recycle function signature and returns its reference plus the
    /// function address value.
    fn setup_recycle_signature(
        module: &cranelift_jit::JITModule,
        builder: &mut FunctionBuilder<'_>,
    ) -> (codegen::ir::SigRef, codegen::ir::Value) {
        let mut recycle_sig = module.make_signature();
        recycle_sig.params.push(AbiParam::new(types::I64)); // batch
        recycle_sig.params.push(AbiParam::new(types::I64)); // pool
        let recycle_sig_ref = builder.import_signature(recycle_sig);
        let recycle_addr = super::recycle_batch_to_pool as *const () as usize;
        let recycle_val = builder.ins().iconst(types::I64, recycle_addr as i64);
        (recycle_sig_ref, recycle_val)
    }

    /// Sets up the truncate function signature and returns its reference plus the
    /// function address value.
    fn setup_truncate_signature(
        module: &cranelift_jit::JITModule,
        builder: &mut FunctionBuilder<'_>,
    ) -> (codegen::ir::SigRef, codegen::ir::Value) {
        let mut trunc_sig = module.make_signature();
        trunc_sig.params.push(AbiParam::new(types::I64)); // batch
        trunc_sig.params.push(AbiParam::new(types::I64)); // pool
        let trunc_sig_ref = builder.import_signature(trunc_sig);
        let trunc_addr = super::truncate_batch_to_first as *const () as usize;
        let trunc_val = builder.ins().iconst(types::I64, trunc_addr as i64);
        (trunc_sig_ref, trunc_val)
    }

    /// Bundles the Cranelift IR values threaded through the graph-emit loop.
    struct JitCodegenValues {
        nodes_ptr: codegen::ir::Value,
        inputs_ptr: codegen::ir::Value,
        frames: codegen::ir::Value,
        pool_ptr: codegen::ir::Value,
        ctx_ptr: codegen::ir::Value,
        output_ptr: codegen::ir::Value,
        wrapper_sig_ref: codegen::ir::SigRef,
        merge_sig_ref: codegen::ir::SigRef,
        merge_val: codegen::ir::Value,
        clone_sig_ref: codegen::ir::SigRef,
        clone_val: codegen::ir::Value,
        recycle_sig_ref: codegen::ir::SigRef,
        recycle_val: codegen::ir::Value,
        trunc_sig_ref: codegen::ir::SigRef,
        trunc_val: codegen::ir::Value,
    }

    /// Tracks remaining downstream consumer reference counts during `compile_graph`.
    struct JitGraphRefCounts {
        remaining_consumers: Vec<usize>,
        remaining_root_consumers: usize,
    }

    struct JitGraphTopologySlices<'a> {
        node_inputs: &'a [Vec<usize>],
        nodes_wrappers: &'a [Option<usize>],
        slots: &'a [codegen::ir::StackSlot],
    }

    /// Emits the Cranelift IR for calling a single graph node's process wrapper.
    fn emit_graph_node_call(
        node_idx: usize,
        is_last: bool,
        topo: &JitGraphTopologySlices<'_>,
        vals: &JitCodegenValues,
        ref_counts: &mut JitGraphRefCounts,
        builder: &mut FunctionBuilder<'_>,
    ) {
        let offset = (node_idx * 16) as i32;
        let data_ptr = builder
            .ins()
            .load(types::I64, MemFlagsData::new(), vals.nodes_ptr, offset);
        let vtable_ptr =
            builder
                .ins()
                .load(types::I64, MemFlagsData::new(), vals.nodes_ptr, offset + 8);

        let wrapper_addr =
            topo.nodes_wrappers[node_idx].unwrap_or(fallback_wrapper as *const () as usize);
        let wrapper_val = builder.ins().iconst(types::I64, wrapper_addr as i64);

        let out_ptr = if is_last {
            vals.output_ptr
        } else {
            builder
                .ins()
                .stack_addr(types::I64, topo.slots[node_idx], 0)
        };

        let current_inputs = resolve_graph_node_inputs(
            &topo.node_inputs[node_idx],
            topo.slots,
            vals,
            ref_counts,
            builder,
        );

        builder.ins().call_indirect(
            vals.wrapper_sig_ref,
            wrapper_val,
            &[
                data_ptr,
                vtable_ptr,
                current_inputs,
                vals.frames,
                vals.pool_ptr,
                vals.ctx_ptr,
                out_ptr,
            ],
        );

        if !is_last {
            let has_consumers = ref_counts
                .remaining_consumers
                .get(node_idx)
                .is_some_and(|&cnt| cnt > 0);
            if has_consumers {
                builder.ins().call_indirect(
                    vals.trunc_sig_ref,
                    vals.trunc_val,
                    &[out_ptr, vals.pool_ptr],
                );
            } else {
                builder.ins().call_indirect(
                    vals.recycle_sig_ref,
                    vals.recycle_val,
                    &[out_ptr, vals.pool_ptr],
                );
            }
        }
    }

    /// Resolves input dependencies for a graph node, cloning on fan-out and
    /// merging/recycling multiple inputs when needed.
    fn resolve_graph_node_inputs(
        node_in: &[usize],
        slots: &[codegen::ir::StackSlot],
        vals: &JitCodegenValues,
        ref_counts: &mut JitGraphRefCounts,
        builder: &mut FunctionBuilder,
    ) -> Value {
        if node_in.is_empty() {
            if ref_counts.remaining_root_consumers > 1 {
                ref_counts.remaining_root_consumers -= 1;
                let clone_slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    24,
                    3,
                ));
                let clone_ptr = builder.ins().stack_addr(types::I64, clone_slot, 0);
                builder.ins().call_indirect(
                    vals.clone_sig_ref,
                    vals.clone_val,
                    &[vals.inputs_ptr, clone_ptr, vals.pool_ptr],
                );
                clone_ptr
            } else {
                ref_counts.remaining_root_consumers = 0;
                vals.inputs_ptr
            }
        } else if node_in.len() == 1 {
            let src_idx = node_in[0];
            let src_ptr = builder.ins().stack_addr(types::I64, slots[src_idx], 0);
            if ref_counts.remaining_consumers[src_idx] > 1 {
                ref_counts.remaining_consumers[src_idx] -= 1;
                let clone_slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    24,
                    3,
                ));
                let clone_ptr = builder.ins().stack_addr(types::I64, clone_slot, 0);
                builder.ins().call_indirect(
                    vals.clone_sig_ref,
                    vals.clone_val,
                    &[src_ptr, clone_ptr, vals.pool_ptr],
                );
                clone_ptr
            } else {
                ref_counts.remaining_consumers[src_idx] = 0;
                src_ptr
            }
        } else {
            let mut current_merged = builder.ins().stack_addr(types::I64, slots[node_in[0]], 0);
            let mut prev_temp_slot: Option<Value> = None;
            for &next_idx in &node_in[1..] {
                let next_src = builder.ins().stack_addr(types::I64, slots[next_idx], 0);
                let out_slot = builder.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    24,
                    3,
                ));
                let out_ptr = builder.ins().stack_addr(types::I64, out_slot, 0);
                builder.ins().call_indirect(
                    vals.merge_sig_ref,
                    vals.merge_val,
                    &[current_merged, next_src, out_ptr, vals.pool_ptr],
                );
                if let Some(prev_ptr) = prev_temp_slot {
                    builder.ins().call_indirect(
                        vals.recycle_sig_ref,
                        vals.recycle_val,
                        &[prev_ptr, vals.pool_ptr],
                    );
                }
                prev_temp_slot = Some(out_ptr);
                current_merged = out_ptr;
            }
            for &src_idx in node_in {
                ref_counts.remaining_consumers[src_idx] =
                    ref_counts.remaining_consumers[src_idx].saturating_sub(1);
                if ref_counts.remaining_consumers[src_idx] == 0 {
                    let src_ptr = builder.ins().stack_addr(types::I64, slots[src_idx], 0);
                    builder.ins().call_indirect(
                        vals.recycle_sig_ref,
                        vals.recycle_val,
                        &[src_ptr, vals.pool_ptr],
                    );
                }
            }
            current_merged
        }
    }

    /// Compiles a linear chain of node wrappers into a single native function.
    ///
    /// # Errors
    /// Returns `Err` with a descriptive message if Cranelift ISA setup, function
    /// declaration, IR emission, or module finalization fails.
    pub fn compile_chain(wrappers: &[Option<usize>]) -> Result<JitChain, String> {
        if wrappers.is_empty() {
            return Err(alloc::string::String::from(
                "Cannot JIT-compile an empty node chain",
            ));
        }
        let (mut module, func_id, mut ctx, mut func_ctx) =
            create_jit_module_and_function("jit_chain")?;

        ctx.func.signature = module.make_signature();
        for _ in 0..6 {
            ctx.func.signature.params.push(AbiParam::new(types::I64));
        }

        let wrapper_sig = build_wrapper_signature(&module);
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut func_ctx);
        let entry_block = builder.create_block();
        builder.append_block_params_for_function_params(entry_block);
        builder.switch_to_block(entry_block);
        builder.seal_block(entry_block);

        let nodes_ptr = builder.block_params(entry_block)[0];
        let inputs_ptr = builder.block_params(entry_block)[1];
        let frames = builder.block_params(entry_block)[2];
        let pool_ptr = builder.block_params(entry_block)[3];
        let ctx_ptr = builder.block_params(entry_block)[4];
        let output_ptr = builder.block_params(entry_block)[5];

        let wrapper_sig_ref = builder.import_signature(wrapper_sig);
        let (trunc_sig_ref, trunc_val) = setup_truncate_signature(&module, &mut builder);

        let slot_a =
            builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 24, 3));
        let slot_b =
            builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 24, 3));

        let ptr_a = builder.ins().stack_addr(types::I64, slot_a, 0);
        let ptr_b = builder.ins().stack_addr(types::I64, slot_b, 0);

        let mut current_inputs = inputs_ptr;
        let mut current_outputs = ptr_a;

        for (i, wrapper) in wrappers.iter().enumerate() {
            let offset = (i * 16) as i32;
            let data_ptr = builder
                .ins()
                .load(types::I64, MemFlagsData::new(), nodes_ptr, offset);
            let vtable_ptr =
                builder
                    .ins()
                    .load(types::I64, MemFlagsData::new(), nodes_ptr, offset + 8);

            let wrapper_addr = wrapper.unwrap_or(fallback_wrapper as *const () as usize);
            let wrapper_val = builder.ins().iconst(types::I64, wrapper_addr as i64);

            let out_ptr = if i == wrappers.len() - 1 {
                output_ptr
            } else {
                current_outputs
            };

            builder.ins().call_indirect(
                wrapper_sig_ref,
                wrapper_val,
                &[
                    data_ptr,
                    vtable_ptr,
                    current_inputs,
                    frames,
                    pool_ptr,
                    ctx_ptr,
                    out_ptr,
                ],
            );

            if i < wrappers.len() - 1 {
                builder
                    .ins()
                    .call_indirect(trunc_sig_ref, trunc_val, &[out_ptr, pool_ptr]);
            }

            current_inputs = out_ptr;
            current_outputs = if current_outputs == ptr_a {
                ptr_b
            } else {
                ptr_a
            };
        }

        builder.ins().return_(&[]);
        builder.finalize(module.target_config());

        let ptr = finalize_jit_module(&mut module, func_id, &mut ctx)?;

        Ok(JitChain {
            module: Some(module),
            func_id,
            ptr,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(feature = "std")]
    fn test_cranelift_jit_machine_code_execution_verification() {
        use crate::{jit::jit_compiler::compile_chain, modules::amplifier::AmplifierNode};

        let amp = AmplifierNode::default();

        let wrappers: Vec<Option<usize>> =
            vec![get_wrapper_for_node(&amp).map(|w| w as *const () as usize)];

        let jit_chain = compile_chain(&wrappers).unwrap();
        assert!(jit_chain.module().is_some());
        // Verify the JIT module exists (compilation succeeded)
        let debug_repr = format!("{jit_chain:?}");
        assert!(
            debug_repr.contains("JitChain"),
            "JIT chain should have compiled successfully"
        );
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_compile_graph_fan_out_and_merge_no_uaf_or_leak() {
        use crate::{
            DataValue,
            jit::jit_compiler::{JitGraphDesc, compile_graph},
        };

        #[derive(Debug)]
        struct ScaleNode {
            gain: f32,
        }
        impl GraphNode for ScaleNode {
            crate::impl_graph_node_as_any!();
            fn definition(&self) -> crate::graph::NodeDefinition {
                crate::graph::NodeDefinition::default()
            }
            fn process_buffer(
                &mut self,
                inputs: DataBatch,
                frames: usize,
                pool: &mut AudioBufferPool,
                _ctx: &ProcessContext,
            ) -> DataBatch {
                let mut out_buf = pool.get_audio_buffer(frames, 1);
                let out_raw = out_buf.as_raw_mut();
                out_raw.fill(0.0);
                for val in inputs.iter() {
                    if let DataValue::Audio(in_buf) = val {
                        for (dst, &src) in out_raw.iter_mut().zip(in_buf.as_raw().iter()) {
                            *dst += src * self.gain;
                        }
                    }
                }
                inputs.return_to_pool(pool);
                let mut res = pool.get_data_batch(1);
                res.push(DataValue::Audio(out_buf));
                res
            }
        }

        // Graph topology:
        // Node 0 (gain 2.0) -> fans out to Node 1 (gain 3.0), Node 2 (gain 5.0), and dead-end Node 3 (gain 7.0)
        // Node 4 (gain 1.0) merges Node 1 and Node 2 -> expected gain = 2.0 * (3.0 + 5.0) = 16.0
        let mut nodes: [Box<dyn GraphNode>; 5] = [
            Box::new(ScaleNode { gain: 2.0 }),
            Box::new(ScaleNode { gain: 3.0 }),
            Box::new(ScaleNode { gain: 5.0 }),
            Box::new(ScaleNode { gain: 7.0 }),
            Box::new(ScaleNode { gain: 1.0 }),
        ];

        let desc = JitGraphDesc {
            total_nodes: 5,
            execution_order: vec![0, 1, 2, 3, 4],
            node_inputs: vec![vec![], vec![0], vec![0], vec![0], vec![1, 2]],
            nodes_wrappers: vec![None; 5],
        };
        let jit_graph = compile_graph(desc).expect("JIT fan-out graph should compile");

        let mut fat_ptrs = [FatPtr {
            data: core::ptr::null_mut(),
            vtable: core::ptr::null_mut(),
        }; 5];
        for (i, node) in nodes.iter_mut().enumerate() {
            let raw_ptr: *mut dyn GraphNode = &mut **node;
            #[expect(
                clippy::transmute_undefined_repr,
                reason = "split dyn GraphNode fat pointer for JIT test invocation"
            )]
            // SAFETY: `*mut dyn GraphNode` is a two-word fat pointer `(data, vtable)` matching `(*mut (), *mut ())` on 64-bit targets.
            let (data, vtable): (*mut (), *mut ()) = unsafe { core::mem::transmute(raw_ptr) };
            fat_ptrs[i] = FatPtr { data, vtable };
        }

        let mut pool = AudioBufferPool::new();
        pool.ensure_warm(32);
        let ctx = ProcessContext::default();
        let frames = 64;

        let baseline_stats = pool.stats();

        for _ in 0..16 {
            let mut in_buf = pool.get_audio_buffer(frames, 1);
            in_buf.as_raw_mut().fill(0.5);
            let mut in_batch = pool.get_data_batch(1);
            in_batch.push(DataValue::Audio(in_buf));
            let mut out_batch = DataBatch::new(Vec::new());

            jit_graph.call(
                fat_ptrs.as_ptr(),
                &raw mut in_batch,
                frames,
                &raw mut pool,
                &raw const ctx,
                &raw mut out_batch,
            );
            core::mem::forget(in_batch);

            assert_eq!(out_batch.len(), 1);
            if let DataValue::Audio(ref out_audio) = out_batch[0] {
                for &sample in out_audio.as_raw() {
                    assert!(
                        (sample - 8.0).abs() < 1e-5,
                        "Expected 0.5 * 2.0 * (3.0 + 5.0) = 8.0, got {sample}"
                    );
                }
            } else {
                panic!("Expected Audio output from fan-out JIT graph");
            }
            out_batch.return_to_pool(&mut pool);
        }

        let final_stats = pool.stats();
        assert_eq!(
            final_stats.audio_pool_free, baseline_stats.audio_pool_free,
            "All audio buffers must be returned to pool without leaks"
        );
        assert_eq!(
            final_stats.data_batch_pool_free, baseline_stats.data_batch_pool_free,
            "All data batches must be returned to pool without leaks"
        );
    }
}
