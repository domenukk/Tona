use bevy::prelude::*;

use crate::{audio::graph::GraphNode, core::module::TonaRackModule};

/// The `DiskWriter` module provides a lock-free direct-to-disk recording mechanism.
#[derive(Debug, Default)]
pub struct DiskWriterModule;

const ICON_SVG_PATH: &str = "M4 4 H17 L20 7 V20 H4 Z M8 4 V9 H15 V4 M7 20 V13 H17 V20";

impl TonaRackModule for DiskWriterModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Disk Writer"
    }

    fn category(&self) -> &'static str {
        "Utility"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        // Use the auto-generated DiskWriterState from the audio_engine #[audio_node] macro.
        Box::new(audio_engine::modules::disk_writer::DiskWriterState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<
            audio_engine::modules::disk_writer::DiskWriterState,
        >(self.name(), raw_json)
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        // The consumer sides are connected by the app's disk-flushing infrastructure.
        // Here we only create the producer half; the consumers are dropped.
        let (producer, _) = rtrb::RingBuffer::new(1024);
        let (bounce_producer, _) = rtrb::RingBuffer::new(1024);
        Box::new(audio_engine::modules::disk_writer::DiskWriterNode::new(
            producer,
            bounce_producer,
        ))
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }

    fn documentation(&self) -> &'static str {
        "Buffers output audio to PSRAM/Disk via a lock-free ringbuffer."
    }
}
