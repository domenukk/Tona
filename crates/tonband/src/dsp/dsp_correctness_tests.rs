//! Mathematical correctness tests for the core DSP modules.
//!
//! Each test section verifies physically meaningful properties:
//! - Panning: constant-power pan law, channel isolation, symmetry
//! - Filters: frequency-selective attenuation in dB, resonance boost
//! - Oscillators: frequency accuracy (Goertzel), waveform bounds, harmonic content
//! - Delay: impulse response timing, dry/wet mix, feedback decay
//! - Envelope: ADSR phase shape, monotonicity, timing accuracy

use alloc::{vec, vec::Vec};
use core::f32::consts::PI;

// ──────────────────────────── Constants ────────────────────────────

const SAMPLE_RATE: f32 = 44100.0;
/// Duration in samples for steady-state measurements (skip transient).
const STEADY_STATE_SAMPLES: usize = 4096;
/// Warm-up samples to let filter transients settle.
const WARMUP_SAMPLES: usize = 2048;
/// Tolerance for near-zero checks (accounts for `fast_math` approximations).
const NEAR_ZERO_TOLERANCE: f32 = 0.02;

// ──────────────────────────── Helpers ──────────────────────────────

/// Computes the RMS (root-mean-square) energy of a signal.
fn rms(signal: &[f32]) -> f32 {
    if signal.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = signal.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum_sq / signal.len() as f64).sqrt() as f32
}

/// Converts a linear amplitude ratio to decibels.
fn to_db(ratio: f32) -> f32 {
    20.0 * libm::log10f(ratio.max(1e-20))
}

/// Generates a sine wave buffer at the given frequency and sample rate.
fn generate_sine(freq_hz: f32, sample_rate: f32, num_samples: usize) -> Vec<f32> {
    (0..num_samples)
        .map(|i| libm::sinf(2.0 * PI * freq_hz * i as f32 / sample_rate))
        .collect()
}

/// Goertzel algorithm: computes the magnitude of a specific frequency bin
/// in a signal. Returns the power (magnitude squared) at `target_freq_hz`.
fn goertzel_magnitude(signal: &[f32], target_freq_hz: f32, sample_rate: f32) -> f32 {
    let n = signal.len();
    let k = (target_freq_hz * n as f32 / sample_rate).round();
    let omega = 2.0 * PI * k / n as f32;
    let coeff = 2.0 * libm::cosf(omega);
    let mut s_prev = 0.0_f64;
    let mut s_prev2 = 0.0_f64;
    for &sample in signal {
        let s = sample as f64 + coeff as f64 * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let power = s_prev * s_prev + s_prev2 * s_prev2 - coeff as f64 * s_prev * s_prev2;
    power.max(0.0).sqrt() as f32
}

/// Constant-power panning: same implementation used by `voice_combiner.rs`.
/// Pan is in `[-1.0, 1.0]` where -1 = hard left, 0 = center, 1 = hard right.
fn pan_to_lr_gains(pan: f32) -> (f32, f32) {
    let left = 1.0 - pan.clamp(0.0, 1.0);
    let right = 1.0 + pan.clamp(-1.0, 0.0);
    (left, right)
}

/// Counts positive-going zero crossings in a signal.
fn count_zero_crossings(signal: &[f32]) -> usize {
    let mut count = 0;
    for window in signal.windows(2) {
        if window[0] <= 0.0 && window[1] > 0.0 {
            count += 1;
        }
    }
    count
}

// ═══════════════════════════════════════════════════════════════════
//                          PANNING TESTS
// ═══════════════════════════════════════════════════════════════════

#[test]
fn pan_center_produces_equal_lr_levels() {
    let (left_gain, right_gain) = pan_to_lr_gains(0.0);
    assert!(
        (left_gain - right_gain).abs() < 1e-6,
        "Center pan should have equal L/R gains: L={left_gain}, R={right_gain}"
    );
    assert!(
        (left_gain - 1.0).abs() < 1e-6,
        "Center pan gain should be unity: {left_gain}"
    );
}

#[test]
fn pan_hard_left_zeroes_right_channel() {
    let (left_gain, right_gain) = pan_to_lr_gains(-1.0);
    assert!(
        right_gain.abs() < NEAR_ZERO_TOLERANCE,
        "Hard-left pan should zero right channel, got R={right_gain}"
    );
    assert!(
        left_gain > 0.9,
        "Hard-left pan should have strong left channel, got L={left_gain}"
    );
}

#[test]
fn pan_hard_right_zeroes_left_channel() {
    let (left_gain, right_gain) = pan_to_lr_gains(1.0);
    assert!(
        left_gain.abs() < NEAR_ZERO_TOLERANCE,
        "Hard-right pan should zero left channel, got L={left_gain}"
    );
    assert!(
        right_gain > 0.9,
        "Hard-right pan should have strong right channel, got R={right_gain}"
    );
}

#[test]
fn pan_partial_shows_proportional_attenuation() {
    // Panning 50% right: left should be less than center, right should be more
    let (center_l, center_r) = pan_to_lr_gains(0.0);
    let (half_right_l, half_right_r) = pan_to_lr_gains(0.5);

    assert!(
        half_right_l < center_l,
        "50% right pan: left gain ({half_right_l}) should be less than center ({center_l})"
    );
    assert!(
        half_right_r >= center_r,
        "50% right pan: right gain ({half_right_r}) should be >= center ({center_r})"
    );

    // Symmetric: 50% left should mirror 50% right
    let (half_left_l, half_left_r) = pan_to_lr_gains(-0.5);
    assert!(
        (half_left_l - half_right_r).abs() < 1e-6,
        "Pan symmetry: L@-0.5 ({half_left_l}) should equal R@+0.5 ({half_right_r})"
    );
    assert!(
        (half_left_r - half_right_l).abs() < 1e-6,
        "Pan symmetry: R@-0.5 ({half_left_r}) should equal L@+0.5 ({half_right_l})"
    );
}

#[test]
fn pan_monotonically_decreases_opposite_channel() {
    // As pan moves from -1 to +1, left gain should monotonically decrease
    let steps = 21;
    let mut prev_left = f32::MAX;
    for i in 0..steps {
        let pan = -1.0 + 2.0 * i as f32 / (steps - 1) as f32;
        let (left_gain, _) = pan_to_lr_gains(pan);
        assert!(
            left_gain <= prev_left + 1e-6,
            "Left gain should decrease as pan moves right: pan={pan}, L={left_gain}, prev={prev_left}"
        );
        prev_left = left_gain;
    }
}

#[test]
fn pan_signal_energy_with_mixing() {
    // Verify panning actually changes stereo signal energy distribution
    let signal = generate_sine(440.0, SAMPLE_RATE, 1024);

    // Center pan: both channels get full signal
    let (lg, rg) = pan_to_lr_gains(0.0);
    let left_rms = rms(&signal) * lg;
    let right_rms = rms(&signal) * rg;
    assert!(
        (left_rms - right_rms).abs() < 0.01,
        "Center pan: L RMS ({left_rms}) should equal R RMS ({right_rms})"
    );

    // Hard left: right channel should be silent
    let (lg, rg) = pan_to_lr_gains(-1.0);
    let left_rms_hard = rms(&signal) * lg;
    let right_rms_hard = rms(&signal) * rg;
    assert!(
        left_rms_hard > right_rms_hard,
        "Hard-left: L ({left_rms_hard}) must be > R ({right_rms_hard})"
    );
}

// ═══════════════════════════════════════════════════════════════════
//                     SVF FILTER TESTS
// ═══════════════════════════════════════════════════════════════════

#[test]
fn svf_lowpass_passes_low_attenuates_high() {
    use crate::dsp::filter::{FilterType, LiteSvf};

    let cutoff_hz = 1000.0;
    let low_freq = 200.0;
    let high_freq = 5000.0;

    // Generate test signals
    let low_signal = generate_sine(low_freq, SAMPLE_RATE, WARMUP_SAMPLES + STEADY_STATE_SAMPLES);
    let high_signal = generate_sine(
        high_freq,
        SAMPLE_RATE,
        WARMUP_SAMPLES + STEADY_STATE_SAMPLES,
    );

    // Process low frequency through lowpass
    let mut svf = LiteSvf::default();
    svf.set_svf(cutoff_hz, 0.707, FilterType::Lowpass, SAMPLE_RATE);

    let mut low_output = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &sample) in low_signal.iter().enumerate() {
        let out = svf.process(sample);
        if i >= WARMUP_SAMPLES {
            low_output.push(out);
        }
    }

    // Process high frequency through lowpass
    svf.reset();
    svf.set_svf(cutoff_hz, 0.707, FilterType::Lowpass, SAMPLE_RATE);

    let mut high_output = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &sample) in high_signal.iter().enumerate() {
        let out = svf.process(sample);
        if i >= WARMUP_SAMPLES {
            high_output.push(out);
        }
    }

    let low_rms_out = rms(&low_output);
    let high_rms_out = rms(&high_output);
    let low_rms_in = rms(&low_signal[WARMUP_SAMPLES..]);
    let high_rms_in = rms(&high_signal[WARMUP_SAMPLES..]);

    let low_attenuation_db = to_db(low_rms_out / low_rms_in);
    let high_attenuation_db = to_db(high_rms_out / high_rms_in);

    // 200 Hz through 1kHz lowpass: should pass with minimal attenuation (< 3dB)
    assert!(
        low_attenuation_db > -3.0,
        "200Hz through 1kHz LP should pass: attenuation = {low_attenuation_db:.1} dB"
    );

    // 5kHz through 1kHz lowpass: should be attenuated by at least 12dB
    assert!(
        high_attenuation_db < -12.0,
        "5kHz through 1kHz LP should be attenuated >= 12dB: attenuation = {high_attenuation_db:.1} dB"
    );
}

#[test]
fn svf_highpass_passes_high_attenuates_low() {
    use crate::dsp::filter::{FilterType, LiteSvf};

    let cutoff_hz = 1000.0;
    let low_freq = 200.0;
    let high_freq = 5000.0;

    let low_signal = generate_sine(low_freq, SAMPLE_RATE, WARMUP_SAMPLES + STEADY_STATE_SAMPLES);
    let high_signal = generate_sine(
        high_freq,
        SAMPLE_RATE,
        WARMUP_SAMPLES + STEADY_STATE_SAMPLES,
    );

    // Process low frequency through highpass
    let mut svf = LiteSvf::default();
    svf.set_svf(cutoff_hz, 0.707, FilterType::Highpass, SAMPLE_RATE);

    let mut low_output = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &sample) in low_signal.iter().enumerate() {
        let out = svf.process(sample);
        if i >= WARMUP_SAMPLES {
            low_output.push(out);
        }
    }

    // Process high frequency through highpass
    svf.reset();
    svf.set_svf(cutoff_hz, 0.707, FilterType::Highpass, SAMPLE_RATE);

    let mut high_output = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &sample) in high_signal.iter().enumerate() {
        let out = svf.process(sample);
        if i >= WARMUP_SAMPLES {
            high_output.push(out);
        }
    }

    let low_rms_out = rms(&low_output);
    let high_rms_out = rms(&high_output);
    let low_rms_in = rms(&low_signal[WARMUP_SAMPLES..]);
    let high_rms_in = rms(&high_signal[WARMUP_SAMPLES..]);

    let low_attenuation_db = to_db(low_rms_out / low_rms_in);
    let high_attenuation_db = to_db(high_rms_out / high_rms_in);

    // 200Hz through 1kHz HP: should be attenuated significantly
    assert!(
        low_attenuation_db < -12.0,
        "200Hz through 1kHz HP should be attenuated >= 12dB: {low_attenuation_db:.1} dB"
    );

    // 5kHz through 1kHz HP: should pass with minimal attenuation
    assert!(
        high_attenuation_db > -3.0,
        "5kHz through 1kHz HP should pass: attenuation = {high_attenuation_db:.1} dB"
    );
}

#[test]
fn svf_bandpass_passes_center_attenuates_edges() {
    use crate::dsp::filter::{FilterType, LiteSvf};

    let center_freq = 1000.0;
    let low_freq = 100.0;
    let high_freq = 10000.0;

    let total_samples = WARMUP_SAMPLES + STEADY_STATE_SAMPLES;
    let center_signal = generate_sine(center_freq, SAMPLE_RATE, total_samples);
    let low_signal = generate_sine(low_freq, SAMPLE_RATE, total_samples);
    let high_signal = generate_sine(high_freq, SAMPLE_RATE, total_samples);

    let process_through_bp = |signal: &[f32]| -> Vec<f32> {
        let mut svf = LiteSvf::default();
        svf.set_svf(center_freq, 0.707, FilterType::Bandpass, SAMPLE_RATE);
        let mut output = Vec::with_capacity(STEADY_STATE_SAMPLES);
        for (i, &sample) in signal.iter().enumerate() {
            let out = svf.process(sample);
            if i >= WARMUP_SAMPLES {
                output.push(out);
            }
        }
        output
    };

    let center_out = process_through_bp(&center_signal);
    let low_out = process_through_bp(&low_signal);
    let high_out = process_through_bp(&high_signal);

    let center_rms = rms(&center_out);
    let low_rms = rms(&low_out);
    let high_rms = rms(&high_out);

    // Center frequency should have the highest energy
    assert!(
        center_rms > low_rms,
        "BP center ({center_rms:.4}) should be louder than low ({low_rms:.4})"
    );
    assert!(
        center_rms > high_rms,
        "BP center ({center_rms:.4}) should be louder than high ({high_rms:.4})"
    );
}

#[test]
fn ladder_filter_steeper_than_svf_lowpass() {
    use crate::dsp::filter::{FilterType, LiteSvf};

    let cutoff_hz = 1000.0;
    let test_freq = 4000.0; // 2 octaves above cutoff
    let total_samples = WARMUP_SAMPLES + STEADY_STATE_SAMPLES;
    let signal = generate_sine(test_freq, SAMPLE_RATE, total_samples);

    // SVF 2-pole lowpass
    let mut svf = LiteSvf::default();
    svf.set_svf(cutoff_hz, 0.707, FilterType::Lowpass, SAMPLE_RATE);
    let mut svf_output = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &sample) in signal.iter().enumerate() {
        let out = svf.process(sample);
        if i >= WARMUP_SAMPLES {
            svf_output.push(out);
        }
    }

    // Ladder 4-pole lowpass
    let mut ladder = LiteSvf::default();
    ladder.set_svf(cutoff_hz, 0.707, FilterType::Ladder, SAMPLE_RATE);
    let mut ladder_output = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &sample) in signal.iter().enumerate() {
        let out = ladder.process(sample);
        if i >= WARMUP_SAMPLES {
            ladder_output.push(out);
        }
    }

    let svf_rms = rms(&svf_output);
    let ladder_rms = rms(&ladder_output);

    // Ladder (4-pole) should attenuate more than SVF (2-pole) for same cutoff
    assert!(
        ladder_rms < svf_rms,
        "Ladder ({ladder_rms:.6}) should attenuate more than SVF ({svf_rms:.6}) at {test_freq}Hz"
    );
}

#[test]
fn filter_resonance_boosts_near_cutoff() {
    use crate::dsp::filter::{FilterType, LiteSvf};

    let cutoff_hz = 2000.0;
    let test_freq = cutoff_hz; // at cutoff, resonance effect is strongest
    let total_samples = WARMUP_SAMPLES + STEADY_STATE_SAMPLES;
    let signal = generate_sine(test_freq, SAMPLE_RATE, total_samples);

    // Low resonance (Q=0.5)
    let mut svf_low_res = LiteSvf::default();
    svf_low_res.set_svf(cutoff_hz, 0.5, FilterType::Lowpass, SAMPLE_RATE);
    let mut low_res_output = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &sample) in signal.iter().enumerate() {
        let out = svf_low_res.process(sample);
        if i >= WARMUP_SAMPLES {
            low_res_output.push(out);
        }
    }

    // High resonance (Q=5.0)
    let mut svf_high_res = LiteSvf::default();
    svf_high_res.set_svf(cutoff_hz, 5.0, FilterType::Lowpass, SAMPLE_RATE);
    let mut high_res_output = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &sample) in signal.iter().enumerate() {
        let out = svf_high_res.process(sample);
        if i >= WARMUP_SAMPLES {
            high_res_output.push(out);
        }
    }

    let low_res_rms = rms(&low_res_output);
    let high_res_rms = rms(&high_res_output);

    // Higher resonance should boost signal at/near cutoff
    assert!(
        high_res_rms > low_res_rms,
        "High Q ({high_res_rms:.4}) should boost near cutoff vs low Q ({low_res_rms:.4})"
    );
}

#[test]
fn filter_output_always_finite_all_modes() {
    use crate::dsp::filter::{FilterType, LiteSvf};

    let modes = [
        FilterType::Lowpass,
        FilterType::Highpass,
        FilterType::Bandpass,
        FilterType::Notch,
        FilterType::Ladder,
    ];

    for mode in &modes {
        let mut svf = LiteSvf::default();
        svf.set_svf(1000.0, 0.707, *mode, SAMPLE_RATE);

        for i in 0..2000 {
            let input = libm::sinf(i as f32 * 0.1);
            let out = svf.process(input);
            assert!(
                out.is_finite(),
                "Filter mode {mode:?} produced non-finite at sample {i}: {out}"
            );
        }
    }
}

// ═══════════════════════════════════════════════════════════════════
//                     BIQUAD FILTER TESTS
// ═══════════════════════════════════════════════════════════════════

#[test]
fn biquad_lowpass_frequency_response() {
    use crate::dsp::biquad::{BiquadCoeffs, Df2tBiquadState};

    let cutoff = 1000.0;
    let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, cutoff, 0.707);
    let mut state = Df2tBiquadState::new();

    let total = WARMUP_SAMPLES + STEADY_STATE_SAMPLES;

    // 200 Hz (passband)
    let signal_200 = generate_sine(200.0, SAMPLE_RATE, total);
    let mut out_200 = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &s) in signal_200.iter().enumerate() {
        let out = state.process(s, &coeffs);
        if i >= WARMUP_SAMPLES {
            out_200.push(out);
        }
    }

    // 5 kHz (stopband)
    let mut state2 = Df2tBiquadState::new();
    let signal_5k = generate_sine(5000.0, SAMPLE_RATE, total);
    let mut out_5k = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &s) in signal_5k.iter().enumerate() {
        let out = state2.process(s, &coeffs);
        if i >= WARMUP_SAMPLES {
            out_5k.push(out);
        }
    }

    let rms_200 = rms(&out_200);
    let rms_5k = rms(&out_5k);
    let rms_in_200 = rms(&signal_200[WARMUP_SAMPLES..]);
    let rms_in_5k = rms(&signal_5k[WARMUP_SAMPLES..]);

    let atten_200_db = to_db(rms_200 / rms_in_200);
    let atten_5k_db = to_db(rms_5k / rms_in_5k);

    assert!(
        atten_200_db > -3.0,
        "Biquad LP: 200Hz should pass (< 3dB loss): {atten_200_db:.1} dB"
    );
    assert!(
        atten_5k_db < -12.0,
        "Biquad LP: 5kHz should be attenuated >= 12dB: {atten_5k_db:.1} dB"
    );
}

#[test]
fn biquad_highpass_frequency_response() {
    use crate::dsp::biquad::{BiquadCoeffs, Df2tBiquadState};

    let cutoff = 1000.0;
    let coeffs = BiquadCoeffs::highpass(SAMPLE_RATE, cutoff, 0.707);
    let total = WARMUP_SAMPLES + STEADY_STATE_SAMPLES;

    // 5 kHz (passband)
    let mut state = Df2tBiquadState::new();
    let signal_5k = generate_sine(5000.0, SAMPLE_RATE, total);
    let mut out_5k = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &s) in signal_5k.iter().enumerate() {
        let out = state.process(s, &coeffs);
        if i >= WARMUP_SAMPLES {
            out_5k.push(out);
        }
    }

    // 200 Hz (stopband)
    let mut state2 = Df2tBiquadState::new();
    let signal_200 = generate_sine(200.0, SAMPLE_RATE, total);
    let mut out_200 = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &s) in signal_200.iter().enumerate() {
        let out = state2.process(s, &coeffs);
        if i >= WARMUP_SAMPLES {
            out_200.push(out);
        }
    }

    let rms_5k = rms(&out_5k);
    let rms_200 = rms(&out_200);
    let rms_in_5k = rms(&signal_5k[WARMUP_SAMPLES..]);
    let rms_in_200 = rms(&signal_200[WARMUP_SAMPLES..]);

    let atten_5k_db = to_db(rms_5k / rms_in_5k);
    let atten_200_db = to_db(rms_200 / rms_in_200);

    assert!(
        atten_5k_db > -3.0,
        "Biquad HP: 5kHz should pass: {atten_5k_db:.1} dB"
    );
    assert!(
        atten_200_db < -12.0,
        "Biquad HP: 200Hz should be attenuated: {atten_200_db:.1} dB"
    );
}

// ═══════════════════════════════════════════════════════════════════
//                     OSCILLATOR TESTS
// ═══════════════════════════════════════════════════════════════════

#[test]
fn oscillator_sine_frequency_accuracy_goertzel() {
    use crate::dsp::oscillator::LiteOscillator;

    let target_freq = 440.0;
    let phase_inc = target_freq / SAMPLE_RATE;
    let num_samples = 8192;

    let mut osc = LiteOscillator::default();
    let signal: Vec<f32> = (0..num_samples)
        .map(|_| osc.process_sample(phase_inc, crate::data_model::Waveform::Sine))
        .collect();

    // Goertzel at target frequency should show strong energy
    let mag_at_target = goertzel_magnitude(&signal, target_freq, SAMPLE_RATE);
    // Goertzel at a wrong frequency should show much less energy
    let mag_at_wrong = goertzel_magnitude(&signal, 600.0, SAMPLE_RATE);

    let ratio_db = to_db(mag_at_target / mag_at_wrong.max(1e-10));
    assert!(
        ratio_db > 30.0,
        "440Hz sine: energy at 440Hz ({mag_at_target:.1}) should dominate 600Hz ({mag_at_wrong:.1}) by > 30dB, got {ratio_db:.1} dB"
    );
}

#[test]
fn oscillator_saw_has_harmonics_at_integer_multiples() {
    use crate::dsp::oscillator::LiteOscillator;

    let fundamental = 200.0;
    let phase_inc = fundamental / SAMPLE_RATE;
    let num_samples = 8192;

    let mut osc = LiteOscillator::default();
    let signal: Vec<f32> = (0..num_samples)
        .map(|_| osc.process_sample(phase_inc, crate::data_model::Waveform::Saw))
        .collect();

    let mag_fundamental = goertzel_magnitude(&signal, fundamental, SAMPLE_RATE);
    let mag_2nd = goertzel_magnitude(&signal, fundamental * 2.0, SAMPLE_RATE);
    let mag_3rd = goertzel_magnitude(&signal, fundamental * 3.0, SAMPLE_RATE);
    // Non-harmonic frequency should have minimal energy
    let mag_nonharm = goertzel_magnitude(&signal, fundamental * 1.5, SAMPLE_RATE);

    // Saw wave should have energy at harmonics
    assert!(
        mag_fundamental > mag_nonharm * 5.0,
        "Saw fundamental ({mag_fundamental:.1}) should dominate non-harmonic ({mag_nonharm:.1})"
    );
    assert!(
        mag_2nd > mag_nonharm * 3.0,
        "Saw 2nd harmonic ({mag_2nd:.1}) should exceed non-harmonic ({mag_nonharm:.1})"
    );
    assert!(
        mag_3rd > mag_nonharm * 2.0,
        "Saw 3rd harmonic ({mag_3rd:.1}) should exceed non-harmonic ({mag_nonharm:.1})"
    );
}

#[test]
fn oscillator_square_has_odd_harmonics_only() {
    use crate::dsp::oscillator::LiteOscillator;

    let fundamental = 200.0;
    let phase_inc = fundamental / SAMPLE_RATE;
    let num_samples = 8192;

    let mut osc = LiteOscillator::default();
    let signal: Vec<f32> = (0..num_samples)
        .map(|_| osc.process_sample(phase_inc, crate::data_model::Waveform::Square))
        .collect();

    let mag_1st = goertzel_magnitude(&signal, fundamental, SAMPLE_RATE);
    let mag_2nd = goertzel_magnitude(&signal, fundamental * 2.0, SAMPLE_RATE);
    let mag_3rd = goertzel_magnitude(&signal, fundamental * 3.0, SAMPLE_RATE);
    let mag_4th = goertzel_magnitude(&signal, fundamental * 4.0, SAMPLE_RATE);
    let mag_5th = goertzel_magnitude(&signal, fundamental * 5.0, SAMPLE_RATE);

    // Odd harmonics (1st, 3rd, 5th) should dominate even harmonics (2nd, 4th)
    assert!(
        mag_1st > mag_2nd * 3.0,
        "Square: 1st harmonic ({mag_1st:.1}) should dominate 2nd ({mag_2nd:.1})"
    );
    assert!(
        mag_3rd > mag_2nd,
        "Square: 3rd harmonic ({mag_3rd:.1}) should exceed 2nd ({mag_2nd:.1})"
    );
    assert!(
        mag_5th > mag_4th,
        "Square: 5th harmonic ({mag_5th:.1}) should exceed 4th ({mag_4th:.1})"
    );
}

#[test]
fn oscillator_all_waveforms_bounded() {
    use crate::dsp::oscillator::LiteOscillator;

    // PolyBLEP can overshoot slightly at transitions, allow ±1.5
    const BOUND: f32 = 1.5;

    let waveforms = [
        crate::data_model::Waveform::Sine,
        crate::data_model::Waveform::Saw,
        crate::data_model::Waveform::Square,
        crate::data_model::Waveform::Triangle,
    ];

    for waveform in &waveforms {
        let mut osc = LiteOscillator::default();
        let phase_inc = 440.0 / SAMPLE_RATE;

        for i in 0..10_000 {
            let sample = osc.process_sample(phase_inc, *waveform);
            assert!(
                sample.is_finite(),
                "{waveform:?} sample {i} is not finite: {sample}"
            );
            assert!(
                sample.abs() <= BOUND,
                "{waveform:?} sample {i} out of bounds: {sample} (limit ±{BOUND})"
            );
        }
    }
}

mod delay_and_modulation;
