//! Default realtime mix / master chain interposition (milestone M2).
//!
//! After the evaluator has resolved the active node graph, auto-connected loose
//! instruments to the master, and pruned inactive nodes, this pass inserts the
//! project's opinionated *default* mix/master topology so that a bare song
//! (`instrument > master`) is rendered like a finished track:
//!
//! ```text
//!   ...all signals that fed the terminal... ─▶ __automix (Mixer) ─▶ master (MasterBus) ─▶ Visualizer
//!                                                    │  (parallel wet sends, only when
//!                                                    ├─▶ Reverb ─▶ master   the song has no
//!                                                    └─▶ HighPass ─▶ Delay ─▶ master   Reverb/Delay of its own;
//!                                                        (250 Hz)    (dotted 8th, tempo-synced)
//! ```
//!
//! Design principles (learned the hard way):
//! * **Never sever existing chains.** We interpose the mixer by *redirecting every
//!   plain-audio edge that currently targets a terminal sink* onto the mixer, then
//!   wire `mixer -> master`. Internal chains (filters, inline `tape > space > master`
//!   sends, custom `lead > delay > verb > master` routing) are preserved verbatim —
//!   only their final hop into the terminal is retargeted.
//! * **No feedback cycles.** Reverb/Delay are added as *parallel* fully-wet sends
//!   (`mixer -> fx -> master`) rather than mixer aux send/return loops, because the
//!   realtime graph scheduler cannot resolve the mixer<->fx feedback a true aux loop
//!   would create. Fully-wet (`mix = 1.0`) means the FX leg contributes only its wet
//!   tail, so the dry signal (via `mixer -> master`) is not doubled.
//! * **Non-breaking.** The pass is skipped when the user built their own `Mixer`, when
//!   no `MasterBus` exists, or when nothing routes to a terminal (fully-custom graphs).
//! * The Mixer's `master_gain` is the single global loudness trim, tuned so default
//!   renders sit cleanly below the `-1.2 dBTP` ceiling (with `TARGET_LUFS_DEFAULT = -14.0 LUFS`
//!   when loudness normalization is opted into; see `MasterBus` module docs) once the
//!   `MasterBus` gentle glue compressor + true-peak ceiling have run.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    audio_engine_bridge::resolve_canonical_module,
    evaluator::constants::{
        MODULE_DELAY, MODULE_HIGH_PASS, MODULE_LUFS_METER, MODULE_MASTER_BUS, MODULE_MIXER,
        MODULE_REVERB, NODE_MASTER, PARAM_CUTOFF, PARAM_DECAY, PARAM_FEEDBACK, PARAM_MIX,
        PARAM_SEND_LEVEL, PARAM_TIME, SEVERITY_INFO, is_terminal_node,
    },
    types::{AudioConnection, AudioNodeConfig, Diagnostic},
};

/// Synthesized node id for the interposed default mixer.
const AUTO_MIXER_ID: &str = "__automix";
/// Synthesized node id for the default parallel-send reverb (added only when the song
/// has no Reverb of its own).
const AUTO_REVERB_ID: &str = "__auto_reverb";
/// Synthesized node id for the default parallel-send delay (added only when the song
/// has no Delay of its own).
pub(crate) const AUTO_DELAY_ID: &str = "__auto_delay";
/// Synthesized node id for the high-pass feeding the default delay send.
const AUTO_DELAY_HP_ID: &str = "__auto_delay_hp";
/// Synthesized node id for the default output metering / visualizer tap.
const AUTO_VISUALIZER_ID: &str = "__auto_visualizer";

/// Mixer global master-gain parameter name.
const PARAM_MASTER_GAIN: &str = "master_gain";

/// Master fader trim applied to the auto mixer. M2b (c): lowered from 1.6 so the mix is
/// not pushed into the master compressor/limiter before it reaches the final maximizer.
/// M2b ROOT A: the `MasterBus` maximizer's +6 dB brickwall drive was REMOVED (it now runs
/// transparent below the true-peak ceiling), so this mixer master gain — together with the
/// master-comp makeup — is a primary calibrated UPSTREAM loudness lever (measure-first),
/// not a driver of the brickwall. The mixer clamps `master_gain` to its own [0, 2] range.
///
/// Global default master fader trim for `__automix` when `__automix -> master` is the sole
/// plain-audio leg feeding `master` (e.g. songs with an explicit `mix {}` block or user
/// `Reverb` + `Delay` chains).
const AUTO_MIXER_MASTER_GAIN: f32 = 1.2;

/// Headroom compensation factor applied only when `master` sums `>= 2` incoming plain-audio
/// legs (e.g. dry `__automix` plus auto-inserted parallel sends `__auto_reverb` /
/// `__auto_delay`, or explicit pre-existing `master` legs). Keeping single-edge mixes at
/// `1.0 * AUTO_MIXER_MASTER_GAIN` preserves full headroom for `mix {}` and custom-FX tracks
/// while maintaining the calibrated `-14.0 LUFS` headroom for bare parallel-send songs.
const PARALLEL_SUM_HEADROOM_SCALE: f32 = 0.8;

/// Fully-wet mix for the parallel send FX. This MUST stay at 1.0: because the FX are
/// wired as *parallel* sends (`mixer -> fx -> master`) alongside the direct dry
/// `mixer -> master` edge, lowering a send's `mix` below 1.0 would re-inject
/// `(1 - mix) * dry` on the send leg — doubling and muddying the dry signal (LOUDER, not
/// drier). To make the default sound *drier* we instead (a) shorten the FX tails
/// (`AUTO_REVERB_DECAY` / `AUTO_DELAY_FEEDBACK`) and (b) attenuate the wet tail itself via
/// the new engine `send_level` output scale (`AUTO_*_SEND_LEVEL`), which scales only the
/// (fully-wet) FX output and therefore genuinely lowers the amount of effect.
const AUTO_SEND_MIX: f64 = 1.0;

/// Reverb send FX default decay for a freshly auto-inserted reverb bus.
///
/// This is the FDN reverb's normalized decay/size -- a feedback amount in the range
/// `0.0..=0.999`, NOT a time in milliseconds. It must stay inside that range.
///
/// M2b (d): lowered from 0.7 to 0.5 for a drier, tighter default tail.
///
/// Historically the auto-reverb emitted both a `room` alias (which resolves to `decay`)
/// set to `0.7` AND an out-of-range `decay = 1800.0`. Both collided on the same engine
/// `decay` parameter, and because they were applied while walking a `HashMap`, the
/// surviving value depended on the per-process hash-seed order -- producing
/// non-deterministic renders. We now emit a single canonical, in-range `decay`.
const AUTO_REVERB_DECAY: f64 = 0.5;

/// Reverb send wet-output level (0-1). M2b (d): attenuates the fully-wet reverb tail so the
/// default mix is drier without re-injecting dry (see `AUTO_SEND_MIX`).
const AUTO_REVERB_SEND_LEVEL: f64 = 0.7;

/// Delay send FX defaults (used only when adding a fresh delay send bus).
///
/// The echo is tempo-synced to a dotted eighth (3/4 of a beat) so repeats land on the
/// groove instead of smearing against it, as a fixed time in seconds would.
const AUTO_DELAY_BEATS: f64 = 0.75;
/// Seconds per minute, converting a beat count at `bpm` into seconds.
const SECONDS_PER_MINUTE: f64 = 60.0;
/// Upper bound of the engine Delay `time` parameter (seconds); very slow tempos clamp here.
const AUTO_DELAY_MAX_TIME_SECS: f64 = 2.0;
/// Cutoff (Hz) of the high-pass in front of the default delay send, keeping kick and bass
/// lows out of the echoes so the repeats do not muddy the low end.
const AUTO_DELAY_HP_CUTOFF_HZ: f64 = 250.0;
/// M2b (d): delay feedback lowered from 0.3 to 0.2 for fewer, tighter repeats.
const AUTO_DELAY_FEEDBACK: f64 = 0.2;
/// Delay send wet-output level (0-1). M2b (d): attenuates the fully-wet delay tail so the
/// default mix is drier without re-injecting dry (see `AUTO_SEND_MIX`).
const AUTO_DELAY_SEND_LEVEL: f64 = 0.7;

/// True if any live node canonicalizes to `module`.
fn has_module(nodes: &HashMap<String, AudioNodeConfig>, module: &str) -> bool {
    nodes
        .values()
        .any(|cfg| resolve_canonical_module(&cfg.module_type) == module)
}

/// Interpose the default mix/master chain into the compiled node/connection graph.
///
/// Must run *after* auto-connect-to-master and pruning, so every live signal already
/// has an outgoing hop toward a terminal sink. `bpm` tempo-syncs the default delay send.
pub fn interpose_default_mix_master(
    nodes: &mut HashMap<String, AudioNodeConfig>,
    connections: &mut Vec<AudioConnection>,
    diagnostics: &mut Vec<Diagnostic>,
    bpm: f64,
) {
    interpose_default_mix_master_with_options(nodes, connections, diagnostics, bpm, false);
}

pub fn interpose_default_mix_master_with_options(
    nodes: &mut HashMap<String, AudioNodeConfig>,
    connections: &mut Vec<AudioConnection>,
    diagnostics: &mut Vec<Diagnostic>,
    bpm: f64,
    has_mix_block: bool,
) {
    // Guard 1: the user already built their own Mixer -> respect their topology.
    if has_module(nodes, MODULE_MIXER) {
        return;
    }

    // Guard 2: we can only build the chain around an existing MasterBus terminal.
    // Selection is deterministic (prefer the conventional `master` id, else the
    // lexicographically-smallest matching id) so a graph with more than one MasterBus
    // still interposes the same topology on every process, regardless of the per-process
    // HashMap iteration order (which would otherwise make renders non-deterministic).
    let Some(master_id) = select_node_deterministic(nodes, MODULE_MASTER_BUS, Some(NODE_MASTER))
    else {
        return;
    };

    // Step 1: redirect every plain-audio edge that currently lands on a terminal sink
    // onto the mixer. This preserves all internal chains (only the final hop moves).
    // Modulation edges and named-port edges (e.g. `master.sidechain`) are left intact.
    let mut redirected = false;
    for conn in connections.iter_mut() {
        if conn.is_modulation || conn.target_param.is_some() {
            continue;
        }
        if is_terminal_node(&conn.target_id) {
            conn.target_id = AUTO_MIXER_ID.to_string();
            redirected = true;
        }
    }

    // Guard 3: nothing routed to a terminal (fully-custom graph or empty program) ->
    // leave the graph untouched.
    if !redirected {
        return;
    }

    // Step 2 & 3: determine whether parallel auto-sends (`__auto_reverb` / `__auto_delay`)
    // will be injected alongside `__automix -> master`. When `master` sums `>= 2`
    // incoming plain-audio legs, scale each leg by `PARALLEL_SUM_HEADROOM_SCALE` so summing
    // multiple dry/wet legs preserves calibrated headroom while keeping single-edge mixes at
    // full `AUTO_MIXER_MASTER_GAIN` (`1.2`).
    let inject_reverb = !has_mix_block && !has_module(nodes, MODULE_REVERB);
    let has_voice_node = nodes.values().any(|n| n.params.contains_key("voice_text"));
    let inject_delay = !has_mix_block
        && !has_voice_node
        && !has_module(nodes, MODULE_DELAY)
        && !has_module(nodes, crate::types::constants::MODULE_PING_PONG_DELAY)
        && !has_module(nodes, crate::types::constants::MODULE_GRAIN_DELAY);
    let leg_scale =
        if master_has_parallel_legs(connections, &master_id, inject_reverb, inject_delay) {
            PARALLEL_SUM_HEADROOM_SCALE
        } else {
            1.0
        };

    nodes.insert(AUTO_MIXER_ID.to_string(), build_auto_mixer(leg_scale));
    connections.push(plain_conn(AUTO_MIXER_ID, &master_id, None));

    if inject_reverb {
        nodes.insert(
            AUTO_REVERB_ID.to_string(),
            build_auto_reverb(f64::from(leg_scale)),
        );
        connections.push(plain_conn(AUTO_MIXER_ID, AUTO_REVERB_ID, None));
        connections.push(plain_conn(AUTO_REVERB_ID, &master_id, None));
    }
    if inject_delay {
        nodes.insert(AUTO_DELAY_HP_ID.to_string(), build_auto_delay_hp());
        nodes.insert(
            AUTO_DELAY_ID.to_string(),
            build_auto_delay(bpm, f64::from(leg_scale)),
        );
        connections.push(plain_conn(AUTO_MIXER_ID, AUTO_DELAY_HP_ID, None));
        connections.push(plain_conn(AUTO_DELAY_HP_ID, AUTO_DELAY_ID, None));
        connections.push(plain_conn(AUTO_DELAY_ID, &master_id, None));
    }

    // Step 4: metering tap on the mastered signal (master -> visualizer). Selection is
    // deterministic (lexicographically-smallest matching id) for the same reason as the
    // master selection above.
    let visualizer_id = if let Some(id) = select_node_deterministic(nodes, MODULE_LUFS_METER, None)
    {
        id
    } else {
        nodes.insert(
            AUTO_VISUALIZER_ID.to_string(),
            AudioNodeConfig {
                id: AUTO_VISUALIZER_ID.to_string(),
                module_type: MODULE_LUFS_METER.to_string(),
                params: HashMap::new(),
            },
        );
        AUTO_VISUALIZER_ID.to_string()
    };

    // Cycle/self-loop guard: only add the master -> visualizer metering edge when it cannot
    // create a feedback loop. That happens when the selected visualizer *is* the master, or
    // when the (user-provided) visualizer already reaches the master through existing edges
    // (which would close a master -> viz -> ... -> master cycle the realtime scheduler
    // cannot resolve). We log the skip as an info diagnostic rather than printing (no_std).
    if visualizer_id == master_id || node_reaches(connections, &visualizer_id, &master_id) {
        diagnostics.push(Diagnostic::new(
            alloc::format!(
                "default mix/master: skipped metering edge {master_id} -> {visualizer_id} to avoid a feedback cycle"
            ),
            0,
            0,
            SEVERITY_INFO,
        ));
    } else {
        connections.push(plain_conn(&master_id, &visualizer_id, None));
    }
}

/// Build the auto mixer node with the global loudness trim scaled by `leg_scale`.
/// Returns `true` when `master_id` will receive `>= 2` plain-audio legs (`__automix` dry
/// bus plus at least one auto-inserted parallel send or pre-existing un-redirected leg).
fn master_has_parallel_legs(
    connections: &[AudioConnection],
    master_id: &str,
    inject_reverb: bool,
    inject_delay: bool,
) -> bool {
    let existing_plain_legs = connections
        .iter()
        .filter(|c| !c.is_modulation && c.target_param.is_none() && c.target_id == master_id)
        .count();
    existing_plain_legs + 1 + usize::from(inject_reverb) + usize::from(inject_delay) >= 2
}

fn build_auto_mixer(leg_scale: f32) -> AudioNodeConfig {
    let mut params: HashMap<String, serde_json::Value> = HashMap::new();
    params.insert(
        PARAM_MASTER_GAIN.to_string(),
        serde_json::json!(AUTO_MIXER_MASTER_GAIN * leg_scale),
    );
    AudioNodeConfig {
        id: AUTO_MIXER_ID.to_string(),
        module_type: MODULE_MIXER.to_string(),
        params,
    }
}

/// Build the default fully-wet reverb send bus with `send_level` scaled by `leg_scale`.
fn build_auto_reverb(leg_scale: f64) -> AudioNodeConfig {
    let mut params = HashMap::new();
    // Emit a single canonical `decay` (see AUTO_REVERB_DECAY): never both `room` and
    // `decay`, which alias to the same engine parameter and would collide.
    params.insert(
        PARAM_DECAY.to_string(),
        serde_json::json!(AUTO_REVERB_DECAY),
    );
    params.insert(PARAM_MIX.to_string(), serde_json::json!(AUTO_SEND_MIX));
    params.insert(
        PARAM_SEND_LEVEL.to_string(),
        serde_json::json!(AUTO_REVERB_SEND_LEVEL * leg_scale),
    );
    AudioNodeConfig {
        id: AUTO_REVERB_ID.to_string(),
        module_type: MODULE_REVERB.to_string(),
        params,
    }
}

/// Build the default fully-wet delay send bus, tempo-synced to `bpm`, scaled by `leg_scale`.
fn build_auto_delay(bpm: f64, leg_scale: f64) -> AudioNodeConfig {
    let mut params = HashMap::new();
    params.insert(
        PARAM_TIME.to_string(),
        serde_json::json!(auto_delay_time_secs(bpm)),
    );
    params.insert(
        PARAM_FEEDBACK.to_string(),
        serde_json::json!(AUTO_DELAY_FEEDBACK),
    );
    params.insert(PARAM_MIX.to_string(), serde_json::json!(AUTO_SEND_MIX));
    params.insert(
        PARAM_SEND_LEVEL.to_string(),
        serde_json::json!(AUTO_DELAY_SEND_LEVEL * leg_scale),
    );
    AudioNodeConfig {
        id: AUTO_DELAY_ID.to_string(),
        module_type: MODULE_DELAY.to_string(),
        params,
    }
}

/// Default delay-send time in seconds: `AUTO_DELAY_BEATS` at `bpm`, clamped into the
/// engine Delay's `time` range.
#[must_use]
pub(crate) fn auto_delay_time_secs(bpm: f64) -> f64 {
    (AUTO_DELAY_BEATS * SECONDS_PER_MINUTE / bpm).clamp(0.0, AUTO_DELAY_MAX_TIME_SECS)
}

/// Build the high-pass that feeds the default delay send, so only mids/highs echo.
fn build_auto_delay_hp() -> AudioNodeConfig {
    let mut params = HashMap::new();
    params.insert(
        PARAM_CUTOFF.to_string(),
        serde_json::json!(AUTO_DELAY_HP_CUTOFF_HZ),
    );
    AudioNodeConfig {
        id: AUTO_DELAY_HP_ID.to_string(),
        module_type: MODULE_HIGH_PASS.to_string(),
        params,
    }
}

/// Construct a plain (non-modulation) audio connection.
fn plain_conn(source_id: &str, target_id: &str, target_param: Option<&str>) -> AudioConnection {
    AudioConnection {
        source_id: source_id.to_string(),
        source_port: None,
        target_id: target_id.to_string(),
        is_modulation: false,
        target_param: target_param.map(ToString::to_string),
        mod_amount: None,
        mod_offset: None,
        mod_via: None,
    }
}

/// Deterministically choose the id of a live node that canonicalizes to `module`.
///
/// The node map is a [`HashMap`] whose iteration order varies per process, so a bare
/// `.values().find(..)` would pick an arbitrary node when several match — making the
/// interposed topology (and therefore the render) non-deterministic. We instead prefer the
/// conventional `preferred` id (when present and matching) and otherwise fall back to the
/// lexicographically-smallest matching id, both of which are stable across processes.
fn select_node_deterministic(
    nodes: &HashMap<String, AudioNodeConfig>,
    module: &str,
    preferred: Option<&str>,
) -> Option<String> {
    let mut matching: Vec<&str> = nodes
        .iter()
        .filter(|(_, cfg)| resolve_canonical_module(&cfg.module_type) == module)
        .map(|(id, _)| id.as_str())
        .collect();
    if matching.is_empty() {
        return None;
    }
    if let Some(pref) = preferred
        && matching.contains(&pref)
    {
        return Some(pref.to_string());
    }
    matching.sort_unstable();
    matching.first().map(|id| (*id).to_string())
}

/// True if `target` is reachable from `start` by following plain (non-modulation) audio
/// edges. Used to detect whether adding a `master -> visualizer` edge would close a cycle.
fn node_reaches(connections: &[AudioConnection], start: &str, target: &str) -> bool {
    if start == target {
        return true;
    }
    let mut stack: Vec<&str> = alloc::vec![start];
    let mut visited: Vec<&str> = Vec::new();
    while let Some(current) = stack.pop() {
        if current == target {
            return true;
        }
        if visited.contains(&current) {
            continue;
        }
        visited.push(current);
        for conn in connections {
            if conn.is_modulation {
                continue;
            }
            if conn.source_id == current {
                stack.push(conn.target_id.as_str());
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tempo used by the interpose tests (a dotted eighth at 120 BPM is 0.375 s).
    const TEST_BPM: f64 = 120.0;
    /// Expected dotted-eighth delay time at `TEST_BPM`.
    const TEST_BPM_DOTTED_EIGHTH_SECS: f64 = 0.375;
    /// A tempo slow enough that its dotted eighth exceeds the engine Delay range.
    const TOO_SLOW_BPM: f64 = 10.0;
    /// Float tolerance for delay-time comparisons.
    const TIME_EPSILON: f64 = 1e-9;

    fn node(id: &str, module: &str) -> AudioNodeConfig {
        AudioNodeConfig {
            id: id.to_string(),
            module_type: module.to_string(),
            params: HashMap::new(),
        }
    }

    fn edge(source: &str, target: &str) -> AudioConnection {
        plain_conn(source, target, None)
    }

    /// A bare `lead -> master` graph with the default chain interposed at `bpm`.
    fn interposed_lead_graph(bpm: f64) -> (HashMap<String, AudioNodeConfig>, Vec<AudioConnection>) {
        let mut nodes = HashMap::new();
        nodes.insert(
            NODE_MASTER.to_string(),
            node(NODE_MASTER, MODULE_MASTER_BUS),
        );
        nodes.insert("lead".to_string(), node("lead", "PolySynth"));
        let mut connections = alloc::vec![edge("lead", NODE_MASTER)];
        let mut diagnostics = Vec::new();
        interpose_default_mix_master(&mut nodes, &mut connections, &mut diagnostics, bpm);
        (nodes, connections)
    }

    fn param_f64(nodes: &HashMap<String, AudioNodeConfig>, id: &str, param: &str) -> f64 {
        nodes[id].params[param]
            .as_f64()
            .unwrap_or_else(|| panic!("{id}.{param} must be numeric"))
    }

    fn has_edge(connections: &[AudioConnection], source: &str, target: &str) -> bool {
        connections
            .iter()
            .any(|c| c.source_id == source && c.target_id == target)
    }

    #[test]
    fn auto_delay_time_is_a_tempo_synced_dotted_eighth() {
        let (nodes, _) = interposed_lead_graph(TEST_BPM);
        let time = param_f64(&nodes, AUTO_DELAY_ID, PARAM_TIME);
        assert!(
            (time - TEST_BPM_DOTTED_EIGHTH_SECS).abs() < TIME_EPSILON,
            "expected dotted eighth {TEST_BPM_DOTTED_EIGHTH_SECS}s at {TEST_BPM} BPM, got {time}"
        );
    }

    #[test]
    fn auto_delay_time_clamps_to_engine_range_at_slow_tempo() {
        assert!(
            (auto_delay_time_secs(TOO_SLOW_BPM) - AUTO_DELAY_MAX_TIME_SECS).abs() < TIME_EPSILON
        );
    }

    #[test]
    fn auto_delay_send_is_high_passed() {
        let (nodes, connections) = interposed_lead_graph(TEST_BPM);
        assert_eq!(nodes[AUTO_DELAY_HP_ID].module_type, MODULE_HIGH_PASS);
        let cutoff = param_f64(&nodes, AUTO_DELAY_HP_ID, PARAM_CUTOFF);
        assert!((cutoff - AUTO_DELAY_HP_CUTOFF_HZ).abs() < TIME_EPSILON);
        assert!(has_edge(&connections, AUTO_MIXER_ID, AUTO_DELAY_HP_ID));
        assert!(has_edge(&connections, AUTO_DELAY_HP_ID, AUTO_DELAY_ID));
        assert!(has_edge(&connections, AUTO_DELAY_ID, NODE_MASTER));
        assert!(
            !has_edge(&connections, AUTO_MIXER_ID, AUTO_DELAY_ID),
            "the delay must only receive the high-passed send"
        );
    }

    #[test]
    fn select_node_deterministic_prefers_named_master() {
        let mut nodes = HashMap::new();
        nodes.insert(
            "aux_master".to_string(),
            node("aux_master", MODULE_MASTER_BUS),
        );
        nodes.insert(
            NODE_MASTER.to_string(),
            node(NODE_MASTER, MODULE_MASTER_BUS),
        );
        let selected = select_node_deterministic(&nodes, MODULE_MASTER_BUS, Some(NODE_MASTER));
        assert_eq!(selected.as_deref(), Some(NODE_MASTER));
    }

    #[test]
    fn select_node_deterministic_falls_back_to_smallest_id() {
        let mut nodes = HashMap::new();
        nodes.insert("zeta".to_string(), node("zeta", MODULE_MASTER_BUS));
        nodes.insert("alpha".to_string(), node("alpha", MODULE_MASTER_BUS));
        nodes.insert("mid".to_string(), node("mid", MODULE_MASTER_BUS));
        // Preferred id absent -> lexicographically-smallest wins, deterministically.
        let selected = select_node_deterministic(&nodes, MODULE_MASTER_BUS, Some(NODE_MASTER));
        assert_eq!(selected.as_deref(), Some("alpha"));
    }

    #[test]
    fn node_reaches_follows_plain_edges_but_not_modulation() {
        let connections = alloc::vec![
            edge("a", "b"),
            edge("b", "c"),
            AudioConnection {
                source_id: "c".to_string(),
                source_port: None,
                target_id: "d".to_string(),
                is_modulation: true,
                target_param: None,
                mod_amount: None,
                mod_offset: None,
                mod_via: None,
            },
        ];
        assert!(node_reaches(&connections, "a", "c"));
        // The c -> d hop is a modulation edge, so d is not reachable through the audio path.
        assert!(!node_reaches(&connections, "a", "d"));
        assert!(node_reaches(&connections, "a", "a"));
    }

    #[test]
    fn interpose_adds_metering_edge_in_the_normal_case() {
        let mut nodes = HashMap::new();
        nodes.insert(
            NODE_MASTER.to_string(),
            node(NODE_MASTER, MODULE_MASTER_BUS),
        );
        nodes.insert("lead".to_string(), node("lead", "PolySynth"));
        let mut connections = alloc::vec![edge("lead", NODE_MASTER)];
        let mut diagnostics = Vec::new();

        interpose_default_mix_master(&mut nodes, &mut connections, &mut diagnostics, TEST_BPM);

        // A master -> visualizer metering edge is added, and nothing is skipped.
        let has_metering = connections
            .iter()
            .any(|c| c.source_id == NODE_MASTER && c.target_id == AUTO_VISUALIZER_ID);
        assert!(
            has_metering,
            "expected master -> auto visualizer metering edge"
        );
        assert!(
            diagnostics.is_empty(),
            "no cycle should be reported in the normal case, got {diagnostics:?}"
        );
    }

    #[test]
    fn interpose_skips_metering_edge_and_logs_when_it_would_form_a_cycle() {
        // A user-provided visualizer that itself feeds the master: adding master -> viz
        // would close a feedback cycle, so the guard must skip the edge and log it.
        let mut nodes = HashMap::new();
        nodes.insert(
            NODE_MASTER.to_string(),
            node(NODE_MASTER, MODULE_MASTER_BUS),
        );
        nodes.insert("viz".to_string(), node("viz", MODULE_LUFS_METER));
        nodes.insert("lead".to_string(), node("lead", "PolySynth"));
        // lead→master (redirectable), plus viz→master via a sidechain param
        // edge (not redirected by Step 1, so the path viz→master survives).
        let mut connections = alloc::vec![
            edge("lead", NODE_MASTER),
            AudioConnection {
                source_id: "viz".to_string(),
                source_port: None,
                target_id: NODE_MASTER.to_string(),
                is_modulation: false,
                target_param: Some("sidechain".to_string()),
                mod_amount: None,
                mod_offset: None,
                mod_via: None,
            },
        ];
        let mut diagnostics = Vec::new();

        interpose_default_mix_master(&mut nodes, &mut connections, &mut diagnostics, TEST_BPM);

        // No master -> viz edge may exist (it would create master -> viz -> ... -> master).
        let has_cycle_edge = connections
            .iter()
            .any(|c| c.source_id == NODE_MASTER && c.target_id == "viz");
        assert!(
            !has_cycle_edge,
            "cycle-forming metering edge must be skipped"
        );
        // Exactly one info diagnostic recorded the skip.
        assert_eq!(
            diagnostics
                .iter()
                .filter(|d| d.severity == SEVERITY_INFO && d.message.contains("feedback cycle"))
                .count(),
            1,
            "expected one info diagnostic about the skipped edge, got {diagnostics:?}"
        );
    }

    #[test]
    fn single_edge_mix_block_preserves_unattenuated_auto_mixer_master_gain() {
        let mut nodes = HashMap::new();
        nodes.insert(
            NODE_MASTER.to_string(),
            node(NODE_MASTER, MODULE_MASTER_BUS),
        );
        nodes.insert("lead".to_string(), node("lead", "PolySynth"));
        let mut connections = alloc::vec![edge("lead", NODE_MASTER)];
        let mut diagnostics = Vec::new();

        interpose_default_mix_master_with_options(
            &mut nodes,
            &mut connections,
            &mut diagnostics,
            TEST_BPM,
            true,
        );

        let gain = param_f64(&nodes, AUTO_MIXER_ID, PARAM_MASTER_GAIN);
        assert!(
            (gain - f64::from(AUTO_MIXER_MASTER_GAIN)).abs() < 1e-6,
            "single-edge mix {{}} topology must keep full AUTO_MIXER_MASTER_GAIN ({AUTO_MIXER_MASTER_GAIN}), got {gain}"
        );
        assert!(!nodes.contains_key(AUTO_REVERB_ID));
        assert!(!nodes.contains_key(AUTO_DELAY_ID));
    }

    #[test]
    fn parallel_auto_sends_apply_submixer_headroom_scale_to_all_summed_legs() {
        let (nodes, _) = interposed_lead_graph(TEST_BPM);
        let expected_mixer_gain = f64::from(AUTO_MIXER_MASTER_GAIN * PARALLEL_SUM_HEADROOM_SCALE);
        let expected_reverb_send = AUTO_REVERB_SEND_LEVEL * f64::from(PARALLEL_SUM_HEADROOM_SCALE);
        let expected_delay_send = AUTO_DELAY_SEND_LEVEL * f64::from(PARALLEL_SUM_HEADROOM_SCALE);

        let mixer_gain = param_f64(&nodes, AUTO_MIXER_ID, PARAM_MASTER_GAIN);
        let reverb_send = param_f64(&nodes, AUTO_REVERB_ID, PARAM_SEND_LEVEL);
        let delay_send = param_f64(&nodes, AUTO_DELAY_ID, PARAM_SEND_LEVEL);

        assert!(
            (mixer_gain - expected_mixer_gain).abs() < 1e-6,
            "expected parallel-summed mixer gain {expected_mixer_gain}, got {mixer_gain}"
        );
        assert!(
            (reverb_send - expected_reverb_send).abs() < 1e-6,
            "expected parallel-summed reverb send {expected_reverb_send}, got {reverb_send}"
        );
        assert!(
            (delay_send - expected_delay_send).abs() < 1e-6,
            "expected parallel-summed delay send {expected_delay_send}, got {delay_send}"
        );
    }

    #[test]
    fn user_reverb_and_delay_without_mix_block_preserve_single_edge_gain() {
        let mut nodes = HashMap::new();
        nodes.insert(
            NODE_MASTER.to_string(),
            node(NODE_MASTER, MODULE_MASTER_BUS),
        );
        nodes.insert("lead".to_string(), node("lead", "PolySynth"));
        nodes.insert("verb".to_string(), node("verb", MODULE_REVERB));
        nodes.insert("dly".to_string(), node("dly", MODULE_DELAY));
        let mut connections = alloc::vec![
            edge("lead", "verb"),
            edge("verb", "dly"),
            edge("dly", NODE_MASTER),
        ];
        let mut diagnostics = Vec::new();

        interpose_default_mix_master(&mut nodes, &mut connections, &mut diagnostics, TEST_BPM);

        let gain = param_f64(&nodes, AUTO_MIXER_ID, PARAM_MASTER_GAIN);
        assert!(
            (gain - f64::from(AUTO_MIXER_MASTER_GAIN)).abs() < 1e-6,
            "single-edge chain with user Reverb+Delay must keep full AUTO_MIXER_MASTER_GAIN ({AUTO_MIXER_MASTER_GAIN}), got {gain}"
        );
        assert!(!nodes.contains_key(AUTO_REVERB_ID));
        assert!(!nodes.contains_key(AUTO_DELAY_ID));
    }
}
