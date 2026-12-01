//! Parameter query (`param_at_beat`) and unit/value conversion helpers for `song { }` blocks.

extern crate alloc;

use alloc::{format, string::ToString};

use crate::ast::{SongAutomationValue, SongDuration};

const MS_TO_SECS: f64 = 0.001;
const CENTS_TO_SEMITONES: f64 = 0.01;
const OCTAVES_TO_SEMITONES: f64 = 12.0;
const KHZ_TO_HZ: f64 = 1000.0;
const SILENCE_DB_LITERAL: f64 = -120.0;
const KHZ_SCALE_TOL: f64 = 1.0e-6;
const BEAT_WINDOW_EPS: f64 = 1.0e-6;
const SNAP_ENDPOINT_EPS: f64 = 1.0e-9;
const SNAP_BEAT_SHIFT: f64 = 1.0;

#[must_use]
pub(super) fn duration_to_beats(d: &SongDuration, bpb: f64, bpm: f64) -> f64 {
    match d.unit.to_ascii_lowercase().as_str() {
        "bar" | "bars" => d.value * bpb,
        "ms" => (d.value / KHZ_TO_HZ) * (bpm / 60.0),
        "s" | "sec" | "secs" => d.value * (bpm / 60.0),
        _ => d.value,
    }
}

#[must_use]
pub(super) fn db_to_linear_automation(db: f64) -> f64 {
    if db.is_finite() {
        f64::from(crate::automation_shape::db_ramp_value_to_linear(db as f32))
    } else {
        0.0
    }
}

#[must_use]
pub(super) fn explicit_db_automation_value(val: &SongAutomationValue) -> Option<f64> {
    let raw_lower = val.raw.trim().to_ascii_lowercase();
    if matches!(raw_lower.as_str(), "-inf" | "-inf.db" | "-infdb") {
        return Some(SILENCE_DB_LITERAL);
    }
    if let (Some(n), Some(u)) = (val.num, val.unit.as_deref())
        && (u.eq_ignore_ascii_case("db") || u.eq_ignore_ascii_case("dbfs"))
    {
        return Some(n);
    }
    let stripped = raw_lower
        .strip_suffix("dbfs")
        .or_else(|| raw_lower.strip_suffix("db"))?;
    parse_finite_f64(stripped.trim_end_matches('.'))
}

#[must_use]
pub(super) fn has_pitch_offset_unit(val: &SongAutomationValue) -> bool {
    if let Some(u) = val.unit.as_deref() {
        return matches!(
            u.trim().to_ascii_lowercase().as_str(),
            "st" | "semitone" | "semitones" | "cent" | "cents" | "octave" | "octaves"
        );
    }
    let raw_lower = val.raw.trim().to_ascii_lowercase();
    [
        "semitones",
        "semitone",
        "octaves",
        "octave",
        "cents",
        "cent",
        "st",
    ]
    .iter()
    .any(|suf| {
        raw_lower
            .strip_suffix(suf)
            .is_some_and(|p| parse_finite_f64(p.trim_end_matches('.')).is_some())
    })
}

#[must_use]
pub(super) fn automation_value_to_f64_for_param(
    val: &SongAutomationValue,
    param_name: &str,
) -> f64 {
    let raw_lower = val.raw.trim().to_ascii_lowercase();
    let is_lin_gain = crate::evaluator::decibels::is_linear_gain_parameter(param_name);
    if matches!(raw_lower.as_str(), "-inf" | "-inf.db" | "-infdb") {
        return if is_lin_gain { 0.0 } else { SILENCE_DB_LITERAL };
    }
    if let Some(n) = val.num {
        if let Some(ref u) = val.unit {
            if u.eq_ignore_ascii_case("ms") {
                return n * MS_TO_SECS;
            }
            if u.eq_ignore_ascii_case("cent") || u.eq_ignore_ascii_case("cents") {
                return n * CENTS_TO_SEMITONES;
            }
            if u.eq_ignore_ascii_case("octave") || u.eq_ignore_ascii_case("octaves") {
                return n * OCTAVES_TO_SEMITONES;
            }
            if u.eq_ignore_ascii_case("khz") {
                let already_scaled = parse_finite_f64(
                    raw_lower
                        .strip_suffix("khz")
                        .unwrap_or(&raw_lower)
                        .trim_end_matches('.'),
                )
                .is_some_and(|rn| (n - rn * KHZ_TO_HZ).abs() < KHZ_SCALE_TOL && rn != 0.0);
                return if already_scaled { n } else { n * KHZ_TO_HZ };
            }
            if (u.eq_ignore_ascii_case("db") || u.eq_ignore_ascii_case("dbfs")) && is_lin_gain {
                return db_to_linear_automation(n);
            }
        }
        return n;
    }
    for (suf, mult) in [
        ("octaves", OCTAVES_TO_SEMITONES),
        ("octave", OCTAVES_TO_SEMITONES),
        ("cents", CENTS_TO_SEMITONES),
        ("cent", CENTS_TO_SEMITONES),
        ("khz", KHZ_TO_HZ),
        ("hz", 1.0),
        ("ms", MS_TO_SECS),
    ] {
        if let Some(p) = raw_lower.strip_suffix(suf)
            && let Some(n) = parse_finite_f64(p.trim_end_matches('.'))
        {
            return n * mult;
        }
    }
    if let Some(p) = raw_lower
        .strip_suffix("dbfs")
        .or_else(|| raw_lower.strip_suffix("db"))
        && let Some(n) = parse_finite_f64(p.trim_end_matches('.'))
    {
        return if is_lin_gain {
            db_to_linear_automation(n)
        } else {
            n
        };
    }
    parse_finite_f64(&val.raw).unwrap_or(0.0)
}

fn parse_finite_f64(raw: &str) -> Option<f64> {
    match raw.parse::<f64>() {
        Ok(n) if n.is_finite() => Some(n),
        Ok(_) => None,
        Err(err) => {
            tracing::trace!(raw, error = %err, "Token is not a bare f64 parameter literal");
            None
        }
    }
}

#[must_use]
pub(super) fn automation_value_to_f64(val: &SongAutomationValue) -> f64 {
    automation_value_to_f64_for_param(val, "")
}

#[must_use]
pub fn map_curve_tag(tag: Option<&str>) -> &'static str {
    match tag.map(|s| s.trim_start_matches('#').to_ascii_lowercase()) {
        Some(s) if s == "lin" || s == "linear" => "linear",
        Some(s) if s == "exp" || s == "exponential" => "exponential",
        Some(s) if s == "log" || s == "logarithmic" => "log",
        Some(s) if s == "sin" || s == "sine" => "sine",
        Some(s) if s == "equal_power" || s == "equalpower" || s == "eq_power" || s == "eqpower" => {
            crate::automation_shape::CURVE_EQUAL_POWER
        }
        Some(s) if s == "ease_in" || s == "easein" => "ease_in",
        Some(s) if s == "ease_out" || s == "easeout" => "ease_out",
        Some(s) if s == "step" || s == "hold" || s == "instant" => "step",
        _ => "smooth",
    }
}

#[must_use]
fn canonical_leaf_param_name(t: &str) -> &str {
    if t.eq_ignore_ascii_case("cut")
        || t.eq_ignore_ascii_case("cutoff")
        || t.eq_ignore_ascii_case("lpf")
    {
        "cutoff"
    } else if t.eq_ignore_ascii_case("res") || t.eq_ignore_ascii_case("resonance") {
        "resonance"
    } else if t.eq_ignore_ascii_case("drv") || t.eq_ignore_ascii_case("drive") {
        "drive"
    } else if matches!(t.to_ascii_lowercase().as_str(), "vol" | "volume" | "gain") {
        "gain"
    } else if t.eq_ignore_ascii_case("thresh") || t.eq_ignore_ascii_case("threshold") {
        "threshold"
    } else {
        t
    }
}

#[must_use]
pub fn canonical_param_name(p: &str) -> alloc::borrow::Cow<'_, str> {
    let t = p.trim();
    if let Some((voice, sub)) = t.split_once('.')
        && crate::audio_engine_bridge::drum_params::is_known_drum_voice(voice)
    {
        let sub_canon = canonical_leaf_param_name(sub.trim());
        return alloc::borrow::Cow::Owned(format!(
            "{}.{sub_canon}",
            voice.trim().to_ascii_lowercase()
        ));
    }
    alloc::borrow::Cow::Borrowed(canonical_leaf_param_name(t))
}

#[must_use]
pub(super) fn parse_param_value_str(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    let lower = trimmed.to_ascii_lowercase();
    for (suf, mult) in [
        ("khz", 1000.0),
        ("hz", 1.0),
        ("db", 1.0),
        ("ms", 0.001),
        ("s", 1.0),
    ] {
        if let Some(rest) = lower.strip_suffix(suf) {
            return parse_finite_f64(rest.trim_end_matches('.')).map(|n| n * mult);
        }
    }
    parse_finite_f64(trimmed)
}

const MAX_CHAIN_QUERY_HOPS: usize = 16;
const STAGE_INDEX_SEP: char = '#';
const FILTER_TYPE_BANDPASS: f64 = 2.0;
const FILTER_TYPE_NOTCH: f64 = 3.0;
const FILTER_TYPE_TOL: f64 = 1.0e-4;

#[must_use]
fn eval_runtime_curve_at_beat(curve: &crate::runtime::types::AutomationCurve, beat: f64) -> f64 {
    let query_beat = if curve.has_orig_coords() {
        beat.clamp(curve.start_beat, curve.end_beat)
    } else if (curve.end_beat - curve.start_beat) <= BEAT_WINDOW_EPS
        || beat >= curve.end_beat - SNAP_ENDPOINT_EPS
    {
        curve.end_beat + SNAP_BEAT_SHIFT
    } else {
        beat
    };
    let (eff_from, eff_to, progress) = curve.effective_bounds_and_progress(query_beat);
    if curve.is_db {
        f64::from(
            curve
                .shape
                .value_at_db_linear_gain(eff_from, eff_to, progress),
        )
    } else {
        f64::from(curve.value_at_beat(query_beat))
    }
}

#[must_use]
fn split_query_stage_selector(selector: &str) -> Option<(&str, Option<usize>)> {
    match selector.trim().split_once(STAGE_INDEX_SEP) {
        Some((base, idx_str)) => match idx_str.trim().parse::<usize>() {
            Ok(pos) => Some((base.trim(), Some(pos))),
            Err(err) => {
                tracing::debug!(selector, error = %err, "Invalid stage index in param_at_beat");
                None
            }
        },
        None => Some((selector.trim(), None)),
    }
}

#[must_use]
fn is_inline_chain_stage_id(candidate: &str, gen_root: &str, root_id: &str) -> bool {
    let cand_lower = candidate.to_ascii_lowercase();
    let gen_lower = gen_root.to_ascii_lowercase();
    let root_lower = root_id.to_ascii_lowercase();
    cand_lower == root_lower
        || cand_lower == gen_lower
        || cand_lower == format!("{gen_lower}_filter")
        || cand_lower == format!("{root_lower}_filter")
        || candidate
            .contains(crate::evaluator::expressions::voice_and_resample::VOICE_POST_GAIN_TAG)
        || cand_lower.starts_with(&format!("{root_lower}_"))
        || cand_lower.starts_with(&format!("{gen_lower}_"))
        || candidate.rsplit_once('_').is_some_and(|(_, suffix)| {
            !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit())
        })
}

impl crate::types::CompiledGraph {
    #[must_use]
    fn collect_inline_chain_nodes(
        &self,
        root_id: &str,
        gen_root: &str,
    ) -> alloc::vec::Vec<alloc::string::String> {
        let mut chain = alloc::vec::Vec::new();
        let mut current = gen_root.to_string();
        for _ in 0..=MAX_CHAIN_QUERY_HOPS {
            if chain.iter().any(|visited| visited == &current) {
                break;
            }
            chain.push(current.clone());
            let next_opt = self
                .connections
                .iter()
                .find(|c| {
                    !c.is_modulation
                        && c.target_param.is_none()
                        && c.source_id == current
                        && !crate::types::constants::is_terminal_node(&c.target_id)
                        && !c.target_id.contains("_send_")
                        && !c.target_id.ends_with("_strip")
                        && is_inline_chain_stage_id(&c.target_id, gen_root, root_id)
                })
                .map(|c| c.target_id.clone());
            match next_opt {
                Some(next_id) => current = next_id,
                None => break,
            }
        }
        if !chain.iter().any(|n| n.eq_ignore_ascii_case(root_id)) {
            chain.push(root_id.to_string());
        }
        chain
    }

    #[must_use]
    fn match_stage_in_chain(
        &self,
        chain_nodes: &[alloc::string::String],
        gen_root: &str,
        selector: &str,
    ) -> Option<alloc::string::String> {
        let (base, index_opt) = split_query_stage_selector(selector)?;
        if base.is_empty() {
            return None;
        }
        let stage_lower = base.to_ascii_lowercase();
        let target_canon = crate::audio_engine_bridge::resolve_canonical_module(&stage_lower);
        let tag_mid = format!("_{stage_lower}_");
        let tag_end = format!("_{stage_lower}");
        let mut matches = alloc::vec::Vec::new();

        for nid in chain_nodes {
            if nid.eq_ignore_ascii_case(gen_root)
                || nid.contains(
                    crate::evaluator::expressions::voice_and_resample::VOICE_POST_GAIN_TAG,
                )
            {
                continue;
            }
            let id_lower = nid.to_ascii_lowercase();
            let id_no_digits = id_lower.trim_end_matches(|c: char| c.is_ascii_digit());
            let matches_id = id_no_digits.ends_with(&tag_mid) || id_lower.ends_with(&tag_end);
            let matches_mod = self.nodes.get(nid).is_some_and(|cfg| {
                let n_canon =
                    crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type);
                let mod_eq = n_canon.eq_ignore_ascii_case(&target_canon)
                    || (stage_lower == "lpf" && n_canon.eq_ignore_ascii_case("LowPass"))
                    || (stage_lower == "hpf" && n_canon.eq_ignore_ascii_case("HighPass"));
                if !mod_eq {
                    return false;
                }
                match stage_lower.as_str() {
                    "bpf" | "bandpass" | "band_pass" => cfg
                        .params
                        .get("filter_type")
                        .and_then(serde_json::Value::as_f64)
                        .is_some_and(|ft| (ft - FILTER_TYPE_BANDPASS).abs() < FILTER_TYPE_TOL),
                    "notch" | "bandreject" | "band_reject" => cfg
                        .params
                        .get("filter_type")
                        .and_then(serde_json::Value::as_f64)
                        .is_some_and(|ft| (ft - FILTER_TYPE_NOTCH).abs() < FILTER_TYPE_TOL),
                    _ => true,
                }
            });
            if matches_id || matches_mod {
                matches.push(nid.clone());
            }
        }

        if let Some(pos) = index_opt {
            matches.get(pos.saturating_sub(1)).cloned()
        } else {
            matches.into_iter().next()
        }
    }

    #[must_use]
    fn node_declares_query_param(&self, node_id: &str, canon_param: &str, raw_param: &str) -> bool {
        let Some(cfg) = self.nodes.get(node_id) else {
            return false;
        };
        if cfg.params.contains_key(canon_param) || cfg.params.contains_key(raw_param) {
            return true;
        }
        let canon_mod = crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type);
        if crate::audio_engine_bridge::resolve_automatable_parameter(&canon_mod, canon_param)
            .is_some()
        {
            return true;
        }
        let registry = crate::audio_engine_bridge::module_registry();
        let resolved = registry.resolve_parameter_name(&canon_mod, canon_param);
        registry
            .get_valid_parameters(&canon_mod)
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&resolved))
    }

    #[must_use]
    pub(crate) fn resolve_query_target(
        &self,
        target_id: &str,
        param_name: &str,
    ) -> Option<(
        alloc::string::String,
        alloc::string::String,
        alloc::string::String,
        bool,
    )> {
        if param_name.trim().eq_ignore_ascii_case("bpm")
            || target_id.trim().eq_ignore_ascii_case("bpm")
        {
            return Some((
                crate::types::constants::NODE_MASTER.to_string(),
                "bpm".to_string(),
                "bpm".to_string(),
                true,
            ));
        }
        let mut parts: alloc::vec::Vec<&str> = target_id
            .split('.')
            .chain(param_name.split('.'))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            return None;
        }
        let raw_leaf = parts.pop().unwrap_or(param_name).to_string();
        if parts.is_empty() {
            let canon = canonical_param_name(&raw_leaf).into_owned();
            return Some((target_id.trim().to_string(), canon, raw_leaf, false));
        }

        let root_query = parts[0];
        let root_id = if self.nodes.contains_key(root_query) {
            root_query.to_string()
        } else {
            self.nodes
                .keys()
                .find(|k| k.eq_ignore_ascii_case(root_query))
                .cloned()
                .unwrap_or_else(|| root_query.to_string())
        };
        let gen_root = crate::evaluator::routing_graph::find_root_generator(
            &root_id,
            &self.nodes,
            &self.connections,
        );
        let chain_nodes = self.collect_inline_chain_nodes(&root_id, &gen_root);

        if parts.len() == 2
            && crate::audio_engine_bridge::drum_params::is_known_drum_voice(parts[1])
            && self
                .match_stage_in_chain(&chain_nodes, &gen_root, parts[1])
                .is_none()
        {
            let is_drum = [&gen_root, &root_id].into_iter().any(|nid| {
                self.nodes.get(nid).is_some_and(|cfg| {
                    crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type)
                        == crate::types::constants::MODULE_DRUM_MACHINE
                })
            });
            if is_drum {
                let voice_param =
                    canonical_param_name(&format!("{}.{raw_leaf}", parts[1])).into_owned();
                let owner = if self.nodes.contains_key(&gen_root) {
                    gen_root
                } else {
                    root_id
                };
                return Some((owner, voice_param.clone(), voice_param, false));
            }
        }

        let canon_leaf = canonical_param_name(&raw_leaf).into_owned();
        if parts.len() >= 2 {
            let mut resolved_stage = None;
            let mut cur_prefix = root_id;
            for &stage_sel in &parts[1..] {
                if let Some(found) = self.match_stage_in_chain(&chain_nodes, &gen_root, stage_sel) {
                    cur_prefix.clone_from(&found);
                    resolved_stage = Some(found);
                } else {
                    let candidate = format!("{cur_prefix}_{stage_sel}");
                    let exists = self
                        .nodes
                        .keys()
                        .any(|k| k.eq_ignore_ascii_case(&candidate))
                        || self
                            .events
                            .iter()
                            .any(|e| e.target_id.eq_ignore_ascii_case(&candidate));
                    if exists {
                        cur_prefix.clone_from(&candidate);
                        resolved_stage = Some(candidate);
                    } else {
                        return None;
                    }
                }
            }
            return resolved_stage.map(|nid| (nid, canon_leaf, raw_leaf, false));
        }

        if canon_leaf == "gain"
            && let Some(v_gain) = chain_nodes.iter().find(|nid| {
                nid.contains(crate::evaluator::expressions::voice_and_resample::VOICE_POST_GAIN_TAG)
            })
        {
            return Some((v_gain.clone(), canon_leaf, raw_leaf, false));
        }
        if canon_leaf == "drive"
            && let Some(fx_stage) = self.find_inline_fx_drive_owner(&chain_nodes, &gen_root)
        {
            return Some((fx_stage, canon_leaf, raw_leaf, false));
        }
        if let Some(sampler_flt) =
            self.resolve_sampler_query_filter_owner(&chain_nodes, &gen_root, &canon_leaf, &raw_leaf)
        {
            return Some((sampler_flt, canon_leaf, raw_leaf, false));
        }
        if self.node_declares_query_param(&root_id, &canon_leaf, &raw_leaf) {
            return Some((root_id, canon_leaf, raw_leaf, false));
        }
        if gen_root != root_id && self.node_declares_query_param(&gen_root, &canon_leaf, &raw_leaf)
        {
            return Some((gen_root, canon_leaf, raw_leaf, false));
        }
        if let Some(stage_owner) = chain_nodes
            .iter()
            .find(|nid| self.node_declares_query_param(nid, &canon_leaf, &raw_leaf))
        {
            return Some((stage_owner.clone(), canon_leaf, raw_leaf, false));
        }
        Some((root_id, canon_leaf, raw_leaf, false))
    }

    #[must_use]
    fn resolve_sampler_query_filter_owner(
        &self,
        chain_nodes: &[alloc::string::String],
        gen_root: &str,
        canon_leaf: &str,
        raw_leaf: &str,
    ) -> Option<alloc::string::String> {
        if !matches!(canon_leaf, "cutoff" | "resonance" | "drive")
            || !self.nodes.get(gen_root).is_some_and(|cfg| {
                crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type)
                    == crate::types::constants::MODULE_SAMPLER
            })
        {
            return None;
        }
        let af_id = format!("{gen_root}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        if self.nodes.contains_key(&af_id) {
            return Some(af_id);
        }
        chain_nodes
            .iter()
            .rev()
            .find(|nid| {
                *nid != gen_root && self.node_declares_query_param(nid, canon_leaf, raw_leaf)
            })
            .cloned()
    }

    #[must_use]
    fn find_inline_fx_drive_owner(
        &self,
        chain_nodes: &[alloc::string::String],
        gen_root: &str,
    ) -> Option<alloc::string::String> {
        let auto_filter_id = format!("{gen_root}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        let registry = crate::audio_engine_bridge::module_registry();
        chain_nodes
            .iter()
            .rev()
            .find(|nid| {
                *nid != gen_root
                    && !nid.eq_ignore_ascii_case(&auto_filter_id)
                    && self.nodes.get(*nid).is_some_and(|cfg| {
                        let canon_mod =
                            crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type);
                        registry
                            .get_parameter_definition(&canon_mod, "drive")
                            .is_some_and(|d| d.name.eq_ignore_ascii_case("drive"))
                    })
            })
            .cloned()
    }

    #[must_use]
    pub(crate) fn companion_filter_counterpart(
        &self,
        resolved_node_id: &str,
        canon_param: &str,
        is_bpm: bool,
    ) -> Option<alloc::string::String> {
        if is_bpm || !matches!(canon_param, "cutoff" | "resonance" | "res" | "drive") {
            return None;
        }
        let suffix = crate::evaluator::AUTO_FILTER_SUFFIX;
        if resolved_node_id.len() > suffix.len() {
            let split_at = resolved_node_id.len() - suffix.len();
            if resolved_node_id
                .get(split_at..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
                && let Some(stem) = resolved_node_id.get(..split_at)
                && self.nodes.keys().any(|k| k.eq_ignore_ascii_case(stem))
            {
                return Some(stem.to_string());
            }
        }
        let candidate = format!("{resolved_node_id}{suffix}");
        self.nodes
            .keys()
            .any(|k| k.eq_ignore_ascii_case(&candidate))
            .then_some(candidate)
    }

    /// Evaluates the value of a parameter at a given beat position according to
    /// the precedence hierarchy: `song lane > section ramp/lock > declaration default`
    /// (`SPEC.md` §11 & §13).
    #[must_use]
    pub fn param_at_beat(&self, target_id: &str, param_name: &str, beat: f64) -> Option<f64> {
        let (resolved_node_id, canon_param, raw_leaf, is_bpm) =
            self.resolve_query_target(target_id, param_name)?;
        let companion_id =
            self.companion_filter_counterpart(&resolved_node_id, &canon_param, is_bpm);

        let mut sources = alloc::vec::Vec::new();
        let mut curves = alloc::vec::Vec::new();
        let norm_target_key = resolved_node_id.to_ascii_lowercase();
        let norm_param_key = canon_param.to_ascii_lowercase();

        for ev in &self.events {
            if ev.event_type != crate::types::constants::EVENT_AUTOMATE {
                continue;
            }
            let target_ok = if is_bpm {
                ev.target_id.eq_ignore_ascii_case("master")
                    || ev.target_id.eq_ignore_ascii_case("bpm")
                    || ev.target_id.eq_ignore_ascii_case("transport")
            } else {
                ev.target_id.eq_ignore_ascii_case(&resolved_node_id)
                    || companion_id
                        .as_deref()
                        .is_some_and(|cid| ev.target_id.eq_ignore_ascii_case(cid))
            };
            if !target_ok {
                continue;
            }
            let ev_param = ev
                .params
                .get("parameter")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let param_ok = if is_bpm {
                ev_param.eq_ignore_ascii_case("bpm")
            } else {
                canonical_param_name(ev_param).eq_ignore_ascii_case(&canon_param)
                    || (crate::audio_engine_bridge::drum_params::resolve_drum_subpad_or_pad_param(
                        ev_param,
                    )
                    .is_some_and(|ep| {
                        crate::audio_engine_bridge::drum_params::resolve_drum_subpad_or_pad_param(
                            &canon_param,
                        )
                        .as_deref()
                            == Some(ep.as_str())
                    }))
            };
            if !param_ok {
                continue;
            }
            if let Some(mut curve) = crate::runtime::types::parse_automation_event(ev) {
                let is_lane =
                    ev.params.get("source").and_then(serde_json::Value::as_str) == Some("lane");
                curve.target_id.clone_from(&norm_target_key);
                curve.parameter.clone_from(&norm_param_key);
                sources.push(is_lane);
                curves.push(curve);
            }
        }

        if !curves.is_empty() {
            crate::runtime::types::mark_superseded_automations(&mut curves);

            for curve in curves.iter().rev() {
                if beat >= curve.start_beat - BEAT_WINDOW_EPS
                    && beat <= curve.end_beat + BEAT_WINDOW_EPS
                    && beat < curve.superseded_at_beat - BEAT_WINDOW_EPS
                {
                    return Some(eval_runtime_curve_at_beat(curve, beat));
                }
            }

            let within_song_span =
                self.loop_length_beats <= 0.0 || beat <= self.loop_length_beats + BEAT_WINDOW_EPS;
            for (idx, curve) in curves.iter().enumerate().rev() {
                let is_lane = sources[idx];
                if curve.start_beat <= beat + BEAT_WINDOW_EPS
                    && curve.end_beat < beat - BEAT_WINDOW_EPS
                    && beat < curve.superseded_at_beat - BEAT_WINDOW_EPS
                    && (is_lane || within_song_span)
                {
                    return Some(eval_runtime_curve_at_beat(
                        curve,
                        curve.end_beat + SNAP_BEAT_SHIFT,
                    ));
                }
            }

            let has_started_curve = curves
                .iter()
                .any(|curve| curve.start_beat <= beat + BEAT_WINDOW_EPS);
            if !has_started_curve
                && let Some((_, earliest_lane)) = sources
                    .iter()
                    .copied()
                    .zip(curves.iter())
                    .filter(|(is_lane, _)| *is_lane)
                    .min_by(|(_, a), (_, b)| a.start_beat.total_cmp(&b.start_beat))
            {
                let pre_val = if earliest_lane.is_db {
                    f64::from(crate::automation_shape::db_ramp_value_to_linear(
                        earliest_lane.from,
                    ))
                } else {
                    f64::from(earliest_lane.from)
                };
                return Some(pre_val);
            }
        }

        if is_bpm {
            return Some(self.bpm);
        }

        self.default_node_param_at_beat(&resolved_node_id, &canon_param, &raw_leaf)
    }

    #[must_use]
    fn default_node_param_at_beat(
        &self,
        resolved_node_id: &str,
        canon_param: &str,
        raw_leaf: &str,
    ) -> Option<f64> {
        let extract_val = |v: &serde_json::Value| -> Option<f64> {
            if let Some(n) = v.as_f64() {
                return Some(n);
            }
            if let Some(s) = v.as_str() {
                return parse_param_value_str(s);
            }
            None
        };

        let cfg = self.nodes.get(resolved_node_id)?;
        let canon_mod = crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type);
        let reg_param = crate::audio_engine_bridge::resolve_parameter_name(&canon_mod, canon_param);
        cfg.params
            .get(canon_param)
            .or_else(|| cfg.params.get(raw_leaf))
            .or_else(|| cfg.params.get(&reg_param))
            .and_then(extract_val)
            .or_else(|| {
                if canon_mod == crate::types::constants::MODULE_DRUM_MACHINE
                    && let Some(subpad_val) =
                        crate::evaluator::Evaluator::drum_subpad_default_fallback(
                            &cfg.params,
                            canon_param,
                        )
                        .or_else(|| {
                            crate::evaluator::Evaluator::drum_subpad_default_fallback(
                                &cfg.params,
                                &reg_param,
                            )
                        })
                {
                    return Some(subpad_val);
                }
                let probe_key =
                    crate::audio_engine_bridge::drum_params::resolve_drum_subpad_or_pad_param(
                        canon_param,
                    )
                    .unwrap_or_else(|| reg_param.clone());
                cfg.params
                    .get(&probe_key)
                    .and_then(extract_val)
                    .or_else(|| {
                        let comp_id = self.companion_filter_counterpart(
                            resolved_node_id,
                            canon_param,
                            false,
                        )?;
                        let comp_cfg = self.nodes.get(&comp_id)?;
                        let comp_canon = crate::audio_engine_bridge::resolve_canonical_module(
                            &comp_cfg.module_type,
                        );
                        let comp_reg = crate::audio_engine_bridge::resolve_parameter_name(
                            &comp_canon,
                            canon_param,
                        );
                        comp_cfg
                            .params
                            .get(canon_param)
                            .or_else(|| comp_cfg.params.get(raw_leaf))
                            .or_else(|| comp_cfg.params.get(&comp_reg))
                            .and_then(extract_val)
                    })
                    .or_else(|| {
                        if let Some(def) = crate::audio_engine_bridge::module_registry()
                            .get_parameter_definition(&canon_mod, &probe_key)
                        {
                            return Some(match def.unit_kind() {
                                audio_engine::graph::ParamUnit::Milliseconds => {
                                    f64::from(def.default)
                                        / f64::from(
                                            audio_engine::graph::ParamUnit::MILLISECONDS_PER_SECOND,
                                        )
                                }
                                _ => f64::from(def.default),
                            });
                        }
                        crate::audio_engine_bridge::create_audio_module(&canon_mod)
                            .get_parameter(&probe_key)
                            .and_then(|v| v.as_control())
                            .map(f64::from)
                    })
            })
    }
}

impl crate::evaluator::Evaluator {
    pub(super) fn apply_section_morphs(
        &mut self,
        section_morphs: &[(f64, f64, String, f64)],
        base_section_events: &hashbrown::HashMap<String, (f64, Vec<crate::types::ScheduledEvent>)>,
        bpb: f64,
    ) {
        for &(m_start, m_beats, ref inc_sec, _inc_start) in section_morphs {
            let spec = crate::morph::MorphSpec {
                window: crate::morph::MorphWindow {
                    start_beat: m_start,
                    length_beats: m_beats,
                    bar_beats: bpb,
                },
                curve: crate::morph::MorphCurve::SCurve,
                tempo: crate::morph::MorphTempo::SONG_TEMPO,
            };
            match crate::morph::MorphPlan::new(spec) {
                Ok(plan) => {
                    if let Some((_, inc_base)) = base_section_events.get(inc_sec) {
                        let (mut outgoing, mut kept) = (Vec::new(), Vec::new());
                        for ev in self.events.drain(..) {
                            if ev.time_in_beats >= m_start - 1e-6
                                && ev.time_in_beats < m_start + m_beats - 1e-6
                            {
                                outgoing.push(ev);
                            } else {
                                kept.push(ev);
                            }
                        }
                        let incoming: Vec<crate::types::ScheduledEvent> = inc_base
                            .iter()
                            .filter(|e| e.time_in_beats < m_beats - 1e-6)
                            .map(|e| {
                                let mut c = e.clone();
                                c.time_in_beats += m_start;
                                c
                            })
                            .collect();
                        kept.extend(crate::morph::morph_events(outgoing, incoming, &plan));
                        self.events = kept;
                    }
                }
                Err(err) => {
                    tracing::debug!(section = %inc_sec, error = %err, "Skipped invalid section morph window");
                }
            }
        }
    }

    pub(super) fn finalize_song_timeline(
        &mut self,
        cursor_beat: f64,
        top_level_events: Vec<crate::types::ScheduledEvent>,
        mut new_sections: hashbrown::HashMap<String, (f64, f64)>,
    ) {
        let mut max_beat = cursor_beat;
        for e in &self.events {
            let dur = e
                .params
                .get("duration")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            max_beat = max_beat.max(e.time_in_beats + dur);
        }
        self.events.extend(top_level_events);
        self.events
            .sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
        self.current_loop_duration = max_beat;
        let mut fallback_cursor = max_beat;
        let mut extra_keys: Vec<_> = self
            .recorded_sections
            .iter()
            .filter(|(k, _)| !new_sections.contains_key(*k))
            .map(|(k, &(s, d))| (s, k.clone(), d))
            .collect();
        extra_keys.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, k, d) in extra_keys {
            new_sections.insert(k, (fallback_cursor, d));
            fallback_cursor += d;
        }
        self.recorded_sections = new_sections;
    }

    pub(super) fn resolve_song_pattern_natural_beats(
        &mut self,
        track_id: &str,
        ident: &str,
        bpb: f64,
        env: &mut crate::evaluator::Environment,
    ) -> Option<f64> {
        use crate::{
            evaluator::RuntimeValue,
            parser::patterns::{
                DEFAULT_SIXTEENTH_STEP_BEATS, StepLengthSpec, runtime_step_length_spec,
            },
        };
        const MIN_NATURAL_PATTERN_BEATS: f64 = 0.25;

        let val = env.get(ident)?.clone();
        match val {
            RuntimeValue::Array(arr) => {
                if arr.is_empty() {
                    return None;
                }
                if Self::is_chord_progression_array(&arr) {
                    let chord_dur: f64 = arr
                        .iter()
                        .map(|item| match runtime_step_length_spec(item) {
                            StepLengthSpec::Beats(b) => b,
                            StepLengthSpec::Steps(m) => m * bpb,
                        })
                        .sum();
                    Some(chord_dur.max(MIN_NATURAL_PATTERN_BEATS))
                } else {
                    let (_, step_dur) =
                        self.resolve_array_pattern_step_dur(track_id, &arr, 0.0, None, env);
                    let (_, pat_dur) = self.compute_step_durs(&arr, step_dur);
                    Some(pat_dur.max(MIN_NATURAL_PATTERN_BEATS))
                }
            }
            RuntimeValue::ParamLocked { .. } => {
                let single = alloc::vec![val];
                let (_, step_dur) =
                    self.resolve_array_pattern_step_dur(track_id, &single, 0.0, None, env);
                let (_, pat_dur) = self.compute_step_durs(&single, step_dur);
                Some(pat_dur.max(MIN_NATURAL_PATTERN_BEATS))
            }
            RuntimeValue::Pattern(rhythm) if !rhythm.is_empty() => {
                let step = DEFAULT_SIXTEENTH_STEP_BEATS / self.current_time_scale;
                Some(((rhythm.len() as f64) * step).max(MIN_NATURAL_PATTERN_BEATS))
            }
            RuntimeValue::Number(_) => Some(bpb.max(MIN_NATURAL_PATTERN_BEATS)),
            _ => None,
        }
    }

    pub(super) fn resolve_song_implicit_ramp_starts(
        &mut self,
        top_level_events: &[crate::types::ScheduledEvent],
        strip_markers: bool,
    ) {
        const KEY_IMPLICIT_FROM: &str = "implicit_from";
        const KEY_IMPLICIT_FALLBACK: &str = "implicit_fallback";
        const KEY_START_BEAT: &str = "start_beat";
        const KEY_PARAMETER: &str = "parameter";
        const KEY_FROM: &str = "from";
        const KEY_UNIT: &str = "unit";
        const UNIT_DB: &str = "db";

        let mut order: alloc::vec::Vec<(f64, u8, usize)> = alloc::vec::Vec::new();
        for (idx, ev) in top_level_events.iter().enumerate() {
            if ev.event_type == crate::types::constants::EVENT_AUTOMATE {
                let s = ev
                    .params
                    .get(KEY_START_BEAT)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(ev.time_in_beats);
                order.push((s, 0, idx));
            }
        }
        for (idx, ev) in self.events.iter().enumerate() {
            if ev.event_type == crate::types::constants::EVENT_AUTOMATE {
                let s = ev
                    .params
                    .get(KEY_START_BEAT)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(ev.time_in_beats);
                order.push((s, 1, idx));
            }
        }
        order.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });

        let mut preceding: alloc::vec::Vec<crate::types::ScheduledEvent> =
            alloc::vec::Vec::with_capacity(order.len());
        for (start_beat, kind, idx) in order {
            if kind == 0 {
                preceding.push(top_level_events[idx].clone());
                continue;
            }
            if self.events[idx]
                .params
                .get(KEY_IMPLICIT_FROM)
                .and_then(serde_json::Value::as_bool)
                == Some(true)
            {
                let target_id = self.events[idx].target_id.clone();
                if let Some(param_name) = self.events[idx]
                    .params
                    .get(KEY_PARAMETER)
                    .and_then(serde_json::Value::as_str)
                    .map(ToString::to_string)
                {
                    let fallback = self.events[idx]
                        .params
                        .get(KEY_IMPLICIT_FALLBACK)
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(0.0);
                    let is_db = self.events[idx]
                        .params
                        .get(KEY_UNIT)
                        .and_then(serde_json::Value::as_str)
                        == Some(UNIT_DB);
                    let raw_from = Self::lookup_param_value_in_events(
                        &preceding,
                        &target_id,
                        &param_name,
                        start_beat,
                        None,
                    )
                    .unwrap_or_else(|| {
                        self.lookup_node_param_fallback(&target_id, &param_name, fallback)
                    });
                    let resolved_from = if is_db {
                        crate::evaluator::methods::automation::linear_amplitude_to_db(raw_from)
                    } else {
                        raw_from
                    };
                    self.events[idx]
                        .params
                        .insert(KEY_FROM.to_string(), serde_json::Value::from(resolved_from));
                    if strip_markers {
                        self.events[idx].params.remove(KEY_IMPLICIT_FROM);
                        self.events[idx].params.remove(KEY_IMPLICIT_FALLBACK);
                    }
                }
            }
            preceding.push(self.events[idx].clone());
        }
    }
}
