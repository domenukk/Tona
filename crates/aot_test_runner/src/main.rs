fn main() {
    println!("Run tests with `cargo test`");
}

#[cfg(test)]
mod tests {
    use audio_engine::{
        buffer_pool::AudioBufferPool,
        graph::{DataValue, GraphNode, ProcessContext},
        modules::{
            amplifier::AmplifierNode, delay::DelayNode, distortion::DistortionNode,
            drum_machine::DrumMachineNode, filter_selection::FilterSelectionNode,
            howler::HowlerNode, lfo::LfoNode, limiter::LimiterNode, mixer::MixerNode,
            noise_gate::NoiseGateNode, oscillator::OscillatorNode, poly_synth::PolySynthNode,
            synth::SynthNode,
        },
    };

    // SAFETY: External C linkage declarations matching AOT compiler emitted function symbols.
    // Caller ensures argument buffer pointers and lengths match function signatures.
    unsafe extern "C" {
        fn aot_set_node_ptrs(ptrs: *const *mut (), count: usize);
        fn process_patch(
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );

        // Exported wrappers for individual nodes
        fn aot_process_synthnode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_filterselectionnode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_mixernode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_distortionnode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_limiternode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_noisegatenode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_howlernode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_drummachinenode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_polysynthnode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_oscillatornode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_lfonode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_delaynode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
        fn aot_process_amplifiernode(
            state: *mut (),
            inputs: *const f32,
            outputs: *mut f32,
            frames: usize,
            pool: *mut core::ffi::c_void,
            ctx: *const core::ffi::c_void,
        );
    }

    fn run_fidelity_test<T: GraphNode>(
        mut node_a: T,
        mut node_b: T,
        frames: usize,
        channels: usize,
        inputs: Option<&[f32]>,
        aot_func: unsafe extern "C" fn(
            *mut (),
            *const f32,
            *mut f32,
            usize,
            *mut core::ffi::c_void,
            *const core::ffi::c_void,
        ),
        audio_in_idx: i32,
    ) {
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(44100.0, channels, 0);

        // --- Standard Execution ---
        let mut input_batch = pool.get_data_batch(16);
        if audio_in_idx >= 0 {
            for _ in 0..audio_in_idx {
                input_batch.push(DataValue::None);
            }
            let mut buf = pool.get_audio_buffer(frames, channels);
            if let Some(data) = inputs {
                buf.as_raw_mut()[..data.len()].copy_from_slice(data);
            }
            input_batch.push(DataValue::Audio(buf));
        }

        let std_batch = node_a.process_buffer(input_batch, frames, &mut pool, &ctx);
        let mut std_outputs = vec![0.0; frames * channels];
        if let Some(DataValue::Audio(buf)) = std_batch.first() {
            let copy_len = (frames * channels).min(buf.as_raw().len());
            std_outputs[..copy_len].copy_from_slice(&buf.as_raw()[..copy_len]);
        }
        std_batch.return_to_pool(&mut pool);

        // --- AOT Execution ---
        let aot_inputs = if let Some(data) = inputs {
            data.to_vec()
        } else {
            vec![0.0; frames * channels]
        };
        let mut aot_outputs = vec![0.0; frames * channels];

        // SAFETY: FFI call with valid pointers; memory is live for this scope.
        unsafe {
            aot_func(
                (&raw mut node_b).cast::<()>(),
                aot_inputs.as_ptr(),
                aot_outputs.as_mut_ptr(),
                frames,
                (&raw mut pool).cast::<core::ffi::c_void>(),
                (&raw const ctx).cast::<core::ffi::c_void>(),
            );
        }

        // --- Verification ---
        for (i, (std, aot)) in std_outputs.iter().zip(aot_outputs.iter()).enumerate() {
            assert!(
                (std - aot).abs() < 1e-6,
                "Fidelity mismatch at index {i}: std={std}, aot={aot}"
            );
        }
    }

    #[test]
    fn test_fidelity_synth() {
        let mut synth = SynthNode::new(1);
        synth.noise = 0.0;
        synth.spread = 0.0;
        synth.lfo_depth = 0.0;
        synth.detune = 0.0;
        synth.handle_message(audio_engine::graph::GraphMessage::MidiEvent(vec![
            audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
        ]));

        let mut synth2 = SynthNode::new(1);
        synth2.noise = 0.0;
        synth2.spread = 0.0;
        synth2.lfo_depth = 0.0;
        synth2.detune = 0.0;
        synth2.handle_message(audio_engine::graph::GraphMessage::MidiEvent(vec![
            audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
        ]));
        run_fidelity_test(synth, synth2, 256, 2, None, aot_process_synthnode, -1);
    }

    #[test]
    fn test_fidelity_filter() {
        let filter = FilterSelectionNode::default();
        let filter2 = FilterSelectionNode::default();
        let mut inputs = vec![0.0; 512];
        for (i, input) in inputs.iter_mut().enumerate().take(512) {
            *input = ((i as f32) * 0.1).sin();
        }
        run_fidelity_test(
            filter,
            filter2,
            256,
            2,
            Some(&inputs),
            aot_process_filterselectionnode,
            0,
        );
    }

    #[test]
    fn test_fidelity_distortion() {
        let dist = DistortionNode::default();
        let dist2 = DistortionNode::default();
        let mut inputs = vec![0.0; 512];
        for (i, input) in inputs.iter_mut().enumerate().take(512) {
            *input = ((i as f32) * 0.1).sin() * 2.0; // Pushed into clipping
        }
        run_fidelity_test(
            dist,
            dist2,
            256,
            2,
            Some(&inputs),
            aot_process_distortionnode,
            0,
        );
    }

    #[test]
    fn test_fidelity_mixer() {
        let mixer = MixerNode::default();
        let mixer2 = MixerNode::default();
        let mut inputs = vec![0.0; 512];
        for (i, input) in inputs.iter_mut().enumerate().take(512) {
            *input = ((i as f32) * 0.1).sin();
        }
        run_fidelity_test(
            mixer,
            mixer2,
            256,
            2,
            Some(&inputs),
            aot_process_mixernode,
            3,
        );
    }

    #[test]
    fn test_fidelity_limiter() {
        let limiter = LimiterNode::default();
        let limiter2 = LimiterNode::default();
        let mut inputs = vec![0.0; 512];
        for (i, input) in inputs.iter_mut().enumerate().take(512) {
            *input = ((i as f32) * 0.1).sin() * 5.0; // Pushed into limiting
        }
        run_fidelity_test(
            limiter,
            limiter2,
            256,
            2,
            Some(&inputs),
            aot_process_limiternode,
            0,
        );
    }

    #[test]
    fn test_fidelity_noisegate() {
        let gate = NoiseGateNode::default();
        let gate2 = NoiseGateNode::default();
        let mut inputs = vec![0.0; 512];
        for (i, input) in inputs.iter_mut().enumerate().take(512) {
            *input = ((i as f32) * 0.1).sin() * 0.001; // Below threshold
        }
        run_fidelity_test(
            gate,
            gate2,
            256,
            2,
            Some(&inputs),
            aot_process_noisegatenode,
            0,
        );
    }

    #[test]
    fn test_fidelity_howler() {
        let mut howler = HowlerNode {
            gate: 1.0,
            last_gate: true,
            ..Default::default()
        };
        for osc in &mut howler.oscillators {
            osc.phase = 0.0;
        }
        let mut howler2 = HowlerNode {
            gate: 1.0,
            last_gate: true,
            ..Default::default()
        };
        for osc in &mut howler2.oscillators {
            osc.phase = 0.0;
        }

        run_fidelity_test(howler, howler2, 256, 2, None, aot_process_howlernode, -1);
    }

    #[test]
    fn test_fidelity_drummachine() {
        let mut dm = DrumMachineNode::default();
        dm.handle_message(audio_engine::graph::GraphMessage::MidiEvent(vec![
            audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 36,
                    velocity: 1.0,
                },
            },
        ]));
        let mut dm2 = DrumMachineNode::default();
        dm2.handle_message(audio_engine::graph::GraphMessage::MidiEvent(vec![
            audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 36,
                    velocity: 1.0,
                },
            },
        ]));
        run_fidelity_test(dm, dm2, 256, 2, None, aot_process_drummachinenode, -1);
    }

    #[test]
    fn test_fidelity_polysynth() {
        let mut synth = PolySynthNode::new(1);
        synth.handle_message(audio_engine::graph::GraphMessage::MidiEvent(vec![
            audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
        ]));
        let mut synth2 = PolySynthNode::new(1);
        synth2.handle_message(audio_engine::graph::GraphMessage::MidiEvent(vec![
            audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
        ]));
        run_fidelity_test(synth, synth2, 256, 2, None, aot_process_polysynthnode, -1);
    }

    #[test]
    fn test_fidelity_oscillator() {
        let osc = OscillatorNode::default();
        let osc2 = OscillatorNode::default();
        run_fidelity_test(osc, osc2, 256, 2, None, aot_process_oscillatornode, -1);
    }

    #[test]
    fn test_fidelity_lfo() {
        let lfo = LfoNode::default();
        let lfo2 = LfoNode::default();
        run_fidelity_test(lfo, lfo2, 256, 2, None, aot_process_lfonode, -1);
    }

    #[test]
    fn test_fidelity_delay() {
        let delay = DelayNode::default();
        let delay2 = DelayNode::default();
        let mut inputs = vec![0.0; 512];
        for (i, input) in inputs.iter_mut().enumerate().take(512) {
            *input = ((i as f32) * 0.1).sin();
        }
        run_fidelity_test(
            delay,
            delay2,
            256,
            2,
            Some(&inputs),
            aot_process_delaynode,
            0,
        );
    }

    #[test]
    fn test_fidelity_amplifier() {
        let amp = AmplifierNode::default();
        let amp2 = AmplifierNode::default();
        let mut inputs = vec![0.0; 512];
        for (i, input) in inputs.iter_mut().enumerate().take(512) {
            *input = ((i as f32) * 0.1).sin();
        }
        run_fidelity_test(
            amp,
            amp2,
            256,
            2,
            Some(&inputs),
            aot_process_amplifiernode,
            0,
        );
    }

    #[test]
    fn test_aot_patch_execution() {
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(44100.0, 2, 0);

        let mut synth = SynthNode::new(1);
        synth.noise = 0.0;
        synth.spread = 0.0;
        synth.lfo_depth = 0.0;
        synth.detune = 0.0;
        synth.handle_message(audio_engine::graph::GraphMessage::MidiEvent(vec![
            audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
        ]));

        let mut filter = FilterSelectionNode::default();
        let mut dist = DistortionNode::default();
        let mut mixer = MixerNode::default();

        let ptrs = [
            (&raw mut synth).cast::<()>(),
            (&raw mut filter).cast::<()>(),
            (&raw mut dist).cast::<()>(),
            (&raw mut mixer).cast::<()>(),
        ];

        let inputs: Vec<f32> = vec![0.0; 512];
        let mut outputs: Vec<f32> = vec![0.0; 512];

        // SAFETY: FFI call to AOT-generated function with valid pointers.
        // Arguments were validated above and the memory is live for this scope.
        unsafe {
            aot_set_node_ptrs(ptrs.as_ptr(), 4);
            process_patch(
                inputs.as_ptr(),
                outputs.as_mut_ptr(),
                256,
                (&raw mut pool).cast::<core::ffi::c_void>(),
                (&raw const ctx).cast::<core::ffi::c_void>(),
            );
        }

        // Now do the same natively to compare!
        let mut pool2 = AudioBufferPool::new();

        let mut synth2 = SynthNode::new(1);
        synth2.noise = 0.0;
        synth2.spread = 0.0;
        synth2.lfo_depth = 0.0;
        synth2.detune = 0.0;
        synth2.handle_message(audio_engine::graph::GraphMessage::MidiEvent(vec![
            audio_engine::events::TimedMidiEvent {
                timing: 0,
                event: audio_engine::events::MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 1.0,
                },
            },
        ]));

        let mut filter2 = FilterSelectionNode::default();
        let mut dist2 = DistortionNode::default();
        let mut mixer2 = MixerNode::default();

        // 1. Synth
        let b1 = pool2.get_data_batch(16);
        let out1 = synth2.process_buffer(b1, 256, &mut pool2, &ctx);
        let audio1 = if let Some(DataValue::Audio(buf)) = out1.first() {
            buf.clone_with_pool(&mut pool2)
        } else {
            pool2.get_audio_buffer(256, 2)
        };
        out1.return_to_pool(&mut pool2);

        // 2. Filter
        let mut b2 = pool2.get_data_batch(16);
        b2.push(DataValue::Audio(audio1));
        let out2 = filter2.process_buffer(b2, 256, &mut pool2, &ctx);
        let audio2 = if let Some(DataValue::Audio(buf)) = out2.first() {
            buf.clone_with_pool(&mut pool2)
        } else {
            pool2.get_audio_buffer(256, 2)
        };
        out2.return_to_pool(&mut pool2);

        // 3. Distortion
        let mut b3 = pool2.get_data_batch(16);
        b3.push(DataValue::Audio(audio2));
        let out3 = dist2.process_buffer(b3, 256, &mut pool2, &ctx);
        let audio3 = if let Some(DataValue::Audio(buf)) = out3.first() {
            buf.clone_with_pool(&mut pool2)
        } else {
            pool2.get_audio_buffer(256, 2)
        };
        out3.return_to_pool(&mut pool2);

        // 4. Mixer
        let mut b4 = pool2.get_data_batch(16);
        b4.push(DataValue::None);
        b4.push(DataValue::None);
        b4.push(DataValue::None);
        b4.push(DataValue::Audio(audio3));
        let out4 = mixer2.process_buffer(b4, 256, &mut pool2, &ctx);
        let mut native_outputs = vec![0.0; 512];
        if let Some(DataValue::Audio(buf)) = out4.first() {
            native_outputs[..512].copy_from_slice(&buf.as_raw()[..512]);
        }
        out4.return_to_pool(&mut pool2);

        assert_eq!(outputs.len(), 512);
        let all_zero = outputs.iter().all(|&x| x == 0.0);
        assert!(!all_zero, "Patch should produce non-zero output");

        // Verify routing result matches exactly!
        for (i, (std, aot)) in native_outputs.iter().zip(outputs.iter()).enumerate() {
            assert!(
                (std - aot).abs() < 1e-6,
                "Routing fidelity mismatch at index {i}: std={std}, aot={aot}"
            );
        }
    }
}
