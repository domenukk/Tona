//! In-context capture of a single graph node's primary audio output.
//!
//! Renders the complete, unmodified graph and records one node's output port through a
//! lock-free engine tracking tap, so the captured audio carries exactly the level, modulation,
//! and sidechain state the node has inside the full mix.

use alloc::{borrow::Cow, format, string::String, vec::Vec};

use audio_engine::{commands::AudioCommand, graph::SendProducer};

use crate::{
    runtime::{
        AudioRuntime,
        offline_render::{OFFLINE_PROCESS_BLOCK_FRAMES, checked_offline_frame_count},
    },
    types::CompiledGraph,
};

const TAP_RING_HEADROOM_SAMPLES: usize = 2048;
const TAP_MAX_CHANNELS: usize = 2;
/// Key in the engine's non-clusterable node table reserved for the freeze tap, so JIT chain
/// fusion never elides the tapped node's output buffer.
const TAP_NON_CLUSTERABLE_SLOT: usize = 20_000;
const DEFAULT_OUTPUT_PORT: &str = "out";

/// Stereo (or dual-mono) capture of one node's output.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeTapCapture {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    /// Channel count the node actually produced (`1` or `2`).
    pub source_channels: usize,
}

/// Renders `graph` for `duration_secs` and returns the audio produced at `node_name`'s first
/// output port.
///
/// # Errors
/// Returns an error string if the node is missing from the loaded runtime, the tap cannot be
/// registered, or the node produced no audio or an unsupported channel layout.
pub fn render_node_output_tap(
    graph: &CompiledGraph,
    node_name: &str,
    sample_rate: f32,
    duration_secs: f32,
) -> Result<NodeTapCapture, String> {
    let total_frames = usize::try_from(checked_offline_frame_count(duration_secs, sample_rate))
        .map_err(|err| format!("Cannot capture node '{node_name}': {err}"))?;
    if total_frames == 0 {
        return Err(format!(
            "Cannot capture node '{node_name}': zero frames requested"
        ));
    }

    let mut rt = AudioRuntime::new(sample_rate);
    rt.enable_spectrum = false;
    rt.load_graph(graph.clone(), false);

    let node_id = rt
        .name_to_node_id
        .get(node_name)
        .copied()
        .ok_or_else(|| format!("Cannot capture node '{node_name}': not present in runtime"))?;
    let dense_id = rt
        .context
        .state
        .node_id_to_dense
        .get(&node_id)
        .copied()
        .ok_or_else(|| format!("Cannot capture node '{node_name}': no engine slot"))?;
    let port_name = rt
        .context
        .state
        .node_definitions
        .get(dense_id)
        .and_then(|def| def.as_ref())
        .and_then(|def| def.outputs.first())
        .map_or_else(
            || String::from(DEFAULT_OUTPUT_PORT),
            |port| port.name.clone(),
        );

    rt.context
        .state
        .track_first_fx_nodes
        .insert(TAP_NON_CLUSTERABLE_SLOT, node_id);
    rt.context.state.transport.recording = true;
    // Match `AudioRuntime::render_offline` so the capture is sample-identical to an offline mix.
    rt.context.state.realtime_safety_checks = false;
    rt.context.state.auto_bypass_active = false;

    let capacity = total_frames * TAP_MAX_CHANNELS + TAP_RING_HEADROOM_SAMPLES;
    let (producer, mut consumer) = rtrb::RingBuffer::<f32>::new(capacity);
    let sender = rt.context.command_sender();
    sender
        .send(AudioCommand::AddTrackingTap {
            node_id,
            port_name: Cow::Owned(port_name),
            producer: SendProducer(producer),
            target_rate: None,
        })
        .map_err(|err| format!("Cannot register capture tap on '{node_name}': {err:?}"))?;
    let cmd_rx = sender.receiver();
    rt.context.state.process_incoming_commands(&cmd_rx);
    rt.context.state.pending_rebuild = true;
    rt.play();

    let mut scratch_l = [0.0_f32; OFFLINE_PROCESS_BLOCK_FRAMES];
    let mut scratch_r = [0.0_f32; OFFLINE_PROCESS_BLOCK_FRAMES];
    let mut rendered = 0_usize;
    while rendered < total_frames {
        let chunk = (total_frames - rendered).min(OFFLINE_PROCESS_BLOCK_FRAMES);
        rt.process(&mut scratch_l[..chunk], &mut scratch_r[..chunk]);
        rendered += chunk;
    }

    let captured_samples = consumer.slots();
    if captured_samples == 0 {
        return Err(format!(
            "Node '{node_name}' produced no audio on its output port during capture"
        ));
    }
    let source_channels = captured_samples / total_frames;
    if !(1..=TAP_MAX_CHANNELS).contains(&source_channels)
        || source_channels * total_frames != captured_samples
    {
        return Err(format!(
            "Node '{node_name}' capture has unsupported layout: {captured_samples} samples for {total_frames} frames"
        ));
    }

    let mut left = Vec::with_capacity(total_frames);
    let mut right = Vec::with_capacity(total_frames);
    for frame in 0..total_frames {
        let l = consumer
            .pop()
            .map_err(|err| format!("Capture of '{node_name}' truncated at frame {frame}: {err}"))?;
        let r = if source_channels == TAP_MAX_CHANNELS {
            consumer.pop().map_err(|err| {
                format!("Capture of '{node_name}' truncated at frame {frame}: {err}")
            })?
        } else {
            l
        };
        left.push(l);
        right.push(r);
    }

    Ok(NodeTapCapture {
        left,
        right,
        source_channels,
    })
}
