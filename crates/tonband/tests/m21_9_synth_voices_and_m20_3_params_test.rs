//! Integration and regression verification suite for:
//! - `M20.3`: `PolySynthNode::extra_parameters_impl` filter envelope, velocity matrix, unison, detune, `osc_mix`, voices, glide
//! - `M21.9`: Click-Free, Band-Limited Synth Voices (`F1.1`–`F1.10`)

use std::sync::Arc;

use tonband::{
    buffer_pool::PooledBuffer,
    data_model::Waveform,
    dsp::oscillator::LiteOscillator,
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        fm::FmSynthNode,
        poly_synth::{PolySynthNode, PolySynthPatch, PolyVoice, Voice},
        synth::SynthNode,
        wavetable::WavetableNode,
    },
};

const SAMPLE_RATE: f32 = 44_100.0;

fn goertzel_power(signal: &[f32], freq_hz: f32, sample_rate: f32) -> f64 {
    let omega = 2.0 * core::f64::consts::PI * f64::from(freq_hz) / f64::from(sample_rate);
    let coeff = 2.0 * omega.cos();
    let (mut s_prev, mut s_prev2) = (0.0_f64, 0.0_f64);
    let len_f = signal.len() as f64;
    for (i, &x) in signal.iter().enumerate() {
        let hann = 0.5 - 0.5 * (2.0 * core::f64::consts::PI * (i as f64) / len_f).cos();
        let s = f64::from(x) * hann + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    s_prev * s_prev + s_prev2 * s_prev2 - coeff * s_prev * s_prev2
}

fn max_second_diff(samples: &[f32]) -> f32 {
    samples
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max)
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[test]
fn test_m20_3_polysynth_extra_parameters_and_round_trip() {
    let mut node = PolySynthNode::new(16);
    let extra = node.extra_parameters_impl();
    let extra_names: Vec<&str> = extra.iter().map(|p| p.name.as_str()).collect();

    for required in [
        "filter_type",
        "filter_env_amount",
        "filter_attack",
        "filter_decay",
        "filter_sustain",
        "filter_release",
        "filter_keytrack",
        "vel_to_amp",
        "vel_to_cutoff",
        "vel_to_filter_env",
        "vel_to_attack",
        "vel_curve",
        "unison",
        "detune",
        "osc_mix",
        "voices",
        "glide",
        "tremolo_rate",
        "tremolo_depth",
    ] {
        assert!(
            extra_names.contains(&required),
            "PolySynthNode::extra_parameters_impl missing required parameter '{required}'; got {extra_names:?}"
        );
    }

    let all_params = GraphNode::parameters(&node);
    for (name, val) in [
        ("filter_env_amount", 36.0_f32),
        ("filter_attack", 0.025),
        ("filter_decay", 0.18),
        ("filter_sustain", 0.45),
        ("filter_release", 0.32),
        ("filter_keytrack", 0.75),
        ("vel_to_cutoff", 18.0),
        ("vel_to_filter_env", 0.6),
        ("unison", 0.55),
        ("detune", 0.15),
        ("osc_mix", 0.4),
        ("voices", 8.0),
        ("glide", 0.22),
        ("tremolo_rate", 6.5),
        ("tremolo_depth", 0.7),
    ] {
        assert!(
            all_params.iter().any(|p| p.name == name),
            "GraphNode::parameters(&node) must expose '{name}'"
        );
        node.set_parameter_impl(name, DataValue::Control(val));
        let got = node
            .get_parameter_impl(name)
            .and_then(|dv| dv.as_control())
            .expect("get_parameter_impl must return Some(Control)");
        assert!(
            (got - val).abs() < 1e-5,
            "Round-trip mismatch for '{name}': expected {val}, got {got}"
        );
    }
}

#[test]
fn test_f1_1_fm_voice_steal_is_click_free() {
    let mut node = FmSynthNode::new(2);
    node.activate_impl(f64::from(SAMPLE_RATE), 256);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

    // Trigger 2 held notes to fill both voices.
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 64,
            velocity: 1.0,
        },
    });

    let mut left_samples = Vec::with_capacity(256 * 12);
    for block in 0..10 {
        if block == 8 {
            // Steal at timing 35 of block 8 (where note 60 is near peak amplitude, far from zero-crossing).
            node.handle_midi_event_impl(TimedMidiEvent {
                timing: 35,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 67,
                    velocity: 1.0,
                },
            });
        }
        let mut vals: Vec<DataValue> = (0..35).map(|_| DataValue::None).collect();
        vals[33] = DataValue::Control(0.0); // fm_depth = 0.0 (pure carrier sine)
        let batch = DataBatch::new(vals);
        let out = node.process_buffer(batch, 256, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio output from FmSynthNode");
        };
        for frame in buf.as_raw().as_chunks::<2>().0 {
            left_samples.push(frame[0]);
        }
        out.return_to_pool(&mut pool);
    }

    let steal_sample = 8 * 256 + 35;
    let steady_window = &left_samples[4 * 256..8 * 256];
    let steal_window = &left_samples[steal_sample - 32..steal_sample + 32];

    let steady_d2 = max_second_diff(steady_window);
    let steal_d2 = max_second_diff(steal_window);
    assert!(
        steady_d2 > 1e-4,
        "FM steady state must be audible, got steady_d2={steady_d2}"
    );
    assert!(
        steal_d2 < steady_d2 * 3.0,
        "F1.1: FM voice steal caused a second-difference click spike: steal_d2={steal_d2} >= 3x steady_d2={steady_d2}"
    );
}

#[test]
fn test_f1_2_polysynth_stolen_voice_filter_dahdsr_and_cutoff_continuity() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PolySynthNode::new(1);
    node.activate_impl(f64::from(SAMPLE_RATE), 256);
    node.state.voice_mode = 0.0; // Poly steal mode with max_voices=1
    node.cutoff = 600.0;
    node.state.cutoff = 600.0;
    node.resonance = 0.5;
    node.state.resonance = 0.5;
    node.sustain = 0.8;
    node.state.sustain = 0.8;
    node.set_parameter_impl("filter_env_amount", DataValue::Control(24.0));
    node.set_parameter_impl("filter_attack", DataValue::Control(0.02));
    node.set_parameter_impl("filter_decay", DataValue::Control(0.05));
    node.set_parameter_impl("filter_sustain", DataValue::Control(0.8));
    node.set_parameter_impl("filter_release", DataValue::Control(0.2));

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

    // Trigger Note A (MIDI 60) and hold until sustain (0.8).
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    });

    let mut left_samples = Vec::with_capacity(256 * 20);
    for _ in 0..16 {
        let mut inputs = node.create_input_batch(&mut pool);
        inputs.0 = PooledBuffer::new(vec![
            DataValue::Midi(PooledBuffer::new(vec![])),
            DataValue::Control(1.0),
            DataValue::Control(600.0),
            DataValue::Control(0.5),
            DataValue::Control(0.005),
            DataValue::Control(0.1),
            DataValue::Control(0.8),
            DataValue::Control(0.25),
            DataValue::Control(0.0),
        ]);
        let out = node.process_buffer(inputs, 256, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio");
        };
        for frame in buf.as_raw().as_chunks::<2>().0 {
            left_samples.push(frame[0]);
        }
        out.return_to_pool(&mut pool);
    }

    let fc_before_steal = match &node.voices[0] {
        Some(PolyVoice::Oscillator(osc)) => {
            assert!(
                osc.filter_envelope.current_level > 0.75,
                "Filter envelope must be near 0.8 sustain before steal, got {}",
                osc.filter_envelope.current_level
            );
            osc.current_effective_cutoff(0.1)
        }
        _ => panic!("Expected active OscillatorVoice"),
    };

    // Steal with Note B (MIDI 67) at sample 0 of block 16, and advance 1 sample to check fc continuity.
    let steal_event = TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 67,
            velocity: 1.0,
        },
    };
    let mut inputs = node.create_input_batch(&mut pool);
    inputs.0 = PooledBuffer::new(vec![
        DataValue::Midi(PooledBuffer::new(vec![steal_event])),
        DataValue::Control(1.0),
        DataValue::Control(600.0),
        DataValue::Control(0.5),
        DataValue::Control(0.005),
        DataValue::Control(0.1),
        DataValue::Control(0.8),
        DataValue::Control(0.25),
        DataValue::Control(0.0),
    ]);
    let out = node.process_buffer(inputs, 1, &mut pool, &ctx);
    let Some(DataValue::Audio(buf)) = out.get(0) else {
        panic!("Expected audio");
    };
    left_samples.push(buf.as_raw()[0]);
    out.return_to_pool(&mut pool);

    let fc_after_steal_sample1 = match &node.voices[0] {
        Some(PolyVoice::Oscillator(osc)) => {
            assert!(
                osc.filter_envelope.current_level >= 0.78,
                "F1.2: Stolen voice filter_envelope dropped from 0.8 to {} on first sample!",
                osc.filter_envelope.current_level
            );
            osc.current_effective_cutoff(0.0)
        }
        _ => panic!("Expected active OscillatorVoice"),
    };

    let semitone_jump = 12.0 * (fc_after_steal_sample1 / fc_before_steal).log2().abs();
    assert!(
        semitone_jump <= 1.0,
        "F1.2: Effective cutoff jumped by {semitone_jump:.2} semitones across steal sample ({fc_before_steal:.1} Hz -> {fc_after_steal_sample1:.1} Hz)"
    );

    // Render remaining 255 samples of the block and check second difference.
    let mut inputs2 = node.create_input_batch(&mut pool);
    inputs2.0 = PooledBuffer::new(vec![
        DataValue::Midi(PooledBuffer::new(vec![])),
        DataValue::Control(1.0),
        DataValue::Control(600.0),
        DataValue::Control(0.5),
        DataValue::Control(0.005),
        DataValue::Control(0.1),
        DataValue::Control(0.8),
        DataValue::Control(0.25),
        DataValue::Control(0.0),
    ]);
    let out2 = node.process_buffer(inputs2, 255, &mut pool, &ctx);
    let Some(DataValue::Audio(buf2)) = out2.get(0) else {
        panic!("Expected audio");
    };
    for frame in buf2.as_raw().as_chunks::<2>().0 {
        left_samples.push(frame[0]);
    }
    out2.return_to_pool(&mut pool);
    tonband::buffer_pool::set_allow_pool_expansion(false);

    let steal_idx = 16 * 256;
    let steady_d2 = max_second_diff(&left_samples[12 * 256..16 * 256]);
    let steal_d2 = max_second_diff(&left_samples[steal_idx - 32..steal_idx + 32]);
    assert!(
        steal_d2 <= steady_d2 * 3.0,
        "F1.2: PolySynth voice steal caused second-difference spike: steal_d2={steal_d2} > 3x steady_d2={steady_d2}"
    );
}

#[test]
fn test_f1_3_polysynth_per_sample_cutoff_lfo_and_mod_cable_no_zipper() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let block_size = 512;
    let mut node = PolySynthNode::new(4);
    node.activate_impl(f64::from(SAMPLE_RATE), block_size);
    node.cutoff = 1200.0;
    node.state.cutoff = 1200.0;
    node.resonance = 0.6;
    node.lfo_rate = 5.0;
    node.lfo_depth = 1.0;

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);

    let total_blocks = 172; // ~2 seconds at 44.1 kHz
    let mut left_samples = Vec::with_capacity(total_blocks * block_size);

    for b in 0..total_blocks {
        let mut inputs = node.create_input_batch(&mut pool);
        let midi = if b == 0 {
            vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 48,
                    velocity: 1.0,
                },
            }]
        } else {
            vec![]
        };
        inputs.0 = PooledBuffer::new(vec![
            DataValue::Midi(PooledBuffer::new(midi)),
            DataValue::Control(1.0),
            DataValue::Control(1200.0),
            DataValue::Control(0.6),
            DataValue::Control(0.005),
            DataValue::Control(0.2),
            DataValue::Control(1.0),
            DataValue::Control(0.25),
            DataValue::Control(0.0), // Saw
            DataValue::Control(0.0),
            DataValue::Control(5.0), // lfo_rate
            DataValue::Control(1.0), // lfo_depth
        ]);
        let out = node.process_buffer(inputs, block_size, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio");
        };
        for frame in buf.as_raw().as_chunks::<2>().0 {
            left_samples.push(frame[0]);
        }
        out.return_to_pool(&mut pool);
    }
    tonband::buffer_pool::set_allow_pool_expansion(false);

    // Compare max |Δ²x| across 512-sample block boundaries vs block interiors after attack settles.
    let mut max_boundary_d2 = 0.0_f32;
    let mut max_interior_d2 = 0.0_f32;
    for b in 8..total_blocks {
        let boundary = b * block_size;
        let b_d2 = max_second_diff(&left_samples[boundary - 2..boundary + 3]);
        let i_d2 = max_second_diff(&left_samples[boundary + 16..boundary + block_size - 16]);
        max_boundary_d2 = max_boundary_d2.max(b_d2);
        max_interior_d2 = max_interior_d2.max(i_d2);
    }
    assert!(
        max_boundary_d2 <= max_interior_d2 * 1.15,
        "F1.3: Periodic cutoff LFO jumps at 512-sample block boundaries: boundary_d2={max_boundary_d2} vs interior_d2={max_interior_d2}"
    );
}

#[test]
fn test_f1_4_lite_oscillator_narrow_pulse_blep_suppresses_aliasing() {
    const F0_HZ: f32 = 1046.5; // C6
    const PW: f32 = 0.08;
    const FOLDED_HARMONICS: [u32; 5] = [23, 24, 25, 26, 27];
    let total_samples = (2.0 * SAMPLE_RATE) as usize;
    let settle_samples = 4096;
    let phase_inc = F0_HZ / SAMPLE_RATE;

    let mut osc = LiteOscillator::default();
    let samples: Vec<f32> = (0..total_samples)
        .map(|_| {
            let s = osc.process_sample_pw(phase_inc, PW, Waveform::Square);
            assert!(
                (-1.01..=1.01).contains(&s),
                "Narrow pulse BLEP sample out of [-1, 1] bounds: {s}"
            );
            s
        })
        .skip(settle_samples)
        .collect();

    let fundamental = goertzel_power(&samples, F0_HZ, SAMPLE_RATE);
    assert!(fundamental > 0.0);
    for harmonic in FOLDED_HARMONICS {
        let alias_hz = SAMPLE_RATE - (harmonic as f32) * F0_HZ;
        let alias_power = goertzel_power(&samples, alias_hz, SAMPLE_RATE);
        let suppression_db = 10.0 * (fundamental / alias_power.max(1e-30)).log10();
        assert!(
            suppression_db >= 50.0,
            "F1.4: Narrow pulse (pw={PW}) folded harmonic {harmonic} at {alias_hz:.0} Hz is only {suppression_db:.1} dB below fundamental (need >= 50 dB)"
        );
    }
}

#[test]
fn test_f1_5_polysynth_unison_click_free_crossfade_and_equal_power_rms() {
    let mut voice = tonband::modules::poly_synth::OscillatorVoice::new(
        PolySynthPatch::Saw,
        220.0,
        0.85,
        SAMPLE_RATE,
    );
    voice.attack = 0.002;
    voice.sustain = 1.0;
    let ctx = ProcessContext::new(SAMPLE_RATE, 1, 0);

    // Settle for 4096 samples with unison = 0.0
    let mut settle_buf = vec![0.0_f32; 4096];
    voice.process(&mut settle_buf, 0, &ctx, 0);
    let steady_unison_0_rms = rms(&settle_buf[1024..]);
    let steady_d2 = max_second_diff(&settle_buf[1024..]);

    // Ramp unison 0.0 -> 0.6 via smoother target
    voice.unison = 0.6;
    voice.unison_smoother.set_target(0.6);
    let mut ramp_buf = vec![0.0_f32; 4410];
    voice.process(&mut ramp_buf, 4096, &ctx, 0);
    let transition_d2 =
        max_second_diff(&[settle_buf[4094], settle_buf[4095], ramp_buf[0], ramp_buf[1]]);
    let ramp_d2 = max_second_diff(&ramp_buf).max(transition_d2);
    assert!(
        ramp_d2 <= steady_d2 * 2.0,
        "F1.5(a): Unison 0.0 -> 0.6 ramp caused click discontinuity: ramp_d2={ramp_d2} > 2x steady_d2={steady_d2}"
    );

    // Render 2 seconds settled at unison = 0.6
    let mut unison_settled = vec![0.0_f32; 88_200];
    voice.process(&mut unison_settled, 8506, &ctx, 0);
    let steady_unison_06_rms = rms(&unison_settled);
    let rms_diff_db = (20.0 * (steady_unison_06_rms / steady_unison_0_rms).log10()).abs();
    assert!(
        rms_diff_db <= 1.5,
        "F1.5(b): Unison=0.6 RMS ({steady_unison_06_rms:.4}) differs from Unison=0.0 RMS ({steady_unison_0_rms:.4}) by {rms_diff_db:.2} dB (need <= 1.5 dB)"
    );
}

#[test]
fn test_f1_6_wavetable_custom_table_band_limited_and_full_spectral_harmonics() {
    // 1. Build a 2048-point custom table with a 1023-harmonic saw.
    let table_size = 2048;
    let mut custom_saw = vec![0.0_f32; table_size];
    for (i, sample) in custom_saw.iter_mut().enumerate() {
        let p = (i as f64) / (table_size as f64) * core::f64::consts::TAU;
        let mut s = 0.0_f64;
        for h in 1..=1023 {
            s += (p * (h as f64)).sin() / (h as f64);
        }
        *sample = (s * 0.55) as f32;
    }
    let custom_arc = Arc::new(custom_saw);

    // (a) Play C6 (1046.5 Hz) and C7 (2093.0 Hz) with default spectral_morph = 0.0.
    for &(f0_hz, ref folded_harmonics) in &[
        (1046.5_f32, vec![23_u32, 24, 25, 26, 27]),
        (2093.0_f32, vec![11_u32, 12, 13, 14, 15]),
    ] {
        let mut node = WavetableNode::default();
        node.custom_table = Some(custom_arc.clone());
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(SAMPLE_RATE, 1, 0);
        let frames = 44_100;
        let batch = DataBatch::new(vec![
            DataValue::Control(f0_hz),
            DataValue::Control(0.0),
            DataValue::Control(0.0),
            DataValue::Asset(custom_arc.clone()),
            DataValue::Control(2048.0),
            DataValue::Control(0.0), // spectral_morph = 0.0
        ]);
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio output from WavetableNode");
        };
        let samples = &buf.as_raw()[4096..];
        let fundamental = goertzel_power(samples, f0_hz, SAMPLE_RATE);
        assert!(fundamental > 0.0);
        for &k in folded_harmonics {
            let alias_hz = SAMPLE_RATE - (k as f32) * f0_hz;
            let alias_pow = goertzel_power(samples, alias_hz, SAMPLE_RATE);
            let suppression_db = 10.0 * (fundamental / alias_pow.max(1e-30)).log10();
            assert!(
                suppression_db >= 60.0,
                "F1.6(a): Custom 1023-harmonic saw at f0={f0_hz} Hz (spectral_morph=0) folded harmonic {k} at {alias_hz:.0} Hz is only {suppression_db:.1} dB below fundamental (need >= 60 dB)"
            );
        }
        out.return_to_pool(&mut pool);
    }

    // (b) Play A1 (55 Hz) with spectral_morph = 1.0 and compare spectral centroid against reference band-limited saw.
    let f0_a1 = 55.0_f32;
    let mut node_spec = WavetableNode::default();
    node_spec.custom_table = Some(custom_arc.clone());
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, 1, 0);
    let n_fft = 16_384;
    let batch_spec = DataBatch::new(vec![
        DataValue::Control(f0_a1),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
        DataValue::Asset(custom_arc),
        DataValue::Control(2048.0),
        DataValue::Control(1.0), // spectral_morph = 1.0
    ]);
    let out_spec = node_spec.process_buffer(batch_spec, n_fft, &mut pool, &ctx);
    let Some(DataValue::Audio(buf_spec)) = out_spec.get(0) else {
        panic!("Expected audio");
    };
    let sig_spec = buf_spec.as_raw();

    // Measure harmonic centroid across harmonics k = 1..=350 (55 Hz .. 19.25 kHz).
    let mut weighted_sum = 0.0_f64;
    let mut mag_sum = 0.0_f64;
    let mut ref_weighted_sum = 0.0_f64;
    let mut ref_mag_sum = 0.0_f64;
    for k in 1..=350_u32 {
        let f_k = (k as f32) * f0_a1;
        let mag = goertzel_power(sig_spec, f_k, SAMPLE_RATE).sqrt();
        weighted_sum += f64::from(f_k) * mag;
        mag_sum += mag;
        let ref_mag = 1.0 / f64::from(k);
        ref_weighted_sum += f64::from(f_k) * ref_mag;
        ref_mag_sum += ref_mag;
    }
    let centroid_spec = weighted_sum / mag_sum.max(1e-12);
    let centroid_ref = ref_weighted_sum / ref_mag_sum;
    let rel_err = ((centroid_spec - centroid_ref) / centroid_ref).abs();
    assert!(
        rel_err <= 0.10,
        "F1.6(b): Spectral wavetable A1 (55 Hz) centroid {centroid_spec:.1} Hz deviates by {:.1}% from reference band-limited saw {centroid_ref:.1} Hz (need <= 10%)",
        rel_err * 100.0
    );
    out_spec.return_to_pool(&mut pool);
}

#[test]
fn test_f1_7_synth_node_unison_vibrato_osc_mix_and_filter_type() {
    let render_synth = |configure: &dyn Fn(&mut SynthNode)| -> Vec<f32> {
        let mut node = SynthNode::new(4);
        node.set_parameter_impl("cutoff", DataValue::Control(1200.0));
        configure(&mut node);
        node.trigger(57, 0); // A3 = 220 Hz
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);
        let mut batch = DataBatch::default();
        batch.push(DataValue::None);
        batch.push(DataValue::Control(node.cutoff));
        batch.push(DataValue::Control(node.resonance));
        batch.push(DataValue::Control(node.detune));
        let out = node.process_buffer(batch, 8192, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio");
        };
        let left: Vec<f32> = buf
            .as_raw()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect();
        out.return_to_pool(&mut pool);
        left
    };

    let base = render_synth(&|_| {});
    let with_unison = render_synth(&|n| {
        n.set_parameter_impl("unison", DataValue::Control(0.8));
    });
    let diff: Vec<f32> = base.iter().zip(&with_unison).map(|(a, b)| a - b).collect();
    let diff_db = 20.0 * rms(&diff).max(1e-9).log10();
    assert!(
        diff_db > -40.0,
        "F1.7: SynthNode(unison: 0.8) must audibly differ from default (diff RMS = {diff_db:.1} dB, need > -40 dB)"
    );

    // Vibrato frequency deviation check (> 0.5%)
    let with_vib = render_synth(&|n| {
        n.set_parameter_impl("osc1_waveform", DataValue::Control(3.0)); // Sine
        n.set_parameter_impl("osc_mix", DataValue::Control(0.0)); // Osc 1 only
        n.set_parameter_impl("sub_level", DataValue::Control(0.0));
        n.set_parameter_impl("vibrato_rate", DataValue::Control(5.0));
        n.set_parameter_impl("vibrato_depth", DataValue::Control(1.0));
    });
    let mut crossings = Vec::new();
    for i in 2048..with_vib.len() {
        if with_vib[i - 1] <= 0.0 && with_vib[i] > 0.0 {
            let frac = -with_vib[i - 1] / (with_vib[i] - with_vib[i - 1]).max(1e-9);
            crossings.push((i - 1) as f32 + frac);
        }
    }
    let periods: Vec<f32> = crossings.windows(2).map(|w| w[1] - w[0]).collect();
    let min_p = periods.iter().copied().fold(f32::MAX, f32::min);
    let max_p = periods.iter().copied().fold(0.0_f32, f32::max);
    let mean_p = periods.iter().sum::<f32>() / (periods.len() as f32);
    let freq_dev = (max_p - min_p) / mean_p;
    assert!(
        freq_dev > 0.005,
        "F1.7: SynthNode vibrato_depth=1.0, vibrato_rate=5.0 must modulate period by > 0.5%, got {:.3}%",
        freq_dev * 100.0
    );

    // Filter type 1.0 (Highpass) at 2000 Hz attenuates a 110 Hz sine vs Lowpass (0.0)
    let lp_110 = render_synth(&|n| {
        n.set_parameter_impl("osc1_waveform", DataValue::Control(3.0));
        n.set_parameter_impl("osc_mix", DataValue::Control(0.0));
        n.set_parameter_impl("sub_level", DataValue::Control(0.0));
        n.set_parameter_impl("env_mod", DataValue::Control(0.0));
        n.set_parameter_impl("cutoff", DataValue::Control(2000.0));
        n.set_parameter_impl("filter_type", DataValue::Control(0.0));
    });
    let hp_110 = render_synth(&|n| {
        n.set_parameter_impl("osc1_waveform", DataValue::Control(3.0));
        n.set_parameter_impl("osc_mix", DataValue::Control(0.0));
        n.set_parameter_impl("sub_level", DataValue::Control(0.0));
        n.set_parameter_impl("env_mod", DataValue::Control(0.0));
        n.set_parameter_impl("cutoff", DataValue::Control(2000.0));
        n.set_parameter_impl("filter_type", DataValue::Control(1.0));
    });
    assert!(
        rms(&hp_110[2048..]) < rms(&lp_110[2048..]) * 0.25,
        "F1.7: SynthNode filter_type=1 (Highpass @ 2kHz) must attenuate 220 Hz fundamental vs Lowpass: hp={} lp={}",
        rms(&hp_110[2048..]),
        rms(&lp_110[2048..])
    );
}

#[test]
fn test_f1_8_polysynth_tremolo_modulates_amplitude_with_constant_centroid() {
    tonband::buffer_pool::set_allow_pool_expansion(true);
    let mut node = PolySynthNode::new(4);
    node.activate_impl(f64::from(SAMPLE_RATE), 256);
    node.set_parameter_impl(
        "waveform",
        DataValue::Control(PolySynthPatch::Sine as u8 as f32),
    );
    node.set_parameter_impl("cutoff", DataValue::Control(2500.0));
    node.set_parameter_impl("sustain", DataValue::Control(1.0));
    node.set_parameter_impl("tremolo_rate", DataValue::Control(4.0));
    node.set_parameter_impl("tremolo_depth", DataValue::Control(1.0));

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE, 2, 0);
    let mut left_samples = Vec::with_capacity(44_100);
    for b in 0..180 {
        let mut inputs = node.create_input_batch(&mut pool);
        let midi = if b == 0 {
            vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 69, // A4 = 440 Hz sine
                    velocity: 1.0,
                },
            }]
        } else {
            vec![]
        };
        inputs.0 = PooledBuffer::new(vec![
            DataValue::Midi(PooledBuffer::new(midi)),
            DataValue::Control(1.0),
            DataValue::Control(2500.0),
            DataValue::Control(0.0),
            DataValue::Control(0.005),
            DataValue::Control(0.1),
            DataValue::Control(1.0),
            DataValue::Control(0.25),
            DataValue::Control(PolySynthPatch::Sine as u8 as f32),
        ]);
        let out = node.process_buffer(inputs, 256, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected audio");
        };
        for frame in buf.as_raw().as_chunks::<2>().0 {
            left_samples.push(frame[0]);
        }
        out.return_to_pool(&mut pool);
    }
    tonband::buffer_pool::set_allow_pool_expansion(false);

    // Measure RMS and first-difference normalized spectral brightness in 20 ms windows after 100 ms settle.
    let win_len = 882; // 20 ms
    let mut min_rms = f32::MAX;
    let mut max_rms = 0.0_f32;
    let mut min_brightness = f32::MAX;
    let mut max_brightness = 0.0_f32;

    for chunk in left_samples[4410..].chunks_exact(win_len) {
        let r = rms(chunk);
        min_rms = min_rms.min(r);
        max_rms = max_rms.max(r);
        let diff_sq: f32 = chunk.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum();
        let sig_sq: f32 = chunk.iter().map(|x| x * x).sum();
        let brightness = (diff_sq / sig_sq.max(1e-12)).sqrt();
        min_brightness = min_brightness.min(brightness);
        max_brightness = max_brightness.max(brightness);
    }

    let mod_depth_db = 20.0 * (max_rms / min_rms.max(1e-9)).log10();
    let centroid_variation =
        (max_brightness - min_brightness) / f32::midpoint(max_brightness, min_brightness);
    assert!(
        mod_depth_db > 6.0,
        "F1.8: PolySynth tremolo_depth=1.0, tremolo_rate=4.0 must produce > 6 dB amplitude modulation, got {mod_depth_db:.2} dB"
    );
    assert!(
        centroid_variation < 0.05,
        "F1.8: PolySynth tremolo must not wobble filter cutoff / spectral centroid: variation = {:.2}% (need < 5%)",
        centroid_variation * 100.0
    );
}

#[test]
fn test_f1_9_polysynth_sfx_fire_modulus_wrap_and_jump_stolen_voice_pitch() {
    // 1. Render Fire at A6 (1760 Hz) across the 2048-cycle CONT_PHASE_MODULUS wrap (~51,367 samples).
    let ctx = ProcessContext::new(SAMPLE_RATE, 1, 0);
    let mut fire_voice = tonband::modules::poly_synth::OscillatorVoice::new(
        PolySynthPatch::Fire,
        1760.0,
        0.9,
        SAMPLE_RATE,
    );
    fire_voice.sustain = 0.8;
    let total_samples = 60_000;
    let mut fire_out = vec![0.0_f32; total_samples];
    fire_voice.process(&mut fire_out, 0, &ctx, 0);

    // Wrap occurs around sample 2048 * 44100 / 1760 ≈ 51,316.
    let wrap_sample = (2048.0 * f64::from(SAMPLE_RATE) / 1760.0) as usize;
    let local_before = max_second_diff(&fire_out[wrap_sample - 512..wrap_sample - 16]);
    let across_wrap = max_second_diff(&fire_out[wrap_sample - 16..wrap_sample + 16]);
    assert!(
        across_wrap <= local_before * 2.0,
        "F1.9(a): Fire clicked at 2048-cycle cont_phase wrap (sample {wrap_sample}): across_wrap_d2={across_wrap} > 2x local_d2={local_before}"
    );

    // 2. Trigger Jump on a fresh voice vs after stealing a voice that has run for 1 second (cont_phase ≈ 440).
    let count_zero_crossings =
        |sig: &[f32]| -> usize { sig.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() };
    let frames_100ms = 4410;
    let mut fresh_jump = tonband::modules::poly_synth::OscillatorVoice::new(
        PolySynthPatch::Jump,
        220.0,
        0.9,
        SAMPLE_RATE,
    );
    let mut fresh_out = vec![0.0_f32; frames_100ms];
    fresh_jump.process(&mut fresh_out, 0, &ctx, 0);

    let mut stolen_jump = tonband::modules::poly_synth::OscillatorVoice::new(
        PolySynthPatch::Jump,
        220.0,
        0.9,
        SAMPLE_RATE,
    );
    stolen_jump.cont_phase = 440_u64 << 53; // Inherited from a voice that ran for 1 s at 440 Hz
    let mut stolen_out = vec![0.0_f32; frames_100ms];
    stolen_jump.process(&mut stolen_out, 0, &ctx, 0);

    let zc_fresh = count_zero_crossings(&fresh_out) as f32;
    let zc_stolen = count_zero_crossings(&stolen_out) as f32;
    let rel_diff = ((zc_stolen - zc_fresh) / zc_fresh.max(1.0)).abs();
    assert!(
        rel_diff <= 0.05,
        "F1.9(b): Stolen Jump voice pitch trajectory (zc={zc_stolen}) diverges from fresh Jump voice (zc={zc_fresh}) by {:.1}% (need <= 5%)",
        rel_diff * 100.0
    );
}

#[test]
fn test_f1_10_envelope_and_polysynth_release_tail_smooth_to_idle() {
    let ctx = ProcessContext::new(SAMPLE_RATE, 1, 0);
    let mut voice = tonband::modules::poly_synth::OscillatorVoice::new(
        PolySynthPatch::Saw,
        220.0,
        1.0,
        SAMPLE_RATE,
    );
    voice.attack = 0.002;
    voice.decay = 0.05;
    voice.sustain = 0.8;
    voice.release = 0.5;

    let mut sustain_buf = vec![0.0_f32; 4410];
    voice.process(&mut sustain_buf, 0, &ctx, 0);
    voice.trigger_release();

    let mut release_samples = Vec::with_capacity(44_100);
    let mut idle_sample_idx = None;
    for step in 0..44_100 {
        let mut s = [0.0_f32; 1];
        voice.process(&mut s, 4410 + step as i64, &ctx, 0);
        release_samples.push(s[0]);
        if voice.is_finished() && idle_sample_idx.is_none() {
            idle_sample_idx = Some(step);
            break;
        }
    }

    let n_idle = idle_sample_idx.expect("Voice must reach Idle within 1.0 s for 0.5 s release");
    assert!(n_idle > 1000, "Release ended too early at sample {n_idle}");
    let step_at_idle = (release_samples[n_idle] - release_samples[n_idle - 1]).abs();
    assert!(
        step_at_idle < 1e-5,
        "F1.10: Envelope snapped to Idle with step |x[n]-x[n-1]| = {step_at_idle:.2e} >= 1e-5"
    );

    let win_start = n_idle.saturating_sub(220);
    let tail_rms = rms(&release_samples[win_start..=n_idle]);
    let tail_db = 20.0 * tail_rms.max(1e-12).log10();
    assert!(
        tail_db < -90.0,
        "F1.10: Energy in 5 ms window around Idle cutoff is {tail_db:.1} dBFS (need < -90 dBFS)"
    );
}
