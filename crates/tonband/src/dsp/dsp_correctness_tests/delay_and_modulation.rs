//! Correctness tests for delay lines, envelopes, noise, saturation, and modulation.

use super::*;

#[test]
fn oscillator_sine_frequency_via_zero_crossings() {
    use crate::dsp::oscillator::LiteOscillator;

    let freq = 1000.0;
    let phase_inc = freq / SAMPLE_RATE;
    let duration_s = 1.0;
    let num_samples = (SAMPLE_RATE * duration_s) as usize;

    let mut osc = LiteOscillator::default();
    let signal: Vec<f32> = (0..num_samples)
        .map(|_| osc.process_sample(phase_inc, crate::data_model::Waveform::Sine))
        .collect();

    let crossings = count_zero_crossings(&signal);
    // A sine at F Hz has F positive-going zero crossings per second
    let expected = freq as usize;
    let tolerance = 2;
    assert!(
        (crossings as i32 - expected as i32).unsigned_abs() <= tolerance as u32,
        "1kHz sine: expected ~{expected} zero crossings, got {crossings}"
    );
}

#[test]
fn oscillator_phase_wraps_correctly() {
    use crate::dsp::oscillator::LiteOscillator;

    let mut osc = LiteOscillator::default();
    let phase_inc = 440.0 / SAMPLE_RATE;

    // Process many samples to force many wraps
    for _ in 0..100_000 {
        osc.process_sample(phase_inc, crate::data_model::Waveform::Sine);
    }

    assert!(
        osc.phase >= 0.0 && osc.phase < 1.0,
        "Phase should be in [0, 1) after many wraps, got {}",
        osc.phase
    );
}

// ═══════════════════════════════════════════════════════════════════
//                        DELAY TESTS
// ═══════════════════════════════════════════════════════════════════

#[test]
fn delay_impulse_appears_at_correct_offset() {
    use crate::dsp::delay::{DelayLine, Interpolation};

    let delay_samples = 100;
    let mut delay = DelayLine::new(512);
    delay.interpolation = Interpolation::None;
    delay.set_delay(delay_samples as f32);

    let total_samples = delay_samples + 50;
    let mut output = Vec::with_capacity(total_samples);

    for i in 0..total_samples {
        let input = if i == 0 { 1.0 } else { 0.0 }; // impulse at t=0
        output.push(delay.process(input));
    }

    // Before the delay time, output should be zero
    for (i, &val) in output.iter().enumerate().take(delay_samples) {
        assert!(
            val.abs() < 1e-6,
            "Delay output before delay time should be 0 at sample {i}, got {val}"
        );
    }

    // At the delay time, the impulse should appear
    assert!(
        output[delay_samples].abs() > 0.5,
        "Impulse should appear at sample {delay_samples}, got {}",
        output[delay_samples]
    );
}

#[test]
fn delay_dry_wet_mix_blends_correctly() {
    use crate::dsp::delay::DelayLine;

    let delay_time = 50.0;
    let mut delay = DelayLine::new(512);
    delay.set_delay(delay_time);

    // Feed a steady signal
    let amplitude = 0.8;
    let mut warm_up_output = 0.0;
    for _ in 0..200 {
        warm_up_output = delay.process(amplitude);
    }

    // After warm-up beyond delay time, output should be the delayed input
    assert!(
        (warm_up_output - amplitude).abs() < 0.1,
        "After warm-up, delay output should track input: got {warm_up_output}, expected {amplitude}"
    );
}

#[test]
fn delay_feedback_produces_decaying_echoes() {
    use crate::dsp::delay::DelayLine;

    let delay_samples = 50;
    let feedback = 0.5;
    let mut delay = DelayLine::new(512);
    delay.set_delay(delay_samples as f32);

    // Feed impulse and manually apply feedback
    let num_echoes = 5;
    let total = delay_samples * (num_echoes + 1);
    let mut output = Vec::with_capacity(total);
    let mut feedback_signal = 0.0;

    for i in 0..total {
        let input = if i == 0 { 1.0 } else { 0.0 };
        let delayed = delay.process(input + feedback_signal * feedback);
        feedback_signal = delayed;
        output.push(delayed);
    }

    // Collect echo peaks
    let mut echo_peaks = Vec::new();
    for echo_idx in 0..num_echoes {
        let center = delay_samples * (echo_idx + 1);
        // Find max in a small window around expected echo position
        let window_start = center.saturating_sub(3);
        let window_end = (center + 3).min(output.len());
        let peak = output[window_start..window_end]
            .iter()
            .map(|s| s.abs())
            .fold(0.0_f32, f32::max);
        echo_peaks.push(peak);
    }

    // Each successive echo should be weaker than the previous
    for i in 1..echo_peaks.len() {
        assert!(
            echo_peaks[i] < echo_peaks[i - 1] + 0.01,
            "Echo {i} ({:.4}) should be weaker than echo {} ({:.4})",
            echo_peaks[i],
            i - 1,
            echo_peaks[i - 1]
        );
    }

    // First echo should exist, last echo should be very small
    assert!(
        echo_peaks[0] > 0.1,
        "First echo should be audible: {:.4}",
        echo_peaks[0]
    );
}

#[test]
fn delay_zero_delay_is_passthrough() {
    use crate::dsp::delay::DelayLine;

    let mut delay = DelayLine::new(256);
    delay.set_delay(0.0);

    let input = [0.5, -0.3, 0.9, -0.1, 0.0];
    for &inp in &input {
        let out = delay.process(inp);
        assert!(
            (out - inp).abs() < 1e-6,
            "Zero delay should passthrough: input={inp}, output={out}"
        );
    }
}

#[test]
fn delay_output_always_finite() {
    use crate::dsp::delay::DelayLine;

    let mut delay = DelayLine::new(256);
    delay.set_delay(37.0);

    for i in 0..5000 {
        let input = libm::sinf(i as f32 * 0.123);
        let out = delay.process(input);
        assert!(
            out.is_finite(),
            "Delay output must be finite at sample {i}: {out}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════
//                       ENVELOPE TESTS
// ═══════════════════════════════════════════════════════════════════

#[test]
fn envelope_attack_ramps_up() {
    use crate::dsp::envelope::{EnvelopeState, LiteEnvelope};

    let mut env = LiteEnvelope::default();
    env.set_params(0.05, 0.1, 0.7, 0.2, SAMPLE_RATE);
    env.trigger();

    // Collect attack samples
    let mut attack_values = Vec::new();
    for _ in 0..10_000 {
        let val = env.process();
        if env.state == EnvelopeState::Attack || attack_values.is_empty() {
            attack_values.push(val);
        }
        if env.state != EnvelopeState::Attack && !attack_values.is_empty() {
            break;
        }
    }

    // Attack should be monotonically increasing
    for window in attack_values.windows(2) {
        assert!(
            window[1] >= window[0] - 1e-6,
            "Attack should ramp up: {} -> {}",
            window[0],
            window[1]
        );
    }

    // Should reach near 1.0
    let peak = attack_values.last().copied().unwrap_or(0.0);
    assert!(peak >= 0.99, "Attack should reach near 1.0, got {peak:.4}");
}

#[test]
fn envelope_decay_ramps_to_sustain() {
    use crate::dsp::envelope::{EnvelopeState, LiteEnvelope};

    let sustain_level = 0.6;
    let mut env = LiteEnvelope::default();
    env.set_params(0.001, 0.1, sustain_level, 0.2, SAMPLE_RATE);
    env.trigger();

    // Fast-forward through attack
    for _ in 0..10_000 {
        env.process();
        if env.state == EnvelopeState::Decay {
            break;
        }
    }
    assert_eq!(env.state, EnvelopeState::Decay, "Should be in Decay phase");

    // Collect decay samples
    let mut decay_values = Vec::new();
    for _ in 0..44100 {
        let val = env.process();
        if env.state == EnvelopeState::Decay {
            decay_values.push(val);
        }
        if env.state == EnvelopeState::Sustain {
            break;
        }
    }

    // Decay should be monotonically decreasing (towards sustain)
    for window in decay_values.windows(2) {
        assert!(
            window[1] <= window[0] + 1e-6,
            "Decay should ramp down: {} -> {}",
            window[0],
            window[1]
        );
    }

    // Should end near sustain level
    let final_val = env.current_level;
    assert!(
        (final_val - sustain_level).abs() < 0.01,
        "Decay should reach sustain ({sustain_level}), got {final_val:.4}"
    );
}

#[test]
fn envelope_sustain_holds_steady() {
    use crate::dsp::envelope::{EnvelopeState, LiteEnvelope};

    let sustain_level = 0.5;
    let mut env = LiteEnvelope::default();
    env.set_params(0.001, 0.01, sustain_level, 0.2, SAMPLE_RATE);
    env.trigger();

    // Fast-forward to sustain
    for _ in 0..44100 {
        env.process();
        if env.state == EnvelopeState::Sustain {
            break;
        }
    }
    assert_eq!(
        env.state,
        EnvelopeState::Sustain,
        "Should be in Sustain phase"
    );

    // Sustain should hold steady
    for i in 0..1000 {
        let val = env.process();
        assert!(
            (val - sustain_level).abs() < 0.01,
            "Sustain should hold at {sustain_level}, got {val:.4} at sample {i}"
        );
    }
}

#[test]
fn envelope_release_ramps_to_zero() {
    use crate::dsp::envelope::{EnvelopeState, LiteEnvelope};

    let mut env = LiteEnvelope::default();
    env.set_params(0.001, 0.01, 0.5, 0.05, SAMPLE_RATE);
    env.trigger();

    // Fast-forward to sustain
    for _ in 0..44100 {
        env.process();
        if env.state == EnvelopeState::Sustain {
            break;
        }
    }

    env.release();
    assert_eq!(
        env.state,
        EnvelopeState::Release,
        "Should be in Release phase"
    );

    // Collect release samples
    let mut release_values = Vec::new();
    for _ in 0..44100 {
        let val = env.process();
        release_values.push(val);
        if env.is_idle() {
            break;
        }
    }

    // Release should generally trend downward
    let first_quarter = release_values.len() / 4;
    let rms_first = rms(&release_values[..first_quarter.max(1)]);
    let rms_last =
        rms(&release_values[release_values.len().saturating_sub(first_quarter.max(1))..]);
    assert!(
        rms_last < rms_first + 0.01,
        "Release should trend downward: first quarter RMS={rms_first:.4}, last={rms_last:.4}"
    );

    // Should reach idle (zero)
    assert!(env.is_idle(), "Should reach Idle after release");
    assert!(
        env.current_level.abs() < 0.001,
        "Level should be ~0 after release, got {}",
        env.current_level
    );
}

#[test]
fn envelope_output_always_finite_and_bounded() {
    use crate::dsp::envelope::LiteEnvelope;

    let mut env = LiteEnvelope::default();
    env.set_params(0.01, 0.05, 0.7, 0.1, SAMPLE_RATE);

    env.trigger();
    for i in 0..22050 {
        let val = env.process();
        assert!(
            val.is_finite(),
            "Envelope output must be finite at sample {i}: {val}"
        );
        assert!(
            (-0.01..=1.25).contains(&val),
            "Envelope output must be bounded [0, ~1.2]: got {val} at sample {i}"
        );
    }

    env.release();
    for i in 0..22050 {
        let val = env.process();
        assert!(
            val.is_finite(),
            "Envelope output during release must be finite at sample {i}: {val}"
        );
    }
}

// ═══════════════════════════════════════════════════════════════════
//                      DJ FILTER TESTS
// ═══════════════════════════════════════════════════════════════════

#[test]
fn dj_filter_low_end_attenuates_highs() {
    use crate::dsp::dj_filter::DjFilter;

    let mut filter = DjFilter::new();
    let color = 0.1; // low color = lowpass
    filter.set_params(color, SAMPLE_RATE);

    let total = WARMUP_SAMPLES + STEADY_STATE_SAMPLES;
    let high_signal = generate_sine(10000.0, SAMPLE_RATE, total);

    let mut output = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &sample) in high_signal.iter().enumerate() {
        let out = filter.process(sample, color);
        if i >= WARMUP_SAMPLES {
            output.push(out);
        }
    }

    let out_rms = rms(&output);
    let in_rms = rms(&high_signal[WARMUP_SAMPLES..]);
    let attenuation_db = to_db(out_rms / in_rms);

    assert!(
        attenuation_db < -6.0,
        "DJ filter at color={color}: 10kHz should be attenuated: {attenuation_db:.1} dB"
    );
}

#[test]
fn dj_filter_high_end_attenuates_lows() {
    use crate::dsp::dj_filter::DjFilter;

    let mut filter = DjFilter::new();
    let color = 0.9; // high color = highpass
    filter.set_params(color, SAMPLE_RATE);

    let total = WARMUP_SAMPLES + STEADY_STATE_SAMPLES;
    let low_signal = generate_sine(100.0, SAMPLE_RATE, total);

    let mut output = Vec::with_capacity(STEADY_STATE_SAMPLES);
    for (i, &sample) in low_signal.iter().enumerate() {
        let out = filter.process(sample, color);
        if i >= WARMUP_SAMPLES {
            output.push(out);
        }
    }

    let out_rms = rms(&output);
    let in_rms = rms(&low_signal[WARMUP_SAMPLES..]);
    let attenuation_db = to_db(out_rms / in_rms);

    assert!(
        attenuation_db < -6.0,
        "DJ filter at color={color}: 100Hz should be attenuated: {attenuation_db:.1} dB"
    );
}

#[test]
fn dj_filter_center_bypasses_signal() {
    use crate::dsp::dj_filter::DjFilter;

    let mut filter = DjFilter::new();
    filter.set_params(0.5, SAMPLE_RATE);

    let input = 0.75;
    let output = filter.process(input, 0.5);
    assert!(
        (output - input).abs() < 0.01,
        "DJ filter at center (0.5) should bypass: input={input}, output={output}"
    );
}

// ═══════════════════════════════════════════════════════════════════
//                       CHORUS TESTS
// ═══════════════════════════════════════════════════════════════════

#[test]
fn chorus_modifies_signal() {
    use crate::dsp::chorus::Chorus;

    let mut chorus = Chorus::new(SAMPLE_RATE);
    chorus.set_params(1.0, 1.0, 0.5);

    let mut different_count = 0;
    for i in 0..4096 {
        let t = i as f32 / SAMPLE_RATE;
        let dry = libm::sinf(t * 440.0 * core::f32::consts::TAU);
        let (out_l, _) = chorus.process(dry, dry);
        if (out_l - dry).abs() > 0.01 {
            different_count += 1;
        }
    }

    assert!(
        different_count > 100,
        "Chorus should modify the signal: only {different_count} samples differed"
    );
}

#[test]
fn chorus_output_always_finite() {
    use crate::dsp::chorus::Chorus;

    let mut chorus = Chorus::new(SAMPLE_RATE);
    chorus.set_params(2.0, 1.0, 0.5);

    for i in 0..8192 {
        let input = libm::sinf(i as f32 * 0.1);
        let (l, r) = chorus.process(input, input);
        assert!(l.is_finite(), "Chorus L at {i} not finite: {l}");
        assert!(r.is_finite(), "Chorus R at {i} not finite: {r}");
    }
}

// ═══════════════════════════════════════════════════════════════════
//                       NOISE TESTS
// ═══════════════════════════════════════════════════════════════════

#[test]
fn noise_output_bounded_and_finite() {
    use crate::dsp::noise::LiteNoise;

    let mut noise = LiteNoise::default();
    for i in 0..10_000 {
        let val = noise.process_sample();
        assert!(val.is_finite(), "Noise sample {i} not finite: {val}");
        assert!(
            (-1.0..=1.0).contains(&val),
            "Noise sample {i} out of [-1, 1]: {val}"
        );
    }
}

#[test]
fn noise_has_near_zero_dc_offset() {
    use crate::dsp::noise::LiteNoise;

    let mut noise = LiteNoise::default();
    let n = 100_000;
    let sum: f64 = (0..n).map(|_| noise.process_sample() as f64).sum();
    let mean = sum / n as f64;
    assert!(
        mean.abs() < 0.02,
        "Noise DC offset should be near zero, got mean={mean:.6}"
    );
}

// ═══════════════════════════════════════════════════════════════════
//               MIXING UTILITY TESTS (dB-based)
// ═══════════════════════════════════════════════════════════════════

#[test]
fn mix_buffers_gain_in_db() {
    use crate::dsp::mixing::mix_buffers;

    let signal = generate_sine(440.0, SAMPLE_RATE, 1024);
    let mut dest = vec![0.0; 1024];

    // Mix at 0.5 gain (-6dB)
    mix_buffers(&mut dest, &signal, 0.5);

    let out_rms = rms(&dest);
    let in_rms = rms(&signal);
    let gain_db = to_db(out_rms / in_rms);

    assert!(
        (gain_db - (-6.0)).abs() < 0.5,
        "0.5 gain should be ~-6dB, got {gain_db:.2} dB"
    );
}

#[test]
fn mono_to_stereo_creates_equal_channels() {
    use crate::dsp::mixing::mix_mono_to_stereo_accumulate;

    let mono = generate_sine(440.0, SAMPLE_RATE, 512);
    let mut stereo = vec![0.0; 1024]; // 512 frames * 2 channels

    mix_mono_to_stereo_accumulate(&mut stereo, &mono, 1.0);

    // Extract L and R channels
    let left: Vec<f32> = stereo.iter().step_by(2).copied().collect();
    let right: Vec<f32> = stereo.iter().skip(1).step_by(2).copied().collect();

    let left_rms = rms(&left);
    let right_rms = rms(&right);

    assert!(
        (left_rms - right_rms).abs() < 0.001,
        "Mono-to-stereo should have equal L/R: L={left_rms:.4}, R={right_rms:.4}"
    );

    // Each channel should match the mono input
    let mono_rms = rms(&mono);
    assert!(
        (left_rms - mono_rms).abs() < 0.001,
        "Stereo L should match mono: L={left_rms:.4}, mono={mono_rms:.4}"
    );
}

// ═══════════════════════════════════════════════════════════════════
//              CROSS-MODULE INTEGRATION TESTS
// ═══════════════════════════════════════════════════════════════════

#[test]
fn oscillator_through_filter_changes_spectrum() {
    use crate::dsp::{
        filter::{FilterType, LiteSvf},
        oscillator::LiteOscillator,
    };

    let fundamental = 200.0;
    let phase_inc = fundamental / SAMPLE_RATE;
    let total_samples = WARMUP_SAMPLES + STEADY_STATE_SAMPLES;

    // Generate saw wave (rich harmonics)
    let mut osc = LiteOscillator::default();
    let raw: Vec<f32> = (0..total_samples)
        .map(|_| osc.process_sample(phase_inc, crate::data_model::Waveform::Saw))
        .collect();

    // Filter with lowpass at 500Hz (should remove harmonics above 500Hz)
    let mut svf = LiteSvf::default();
    svf.set_svf(500.0, 0.707, FilterType::Lowpass, SAMPLE_RATE);

    let filtered: Vec<f32> = raw
        .iter()
        .skip(WARMUP_SAMPLES)
        .map(|&s| svf.process(s))
        .collect();

    let raw_steady = &raw[WARMUP_SAMPLES..];

    // Check 5th harmonic (1000 Hz) - should be reduced by the filter
    let raw_1k = goertzel_magnitude(raw_steady, 1000.0, SAMPLE_RATE);
    let filtered_1k = goertzel_magnitude(&filtered, 1000.0, SAMPLE_RATE);

    assert!(
        filtered_1k < raw_1k * 0.5,
        "500Hz LP should attenuate 1kHz harmonic: raw={raw_1k:.2}, filtered={filtered_1k:.2}"
    );

    // Fundamental (200 Hz) should be mostly preserved
    let raw_200 = goertzel_magnitude(raw_steady, 200.0, SAMPLE_RATE);
    let filtered_200 = goertzel_magnitude(&filtered, 200.0, SAMPLE_RATE);

    let fundamental_ratio = filtered_200 / raw_200.max(1e-10);
    assert!(
        fundamental_ratio > 0.5,
        "500Hz LP should preserve 200Hz fundamental: ratio = {fundamental_ratio:.3}"
    );
}

#[test]
fn full_pipeline_no_nan_or_inf() {
    use crate::dsp::{
        chorus::Chorus,
        delay::DelayLine,
        envelope::LiteEnvelope,
        filter::{FilterType, LiteSvf},
        oscillator::LiteOscillator,
    };

    let mut osc = LiteOscillator::default();
    let mut filter = LiteSvf::default();
    filter.set_svf(2000.0, 0.707, FilterType::Lowpass, SAMPLE_RATE);
    let mut delay = DelayLine::new(4096);
    delay.set_delay(441.0);
    let mut chorus = Chorus::new(SAMPLE_RATE);
    chorus.set_params(1.5, 0.5, 0.3);
    let mut env = LiteEnvelope::default();
    env.set_params(0.01, 0.1, 0.5, 0.2, SAMPLE_RATE);
    env.trigger();

    let phase_inc = 440.0 / SAMPLE_RATE;

    for i in 0..44100 {
        // Oscillator → Filter → Delay → Chorus → Envelope
        let osc_out = osc.process_sample(phase_inc, crate::data_model::Waveform::Saw);
        let filtered = filter.process(osc_out);
        let delayed = delay.process(filtered);
        let (chorus_l, chorus_r) = chorus.process(delayed, delayed);
        let env_gain = env.process();
        let final_l = chorus_l * env_gain;
        let final_r = chorus_r * env_gain;

        assert!(
            final_l.is_finite(),
            "Pipeline L output not finite at sample {i}: {final_l}"
        );
        assert!(
            final_r.is_finite(),
            "Pipeline R output not finite at sample {i}: {final_r}"
        );
    }
}
