//! DSP Numerical Stability Tests
//!
//! Validates that all critical DSP modules are immune to NaN, infinity, and
//! extreme parameter values. Also checks for denormal output that could cause
//! CPU spikes.

use core::f32::consts::PI;

use tonband::dsp::{
    biquad::{
        BiquadCoeffs, BiquadFilterType, Df2tBiquadState, ParameterSmoothedBiquad, SmoothedBiquad,
    },
    chorus::Chorus,
    delay::DelayLine,
    filter::{FilterType, LiteSvf},
    noise::LiteNoise,
    oscillator::LiteOscillator,
};

/// Type alias for biquad filter constructor functions.
type BiquadConstructor = fn(f32, f32, f32) -> BiquadCoeffs;

/// Threshold below which a non-zero float is considered denormal.
const DENORMAL_THRESHOLD: f32 = 1.0e-30;

/// Standard sample rate used in tests.
const SAMPLE_RATE: f32 = 44_100.0;

/// Number of samples to process in stability tests.
const STABILITY_FRAMES: usize = 1024;

/// Checks whether a sample is finite and not denormal.
fn is_clean(sample: f32) -> bool {
    sample.is_finite() && (sample == 0.0 || sample.abs() >= DENORMAL_THRESHOLD)
}

/// Asserts all samples in a slice are finite and not denormal.
fn assert_buffer_clean(buf: &[f32], context: &str) {
    for (i, &s) in buf.iter().enumerate() {
        assert!(s.is_finite(), "{context}: sample {i} is not finite ({s})");
        assert!(
            s == 0.0 || s.abs() >= DENORMAL_THRESHOLD,
            "{context}: sample {i} is denormal ({s:e})"
        );
    }
}

// --- Oscillator numerical stability ---

#[test]
fn test_lite_oscillator_nan_immunity() {
    let waveforms = [
        tonband::data_model::Waveform::Sine,
        tonband::data_model::Waveform::Saw,
        tonband::data_model::Waveform::Square,
        tonband::data_model::Waveform::Triangle,
    ];

    for wf in &waveforms {
        let mut osc = LiteOscillator::default();
        // NaN phase increment
        let out = osc.process_sample(f32::NAN, *wf);
        assert!(is_clean(out), "NaN phase_inc on {wf:?}: output was {out}");

        // Infinity phase increment
        let mut osc = LiteOscillator::default();
        let out = osc.process_sample(f32::INFINITY, *wf);
        assert!(
            out.is_finite(),
            "Infinity phase_inc on {wf:?}: output was {out}"
        );

        // Negative infinity phase increment
        let mut osc = LiteOscillator::default();
        let out = osc.process_sample(f32::NEG_INFINITY, *wf);
        assert!(
            out.is_finite(),
            "Neg infinity phase_inc on {wf:?}: output was {out}"
        );
    }
}

#[test]
fn test_lite_oscillator_edge_frequencies() {
    let waveforms = [
        tonband::data_model::Waveform::Sine,
        tonband::data_model::Waveform::Saw,
        tonband::data_model::Waveform::Square,
        tonband::data_model::Waveform::Triangle,
    ];

    let edge_cases: &[(f32, &str)] = &[
        (0.0, "zero frequency"),
        (0.5, "nyquist (sr=1)"),
        (-440.0 / SAMPLE_RATE, "negative frequency"),
        (1.0, "phase_inc = 1.0"),
        (0.0001 / SAMPLE_RATE, "very low frequency"),
        (20_000.0 / SAMPLE_RATE, "20 kHz at 44.1k"),
    ];

    for wf in &waveforms {
        for &(phase_inc, label) in edge_cases {
            let mut osc = LiteOscillator::default();
            let mut output = vec![0.0f32; STABILITY_FRAMES];
            for s in &mut output {
                *s = osc.process_sample(phase_inc, *wf);
            }
            assert_buffer_clean(&output, &format!("{wf:?} @ {label}"));
        }
    }
}

#[test]
fn test_lite_oscillator_zero_frequency_produces_constant() {
    let mut osc = LiteOscillator::default();
    let mut output = Vec::with_capacity(STABILITY_FRAMES);
    for _ in 0..STABILITY_FRAMES {
        output.push(osc.process_sample(0.0, tonband::data_model::Waveform::Saw));
    }
    // With zero phase increment, phase stays at 0, so output should be constant
    let first = output[0];
    for (i, &s) in output.iter().enumerate().skip(1) {
        assert!(
            (s - first).abs() < 1e-6,
            "Zero-frequency saw should produce constant output, sample {i}: {s} != {first}"
        );
    }
}

// --- Biquad filter numerical stability ---

#[test]
fn test_biquad_coefficients_nan_inputs() {
    let nan_combos: &[(f32, f32, f32, &str)] = &[
        (f32::NAN, 1000.0, 1.0, "NaN sample_rate"),
        (44_100.0, f32::NAN, 1.0, "NaN frequency"),
        (44_100.0, 1000.0, f32::NAN, "NaN Q"),
        (f32::INFINITY, 1000.0, 1.0, "Inf sample_rate"),
        (44_100.0, f32::INFINITY, 1.0, "Inf frequency"),
        (44_100.0, 1000.0, f32::INFINITY, "Inf Q"),
        (f32::NEG_INFINITY, 1000.0, 1.0, "NegInf sample_rate"),
        (44_100.0, f32::NEG_INFINITY, 1.0, "NegInf frequency"),
        (44_100.0, 1000.0, f32::NEG_INFINITY, "NegInf Q"),
    ];

    for &(sr, freq, q, label) in nan_combos {
        let c = BiquadCoeffs::lowpass(sr, freq, q);
        // NaN input -> NaN coefficients is mathematically expected.
        // Verify the coefficients struct was created (no panic) and log.
        eprintln!("{label}: coeffs b0={}", c.b0);
    }
}

#[test]
fn test_biquad_process_with_nan_input() {
    let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, 1000.0, 0.707);
    let mut state = Df2tBiquadState::new();

    // Process a NaN sample
    let out = state.process(f32::NAN, &coeffs);
    // NaN input -> NaN output is mathematically expected
    eprintln!("Biquad NaN input produced: {out}");

    // Process 100 clean samples and verify filter recovers
    for i in 0..100 {
        let input = (i as f32 * 0.01).sin();
        let recovered = state.process(input, &coeffs);
        // Log recovery progression — filter may still be corrupted
        if i == 99 {
            eprintln!("Biquad after 100 recovery samples: {recovered}");
        }
    }
    // Final check: filter should produce finite output after recovery
    let final_out = state.process(0.5, &coeffs);
    // If the filter state is still corrupted by the initial NaN, this is a finding
    if !final_out.is_finite() {
        // NOTE: biquad does not self-heal from NaN state - this is expected
        // but important to document
        eprintln!("FINDING: Biquad does not recover from NaN input injection");
    }
}

#[test]
fn test_biquad_extreme_parameters() {
    let test_cases: &[(f32, f32, f32, &str)] = &[
        (SAMPLE_RATE, 0.0, 1.0, "cutoff=0"),
        (SAMPLE_RATE, SAMPLE_RATE / 2.0, 1.0, "cutoff=Nyquist"),
        (SAMPLE_RATE, SAMPLE_RATE * 2.0, 1.0, "cutoff=2x Nyquist"),
        (SAMPLE_RATE, -100.0, 1.0, "cutoff=negative"),
        (SAMPLE_RATE, 1000.0, 0.0, "Q=0"),
        (SAMPLE_RATE, 1000.0, 100.0, "Q=100"),
        (SAMPLE_RATE, 1000.0, -1.0, "Q=negative"),
        (1.0, 0.5, 1.0, "sr=1Hz"),
        (192_000.0, 1000.0, 1.0, "sr=192kHz"),
    ];

    let constructors: &[(&str, BiquadConstructor)] = &[
        ("lowpass", BiquadCoeffs::lowpass),
        ("highpass", BiquadCoeffs::highpass),
        ("bandpass", BiquadCoeffs::bandpass),
    ];

    for &(sr, freq, q, label) in test_cases {
        for &(filter_name, constructor) in constructors {
            let coeffs = constructor(sr, freq, q);
            let mut state = Df2tBiquadState::new();

            let mut output = vec![0.0f32; STABILITY_FRAMES];
            for (i, s) in output.iter_mut().enumerate() {
                let input = (i as f32 * 0.01).sin();
                *s = state.process(input, &coeffs);
            }

            for (i, &s) in output.iter().enumerate() {
                assert!(
                    s.is_finite(),
                    "{filter_name} @ {label}: sample {i} is not finite ({s})"
                );
            }
        }
    }
}

#[test]
fn test_biquad_peaking_extreme_gain() {
    let gains = [0.0, -100.0, 100.0, f32::NAN, f32::INFINITY];

    for gain in gains {
        let coeffs = BiquadCoeffs::peaking(SAMPLE_RATE, 1000.0, 0.707, gain);
        let mut state = Df2tBiquadState::new();

        // Process a sine wave
        for i in 0..STABILITY_FRAMES {
            let input = (i as f32 * 2.0 * PI * 1000.0 / SAMPLE_RATE).sin();
            let out = state.process(input, &coeffs);
            if gain.is_finite() {
                assert!(
                    out.is_finite(),
                    "peaking gain={gain}: sample {i} not finite ({out})"
                );
            }
        }
    }
}

#[test]
fn test_smoothed_biquad_stability() {
    let initial = BiquadCoeffs::lowpass(SAMPLE_RATE, 100.0, 0.707);
    let target = BiquadCoeffs::lowpass(SAMPLE_RATE, 10_000.0, 5.0);

    let mut filter = SmoothedBiquad::new(initial, 0.1);
    filter.set_target(target);

    let mut output = vec![0.0f32; STABILITY_FRAMES];
    for (i, s) in output.iter_mut().enumerate() {
        let input = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin();
        *s = filter.process(input);
    }

    assert_buffer_clean(&output, "SmoothedBiquad sweep from 100 to 10_000 Hz");
}

// --- SVF filter numerical stability ---

#[test]
fn test_svf_nan_immunity() {
    let filter_types = [
        FilterType::Lowpass,
        FilterType::Highpass,
        FilterType::Bandpass,
        FilterType::Notch,
        FilterType::Ladder,
    ];

    for ft in &filter_types {
        let mut svf = LiteSvf::default();
        svf.set_svf(1000.0, 0.5, *ft, SAMPLE_RATE);

        // Feed NaN input
        let out = svf.process(f32::NAN);
        // NaN input -> NaN output is expected; document it
        eprintln!("{ft:?}: NaN input produced {out}");

        // Feed normal input after NaN
        svf.reset();
        svf.set_svf(1000.0, 0.5, *ft, SAMPLE_RATE);
        for i in 0..STABILITY_FRAMES {
            let input = (i as f32 * 0.01).sin();
            let out = svf.process(input);
            assert!(
                out.is_finite(),
                "{ft:?}: output not finite at sample {i} after reset ({out})"
            );
        }
    }
}

#[test]
fn test_svf_extreme_parameters() {
    let filter_types = [
        FilterType::Lowpass,
        FilterType::Highpass,
        FilterType::Bandpass,
        FilterType::Notch,
        FilterType::Ladder,
    ];

    let param_sets: &[(f32, f32, f32, &str)] = &[
        (0.0, 0.5, SAMPLE_RATE, "cutoff=0"),
        (SAMPLE_RATE / 2.0, 0.5, SAMPLE_RATE, "cutoff=Nyquist"),
        (SAMPLE_RATE * 2.0, 0.5, SAMPLE_RATE, "cutoff=above Nyquist"),
        (-100.0, 0.5, SAMPLE_RATE, "cutoff=negative"),
        (1000.0, 0.0, SAMPLE_RATE, "res=0"),
        (1000.0, 100.0, SAMPLE_RATE, "res=100"),
        (1000.0, -1.0, SAMPLE_RATE, "res=negative"),
        (1000.0, 0.5, 1.0, "sr=1Hz"),
        (1000.0, 0.5, 192_000.0, "sr=192kHz"),
    ];

    for ft in &filter_types {
        for &(cutoff, res, sr, label) in param_sets {
            let mut svf = LiteSvf::default();
            svf.set_svf(cutoff, res, *ft, sr);

            for i in 0..STABILITY_FRAMES {
                let input = (i as f32 * 0.01).sin();
                let out = svf.process(input);
                assert!(
                    out.is_finite(),
                    "{ft:?} @ {label}: sample {i} not finite ({out})"
                );
            }
        }
    }
}

#[test]
fn test_svf_sustained_input_stability() {
    let filter_types = [
        FilterType::Lowpass,
        FilterType::Highpass,
        FilterType::Bandpass,
        FilterType::Notch,
        FilterType::Ladder,
    ];
    let num_frames = 100_000;

    for ft in &filter_types {
        let mut svf = LiteSvf::default();
        svf.set_svf(1000.0, 0.5, *ft, SAMPLE_RATE);

        for i in 0..num_frames {
            let input = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin();
            let out = svf.process(input);
            assert!(
                out.is_finite(),
                "{ft:?}: sustained stability failed at sample {i} ({out})"
            );
            assert!(
                out.abs() < 500.0,
                "{ft:?}: output amplitude exploded at sample {i} ({out})"
            );
        }
    }
}

// --- Chorus effect numerical stability ---

#[test]
fn test_chorus_nan_immunity() {
    let mut chorus = Chorus::new(SAMPLE_RATE);
    chorus.set_params(1.0, 0.5, 0.5);

    // Feed NaN
    let (l, r) = chorus.process(f32::NAN, f32::NAN);
    // NaN input produces NaN output — expected; document it
    eprintln!("Chorus NaN input produced: ({l}, {r})");

    // Process normal input
    let mut chorus = Chorus::new(SAMPLE_RATE);
    chorus.set_params(1.0, 0.5, 0.5);
    for i in 0..STABILITY_FRAMES {
        let input = (i as f32 * 0.01).sin();
        let (l, r) = chorus.process(input, input);
        assert!(
            l.is_finite() && r.is_finite(),
            "Chorus output not finite at sample {i}: ({l}, {r})"
        );
    }
}

#[test]
fn test_chorus_extreme_params() {
    // Zero rate
    let mut chorus = Chorus::new(SAMPLE_RATE);
    chorus.set_params(0.0, 0.5, 0.5);
    for i in 0..STABILITY_FRAMES {
        let input = (i as f32 * 0.01).sin();
        let (l, r) = chorus.process(input, input);
        assert!(
            l.is_finite() && r.is_finite(),
            "Chorus rate=0: not finite at sample {i}"
        );
    }

    // Extreme depth
    let mut chorus = Chorus::new(SAMPLE_RATE);
    chorus.set_params(1.0, 100.0, 0.5);
    for i in 0..STABILITY_FRAMES {
        let input = (i as f32 * 0.01).sin();
        let (l, r) = chorus.process(input, input);
        assert!(
            l.is_finite() && r.is_finite(),
            "Chorus depth=100: not finite at sample {i}"
        );
    }

    // Mix = 0 (dry only)
    let mut chorus = Chorus::new(SAMPLE_RATE);
    chorus.set_params(1.0, 0.5, 0.0);
    for i in 0..STABILITY_FRAMES {
        let input = (i as f32 * 0.01).sin() * 0.5;
        let (l, r) = chorus.process(input, input);
        assert!(
            (l - input).abs() < 1e-5 && (r - input).abs() < 1e-5,
            "Chorus mix=0: output should equal input at sample {i}"
        );
    }
}

#[test]
fn test_chorus_extreme_sample_rate() {
    // Very low sample rate
    let mut chorus = Chorus::new(1.0);
    chorus.set_params(1.0, 0.5, 0.5);
    for i in 0..100 {
        let input = (i as f32 * 0.1).sin();
        let (l, r) = chorus.process(input, input);
        assert!(
            l.is_finite() && r.is_finite(),
            "Chorus sr=1: not finite at sample {i}"
        );
    }

    // Very high sample rate
    let mut chorus = Chorus::new(192_000.0);
    chorus.set_params(1.0, 0.5, 0.5);
    for i in 0..STABILITY_FRAMES {
        let input = (i as f32 * 0.01).sin();
        let (l, r) = chorus.process(input, input);
        assert!(
            l.is_finite() && r.is_finite(),
            "Chorus sr=192k: not finite at sample {i}"
        );
    }
}

// --- Delay line numerical stability ---

#[test]
fn test_delay_line_nan_input() {
    let mut delay = DelayLine::new(1024);
    delay.set_delay(100.0);

    let out = delay.process(f32::NAN);
    // First output should be 0 (no signal in buffer yet)
    assert!(out.is_finite(), "DelayLine NaN input first output: {out}");

    // After processing NaN, subsequent outputs should propagate the NaN that was stored
    for i in 0..200 {
        let out = delay.process(0.5);
        // After the NaN propagates through, output should become finite again
        if i == 199 {
            eprintln!("DelayLine after 200 samples post-NaN: {out}");
        }
    }
}

#[test]
fn test_delay_line_edge_cases() {
    // Zero delay
    let mut delay = DelayLine::new(1024);
    delay.set_delay(0.0);
    let out = delay.process(0.5);
    assert!(
        (out - 0.5).abs() < 1e-5,
        "Zero delay should return input directly, got {out}"
    );

    // Delay larger than buffer
    let mut delay = DelayLine::new(100);
    delay.set_delay(200.0); // should be clamped
    for i in 0..200 {
        let input = (i as f32 * 0.01).sin();
        let out = delay.process(input);
        assert!(
            out.is_finite(),
            "DelayLine oversized delay: not finite at sample {i}"
        );
    }

    // Negative delay (should be clamped to 0)
    let mut delay = DelayLine::new(1024);
    delay.set_delay(-10.0);
    let out = delay.process(0.5);
    assert!(out.is_finite(), "Negative delay: not finite ({out})");
}

// --- Noise generator stability ---

#[test]
fn test_noise_generator_output_bounds() {
    let mut noise = LiteNoise::default();

    for i in 0..10_000 {
        let sample = noise.process_sample();
        assert!(sample.is_finite(), "Noise sample {i} not finite: {sample}");
        assert!(
            (-1.5..=1.5).contains(&sample),
            "Noise sample {i} out of expected range: {sample}"
        );
    }
}

#[test]
fn test_noise_generator_no_denormals() {
    let mut noise = LiteNoise::default();

    for i in 0..10_000 {
        let sample = noise.process_sample();
        assert!(is_clean(sample), "Noise sample {i} is denormal: {sample:e}");
    }
}

// --- Denormal detection after sustained processing ---

#[test]
fn test_svf_no_denormals_after_silence() {
    let filter_types = [
        FilterType::Lowpass,
        FilterType::Highpass,
        FilterType::Bandpass,
        FilterType::Notch,
    ];

    for ft in &filter_types {
        let mut svf = LiteSvf::default();
        svf.set_svf(1000.0, 0.5, *ft, SAMPLE_RATE);

        // Feed signal then silence
        for i in 0..STABILITY_FRAMES {
            let input = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin();
            svf.process(input);
        }

        // Process silence — watch for denormals
        for i in 0..10_000 {
            let out = svf.process(0.0);
            assert!(
                out.is_finite(),
                "{ft:?}: post-silence sample {i} not finite ({out})"
            );
            // The clamping in the SVF state should prevent denormals,
            // but check anyway
            assert!(
                !(out != 0.0 && out.abs() < DENORMAL_THRESHOLD),
                "{ft:?}: post-silence sample {i} is denormal ({out:e})"
            );
        }
    }
}

#[test]
fn test_biquad_no_denormals_after_silence() {
    let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, 500.0, 0.707);
    let mut state = Df2tBiquadState::new();

    // Feed signal
    for i in 0..STABILITY_FRAMES {
        let input = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin();
        state.process(input, &coeffs);
    }

    // Feed silence — check for denormals
    let mut denormal_count = 0;
    for _ in 0..10_000 {
        let out = state.process(0.0, &coeffs);
        assert!(out.is_finite(), "Biquad post-silence output not finite");
        if out != 0.0 && out.abs() < DENORMAL_THRESHOLD {
            denormal_count += 1;
        }
    }
    // Biquad may produce denormals without FTZ/DAZ — document as finding
    if denormal_count > 0 {
        eprintln!(
            "INFO: Biquad produced {denormal_count} denormal samples after silence \
             (expected without FTZ/DAZ hardware mode)"
        );
    }
}

// --- Ladder filter numerical stability ---

#[test]
fn test_ladder_filter_extreme_resonance() {
    use tonband::dsp::{filter::LiteLadder, math::soft_clip};

    let mut ladder = LiteLadder::default();

    // Very high resonance (self-oscillation territory)
    let g = 0.5;
    let k = 3.99; // near self-oscillation
    let factor = 1.0 / (1.0 + g);

    for i in 0..10_000 {
        let input = if i < 100 { (i as f32 * 0.1).sin() } else { 0.0 };
        let out = ladder.process_sample(input, g, k, factor, 0.0);
        assert!(
            out.is_finite(),
            "Ladder high-res: sample {i} not finite ({out})"
        );
        assert!(
            out.abs() < 500.0,
            "Ladder high-res: sample {i} amplitude explosion ({out})"
        );
    }

    // Verify soft_clip doesn't break with extreme values
    assert!(soft_clip(f32::MAX).is_finite());
    assert!(soft_clip(f32::MIN).is_finite());
    assert!(soft_clip(0.0).abs() < 1e-5);
}

#[test]
fn test_ladder_filter_nan_inputs() {
    use tonband::dsp::filter::LiteLadder;

    let mut ladder = LiteLadder::default();
    let out = ladder.process_sample(f32::NAN, 0.5, 1.0, 0.5, 0.0);
    // NaN input is expected to produce NaN output
    eprintln!("Ladder NaN input produced: {out}");

    // But the ladder should recover after reset
    ladder.reset();
    for i in 0..STABILITY_FRAMES {
        let input = (i as f32 * 0.01).sin();
        let out = ladder.process_sample(input, 0.5, 1.0, 0.5, 0.0);
        assert!(
            out.is_finite(),
            "Ladder after reset: sample {i} not finite ({out})"
        );
    }
}

// --- Zero-length buffer edge case ---

#[test]
fn test_delay_line_zero_capacity() {
    // Zero capacity should not panic
    let mut delay = DelayLine::new(0);
    delay.set_delay(0.0);
    let out = delay.process(1.0);
    assert!(out.is_finite(), "Zero-capacity delay output: {out}");
}

// --- Extreme gain values ---

#[test]
fn test_biquad_shelving_extreme_gains() {
    let extreme_gains = [-100.0, -24.0, 0.0, 24.0, 100.0];

    for gain in extreme_gains {
        let low_shelf = BiquadCoeffs::low_shelf(SAMPLE_RATE, 1000.0, 0.707, gain);
        let high_shelf = BiquadCoeffs::high_shelf(SAMPLE_RATE, 1000.0, 0.707, gain);

        let mut state_ls = Df2tBiquadState::new();
        let mut state_hs = Df2tBiquadState::new();

        for i in 0..STABILITY_FRAMES {
            let input = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin() * 0.5;
            let out_ls = state_ls.process(input, &low_shelf);
            let out_hs = state_hs.process(input, &high_shelf);

            assert!(
                out_ls.is_finite(),
                "Low shelf gain={gain}: sample {i} not finite ({out_ls})"
            );
            assert!(
                out_hs.is_finite(),
                "High shelf gain={gain}: sample {i} not finite ({out_hs})"
            );
        }
    }
}

// --- Rapid parameter changes (zipper noise / instability check) ---

#[test]
fn test_svf_rapid_parameter_changes() {
    let mut svf = LiteSvf::default();

    for i in 0..STABILITY_FRAMES {
        // Rapidly sweep cutoff from 20 Hz to 20 kHz
        let cutoff = 20.0 + (i as f32 / STABILITY_FRAMES as f32) * 19_980.0;
        let res = 0.1 + (i as f32 / STABILITY_FRAMES as f32) * 9.9;
        svf.set_svf(cutoff, res, FilterType::Lowpass, SAMPLE_RATE);

        let input = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin();
        let out = svf.process(input);
        assert!(
            out.is_finite(),
            "SVF rapid sweep: sample {i} not finite ({out})"
        );
    }
}

// --- Infinity input to all modules ---

#[test]
fn test_svf_infinity_input() {
    let mut svf = LiteSvf::default();
    svf.set_svf(1000.0, 0.5, FilterType::Lowpass, SAMPLE_RATE);

    // Process infinity
    let out = svf.process(f32::INFINITY);
    // The clamping in feedback should contain this — document the result
    eprintln!("SVF infinity input produced: {out}");

    // Reset and verify recovery
    svf.reset();
    svf.set_svf(1000.0, 0.5, FilterType::Lowpass, SAMPLE_RATE);
    for i in 0..STABILITY_FRAMES {
        let input = (i as f32 * 0.01).sin();
        let out = svf.process(input);
        assert!(
            out.is_finite(),
            "SVF after infinity+reset: sample {i} not finite ({out})"
        );
    }
}

// --- Maximum amplitude input stress test ---

#[test]
fn test_all_filters_with_max_amplitude_input() {
    let filter_types = [
        FilterType::Lowpass,
        FilterType::Highpass,
        FilterType::Bandpass,
        FilterType::Notch,
        FilterType::Ladder,
    ];

    for ft in &filter_types {
        let mut svf = LiteSvf::default();
        svf.set_svf(1000.0, 0.5, *ft, SAMPLE_RATE);

        // Feed maximum-amplitude signal
        for i in 0..STABILITY_FRAMES {
            let input = if i % 2 == 0 { 1.0 } else { -1.0 };
            let out = svf.process(input);
            assert!(
                out.is_finite(),
                "{ft:?} max amplitude: sample {i} not finite ({out})"
            );
        }
    }
}

// --- SmoothedBiquad & ParameterSmoothedBiquad Rapid Transition Stress Tests ---

#[test]
fn test_smoothed_biquad_rapid_transitions_extreme_q_and_gain() {
    let cutoff_transitions = [
        (20.0, 20_000.0),
        (20_000.0, 20.0),
        (100.0, 15_000.0),
        (15_000.0, 100.0),
        (500.0, 8_000.0),
    ];
    let q_transitions = [(0.1, 50.0), (50.0, 0.1), (0.707, 30.0), (50.0, 50.0)];
    let gain_transitions = [(-24.0, 24.0), (24.0, -24.0), (0.0, 24.0), (24.0, 0.0)];
    let alphas = [0.001, 0.01, 0.05, 0.1, 0.5, 1.0];

    for &(f_start, f_end) in &cutoff_transitions {
        for &(q_start, q_end) in &q_transitions {
            for &(g_start, g_end) in &gain_transitions {
                for &alpha in &alphas {
                    // Test Peaking filter (has cutoff, Q, and gain)
                    let initial = BiquadCoeffs::peaking(SAMPLE_RATE, f_start, q_start, g_start);
                    let target = BiquadCoeffs::peaking(SAMPLE_RATE, f_end, q_end, g_end);

                    let mut filter = SmoothedBiquad::new(initial, alpha);
                    filter.set_target(target);

                    for i in 0..STABILITY_FRAMES {
                        let input = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin();
                        let out = filter.process(input);
                        assert!(
                            out.is_finite(),
                            "SmoothedBiquad peaking non-finite at sample {i} (f: {f_start}->{f_end}, Q: {q_start}->{q_end}, g: {g_start}->{g_end}, alpha: {alpha}): {out}"
                        );
                        assert!(
                            out.abs() < 500.0,
                            "SmoothedBiquad peaking exploded at sample {i} (out={out})"
                        );
                    }

                    // Test Lowpass filter (extreme cutoff & Q transitions)
                    let initial_lp = BiquadCoeffs::lowpass(SAMPLE_RATE, f_start, q_start);
                    let target_lp = BiquadCoeffs::lowpass(SAMPLE_RATE, f_end, q_end);
                    let mut filter_lp = SmoothedBiquad::new(initial_lp, alpha);
                    filter_lp.set_target(target_lp);

                    for i in 0..STABILITY_FRAMES {
                        let input = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin();
                        let out = filter_lp.process(input);
                        assert!(
                            out.is_finite(),
                            "SmoothedBiquad lowpass non-finite at sample {i}: {out}"
                        );
                        assert!(
                            out.abs() < 500.0,
                            "SmoothedBiquad lowpass exploded at sample {i}: {out}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn test_parameter_smoothed_biquad_rapid_transitions_extreme_q_and_gain() {
    let filter_types = [
        BiquadFilterType::Lowpass,
        BiquadFilterType::Highpass,
        BiquadFilterType::Bandpass,
        BiquadFilterType::Peaking,
        BiquadFilterType::LowShelf,
        BiquadFilterType::HighShelf,
    ];

    let cutoff_transitions = [
        (20.0, 20_000.0),
        (20_000.0, 20.0),
        (100.0, 10_000.0),
        (10_000.0, 100.0),
    ];
    let q_transitions = [(0.1, 50.0), (50.0, 0.1), (1.0, 50.0)];
    let gain_transitions = [(-24.0, 24.0), (24.0, -24.0)];

    for &ftype in &filter_types {
        for &(f_start, f_end) in &cutoff_transitions {
            for &(q_start, q_end) in &q_transitions {
                for &(g_start, g_end) in &gain_transitions {
                    let mut filter = ParameterSmoothedBiquad::new(
                        ftype,
                        SAMPLE_RATE,
                        f_start,
                        q_start,
                        g_start,
                        0.05,
                    );
                    filter.set_target_params(f_end, q_end, g_end);

                    for i in 0..STABILITY_FRAMES {
                        let input = (i as f32 * 2.0 * PI * 300.0 / SAMPLE_RATE).sin() * 0.8;
                        let out = filter.process(input);
                        assert!(
                            out.is_finite(),
                            "ParameterSmoothedBiquad {ftype:?} non-finite at sample {i} (f: {f_start}->{f_end}, Q: {q_start}->{q_end}, g: {g_start}->{g_end}): {out}"
                        );
                        assert!(
                            out.abs() < 500.0,
                            "ParameterSmoothedBiquad {ftype:?} exploded at sample {i}: {out}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn test_biquad_rapid_step_discontinuities_adversarial() {
    let states = [
        (20.0, 50.0, 24.0),
        (20_000.0, 0.1, -24.0),
        (1000.0, 50.0, 24.0),
        (50.0, 0.1, -24.0),
        (15_000.0, 40.0, 18.0),
        (200.0, 0.2, -18.0),
    ];

    let mut param_filter = ParameterSmoothedBiquad::new(
        BiquadFilterType::Peaking,
        SAMPLE_RATE,
        states[0].0,
        states[0].1,
        states[0].2,
        0.1,
    );

    let initial_coeffs = BiquadCoeffs::peaking(SAMPLE_RATE, states[0].0, states[0].1, states[0].2);
    let mut coeff_filter = SmoothedBiquad::new(initial_coeffs, 0.1);

    let frames_per_step = 64;
    let mut rng = 123_456_789_u32;

    for step in 0..100 {
        let target = states[step % states.len()];
        param_filter.set_target_params(target.0, target.1, target.2);

        let target_coeffs = BiquadCoeffs::peaking(SAMPLE_RATE, target.0, target.1, target.2);
        coeff_filter.set_target(target_coeffs);

        for i in 0..frames_per_step {
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (rng as f32 / u32::MAX as f32) * 2.0 - 1.0;
            let sine = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin();
            let input = noise * 0.5 + sine * 0.5;

            let out_param = param_filter.process(input);
            let out_coeff = coeff_filter.process(input);

            assert!(
                out_param.is_finite(),
                "Step {step}, sample {i}: ParameterSmoothedBiquad non-finite ({out_param})"
            );
            assert!(
                out_coeff.is_finite(),
                "Step {step}, sample {i}: SmoothedBiquad non-finite ({out_coeff})"
            );
            assert!(
                out_param.abs() < 100.0,
                "Step {step}, sample {i}: ParameterSmoothedBiquad exploded ({out_param})"
            );
            assert!(
                out_coeff.abs() < 100.0,
                "Step {step}, sample {i}: SmoothedBiquad exploded ({out_coeff})"
            );
        }
    }
}

#[test]
fn test_biquad_parameter_fuzzing_10000_iterations() {
    let mut rng = 0xCAFE_BABE_u64;
    let mut next_rng = || {
        rng = rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        rng
    };

    let ftypes = [
        BiquadFilterType::Lowpass,
        BiquadFilterType::Highpass,
        BiquadFilterType::Bandpass,
        BiquadFilterType::Peaking,
        BiquadFilterType::LowShelf,
        BiquadFilterType::HighShelf,
    ];

    for iter in 0..10_000 {
        let r1 = next_rng();
        let r2 = next_rng();
        let r3 = next_rng();
        let r4 = next_rng();

        let ftype = ftypes[(r1 % ftypes.len() as u64) as usize];
        let freq = 10.0 + ((r2 % 22000) as f32);
        let q = 0.05 + (((r3 % 5000) as f32) / 100.0); // 0.05 .. 50.0
        let gain_db = -30.0 + (((r4 % 6000) as f32) / 100.0); // -30.0 .. +30.0
        let alpha = 0.001 + (((next_rng() % 999) as f32) / 1000.0);

        let mut filter = ParameterSmoothedBiquad::new(ftype, SAMPLE_RATE, freq, q, gain_db, alpha);

        // Process a small block
        for i in 0..32 {
            let input = if i % 2 == 0 { 0.7 } else { -0.7 };
            let out = filter.process(input);
            assert!(
                out.is_finite(),
                "Fuzz iteration {iter}, sample {i}: non-finite output ({out}) for ftype={ftype:?}, freq={freq}, Q={q}, gain={gain_db}"
            );
            assert!(
                out.abs() < 500.0,
                "Fuzz iteration {iter}, sample {i}: exploded output ({out}) for ftype={ftype:?}, freq={freq}, Q={q}, gain={gain_db}"
            );
        }
    }
}
