use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};

use crate::{
    data_model::arranger::ParameterId,
    events::TimedMidiEvent,
    graph::{DataValue, ExecutionUnit, GraphMessage, GraphNode, NodeId, Transport},
};

/// Maps a MIDI CC or similar binding to a continuous parameter on a graph node.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct MidiParameterMapping {
    /// Node whose parameter should be controlled.
    pub target_node: NodeId,
    /// Parameter to control.
    pub target_param: ParameterId,
    /// Minimum output value (mapped from CC 0).
    pub min_val: f32,
    /// Maximum output value (mapped from CC 127).
    pub max_val: f32,
}

/// Routing configuration sent as part of an `AudioCommand::UpdateTrackRouting`.
#[derive(Debug)]
pub struct TrackRoutingData {
    /// Dense track index.
    pub track_id: usize,
    /// Input routing (e.g. hardware input, bus, or none).
    pub input: Option<crate::track::TrackInputRouting>,
    /// Node that receives the track's final output.
    pub output_node: Option<NodeId>,
    /// Routing descriptor for the track's output bus.
    pub output_routing: Option<crate::track::TrackOutputRouting>,
    /// First node in the track's FX chain.
    pub first_fx_node: Option<NodeId>,
    /// Auxiliary send routings.
    pub sends: Option<Vec<crate::track::SendRouting>>,
}

/// Instructions sent from the UI/controller thread to the real-time audio
/// engine.  Each variant describes a single atomic mutation of the engine's
/// graph, transport, or I/O state.
#[derive(Debug)]
pub enum AudioCommand {
    /// Instantiate a new processing node in the graph.
    SpawnNode(NodeId, Box<dyn GraphNode>),
    /// Remove a node from the graph.
    DespawnNode(NodeId),
    /// Replace the entire graph topology (wires, execution order, definitions).
    UpdateTopology {
        wires: Vec<RenderWire>,
        execution_order: Vec<Vec<ExecutionUnit>>,
        definitions: Vec<(NodeId, crate::graph::NodeDefinition)>,
        modulations: Vec<crate::graph::patch::ModulationBinding>,
    },
    /// Update a node parameter by name (f32 shorthand).
    UpdateParam(NodeId, alloc::borrow::Cow<'static, str>, f32),
    /// Update a node parameter by index (f32 shorthand).
    UpdateParamIndexed(NodeId, u32, f32),
    /// Set a node's output gain.
    SetGain(NodeId, f32),
    /// Update a node parameter by name with an arbitrary `DataValue`.
    UpdateNodeParameter(NodeId, alloc::borrow::Cow<'static, str>, DataValue),
    /// Set a string-typed parameter on a node.
    SetStringParameter(NodeId, alloc::borrow::Cow<'static, str>, String),
    /// Inject MIDI events into a node.
    InjectMidi(NodeId, Vec<TimedMidiEvent>),
    /// Inject a single sample-accurate MIDI event into a node with zero heap allocations.
    InjectMidiEvent(NodeId, TimedMidiEvent),
    /// Load a sample into a sampler node at the given pad/note slot.
    LoadSample {
        /// Target sampler node ID.
        node_id: NodeId,
        /// MIDI note or pad number to assign the sample to.
        note: u8,
        /// The raw sample data (interleaved float PCM).
        data: alloc::sync::Arc<Vec<f32>>,
        /// Original sample rate of the audio data.
        sample_rate: Option<f32>,
        /// Number of audio channels.
        channels: Option<usize>,
        /// Detected or assumed BPM of the source material.
        base_bpm: Option<f32>,
        /// Velocity layer index.
        layer: u8,
    },
    /// Load a plugin by path into a node.
    LoadPlugin(NodeId, String),
    /// Load a plugin from a serialized binary blob into a node.
    LoadPluginBlob(NodeId, Vec<u8>),
    /// Send an arbitrary graph message to a specific node.
    SendNodeMessage(NodeId, GraphMessage),
    /// Designate a node as the master output bus.
    SetMasterOutput(Option<NodeId>),
    /// Force a full graph rebuild (re-schedule and re-allocate).
    ForceRebuild,
    /// Replace the entire transport state (including an explicit seek to `position`).
    UpdateTransport(Transport),
    /// Update non-positional transport settings (looping, time signature, speed, SMPTE)
    /// while preserving the audio thread's sample-accurate playhead.
    UpdateTransportConfig {
        playback_speed: f32,
        time_sig_map: alloc::sync::Arc<Vec<(f64, u16, u16)>>,
        loop_enabled: bool,
        loop_start: f64,
        loop_end: f64,
        smpte_frame_rate: f32,
        smpte_offset_seconds: f64,
    },
    /// Start or stop playback.
    SetTransportPlaying(bool),
    /// Arm or disarm recording.
    SetTransportRecording(bool),
    /// Set the transport tempo in BPM.
    SetTransportTempo(f32),
    /// Enable or disable Ableton Link synchronization.
    SetAbletonLinkEnabled(bool),
    /// Process an incoming MIDI clock tick at the given timestamp.
    MidiClockTick(u64),
    /// Process an incoming MTC quarter-frame message.
    MtcQuarterFrame(u8),
    /// Lock or unlock a parameter so it is not overwritten by automation.
    SetParameterOverride {
        node_id: NodeId,
        param_name: alloc::borrow::Cow<'static, str>,
        active: bool,
    },
    /// Begin recording audio into a sampler pad.
    StartRecording {
        pad: u8,
    },
    /// Stop recording and optionally trim trailing silence (in samples).
    StopRecording {
        trim: u32,
    },
    /// Toggle reverse playback for a sampler pad.
    ToggleReverse {
        pad: usize,
    },
    /// Load sample headers from storage into local Sampler cache
    LoadSamples,
    /// Enable or disable the retroactive ("Time Machine") audio ring buffer
    EnableRetroactiveRecording {
        enabled: bool,
    },
    /// Capture the last N seconds from the retro ring buffer and save to a pad
    CaptureRetroactiveToPad {
        pad: u8,
        /// How many seconds of audio to capture (max = ring buffer length)
        seconds: f32,
    },
    /// Sync RAM-cached sample data to the sampler
    SetFlexData(usize, Option<alloc::sync::Arc<alloc::vec::Vec<f32>>>),
    /// Toggle reverse playback of a loaded sample slot.
    ToggleSampleReverse(u8),
    /// Update the global arranger state
    #[cfg(feature = "all_modules")]
    UpdateArranger(Box<crate::modules::arranger::ArrangerState>),
    /// Set the maximum number of simultaneous polyphonic voices.
    SetMaxGlobalVoices(usize),
    /// Enable or disable real-time safety assertions (debug builds).
    SetRealtimeSafetyChecks(bool),
    /// Set a pad's choke group (0=A, 1=B, 2=C, 3=D, None=Off)
    SetChokeGroup(u8, Option<u8>),
    /// Set a pad's link target (None = Off, 0-15 = Pad index)
    SetPadLink(u8, Option<u8>),
    /// Add an internal audio tap for Direct-to-Disk Recording
    AddTrackingTap {
        node_id: NodeId,
        port_name: alloc::borrow::Cow<'static, str>,
        producer: crate::graph::SendProducer<f32>,
        target_rate: Option<f64>,
    },
    /// Remove an internal audio tap
    RemoveTrackingTap {
        node_id: NodeId,
        port_name: alloc::borrow::Cow<'static, str>,
    },
    /// Update automation curves without full topology rebuild
    #[cfg(feature = "all_modules")]
    UpdateAutomation(Vec<crate::data_model::arranger::AutomationCurve>),
    UpdateTrackRouting(Box<TrackRoutingData>),
    AddMidiMapping {
        binding: crate::events::MidiBinding,
        mapping: MidiParameterMapping,
    },
    RemoveMidiMapping {
        binding: crate::events::MidiBinding,
    },
    /// Remove all MIDI CC→parameter mappings at the engine level.
    ClearAllMidiMappings,
    /// Play a clip in the session launcher
    PlayClip {
        track_index: usize,
        scene_index: usize,
    },
    /// Play all clips in a scene
    PlayScene {
        scene_index: usize,
    },
    /// Record a new clip
    RecordClip {
        track_index: usize,
        scene_index: usize,
    },
    /// Update VCA group parameters
    UpdateVcaGroup {
        vca_group_id: usize,
        volume: f32,
        mute: bool,
    },
    /// Assign a track to a VCA group
    AssignTrackToVcaGroup {
        track_id: usize,
        vca_group_id: Option<usize>,
    },
    /// Clear track overrides and return playback to arranger
    BackToArrangement,
    /// Separate stems of an `AudioClip` offline using tract-onnx
    SeparateStems {
        node_id: NodeId,
        model_path: String,
    },
    /// Dump captured retrospective MIDI events to the armed track
    DumpRetrospectiveMidi,
    /// Freeze or unfreeze a track
    SetTrackFrozen {
        track_id: usize,
        is_frozen: bool,
    },
    /// Load frozen audio cache into the engine
    SetTrackFrozenCache {
        track_id: usize,
        cache: Option<alloc::sync::Arc<alloc::vec::Vec<f32>>>,
    },
    /// Select the active comping take for a track
    SelectCompingTake {
        track_id: usize,
        take_id: Option<usize>,
    },
    /// Dynamically update the active rendering and I/O subsystem bitmask.
    SetSubsystemMask(crate::graph::RenderSubsystemMask),
    /// Explicitly set the bypass state of a node and recompute active reachability.
    SetNodeBypass(NodeId, bool),
    /// Atomically swap a pre-compiled, verified off-RT topology plan into the audio thread.
    ApplyCompiledPlan(Box<crate::plan_builder::CompiledTopologyPlan>),
    /// Add or update a modulation matrix route evaluated on the real-time audio thread.
    SetModulationRoute(crate::modulation::ModRoute),
    /// Remove an existing modulation matrix route by source and target.
    RemoveModulationRoute {
        source: crate::modulation::ModSourceId,
        target: crate::modulation::ModTargetId,
    },
    /// Update one of the 16 performance macro knobs (`0..16`, clamped to `[0.0, 1.0]`).
    SetMacroKnob {
        index: u8,
        value: f32,
    },
    /// Configure an indexed LFO bank (`0..16`) in `ModulationRuntime`.
    SetModulationLfoConfig(crate::engine::modulation_runtime::ModulationLfoConfig),
    /// Attach or clear the piecewise [`crate::graph::TempoMap`] on [`Transport`].
    SetTempoMap(Option<crate::graph::TempoMap>),
    /// Set global (`node_id = None`) or per-node (`node_id = Some(id)`) automation recording mode.
    SetAutomationMode {
        node_id: Option<NodeId>,
        mode: crate::data_model::AutomationMode,
    },
    /// Register or clear a track's explicit pre-fader tap node ID for pre-fader sends/cue taps.
    SetTrackPreFaderNode {
        track_id: usize,
        pre_fader_node: Option<NodeId>,
    },
    /// Inject up to 8 MIDI events inline without heap allocation on sender or audio thread.
    InjectMidiInline(NodeId, heapless::Vec<TimedMidiEvent, 8>),
    /// Update a node parameter using a compile-time `&'static str` name (`0` allocs, `0` drops).
    UpdateParamStatic(NodeId, &'static str, f32),
    /// Update normalized or frame-indexed `(start, end)` slice regions from a boxed slice,
    /// retiring the allocation via the deferred-drop ring (`0` RT allocs, `0` RT deallocs).
    SetSliceRegions(NodeId, Box<[(f32, f32)]>),
    /// Update a batch of up to 16 `(start, end)` slice regions inline at `offset` within
    /// `total_len` (`<= 64`) with `0` heap allocations on both sender and audio thread.
    SetSliceRegionsInline {
        node_id: NodeId,
        offset: u8,
        total_len: u8,
        regions: heapless::Vec<(f32, f32), 16>,
    },
}

/// Maximum number of inline MIDI events carried by a single [`AudioCommand::InjectMidiInline`].
pub const INJECT_MIDI_INLINE_CAPACITY: usize = 8;
/// Maximum number of inline slice regions carried per [`AudioCommand::SetSliceRegionsInline`] batch.
pub const SLICE_REGIONS_INLINE_BATCH_CAPACITY: usize = 16;
/// Maximum number of slice regions supported without reallocation (`64` slices = `4` inline batches).
pub const MAX_ZERO_ALLOC_SLICE_REGIONS: usize = 64;

impl AudioCommand {
    /// Constructs a zero-allocation [`AudioCommand::InjectMidiInline`] carrying a single MIDI event.
    #[inline]
    #[must_use]
    pub fn inject_midi_single(node_id: NodeId, event: TimedMidiEvent) -> Self {
        let mut inline = heapless::Vec::new();
        if inline.push(event).is_err() {
            debug_assert!(false, "INJECT_MIDI_INLINE_CAPACITY >= 1");
        }
        Self::InjectMidiInline(node_id, inline)
    }

    /// Constructs a zero-allocation [`AudioCommand::InjectMidiInline`] from up to 8 events.
    ///
    /// Events beyond [`INJECT_MIDI_INLINE_CAPACITY`] are truncated while preserving release events.
    #[must_use]
    pub fn inject_midi_inline(node_id: NodeId, events: &[TimedMidiEvent]) -> Self {
        let mut inline = heapless::Vec::new();
        for &ev in events {
            if inline.push(ev).is_err()
                && crate::dsp::sub_block_slicer::is_note_release_event(&ev.event)
                && let Some(idx) = inline.iter().rposition(|existing| {
                    !crate::dsp::sub_block_slicer::is_note_release_event(&existing.event)
                })
            {
                inline.remove(idx);
                if inline.push(ev).is_err() {
                    debug_assert!(false, "slot freed immediately before push");
                }
            }
        }
        Self::InjectMidiInline(node_id, inline)
    }

    /// Constructs a zero-allocation [`AudioCommand::UpdateParamStatic`].
    #[inline]
    #[must_use]
    pub const fn update_param_static(
        node_id: NodeId,
        param_name: &'static str,
        value: f32,
    ) -> Self {
        Self::UpdateParamStatic(node_id, param_name, value)
    }

    /// Constructs [`AudioCommand::SetSliceRegions`] for off-RT retirement via `DeferredDropRing`.
    #[inline]
    #[must_use]
    pub const fn set_slice_regions_boxed(node_id: NodeId, slices: Box<[(f32, f32)]>) -> Self {
        Self::SetSliceRegions(node_id, slices)
    }

    /// Splits up to [`MAX_ZERO_ALLOC_SLICE_REGIONS`] (`64`) `(start, end)` slice regions into
    /// `1..=4` zero-heap-allocation [`AudioCommand::SetSliceRegionsInline`] commands.
    #[must_use]
    pub fn set_slice_regions_inline_batches(
        node_id: NodeId,
        slices: &[(f32, f32)],
    ) -> heapless::Vec<Self, 4> {
        let clamped_len = slices.len().min(MAX_ZERO_ALLOC_SLICE_REGIONS);
        let total_len_u8 = clamped_len as u8;
        let mut batches = heapless::Vec::new();
        if clamped_len == 0 {
            let empty_cmd = Self::SetSliceRegionsInline {
                node_id,
                offset: 0,
                total_len: 0,
                regions: heapless::Vec::new(),
            };
            if batches.push(empty_cmd).is_err() {
                debug_assert!(false, "batches capacity >= 1");
            }
            return batches;
        }
        let mut offset = 0usize;
        while offset < clamped_len {
            let end = (offset + SLICE_REGIONS_INLINE_BATCH_CAPACITY).min(clamped_len);
            let mut regions = heapless::Vec::new();
            for &pair in &slices[offset..end] {
                if regions.push(pair).is_err() {
                    break;
                }
            }
            let cmd = Self::SetSliceRegionsInline {
                node_id,
                offset: offset as u8,
                total_len: total_len_u8,
                regions,
            };
            if batches.push(cmd).is_err() {
                break;
            }
            offset = end;
        }
        batches
    }
}

/// Actions that can be undone, sent from audio thread to UI
#[derive(Debug)]
pub enum UndoAction {
    /// A node was spawned
    NodeSpawned(NodeId),
    /// A node was despawned, contains the node state for restoration
    NodeDespawned(NodeId, Box<dyn GraphNode>),
    /// A parameter was updated, contains the previous and new values.
    ParamUpdated {
        node_id: NodeId,
        name: alloc::borrow::Cow<'static, str>,
        old_value: f32,
        new_value: f32,
    },
    /// A clip was modified (moved, resized, etc.), contains previous clip state
    ClipEdited {
        track_index: usize,
        clip_index: usize,
        old_clip: Box<crate::data_model::arranger::Clip>,
    },
    /// Routing topology was updated, contains previous wires
    RoutingChanged { old_wires: Vec<RenderWire> },
    /// MIDI data was edited, contains previous MIDI events
    MidiEdited {
        track_index: usize,
        clip_index: usize,
        old_events: Vec<crate::data_model::arranger::ClipMidiEvent>,
    },
}

/// Compiled render-graph topology: the set of wires and processing order.
#[derive(Default, Clone, Debug)]
pub struct RenderTopology {
    /// All connections between nodes.
    pub wires: Vec<RenderWire>,
    /// Topologically sorted node execution order.
    pub execution_order: Vec<NodeId>,
}

/// A single connection between two nodes in the render graph.
#[derive(Clone, Debug)]
pub struct RenderWire {
    /// Source node ID.
    pub source: NodeId,
    /// Output port index on the source node.
    pub source_port: usize,
    /// Destination node ID.
    pub target: NodeId,
    /// Input port index on the destination node.
    pub target_port: usize,
    /// Whether this wire is a feedback (back-edge) connection.
    pub feedback: bool,
}

// GraphMessage is imported from graph.rs

// IPC Commands — Serializable messages for out-of-process UI (Core 0 ↔ Core 1)

/// Lightweight, `no_std`-compatible commands for inter-core / inter-process communication.
///
/// These are designed to be serialized via `postcard` (or any `serde` backend)
/// and sent over a lock-free SPSC byte ring buffer between the UI context
/// (Core 0 / external hardware) and the real-time audio context (Core 1).
///
/// Unlike [`AudioCommand`], these are `Copy` + fixed-size + allocation-free.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum IpcCommand {
    /// Set a parameter on a node by integer index (zero string comparison).
    SetParam {
        /// Target node ID.
        node_id: u32,
        /// Node-local parameter index.
        param_idx: u32,
        /// New parameter value (plain, not normalized).
        value: f32,
    },

    /// Begin a parameter gesture (for DAW automation recording).
    /// The host should record this as the start of a user interaction.
    BeginGesture {
        /// Target node ID.
        node_id: u32,
        /// Node-local parameter index.
        param_idx: u32,
    },

    /// End a parameter gesture.
    EndGesture {
        /// Target node ID.
        node_id: u32,
        /// Node-local parameter index.
        param_idx: u32,
    },

    /// Inject a MIDI note-on event with sample-accurate timing.
    NoteOn {
        /// Sample offset within the current block.
        timing: u32,
        /// MIDI channel (0-15).
        channel: u8,
        /// MIDI note number (0-127).
        note: u8,
        /// Velocity (0.0 to 1.0).
        velocity: f32,
    },

    /// Inject a MIDI note-off event with sample-accurate timing.
    NoteOff {
        /// Sample offset within the current block.
        timing: u32,
        /// MIDI channel (0-15).
        channel: u8,
        /// MIDI note number (0-127).
        note: u8,
    },

    /// Set transport playing state.
    SetPlaying(bool),

    /// Set transport tempo.
    SetTempo(f32),

    /// Process parameter changes when audio is paused (flush mode).
    Flush,
}

/// Status messages sent from DSP back to UI.
///
/// Sent over the `DSP_TO_UI` SPSC byte ring buffer.
/// Most variants are lightweight and fixed-size. `VisualizerReady` carries
/// an `Arc<Vec<f32>>` for safe, zero-copy buffer sharing between the DSP
/// and UI threads without raw pointer manipulation.
#[derive(Debug, Clone, serde::Serialize)]
pub enum IpcStatus {
    /// A parameter's display value has changed.
    ParamValue {
        /// Source node ID.
        node_id: u32,
        /// Node-local parameter index.
        param_idx: u32,
        /// Current value.
        value: f32,
    },

    /// A visualizer buffer is ready for the UI to read.
    VisualizerReady {
        /// Source node ID.
        node_id: u32,
        /// Shared reference to the visualizer sample buffer.
        /// The producer fills the buffer and wraps it in an `Arc`;
        /// the consumer reads from it and drops its handle when done.
        #[serde(skip)]
        shared_buffer: Arc<Vec<f32>>,
    },

    /// Transport state update.
    TransportUpdate {
        /// Whether transport is playing.
        playing: bool,
        /// Current beat position.
        beat_position: f64,
        /// Current tempo in BPM.
        tempo: f32,
    },
}

impl PartialEq for IpcStatus {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::ParamValue {
                    node_id: a_nid,
                    param_idx: a_idx,
                    value: a_val,
                },
                Self::ParamValue {
                    node_id: b_nid,
                    param_idx: b_idx,
                    value: b_val,
                },
            ) => a_nid == b_nid && a_idx == b_idx && a_val == b_val,
            (
                Self::VisualizerReady {
                    node_id: a_nid,
                    shared_buffer: a_buf,
                },
                Self::VisualizerReady {
                    node_id: b_nid,
                    shared_buffer: b_buf,
                },
            ) => a_nid == b_nid && Arc::ptr_eq(a_buf, b_buf),
            (
                Self::TransportUpdate {
                    playing: a_p,
                    beat_position: a_bp,
                    tempo: a_t,
                },
                Self::TransportUpdate {
                    playing: b_p,
                    beat_position: b_bp,
                    tempo: b_t,
                },
            ) => a_p == b_p && a_bp == b_bp && a_t == b_t,
            _ => false,
        }
    }
}
