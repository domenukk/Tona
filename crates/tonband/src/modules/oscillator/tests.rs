use alloc::{boxed::Box, vec, vec::Vec};

use rtrb::RingBuffer;

use super::*;
use crate::graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext};

#[test]
fn test_oscillator_producer_receives_data() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let (producer, mut consumer) = RingBuffer::new(128);
    let mut node = OscillatorNode::new(Some(producer));
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        sample_rate: 44100.0,
        channels: 1,
        ..Default::default()
    };

    let inputs = DataBatch::default();
    let frames = 128;

    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    assert_eq!(outputs.len(), 1);
    if let DataValue::Audio(out_buf) = &outputs[0] {
        assert_eq!(out_buf.frames(), frames);

        let chunk = consumer
            .read_chunk(frames)
            .expect("Failed to read visualization chunk from consumer");
        let (a, b) = chunk.as_slices();
        let mut vis_buffer = Vec::new();
        vis_buffer.extend_from_slice(a);
        vis_buffer.extend_from_slice(b);
        assert_eq!(vis_buffer.len(), frames);

        let output_raw = out_buf.as_raw();
        assert_eq!(vis_buffer, output_raw);
        chunk.commit_all();
    } else {
        panic!("Expected audio output");
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_polyblep_reduces_aliasing_energy() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate: f32 = 44100.0;
    let freq: f32 = 5000.0;
    let num_frames = 1024;
    let phase_inc = freq / sample_rate;

    let mut osc = LiteOscillator::default();
    let mut antialiased = Vec::with_capacity(num_frames);
    for _ in 0..num_frames {
        antialiased.push(osc.process_sample(phase_inc, Waveform::Saw));
    }

    let mut naive = Vec::with_capacity(num_frames);
    let mut phase: f32 = 0.0;
    for _ in 0..num_frames {
        naive.push(phase * 2.0 - 1.0);
        phase += phase_inc;
        phase -= phase.floor();
    }

    let n = num_frames;
    let upper_start = n / 4;

    let energy_upper = |signal: &[f32]| -> f64 {
        let mut total = 0.0f64;
        for k in upper_start..n / 2 {
            let mut re = 0.0f64;
            let mut im = 0.0f64;
            for (i, &s) in signal.iter().enumerate() {
                let angle = -2.0 * core::f64::consts::PI * (k as f64) * (i as f64) / (n as f64);
                re += s as f64 * angle.cos();
                im += s as f64 * angle.sin();
            }
            total += re * re + im * im;
        }
        total
    };

    let naive_energy = energy_upper(&naive);
    let antialiased_energy = energy_upper(&antialiased);

    assert!(
        antialiased_energy < naive_energy * 0.25,
        "PolyBLEP aliasing energy ({antialiased_energy:.2}) should be < 25% of naive ({naive_energy:.2})"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_waveform_selector_mapping() {
    assert!(matches!(waveform_from_selector(0.0), Waveform::Sine));
    assert!(matches!(waveform_from_selector(1.0), Waveform::Saw));
    assert!(matches!(waveform_from_selector(2.0), Waveform::Square));
    assert!(matches!(waveform_from_selector(3.0), Waveform::Triangle));
    assert!(matches!(waveform_from_selector(-1.0), Waveform::Sine));
    assert!(matches!(waveform_from_selector(99.0), Waveform::Sine));
}

#[test]
fn test_oscillator_sine_output_bounded() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut node = OscillatorNode::default();
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        sample_rate: 44100.0,
        channels: 1,
        ..Default::default()
    };

    let frames = 512;
    let inputs = DataBatch::default();
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    let DataValue::Audio(out_buf) = &outputs[0] else {
        panic!("Expected audio output")
    };

    let raw = out_buf.as_raw();
    let max_abs = raw.iter().copied().fold(0.0_f32, |a, b| a.max(b.abs()));
    assert!(
        max_abs <= 1.01,
        "Sine oscillator output should be bounded [-1,1], got max abs {max_abs}"
    );
    assert!(
        max_abs > 0.5,
        "440Hz sine should have significant amplitude, got max abs {max_abs}"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_oscillator_default_frequency_produces_440hz() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut node = OscillatorNode::default();
    let mut pool = AudioBufferPool::new();
    let sample_rate = 44100.0;
    let context = ProcessContext {
        sample_rate,
        channels: 1,
        ..Default::default()
    };

    let frames = 512;
    let inputs = DataBatch::default();
    let outputs = node.process_buffer(inputs, frames, &mut pool, &context);

    let DataValue::Audio(out_buf) = &outputs[0] else {
        panic!("Expected audio output")
    };

    let raw = out_buf.as_raw();

    let mut crossings = 0u32;
    for w in raw.windows(2) {
        if (w[0] >= 0.0 && w[1] < 0.0) || (w[0] < 0.0 && w[1] >= 0.0) {
            crossings += 1;
        }
    }

    let expected_cycles = (frames as f64) / (sample_rate / 440.0);
    let expected_crossings = (expected_cycles * 2.0) as u32;

    assert!(
        crossings >= expected_crossings.saturating_sub(2) && crossings <= expected_crossings + 2,
        "Expected ~{expected_crossings} zero crossings for 440Hz, got {crossings}"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

/// Helper: compute DFT magnitude at a given bin index.
fn dft_magnitude(signal: &[f32], bin: usize) -> f64 {
    let n = signal.len();
    let mut re = 0.0f64;
    let mut im = 0.0f64;
    for (i, &s) in signal.iter().enumerate() {
        let angle = -2.0 * core::f64::consts::PI * (bin as f64) * (i as f64) / (n as f64);
        re += s as f64 * angle.cos();
        im += s as f64 * angle.sin();
    }
    re.hypot(im)
}

#[test]
fn test_sine_fundamental_is_dominant_in_spectrum() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut osc = LiteOscillator::default();
    let sample_rate: f32 = 44100.0;
    let freq: f32 = 440.0;
    let phase_inc = freq / sample_rate;
    let n = 1024;

    let mut samples = Vec::with_capacity(n);
    for _ in 0..n {
        samples.push(osc.process_sample(phase_inc, Waveform::Sine));
    }

    let fund_bin = (n as f64 * freq as f64 / sample_rate as f64).round() as usize;
    let fund_mag = dft_magnitude(&samples, fund_bin);

    let mut max_other_mag = 0.0f64;
    for bin in 1..n / 2 {
        if bin == fund_bin {
            continue;
        }
        let mag = dft_magnitude(&samples, bin);
        if mag > max_other_mag {
            max_other_mag = mag;
        }
    }

    assert!(
        fund_mag > max_other_mag,
        "Sine fundamental magnitude ({fund_mag:.2}) should exceed any other bin ({max_other_mag:.2})"
    );

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_different_waveforms_produce_different_spectra() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate: f32 = 44100.0;
    let freq: f32 = 440.0;
    let phase_inc = freq / sample_rate;
    let n = 512;

    let waveforms = [
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::Triangle,
    ];
    let mut outputs = Vec::new();

    for wf in waveforms {
        let mut osc = LiteOscillator::default();
        let mut samples = Vec::with_capacity(n);
        for _ in 0..n {
            samples.push(osc.process_sample(phase_inc, wf));
        }
        outputs.push(samples);
    }

    for i in 0..4 {
        for j in (i + 1)..4 {
            let diff_energy: f64 = outputs[i]
                .iter()
                .zip(outputs[j].iter())
                .map(|(&a, &b)| ((a - b) as f64).powi(2))
                .sum();
            assert!(
                diff_energy > 0.01,
                "Waveforms {:?} and {:?} should produce different output, diff_energy={diff_energy:.6}",
                waveforms[i],
                waveforms[j]
            );
        }
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_oscillator_near_nyquist_stability() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate: f32 = 44100.0;
    let freq: f32 = 20000.0;
    let phase_inc = freq / sample_rate;
    let n = 256;

    for wf in [
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::Triangle,
    ] {
        let mut osc = LiteOscillator::default();
        for frame in 0..n {
            let s = osc.process_sample(phase_inc, wf);
            assert!(
                s.is_finite(),
                "{wf:?} near Nyquist: sample {frame} is not finite: {s}"
            );
            assert!(
                s.abs() <= 1.1,
                "{wf:?} near Nyquist: sample {frame} exceeds bounds: {s}"
            );
        }
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_oscillator_audio_rate_freq_input_does_not_double_with_and_without_oversampling() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate = 44100.0;
    let target_freq = 440.0f32;
    let frames = 1024;
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        sample_rate,
        channels: 1,
        ..Default::default()
    };

    for oversample in [0.0f32, 1.0f32] {
        let mut node = OscillatorNode::default();
        for pass in 0..2 {
            let mut freq_buf = pool.get_audio_buffer(frames, 1);
            freq_buf.as_raw_mut().fill(target_freq);
            let inputs = DataBatch::new(vec![
                DataValue::Audio(freq_buf),
                DataValue::Control(0.5),
                DataValue::Control(0.0),
                DataValue::Control(oversample),
            ]);
            let outputs = node.process_buffer(inputs, frames, &mut pool, &context);
            if pass == 1 {
                let DataValue::Audio(out_buf) = &outputs[0] else {
                    panic!("Expected audio output");
                };
                let raw = out_buf.as_raw();
                let bin_440 =
                    (frames as f64 * f64::from(target_freq) / sample_rate).round() as usize;
                let bin_880 =
                    (frames as f64 * f64::from(target_freq * 2.0) / sample_rate).round() as usize;
                let mag_440 = dft_magnitude(raw, bin_440);
                let mag_880 = dft_magnitude(raw, bin_880);
                assert!(
                    mag_440 > (frames as f64) * 0.25 && mag_440 > mag_880 * 20.0,
                    "Audio-rate 440Hz freq input (oversample={oversample}) must produce 440Hz (mag={mag_440:.2}), not 880Hz (mag={mag_880:.2})"
                );
            }
            outputs.return_to_pool(&mut pool);
        }
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_oscillator_direct_bipolar_audio_on_freq_modulates_around_base_hz() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate = 48_000.0;
    let frames = 1024;
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        sample_rate,
        channels: 1,
        ..Default::default()
    };

    // 1. Modulator oscillator (220 Hz sine in [-1, +1]) patched directly into carrier `freq` (440 Hz).
    let mut modulator = OscillatorNode {
        freq: 220.0,
        ..Default::default()
    };
    let mut carrier = OscillatorNode {
        freq: 440.0,
        ..Default::default()
    };
    let mut pure_carrier = OscillatorNode {
        freq: 440.0,
        ..Default::default()
    };

    let mut modulated_samples = Vec::new();
    let mut pure_samples = Vec::new();
    for pass in 0..2 {
        let mod_out = modulator.process_buffer(DataBatch::default(), frames, &mut pool, &context);
        let DataValue::Audio(mod_buf) = &mod_out[0] else {
            panic!("Expected audio modulator output");
        };
        let mut mod_copy = pool.get_audio_buffer(frames, 1);
        mod_copy.as_raw_mut().copy_from_slice(mod_buf.as_raw());
        mod_out.return_to_pool(&mut pool);

        let car_out = carrier.process_buffer(
            DataBatch::new(vec![DataValue::Audio(mod_copy)]),
            frames,
            &mut pool,
            &context,
        );
        let ref_out =
            pure_carrier.process_buffer(DataBatch::default(), frames, &mut pool, &context);
        if pass == 1 {
            let DataValue::Audio(c_buf) = &car_out[0] else {
                panic!("Expected carrier audio output");
            };
            let DataValue::Audio(r_buf) = &ref_out[0] else {
                panic!("Expected reference audio output");
            };
            modulated_samples.extend_from_slice(c_buf.as_raw());
            pure_samples.extend_from_slice(r_buf.as_raw());
        }
        car_out.return_to_pool(&mut pool);
        ref_out.return_to_pool(&mut pool);
    }

    let peak = modulated_samples
        .iter()
        .fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(
        peak > 0.85,
        "Direct Oscillator -> Oscillator.freq must remain audible (peak={peak:.3})"
    );
    assert!(
        modulated_samples.iter().all(|s| s.is_finite()),
        "FM carrier output must remain finite"
    );
    let diff_energy: f64 = modulated_samples
        .iter()
        .zip(pure_samples.iter())
        .map(|(&a, &b)| f64::from(a - b).powi(2))
        .sum();
    assert!(
        diff_energy > 25.0,
        "Direct Oscillator -> Oscillator.freq must produce strong FM deviation vs unmodulated sine (diff_energy={diff_energy:.2})"
    );

    // 2. An all-zero Audio buffer (e.g. LFO with depth=0.0) on `freq` must keep playing at `self.freq`.
    let mut zero_mod_carrier = OscillatorNode {
        freq: 440.0,
        ..Default::default()
    };
    let zero_buf = pool.get_audio_buffer_zeroed(frames, 1);
    let out = zero_mod_carrier.process_buffer(
        DataBatch::new(vec![DataValue::Audio(zero_buf)]),
        frames,
        &mut pool,
        &context,
    );
    let DataValue::Audio(z_buf) = &out[0] else {
        panic!("Expected audio output");
    };
    let bin_440 = (frames as f64 * 440.0 / sample_rate).round() as usize;
    let mag_440 = dft_magnitude(z_buf.as_raw(), bin_440);
    assert!(
        mag_440 > (frames as f64) * 0.25,
        "Zero-amplitude audio modulator on `freq` must hold base 440 Hz (mag={mag_440:.2})"
    );
    out.return_to_pool(&mut pool);

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_oscillator_fm_port_stacks_with_note_to_freq_pitch_cv() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate = 48_000.0;
    let frames = 1024;
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        sample_rate,
        channels: 1,
        ..Default::default()
    };

    // Constant +1.0 on `fm` with `fm_depth = 1.0` shifts 440 Hz up exactly 1 octave to 880 Hz.
    let mut osc = OscillatorNode::default();
    for pass in 0..2 {
        let mut fm_buf = pool.get_audio_buffer(frames, 1);
        fm_buf.as_raw_mut().fill(1.0);
        let inputs = DataBatch::new(vec![
            DataValue::Control(440.0), // freq (e.g. Note to Freq)
            DataValue::Control(0.5),   // pw
            DataValue::Control(0.0),   // waveform = Sine
            DataValue::Control(0.0),   // oversample = Off
            DataValue::Audio(fm_buf),  // fm = +1.0
            DataValue::Control(1.0),   // fm_depth = 1.0 oct
        ]);
        let out = osc.process_buffer(inputs, frames, &mut pool, &context);
        if pass == 1 {
            let DataValue::Audio(buf) = &out[0] else {
                panic!("Expected audio output");
            };
            let bin_440 = (frames as f64 * 440.0 / sample_rate).round() as usize;
            let bin_880 = (frames as f64 * 880.0 / sample_rate).round() as usize;
            let mag_440 = dft_magnitude(buf.as_raw(), bin_440);
            let mag_880 = dft_magnitude(buf.as_raw(), bin_880);
            assert!(
                mag_880 > (frames as f64) * 0.25 && mag_880 > mag_440 * 10.0,
                "Expected +1.0 fm @ 1.0 oct on 440 Hz to yield 880 Hz (mag_880={mag_880:.2}, mag_440={mag_440:.2})"
            );
        }
        out.return_to_pool(&mut pool);
    }

    // With `fm_depth = 0.0`, the same +1.0 `fm` input leaves pitch unshifted at 440 Hz.
    let mut osc_zero_depth = OscillatorNode::default();
    for pass in 0..2 {
        let mut fm_buf = pool.get_audio_buffer(frames, 1);
        fm_buf.as_raw_mut().fill(1.0);
        let inputs = DataBatch::new(vec![
            DataValue::Control(440.0),
            DataValue::Control(0.5),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Audio(fm_buf),
            DataValue::Control(0.0),
        ]);
        let out = osc_zero_depth.process_buffer(inputs, frames, &mut pool, &context);
        if pass == 1 {
            let DataValue::Audio(buf) = &out[0] else {
                panic!("Expected audio output");
            };
            let bin_440 = (frames as f64 * 440.0 / sample_rate).round() as usize;
            let bin_880 = (frames as f64 * 880.0 / sample_rate).round() as usize;
            let mag_440 = dft_magnitude(buf.as_raw(), bin_440);
            let mag_880 = dft_magnitude(buf.as_raw(), bin_880);
            assert!(
                mag_440 > (frames as f64) * 0.25 && mag_440 > mag_880 * 10.0,
                "Expected fm_depth=0.0 to hold 440 Hz (mag_440={mag_440:.2}, mag_880={mag_880:.2})"
            );
        }
        out.return_to_pool(&mut pool);
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_oscillator_self_feedback_audio_wire_executes_without_deadlock_or_nan() {
    use crate::{
        commands::{AudioCommand, RenderWire},
        engine::AudioThreadState,
        graph::{NodeId, Wire},
        scheduler::GraphScheduler,
    };

    struct LocalCmdRx(core::cell::RefCell<alloc::collections::VecDeque<AudioCommand>>);

    impl crate::queues::CommandReceiver for LocalCmdRx {
        fn try_receive(&self) -> Option<AudioCommand> {
            self.0.borrow_mut().pop_front()
        }
    }

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let frames = 256;
    let sr = 48_000.0;
    // Test self-feedback into both `freq` (port 0) and `fm` (port 4).
    for target_port in [0usize, 4usize] {
        let osc_id = NodeId::new();
        let osc_def = OscillatorNode::default().definition();

        let mut scheduler = GraphScheduler::new();
        scheduler.analyze_graph(
            &[osc_id],
            &[Wire {
                output_node: osc_id,
                output_port: 0,
                input_node: osc_id,
                input_port: target_port,
            }],
        );
        let loc_map = GraphScheduler::build_node_location_map(&scheduler.execution_order);
        assert!(
            GraphScheduler::is_feedback_wire_with_map(&loc_map, &osc_id, &osc_id),
            "Self-loop wire must be classified as a 1-block feedback edge"
        );

        let mut state = AudioThreadState::new(1, sr);
        let rx = LocalCmdRx(core::cell::RefCell::new(
            alloc::collections::VecDeque::from(vec![
                AudioCommand::SpawnNode(osc_id, Box::new(OscillatorNode::default())),
                AudioCommand::SetMasterOutput(Some(osc_id)),
                AudioCommand::UpdateTopology {
                    wires: vec![RenderWire {
                        source: osc_id,
                        source_port: 0,
                        target: osc_id,
                        target_port,
                        feedback: true,
                    }],
                    execution_order: scheduler.execution_order.clone(),
                    definitions: vec![(osc_id, osc_def)],
                    modulations: Vec::new(),
                },
            ]),
        ));

        let mut out_block = vec![0.0_f32; frames];
        let mut last_blocks = Vec::new();
        for block_idx in 0..4 {
            out_block.fill(0.0);
            state.process(&mut out_block, None, &rx);
            assert!(
                out_block.iter().all(|s| s.is_finite()),
                "Self-feedback (port {target_port}) produced non-finite sample in block {block_idx}"
            );
            if block_idx >= 2 {
                last_blocks.extend_from_slice(&out_block);
            }
        }
        let peak = last_blocks.iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
        assert!(
            peak > 0.75,
            "Self-feedback Oscillator (port {target_port}) deadlocked to silence (peak={peak:.4})"
        );
        // Self-FM enriches harmonic sidebands beyond a pure 440 Hz sine.
        let bin_440 = (last_blocks.len() as f64 * 440.0 / sr).round() as usize;
        let bin_880 = (last_blocks.len() as f64 * 880.0 / sr).round() as usize;
        let sideband_mag = dft_magnitude(&last_blocks, bin_880);
        let fund_mag = dft_magnitude(&last_blocks, bin_440);
        assert!(
            sideband_mag > fund_mag * 0.15,
            "Self-feedback Oscillator (port {target_port}) must generate FM harmonics (fund={fund_mag:.2}, 2nd={sideband_mag:.2})"
        );
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_oscillator_oversampled_fm_and_direct_freq_mod() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate = 48_000.0;
    let frames = 1024;
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        sample_rate,
        channels: 1,
        ..Default::default()
    };

    // 1. 2x oversampled dedicated `fm` (+1.0 @ 1.0 oct) shifts 440 Hz -> 880 Hz cleanly.
    let mut osc_fm = OscillatorNode::default();
    for pass in 0..3 {
        let mut fm_buf = pool.get_audio_buffer(frames, 1);
        fm_buf.as_raw_mut().fill(1.0);
        let inputs = DataBatch::new(vec![
            DataValue::Control(440.0),
            DataValue::Control(0.5),
            DataValue::Control(0.0),
            DataValue::Control(1.0), // oversample = On
            DataValue::Audio(fm_buf),
            DataValue::Control(1.0),
        ]);
        let out = osc_fm.process_buffer(inputs, frames, &mut pool, &context);
        if pass == 2 {
            let DataValue::Audio(buf) = &out[0] else {
                panic!("Expected audio output");
            };
            let bin_440 = (frames as f64 * 440.0 / sample_rate).round() as usize;
            let bin_880 = (frames as f64 * 880.0 / sample_rate).round() as usize;
            let mag_440 = dft_magnitude(buf.as_raw(), bin_440);
            let mag_880 = dft_magnitude(buf.as_raw(), bin_880);
            assert!(
                buf.as_raw().iter().all(|s| s.is_finite()),
                "Oversampled FM must stay finite"
            );
            assert!(
                mag_880 > (frames as f64) * 0.25 && mag_880 > mag_440 * 10.0,
                "Oversampled +1.0 fm @ 1.0 oct on 440 Hz must yield 880 Hz (mag_880={mag_880:.2}, mag_440={mag_440:.2})"
            );
        }
        out.return_to_pool(&mut pool);
    }

    // 2. 2x oversampled direct bipolar Audio on `freq` (+1.0 constant -> 880 Hz around self.freq=440 Hz).
    let mut osc_direct = OscillatorNode {
        freq: 440.0,
        ..Default::default()
    };
    for pass in 0..3 {
        let mut mod_buf = pool.get_audio_buffer(frames, 1);
        mod_buf.as_raw_mut().fill(1.0);
        let inputs = DataBatch::new(vec![
            DataValue::Audio(mod_buf),
            DataValue::Control(0.5),
            DataValue::Control(0.0),
            DataValue::Control(1.0), // oversample = On
        ]);
        let out = osc_direct.process_buffer(inputs, frames, &mut pool, &context);
        if pass == 2 {
            let DataValue::Audio(buf) = &out[0] else {
                panic!("Expected audio output");
            };
            let bin_880 = (frames as f64 * 880.0 / sample_rate).round() as usize;
            let mag_880 = dft_magnitude(buf.as_raw(), bin_880);
            assert!(
                mag_880 > (frames as f64) * 0.25,
                "Oversampled direct +1.0 bipolar audio on `freq` must yield 880 Hz (mag_880={mag_880:.2})"
            );
        }
        out.return_to_pool(&mut pool);
    }

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[cfg(feature = "all_modules")]
#[test]
fn test_note_to_freq_zero_to_c4_triangle_zero_dc_and_click_free_activation() {
    use crate::{
        events::{MidiEvent, TimedMidiEvent},
        modules::midi_utilities::NoteToFrequencyNode,
    };

    const SR: f64 = 44_100.0;
    const BLOCK_FRAMES: usize = 256;
    const MIDI_C4: u8 = 60;
    const MAX_ALLOWED_STEP: f32 = 0.05;
    const MIN_SUSTAIN_PEAK: f32 = 0.9;

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);

    let mut pool = AudioBufferPool::new();
    let context = ProcessContext {
        sample_rate: SR,
        channels: 1,
        ..Default::default()
    };

    let mut note_to_freq = NoteToFrequencyNode::default();
    let mut osc = OscillatorNode::default();

    let idle_cv =
        note_to_freq.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &context);
    let pitch_hz = idle_cv
        .get(0)
        .and_then(DataValue::as_control)
        .unwrap_or(0.0);
    let gate = idle_cv
        .get(1)
        .and_then(DataValue::as_control)
        .unwrap_or(0.0);
    let idle_freq = pitch_hz * gate;
    assert_eq!(idle_freq, 0.0);
    idle_cv.return_to_pool(&mut pool);

    let mut prev_sample = 0.0_f32;
    for _ in 0..2 {
        let inputs = DataBatch::new(vec![
            DataValue::Control(idle_freq),
            DataValue::Control(0.5),
            DataValue::Control(3.0),
            DataValue::Control(0.0),
        ]);
        let out = osc.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &context);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio output");
        };
        let max_dc = buf.as_raw().iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
        assert_eq!(
            max_dc, 0.0,
            "Triangle oscillator at 0.0 Hz must emit 0.0 DC, got {max_dc}"
        );
        prev_sample = buf.as_raw().last().copied().unwrap_or(0.0);
        out.return_to_pool(&mut pool);
    }

    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: MIDI_C4,
            velocity: 0.8,
        },
    });
    let active_cv = note_to_freq.process_buffer(
        DataBatch::new(vec![DataValue::Midi(midi_buf)]),
        BLOCK_FRAMES,
        &mut pool,
        &context,
    );
    let active_freq = active_cv
        .get(0)
        .and_then(DataValue::as_control)
        .unwrap_or(0.0)
        * active_cv
            .get(1)
            .and_then(DataValue::as_control)
            .unwrap_or(0.0);
    assert!((active_freq - 261.625_58).abs() < 0.05);
    active_cv.return_to_pool(&mut pool);

    let mut max_step = 0.0_f32;
    let mut sustain_peak = 0.0_f32;
    for block in 0..2 {
        let inputs = DataBatch::new(vec![
            DataValue::Control(active_freq),
            DataValue::Control(0.5),
            DataValue::Control(3.0),
            DataValue::Control(0.0),
        ]);
        let out = osc.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &context);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio output");
        };
        for &s in buf.as_raw() {
            max_step = max_step.max((s - prev_sample).abs());
            if block == 1 {
                sustain_peak = sustain_peak.max(s.abs());
            }
            prev_sample = s;
        }
        out.return_to_pool(&mut pool);
    }

    assert!(
        max_step < MAX_ALLOWED_STEP,
        "0.0 Hz -> 261.63 Hz Triangle activation exceeded max step: {max_step:.5} >= {MAX_ALLOWED_STEP}"
    );
    assert!(
        sustain_peak > MIN_SUSTAIN_PEAK,
        "Triangle oscillator failed to reach full sustain amplitude: {sustain_peak:.4}"
    );

    let mut cold_osc = OscillatorNode::default();
    let cold_out = cold_osc.process_buffer(
        DataBatch::new(vec![
            DataValue::Control(active_freq),
            DataValue::Control(0.5),
            DataValue::Control(3.0),
            DataValue::Control(0.0),
        ]),
        BLOCK_FRAMES,
        &mut pool,
        &context,
    );
    let Some(DataValue::Audio(cold_buf)) = cold_out.get(0) else {
        panic!("Expected audio output");
    };
    let mut cold_prev = 0.0_f32;
    let mut cold_max_step = 0.0_f32;
    for &s in cold_buf.as_raw() {
        cold_max_step = cold_max_step.max((s - cold_prev).abs());
        cold_prev = s;
    }
    assert!(
        cold_max_step < MAX_ALLOWED_STEP,
        "Cold-start Triangle oscillator step from 0.0 exceeded max step: {cold_max_step:.5} >= {MAX_ALLOWED_STEP}"
    );
    cold_out.return_to_pool(&mut pool);

    crate::buffer_pool::set_allow_pool_expansion(false);
}
