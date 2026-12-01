//! Zero-allocation per-voice `SamplerNode` audio clip crossfade and piecewise `WarpMarker` staging (`M40.2`).

use alloc::borrow::Cow;

#[cfg(feature = "super-nodes")]
use audio_engine::modules::sampler::node::clip_engine::{InlineWarpMarker, MAX_VOICE_WARP_MARKERS};
use audio_engine::{commands::AudioCommand, graph::NodeId};

#[cfg(not(feature = "super-nodes"))]
const MAX_VOICE_WARP_MARKERS: usize = 16;

#[cfg(not(feature = "super-nodes"))]
#[derive(Debug, Clone, Copy)]
struct InlineWarpMarker {
    timeline_frame: f32,
    source_frame: f32,
}

use super::is_truthy_reverse_flag;
use crate::{
    runtime::AudioRuntime,
    types::{CompiledGraph, ScheduledEvent, constants::MODULE_SAMPLER},
};

const SECONDS_PER_MINUTE: f64 = 60.0;
const SEMITONES_PER_OCTAVE: f64 = 12.0;
const MIN_WARP_BPM: f64 = 20.0;
const MIN_WARP_SR: f32 = 8_000.0;
const UNITY_EPS: f64 = 1.0e-4;
const DEDUP_FRAME_EPS: f32 = 0.5;

/// Fixed-capacity stack-only sorted piecewise warp marker table (`0` heap allocations on RT thread).
#[derive(Debug, Clone, Copy)]
struct StackClipWarpMap {
    markers: [InlineWarpMarker; MAX_VOICE_WARP_MARKERS],
    len: usize,
}

impl StackClipWarpMap {
    #[inline]
    const fn new() -> Self {
        Self {
            markers: [InlineWarpMarker {
                timeline_frame: 0.0,
                source_frame: 0.0,
            }; MAX_VOICE_WARP_MARKERS],
            len: 0,
        }
    }

    #[inline]
    fn as_slice(&self) -> &[InlineWarpMarker] {
        &self.markers[..self.len]
    }

    fn push_sorted(&mut self, timeline_frame: f32, source_frame: f32) {
        if !timeline_frame.is_finite() || !source_frame.is_finite() {
            return;
        }
        let sf = source_frame.max(0.0);
        for existing in &mut self.markers[..self.len] {
            if (existing.timeline_frame - timeline_frame).abs() < DEDUP_FRAME_EPS {
                existing.source_frame = sf;
                return;
            }
        }
        if self.len >= MAX_VOICE_WARP_MARKERS {
            return;
        }
        let mut idx = self.len;
        while idx > 0 && self.markers[idx - 1].timeline_frame > timeline_frame {
            self.markers[idx] = self.markers[idx - 1];
            idx -= 1;
        }
        self.markers[idx] = InlineWarpMarker {
            timeline_frame,
            source_frame: sf,
        };
        self.len += 1;
    }
}

#[inline]
fn strip_ascii_suffix_ci<'a>(s: &'a str, suffix_lower: &[u8]) -> Option<&'a str> {
    let bytes = s.as_bytes();
    if bytes.len() < suffix_lower.len() {
        return None;
    }
    let split = bytes.len() - suffix_lower.len();
    if bytes[split..]
        .iter()
        .zip(suffix_lower)
        .all(|(b, low)| b.to_ascii_lowercase() == *low)
    {
        s.get(..split)
    } else {
        None
    }
}

#[inline]
const fn eq_ascii_ci(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Zero-allocation stack parser for `WarpMode` tags (`#off`, `#beats`, `#complex`, `#complex_pro`).
#[inline]
fn parse_warp_mode_no_alloc(raw: &str) -> crate::evaluator::audio_tracks::WarpMode {
    use crate::evaluator::audio_tracks::WarpMode;
    let s = raw.trim().trim_start_matches(['#', ':']);
    if eq_ascii_ci(s, "off") || eq_ascii_ci(s, "none") || eq_ascii_ci(s, "repitch") {
        WarpMode::Off
    } else if eq_ascii_ci(s, "complex_pro")
        || eq_ascii_ci(s, "complexpro")
        || eq_ascii_ci(s, "formant")
    {
        WarpMode::ComplexPro
    } else if eq_ascii_ci(s, "complex") || eq_ascii_ci(s, "tones") || eq_ascii_ci(s, "texture") {
        WarpMode::Complex
    } else {
        WarpMode::Beats
    }
}

/// Zero-allocation stack parser for pitch-shift strings (`"+5st"`, `"-12semitones"`, `"+1oct"`, `"+50cents"`).
#[inline]
fn parse_pitch_semitones_no_alloc(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (num_s, scale) = if let Some(p) = strip_ascii_suffix_ci(s, b"semitones")
        .or_else(|| strip_ascii_suffix_ci(s, b"semitone"))
        .or_else(|| strip_ascii_suffix_ci(s, b"semi"))
        .or_else(|| strip_ascii_suffix_ci(s, b"st"))
    {
        (p, 1.0)
    } else if let Some(p) = strip_ascii_suffix_ci(s, b"octaves")
        .or_else(|| strip_ascii_suffix_ci(s, b"octave"))
        .or_else(|| strip_ascii_suffix_ci(s, b"oct"))
    {
        (p, SEMITONES_PER_OCTAVE)
    } else if let Some(p) = strip_ascii_suffix_ci(s, b"cents")
        .or_else(|| strip_ascii_suffix_ci(s, b"cent"))
        .or_else(|| strip_ascii_suffix_ci(s, b"ct"))
    {
        (p, 0.01)
    } else {
        (s, 1.0)
    };
    match num_s.trim().parse::<f64>() {
        Ok(val) if val.is_finite() => Some(val * scale),
        Ok(_) => None,
        Err(err) => {
            tracing::trace!(error = %err, "Ignoring non-numeric clip pitch offset");
            None
        }
    }
}

/// Parses a single warp marker coordinate (`"0.5"`, `"1.25beats"`, `"250ms"`, `"1.5s"`) in beats
/// using pure stack byte matching (`0` `String`/`Vec` heap allocations).
#[inline]
fn parse_marker_coord_beats_no_alloc(raw: &str, source_bpm: f64) -> Option<f64> {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '"' | '\''));
    if trimmed.is_empty() {
        return None;
    }
    let safe_bpm = source_bpm.max(MIN_WARP_BPM);
    let (num_str, scale) = if let Some(p) = strip_ascii_suffix_ci(trimmed, b"ms") {
        (p, (safe_bpm / SECONDS_PER_MINUTE) * 0.001)
    } else if let Some(p) = strip_ascii_suffix_ci(trimmed, b"beats")
        .or_else(|| strip_ascii_suffix_ci(trimmed, b"beat"))
        .or_else(|| strip_ascii_suffix_ci(trimmed, b"b"))
    {
        (p, 1.0)
    } else if let Some(p) = strip_ascii_suffix_ci(trimmed, b"secs")
        .or_else(|| strip_ascii_suffix_ci(trimmed, b"sec"))
        .or_else(|| strip_ascii_suffix_ci(trimmed, b"s"))
    {
        (p, safe_bpm / SECONDS_PER_MINUTE)
    } else {
        (trimmed, 1.0)
    };
    match num_str.trim().parse::<f64>() {
        Ok(val) if val.is_finite() && val >= 0.0 => Some(val * scale),
        Ok(_) => None,
        Err(err) => {
            tracing::trace!(error = %err, "Ignoring non-numeric clip warp marker coordinate");
            None
        }
    }
}

/// Parses a `warp_markers:` specification directly into a fixed-capacity stack array of
/// `(timeline_frame, source_frame)` anchors with strictly zero heap allocations (`M40.2`).
fn parse_stack_clip_warp_map(
    raw: &str,
    source_bpm: f64,
    source_sr: f32,
    base_offset_beats: f64,
    timeline_frames_per_beat: f64,
) -> StackClipWarpMap {
    let mut map = StackClipWarpMap::new();
    let clean = raw
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']');
    if clean.is_empty() {
        return map;
    }
    let safe_bpm = source_bpm.max(MIN_WARP_BPM);
    let safe_sr = f64::from(source_sr.max(MIN_WARP_SR));
    let frames_per_src_beat = (SECONDS_PER_MINUTE * safe_sr) / safe_bpm;
    for token in clean.split([',', ';']) {
        let item = token.trim().trim_start_matches('(').trim_end_matches(')');
        if item.is_empty() {
            continue;
        }
        let Some((src_s, tgt_s)) = item.split_once("->").or_else(|| item.split_once(':')) else {
            continue;
        };
        let (Some(src_beat), Some(tgt_beat)) = (
            parse_marker_coord_beats_no_alloc(src_s, safe_bpm),
            parse_marker_coord_beats_no_alloc(tgt_s, safe_bpm),
        ) else {
            continue;
        };
        let tl_frame = ((tgt_beat - base_offset_beats) * timeline_frames_per_beat) as f32;
        let src_frame = libm::round(src_beat * frames_per_src_beat).max(0.0) as f32;
        map.push_sorted(tl_frame, src_frame);
    }
    map
}

impl AudioRuntime {
    /// Returns `true` when `ev` requires collision-free per-voice `SamplerNode` clip envelope or
    /// piecewise `warp_markers:` staging (`M40.2`).
    #[inline]
    #[must_use]
    pub fn event_uses_per_voice_clip_env(canonical_module: &str, ev: &ScheduledEvent) -> bool {
        canonical_module == MODULE_SAMPLER
            && !ev.params.contains_key("slice_index")
            && (ev
                .params
                .get("clip_env_active")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
                || ev.params.contains_key("warp_markers"))
    }

    /// Zero-allocation helper emitting per-channel clip gain, crossfade envelope, offset, pitch,
    /// warp mode, and piecewise `WarpMarker` parameters for a `SamplerNode` clip trigger (`M40.2`).
    ///
    /// Shared across `AudioRuntime` (offline & Web `AudioWorklet`) and `tona_studio_native` (`cpal`).
    /// `timing` carries `(song_bpm, engine_sample_rate_hz, seek_elapsed_beats)`.
    /// Returns `false` if a non-looped clip's seek offset lies past the end of the sample buffer.
    pub fn stage_sampler_clip_voice_params<F>(
        ev: &ScheduledEvent,
        channel: u8,
        graph: Option<&CompiledGraph>,
        timing: (f64, f32, f64),
        clip_sample_meta: Option<(f64, f32)>,
        mut set_p: F,
    ) -> bool
    where
        F: FnMut(&'static str, f32),
    {
        let (raw_bpm, raw_sr, seek_elapsed_beats) = timing;
        let song_bpm = raw_bpm.max(1.0);
        let engine_sr = raw_sr.max(1.0);
        let frames_per_beat = (SECONDS_PER_MINUTE / song_bpm) * f64::from(engine_sr);
        let dur_beats = ev
            .params
            .get(crate::types::constants::PARAM_DURATION_BEATS)
            .or_else(|| ev.params.get("duration"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0)
            .max(0.0);
        let base_offset = ev
            .params
            .get("offset")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0)
            .max(0.0);
        let clip_gain = ev
            .params
            .get("clip_gain_lin")
            .or_else(|| ev.params.get("gain"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0) as f32;
        let fi_beats = ev
            .params
            .get("clip_fade_in_beats")
            .or_else(|| ev.params.get("fade_in"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0)
            .max(0.0);
        let fo_beats = ev
            .params
            .get("clip_fade_out_beats")
            .or_else(|| ev.params.get("fade_out"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0)
            .max(0.0);
        let default_curve_id = u64::from(crate::evaluator::audio_clip_warp::CLIP_CURVE_EQUAL_POWER);
        let fi_curve = ev
            .params
            .get("clip_fade_in_curve_id")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(default_curve_id) as f32;
        let fo_curve = ev
            .params
            .get("clip_fade_out_curve_id")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(default_curve_id) as f32;
        let warp_mode = ev
            .params
            .get("warp")
            .and_then(serde_json::Value::as_str)
            .map_or(
                crate::evaluator::audio_tracks::WarpMode::Beats,
                parse_warp_mode_no_alloc,
            );
        let playback_rate = ev
            .params
            .get("playback_rate")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0);
        let pitch_st = ev
            .params
            .get("pitch")
            .and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(parse_pitch_semitones_no_alloc))
            })
            .unwrap_or(0.0);
        let node_reverse = graph
            .and_then(|g| g.nodes.get(&ev.target_id))
            .and_then(|n| n.params.get("reverse"))
            .is_some_and(is_truthy_reverse_flag);
        let reverse = ev
            .params
            .get("reverse")
            .map_or(node_reverse, is_truthy_reverse_flag);
        let is_looped = ev
            .params
            .get("loop")
            .and_then(serde_json::Value::as_f64)
            .is_some_and(|l| l > 0.0);

        let src_bpm = ev
            .params
            .get("bpm")
            .and_then(serde_json::Value::as_f64)
            .filter(|&b| b > 1.0)
            .unwrap_or(song_bpm);
        let src_sr = clip_sample_meta.map_or(engine_sr, |(_, sr)| sr);
        let stack_wm = ev
            .params
            .get("warp_markers")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|raw| {
                parse_stack_clip_warp_map(raw, src_bpm, src_sr, base_offset, frames_per_beat)
            });
        let has_pw = stack_wm.as_ref().is_some_and(|m| m.as_slice().len() >= 2);

        let needs_stretch = warp_mode != crate::evaluator::audio_tracks::WarpMode::Off
            && (has_pw || (playback_rate - 1.0).abs() > UNITY_EPS || pitch_st.abs() > UNITY_EPS);
        let stretch_code = if needs_stretch {
            f32::from(crate::evaluator::audio_clip_warp::encode_clip_stretch_mode_id(warp_mode))
        } else {
            0.0
        };

        let mut offset_norm: f32 = -1.0;
        if !has_pw
            && let Some((dur_secs, _)) = clip_sample_meta
            && dur_secs > 1.0e-6
        {
            let total_off_beats = base_offset + seek_elapsed_beats.max(0.0);
            if total_off_beats > 1.0e-6 {
                let eff_rate = if needs_stretch {
                    playback_rate
                } else {
                    playback_rate * libm::exp2(pitch_st / SEMITONES_PER_OCTAVE)
                };
                let off_secs = total_off_beats * (SECONDS_PER_MINUTE / song_bpm) * eff_rate;
                let mut norm = off_secs / dur_secs;
                if norm >= 1.0 - 1.0e-5 {
                    if is_looped {
                        norm %= 1.0;
                    } else {
                        return false;
                    }
                }
                offset_norm = norm.clamp(0.0, 1.0) as f32;
            } else {
                offset_norm = 0.0;
            }
        }

        let loop_code = if reverse {
            if is_looped { 3.0 } else { 2.0 }
        } else if is_looped {
            1.0
        } else {
            0.0
        };

        set_p("clip_ch", f32::from(channel));
        set_p("clip_gain", clip_gain);
        set_p(
            "clip_total_frames",
            libm::round(dur_beats * frames_per_beat) as f32,
        );
        set_p(
            "clip_elapsed_frames",
            libm::round(seek_elapsed_beats.max(0.0) * frames_per_beat) as f32,
        );
        set_p(
            "clip_fade_in_frames",
            libm::round(fi_beats * frames_per_beat) as f32,
        );
        set_p("clip_fade_in_curve", fi_curve);
        set_p(
            "clip_fade_out_frames",
            libm::round(fo_beats * frames_per_beat) as f32,
        );
        set_p("clip_fade_out_curve", fo_curve);
        set_p("clip_offset_norm", offset_norm);
        set_p("clip_speed", playback_rate as f32);
        set_p("clip_pitch_st", pitch_st as f32);
        set_p("clip_stretch_mode", stretch_code);
        set_p("clip_loop_mode", loop_code);
        if let Some(ref map) = stack_wm
            && has_pw
        {
            set_p("clip_wm_clear", 0.0);
            for marker in map.as_slice() {
                set_p("clip_wm_tl_frame", marker.timeline_frame);
                set_p("clip_wm_src_frame", marker.source_frame);
            }
        }
        true
    }

    /// Stages collision-free per-channel clip gain, equal-power/custom crossfade envelopes,
    /// loop/pitch/warp overrides, and stack-parsed piecewise `WarpMarker`s on `node_id` (`M40.2`).
    pub(super) fn stage_per_voice_sampler_clip(
        &self,
        node_id: NodeId,
        channel: u8,
        ev: &ScheduledEvent,
        seek_elapsed_beats: f64,
        clip_sample_meta: Option<(f64, f32)>,
    ) -> bool {
        let sender = self.context.command_sender();
        Self::stage_sampler_clip_voice_params(
            ev,
            channel,
            self.current_graph.as_ref(),
            (self.bpm, self.sample_rate, seek_elapsed_beats),
            clip_sample_meta,
            |name, val| {
                send_audio_command!(
                    sender,
                    AudioCommand::UpdateParam(node_id, Cow::Borrowed(name), val),
                    "process_block:StageClipEnv"
                );
            },
        )
    }
}
