//! C-ABI wrappers for `GraphNode` implementations.
//!
//! These wrappers allow AOT-compiled patches to call into Rust node
//! implementations via a stable C interface. This is essential for
//! ARM32 targets (like RP2350's `thumbv8m.main-none-eabihf`) where
//! Cranelift has no backend and `tona-compiler` generates C code
//! that calls these functions directly.
//!
//! Each wrapper follows the convention:
//! ```c
//! void process_<node_type>(void* state, const float* inputs,
//!                          float* outputs, unsigned long frames);
//! ```

// ── Macro for generating C-ABI wrappers ──────────────────────────────────

/// Default pre-allocated capacity for `DataBatch` inputs in AOT wrappers.
///
/// Most nodes have fewer than 16 input ports, so this avoids reallocations
/// during the hot audio processing path.
pub const DEFAULT_DATABATCH_CAPACITY: usize = 16;

/// Generates a `#[no_mangle] extern "C"` wrapper for a `GraphNode` implementation.
///
/// The generated function has the signature:
/// ```c
/// void process_<name>(void* state, const float* inputs,
///                     float* outputs, unsigned long frames,
///                     void* pool, const void* ctx);
/// ```
///
/// The `pool` and `ctx` parameters allow the wrapper to construct proper
/// `DataBatch` inputs/outputs and pass the `ProcessContext` through.
#[macro_export]
macro_rules! aot_node_wrapper {
    ($fn_name:ident, $node_type:ty, $audio_in_idx:expr) => {
        /// # Safety
        /// - `state` must point to a valid, initialized `$node_type`.
        /// - `inputs`/`outputs` must point to valid f32 buffers of at least `frames * channels` elements.
        /// - `pool` must point to a valid `AudioBufferPool`.
        /// - `ctx` must point to a valid `ProcessContext`.
        #[cfg(feature = "aot-exports")]
        // SAFETY: Exported as an unmangled C symbol for AOT audio processing graph linking.
        #[unsafe(no_mangle)]
        // SAFETY: Caller guarantees all pointer arguments are valid per the
        // doc-comment contract above (state, inputs, outputs, pool, ctx).
        pub unsafe extern "C" fn $fn_name(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut $crate::buffer_pool::AudioBufferPool,
            ctx: *const $crate::graph::ProcessContext<'static>,
        ) {
            use $crate::GraphNode;
            if state.is_null() || pool.is_null() || ctx.is_null() {
                return;
            }
            // SAFETY: `state` is non-null, aligned for `$node_type`, and points to an initialized instance.
            let node = unsafe { &mut *state.cast::<$node_type>() };
            // SAFETY: `pool` is non-null and points to a live, exclusively accessible `AudioBufferPool`.
            let pool = unsafe { &mut *pool };
            // SAFETY: `ctx` is non-null and points to a live `ProcessContext`.
            let ctx = unsafe { &*ctx };

            // Build input DataBatch from raw f32 slice
            let channels = ctx.channels;
            let sample_count = frames.saturating_mul(channels);
            let mut input_batch = pool.get_data_batch($crate::aot::DEFAULT_DATABATCH_CAPACITY);

            let audio_idx: i32 = $audio_in_idx;
            if audio_idx >= 0 {
                for _ in 0..audio_idx {
                    input_batch.push($crate::graph::DataValue::None);
                }

                let mut in_buf = pool.get_audio_buffer(frames, channels);
                if sample_count > 0 && !inputs.is_null() {
                    // SAFETY: `inputs` is non-null and points to `sample_count` initialized `f32` samples.
                    let in_slice = unsafe { core::slice::from_raw_parts(inputs, sample_count) };
                    let dst = in_buf.as_raw_mut();
                    let copy_len = dst.len().min(sample_count);
                    dst[..copy_len].copy_from_slice(&in_slice[..copy_len]);
                } else {
                    in_buf.as_raw_mut().fill(0.0);
                }
                input_batch.push($crate::graph::DataValue::Audio(in_buf));
            }

            // Process
            let output_batch = node.process_buffer(input_batch, frames, pool, ctx);

            // Extract output audio
            if sample_count > 0 && !outputs.is_null() {
                // SAFETY: `outputs` is non-null, writable, and points to memory for `sample_count` `f32` samples.
                let out_slice = unsafe { core::slice::from_raw_parts_mut(outputs, sample_count) };
                if let Some($crate::graph::DataValue::Audio(buf)) = output_batch.first() {
                    let raw = buf.as_raw();
                    let copy_len = sample_count.min(raw.len());
                    out_slice[..copy_len].copy_from_slice(&raw[..copy_len]);
                    out_slice[copy_len..].fill(0.0);
                } else {
                    out_slice.fill(0.0);
                }
            }

            // Recycle output batch
            output_batch.return_to_pool(pool);
        }
    };
    ($fn_name:ident, $set_param_fn:ident, $node_type:ty, $audio_in_idx:expr) => {
        $crate::aot_node_wrapper!($fn_name, $node_type, $audio_in_idx);

        /// Sets a parameter by name on an AOT node instance.
        ///
        /// # Safety
        /// - `state` must point to a valid, initialized `$node_type`.
        /// - `name_ptr` must point to `name_len` valid UTF-8 bytes.
        #[cfg(feature = "aot-exports")]
        // SAFETY: Exported as an unmangled C symbol for AOT parameter initialization and modulation.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn $set_param_fn(
            state: *mut (),
            name_ptr: *const u8,
            name_len: usize,
            value: f32,
        ) {
            if state.is_null() || (name_len > 0 && name_ptr.is_null()) {
                return;
            }
            // SAFETY: `state` is non-null and points to an initialized `$node_type`.
            let node = unsafe { &mut *state.cast::<$node_type>() };
            let name_bytes: &[u8] = if name_len == 0 {
                &[]
            } else {
                // SAFETY: `name_ptr` is non-null and points to `name_len` bytes.
                unsafe { core::slice::from_raw_parts(name_ptr, name_len) }
            };
            match core::str::from_utf8(name_bytes) {
                Ok(name) => {
                    $crate::GraphNode::set_parameter(
                        node,
                        name,
                        $crate::graph::DataValue::Control(value),
                    );
                }
                Err(utf8_err) => {
                    $crate::logging::warn!(
                        "Invalid UTF-8 parameter name in AOT set_parameter: {utf8_err}"
                    );
                }
            }
        }
    };
}

// ── Concrete wrappers for firmware nodes ─────────────────────────────────

#[cfg(feature = "aot-exports")]
pub mod helpers {
    /// Adds audio buffers.
    ///
    /// # Safety
    /// - `dest` must be a valid pointer to a buffer of at least `frames` floats.
    /// - `src` must be a valid pointer to a buffer of at least `frames` floats.
    #[unsafe(no_mangle)]
    // SAFETY: Caller guarantees `dest` and `src` point to buffers of at least
    // `frames` floats as documented in the `# Safety` section above.
    pub unsafe extern "C" fn aot_add_buffers(dest: *mut f32, src: *const f32, frames: usize) {
        if frames == 0 || dest.is_null() || src.is_null() {
            return;
        }
        // SAFETY: `dest` and `src` are non-null and valid for `frames > 0` floats.
        let dest_slice = unsafe { core::slice::from_raw_parts_mut(dest, frames) };
        // SAFETY: `src` is non-null and valid for `frames > 0` floats.
        let src_slice = unsafe { core::slice::from_raw_parts(src, frames) };
        for (d, s) in dest_slice.iter_mut().zip(src_slice.iter()) {
            *d += *s;
        }
    }

    /// Copies audio buffers.
    ///
    /// # Safety
    /// - `dest` must be a valid pointer to a buffer of at least `frames` floats.
    /// - `src` must be a valid pointer to a buffer of at least `frames` floats.
    #[unsafe(no_mangle)]
    // SAFETY: Caller guarantees `dest` and `src` point to buffers of at least
    // `frames` floats as documented in the `# Safety` section above.
    pub const unsafe extern "C" fn aot_copy_buffers(
        dest: *mut f32,
        src: *const f32,
        frames: usize,
    ) {
        if frames == 0 || dest.is_null() || src.is_null() {
            return;
        }
        // SAFETY: `dest` is non-null and valid for `frames > 0` floats.
        let dest_slice = unsafe { core::slice::from_raw_parts_mut(dest, frames) };
        // SAFETY: `src` is non-null and valid for `frames > 0` floats.
        let src_slice = unsafe { core::slice::from_raw_parts(src, frames) };
        dest_slice.copy_from_slice(src_slice);
    }
}

#[cfg(feature = "aot-exports")]
pub mod wrappers {
    // Core nodes
    #[cfg(feature = "super-nodes")]
    aot_node_wrapper!(
        aot_process_samplernode,
        aot_set_param_samplernode,
        crate::modules::sampler::SamplerNode,
        -1
    );
    aot_node_wrapper!(
        aot_process_synthnode,
        aot_set_param_synthnode,
        crate::modules::synth::SynthNode,
        -1
    );
    aot_node_wrapper!(
        aot_process_polysynthnode,
        aot_set_param_polysynthnode,
        crate::modules::poly_synth::PolySynthNode,
        -1
    );
    aot_node_wrapper!(
        aot_process_mixernode,
        aot_set_param_mixernode,
        crate::modules::mixer::MixerNode,
        3
    );
    aot_node_wrapper!(
        aot_process_limiternode,
        aot_set_param_limiternode,
        crate::modules::limiter::LimiterNode,
        0
    );
    aot_node_wrapper!(
        aot_process_sequencernode,
        aot_set_param_sequencernode,
        crate::modules::sequencer::SequencerNode,
        -1
    );
    aot_node_wrapper!(
        aot_process_oscillatornode,
        aot_set_param_oscillatornode,
        crate::modules::oscillator::OscillatorNode,
        -1
    );
    aot_node_wrapper!(
        aot_process_lfonode,
        aot_set_param_lfonode,
        crate::modules::lfo::LfoNode,
        -1
    );
    aot_node_wrapper!(
        aot_process_delaynode,
        aot_set_param_delaynode,
        crate::modules::delay::DelayNode,
        0
    );
    aot_node_wrapper!(
        aot_process_amplifiernode,
        aot_set_param_amplifiernode,
        crate::modules::amplifier::AmplifierNode,
        0
    );

    // FX nodes (always spawned on firmware)
    aot_node_wrapper!(
        aot_process_filterselectionnode,
        aot_set_param_filterselectionnode,
        crate::modules::filter_selection::FilterSelectionNode,
        0
    );
    #[cfg(feature = "fundsp-drums")]
    aot_node_wrapper!(
        aot_process_drummachinenode,
        aot_set_param_drummachinenode,
        crate::modules::drum_machine::DrumMachineNode,
        -1
    );
    aot_node_wrapper!(
        aot_process_wavetablenode,
        aot_set_param_wavetablenode,
        crate::modules::wavetable::WavetableNode,
        -1
    );
    aot_node_wrapper!(
        aot_process_noisegatenode,
        aot_set_param_noisegatenode,
        crate::modules::noise_gate::NoiseGateNode,
        0
    );
    aot_node_wrapper!(
        aot_process_distortionnode,
        aot_set_param_distortionnode,
        crate::modules::distortion::DistortionNode,
        0
    );
    aot_node_wrapper!(
        aot_process_howlernode,
        aot_set_param_howlernode,
        crate::modules::howler::HowlerNode,
        -1
    );

    // Short-name AOT symbol aliases for tona-compiler C codegen
    aot_node_wrapper!(
        aot_process_oscillator,
        aot_set_param_oscillator,
        crate::modules::oscillator::OscillatorNode,
        -1
    );
    aot_node_wrapper!(
        aot_process_biquad,
        aot_set_param_biquad,
        crate::modules::filter_selection::FilterSelectionNode,
        0
    );
    aot_node_wrapper!(
        aot_process_gain,
        aot_set_param_gain,
        crate::modules::amplifier::AmplifierNode,
        0
    );
    aot_node_wrapper!(
        aot_process_mixer,
        aot_set_param_mixer,
        crate::modules::mixer::MixerNode,
        3
    );
    aot_node_wrapper!(
        aot_process_delay,
        aot_set_param_delay,
        crate::modules::delay::DelayNode,
        0
    );
    aot_node_wrapper!(
        aot_process_reverb,
        aot_set_param_reverb,
        crate::modules::reverb::ReverbNode,
        0
    );
    aot_node_wrapper!(
        aot_process_compressor,
        aot_set_param_compressor,
        crate::modules::compressor::CompressorNode,
        0
    );
    aot_node_wrapper!(
        aot_process_distortion,
        aot_set_param_distortion,
        crate::modules::distortion::DistortionNode,
        0
    );
    aot_node_wrapper!(
        aot_process_chorus,
        aot_set_param_chorus,
        crate::modules::chorus::ChorusNode,
        0
    );
    aot_node_wrapper!(
        aot_process_flanger,
        aot_set_param_flanger,
        crate::modules::flanger::FlangerNode,
        0
    );
    aot_node_wrapper!(
        aot_process_phaser,
        aot_set_param_phaser,
        crate::modules::phaser::PhaserNode,
        0
    );
    aot_node_wrapper!(
        aot_process_bitcrusher,
        aot_set_param_bitcrusher,
        crate::modules::bitcrusher::BitcrusherNode,
        0
    );
    aot_node_wrapper!(
        aot_process_tremolo,
        aot_set_param_tremolo,
        crate::modules::tremolo::TremoloNode,
        0
    );
    aot_node_wrapper!(
        aot_process_ringmodulator,
        aot_set_param_ringmodulator,
        crate::modules::ring_modulator::RingModulatorNode,
        0
    );
    aot_node_wrapper!(
        aot_process_eq,
        aot_set_param_eq,
        crate::modules::eq::EqNode,
        0
    );
    aot_node_wrapper!(
        aot_process_limiter,
        aot_set_param_limiter,
        crate::modules::limiter::LimiterNode,
        0
    );

    // SAFETY: Exported C function used only to prevent the linker from dead-code stripping AOT wrapper symbols.
    #[unsafe(no_mangle)]
    pub extern "C" fn force_link() {
        #[cfg(feature = "super-nodes")]
        {
            core::hint::black_box(aot_process_samplernode as *const ());
            core::hint::black_box(aot_set_param_samplernode as *const ());
        }
        core::hint::black_box(aot_process_synthnode as *const ());
        core::hint::black_box(aot_set_param_synthnode as *const ());
        core::hint::black_box(aot_process_polysynthnode as *const ());
        core::hint::black_box(aot_set_param_polysynthnode as *const ());
        core::hint::black_box(aot_process_mixernode as *const ());
        core::hint::black_box(aot_set_param_mixernode as *const ());
        core::hint::black_box(aot_process_limiternode as *const ());
        core::hint::black_box(aot_set_param_limiternode as *const ());
        core::hint::black_box(aot_process_sequencernode as *const ());
        core::hint::black_box(aot_set_param_sequencernode as *const ());
        core::hint::black_box(aot_process_oscillatornode as *const ());
        core::hint::black_box(aot_set_param_oscillatornode as *const ());
        core::hint::black_box(aot_process_lfonode as *const ());
        core::hint::black_box(aot_set_param_lfonode as *const ());
        core::hint::black_box(aot_process_delaynode as *const ());
        core::hint::black_box(aot_set_param_delaynode as *const ());
        core::hint::black_box(aot_process_amplifiernode as *const ());
        core::hint::black_box(aot_set_param_amplifiernode as *const ());
        core::hint::black_box(aot_process_filterselectionnode as *const ());
        core::hint::black_box(aot_set_param_filterselectionnode as *const ());
        #[cfg(feature = "fundsp-drums")]
        {
            core::hint::black_box(aot_process_drummachinenode as *const ());
            core::hint::black_box(aot_set_param_drummachinenode as *const ());
        }
        core::hint::black_box(aot_process_wavetablenode as *const ());
        core::hint::black_box(aot_set_param_wavetablenode as *const ());
        core::hint::black_box(aot_process_noisegatenode as *const ());
        core::hint::black_box(aot_set_param_noisegatenode as *const ());
        core::hint::black_box(aot_process_distortionnode as *const ());
        core::hint::black_box(aot_set_param_distortionnode as *const ());
        core::hint::black_box(aot_process_howlernode as *const ());
        core::hint::black_box(aot_set_param_howlernode as *const ());
        core::hint::black_box(aot_process_oscillator as *const ());
        core::hint::black_box(aot_set_param_oscillator as *const ());
        core::hint::black_box(aot_process_biquad as *const ());
        core::hint::black_box(aot_set_param_biquad as *const ());
        core::hint::black_box(aot_process_gain as *const ());
        core::hint::black_box(aot_set_param_gain as *const ());
        core::hint::black_box(aot_process_mixer as *const ());
        core::hint::black_box(aot_set_param_mixer as *const ());
        core::hint::black_box(aot_process_delay as *const ());
        core::hint::black_box(aot_set_param_delay as *const ());
        core::hint::black_box(aot_process_reverb as *const ());
        core::hint::black_box(aot_set_param_reverb as *const ());
        core::hint::black_box(aot_process_compressor as *const ());
        core::hint::black_box(aot_set_param_compressor as *const ());
        core::hint::black_box(aot_process_distortion as *const ());
        core::hint::black_box(aot_set_param_distortion as *const ());
        core::hint::black_box(aot_process_chorus as *const ());
        core::hint::black_box(aot_set_param_chorus as *const ());
        core::hint::black_box(aot_process_flanger as *const ());
        core::hint::black_box(aot_set_param_flanger as *const ());
        core::hint::black_box(aot_process_phaser as *const ());
        core::hint::black_box(aot_set_param_phaser as *const ());
        core::hint::black_box(aot_process_bitcrusher as *const ());
        core::hint::black_box(aot_set_param_bitcrusher as *const ());
        core::hint::black_box(aot_process_tremolo as *const ());
        core::hint::black_box(aot_set_param_tremolo as *const ());
        core::hint::black_box(aot_process_ringmodulator as *const ());
        core::hint::black_box(aot_set_param_ringmodulator as *const ());
        core::hint::black_box(aot_process_eq as *const ());
        core::hint::black_box(aot_set_param_eq as *const ());
        core::hint::black_box(aot_process_limiter as *const ());
        core::hint::black_box(aot_set_param_limiter as *const ());
    }
}
