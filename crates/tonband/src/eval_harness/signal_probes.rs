//! Deterministic test signal generators and spectral/temporal audio analyzers.

use core::f32::consts::PI;

use super::SignalMetrics;
use crate::{buffer_pool::AudioBufferPool, graph::AudioBuffer};

/// Generates a stereo unit impulse at frame `0` (`amplitude` at sample 0, `0.0` elsewhere).
#[must_use]
pub fn generate_impulse(
    pool: &mut AudioBufferPool,
    frames: usize,
    channels: usize,
    amplitude: f32,
) -> AudioBuffer {
    let mut buf = pool.get_audio_buffer_zeroed(frames, channels);
    if frames > 0 {
        for ch in 0..channels {
            let _ok = buf.set(0, ch, amplitude);
        }
    }
    buf
}

/// Generates a phase-accurate sine wave at `freq_hz` across `frames` and `channels`.
#[must_use]
pub fn generate_sine(
    pool: &mut AudioBufferPool,
    frames: usize,
    channels: usize,
    freq_hz: f32,
    amplitude: f32,
    sample_rate: f32,
) -> AudioBuffer {
    generate_sine_with_offset(pool, frames, channels, freq_hz, amplitude, sample_rate, 0)
}

/// Generates a phase-continuous sine wave at `freq_hz` starting at global sample offset `start_frame`.
#[must_use]
pub fn generate_sine_with_offset(
    pool: &mut AudioBufferPool,
    frames: usize,
    channels: usize,
    freq_hz: f32,
    amplitude: f32,
    sample_rate: f32,
    start_frame: usize,
) -> AudioBuffer {
    let mut buf = pool.get_audio_buffer_zeroed(frames, channels);
    let sr = sample_rate.max(1.0);
    for f in 0..frames {
        let global_f = (start_frame + f) as f32;
        let s = libm::sinf(2.0 * PI * freq_hz * global_f / sr) * amplitude;
        for ch in 0..channels {
            let _ok = buf.set(f, ch, s);
        }
    }
    buf
}

/// Generates a phase-continuous stereo quadrature (`L = sin`, `R = cos`) tone at `freq_hz`
/// starting at global sample offset `start_frame` (e.g. for DVS timecode decoding).
#[must_use]
pub fn generate_quadrature_sine_with_offset(
    pool: &mut AudioBufferPool,
    frames: usize,
    channels: usize,
    freq_hz: f32,
    amplitude: f32,
    sample_rate: f32,
    start_frame: usize,
) -> AudioBuffer {
    let mut buf = pool.get_audio_buffer_zeroed(frames, channels);
    let sr = sample_rate.max(1.0);
    for f in 0..frames {
        let global_f = (start_frame + f) as f32;
        let angle = 2.0 * PI * freq_hz * global_f / sr;
        let s_sin = libm::sinf(angle) * amplitude;
        let s_cos = libm::cosf(angle) * amplitude;
        for ch in 0..channels {
            let val = if ch % 2 == 1 { s_cos } else { s_sin };
            let _ok = buf.set(f, ch, val);
        }
    }
    buf
}

/// Generates an additive band-limited sawtooth wave (up to Nyquist) for filter & distortion testing.
#[must_use]
pub fn generate_bandlimited_saw(
    pool: &mut AudioBufferPool,
    frames: usize,
    channels: usize,
    freq_hz: f32,
    amplitude: f32,
    sample_rate: f32,
) -> AudioBuffer {
    let mut buf = pool.get_audio_buffer_zeroed(frames, channels);
    let sr = sample_rate.max(1.0);
    let max_harm = ((sr * 0.45) / freq_hz.max(1.0)) as usize;
    let max_harm = max_harm.clamp(1, 64);
    let norm = 2.0 / PI * amplitude;
    for f in 0..frames {
        let t = (f as f32) / sr;
        let mut acc = 0.0f32;
        for h in 1..=max_harm {
            let hf = h as f32;
            let sign = if h % 2 == 1 { 1.0 } else { -1.0 };
            acc += sign * libm::sinf(2.0 * PI * freq_hz * hf * t) / hf;
        }
        let s = acc * norm;
        for ch in 0..channels {
            let _ok = buf.set(f, ch, s);
        }
    }
    buf
}

/// Generates a logarithmic sine sweep from `f_start_hz` to `f_end_hz` over `frames`.
#[must_use]
pub fn generate_log_sine_sweep(
    pool: &mut AudioBufferPool,
    frames: usize,
    channels: usize,
    f_start_hz: f32,
    f_end_hz: f32,
    amplitude: f32,
    sample_rate: f32,
) -> AudioBuffer {
    let mut buf = pool.get_audio_buffer_zeroed(frames, channels);
    let sr = sample_rate.max(1.0);
    let dur = (frames.max(1) as f32) / sr;
    let ratio = (f_end_hz.max(1.0) / f_start_hz.max(1.0)).max(1.0001);
    let ln_ratio = libm::logf(ratio);
    for f in 0..frames {
        let t = (f as f32) / sr;
        let inst_phase =
            2.0 * PI * f_start_hz * dur / ln_ratio * (libm::expf(t / dur * ln_ratio) - 1.0);
        let s = libm::sinf(inst_phase) * amplitude;
        for ch in 0..channels {
            let _ok = buf.set(f, ch, s);
        }
    }
    buf
}

/// Computes the Hann-windowed Goertzel DFT magnitude (in dBFS) at `target_freq_hz` over a mono slice.
#[must_use]
pub fn goertzel_mag_db(signal: &[f32], target_freq_hz: f32, sample_rate: f32) -> f32 {
    let n = signal.len();
    if n == 0 {
        return -160.0;
    }
    let omega =
        2.0 * core::f64::consts::PI * (target_freq_hz as f64) / (sample_rate.max(1.0) as f64);
    let mut re = 0.0f64;
    let mut im = 0.0f64;
    let denom = (n.saturating_sub(1).max(1)) as f64;
    for (i, &x) in signal.iter().enumerate() {
        if !x.is_finite() {
            continue;
        }
        let w = 0.5 * (1.0 - libm::cos(2.0 * core::f64::consts::PI * (i as f64) / denom));
        let phi = omega * (i as f64);
        re += (x as f64) * w * libm::cos(phi);
        im -= (x as f64) * w * libm::sin(phi);
    }
    let mag = libm::sqrt(re * re + im * im) * (4.0 / (n as f64));
    (20.0 * libm::log10(mag.max(1e-8))) as f32
}

/// Computes the AC-coupled Parseval spectral centroid / RMS frequency in Hz across the full
/// continuous Nyquist band (`0 .. sample_rate / 2`) without narrowband bin comb-filtering.
#[must_use]
pub fn spectral_centroid_hz(signal: &[f32], sample_rate: f32) -> f32 {
    let n = signal.len();
    if n < 16 {
        return 0.0;
    }
    let sr = sample_rate.max(1.0) as f64;

    let mut sum = 0.0f64;
    let mut count = 0usize;
    for &x in signal {
        if x.is_finite() {
            sum += x as f64;
            count += 1;
        }
    }
    if count < 16 {
        return 0.0;
    }
    let mean = sum / (count as f64);

    let mut ac_power = 0.0f64;
    let mut diff_power = 0.0f64;
    let mut prev = (signal[0] as f64) - mean;
    for &x in &signal[1..] {
        if x.is_finite() {
            let cur = (x as f64) - mean;
            ac_power += cur * cur;
            let d = cur - prev;
            diff_power += d * d;
            prev = cur;
        }
    }

    if ac_power > 1e-14 {
        let ratio = libm::sqrt(diff_power / ac_power).clamp(0.0, 2.0);
        (libm::asin((ratio * 0.5).clamp(0.0, 1.0)) * sr / core::f64::consts::PI) as f32
    } else {
        0.0
    }
}

/// Computes the maximum sample-to-sample discontinuity `|x[n] - x[n-1]|` per channel.
#[must_use]
pub fn measure_max_discontinuity(interleaved: &[f32], channels: usize) -> f32 {
    let ch_count = channels.max(1);
    let frames = interleaved.len() / ch_count;
    if frames < 2 {
        return 0.0;
    }
    let mut max_jump = 0.0f32;
    for f in 1..frames {
        for ch in 0..ch_count {
            let cur = interleaved[f * ch_count + ch];
            let prev = interleaved[(f - 1) * ch_count + ch];
            if cur.is_finite() && prev.is_finite() {
                let diff = (cur - prev).abs();
                if diff > max_jump {
                    max_jump = diff;
                }
            }
        }
    }
    max_jump
}

/// Computes Pearson stereo correlation between channel 0 (L) and channel 1 (R).
#[must_use]
pub fn measure_stereo_correlation(interleaved: &[f32], channels: usize) -> f32 {
    if channels < 2 {
        return 1.0;
    }
    let frames = interleaved.len() / channels;
    if frames == 0 {
        return 1.0;
    }
    let mut sum_lr = 0.0f64;
    let mut sum_l2 = 0.0f64;
    let mut sum_r2 = 0.0f64;
    for f in 0..frames {
        let l = interleaved[f * channels] as f64;
        let r = interleaved[f * channels + 1] as f64;
        if l.is_finite() && r.is_finite() {
            sum_lr += l * r;
            sum_l2 += l * l;
            sum_r2 += r * r;
        }
    }
    let denom = libm::sqrt(sum_l2 * sum_r2);
    if denom > 1e-14 {
        (sum_lr / denom).clamp(-1.0, 1.0) as f32
    } else {
        1.0
    }
}

/// Computes comprehensive [`SignalMetrics`] over an [`AudioBuffer`].
#[must_use]
pub fn analyze_buffer(buf: &AudioBuffer, sample_rate: f32) -> SignalMetrics {
    analyze_interleaved_slice(buf.as_raw(), buf.channels().max(1), sample_rate)
}

/// Computes comprehensive [`SignalMetrics`] over an interleaved slice.
#[must_use]
pub fn analyze_interleaved_slice(
    interleaved: &[f32],
    channels: usize,
    sample_rate: f32,
) -> SignalMetrics {
    let ch_count = channels.max(1);
    let frames = interleaved.len() / ch_count;
    if frames == 0 {
        return SignalMetrics::default();
    }

    let mut sum_sq = 0.0f64;
    let mut sum_val = 0.0f64;
    let mut peak = 0.0f32;
    let mut nan_or_inf_count = 0usize;
    let mut valid_count = 0usize;
    let mut mono_downmix = alloc::vec::Vec::with_capacity(frames);

    for f in 0..frames {
        let mut frame_sum = 0.0f32;
        for ch in 0..ch_count {
            let s = interleaved[f * ch_count + ch];
            if s.is_finite() {
                valid_count += 1;
                sum_sq += (s as f64) * (s as f64);
                sum_val += s as f64;
                let a = s.abs();
                if a > peak {
                    peak = a;
                }
                frame_sum += s;
            } else {
                nan_or_inf_count += 1;
            }
        }
        mono_downmix.push(frame_sum / (ch_count as f32));
    }

    let is_finite = nan_or_inf_count == 0;
    let rms = if valid_count > 0 {
        libm::sqrt(sum_sq / (valid_count as f64)) as f32
    } else {
        0.0
    };
    let dc_offset = if valid_count > 0 {
        (sum_val / (valid_count as f64)) as f32
    } else {
        0.0
    };

    let rms_db = if rms > 1e-8 {
        20.0 * libm::log10f(rms)
    } else {
        -160.0
    };
    let peak_db = if peak > 1e-8 {
        20.0 * libm::log10f(peak)
    } else {
        -160.0
    };
    let crest_factor_db = (peak_db - rms_db).max(0.0);
    let max_discontinuity = measure_max_discontinuity(interleaved, ch_count);
    let stereo_correlation = measure_stereo_correlation(interleaved, ch_count);
    let centroid = spectral_centroid_hz(&mono_downmix, sample_rate);

    SignalMetrics {
        rms_db,
        peak_db,
        crest_factor_db,
        dc_offset,
        max_discontinuity,
        spectral_centroid_hz: centroid,
        stereo_correlation,
        is_finite,
        nan_or_inf_count,
    }
}
