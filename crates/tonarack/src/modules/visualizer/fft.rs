//! Hann-windowed `2048`-point FFT spectrum analysis and SIMD exponential band smoothing.

use std::sync::{Arc, Mutex, OnceLock};

use bevy::log::debug;
use spectrum_analyzer::{FrequencyLimit, samples_fft_to_spectrum, scaling::divide_by_N_sqrt};

use super::{
    MAX_VIS_BAR_PCT, MAX_VIS_DT_SECS, MIN_VIS_BAR_PCT, VISUALIZER_BAND_COUNT, VisualizerBuffer,
};

/// FFT window size in samples (`42.67 ms` at `48 kHz`).
pub(super) const FFT_SIZE: usize = 2048;
/// Number of positive FFT frequency bins (`0..FFT_SIZE / 2`).
const FFT_BIN_COUNT: usize = FFT_SIZE / 2;
/// Minimum accumulated live audio samples required before running the first FFT.
const MIN_LIVE_SAMPLES_FOR_FFT: usize = 256;
/// Number of `f32x8` SIMD lanes per vector.
const SIMD_LANES: usize = 8;
/// Number of `f32x8` chunks covering [`VISUALIZER_BAND_COUNT`].
const SIMD_CHUNK_COUNT: usize = VISUALIZER_BAND_COUNT / SIMD_LANES;
/// Lower bound of the analyzed audio spectrum in Hz.
const MIN_SPECTRUM_FREQ_HZ: f32 = 20.0;
/// Upper bound of the analyzed audio spectrum in Hz.
const MAX_SPECTRUM_FREQ_HZ: f32 = 20_000.0;
/// Logarithmic frequency decades from `20 Hz` to `20 kHz` (`log10(1000) = 3.0`).
const SPECTRUM_DECADE_SPAN: f32 = 3.0;
/// Coherent amplitude gain restoration factor for a periodic Hann window (`1 / 0.5 = 2.0`).
const HANN_COHERENT_GAIN_COMP: f32 = 2.0;
/// Maximum clamped absolute sample magnitude fed into the FFT.
pub(super) const MAX_FFT_SAMPLE_ABS: f32 = 4.0;
/// Minimum absolute sample magnitude considered non-silent live audio.
pub(super) const LIVE_SIGNAL_EPSILON: f32 = 1e-4;
/// Lower `dBFS` floor mapped to [`MIN_VIS_BAR_PCT`].
const VIS_FLOOR_DBFS: f32 = -54.0;
/// Dynamic range (in dB) mapped across `[MIN_VIS_BAR_PCT, MAX_VIS_BAR_PCT]`.
const VIS_DYNAMIC_RANGE_DB: f32 = 54.0;
/// Amplitude-to-dB conversion factor (`20 * log10(amp)`).
const DB_PER_DECADE: f32 = 20.0;
/// Exponential attack rate (`1/s`) for rising spectrum bars.
const VIS_ATTACK_RATE: f32 = 28.0;
/// Exponential release rate (`1/s`) for falling spectrum bars.
const VIS_RELEASE_RATE: f32 = 11.0;
/// Exponential decay rate (`1/s`) for stale spectrum bands after grace window.
const STALE_DECAY_RATE: f32 = 9.0;
/// Number of low-frequency bands checked for sparse FFT bin gap interpolation.
const LOW_BAND_INTERP_LIMIT: usize = 10;

/// Cached bin mapping + non-empty band mask for `2048`-point FFT keyed by integer sample rate (Hz).
struct BinMapperTable {
    bin_to_band: [usize; FFT_BIN_COUNT],
    band_has_bin: [bool; VISUALIZER_BAND_COUNT],
}

static BIN_MAPPER_CACHE: Mutex<Option<(u32, Arc<BinMapperTable>)>> = Mutex::new(None);
static HANN_WINDOW: OnceLock<[f32; FFT_SIZE]> = OnceLock::new();

fn build_bin_mapper(sample_rate_hz: u32) -> BinMapperTable {
    let mut bin_to_band = [VISUALIZER_BAND_COUNT; FFT_BIN_COUNT];
    let mut band_has_bin = [false; VISUALIZER_BAND_COUNT];
    let sample_rate = sample_rate_hz.max(1) as f32;
    let bin_hz = sample_rate / (FFT_SIZE as f32);
    let log_min = MIN_SPECTRUM_FREQ_HZ.log10();
    let bands_f32 = VISUALIZER_BAND_COUNT as f32;

    for (i, slot) in bin_to_band.iter_mut().enumerate() {
        let f = (i as f32) * bin_hz;
        if (MIN_SPECTRUM_FREQ_HZ..=MAX_SPECTRUM_FREQ_HZ).contains(&f) {
            let norm = (f.log10() - log_min) / SPECTRUM_DECADE_SPAN;
            let idx_f = (norm * bands_f32).floor();
            if idx_f >= 0.0 && idx_f < bands_f32 {
                let band_idx = idx_f as usize;
                *slot = band_idx;
                band_has_bin[band_idx] = true;
            }
        }
    }
    BinMapperTable {
        bin_to_band,
        band_has_bin,
    }
}

fn get_bin_mapper_for_sr(sample_rate_hz: u32) -> Arc<BinMapperTable> {
    let sr = sample_rate_hz.max(1);
    match BIN_MAPPER_CACHE.lock() {
        Ok(mut guard) => {
            if let Some((cached_sr, table)) = guard.as_ref()
                && *cached_sr == sr
            {
                return Arc::clone(table);
            }
            let table = Arc::new(build_bin_mapper(sr));
            *guard = Some((sr, Arc::clone(&table)));
            table
        }
        Err(poisoned) => {
            let mut guard = poisoned.into_inner();
            let table = Arc::new(build_bin_mapper(sr));
            *guard = Some((sr, Arc::clone(&table)));
            table
        }
    }
}

#[cfg(test)]
fn get_bin_mapper() -> Arc<BinMapperTable> {
    get_bin_mapper_for_sr(audio_engine::constants::DEFAULT_SAMPLE_RATE as u32)
}

fn get_hann_window() -> &'static [f32; FFT_SIZE] {
    HANN_WINDOW.get_or_init(|| {
        let mut window = [0.0f32; FFT_SIZE];
        let inv_n = core::f32::consts::TAU / (FFT_SIZE as f32);
        for (n, w) in window.iter_mut().enumerate() {
            *w = 0.5 * (1.0 - (inv_n * (n as f32)).cos());
        }
        window
    })
}

#[inline]
pub(super) const fn sanitize_dt(dt: f32) -> f32 {
    if dt.is_finite() {
        dt.clamp(0.0, MAX_VIS_DT_SECS)
    } else {
        0.0
    }
}

#[inline]
pub(super) const fn sanitize_band_pct(val: f32) -> f32 {
    if val.is_finite() {
        val.clamp(MIN_VIS_BAR_PCT, MAX_VIS_BAR_PCT)
    } else {
        MIN_VIS_BAR_PCT
    }
}

fn fill_windowed_fft_input(buffer: &VisualizerBuffer, fft_input: &mut [f32; FFT_SIZE]) -> f32 {
    let window = get_hann_window();
    let mut window_energy = 0.0f32;
    let filled = buffer.history_filled;
    if filled == FFT_SIZE {
        let oldest = buffer.history_write_pos;
        for (idx, dst) in fft_input.iter_mut().enumerate() {
            let s = buffer.history_ring[(oldest + idx) % FFT_SIZE];
            window_energy += s * s;
            *dst = s * window[idx] * HANN_COHERENT_GAIN_COMP;
        }
    } else {
        let oldest = (buffer.history_write_pos + FFT_SIZE - filled) % FFT_SIZE;
        let dst_offset = (FFT_SIZE - filled) / 2;
        let sub_inv_n = core::f32::consts::TAU / (filled as f32);
        let length_comp = HANN_COHERENT_GAIN_COMP * ((FFT_SIZE as f32) / (filled as f32));
        for k in 0..filled {
            let s = buffer.history_ring[(oldest + k) % FFT_SIZE];
            window_energy += s * s;
            let local_hann = 0.5 * (1.0 - (sub_inv_n * (k as f32)).cos());
            fft_input[dst_offset + k] = s * local_hann * length_comp;
        }
    }
    (window_energy / (filled as f32)).sqrt()
}

fn map_bands_to_target_pcts(
    bands: &[f32; VISUALIZER_BAND_COUNT],
    full_scale_mag: f32,
    out_targets: &mut [f32; VISUALIZER_BAND_COUNT],
) {
    let pct_span = MAX_VIS_BAR_PCT - MIN_VIS_BAR_PCT;
    for (i, &mag) in bands.iter().enumerate() {
        let norm_amp = if full_scale_mag > 0.0 {
            (mag / full_scale_mag).max(0.0)
        } else {
            0.0
        };
        let pct = if norm_amp > 0.0 {
            let db = DB_PER_DECADE * norm_amp.log10();
            let norm_db = ((db - VIS_FLOOR_DBFS) / VIS_DYNAMIC_RANGE_DB).clamp(0.0, 1.0);
            MIN_VIS_BAR_PCT + norm_db * pct_span
        } else {
            MIN_VIS_BAR_PCT
        };
        out_targets[i] = sanitize_band_pct(pct);
    }
}

/// Runs a Hann-windowed `2048`-point FFT at [`audio_engine::constants::DEFAULT_SAMPLE_RATE`].
#[cfg(test)]
pub(super) fn process_visualizer_fft(buffer: &mut VisualizerBuffer, current_time: f64) {
    process_visualizer_fft_at_sr(
        buffer,
        current_time,
        audio_engine::constants::DEFAULT_SAMPLE_RATE,
    );
}

/// Runs a Hann-windowed `2048`-point FFT on the sliding history buffer once at least
/// [`MIN_LIVE_SAMPLES_FOR_FFT`] samples have accumulated using the active `sample_rate_hz`.
pub(super) fn process_visualizer_fft_at_sr(
    buffer: &mut VisualizerBuffer,
    current_time: f64,
    sample_rate_hz: f32,
) {
    let saw_live = buffer.ingest_incoming_samples();
    if buffer.history_filled < MIN_LIVE_SAMPLES_FOR_FFT || buffer.history_ring.len() != FFT_SIZE {
        return;
    }

    let mut fft_input = [0.0f32; FFT_SIZE];
    let rms = fill_windowed_fft_input(buffer, &mut fft_input);
    if !saw_live && rms <= LIVE_SIGNAL_EPSILON {
        return;
    }

    let sample_rate_f32 = if sample_rate_hz.is_finite() && sample_rate_hz > 0.0 {
        sample_rate_hz
    } else {
        audio_engine::constants::DEFAULT_SAMPLE_RATE
    };
    let sample_rate_u32 = sample_rate_f32.round().max(1.0) as u32;
    let hz_to_bin = (FFT_SIZE as f32) / sample_rate_f32;
    let full_scale_mag = (FFT_SIZE as f32).sqrt() * 0.5;

    match samples_fft_to_spectrum(
        &fft_input,
        sample_rate_u32,
        FrequencyLimit::All,
        Some(&divide_by_N_sqrt),
    ) {
        Ok(spec) => {
            let mut bands = [0.0f32; VISUALIZER_BAND_COUNT];
            let mapper = get_bin_mapper_for_sr(sample_rate_u32);
            for (freq, val) in spec.data() {
                let (f, v) = (freq.val(), val.val());
                if f.is_finite() && v.is_finite() && f >= MIN_SPECTRUM_FREQ_HZ {
                    let bin_idx = (f * hz_to_bin).round() as usize;
                    if let Some(&band_idx) = mapper.bin_to_band.get(bin_idx)
                        && band_idx < VISUALIZER_BAND_COUNT
                    {
                        bands[band_idx] = bands[band_idx].max(v);
                    }
                }
            }
            interpolate_sparse_low_bands(&mut bands, &mapper.band_has_bin);
            map_bands_to_target_pcts(&bands, full_scale_mag, &mut buffer.target_bands);
            if rms > LIVE_SIGNAL_EPSILON {
                buffer.last_update_time = current_time;
                buffer.settled_at_rest = false;
            }
        }
        Err(err) => debug!("Skipping visualizer FFT update: {err}"),
    }
}

fn interpolate_sparse_low_bands(
    bands: &mut [f32; VISUALIZER_BAND_COUNT],
    band_has_bin: &[bool; VISUALIZER_BAND_COUNT],
) {
    for b in 1..LOW_BAND_INTERP_LIMIT {
        if band_has_bin[b] {
            continue;
        }
        let mut prev_idx = b - 1;
        while prev_idx > 0 && !band_has_bin[prev_idx] {
            prev_idx -= 1;
        }
        let mut next_idx = b + 1;
        while next_idx < LOW_BAND_INTERP_LIMIT && !band_has_bin[next_idx] {
            next_idx += 1;
        }
        let span = (next_idx - prev_idx) as f32;
        let frac = ((b - prev_idx) as f32) / span;
        bands[b] = bands[prev_idx] + (bands[next_idx] - bands[prev_idx]) * frac;
    }
}

/// Applies unconditional exponential SIMD attack/release smoothing to all 32 spectrum bands,
/// sanitizing non-finite values and clamping strictly to `[MIN_VIS_BAR_PCT, MAX_VIS_BAR_PCT]`.
pub fn smooth_visualizer_bands(buffer: &mut VisualizerBuffer, dt: f32) {
    use audio_engine::wide::f32x8;

    let safe_dt = sanitize_dt(dt);
    let alpha_up = 1.0 - (-VIS_ATTACK_RATE * safe_dt).exp();
    let alpha_down = 1.0 - (-VIS_RELEASE_RATE * safe_dt).exp();

    let v_alpha_up = f32x8::splat(alpha_up);
    let v_alpha_down = f32x8::splat(alpha_down);
    let v_min = f32x8::splat(MIN_VIS_BAR_PCT);
    let v_max = f32x8::splat(MAX_VIS_BAR_PCT);

    for chunk_idx in 0..SIMD_CHUNK_COUNT {
        let offset = chunk_idx * SIMD_LANES;
        let mut target_arr = [MIN_VIS_BAR_PCT; SIMD_LANES];
        let mut smooth_arr = [MIN_VIS_BAR_PCT; SIMD_LANES];
        for lane in 0..SIMD_LANES {
            target_arr[lane] = sanitize_band_pct(buffer.target_bands[offset + lane]);
            smooth_arr[lane] = sanitize_band_pct(buffer.smoothed_bands[offset + lane]);
        }

        let v_target = f32x8::from(target_arr);
        let v_smooth = f32x8::from(smooth_arr);
        let v_diff = v_target - v_smooth;
        let v_rise = v_diff.max(f32x8::ZERO) * v_alpha_up;
        let v_fall = v_diff.min(f32x8::ZERO) * v_alpha_down;
        let v_next = (v_smooth + v_rise + v_fall).max(v_min).min(v_max);

        let out: [f32; SIMD_LANES] = v_next.into();
        buffer.smoothed_bands[offset..offset + SIMD_LANES].copy_from_slice(&out);
    }
}

pub(super) fn decay_stale_target_bands(buffer: &mut VisualizerBuffer, safe_dt: f32) {
    let decay_factor = (-STALE_DECAY_RATE * safe_dt).exp();
    for target in &mut buffer.target_bands {
        let clean = sanitize_band_pct(*target);
        *target = (MIN_VIS_BAR_PCT + (clean - MIN_VIS_BAR_PCT) * decay_factor)
            .clamp(MIN_VIS_BAR_PCT, MAX_VIS_BAR_PCT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_smooth_visualizer_bands_strictly_bounded_for_extreme_dt_and_nan() {
        let test_dts = [
            0.0_f32,
            0.016,
            0.12,
            0.5,
            5.0,
            f32::NAN,
            f32::INFINITY,
            -1.0,
        ];

        for &dt in &test_dts {
            let mut buffer = VisualizerBuffer::default();
            for i in 0..VISUALIZER_BAND_COUNT {
                buffer.smoothed_bands[i] = match i % 4 {
                    0 => 85.0,
                    1 => f32::NAN,
                    2 => -50.0,
                    _ => 150.0,
                };
                buffer.target_bands[i] = match i % 3 {
                    0 => MIN_VIS_BAR_PCT,
                    1 => MAX_VIS_BAR_PCT,
                    _ => f32::NEG_INFINITY,
                };
            }

            smooth_visualizer_bands(&mut buffer, dt);

            for (band_idx, &val) in buffer.smoothed_bands.iter().enumerate() {
                assert!(
                    val.is_finite(),
                    "band {band_idx} turned non-finite ({val}) for dt={dt}"
                );
                assert!(
                    (MIN_VIS_BAR_PCT..=MAX_VIS_BAR_PCT).contains(&val),
                    "band {band_idx} escaped [{MIN_VIS_BAR_PCT}, {MAX_VIS_BAR_PCT}]: got {val} for dt={dt}"
                );
            }
        }
    }

    #[test]
    fn test_visualizer_multi_tone_signal_stays_active_across_variable_dt() {
        let sample_rate = audio_engine::constants::DEFAULT_SAMPLE_RATE;
        let tone_freqs_hz = [55.0_f32, 110.0, 220.0, 440.0, 880.0, 1760.0, 3520.0, 7040.0];
        let tone_amp = 0.12_f32;
        let frame_dts = [0.008_f32, 0.016, 0.033, 0.12, 0.25, 0.016, 0.085];

        let mut buffer = VisualizerBuffer {
            initialized: true,
            ..Default::default()
        };
        let mut sample_cursor = 0usize;
        let mut elapsed = 0.1_f64;

        for (frame_idx, &dt) in frame_dts.iter().enumerate() {
            buffer.audio_data.clear();
            for _ in 0..512usize {
                let t = (sample_cursor as f32) / sample_rate;
                let mut s = 0.0_f32;
                for &freq in &tone_freqs_hz {
                    s += tone_amp * (core::f32::consts::TAU * freq * t).sin();
                }
                buffer.audio_data.push(s);
                sample_cursor += 1;
            }
            elapsed += f64::from(dt);
            process_visualizer_fft(&mut buffer, elapsed);
            smooth_visualizer_bands(&mut buffer, dt);

            let max_bar_pct = buffer
                .smoothed_bands
                .iter()
                .copied()
                .fold(MIN_VIS_BAR_PCT, f32::max);
            // Frame 0 uses a short 8ms cold-start step (`1 - exp(-28*0.008) = 20%` attack ramp);
            // once ramped (frame >= 1), all variable-dt steps including 0.12s/0.25s stay > 25%.
            let min_expected_peak = if frame_idx == 0 { 12.0 } else { 25.0 };
            let active_thresh = if frame_idx == 0 { 8.0 } else { 20.0 };
            let active_bars = buffer
                .smoothed_bands
                .iter()
                .filter(|&&b| b > active_thresh)
                .count();

            assert!(
                max_bar_pct > min_expected_peak,
                "Expected max_bar_pct > {min_expected_peak} for frame={frame_idx} dt={dt}, got {max_bar_pct}"
            );
            assert!(
                active_bars >= 6,
                "Expected active_bars >= 6 for multi-tone signal at frame={frame_idx} dt={dt}, got {active_bars}"
            );
        }
    }

    #[test]
    fn test_bin_mapper_covers_full_audio_spectrum_at_48khz() {
        let mapper = get_bin_mapper();
        assert_eq!(mapper.bin_to_band[1], 0);
        assert_eq!(mapper.bin_to_band[0], VISUALIZER_BAND_COUNT);
        let high_bin = (19_500.0_f32 * (FFT_SIZE as f32)
            / audio_engine::constants::DEFAULT_SAMPLE_RATE)
            .round() as usize;
        assert_eq!(mapper.bin_to_band[high_bin], VISUALIZER_BAND_COUNT - 1);
    }

    #[test]
    fn smooth_visualizer_bands_handles_large_dt_and_nan_without_overshoot() {
        let mut buffer = VisualizerBuffer {
            smoothed_bands: [10.0; VISUALIZER_BAND_COUNT],
            target_bands: [80.0; VISUALIZER_BAND_COUNT],
            last_update_time: 1.0,
            ..Default::default()
        };

        smooth_visualizer_bands(&mut buffer, 0.5);
        for &val in &buffer.smoothed_bands {
            assert!(val.is_finite(), "Smoothed band must remain finite");
            assert!(
                (10.0..=80.0).contains(&val),
                "Exponential smoothing must approach target monotonically without overshoot (got {val})"
            );
            assert!((MIN_VIS_BAR_PCT..=MAX_VIS_BAR_PCT).contains(&val));
        }

        smooth_visualizer_bands(&mut buffer, f32::NAN);
        for &val in &buffer.smoothed_bands {
            assert!(val.is_finite());
            assert!((MIN_VIS_BAR_PCT..=MAX_VIS_BAR_PCT).contains(&val));
        }
    }

    #[test]
    fn process_visualizer_fft_keeps_rolling_2048_sample_window() {
        let mut buffer = VisualizerBuffer::default();
        let sr = audio_engine::constants::DEFAULT_SAMPLE_RATE;
        for i in 0..1024usize {
            let t = (i as f32) / sr;
            buffer
                .audio_data
                .push((core::f32::consts::TAU * 1000.0 * t).sin());
        }
        process_visualizer_fft(&mut buffer, 1.0);
        assert_eq!(
            buffer.history_filled, 1024,
            "Rolling history ring must retain accumulated 1024 samples"
        );
        assert_eq!(buffer.last_update_time, 1.0);

        for i in 1024..3024usize {
            let t = (i as f32) / sr;
            buffer
                .audio_data
                .push((core::f32::consts::TAU * 1000.0 * t).sin());
        }
        process_visualizer_fft(&mut buffer, 2.0);
        assert_eq!(
            buffer.history_filled, FFT_SIZE,
            "Rolling history ring must cap at 2048 newest samples"
        );
        assert_eq!(buffer.history_ring.len(), FFT_SIZE);
        assert!(
            buffer.target_bands.iter().any(|&v| v > 15.0),
            "1 kHz sine wave must produce an active peak in the spectrum"
        );
    }
}
