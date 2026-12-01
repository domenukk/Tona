#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::DataValue,
    modules::dj_remix_deck::DjRemixDeckNode,
};

const FRAMES: usize = 4096;
const SAMPLE_RATE: f32 = 44_100.0;

/// With no MIDI triggers and no loaded samples, the remix deck should output silence.
#[test]
fn test_dj_remix_deck_no_input_is_silent() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    harness.set_playing(true);

    let mut node = DjRemixDeckNode::default();

    let midi_buf = harness.create_midi();
    let speed_param = harness.create_control(1.0);
    let quantize_param = harness.create_control(1.0);

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            DataValue::Midi(midi_buf),
            speed_param,
            quantize_param,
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    let rms: f64 =
        out_data.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / out_data.len().max(1) as f64;
    let rms = rms.sqrt();
    assert!(
        rms < 0.01,
        "No triggers + no loaded samples should be silent; RMS = {rms}"
    );
}

/// Sending a `NoteOn` MIDI event to a slot without loaded audio should not crash
/// and should still produce silence (no audio loaded for that slot).
#[test]
fn test_dj_remix_deck_note_on_without_audio() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    harness.set_playing(true);

    let mut node = DjRemixDeckNode::default();

    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60, // Middle C
            velocity: 1.0,
        },
    });

    let speed_param = harness.create_control(1.0);
    let quantize_param = harness.create_control(0.0); // no quantize for immediate trigger

    let outputs = {
        let batch = tonband::graph::DataBatch::new(vec![
            DataValue::Midi(midi_buf),
            speed_param,
            quantize_param,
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
        tonband::graph::GraphNode::process_buffer(&mut node, batch, FRAMES, &mut harness.pool, &ctx)
            .into_inner()
    };

    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Should still be silent (no audio loaded for the slot)
    let rms: f64 =
        out_data.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / out_data.len().max(1) as f64;
    let rms = rms.sqrt();
    assert!(
        rms < 0.01,
        "NoteOn without loaded audio should be silent; RMS = {rms}"
    );
}

/// Speed parameter should not cause issues when set to various values.
#[test]
fn test_dj_remix_deck_speed_parameter() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);
    harness.set_playing(true);

    let mut node = DjRemixDeckNode::default();

    let speed_values = [0.5, 1.0, 2.0, 4.0];
    for speed in speed_values {
        let midi_buf = harness.create_midi();
        let speed_param = harness.create_control(speed);
        let quantize_param = harness.create_control(1.0);

        let outputs = {
            let batch = tonband::graph::DataBatch::new(vec![
                DataValue::Midi(midi_buf),
                speed_param,
                quantize_param,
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
            tonband::graph::GraphNode::process_buffer(
                &mut node,
                batch,
                FRAMES,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };

        let out_data = TestHarness::get_audio_data(&outputs[0]);
        // Just verify no NaN or Inf values
        for (i, &val) in out_data.iter().enumerate() {
            assert!(
                val.is_finite(),
                "Output should be finite at frame {i} with speed={speed}; got {val}"
            );
        }
    }
}
