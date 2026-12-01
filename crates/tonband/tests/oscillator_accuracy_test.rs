//! Oscillator Frequency Accuracy Tests
//!
//! Verifies that oscillator output frequency is accurate within 1 cent over
//! extended processing periods. Uses zero-crossing detection to measure the
//! actual output frequency.

use tonband::{data_model::Waveform, dsp::oscillator::LiteOscillator};

/// Standard sample rate for tests.
const SAMPLE_RATE: f32 = 44_100.0;

/// Duration of test signal in seconds.
const TEST_DURATION_SECS: f32 = 10.0;

/// Maximum allowed frequency deviation in cents.
const MAX_DEVIATION_CENTS: f64 = 1.0;

/// Converts a frequency ratio to cents.
fn ratio_to_cents(ratio: f64) -> f64 {
    1200.0 * ratio.log2()
}

/// Counts positive-going zero crossings in `buffer` and estimates frequency using
/// sub-sample linear interpolation between the first and last crossings so integer
/// window lengths (`N = k * period`, `phase_0 = 0`) never suffer a 1-cycle fencepost bias.
fn measure_frequency_by_zero_crossings(buffer: &[f32], sample_rate: f32) -> f64 {
    let mut crossings = 0u64;
    let mut first_pos = 0.0_f64;
    let mut last_pos = 0.0_f64;
    for i in 1..buffer.len() {
        let y0 = buffer[i - 1];
        let y1 = buffer[i];
        if y0 < 0.0 && y1 >= 0.0 {
            let denom = f64::from(y1) - f64::from(y0);
            let frac = if denom > 0.0 {
                (-f64::from(y0) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let pos = (i - 1) as f64 + frac;
            if crossings == 0 {
                first_pos = pos;
            }
            last_pos = pos;
            crossings += 1;
        }
    }

    if crossings >= 2 && last_pos > first_pos {
        ((crossings - 1) as f64 * f64::from(sample_rate)) / (last_pos - first_pos)
    } else {
        let duration = buffer.len() as f64 / f64::from(sample_rate);
        crossings as f64 / duration
    }
}

/// Generates a buffer of oscillator output at a given frequency.
fn generate_oscillator_buffer(
    freq: f32,
    sample_rate: f32,
    duration_secs: f32,
    waveform: Waveform,
) -> Vec<f32> {
    let num_samples = (sample_rate * duration_secs) as usize;
    let phase_inc = freq / sample_rate;
    let mut osc = LiteOscillator::default();
    let mut buffer = Vec::with_capacity(num_samples);

    for _ in 0..num_samples {
        buffer.push(osc.process_sample(phase_inc, waveform));
    }

    buffer
}

/// Tests frequency accuracy for a given frequency and waveform.
fn assert_frequency_accuracy(
    target_freq: f32,
    waveform: Waveform,
    sample_rate: f32,
    duration: f32,
) {
    let buffer = generate_oscillator_buffer(target_freq, sample_rate, duration, waveform);
    let measured_freq = measure_frequency_by_zero_crossings(&buffer, sample_rate);

    let deviation_cents = ratio_to_cents(measured_freq / f64::from(target_freq)).abs();

    assert!(
        deviation_cents < MAX_DEVIATION_CENTS,
        "{waveform:?} @ {target_freq} Hz: measured {measured_freq:.4} Hz, \
         deviation = {deviation_cents:.4} cents (max allowed: {MAX_DEVIATION_CENTS})"
    );
}

// --- Sine wave frequency accuracy ---

#[test]
fn test_sine_frequency_accuracy_20hz() {
    assert_frequency_accuracy(20.0, Waveform::Sine, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_sine_frequency_accuracy_440hz() {
    assert_frequency_accuracy(440.0, Waveform::Sine, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_sine_frequency_accuracy_1000hz() {
    assert_frequency_accuracy(1000.0, Waveform::Sine, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_sine_frequency_accuracy_10000hz() {
    assert_frequency_accuracy(10_000.0, Waveform::Sine, SAMPLE_RATE, TEST_DURATION_SECS);
}

// --- Saw wave frequency accuracy ---

#[test]
fn test_saw_frequency_accuracy_20hz() {
    assert_frequency_accuracy(20.0, Waveform::Saw, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_saw_frequency_accuracy_440hz() {
    assert_frequency_accuracy(440.0, Waveform::Saw, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_saw_frequency_accuracy_1000hz() {
    assert_frequency_accuracy(1000.0, Waveform::Saw, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_saw_frequency_accuracy_10000hz() {
    assert_frequency_accuracy(10_000.0, Waveform::Saw, SAMPLE_RATE, TEST_DURATION_SECS);
}

// --- Square wave frequency accuracy ---

#[test]
fn test_square_frequency_accuracy_20hz() {
    assert_frequency_accuracy(20.0, Waveform::Square, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_square_frequency_accuracy_440hz() {
    assert_frequency_accuracy(440.0, Waveform::Square, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_square_frequency_accuracy_1000hz() {
    assert_frequency_accuracy(1000.0, Waveform::Square, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_square_frequency_accuracy_10000hz() {
    assert_frequency_accuracy(10_000.0, Waveform::Square, SAMPLE_RATE, TEST_DURATION_SECS);
}

// --- Triangle wave frequency accuracy ---

#[test]
fn test_triangle_frequency_accuracy_20hz() {
    assert_frequency_accuracy(20.0, Waveform::Triangle, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_triangle_frequency_accuracy_440hz() {
    assert_frequency_accuracy(440.0, Waveform::Triangle, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_triangle_frequency_accuracy_1000hz() {
    assert_frequency_accuracy(1000.0, Waveform::Triangle, SAMPLE_RATE, TEST_DURATION_SECS);
}

#[test]
fn test_triangle_frequency_accuracy_10000hz() {
    assert_frequency_accuracy(
        10_000.0,
        Waveform::Triangle,
        SAMPLE_RATE,
        TEST_DURATION_SECS,
    );
}

// --- Frequency accuracy at different sample rates ---

#[test]
fn test_frequency_accuracy_at_48khz() {
    assert_frequency_accuracy(440.0, Waveform::Sine, 48_000.0, TEST_DURATION_SECS);
}

#[test]
fn test_frequency_accuracy_at_96khz() {
    assert_frequency_accuracy(440.0, Waveform::Sine, 96_000.0, TEST_DURATION_SECS);
}

#[test]
fn test_frequency_accuracy_at_192khz() {
    assert_frequency_accuracy(440.0, Waveform::Sine, 192_000.0, TEST_DURATION_SECS);
}

// --- Phase continuity (no glitches) ---

#[test]
fn test_oscillator_phase_continuity() {
    let freq = 440.0;
    let phase_inc = freq / SAMPLE_RATE;
    let mut osc = LiteOscillator::default();
    let num_samples = (SAMPLE_RATE * 1.0) as usize; // 1 second

    let mut prev = osc.process_sample(phase_inc, Waveform::Sine);
    let mut max_delta = 0.0f32;

    for _ in 1..num_samples {
        let current = osc.process_sample(phase_inc, Waveform::Sine);
        let delta = (current - prev).abs();
        if delta > max_delta {
            max_delta = delta;
        }
        prev = current;
    }

    // For a sine wave at 440 Hz / 44_100 Hz, the maximum sample-to-sample
    // difference should be about 2*pi*freq/sr ≈ 0.0627
    let expected_max_delta = 2.0 * core::f32::consts::PI * freq / SAMPLE_RATE;
    assert!(
        max_delta < expected_max_delta * 1.5,
        "Phase discontinuity detected: max_delta={max_delta}, \
         expected max ~{expected_max_delta}"
    );
}

// --- Amplitude consistency ---

#[test]
fn test_oscillator_amplitude_bounds() {
    let waveforms = [
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::Triangle,
    ];

    for wf in &waveforms {
        let freq = 440.0;
        let phase_inc = freq / SAMPLE_RATE;
        let mut osc = LiteOscillator::default();
        let num_samples = (SAMPLE_RATE * 1.0) as usize;

        let mut min_val = f32::MAX;
        let mut max_val = f32::MIN;

        for _ in 0..num_samples {
            let sample = osc.process_sample(phase_inc, *wf);
            if sample < min_val {
                min_val = sample;
            }
            if sample > max_val {
                max_val = sample;
            }
        }

        // All waveforms should produce output roughly in [-1, 1]
        // PolyBLEP can cause slight overshoots, so allow some margin
        let amplitude_margin = 1.2;
        assert!(
            max_val <= amplitude_margin,
            "{wf:?}: max amplitude {max_val} exceeds {amplitude_margin}"
        );
        assert!(
            min_val >= -amplitude_margin,
            "{wf:?}: min amplitude {min_val} below -{amplitude_margin}"
        );
        // Verify the signal actually reaches near-peak
        assert!(
            max_val > 0.8,
            "{wf:?}: max amplitude {max_val} unexpectedly low"
        );
        assert!(
            min_val < -0.8,
            "{wf:?}: min amplitude {min_val} unexpectedly high"
        );
    }
}
