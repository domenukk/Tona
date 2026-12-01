//! Per-clip piecewise `WarpMarker` parsing/hydration and dual-voice crossfade curve encoding (`M40.2`).

extern crate alloc;

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};

use super::RuntimeValue;

const SECONDS_PER_MINUTE: f64 = 60.0;
const MIN_BPM: f64 = 20.0;

/// Numeric fade curve codes matching `audio_engine::modules::sampler::node::clip_engine::ClipFadeCurve`.
pub const CLIP_CURVE_LINEAR: u8 = 0;
pub const CLIP_CURVE_EQUAL_POWER: u8 = 1;
pub const CLIP_CURVE_SMOOTH: u8 = 2;
pub const CLIP_CURVE_EXP: u8 = 3;
pub const CLIP_CURVE_LOG: u8 = 4;

/// A single per-clip warp anchor mapping `source_beat` in the audio file to `target_beat` in the clip.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClipWarpMarker {
    /// Beat offset within the source audio sample (`>= 0.0`).
    pub source_beat: f64,
    /// Clip-relative timeline beat offset where `source_beat` is pinned (`>= 0.0`).
    pub target_beat: f64,
}

fn parse_marker_coord_beats(raw: &str, source_bpm: f64) -> Option<f64> {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '"' | '\''));
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let safe_bpm = source_bpm.max(MIN_BPM);
    let (num_str, scale) = if let Some(p) = lower.strip_suffix("ms") {
        (p, (safe_bpm / SECONDS_PER_MINUTE) * 0.001)
    } else if let Some(p) = lower
        .strip_suffix("beats")
        .or_else(|| lower.strip_suffix("beat"))
        .or_else(|| lower.strip_suffix('b'))
    {
        (p, 1.0)
    } else if let Some(p) = lower
        .strip_suffix("secs")
        .or_else(|| lower.strip_suffix("sec"))
        .or_else(|| lower.strip_suffix('s'))
    {
        (p, safe_bpm / SECONDS_PER_MINUTE)
    } else {
        (lower.as_str(), 1.0)
    };
    match num_str.trim().parse::<f64>() {
        Ok(val) if val.is_finite() && val >= 0.0 => Some(val * scale),
        Ok(_) => None,
        Err(parse_err) => {
            tracing::debug!(
                coord = %raw,
                error = %parse_err,
                "Ignoring non-numeric audio clip warp marker coordinate"
            );
            None
        }
    }
}

/// Parses a `warp_markers:` specification string (`"0->0, 0.5->1.0, 2.0->2.0, 4.0->4.0"` or
/// `"0:0, 0.5:1.0, 2.0:2.0, 4.0:4.0"`) into sorted [`ClipWarpMarker`] pairs (`M40.2`).
#[must_use]
pub fn parse_clip_warp_markers(raw: &str, source_bpm: f64) -> Vec<ClipWarpMarker> {
    let clean = raw
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']');
    if clean.is_empty() {
        return Vec::new();
    }
    let mut markers = Vec::new();
    for token in clean.split([',', ';']) {
        let item = token.trim().trim_start_matches('(').trim_end_matches(')');
        if item.is_empty() {
            continue;
        }
        let Some((src_s, tgt_s)) = item.split_once("->").or_else(|| item.split_once(':')) else {
            continue;
        };
        let (Some(source_beat), Some(target_beat)) = (
            parse_marker_coord_beats(src_s, source_bpm),
            parse_marker_coord_beats(tgt_s, source_bpm),
        ) else {
            continue;
        };
        if let Some(existing) = markers
            .iter_mut()
            .find(|m: &&mut ClipWarpMarker| (m.target_beat - target_beat).abs() < 1.0e-6)
        {
            existing.source_beat = source_beat;
        } else {
            markers.push(ClipWarpMarker {
                source_beat,
                target_beat,
            });
        }
    }
    markers.sort_by(|a, b| a.target_beat.total_cmp(&b.target_beat));
    markers
}

/// Parses a `warp_markers:` [`RuntimeValue`] (either string shorthand or `[[src, tgt], ...]` array).
#[must_use]
pub fn parse_clip_warp_markers_value(val: &RuntimeValue, source_bpm: f64) -> Vec<ClipWarpMarker> {
    if let RuntimeValue::Array(items) = val {
        let mut out = Vec::with_capacity(items.len());
        for entry in items {
            match entry {
                RuntimeValue::Array(pair) if pair.len() >= 2 => {
                    let s = pair[0].as_f64();
                    let t = pair[1].as_f64();
                    if s.is_finite() && t.is_finite() && s >= 0.0 && t >= 0.0 {
                        out.push(ClipWarpMarker {
                            source_beat: s,
                            target_beat: t,
                        });
                    }
                }
                other => {
                    out.extend(parse_clip_warp_markers(&other.as_str(), source_bpm));
                }
            }
        }
        out.sort_by(|a, b| a.target_beat.total_cmp(&b.target_beat));
        out.dedup_by(|a, b| (a.target_beat - b.target_beat).abs() < 1.0e-6);
        return out;
    }
    parse_clip_warp_markers(&val.as_str(), source_bpm)
}

/// Formats sorted [`ClipWarpMarker`] pairs into canonical `"src->tgt, ..."` shorthand.
#[must_use]
pub fn format_clip_warp_markers(markers: &[ClipWarpMarker]) -> String {
    let mut out = String::new();
    for (idx, m) in markers.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&m.source_beat.to_string());
        out.push_str("->");
        out.push_str(&m.target_beat.to_string());
    }
    out
}

/// Encodes a `.tona` fade/crossfade curve tag into a `SamplerNode` `ClipFadeCurve` integer code.
#[must_use]
pub fn encode_clip_fade_curve_id(curve_tag: Option<&str>, default_equal_power: bool) -> u8 {
    let Some(raw) = curve_tag.map(str::trim).filter(|s| !s.is_empty()) else {
        return if default_equal_power {
            CLIP_CURVE_EQUAL_POWER
        } else {
            CLIP_CURVE_LINEAR
        };
    };
    match raw
        .trim_start_matches(['#', ':'])
        .to_ascii_lowercase()
        .as_str()
    {
        "lin" | "linear" => CLIP_CURVE_LINEAR,
        "equal_power" | "equalpower" | "xfade" | "crossfade" | "cos" | "sin" => {
            CLIP_CURVE_EQUAL_POWER
        }
        "smooth" | "ease" | "scurve" | "s_curve" | "cubic" => CLIP_CURVE_SMOOTH,
        "exp" | "exponential" => CLIP_CURVE_EXP,
        "log" | "logarithmic" => CLIP_CURVE_LOG,
        _ if default_equal_power => CLIP_CURVE_EQUAL_POWER,
        _ => CLIP_CURVE_LINEAR,
    }
}

/// Encodes a [`super::audio_tracks::WarpMode`] into `SamplerNode`'s `clip_stretch_mode` code.
#[must_use]
pub const fn encode_clip_stretch_mode_id(mode: super::audio_tracks::WarpMode) -> u8 {
    match mode {
        super::audio_tracks::WarpMode::Off => 0,
        super::audio_tracks::WarpMode::Beats => 1,
        super::audio_tracks::WarpMode::Complex => 2,
        super::audio_tracks::WarpMode::ComplexPro => 3,
    }
}

const EQUAL_POWER_FADE_SEGMENTS: usize = 16;

/// Proportionally clamps `fade_in` and `fade_out` against `dur_beats`.
#[must_use]
pub fn clamp_overlapping_fades(
    dur_beats: f64,
    fade_in: Option<f64>,
    fade_out: Option<f64>,
) -> (Option<f64>, Option<f64>) {
    let dur = dur_beats.max(0.0);
    let fi = fade_in.filter(|&v| v.is_finite() && v > 0.0);
    let fo = fade_out.filter(|&v| v.is_finite() && v > 0.0);
    match (fi, fo) {
        (Some(in_b), Some(out_b)) if in_b + out_b > dur && dur > 0.0 => {
            let scale = dur / (in_b + out_b);
            (Some(in_b * scale), Some(out_b * scale))
        }
        (Some(in_b), None) => (Some(in_b.min(dur)), None),
        (None, Some(out_b)) => (None, Some(out_b.min(dur))),
        other => other,
    }
}

/// Returns `true` when an audio clip fade curve should use an equal-power (`sin`/`cos`) ramp.
#[must_use]
pub fn is_equal_power_fade_curve(curve_tag: Option<&str>, is_touching_crossfade: bool) -> bool {
    match curve_tag.map(|s| s.trim().trim_start_matches('#').to_ascii_lowercase()) {
        Some(ref s)
            if matches!(
                s.as_str(),
                "equal_power" | "equalpower" | "xfade" | "crossfade"
            ) =>
        {
            true
        }
        None => is_touching_crossfade,
        Some(ref s) if matches!(s.as_str(), "smooth" | "ease" | "scurve" | "s_curve") => {
            is_touching_crossfade
        }
        Some(_) => false,
    }
}

/// Direction of an equal-power gain fade (`sin` fade-in vs `cos` fade-out).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqualPowerFadeDirection {
    /// Equal-power fade-in: $g(u) = \text{peak} \cdot \sin(\frac{\pi}{2} u)$.
    FadeIn,
    /// Equal-power fade-out: $g(u) = \text{peak} \cdot \cos(\frac{\pi}{2} u)$.
    FadeOut,
}

/// Schedules a 16-segment piecewise-linear approximation of an exact equal-power (`sin`/`cos`) fade.
pub fn schedule_equal_power_gain_fade(
    target_id: &str,
    peak_gain: f64,
    duration_beats: f64,
    start_beat: f64,
    direction: EqualPowerFadeDirection,
    events: &mut Vec<crate::types::ScheduledEvent>,
    loop_duration: &mut f64,
) {
    if duration_beats <= 1.0e-6 {
        return;
    }
    let seg_dur = duration_beats / (EQUAL_POWER_FADE_SEGMENTS as f64);
    for idx in 0..EQUAL_POWER_FADE_SEGMENTS {
        let u0 = (idx as f64) / (EQUAL_POWER_FADE_SEGMENTS as f64);
        let u1 = ((idx + 1) as f64) / (EQUAL_POWER_FADE_SEGMENTS as f64);
        let (w0, w1) = match direction {
            EqualPowerFadeDirection::FadeIn => (
                libm::sin(u0 * core::f64::consts::FRAC_PI_2),
                libm::sin(u1 * core::f64::consts::FRAC_PI_2),
            ),
            EqualPowerFadeDirection::FadeOut => (
                libm::cos(u0 * core::f64::consts::FRAC_PI_2),
                libm::cos(u1 * core::f64::consts::FRAC_PI_2),
            ),
        };
        super::events_scheduling::schedule_automation(
            target_id,
            "gain",
            super::events_scheduling::AutomationCurve {
                from: peak_gain * w0,
                to: peak_gain * w1,
                duration_beats: seg_dur,
                curve: crate::types::constants::CURVE_LINEAR,
            },
            start_beat + (idx as f64) * seg_dur,
            events,
            loop_duration,
        );
    }
}

/// Resolved per-voice envelope metadata for an `Audio()` clip row in `song { }` (`M40.2`).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AudioClipVoiceEnvelopeSpec {
    pub(crate) active: bool,
    pub(crate) fade_in_beats: f64,
    pub(crate) fade_in_curve_id: u8,
    pub(crate) fade_out_beats: f64,
    pub(crate) fade_out_curve_id: u8,
}

impl super::Evaluator {
    pub(crate) fn resolve_song_audio_clip_voice_env(
        clips: &[super::expressions::song_evaluation::TrackClip],
        clip_idx: usize,
        clip: &super::expressions::song_evaluation::TrackClip,
        dur_beats: f64,
    ) -> (bool, AudioClipVoiceEnvelopeSpec) {
        let prev_ov = clips
            .iter()
            .enumerate()
            .filter(|(j, o)| {
                *j != clip_idx
                    && o.is_active_audio_clip()
                    && o.start_beat < clip.start_beat - 1.0e-6
                    && o.end_beat > clip.start_beat + 1.0e-6
                    && o.end_beat < clip.end_beat + 1.0e-6
            })
            .map(|(_, o)| {
                let c = o
                    .crossfade_curve
                    .as_deref()
                    .or_else(|| o.fade_out.as_ref().and_then(|(_, tag)| tag.as_deref()));
                (o.end_beat - clip.start_beat, c)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let next_ov = clips
            .iter()
            .enumerate()
            .filter(|(j, o)| {
                *j != clip_idx
                    && o.is_active_audio_clip()
                    && o.start_beat > clip.start_beat + 1.0e-6
                    && o.start_beat < clip.end_beat - 1.0e-6
                    && o.end_beat > clip.end_beat - 1.0e-6
            })
            .map(|(_, o)| {
                let c = o
                    .crossfade_curve
                    .as_deref()
                    .or_else(|| o.fade_in.as_ref().and_then(|(_, tag)| tag.as_deref()));
                (clip.end_beat - o.start_beat, c)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let has_overlap = prev_ov.is_some() || next_ov.is_some();
        if !has_overlap {
            return (false, AudioClipVoiceEnvelopeSpec::default());
        }
        let raw_fi = prev_ov
            .map(|(d, _)| d)
            .or_else(|| clip.fade_in.as_ref().map(|(d, _)| *d));
        let raw_fo = next_ov
            .map(|(d, _)| d)
            .or_else(|| clip.fade_out.as_ref().map(|(d, _)| *d));
        let (fi_b, fo_b) = clamp_overlapping_fades(dur_beats, raw_fi, raw_fo);
        let fi_tag = clip
            .crossfade_curve
            .as_deref()
            .or_else(|| clip.fade_in.as_ref().and_then(|(_, c)| c.as_deref()))
            .or_else(|| prev_ov.and_then(|(_, c)| c));
        let fo_tag = clip
            .crossfade_curve
            .as_deref()
            .or_else(|| clip.fade_out.as_ref().and_then(|(_, c)| c.as_deref()))
            .or_else(|| next_ov.and_then(|(_, c)| c));
        (
            true,
            AudioClipVoiceEnvelopeSpec {
                active: true,
                fade_in_beats: fi_b.unwrap_or(0.0),
                fade_in_curve_id: encode_clip_fade_curve_id(fi_tag, prev_ov.is_some()),
                fade_out_beats: fo_b.unwrap_or(0.0),
                fade_out_curve_id: encode_clip_fade_curve_id(fo_tag, next_ov.is_some()),
            },
        )
    }

    pub(crate) fn schedule_audio_file_clip(
        &mut self,
        clip: &super::expressions::song_evaluation::TrackClip,
        file_path: &str,
        dur_beats: f64,
        gain_lin: f64,
        voice_env: AudioClipVoiceEnvelopeSpec,
    ) {
        use alloc::string::ToString as _;
        let resolved_sample = self.resolve_audio_clip_sample_path(file_path, None);
        let root_id =
            super::routing_graph::find_root_generator(&clip.track, &self.nodes, &self.connections);
        if let Some(node) = self.nodes.get_mut(&root_id) {
            node.params
                .entry("sample".to_string())
                .or_insert_with(|| serde_json::Value::String(resolved_sample.clone()));
        }
        let mut params = hashbrown::HashMap::from([
            (
                "sample".to_string(),
                serde_json::Value::String(resolved_sample),
            ),
            ("duration".to_string(), serde_json::Value::from(dur_beats)),
            (
                crate::types::constants::PARAM_DURATION_BEATS.to_string(),
                serde_json::Value::from(dur_beats),
            ),
            ("velocity".to_string(), serde_json::Value::from(1.0)),
        ]);
        if clip.fade_in.is_none() && clip.fade_out.is_none() && clip.gain_db.abs() > 1.0e-6 {
            params.insert("gain".to_string(), serde_json::Value::from(gain_lin));
        }
        if clip.from_offset > 0.0 {
            params.insert(
                "offset".to_string(),
                serde_json::Value::from(clip.from_offset),
            );
        }
        let warp_opt = clip.warp.as_deref().or_else(|| {
            self.nodes
                .get(&root_id)
                .or_else(|| self.nodes.get(&clip.track))
                .and_then(|n| n.params.get("warp"))
                .and_then(serde_json::Value::as_str)
        });
        if let Some(w) = warp_opt {
            params.insert("warp".to_string(), serde_json::Value::String(w.to_string()));
        }
        let eff_bpm = clip.bpm.or_else(|| {
            self.nodes
                .get(&root_id)
                .or_else(|| self.nodes.get(&clip.track))
                .and_then(|n| n.params.get("bpm").or_else(|| n.params.get("source_bpm")))
                .and_then(serde_json::Value::as_f64)
        });
        if let Some(b) = eff_bpm {
            params.insert("bpm".to_string(), serde_json::Value::from(b));
            let st = super::audio_tracks::calculate_time_stretch(
                self.bpm,
                b,
                dur_beats,
                warp_opt.unwrap_or("#beats"),
            );
            params.insert(
                "playback_rate".to_string(),
                serde_json::Value::from(st.playback_rate),
            );
            params.insert(
                "stretch_ratio".to_string(),
                serde_json::Value::from(st.stretch_ratio),
            );
        }
        if let Some(ref p) = clip.pitch {
            if let Some(semitones) = super::audio_tracks::parse_pitch_semitones(p) {
                params.insert("pitch".to_string(), serde_json::Value::from(semitones));
            } else {
                params.insert("pitch".to_string(), serde_json::Value::String(p.clone()));
            }
        }
        if clip.is_reversed {
            params.insert("reverse".to_string(), serde_json::Value::Bool(true));
        }
        if let Some(l) = clip.loop_dur {
            params.insert("loop".to_string(), serde_json::Value::from(l));
        }
        let wm_opt = clip.warp_markers.clone().or_else(|| {
            self.nodes
                .get(&root_id)
                .or_else(|| self.nodes.get(&clip.track))
                .and_then(|n| n.params.get("warp_markers"))
                .and_then(serde_json::Value::as_str)
                .map(ToString::to_string)
        });
        if let Some(wm) = wm_opt.filter(|s| !s.trim().is_empty()) {
            params.insert("warp_markers".to_string(), serde_json::Value::String(wm));
        }
        if voice_env.active {
            params.insert("clip_env_active".to_string(), serde_json::Value::Bool(true));
            params.insert(
                "clip_gain_lin".to_string(),
                serde_json::Value::from(gain_lin),
            );
            params.insert(
                "clip_fade_in_beats".to_string(),
                serde_json::Value::from(voice_env.fade_in_beats),
            );
            params.insert(
                "clip_fade_in_curve_id".to_string(),
                serde_json::Value::from(voice_env.fade_in_curve_id),
            );
            params.insert(
                "clip_fade_out_beats".to_string(),
                serde_json::Value::from(voice_env.fade_out_beats),
            );
            params.insert(
                "clip_fade_out_curve_id".to_string(),
                serde_json::Value::from(voice_env.fade_out_curve_id),
            );
        }
        self.events.push(crate::types::ScheduledEvent {
            time_in_beats: clip.start_beat,
            target_id: root_id,
            event_type: "note_on".to_string(),
            params,
            source_spans: Vec::new(),
        });
    }
}
