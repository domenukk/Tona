use std::sync::Mutex;

pub use audio_engine::modules::sampling_recorder::{SamplingRecorderNode, SamplingRecorderState};
use bevy::prelude::*;

use crate::audio::graph::PendingProcessor;

/// Ring buffer capacity: 10 seconds of stereo audio at 48 kHz.
const RECORDER_RING_BUFFER_CAPACITY: usize = 48000 * 2 * 10;

/// Component that holds the consumer end of the sampling recorder's ring buffer.
///
/// The audio engine writes into the producer (inside `SamplingRecorderNode`)
/// and this consumer is read on the UI / disk-writer side to retrieve the
/// recorded samples.
#[derive(Component)]
pub struct SamplingRecorderConsumer {
    /// The consumer end of the ring buffer, protected by a mutex.
    pub consumer: Mutex<rtrb::Consumer<f32>>,
}

impl std::fmt::Debug for SamplingRecorderConsumer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SamplingRecorderConsumer")
            .field("consumer", &"<Consumer>")
            .finish()
    }
}

/// Bevy plugin for the sampling recorder module.
#[derive(Debug)]
pub struct SamplingRecorderPlugin;

impl Plugin for SamplingRecorderPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, prepare_sampling_recorder_system);
    }
}

type UnpreparedSamplingRecorderQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static crate::core::module::ModuleTypeComponent),
    (
        Added<crate::core::module::ModuleTypeComponent>,
        Without<SamplingRecorderConsumer>,
    ),
>;

/// System that prepares newly spawned `SamplingRecorder` entities by creating the
/// ring buffer pair, storing the consumer component and inserting the real
/// audio node via `PendingProcessor`.
fn prepare_sampling_recorder_system(
    mut commands: Commands,
    query: UnpreparedSamplingRecorderQuery,
) {
    for (entity, module_type) in &query {
        if module_type.0 == "SamplingRecorder" {
            let (producer, consumer) = rtrb::RingBuffer::new(RECORDER_RING_BUFFER_CAPACITY);
            let node = SamplingRecorderNode::new(producer);

            commands.entity(entity).insert((
                SamplingRecorderConsumer {
                    consumer: Mutex::new(consumer),
                },
                PendingProcessor(Box::new(node)),
            ));
        }
    }
}

/// `SamplingRecorderModule` struct.
#[derive(Debug, Default)]
pub struct SamplingRecorderModule;

const ICON_SVG_PATH: &str =
    "M12 4 A8 8 0 1 0 12 20 A8 8 0 1 0 12 4 M12 9 A3 3 0 1 0 12 15 A3 3 0 1 0 12 9";

impl crate::core::module::TonaRackModule for SamplingRecorderModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "SamplingRecorder"
    }

    fn category(&self) -> &'static str {
        "Utilities"
    }

    fn setup_node_entity(&self, commands: &mut Commands, entity: Entity) {
        let (producer, consumer) = rtrb::RingBuffer::new(RECORDER_RING_BUFFER_CAPACITY);
        let node = SamplingRecorderNode::new(producer);
        commands.entity(entity).insert((
            SamplingRecorderConsumer {
                consumer: Mutex::new(consumer),
            },
            PendingProcessor(Box::new(node)),
        ));
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        // Zero-capacity metadata placeholder — the real ring buffer is attached once by
        // `setup_node_entity` / `prepare_sampling_recorder_system` without 15 MiB spawn churn.
        let (producer, _) = rtrb::RingBuffer::new(0);
        Box::new(SamplingRecorderNode::new(producer))
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(SamplingRecorderState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<SamplingRecorderState>(
            self.name(),
            raw_json,
        )
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            self.spawn_audio_node().as_ref(),
        );
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(SamplingRecorderNode::NODE_DOC, self.name())
    }
}
