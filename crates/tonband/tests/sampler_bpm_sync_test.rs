#![cfg(feature = "super-nodes")]

use std::vec;

use tonband::{
    graph::{DataValue, GraphMessage, GraphNode},
    modules::sampler::SamplerNode,
};

mod harness;
use harness::TestHarness;

#[test]
fn test_sampler_bpm_sync() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new().with_sample_rate(sample_rate);
    harness.channels = 1;
    harness.set_playing(true);
    harness.transport.bpm = 120.0; // Set transport BPM

    let mut sampler = SamplerNode {
        attack: 0.0,
        decay: 0.0,
        sustain: 1.0,
        release: 0.0,
        cutoff: 1.0,
        max_voices: 4,
        time_stretch: 1.0, // Enable time stretch (vocoder path)
        bpm_sync: 1.0,     // Enable BPM sync
        ..SamplerNode::new(8)
    };

    // Generate a dummy sample (1 second of non-zero data)
    let sample_data = vec![0.5; 44_100];

    // Load sample with base_bpm = 60.0
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(sample_rate),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: Some(60.0),
    });

    // Since transport BPM is 120 and base BPM is 60, it should play at DOUBLE speed. So a 1 second sample should finish in 0.5 seconds. 0.5 seconds at 44_100 is 22_050 samples.

    let frames = 512;
    let mut total_rendered = 0;
    let mut active_voices_count = 0;

    // Run for more than 0.5 seconds to see if it stops 50 * 512 = 25_600 samples > 22_050
    for i in 0..50 {
        if i == 0 {
            sampler.handle_message(GraphMessage::TriggerPad(12));
        }
        let midi_val = DataValue::Midi(harness.pool.get_midi_buffer());
        let ctrl_0 = harness.create_control(0.0);
        let ctrl_1 = harness.create_control(1.0);
        let ctrl_2 = harness.create_control(0.0);
        let audio_val = harness.create_audio(&[0.0], 1);
        let ctrl_3 = harness.create_control(1.0);
        let ctrl_4 = harness.create_control(1.0);

        {
            let batch = tonband::graph::DataBatch::new(vec![
                midi_val, ctrl_0, ctrl_1, ctrl_2, audio_val, ctrl_3, ctrl_4,
            ]);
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
            let out = tonband::graph::GraphNode::process_buffer(
                &mut sampler,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner();
            harness.pool.return_data_value_vec(out);
        };

        total_rendered += frames;
        active_voices_count = sampler.active_voices_impl();

        if active_voices_count == 0 {
            break;
        }
    }

    // It should have finished before 50 blocks
    assert_eq!(active_voices_count, 0, "Voice should have finished playing");
    assert!(
        total_rendered < 25_600,
        "Should have finished before max frames"
    );

    // Verify it played for roughly 22_050 samples 22_050 / 512 = 43.06 blocks. So it should finish around block 44. 44 * 512 = 22528.
    assert!(
        total_rendered >= 22_050,
        "Should have played at least the synced duration"
    );
}
