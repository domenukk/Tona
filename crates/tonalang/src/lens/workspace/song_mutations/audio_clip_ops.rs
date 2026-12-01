//! Canonical audio clip placement and `song { }` AST clip property mutations (`SPEC.md` §13–§14).

use alloc::{format, string::String, vec::Vec};

use super::{
    DEFAULT_FADE_CURVE_TAG, SongClipMutation, canonicalize_tona_color_name,
    row_mutations::name_entry,
};
use crate::{
    ast::{
        SongClipContent, SongClipProp, SongClipPropEntry, SongDuration, SongTimePos, SongTrackRow,
    },
    lens::{
        TonaDocumentLens, arrangement_and_fx::spawn_instrument_in_script, extract_document_lens,
        workspace::song_track_overlap::place_track_row_last_wins,
    },
    types::SourceLocation,
};

const MODULE_AUDIO: &str = "Audio";
const MODULE_AUDIO_IN: &str = "AudioIn";
const DEFAULT_AUDIO_CLIP_BEATS: f64 = 16.0;
const WHOLE_VALUE_EPSILON: f64 = 1e-4;
const AUDIO_EXTENSIONS: [&str; 8] = ["wav", "mp3", "flac", "ogg", "aac", "m4a", "aiff", "aif"];

/// Canonical audio warp modes (`SPEC.md` §14.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanonicalWarpMode {
    Off,
    Beats,
    Complex,
    ComplexPro,
}

impl CanonicalWarpMode {
    /// Parses a wire or script warp mode string (`#off`, `#beats`, `#complex`, `#complex_pro`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let clean = raw.trim().trim_start_matches(['#', ':']);
        if clean.eq_ignore_ascii_case("off") || clean.eq_ignore_ascii_case("false") {
            Some(Self::Off)
        } else if clean.eq_ignore_ascii_case("beats") || clean.eq_ignore_ascii_case("true") {
            Some(Self::Beats)
        } else if clean.eq_ignore_ascii_case("complex") {
            Some(Self::Complex)
        } else if clean.eq_ignore_ascii_case("complex_pro")
            || clean.eq_ignore_ascii_case("complexpro")
        {
            Some(Self::ComplexPro)
        } else {
            None
        }
    }

    /// Canonical `Tona` `#tag` representation.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Off => "#off",
            Self::Beats => "#beats",
            Self::Complex => "#complex",
            Self::ComplexPro => "#complex_pro",
        }
    }

    /// Canonical `Tona` tag name without `#`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Beats => "beats",
            Self::Complex => "complex",
            Self::ComplexPro => "complex_pro",
        }
    }
}

/// Specification for placing one imported or dropped audio stem onto the song timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioStemPlacement {
    pub sample_path: String,
    pub dur_beats: Option<f64>,
    pub clip_bpm: Option<f64>,
    pub target_track: Option<String>,
}

/// Extended clip property patch covering both MIDI/pattern and audio clips (`[P0-6]`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClipPropertiesPatch {
    pub gain_db: Option<f64>,
    pub fade_in_beats: Option<f64>,
    pub fade_out_beats: Option<f64>,
    pub fade_curve: Option<String>,
    pub fade_in_curve: Option<String>,
    pub fade_out_curve: Option<String>,
    pub loop_enabled: Option<bool>,
    pub loop_length_beats: Option<f64>,
    pub warp_enabled: Option<bool>,
    pub warp_mode: Option<String>,
    pub source_bpm: Option<f64>,
    pub pitch_semitones: Option<f64>,
    pub reverse: Option<bool>,
    pub color_tag: Option<String>,
    pub start_beat: Option<f64>,
    pub clip_label: Option<String>,
}

/// Returns `true` when `path` carries a supported audio file extension.
#[must_use]
pub fn is_audio_file_literal(path: &str) -> bool {
    let trimmed = path.trim().trim_matches('"');
    let Some((_, ext)) = trimmed.rsplit_once('.') else {
        return false;
    };
    AUDIO_EXTENSIONS
        .iter()
        .any(|known| ext.eq_ignore_ascii_case(known))
}

/// Extracts the display basename (e.g. `"take1.wav"`) from a sample path.
#[must_use]
pub fn audio_sample_basename(path: &str) -> &str {
    let trimmed = path.trim().trim_matches('"');
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
}

fn derive_audio_track_base_ident(sample_path: &str) -> String {
    let base = audio_sample_basename(sample_path);
    let stem = base.rsplit_once('.').map_or(base, |(s, _)| s);
    let mut out = String::with_capacity(stem.len());
    let mut prev_underscore = false;
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    if out.is_empty() {
        String::from("audio")
    } else if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("audio_{out}")
    } else {
        out
    }
}

fn is_declared_audio_track(source: &str, lens: &TonaDocumentLens, track_id: &str) -> bool {
    lens.instruments.iter().any(|inst| {
        if !inst.instrument_id.eq_ignore_ascii_case(track_id) {
            return false;
        }
        if inst.module_type.eq_ignore_ascii_case(MODULE_AUDIO)
            || inst.module_type.eq_ignore_ascii_case(MODULE_AUDIO_IN)
        {
            return true;
        }
        if let Some(decl) =
            source.get(inst.declaration_span.start_byte..inst.declaration_span.end_byte)
            && let Some((_, rhs)) = decl.split_once('=')
        {
            let ctor = rhs
                .trim_start()
                .split(['(', '.', ' ', '\t'])
                .next()
                .unwrap_or("");
            return ctor.eq_ignore_ascii_case(MODULE_AUDIO)
                || ctor.eq_ignore_ascii_case(MODULE_AUDIO_IN);
        }
        false
    })
}

fn unique_audio_track_ident(lens: &TonaDocumentLens, base: &str) -> String {
    let mut candidate = String::from(base);
    let mut suffix = 2usize;
    while lens
        .instruments
        .iter()
        .any(|inst| inst.instrument_id.eq_ignore_ascii_case(&candidate))
    {
        candidate = format!("{base}_{suffix}");
        suffix += 1;
    }
    candidate
}

/// Places a single audio clip at exact `(target_track, start_beat)` in `source`.
///
/// # Errors
/// Returns an error if `sample_path` is empty or the script cannot be parsed/updated.
pub fn place_audio_clip_on_timeline_in_source(
    source: &str,
    target_track: Option<&str>,
    start_beat: f64,
    sample_path: &str,
    dur_beats: Option<f64>,
    clip_bpm: Option<f64>,
) -> Result<(String, String), String> {
    let clean_path = sample_path.trim().trim_matches('"');
    if clean_path.is_empty() {
        return Err(String::from("Audio clip sample path must not be empty"));
    }

    let initial_lens = extract_document_lens(source);
    let requested = target_track.map(str::trim).filter(|s| !s.is_empty());

    let (mut working_source, resolved_track_id) = if let Some(existing_tid) =
        requested.filter(|t| is_declared_audio_track(source, &initial_lens, t))
    {
        let exact = initial_lens
            .instruments
            .iter()
            .find(|i| i.instrument_id.eq_ignore_ascii_case(existing_tid))
            .map_or_else(|| String::from(existing_tid), |i| i.instrument_id.clone());
        (String::from(source), exact)
    } else {
        let base = derive_audio_track_base_ident(clean_path);
        let unique_id = unique_audio_track_ident(&initial_lens, &base);
        let spawned = spawn_instrument_in_script(source, &unique_id, MODULE_AUDIO)?;
        (spawned.new_source, unique_id)
    };

    let updated_lens = extract_document_lens(&working_source);
    let mut props = Vec::new();
    if let Some(bpm) = clip_bpm.filter(|b| b.is_finite() && *b >= 20.0 && *b <= 300.0) {
        props.push(SongClipPropEntry {
            prop: SongClipProp::Bpm(bpm),
            span: None,
        });
    }
    let row = SongTrackRow {
        track: resolved_track_id.clone(),
        pos: SongTimePos::bar(1),
        content: SongClipContent::AudioFile(String::from(clean_path)),
        props,
        loc: SourceLocation::default(),
        span: None,
    };
    let effective_dur = dur_beats
        .filter(|d| d.is_finite() && *d > 0.0)
        .unwrap_or(DEFAULT_AUDIO_CLIP_BEATS);
    working_source = place_track_row_last_wins(
        &working_source,
        &updated_lens,
        row,
        (start_beat.max(0.0), effective_dur),
    )?;
    Ok((working_source, resolved_track_id))
}

/// Places one or more audio stems onto canonical `Audio()` tracks at `start_beat`.
///
/// # Errors
/// Returns an error if `stems` is empty or any stem placement fails.
pub fn place_multi_stem_audio_clips_in_source(
    source: &str,
    stems: &[AudioStemPlacement],
    start_beat: f64,
) -> Result<(String, Vec<String>), String> {
    if stems.is_empty() {
        return Err(String::from("At least one audio stem is required"));
    }
    let multi = stems.len() > 1;
    let mut working = String::from(source);
    let mut track_ids = Vec::with_capacity(stems.len());
    for stem in stems {
        let target = if multi {
            None
        } else {
            stem.target_track.as_deref()
        };
        let (next_src, tid) = place_audio_clip_on_timeline_in_source(
            &working,
            target,
            start_beat,
            &stem.sample_path,
            stem.dur_beats,
            stem.clip_bpm,
        )?;
        working = next_src;
        track_ids.push(tid);
    }
    Ok((working, track_ids))
}

#[must_use]
pub(in crate::lens::workspace) fn extract_clip_properties_patch(
    mutation: &SongClipMutation,
) -> Option<ClipPropertiesPatch> {
    match mutation {
        SongClipMutation::UpdateProperties {
            gain_db,
            fade_in_beats,
            fade_out_beats,
            fade_curve,
            loop_enabled,
            warp_enabled,
            source_bpm,
            start_beat,
            clip_label,
        } => Some(ClipPropertiesPatch {
            gain_db: *gain_db,
            fade_in_beats: *fade_in_beats,
            fade_out_beats: *fade_out_beats,
            fade_curve: fade_curve.clone(),
            loop_enabled: *loop_enabled,
            warp_enabled: *warp_enabled,
            source_bpm: *source_bpm,
            start_beat: *start_beat,
            clip_label: clip_label.clone(),
            ..ClipPropertiesPatch::default()
        }),
        SongClipMutation::UpdateAudioProperties {
            gain_db,
            fade_in_beats,
            fade_out_beats,
            fade_curve,
            loop_enabled,
            loop_length_beats,
            warp_mode,
            source_bpm,
            pitch_semitones,
            reverse,
            start_beat,
            clip_label,
        } => Some(ClipPropertiesPatch {
            gain_db: *gain_db,
            fade_in_beats: *fade_in_beats,
            fade_out_beats: *fade_out_beats,
            fade_curve: fade_curve.clone(),
            loop_enabled: *loop_enabled,
            loop_length_beats: *loop_length_beats,
            warp_mode: warp_mode.clone(),
            source_bpm: *source_bpm,
            pitch_semitones: *pitch_semitones,
            reverse: *reverse,
            start_beat: *start_beat,
            clip_label: clip_label.clone(),
            ..ClipPropertiesPatch::default()
        }),
        SongClipMutation::UpdateClipPropertiesExt(patch) => Some(patch.clone()),
        _ => None,
    }
}

fn normalize_curve_opt(curve: Option<&str>) -> Option<String> {
    let clean = curve.map(str::trim).filter(|s| !s.is_empty()).map_or_else(
        || DEFAULT_FADE_CURVE_TAG.trim_start_matches('#'),
        |c| c.trim_start_matches('#'),
    );
    if clean.eq_ignore_ascii_case("smooth") {
        None
    } else {
        Some(String::from(clean))
    }
}

fn positive_beat_duration(beats: f64) -> Option<SongDuration> {
    if !beats.is_finite() || beats <= 0.0 {
        return None;
    }
    let rounded = (beats * 10_000.0).round() / 10_000.0;
    if rounded <= 0.0 {
        return None;
    }
    let unit = if (rounded - 1.0).abs() < WHOLE_VALUE_EPSILON {
        "beat"
    } else {
        "beats"
    };
    Some(SongDuration::new(rounded, String::from(unit)))
}

fn canonical_loop_duration(loop_beats: f64, bpb: f64) -> Option<SongDuration> {
    if !loop_beats.is_finite() || loop_beats <= 0.0 {
        return None;
    }
    let safe_bpb = if bpb <= 0.0 { 4.0 } else { bpb };
    let bars = loop_beats / safe_bpb;
    if (bars - bars.round()).abs() < WHOLE_VALUE_EPSILON && bars.round() >= 1.0 {
        let whole = bars.round();
        let unit = if (whole - 1.0).abs() < WHOLE_VALUE_EPSILON {
            "bar"
        } else {
            "bars"
        };
        return Some(SongDuration::new(whole, String::from(unit)));
    }
    positive_beat_duration(loop_beats)
}

fn format_pitch_value(semitones: f64) -> Option<String> {
    if !semitones.is_finite() || semitones.abs() < WHOLE_VALUE_EPSILON {
        return None;
    }
    let rounded = (semitones * 100.0).round() / 100.0;
    if rounded.abs() < WHOLE_VALUE_EPSILON {
        return None;
    }
    let sign = if rounded > 0.0 { "+" } else { "-" };
    let mag = rounded.abs();
    if (mag - mag.round()).abs() < WHOLE_VALUE_EPSILON {
        Some(format!("{sign}{}semitones", mag.round() as i32))
    } else {
        Some(format!("{sign}{mag}semitones"))
    }
}

fn is_custom_user_clip_label(label: &str, trk: &SongTrackRow) -> bool {
    let trimmed = label.trim();
    if trimmed.is_empty() || trimmed.contains('·') || trimmed.starts_with('#') {
        return false;
    }
    match &trk.content {
        SongClipContent::SectionRef(sec) => {
            !trimmed.eq_ignore_ascii_case(sec.trim_start_matches('#'))
        }
        SongClipContent::AudioFile(path) => {
            let unquoted = trimmed.trim_matches('"');
            !unquoted.eq_ignore_ascii_case(path)
                && !unquoted.eq_ignore_ascii_case(audio_sample_basename(path))
                && !is_audio_file_literal(unquoted)
        }
        SongClipContent::PatternOrFn(pat) | SongClipContent::SceneTag(pat) => {
            !trimmed.eq_ignore_ascii_case(pat.trim_start_matches('#'))
        }
        SongClipContent::Rest => false,
    }
}

/// Applies a [`ClipPropertiesPatch`] directly onto an AST [`SongTrackRow`] (`[P0-6]`).
pub(super) fn apply_clip_properties_patch_to_row(
    trk: &mut SongTrackRow,
    patch: &ClipPropertiesPatch,
    bpb: f64,
    keep_auto_name: bool,
) {
    if !keep_auto_name {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::Name(_)));
    }
    if let Some(g) = patch.gain_db {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::GainDb(_)));
        if g.abs() >= WHOLE_VALUE_EPSILON {
            trk.props.push(SongClipPropEntry {
                prop: SongClipProp::GainDb(g),
                span: None,
            });
        }
    }
    if let Some(fi) = patch.fade_in_beats {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::FadeIn { .. }));
        if let Some(dur) = positive_beat_duration(fi) {
            let curve = normalize_curve_opt(
                patch
                    .fade_in_curve
                    .as_deref()
                    .or(patch.fade_curve.as_deref()),
            );
            trk.props.push(SongClipPropEntry {
                prop: SongClipProp::FadeIn { dur, curve },
                span: None,
            });
        }
    } else if let Some(ref fic) = patch.fade_in_curve
        && let Some((existing_dur, _)) = trk.fade_in()
    {
        let dur_clone = existing_dur.clone();
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::FadeIn { .. }));
        trk.props.push(SongClipPropEntry {
            prop: SongClipProp::FadeIn {
                dur: dur_clone,
                curve: normalize_curve_opt(Some(fic)),
            },
            span: None,
        });
    }
    if let Some(fo) = patch.fade_out_beats {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::FadeOut { .. }));
        if let Some(dur) = positive_beat_duration(fo) {
            let curve = normalize_curve_opt(
                patch
                    .fade_out_curve
                    .as_deref()
                    .or(patch.fade_curve.as_deref()),
            );
            trk.props.push(SongClipPropEntry {
                prop: SongClipProp::FadeOut { dur, curve },
                span: None,
            });
        }
    } else if let Some(ref foc) = patch.fade_out_curve
        && let Some((existing_dur, _)) = trk.fade_out()
    {
        let dur_clone = existing_dur.clone();
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::FadeOut { .. }));
        trk.props.push(SongClipPropEntry {
            prop: SongClipProp::FadeOut {
                dur: dur_clone,
                curve: normalize_curve_opt(Some(foc)),
            },
            span: None,
        });
    }

    if patch.loop_enabled == Some(false) {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::Loop(_)));
    } else if let Some(len_beats) = patch.loop_length_beats
        && let Some(dur) = canonical_loop_duration(len_beats, bpb)
    {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::Loop(_)));
        trk.props.push(SongClipPropEntry {
            prop: SongClipProp::Loop(dur),
            span: None,
        });
    } else if patch.loop_enabled == Some(true) && trk.loop_dur().is_none() {
        let fallback_dur = trk
            .dur()
            .cloned()
            .unwrap_or_else(|| SongDuration::new(1.0, String::from("bar")));
        trk.props.push(SongClipPropEntry {
            prop: SongClipProp::Loop(fallback_dur),
            span: None,
        });
    }

    if let Some(ref raw_mode) = patch.warp_mode
        && let Some(mode) = CanonicalWarpMode::parse(raw_mode)
    {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::Warp(_)));
        trk.props.push(SongClipPropEntry {
            prop: SongClipProp::Warp(String::from(mode.name())),
            span: None,
        });
    } else if let Some(warp_on) = patch.warp_enabled {
        let existing_complex = trk.warp().and_then(|w| {
            let clean = w.trim_start_matches(['#', ':']);
            (clean.eq_ignore_ascii_case("complex") || clean.eq_ignore_ascii_case("complex_pro"))
                .then(|| String::from(clean))
        });
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::Warp(_)));
        let chosen = if warp_on {
            existing_complex.unwrap_or_else(|| String::from("beats"))
        } else {
            String::from("off")
        };
        trk.props.push(SongClipPropEntry {
            prop: SongClipProp::Warp(chosen),
            span: None,
        });
    }

    if let Some(bpm) = patch.source_bpm.filter(|b| b.is_finite() && *b > 0.0) {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::Bpm(_)));
        trk.props.push(SongClipPropEntry {
            prop: SongClipProp::Bpm(bpm.clamp(20.0, 300.0)),
            span: None,
        });
    }

    if let Some(semi) = patch.pitch_semitones {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::Pitch(_)));
        if let Some(p_str) = format_pitch_value(semi) {
            trk.props.push(SongClipPropEntry {
                prop: SongClipProp::Pitch(p_str),
                span: None,
            });
        }
    }

    if let Some(rev) = patch.reverse {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::Reverse));
        if rev {
            trk.props.push(SongClipPropEntry {
                prop: SongClipProp::Reverse,
                span: None,
            });
        }
    }

    if let Some(c_tag) = patch.color_tag.as_ref().filter(|s| !s.trim().is_empty()) {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::Color(_)));
        trk.props.push(SongClipPropEntry {
            prop: SongClipProp::Color(canonicalize_tona_color_name(c_tag)),
            span: None,
        });
    }

    if let Some(ref lbl) = patch.clip_label
        && is_custom_user_clip_label(lbl, trk)
    {
        trk.props
            .retain(|p| !matches!(p.prop, SongClipProp::Name(_)));
        trk.props.push(name_entry(String::from(lbl.trim())));
    }
}

const PATTERN_MATCH_EPS_BEATS: f64 = 0.05;

#[must_use]
pub(super) fn extract_song_clip_pattern_idents(
    sb: Option<&crate::ast::SongBlock>,
    ident: &str,
    default_bpb: f64,
) -> Vec<(f64, String)> {
    let Some(song) = sb else {
        return Vec::new();
    };
    let meter = super::LensMeterMap::from_rows(&song.rows, default_bpb);
    song.rows
        .iter()
        .filter_map(|row| match row {
            crate::ast::SongRow::Track(trk) if trk.track.eq_ignore_ascii_case(ident) => {
                match &trk.content {
                    SongClipContent::PatternOrFn(pat) => {
                        Some((meter.pos_to_beats(&trk.pos).max(0.0), pat.clone()))
                    }
                    _ => None,
                }
            }
            _ => None,
        })
        .collect()
}

#[must_use]
pub(super) fn resolve_clip_pattern_ident(
    source: &str,
    clip: &crate::studio_preferences::StudioArrangementClipState,
    c_start_beat: f64,
    pattern_map: &[(f64, String)],
) -> Option<String> {
    if let Some((_, pat)) = pattern_map
        .iter()
        .find(|(sb, _)| (*sb - c_start_beat).abs() <= PATTERN_MATCH_EPS_BEATS)
    {
        return Some(pat.clone());
    }
    let cand = clip.label.trim();
    let is_ident = !cand.is_empty()
        && cand
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        && cand.chars().next().is_some_and(|ch| !ch.is_ascii_digit());
    if is_ident
        && source.lines().any(|l| {
            l.trim_start()
                .strip_prefix(cand)
                .is_some_and(|rest| rest.trim_start().starts_with('='))
        })
    {
        return Some(String::from(cand));
    }
    None
}
