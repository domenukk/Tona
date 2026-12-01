//! Piecewise beat-to-sample warp marker mapping and spectral flux transient detector.
//!
//! Provides exact bidirectional piecewise-linear mapping between timeline beats and source
//! audio frames, alongside a pre-emphasized spectral energy flux transient detector.

use alloc::vec::Vec;

use serde::{Deserialize, Serialize};

/// Anchor marker pinning a `source_sample_frame` in an audio clip to a `timeline_beat`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PiecewiseWarpMarker {
    /// Zero-based sample frame offset in the source audio buffer.
    pub source_sample_frame: u64,
    /// Musical timeline beat position where this sample frame is anchored.
    pub timeline_beat: f64,
}

/// Piecewise-linear time-warp map translating between musical beats and source sample frames.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PiecewiseWarpMap {
    markers: Vec<PiecewiseWarpMarker>,
}

impl PiecewiseWarpMap {
    /// Creates a new `PiecewiseWarpMap` sorted by `timeline_beat`.
    #[must_use]
    pub fn new(mut markers: Vec<PiecewiseWarpMarker>) -> Self {
        markers.sort_by(|a, b| {
            a.timeline_beat
                .partial_cmp(&b.timeline_beat)
                .unwrap_or(core::cmp::Ordering::Equal)
        });
        Self { markers }
    }

    /// Returns the sorted slice of warp markers.
    #[inline]
    #[must_use]
    pub fn markers(&self) -> &[PiecewiseWarpMarker] {
        &self.markers
    }

    /// Inserts or updates a warp marker while maintaining sorted order.
    pub fn insert_marker(&mut self, marker: PiecewiseWarpMarker) {
        if let Some(existing) = self
            .markers
            .iter_mut()
            .find(|m| (m.timeline_beat - marker.timeline_beat).abs() < 1e-9)
        {
            *existing = marker;
            return;
        }
        self.markers.push(marker);
        self.markers.sort_by(|a, b| {
            a.timeline_beat
                .partial_cmp(&b.timeline_beat)
                .unwrap_or(core::cmp::Ordering::Equal)
        });
    }

    /// Maps a timeline `beat` to `(exact_source_frame, local_stretch_ratio)` for `(bpm, sample_rate)`.
    #[must_use]
    pub fn beat_to_source_frame(&self, beat: f64, bpm: f32, sample_rate: f32) -> (f64, f32) {
        let safe_bpm = f64::from(if bpm > 0.0 { bpm } else { 120.0 });
        let safe_sr = f64::from(if sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        });
        let nominal_frames_per_beat = 60.0 * safe_sr / safe_bpm;

        match self.markers.as_slice() {
            [] => (beat * nominal_frames_per_beat, 1.0),
            [m0] => (
                (m0.source_sample_frame as f64)
                    + (beat - m0.timeline_beat) * nominal_frames_per_beat,
                1.0,
            ),
            many => {
                let (m0, m1) = if beat <= many[0].timeline_beat {
                    (&many[0], &many[1])
                } else if beat >= many[many.len() - 1].timeline_beat {
                    (&many[many.len() - 2], &many[many.len() - 1])
                } else {
                    many.windows(2)
                        .find(|w| beat >= w[0].timeline_beat && beat <= w[1].timeline_beat)
                        .map_or((&many[0], &many[1]), |w| (&w[0], &w[1]))
                };
                let beat_span = (m1.timeline_beat - m0.timeline_beat).max(1e-9);
                let frame_span = (m1.source_sample_frame as f64) - (m0.source_sample_frame as f64);
                let seg_frames_per_beat = frame_span / beat_span;
                let exact_frame = (m0.source_sample_frame as f64)
                    + (beat - m0.timeline_beat) * seg_frames_per_beat;
                (
                    exact_frame,
                    (seg_frames_per_beat / nominal_frames_per_beat) as f32,
                )
            }
        }
    }

    /// Maps a source `frame` back to its corresponding timeline beat for `(bpm, sample_rate)`.
    #[must_use]
    pub fn source_frame_to_beat(&self, frame: f64, bpm: f32, sample_rate: f32) -> f64 {
        let safe_bpm = f64::from(if bpm > 0.0 { bpm } else { 120.0 });
        let safe_sr = f64::from(if sample_rate > 0.0 {
            sample_rate
        } else {
            48_000.0
        });
        let nominal_frames_per_beat = 60.0 * safe_sr / safe_bpm;

        match self.markers.as_slice() {
            [] => frame / nominal_frames_per_beat,
            [m0] => {
                m0.timeline_beat
                    + (frame - (m0.source_sample_frame as f64)) / nominal_frames_per_beat
            }
            many => {
                let (m0, m1) = if frame <= (many[0].source_sample_frame as f64) {
                    (&many[0], &many[1])
                } else if frame >= (many[many.len() - 1].source_sample_frame as f64) {
                    (&many[many.len() - 2], &many[many.len() - 1])
                } else {
                    many.windows(2)
                        .find(|w| {
                            frame >= (w[0].source_sample_frame as f64)
                                && frame <= (w[1].source_sample_frame as f64)
                        })
                        .map_or((&many[0], &many[1]), |w| (&w[0], &w[1]))
                };
                let frame_span =
                    ((m1.source_sample_frame as f64) - (m0.source_sample_frame as f64)).max(1e-9);
                let beat_span = m1.timeline_beat - m0.timeline_beat;
                m0.timeline_beat
                    + (frame - (m0.source_sample_frame as f64)) * (beat_span / frame_span)
            }
        }
    }
}

/// Detected transient onset within a mono PCM audio buffer.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TransientOnset {
    /// Exact zero-based sample frame of the detected transient attack.
    pub sample_frame: usize,
    /// Time in seconds (`sample_frame as f32 / sample_rate`).
    pub time_seconds: f32,
    /// Half-wave rectified high-frequency spectral flux strength.
    pub flux_strength: f32,
}

/// Detects percussive transient onsets using high-frequency pre-emphasis (`y[n] = x[n] - 0.95 * x[n-1]`).
///
/// Combines short-window positive energy flux, adaptive local moving-average thresholding, and a
/// `40 ms` minimum inter-onset refractory window.
#[must_use]
pub fn detect_transients_spectral_flux(
    pcm: &[f32],
    sample_rate: f32,
    sensitivity: f32,
) -> Vec<TransientOnset> {
    let sr = sample_rate.max(8_000.0);
    if pcm.len() < 64 {
        return Vec::new();
    }
    let sens = sensitivity.clamp(0.0, 1.0);
    let hop = ((0.0005 * sr) as usize).max(8);
    let refractory_frames = ((0.040 * sr) as usize).max(hop * 2);
    let num_hops = pcm.len() / hop;
    if num_hops < 2 {
        return Vec::new();
    }

    let mut hop_flux = Vec::with_capacity(num_hops);
    let mut prev_x = pcm[0];
    let mut prev_e = 0.0_f32;
    for h in 0..num_hops {
        let slice = &pcm[h * hop..(h + 1) * hop];
        let mut sum_sq = 0.0_f32;
        for &x in slice {
            let y = x - 0.95 * prev_x;
            prev_x = x;
            sum_sq += y * y;
        }
        let e = sum_sq / (hop as f32);
        hop_flux.push((e - prev_e).max(0.0));
        prev_e = e;
    }

    let min_flux_floor = 0.003 * (1.4 - 0.8 * sens);
    let thresh_mult = 2.8 - 1.2 * sens;
    let avg_radius = 16usize;
    let mut onsets = Vec::new();
    let mut last_onset_frame: Option<usize> = None;

    for h in 0..num_hops {
        let f_val = hop_flux[h];
        if f_val <= min_flux_floor {
            continue;
        }
        let w_start = h.saturating_sub(avg_radius);
        let w_end = (h + avg_radius + 1).min(num_hops);
        let local_mean: f32 =
            hop_flux[w_start..w_end].iter().sum::<f32>() / ((w_end - w_start) as f32);
        if f_val <= local_mean * thresh_mult + min_flux_floor {
            continue;
        }

        let hop_start = h * hop;
        let hop_end = (hop_start + hop).min(pcm.len());
        let mut max_abs_y = 0.0_f32;
        let mut p_x = if hop_start > 0 {
            pcm[hop_start - 1]
        } else {
            pcm[0]
        };
        for &x in &pcm[hop_start..hop_end] {
            let ay = (x - 0.95 * p_x).abs();
            p_x = x;
            if ay > max_abs_y {
                max_abs_y = ay;
            }
        }
        let mut refined_frame = hop_start;
        let edge_thresh = max_abs_y * 0.15;
        p_x = if hop_start > 0 {
            pcm[hop_start - 1]
        } else {
            pcm[0]
        };
        for (offset, &x) in pcm[hop_start..hop_end].iter().enumerate() {
            let ay = (x - 0.95 * p_x).abs();
            p_x = x;
            if ay >= edge_thresh {
                refined_frame = hop_start + offset;
                break;
            }
        }
        if let Some(prev_frame) = last_onset_frame
            && refined_frame < prev_frame + refractory_frames
        {
            continue;
        }
        last_onset_frame = Some(refined_frame);
        onsets.push(TransientOnset {
            sample_frame: refined_frame,
            time_seconds: (refined_frame as f32) / sr,
            flux_strength: f_val,
        });
    }
    onsets
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;
    use crate::fast_math::{ext::FastMathExt, trig::fast_sin};

    #[test]
    fn test_warp_map_piecewise_markers_exact_beat_alignment() {
        let sr = 48_000.0_f32;
        let bpm = 120.0_f32;
        let map = PiecewiseWarpMap::new(vec![
            PiecewiseWarpMarker {
                source_sample_frame: 0,
                timeline_beat: 0.0,
            },
            PiecewiseWarpMarker {
                source_sample_frame: 12_000,
                timeline_beat: 1.0,
            },
            PiecewiseWarpMarker {
                source_sample_frame: 48_000,
                timeline_beat: 2.0,
            },
            PiecewiseWarpMarker {
                source_sample_frame: 72_000,
                timeline_beat: 3.0,
            },
        ]);

        assert!((map.beat_to_source_frame(0.0, bpm, sr).0 - 0.0).abs() < 1e-6);
        assert!((map.beat_to_source_frame(1.0, bpm, sr).0 - 12_000.0).abs() < 1e-6);
        assert!((map.beat_to_source_frame(2.0, bpm, sr).0 - 48_000.0).abs() < 1e-6);
        assert!((map.beat_to_source_frame(3.0, bpm, sr).0 - 72_000.0).abs() < 1e-6);

        let (f_half, ratio_0) = map.beat_to_source_frame(0.5, bpm, sr);
        assert!((f_half - 6_000.0).abs() < 1e-6 && (ratio_0 - 0.5).abs() < 1e-5);
        let (f_one_half, ratio_1) = map.beat_to_source_frame(1.5, bpm, sr);
        assert!((f_one_half - 30_000.0).abs() < 1e-6 && (ratio_1 - 1.5).abs() < 1e-5);

        for step in 0..=30 {
            let beat = f64::from(step) * 0.1;
            let (frame, _) = map.beat_to_source_frame(beat, bpm, sr);
            assert!((map.source_frame_to_beat(frame, bpm, sr) - beat).abs() < 1e-6);
        }
    }

    #[test]
    fn test_spectral_flux_transient_detector_on_16th_drum_break() {
        let sr = 48_000.0_f32;
        let total_frames = 48_000;
        let mut drum_pcm = vec![0.0_f32; total_frames];
        let expected_hits: [usize; 8] = [0, 6_000, 12_000, 18_000, 24_000, 30_000, 36_000, 42_000];
        for &onset in &expected_hits {
            for i in 0..2_400 {
                let t = (i as f32) / sr;
                let env = (-t * 60.0).fast_exp();
                let transient = fast_sin(t * 3_500.0 * core::f32::consts::TAU)
                    + 0.7 * fast_sin(t * 7_200.0 * core::f32::consts::TAU);
                drum_pcm[onset + i] += transient * env * 0.6;
            }
        }

        let detected = detect_transients_spectral_flux(&drum_pcm, sr, 0.6);
        assert_eq!(detected.len(), expected_hits.len());
        let max_err_samples = (0.0015 * sr) as usize;
        for (got, &expected) in detected.iter().zip(expected_hits.iter()) {
            assert!(got.sample_frame.abs_diff(expected) <= max_err_samples);
        }

        let bass_pcm: Vec<f32> = (0..total_frames)
            .map(|n| 0.8 * fast_sin(((n as f32) / sr) * 65.0 * core::f32::consts::TAU))
            .collect();
        assert_eq!(detect_transients_spectral_flux(&bass_pcm, sr, 0.6).len(), 0);
    }
}
