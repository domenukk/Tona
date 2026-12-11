//! Pure-AST Arrangement Clip, Automation Point, and Project Metadata Derivation (`Tracks AS.1 & AS.2`).

mod automation_points;
#[cfg(feature = "server")]
mod project_metadata;
pub mod waveform_pyramid;

use alloc::{format, string::String, vec, vec::Vec};

use self::automation_points::{
    extract_automation_points_from_indexed_events, resolve_track_base_automation_norm,
};
#[cfg(feature = "server")]
pub use self::project_metadata::derive_project_metadata_from_workspace;
pub use self::{
    automation_points::extract_automation_points_for_clip,
    waveform_pyramid::{
        CompactClipWaveformPyramid, SignedStereoPeakBucket, lookup_sample_buffer,
        parse_pitch_semitones,
    },
};
use crate::{
    ast::{SongBlock, SongClipContent, SongClipProp, SongClipPropEntry, SongRow, SongTrackRow},
    lens::{
        TonaDocumentLens, extract_document_lens,
        workspace::song_mutations::{
            LensMeterMap, audio_sample_basename,
            clip_resolution::{
                ResolvedSongClip, SongClipOrigin, SongTrackRef,
                resolve_song_track_clips_with_meter_and_audio,
            },
            color_tag_to_hex, extract_source_beats_per_bar,
        },
    },
    runtime::SampleBuffer,
    studio_preferences::{StudioArrangementClipState, StudioAutomationPoint},
    types::{CompiledGraph, Program, ScheduledEvent},
};

/// Resolves a UI track identifier (`"01_drums"`, `"track_1"`, `"lead"`, etc.) to its declared
/// `.tona` script instrument identifier using `lens`.
#[must_use]
pub fn resolve_script_track_ident(track_id: &str, lens: &TonaDocumentLens) -> String {
    let trimmed = track_id.trim();
    if !trimmed.starts_with(|c: char| c.is_ascii_digit())
        && lens.instruments.iter().any(|i| i.instrument_id == trimmed)
    {
        return String::from(trimmed);
    }
    let stripped = trimmed
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '_')
        .to_ascii_lowercase();
    let candidate = if stripped.is_empty() {
        format!("track_{trimmed}")
    } else {
        stripped
    };
    if lens
        .instruments
        .iter()
        .any(|i| i.instrument_id == candidate)
    {
        return candidate;
    }
    let alias_candidates: &[&str] = match candidate.as_str() {
        "drums" => &["drums", "kick", "drum", "kit"],
        "bass" => &["bass", "sub", "sub_bass", "acid_bass", "acid_lead", "reese"],
        "chords" => &[
            "chords",
            "pad",
            "keys",
            "tine_piano",
            "reed_piano",
            "dub_chord",
        ],
        "lead" => &["lead", "arp", "synth", "pluck", "drone_lead"],
        _ => &[],
    };
    for &alias in alias_candidates {
        if let Some(inst) = lens
            .instruments
            .iter()
            .find(|i| i.instrument_id.eq_ignore_ascii_case(alias))
        {
            return inst.instrument_id.clone();
        }
    }
    candidate
}

fn compute_waveform_peaks_from_events(
    events: &[&ScheduledEvent],
    start_beat: f64,
    span_beats: f64,
) -> Vec<f64> {
    let safe_span = span_beats.max(0.25);
    let first_idx = events.partition_point(|ev| ev.time_in_beats < start_beat);
    if first_idx >= events.len() || events[first_idx].time_in_beats >= start_beat + safe_span {
        return Vec::new();
    }
    let mut bins = vec![0.0_f64; 8];
    let mut min_midi = 127.0_f64;
    let mut max_midi = 0.0_f64;
    let mut bin_midis = [None::<f64>; 8];
    for ev in &events[first_idx..] {
        if ev.time_in_beats >= start_beat + safe_span {
            break;
        }
        let rel = ((ev.time_in_beats - start_beat) / safe_span).clamp(0.0, 0.999);
        let idx = (rel * 8.0) as usize;
        let vel = ev
            .params
            .get("velocity")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.85)
            .clamp(0.15, 1.0);
        if vel > bins[idx] {
            bins[idx] = vel;
        }
        if let Some(m) = ev
            .params
            .get("note")
            .or_else(|| ev.params.get("midi"))
            .and_then(serde_json::Value::as_f64)
        {
            min_midi = min_midi.min(m);
            max_midi = max_midi.max(m);
            bin_midis[idx] = Some(bin_midis[idx].map_or(m, |prev| prev.max(m)));
        }
    }
    if max_midi > min_midi {
        const PEAK_QUANT_SCALE: f64 = 10_000.0;
        let span = (max_midi - min_midi + 4.0).max(12.0);
        let base = (min_midi - 2.0).max(0.0);
        for (idx, maybe_m) in bin_midis.into_iter().enumerate() {
            if let Some(m) = maybe_m {
                let raw = ((m - base) / span).clamp(0.20, 0.90);
                bins[idx] = (raw * PEAK_QUANT_SCALE).round() / PEAK_QUANT_SCALE;
            }
        }
    }
    bins
}

const DEFAULT_SYNTH_CLIP_PALETTE: [&str; 6] = [
    "#38BDF8", "#A78BFA", "#34D399", "#FB7185", "#22D3EE", "#E879F9",
];
const FNV1A_OFFSET_BASIS: usize = 2_166_136_261;
const FNV1A_PRIME: usize = 16_777_619;

pub(super) fn track_color_and_kind(
    track_id: &str,
    ident: &str,
    lens: &TonaDocumentLens,
) -> (bool, &'static str) {
    let lower = format!(
        "{}_{}",
        track_id.to_ascii_lowercase(),
        ident.to_ascii_lowercase()
    );
    let is_drum_or_sampler = lower.contains("kick")
        || lower.contains("drum")
        || lower.contains("hat")
        || (lower.contains("clap")
            && !lower.contains("tonarack_clap")
            && !lower.contains("clap_plugin")
            && !lower.contains("clapplugin"))
        || lower.contains("snare")
        || lower.contains("ride")
        || lower.contains("perc")
        || lens.instruments.iter().any(|i| {
            i.instrument_id == ident
                && matches!(
                    i.module_type.as_str(),
                    "DrumMachine"
                        | "Drum"
                        | "Sampler"
                        | "Sample"
                        | "Audio"
                        | "AudioIn"
                        | "Looper"
                        | "FrozenSampler"
                )
        });
    let color_hex = if lower.contains("bass") || lower.contains("sub") || lower.contains("808") {
        "#22D3EE"
    } else if lower.contains("kick") || lower.contains("bd") {
        "#FB7185"
    } else if lower.contains("snare") || lower.contains("rim") || lower.contains("sd") {
        "#A78BFA"
    } else if lower.contains("hat")
        || lower.contains("cymbal")
        || lower.contains("ride")
        || lower.contains("hh")
    {
        "#34D399"
    } else if lower.contains("clap")
        && !lower.contains("tonarack_clap")
        && !lower.contains("clap_plugin")
        && !lower.contains("clapplugin")
        || lower.contains("perc")
        || lower.contains("shaker")
    {
        "#F472B6"
    } else if lower.contains("chord")
        || lower.contains("pad")
        || lower.contains("keys")
        || lower.contains("piano")
    {
        "#38BDF8"
    } else if lower.contains("lead") || lower.contains("arp") {
        "#FF8A5B"
    } else if is_drum_or_sampler {
        "#60A5FA"
    } else {
        let mut hash = FNV1A_OFFSET_BASIS;
        for b in ident.as_bytes() {
            hash ^= usize::from(b.to_ascii_lowercase());
            hash = hash.wrapping_mul(FNV1A_PRIME);
        }
        DEFAULT_SYNTH_CLIP_PALETTE[hash % DEFAULT_SYNTH_CLIP_PALETTE.len()]
    };
    (is_drum_or_sampler, color_hex)
}

fn format_drum_pattern_clip_label(ident: &str, d: &crate::lens::DrumPatternLens) -> String {
    if d.euclidean_hits.is_some() || d.method_name.eq_ignore_ascii_case("euclid") {
        if let (Some(h), Some(s)) = (d.euclidean_hits, d.euclidean_steps) {
            if let Some(rot) = d.euclidean_rotation.filter(|&r| r > 0) {
                format!("{ident} [x({h}, {s}, {rot})]")
            } else {
                format!("{ident} [x({h}, {s})]")
            }
        } else {
            format!("{ident} [x]")
        }
    } else if matches!(d.method_name.as_str(), "bare" | "step" | "play") {
        let step_token = |c: &crate::lens::DrumStepCell| match c.state {
            crate::lens::DrumStepState::Off => "_",
            crate::lens::DrumStepState::Hit => "x",
            crate::lens::DrumStepState::Accent => "X",
            crate::lens::DrumStepState::Ghost => "o",
            crate::lens::DrumStepState::Roll2 => "x*2",
            crate::lens::DrumStepState::Roll4 => "x*4",
        };
        if d.cells.len() >= 8
            && d.cells[..4]
                .iter()
                .all(|c| matches!(c.state, crate::lens::DrumStepState::Off))
        {
            let beat1: Vec<&'static str> = d.cells[..4].iter().map(step_token).collect();
            let beat2: Vec<&'static str> = d.cells[4..8].iter().map(step_token).collect();
            return format!("{ident} [{}  {}]", beat1.join(" "), beat2.join(" "));
        }
        let preview: Vec<&'static str> = d.cells.iter().take(4).map(step_token).collect();
        if preview.is_empty() {
            format!("{ident} · Pattern")
        } else {
            format!("{ident} [{}]", preview.join(" "))
        }
    } else {
        format!("{ident} · {}", d.method_name)
    }
}

fn derive_sampler_bracket_clip_label(
    ident: &str,
    section_name: Option<&str>,
    source: &str,
) -> Option<String> {
    let mut cur_sec = String::from("global");
    let target_sec = section_name.map(|s| s.trim_start_matches('#'));
    for line in source.lines() {
        let t = line.trim();
        if t.starts_with('#') && t.contains('{') {
            if let Some(sec_tok) = t.split_whitespace().next() {
                cur_sec = sec_tok.trim_start_matches('#').to_string();
            }
            continue;
        }
        if let Some(sec) = target_sec
            && !cur_sec.eq_ignore_ascii_case(sec)
        {
            continue;
        }
        if let Some(rest) = t.strip_prefix(ident)
            && (rest.starts_with(' ') || rest.starts_with('\t') || rest.starts_with('['))
            && let Some(lb) = rest.find('[')
            && let Some(rb) = rest[lb + 1..].find(']')
        {
            let inner = &rest[lb + 1..lb + 1 + rb];
            let preview: Vec<&str> = inner.split_whitespace().take(4).collect();
            if !preview.is_empty() {
                return Some(format!("{ident} [{}]", preview.join(" ")));
            }
        }
    }
    None
}

fn derive_sequence_label(ident: &str, source: &str, lens: &TonaDocumentLens) -> String {
    lens.melodic_sequences
        .iter()
        .find(|m| m.instrument_id == ident)
        .map(|m| {
            let preview: Vec<String> = m
                .steps
                .iter()
                .take(4)
                .map(|s| {
                    s.chord_symbol
                        .clone()
                        .or_else(|| s.pitches.first().map(|p| p.note_name.clone()))
                        .unwrap_or_else(|| String::from("_"))
                })
                .collect();
            format!("{ident} [{}]", preview.join(" "))
        })
        .or_else(|| {
            lens.drum_patterns
                .iter()
                .find(|d| d.instrument_id == ident)
                .map(|d| format_drum_pattern_clip_label(ident, d))
        })
        .or_else(|| derive_sampler_bracket_clip_label(ident, None, source))
        .unwrap_or_else(|| format!("{ident} · Pattern"))
}

fn derive_sequence_label_for_section(
    ident: &str,
    section_name: &str,
    source: &str,
    lens: &TonaDocumentLens,
) -> String {
    let norm_sec = section_name.trim_start_matches('#');
    lens.melodic_sequences
        .iter()
        .find(|m| {
            m.instrument_id == ident
                && m.section_name
                    .trim_start_matches('#')
                    .eq_ignore_ascii_case(norm_sec)
        })
        .map(|m| {
            let preview: Vec<String> = m
                .steps
                .iter()
                .take(4)
                .map(|s| {
                    s.chord_symbol
                        .clone()
                        .or_else(|| s.pitches.first().map(|p| p.note_name.clone()))
                        .unwrap_or_else(|| String::from("_"))
                })
                .collect();
            format!("{ident} [{}]", preview.join(" "))
        })
        .or_else(|| {
            lens.drum_patterns
                .iter()
                .find(|d| {
                    d.instrument_id == ident
                        && d.section_name
                            .trim_start_matches('#')
                            .eq_ignore_ascii_case(norm_sec)
                })
                .map(|d| format_drum_pattern_clip_label(ident, d))
        })
        .or_else(|| derive_sampler_bracket_clip_label(ident, Some(norm_sec), source))
        .unwrap_or_else(|| derive_sequence_label(ident, source, lens))
}

struct ClipExtractContext<'a> {
    track_id: &'a str,
    ident: &'a str,
    source: &'a str,
    lens: &'a TonaDocumentLens,
    compiled_graph: Option<&'a CompiledGraph>,
    track_events: &'a [&'a ScheduledEvent],
    track_auto_events: &'a [&'a ScheduledEvent],
    has_automate_calls: bool,
    base_automation_norm: f64,
    is_drum_or_sampler: bool,
    color_hex: &'a str,
    seq_label: &'a str,
    sec_label_index: Option<&'a hashbrown::HashMap<String, String>>,
}

#[derive(Default)]
struct AudioClipDerivedExtras {
    sample_path: Option<String>,
    sample_display_name: Option<String>,
    warp_mode: Option<String>,
    clip_bpm: Option<f64>,
    pitch_semitones: Option<f64>,
    is_reversed: bool,
    loop_enabled: Option<bool>,
    fade_in_curve: Option<String>,
    fade_out_curve: Option<String>,
    waveform_pyramid: Option<CompactClipWaveformPyramid>,
}

struct ArrangedClipSpec<'a> {
    clip_id: &'a str,
    label: &'a str,
    start_beat: f64,
    length_beats: f64,
    loop_length_beats: Option<f64>,
    slip_beats: f64,
    fades: (f64, f64),
    gain_db: f64,
    muted: bool,
    is_audio_file: bool,
    color_hex_override: Option<&'a str>,
    waveform_peaks_override: Option<Vec<f64>>,
    audio_extras: AudioClipDerivedExtras,
}

/// Wire contract of [`StudioArrangementClipState`] `start_bar` / `length_bars` /
/// `loop_length_bars`: quarter-note bars (`1 + beats / 4`), whatever the song meter. Every
/// consumer converts them back to beats with this factor.
const METADATA_BEATS_PER_BAR: f64 = 4.0;
/// Longest default loop region (in metadata bars) a pattern clip advertises when unspecified.
const MAX_LOOP_LENGTH_BARS: f64 = 4.0;
/// Compact overview bin count for real audio peaks emitted on `StudioArrangementClipState`.
const AUDIO_WAVEFORM_OVERVIEW_BINS: usize = 64;
/// Default curve tension of a derived clip's automation overlay.
const DEFAULT_CURVE_TENSION: f64 = 0.35;
/// Meter badge shown on derived clips.
const DEFAULT_POLYMETER_BADGE: &str = "4/4";
/// Fallback loop clip bounds (beats / metadata bars) for tracks without sections.
const FALLBACK_LOOP_BEATS: f64 = 8.0;
const MIN_FALLBACK_LOOP_BEATS: f64 = 4.0;
const MIN_FALLBACK_LOOP_BARS: f64 = 1.0;
const MAX_FALLBACK_LOOP_BARS: f64 = 16.0;

/// Derives clip curve tension from explicit automation point tension or fade curve tags.
fn derive_clip_curve_tension(
    automation_points: &[StudioAutomationPoint],
    fade_in_curve: Option<&str>,
    fade_out_curve: Option<&str>,
) -> f64 {
    if let Some(t) = automation_points
        .iter()
        .find_map(|p| (p.tension.abs() > 1e-4).then_some(p.tension))
    {
        return t.clamp(-1.0, 1.0);
    }
    if let Some(raw_curve) = fade_in_curve.or(fade_out_curve) {
        let clean = raw_curve.trim().trim_start_matches('#');
        if clean.eq_ignore_ascii_case("lin") || clean.eq_ignore_ascii_case("linear") {
            return 0.0;
        }
        if clean.eq_ignore_ascii_case("exp") || clean.eq_ignore_ascii_case("exponential") {
            return 0.65;
        }
        if clean.eq_ignore_ascii_case("log") || clean.eq_ignore_ascii_case("logarithmic") {
            return -0.65;
        }
    }
    DEFAULT_CURVE_TENSION
}

fn push_arranged_clip(
    clips: &mut Vec<StudioArrangementClipState>,
    ctx: &ClipExtractContext<'_>,
    spec: ArrangedClipSpec<'_>,
) {
    let length_bars = spec.length_beats / METADATA_BEATS_PER_BAR;
    let loop_length_bars = spec.loop_length_beats.map_or_else(
        || {
            if spec.is_audio_file {
                length_bars
            } else {
                length_bars.min(MAX_LOOP_LENGTH_BARS)
            }
        },
        |lb| lb / METADATA_BEATS_PER_BAR,
    );
    let waveform_peaks = spec.waveform_peaks_override.unwrap_or_else(|| {
        if spec.is_audio_file {
            Vec::new()
        } else {
            compute_waveform_peaks_from_events(ctx.track_events, spec.start_beat, spec.length_beats)
        }
    });
    let automation_points = extract_automation_points_from_indexed_events(
        ctx.source,
        ctx.has_automate_calls,
        ctx.ident,
        spec.clip_id,
        ctx.track_auto_events,
        ctx.base_automation_norm,
        (spec.start_beat, spec.length_beats),
    );
    let curve_tension = derive_clip_curve_tension(
        &automation_points,
        spec.audio_extras.fade_in_curve.as_deref(),
        spec.audio_extras.fade_out_curve.as_deref(),
    );
    clips.push(StudioArrangementClipState {
        clip_id: String::from(spec.clip_id),
        track_id: String::from(ctx.track_id),
        label: String::from(spec.label),
        start_bar: 1.0 + spec.start_beat / METADATA_BEATS_PER_BAR,
        length_bars,
        slip_offset_beats: spec.slip_beats,
        loop_length_bars,
        is_midi: !ctx.is_drum_or_sampler && !spec.is_audio_file,
        color_hex: String::from(spec.color_hex_override.unwrap_or(ctx.color_hex)),
        polymeter_badge: String::from(DEFAULT_POLYMETER_BADGE),
        muted: spec.muted,
        gain_db: spec.gain_db,
        curve_tension,
        fade_in_beats: spec.fades.0,
        fade_out_beats: spec.fades.1,
        automation_points,
        waveform_peaks,
        sample_path: spec.audio_extras.sample_path,
        sample_display_name: spec.audio_extras.sample_display_name,
        warp_mode: spec.audio_extras.warp_mode,
        clip_bpm: spec.audio_extras.clip_bpm,
        pitch_semitones: spec.audio_extras.pitch_semitones,
        is_reversed: spec.audio_extras.is_reversed,
        loop_enabled: spec.audio_extras.loop_enabled,
        fade_in_curve: spec.audio_extras.fade_in_curve,
        fade_out_curve: spec.audio_extras.fade_out_curve,
        waveform_pyramid: spec.audio_extras.waveform_pyramid,
    });
}

#[must_use]
pub(super) fn song_block_has_timeline_placements(sb: &SongBlock) -> bool {
    sb.rows.iter().any(|row| {
        matches!(
            row,
            SongRow::Section(_) | SongRow::Track(_) | SongRow::Rest(_)
        )
    })
}

#[must_use]
pub(super) fn is_track_honestly_active_in_section(
    lens: &TonaDocumentLens,
    source: &str,
    slug: &str,
    track: SongTrackRef<'_>,
) -> bool {
    let is_bus_node = lens.instruments.iter().any(|inst| {
        track.matches(&inst.instrument_id) && crate::lens::is_bus_module_type(&inst.module_type)
    });
    if is_bus_node {
        return false;
    }
    let is_global_sec = |sec_name: &str| {
        let trimmed = sec_name.trim_start_matches('#').trim();
        trimmed.is_empty() || trimmed.eq_ignore_ascii_case("global")
    };
    let has_global_bed = || {
        lens.melodic_sequences
            .iter()
            .any(|m| track.matches(&m.instrument_id) && is_global_sec(&m.section_name))
            || lens
                .drum_patterns
                .iter()
                .any(|d| track.matches(&d.instrument_id) && is_global_sec(&d.section_name))
            || derive_sampler_bracket_clip_label(track.ident, Some("global"), source).is_some()
    };
    let clean_slug = slug.trim_start_matches(['#', ':']);
    let Some(sec) = lens.sections.iter().find(|s| {
        s.name
            .trim_start_matches('#')
            .eq_ignore_ascii_case(clean_slug)
    }) else {
        return has_global_bed();
    };
    if sec.active_instruments.iter().any(|i| track.matches(i)) {
        return true;
    }
    sec.active_instruments.is_empty() && has_global_bed()
}

fn extract_clips_from_sections_fallback(
    ctx: &ClipExtractContext<'_>,
) -> Vec<StudioArrangementClipState> {
    let mut clips = Vec::new();
    let track_ref = SongTrackRef {
        track_id: ctx.track_id,
        ident: ctx.ident,
    };
    if !ctx.lens.sections.is_empty() {
        for sec in &ctx.lens.sections {
            if !is_track_honestly_active_in_section(ctx.lens, ctx.source, &sec.name, track_ref) {
                continue;
            }
            let sec_slug = sec.name.to_ascii_lowercase();
            let clip_id = format!("{}_{sec_slug}", ctx.track_id);
            let sec_seq_label =
                derive_sequence_label_for_section(ctx.ident, &sec.name, ctx.source, ctx.lens);
            push_arranged_clip(
                &mut clips,
                ctx,
                ArrangedClipSpec {
                    clip_id: &clip_id,
                    label: &format!("#{} · {sec_seq_label}", sec.name),
                    start_beat: sec.start_beat.max(0.0),
                    length_beats: sec.duration_beats,
                    loop_length_beats: None,
                    slip_beats: 0.0,
                    fades: (0.0, 0.0),
                    gain_db: 0.0,
                    muted: false,
                    is_audio_file: false,
                    color_hex_override: None,
                    waveform_peaks_override: None,
                    audio_extras: AudioClipDerivedExtras::default(),
                },
            );
        }
    } else if !ctx.track_events.is_empty()
        || ctx
            .lens
            .melodic_sequences
            .iter()
            .any(|m| m.instrument_id == ctx.ident)
        || ctx
            .lens
            .drum_patterns
            .iter()
            .any(|d| d.instrument_id == ctx.ident)
    {
        let total_beats = ctx.compiled_graph.map_or(FALLBACK_LOOP_BEATS, |g| {
            g.loop_length_beats.max(MIN_FALLBACK_LOOP_BEATS)
        });
        let length_bars = (total_beats / METADATA_BEATS_PER_BAR)
            .clamp(MIN_FALLBACK_LOOP_BARS, MAX_FALLBACK_LOOP_BARS);
        let clip_id = format!("{}_loop", ctx.track_id);
        push_arranged_clip(
            &mut clips,
            ctx,
            ArrangedClipSpec {
                clip_id: &clip_id,
                label: ctx.seq_label,
                start_beat: 0.0,
                length_beats: length_bars * METADATA_BEATS_PER_BAR,
                loop_length_beats: None,
                slip_beats: 0.0,
                fades: (0.0, 0.0),
                gain_db: 0.0,
                muted: false,
                is_audio_file: false,
                color_hex_override: None,
                waveform_peaks_override: None,
                audio_extras: AudioClipDerivedExtras::default(),
            },
        );
    }
    clips
}

fn section_clip_label(ctx: &ClipExtractContext<'_>, section: &str) -> String {
    if let Some(map) = ctx.sec_label_index {
        let norm_low = section.trim_start_matches('#').to_ascii_lowercase();
        if let Some(pre) = map.get(&norm_low) {
            return format!("#{section} · {pre}");
        }
    }
    let seq_label = derive_sequence_label_for_section(ctx.ident, section, ctx.source, ctx.lens);
    format!("#{section} · {seq_label}")
}

fn push_resolved_clip<'a, F>(
    clips: &mut Vec<StudioArrangementClipState>,
    ctx: &ClipExtractContext<'_>,
    sb: &SongBlock,
    resolved: &ResolvedSongClip,
    meter_map: &LensMeterMap,
    sample_lookup: &mut F,
) where
    F: FnMut(&str) -> Option<&'a SampleBuffer>,
{
    let row = match resolved.origin {
        SongClipOrigin::TrackRow { row_idx } => match sb.rows.get(row_idx) {
            Some(SongRow::Track(trk)) => Some(trk),
            _ => None,
        },
        SongClipOrigin::SectionRow { .. } | SongClipOrigin::RestRow => None,
    };
    let sec_row = match resolved.origin {
        SongClipOrigin::SectionRow { row_idx, .. } => match sb.rows.get(row_idx) {
            Some(SongRow::Section(s)) => Some(s),
            _ => None,
        },
        _ => None,
    };
    let audio_path = row.and_then(|trk| match &trk.content {
        SongClipContent::AudioFile(path) => Some(path.as_str()),
        _ => None,
    });
    let custom_user_name = row.and_then(|trk| {
        trk.name()
            .filter(|n| *n != resolved.default_derived_id.as_str())
    });
    let label = if let Some(user_lbl) = custom_user_name {
        String::from(user_lbl)
    } else {
        match (&resolved.origin, row) {
            (SongClipOrigin::SectionRow { section, .. }, _) => section_clip_label(ctx, section),
            (_, Some(trk)) => match &trk.content {
                SongClipContent::SectionRef(s) => {
                    section_clip_label(ctx, &s.trim_start_matches('#').to_ascii_lowercase())
                }
                SongClipContent::AudioFile(path) => trk
                    .name()
                    .map_or_else(|| String::from(audio_sample_basename(path)), String::from),
                SongClipContent::PatternOrFn(pat) => format!("{} · {pat}", ctx.ident),
                SongClipContent::SceneTag(sc) => {
                    format!("{} · #{}", ctx.ident, sc.trim_start_matches('#'))
                }
                SongClipContent::Rest => format!("{} · {}", ctx.ident, ctx.seq_label),
            },
            _ => format!("{} · {}", ctx.ident, ctx.seq_label),
        }
    };
    let beats_at_start =
        |d: &crate::ast::SongDuration| meter_map.duration_at_beat(d, resolved.start_beat);
    let waveform_pyramid = audio_path.and_then(|path| {
        lookup_sample_buffer(path, &mut *sample_lookup)
            .map(CompactClipWaveformPyramid::from_sample_buffer)
    });
    let waveform_peaks_override = waveform_pyramid
        .as_ref()
        .map(|pyr| pyr.magnitude_overview(AUDIO_WAVEFORM_OVERVIEW_BINS));
    let color_hex_override = row
        .and_then(SongTrackRow::color)
        .or_else(|| sec_row.and_then(crate::ast::SongSectionRow::color))
        .and_then(color_tag_to_hex);
    let audio_extras = AudioClipDerivedExtras {
        sample_path: audio_path.map(String::from),
        sample_display_name: audio_path.map(|p| String::from(audio_sample_basename(p))),
        warp_mode: row.and_then(|trk| {
            trk.props.iter().find_map(|p| match &p.prop {
                SongClipProp::Warp(w) => Some(w.clone()),
                _ => None,
            })
        }),
        clip_bpm: row.and_then(|trk| {
            trk.props.iter().find_map(|p| match &p.prop {
                SongClipProp::Bpm(b) => Some(*b),
                _ => None,
            })
        }),
        pitch_semitones: row.and_then(|trk| {
            trk.props.iter().find_map(|p| match &p.prop {
                SongClipProp::Pitch(pi) => parse_pitch_semitones(pi),
                _ => None,
            })
        }),
        is_reversed: row.is_some_and(|trk| {
            trk.props
                .iter()
                .any(|p| matches!(p.prop, SongClipProp::Reverse))
        }),
        loop_enabled: Some(if audio_path.is_some() {
            row.is_some_and(|trk| trk.loop_dur().is_some())
        } else {
            true
        }),
        fade_in_curve: row
            .and_then(|trk| trk.fade_in().and_then(|(_, c)| c.map(String::from)))
            .or_else(|| sec_row.and_then(|s| s.fade_in().and_then(|(_, c)| c.map(String::from)))),
        fade_out_curve: row
            .and_then(|trk| trk.fade_out().and_then(|(_, c)| c.map(String::from)))
            .or_else(|| sec_row.and_then(|s| s.fade_out().and_then(|(_, c)| c.map(String::from)))),
        waveform_pyramid,
    };
    let fades = row.map_or_else(
        || {
            sec_row.map_or((0.0, 0.0), |s| {
                (
                    s.fade_in().map_or(0.0, |(d, _)| beats_at_start(d)),
                    s.fade_out().map_or(0.0, |(d, _)| beats_at_start(d)),
                )
            })
        },
        |trk| {
            (
                trk.fade_in().map_or(0.0, |(d, _)| beats_at_start(d)),
                trk.fade_out().map_or(0.0, |(d, _)| beats_at_start(d)),
            )
        },
    );
    let loop_length_beats = row
        .and_then(|trk| trk.loop_dur().map(beats_at_start))
        .or_else(|| sec_row.and_then(|s| s.loop_dur().map(beats_at_start)));
    let gain_db = row
        .and_then(SongTrackRow::gain_db)
        .or_else(|| sec_row.and_then(crate::ast::SongSectionRow::gain_db))
        .unwrap_or(0.0);
    let muted = row.map_or_else(
        || sec_row.is_some_and(crate::ast::SongSectionRow::is_muted),
        SongTrackRow::is_muted,
    );
    push_arranged_clip(
        clips,
        ctx,
        ArrangedClipSpec {
            clip_id: &resolved.clip_id,
            label: &label,
            start_beat: resolved.start_beat,
            length_beats: resolved.length_beats(),
            loop_length_beats,
            slip_beats: resolved.from_beats,
            fades,
            gain_db,
            muted,
            is_audio_file: audio_path.is_some(),
            color_hex_override: color_hex_override.as_deref(),
            waveform_peaks_override,
            audio_extras,
        },
    );
}

/// Derives the clips `song { }` gives the track using a prebuilt [`LensMeterMap`].
fn extract_clips_from_song_block_with_meter<'a, F>(
    sb: &SongBlock,
    meter_map: &LensMeterMap,
    ctx: &ClipExtractContext<'_>,
    sample_lookup: &mut F,
) -> Vec<StudioArrangementClipState>
where
    F: FnMut(&str) -> Option<&'a SampleBuffer>,
{
    if !song_block_has_timeline_placements(sb) {
        return extract_clips_from_sections_fallback(ctx);
    }
    let track = SongTrackRef {
        track_id: ctx.track_id,
        ident: ctx.ident,
    };
    let song_bpm = ctx.lens.bpm.clamp(20.0, 300.0);
    let resolved_list = resolve_song_track_clips_with_meter_and_audio(
        &sb.rows,
        track,
        ctx.lens,
        meter_map,
        |path, from_beats, _row_bpb| {
            let buf = lookup_sample_buffer(path, &mut *sample_lookup)?;
            let sr = f64::from(buf.sample_rate.max(1.0));
            let frames = buf.data.len() / buf.channels.max(1);
            let secs = (frames as f64) / sr;
            let raw_beats = secs * (song_bpm / 60.0) - from_beats;
            (raw_beats > 0.0625).then_some(raw_beats)
        },
    );
    let mut clips = Vec::with_capacity(resolved_list.len());
    for resolved in resolved_list {
        if let SongClipOrigin::SectionRow { ref section, .. } = resolved.origin
            && !is_track_honestly_active_in_section(ctx.lens, ctx.source, section, track)
        {
            continue;
        }
        push_resolved_clip(&mut clips, ctx, sb, &resolved, meter_map, sample_lookup);
    }
    clips
}

/// Derives `StudioArrangementClipState` vectors for all `track_names` in a single shared pass
/// over `compiled_graph.events` and a single [`LensMeterMap`] construction (`M40.8`).
#[must_use]
pub fn extract_all_tracks_clips_from_source_with_samples<'a, F>(
    track_names: &[String],
    source: &str,
    lens: &TonaDocumentLens,
    compiled_graph: Option<&CompiledGraph>,
    maybe_song_block: Option<&SongBlock>,
    mut sample_lookup: F,
) -> Vec<(String, Vec<StudioArrangementClipState>)>
where
    F: FnMut(&str) -> Option<&'a SampleBuffer>,
{
    let mut events_by_target: hashbrown::HashMap<&str, Vec<&ScheduledEvent>> =
        hashbrown::HashMap::new();
    let mut auto_events_by_target: hashbrown::HashMap<&str, Vec<&ScheduledEvent>> =
        hashbrown::HashMap::new();
    if let Some(g) = compiled_graph {
        for ev in &g.events {
            if ev.event_type == "note_on" {
                events_by_target
                    .entry(ev.target_id.as_str())
                    .or_default()
                    .push(ev);
            } else if ev.event_type != "note_off" {
                auto_events_by_target
                    .entry(ev.target_id.as_str())
                    .or_default()
                    .push(ev);
            }
        }
        for evts in events_by_target.values_mut() {
            evts.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
        }
    }
    let has_automate_calls = source.contains(".automate(");
    let mut seq_labels_by_ident: hashbrown::HashMap<&str, hashbrown::HashMap<String, String>> =
        hashbrown::HashMap::new();
    let mut default_seq_by_ident: hashbrown::HashMap<&str, String> = hashbrown::HashMap::new();
    for m in &lens.melodic_sequences {
        let preview: Vec<String> = m
            .steps
            .iter()
            .take(4)
            .map(|s| {
                s.chord_symbol
                    .clone()
                    .or_else(|| s.pitches.first().map(|p| p.note_name.clone()))
                    .unwrap_or_else(|| String::from("_"))
            })
            .collect();
        let lbl = format!("{} [{}]", m.instrument_id, preview.join(" "));
        default_seq_by_ident
            .entry(m.instrument_id.as_str())
            .or_insert_with(|| lbl.clone());
        seq_labels_by_ident
            .entry(m.instrument_id.as_str())
            .or_default()
            .entry(m.section_name.trim_start_matches('#').to_ascii_lowercase())
            .or_insert(lbl);
    }
    for d in &lens.drum_patterns {
        let lbl = format_drum_pattern_clip_label(&d.instrument_id, d);
        default_seq_by_ident
            .entry(d.instrument_id.as_str())
            .or_insert_with(|| lbl.clone());
        seq_labels_by_ident
            .entry(d.instrument_id.as_str())
            .or_default()
            .entry(d.section_name.trim_start_matches('#').to_ascii_lowercase())
            .or_insert(lbl);
    }
    let shared_meter = maybe_song_block.map(|sb| {
        let default_bpb = extract_source_beats_per_bar(source);
        LensMeterMap::from_rows(&sb.rows, default_bpb)
    });
    let mut out = Vec::with_capacity(track_names.len());
    for track_id in track_names {
        let ident = resolve_script_track_ident(track_id, lens);
        let (is_drum_or_sampler, color_hex) = track_color_and_kind(track_id, &ident, lens);
        let seq_label = default_seq_by_ident
            .get(ident.as_str())
            .cloned()
            .unwrap_or_else(|| derive_sequence_label(&ident, source, lens));
        let track_events: &[&ScheduledEvent] = events_by_target
            .get(ident.as_str())
            .map_or(&[], Vec::as_slice);
        let track_auto_events: &[&ScheduledEvent] = auto_events_by_target
            .get(ident.as_str())
            .map_or(&[], Vec::as_slice);
        let base_automation_norm = resolve_track_base_automation_norm(lens, &ident);
        let sec_label_index = seq_labels_by_ident.get(ident.as_str());
        let ctx = ClipExtractContext {
            track_id,
            ident: &ident,
            source,
            lens,
            compiled_graph,
            track_events,
            track_auto_events,
            has_automate_calls,
            base_automation_norm,
            is_drum_or_sampler,
            color_hex,
            seq_label: &seq_label,
            sec_label_index,
        };
        let clips = if let (Some(sb), Some(meter_map)) = (maybe_song_block, shared_meter.as_ref()) {
            extract_clips_from_song_block_with_meter(sb, meter_map, &ctx, &mut sample_lookup)
        } else {
            extract_clips_from_sections_fallback(&ctx)
        };
        out.push((track_id.clone(), clips));
    }
    out
}

/// Derives the clips `song { }` gives the track exactly as the compiled song plays them.
fn extract_clips_from_song_block<'a, F>(
    sb: &SongBlock,
    ctx: &ClipExtractContext<'_>,
    sample_lookup: &mut F,
) -> Vec<StudioArrangementClipState>
where
    F: FnMut(&str) -> Option<&'a SampleBuffer>,
{
    let default_bpb = extract_source_beats_per_bar(ctx.source);
    let meter_map = LensMeterMap::from_rows(&sb.rows, default_bpb);
    extract_clips_from_song_block_with_meter(sb, &meter_map, ctx, sample_lookup)
}

/// Derives `StudioArrangementClipState` items for `track_id` (`Track AS.1`).
#[must_use]
pub fn extract_clips_from_source_for_track(
    track_id: &str,
    source: &str,
    lens: &TonaDocumentLens,
    compiled_graph: Option<&CompiledGraph>,
) -> Vec<StudioArrangementClipState> {
    let maybe_song_block = if source.contains("song") || source.contains("arrangement") {
        crate::parser::parse_script_lenient(source)
            .body
            .into_iter()
            .find_map(|s| match s {
                crate::types::ast::Statement::Song(sb) => Some(sb),
                _ => None,
            })
    } else {
        None
    };
    extract_clips_from_source_for_track_with_song_block(
        track_id,
        source,
        lens,
        compiled_graph,
        maybe_song_block.as_ref(),
    )
}

/// Derives `StudioArrangementClipState` items for `track_id` using a pre-extracted
/// `song { }` / `arrangement { }` block so multi-track loops never re-parse `source`.
#[must_use]
pub fn extract_clips_from_source_for_track_with_song_block(
    track_id: &str,
    source: &str,
    lens: &TonaDocumentLens,
    compiled_graph: Option<&CompiledGraph>,
    maybe_song_block: Option<&SongBlock>,
) -> Vec<StudioArrangementClipState> {
    extract_clips_from_source_for_track_with_samples(
        track_id,
        source,
        lens,
        compiled_graph,
        maybe_song_block,
        |_| None,
    )
}

/// Derives `StudioArrangementClipState` items for `track_id`, populating real decoded PCM
/// waveform peaks from `sample_lookup` for `song { }` audio-file clip rows.
#[must_use]
pub fn extract_clips_from_source_for_track_with_samples<'a, F>(
    track_id: &str,
    source: &str,
    lens: &TonaDocumentLens,
    compiled_graph: Option<&CompiledGraph>,
    maybe_song_block: Option<&SongBlock>,
    mut sample_lookup: F,
) -> Vec<StudioArrangementClipState>
where
    F: FnMut(&str) -> Option<&'a SampleBuffer>,
{
    let ident = resolve_script_track_ident(track_id, lens);
    let (is_drum_or_sampler, color_hex) = track_color_and_kind(track_id, &ident, lens);
    let seq_label = derive_sequence_label(&ident, source, lens);
    let mut track_events: Vec<&ScheduledEvent> = Vec::new();
    let mut track_auto_events: Vec<&ScheduledEvent> = Vec::new();
    if let Some(g) = compiled_graph {
        for ev in &g.events {
            if ev.target_id == ident {
                if ev.event_type == "note_on" {
                    track_events.push(ev);
                } else if ev.event_type != "note_off" {
                    track_auto_events.push(ev);
                }
            }
        }
        track_events.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
    }
    let has_automate_calls = source.contains(".automate(");
    let base_automation_norm = resolve_track_base_automation_norm(lens, &ident);
    let ctx = ClipExtractContext {
        track_id,
        ident: &ident,
        source,
        lens,
        compiled_graph,
        track_events: &track_events,
        track_auto_events: &track_auto_events,
        has_automate_calls,
        base_automation_norm,
        is_drum_or_sampler,
        color_hex,
        seq_label: &seq_label,
        sec_label_index: None,
    };
    if let Some(sb) = maybe_song_block {
        extract_clips_from_song_block(sb, &ctx, &mut sample_lookup)
    } else {
        extract_clips_from_sections_fallback(&ctx)
    }
}

mod ffi_arrangement_slice;
pub use ffi_arrangement_slice::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_sequence_label_formats_drum_steps_and_euclid_without_bare_jargon() {
        let src = r#"bpm: 128
kick = DrumMachine { type: #kick }
snare = DrumMachine { type: #snare }
clap = DrumMachine { type: #clap }
perc = DrumMachine { type: #perc }
#intro 4.bars {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    clap [x(3, 8)]
    perc [x(5, 16, 2)]
}
"#;
        let res = crate::compile(src);
        let lens = crate::lens::extract_document_lens_with_compile_result(src, &res);

        let kick_clips =
            extract_clips_from_source_for_track("kick", src, &lens, res.graph.as_ref());
        assert_eq!(kick_clips.len(), 1);
        assert_eq!(kick_clips[0].label, "#intro · kick [x _ _ _]");
        assert!(!kick_clips[0].label.contains("bare"));

        let snare_clips =
            extract_clips_from_source_for_track("snare", src, &lens, res.graph.as_ref());
        assert_eq!(snare_clips.len(), 1);
        assert_eq!(snare_clips[0].label, "#intro · snare [_ _ _ _  X _ _ _]");

        let clap_clips =
            extract_clips_from_source_for_track("clap", src, &lens, res.graph.as_ref());
        assert_eq!(clap_clips.len(), 1);
        assert_eq!(clap_clips[0].label, "#intro · clap [x(3, 8)]");
        assert!(!clap_clips[0].label.contains("euclid("));
        assert!(!clap_clips[0].label.contains("bare"));

        let perc_clips =
            extract_clips_from_source_for_track("perc", src, &lens, res.graph.as_ref());
        assert_eq!(perc_clips.len(), 1);
        assert_eq!(perc_clips[0].label, "#intro · perc [x(5, 16, 2)]");
        assert!(!perc_clips[0].label.contains("euclid("));
    }
}
