//! Objective digital-artifact detectors for [`super::AudioAnalyzer`].
//!
//! Mirrors `scripts/digital_artifacts.py`:
//! - 4x-oversampled true peak (`true_peak_dbtp`)
//! - Top-octave excess over the 3-12 kHz log-log slope (`top_octave_excess_db`)
//! - Isolated one-sample clicks in the >6 kHz residual (`isolated_clicks_per_minute`)
//! - Block-rate parameter-stepping needle in the >4 kHz 2nd derivative (`zipper_sharpness`)
//! - Narrowband high-frequency spurs above 12 kHz (`hf_spur_count`)

use alloc::{format, string::String, vec, vec::Vec};

use audio_engine::dsp::true_peak::TruePeakTracker;
use serde::{Deserialize, Serialize};

/// Anything above 0 dBTP clips in a DAC; between [`TRUE_PEAK_ADVISORY_DBTP`] and 0 dBTP is a warning.
pub const MAX_TRUE_PEAK_DBTP: f32 = 0.0;
/// Advisory headroom line for true peak (dBTP).
pub const TRUE_PEAK_ADVISORY_DBTP: f32 = -1.0;

/// Presence-region frequency band (Hz) used to fit the log-log spectral slope.
pub const SLOPE_FIT_BAND_HZ: (f64, f64) = (3_000.0, 12_000.0);
/// Top-octave alias band (Hz) compared against the extrapolated 3-12 kHz slope.
pub const ALIAS_BAND_HZ: (f64, f64) = (16_000.0, 21_000.0);
/// Maximum allowed top-octave excess (dB) above the 3-12 kHz log-log slope.
pub const MAX_TOP_OCTAVE_EXCESS_DB: f32 = 0.0;
/// Mean alias-band PSD (dB) below which the band is treated as digitally silent.
pub const DIGITALLY_SILENT_BAND_DB: f64 = -110.0;
/// Value reported when the 16-21 kHz alias band is digitally silent.
pub const NO_TOP_OCTAVE_ENERGY_DB: f32 = -60.0;
/// Welch segment size in samples.
pub const WELCH_SEGMENT: usize = 8192;

/// Minimum frequency (Hz) for narrowband HF spur detection.
pub const SPUR_MIN_HZ: f64 = 12_000.0;
/// Minimum prominence (dB) above the local median floor for a narrowband spur.
pub const SPUR_PROMINENCE_DB: f64 = 18.0;
/// Median-filter kernel width (bins) used to estimate the local HF spectral floor.
pub const SPUR_MEDIAN_KERNEL: usize = 61;
/// Minimum bin separation between reported HF spurs.
pub const SPUR_MIN_DISTANCE_BINS: usize = 20;
/// More prominent peaks than this is a harmonic comb (a bright sustained note), not spurs.
pub const MAX_ISOLATED_SPURS: usize = 3;

/// High-pass cutoff (Hz) for isolating one-sample clicks.
pub const CLICK_HPF_HZ: f64 = 6_000.0;
/// Butterworth order for click high-pass filtering.
pub const CLICK_HPF_ORDER: usize = 4;
/// Local RMS window duration (seconds) for click detection.
pub const CLICK_WINDOW_SECONDS: f64 = 0.02;
/// Minimum ratio of a one-sample step to the local 20 ms derivative RMS.
pub const CLICK_LOCAL_RATIO: f64 = 9.0;
/// Minimum absolute high-passed one-sample step magnitude.
pub const CLICK_ABS_FLOOR: f64 = 0.02;
/// Minimum ratio of a click candidate to its `±CLICK_NEIGHBOUR_OFFSET` neighbours.
pub const CLICK_ISOLATION_RATIO: f64 = 3.0;
/// Sample offset used to compare a click candidate against immediate neighbours.
pub const CLICK_NEIGHBOUR_OFFSET: usize = 2;
/// Maximum allowed isolated clicks per minute.
pub const MAX_ISOLATED_CLICKS_PER_MINUTE: f32 = 1.0;

/// High-pass cutoff (Hz) for block-rate zipper detection.
pub const ZIPPER_HPF_HZ: f64 = 4_000.0;
/// Butterworth order for zipper high-pass filtering.
pub const ZIPPER_HPF_ORDER: usize = 2;
/// Candidate audio block sizes (samples) tested for zipper stepping needles.
pub const ZIPPER_BLOCK_SIZES: [usize; 4] = [64, 128, 256, 512];
/// Divisor for the surrounding lag neighbourhood (`block / 4`).
pub const ZIPPER_NEIGHBOURHOOD_DIVISOR: usize = 4;
/// Half-width (lags) excluded around `block` when measuring competitors.
pub const ZIPPER_NEEDLE_HALF_WIDTH: usize = 2;
/// Maximum allowed block-rate autocorrelation needle height.
pub const MAX_ZIPPER_SHARPNESS: f32 = 0.05;

/// Minimum clip duration (seconds) required to run the artifact detectors.
pub const MIN_ANALYSIS_SECONDS: f64 = 1.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const EPS: f64 = 1e-12;

/// Unrounded measurements from the objective digital-artifact detectors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DigitalArtifactReadings {
    pub true_peak_dbtp: f32,
    pub top_octave_excess_db: f32,
    pub hf_spurs_hz: Vec<f32>,
    pub isolated_clicks_per_minute: f32,
    pub isolated_click_times_s: Vec<f32>,
    pub zipper_sharpness: f32,
    pub zipper_block: usize,
}

impl Default for DigitalArtifactReadings {
    fn default() -> Self {
        Self {
            true_peak_dbtp: -120.0,
            top_octave_excess_db: NO_TOP_OCTAVE_ENERGY_DB,
            hf_spurs_hz: Vec::new(),
            isolated_clicks_per_minute: 0.0,
            isolated_click_times_s: Vec::new(),
            zipper_sharpness: 0.0,
            zipper_block: ZIPPER_BLOCK_SIZES[0],
        }
    }
}

fn to_db(value: f64) -> f32 {
    (20.0 * value.max(EPS).log10()) as f32
}

/// Measures 4x-oversampled true peak (dBTP) across stereo channels.
#[must_use]
pub fn measure_true_peak_dbtp(left: &[f32], right: &[f32]) -> f32 {
    let mut tracker_l = TruePeakTracker::new();
    let mut tracker_r = TruePeakTracker::new();
    for &s in left {
        tracker_l.push(s);
    }
    for &s in right {
        tracker_r.push(s);
    }
    let peak = f64::from(
        tracker_l
            .flushed_true_peak()
            .max(tracker_r.flushed_true_peak()),
    );
    to_db(peak)
}

/// Measures all digital-artifact detectors on a stereo buffer.
///
/// When the clip is shorter than [`MIN_ANALYSIS_SECONDS`], true peak is still measured and
/// the spectral/temporal artifact detectors return benign defaults (matching `analyze_audio.py`).
#[must_use]
pub fn measure_digital_artifacts(
    left: &[f32],
    right: &[f32],
    sample_rate: f32,
) -> DigitalArtifactReadings {
    let n = left.len().min(right.len());
    if n == 0 || sample_rate <= 0.0 {
        return DigitalArtifactReadings::default();
    }
    let true_peak_dbtp = measure_true_peak_dbtp(&left[..n], &right[..n]);
    let sr = f64::from(sample_rate);
    if (n as f64) < MIN_ANALYSIS_SECONDS * sr {
        return DigitalArtifactReadings {
            true_peak_dbtp,
            ..DigitalArtifactReadings::default()
        };
    }

    let mono: Vec<f64> = left[..n]
        .iter()
        .zip(&right[..n])
        .map(|(&l, &r)| f64::midpoint(f64::from(l), f64::from(r)))
        .collect();

    let (freqs, psd) = welch_psd(&mono, sr);
    let excess_db = top_octave_excess_db(&freqs, &psd);
    let spurs_hz = find_hf_spurs_hz(&freqs, &psd);
    let click_times = isolated_click_times_s(&mono, sr);
    let (sharpness, block) = zipper_sharpness(&mono, sr);
    let minutes = (mono.len() as f64) / sr / SECONDS_PER_MINUTE;

    DigitalArtifactReadings {
        true_peak_dbtp,
        top_octave_excess_db: excess_db,
        hf_spurs_hz: spurs_hz,
        isolated_clicks_per_minute: ((click_times.len() as f64) / minutes.max(EPS)) as f32,
        isolated_click_times_s: click_times,
        zipper_sharpness: sharpness,
        zipper_block: block,
    }
}

/// Computes one-sided Welch power spectral density (`window="hann"`, 50% overlap,
/// `detrend="constant"`, `scaling="density"`), matching `scipy.signal.welch`.
fn welch_psd(mono: &[f64], sample_rate: f64) -> (Vec<f64>, Vec<f64>) {
    let max_seg = mono.len().min(WELCH_SEGMENT);
    let nperseg = if max_seg >= 16 {
        1_usize << (usize::BITS - 1 - max_seg.leading_zeros())
    } else {
        return (Vec::new(), Vec::new());
    };
    let step = (nperseg / 2).max(1);
    let num_bins = nperseg / 2 + 1;

    // Periodic Hann window matching `scipy.signal.get_window("hann", nperseg, fftbins=True)`.
    let mut window = vec![0.0_f64; nperseg];
    let mut win_power_sum = 0.0_f64;
    for (i, w) in window.iter_mut().enumerate() {
        let val = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / (nperseg as f64)).cos());
        *w = val;
        win_power_sum += val * val;
    }

    let mut psd = vec![0.0_f64; num_bins];
    let mut re = vec![0.0_f64; nperseg];
    let mut im = vec![0.0_f64; nperseg];
    let mut seg_count = 0_usize;
    let mut offset = 0_usize;

    while offset + nperseg <= mono.len() {
        let seg = &mono[offset..offset + nperseg];
        let seg_mean = seg.iter().sum::<f64>() / (nperseg as f64);
        for i in 0..nperseg {
            re[i] = (seg[i] - seg_mean) * window[i];
            im[i] = 0.0;
        }
        fft_radix2(&mut re, &mut im);
        for k in 0..num_bins {
            let p = re[k] * re[k] + im[k] * im[k];
            psd[k] += p;
        }
        seg_count += 1;
        offset += step;
    }

    let scale = 1.0 / ((seg_count.max(1) as f64) * sample_rate * win_power_sum.max(EPS));
    for (k, p) in psd.iter_mut().enumerate() {
        *p *= scale;
        if k > 0 && k < nperseg / 2 {
            *p *= 2.0;
        }
    }

    let freqs: Vec<f64> = (0..num_bins)
        .map(|k| (k as f64) * sample_rate / (nperseg as f64))
        .collect();
    (freqs, psd)
}

/// In-place radix-2 Cooley-Tukey forward FFT (`re.len()` must be a power of two).
fn fft_radix2(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0_usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    let mut len = 2_usize;
    while len <= n {
        let half = len / 2;
        let angle = -core::f64::consts::TAU / (len as f64);
        let wlen_re = angle.cos();
        let wlen_im = angle.sin();
        let mut start = 0_usize;
        while start < n {
            let mut w_re = 1.0_f64;
            let mut w_im = 0.0_f64;
            for k in 0..half {
                let even = start + k;
                let odd = even + half;
                let u_re = re[even];
                let u_im = im[even];
                let v_re = re[odd] * w_re - im[odd] * w_im;
                let v_im = re[odd] * w_im + im[odd] * w_re;
                re[even] = u_re + v_re;
                im[even] = u_im + v_im;
                re[odd] = u_re - v_re;
                im[odd] = u_im - v_im;
                let next_w_re = w_re * wlen_re - w_im * wlen_im;
                let next_w_im = w_re * wlen_im + w_im * wlen_re;
                w_re = next_w_re;
                w_im = next_w_im;
            }
            start += len;
        }
        len <<= 1;
    }
}

/// Measures how far the 16-21 kHz alias band sits above the extrapolated 3-12 kHz log-log slope.
#[must_use]
pub fn top_octave_excess_db(freqs: &[f64], psd: &[f64]) -> f32 {
    let mut fit_x = Vec::new();
    let mut fit_y = Vec::new();
    let mut alias_x = Vec::new();
    let mut alias_y = Vec::new();

    for (&f, &p) in freqs.iter().zip(psd) {
        if (SLOPE_FIT_BAND_HZ.0..SLOPE_FIT_BAND_HZ.1).contains(&f) {
            fit_x.push(f.log10());
            fit_y.push(10.0 * p.max(EPS).log10());
        } else if (ALIAS_BAND_HZ.0..ALIAS_BAND_HZ.1).contains(&f) {
            alias_x.push(f.log10());
            alias_y.push(10.0 * p.max(EPS).log10());
        }
    }

    if fit_x.len() < 2 || alias_x.is_empty() {
        return NO_TOP_OCTAVE_ENERGY_DB;
    }

    let mean_alias_db = alias_y.iter().sum::<f64>() / (alias_y.len() as f64);
    if mean_alias_db < DIGITALLY_SILENT_BAND_DB {
        return NO_TOP_OCTAVE_ENERGY_DB;
    }

    let n = fit_x.len() as f64;
    let mean_x = fit_x.iter().sum::<f64>() / n;
    let mean_y = fit_y.iter().sum::<f64>() / n;
    let mut cov = 0.0_f64;
    let mut var = 0.0_f64;
    for (&x, &y) in fit_x.iter().zip(&fit_y) {
        let dx = x - mean_x;
        cov += dx * (y - mean_y);
        var += dx * dx;
    }
    let slope = cov / var.max(EPS);
    let intercept = mean_y - slope * mean_x;

    let mut diff_sum = 0.0_f64;
    for (&x, &measured) in alias_x.iter().zip(&alias_y) {
        let predicted = slope * x + intercept;
        diff_sum += measured - predicted;
    }
    (diff_sum / (alias_x.len() as f64)) as f32
}

/// Finds narrowband spurs above [`SPUR_MIN_HZ`] standing at least [`SPUR_PROMINENCE_DB`] above
/// the 61-bin local median floor.
#[must_use]
pub fn find_hf_spurs_hz(freqs: &[f64], psd: &[f64]) -> Vec<f32> {
    let mut hf_freqs = Vec::new();
    let mut psd_db = Vec::new();
    for (&f, &p) in freqs.iter().zip(psd) {
        if f >= SPUR_MIN_HZ {
            hf_freqs.push(f);
            psd_db.push(10.0 * p.max(EPS).log10());
        }
    }
    let len = psd_db.len();
    if len < 3 {
        return Vec::new();
    }

    let half_k = SPUR_MEDIAN_KERNEL / 2;
    let mut window_buf = Vec::with_capacity(SPUR_MEDIAN_KERNEL);
    let mut prom = vec![0.0_f64; len];
    for i in 0..len {
        window_buf.clear();
        for offset in 0..SPUR_MEDIAN_KERNEL {
            let idx = (i + offset) as isize - (half_k as isize);
            if idx >= 0 && (idx as usize) < len {
                window_buf.push(psd_db[idx as usize]);
            } else {
                // `scipy.signal.medfilt` zero-pads outside array boundaries.
                window_buf.push(0.0);
            }
        }
        window_buf.sort_by(f64::total_cmp);
        let floor_db = window_buf[half_k];
        prom[i] = psd_db[i] - floor_db;
    }

    // 1D local maxima above `SPUR_PROMINENCE_DB` with minimum distance `SPUR_MIN_DISTANCE_BINS`.
    let mut candidates = Vec::new();
    let mut i = 1_usize;
    while i + 1 < len {
        if prom[i] > prom[i - 1] {
            let mut i_ahead = i + 1;
            while i_ahead + 1 < len && (prom[i_ahead] - prom[i]).abs() <= f64::EPSILON {
                i_ahead += 1;
            }
            if prom[i] > prom[i_ahead] {
                let peak_idx = usize::midpoint(i, i_ahead - 1);
                if prom[peak_idx] >= SPUR_PROMINENCE_DB {
                    candidates.push(peak_idx);
                }
                i = i_ahead;
                continue;
            }
        }
        i += 1;
    }

    candidates.sort_by(|&a, &b| prom[b].total_cmp(&prom[a]).then_with(|| a.cmp(&b)));
    let mut kept: Vec<usize> = Vec::new();
    for cand in candidates {
        if kept
            .iter()
            .all(|&k| cand.abs_diff(k) >= SPUR_MIN_DISTANCE_BINS)
        {
            kept.push(cand);
        }
    }
    kept.sort_unstable();

    if kept.len() > MAX_ISOLATED_SPURS {
        return Vec::new();
    }
    kept.into_iter().map(|idx| hf_freqs[idx] as f32).collect()
}

/// Applies an even-order Butterworth high-pass filter via cascaded Direct Form II Transposed
/// biquad sections, matching `scipy.signal.butter(order, cutoff_hz, btype="highpass", fs=rate, output="sos")`.
fn butterworth_highpass(mono: &[f64], order: usize, cutoff_hz: f64, sample_rate: f64) -> Vec<f64> {
    let mut out = mono.to_vec();
    let wc = (core::f64::consts::PI * cutoff_hz / sample_rate).tan();
    let wc2 = wc * wc;
    let sections = order / 2;
    for k in 0..sections {
        let theta = core::f64::consts::PI * ((2 * k + 1) as f64) / ((2 * order) as f64);
        let alpha = 2.0 * theta.sin();
        let a0 = 1.0 + alpha * wc + wc2;
        let b0 = 1.0 / a0;
        let b1 = -2.0 / a0;
        let b2 = 1.0 / a0;
        let a1 = 2.0 * (wc2 - 1.0) / a0;
        let a2 = (1.0 - alpha * wc + wc2) / a0;
        let (mut z1, mut z2) = (0.0_f64, 0.0_f64);
        for s in &mut out {
            let x = *s;
            let y = b0 * x + z1;
            z1 = b1 * x - a1 * y + z2;
            z2 = b2 * x - a2 * y;
            *s = y;
        }
    }
    out
}

/// Detects isolated one-sample jumps in the >6 kHz residual that exceed both the local 20 ms
/// derivative RMS and their `±2`-sample neighbours.
#[must_use]
pub fn isolated_click_times_s(mono: &[f64], sample_rate: f64) -> Vec<f32> {
    if mono.len() < 4 {
        return Vec::new();
    }
    let filtered = butterworth_highpass(mono, CLICK_HPF_ORDER, CLICK_HPF_HZ, sample_rate);
    let d_len = filtered.len() - 1;
    let mut derivative = vec![0.0_f64; d_len];
    let mut prefix_sq = vec![0.0_f64; d_len + 1];
    for i in 0..d_len {
        let d = (filtered[i + 1] - filtered[i]).abs();
        derivative[i] = d;
        prefix_sq[i + 1] = prefix_sq[i] + d * d;
    }

    let window = ((CLICK_WINDOW_SECONDS * sample_rate) as usize).max(8);
    if d_len <= 2 * window {
        return Vec::new();
    }
    let half_w = (window - 1) / 2;
    let inv_w = 1.0 / (window as f64);

    let mut times = Vec::new();
    let mut last: isize = -(window as isize);

    for i in 0..d_len {
        let d = derivative[i];
        if d <= CLICK_ABS_FLOOR {
            continue;
        }
        let prev_n = derivative[(i + d_len - CLICK_NEIGHBOUR_OFFSET) % d_len];
        let next_n = derivative[(i + CLICK_NEIGHBOUR_OFFSET) % d_len];
        let neighbours = prev_n.max(next_n);
        if d <= CLICK_ISOLATION_RATIO * neighbours {
            continue;
        }
        let k = i + half_w;
        let start = k.saturating_sub(window - 1);
        let end = (k + 1).min(d_len);
        let local_power = (prefix_sq[end] - prefix_sq[start]) * inv_w;
        let local_rms = local_power.max(0.0).sqrt();
        if d > CLICK_LOCAL_RATIO * local_rms {
            if i < window || i > d_len - window {
                continue;
            }
            if (i as isize) - last > (window as isize) {
                times.push((i as f64 / sample_rate) as f32);
            }
            last = i as isize;
        }
    }
    times
}

/// Measures the autocorrelation needle height of the >4 kHz 2nd derivative at candidate audio
/// block sizes (`64, 128, 256, 512`).
#[must_use]
pub fn zipper_sharpness(mono: &[f64], sample_rate: f64) -> (f32, usize) {
    if mono.len() < 1024 {
        return (0.0, ZIPPER_BLOCK_SIZES[0]);
    }
    let filtered = butterworth_highpass(mono, ZIPPER_HPF_ORDER, ZIPPER_HPF_HZ, sample_rate);
    let e_len = filtered.len() - 2;
    let mut envelope = vec![0.0_f64; e_len];
    let mut sum = 0.0_f64;
    for i in 0..e_len {
        let val = (filtered[i + 2] - 2.0 * filtered[i + 1] + filtered[i]).abs();
        envelope[i] = val;
        sum += val;
    }
    let mean = sum / (e_len as f64);
    let mut norm = EPS;
    for val in &mut envelope {
        *val -= mean;
        norm += *val * *val;
    }

    let max_lag = ZIPPER_BLOCK_SIZES[ZIPPER_BLOCK_SIZES.len() - 1]
        + ZIPPER_BLOCK_SIZES[ZIPPER_BLOCK_SIZES.len() - 1] / ZIPPER_NEIGHBOURHOOD_DIVISOR;
    let mut corr_cache = vec![f64::NAN; max_lag + 1];

    let mut corr_at = |lag: usize| -> f64 {
        if let Some(&cached) = corr_cache.get(lag)
            && !cached.is_nan()
        {
            return cached;
        }
        let val = circular_dot(&envelope, lag) / norm;
        if let Some(slot) = corr_cache.get_mut(lag) {
            *slot = val;
        }
        val
    };

    let mut best_sharpness = 0.0_f64;
    let mut best_block = ZIPPER_BLOCK_SIZES[0];

    for block in ZIPPER_BLOCK_SIZES {
        if block >= e_len {
            continue;
        }
        let radius = block / ZIPPER_NEIGHBOURHOOD_DIVISOR;
        let mut max_competitor = corr_at(block / 2);
        for lag in (block - radius)..=(block + radius) {
            if lag.abs_diff(block) > ZIPPER_NEEDLE_HALF_WIDTH {
                max_competitor = max_competitor.max(corr_at(lag));
            }
        }
        let sharpness = corr_at(block) - max_competitor;
        if sharpness > best_sharpness {
            best_sharpness = sharpness;
            best_block = block;
        }
    }

    (best_sharpness as f32, best_block)
}

#[inline]
fn circular_dot(envelope: &[f64], lag: usize) -> f64 {
    let n = envelope.len();
    if lag == 0 || lag >= n {
        return 0.0;
    }
    let head = &envelope[..lag];
    let tail_wrap = &envelope[n - lag..];
    let mut wrap_sum = 0.0_f64;
    for (&a, &b) in head.iter().zip(tail_wrap) {
        wrap_sum += a * b;
    }

    let a_slice = &envelope[lag..];
    let b_slice = &envelope[..n - lag];
    let mut lanes = [0.0_f64; 4];
    let (a_chunks, a_rem) = a_slice.as_chunks::<4>();
    let (b_chunks, b_rem) = b_slice.as_chunks::<4>();
    for (ac, bc) in a_chunks.iter().zip(b_chunks) {
        lanes[0] += ac[0] * bc[0];
        lanes[1] += ac[1] * bc[1];
        lanes[2] += ac[2] * bc[2];
        lanes[3] += ac[3] * bc[3];
    }
    let mut rem_sum = 0.0_f64;
    for (&a, &b) in a_rem.iter().zip(b_rem) {
        rem_sum += a * b;
    }
    wrap_sum + (lanes[0] + lanes[1]) + (lanes[2] + lanes[3]) + rem_sum
}

/// Click timestamps listed in the diagnostic line.
const CLICK_TIMES_IN_DIAGNOSTIC: usize = 5;

impl DigitalArtifactReadings {
    /// True when any hard-defect detector fired (true-peak over, isolated clicks, zipper).
    #[must_use]
    pub fn has_hard_defect(&self) -> bool {
        self.true_peak_dbtp > MAX_TRUE_PEAK_DBTP
            || self.isolated_clicks_per_minute > MAX_ISOLATED_CLICKS_PER_MINUTE
            || self.zipper_sharpness > MAX_ZIPPER_SHARPNESS
    }
}

/// Diagnostic lines in the analyzer's `PASS:` / `FAIL:` / `WARN:` / `NOTE:` vocabulary.
///
/// Hard defects (true-peak over, isolated clicks, zipper) are `FAIL`; top-octave excess and
/// spurs need listening and are `WARN` / `NOTE`.
#[must_use]
pub fn diagnostic_lines(readings: &DigitalArtifactReadings) -> Vec<String> {
    let mut lines = Vec::new();
    if readings.true_peak_dbtp > MAX_TRUE_PEAK_DBTP {
        lines.push(format!(
            "FAIL: Inter-sample true peak {:.2} dBTP clips in the DAC",
            readings.true_peak_dbtp
        ));
    }
    if readings.isolated_clicks_per_minute > MAX_ISOLATED_CLICKS_PER_MINUTE {
        let times: Vec<String> = readings
            .isolated_click_times_s
            .iter()
            .take(CLICK_TIMES_IN_DIAGNOSTIC)
            .map(|t| format!("{t:.2}s"))
            .collect();
        lines.push(format!(
            "FAIL: {:.2} isolated one-sample clicks/minute (at {})",
            readings.isolated_clicks_per_minute,
            times.join(", ")
        ));
    }
    if readings.zipper_sharpness > MAX_ZIPPER_SHARPNESS {
        lines.push(format!(
            "FAIL: Block-rate zipper stepping (needle {:.3} at {}-sample lag)",
            readings.zipper_sharpness, readings.zipper_block
        ));
    }
    if readings.top_octave_excess_db > MAX_TOP_OCTAVE_EXCESS_DB {
        lines.push(format!(
            "WARN: Top octave {:+.1} dB above the 3-12 kHz slope - aliasing or unfiltered noise reaching Nyquist (low-pass hats / oversample saturation)",
            readings.top_octave_excess_db
        ));
    }
    if !readings.hf_spurs_hz.is_empty() {
        let spurs: Vec<String> = readings
            .hf_spurs_hz
            .iter()
            .map(|f| format!("{f:.0} Hz"))
            .collect();
        lines.push(format!("NOTE: Narrowband HF spurs at {}", spurs.join(", ")));
    }
    if lines.is_empty() {
        lines.push(format!(
            "PASS: No digital artifacts (true peak {:.2} dBTP, top octave {:+.1} dB, 0 clicks, zipper needle {:.3})",
            readings.true_peak_dbtp, readings.top_octave_excess_db, readings.zipper_sharpness
        ));
    }
    lines
}

#[cfg(test)]
mod tests;
