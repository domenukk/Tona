//! DSP precision audit tests.
//! Verifies oscillator frequency (±1 Hz), filter cutoff (±0.5 dB), delay timing
//! (sample-accurate), gain staging (±0.001), and edge cases (NaN/inf/denormals).

use core::f32::consts::PI;

use tonband::{
    data_model::Waveform,
    dsp::{
        biquad::{BiquadCoeffs, Df2tBiquadState},
        delay::DelayLine,
        filter::{FilterType, LiteSvf},
        oscillator::LiteOscillator,
    },
};

// --- Constants ---

const SAMPLE_RATE: f32 = 44_100.0;

/// Below this threshold a non-zero f32 is denormal and may cause CPU spikes.
const DENORMAL_THRESHOLD: f32 = 1.0e-30;

// --- Helper functions ---

/// Generate a sine wave buffer at the given frequency.
fn generate_sine(freq: f32, sample_rate: f32, num_samples: usize) -> Vec<f32> {
    (0..num_samples)
        .map(|i| (i as f32 * 2.0 * PI * freq / sample_rate).sin())
        .collect()
}

/// RMS power in dB.  Returns −200 dB for silence.
fn rms_db(buf: &[f32]) -> f64 {
    if buf.is_empty() {
        return -200.0;
    }
    let sum_sq: f64 = buf.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    let rms = (sum_sq / buf.len() as f64).sqrt();
    if rms < 1e-20 {
        return -200.0;
    }
    20.0 * rms.log10()
}

/// Measure frequency of a buffer via zero-crossing count (positive-going only).
fn measure_frequency_by_zero_crossings(buf: &[f32], sample_rate: f32) -> f64 {
    let mut crossings = 0u64;
    for i in 1..buf.len() {
        if buf[i - 1] < 0.0 && buf[i] >= 0.0 {
            crossings += 1;
        }
    }
    let duration = buf.len() as f64 / f64::from(sample_rate);
    crossings as f64 / duration
}

/// Check that a sample is finite and free of denormals.
fn assert_clean(sample: f32, context: &str, index: usize) {
    assert!(
        sample.is_finite(),
        "{context}: sample {index} is not finite ({sample})"
    );
    assert!(
        sample == 0.0 || sample.abs() >= DENORMAL_THRESHOLD,
        "{context}: sample {index} is denormal ({sample:e})"
    );
}

// --- 1. Oscillator precision ---

/// Verify sine oscillator is accurate to within 1 Hz at 440 Hz over 10 seconds.
#[test]
fn test_oscillator_440hz_within_1hz() {
    let freq = 440.0_f32;
    let duration_secs = 10.0;
    let num_samples = (SAMPLE_RATE * duration_secs) as usize;
    let phase_inc = freq / SAMPLE_RATE;

    let mut osc = LiteOscillator::default();
    let buf: Vec<f32> = (0..num_samples)
        .map(|_| osc.process_sample(phase_inc, Waveform::Sine))
        .collect();

    let measured = measure_frequency_by_zero_crossings(&buf, SAMPLE_RATE);
    let error_hz = (measured - f64::from(freq)).abs();

    // 1 Hz tolerance ≈ 3.9 cents, well within musical tuning precision.
    assert!(
        error_hz < 1.0,
        "440 Hz sine: measured {measured:.4} Hz, error {error_hz:.4} Hz (max 1.0 Hz)"
    );
}

/// Verify all waveforms at 440 Hz stay within 1 Hz accuracy.
#[test]
fn test_oscillator_all_waveforms_440hz_accuracy() {
    let waveforms = [
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::Triangle,
    ];
    let freq = 440.0_f32;
    let duration_secs = 5.0;
    let num_samples = (SAMPLE_RATE * duration_secs) as usize;
    let phase_inc = freq / SAMPLE_RATE;

    for wf in &waveforms {
        let mut osc = LiteOscillator::default();
        let buf: Vec<f32> = (0..num_samples)
            .map(|_| osc.process_sample(phase_inc, *wf))
            .collect();

        let measured = measure_frequency_by_zero_crossings(&buf, SAMPLE_RATE);
        let error_hz = (measured - f64::from(freq)).abs();

        assert!(
            error_hz < 1.0,
            "{wf:?} @ 440 Hz: measured {measured:.4} Hz, error {error_hz:.4} Hz (max 1.0 Hz)"
        );
    }
}

/// Verify oscillator phase continuity (max delta ≈ 2π×440/`44_100`, 10% margin).
#[test]
fn test_oscillator_phase_coherence_440hz() {
    let freq = 440.0_f32;
    let phase_inc = freq / SAMPLE_RATE;
    let mut osc = LiteOscillator::default();

    // 1 second of audio
    let num_samples = SAMPLE_RATE as usize;
    let mut prev = osc.process_sample(phase_inc, Waveform::Sine);
    let mut max_delta: f32 = 0.0;

    for _ in 1..num_samples {
        let cur = osc.process_sample(phase_inc, Waveform::Sine);
        let delta = (cur - prev).abs();
        max_delta = max_delta.max(delta);
        prev = cur;
    }

    // Theoretical max delta for a sine: 2π × freq / sample_rate.
    // Allow 10% margin for numerical accumulation.
    let theoretical_max = 2.0 * PI * freq / SAMPLE_RATE;
    let allowed = theoretical_max * 1.1;
    assert!(
        max_delta < allowed,
        "Phase discontinuity: max_delta={max_delta:.6}, allowed={allowed:.6} \
         (theoretical={theoretical_max:.6})"
    );
}

/// Verify oscillator amplitude is bounded to [−1.0, 1.0] (0.05 margin for `PolyBLEP` overshoot).
#[test]
fn test_oscillator_amplitude_precision() {
    let waveforms = [
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::Triangle,
    ];
    let freq = 440.0_f32;
    let phase_inc = freq / SAMPLE_RATE;
    let num_samples = (SAMPLE_RATE * 2.0) as usize; // 2 seconds

    for wf in &waveforms {
        let mut osc = LiteOscillator::default();
        let mut min_val = f32::MAX;
        let mut max_val = f32::MIN;

        for _ in 0..num_samples {
            let s = osc.process_sample(phase_inc, *wf);
            min_val = min_val.min(s);
            max_val = max_val.max(s);
        }

        // PolyBLEP saw/square can overshoot by a few percent at transitions.
        // 1.05 allows typical overshoot; catches gain errors > 5%.
        let amp_limit = 1.05;
        assert!(
            max_val <= amp_limit,
            "{wf:?}: max amplitude {max_val} exceeds {amp_limit}"
        );
        assert!(
            min_val >= -amp_limit,
            "{wf:?}: min amplitude {min_val} below -{amp_limit}"
        );
        // Signal should actually reach near full amplitude
        assert!(
            max_val > 0.9,
            "{wf:?}: max amplitude {max_val} is suspiciously low (expected > 0.9)"
        );
        assert!(
            min_val < -0.9,
            "{wf:?}: min amplitude {min_val} is suspiciously high (expected < -0.9)"
        );
    }
}

// --- 2. Filter precision (−3 dB cutoff verification) ---

const FILTER_SETTLING_SAMPLES: usize = 4410; // 100 ms at 44_100 Hz
const FILTER_MEASUREMENT_SAMPLES: usize = 44_100; // 1 second

/// Helper: measure filter attenuation at a given frequency.
fn measure_filter_attenuation(coeffs: &BiquadCoeffs, test_freq: f32) -> f64 {
    let total_samples = FILTER_SETTLING_SAMPLES + FILTER_MEASUREMENT_SAMPLES;
    let input = generate_sine(test_freq, SAMPLE_RATE, total_samples);
    let mut state = Df2tBiquadState::new();

    // Settle
    for &s in &input[..FILTER_SETTLING_SAMPLES] {
        state.process(s, coeffs);
    }

    // Measure
    let mut output = Vec::with_capacity(FILTER_MEASUREMENT_SAMPLES);
    for &s in &input[FILTER_SETTLING_SAMPLES..] {
        output.push(state.process(s, coeffs));
    }

    let input_db = rms_db(&input[FILTER_SETTLING_SAMPLES..]);
    let output_db = rms_db(&output);
    input_db - output_db
}

/// Verify Butterworth lowpass is −3.01 dB at cutoff within ±0.5 dB.
/// Tolerance accounts for bilinear transform warping (~0.1 dB) and RMS window effects.
#[test]
fn test_lowpass_minus_3db_at_cutoff_precise() {
    const BUTTERWORTH_3DB: f64 = 3.01;
    const TOLERANCE_DB: f64 = 0.5;

    let cutoff = 1000.0;
    let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, cutoff, 0.707);

    let attenuation = measure_filter_attenuation(&coeffs, cutoff);

    assert!(
        (attenuation - BUTTERWORTH_3DB).abs() < TOLERANCE_DB,
        "Lowpass at cutoff {cutoff} Hz: expected {BUTTERWORTH_3DB:.2} dB attenuation, \
         measured {attenuation:.2} dB (±{TOLERANCE_DB} dB tolerance)"
    );
}

/// Verify Butterworth highpass is −3.01 dB at cutoff within ±0.5 dB.
#[test]
fn test_highpass_minus_3db_at_cutoff_precise() {
    const BUTTERWORTH_3DB: f64 = 3.01;
    const TOLERANCE_DB: f64 = 0.5;

    let cutoff = 1000.0;
    let coeffs = BiquadCoeffs::highpass(SAMPLE_RATE, cutoff, 0.707);

    let attenuation = measure_filter_attenuation(&coeffs, cutoff);

    assert!(
        (attenuation - BUTTERWORTH_3DB).abs() < TOLERANCE_DB,
        "Highpass at cutoff {cutoff} Hz: expected {BUTTERWORTH_3DB:.2} dB attenuation, \
         measured {attenuation:.2} dB (±{TOLERANCE_DB} dB tolerance)"
    );
}

/// Verify SVF lowpass at cutoff within ±1.5 dB of −3 dB (wider tolerance for SVF topology).
#[test]
fn test_svf_lowpass_minus_3db_at_cutoff() {
    let cutoff = 1000.0;
    let mut svf = LiteSvf::default();
    svf.set_svf_q(cutoff, 0.707, FilterType::Lowpass, SAMPLE_RATE);

    let total_samples = FILTER_SETTLING_SAMPLES + FILTER_MEASUREMENT_SAMPLES;
    let input = generate_sine(cutoff, SAMPLE_RATE, total_samples);

    // Settle
    for &s in &input[..FILTER_SETTLING_SAMPLES] {
        svf.process(s);
    }

    let mut output = Vec::with_capacity(FILTER_MEASUREMENT_SAMPLES);
    for &s in &input[FILTER_SETTLING_SAMPLES..] {
        output.push(svf.process(s));
    }

    let input_db = rms_db(&input[FILTER_SETTLING_SAMPLES..]);
    let output_db = rms_db(&output);
    let attenuation = input_db - output_db;

    // SVF at Q=0.707 should be approximately −3 dB at cutoff.
    // The topology is different from biquad, so allow ±1.5 dB.
    assert!(
        attenuation > 1.5 && attenuation < 4.5,
        "SVF lowpass at cutoff: expected ~3 dB attenuation, got {attenuation:.2} dB"
    );
}

/// Verify filter stopband attenuation: lowpass at 10× cutoff should be > 30 dB.
#[test]
fn test_lowpass_stopband_attenuation() {
    let cutoff = 1000.0;
    let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, cutoff, 0.707);

    // 10× cutoff → 2nd-order = −40 dB/decade, expect ~40 dB attenuation.
    // Allow down to 30 dB to account for discrete-time effects near Nyquist.
    let attenuation = measure_filter_attenuation(&coeffs, cutoff * 10.0);

    assert!(
        attenuation > 30.0,
        "Lowpass stopband at 10× cutoff: expected > 30 dB, got {attenuation:.2} dB"
    );
}

// --- 3. Delay (sample-accurate timing) ---

/// Verify delay line returns input delayed by exactly N samples (bit-exact for integer delays).
#[test]
fn test_delay_sample_accurate_integer_timing() {
    let delay_samples = 100;
    let mut delay = DelayLine::new(1024);
    delay.set_delay(delay_samples as f32);

    // Feed an impulse at sample 0
    let total = delay_samples + 50;
    let mut output = Vec::with_capacity(total);

    for i in 0..total {
        let input = if i == 0 { 1.0 } else { 0.0 };
        output.push(delay.process(input));
    }

    // Samples 0..delay_samples−1 should be exactly 0.0 (buffer was empty).
    for (i, &s) in output.iter().enumerate().take(delay_samples) {
        // Tolerance: 0.0 exactly — integer delay with no interpolation should
        // produce zero for un-primed buffer positions.
        assert_eq!(
            s, 0.0,
            "Expected 0.0 at sample {i} (before delay tap), got {s}"
        );
    }

    // Impulse should appear at exactly delay_samples (1e-6 tolerance for float rounding).
    assert!(
        (output[delay_samples] - 1.0).abs() < 1e-6,
        "Expected impulse at sample {delay_samples}, got {}",
        output[delay_samples]
    );

    // Samples after the impulse should return to 0.0
    for (i, &s) in output.iter().enumerate().skip(delay_samples + 1) {
        assert!(
            s.abs() < 1e-6,
            "Expected ~0.0 at sample {i} (after impulse), got {s}"
        );
    }
}

/// Verify fractional delay interpolation: 50.5-sample delay splits impulse across samples 50–51.
#[test]
fn test_delay_fractional_sample_interpolation() {
    let delay_frac = 50.5_f32;
    let mut delay = DelayLine::new(1024);
    delay.set_delay(delay_frac);

    let total = 100;
    let mut output = Vec::with_capacity(total);
    for i in 0..total {
        let input = if i == 0 { 1.0 } else { 0.0 };
        output.push(delay.process(input));
    }

    // Energy should concentrate around samples 50–51 (linear interp ≈ 0.5 each).
    let peak_region_max = output[49..53].iter().fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(
        peak_region_max > 0.3,
        "Fractional delay: expected significant energy around sample 50–51, \
         peak was {peak_region_max}"
    );

    // No energy should leak far from the tap (< 1% of impulse).
    for &s in output.iter().take(45) {
        assert!(
            s.abs() < 0.01,
            "Fractional delay: unexpected energy far before tap"
        );
    }
    for &s in output.iter().skip(56) {
        assert!(
            s.abs() < 0.01,
            "Fractional delay: unexpected energy far after tap"
        );
    }
}

/// Verify zero-delay returns input immediately.
#[test]
fn test_delay_zero_returns_input() {
    let mut delay = DelayLine::new(1024);
    delay.set_delay(0.0);

    // With zero delay, the output should equal the input.
    // Tolerance: 1e-6 for floating-point identity.
    for i in 0..100 {
        let input = (i as f32 * 0.1).sin();
        let output = delay.process(input);
        assert!(
            (output - input).abs() < 1e-6,
            "Zero delay at sample {i}: expected {input}, got {output}"
        );
    }
}

// 4. Gain staging (precision to 0.001 / −60 dB).

/// Verify biquad lowpass preserves passband amplitude to within 0.1 dB.
/// Uses RMS comparison (not sample-by-sample) because filter introduces phase shift.
#[test]
fn test_filter_unity_gain_passband() {
    // Cutoff at 10 kHz, test signal at 100 Hz — well in the passband.
    let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, 10_000.0, 0.707);
    let mut state = Df2tBiquadState::new();

    let test_freq = 100.0;
    let settling = 4410; // 100 ms settling time
    let measure = 44_100; // 1 second measurement

    let total = settling + measure;
    let input = generate_sine(test_freq, SAMPLE_RATE, total);

    // Settle
    for &s in &input[..settling] {
        state.process(s, &coeffs);
    }

    // Measure
    let mut output = Vec::with_capacity(measure);
    for &s in &input[settling..] {
        output.push(state.process(s, &coeffs));
    }

    let input_db = rms_db(&input[settling..]);
    let output_db = rms_db(&output);
    let gain_error_db = (input_db - output_db).abs();

    // 0.1 dB tolerance: Butterworth at 10 kHz should pass 100 Hz with < 0.01 dB deviation.
    assert!(
        gain_error_db < 0.1,
        "Passband gain error: {gain_error_db:.4} dB (expected < 0.1 dB)"
    );
}

// 5. Edge cases (NaN, inf, denormals, zero-length buffers).

/// Verify oscillator produces clean output with zero phase increment.
#[test]
fn test_oscillator_zero_frequency_is_constant() {
    let mut osc = LiteOscillator::default();
    let mut output = Vec::with_capacity(1024);
    for _ in 0..1024 {
        output.push(osc.process_sample(0.0, Waveform::Sine));
    }

    let first = output[0];
    for (i, &s) in output.iter().enumerate().skip(1) {
        assert_clean(s, "zero-freq sine", i);
        // Zero phase increment → constant output.
        // Tolerance: exact (0.0) — no computation should change the value.
        assert!(
            (s - first).abs() < 1e-7,
            "Zero-freq sine: sample {i} = {s}, expected constant {first}"
        );
    }
}

/// Verify oscillator at Nyquist frequency (`phase_inc` = 0.5) doesn't explode.
#[test]
fn test_oscillator_at_nyquist() {
    let waveforms = [
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::Triangle,
    ];

    for wf in &waveforms {
        let mut osc = LiteOscillator::default();
        for i in 0..1024 {
            let s = osc.process_sample(0.5, *wf);
            assert_clean(s, &format!("{wf:?} at Nyquist"), i);
            assert!(
                s.abs() <= 1.1,
                "{wf:?} at Nyquist: sample {i} = {s} (amplitude explosion)"
            );
        }
    }
}

/// Verify filters produce clean output with NaN input (after reset).
#[test]
fn test_filter_recovers_from_nan_after_reset() {
    let filter_types = [
        FilterType::Lowpass,
        FilterType::Highpass,
        FilterType::Bandpass,
        FilterType::Notch,
    ];

    for ft in &filter_types {
        let mut svf = LiteSvf::default();
        svf.set_svf(1000.0, 0.5, *ft, SAMPLE_RATE);

        // Inject NaN (handled cleanly via NaN-immunity)
        assert!(
            svf.process(f32::NAN).is_finite(),
            "LiteSvf should remain finite when input is NaN"
        );

        // Reset and process normal input
        svf.reset();
        svf.set_svf(1000.0, 0.5, *ft, SAMPLE_RATE);

        for i in 0..512 {
            let input = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin();
            let output = svf.process(input);
            assert_clean(output, &format!("{ft:?} post-NaN reset"), i);
        }
    }
}

/// Verify delay line handles negative delay gracefully.
#[test]
fn test_delay_negative_delay_clamps() {
    let mut delay = DelayLine::new(1024);
    delay.set_delay(-10.0);

    for i in 0..100 {
        let input = (i as f32 * 0.1).sin();
        let output = delay.process(input);
        assert!(
            output.is_finite(),
            "Negative delay: sample {i} is not finite ({output})"
        );
    }
}

/// Verify delay line with capacity 0 doesn't panic.
#[test]
fn test_delay_zero_capacity() {
    let mut delay = DelayLine::new(0);
    delay.set_delay(0.0);
    let output = delay.process(1.0);
    assert!(
        output.is_finite(),
        "Zero-capacity delay: output is not finite ({output})"
    );
}

/// Verify SVF doesn't produce denormals after silence (critical for real-time: CPU spikes on x86).
#[test]
fn test_svf_no_denormals_after_signal_stops() {
    let mut svf = LiteSvf::default();
    svf.set_svf(1000.0, 0.5, FilterType::Lowpass, SAMPLE_RATE);

    // Feed 1 second of signal
    for i in 0..44100 {
        let input = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin();
        svf.process(input);
    }

    // Feed 10 seconds of silence — watch for denormals
    for i in 0..441_000 {
        let output = svf.process(0.0);
        assert!(
            output.is_finite(),
            "SVF post-silence: sample {i} is not finite"
        );
        assert!(
            output == 0.0 || output.abs() >= DENORMAL_THRESHOLD,
            "SVF post-silence: sample {i} is denormal ({output:e})"
        );
    }
}

/// Verify oscillator with extreme phase increments doesn't produce NaN/inf.
#[test]
fn test_oscillator_extreme_phase_increments() {
    let extreme_values = [
        (f32::MIN_POSITIVE, "MIN_POSITIVE"),
        (f32::MAX / 2.0, "MAX/2"),
        (1.0, "1.0 (full cycle per sample)"),
        (-0.5, "negative Nyquist"),
    ];

    for (phase_inc, label) in extreme_values {
        let mut osc = LiteOscillator::default();
        for i in 0..256 {
            let s = osc.process_sample(phase_inc, Waveform::Sine);
            assert!(
                s.is_finite(),
                "Oscillator phase_inc={label}: sample {i} is not finite ({s})"
            );
        }
    }
}

/// Verify biquad filter with extreme Q values produces finite output.
#[test]
fn test_biquad_extreme_q_stability() {
    let q_values = [0.001, 0.1, 0.707, 10.0, 100.0];

    for q in q_values {
        let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, 1000.0, q);
        let mut state = Df2tBiquadState::new();

        for i in 0..4096 {
            let input = (i as f32 * 2.0 * PI * 440.0 / SAMPLE_RATE).sin();
            let output = state.process(input, &coeffs);
            assert!(
                output.is_finite(),
                "Biquad Q={q}: sample {i} is not finite ({output})"
            );
        }
    }
}

/// Verify biquad −3 dB point across multiple cutoff frequencies (sweep test).
#[test]
fn test_biquad_cutoff_sweep_minus_3db() {
    // Test cutoffs with enough spectral resolution; high cutoffs warp due to bilinear transform.
    let cutoffs = [200.0, 500.0, 1000.0, 2000.0, 5000.0];

    for cutoff in cutoffs {
        let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, cutoff, 0.707);
        let attenuation = measure_filter_attenuation(&coeffs, cutoff);

        // Allow ±1.5 dB across the sweep.  Higher cutoffs deviate more from
        // the analog prototype due to frequency warping.
        assert!(
            (attenuation - 3.01).abs() < 1.5,
            "Lowpass sweep cutoff={cutoff}: expected ~3.01 dB, got {attenuation:.2} dB"
        );
    }
}
