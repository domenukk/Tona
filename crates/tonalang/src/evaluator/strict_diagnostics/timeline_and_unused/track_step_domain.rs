//! Track-kind step domain validation (`SPEC.md` §5.1), `mix { master }` fader-only rule (§10),
//! self-loop / self-containing `Bus` feedback cycle diagnostics, and section-header kwarg checks.

use alloc::{
    format,
    string::{String, ToString},
};

use hashbrown::HashMap;

use super::{Environment, Evaluator, Expression, RuntimeValue, SEVERITY_ERROR, SourceLocation};
use crate::{
    ast::MixBlock,
    theory::{
        is_bare_major_triad_symbol, is_chord_symbol, is_harmony_chord_token,
        is_valid_lowercase_octave_note_ident, is_valid_unquoted_note_ident,
    },
    types::{Diagnostic, DiagnosticCode, constants::MODULE_DRUM_MACHINE},
};

const MELODIC_EXTRA_STEP_TOKENS: &[&str] = &["maj7", "maj14", "true", "false", "hit"];

const FLOAT_INT_EPSILON: f64 = 1.0e-9;

/// Allowed keyword arguments on `#section` / `at` / `last` headers (`SPEC.md` §8, §12).
pub(super) const VALID_SECTION_HEADER_KWARGS: &[&str] = &[
    "bpm",
    "tempo",
    "meter",
    "time_sig",
    "root",
    "scale",
    "key",
    "swing",
    "groove",
    "morph",
    "morph_curve",
    "transition",
    "trans",
    "trans_dur",
    "transition_dur",
    "inherit",
    "after",
    "from",
    "to",
    "curve",
    "gap",
    "overlap",
    "bridge",
    "transition_gap",
    "bars",
    "local_bars",
    "dur",
    "duration",
    "duration_secs",
    "secs",
    "speed",
    "style",
    "type",
    "repeat",
    "repeats",
];

/// Valid `morph_curve:` tags on `#section` headers (`SPEC.md` §12).
const VALID_SECTION_MORPH_CURVES: &[&str] = &["smooth", "lin", "scurve", "linear"];

/// Step-token domain enforced for a track's pattern (`SPEC.md` §5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TrackStepDomain {
    /// `Drum(...)` / drum synth / unsliced `DrumRack`: hit glyphs (`X`, `x`, `o`), kit drum voice names, `_`, `~`.
    Drum,
    /// Melodic synths and non-speech-sliced `Voice`: notes, chords, degrees (`0` rejected).
    Melodic,
    /// Un-sliced `Sample(...)` one-shot/chromatic sampler: notes, chords, degrees, or slice `0`.
    UnslicedSampler,
    /// Sliced `Sample(...).slice(...)` / `Sample(..., slices: N)`: only slice indices (`< N`).
    SlicedSampler { static_count: Option<usize> },
    /// Speech-phrase `Voice(phrase: ...)` or non-pattern node: allows slices and note gating.
    Unrestricted,
}

/// Returns `true` when `ident` is a compact drum-hit glyph or glyph run (`X`, `x`, `o`, `x_x_`).
#[must_use]
fn is_drum_hit_glyph_token(ident: &str) -> bool {
    if matches!(ident, "X" | "x" | "o") {
        return true;
    }
    ident.len() > 1
        && ident.chars().any(crate::parser::is_hit_glyph)
        && ident.chars().all(crate::parser::is_glyph_run_char)
}

/// Returns `true` when `ident` is a rest or hold step token (`_`, `~`, `-`, `.`, `rest`, `_4`).
#[must_use]
fn is_rest_or_tie_ident(ident: &str) -> bool {
    matches!(ident, "_" | "~" | "-" | "." | "rest")
        || (ident.starts_with('_')
            && ident.len() > 1
            && ident[1..].chars().all(|c| c.is_ascii_digit()))
}

/// Returns `true` when `ident` is a flat/sharp scale degree token (`b3`, `b7`, `bb3`, `#4`).
#[must_use]
fn is_altered_scale_degree_ident(ident: &str) -> bool {
    let rest = ident.trim_start_matches(['b', '#']);
    rest.len() < ident.len() && !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

/// Returns `true` when `ident` resolves to a non-track value binding (variable/array/number) in `env`.
#[must_use]
fn is_bound_value_ident(ident: &str, env: &Environment) -> bool {
    matches!(env.get(ident), Some(v) if !matches!(v, RuntimeValue::NodeRef(_)))
}

#[must_use]
fn classify_voice_node_domain(params: &HashMap<String, serde_json::Value>) -> TrackStepDomain {
    let phrase_mode = params
        .get("voice_phrase_mode")
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    let slice_by_line = params
        .get("voice_slice_by_line")
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    let multi_slice = params
        .get("slice_count")
        .and_then(serde_json::Value::as_u64)
        .is_some_and(|n| n > 1);
    if phrase_mode || slice_by_line || multi_slice {
        TrackStepDomain::Unrestricted
    } else {
        TrackStepDomain::Melodic
    }
}

/// Returns `true` when `method` is a pattern-playback call (`play`, `notes`, `melody`, `step`, etc.).
#[must_use]
pub(super) fn is_pattern_playback_method(method: &str) -> bool {
    crate::parser::is_pattern_setter_method(method)
        || matches!(
            method.to_ascii_lowercase().as_str(),
            "step" | "steps" | "pattern" | "riff" | "stab" | "hits"
        )
}

impl Evaluator {
    #[must_use]
    pub(super) fn classify_track_step_domain(
        &self,
        recv_name: &str,
        resolved_root: &str,
        canonical: &str,
    ) -> TrackStepDomain {
        let node_opt = self
            .nodes
            .get(resolved_root)
            .or_else(|| self.nodes.get(recv_name));
        if canonical == "DrumRack"
            || node_opt.is_some_and(|cfg| cfg.module_type.eq_ignore_ascii_case("DrumRack"))
        {
            return TrackStepDomain::Unrestricted;
        }
        if let Some(cfg) = node_opt {
            let is_voice_node = self.voice_configs.contains_key(resolved_root)
                || self.voice_configs.contains_key(recv_name)
                || cfg.params.contains_key("voice_text");
            if is_voice_node {
                return classify_voice_node_domain(&cfg.params);
            }
            if let Some(mode) = cfg
                .params
                .get("clip_slice_mode")
                .and_then(serde_json::Value::as_str)
            {
                let static_count = if mode == "transients" {
                    None
                } else {
                    cfg.params
                        .get("slice_count")
                        .and_then(serde_json::Value::as_u64)
                        .map(|n| n as usize)
                };
                return TrackStepDomain::SlicedSampler { static_count };
            }
            if let Some(count) = cfg
                .params
                .get("slice_count")
                .and_then(serde_json::Value::as_u64)
            {
                return TrackStepDomain::SlicedSampler {
                    static_count: Some(count as usize),
                };
            }
        }
        if self.voice_configs.contains_key(resolved_root)
            || self.voice_configs.contains_key(recv_name)
            || matches!(canonical, "Voice" | "Vocal")
        {
            return TrackStepDomain::Melodic;
        }
        if matches!(
            canonical,
            MODULE_DRUM_MACHINE
                | "KickSynth"
                | "SnareSynth"
                | "HiHatSynth"
                | "ClapSynth"
                | "DrumRack"
        ) {
            return TrackStepDomain::Drum;
        }
        if matches!(
            canonical,
            "VideoOut"
                | "Gain"
                | "Amplifier"
                | "Submix"
                | "Mixer"
                | "Bus"
                | "AudioClip"
                | "AudioIn"
                | "Noise"
        ) {
            return TrackStepDomain::Unrestricted;
        }
        if canonical == crate::types::constants::MODULE_SAMPLER {
            return TrackStepDomain::UnslicedSampler;
        }
        TrackStepDomain::Melodic
    }

    pub(super) fn validate_step_expr_for_domain(
        &mut self,
        recv_name: &str,
        domain: TrackStepDomain,
        expr: &Expression,
        env: &Environment,
    ) {
        match domain {
            TrackStepDomain::Unrestricted | TrackStepDomain::UnslicedSampler => {}
            TrackStepDomain::Drum => self.validate_drum_step_leaf(recv_name, expr, env),
            TrackStepDomain::Melodic => {
                self.validate_melodic_step_leaf(recv_name, expr, env);
            }
            TrackStepDomain::SlicedSampler { static_count } => {
                self.validate_sliced_sampler_step_leaf(recv_name, static_count, expr, env);
            }
        }
    }

    fn validate_drum_step_leaf(&mut self, recv_name: &str, expr: &Expression, env: &Environment) {
        match expr {
            Expression::NoteLiteral { note, loc, .. } => {
                self.emit_strict_diag(
                    format!(
                        "Pitched note '{note}' is not valid on drum track '{recv_name}'; use hit glyphs 'X', 'x', 'o', '_', or '~' (SPEC.md §5.1)."
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    Some("x".to_string()),
                    None,
                );
            }
            Expression::RomanNumeral { numeral, loc, .. } => {
                self.emit_strict_diag(
                    format!(
                        "Roman numeral chord '{numeral}' is not valid on drum track '{recv_name}'; use hit glyphs 'X', 'x', 'o', '_', or '~' (SPEC.md §5.1)."
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    Some("x".to_string()),
                    None,
                );
            }
            Expression::SliceTransform { index, loc, .. } => {
                self.emit_strict_diag(
                    format!(
                        "Slice step '{index}' is not valid on drum track '{recv_name}'; use hit glyphs 'X', 'x', 'o', '_', or '~' (SPEC.md §5.1)."
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    Some("x".to_string()),
                    None,
                );
            }
            Expression::NumberLiteral {
                value,
                unit: None,
                loc,
            } => {
                self.emit_strict_diag(
                    format!(
                        "Numeric step '{value}' (scale degree or slice index) is not valid on drum track '{recv_name}'; use hit glyphs 'X', 'x', 'o', '_', or '~' (SPEC.md §5.1)."
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    Some("x".to_string()),
                    None,
                );
            }
            Expression::SymbolTag { tag, loc } => {
                let clean = tag.trim_start_matches('#');
                if !clean.is_empty() && clean.chars().all(|c| c.is_ascii_digit()) {
                    self.emit_strict_diag(
                        format!(
                            "Scale degree '#{clean}' is not valid on drum track '{recv_name}'; use hit glyphs 'X', 'x', 'o', '_', or '~' (SPEC.md §5.1)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        Some("x".to_string()),
                        None,
                    );
                }
            }
            Expression::Identifier { name, loc } => {
                let s = name.as_str();
                if is_rest_or_tie_ident(s)
                    || is_drum_hit_glyph_token(s)
                    || is_bound_value_ident(s, env)
                {
                    return;
                }
                if crate::audio_engine_bridge::drum_params::is_known_drum_voice(s)
                    || crate::theory::drum_voice_note(s).is_some()
                {
                    return;
                }
                if matches!(s, "hit" | "true" | "false") {
                    return;
                }
                if is_valid_unquoted_note_ident(s)
                    || is_valid_lowercase_octave_note_ident(s)
                    || is_chord_symbol(s)
                    || is_bare_major_triad_symbol(s)
                    || is_altered_scale_degree_ident(s)
                {
                    self.emit_strict_diag(
                        format!(
                            "Melodic step '{s}' is not valid on drum track '{recv_name}'; use hit glyphs 'X', 'x', 'o', '_', or '~' (SPEC.md §5.1)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        Some("x".to_string()),
                        None,
                    );
                } else {
                    self.emit_strict_diag(
                        format!(
                            "Unknown step token '{s}' on drum track '{recv_name}'; use hit glyphs 'X', 'x', 'o', '_', or '~' (SPEC.md §5.1)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        Some("x".to_string()),
                        None,
                    );
                }
            }
            _ => {}
        }
    }

    fn validate_melodic_step_leaf(
        &mut self,
        recv_name: &str,
        expr: &Expression,
        env: &Environment,
    ) {
        match expr {
            Expression::Identifier { name, loc } => {
                let s = name.as_str();
                if is_rest_or_tie_ident(s) || is_bound_value_ident(s, env) {
                    return;
                }
                if (crate::audio_engine_bridge::drum_params::is_known_drum_voice(s)
                    || is_drum_hit_glyph_token(s))
                    && !is_valid_unquoted_note_ident(s)
                    && !is_valid_lowercase_octave_note_ident(s)
                    && !is_chord_symbol(s)
                {
                    self.emit_strict_diag(
                        format!(
                            "Drum step token '{s}' is not valid on melodic track '{recv_name}' (SPEC.md §5.1)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                } else if !is_valid_unquoted_note_ident(s)
                    && !is_valid_lowercase_octave_note_ident(s)
                    && !is_chord_symbol(s)
                    && !is_bare_major_triad_symbol(s)
                    && !is_harmony_chord_token(s)
                    && !is_altered_scale_degree_ident(s)
                    && !MELODIC_EXTRA_STEP_TOKENS.contains(&s)
                {
                    self.emit_strict_diag(
                        format!(
                            "Unknown step token '{s}' on melodic track '{recv_name}'; expected a note, chord, Roman numeral, scale degree, rest '_', or tie '~' (SPEC.md §5.1)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
            }
            Expression::NumberLiteral {
                value,
                unit: None,
                loc,
            } if value.abs() < FLOAT_INT_EPSILON => {
                self.emit_strict_diag(
                    format!(
                        "Slice index '0' is not valid on melodic track '{recv_name}'; use a note, chord, or scale degree (1..7) instead (SPEC.md §5.1)."
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    Some("1".to_string()),
                    None,
                );
            }
            Expression::SliceTransform { index: 0, loc, .. } => {
                self.emit_strict_diag(
                    format!(
                        "Slice index '0' is not valid on melodic track '{recv_name}'; use a note, chord, or scale degree (1..7) instead (SPEC.md §5.1)."
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    Some("1".to_string()),
                    None,
                );
            }
            _ => {}
        }
    }

    fn validate_sliced_sampler_step_leaf(
        &mut self,
        recv_name: &str,
        static_count: Option<usize>,
        expr: &Expression,
        env: &Environment,
    ) {
        match expr {
            Expression::NoteLiteral { note, loc, .. } => {
                self.emit_strict_diag(
                    format!(
                        "Pitched note '{note}' is not valid on sliced sampler track '{recv_name}'; use slice indices (0..N) instead (SPEC.md §5.1, §14.1)."
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    Some("0".to_string()),
                    None,
                );
            }
            Expression::RomanNumeral { numeral, loc, .. } => {
                self.emit_strict_diag(
                    format!(
                        "Roman numeral chord '{numeral}' is not valid on sliced sampler track '{recv_name}'; use slice indices (0..N) instead (SPEC.md §5.1, §14.1)."
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    Some("0".to_string()),
                    None,
                );
            }
            Expression::Identifier { name, loc } => {
                let s = name.as_str();
                if is_rest_or_tie_ident(s) || is_bound_value_ident(s, env) {
                    return;
                }
                if is_drum_hit_glyph_token(s)
                    || crate::audio_engine_bridge::drum_params::is_known_drum_voice(s)
                {
                    self.emit_strict_diag(
                        format!(
                            "Drum step token '{s}' is not valid on sliced sampler track '{recv_name}'; use slice indices (0..N) instead (SPEC.md §5.1, §14.1)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        Some("0".to_string()),
                        None,
                    );
                } else if is_valid_unquoted_note_ident(s)
                    || is_valid_lowercase_octave_note_ident(s)
                    || is_chord_symbol(s)
                    || is_bare_major_triad_symbol(s)
                    || is_altered_scale_degree_ident(s)
                {
                    self.emit_strict_diag(
                        format!(
                            "Chord or note step '{s}' is not valid on sliced sampler track '{recv_name}'; use slice indices (0..N) instead (SPEC.md §5.1, §14.1)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        Some("0".to_string()),
                        None,
                    );
                } else {
                    self.emit_strict_diag(
                        format!(
                            "Unknown step token '{s}' on sliced sampler track '{recv_name}'; use slice indices (0..N), rest '_', or tie '~' (SPEC.md §5.1, §14.1)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        Some("0".to_string()),
                        None,
                    );
                }
            }
            Expression::SymbolTag { tag, loc } => {
                let clean = tag.trim_start_matches('#');
                if !clean.is_empty() && clean.chars().all(|c| c.is_ascii_digit()) {
                    self.emit_strict_diag(
                        format!(
                            "Scale degree '#{clean}' is not valid on sliced sampler track '{recv_name}'; use slice indices (0..N) instead (SPEC.md §5.1, §14.1)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        Some("0".to_string()),
                        None,
                    );
                }
            }
            Expression::SliceTransform { index, loc, .. } => {
                if let Some(count) = static_count
                    && *index >= count
                {
                    let max_idx = count.saturating_sub(1);
                    self.emit_strict_diag(
                        format!(
                            "Slice index {index} on track '{recv_name}' is out of bounds for {count} slices (valid range: 0..={max_idx}, SPEC.md §14.1)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        Some(max_idx.to_string()),
                        None,
                    );
                }
            }
            Expression::NumberLiteral {
                value,
                unit: None,
                loc,
            } => {
                if !value.is_finite()
                    || *value < 0.0
                    || (*value - value.round()).abs() > FLOAT_INT_EPSILON
                {
                    self.emit_strict_diag(
                        format!(
                            "Invalid slice index '{value}' on sliced sampler track '{recv_name}'; expected a non-negative integer slice index (SPEC.md §14.1)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        Some("0".to_string()),
                        None,
                    );
                } else if let Some(count) = static_count {
                    let idx = value.round() as usize;
                    if idx >= count {
                        let max_idx = count.saturating_sub(1);
                        self.emit_strict_diag(
                            format!(
                                "Slice index {idx} on track '{recv_name}' is out of bounds for {count} slices (valid range: 0..={max_idx}, SPEC.md §14.1)."
                            ),
                            loc.line,
                            loc.column,
                            SEVERITY_ERROR,
                            Some(max_idx.to_string()),
                            None,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn validate_mix_block_diag(&mut self, mix_block: &MixBlock) {
        for row in &mix_block.rows {
            if row.target.trim().eq_ignore_ascii_case("master") && !row.props.is_empty() {
                self.emit_strict_diag(
                    "The 'master' channel row in 'mix { }' accepts only a fader level; 'pan:', 'mute', 'color:', and sends are not allowed on 'master' (SPEC.md §10).".to_string(),
                    row.loc.line,
                    row.loc.column,
                    SEVERITY_ERROR,
                    None,
                    None,
                );
            }
        }
    }

    pub(crate) fn validate_bus_self_membership(
        &mut self,
        binding_name: &str,
        callee: &str,
        args: &[Expression],
        fallback_loc: &SourceLocation,
    ) {
        if !matches!(
            callee.trim().to_ascii_lowercase().as_str(),
            "bus" | "submix"
        ) {
            return;
        }
        for arg in args {
            if let Expression::Identifier { name, loc } = arg
                && name.as_str() == binding_name
            {
                let eff_loc = if loc.line > 0 { loc } else { fallback_loc };
                let line = eff_loc.line.max(1);
                if self
                    .diagnostics
                    .iter()
                    .any(|d| d.code == Some(DiagnosticCode::AudioFeedbackLoop) && d.line == line)
                {
                    return;
                }
                self.diagnostics.push(
                    Diagnostic::new(
                        format!(
                            "AudioFeedbackLoop: bus '{binding_name}' cannot list itself as a member in `{binding_name} = {callee}(...)` (SPEC.md §10)."
                        ),
                        line,
                        eff_loc.column.max(1),
                        SEVERITY_ERROR,
                    )
                    .with_code(DiagnosticCode::AudioFeedbackLoop),
                );
            }
        }
    }

    pub(crate) fn validate_pipe_self_loop(
        &mut self,
        source: &Expression,
        destination: &Expression,
    ) {
        let Expression::Identifier {
            name: src_name,
            loc: src_loc,
        } = source
        else {
            return;
        };
        let is_self_audio_dest = match destination {
            Expression::Identifier { name: dst_name, .. } => dst_name == src_name,
            Expression::MemberAccess {
                object, property, ..
            } => {
                matches!(
                    property.to_ascii_lowercase().as_str(),
                    "in" | "input" | "audio_in" | "sidechain" | "sc" | "key"
                ) && Self::root_receiver_ident(object)
                    .is_some_and(|(dst_root, _)| dst_root == src_name.as_str())
            }
            _ => false,
        };
        if !is_self_audio_dest {
            return;
        }
        let line = src_loc.line.max(1);
        if self
            .diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::AudioFeedbackLoop) && d.line == line)
        {
            return;
        }
        self.diagnostics.push(
            Diagnostic::new(
                format!(
                    "AudioFeedbackLoop: `{src_name} -> {src_name}` routes a track into itself, creating a zero-delay feedback loop (SPEC.md §10)."
                ),
                line,
                src_loc.column.max(1),
                SEVERITY_ERROR,
            )
            .with_code(DiagnosticCode::AudioFeedbackLoop),
        );
    }

    pub(super) fn validate_section_header_kwargs(&mut self, n_args: &HashMap<String, Expression>) {
        for (key, val_expr) in n_args {
            let k_low = key.trim().to_ascii_lowercase();
            let vloc = val_expr.location();
            if k_low == crate::lexer::constants::KW_KIT {
                // Kit voices are tracks of the whole song; expanding a kit here would replace
                // them for every section, not only this one.
                self.emit_strict_diag(
                    "'kit:' is a song setting and cannot be set in a section header: it would replace the kit for the whole song. Set 'kit:' once at the top and change voice parameters in the section instead (e.g. 'kick.decay = 600ms') (SPEC.md §4, §8).".to_string(),
                    vloc.line,
                    vloc.column,
                    SEVERITY_ERROR,
                    None,
                    None,
                );
                continue;
            }
            if !VALID_SECTION_HEADER_KWARGS.contains(&k_low.as_str()) {
                if Self::removed_param_replacement(key).is_some() {
                    continue;
                }
                let sug = VALID_SECTION_HEADER_KWARGS
                    .iter()
                    .min_by_key(|&&c| Self::levenshtein_dist(&k_low, c))
                    .copied()
                    .unwrap_or("bpm");
                self.emit_strict_diag(
                    format!(
                        "Unknown section header argument '{key}:'; did you mean '{sug}:'? (SPEC.md §8, §12)."
                    ),
                    vloc.line,
                    vloc.column,
                    SEVERITY_ERROR,
                    Some(sug.to_string()),
                    None,
                );
                continue;
            }
            if k_low == "morph_curve"
                && let Expression::SymbolTag { tag, loc } = val_expr
            {
                let clean = tag
                    .trim()
                    .trim_start_matches(['#', ':'])
                    .to_ascii_lowercase();
                if !clean.is_empty()
                    && !VALID_SECTION_MORPH_CURVES.contains(&clean.as_str())
                    && !self.has_error_diag_at(loc)
                {
                    self.emit_strict_diag(
                        format!(
                            "Unknown section 'morph_curve:' '#{clean}'; expected #smooth, #lin, #scurve, or #linear (SPEC.md §12)."
                        ),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        Some("#smooth".to_string()),
                        None,
                    );
                }
            }
        }
    }
}
