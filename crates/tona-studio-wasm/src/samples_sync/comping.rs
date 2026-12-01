//! Timeline-accurate multi-take comping with start-beat sorting, overlap trimming,
//! zero-padded gap preservation, and abutting-only equal-power crossfades.

use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use core::cmp::Ordering;

use audio_engine::dsp::waveform_pyramid::comp_takes_with_equal_power_crossfade;

use super::CompTakeSegmentSpec;

/// Minimum segment duration in beats retained after overlap trimming.
const MIN_RESOLVED_SEGMENT_BEATS: f64 = 1e-6;

/// Maximum gap in beats treated as an abutting boundary eligible for crossfading.
const ABUTTING_GAP_EPSILON_BEATS: f64 = 1e-4;

#[derive(Debug, Clone)]
struct ResolvedCompSegment {
    take_idx: usize,
    start_beat: f64,
    end_beat: f64,
    source_offset_beats: f64,
}

/// Stereo PCM output and timeline span produced by [`render_timeline_comp_channels`].
#[derive(Debug)]
pub(super) struct RenderedTimelineComp {
    pub(super) left: Vec<f32>,
    pub(super) right: Vec<f32>,
    pub(super) start_beat: f64,
    pub(super) duration_beats: f64,
}

fn compare_f64_asc(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

fn resolve_sorted_non_overlapping_segments(
    segments: &[CompTakeSegmentSpec],
    take_index_by_path: &BTreeMap<String, usize>,
) -> Result<Vec<ResolvedCompSegment>, String> {
    let mut ordered: Vec<&CompTakeSegmentSpec> = segments.iter().collect();
    ordered.sort_by(|a, b| {
        compare_f64_asc(a.start_beat, b.start_beat)
            .then_with(|| compare_f64_asc(a.end_beat, b.end_beat))
    });

    let mut resolved: Vec<ResolvedCompSegment> = Vec::with_capacity(ordered.len());
    let mut cursor_beat: Option<f64> = None;

    for seg in ordered {
        let key = seg.take_path.trim();
        let Some(&take_idx) = take_index_by_path.get(key) else {
            return Err(format!("Internal error resolving take index for '{key}'"));
        };
        let raw_start = seg.start_beat.max(0.0);
        let raw_end = seg.end_beat.max(0.0);
        let mut eff_start = raw_start;
        let mut eff_offset = seg.source_offset_beats.max(0.0);

        if let Some(prev_end) = cursor_beat
            && eff_start < prev_end
        {
            let overlap_beats = prev_end - eff_start;
            eff_start = prev_end;
            eff_offset += overlap_beats;
        }

        if raw_end <= eff_start + MIN_RESOLVED_SEGMENT_BEATS {
            continue;
        }

        resolved.push(ResolvedCompSegment {
            take_idx,
            start_beat: eff_start,
            end_beat: raw_end,
            source_offset_beats: eff_offset,
        });
        cursor_beat = Some(raw_end);
    }

    if resolved.is_empty() {
        return Err(String::from("Comping produced zero non-empty segments"));
    }
    Ok(resolved)
}

fn flush_contiguous_run(
    left_refs: &[&[f32]],
    right_refs: &[&[f32]],
    run_frame_segments: &mut Vec<(usize, usize, usize)>,
    xfade_frames: usize,
    out_left: &mut Vec<f32>,
    out_right: &mut Vec<f32>,
) {
    if run_frame_segments.is_empty() {
        return;
    }
    let effective_xfade = if run_frame_segments.len() >= 2 {
        xfade_frames
    } else {
        0
    };
    let run_l =
        comp_takes_with_equal_power_crossfade(left_refs, run_frame_segments, effective_xfade);
    let run_r =
        comp_takes_with_equal_power_crossfade(right_refs, run_frame_segments, effective_xfade);
    let n = run_l.len().min(run_r.len());
    out_left.extend_from_slice(&run_l[..n]);
    out_right.extend_from_slice(&run_r[..n]);
    run_frame_segments.clear();
}

/// Renders sorted, overlap-trimmed comp segments with zero-padded silence across gaps and
/// equal-power crossfades strictly across abutting segment boundaries.
pub(super) fn render_timeline_comp_channels(
    left_takes: &[Vec<f32>],
    right_takes: &[Vec<f32>],
    segments: &[CompTakeSegmentSpec],
    take_index_by_path: &BTreeMap<String, usize>,
    frames_per_beat: f64,
    xfade_frames: usize,
) -> Result<RenderedTimelineComp, String> {
    let resolved = resolve_sorted_non_overlapping_segments(segments, take_index_by_path)?;
    let comp_start_beat = resolved.first().map_or(0.0, |s| s.start_beat);
    let comp_end_beat = resolved.last().map_or(comp_start_beat, |s| s.end_beat);
    let total_span_beats = (comp_end_beat - comp_start_beat).max(0.0);
    let expected_total_frames = ((total_span_beats * frames_per_beat).round() as usize).max(1);

    let left_refs: Vec<&[f32]> = left_takes.iter().map(Vec::as_slice).collect();
    let right_refs: Vec<&[f32]> = right_takes.iter().map(Vec::as_slice).collect();

    let mut out_left: Vec<f32> = Vec::with_capacity(expected_total_frames);
    let mut out_right: Vec<f32> = Vec::with_capacity(expected_total_frames);
    let mut run_segments: Vec<(usize, usize, usize)> = Vec::new();
    let mut prev_end_beat: Option<f64> = None;

    for seg in &resolved {
        let gap_beats = prev_end_beat.map_or(0.0, |pe| seg.start_beat - pe);
        if gap_beats > ABUTTING_GAP_EPSILON_BEATS {
            flush_contiguous_run(
                &left_refs,
                &right_refs,
                &mut run_segments,
                xfade_frames,
                &mut out_left,
                &mut out_right,
            );
            let target_start_frame =
                ((seg.start_beat - comp_start_beat) * frames_per_beat).round() as usize;
            if target_start_frame > out_left.len() {
                out_left.resize(target_start_frame, 0.0);
                out_right.resize(target_start_frame, 0.0);
            }
        }

        let target_end_frame =
            ((seg.end_beat - comp_start_beat) * frames_per_beat).round() as usize;
        let pending_run_frames: usize = run_segments
            .iter()
            .map(|&(_, s, e)| e.saturating_sub(s))
            .sum();
        let current_frame_cursor = out_left.len().saturating_add(pending_run_frames);
        let seg_frames = target_end_frame.saturating_sub(current_frame_cursor).max(1);
        let src_start_frame = (seg.source_offset_beats * frames_per_beat).round() as usize;
        run_segments.push((
            seg.take_idx,
            src_start_frame,
            src_start_frame.saturating_add(seg_frames),
        ));
        prev_end_beat = Some(seg.end_beat);
    }

    flush_contiguous_run(
        &left_refs,
        &right_refs,
        &mut run_segments,
        xfade_frames,
        &mut out_left,
        &mut out_right,
    );

    Ok(RenderedTimelineComp {
        left: out_left,
        right: out_right,
        start_beat: comp_start_beat,
        duration_beats: total_span_beats,
    })
}
