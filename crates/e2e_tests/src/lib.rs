//! End-to-end integration tests for tona.
//!
//! Shared test utilities live here and are re-exported for use across all
//! integration test files.

use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId, Transport},
    modules::sequencer::SequencerNode,
    offline_renderer::OfflineRenderContext,
};

/// Builds a standard Sequencer → Target-Node E2E test topology.
///
/// Eliminates ~80 lines of repeated boilerplate per test by encapsulating:
/// - `OfflineRenderContext` creation
/// - Sequencer + target node spawning
/// - Topology wiring (single wire from sequencer to target)
/// - Transport setup
/// - Sequencer data with MIDI notes
/// - Render execution
///
/// # Example
///
/// ```
/// use audio_engine::{graph::NodeId, modules::SynthNode};
/// use e2e_tests::{PipelineBuilder, assert_non_silent};
///
/// let synth_id = NodeId::new();
/// let samples = PipelineBuilder::new(44100.0, 1)
///     .with_node(synth_id, SynthNode::new(8))
///     .with_notes(&[(0.0, 60, 4.0, 1.0)])
///     .render(0.5);
/// assert_non_silent(&samples, 0.01, "synth output");
/// ```
pub struct PipelineBuilder {
    sample_rate: f64,
    channels: usize,
    bpm: f64,
    target_port: usize,
    notes: Vec<(f32, u8, f32, f32)>,
    target: Option<(NodeId, Box<dyn GraphNode>)>,
    extra_messages: Vec<(NodeId, GraphMessage)>,
}

impl std::fmt::Debug for PipelineBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PipelineBuilder")
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("bpm", &self.bpm)
            .field("target_port", &self.target_port)
            .field("notes", &self.notes)
            .field("has_target", &self.target.is_some())
            .field("extra_messages_count", &self.extra_messages.len())
            .finish()
    }
}

impl PipelineBuilder {
    /// Creates a new builder with the given sample rate and channel count.
    #[must_use]
    pub fn new(sample_rate: f64, channels: usize) -> Self {
        Self {
            sample_rate,
            channels,
            bpm: 120.0,
            target_port: 0,
            notes: Vec::new(),
            target: None,
            extra_messages: Vec::new(),
        }
    }

    /// Sets the BPM for the transport (default: 120).
    #[must_use]
    pub const fn with_bpm(mut self, bpm: f64) -> Self {
        self.bpm = bpm;
        self
    }

    /// Sets the target port on the node that receives the sequencer MIDI output.
    #[must_use]
    pub const fn with_target_port(mut self, port: usize) -> Self {
        self.target_port = port;
        self
    }

    /// Registers the target node to process audio.
    #[must_use]
    pub fn with_node(mut self, id: NodeId, node: impl GraphNode + 'static) -> Self {
        self.target = Some((id, Box::new(node)));
        self
    }

    /// Adds MIDI notes as `(step, note, duration, velocity)` tuples.
    #[must_use]
    pub fn with_notes(mut self, notes: &[(f32, u8, f32, f32)]) -> Self {
        self.notes.extend_from_slice(notes);
        self
    }

    /// Queues an extra graph message to send before rendering.
    #[must_use]
    pub fn with_message(mut self, node_id: NodeId, message: GraphMessage) -> Self {
        self.extra_messages.push((node_id, message));
        self
    }

    /// Builds the topology, renders for `duration_secs`, and returns the output buffer.
    ///
    /// # Panics
    ///
    /// Panics if no target node was set via [`with_node`](Self::with_node).
    pub fn render(self, duration_secs: f64) -> Vec<f32> {
        let (node_id, node) = self.target.expect("PipelineBuilder: target node required");
        let node_def = node.definition();

        let mut context = OfflineRenderContext::new(self.sample_rate, self.channels);
        let sequencer_id = NodeId::new();
        let sender = context.command_sender();

        sender
            .send(AudioCommand::SpawnNode(
                sequencer_id,
                Box::new(SequencerNode::default()),
            ))
            .expect("spawn sequencer");

        sender
            .send(AudioCommand::SpawnNode(node_id, node))
            .expect("spawn target node");

        sender
            .send(AudioCommand::UpdateTopology {
                modulations: vec![],
                wires: vec![RenderWire {
                    source: sequencer_id,
                    source_port: 0,
                    target: node_id,
                    target_port: self.target_port,
                    feedback: false,
                }],
                execution_order: vec![
                    vec![ExecutionUnit::Node(sequencer_id)],
                    vec![ExecutionUnit::Node(node_id)],
                ],
                definitions: vec![
                    (sequencer_id, SequencerNode::default().definition()),
                    (node_id, node_def),
                ],
            })
            .expect("update topology");

        sender
            .send(AudioCommand::SetMasterOutput(Some(node_id)))
            .expect("set master output");

        sender
            .send(AudioCommand::UpdateTransport(Transport {
                playing: true,
                bpm: self.bpm as f32,
                position: 0.0,
                position_samples: 0,
                ..Default::default()
            }))
            .expect("update transport");

        if !self.notes.is_empty() {
            let mut seq_data = SequencerData::default();
            seq_data.clear(0);
            for &(step, note, duration, velocity) in &self.notes {
                seq_data.tracks[0].patterns[0].add_note(NoteEvent {
                    step,
                    note,
                    duration,
                    velocity,
                    probability: 1.0,
                    ..Default::default()
                });
            }
            sender
                .send(AudioCommand::SendNodeMessage(
                    sequencer_id,
                    GraphMessage::UpdateSequencer(Box::new(seq_data)),
                ))
                .expect("update sequencer");
        }

        for (id, msg) in self.extra_messages {
            sender
                .send(AudioCommand::SendNodeMessage(id, msg))
                .expect("send extra message");
        }

        sender
            .send(AudioCommand::ForceRebuild)
            .expect("force rebuild");

        context.render(duration_secs, |_| {})
    }
}

/// Asserts all samples in the buffer are finite and not NaN.
///
/// # Panics
///
/// Panics if any sample is non-finite (NaN or infinity).
pub fn assert_all_finite(samples: &[f32], context: &str) {
    for (i, &s) in samples.iter().enumerate() {
        assert!(
            s.is_finite(),
            "{context}: non-finite sample at index {i}: {s}"
        );
    }
}

/// Asserts at least some samples have non-trivial amplitude.
///
/// # Panics
///
/// Panics if the maximum amplitude in `samples` does not exceed `min_amplitude`.
pub fn assert_non_silent(samples: &[f32], min_amplitude: f32, context: &str) {
    let max_amp = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_amp > min_amplitude,
        "{context}: output is too quiet (max amplitude: {max_amp}, minimum required: {min_amplitude})"
    );
}

/// Asserts no samples exceed the given absolute threshold (anti-clipping check).
///
/// # Panics
///
/// Panics if the maximum amplitude in `samples` exceeds `ceiling`.
pub fn assert_no_clipping(samples: &[f32], ceiling: f32, context: &str) {
    let max_amp = samples.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_amp <= ceiling,
        "{context}: output exceeds ceiling {ceiling} (max amplitude: {max_amp})"
    );
}
