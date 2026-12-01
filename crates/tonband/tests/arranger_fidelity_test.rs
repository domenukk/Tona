use tonband::{
    data_model::{
        AutomationLane, ParameterId, StandardParameter,
        arranger::{AutomationCurve, Clip, ClipData, WarpMode},
        automation::{AutomationPoint, CurveType},
    },
    graph::NodeId,
    modules::arranger::ArrangerNode,
};

mod harness;
use crate::harness::TestHarness;

#[test]
fn test_arranger_fidelity() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    let mut arranger = ArrangerNode::default();

    // 1. Verify clip triggering at correct timeline positions
    arranger.state.clips.push(Clip {
        start_beat: 1.0,
        length_beats: 1.0,
        start_bar: 0,
        length_bars: 0,
        track_target: 0,
        data: ClipData::String("clip_1".into()),
        preset_override: None,
        detected_bpm: None,
        target_duration_beats: None,
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        warp_mode: WarpMode::None,
        warp_markers: vec![],
        length_override: None,
        dynamic_length_variations: vec![],
        pitch_curve: None,
    });

    arranger.state.clips.push(Clip {
        start_beat: 2.5,
        length_beats: 0.5,
        start_bar: 0,
        length_bars: 0,
        track_target: 0,
        data: ClipData::String("clip_2".into()),
        preset_override: Some(42),
        detected_bpm: None,
        target_duration_beats: None,
        fade_in_beats: 0.0,
        fade_out_beats: 0.0,
        warp_mode: WarpMode::None,
        warp_markers: vec![],
        length_override: None,
        dynamic_length_variations: vec![],
        pitch_curve: None,
    });

    // 2. Verify continuous automation
    let target_node1 = NodeId::new();
    arranger.state.automation_curves.push(AutomationCurve {
        node_target: target_node1,
        target_param: ParameterId::Standard(StandardParameter::Cutoff),
        lane: AutomationLane {
            points: vec![
                AutomationPoint {
                    position_beats: 0.0,
                    value: 0.0,
                    curve: CurveType::Linear,
                },
                AutomationPoint {
                    position_beats: 1.0,
                    value: 1.0,
                    curve: CurveType::Linear,
                },
                AutomationPoint {
                    position_beats: 2.0,
                    value: 0.5,
                    curve: CurveType::Linear,
                },
            ],
            loop_start_idx: None,
            loop_end_idx: None,
        },
    });

    // 3. Verify looping automation
    let target_node2 = NodeId::new();
    arranger.state.automation_curves.push(AutomationCurve {
        node_target: target_node2,
        target_param: ParameterId::Standard(StandardParameter::Resonance),
        lane: AutomationLane {
            points: vec![
                AutomationPoint {
                    position_beats: 0.0,
                    value: 0.0,
                    curve: CurveType::Linear,
                },
                AutomationPoint {
                    position_beats: 1.0,
                    value: 1.0,
                    curve: CurveType::Linear,
                },
                AutomationPoint {
                    position_beats: 2.0,
                    value: 0.0,
                    curve: CurveType::Linear,
                },
            ],
            // loop from index 0 to 2 (0.0 to 2.0)
            loop_start_idx: Some(0),
            loop_end_idx: Some(2),
        },
    });

    // We will simulate 400 frames, mapping to positions 0.0 to 3.99 (i.e. position step = 0.01)
    let frames = 400;
    let mut pos_data = vec![0.0; frames];
    for (i, p) in pos_data.iter_mut().enumerate() {
        *p = (i as f32) / 100.0; // 0.0 to 3.99
    }

    let pos_buf = harness.create_audio(&pos_data, 1);

    // Outputs order: 0: trigger_out 1: midi_out 2: automation for curve 0 3: automation for curve 1

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![pos_buf]);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(
            &mut arranger,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    assert_eq!(outputs.len(), 4);

    let trigger_data = TestHarness::get_audio_data(&outputs[0]);
    let midi_out = outputs[1].as_midi().unwrap();
    let auto_cont = TestHarness::get_audio_data(&outputs[2]);
    let auto_loop = TestHarness::get_audio_data(&outputs[3]);

    // Check clip 1 trigger (at beat 1.0 => index 100)
    assert_eq!(trigger_data[99], 0.0);
    assert_eq!(trigger_data[100], 1.0);
    assert_eq!(trigger_data[101], 0.0);

    // Check clip 2 trigger (at beat 2.5 => index 250)
    assert_eq!(trigger_data[249], 0.0);
    assert_eq!(trigger_data[250], 1.0);
    assert_eq!(trigger_data[251], 0.0);

    // Check midi out for preset override on clip 2
    let events = midi_out.as_vec();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].timing, 250); // Frame index inside block
    assert!(matches!(
        events[0].event,
        tonband::events::MidiEvent::ProgramChange {
            program: 42,
            channel: _
        }
    ));

    // Continuous automation (curve 0): 0.0->1.0 (idx 0-100), 1.0->0.5 (idx 100-200), >2.0 stays 0.5
    assert_eq!(auto_cont[0], 0.0);
    assert!((auto_cont[50] - 0.5).abs() < 1e-4);
    assert_eq!(auto_cont[100], 1.0);
    assert!((auto_cont[150] - 0.75).abs() < 1e-4);
    assert_eq!(auto_cont[200], 0.5);
    assert_eq!(auto_cont[300], 0.5);

    // Looping automation (curve 1): repeats 0->1 [x..x+1], 1->0 [x+1..x+2].
    assert_eq!(auto_loop[0], 0.0);
    assert!((auto_loop[50] - 0.5).abs() < 1e-4);
    assert_eq!(auto_loop[100], 1.0);
    assert!((auto_loop[150] - 0.5).abs() < 1e-4);
    assert_eq!(auto_loop[200], 0.0); // start of loop again
    assert!((auto_loop[250] - 0.5).abs() < 1e-4);
    assert_eq!(auto_loop[300], 1.0);
    assert!((auto_loop[350] - 0.5).abs() < 1e-4);
    // index 399 is 3.99 => equivalent to 1.99 in loop => value 0.01
    assert!((auto_loop[399] - 0.01).abs() < 1e-4);
}
