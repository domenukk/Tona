//! Timeline (`song {}`, `live {}`), section header, step-lock, and unused-binding diagnostics.

mod step_seq_diag;
mod track_step_domain;

use hashbrown::{HashMap, HashSet};

use self::track_step_domain::{TrackStepDomain, is_pattern_playback_method};
use super::{
    super::{NODE_MASTER, SEVERITY_WARNING},
    Environment, Evaluator, Expression, RuntimeValue, SEVERITY_ERROR, SourceLocation, Statement,
    tag_and_lock_validation::VALID_STEP_LOCK_KEYS,
};
use crate::ast::{FollowTarget, SongClipContent, SongRow};

fn extract_symbol_tag(expr: &Expression) -> Option<(&str, &SourceLocation)> {
    match expr {
        Expression::SymbolTag { tag, loc } => {
            Some((tag.trim().trim_start_matches(['#', ':']), loc))
        }
        _ => None,
    }
}

const STEP_LEVEL_ONLY_LOCK_KEYS: &[&str] = &[
    "step_span",
    "duration",
    "dur",
    "step_dur",
    "condition",
    "relative_step",
    "relative_chromatic",
    "swing_override",
    "velocity",
    "vel",
    "gate",
    "nudge",
    "offset",
    "ratchets",
    "ratchet",
    "prob",
    "sample_offset",
    "chord_cluster",
    "polyrhythm_layers",
    "reverse",
    "bend",
    "pressure",
    "octave",
    "glide",
    "slide",
    "hold",
];
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SongClipRowKind {
    Section,
    Track,
}

struct TrackStepLockCtx<'a> {
    recv_name: &'a str,
    callee_display: &'a str,
    canonical: &'a str,
    domain: TrackStepDomain,
}

impl Evaluator {
    pub(crate) fn validate_step_lock_params(
        &mut self,
        params: &HashMap<String, Expression>,
        _env: &Environment,
    ) {
        for (k, v) in params {
            let k_low = k.to_ascii_lowercase();
            if matches!(
                k_low.as_str(),
                "step_span"
                    | "duration"
                    | "condition"
                    | "relative_step"
                    | "relative_chromatic"
                    | "swing_override"
            ) {
                continue;
            }
            if k_low == "hold" {
                let loc = v.location();
                self.emit_removed_spelling_diag(
                    "RemovedSpelling: 'hold:' step modifier is removed per SPEC.md Appendix B; use ':dur' instead.".to_string(),
                    loc.line,
                    loc.column,
                    ":2".to_string(),
                    "use ':dur'".to_string(),
                );
                continue;
            }
            let loc = v.location();
            if let Some(rep) = Self::removed_param_replacement(k) {
                self.emit_removed_spelling_diag(
                    format!(
                        "RemovedSpelling: step-lock parameter '{k}' is removed per SPEC.md Appendix B; use '{rep}' instead."
                    ),
                    loc.line,
                    loc.column,
                    rep.to_string(),
                    format!("use '{rep}'"),
                );
                continue;
            }
            let valid = VALID_STEP_LOCK_KEYS.contains(&k_low.as_str())
                || crate::audio_engine_bridge::is_valid_module_parameter(&k_low);
            if !valid {
                self.emit_strict_diag(
                    format!("Unknown step parameter lock '{k}' (SPEC.md §5.2)."),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    Some("cutoff".to_string()),
                    None,
                );
            }
        }
    }

    pub(crate) fn validate_track_step_locks_in_args(
        &mut self,
        recv_name: &str,
        inner_method: &str,
        args: &[Expression],
        env: &Environment,
    ) {
        let resolved_root = self.resolve_node_key(recv_name, env);
        let target_mod = if self.voice_configs.contains_key(resolved_root.as_ref())
            || self.voice_configs.contains_key(recv_name)
        {
            Some(("Voice".to_string(), "Voice".to_string()))
        } else if let Some(cfg) = self.nodes.get(resolved_root.as_ref()) {
            let canonical = Self::resolve_canonical_module_in_env(&cfg.module_type, env);
            Some((cfg.module_type.clone(), canonical))
        } else if crate::audio_engine_bridge::drum_params::is_known_drum_voice(recv_name) {
            Some((
                "Drum".to_string(),
                crate::types::constants::MODULE_DRUM_MACHINE.to_string(),
            ))
        } else {
            None
        };
        let Some((callee_display, canonical)) = target_mod else {
            return;
        };
        let domain = if is_pattern_playback_method(inner_method) {
            self.classify_track_step_domain(recv_name, resolved_root.as_ref(), &canonical)
        } else {
            TrackStepDomain::Unrestricted
        };
        let ctx = TrackStepLockCtx {
            recv_name,
            callee_display: &callee_display,
            canonical: &canonical,
            domain,
        };
        for arg in args {
            self.validate_track_step_locks_in_expr(&ctx, arg, env, false);
        }
    }

    fn validate_track_step_locks_in_expr(
        &mut self,
        ctx: &TrackStepLockCtx<'_>,
        expr: &Expression,
        env: &Environment,
        in_pattern_step: bool,
    ) {
        match expr {
            Expression::ArrayLiteral { elements, .. } => {
                for el in elements {
                    self.validate_track_step_locks_in_expr(ctx, el, env, true);
                }
            }
            Expression::ParamLock { target, params, .. } => {
                let is_relative_walk = params.contains_key("relative_step")
                    || params.contains_key("relative_chromatic");
                if !is_relative_walk {
                    self.validate_track_step_locks_in_expr(ctx, target, env, in_pattern_step);
                }
                for (k, v) in params {
                    let k_low = k.to_ascii_lowercase();
                    if STEP_LEVEL_ONLY_LOCK_KEYS.contains(&k_low.as_str())
                        || Self::removed_param_replacement(k).is_some()
                    {
                        continue;
                    }
                    let on_target_module = (ctx.canonical == "Voice"
                        && crate::audio_engine_bridge::instrument_params::is_valid_bridge_param_for_module(
                            "Voice", &k_low,
                        ))
                        || Self::is_valid_param_in_env(ctx.callee_display, &k_low, env)
                        || Self::is_valid_param(ctx.canonical, &k_low);
                    if on_target_module {
                        self.validate_single_named_tag_or_symbolic_arg_in_env(
                            ctx.callee_display,
                            ctx.canonical,
                            k,
                            v,
                            None,
                            Some(env),
                        );
                        self.validate_single_param_unit_and_range_opts_in_env(
                            ctx.callee_display,
                            ctx.canonical,
                            k,
                            v,
                            true,
                            Some(env),
                        );
                    }
                }
            }
            Expression::NoteLiteral { .. }
            | Expression::RomanNumeral { .. }
            | Expression::SliceTransform { .. }
            | Expression::NumberLiteral { .. }
            | Expression::SymbolTag { .. }
            | Expression::Identifier { .. }
                if in_pattern_step =>
            {
                self.validate_step_expr_for_domain(ctx.recv_name, ctx.domain, expr, env);
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } => {
                self.validate_track_step_locks_in_expr(ctx, left, env, in_pattern_step);
                let rhs_is_step = in_pattern_step && operator == "->";
                self.validate_track_step_locks_in_expr(ctx, right, env, rhs_is_step);
            }
            Expression::UnaryExpression { argument, .. }
            | Expression::Probabilistic { expr: argument, .. } => {
                self.validate_track_step_locks_in_expr(ctx, argument, env, in_pattern_step);
            }
            Expression::MemberAccess {
                object, property, ..
            } if in_pattern_step
                && matches!(property.to_ascii_lowercase().as_str(), "rev" | "reverse") =>
            {
                self.validate_track_step_locks_in_expr(ctx, object, env, true);
            }
            Expression::MethodCall {
                object,
                method,
                args,
                ..
            } => {
                let m_low = method.to_ascii_lowercase();
                let is_slice_rev = in_pattern_step && matches!(m_low.as_str(), "rev" | "reverse");
                self.validate_track_step_locks_in_expr(
                    ctx,
                    object,
                    env,
                    in_pattern_step || is_slice_rev,
                );
                let unrestricted_ctx = TrackStepLockCtx {
                    recv_name: ctx.recv_name,
                    callee_display: ctx.callee_display,
                    canonical: ctx.canonical,
                    domain: TrackStepDomain::Unrestricted,
                };
                for (arg_idx, a) in args.iter().enumerate() {
                    let arg_is_track_pattern = matches!(
                        m_low.as_str(),
                        "interleave" | "append" | "stack" | "alternate"
                    ) || (m_low == "every" && arg_idx >= 1);
                    let arg_ctx = if arg_is_track_pattern {
                        ctx
                    } else {
                        &unrestricted_ctx
                    };
                    self.validate_track_step_locks_in_expr(arg_ctx, a, env, false);
                }
            }
            Expression::FunctionCall { callee, args, .. } => {
                let preserves_pattern_domain = matches!(
                    callee.to_ascii_lowercase().as_str(),
                    "stack" | "fast" | "slow" | "speed" | "half_time" | "double_time"
                );
                let sub_ctx = if preserves_pattern_domain {
                    TrackStepLockCtx {
                        recv_name: ctx.recv_name,
                        callee_display: ctx.callee_display,
                        canonical: ctx.canonical,
                        domain: ctx.domain,
                    }
                } else {
                    TrackStepLockCtx {
                        recv_name: ctx.recv_name,
                        callee_display: ctx.callee_display,
                        canonical: ctx.canonical,
                        domain: TrackStepDomain::Unrestricted,
                    }
                };
                for a in args {
                    self.validate_track_step_locks_in_expr(&sub_ctx, a, env, false);
                }
            }
            Expression::Choose {
                choices,
                weights,
                loc,
            } => {
                self.validate_static_choose_weights_in_env(choices, weights.as_deref(), loc, env);
                let candidates =
                    Self::resolve_choose_candidate_exprs(choices, weights.as_deref(), Some(env));
                for choice in &candidates {
                    self.validate_track_step_locks_in_expr(ctx, choice, env, in_pattern_step);
                }
                for weight in weights.iter().flatten() {
                    self.validate_track_step_locks_in_expr(ctx, weight, env, false);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn validate_song_and_live_blocks(
        &mut self,
        stmts: &[Statement],
        sections: &HashSet<String>,
        env: &Environment,
    ) {
        let lower_sections: HashSet<String> =
            sections.iter().map(|s| s.to_ascii_lowercase()).collect();
        for stmt in stmts {
            match stmt {
                Statement::Song(song) => {
                    for row in &song.rows {
                        self.validate_single_song_row(row, &lower_sections, env);
                    }
                }
                Statement::Live(live) => {
                    for row in &live.rows {
                        let raw_sec = row.section.trim_start_matches(['#', ':']);
                        let clean = Self::resolve_imported_section_key(
                            &row.section,
                            |k| lower_sections.contains(k),
                            env,
                        );
                        if !clean.is_empty() && !lower_sections.contains(&clean) {
                            self.emit_strict_diag(
                                format!(
                                    "Unknown section '#{}' referenced in 'live {{ }}'.",
                                    raw_sec.to_ascii_lowercase()
                                ),
                                row.loc.line,
                                row.loc.column,
                                SEVERITY_ERROR,
                                None,
                                None,
                            );
                        }
                        if let FollowTarget::Section(ref tgt) = row.then
                            && matches!(
                                crate::evaluator::live::FollowAction::from_target(&row.then),
                                crate::evaluator::live::FollowAction::Section(_)
                            )
                        {
                            let raw_tgt = tgt.trim_start_matches(['#', ':']);
                            let clean_t = Self::resolve_imported_section_key(
                                tgt,
                                |k| lower_sections.contains(k),
                                env,
                            );
                            if !clean_t.is_empty() && !lower_sections.contains(&clean_t) {
                                self.emit_strict_diag(
                                    format!(
                                        "Unknown follow target section '#{}' in 'live {{ }}'.",
                                        raw_tgt.to_ascii_lowercase()
                                    ),
                                    row.loc.line,
                                    row.loc.column,
                                    SEVERITY_ERROR,
                                    None,
                                    None,
                                );
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn validate_song_curve_tag(&mut self, curve: &str, loc: &SourceLocation) {
        let clean = curve
            .trim()
            .trim_start_matches(['#', ':'])
            .to_ascii_lowercase();
        if clean.is_empty() {
            return;
        }
        if !matches!(
            clean.as_str(),
            "smooth"
                | "lin"
                | "linear"
                | "exp"
                | "exponential"
                | "log"
                | "logarithmic"
                | "step"
                | "hold"
                | "s_curve"
                | "cosine"
                | "sine"
                | "sin"
                | "equal_power"
                | "equalpower"
        ) {
            self.emit_strict_diag(
                format!(
                    "Unknown automation curve '#{clean}' in 'song {{ }}'; expected #smooth, #lin, #exp, #log, #sine, #step, or #equal_power."
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                Some("#smooth".to_string()),
                None,
            );
        }
    }

    fn validate_song_clip_props(
        &mut self,
        row_kind: SongClipRowKind,
        props: &[crate::ast::SongClipPropEntry],
        loc: &SourceLocation,
    ) {
        use crate::ast::SongClipProp;
        for entry in props {
            match &entry.prop {
                SongClipProp::Morph(_) if row_kind == SongClipRowKind::Track => {
                    self.emit_strict_diag(
                        "'morph:' is only allowed on section rows in 'song { }', not on track rows (SPEC.md §13.3).".to_string(),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
                SongClipProp::FadeIn { curve: Some(c), .. }
                | SongClipProp::FadeOut { curve: Some(c), .. } => {
                    self.validate_song_curve_tag(c, loc);
                }
                SongClipProp::GainDb(db_val) => {
                    self.validate_song_clip_gain_db(*db_val, loc);
                }
                SongClipProp::Warp(w) => {
                    let clean_w = w.trim().trim_start_matches(['#', ':']).to_ascii_lowercase();
                    if !clean_w.is_empty()
                        && !matches!(clean_w.as_str(), "off" | "none" | "repitch")
                        && crate::audio_engine_bridge::instrument_params::encode_warp_mode_id(
                            &clean_w,
                        )
                        .is_none()
                    {
                        self.emit_strict_diag(
                            format!(
                                "Unknown warp mode '#{clean_w}' in 'song {{ }}'; expected #beats, #complex, #complex_pro, or #off."
                            ),
                            loc.line,
                            loc.column,
                            SEVERITY_ERROR,
                            Some("#complex".to_string()),
                            None,
                        );
                    }
                }
                SongClipProp::Custom { key, val } => {
                    if Self::removed_param_replacement(key).is_some() {
                        continue;
                    }
                    if key.eq_ignore_ascii_case("transition") {
                        let clean_t = val
                            .trim()
                            .trim_start_matches(['#', ':'])
                            .to_ascii_lowercase();
                        let valid_video_trans = crate::audio_engine_bridge::wiring_and_params::resolve_video_out_tag_value(
                            "transition",
                            &clean_t,
                        )
                        .is_some();
                        let valid_sec_trans = matches!(
                            clean_t.as_str(),
                            "riser"
                                | "wash_out"
                                | "tape_stop"
                                | "filter_drop"
                                | "glitch"
                                | "impact"
                                | "none"
                                | "crossfade"
                        );
                        if !clean_t.is_empty() && !valid_video_trans && !valid_sec_trans {
                            self.emit_strict_diag(
                                format!("Unknown clip transition '#{clean_t}' in 'song {{ }} on {key}:'."),
                                loc.line,
                                loc.column,
                                SEVERITY_ERROR,
                                Some("#portal".to_string()),
                                None,
                            );
                        }
                    } else if key.eq_ignore_ascii_case("warp_markers")
                        || key.eq_ignore_ascii_case("markers")
                    {
                        let parsed = crate::evaluator::audio_clip_warp::parse_clip_warp_markers(
                            val,
                            self.bpm.max(20.0),
                        );
                        if !val.trim().is_empty() && parsed.len() < 2 {
                            self.emit_strict_diag(
                                format!(
                                    "Clip '{key}:' requires at least 2 'source->target' beat markers, got '{val}'."
                                ),
                                loc.line,
                                loc.column,
                                SEVERITY_ERROR,
                                Some("\"0->0, 4->4\"".to_string()),
                                None,
                            );
                        }
                    } else if key.eq_ignore_ascii_case("crossfade")
                        || key.eq_ignore_ascii_case("xfade")
                    {
                        let clean_c = val.trim().trim_start_matches(['#', ':']);
                        if !clean_c.is_empty()
                            && !matches!(
                                clean_c.to_ascii_lowercase().as_str(),
                                "equal_power" | "equalpower" | "xfade" | "crossfade"
                            )
                        {
                            self.validate_song_curve_tag(val, loc);
                        }
                    } else {
                        self.emit_strict_diag(
                            format!(
                                "Unknown clip property '{key}:' in 'song {{ }}' (SPEC.md §13.3)."
                            ),
                            loc.line,
                            loc.column,
                            SEVERITY_ERROR,
                            Some("dur".to_string()),
                            None,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    fn validate_single_song_row(
        &mut self,
        row: &SongRow,
        lower_sections: &HashSet<String>,
        env: &Environment,
    ) {
        match row {
            SongRow::Section(sec) => {
                let raw_sec = sec.section_name.trim_start_matches(['#', ':']);
                let clean = Self::resolve_imported_section_key(
                    &sec.section_name,
                    |k| lower_sections.contains(k),
                    env,
                );
                if !clean.is_empty() && !lower_sections.contains(&clean) {
                    self.emit_strict_diag(
                        format!(
                            "Unknown section '#{}' referenced in 'song {{ }}'.",
                            raw_sec.to_ascii_lowercase()
                        ),
                        sec.loc.line,
                        sec.loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
                self.validate_song_clip_props(SongClipRowKind::Section, &sec.props, &sec.loc);
            }
            SongRow::Track(trk) => {
                if !self.is_known_track_or_binding(&trk.track, env) {
                    let msg = Self::missing_kit_voice_diag_message(&trk.track, env).unwrap_or_else(
                        || {
                            format!(
                                "Unknown track '{}' referenced in 'song {{ }}' track row.",
                                trk.track
                            )
                        },
                    );
                    self.emit_strict_diag(
                        msg,
                        trk.loc.line,
                        trk.loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
                self.validate_song_clip_props(SongClipRowKind::Track, &trk.props, &trk.loc);
                let resolved_trk = self.resolve_imported_song_track(&trk.track, env);
                match &trk.content {
                    SongClipContent::SectionRef(sname) => {
                        let raw_s = sname.trim_start_matches(['#', ':']).to_ascii_lowercase();
                        let clean = Self::resolve_imported_section_key(
                            sname,
                            |k| lower_sections.contains(k),
                            env,
                        );
                        let is_video_track = self.nodes.get(&resolved_trk).is_some_and(|n| {
                            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                                == audio_engine::modules::names::MODULE_VIDEO_OUT
                        });
                        let is_valid_video_scene = is_video_track
                            && crate::audio_engine_bridge::wiring_and_params::resolve_video_scene_tag_id(
                                &raw_s,
                            )
                            .is_some();
                        if !clean.is_empty()
                            && !lower_sections.contains(&clean)
                            && !is_valid_video_scene
                        {
                            let msg = if is_video_track {
                                format!(
                                    "Unknown VideoOut scene or section '#{raw_s}' referenced in 'song {{ }}' track row for '{}'.",
                                    trk.track
                                )
                            } else {
                                format!(
                                    "Unknown section '#{raw_s}' referenced in 'song {{ }}' track row for '{}'.",
                                    trk.track
                                )
                            };
                            self.emit_strict_diag(
                                msg,
                                trk.loc.line,
                                trk.loc.column,
                                SEVERITY_ERROR,
                                None,
                                None,
                            );
                        }
                    }
                    SongClipContent::SceneTag(scene) => {
                        let raw_sc = scene.trim_start_matches(['#', ':']).to_ascii_lowercase();
                        let clean = Self::resolve_imported_section_key(
                            scene,
                            |k| lower_sections.contains(k),
                            env,
                        );
                        if crate::audio_engine_bridge::wiring_and_params::resolve_video_scene_tag_id(
                            &raw_sc,
                        )
                        .is_none()
                            && !lower_sections.contains(&clean)
                        {
                            self.emit_strict_diag(
                                format!("Unknown VideoOut scene '#{raw_sc}' in 'song {{ }}'."),
                                trk.loc.line,
                                trk.loc.column,
                                SEVERITY_ERROR,
                                None,
                                None,
                            );
                        }
                    }
                    SongClipContent::PatternOrFn(ident) => {
                        let clean_id = ident.trim();
                        if !clean_id.is_empty()
                            && !clean_id.eq_ignore_ascii_case("harmony")
                            && env.get(clean_id).is_none()
                            && env.get_case_insensitive(clean_id).is_none()
                            && !lower_sections.contains(&clean_id.to_ascii_lowercase())
                            && crate::audio_engine_bridge::wiring_and_params::resolve_video_scene_tag_id(
                                &clean_id.to_ascii_lowercase(),
                            )
                            .is_none()
                        {
                            self.emit_strict_diag(
                                format!(
                                    "Unknown pattern or shader '{clean_id}' referenced in 'song {{ }}' track row for '{}'.",
                                    trk.track
                                ),
                                trk.loc.line,
                                trk.loc.column,
                                SEVERITY_ERROR,
                                None,
                                None,
                            );
                        }
                    }
                    SongClipContent::AudioFile(file_path) => {
                        self.validate_audio_file_clip_target(&trk.track, file_path, &trk.loc, env);
                    }
                    SongClipContent::Rest => {}
                }
            }
            SongRow::Rest(rst) => {
                if !self.is_known_track_or_binding(&rst.track, env) {
                    self.emit_strict_diag(
                        format!(
                            "Unknown track '{}' referenced in 'song {{ }}' rest row.",
                            rst.track
                        ),
                        rst.loc.line,
                        rst.loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
            }
            SongRow::Automation(lane) => {
                let errs_before = self
                    .diagnostics
                    .iter()
                    .filter(|d| d.severity == SEVERITY_ERROR)
                    .count();
                self.validate_param_target_path(
                    &lane.target,
                    &lane.loc,
                    env,
                    "'song { }' automation lane",
                );
                let target_ok = self
                    .diagnostics
                    .iter()
                    .filter(|d| d.severity == SEVERITY_ERROR)
                    .count()
                    == errs_before;
                let is_macro_lane = Self::find_macro_def(&lane.target, env).is_some();
                for (pt_idx, pt) in lane.points.iter().enumerate() {
                    if let Some(ref c) = pt.curve {
                        self.validate_song_curve_tag(c, &lane.loc);
                    }
                    if target_ok && !is_macro_lane {
                        self.validate_song_automation_point(
                            &lane.target,
                            pt,
                            pt_idx,
                            &lane.loc,
                            env,
                        );
                    }
                }
            }
            SongRow::Marker(_) | SongRow::Loop(_) => {}
        }
    }

    pub(crate) fn validate_video_scene_content_in_section(
        &mut self,
        callee: &str,
        args: &[Expression],
        sections: &HashSet<String>,
    ) {
        let is_video_track = self.nodes.get(callee).is_some_and(|n| {
            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                == audio_engine::modules::names::MODULE_VIDEO_OUT
        });
        if !is_video_track {
            return;
        }
        if let Some(first) = args.first()
            && let Some((tag, tloc)) = extract_symbol_tag(first)
        {
            let clean = tag.to_ascii_lowercase();
            let in_sections = sections.iter().any(|s| s.eq_ignore_ascii_case(&clean));
            if !in_sections
                && crate::audio_engine_bridge::wiring_and_params::resolve_video_scene_tag_id(&clean)
                    .is_none()
            {
                self.emit_strict_diag(
                    format!("Unknown VideoOut scene '#{tag}' on '{callee}'."),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#cyberpunk_spectrum".to_string()),
                    None,
                );
            }
        }
    }

    pub(crate) fn validate_section_call_diag(
        &mut self,
        callee: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        loc: &SourceLocation,
        sections: &HashSet<String>,
    ) {
        if let Some(first) = args.first() {
            let sec_raw = match first {
                Expression::StringLiteral { value, .. } => value.as_str(),
                Expression::Identifier { name, .. } => name.as_str(),
                Expression::SymbolTag { tag, .. } => tag.as_str(),
                _ => "",
            };
            let clean_sec = sec_raw.trim_start_matches(['#', ':']);
            if tona_video::VideoPreset::ALL
                .iter()
                .any(|p| p.as_str().eq_ignore_ascii_case(clean_sec))
            {
                self.emit_strict_diag(
                    format!(
                        "Section tag '#{clean_sec}' collides with built-in VideoOut scene '#{clean_sec}' (SPEC.md §12, §15); choose a distinct section name."
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    None,
                    Some("built-in video scenes are reserved tags in song {} track rows".into()),
                );
            }
        }
        let Some(n_args) = named_args else {
            return;
        };
        if !matches!(
            callee.trim().to_ascii_lowercase().as_str(),
            "at" | "last" | "pickup"
        ) {
            self.validate_section_header_kwargs(n_args);
        }
        if let Some(te) = n_args.get("transition") {
            self.validate_section_transition_tag(te);
        }
        if let Some(ie) = n_args.get("inherit") {
            let tag = match ie {
                Expression::StringLiteral { value, .. } => value.as_str(),
                Expression::Identifier { name, .. } => name.as_str(),
                Expression::SymbolTag { tag, .. } => tag.as_str(),
                _ => "",
            };
            let clean = tag.trim_start_matches(['#', ':']);
            if !clean.is_empty() && !sections.contains(clean) {
                let sug = sections
                    .iter()
                    .min_by_key(|s| {
                        Self::levenshtein_dist(&clean.to_ascii_lowercase(), &s.to_ascii_lowercase())
                    })
                    .cloned();
                let msg = sug.as_ref().map_or_else(
                    || format!("Unknown section tag '#{clean}' in inheritance"),
                    |s| {
                        format!(
                            "Unknown section tag '#{clean}' in inheritance; did you mean '#{s}'?"
                        )
                    },
                );
                self.emit_strict_diag(
                    msg,
                    ie.location().line,
                    ie.location().column,
                    SEVERITY_ERROR,
                    sug.map(|s| format!("#{s}")),
                    None,
                );
            }
        }
    }

    pub(crate) fn validate_program_diagnostics(&mut self, stmts: &[Statement], env: &Environment) {
        let mut sections: HashSet<String> = HashSet::new();
        for k in self.section_bodies.keys() {
            sections.insert(k.clone());
        }
        for stmt in stmts {
            if let Statement::FunctionDef { name, .. } = stmt {
                sections.insert(name.clone());
            }
            if let Statement::ExpressionStatement {
                expression: Expression::FunctionCall { callee, args, .. },
                ..
            } = stmt
                && (callee == "section"
                    || crate::lexer::constants::SECTION_KEYWORDS.contains(&callee.as_str()))
                && let Some(first) = args.first()
            {
                match first {
                    Expression::StringLiteral { value, .. } => {
                        sections.insert(value.trim_start_matches('#').to_string());
                    }
                    Expression::Identifier { name, .. } => {
                        sections.insert(name.as_str().trim_start_matches('#').to_string());
                    }
                    Expression::SymbolTag { tag, .. } => {
                        sections.insert(tag.trim_start_matches('#').to_string());
                    }
                    _ => {}
                }
            }
        }
        for cfg in self.nodes.values_mut() {
            if crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type)
                .eq_ignore_ascii_case("Convolution")
                && !cfg
                    .params
                    .contains_key(crate::types::constants::PARAM_PLUGIN_PATH)
                && let Some(ir_str) = cfg
                    .params
                    .get("ir")
                    .or_else(|| cfg.params.get("ir_path"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            {
                cfg.params.insert(
                    crate::types::constants::PARAM_PLUGIN_PATH.to_string(),
                    serde_json::Value::String(ir_str),
                );
            }
        }
        let diag_env = Self::build_diag_env_with_active_kits(stmts, env);
        for stmt in stmts {
            self.validate_statement_diagnostics(stmt, &diag_env, &sections, false);
        }
        self.validate_song_and_live_blocks(stmts, &sections, &diag_env);
        self.validate_unused_bindings(stmts, env);
        self.validate_unconnected_modulators(stmts);
        let node_types: Vec<String> = self
            .nodes
            .iter()
            .filter(|(id, _)| *id != NODE_MASTER)
            .map(|(_, config)| config.module_type.clone())
            .collect();
        let reported_messages: HashSet<String> = self
            .diagnostics
            .iter()
            .map(|d| d.message.to_string())
            .collect();
        for m_type in node_types {
            if !crate::audio_engine_bridge::is_known_audio_module(&m_type)
                && !Self::is_known_ctor(&m_type, env)
            {
                let sug = crate::audio_engine_bridge::closest_module_name(&m_type);
                let message =
                    crate::audio_engine_bridge::unknown_module_message(&m_type, sug.as_deref());
                if !reported_messages.contains(&message) {
                    self.emit_strict_diag(message, 1, 1, SEVERITY_ERROR, sug, None);
                }
            }
        }
        let mut seen = HashSet::new();
        self.diagnostics
            .retain(|d| seen.insert((d.line, d.column, d.message.clone(), d.severity.clone())));
    }

    pub(crate) fn validate_unused_bindings(&mut self, stmts: &[Statement], env: &Environment) {
        let has_song_activity = !self.events.is_empty()
            || !self.recorded_sections.is_empty()
            || !self.explicitly_routed_sources.is_empty();
        let mut mix_referenced = HashSet::new();
        if let Some(ref mix) = self.mix_block {
            for row in &mix.rows {
                mix_referenced.insert(row.target.clone());
                for send in row.sends() {
                    mix_referenced.insert(send.bus.clone());
                }
            }
        }
        for stmt in stmts {
            let Statement::Declaration {
                kind, name, loc, ..
            } = stmt
            else {
                continue;
            };
            if name.starts_with('_')
                || kind.starts_with("allow_unused:")
                || kind == "kit_voice"
                || matches!(
                    name.to_ascii_lowercase().as_str(),
                    "out" | "master" | "limiter_ceiling" | "tuning" | "a4_hz"
                )
            {
                continue;
            }
            if env.is_binding_read(name) || mix_referenced.contains(name) {
                continue;
            }
            let is_node_binding = matches!(
                env.values().get(name.as_str()),
                Some(RuntimeValue::NodeRef(_))
            ) || self.nodes.contains_key(name.as_str());
            if is_node_binding {
                if !has_song_activity {
                    continue;
                }
                let prefix = format!("{name}_");
                let used_in_events = self
                    .events
                    .iter()
                    .any(|ev| ev.target_id == *name || ev.target_id.starts_with(&prefix));
                let used_in_routing = self.explicitly_routed_sources.contains(name.as_str())
                    || self.connections.iter().any(|c| {
                        c.target_id == *name
                            || (c.source_id == *name
                                && !crate::types::constants::is_terminal_node(&c.target_id))
                    });
                if used_in_events || used_in_routing {
                    continue;
                }
            }
            let line = if loc.line > 0 { loc.line } else { 1 };
            let col = if loc.column > 0 { loc.column } else { 1 };
            self.emit_strict_diag(
                format!("unused binding '{name}' (declared at line {line})"),
                line,
                col,
                SEVERITY_WARNING,
                Some(format!("_{name}")),
                Some(format!(
                    "prefix with '_{name}' or remove the unused declaration"
                )),
            );
        }
    }
}
