//! Sample-accurate recording timing, round-trip latency compensation, startup frame discard,
//! and intra-block punch/loop splitting (`Wave 4B`).
//!
//! Pure `no_std` integer/fixed math shared between `DiskWriterNode`,
//! `SamplingRecorderNode`, and live capture schedulers.

use smallvec::SmallVec;

use crate::graph::{RecordMode, Transport};

/// Seconds per minute for converting quarter-note beats to seconds.
const SECONDS_PER_MINUTE_F64: f64 = 60.0;

/// Fallback tempo (BPM) used when a transport carries a non-positive or non-finite BPM.
const FALLBACK_BPM_F64: f64 = 120.0;

/// Inline stack capacity of the cycle segment list returned by [`recording_segments_for_cycle`].
const INLINE_CYCLE_SEGMENT_CAPACITY: usize = 4;

/// Configuration governing hardware round-trip latency compensation, loop wrapping,
/// and punch-in/out windowing during audio recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecordingTimingConfig {
    /// Hardware playback/output latency in frames (output DAC + driver buffer).
    pub hw_output_latency_frames: u64,
    /// Hardware capture/input latency in frames (input ADC + driver buffer).
    pub hw_input_latency_frames: u64,
    /// Optional loop region `[loop_start, loop_end)` in timeline samples.
    pub loop_range_samples: Option<(u64, u64)>,
    /// Optional punch-in/out region `[punch_start, punch_end)` in timeline samples.
    pub punch_range_samples: Option<(u64, u64)>,
}

impl RecordingTimingConfig {
    /// Total hardware round-trip latency in frames (`hw_output_latency_frames + hw_input_latency_frames`).
    #[inline]
    #[must_use]
    pub const fn total_roundtrip_latency_frames(&self) -> u64 {
        self.hw_output_latency_frames
            .saturating_add(self.hw_input_latency_frames)
    }
}

/// One sample-accurate sub-segment of a capture block mapped onto the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordingCycleSegment {
    /// Compensated inclusive start sample on the timeline.
    pub timeline_start: u64,
    /// Compensated exclusive end sample on the timeline.
    pub timeline_end: u64,
    /// Starting frame offset inside the current capture block buffer.
    pub buffer_frame_offset: usize,
    /// `true` when `timeline_end` lands directly on `punch_end` or `loop_end`, sealing the take.
    pub sealed_take_boundary: bool,
}

impl RecordingCycleSegment {
    /// Number of audio frames covered by this segment.
    #[inline]
    #[must_use]
    pub const fn frame_len(&self) -> usize {
        self.timeline_end.saturating_sub(self.timeline_start) as usize
    }
}

/// Bounds a startup invalid-frame discard seed by the capture buffer capacity.
///
/// Hardware capture frame counters are monotonic since device open and do not rewind with
/// the DAW transport. After a stop/rewind, an unclamped seed can sit far ahead of the
/// transport and swallow subsequent takes; at most one capture buffer of stale frames can
/// remain pending. `capture_buffer_frames == 0` denotes unknown capacity and passes `raw_discard`
/// through unchanged.
#[inline]
#[must_use]
pub const fn clamp_record_discard_seed(raw_discard: u64, capture_buffer_frames: u64) -> u64 {
    if capture_buffer_frames > 0 {
        if raw_discard < capture_buffer_frames {
            raw_discard
        } else {
            capture_buffer_frames
        }
    } else {
        raw_discard
    }
}

/// Splits one timeline segment against remaining take-start invalid capture frames.
///
/// Returns `(skipped_frames, shifted_timeline_start, shifted_buffer_offset, kept_frames)`.
/// Advancing both `timeline_start` and `buffer_frame_offset` by `skipped_frames` preserves
/// exact sample alignment of all retained audio.
#[inline]
#[must_use]
pub const fn segment_discard_split(
    discard_remaining: u64,
    segment_start: u64,
    buffer_frame_offset: usize,
    segment_len: u64,
) -> (u64, u64, usize, u64) {
    let skip = if discard_remaining < segment_len {
        discard_remaining
    } else {
        segment_len
    };
    (
        skip,
        segment_start.saturating_add(skip),
        buffer_frame_offset.saturating_add(skip as usize),
        segment_len - skip,
    )
}

/// Wraps a raw linear timeline sample position back into `[loop_start, loop_end)` once it
/// reaches or passes `loop_end`. Positions strictly before `loop_start` (pre-roll) are preserved.
#[inline]
#[must_use]
const fn normalize_loop_position(pos: u64, loop_range: Option<(u64, u64)>) -> u64 {
    if let Some((loop_start, loop_end)) = loop_range
        && loop_end > loop_start
        && pos >= loop_end
    {
        let loop_len = loop_end - loop_start;
        loop_start + ((pos - loop_start) % loop_len)
    } else {
        pos
    }
}

/// Computes exact sample-accurate recording segments for one audio capture block.
///
/// 1. Applies hardware round-trip delay `delay = hw_output_latency_frames + hw_input_latency_frames`,
///    skipping pre-timeline frames (`skip = delay.saturating_sub(elapsed_frames).min(block_frames)`)
///    and shifting placement backward to `origin_sample + elapsed_frames + skip - delay`.
/// 2. Splits any block crossing `loop_end` into consecutive wrapped sub-segments.
/// 3. Intersects each sub-segment with `punch_range_samples` at exact intra-block offsets.
/// 4. Applies startup invalid-frame discard (`discard_remaining`), shifting both `timeline_start`
///    and `buffer_frame_offset` in lockstep, and flags `sealed_take_boundary = true` whenever
///    `timeline_end == punch_end || timeline_end == loop_end`.
#[must_use]
pub fn recording_segments_for_cycle(
    origin_sample: u64,
    elapsed_frames: u64,
    block_frames: usize,
    cfg: &RecordingTimingConfig,
    discard_remaining: &mut u64,
) -> SmallVec<[RecordingCycleSegment; INLINE_CYCLE_SEGMENT_CAPACITY]> {
    let mut output: SmallVec<[RecordingCycleSegment; INLINE_CYCLE_SEGMENT_CAPACITY]> =
        SmallVec::new();
    if block_frames == 0 {
        return output;
    }

    let total_delay = cfg.total_roundtrip_latency_frames();
    let block_frames_u64 = block_frames as u64;
    let latency_skip_u64 = total_delay
        .saturating_sub(elapsed_frames)
        .min(block_frames_u64);
    let latency_skip = latency_skip_u64 as usize;
    let remaining_after_latency = block_frames - latency_skip;
    if remaining_after_latency == 0 {
        return output;
    }

    let raw_pos = origin_sample.saturating_add(
        elapsed_frames
            .saturating_add(latency_skip_u64)
            .saturating_sub(total_delay),
    );

    let mut raw_segments: SmallVec<[(u64, u64, usize); INLINE_CYCLE_SEGMENT_CAPACITY]> =
        SmallVec::new();
    let mut cursor = normalize_loop_position(raw_pos, cfg.loop_range_samples);
    let mut remaining = remaining_after_latency;
    let mut buf_offset = latency_skip;

    while remaining > 0 {
        if let Some((loop_start, loop_end)) = cfg.loop_range_samples
            && loop_end > loop_start
            && cursor < loop_end
        {
            let step = (loop_end - cursor).min(remaining as u64) as usize;
            let seg_end = cursor + step as u64;
            raw_segments.push((cursor, seg_end, buf_offset));
            buf_offset += step;
            remaining -= step;
            cursor = if seg_end == loop_end {
                loop_start
            } else {
                seg_end
            };
        } else {
            let seg_end = cursor.saturating_add(remaining as u64);
            raw_segments.push((cursor, seg_end, buf_offset));
            break;
        }
    }

    for (seg_start, seg_end, seg_offset) in raw_segments {
        let (clipped_start, clipped_end, clipped_offset) =
            if let Some((punch_start, punch_end)) = cfg.punch_range_samples {
                if punch_end <= punch_start {
                    continue;
                }
                let start = seg_start.max(punch_start);
                let end = seg_end.min(punch_end);
                if end <= start {
                    continue;
                }
                let offset = seg_offset.saturating_add((start - seg_start) as usize);
                (start, end, offset)
            } else {
                (seg_start, seg_end, seg_offset)
            };

        let seg_len = clipped_end - clipped_start;
        let (discard_skip, final_start, final_offset, keep_len) =
            segment_discard_split(*discard_remaining, clipped_start, clipped_offset, seg_len);
        *discard_remaining = discard_remaining.saturating_sub(discard_skip);
        if keep_len == 0 {
            continue;
        }

        let hit_punch_end = cfg
            .punch_range_samples
            .is_some_and(|(ps, pe)| pe > ps && clipped_end == pe);
        let hit_loop_end = cfg
            .loop_range_samples
            .is_some_and(|(ls, le)| le > ls && clipped_end == le);

        output.push(RecordingCycleSegment {
            timeline_start: final_start,
            timeline_end: clipped_end,
            buffer_frame_offset: final_offset,
            sealed_take_boundary: hit_punch_end || hit_loop_end,
        });
    }

    output
}

/// Converts a timeline beat position to a rounded sample index at `(bpm, sample_rate)`.
#[inline]
#[must_use]
pub fn beats_to_samples_u64(beats: f64, bpm: f64, sample_rate: f64) -> u64 {
    if !beats.is_finite() || beats <= 0.0 || !sample_rate.is_finite() || sample_rate <= 0.0 {
        return 0;
    }
    let valid_bpm = if bpm.is_finite() && bpm > 0.0 {
        bpm
    } else {
        FALLBACK_BPM_F64
    };
    let seconds = beats * (SECONDS_PER_MINUTE_F64 / valid_bpm);
    libm::round(seconds * sample_rate).max(0.0) as u64
}

/// Resolves the timeline sample position at the start of the current audio block from `transport`.
///
/// Uses `transport.position_samples` directly whenever it is positive or `bar_beat <= 0.0`,
/// and derives sample position from `bar_beat` when a caller only populates `bar_beat`.
#[inline]
#[must_use]
pub fn resolve_block_start_sample(transport: &Transport, sample_rate: f64) -> u64 {
    let pos_samples = transport.position_samples.max(0) as u64;
    if pos_samples > 0 || transport.bar_beat <= 0.0 {
        pos_samples
    } else {
        beats_to_samples_u64(transport.bar_beat, f64::from(transport.bpm), sample_rate)
    }
}

/// Zero-allocation per-node recording timing state shared by real-time recorder nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecorderTimingState {
    /// Hardware playback/output latency in frames.
    pub hw_output_latency_frames: u64,
    /// Hardware capture/input latency in frames.
    pub hw_input_latency_frames: u64,
    /// Configured take-start invalid frame discard count (applied at the start of each session).
    pub configured_startup_discard_frames: u64,
    /// Remaining startup invalid capture frames to discard in the active recording session.
    pub startup_discard_remaining: u64,
    /// Timeline sample origin latched when the active recording session started.
    pub session_origin_sample: Option<u64>,
    /// Total capture frames elapsed since `session_origin_sample`.
    pub session_elapsed_frames: u64,
    /// Compensated timeline start sample of the current or most recent take.
    pub last_recorded_timeline_start: Option<u64>,
    /// Whether the current take has already emitted at least one audio frame.
    pub take_active: bool,
    /// Whether a full-frame `NaN` take separator is pending before the next emitted frame.
    pub loop_take_separator_pending: bool,
}

impl RecorderTimingState {
    /// Configures separate hardware output and input latency values in frames.
    pub const fn set_hw_latency_frames(&mut self, output_frames: u64, input_frames: u64) {
        self.hw_output_latency_frames = output_frames;
        self.hw_input_latency_frames = input_frames;
    }

    /// Configures combined hardware round-trip latency in samples.
    pub const fn set_hw_roundtrip_latency_samples(&mut self, total_samples: u64) {
        self.hw_output_latency_frames = total_samples;
        self.hw_input_latency_frames = 0;
    }

    /// Returns total hardware round-trip latency in samples (`hw_output + hw_input`).
    #[inline]
    #[must_use]
    pub const fn hw_roundtrip_latency_samples(&self) -> u64 {
        self.hw_output_latency_frames
            .saturating_add(self.hw_input_latency_frames)
    }

    /// Configures bounded take-start invalid capture frames to discard.
    pub const fn set_startup_discard_frames(
        &mut self,
        raw_discard: u64,
        capture_buffer_frames: u64,
    ) {
        let clamped = clamp_record_discard_seed(raw_discard, capture_buffer_frames);
        self.configured_startup_discard_frames = clamped;
        self.startup_discard_remaining = clamped;
    }

    /// Resets per-session timing accumulators when a recording session begins.
    pub const fn begin_session(&mut self) {
        self.session_origin_sample = None;
        self.session_elapsed_frames = 0;
        self.startup_discard_remaining = self.configured_startup_discard_frames;
        self.last_recorded_timeline_start = None;
        self.take_active = false;
        self.loop_take_separator_pending = false;
    }

    /// Resets transient session tracking when recording stops.
    pub const fn end_session(&mut self) {
        self.session_origin_sample = None;
        self.session_elapsed_frames = 0;
        self.take_active = false;
        self.loop_take_separator_pending = false;
    }

    /// Computes exact sample-accurate segments for the current audio block with zero heap
    /// allocations on the real-time audio thread.
    #[must_use]
    pub fn segments_for_block(
        &mut self,
        record_mode: RecordMode,
        frames: usize,
        transport: &Transport,
        sample_rate: f64,
    ) -> SmallVec<[RecordingCycleSegment; INLINE_CYCLE_SEGMENT_CAPACITY]> {
        if frames == 0 {
            return SmallVec::new();
        }

        let block_start_sample = resolve_block_start_sample(transport, sample_rate);
        let bpm = f64::from(transport.bpm);
        let total_delay = self.hw_roundtrip_latency_samples();
        let track_continuous_clock = total_delay > 0 || self.startup_discard_remaining > 0;

        let (origin_sample, elapsed_frames) = if track_continuous_clock {
            let origin = *self.session_origin_sample.get_or_insert(block_start_sample);
            let elapsed = self.session_elapsed_frames;
            self.session_elapsed_frames = self.session_elapsed_frames.saturating_add(frames as u64);
            (origin, elapsed)
        } else {
            (block_start_sample, 0)
        };

        let cfg = match record_mode {
            RecordMode::FreeRecord => RecordingTimingConfig {
                hw_output_latency_frames: self.hw_output_latency_frames,
                hw_input_latency_frames: self.hw_input_latency_frames,
                loop_range_samples: None,
                punch_range_samples: None,
            },
            RecordMode::PunchIn { start, end } => {
                let punch_start = beats_to_samples_u64(start, bpm, sample_rate);
                let punch_end = beats_to_samples_u64(end, bpm, sample_rate);
                RecordingTimingConfig {
                    hw_output_latency_frames: self.hw_output_latency_frames,
                    hw_input_latency_frames: self.hw_input_latency_frames,
                    loop_range_samples: None,
                    punch_range_samples: Some((punch_start, punch_end)),
                }
            }
            RecordMode::LoopRecord { start, end } => {
                let loop_start = beats_to_samples_u64(start, bpm, sample_rate);
                let loop_end = beats_to_samples_u64(end, bpm, sample_rate);
                if loop_end <= loop_start {
                    return SmallVec::new();
                }
                if !track_continuous_clock {
                    let block_end_sample = block_start_sample.saturating_add(frames as u64);
                    if block_start_sample >= loop_end || block_end_sample <= loop_start {
                        self.loop_take_separator_pending = true;
                        return SmallVec::new();
                    }
                }
                RecordingTimingConfig {
                    hw_output_latency_frames: self.hw_output_latency_frames,
                    hw_input_latency_frames: self.hw_input_latency_frames,
                    loop_range_samples: Some((loop_start, loop_end)),
                    punch_range_samples: Some((loop_start, loop_end)),
                }
            }
        };

        recording_segments_for_cycle(
            origin_sample,
            elapsed_frames,
            frames,
            &cfg,
            &mut self.startup_discard_remaining,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clamp_record_discard_seed_bounds_by_capacity() {
        assert_eq!(clamp_record_discard_seed(500, 256), 256);
        assert_eq!(clamp_record_discard_seed(100, 256), 100);
        assert_eq!(clamp_record_discard_seed(999, 0), 999);
    }

    #[test]
    fn test_roundtrip_latency_compensation_aligns_delayed_impulse_to_zero() {
        let cfg = RecordingTimingConfig {
            hw_output_latency_frames: 200,
            hw_input_latency_frames: 117,
            loop_range_samples: None,
            punch_range_samples: None,
        };
        let mut discard = 0_u64;

        let segs_block0 = recording_segments_for_cycle(0, 0, 256, &cfg, &mut discard);
        assert_eq!(segs_block0.len(), 0);

        let segs_block1 = recording_segments_for_cycle(0, 256, 256, &cfg, &mut discard);
        assert_eq!(segs_block1.len(), 1);
        assert_eq!(segs_block1[0].timeline_start, 0);
        assert_eq!(segs_block1[0].timeline_end, 195);
        assert_eq!(segs_block1[0].buffer_frame_offset, 61);
        assert!(!segs_block1[0].sealed_take_boundary);

        let segs_block2 = recording_segments_for_cycle(0, 512, 256, &cfg, &mut discard);
        assert_eq!(segs_block2.len(), 1);
        assert_eq!(segs_block2[0].timeline_start, 195);
        assert_eq!(segs_block2[0].timeline_end, 451);
        assert_eq!(segs_block2[0].buffer_frame_offset, 0);
    }

    #[test]
    fn test_startup_discard_shifts_timeline_and_buffer_offset_together() {
        let cfg = RecordingTimingConfig {
            hw_output_latency_frames: 200,
            hw_input_latency_frames: 117,
            loop_range_samples: None,
            punch_range_samples: None,
        };
        let mut discard = 20_u64;

        let segs0 = recording_segments_for_cycle(0, 0, 256, &cfg, &mut discard);
        assert_eq!(segs0.len(), 0);
        assert_eq!(discard, 20);

        let segs1 = recording_segments_for_cycle(0, 256, 256, &cfg, &mut discard);
        assert_eq!(discard, 0);
        assert_eq!(segs1.len(), 1);
        assert_eq!(segs1[0].timeline_start, 20);
        assert_eq!(segs1[0].timeline_end, 195);
        assert_eq!(segs1[0].buffer_frame_offset, 81);
    }

    #[test]
    fn test_intra_block_punch_and_loop_splitting() {
        let cfg = RecordingTimingConfig {
            hw_output_latency_frames: 0,
            hw_input_latency_frames: 0,
            loop_range_samples: Some((0, 140)),
            punch_range_samples: Some((37, 191)),
        };
        let mut discard = 0_u64;
        let segs = recording_segments_for_cycle(0, 0, 256, &cfg, &mut discard);
        assert_eq!(segs.len(), 2);

        assert_eq!(segs[0].timeline_start, 37);
        assert_eq!(segs[0].timeline_end, 140);
        assert_eq!(segs[0].buffer_frame_offset, 37);
        assert!(segs[0].sealed_take_boundary);

        assert_eq!(segs[1].timeline_start, 37);
        assert_eq!(segs[1].timeline_end, 116);
        assert_eq!(segs[1].buffer_frame_offset, 177);
        assert!(!segs[1].sealed_take_boundary);
    }
}
