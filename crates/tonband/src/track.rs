use alloc::{string::String, vec::Vec};

use hashbrown::HashMap;
use serde::{Deserialize, Serialize};

use crate::{
    data_model::TrackCompingState,
    graph::{NodeId, patch::Patch},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SendRouting {
    pub target_node: NodeId,
    pub target_port: String,
    pub amount: f32,
    pub post_fx: bool,
    pub post_fader: bool,
    /// Auto-managed intermediate Gain node for the send amount
    pub gain_node_id: Option<NodeId>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum TrackInputRouting {
    /// Natively generated audio from a synthesizer or sampler node.
    Generator(NodeId),
    /// Live stereo or mono feed from a physical soundcard interface channel natively.
    AudioIn(NodeId, usize),
    /// Closed-loop internal resampling: listen directly to the output bus of another track natively.
    TrackBus(usize),
    /// Listen directly to the MIDI output bus of another track natively.
    MidiTrackBus(usize),
    /// Listen to a specific audio output port of an arbitrary node natively.
    NodeOutput(NodeId, usize),
    /// Listen to the global master resampling bus pre-master natively.
    ResampleBus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum TrackOutputRouting {
    /// Route directly to the Master mix bus natively.
    MasterBus,
    /// Print immediately to disk using an internal `DiskWriter` Node ID routing natively.
    DirectToDisk(NodeId),
    /// Route to another specific Node in the graph (e.g., Track B's Sampling Buffer natively).
    TargetNode(NodeId, String),
    /// Route to a sub-mix bus track natively.
    SubBus(usize),
}

/// A track in the audio engine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Track {
    /// Unique ID of the track.
    pub id: usize,
    /// Name of the track.
    pub name: String,
    /// The primary signal input (e.g., Generator, Audio In, Resampling)
    pub input_routing: Option<TrackInputRouting>,
    /// The sequential DSP chain
    pub fx_chain: Vec<NodeId>,
    /// Auxiliary sends (e.g., Reverb, Delay)
    pub sends: Vec<SendRouting>,
    /// The final destination (e.g., Master, Disk, another node)
    pub output_routing: Option<TrackOutputRouting>,

    /// Track volume fader value.
    pub volume: f32,
    /// Track pan value.
    pub pan: f32,
    /// Track low-shelf EQ normalized value (0.5 = flat).
    #[serde(default = "default_eq_flat")]
    pub eq_low: f32,
    /// Track high-shelf EQ normalized value (0.5 = flat).
    #[serde(default = "default_eq_flat")]
    pub eq_high: f32,
    /// Mute state.
    pub mute: bool,
    /// Solo state.
    pub solo: bool,
    /// XY pad target for X axis.
    #[serde(default = "default_xy_target_x")]
    pub xy_target_x: XyTarget,
    /// XY pad target for Y axis.
    #[serde(default = "default_xy_target_y")]
    pub xy_target_y: XyTarget,

    /// XY Pad interaction mode (Latch, Spring Fast, Spring Slow)
    #[serde(default)]
    pub xy_interaction_mode: XyInteractionMode,

    /// Optional comping state for multi-take recording and editing
    #[serde(default)]
    pub comping_state: Option<TrackCompingState>,

    /// Modular signal and modulation patch
    #[serde(default)]
    pub patch: Patch,

    /// Whether this track acts as a Send/Return auxiliary bus
    #[serde(default)]
    pub is_aux: bool,

    /// Assigned VCA group ID.
    #[serde(default)]
    pub vca_group: Option<usize>,

    /// Track color index (0-15) for UI pad/LED coloring
    #[serde(default)]
    pub color: u8,

    /// Whether this track is frozen.
    #[serde(default)]
    pub is_frozen: bool,

    /// The path to the cached `.wav` file if the track is frozen.
    #[serde(default)]
    pub frozen_cache: Option<String>,

    /// Whether this track stays audible when other tracks are soloed (e.g., Master or Return buses).
    #[serde(default)]
    pub solo_safe: bool,

    /// Optional parent folder/group track ID for hierarchical mute/solo propagation.
    #[serde(default)]
    pub parent_group: Option<u32>,

    /// Optional pre-fader tap node ID (immediately upstream of the channel fader).
    #[serde(default)]
    pub pre_fader_node_id: Option<NodeId>,

    /// Cached local parameter index of the track fader's gain/volume parameter (resolved off-RT).
    #[serde(default)]
    pub fader_gain_param_idx: Option<usize>,

    /// Cached local parameter index of the track fader's mute parameter (resolved off-RT).
    #[serde(default)]
    pub fader_mute_param_idx: Option<usize>,
}

/// A VCA (Voltage Controlled Amplifier) group to control volume of multiple tracks.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct VcaGroup {
    /// Unique ID of the VCA group.
    pub id: usize,
    /// Name of the VCA group.
    pub name: String,
    /// Volume fader value (0.0 to 1.0 or higher).
    pub volume: f32,
    /// Mute state.
    pub mute: bool,
}

impl Track {
    /// Creates a new `Track`.
    #[must_use]
    pub fn new(id: usize, name: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),

            input_routing: None,
            fx_chain: Vec::new(),
            sends: Vec::new(),
            output_routing: None,
            volume: 1.0,
            pan: 0.0,
            eq_low: 0.5,
            eq_high: 0.5,
            mute: false,
            solo: false,
            xy_target_x: XyTarget::Cutoff,
            xy_target_y: XyTarget::Resonance,
            xy_interaction_mode: XyInteractionMode::Latch,
            comping_state: None,
            patch: Patch::default(),
            is_aux: false,
            vca_group: None,
            color: (id % 16) as u8,
            is_frozen: false,
            frozen_cache: None,
            solo_safe: false,
            parent_group: None,
            pre_fader_node_id: None,
            fader_gain_param_idx: None,
            fader_mute_param_idx: None,
        }
    }

    /// Marks whether this track is solo-safe (remains audible when other tracks are soloed).
    #[must_use]
    pub const fn with_solo_safe(mut self, solo_safe: bool) -> Self {
        self.solo_safe = solo_safe;
        self
    }

    /// Assigns an optional parent folder/group track ID for hierarchical mute/solo propagation.
    #[must_use]
    pub const fn with_parent_group(mut self, parent_group: Option<u32>) -> Self {
        self.parent_group = parent_group;
        self
    }

    /// Sets the explicit pre-fader audio tap node for pre-fader sends and cue monitoring.
    #[must_use]
    pub const fn with_pre_fader_node(mut self, node_id: NodeId) -> Self {
        self.pre_fader_node_id = Some(node_id);
        self
    }

    #[must_use]
    pub const fn with_input(mut self, input: TrackInputRouting) -> Self {
        self.input_routing = Some(input);
        self
    }

    #[must_use]
    pub fn with_output(mut self, output: TrackOutputRouting) -> Self {
        self.output_routing = Some(output);
        self
    }

    #[must_use]
    pub fn with_fx(mut self, node_id: NodeId) -> Self {
        self.fx_chain.push(node_id);
        self
    }

    pub fn add_fx(&mut self, fx_node_id: NodeId) {
        self.fx_chain.push(fx_node_id);
    }

    pub fn add_send(
        &mut self,
        target_node: NodeId,
        target_port: impl Into<String>,
        amount: f32,
        post_fx: bool,
        post_fader: bool,
        gain_node_id: Option<NodeId>,
    ) {
        self.sends.push(SendRouting {
            target_node,
            target_port: target_port.into(),
            amount,
            post_fx,
            post_fader,
            gain_node_id,
        });
    }
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq, Default)]
pub enum XyInteractionMode {
    #[default]
    Latch,
    SpringFast,
    SpringSlow,
}

impl XyInteractionMode {
    #[must_use]
    pub const fn next(&self, dir: i32) -> Self {
        let val = *self as i32 + dir;
        let val = val.rem_euclid(3);
        match val {
            0 => Self::Latch,
            1 => Self::SpringFast,
            _ => Self::SpringSlow,
        }
    }
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize, PartialEq, Eq, Default)]
pub enum XyTarget {
    #[default]
    None,
    Pitch,
    Pan,
    Resonance,
    SendLevel,
    Macro,
    Cutoff,
    Velocity,
}

#[must_use]
pub const fn default_xy_target_x() -> XyTarget {
    XyTarget::Cutoff
}
#[must_use]
pub const fn default_xy_target_y() -> XyTarget {
    XyTarget::Resonance
}
const fn default_eq_flat() -> f32 {
    0.5
}

impl XyTarget {
    #[must_use]
    pub const fn next(&self, dir: i32) -> Self {
        let val = *self as i32 + dir;
        let val = val.rem_euclid(8);
        match val {
            0 => Self::None,
            1 => Self::Pitch,
            2 => Self::Pan,
            3 => Self::Resonance,
            4 => Self::SendLevel,
            5 => Self::Macro,
            6 => Self::Cutoff,
            _ => Self::Velocity,
        }
    }
}

impl Track {
    #[must_use]
    pub const fn get_param_value(&self, _name: &str) -> Option<f32> {
        None
    }
}

/// Default track name matched as master bus when deriving an audibility graph from [`Track`]s.
const MASTER_TRACK_NAME: &str = "master";

/// Pure graph descriptor for one track evaluated by [`compute_effective_track_audibility`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackAudibilitySpec {
    /// Unique track identifier.
    pub track_id: usize,
    /// Whether the track is explicitly muted.
    pub muted: bool,
    /// Whether the track is explicitly soloed.
    pub soloed: bool,
    /// Whether the track is solo-safe (e.g., Master or Return aux buses).
    pub solo_safe: bool,
    /// Whether the track was audible prior to this evaluation (for transition detection).
    pub was_audible: bool,
    /// Optional parent folder/group track ID.
    pub parent_group: Option<usize>,
    /// Downstream track IDs receiving audio/MIDI from this track (`SubBus`, `TrackBus`, sends).
    pub downstream_targets: Vec<usize>,
}

/// Computed effective audibility for a single track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackAudibilityResult {
    /// Unique track identifier.
    pub track_id: usize,
    /// Whether the track should produce audible output.
    pub audible: bool,
    /// `true` when the track transitioned from `was_audible == true` to `audible == false`.
    pub newly_muted: bool,
}

/// Complete graph-aware solo-in-place audibility summary including mute transitions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackAudibilitySummary {
    /// Per-track audibility results in input slice order.
    pub results: Vec<TrackAudibilityResult>,
    /// Track IDs transitioning from audible -> muted (callers should emit MIDI All-Notes-Off).
    pub newly_muted_tracks: Vec<usize>,
}

/// Extracts all track IDs that transitioned from audible -> muted in `results`.
#[must_use]
pub fn newly_muted_track_ids(results: &[TrackAudibilityResult]) -> Vec<usize> {
    results
        .iter()
        .filter(|r| r.newly_muted)
        .map(|r| r.track_id)
        .collect()
}

/// Computes effective graph-aware Solo-in-Place audibility (`no_std` + `alloc`).
///
/// - When no track is soloed: audible iff `!track.muted` (and no muted ancestor folder).
/// - When `>= 1` track is soloed: a track stays audible (unless muted / under a muted folder) if:
///   1. It is directly soloed, OR
///   2. It is `solo_safe` (e.g., Master / Return buses), OR
///   3. It is a transitive upstream audio/MIDI feeder into any soloed track/bus/return, OR
///   4. It is a transitive downstream bus carrying a soloed track's signal to output, OR
///   5. It is a descendant of a soloed folder/group or an ancestor folder/group of a soloed track.
#[must_use]
pub fn compute_effective_track_audibility(
    tracks: &[TrackAudibilitySpec],
) -> Vec<TrackAudibilityResult> {
    let count = tracks.len();
    if count == 0 {
        return Vec::new();
    }

    let mut id_to_idx: HashMap<usize, usize> = HashMap::with_capacity(count);
    for (idx, track) in tracks.iter().enumerate() {
        id_to_idx.insert(track.track_id, idx);
    }

    let mut has_muted_ancestor = alloc::vec![false; count];
    for (idx, track) in tracks.iter().enumerate() {
        let mut cursor = track.parent_group;
        let mut steps = 0usize;
        while let Some(parent_id) = cursor {
            if steps >= count {
                break;
            }
            steps += 1;
            let Some(&parent_idx) = id_to_idx.get(&parent_id) else {
                break;
            };
            if tracks[parent_idx].muted {
                has_muted_ancestor[idx] = true;
                break;
            }
            cursor = tracks[parent_idx].parent_group;
        }
    }

    if !tracks.iter().any(|t| t.soloed) {
        return tracks
            .iter()
            .enumerate()
            .map(|(idx, track)| {
                let audible = !track.muted && !has_muted_ancestor[idx];
                TrackAudibilityResult {
                    track_id: track.track_id,
                    audible,
                    newly_muted: track.was_audible && !audible,
                }
            })
            .collect();
    }

    let mut downstream_adj: Vec<Vec<usize>> = alloc::vec![Vec::new(); count];
    let mut upstream_adj: Vec<Vec<usize>> = alloc::vec![Vec::new(); count];
    let mut folder_children: Vec<Vec<usize>> = alloc::vec![Vec::new(); count];

    for (src_idx, track) in tracks.iter().enumerate() {
        if let Some(parent_id) = track.parent_group
            && let Some(&parent_idx) = id_to_idx.get(&parent_id)
            && parent_idx != src_idx
        {
            folder_children[parent_idx].push(src_idx);
        }
        for &dst_id in &track.downstream_targets {
            if let Some(&dst_idx) = id_to_idx.get(&dst_id)
                && dst_idx != src_idx
            {
                downstream_adj[src_idx].push(dst_idx);
                upstream_adj[dst_idx].push(src_idx);
            }
        }
    }

    let mut in_soloed_folder = alloc::vec![false; count];
    let mut ancestor_of_soloed = alloc::vec![false; count];
    let mut stack: Vec<usize> = Vec::with_capacity(count);

    for (idx, track) in tracks.iter().enumerate() {
        if track.soloed {
            stack.push(idx);
            let mut cursor = track.parent_group;
            let mut steps = 0usize;
            while let Some(parent_id) = cursor {
                if steps >= count {
                    break;
                }
                steps += 1;
                let Some(&parent_idx) = id_to_idx.get(&parent_id) else {
                    break;
                };
                ancestor_of_soloed[parent_idx] = true;
                cursor = tracks[parent_idx].parent_group;
            }
        }
    }

    while let Some(folder_idx) = stack.pop() {
        for &child_idx in &folder_children[folder_idx] {
            if !in_soloed_folder[child_idx] {
                in_soloed_folder[child_idx] = true;
                stack.push(child_idx);
            }
        }
    }

    let upstream_of_soloed = bfs_reachable(&upstream_adj, tracks, &in_soloed_folder);
    let downstream_of_soloed = bfs_reachable(&downstream_adj, tracks, &in_soloed_folder);

    tracks
        .iter()
        .enumerate()
        .map(|(idx, track)| {
            let keep_open = track.soloed
                || track.solo_safe
                || in_soloed_folder[idx]
                || ancestor_of_soloed[idx]
                || upstream_of_soloed[idx]
                || downstream_of_soloed[idx];
            let audible = keep_open && !track.muted && !has_muted_ancestor[idx];
            TrackAudibilityResult {
                track_id: track.track_id,
                audible,
                newly_muted: track.was_audible && !audible,
            }
        })
        .collect()
}

/// Computes all nodes reachable from soloed tracks (or soloed-folder descendants) across `adj`.
#[must_use]
fn bfs_reachable(
    adj: &[Vec<usize>],
    tracks: &[TrackAudibilitySpec],
    in_soloed_folder: &[bool],
) -> Vec<bool> {
    let count = tracks.len();
    let mut reachable = alloc::vec![false; count];
    let mut visited = alloc::vec![false; count];
    let mut stack = Vec::with_capacity(count);
    for (idx, track) in tracks.iter().enumerate() {
        if track.soloed || in_soloed_folder[idx] {
            visited[idx] = true;
            stack.push(idx);
        }
    }
    while let Some(cur) = stack.pop() {
        for &next in &adj[cur] {
            if !visited[next] {
                visited[next] = true;
                reachable[next] = true;
                stack.push(next);
            }
        }
    }
    reachable
}

/// Evaluates graph-aware solo-in-place audibility and collects `newly_muted_tracks`.
#[must_use]
pub fn compute_effective_track_audibility_with_transitions(
    tracks: &[TrackAudibilitySpec],
) -> TrackAudibilitySummary {
    let results = compute_effective_track_audibility(tracks);
    let newly_muted_tracks = newly_muted_track_ids(&results);
    TrackAudibilitySummary {
        results,
        newly_muted_tracks,
    }
}

/// Builds a [`TrackAudibilitySpec`] graph from engine [`Track`] definitions and evaluates audibility.
#[must_use]
pub fn compute_track_audibility_for_engine(tracks: &[Track]) -> Vec<TrackAudibilityResult> {
    compute_track_audibility_for_engine_with_transitions(tracks, None).results
}

/// Evaluates graph-aware audibility for engine [`Track`] definitions with optional prior audibility.
#[must_use]
pub fn compute_track_audibility_for_engine_with_transitions(
    tracks: &[Track],
    prev_audible: Option<&[bool]>,
) -> TrackAudibilitySummary {
    let mut node_to_track: HashMap<NodeId, usize> = HashMap::new();
    let mut master_track_id: Option<usize> = None;

    for track in tracks {
        if track.name.eq_ignore_ascii_case(MASTER_TRACK_NAME) {
            master_track_id = Some(track.id);
        }
        if let Some(TrackInputRouting::Generator(nid) | TrackInputRouting::AudioIn(nid, _)) =
            track.input_routing
        {
            node_to_track.insert(nid, track.id);
        }
        for &fx_node in &track.fx_chain {
            node_to_track.insert(fx_node, track.id);
        }
        if let Some(pre_fader_id) = track.pre_fader_node_id {
            node_to_track.insert(pre_fader_id, track.id);
        }
    }

    let mut id_to_spec_idx: HashMap<usize, usize> = HashMap::with_capacity(tracks.len());
    let mut specs: Vec<TrackAudibilitySpec> = tracks
        .iter()
        .enumerate()
        .map(|(idx, track)| {
            id_to_spec_idx.insert(track.id, idx);
            TrackAudibilitySpec {
                track_id: track.id,
                muted: track.mute,
                soloed: track.solo,
                solo_safe: track.solo_safe,
                was_audible: prev_audible
                    .and_then(|prev| prev.get(idx).copied())
                    .unwrap_or(!track.mute),
                parent_group: track.parent_group.map(|g| g as usize),
                downstream_targets: Vec::new(),
            }
        })
        .collect();

    let push_edge = |specs: &mut [TrackAudibilitySpec], src_idx: usize, dst_tid: usize| {
        if !specs[src_idx].downstream_targets.contains(&dst_tid) {
            specs[src_idx].downstream_targets.push(dst_tid);
        }
    };

    for (idx, track) in tracks.iter().enumerate() {
        match &track.output_routing {
            Some(TrackOutputRouting::SubBus(dst_tid)) => push_edge(&mut specs, idx, *dst_tid),
            Some(TrackOutputRouting::TargetNode(tgt_node, _)) => {
                if let Some(&dst_tid) = node_to_track.get(tgt_node) {
                    push_edge(&mut specs, idx, dst_tid);
                }
            }
            Some(TrackOutputRouting::MasterBus) => {
                if let Some(master_tid) = master_track_id
                    && master_tid != track.id
                {
                    push_edge(&mut specs, idx, master_tid);
                }
            }
            _ => {}
        }
        for send in &track.sends {
            if send.amount > 0.0
                && let Some(&dst_tid) = node_to_track.get(&send.target_node)
            {
                push_edge(&mut specs, idx, dst_tid);
            }
        }
        match &track.input_routing {
            Some(
                TrackInputRouting::TrackBus(src_tid) | TrackInputRouting::MidiTrackBus(src_tid),
            ) => {
                if let Some(&src_idx) = id_to_spec_idx.get(src_tid) {
                    push_edge(&mut specs, src_idx, track.id);
                }
            }
            Some(TrackInputRouting::NodeOutput(src_node, _)) => {
                if let Some(&src_tid) = node_to_track.get(src_node)
                    && let Some(&src_idx) = id_to_spec_idx.get(&src_tid)
                {
                    push_edge(&mut specs, src_idx, track.id);
                }
            }
            _ => {}
        }
    }

    compute_effective_track_audibility_with_transitions(&specs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::NodeId;

    #[test]
    fn track_new_has_sensible_defaults() {
        let track = Track::new(0, "Test Track");
        assert_eq!(track.id, 0);
        assert_eq!(track.name, "Test Track");
        assert_eq!(track.volume, 1.0);
        assert_eq!(track.pan, 0.0);
        assert!(!track.mute);
        assert!(!track.solo);
        assert_eq!(track.fx_chain.len(), 0);
        assert_eq!(track.sends.len(), 0);
        assert!(track.input_routing.is_none());
        assert!(track.output_routing.is_none());
        assert!(!track.is_aux);
        assert!(!track.is_frozen);
        assert!(track.frozen_cache.is_none());
        assert!(track.vca_group.is_none());
    }

    #[test]
    fn track_color_wraps_at_16() {
        let track = Track::new(17, "Wrap");
        assert_eq!(track.color, 1); // 17 % 16 = 1
        let track0 = Track::new(0, "Zero");
        assert_eq!(track0.color, 0);
    }

    #[test]
    fn track_builder_pattern() {
        let node_id = NodeId::new();
        let fx_id = NodeId::new();
        let track = Track::new(1, "Builder")
            .with_input(TrackInputRouting::Generator(node_id))
            .with_output(TrackOutputRouting::MasterBus)
            .with_fx(fx_id);

        assert!(track.input_routing.is_some());
        assert!(matches!(
            track.output_routing,
            Some(TrackOutputRouting::MasterBus)
        ));
        assert_eq!(track.fx_chain.len(), 1);
        assert_eq!(track.fx_chain[0], fx_id);
    }

    #[test]
    fn track_add_send() {
        let mut track = Track::new(0, "Send Test");
        let target = NodeId::new();
        let gain_node = NodeId::new();
        track.add_send(target, "input", 0.5, true, false, Some(gain_node));

        assert_eq!(track.sends.len(), 1);
        assert_eq!(track.sends[0].target_node, target);
        assert_eq!(track.sends[0].target_port, "input");
        assert_eq!(track.sends[0].amount, 0.5);
        assert!(track.sends[0].post_fx);
        assert!(!track.sends[0].post_fader);
        assert_eq!(track.sends[0].gain_node_id, Some(gain_node));
    }

    #[test]
    fn track_add_fx() {
        let mut track = Track::new(0, "FX Test");
        let fx1 = NodeId::new();
        let fx2 = NodeId::new();
        track.add_fx(fx1);
        track.add_fx(fx2);
        assert_eq!(track.fx_chain, &[fx1, fx2]);
    }

    #[test]
    fn track_get_param_value_returns_none() {
        let track = Track::new(0, "Param");
        assert!(track.get_param_value("volume").is_none());
        assert!(track.get_param_value("nonexistent").is_none());
    }

    #[test]
    fn xy_interaction_mode_cycles_forward() {
        let mode = XyInteractionMode::Latch;
        assert!(matches!(mode.next(1), XyInteractionMode::SpringFast));
        assert!(matches!(mode.next(2), XyInteractionMode::SpringSlow));
        // Full cycle
        assert!(matches!(mode.next(3), XyInteractionMode::Latch));
    }

    #[test]
    fn xy_interaction_mode_cycles_backward() {
        let mode = XyInteractionMode::Latch;
        // -1 mod 3 = 2 → SpringSlow
        assert!(matches!(mode.next(-1), XyInteractionMode::SpringSlow));
    }

    #[test]
    fn xy_target_cycles_through_all_variants() {
        let mut target = XyTarget::None;
        let expected = [
            XyTarget::Pitch,
            XyTarget::Pan,
            XyTarget::Resonance,
            XyTarget::SendLevel,
            XyTarget::Macro,
            XyTarget::Cutoff,
            XyTarget::Velocity,
            XyTarget::None, // wraps back
        ];
        for expected_val in &expected {
            target = target.next(1);
            assert_eq!(&target, expected_val);
        }
    }

    #[test]
    fn xy_target_default_functions() {
        assert_eq!(default_xy_target_x(), XyTarget::Cutoff);
        assert_eq!(default_xy_target_y(), XyTarget::Resonance);
    }

    #[test]
    fn track_input_routing_variants() {
        let generator = TrackInputRouting::Generator(NodeId::new());
        let bus = TrackInputRouting::TrackBus(5);
        let resample = TrackInputRouting::ResampleBus;

        // Verify they're distinct via Debug
        let gen_dbg = alloc::format!("{generator:?}");
        let bus_dbg = alloc::format!("{bus:?}");
        let resample_dbg = alloc::format!("{resample:?}");
        assert!(gen_dbg.contains("Generator"));
        assert!(bus_dbg.contains("TrackBus"));
        assert!(resample_dbg.contains("ResampleBus"));
    }

    #[test]
    fn vca_group_fields() {
        let vca = VcaGroup {
            id: 1,
            name: String::from("Group A"),
            volume: 0.8,
            mute: false,
        };
        assert_eq!(vca.id, 1);
        assert_eq!(vca.volume, 0.8);
        assert!(!vca.mute);
    }
}
