//! Deterministic mix processing-budget lints (`W012`–`W015`).

use alloc::{
    collections::{BTreeMap, BTreeSet},
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;
use serde::{Deserialize, Serialize};

use super::{
    AudioAnalyzer,
    limiter_load::{GraphAudioTopology, MixLintCode},
};
use crate::{
    audio_engine_bridge::resolve_canonical_module,
    types::{
        AudioConnection, AudioNodeConfig, CompiledGraph,
        constants::{
            MODULE_COMPRESSOR, MODULE_EQ, MODULE_MASTER_BUS, MODULE_MIXER, NODE_MASTER,
            PARAM_BYPASS, PARAM_CUTOFF, PARAM_GAIN, is_terminal_node,
        },
    },
};

/// `W008`: Dynamics processor named as sidechain/ducker without a sidechain key trigger.
pub const WARN_UNKEYED_SIDECHAIN: &str = "W008";
/// `W009`: `LadderFilter` (default low-pass) with `cutoff <= 45 Hz` named as high-pass filter.
pub const WARN_INVERTED_HPF_LADDER: &str = "W009";
/// `W010`: Effect node receives incoming audio but has no outgoing audio route.
pub const WARN_DANGLING_EFFECT_NODE: &str = "W010";
/// `W012`: Directed audio path traverses `>= 2` explicit brickwall limiter stages in series.
pub const WARN_SERIAL_BRICKWALL_LIMITERS: &str = "W012";
/// `W013`: Stacked enclosure-band (`2.5–3.3 kHz`) peaking/notch cuts across the mix or along a path.
pub const WARN_STACKED_ENCLOSURE_NOTCHES: &str = "W013";
/// `W014`: `StereoImager` with `width > 1.65` on a multi-source bus or master path.
pub const WARN_EXCESSIVE_BUS_STEREO_WIDTH: &str = "W014";
/// `W015`: Custom upstream mastering dynamics + limiter/clipper stack feeding an active `MasterBus`.
pub const WARN_DOUBLE_MASTERING_INTO_MASTER_BUS: &str = "W015";

pub(super) const MODULE_LIMITER: &str = "Limiter";
pub(super) const MODULE_TRUE_PEAK_MAXIMIZER: &str = "TruePeakMaximizer";
const MODULE_SOFT_CLIPPER: &str = "SoftClipper";
const MODULE_UPWARD_COMPRESSOR: &str = "UpwardCompressor";
const MODULE_MULTIBAND_COMP: &str = "MultibandComp";
const MODULE_MULTIBAND_COMPRESSOR: &str = "MultibandCompressor";
const MODULE_LINEAR_PHASE_EQ: &str = "LinearPhaseEq";
const MODULE_DYNAMIC_EQ: &str = "DynamicEq";
const MODULE_FILTER_SELECTION: &str = "FilterSelection";
const MODULE_ZDF_FILTER: &str = "ZdfFilter";
const MODULE_NOTCH: &str = "Notch";
const MODULE_STEREO_IMAGER: &str = "StereoImager";
const MODULE_TRACK_BUS: &str = "TrackBus";
const MODULE_BUS: &str = "Bus";
const MODULE_DJ_MIXER: &str = "DjMixer";
const MODULE_LFO: &str = "Lfo";
const MODULE_ENVELOPE: &str = "Envelope";
const MODULE_MOD_MAP: &str = "ModMap";
const MODULE_AUDIO_FOLLOWER: &str = "AudioFollower";

pub(super) const PORT_SIDECHAIN: &str = "sidechain";
pub(super) const PORT_SC_SHORT: &str = "sc";
const NODE_AUTOMIX: &str = "__automix";
pub(super) const NODE_MASTER_ALIAS: &str = "master";
const MASTERING_RAW_TAG: &str = "raw";

const KEY_WIDTH: &str = "width";
const KEY_WID: &str = "wid";
const KEY_STEREO: &str = "stereo";
const KEY_PRESET: &str = "preset";
const KEY_STYLE: &str = "style";
pub(super) const KEY_LOUDNESS_OFF: &str = "loudness_off";
const KEY_LOUDNESS_BYPASS: &str = "loudness_bypass";
const KEY_COMP_OFF: &str = "comp_off";
const KEY_COMP_RATIO: &str = "comp_ratio";
const KEY_EQ_OFF: &str = "eq_off";
const KEY_FILTER_TYPE: &str = "filter_type";
const KEY_MODE: &str = "mode";
const KEY_TYPE: &str = "type";
const KEY_FREQ: &str = "freq";
const KEY_FREQUENCY: &str = "frequency";
const KEY_BUS_MEMBERS: &str = "bus_members";

pub(super) const BYPASS_ACTIVE_THRESHOLD: f64 = 0.5;
const MIN_SERIAL_LIMITERS: usize = 2;
const ENCLOSURE_NOTCH_MIN_HZ: f64 = 2_500.0;
const ENCLOSURE_NOTCH_MAX_HZ: f64 = 3_300.0;
const ENCLOSURE_NOTCH_MAX_GAIN_DB: f64 = -2.0;
const MIN_GRAPH_ENCLOSURE_NOTCHES: usize = 3;
const MIN_PATH_ENCLOSURE_NOTCHES: usize = 2;
const DEFAULT_EQ_PEAK1_HZ: f64 = 500.0;
const DEFAULT_EQ_PEAK2_HZ: f64 = 2_000.0;
const DEFAULT_MASTER_EQ_PEAK1_HZ: f64 = 320.0;
const DEFAULT_MASTER_EQ_PEAK2_HZ: f64 = 4_000.0;
const WARM_MASTER_EQ_PEAK2_HZ: f64 = 3_200.0;
const NOTCH_FILTER_TYPE_ID: f64 = 3.0;
const FILTER_ID_TOL: f64 = 0.05;
const MAX_SAFE_BUS_STEREO_WIDTH: f64 = 1.65;
const MIN_MULTI_SOURCE_GENERATORS: usize = 2;
const DEFAULT_PRESET_ID: i32 = 0;
const CLUB_PRESET_ID: i32 = 1;
const WARM_PRESET_ID: i32 = 2;
const DYNAMIC_PRESET_ID: i32 = 3;
const CINEMATIC_PRESET_ID: i32 = 4;
const TRANSPARENT_PRESET_ID: i32 = 5;
const DEFAULT_MASTER_COMP_RATIO: f64 = 1.5;
const ACTIVE_MASTER_COMP_MIN_RATIO: f64 = 1.05;
const STAGE_BYPASSED_F64: f64 = 1.0;
pub(super) const ZERO_F64: f64 = 0.0;
const ZERO_CUTS: usize = 0;

/// Owned mix processing-budget warning (`W012`–`W015`) stored on [`super::AudioAnalysisReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixLintWarning {
    /// Diagnostic warning code (`"W012"` .. `"W015"`).
    pub code: String,
    /// Human-readable explanation of the processing-budget violation.
    pub message: String,
    /// Actionable recommendation to fix the issue.
    pub recommendation: String,
}

#[must_use]
pub(super) fn node_is_bypassed(node: &AudioNodeConfig) -> bool {
    node.params.get(PARAM_BYPASS).is_some_and(|v| {
        v.as_bool() == Some(true) || v.as_f64().is_some_and(|n| n >= BYPASS_ACTIVE_THRESHOLD)
    })
}

#[must_use]
pub(super) fn is_program_audio_edge(conn: &AudioConnection) -> bool {
    !conn.is_modulation
        && !matches!(
            conn.target_param.as_deref(),
            Some(PORT_SIDECHAIN | PORT_SC_SHORT)
        )
}

#[must_use]
pub(super) fn is_brickwall_limiter_module(canonical: &str) -> bool {
    matches!(canonical, MODULE_LIMITER | MODULE_TRUE_PEAK_MAXIMIZER)
}

#[must_use]
fn is_ceiling_or_clipper_module(canonical: &str) -> bool {
    matches!(
        canonical,
        MODULE_LIMITER | MODULE_TRUE_PEAK_MAXIMIZER | MODULE_SOFT_CLIPPER
    )
}

#[must_use]
fn is_bus_or_mixer_node(id: &str, canonical: &str, node: &AudioNodeConfig) -> bool {
    id == NODE_AUTOMIX
        || is_terminal_node(id)
        || node.params.contains_key(KEY_BUS_MEMBERS)
        || matches!(
            canonical,
            MODULE_BUS | MODULE_TRACK_BUS | MODULE_MIXER | MODULE_DJ_MIXER | MODULE_MASTER_BUS
        )
}

#[must_use]
fn is_control_only_module(canonical: &str) -> bool {
    matches!(
        canonical,
        MODULE_LFO | MODULE_ENVELOPE | MODULE_MOD_MAP | MODULE_AUDIO_FOLLOWER
    )
}

#[must_use]
fn find_serial_limiter_chain(topo: &GraphAudioTopology<'_>) -> Option<Vec<String>> {
    fn dfs(
        node_id: &str,
        topo: &GraphAudioTopology<'_>,
        visiting: &mut BTreeSet<String>,
        memo: &mut BTreeMap<String, Vec<String>>,
    ) -> Vec<String> {
        if let Some(cached) = memo.get(node_id) {
            return cached.clone();
        }
        if !visiting.insert(node_id.to_string()) {
            return Vec::new();
        }
        let is_lim = topo
            .active_node(node_id)
            .is_some_and(|(_, canon)| is_brickwall_limiter_module(canon));
        let mut best_tail: Vec<String> = Vec::new();
        if let Some(children) = topo.outgoing.get(node_id) {
            for child in children {
                let cand = dfs(child, topo, visiting, memo);
                if cand.len() > best_tail.len() {
                    best_tail = cand;
                }
            }
        }
        visiting.remove(node_id);
        let mut chain = Vec::new();
        if is_lim {
            chain.push(node_id.to_string());
        }
        chain.extend(best_tail);
        memo.insert(node_id.to_string(), chain.clone());
        chain
    }

    let mut memo = BTreeMap::new();
    let mut visiting = BTreeSet::new();
    let mut best: Vec<String> = Vec::new();
    for id in topo.canonical_by_id.keys() {
        let chain = dfs(id, topo, &mut visiting, &mut memo);
        if chain.len() > best.len() {
            best = chain;
        }
    }
    (best.len() >= MIN_SERIAL_LIMITERS).then_some(best)
}

#[must_use]
fn first_param_f64(params: &HashMap<String, serde_json::Value>, keys: &[&str]) -> Option<f64> {
    keys.iter()
        .find_map(|k| params.get(*k).and_then(serde_json::Value::as_f64))
}

#[must_use]
fn is_enclosure_cut(freq_hz: f64, gain_db: f64) -> bool {
    (ENCLOSURE_NOTCH_MIN_HZ..=ENCLOSURE_NOTCH_MAX_HZ).contains(&freq_hz)
        && gain_db <= ENCLOSURE_NOTCH_MAX_GAIN_DB
}

#[must_use]
fn count_node_enclosure_notches(node: &AudioNodeConfig, canonical: &str) -> usize {
    let p = &node.params;
    if matches!(
        canonical,
        MODULE_EQ | MODULE_LINEAR_PHASE_EQ | MODULE_DYNAMIC_EQ
    ) {
        let mut cuts = ZERO_CUTS;
        if let Some(g1) = first_param_f64(p, &["peak1_gain", "mid_gain", "mid", "low_mid_gain"]) {
            let f1 = first_param_f64(p, &["peak1_freq", "mid_freq", "low_mid_freq"])
                .unwrap_or(DEFAULT_EQ_PEAK1_HZ);
            cuts += usize::from(is_enclosure_cut(f1, g1));
        }
        if let Some(g2) = first_param_f64(p, &["peak2_gain", "high_mid_gain", "high_mid"]) {
            let f2 =
                first_param_f64(p, &["peak2_freq", "high_mid_freq"]).unwrap_or(DEFAULT_EQ_PEAK2_HZ);
            cuts += usize::from(is_enclosure_cut(f2, g2));
        }
        for idx in 1..=8_usize {
            if let (Some(f), Some(g)) = (
                p.get(&format!("band{idx}_freq"))
                    .and_then(serde_json::Value::as_f64),
                p.get(&format!("band{idx}_gain"))
                    .and_then(serde_json::Value::as_f64),
            ) {
                cuts += usize::from(is_enclosure_cut(f, g));
            }
        }
        for idx in 3..=4_usize {
            if let (Some(f), Some(g)) = (
                p.get(&format!("peak{idx}_freq"))
                    .and_then(serde_json::Value::as_f64),
                p.get(&format!("peak{idx}_gain"))
                    .and_then(serde_json::Value::as_f64),
            ) {
                cuts += usize::from(is_enclosure_cut(f, g));
            }
        }
        if cuts == ZERO_CUTS
            && let (Some(f), Some(g)) = (
                first_param_f64(p, &[KEY_FREQ, KEY_FREQUENCY, PARAM_CUTOFF]),
                first_param_f64(p, &[PARAM_GAIN]),
            )
        {
            cuts += usize::from(is_enclosure_cut(f, g));
        }
        return cuts;
    }
    if canonical == MODULE_MASTER_BUS {
        if first_param_f64(p, &[KEY_EQ_OFF]).unwrap_or(ZERO_F64) >= BYPASS_ACTIVE_THRESHOLD {
            return ZERO_CUTS;
        }
        let mut cuts = ZERO_CUTS;
        if let Some(g1) = first_param_f64(p, &["eq_peak1_gain", "eq_mid_gain"]) {
            let f1 = first_param_f64(p, &["eq_peak1_freq", "eq_mid_freq"])
                .unwrap_or(DEFAULT_MASTER_EQ_PEAK1_HZ);
            cuts += usize::from(is_enclosure_cut(f1, g1));
        }
        if let Some(g2) = first_param_f64(p, &["eq_peak2_gain"]) {
            let default_p2 = if master_bus_preset_id(node) == WARM_PRESET_ID {
                WARM_MASTER_EQ_PEAK2_HZ
            } else {
                DEFAULT_MASTER_EQ_PEAK2_HZ
            };
            let f2 = first_param_f64(p, &["eq_peak2_freq"]).unwrap_or(default_p2);
            cuts += usize::from(is_enclosure_cut(f2, g2));
        }
        return cuts;
    }
    let is_notch = canonical == MODULE_NOTCH
        || (matches!(canonical, MODULE_ZDF_FILTER | MODULE_FILTER_SELECTION)
            && [KEY_FILTER_TYPE, KEY_MODE, KEY_TYPE].iter().any(|k| {
                p.get(*k).is_some_and(|v| {
                    v.as_f64()
                        .is_some_and(|n| (n - NOTCH_FILTER_TYPE_ID).abs() < FILTER_ID_TOL)
                        || v.as_str().is_some_and(|s| {
                            s.trim()
                                .trim_start_matches('#')
                                .eq_ignore_ascii_case("notch")
                        })
                })
            }));
    usize::from(
        is_notch
            && first_param_f64(p, &[PARAM_CUTOFF, KEY_FREQ, KEY_FREQUENCY])
                .is_some_and(|f| (ENCLOSURE_NOTCH_MIN_HZ..=ENCLOSURE_NOTCH_MAX_HZ).contains(&f)),
    )
}

#[must_use]
fn max_enclosure_path_cuts(
    node_id: &str,
    topo: &GraphAudioTopology<'_>,
    cuts_by_node: &BTreeMap<String, usize>,
    terminal_extra: usize,
    visiting: &mut BTreeSet<String>,
    memo: &mut BTreeMap<String, usize>,
) -> usize {
    if let Some(&c) = memo.get(node_id) {
        return c;
    }
    if !visiting.insert(node_id.to_string()) {
        return ZERO_CUTS;
    }
    let own = cuts_by_node.get(node_id).copied().unwrap_or(ZERO_CUTS)
        + usize::from(node_id == NODE_MASTER) * terminal_extra;
    let mut best_child = ZERO_CUTS;
    if let Some(children) = topo.outgoing.get(node_id) {
        for child in children {
            best_child = best_child.max(max_enclosure_path_cuts(
                child,
                topo,
                cuts_by_node,
                terminal_extra,
                visiting,
                memo,
            ));
        }
    }
    visiting.remove(node_id);
    let res = own + best_child;
    memo.insert(node_id.to_string(), res);
    res
}

#[must_use]
fn check_stacked_enclosure_notches(topo: &GraphAudioTopology<'_>) -> Option<MixLintWarning> {
    let mut cuts_by_node: BTreeMap<String, usize> = BTreeMap::new();
    let mut cut_node_names = Vec::new();
    let mut total_cuts = ZERO_CUTS;
    for id in topo.canonical_by_id.keys() {
        if let Some((node, canon)) = topo.active_node(id) {
            let count = count_node_enclosure_notches(node, canon);
            if count > ZERO_CUTS {
                cuts_by_node.insert(id.clone(), count);
                cut_node_names.push(id.clone());
                total_cuts += count;
            }
        }
    }
    if total_cuts == ZERO_CUTS {
        return None;
    }
    let terminal_extra = if cuts_by_node.contains_key(NODE_MASTER) {
        ZERO_CUTS
    } else {
        cuts_by_node
            .get(NODE_MASTER_ALIAS)
            .copied()
            .unwrap_or(ZERO_CUTS)
    };

    let mut memo = BTreeMap::new();
    let mut visiting = BTreeSet::new();
    let mut max_serial = ZERO_CUTS;
    for id in topo.canonical_by_id.keys() {
        max_serial = max_serial.max(max_enclosure_path_cuts(
            id,
            topo,
            &cuts_by_node,
            terminal_extra,
            &mut visiting,
            &mut memo,
        ));
    }
    (total_cuts >= MIN_GRAPH_ENCLOSURE_NOTCHES || max_serial >= MIN_PATH_ENCLOSURE_NOTCHES).then(
        || MixLintWarning {
            code: WARN_STACKED_ENCLOSURE_NOTCHES.to_string(),
            message: format!(
                "Detected {total_cuts} peaking/notch cuts (<= {ENCLOSURE_NOTCH_MAX_GAIN_DB:.1} dB) in the 2.5-3.3 kHz presence band ({max_serial} in series) across [{}], hollowing out fundamental midrange clarity.",
                cut_node_names.join(", ")
            ),
            recommendation: MixLintCode::StackedEnclosureNotches
                .metadata()
                .remediation
                .to_string(),
        },
    )
}

#[must_use]
fn check_excessive_bus_stereo_width(topo: &GraphAudioTopology<'_>) -> Vec<MixLintWarning> {
    let mut warnings = Vec::new();
    for (id, canon) in &topo.canonical_by_id {
        if canon != MODULE_STEREO_IMAGER {
            continue;
        }
        let Some((node, _)) = topo.active_node(id) else {
            continue;
        };
        let Some(width) = first_param_f64(&node.params, &[KEY_WIDTH, KEY_WID, KEY_STEREO]) else {
            continue;
        };
        if width <= MAX_SAFE_BUS_STEREO_WIDTH {
            continue;
        }
        let ancestors = topo.upstream_ancestors(id);
        let has_bus_ancestor = ancestors.iter().any(|anc_id| {
            topo.graph.nodes.get(anc_id).is_some_and(|anc_node| {
                let anc_canon = topo.canonical_by_id.get(anc_id).map_or("", String::as_str);
                is_bus_or_mixer_node(anc_id, anc_canon, anc_node)
            })
        });
        let upstream_generators = ancestors
            .iter()
            .filter(|anc_id| {
                let no_audio_in = topo.incoming.get(*anc_id).is_none_or(Vec::is_empty);
                let anc_canon = topo.canonical_by_id.get(*anc_id).map_or("", String::as_str);
                no_audio_in && !is_control_only_module(anc_canon)
            })
            .count();
        if id.to_ascii_lowercase().starts_with(NODE_MASTER_ALIAS)
            || is_terminal_node(id)
            || has_bus_ancestor
            || upstream_generators >= MIN_MULTI_SOURCE_GENERATORS
        {
            warnings.push(MixLintWarning {
                code: WARN_EXCESSIVE_BUS_STEREO_WIDTH.to_string(),
                message: format!(
                    "StereoImager node '{id}' sets width={width:.2} (> {MAX_SAFE_BUS_STEREO_WIDTH:.2}) on a multi-source bus or master path, risking mono fold-down cancellation."
                ),
                recommendation: MixLintCode::ExcessiveBusStereoWidth
                    .metadata()
                    .remediation
                    .to_string(),
            });
        }
    }
    warnings
}

#[must_use]
fn master_bus_preset_id(node: &AudioNodeConfig) -> i32 {
    for key in [KEY_PRESET, KEY_STYLE] {
        let Some(val) = node.params.get(key) else {
            continue;
        };
        if let Some(n) = val.as_f64() {
            return n.round() as i32;
        }
        if let Some(s) = val.as_str() {
            let tag = s.trim().trim_start_matches(['#', ':']).to_ascii_lowercase();
            return match tag.as_str() {
                "club" | "edm" | "dance" | "electronic" => CLUB_PRESET_ID,
                "warm" | "analog" | "vintage" | "retro" => WARM_PRESET_ID,
                "dynamic" | "acoustic" | "classical" | "jazz" | "folk" => DYNAMIC_PRESET_ID,
                "cinematic" | "wide" | "ambient" | "soundtrack" => CINEMATIC_PRESET_ID,
                "transparent" | "flat" | "clean" | "reference" | "neutral" => TRANSPARENT_PRESET_ID,
                _ => DEFAULT_PRESET_ID,
            };
        }
    }
    DEFAULT_PRESET_ID
}

#[must_use]
fn master_bus_preset_enables_loudness(preset_id: i32) -> bool {
    (CLUB_PRESET_ID..=CINEMATIC_PRESET_ID).contains(&preset_id)
}

#[must_use]
fn terminal_master_bus_dynamics_active(topo: &GraphAudioTopology<'_>) -> bool {
    if topo
        .graph
        .mastering_target()
        .is_some_and(|t| t.eq_ignore_ascii_case(MASTERING_RAW_TAG))
    {
        return false;
    }
    let master_nodes: Vec<(&String, &AudioNodeConfig)> = topo
        .graph
        .nodes
        .iter()
        .filter(|(id, _)| {
            is_terminal_node(id)
                || topo
                    .canonical_by_id
                    .get(*id)
                    .is_some_and(|c| c == MODULE_MASTER_BUS)
        })
        .collect();
    if master_nodes.is_empty() {
        return topo
            .graph
            .connections
            .iter()
            .any(|c| is_program_audio_edge(c) && is_terminal_node(&c.target_id));
    }
    for (_, mb_node) in &master_nodes {
        if resolve_canonical_module(&mb_node.module_type) != MODULE_MASTER_BUS {
            continue;
        }
        let preset_id = master_bus_preset_id(mb_node);
        let default_loudness_off = if master_bus_preset_enables_loudness(preset_id) {
            ZERO_F64
        } else {
            STAGE_BYPASSED_F64
        };
        let loudness_off =
            first_param_f64(&mb_node.params, &[KEY_LOUDNESS_OFF, KEY_LOUDNESS_BYPASS])
                .unwrap_or(default_loudness_off);
        if node_is_bypassed(mb_node)
            || (preset_id == TRANSPARENT_PRESET_ID && loudness_off >= BYPASS_ACTIVE_THRESHOLD)
        {
            return false;
        }
        let comp_off = first_param_f64(&mb_node.params, &[KEY_COMP_OFF]).unwrap_or(ZERO_F64);
        let comp_ratio = first_param_f64(&mb_node.params, &[KEY_COMP_RATIO])
            .unwrap_or(DEFAULT_MASTER_COMP_RATIO);
        if loudness_off >= BYPASS_ACTIVE_THRESHOLD
            && (comp_off >= BYPASS_ACTIVE_THRESHOLD || comp_ratio <= ACTIVE_MASTER_COMP_MIN_RATIO)
        {
            return false;
        }
    }
    true
}

#[must_use]
fn find_mastering_pair<'a>(
    node_id: &'a str,
    topo: &'a GraphAudioTopology<'a>,
    terminals: &BTreeSet<String>,
    seen: (Option<&'a str>, Option<&'a str>),
    visiting: &mut BTreeSet<String>,
) -> Option<(String, String)> {
    if terminals.contains(node_id)
        && let (Some(c), Some(l)) = seen
    {
        return Some((c.to_string(), l.to_string()));
    }
    if !visiting.insert(node_id.to_string()) {
        return None;
    }
    let (mut next_c, mut next_l) = seen;
    if !terminals.contains(node_id)
        && let Some((_, canon)) = topo.active_node(node_id)
    {
        let is_comp = matches!(canon, MODULE_MULTIBAND_COMP | MODULE_MULTIBAND_COMPRESSOR)
            || (matches!(canon, MODULE_COMPRESSOR | MODULE_UPWARD_COMPRESSOR)
                && !topo.has_sidechain_key(node_id));
        if next_c.is_none() && is_comp {
            next_c = Some(node_id);
        }
        if next_l.is_none() && is_ceiling_or_clipper_module(canon) {
            next_l = Some(node_id);
        }
    }
    let mut found = None;
    if let Some(children) = topo.outgoing.get(node_id) {
        for child in children {
            if let Some(pair) =
                find_mastering_pair(child, topo, terminals, (next_c, next_l), visiting)
            {
                found = Some(pair);
                break;
            }
        }
    }
    visiting.remove(node_id);
    found
}

#[must_use]
fn check_double_mastering_into_master_bus(topo: &GraphAudioTopology<'_>) -> Option<MixLintWarning> {
    if !terminal_master_bus_dynamics_active(topo) {
        return None;
    }
    let terminals: BTreeSet<String> = topo
        .graph
        .nodes
        .keys()
        .filter(|id| {
            is_terminal_node(id)
                || topo
                    .canonical_by_id
                    .get(*id)
                    .is_some_and(|c| c == MODULE_MASTER_BUS)
        })
        .cloned()
        .chain(
            topo.graph
                .connections
                .iter()
                .filter(|c| is_program_audio_edge(c) && is_terminal_node(&c.target_id))
                .map(|c| c.target_id.clone()),
        )
        .collect();

    let mut visiting = BTreeSet::new();
    for start_id in topo.canonical_by_id.keys() {
        if let Some((comp_id, ceil_id)) =
            find_mastering_pair(start_id, topo, &terminals, (None, None), &mut visiting)
        {
            return Some(MixLintWarning {
                code: WARN_DOUBLE_MASTERING_INTO_MASTER_BUS.to_string(),
                message: format!(
                    "Upstream mastering dynamics stack ('{comp_id}' + '{ceil_id}') feeds into an active MasterBus whose internal compressor/loudness stages are still enabled."
                ),
                recommendation: MixLintCode::DoubleMasteringIntoMasterBus
                    .metadata()
                    .remediation
                    .to_string(),
            });
        }
    }
    None
}

impl AudioAnalyzer {
    /// Inspects the compiled graph for mix processing-budget anti-patterns (`W012`–`W015`).
    #[must_use]
    pub fn lint_processing_budget(graph: &CompiledGraph) -> Vec<MixLintWarning> {
        let topo = GraphAudioTopology::from_graph(graph);
        let mut warnings = Vec::new();
        if let Some(chain) = find_serial_limiter_chain(&topo) {
            warnings.push(MixLintWarning {
                code: WARN_SERIAL_BRICKWALL_LIMITERS.to_string(),
                message: format!(
                    "Directed audio path traverses {} serial brickwall limiters ({}), squashing transient micro-dynamics.",
                    chain.len(),
                    chain.join(" -> ")
                ),
                recommendation: MixLintCode::SerialBrickwallLimiters
                    .metadata()
                    .remediation
                    .to_string(),
            });
        }
        if let Some(notch_warn) = check_stacked_enclosure_notches(&topo) {
            warnings.push(notch_warn);
        }
        warnings.extend(check_excessive_bus_stereo_width(&topo));
        if let Some(double_master_warn) = check_double_mastering_into_master_bus(&topo) {
            warnings.push(double_master_warn);
        }
        warnings.sort_by(|a, b| a.code.cmp(&b.code).then_with(|| a.message.cmp(&b.message)));
        warnings
    }
}
