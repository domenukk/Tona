use bevy::prelude::*;
pub use clack_host_node::{
    AudioPortConfig, ClapNode as RawClapNode, ClapProcessor, TonaRackHost, TonaRackHostMainThread,
    TonaRackHostShared,
};

/// A Bevy-aware wrapper around `clack_host_node::ClapNode`.
pub struct ClapNode(
    pub RawClapNode,
    pub std::sync::Arc<std::sync::atomic::AtomicU32>,
);

impl std::fmt::Debug for ClapNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ClapNode")
    }
}

impl ClapNode {
    /// `new` function.
    /// # Errors
    ///
    /// Returns an error if the CLAP audio processor fails to initialize.
    pub fn new(
        processor: Option<ClapProcessor>,
        bundle: Option<std::sync::Arc<clack_host::bundle::PluginBundle>>,
        input_port_configs: Vec<AudioPortConfig>,
        output_port_configs: Vec<AudioPortConfig>,
        owner_entity: Entity,
        param_update_sender: Option<crossbeam_channel::Sender<(u64, u32, f64)>>,
        destruction_sender: Option<
            crossbeam_channel::Sender<(
                u64,
                clack_host::process::StoppedPluginAudioProcessor<TonaRackHost>,
            )>,
        >,
    ) -> Result<Self, String> {
        let raw_node = RawClapNode::new(
            processor,
            bundle,
            input_port_configs,
            output_port_configs,
            owner_entity.to_bits(),
            param_update_sender,
            destruction_sender,
        )?;
        Ok(Self(
            raw_node,
            std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0)),
        ))
    }
}

impl std::ops::Deref for ClapNode {
    type Target = RawClapNode;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ClapNode {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl audio_engine::graph::GraphNode for ClapNode {
    audio_engine::impl_graph_node_as_any!();

    fn definition(&self) -> audio_engine::graph::NodeDefinition {
        let mut def = self.0.definition();
        for input in &mut def.inputs {
            if input.name == "audio" || input.name == "audio_in" {
                input.required = audio_engine::graph::PortType::Optional;
            }
        }
        for output in &mut def.outputs {
            if output.name == "audio_out" {
                output.required = audio_engine::graph::PortType::Optional;
            }
        }
        def
    }

    fn set_parameter(&mut self, name: &str, value: audio_engine::graph::DataValue) {
        self.0.set_parameter(name, value);
    }

    fn handle_message(&mut self, msg: audio_engine::graph::GraphMessage) {
        self.0.handle_message(msg);
    }

    fn latency_samples(&self) -> u32 {
        self.0.latency_samples()
    }

    fn tail_samples(&self) -> u32 {
        self.0.tail_samples()
    }

    fn process_buffer(
        &mut self,
        inputs: audio_engine::graph::DataBatch,
        frames: usize,
        pool: &mut audio_engine::graph::AudioBufferPool,
        context: &audio_engine::graph::ProcessContext,
    ) -> audio_engine::graph::DataBatch {
        let start = std::time::Instant::now();
        let result = self.0.process_buffer(inputs, frames, pool, context);
        let elapsed = start.elapsed();

        // Calculate CPU% using the live engine sample rate and guarding against zero-frame blocks.
        let cpu_percent = if frames > 0 {
            let buffer_duration = frames as f64 / context.sample_rate.max(1.0);
            ((elapsed.as_secs_f64() / buffer_duration) * 100.0) as f32
        } else {
            0.0
        };

        self.1
            .store(cpu_percent.to_bits(), std::sync::atomic::Ordering::Relaxed);

        result
    }
}
