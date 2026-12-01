//! Filter Frequency Response Tests
//!
//! Verifies that filter cutoff frequency response is correct within 1 dB at
//! the cutoff frequency. Uses swept sine / power measurement to validate
//! lowpass, highpass, bandpass, and notch filter types.

use core::f32::consts::PI;

use tonband::dsp::{
    biquad::{BiquadCoeffs, Df2tBiquadState},
    filter::{FilterType, LiteSvf},
};

/// Standard sample rate for tests.
const SAMPLE_RATE: f32 = 44_100.0;

/// Maximum allowed deviation from theoretical response at cutoff frequency.
/// A Butterworth filter should be −3.01 dB at cutoff; we allow ±1.0 dB
/// to account for discrete-time coefficient approximation at lower sample
/// rates while still catching gross implementation errors.
const MAX_CUTOFF_DEVIATION_DB: f32 = 1.0;

/// Number of samples for power measurement (must be long enough for accuracy).
const MEASUREMENT_SAMPLES: usize = 44_100; // 1 second

/// Settling samples to skip at start of measurement to allow filter transient to decay.
const SETTLING_SAMPLES: usize = 4410; // 100ms

/// Measures the RMS power of a signal in dB relative to a reference.
fn rms_db(buffer: &[f32]) -> f32 {
    if buffer.is_empty() {
        return f32::NEG_INFINITY;
    }
    let sum_sq: f64 = buffer.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    let rms = (sum_sq / buffer.len() as f64).sqrt();
    if rms < 1e-20 {
        return -200.0;
    }
    20.0 * (rms as f32).log10()
}

/// Generates a sine wave at a given frequency.
fn generate_sine(freq: f32, sample_rate: f32, num_samples: usize) -> Vec<f32> {
    (0..num_samples)
        .map(|i| (i as f32 * 2.0 * PI * freq / sample_rate).sin())
        .collect()
}

// --- Biquad lowpass filter response ---

#[test]
fn test_biquad_lowpass_response_at_cutoff() {
    const BUTTERWORTH_CUTOFF_DB: f32 = 3.01;

    let cutoff = 1000.0;
    let q = 0.707; // Butterworth
    let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, cutoff, q);
    let mut state = Df2tBiquadState::new();

    let input = generate_sine(cutoff, SAMPLE_RATE, MEASUREMENT_SAMPLES + SETTLING_SAMPLES);
    let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);

    // Process with settling time
    for &s in &input[..SETTLING_SAMPLES] {
        state.process(s, &coeffs);
    }
    for &s in &input[SETTLING_SAMPLES..] {
        output.push(state.process(s, &coeffs));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let output_power = rms_db(&output);
    let attenuation = input_power - output_power;

    // 2nd-order Butterworth: −3.01 dB at cutoff, allow ±1.0 dB tolerance.
    assert!(
        (attenuation - BUTTERWORTH_CUTOFF_DB).abs() < MAX_CUTOFF_DEVIATION_DB,
        "Lowpass at cutoff: expected ~-{BUTTERWORTH_CUTOFF_DB} dB, \
         got {attenuation:.2} dB attenuation \
         (input: {input_power:.2} dB, output: {output_power:.2} dB)",
    );
}

#[test]
fn test_biquad_lowpass_attenuates_high_frequencies() {
    let cutoff = 1000.0;
    let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, cutoff, 0.707);

    // Measure at 10x cutoff
    let test_freq = cutoff * 10.0;
    let mut state = Df2tBiquadState::new();
    let input = generate_sine(
        test_freq,
        SAMPLE_RATE,
        MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
    );

    for &s in &input[..SETTLING_SAMPLES] {
        state.process(s, &coeffs);
    }
    let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output.push(state.process(s, &coeffs));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let output_power = rms_db(&output);
    let attenuation = input_power - output_power;

    // At 10x cutoff, a 2nd-order lowpass should attenuate by ~40 dB
    assert!(
        attenuation > 20.0,
        "Lowpass at 10x cutoff: expected >20 dB attenuation, got {attenuation:.2} dB"
    );
}

#[test]
fn test_biquad_lowpass_passes_low_frequencies() {
    let cutoff = 1000.0;
    let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, cutoff, 0.707);

    // Measure well below cutoff
    let test_freq = cutoff / 10.0;
    let mut state = Df2tBiquadState::new();
    let input = generate_sine(
        test_freq,
        SAMPLE_RATE,
        MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
    );

    for &s in &input[..SETTLING_SAMPLES] {
        state.process(s, &coeffs);
    }
    let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output.push(state.process(s, &coeffs));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let output_power = rms_db(&output);
    let attenuation = input_power - output_power;

    // Well below cutoff, attenuation should be negligible (< 1 dB)
    assert!(
        attenuation.abs() < 1.0,
        "Lowpass at 0.1x cutoff: expected <1 dB change, got {attenuation:.2} dB"
    );
}

// --- Biquad highpass filter response ---

#[test]
fn test_biquad_highpass_response_at_cutoff() {
    const BUTTERWORTH_CUTOFF_DB: f32 = 3.01;

    let cutoff = 1000.0;
    let coeffs = BiquadCoeffs::highpass(SAMPLE_RATE, cutoff, 0.707);
    let mut state = Df2tBiquadState::new();

    let input = generate_sine(cutoff, SAMPLE_RATE, MEASUREMENT_SAMPLES + SETTLING_SAMPLES);

    for &s in &input[..SETTLING_SAMPLES] {
        state.process(s, &coeffs);
    }
    let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output.push(state.process(s, &coeffs));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let output_power = rms_db(&output);
    let attenuation = input_power - output_power;

    // At cutoff, a 2nd-order Butterworth highpass should attenuate by
    // exactly −3.01 dB — same as lowpass by symmetry.
    assert!(
        (attenuation - BUTTERWORTH_CUTOFF_DB).abs() < MAX_CUTOFF_DEVIATION_DB,
        "Highpass at cutoff: expected ~-{BUTTERWORTH_CUTOFF_DB} dB, \
         got {attenuation:.2} dB attenuation"
    );
}

#[test]
fn test_biquad_highpass_attenuates_low_frequencies() {
    let cutoff = 1000.0;
    let coeffs = BiquadCoeffs::highpass(SAMPLE_RATE, cutoff, 0.707);

    let test_freq = cutoff / 10.0;
    let mut state = Df2tBiquadState::new();
    let input = generate_sine(
        test_freq,
        SAMPLE_RATE,
        MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
    );

    for &s in &input[..SETTLING_SAMPLES] {
        state.process(s, &coeffs);
    }
    let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output.push(state.process(s, &coeffs));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let output_power = rms_db(&output);
    let attenuation = input_power - output_power;

    assert!(
        attenuation > 20.0,
        "Highpass at 0.1x cutoff: expected >20 dB attenuation, got {attenuation:.2} dB"
    );
}

#[test]
fn test_biquad_highpass_passes_high_frequencies() {
    let cutoff = 1000.0;
    let coeffs = BiquadCoeffs::highpass(SAMPLE_RATE, cutoff, 0.707);

    let test_freq = cutoff * 10.0;
    let mut state = Df2tBiquadState::new();
    let input = generate_sine(
        test_freq,
        SAMPLE_RATE,
        MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
    );

    for &s in &input[..SETTLING_SAMPLES] {
        state.process(s, &coeffs);
    }
    let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output.push(state.process(s, &coeffs));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let output_power = rms_db(&output);
    let attenuation = input_power - output_power;

    assert!(
        attenuation.abs() < 1.0,
        "Highpass at 10x cutoff: expected <1 dB change, got {attenuation:.2} dB"
    );
}

// --- Biquad bandpass filter response ---

#[test]
fn test_biquad_bandpass_response_at_center() {
    let center_freq = 1000.0;
    let coeffs = BiquadCoeffs::bandpass(SAMPLE_RATE, center_freq, 1.0);
    let mut state = Df2tBiquadState::new();

    let input = generate_sine(
        center_freq,
        SAMPLE_RATE,
        MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
    );

    for &s in &input[..SETTLING_SAMPLES] {
        state.process(s, &coeffs);
    }
    let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output.push(state.process(s, &coeffs));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let output_power = rms_db(&output);
    let deviation = (input_power - output_power).abs();

    // At center frequency, bandpass should pass signal with minimal attenuation
    assert!(
        deviation < MAX_CUTOFF_DEVIATION_DB,
        "Bandpass at center: expected near 0 dB, got {deviation:.2} dB deviation"
    );
}

#[test]
fn test_biquad_bandpass_attenuates_off_center() {
    let center_freq = 1000.0;
    let coeffs = BiquadCoeffs::bandpass(SAMPLE_RATE, center_freq, 1.0);

    // Test well below center
    let test_freq = center_freq / 10.0;
    let mut state = Df2tBiquadState::new();
    let input = generate_sine(
        test_freq,
        SAMPLE_RATE,
        MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
    );

    for &s in &input[..SETTLING_SAMPLES] {
        state.process(s, &coeffs);
    }
    let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output.push(state.process(s, &coeffs));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let output_power = rms_db(&output);
    let attenuation = input_power - output_power;

    assert!(
        attenuation > 10.0,
        "Bandpass at 0.1x center: expected >10 dB attenuation, got {attenuation:.2} dB"
    );
}

// --- SVF filter response tests ---

#[test]
fn test_svf_lowpass_response() {
    let cutoff = 1000.0;
    let mut svf = LiteSvf::default();
    svf.set_svf(cutoff, 0.707, FilterType::Lowpass, SAMPLE_RATE);

    // Test that signal well above cutoff is attenuated
    let test_freq = cutoff * 5.0;
    let input = generate_sine(
        test_freq,
        SAMPLE_RATE,
        MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
    );

    for &s in &input[..SETTLING_SAMPLES] {
        svf.process(s);
    }
    let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output.push(svf.process(s));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let output_power = rms_db(&output);
    let attenuation = input_power - output_power;

    assert!(
        attenuation > 10.0,
        "SVF lowpass at 5x cutoff: expected >10 dB attenuation, got {attenuation:.2} dB"
    );
}

#[test]
fn test_svf_highpass_response() {
    let cutoff = 1000.0;
    let mut svf = LiteSvf::default();
    svf.set_svf(cutoff, 0.707, FilterType::Highpass, SAMPLE_RATE);

    // Test that signal well below cutoff is attenuated
    let test_freq = cutoff / 5.0;
    let input = generate_sine(
        test_freq,
        SAMPLE_RATE,
        MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
    );

    for &s in &input[..SETTLING_SAMPLES] {
        svf.process(s);
    }
    let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output.push(svf.process(s));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let output_power = rms_db(&output);
    let attenuation = input_power - output_power;

    assert!(
        attenuation > 10.0,
        "SVF highpass at 0.2x cutoff: expected >10 dB attenuation, got {attenuation:.2} dB"
    );
}

#[test]
fn test_svf_bandpass_response() {
    let center = 1000.0;
    let mut svf = LiteSvf::default();
    svf.set_svf(center, 0.5, FilterType::Bandpass, SAMPLE_RATE);

    // At center frequency, signal should pass
    let input = generate_sine(center, SAMPLE_RATE, MEASUREMENT_SAMPLES + SETTLING_SAMPLES);

    for &s in &input[..SETTLING_SAMPLES] {
        svf.process(s);
    }
    let mut output_at_center = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output_at_center.push(svf.process(s));
    }

    // Off-center should be attenuated
    let mut svf2 = LiteSvf::default();
    svf2.set_svf(center, 0.5, FilterType::Bandpass, SAMPLE_RATE);
    let off_input = generate_sine(
        center * 10.0,
        SAMPLE_RATE,
        MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
    );

    for &s in &off_input[..SETTLING_SAMPLES] {
        svf2.process(s);
    }
    let mut output_off_center = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &off_input[SETTLING_SAMPLES..] {
        output_off_center.push(svf2.process(s));
    }

    let center_power = rms_db(&output_at_center);
    let off_center_power = rms_db(&output_off_center);

    assert!(
        center_power > off_center_power + 10.0,
        "SVF bandpass: center power ({center_power:.2} dB) should be significantly \
         higher than off-center ({off_center_power:.2} dB)"
    );
}

#[test]
fn test_svf_notch_response() {
    let notch_freq = 1000.0;
    let mut svf = LiteSvf::default();
    // Use moderate resonance that produces a clear notch
    svf.set_svf(notch_freq, 0.5, FilterType::Notch, SAMPLE_RATE);

    // At notch frequency, signal should be attenuated
    let input = generate_sine(
        notch_freq,
        SAMPLE_RATE,
        MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
    );

    for &s in &input[..SETTLING_SAMPLES] {
        svf.process(s);
    }
    let mut output_at_notch = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output_at_notch.push(svf.process(s));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let at_notch_power = rms_db(&output_at_notch);
    let notch_attenuation = input_power - at_notch_power;

    // The notch should attenuate the signal at the notch frequency
    assert!(
        notch_attenuation > 3.0,
        "SVF notch: at-notch attenuation ({notch_attenuation:.2} dB) should be > 3 dB"
    );

    // Signal well away from the notch should pass relatively unattenuated
    let mut svf2 = LiteSvf::default();
    svf2.set_svf(notch_freq, 0.5, FilterType::Notch, SAMPLE_RATE);
    // Use a very different frequency (100 Hz, well below the 1000 Hz notch)
    let away_input = generate_sine(100.0, SAMPLE_RATE, MEASUREMENT_SAMPLES + SETTLING_SAMPLES);

    for &s in &away_input[..SETTLING_SAMPLES] {
        svf2.process(s);
    }
    let mut output_away = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &away_input[SETTLING_SAMPLES..] {
        output_away.push(svf2.process(s));
    }

    let away_input_power = rms_db(&away_input[SETTLING_SAMPLES..]);
    let away_power = rms_db(&output_away);
    let away_attenuation = (away_input_power - away_power).abs();

    // Away from notch, signal should pass with minimal change (< 3 dB)
    assert!(
        away_attenuation < 3.0,
        "SVF notch: away-from-notch attenuation ({away_attenuation:.2} dB) should be < 3 dB"
    );
}

// --- SVF ladder filter response ---

#[test]
fn test_svf_ladder_lowpass_response() {
    let cutoff = 1000.0;
    let mut svf = LiteSvf::default();
    svf.set_svf(cutoff, 0.1, FilterType::Ladder, SAMPLE_RATE);

    // Signal above cutoff should be attenuated
    let test_freq = cutoff * 5.0;
    let input = generate_sine(
        test_freq,
        SAMPLE_RATE,
        MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
    );

    for &s in &input[..SETTLING_SAMPLES] {
        svf.process(s);
    }
    let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
    for &s in &input[SETTLING_SAMPLES..] {
        output.push(svf.process(s));
    }

    let input_power = rms_db(&input[SETTLING_SAMPLES..]);
    let output_power = rms_db(&output);
    let attenuation = input_power - output_power;

    assert!(
        attenuation > 5.0,
        "SVF ladder at 5x cutoff: expected >5 dB attenuation, got {attenuation:.2} dB"
    );
}

// --- Multi-cutoff sweep test ---

#[test]
fn test_biquad_lowpass_response_at_multiple_cutoffs() {
    let cutoffs = [100.0, 500.0, 1000.0, 5000.0, 10_000.0];

    for cutoff in cutoffs {
        let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, cutoff, 0.707);

        // Test: signal at 0.1x cutoff should pass
        let low_freq = (cutoff / 10.0).max(10.0);
        let mut state = Df2tBiquadState::new();
        let input = generate_sine(
            low_freq,
            SAMPLE_RATE,
            MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
        );

        for &s in &input[..SETTLING_SAMPLES] {
            state.process(s, &coeffs);
        }
        let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
        for &s in &input[SETTLING_SAMPLES..] {
            output.push(state.process(s, &coeffs));
        }

        let input_power = rms_db(&input[SETTLING_SAMPLES..]);
        let output_power = rms_db(&output);
        let change = (input_power - output_power).abs();

        assert!(
            change < 2.0,
            "Lowpass cutoff={cutoff}: signal at {low_freq} Hz changed by {change:.2} dB (expected <2 dB)"
        );

        // Test: signal at 10x cutoff should be attenuated
        let high_freq = (cutoff * 10.0).min(SAMPLE_RATE / 2.0 - 100.0);
        if high_freq > cutoff * 2.0 {
            let mut state = Df2tBiquadState::new();
            let input = generate_sine(
                high_freq,
                SAMPLE_RATE,
                MEASUREMENT_SAMPLES + SETTLING_SAMPLES,
            );

            for &s in &input[..SETTLING_SAMPLES] {
                state.process(s, &coeffs);
            }
            let mut output = Vec::with_capacity(MEASUREMENT_SAMPLES);
            for &s in &input[SETTLING_SAMPLES..] {
                output.push(state.process(s, &coeffs));
            }

            let input_power = rms_db(&input[SETTLING_SAMPLES..]);
            let output_power = rms_db(&output);
            let attenuation = input_power - output_power;

            assert!(
                attenuation > 10.0,
                "Lowpass cutoff={cutoff}: signal at {high_freq} Hz only attenuated \
                 by {attenuation:.2} dB (expected >10 dB)"
            );
        }
    }
}
