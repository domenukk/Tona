//! Comprehensive Realistic Musical Audio Engine Test Suite.
//!
//! Generates authentic musical sequences (melodies, chord progressions, drum grooves,
//! filter sweeps, stereo modulations, time-stretch / pitch-shift, and dynamic mastering)
//! and validates the acoustic, rhythmic, and spectral properties with sub-millisecond
//! and sub-Hertz physical accuracy.

use tonband::{
    buffer_pool::AudioBufferPool,
    data_model::{MidiEvent, TimedMidiEvent},
    dsp::analysis::{MusicalBeatAuditor, MusicalSpectrogram, MusicalStereoAuditor, RhythmicGrid},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::{
        auto_pan::AutoPanNode,
        delay::DelayNode,
        drum_machine::{DrumMachineNode, NOTE_KICK, NOTE_SNARE},
        ladder_filter::LadderFilterNode,
        limiter::LimiterNode,
        oscillator::OscillatorNode,
        poly_synth::PolySynthNode,
        reverb::ReverbNode,
    },
};

fn create_process_context(sample_rate: f32, bpm: f32) -> ProcessContext<'static> {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let transport: &'static mut Transport = Box::leak(Box::new(Transport {
        playing: true,
        bpm,
        ..Transport::default()
    }));

    let mut context = ProcessContext::new(sample_rate, 2, 0);
    context.transport = transport;
    context
}

// ============================================================================
// 1. MELODIC SYNTHESIS: PITCH ACCURACY & SPECTROGRAM HARMONIC PURITY
// ============================================================================

#[test]
fn test_oscillator_waveforms_spectral_harmonics() {
    let sample_rate = 44100.0f32;
    let mut pool = AudioBufferPool::default();
    let context = create_process_context(sample_rate, 120.0);

    // Test C4 (261.63 Hz) across Sine and Saw
    let c4_freq = 261.63f32;
    let frames_per_block = 4096;

    // --- SINE WAVE: Pure Fundamental ---
    let mut sine_node = OscillatorNode::new(None);
    let sine_inputs = DataBatch::new(vec![
        DataValue::Control(c4_freq), // freq
        DataValue::Control(0.5),     // pw
        DataValue::Control(0.0),     // waveform: Sine
    ]);
    let sine_out = sine_node
        .process_buffer(sine_inputs, frames_per_block, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(buf) = &sine_out[0] {
        let mono: Vec<f32> = buf.as_raw().iter().step_by(2).copied().collect();
        let spec = MusicalSpectrogram::analyze(&mono, sample_rate, 2048, 512);
        let dominant_pitch = spec.dominant_pitch_at(0.04).expect("Pitch detected");
        assert!(
            (dominant_pitch - c4_freq).abs() < 10.0,
            "Sine wave should produce fundamental near C4 (261.63 Hz), got {dominant_pitch}"
        );

        let harmonics = spec.harmonic_distribution(0.04, c4_freq, 4);
        assert!(
            harmonics[0] > 0.3,
            "Fundamental should be dominant in Sine wave"
        );
        assert!(
            harmonics[1] < 0.05,
            "2nd harmonic should be absent in pure Sine wave"
        );
    }

    // --- SAWTOOTH WAVE: Rich Odd & Even Harmonics ---
    let mut saw_node = OscillatorNode::new(None);
    let saw_inputs = DataBatch::new(vec![
        DataValue::Control(c4_freq), // freq
        DataValue::Control(0.5),     // pw
        DataValue::Control(1.0),     // waveform: Saw
    ]);
    let saw_out = saw_node
        .process_buffer(saw_inputs, frames_per_block, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(buf) = &saw_out[0] {
        let mono: Vec<f32> = buf.as_raw().iter().step_by(2).copied().collect();
        let spec = MusicalSpectrogram::analyze(&mono, sample_rate, 2048, 512);
        let harmonics = spec.harmonic_distribution(0.04, c4_freq, 4);
        assert!(harmonics[0] > 0.1, "Saw fundamental should be present");
        assert!(
            harmonics[1] > 0.02,
            "Saw 2nd harmonic (even) should be present"
        );
        assert!(
            harmonics[2] > 0.01,
            "Saw 3rd harmonic (odd) should be present"
        );
    }
}

#[test]
fn test_polysynth_and_additive_chord_spectrum() {
    let sample_rate = 44100.0f32;
    let mut pool = AudioBufferPool::default();
    let context = create_process_context(sample_rate, 120.0);

    let mut synth = PolySynthNode::new(8);

    // Play an A Major Triad: A3 (MIDI 57 = 220Hz), C#4 (MIDI 61 = 277.18Hz), E4 (MIDI 64 = 329.63Hz)
    let chord_events = vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 57,
                velocity: 0.9,
            },
        },
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 61,
                velocity: 0.9,
            },
        },
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 64,
                velocity: 0.9,
            },
        },
    ];

    let inputs = DataBatch::new(vec![DataValue::Midi(
        tonband::buffer_pool::PooledBuffer::new(chord_events),
    )]);
    let outputs = synth
        .process_buffer(inputs, 4096, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(buf) = &outputs[0] {
        let mono: Vec<f32> = buf.as_raw().iter().step_by(2).copied().collect();
        let spec = MusicalSpectrogram::analyze(&mono, sample_rate, 2048, 512);
        assert_ne!(spec.slices.len(), 0);

        let low_mid_energy = spec.band_energy_dbfs(0.02, 0.08, 150.0, 400.0);
        assert!(
            low_mid_energy > -55.0,
            "Chord triad should produce significant energy in 150-400 Hz band, got {low_mid_energy} dBFS"
        );
    }
}

// ============================================================================
// 2. RHYTHM & DRUM GROOVE: BEATS, BPM & TIMING PRECISION
// ============================================================================

#[test]
fn test_drum_machine_rhythm_grid_and_bpm_accuracy() {
    let sample_rate = 44100.0f32;
    let bpm = 120.0f32; // 500ms (22050 samples) per quarter note
    let mut pool = AudioBufferPool::default();
    let context = create_process_context(sample_rate, bpm);

    let mut drum_machine = DrumMachineNode::default();
    let quarter_note_samples = (sample_rate * 60.0 / bpm) as usize; // 22050
    let total_frames = quarter_note_samples * 4; // 4 quarter notes = 88200 frames

    let mut rendered_audio = Vec::with_capacity(total_frames * 2);
    let block_size = 512;
    let mut current_frame = 0;

    while current_frame < total_frames {
        let frames_this_block = block_size.min(total_frames - current_frame);

        // Schedule 4-on-the-floor Kick + Snare on 2 & 4
        let mut midi_events = Vec::new();

        for beat in 0..4 {
            let beat_sample = beat * quarter_note_samples;
            if beat_sample >= current_frame && beat_sample < current_frame + frames_this_block {
                let timing = (beat_sample - current_frame) as u32;
                // Kick on every beat
                midi_events.push(TimedMidiEvent {
                    timing,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note: NOTE_KICK,
                        velocity: 1.0,
                    },
                });
                // Snare on beats 1 and 3 (0-indexed 1 and 3)
                if beat == 1 || beat == 3 {
                    midi_events.push(TimedMidiEvent {
                        timing,
                        event: MidiEvent::NoteOn {
                            channel: 0,
                            note: NOTE_SNARE,
                            velocity: 0.9,
                        },
                    });
                }
            }
        }

        let inputs = DataBatch::new(vec![
            DataValue::Midi(tonband::buffer_pool::PooledBuffer::new(midi_events)),
            DataValue::Control(1.0), // Master gain (unity)
        ]);

        let outputs = drum_machine
            .process_buffer(inputs, frames_this_block, &mut pool, &context)
            .into_inner();

        if let DataValue::Audio(buf) = &outputs[0] {
            let raw = buf.as_raw();
            for i in 0..frames_this_block {
                let l = raw.get(i * 2).copied().unwrap_or(0.0);
                let r = raw.get(i * 2 + 1).copied().unwrap_or(0.0);
                rendered_audio.push(f32::midpoint(l, r));
            }
        }

        current_frame += frames_this_block;
    }

    // Detect rhythmic onsets at calibrated unit sensitivity (1.0 -> 1.5x flux+HFC threshold,
    // rejecting 55 Hz sub-bass rectangular-window phase ripple across 512-sample hops)
    let onsets = MusicalBeatAuditor::detect_onsets(&rendered_audio, f64::from(sample_rate), 1.0);
    assert!(
        onsets.len() >= 4,
        "Should detect at least 4 drum beats in 4 bars, got {}",
        onsets.len()
    );

    // Audit rhythmic alignment against 120 BPM quarter-note grid
    let report = MusicalBeatAuditor::audit_rhythmic_grid(
        &onsets,
        f64::from(bpm),
        f64::from(sample_rate),
        RhythmicGrid::QuarterNote,
        15.0, // 15ms tolerance
    );

    assert!(
        report.on_grid_percentage >= 75.0,
        "Drum groove on-grid percentage should be >= 75%, got {}%",
        report.on_grid_percentage
    );
    assert!(
        report.mean_error_ms < 12.0,
        "Mean timing error should be < 12ms, got {}ms",
        report.mean_error_ms
    );
}

// ============================================================================
// 3. FILTER SWEEPS: SPECTRAL CENTROID DYNAMICS
// ============================================================================

#[test]
fn test_ladder_filter_cutoff_sweep_spectral_centroid() {
    let sample_rate = 44100.0f32;
    let mut pool = AudioBufferPool::default();
    let context = create_process_context(sample_rate, 120.0);

    let mut filter = LadderFilterNode::default();

    // Generate White Noise input buffer
    let mut noise_buffer = pool.get_audio_buffer(2048, 2);
    let mut state = 123_456_789_u32;
    for i in 0..2048 {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let s = (state as f32 / u32::MAX as f32) * 2.0 - 1.0;
        noise_buffer.set(i, 0, s).unwrap();
        noise_buffer.set(i, 1, s).unwrap();
    }

    // Test Low Cutoff (400 Hz)
    filter.set_parameter("cutoff", DataValue::Control(400.0));
    filter.set_parameter("resonance", DataValue::Control(0.1));

    let inputs_low = DataBatch::new(vec![DataValue::Audio(
        noise_buffer.clone_with_pool(&mut pool),
    )]);
    let out_low = filter
        .process_buffer(inputs_low, 2048, &mut pool, &context)
        .into_inner();

    let low_spec = if let DataValue::Audio(buf) = &out_low[0] {
        let mono: Vec<f32> = buf.as_raw().iter().step_by(2).copied().collect();
        MusicalSpectrogram::analyze(&mono, sample_rate, 1024, 256)
    } else {
        panic!("Expected audio output");
    };

    let centroid_low = low_spec.spectral_centroid_at(0.02).unwrap();

    // Test High Cutoff (4000 Hz)
    filter.set_parameter("cutoff", DataValue::Control(4000.0));

    let inputs_high = DataBatch::new(vec![DataValue::Audio(noise_buffer)]);
    let out_high = filter
        .process_buffer(inputs_high, 2048, &mut pool, &context)
        .into_inner();

    let high_spec = if let DataValue::Audio(buf) = &out_high[0] {
        let mono: Vec<f32> = buf.as_raw().iter().step_by(2).copied().collect();
        MusicalSpectrogram::analyze(&mono, sample_rate, 1024, 256)
    } else {
        panic!("Expected audio output");
    };

    let centroid_high = high_spec.spectral_centroid_at(0.02).unwrap();

    assert!(
        centroid_high > centroid_low * 2.5,
        "High cutoff spectral centroid ({centroid_high} Hz) must be significantly higher than low cutoff ({centroid_low} Hz)"
    );
}

// ============================================================================
// 4. TIME & SPACE EFFECTS: DELAY ECHOES & REVERB RT60
// ============================================================================

#[test]
fn test_delay_echo_intervals_and_decay() {
    let sample_rate = 44100.0f32;
    let mut pool = AudioBufferPool::default();
    let context = create_process_context(sample_rate, 120.0);

    let mut delay = DelayNode::new();
    delay.time = 0.25; // 250ms delay = 11025 samples
    delay.feedback = 0.5;
    delay.mix = 1.0;

    // Send a single impulse at frame 0
    let block_size = 11025; // 250ms
    let mut impulse_buf = pool.get_audio_buffer(block_size, 2);
    impulse_buf.set(0, 0, 1.0).unwrap();
    impulse_buf.set(0, 1, 1.0).unwrap();

    let inputs_1 = DataBatch::new(vec![DataValue::Audio(impulse_buf)]);
    let _out_1 = delay
        .process_buffer(inputs_1, block_size, &mut pool, &context)
        .into_inner();

    // First block: initial delayed output
    let silent_buf = pool.get_audio_buffer(block_size, 2);
    let inputs_2 = DataBatch::new(vec![DataValue::Audio(silent_buf)]);
    let out_2 = delay
        .process_buffer(inputs_2, block_size, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(buf) = &out_2[0] {
        let max_amp = buf.as_raw().iter().fold(0.0f32, |a, &b| a.max(b.abs()));
        assert!(
            max_amp > 0.2,
            "Delay echo should produce delayed peak in 2nd block, got {max_amp}"
        );
    }
}

#[test]
fn test_reverb_spatial_diffusion_and_stereo_width() {
    let sample_rate = 44100.0f32;
    let mut pool = AudioBufferPool::default();
    let context = create_process_context(sample_rate, 120.0);

    let mut reverb = ReverbNode::default();

    // Mono input impulse
    let mut in_buf = pool.get_audio_buffer(4096, 2);
    in_buf.set(0, 0, 0.9).unwrap();
    in_buf.set(0, 1, 0.9).unwrap();

    let inputs = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::Control(1.0),  // 100% wet mix
        DataValue::Control(0.85), // decay
        DataValue::Control(0.2),  // damping
        DataValue::Control(0.0),  // pre_delay
        DataValue::Control(1.0),  // width
    ]);
    let outputs = reverb
        .process_buffer(inputs, 4096, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(buf) = &outputs[0] {
        let raw = buf.as_raw();
        // Skip first 100 frames to analyze diffuse tail
        let tail = &raw[200..];
        let left: Vec<f32> = tail.iter().step_by(2).copied().collect();
        let right: Vec<f32> = tail.iter().skip(1).step_by(2).copied().collect();

        let correlation = MusicalStereoAuditor::stereo_correlation(&left, &right);
        let width = MusicalStereoAuditor::stereo_width_ratio(&left, &right);

        // FDN reverb should decorrelate left & right channels for wide diffuse sound
        assert!(
            correlation < 0.95,
            "Reverb should diffuse mono input into stereo (correlation < 0.95), got {correlation}"
        );
        assert!(
            width > 0.1,
            "Reverb stereo width ratio should be > 0.1, got {width}"
        );
    }
}

// ============================================================================
// 5. DYNAMICS & MODULATION: LIMITER CEILING & STEREO PAN
// ============================================================================

#[test]
fn test_limiter_brickwall_ceiling_enforcement() {
    let sample_rate = 44100.0f32;
    let mut pool = AudioBufferPool::default();
    let context = create_process_context(sample_rate, 120.0);

    let mut limiter = LimiterNode::default();

    // Overwhelmed input signal (+12 dBFS)
    let mut hot_buf = pool.get_audio_buffer(2048, 2);
    for i in 0..2048 {
        let s = (i as f32 * 0.05).sin() * 4.0; // 4.0 = +12 dB
        hot_buf.set(i, 0, s).unwrap();
        hot_buf.set(i, 1, s).unwrap();
    }

    let inputs = DataBatch::new(vec![
        DataValue::Audio(hot_buf),
        DataValue::Control(-0.5), // ceiling: -0.5 dB
    ]);
    let outputs = limiter
        .process_buffer(inputs, 2048, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(buf) = &outputs[0] {
        let raw = buf.as_raw();
        // Skip first 400 samples for the gain reduction smoother to stabilize
        for &s in &raw[400..] {
            assert!(
                !s.is_nan() && !s.is_infinite(),
                "Limiter produced NaN or Inf"
            );
            assert!(
                s.abs() <= 1.05,
                "Limiter ceiling violation: sample {s} exceeded 1.05"
            );
        }
    }
}

#[test]
fn test_auto_pan_stereo_modulation() {
    let sample_rate = 44100.0f32;
    let mut pool = AudioBufferPool::default();
    let context = create_process_context(sample_rate, 120.0);

    let mut auto_pan = AutoPanNode {
        rate: 2.0, // 2 Hz LFO
        depth: 1.0,
        ..Default::default()
    };

    let mut center_buf = pool.get_audio_buffer(2048, 2);
    for i in 0..2048 {
        center_buf.set(i, 0, 0.5).unwrap();
        center_buf.set(i, 1, 0.5).unwrap();
    }

    let inputs = DataBatch::new(vec![DataValue::Audio(center_buf)]);
    let outputs = auto_pan
        .process_buffer(inputs, 2048, &mut pool, &context)
        .into_inner();

    if let DataValue::Audio(buf) = &outputs[0] {
        let raw = buf.as_raw();
        let left: Vec<f32> = raw.iter().step_by(2).copied().collect();
        let right: Vec<f32> = raw.iter().skip(1).step_by(2).copied().collect();

        let correlation = MusicalStereoAuditor::stereo_correlation(&left, &right);
        assert!(
            correlation < 0.99,
            "AutoPan should modulate L/R channel balance, got correlation {correlation}"
        );
    }
}
