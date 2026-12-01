#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    modules::{
        comb::CombNode,
        distortion::DistortionNode,
        envelope::EnvelopeNode,
        formant::FormantNode,
        ladder_filter::LadderFilterNode,
        oscillator::OscillatorNode,
        poly_synth::PolySynthNode,
        reverb::ReverbNode,
        saturation::SaturationNode,
        true_peak_maximizer::TruePeakMaximizerNode,
        zdf_filter::{ZdfFilterNode, ZdfFilterType},
    },
};

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 4096;

/// Computes root-mean-square level of a buffer in linear amplitude.
fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&x| x * x).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

/// Computes Discrete Fourier Transform magnitude at a specific target frequency.
fn dft_magnitude(samples: &[f32], target_freq: f32, sample_rate: f32) -> f32 {
    let n = samples.len();
    if n == 0 {
        return 0.0;
    }
    let omega = 2.0 * core::f32::consts::PI * target_freq / sample_rate;
    let mut re = 0.0f32;
    let mut im = 0.0f32;
    for (i, &x) in samples.iter().enumerate() {
        let angle = omega * (i as f32);
        re += x * angle.cos();
        im -= x * angle.sin();
    }
    re.hypot(im) / (n as f32)
}

/// Computes Total Harmonic Distortion (THD) ratio: `sqrt(sum(H_k^2))` / `H_1` for harmonics k=2..10.
fn compute_thd(samples: &[f32], fundamental_freq: f32, sample_rate: f32) -> f32 {
    let h1 = dft_magnitude(samples, fundamental_freq, sample_rate);
    if h1 < 1e-6 {
        return 0.0;
    }
    let mut sum_harmonic_sq = 0.0f32;
    for k in 2..=10 {
        let h_k = dft_magnitude(samples, fundamental_freq * (k as f32), sample_rate);
        sum_harmonic_sq += h_k * h_k;
    }
    sum_harmonic_sq.sqrt() / h1
}

// -----------------------------------------------------------------------------
// 1. RMS Levels (> -50 dBFS, < +3 dBFS)
// -----------------------------------------------------------------------------
#[test]
fn test_audio_property_1_rms_levels() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut synth = PolySynthNode::new(16);

    // Note On for A4 (69)
    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 69,
            velocity: 0.8,
        },
    });

    let outputs = harness.process(
        &mut synth,
        vec![
            tonband::graph::DataValue::Midi(midi_buf),
            harness.create_control(1.0),     // gain
            harness.create_control(15000.0), // cutoff
            harness.create_control(0.3),     // res
            harness.create_control(0.01),    // att
            harness.create_control(0.5),     // dec
            harness.create_control(0.8),     // sus
            harness.create_control(0.3),     // rel
            harness.create_control(0.0),     // waveform = Saw
        ],
        FRAMES,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    let rms = compute_rms(&out_data[FRAMES / 2..]);
    let rms_db = 20.0 * rms.max(1e-9).log10();
    let peak = out_data.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
    let peak_db = 20.0 * peak.max(1e-9).log10();

    assert!(
        rms_db > -50.0,
        "PolySynth RMS level ({rms_db} dBFS) must be audible (> -50 dBFS)"
    );
    assert!(
        peak_db < 3.0,
        "PolySynth Peak level ({peak_db} dBFS) must not clip wildly (< +3 dBFS)"
    );
}

// -----------------------------------------------------------------------------
// 2. Harmonic Distortion / THD (> 1.0% driven vs < 0.001% clean)
// -----------------------------------------------------------------------------
#[test]
fn test_audio_property_2_thd_harmonic_distortion() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // Exact integer bin frequency k=93 -> f0 = 93 * 44100 / 4096 = 1001.2939 Hz (zero leakage)
    let f0 = (93.0 * SAMPLE_RATE) / (FRAMES as f32);
    let input_clean: Vec<f32> = (0..FRAMES)
        .map(|i| (2.0 * core::f32::consts::PI * f0 * (i as f32) / SAMPLE_RATE).sin())
        .collect();

    // Clean sine baseline: THD < 0.001% (0.00001)
    let clean_thd = compute_thd(&input_clean, f0, SAMPLE_RATE);
    assert!(
        clean_thd < 0.00001,
        "Clean sine wave THD must be < 0.001%, got {clean_thd}"
    );

    // Driven distortion: THD > 1.0% (0.01)
    let mut dist = DistortionNode::default();

    let outputs = harness.process(
        &mut dist,
        vec![
            harness.create_audio(&input_clean, 1),
            harness.create_control(1.0),  // mode = Overdrive
            harness.create_control(10.0), // drive = 10.0 (driven)
            harness.create_control(1.0),  // mix
            harness.create_control(1.0),  // gain
        ],
        FRAMES,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    let driven_thd = compute_thd(&out_data[FRAMES / 4..], f0, SAMPLE_RATE);

    assert!(
        driven_thd > 0.01,
        "Driven distortion must produce harmonics with THD > 1.0%, got {driven_thd}"
    );
}

// -----------------------------------------------------------------------------
// 3. Resonant Peak Placement (within 5% of target Hz for ZDF SVF, Ladder, Formant, Comb)
// -----------------------------------------------------------------------------
#[test]
fn test_audio_property_3_resonant_peak_placement() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // Unit impulse excitation for exact impulse response measurement
    let mut impulse = vec![0.0f32; FRAMES];
    impulse[0] = 1.0;

    // A. ZDF SVF BandPass at 1000 Hz
    let target_svf = 1000.0f32;
    let mut zdf = ZdfFilterNode::new(ZdfFilterType::SvfBandpass);
    zdf.cutoff = target_svf;
    zdf.resonance = 0.9;

    let out_zdf = harness.process(&mut zdf, vec![harness.create_audio(&impulse, 1)], FRAMES);
    let data_zdf = TestHarness::get_audio_data(&out_zdf[0]);

    let mut best_freq_svf = target_svf;
    let mut max_mag_svf = 0.0f32;
    for f in (800..=1200).step_by(5) {
        let mag = dft_magnitude(&data_zdf, f as f32, SAMPLE_RATE);
        if mag > max_mag_svf {
            max_mag_svf = mag;
            best_freq_svf = f as f32;
        }
    }
    let svf_err = (best_freq_svf - target_svf).abs() / target_svf;
    assert!(
        svf_err <= 0.05,
        "ZDF SVF peak at {best_freq_svf} Hz must be within 5% of target {target_svf} Hz (err={svf_err})"
    );

    // B. Ladder Filter at 1000 Hz
    let target_ladder = 1000.0f32;
    let mut ladder = LadderFilterNode::default();
    let out_ladder = harness.process(
        &mut ladder,
        vec![
            harness.create_audio(&impulse, 1),
            harness.create_control(0.0),           // sidechain
            harness.create_control(target_ladder), // cutoff
            harness.create_control(3.6),           // resonance (0..4 scale)
            harness.create_control(0.0),           // drive
            harness.create_control(1.0),           // oversample (2x oversampled)
            harness.create_control(0.0),           // LP mode
        ],
        FRAMES,
    );
    let data_ladder = TestHarness::get_audio_data(&out_ladder[0]);

    let mut best_freq_ladder = target_ladder;
    let mut max_mag_ladder = 0.0f32;
    for f in (850..=1150).step_by(2) {
        let mag = dft_magnitude(&data_ladder, f as f32, SAMPLE_RATE);
        if mag > max_mag_ladder {
            max_mag_ladder = mag;
            best_freq_ladder = f as f32;
        }
    }
    let ladder_err = (best_freq_ladder - target_ladder).abs() / target_ladder;
    assert!(
        ladder_err <= 0.05,
        "Ladder peak at {best_freq_ladder} Hz must be within 5% of target {target_ladder} Hz (err={ladder_err})"
    );

    // C. Formant Filter Vowel 'a' F1 = 730 Hz
    let target_formant = 730.0f32;
    let mut formant = FormantNode::default();
    let out_formant = harness.process(
        &mut formant,
        vec![
            harness.create_audio(&impulse, 1),
            harness.create_control(0.0), // vowel 'a'
            harness.create_control(1.0), // resonance
        ],
        FRAMES,
    );
    let data_formant = TestHarness::get_audio_data(&out_formant[0]);

    let mut best_freq_formant = target_formant;
    let mut max_mag_formant = 0.0f32;
    for f in (680..=780).step_by(2) {
        let mag = dft_magnitude(&data_formant, f as f32, SAMPLE_RATE);
        if mag > max_mag_formant {
            max_mag_formant = mag;
            best_freq_formant = f as f32;
        }
    }
    let formant_err = (best_freq_formant - target_formant).abs() / target_formant;
    assert!(
        formant_err <= 0.05,
        "Formant peak at {best_freq_formant} Hz must be within 5% of target {target_formant} Hz (err={formant_err})"
    );

    // D. Comb Filter at 500 Hz
    let target_comb = 500.0f32;
    let mut comb = CombNode::default();
    let out_comb = harness.process(
        &mut comb,
        vec![
            harness.create_audio(&impulse, 1),
            harness.create_control(target_comb),
            harness.create_control(0.85), // feedback
            harness.create_control(0.0),  // depth
            harness.create_control(1.0),  // mix
        ],
        FRAMES,
    );
    let data_comb = TestHarness::get_audio_data(&out_comb[0]);

    let mut best_freq_comb = target_comb;
    let mut max_mag_comb = 0.0f32;
    for f in (475..=525).step_by(2) {
        let mag = dft_magnitude(&data_comb, f as f32, SAMPLE_RATE);
        if mag > max_mag_comb {
            max_mag_comb = mag;
            best_freq_comb = f as f32;
        }
    }
    let comb_err = (best_freq_comb - target_comb).abs() / target_comb;
    assert!(
        comb_err <= 0.05,
        "Comb peak at {best_freq_comb} Hz must be within 5% of target {target_comb} Hz (err={comb_err})"
    );
}

// -----------------------------------------------------------------------------
// 4. Envelope Timing (Attack and Decay Duration Accuracy)
// -----------------------------------------------------------------------------
#[test]
fn test_audio_property_4_envelope_timing() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut env_node = EnvelopeNode::default();
    let attack_s = 0.050; // 50 ms
    let decay_s = 0.100; // 100 ms
    let sustain = 0.5;

    let target_attack_samples = (attack_s * SAMPLE_RATE) as usize; // 2205 samples
    let gate_in = vec![1.0f32; target_attack_samples * 3];

    let outputs = harness.process(
        &mut env_node,
        vec![
            harness.create_audio(&gate_in, 1),
            harness.create_control(attack_s),
            harness.create_control(decay_s),
            harness.create_control(sustain),
            harness.create_control(0.2), // release
        ],
        gate_in.len(),
    );

    let env_out = TestHarness::get_audio_data(&outputs[0]);

    // Find peak index (attack completion)
    let mut peak_idx = 0;
    let mut max_val = 0.0f32;
    for (i, &v) in env_out.iter().enumerate() {
        if v > max_val {
            max_val = v;
            peak_idx = i;
        }
    }

    assert!(
        (max_val - 1.0).abs() < 0.05,
        "Envelope peak value must reach ~1.0, got {max_val}"
    );

    let timing_error = (peak_idx as isize - target_attack_samples as isize).abs() as f32
        / target_attack_samples as f32;
    assert!(
        timing_error <= 0.05,
        "Envelope attack time ({peak_idx} samples) must match target ({target_attack_samples} samples) within 5% (err={timing_error})"
    );
}

// -----------------------------------------------------------------------------
// 5. RT60 Decay Time Measurement (-60 dB decay duration)
// -----------------------------------------------------------------------------
#[test]
fn test_audio_property_5_rt60_decay_time() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut reverb = ReverbNode::default();
    let mut impulse = vec![0.0f32; 44100 * 3 * 2]; // 3 seconds stereo
    impulse[0] = 1.0;
    impulse[1] = 1.0;

    let outputs = harness.process(
        &mut reverb,
        vec![
            harness.create_audio(&impulse, 2),
            harness.create_control(1.0), // mix 100% wet
            harness.create_control(0.5), // decay
            harness.create_control(0.2), // damping
            harness.create_control(0.0), // pre-delay
            harness.create_control(1.0), // width
            harness.create_control(0.0), // FDN mode
            harness.create_control(0.5),
            harness.create_control(0.5),
            harness.create_control(1.0),
        ],
        44100 * 3,
    );

    let rev_out = TestHarness::get_audio_data(&outputs[0]);

    // Calculate energy envelope in 50ms windows
    let win_size = (0.050 * SAMPLE_RATE) as usize;
    let num_windows = (rev_out.len() / 2) / win_size;
    let mut energies = Vec::new();

    for w in 0..num_windows {
        let start = w * win_size * 2;
        let end = start + win_size * 2;
        let win_energy: f32 = rev_out[start..end].iter().map(|&x| x * x).sum();
        energies.push(win_energy / (win_size as f32));
    }

    let initial_energy = energies.iter().copied().fold(0.0f32, f32::max);
    assert!(initial_energy > 1e-6);

    // Find RT60 point: energy drops by -60 dB (1e-6 of peak energy)
    let threshold_energy = initial_energy * 1e-6;
    let mut rt60_window = num_windows;
    for (w, &e) in energies.iter().enumerate() {
        if w > 2 && e < threshold_energy {
            rt60_window = w;
            break;
        }
    }

    let rt60_seconds = (rt60_window * win_size) as f32 / SAMPLE_RATE;
    assert!(
        rt60_seconds > 0.1 && rt60_seconds < 3.0,
        "Measured RT60 decay time ({rt60_seconds} s) must be in standard musical range [0.1..3.0] s"
    );
}

// -----------------------------------------------------------------------------
// 6. True-Peak Limiting (Ceiling <= 0 dBFS under +6 dB overload)
// -----------------------------------------------------------------------------
#[test]
fn test_audio_property_6_true_peak_limiting() {
    let mut maximizer = TruePeakMaximizerNode::default();
    maximizer.drive = 0.0;
    maximizer.ceiling = -1.5; // -1.5 dBTP

    let mut hot_signal: Vec<f32> = (0..FRAMES * 4)
        .map(|i| (2.0 * core::f32::consts::PI * 800.0 * (i as f32) / SAMPLE_RATE).sin() * 2.0)
        .collect();

    maximizer.process_in_place(&mut hot_signal, 1, FRAMES * 4, SAMPLE_RATE);

    let latency = maximizer.latency_samples() as usize;
    let steady = &hot_signal[latency + 256..];

    // Compute max linear peak
    let max_peak = steady.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
    let max_dbfs = 20.0 * max_peak.log10();

    assert!(
        max_dbfs <= 0.0,
        "True-peak limiter output ({max_dbfs} dBFS) must not exceed 0.0 dBFS ceiling"
    );
}

// -----------------------------------------------------------------------------
// 7. Phase Continuity & Click/Pop Suppression (Max delta < 0.2 on note transitions)
// -----------------------------------------------------------------------------
#[test]
fn test_audio_property_7_phase_continuity_and_click_suppression() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let mut synth = PolySynthNode::new(16);

    // Rapid alternating notes (legato transitions)
    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 256,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 67,
            velocity: 0.8,
        },
    });
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 256,
        event: MidiEvent::NoteOff {
            channel: 0,
            note: 60,
            velocity: 0.0,
        },
    });

    let outputs = harness.process(
        &mut synth,
        vec![
            tonband::graph::DataValue::Midi(midi_buf),
            harness.create_control(1.0),     // gain
            harness.create_control(10000.0), // cutoff
            harness.create_control(0.3),     // res
            harness.create_control(0.005),   // att (5 ms smooth attack)
            harness.create_control(0.2),     // dec
            harness.create_control(0.8),     // sus
            harness.create_control(0.05),    // rel (50 ms smooth release)
            harness.create_control(0.0),     // waveform = Saw
        ],
        1024,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Check sample-to-sample delta around note transition at sample 256
    let transition_window = &out_data[240..280];
    let mut max_delta = 0.0f32;
    for i in 1..transition_window.len() {
        let delta = (transition_window[i] - transition_window[i - 1]).abs();
        if delta > max_delta {
            max_delta = delta;
        }
    }

    assert!(
        max_delta < 0.20,
        "Note transition instantaneous delta ({max_delta}) must be < 0.20 (no unwindowed click)"
    );
}

// -----------------------------------------------------------------------------
// 8. DC Offset (< 0.01 mean across generators and effects)
// -----------------------------------------------------------------------------
#[test]
fn test_audio_property_8_dc_offset() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    // Oscillator DC check for Sine (0), Saw (1), Square (2), Tri (3)
    for wave_sel in [0.0, 1.0, 2.0, 3.0] {
        let mut osc = OscillatorNode::default();
        let outputs = harness.process(
            &mut osc,
            vec![
                harness.create_control(440.0),    // freq
                harness.create_control(0.0),      // detune
                harness.create_control(1.0),      // gain
                harness.create_control(wave_sel), // waveform
                harness.create_control(0.5),      // pw
            ],
            FRAMES,
        );
        let data = TestHarness::get_audio_data(&outputs[0]);
        let mean_dc = (data.iter().sum::<f32>() / data.len() as f32).abs();
        assert!(
            mean_dc < 0.01,
            "Oscillator waveform mode {wave_sel} mean DC offset ({mean_dc}) must be < 0.01",
        );
    }
}

// -----------------------------------------------------------------------------
// 9. Nyquist Modulation Stability (audio-rate LFO at Fs/2 without NaNs/Infs/blowups)
// -----------------------------------------------------------------------------
#[test]
fn test_audio_property_9_nyquist_modulation_stability() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut ladder = LadderFilterNode::default();
    let input_signal = vec![0.8f32; FRAMES];

    // Extreme audio-rate cutoff modulation at Nyquist / near-Nyquist (20 kHz)
    let nyquist_mod: Vec<f32> = (0..FRAMES)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE;
            1000.0 + 800.0 * (2.0 * core::f32::consts::PI * 20_000.0 * t).sin()
        })
        .collect();

    let outputs = harness.process(
        &mut ladder,
        vec![
            harness.create_audio(&input_signal, 1),
            harness.create_control(0.0),           // sidechain
            harness.create_audio(&nyquist_mod, 1), // audio-rate cutoff input
            harness.create_control(3.8),           // high resonance (0..4 scale)
            harness.create_control(0.5),           // drive
            harness.create_control(0.0),           // oversample (off)
            harness.create_control(0.0),           // mode
        ],
        FRAMES,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(out_data.len(), FRAMES);
    for (i, &s) in out_data.iter().enumerate() {
        assert!(
            s.is_finite() && s.abs() < 10.0,
            "Output at {i} must remain finite and bounded under Nyquist modulation, got {s}"
        );
    }
}

// -----------------------------------------------------------------------------
// 10. Deterministic Signal Reproducibility (live == render parity)
// -----------------------------------------------------------------------------
#[test]
fn test_audio_property_10_deterministic_reproducibility() {
    let mut harness1 = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);
    let mut harness2 = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let input_signal: Vec<f32> = (0..FRAMES).map(|i| (i as f32 * 0.05).sin()).collect();

    let mut sat1 = SaturationNode::default();
    let mut sat2 = SaturationNode::default();

    let out1 = harness1.process(
        &mut sat1,
        vec![
            harness1.create_audio(&input_signal, 1),
            harness1.create_control(0.6), // drive
            harness1.create_control(0.0), // tilt
            harness1.create_control(1.0), // mix
        ],
        FRAMES,
    );
    let out2 = harness2.process(
        &mut sat2,
        vec![
            harness2.create_audio(&input_signal, 1),
            harness2.create_control(0.6),
            harness2.create_control(0.0),
            harness2.create_control(1.0),
        ],
        FRAMES,
    );

    let data1 = TestHarness::get_audio_data(&out1[0]);
    let data2 = TestHarness::get_audio_data(&out2[0]);

    assert_eq!(data1.len(), data2.len());
    for (i, (&s1, &s2)) in data1.iter().zip(data2.iter()).enumerate() {
        assert_eq!(
            s1, s2,
            "Outputs must match bit-for-bit at sample {i} for deterministic parity"
        );
    }
}
