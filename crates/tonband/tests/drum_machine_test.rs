#![cfg(feature = "fundsp-drums")]

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    modules::drum_machine::{DrumMachineNode, NOTE_KICK, NOTE_SNARE},
};

mod harness;
use harness::TestHarness;

fn rms_level(data: &[f32]) -> f32 {
    if data.is_empty() {
        return 0.0;
    }
    let mut sum_sq = 0.0;
    for &sample in data {
        sum_sq += sample * sample;
    }
    (sum_sq / data.len() as f32).sqrt()
}

#[test]
fn test_drum_machine_generates_sound() {
    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(2);

    let mut drum_node = DrumMachineNode::default();

    // Trigger a Kick and a Snare
    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_KICK,
            velocity: 1.0,
        },
    });
    // Trigger snare slightly later
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 1000,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_SNARE,
            velocity: 1.0,
        },
    });

    let frames = 44_100; // 1 second of audio

    // inputs: midi, master_tune
    let out = {
        let batch = tonband::graph::DataBatch::new(vec![
            tonband::graph::DataValue::Midi(midi_buf),
            tonband::graph::DataValue::Control(0.5), // master_tune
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
            &mut drum_node,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    // out[0] is master output
    // out[1..17] are pad outputs

    let audio_master = TestHarness::get_audio_data(&out[0]);
    let rms_master = rms_level(&audio_master);

    // The RMS level should be significantly higher than 0 if sound was produced
    assert!(
        rms_master > 0.01,
        "Expected sound to be generated, but RMS level was too low: {rms_master}"
    );

    let audio_kick_pad = TestHarness::get_audio_data(&out[1]); // pad[0]
    let audio_snare_pad = TestHarness::get_audio_data(&out[2]); // pad[1]

    let rms_kick = rms_level(&audio_kick_pad);
    let rms_snare = rms_level(&audio_snare_pad);

    assert!(rms_kick > 0.01, "Expected Kick output, got RMS: {rms_kick}");

    assert!(
        rms_snare > 0.01,
        "Expected Snare output, got RMS: {rms_snare}"
    );
}

#[test]
fn test_drum_machine_simultaneous_notes() {
    let sample_rate = 44100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(2);

    let mut drum_node = DrumMachineNode::default();

    // Trigger Kick and Snare simultaneously
    let mut midi_buf = harness.create_midi();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_KICK,
            velocity: 1.0,
        },
    });
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: NOTE_SNARE,
            velocity: 1.0,
        },
    });

    let frames = 512; // Just enough to process events

    let out = {
        let batch = tonband::graph::DataBatch::new(vec![
            tonband::graph::DataValue::Midi(midi_buf),
            tonband::graph::DataValue::Control(0.5),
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
            &mut drum_node,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    // With incremental synthesis, multiple simultaneous sounds render as discrete voices
    let active_voices = drum_node.active_voices_impl();
    assert_eq!(
        active_voices, 2,
        "Expected 2 active discrete voices, got {active_voices}"
    );

    let audio_master = TestHarness::get_audio_data(&out[0]);
    let rms_master = rms_level(&audio_master);
    assert!(rms_master > 0.01, "Expected sound on master out");

    // Check individual pads
    let audio_kick_pad = TestHarness::get_audio_data(&out[1]); // pad[0]
    let audio_snare_pad = TestHarness::get_audio_data(&out[2]); // pad[1]

    let rms_kick = rms_level(&audio_kick_pad);
    let rms_snare = rms_level(&audio_snare_pad);

    assert!(
        rms_kick > 0.01,
        "Expected Kick output on pad 0, got RMS: {rms_kick}"
    );
    assert!(
        rms_snare > 0.01,
        "Expected Snare output on pad 1, got RMS: {rms_snare}"
    );
}
