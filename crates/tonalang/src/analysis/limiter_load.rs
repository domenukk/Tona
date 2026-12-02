//! Mix routing topology lint (`W008`–`W010`), `MixLintCode` reference catalog, and hidden
//! limiter-load metrology ([`AudioAnalyzer::measure_limiter_load_db`]).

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
    processing_budget_lints::{
        KEY_LOUDNESS_OFF, NODE_MASTER_ALIAS, PORT_SC_SHORT, PORT_SIDECHAIN,
        WARN_DANGLING_EFFECT_NODE, WARN_DOUBLE_MASTERING_INTO_MASTER_BUS,
        WARN_EXCESSIVE_BUS_STEREO_WIDTH, WARN_INVERTED_HPF_LADDER, WARN_SERIAL_BRICKWALL_LIMITERS,
        WARN_STACKED_ENCLOSURE_NOTCHES, WARN_UNKEYED_SIDECHAIN, ZERO_F64,
        is_brickwall_limiter_module, is_program_audio_edge, node_is_bypassed,
    },
};
use crate::{
    audio_engine_bridge::resolve_canonical_module,
    runtime::AudioRuntime,
    types::{
        AudioConnection, AudioNodeConfig, CompiledGraph,
        constants::{
            MODULE_AMPLIFIER, MODULE_COMPRESSOR, MODULE_LADDER_FILTER, MODULE_MASTER_BUS,
            NODE_MASTER, PARAM_CUTOFF, PARAM_GAIN, SEVERITY_WARNING, is_terminal_node,
        },
    },
};

const MODULE_SPECTRAL_DEMASK: &str = "SpectralDemask";
const PORT_IN: &str = "in";
const PORT_AUDIO_IN: &str = "audio_in";
const PORT_INPUT: &str = "input";
const TRIM_NODE_PREFIX: &str = "__limiter_load_trim_";

const HPF_MISNAMED_MAX_CUTOFF_HZ: f64 = 45.0;
const DEFAULT_OPEN_CUTOFF_HZ: f64 = 20_000.0;
const UNITY_GAIN_F64: f64 = 1.0;
const STAGE_DISABLED_F64: f64 = 1.0;
const LIMITER_PROBE_STEP_DB: f64 = 6.0;
const DB_AMPLITUDE_DIVISOR: f64 = 20.0;
const DB_POWER_SCALE: f64 = 10.0;
const MIN_PROBE_BEATS: f64 = 1.0;
const DEFAULT_FALLBACK_PROBE_BEATS: f64 = 8.0;
const WARM_TAIL_BEATS: f64 = 2.0;
const ACTIVE_GATE_WINDOW_SECS: f32 = 0.050;
const ACTIVE_GATE_MEAN_SQ_FLOOR: f64 = 1.0e-7;
const ENERGY_EPSILON: f64 = 1.0e-18;
const MIN_GATE_BLOCK_FRAMES: usize = 64;

/// Strongly-typed catalog of mix topology (`W008`–`W010`) and processing-budget (`W012`–`W015`) lints.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MixLintCode {
    /// `W008`: Unkeyed sidechain dynamics processor.
    UnkeyedSidechain = 0,
    /// `W009`: `LadderFilter` low-pass misnamed as high-pass.
    InvertedHighPassFilter = 1,
    /// `W010`: Effect node with incoming audio and no outgoing route.
    DanglingEffectNode = 2,
    /// `W012`: Serial brickwall limiters along one directed path.
    SerialBrickwallLimiters = 3,
    /// `W013`: Stacked `2.5–3.3 kHz` enclosure-band notch cuts.
    StackedEnclosureNotches = 4,
    /// `W014`: Excessive `StereoImager` width (`> 1.65`) on bus or master.
    ExcessiveBusStereoWidth = 5,
    /// `W015`: Custom upstream mastering stack feeding active `MasterBus`.
    DoubleMasteringIntoMasterBus = 6,
}

/// Reference documentation metadata for one [`MixLintCode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixLintMetadata {
    /// Stable warning code (`"W008"` .. `"W015"`).
    pub code: &'static str,
    /// Canonical constant/variant identifier.
    pub identifier: &'static str,
    /// Diagnostic severity (`"warning"`).
    pub severity: &'static str,
    /// One-sentence summary of the detected anti-pattern.
    pub summary: &'static str,
    /// Canonical `tona-fmt`-clean `Tona` snippet illustrating the anti-pattern.
    pub trigger_example: &'static str,
    /// Actionable remediation guidance.
    pub remediation: &'static str,
}

impl MixLintCode {
    /// Every mix topology and processing-budget lint code in reference order.
    pub const ALL: [Self; 7] = [
        Self::UnkeyedSidechain,
        Self::InvertedHighPassFilter,
        Self::DanglingEffectNode,
        Self::SerialBrickwallLimiters,
        Self::StackedEnclosureNotches,
        Self::ExcessiveBusStereoWidth,
        Self::DoubleMasteringIntoMasterBus,
    ];

    /// Stable string code (`"W008"`, `"W012"`, ...).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.metadata().code
    }

    /// Reference metadata used to generate `docs/reference/diagnostics.md`.
    #[must_use]
    pub const fn metadata(self) -> MixLintMetadata {
        match self {
            Self::UnkeyedSidechain => MixLintMetadata {
                code: WARN_UNKEYED_SIDECHAIN,
                identifier: "WARN_UNKEYED_SIDECHAIN",
                severity: SEVERITY_WARNING,
                summary: "A dynamics node named as a sidechain/ducker receives audio input without a sidechain key trigger.",
                trigger_example: r#"kick = Drum(#kick)
bass = Saw(cutoff: 240hz)
bass_duck = Compressor(thresh: -18db, ratio: 4)
bass -> bass_duck -> out"#,
                remediation: "Route the trigger source with `kick.duck(bass, amount: 0.75)` or `kick -> bass_duck.sidechain` instead of leaving the sidechain port unconnected.",
            },
            Self::InvertedHighPassFilter => MixLintMetadata {
                code: WARN_INVERTED_HPF_LADDER,
                identifier: "WARN_INVERTED_HPF_LADDER",
                severity: SEVERITY_WARNING,
                summary: "A `LadderFilter` (4-pole low-pass by default) is named like a high-pass filter with `cutoff <= 45 Hz`.",
                trigger_example: r#"pad_hpf = LadderFilter(cutoff: 30hz)
pad = Saw()
pad -> pad_hpf -> out"#,
                remediation: "Use `.hpf(30hz)` or `HighPass(cutoff: 30hz)` to remove sub-rumble without low-passing audible content.",
            },
            Self::DanglingEffectNode => MixLintMetadata {
                code: WARN_DANGLING_EFFECT_NODE,
                identifier: "WARN_DANGLING_EFFECT_NODE",
                severity: SEVERITY_WARNING,
                summary: "An effect node receives incoming audio but has no outgoing audio connection to a bus or master.",
                trigger_example: r#"lead = Saw()
hall = Reverb(mix: 0.35)
lead -> hall"#,
                remediation: "Chain the effect inline (`lead = Saw().reverb(0.35)`) or route its output into a bus or `out`.",
            },
            Self::SerialBrickwallLimiters => MixLintMetadata {
                code: WARN_SERIAL_BRICKWALL_LIMITERS,
                identifier: "WARN_SERIAL_BRICKWALL_LIMITERS",
                severity: SEVERITY_WARNING,
                summary: "A directed audio path traverses two or more explicit brickwall limiters (`Limiter` or `TruePeakMaximizer`) in series.",
                trigger_example: r#"drums = Bus(Drum(#kick), Drum(#snare)).limit(ceiling: -1db)
master_lim = Limiter(ceiling: -1db)
drums -> master_lim -> out"#,
                remediation: "Remove inline track/bus brickwall `.limit(...)` stages and leave peak ceiling protection to a single final limiter or `MasterBus(preset: #transparent)`.",
            },
            Self::StackedEnclosureNotches => MixLintMetadata {
                code: WARN_STACKED_ENCLOSURE_NOTCHES,
                identifier: "WARN_STACKED_ENCLOSURE_NOTCHES",
                severity: SEVERITY_WARNING,
                summary: "Three or more `2.5–3.3 kHz` peaking/notch cuts (`gain <= -2.0 dB`) appear across the graph, or two or more stack in series on one signal path.",
                trigger_example: r#"lead = Saw().eq(peak2_freq: 2.9khz, peak2_gain: -4db)
bus = Bus(lead).eq(peak2_freq: 3.1khz, peak2_gain: -3.5db)"#,
                remediation: "Do not carve stacked `2.5–3.3 kHz` enclosure notches to chase small-speaker crest advisories; shape source filter cutoff/envelope or apply at most one gentle tonal adjustment.",
            },
            Self::ExcessiveBusStereoWidth => MixLintMetadata {
                code: WARN_EXCESSIVE_BUS_STEREO_WIDTH,
                identifier: "WARN_EXCESSIVE_BUS_STEREO_WIDTH",
                severity: SEVERITY_WARNING,
                summary: "A `StereoImager` with `width > 1.65` sits on a multi-source bus (`Bus`/`Mixer`) or terminal master path.",
                trigger_example: "synths = Bus(Saw(), Pulse()).width(1.85)",
                remediation: "Keep bus/master `StereoImager` width `<= 1.65` and build width at the source with stereo unison (`PolySynth` `unison`/`spread`) or `Chorus(#ensemble | #dimension)`.",
            },
            Self::DoubleMasteringIntoMasterBus => MixLintMetadata {
                code: WARN_DOUBLE_MASTERING_INTO_MASTER_BUS,
                identifier: "WARN_DOUBLE_MASTERING_INTO_MASTER_BUS",
                severity: SEVERITY_WARNING,
                summary: "An upstream mastering dynamics + ceiling stack (`Compressor`/`MultibandComp` paired with `Limiter`/`TruePeakMaximizer`/`SoftClipper`) feeds into a `MasterBus` whose internal compressor or loudness normalizer is active.",
                trigger_example: "mix_bus = Bus(Drum(#kick), Saw()).compress(thresh: -14db, ratio: 3).limit(ceiling: -1db)",
                remediation: "Switch `master = MasterBus(preset: #transparent)` (or `mastering: #raw`) or remove the redundant upstream bus limiter/compressor stack.",
            },
        }
    }
}

/// Static analysis finding from inspecting compiled graph routing topology (`W008`–`W010`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixLintFinding {
    /// Diagnostic code (e.g. `"W008"`).
    pub code: &'static str,
    /// Human-readable explanation of the mix issue.
    pub message: String,
    /// Actionable recommendation to fix the issue.
    pub recommendation: String,
}

pub(super) struct GraphAudioTopology<'a> {
    pub(super) canonical_by_id: BTreeMap<String, String>,
    pub(super) outgoing: BTreeMap<String, Vec<String>>,
    pub(super) incoming: BTreeMap<String, Vec<String>>,
    pub(super) graph: &'a CompiledGraph,
}

impl<'a> GraphAudioTopology<'a> {
    #[must_use]
    pub(super) fn from_graph(graph: &'a CompiledGraph) -> Self {
        let mut canonical_by_id = BTreeMap::new();
        for (id, node) in &graph.nodes {
            canonical_by_id.insert(id.clone(), resolve_canonical_module(&node.module_type));
        }
        let mut outgoing: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut incoming: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for conn in &graph.connections {
            if !is_program_audio_edge(conn) {
                continue;
            }
            let out_list = outgoing.entry(conn.source_id.clone()).or_default();
            if !out_list.contains(&conn.target_id) {
                out_list.push(conn.target_id.clone());
            }
            let in_list = incoming.entry(conn.target_id.clone()).or_default();
            if !in_list.contains(&conn.source_id) {
                in_list.push(conn.source_id.clone());
            }
        }
        for values in outgoing.values_mut() {
            values.sort();
        }
        for values in incoming.values_mut() {
            values.sort();
        }
        Self {
            canonical_by_id,
            outgoing,
            incoming,
            graph,
        }
    }

    #[must_use]
    pub(super) fn active_node(&self, id: &str) -> Option<(&AudioNodeConfig, &str)> {
        let node = self.graph.nodes.get(id)?;
        if node_is_bypassed(node) {
            return None;
        }
        Some((
            node,
            self.canonical_by_id.get(id).map_or("", String::as_str),
        ))
    }

    #[must_use]
    pub(super) fn has_sidechain_key(&self, id: &str) -> bool {
        self.graph.connections.iter().any(|c| {
            c.target_id == id
                && !c.is_modulation
                && matches!(
                    c.target_param.as_deref(),
                    Some(PORT_SIDECHAIN | PORT_SC_SHORT)
                )
        })
    }

    #[must_use]
    pub(super) fn upstream_ancestors(&self, start_id: &str) -> BTreeSet<String> {
        let mut visited = BTreeSet::new();
        let mut stack = alloc::vec![start_id.to_string()];
        while let Some(cur) = stack.pop() {
            if let Some(parents) = self.incoming.get(&cur) {
                for parent in parents {
                    if visited.insert(parent.clone()) {
                        stack.push(parent.clone());
                    }
                }
            }
        }
        visited
    }
}

#[must_use]
fn collect_terminal_limiter_boundary(graph: &CompiledGraph) -> BTreeSet<String> {
    let mut sink_boundary: BTreeSet<String> = graph
        .nodes
        .iter()
        .filter(|(id, n)| {
            is_terminal_node(id) || resolve_canonical_module(&n.module_type) == MODULE_MASTER_BUS
        })
        .map(|(id, _)| id.clone())
        .collect();
    sink_boundary.insert(NODE_MASTER.to_string());
    sink_boundary.insert(NODE_MASTER_ALIAS.to_string());

    loop {
        let mut expanded = false;
        for (id, node) in &graph.nodes {
            if sink_boundary.contains(id) || node_is_bypassed(node) {
                continue;
            }
            if !is_brickwall_limiter_module(&resolve_canonical_module(&node.module_type)) {
                continue;
            }
            let mut has_audio_out = false;
            let all_into_sink = graph
                .connections
                .iter()
                .filter(|c| c.source_id == *id && is_program_audio_edge(c))
                .all(|c| {
                    has_audio_out = true;
                    sink_boundary.contains(&c.target_id)
                });
            if has_audio_out && all_into_sink {
                sink_boundary.insert(id.clone());
                expanded = true;
            }
        }
        if !expanded {
            break;
        }
    }
    sink_boundary
}

#[must_use]
fn prepare_limiter_probe_graph(graph: &CompiledGraph, trim_gain_linear: f64) -> CompiledGraph {
    let mut cloned = graph.clone();
    let mut has_master_bus = false;
    for node in cloned.nodes.values_mut() {
        if resolve_canonical_module(&node.module_type) == MODULE_MASTER_BUS {
            has_master_bus = true;
            node.params.insert(
                KEY_LOUDNESS_OFF.to_string(),
                serde_json::Value::from(STAGE_DISABLED_F64),
            );
        }
    }
    if !has_master_bus {
        cloned.nodes.insert(
            NODE_MASTER.to_string(),
            AudioNodeConfig {
                id: NODE_MASTER.to_string(),
                module_type: MODULE_MASTER_BUS.to_string(),
                params: HashMap::from([(
                    KEY_LOUDNESS_OFF.to_string(),
                    serde_json::Value::from(STAGE_DISABLED_F64),
                )]),
            },
        );
    }

    let sink_boundary = collect_terminal_limiter_boundary(&cloned);

    let mut trim_nodes_for_target: BTreeMap<String, String> = BTreeMap::new();
    for conn in &mut cloned.connections {
        let is_primary_in = matches!(
            conn.target_param.as_deref(),
            None | Some(PORT_IN | PORT_AUDIO_IN | PORT_INPUT)
        );
        if !conn.is_modulation
            && is_primary_in
            && !sink_boundary.contains(&conn.source_id)
            && sink_boundary.contains(&conn.target_id)
        {
            let orig_target = conn.target_id.clone();
            let trim_id = trim_nodes_for_target
                .entry(orig_target.clone())
                .or_insert_with(|| format!("{TRIM_NODE_PREFIX}{orig_target}"))
                .clone();
            conn.target_id = trim_id;
            conn.target_param = None;
        }
    }
    for (orig_target, trim_id) in trim_nodes_for_target {
        cloned.nodes.insert(
            trim_id.clone(),
            AudioNodeConfig {
                id: trim_id.clone(),
                module_type: MODULE_AMPLIFIER.to_string(),
                params: HashMap::from([(
                    PARAM_GAIN.to_string(),
                    serde_json::Value::from(trim_gain_linear),
                )]),
            },
        );
        cloned
            .connections
            .push(AudioConnection::audio(&trim_id, &orig_target));
    }
    cloned
}

#[must_use]
fn render_probe_window(
    graph: CompiledGraph,
    start_beat: f64,
    end_beat: f64,
    sample_rate: f32,
) -> (Vec<f32>, Vec<f32>) {
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);
    runtime.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    runtime.render_offline_window(start_beat, end_beat, WARM_TAIL_BEATS)
}

#[must_use]
fn compute_matched_gated_rms_delta_db(
    ref_lr: (&[f32], &[f32]),
    trimmed_lr: (&[f32], &[f32]),
    sample_rate: f32,
) -> Option<f64> {
    let (l0, r0) = ref_lr;
    let (l6, r6) = trimmed_lr;
    let n = l0.len().min(r0.len()).min(l6.len()).min(r6.len());
    if n == 0 {
        return None;
    }
    let block_len =
        ((ACTIVE_GATE_WINDOW_SECS * sample_rate.max(1.0)) as usize).clamp(MIN_GATE_BLOCK_FRAMES, n);
    let mut gated_e0 = ZERO_F64;
    let mut gated_e6 = ZERO_F64;
    let mut gated_frames = 0usize;
    let mut full_e0 = ZERO_F64;
    let mut full_e6 = ZERO_F64;

    for start in (0..n).step_by(block_len) {
        let end = (start + block_len).min(n);
        let span = end - start;
        let mut blk_e0 = ZERO_F64;
        let mut blk_e6 = ZERO_F64;
        for i in start..end {
            let s0_l = f64::from(l0[i]);
            let s0_r = f64::from(r0[i]);
            let s6_l = f64::from(l6[i]);
            let s6_r = f64::from(r6[i]);
            if s0_l.is_finite() && s0_r.is_finite() && s6_l.is_finite() && s6_r.is_finite() {
                blk_e0 += f64::midpoint(s0_l * s0_l, s0_r * s0_r);
                blk_e6 += f64::midpoint(s6_l * s6_l, s6_r * s6_r);
            }
        }
        full_e0 += blk_e0;
        full_e6 += blk_e6;
        if blk_e0 / (span as f64) > ACTIVE_GATE_MEAN_SQ_FLOOR {
            gated_e0 += blk_e0;
            gated_e6 += blk_e6;
            gated_frames += span;
        }
    }

    let (e0, e6) = if gated_frames > 0 {
        (gated_e0, gated_e6)
    } else {
        (full_e0, full_e6)
    };
    if e0 <= ENERGY_EPSILON || e6 <= ENERGY_EPSILON {
        return None;
    }
    Some(DB_POWER_SCALE * libm::log10(e0 / e6))
}

impl AudioAnalyzer {
    /// Inspects the compiled graph topology for routing pitfalls (`W008`–`W010`).
    #[must_use]
    pub fn lint_graph(&self, graph: &CompiledGraph) -> Vec<MixLintFinding> {
        let mut findings = Vec::new();
        for (id, node) in &graph.nodes {
            let id_lower = id.to_ascii_lowercase();
            let is_sidechain_named = id_lower.contains("sidechain") || id_lower.contains("duck");
            let is_dynamics = node.module_type.eq_ignore_ascii_case(MODULE_COMPRESSOR)
                || node
                    .module_type
                    .eq_ignore_ascii_case(MODULE_SPECTRAL_DEMASK);
            if is_sidechain_named && is_dynamics {
                let has_incoming_audio = graph
                    .connections
                    .iter()
                    .any(|c| c.target_id == *id && !c.is_modulation && c.target_param.is_none());
                let has_sidechain_key = graph.connections.iter().any(|c| {
                    c.target_id == *id
                        && !c.is_modulation
                        && matches!(
                            c.target_param.as_deref(),
                            Some(PORT_SIDECHAIN | PORT_SC_SHORT)
                        )
                });
                if has_incoming_audio && !has_sidechain_key {
                    findings.push(MixLintFinding {
                        code: WARN_UNKEYED_SIDECHAIN,
                        message: format!(
                            "Dynamics node '{id}' is named as a sidechain ducking processor, but has no trigger routed to its 'sidechain' port."
                        ),
                        recommendation: format!(
                            "Route a trigger source with 'kick.duck({id}, amount: 0.7)' so it ducks dynamically instead of acting as a static bus compressor."
                        ),
                    });
                }
            }

            if (id_lower.contains("hpf")
                || id_lower.contains("highpass")
                || id_lower.contains("high_pass"))
                && node.module_type.eq_ignore_ascii_case(MODULE_LADDER_FILTER)
            {
                let cutoff = node
                    .params
                    .get(PARAM_CUTOFF)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(DEFAULT_OPEN_CUTOFF_HZ);
                if cutoff <= HPF_MISNAMED_MAX_CUTOFF_HZ {
                    findings.push(MixLintFinding {
                        code: WARN_INVERTED_HPF_LADDER,
                        message: format!(
                            "Filter node '{id}' is a LadderFilter (4-pole low-pass) with low cutoff ({cutoff:.0} Hz), but has an HPF name."
                        ),
                        recommendation: format!(
                            "LadderFilter is lowpass by default. Use '.hpf({cutoff:.0}hz)' to highpass audio and remove sub-rumble."
                        ),
                    });
                }
            }

            let mod_lower = node.module_type.to_ascii_lowercase();
            let is_fx = matches!(
                mod_lower.as_str(),
                "delay"
                    | "pingpongdelay"
                    | "ping_pong_delay"
                    | "graindelay"
                    | "reverb"
                    | "distortion"
                    | "tapeeffect"
                    | "chorus"
                    | "flanger"
            );
            if is_fx {
                let has_incoming = graph
                    .connections
                    .iter()
                    .any(|c| c.target_id == *id && !c.is_modulation);
                let has_outgoing = graph
                    .connections
                    .iter()
                    .any(|c| c.source_id == *id && !c.is_modulation);
                if has_incoming && !has_outgoing {
                    findings.push(MixLintFinding {
                        code: WARN_DANGLING_EFFECT_NODE,
                        message: format!(
                            "Effect node '{id}' receives audio input, but has no outgoing route to any bus or master."
                        ),
                        recommendation: String::from(
                            "Chain the effect on a track (e.g. 'lead.reverb(mix: 0.3)') or configure it in 'mix { }' so its wet audio is audible.",
                        ),
                    });
                }
            }
        }
        findings.sort_by(|a, b| a.code.cmp(b.code).then_with(|| a.message.cmp(&b.message)));
        findings
    }

    /// Measures hidden limiter/mastering crunch in dB by comparing active RMS at `0.0 dB` vs
    /// `-6.0 dB` pre-master/pre-limiter input trim with `MasterBus` `loudness_off = 1.0`.
    #[must_use]
    pub fn measure_limiter_load_db(graph: &CompiledGraph, max_beats: f64, sample_rate: f32) -> f64 {
        if !max_beats.is_finite()
            || max_beats <= ZERO_F64
            || !sample_rate.is_finite()
            || sample_rate <= 0.0
        {
            return ZERO_F64;
        }
        let start_beat = graph.first_onset_beat().unwrap_or(ZERO_F64).max(ZERO_F64);
        let available_beats = if graph.loop_length_beats > start_beat {
            (graph.loop_length_beats - start_beat).max(MIN_PROBE_BEATS)
        } else {
            DEFAULT_FALLBACK_PROBE_BEATS
        };
        let probe_beats = available_beats.min(max_beats).max(MIN_PROBE_BEATS);
        let end_beat = start_beat + probe_beats;

        let minus_6db_linear = libm::pow(10.0, -LIMITER_PROBE_STEP_DB / DB_AMPLITUDE_DIVISOR);
        let graph_0db = prepare_limiter_probe_graph(graph, UNITY_GAIN_F64);
        let graph_m6db = prepare_limiter_probe_graph(graph, minus_6db_linear);

        let (l0, r0) = render_probe_window(graph_0db, start_beat, end_beat, sample_rate);
        let (l6, r6) = render_probe_window(graph_m6db, start_beat, end_beat, sample_rate);

        let Some(rms_delta_db) =
            compute_matched_gated_rms_delta_db((&l0, &r0), (&l6, &r6), sample_rate)
        else {
            return ZERO_F64;
        };
        (LIMITER_PROBE_STEP_DB - rms_delta_db).max(ZERO_F64)
    }
}
