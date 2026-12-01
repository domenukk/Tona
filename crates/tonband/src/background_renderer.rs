use alloc::{boxed::Box, string::String, vec::Vec};

use crossbeam_channel::Sender;

use crate::{
    background_worker::BackgroundWorker,
    commands::{AudioCommand, RenderWire},
    graph::{ExecutionUnit, GraphNode, NodeDefinition, NodeId},
    offline_renderer::OfflineRenderContext,
};

/// A request to render a portion of the graph in the background.
#[derive(Debug)]
pub struct BackgroundRenderRequest {
    /// The nodes to be included in the rendering graph.
    pub nodes: Vec<(NodeId, Box<dyn GraphNode>)>,
    /// The topology wires.
    pub wires: Vec<RenderWire>,
    /// The execution order for the nodes.
    pub execution_order: Vec<Vec<ExecutionUnit>>,
    /// Node definitions.
    pub definitions: Vec<(NodeId, NodeDefinition)>,
    /// Modulation bindings.
    pub modulations: Vec<crate::graph::patch::ModulationBinding>,
    /// The duration of audio to render.
    pub duration_seconds: f64,
    /// The target node whose output we want to capture.
    pub target_node: NodeId,
    /// The sample rate for rendering.
    pub sample_rate: f64,
    /// The number of channels.
    pub channels: usize,
    /// Optional path to save the rendered output as a WAV file.
    pub output_path: Option<String>,
    /// The channel to send the result back to.
    pub reply_sender: Sender<BackgroundRenderResult>,
}

/// The result of a background rendering task.
#[derive(Debug)]
pub struct BackgroundRenderResult {
    /// The ID of the node that was rendered.
    pub target_node: NodeId,
    /// The rendered audio samples (interleaved).
    pub samples: Vec<f32>,
    /// The path where the audio was saved, if requested.
    pub output_path: Option<String>,
}

/// Manager for background rendering tasks.
#[derive(Debug)]
pub struct BackgroundRenderer {
    worker: BackgroundWorker<BackgroundRenderRequest>,
}

impl Default for BackgroundRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl BackgroundRenderer {
    /// Creates a new `BackgroundRenderer` and spawns its worker thread.
    #[must_use]
    pub fn new() -> Self {
        let worker = BackgroundWorker::new(
            "BackgroundRenderer",
            crate::background_analyzer::BACKGROUND_CHANNEL_CAPACITY,
            |request: BackgroundRenderRequest| {
                crate::logging::info!(
                    "Received background render request for node {:?}",
                    request.target_node
                );

                let reply_sender = request.reply_sender.clone();
                let result = process_render_request(request);

                if let Err(e) = reply_sender.send(result) {
                    crate::logging::error!("Failed to send background render result: {e:?}");
                }
            },
        );

        Self { worker }
    }

    /// Sends a request to the background renderer.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the request could not be sent because the background
    /// renderer's worker thread has stopped and its receiving channel is
    /// disconnected.
    pub fn request_render(
        &self,
        request: BackgroundRenderRequest,
    ) -> Result<(), alloc::boxed::Box<crossbeam_channel::SendError<BackgroundRenderRequest>>> {
        self.worker.send(request).map_err(Box::new)
    }
}

/// Processes a single background render request: spawns nodes, sets topology, renders.
fn process_render_request(request: BackgroundRenderRequest) -> BackgroundRenderResult {
    let sr = if request.sample_rate.is_finite() && request.sample_rate > 0.0 {
        request.sample_rate
    } else {
        f64::from(crate::constants::DEFAULT_SAMPLE_RATE)
    };
    let mut context = OfflineRenderContext::new(sr, request.channels);
    let cmd_sender = context.command_sender();

    for (id, node) in request.nodes {
        if let Err(e) = cmd_sender.send(AudioCommand::SpawnNode(id, node)) {
            crate::logging::error!("Failed to spawn node {id:?}: {e:?}");
        }
    }

    if let Err(e) = cmd_sender.send(AudioCommand::UpdateTopology {
        wires: request.wires,
        execution_order: request.execution_order,
        definitions: request.definitions,
        modulations: request.modulations,
    }) {
        crate::logging::error!("Failed to update topology: {e:?}");
    }

    if let Err(e) = cmd_sender.send(AudioCommand::SetMasterOutput(Some(request.target_node))) {
        crate::logging::error!("Failed to set background render target output: {e:?}");
    }

    context = context.with_bounce_mode(request.target_node);
    let samples = context.render(request.duration_seconds, |_progress| {});

    if let Some(ref path) = request.output_path {
        save_render_to_wav(path, &samples, sr, request.channels);
    }

    BackgroundRenderResult {
        target_node: request.target_node,
        samples,
        output_path: request.output_path,
    }
}

/// Saves rendered samples to a WAV file.
fn save_render_to_wav(path: &str, samples: &[f32], sample_rate: f64, channels: usize) {
    use crate::io::{BitDepth, DitherType, WavWriter};
    match std::fs::File::create(path) {
        Ok(file) => match WavWriter::new(
            file,
            sample_rate as u32,
            channels as u16,
            DitherType::None,
            BitDepth::Float32,
        ) {
            Ok(mut writer) => {
                if let Err(e) = writer.write_samples(samples) {
                    crate::logging::error!(
                        "Failed to write samples to background render WAV: {e:?}"
                    );
                }
                if let Err(e) = writer.finalize() {
                    crate::logging::error!("Failed to finalize background render WAV file: {e:?}");
                }
            }
            Err(e) => {
                crate::logging::error!("Failed to create background render WavWriter: {e:?}");
            }
        },
        Err(e) => {
            crate::logging::error!("Failed to create background render file at '{path}': {e:?}");
        }
    }
}

#[cfg(all(test, feature = "all_modules"))]
mod tests {
    use alloc::vec;

    use audio_engine_macros::audio_node;

    use super::*;
    use crate::{
        graph::{AudioBufferPool, NodeId, ProcessContext, Transport},
        modules::frozen_track::FrozenTrackNode,
    };

    const DUMMY_SAMPLE_VALUE: f32 = 0.5;

    #[audio_node]
    #[node(name = "Dummy", doc = "docs/dummy.md", source)]
    #[outputs(out(Audio, required, doc = "Dummy output"))]
    #[derive(Debug)]
    struct DummyNode {
        amplitude: f32,
    }

    impl Default for DummyNode {
        fn default() -> Self {
            Self {
                amplitude: DUMMY_SAMPLE_VALUE,
            }
        }
    }

    impl DummyNode {
        fn process(
            &self,
            _inputs: DummyNodeInputs,
            outputs: &mut DummyNodeOutputsWriter,
            frames: usize,
            pool: &mut AudioBufferPool,
            ctx: &ProcessContext<'_>,
        ) {
            let mut out = pool.get_audio_buffer(frames, ctx.channels);
            out.as_raw_mut()[..frames * ctx.channels].fill(self.amplitude);
            outputs.set_out(out, pool);
        }
    }

    #[test]
    fn test_background_prerender_and_freeze_workflow() -> Result<(), alloc::string::String> {
        use crate::graph::GraphNode;
        let target_node = NodeId::new();

        // 1. Render synchronously via `process_render_request` (avoiding background-thread OS
        //    scheduling jitter under heavy parallelism while testing the exact production pipeline).
        let (reply_tx, _reply_rx) = crossbeam_channel::bounded(1);
        let dummy_def = DummyNode::default().definition();
        let render_result = process_render_request(BackgroundRenderRequest {
            nodes: vec![(target_node, Box::new(DummyNode::default()))],
            wires: vec![],
            execution_order: vec![vec![ExecutionUnit::Node(target_node)]],
            definitions: vec![(target_node, dummy_def)],
            modulations: vec![],
            duration_seconds: 0.1,
            target_node,
            sample_rate: 44_100.0,
            channels: 2,
            output_path: None,
            reply_sender: reply_tx,
        });
        assert_eq!(render_result.target_node, target_node);
        let test_samples = render_result.samples;

        assert!(!test_samples.is_empty(), "Render produced no samples");
        assert!(
            test_samples
                .iter()
                .all(|&s| (s - DUMMY_SAMPLE_VALUE).abs() < 1e-5),
            "Background bounce of DummyNode must genuinely render {DUMMY_SAMPLE_VALUE} samples (first={:?})",
            test_samples.first()
        );

        // 2. Test seamless freeze node workflow
        let mut frozen_node = FrozenTrackNode::new();
        let mut pool = AudioBufferPool::new();
        let frames = test_samples.len() / 2;
        let mut audio_buffer = pool.get_audio_buffer(frames, 2);
        audio_buffer.as_raw_mut().copy_from_slice(&test_samples);
        frozen_node.load_frozen_audio(&audio_buffer);

        let transport = Transport {
            playing: true,
            ..Default::default()
        };
        let ctx = ProcessContext {
            sample_rate: 44100.0,
            transport: &transport,
            delta_time: 1.0 / 44100.0,
            channels: 2,
            node_id: NodeId::new(),
            precision: crate::graph::context::ProcessingPrecision::F32,
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_start_time: None,
            budget_micros: 0,
            hardware_input: None,
            realtime_safety_checks: false,
            param_slices: &crate::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            active_take: None,
            parameter_registry: &[],
            visualizer_config: crate::graph::context::VisualizerConfig::default(),
            subsystem_mask: crate::graph::RenderSubsystemMask::LIVE_ALL,
        };

        let inputs_batch = crate::graph::data_value::DataBatch::new(vec![]);

        let outputs_batch = <FrozenTrackNode as GraphNode>::process_buffer(
            &mut frozen_node,
            inputs_batch,
            128,
            &mut pool,
            &ctx,
        );

        if let Some(crate::graph::data_value::DataValue::Audio(out_buffer)) = outputs_batch.get(0) {
            assert!(
                (out_buffer.as_raw()[0] - 0.5).abs() < 1e-4,
                "Expected ~0.5, got {}",
                out_buffer.as_raw()[0]
            );
            Ok(())
        } else {
            Err(alloc::string::String::from(
                "Expected audio output from frozen track",
            ))
        }
    }
}
