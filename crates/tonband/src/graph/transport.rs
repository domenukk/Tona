use alloc::{sync::Arc, vec::Vec};

/// Minimum allowed tempo in [`TempoMap`] to prevent division by zero.
pub const MIN_TEMPO_MAP_BPM: f32 = 1.0;
/// Maximum allowed tempo in [`TempoMap`].
pub const MAX_TEMPO_MAP_BPM: f32 = 999.0;
/// Default fallback tempo when a [`TempoMap`] is empty.
pub const DEFAULT_TEMPO_MAP_BPM: f32 = 120.0;
/// Seconds per minute for exact piecewise tempo integration.
const SECONDS_PER_MINUTE_F64: f64 = 60.0;

/// Single piecewise-constant tempo breakpoint at a beat position.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TempoPoint {
    /// Musical timeline position in quarter-note beats.
    pub beat: f64,
    /// Tempo in beats per minute starting at `beat`.
    pub bpm: f32,
}

/// Sorted, immutable, `no_std`-compatible piecewise-constant tempo map.
///
/// Stored as `Arc<Vec<TempoPoint>>` (rather than unsized `Arc<[TempoPoint]>`) so the `ArcInner`
/// control block remains fixed-size (`20 B, align = 4` on 32-bit ARMv8-M) inside internal SRAM
/// regardless of breakpoint count, keeping `LDREX`/`STREX` atomics off external PSRAM.
#[derive(Debug, Clone, PartialEq)]
pub struct TempoMap {
    pub(crate) points: Arc<Vec<TempoPoint>>,
}

impl TempoMap {
    /// Builds a sorted [`TempoMap`] from arbitrary tempo breakpoints.
    ///
    /// Non-finite beats or non-positive/non-finite BPMs are ignored; valid BPM values
    /// are clamped to `[MIN_TEMPO_MAP_BPM, MAX_TEMPO_MAP_BPM]`. When duplicate beat
    /// positions exist, the last breakpoint wins.
    #[must_use]
    pub fn new(points: Vec<TempoPoint>) -> Self {
        let mut cleaned: Vec<TempoPoint> = points
            .into_iter()
            .filter(|p| p.beat.is_finite() && p.bpm.is_finite() && p.bpm > 0.0)
            .map(|p| TempoPoint {
                beat: p.beat,
                bpm: p.bpm.clamp(MIN_TEMPO_MAP_BPM, MAX_TEMPO_MAP_BPM),
            })
            .collect();
        // O(1)-stack stable insertion sort avoids pulling `driftsort_main` (~4 KiB stack) on no_std.
        for i in 1..cleaned.len() {
            let mut j = i;
            while j > 0
                && crate::fast_math::f64_partial_cmp_soft_free(cleaned[j - 1].beat, cleaned[j].beat)
                    == Some(core::cmp::Ordering::Greater)
            {
                cleaned.swap(j - 1, j);
                j -= 1;
            }
        }
        let mut deduped: Vec<TempoPoint> = Vec::with_capacity(cleaned.len());
        for pt in cleaned {
            if let Some(last) = deduped.last_mut()
                && crate::fast_math::f64_eq_soft_free(last.beat, pt.beat)
            {
                last.bpm = pt.bpm;
            } else {
                deduped.push(pt);
            }
        }
        Self {
            points: Arc::new(deduped),
        }
    }

    /// Creates a constant-tempo map starting at beat `0.0`.
    #[must_use]
    pub fn constant(bpm: f32) -> Self {
        Self::new(alloc::vec![TempoPoint { beat: 0.0, bpm }])
    }

    /// Returns the sorted tempo breakpoints.
    #[inline]
    #[must_use]
    pub fn points(&self) -> &[TempoPoint] {
        &self.points
    }

    /// Returns `true` if no valid tempo breakpoints are present.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Binary-searches the active BPM at `beat` (`0` soft-float comparisons, `O(log N)`).
    #[must_use]
    pub fn bpm_at_beat(&self, beat: f64) -> f32 {
        if self.points.is_empty() {
            return DEFAULT_TEMPO_MAP_BPM;
        }
        match self.points.binary_search_by(|p| {
            crate::fast_math::f64_partial_cmp_soft_free(p.beat, beat)
                .unwrap_or(core::cmp::Ordering::Equal)
        }) {
            Ok(idx) => self.points[idx].bpm,
            Err(0) => self.points[0].bpm,
            Err(idx) => self.points[idx - 1].bpm,
        }
    }

    /// Integrates piecewise tempo segments to convert a beat position `>= 0.0` to a sample index.
    #[must_use]
    pub fn beat_to_sample(&self, beat: f64, sample_rate: f64) -> u64 {
        if !beat.is_finite() || beat <= 0.0 || !sample_rate.is_finite() || sample_rate <= 0.0 {
            return 0;
        }
        let mut cursor_beat = 0.0_f64;
        let mut total_secs = 0.0_f64;
        let mut current_bpm = f64::from(self.bpm_at_beat(0.0));

        for pt in self.points.iter() {
            if pt.beat <= 0.0 {
                continue;
            }
            if pt.beat >= beat {
                break;
            }
            total_secs += (pt.beat - cursor_beat) * (SECONDS_PER_MINUTE_F64 / current_bpm);
            cursor_beat = pt.beat;
            current_bpm = f64::from(pt.bpm);
        }
        total_secs += (beat - cursor_beat) * (SECONDS_PER_MINUTE_F64 / current_bpm);
        let samples = libm::round(total_secs * sample_rate);
        if samples <= 0.0 { 0 } else { samples as u64 }
    }

    /// Integrates piecewise tempo segments to convert a sample index back to a beat position.
    #[must_use]
    pub fn sample_to_beat(&self, sample: u64, sample_rate: f64) -> f64 {
        if sample == 0 || !sample_rate.is_finite() || sample_rate <= 0.0 {
            return 0.0;
        }
        let mut remaining_secs = (sample as f64) / sample_rate;
        let mut cursor_beat = 0.0_f64;
        let mut current_bpm = f64::from(self.bpm_at_beat(0.0));

        for pt in self.points.iter() {
            if pt.beat <= 0.0 {
                continue;
            }
            let seg_beats = pt.beat - cursor_beat;
            let seg_secs = seg_beats * (SECONDS_PER_MINUTE_F64 / current_bpm);
            if remaining_secs <= seg_secs {
                return cursor_beat + remaining_secs * (current_bpm / SECONDS_PER_MINUTE_F64);
            }
            remaining_secs -= seg_secs;
            cursor_beat = pt.beat;
            current_bpm = f64::from(pt.bpm);
        }
        cursor_beat + remaining_secs * (current_bpm / SECONDS_PER_MINUTE_F64)
    }
}

/// Transport state (play/pause, bpm, etc).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub struct Transport {
    /// Whether playback is active.
    pub playing: bool,
    /// Whether recording is active.
    pub recording: bool,
    /// Current playback position in seconds.
    pub position: f64,
    /// Current playback position in samples.
    pub position_samples: i64,
    /// Current bar/beat position.
    pub bar_beat: f64,
    /// Current BPM.
    pub bpm: f32,
    /// Optional piecewise tempo map overriding scalar `bpm` as playback advances.
    #[cfg_attr(feature = "bevy", reflect(ignore))]
    pub tempo_map: Option<TempoMap>,
    /// Playback speed multiplier (tape speed).
    pub playback_speed: f32,
    /// Time signature map: (`beat_position`, numerator, denominator).
    /// Stored as `Arc<Vec<_>>` (instead of unsized `Arc<[_]>`) so the `ArcInner` control block
    /// stays fixed-size (`20 B, align = 4` on 32-bit ARMv8-M) inside internal SRAM regardless
    /// of entry count, keeping exclusive-monitor `LDREX`/`STREX` atomics off external PSRAM.
    pub time_sig_map: Arc<Vec<(f64, u16, u16)>>,
    /// Whether looping is enabled.
    pub loop_enabled: bool,
    /// Loop start position in beats.
    pub loop_start: f64,
    /// Loop end position in beats.
    pub loop_end: f64,
    /// SMPTE frame rate (e.g., 24.0, 25.0, 29.97, 30.0).
    pub smpte_frame_rate: f32,
    /// SMPTE offset in seconds (where the timeline starts relative to absolute timecode).
    pub smpte_offset_seconds: f64,
}

impl Default for Transport {
    fn default() -> Self {
        Self {
            playing: false,
            recording: false,
            position: 0.0,
            position_samples: 0,
            bar_beat: 0.0,
            bpm: 120.0,
            tempo_map: None,
            playback_speed: 1.0,
            time_sig_map: Arc::new(alloc::vec![(0.0, 4, 4)]),
            loop_enabled: false,
            loop_start: 0.0,
            loop_end: 4.0,
            smpte_frame_rate: 24.0,
            smpte_offset_seconds: 0.0,
        }
    }
}

/// SMPTE timecode representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmpteTimecode {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u8,
    pub subframes: u8,
}

impl Transport {
    /// Returns the absolute SMPTE timecode for the current transport position (`0` soft-float).
    #[must_use]
    pub fn get_smpte_timecode(&self, sample_rate: f32) -> SmpteTimecode {
        const SECONDS_PER_HOUR: u64 = 3600;
        const SECONDS_PER_MINUTE: u64 = 60;
        const SUBFRAMES_PER_FRAME: u128 = 80;

        let sr = if sample_rate.is_finite() && sample_rate > 0.0 {
            sample_rate
        } else {
            crate::constants::DEFAULT_SAMPLE_RATE
        };
        let offset_q64 = crate::fast_math::f64_to_i128_q64_soft_free(self.smpte_offset_seconds);
        let pos_secs_q64 = crate::fast_math::samples_to_seconds_q64(self.position_samples, sr);
        let total_secs_q64 = offset_q64.saturating_add(pos_secs_q64).max(0) as u128;

        let whole_secs = (total_secs_q64 >> crate::fast_math::Q64_SHIFT) as u64;
        let frac_secs_q64 = total_secs_q64 & (u64::MAX as u128);

        let hours = (whole_secs / SECONDS_PER_HOUR).min(u64::from(u8::MAX)) as u8;
        let minutes = ((whole_secs % SECONDS_PER_HOUR) / SECONDS_PER_MINUTE) as u8;
        let seconds = (whole_secs % SECONDS_PER_MINUTE) as u8;

        let fps_q32 = crate::fast_math::f32_to_u64_q32_32_soft_free(self.smpte_frame_rate.max(0.0));
        let total_frames_q64 = (frac_secs_q64 >> crate::fast_math::Q32_SHIFT) * u128::from(fps_q32);
        let frames_u64 = (total_frames_q64 >> crate::fast_math::Q64_SHIFT) as u64;
        let frac_frame_q64 = total_frames_q64 & (u64::MAX as u128);
        let subframes =
            ((frac_frame_q64 * SUBFRAMES_PER_FRAME) >> crate::fast_math::Q64_SHIFT) as u8;

        SmpteTimecode {
            hours,
            minutes,
            seconds,
            frames: frames_u64.min(u64::from(u8::MAX)) as u8,
            subframes,
        }
    }
    /// Returns the time signature at a given beat position (`0` soft-float).
    #[must_use]
    pub fn get_time_signature(&self, beat_position: f64) -> (u16, u16) {
        if self.time_sig_map.is_empty() {
            return (4, 4);
        }

        match self.time_sig_map.binary_search_by(|(b, _, _)| {
            crate::fast_math::f64_partial_cmp_soft_free(*b, beat_position)
                .unwrap_or(core::cmp::Ordering::Equal)
        }) {
            Ok(idx) => (self.time_sig_map[idx].1, self.time_sig_map[idx].2),
            Err(idx) => {
                if idx == 0 {
                    (self.time_sig_map[0].1, self.time_sig_map[0].2)
                } else {
                    (self.time_sig_map[idx - 1].1, self.time_sig_map[idx - 1].2)
                }
            }
        }
    }
}
