//! Per-engine audio output tests.
//! Verifies each synthesis engine produces non-silent, finite audio when triggered.

mod harness;

use harness::TestHarness;
use tonband::{
    buffer_pool::AudioBufferPool,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
};

// --- Shared constants ---

const SAMPLE_RATE: f32 = 44_100.0;
const CHANNELS: usize = 1;
/// Enough frames for envelopes to open and oscillators to produce output.
const FRAMES: usize = 512;
/// Extra blocks to drain after note-off so the engine can settle.
const RELEASE_BLOCKS: usize = 20;

// --- Helpers ---

/// Assert that `samples` contains at least one non-zero value and no NaN/Inf.
fn assert_valid_audio(samples: &[f32], engine_name: &str) {
    let has_nonzero = samples.iter().any(|s| s.abs() > 1e-6);
    assert!(
        has_nonzero,
        "{engine_name}: output is entirely silent (all samples below 1e-6)"
    );
    for (i, &s) in samples.iter().enumerate() {
        assert!(
            s.is_finite(),
            "{engine_name}: sample {i} is not finite ({s})"
        );
    }
}

/// Process a MIDI-driven node: `NoteOn` → render → check output → `NoteOff` → drain release.
fn run_midi_engine_test(node: &mut dyn GraphNode, engine_name: &str) {
    let mut pool = AudioBufferPool::new();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let context = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

    // --- NoteOn ---
    let mut midi_on = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    midi_on.push_with_pool(DataValue::Midi(midi_buf), &mut pool);

    // Process the NoteOn block
    let out = node.process_buffer(midi_on, FRAMES, &mut pool, &context);
    pool.return_data_value_vec(out.into_inner());

    // Process a second block (empty MIDI) so envelopes can open fully
    let empty = DataBatch::with_capacity_and_pool(1, &mut pool);
    let out = node.process_buffer(empty, FRAMES, &mut pool, &context);
    let inner = out.into_inner();

    // Validate audio output
    if let Some(DataValue::Audio(buf)) = inner.first() {
        let raw = buf.as_raw();
        assert_valid_audio(raw, engine_name);
    } else {
        panic!(
            "{engine_name}: expected Audio output, got {:?}",
            inner.first()
        );
    }
    pool.return_data_value_vec(inner);

    // --- NoteOff ---
    let mut midi_off = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    midi_off.push_with_pool(DataValue::Midi(midi_buf), &mut pool);
    let out = node.process_buffer(midi_off, FRAMES, &mut pool, &context);
    pool.return_data_value_vec(out.into_inner());

    // Drain release tail
    for _ in 0..RELEASE_BLOCKS {
        let empty = DataBatch::with_capacity_and_pool(1, &mut pool);
        let out = node.process_buffer(empty, FRAMES, &mut pool, &context);
        let inner = out.into_inner();
        // Verify no NaN/Inf even during release
        if let Some(DataValue::Audio(buf)) = inner.first() {
            for &s in buf.as_raw() {
                assert!(
                    s.is_finite(),
                    "{engine_name}: non-finite sample during release: {s}"
                );
            }
        }
        pool.return_data_value_vec(inner);
    }
}

// --- 1. BasicSynth (SynthNode) ---

#[test]
fn test_engine_output_basic_synth() {
    let mut node = tonband::modules::SynthNode::new(8);
    run_midi_engine_test(&mut node, "BasicSynth");
}

// --- 2. PolySynth ---

#[test]
fn test_engine_output_poly_synth() {
    let mut node = tonband::modules::PolySynthNode::new(8);
    run_midi_engine_test(&mut node, "PolySynth");
}

// --- 3. FmSynth ---

#[test]
fn test_engine_output_fm_synth() {
    let mut node = tonband::modules::FmSynthNode::new(8);
    run_midi_engine_test(&mut node, "FmSynth");
}

// --- 4. Granular (requires a loaded sample) ---

#[test]
fn test_engine_output_granular() {
    use tonband::graph::GraphMessage;

    let mut node = tonband::modules::GranularNode::default();
    let mut pool = AudioBufferPool::new();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let context = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

    // Load a short sine sample so grains have material to play
    let sample_len = 4096;
    let mut sample_data = alloc::vec![0.0f32; sample_len];
    for (i, x) in sample_data.iter_mut().enumerate() {
        *x = libm::sinf(i as f32 * 440.0 * 2.0 * core::f32::consts::PI / SAMPLE_RATE);
    }

    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(SAMPLE_RATE),
        channels: Some(1),
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });

    // Set density high so grains fire immediately
    node.set_parameter("density", DataValue::Control(100.0));

    // Send NoteOn via MIDI input
    let mut inputs = DataBatch::with_capacity_and_pool(14, &mut pool);
    // Granular inputs: position, spray, size, density, pitch, pitch_spray,
    //   pan_spray, gate, x, y, z, spatial_mode, midi, envelope
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // position
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // spray
    inputs.push_with_pool(DataValue::Control(100.0), &mut pool); // size
    inputs.push_with_pool(DataValue::Control(100.0), &mut pool); // density
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // pitch
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // pitch_spray
    inputs.push_with_pool(DataValue::Control(0.5), &mut pool); // pan_spray
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // gate
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // x
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // y
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // z
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // spatial_mode
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs.push_with_pool(DataValue::Midi(midi_buf), &mut pool); // midi
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // envelope

    let out = node.process_buffer(inputs, FRAMES, &mut pool, &context);
    pool.return_data_value_vec(out.into_inner());

    // Second block for grains to fully emit
    let empty = DataBatch::with_capacity_and_pool(14, &mut pool);
    let out = node.process_buffer(empty, FRAMES, &mut pool, &context);
    let inner = out.into_inner();

    if let Some(DataValue::Audio(buf)) = inner.first() {
        assert_valid_audio(buf.as_raw(), "Granular");
    } else {
        panic!("Granular: expected Audio output, got {:?}", inner.first());
    }
    pool.return_data_value_vec(inner);

    // NoteOff
    let mut off_inputs = DataBatch::with_capacity_and_pool(14, &mut pool);
    for _ in 0..12 {
        off_inputs.push_with_pool(DataValue::Control(0.0), &mut pool);
    }
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    off_inputs.push_with_pool(DataValue::Midi(midi_buf), &mut pool);
    off_inputs.push_with_pool(DataValue::Control(0.0), &mut pool);
    let out = node.process_buffer(off_inputs, FRAMES, &mut pool, &context);
    pool.return_data_value_vec(out.into_inner());
}

// --- 5. Resonator (needs audio excitation input) ---

#[test]
fn test_engine_output_resonator() {
    let mut node = tonband::modules::ResonatorNode::default();
    let mut pool = AudioBufferPool::new();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let context = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

    // Resonator: excite with noise burst, then check output.
    let excitation_samples = FRAMES * CHANNELS;
    let mut excitation = vec![0.0f32; excitation_samples];
    let mut rng_state = 123_456_789u32;
    for x in &mut excitation {
        rng_state = rng_state
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        *x = (rng_state as f32 / u32::MAX as f32) * 2.0 - 1.0;
    }

    let mut inputs = DataBatch::with_capacity_and_pool(7, &mut pool);
    let audio_buf = tonband::graph::AudioBuffer::from_pooled(
        tonband::buffer_pool::PooledBuffer::new(excitation),
        CHANNELS,
    );
    inputs.push_with_pool(DataValue::Audio(audio_buf), &mut pool); // in
    inputs.push_with_pool(DataValue::Control(440.0), &mut pool); // freq
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // structure
    inputs.push_with_pool(DataValue::Control(0.5), &mut pool); // brightness
    inputs.push_with_pool(DataValue::Control(0.5), &mut pool); // damping
    inputs.push_with_pool(DataValue::Control(0.5), &mut pool); // position
    // No MIDI needed; the audio excitation drives it
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs.push_with_pool(DataValue::Midi(midi_buf), &mut pool); // midi

    let out = node.process_buffer(inputs, FRAMES, &mut pool, &context);
    let inner = out.into_inner();

    if let Some(DataValue::Audio(buf)) = inner.first() {
        assert_valid_audio(buf.as_raw(), "Resonator");
    } else {
        panic!("Resonator: expected Audio output, got {:?}", inner.first());
    }
    pool.return_data_value_vec(inner);
}

// Waveguide (needs audio excitation input).

#[test]
fn test_engine_output_waveguide() {
    let mut node = tonband::modules::WaveguideNode::default();
    let mut pool = AudioBufferPool::new();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let context = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

    // Waveguide: excite with noise burst, then check output.
    let excitation_samples = FRAMES * CHANNELS;
    let mut excitation = vec![0.0f32; excitation_samples];
    let mut rng_state = 987_654_321u32;
    for x in &mut excitation {
        rng_state = rng_state
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        *x = (rng_state as f32 / u32::MAX as f32) * 2.0 - 1.0;
    }

    let mut inputs = DataBatch::with_capacity_and_pool(9, &mut pool);
    let audio_buf = tonband::graph::AudioBuffer::from_pooled(
        tonband::buffer_pool::PooledBuffer::new(excitation),
        CHANNELS,
    );
    inputs.push_with_pool(DataValue::Audio(audio_buf), &mut pool); // in
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs.push_with_pool(DataValue::Midi(midi_buf), &mut pool); // midi
    inputs.push_with_pool(DataValue::Control(440.0), &mut pool); // freq
    inputs.push_with_pool(DataValue::Control(0.5), &mut pool); // damping
    inputs.push_with_pool(DataValue::Control(0.99), &mut pool); // feedback
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // stiffness
    inputs.push_with_pool(DataValue::Control(0.2), &mut pool); // pick_pos
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // tension
    inputs.push_with_pool(DataValue::Control(1.0), &mut pool); // mix

    let out = node.process_buffer(inputs, FRAMES, &mut pool, &context);
    let inner = out.into_inner();

    if let Some(DataValue::Audio(buf)) = inner.first() {
        assert_valid_audio(buf.as_raw(), "Waveguide");
    } else {
        panic!("Waveguide: expected Audio output, got {:?}", inner.first());
    }
    pool.return_data_value_vec(inner);

    // NoteOff + drain
    let mut off = DataBatch::with_capacity_and_pool(9, &mut pool);
    // Need a silent audio buffer for the required input
    let silent_buf = pool.get_audio_buffer(FRAMES, CHANNELS);
    off.push_with_pool(DataValue::Audio(silent_buf), &mut pool);
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    off.push_with_pool(DataValue::Midi(midi_buf), &mut pool);
    let out = node.process_buffer(off, FRAMES, &mut pool, &context);
    let inner = out.into_inner();
    if let Some(DataValue::Audio(buf)) = inner.first() {
        for &s in buf.as_raw() {
            assert!(
                s.is_finite(),
                "Waveguide: non-finite sample during release: {s}"
            );
        }
    }
    pool.return_data_value_vec(inner);
}

// --- 7. Additive ---

#[cfg(all(feature = "std", feature = "time-stretch"))]
#[test]
fn test_engine_output_additive() {
    let mut node = tonband::modules::AdditiveNode::default();
    run_midi_engine_test(&mut node, "Additive");
}

// --- 8. Wavetable ---

#[test]
fn test_engine_output_wavetable() {
    use tonband::modules::wavetable::WavetableNode;

    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(CHANNELS);

    let mut node = WavetableNode::default();
    node.set_parameter("freq", DataValue::Control(440.0));
    node.set_parameter("morph", DataValue::Control(0.0)); // Sine

    let outputs = harness.process(&mut node, vec![], FRAMES);

    assert!(
        !outputs.is_empty(),
        "Wavetable: expected at least one output"
    );
    assert!(
        !TestHarness::is_silent(&outputs[0]),
        "Wavetable: output should not be silent"
    );
    let data = TestHarness::get_audio_data(&outputs[0]);
    for (i, &s) in data.iter().enumerate() {
        assert!(s.is_finite(), "Wavetable: sample {i} is not finite ({s})");
    }
}

// --- 9. Howler (gate-driven, not MIDI) ---

#[test]
fn test_engine_output_howler() {
    let mut node = tonband::modules::HowlerNode::default();
    let mut pool = AudioBufferPool::new();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let context = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

    // Howler inputs (10): freq, gate, model, attack, decay, color, timbre,
    //   cutoff, resonance, unison
    let mut inputs = DataBatch::with_capacity_and_pool(10, &mut pool);
    inputs.push_with_pool(DataValue::Control(440.0), &mut pool); // freq
    inputs.push_with_pool(DataValue::Control(1.0), &mut pool); // gate ON
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // model (saw)
    inputs.push_with_pool(DataValue::Control(0.001), &mut pool); // attack
    inputs.push_with_pool(DataValue::Control(0.1), &mut pool); // decay
    inputs.push_with_pool(DataValue::Control(0.5), &mut pool); // color
    inputs.push_with_pool(DataValue::Control(0.5), &mut pool); // timbre
    inputs.push_with_pool(DataValue::Control(5000.0), &mut pool); // cutoff
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // resonance
    inputs.push_with_pool(DataValue::Control(1.0), &mut pool); // unison

    let out = node.process_buffer(inputs, FRAMES, &mut pool, &context);
    let inner = out.into_inner();

    if let Some(DataValue::Audio(buf)) = inner.first() {
        assert_valid_audio(buf.as_raw(), "Howler");
    } else {
        panic!("Howler: expected Audio output, got {:?}", inner.first());
    }
    pool.return_data_value_vec(inner);

    // Gate OFF + drain release
    for _ in 0..RELEASE_BLOCKS {
        let mut inputs = DataBatch::with_capacity_and_pool(10, &mut pool);
        inputs.push_with_pool(DataValue::Control(440.0), &mut pool);
        inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // gate OFF
        for _ in 2..10 {
            inputs.push_with_pool(DataValue::Control(0.0), &mut pool);
        }
        let out = node.process_buffer(inputs, FRAMES, &mut pool, &context);
        let inner = out.into_inner();
        if let Some(DataValue::Audio(buf)) = inner.first() {
            for &s in buf.as_raw() {
                assert!(
                    s.is_finite(),
                    "Howler: non-finite sample during release: {s}"
                );
            }
        }
        pool.return_data_value_vec(inner);
    }
}

// --- 10. DrumMachine (MIDI-driven with fundsp-drums) ---

#[cfg(feature = "fundsp-drums")]
#[test]
fn test_engine_output_drum_machine() {
    use tonband::modules::drum_machine::DrumMachineNode;

    // DrumMachine maps specific notes to pads.  NOTE_KICK = 36 triggers a
    // kick drum voice; the generic helper sends note 60 which is unmapped.
    const NOTE_KICK: u8 = 36;

    let mut node = DrumMachineNode::new();
    let mut pool = AudioBufferPool::new();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let context = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

    // --- NoteOn (Kick) ---
    let mut midi_on = DataBatch::with_capacity_and_pool(1, &mut pool);
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_KICK,
            velocity: 1.0,
        },
    });
    midi_on.push_with_pool(DataValue::Midi(midi_buf), &mut pool);
    let out = node.process_buffer(midi_on, FRAMES, &mut pool, &context);
    let inner = out.into_inner();

    // The first output is the master mix; validate it.
    if let Some(DataValue::Audio(buf)) = inner.first() {
        assert_valid_audio(buf.as_raw(), "DrumMachine");
    } else {
        panic!(
            "DrumMachine: expected Audio output, got {:?}",
            inner.first()
        );
    }
    pool.return_data_value_vec(inner);

    // Drain a few more blocks to verify no NaN/Inf during decay.
    for _ in 0..RELEASE_BLOCKS {
        let empty = DataBatch::with_capacity_and_pool(1, &mut pool);
        let out = node.process_buffer(empty, FRAMES, &mut pool, &context);
        let inner = out.into_inner();
        if let Some(DataValue::Audio(buf)) = inner.first() {
            for &s in buf.as_raw() {
                assert!(
                    s.is_finite(),
                    "DrumMachine: non-finite sample during decay: {s}"
                );
            }
        }
        pool.return_data_value_vec(inner);
    }
}

// --- 11. Random (self-oscillating CV generator, PerlinNoise mode) ---

#[test]
fn test_engine_output_random() {
    let mut node = tonband::modules::RandomNode::default();
    let mut pool = AudioBufferPool::new();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let context = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

    // Use Perlin mode (mode=2.0) which self-oscillates without trigger input
    node.mode = 2.0;
    node.rate = 10.0; // 10 Hz modulation

    // Random inputs: in_signal, trig, prob, rate
    let mut inputs = DataBatch::with_capacity_and_pool(4, &mut pool);
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // in_signal
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // trig
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // prob
    inputs.push_with_pool(DataValue::Control(10.0), &mut pool); // rate

    let out = node.process_buffer(inputs, FRAMES, &mut pool, &context);
    let inner = out.into_inner();

    if let Some(DataValue::Audio(buf)) = inner.first() {
        assert_valid_audio(buf.as_raw(), "Random");
    } else {
        panic!("Random: expected Audio output, got {:?}", inner.first());
    }
    pool.return_data_value_vec(inner);
}

// --- 12. Sampler (MIDI-driven, needs sample loaded) ---

#[cfg(feature = "super-nodes")]
#[test]
fn test_engine_output_sampler() {
    use tonband::graph::GraphMessage;

    let mut node = tonband::modules::SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let context = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

    // Load a short sine sample
    let sample_len = 4096;
    let mut sample_data = vec![0.0f32; sample_len];
    for (i, x) in sample_data.iter_mut().enumerate() {
        *x = libm::sinf(i as f32 * 440.0 * 2.0 * core::f32::consts::PI / SAMPLE_RATE);
    }

    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(SAMPLE_RATE),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // Sampler inputs: midi, pitch, cutoff, res, record_in, volume, speed
    let mut inputs = DataBatch::with_capacity_and_pool(7, &mut pool);
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs.push_with_pool(DataValue::Midi(midi_buf), &mut pool); // midi
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // pitch
    inputs.push_with_pool(DataValue::Control(1.0), &mut pool); // cutoff
    inputs.push_with_pool(DataValue::Control(0.0), &mut pool); // res
    // record_in: no audio input
    // volume, speed come from defaults

    let out = node.process_buffer(inputs, FRAMES, &mut pool, &context);
    let inner = out.into_inner();

    if let Some(DataValue::Audio(buf)) = inner.first() {
        assert_valid_audio(buf.as_raw(), "Sampler");
    } else {
        panic!("Sampler: expected Audio output, got {:?}", inner.first());
    }
    pool.return_data_value_vec(inner);

    // NoteOff
    let mut off = DataBatch::with_capacity_and_pool(7, &mut pool);
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    off.push_with_pool(DataValue::Midi(midi_buf), &mut pool);
    let out = node.process_buffer(off, FRAMES, &mut pool, &context);
    let inner = out.into_inner();
    if let Some(DataValue::Audio(buf)) = inner.first() {
        for &s in buf.as_raw() {
            assert!(
                s.is_finite(),
                "Sampler: non-finite sample during release: {s}"
            );
        }
    }
    pool.return_data_value_vec(inner);
}

// --- 13. ChopSampler (SamplerNode with slices) ---

#[cfg(feature = "super-nodes")]
#[test]
fn test_engine_output_chop_sampler() {
    use tonband::graph::GraphMessage;

    let mut node = tonband::modules::SamplerNode::new(8);
    let mut pool = AudioBufferPool::new();
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let context = ProcessContext::new(SAMPLE_RATE, CHANNELS, 0);

    // Load a longer sample with distinct regions
    let total_samples = (SAMPLE_RATE * 0.5) as usize;
    let mut sample_data = vec![0.0f32; total_samples];
    for (i, x) in sample_data.iter_mut().enumerate() {
        let freq = if i < total_samples / 2 { 440.0 } else { 880.0 };
        *x = libm::sinf(i as f32 * freq * 2.0 * core::f32::consts::PI / SAMPLE_RATE);
    }

    node.handle_message(GraphMessage::LoadSample {
        layer: 0,
        note: 60,
        data: sample_data.into(),
        sample_rate: Some(SAMPLE_RATE),
        channels: Some(1),
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    // Define 4 slices
    let slice_count = 4;
    let slices: Vec<(f32, f32)> = (0..slice_count)
        .map(|i| {
            let start = i as f32 / slice_count as f32;
            let end = (i + 1) as f32 / slice_count as f32;
            (start, end)
        })
        .collect();
    node.handle_message(GraphMessage::SetSlices { slices });

    // Trigger playback
    let mut inputs = DataBatch::with_capacity_and_pool(7, &mut pool);
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    inputs.push_with_pool(DataValue::Midi(midi_buf), &mut pool);

    let out = node.process_buffer(inputs, FRAMES, &mut pool, &context);
    let inner = out.into_inner();

    if let Some(DataValue::Audio(buf)) = inner.first() {
        assert_valid_audio(buf.as_raw(), "ChopSampler");
    } else {
        panic!(
            "ChopSampler: expected Audio output, got {:?}",
            inner.first()
        );
    }
    pool.return_data_value_vec(inner);

    // NoteOff
    let mut off = DataBatch::with_capacity_and_pool(7, &mut pool);
    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });
    off.push_with_pool(DataValue::Midi(midi_buf), &mut pool);
    let out = node.process_buffer(off, FRAMES, &mut pool, &context);
    let inner = out.into_inner();
    if let Some(DataValue::Audio(buf)) = inner.first() {
        for &s in buf.as_raw() {
            assert!(
                s.is_finite(),
                "ChopSampler: non-finite sample during release: {s}"
            );
        }
    }
    pool.return_data_value_vec(inner);
}

extern crate alloc;
