#[test]
fn test_max_polyphony_voice_stealing() {
    use tonband::{
        engine::state::AudioThreadState,
        graph::{AudioBufferPool, ProcessContext},
    };

    const CHANNELS: usize = 1;
    const SAMPLE_RATE: f64 = 44_100.0;
    const TRACK_ID: usize = 42;
    const TOTAL_VOICES: usize = 70;
    const MAX_ACTIVE_VOICES: usize = 64;
    const RMS_BASE: f32 = 1.0;
    const RMS_DIVISOR: f32 = 100.0;

    let mut state = AudioThreadState::new(CHANNELS, SAMPLE_RATE);
    state.pool = AudioBufferPool::new();

    let mut voices = Vec::new();

    // Create TOTAL_VOICES voices (exceeding MAX_ACTIVE_VOICES)
    for i in 0..TOTAL_VOICES {
        voices.push(tonband::engine::types::TrackVoiceContext {
            last_rms: RMS_BASE - (i as f32 / RMS_DIVISOR), // RMS decreases with index
            is_active: true,
            is_released: false,
            active_samples: i as u64, // Age increases with index
            note_id: i as u8,
            node_ids: vec![], // Empty node ids for simplicity
        });
    }

    let mut track_voices = hashbrown::HashMap::new();
    track_voices.insert(TRACK_ID, voices);
    state.track_voices = track_voices;

    let ctx = ProcessContext {
        active_take: None,
        channels: CHANNELS,
        ..ProcessContext::default()
    };

    state.process_track_polyphony(TRACK_ID, MAX_ACTIVE_VOICES, &ctx);

    let updated_voices = state.track_voices.get(&TRACK_ID).unwrap();

    // Count active voices
    let active_count = updated_voices.iter().filter(|v| v.is_active).count();
    assert_eq!(
        active_count, MAX_ACTIVE_VOICES,
        "Should have exactly {MAX_ACTIVE_VOICES} active voices"
    );

    for (i, voice) in updated_voices
        .iter()
        .enumerate()
        .take(TOTAL_VOICES)
        .skip(MAX_ACTIVE_VOICES)
    {
        assert!(!voice.is_active, "Voice {i} should have been deactivated");
        assert!(
            voice.is_released,
            "Voice {i} should have been marked as released"
        );
    }

    for (i, voice) in updated_voices.iter().enumerate().take(MAX_ACTIVE_VOICES) {
        assert!(voice.is_active, "Voice {i} should be active");
    }
}

#[cfg(feature = "all_modules")]
#[test]
fn test_sub_block_automation_accuracy() {
    use tonband::{
        data_model::{
            ParameterId, StandardParameter,
            arranger::AutomationCurve,
            automation::{AutomationLane, AutomationPoint, CurveType},
        },
        engine::state::AudioThreadState,
        graph::AudioBufferPool,
    };

    const CHANNELS: usize = 1;
    const SAMPLE_RATE: f64 = 44_100.0;
    const BUFFER_SIZE: usize = 1024;
    const PROCESS_FRAMES: usize = 512;
    const LAST_FRAME_IDX: usize = PROCESS_FRAMES - 1;
    const START_BEAT: f64 = 0.0;
    const END_BEAT: f64 = 1.0;
    const START_VAL: f32 = 0.0;
    const END_VAL: f32 = 1.0;

    let mut state = AudioThreadState::new(CHANNELS, SAMPLE_RATE);
    state.pool = AudioBufferPool::new();

    let lane = AutomationLane::<f32> {
        points: vec![
            AutomationPoint {
                position_beats: START_BEAT,
                value: START_VAL,
                curve: CurveType::Linear,
            },
            AutomationPoint {
                position_beats: END_BEAT,
                value: END_VAL,
                curve: CurveType::Linear,
            },
        ],
        ..Default::default()
    };
    let curve = AutomationCurve {
        node_target: tonband::graph::NodeId::new(),
        target_param: ParameterId::Standard(StandardParameter::Gain),
        lane,
    };

    state.handle_command(tonband::commands::AudioCommand::UpdateAutomation(vec![
        curve,
    ]));

    let dummy_rx = tonband::queues::CommandQueue::new();
    let mut out_buffer = vec![0.0f32; BUFFER_SIZE];

    state.process(&mut out_buffer[0..PROCESS_FRAMES], None, &dummy_rx);

    assert_ne!(state.automation_buffers_scratch.len(), 0);
    let buf = state.automation_buffers_scratch[0]
        .as_ref()
        .expect("Automation buffer should be allocated");
    let raw = buf.as_raw();

    assert_eq!(raw.len(), PROCESS_FRAMES);
    assert!(raw[0] >= START_VAL);
    assert!(
        raw[LAST_FRAME_IDX] > raw[0],
        "Automation should smoothly interpolate within the block"
    );
}

use tonband::graph::{
    AudioBufferPool, DataBatch, DataType, GraphNode, NodeDefinition, PortDefinition, PortType,
    ProcessContext,
};
#[derive(Debug)]
pub struct DummyNode;
impl GraphNode for DummyNode {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
        self
    }
    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: "Dummy".into(),
            inputs: vec![
                PortDefinition::new(
                    "in",
                    vec![DataType::Audio, DataType::Midi],
                    PortType::Mandatory,
                    "",
                ),
                PortDefinition::new(
                    "sidechain",
                    vec![DataType::Audio, DataType::Midi],
                    PortType::Mandatory,
                    "",
                ),
            ],
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio, DataType::Midi],
                PortType::Mandatory,
                "",
            )],
        }
    }
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        _frames: usize,
        pool: &mut AudioBufferPool,
        _ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        const BATCH_SIZE: usize = 1;
        inputs.return_to_pool(pool);
        pool.get_data_batch(BATCH_SIZE)
    }
}

#[test]
fn test_nested_track_bus_latency_compensation() {
    use tonband::{
        commands::{AudioCommand, TrackRoutingData},
        engine::state::AudioThreadState,
        graph::NodeId,
        track::{TrackInputRouting, TrackOutputRouting},
    };

    const CHANNELS: usize = 1;
    const SAMPLE_RATE: f64 = 44_100.0;
    const TRACK_1_ID: usize = 1;
    const TRACK_2_ID: usize = 2;
    const BUS_TRACK_ID: usize = 1;

    let mut state = AudioThreadState::new(CHANNELS, SAMPLE_RATE);

    let fx1_id = NodeId::new();
    let bus_id = NodeId::new();
    let master_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(fx1_id, Box::new(DummyNode)));
    state.handle_command(AudioCommand::SpawnNode(bus_id, Box::new(DummyNode)));
    state.handle_command(AudioCommand::SpawnNode(master_id, Box::new(DummyNode)));

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        TrackRoutingData {
            track_id: TRACK_1_ID,
            input: None,
            output_node: Some(fx1_id),
            output_routing: Some(TrackOutputRouting::TargetNode(master_id, "in".into())),
            first_fx_node: Some(fx1_id),
            sends: None,
        },
    )));

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        TrackRoutingData {
            track_id: TRACK_2_ID,
            input: Some(TrackInputRouting::MidiTrackBus(BUS_TRACK_ID)), // Nested track bus routing
            output_node: Some(bus_id),
            output_routing: Some(TrackOutputRouting::TargetNode(master_id, "in".into())),
            first_fx_node: Some(bus_id),
            sends: None,
        },
    )));

    let implicit_wires = state.get_implicit_wires();
    assert!(
        !implicit_wires.is_empty(),
        "Nested bus routing should generate implicit wires"
    );
}

#[test]
fn test_sidechain_latency_compensation() {
    use tonband::{
        commands::{AudioCommand, TrackRoutingData},
        engine::state::AudioThreadState,
        graph::NodeId,
        track::SendRouting,
    };

    const CHANNELS: usize = 1;
    const SAMPLE_RATE: f64 = 44_100.0;
    const TRACK_ID: usize = 1;
    const SEND_AMOUNT: f32 = 1.0;

    let mut state = AudioThreadState::new(CHANNELS, SAMPLE_RATE);

    let source_id = NodeId::new();
    let comp_id = NodeId::new();

    state.handle_command(AudioCommand::SpawnNode(source_id, Box::new(DummyNode)));
    state.handle_command(AudioCommand::SpawnNode(comp_id, Box::new(DummyNode)));

    state.handle_command(AudioCommand::UpdateTrackRouting(Box::new(
        TrackRoutingData {
            track_id: TRACK_ID,
            input: None,
            output_node: Some(source_id),
            output_routing: None,
            first_fx_node: Some(source_id),
            sends: Some(vec![SendRouting {
                target_node: comp_id,
                target_port: "sidechain".into(),
                amount: SEND_AMOUNT,
                post_fx: true,
                post_fader: false,
                gain_node_id: None,
            }]),
        },
    )));

    let implicit_wires = state.get_implicit_wires();
    assert!(
        implicit_wires
            .iter()
            .any(|w| w.input_node == comp_id && w.output_node == source_id),
        "Sidechain explicit send must be present in implicit wires for PDC to evaluate it"
    );
}
