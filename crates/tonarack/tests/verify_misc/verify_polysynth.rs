use bevy::prelude::*;
use tonarack::{
    audio::graph::{DataValue, GraphNode, ProcessContext, Transport},
    core::data_model::{MidiEvent, TimedMidiEvent},
    modules::poly_synth::PolySynthNode,
};

fn init_task_pool() {
    bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new);
}

#[test]
fn test_polysynth_voice_trigger() {
    init_task_pool();
    let mut node = PolySynthNode::new(8);

    let mut pool = tonarack::audio::graph::AudioBufferPool::default();
    let frames = 128;

    let midi_input = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 1.0,
        },
    }];

    let inputs = vec![DataValue::Midi(
        audio_engine::graph::AudioBufferPool::midi_from(midi_input),
    )];
    // SAFETY: Transport has private fields.
    let transport: Transport = Transport::default();
    let context = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        transport: &transport,
        delta_time: frames as f32 / 44100.0,
        channels: 2,
        budget_start_time: None,
        budget_micros: 0,
        parameters: &[],
        ..Default::default()
    };
    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    // Check if audio was produced (not all zeros)
    let mut has_audio = false;
    if let DataValue::Audio(buffer) = &outputs[0] {
        for &sample in buffer.as_raw() {
            if sample.abs() > 0.0001 {
                has_audio = true;
                break;
            }
        }
    }

    assert!(
        has_audio,
        "PolySynth buffer should contain audio after NoteOn"
    );
}

#[test]
fn test_polysynth_sfx_trigger() {
    init_task_pool();
    let mut node = PolySynthNode::new(8);

    let mut pool = tonarack::audio::graph::AudioBufferPool::default();
    let frames = 128;

    // Jump patch is on channel 11
    let midi_input = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 11,
            note: 60,
            velocity: 1.0,
        },
    }];

    let inputs = vec![DataValue::Midi(
        audio_engine::graph::AudioBufferPool::midi_from(midi_input),
    )];
    // SAFETY: Transport has private fields.
    let transport: Transport = Transport::default();
    let context = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        transport: &transport,
        delta_time: frames as f32 / 44100.0,
        channels: 2,
        budget_start_time: None,
        budget_micros: 0,
        parameters: &[],
        ..Default::default()
    };
    // 1. Send Note On
    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let mut outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    let mut has_audio = if let DataValue::Audio(buffer) = &outputs[0] {
        buffer.as_raw().iter().any(|&s| s.abs() > 0.0001)
    } else {
        false
    };
    outputs.clear();

    if !has_audio {
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            let inputs = tonarack::audio::graph::DataBatch::new(vec![]);
            let mut outputs = node
                .process_buffer(inputs, frames, &mut pool, &context)
                .into_inner();

            if let DataValue::Audio(buffer) = &outputs[0]
                && buffer.as_raw().iter().any(|&s| s.abs() > 0.0001)
            {
                has_audio = true;
                outputs.clear();
                break;
            }
            outputs.clear();
        }
    }

    assert!(
        has_audio,
        "PolySynth should produce audio for Jump SFX on Channel 11 (after async load)"
    );
}

#[test]
fn test_polysynth_goal_trigger() {
    init_task_pool();
    let mut node = PolySynthNode::new(8);
    let mut pool = tonarack::audio::graph::AudioBufferPool::default();
    let frames = 128;

    // Goal patch is on channel 16
    let midi_input = vec![TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 16,
            note: 60,
            velocity: 1.0,
        },
    }];

    let inputs = vec![DataValue::Midi(
        audio_engine::graph::AudioBufferPool::midi_from(midi_input),
    )];
    // SAFETY: Transport has private fields.
    let transport: Transport = Transport::default();
    let context = ProcessContext {
        hardware_input: None,
        sample_rate: 44100.0,
        transport: &transport,
        delta_time: frames as f32 / 44100.0,
        channels: 2,
        budget_start_time: None,
        budget_micros: 0,
        parameters: &[],
        ..Default::default()
    };
    let mut has_audio = false;

    // Reworking the logic slightly to fit replacement:

    // 1. Send Note On
    let inputs = tonarack::audio::graph::DataBatch::new(inputs);
    let mut outputs = node
        .process_buffer(inputs, frames, &mut pool, &context)
        .into_inner();

    // Check immediate (likely silent for SFX)
    if let DataValue::Audio(buffer) = &outputs[0]
        && buffer.as_raw().iter().any(|&s| s.abs() > 0.0001)
    {
        has_audio = true;
    }
    outputs.clear();

    if !has_audio {
        for _ in 0..100 {
            // Sleep to yield to task pool (optional but helps if single core)
            std::thread::sleep(std::time::Duration::from_millis(10));

            let inputs = tonarack::audio::graph::DataBatch::new(vec![]);
            let mut outputs = node
                .process_buffer(inputs, frames, &mut pool, &context)
                .into_inner();

            if let DataValue::Audio(buffer) = &outputs[0]
                && buffer.as_raw().iter().any(|&s| s.abs() > 0.0001)
            {
                has_audio = true;
                outputs.clear();
                break;
            }
            outputs.clear();
        }
    }

    assert!(
        has_audio,
        "PolySynth should produce audio for Goal SFX on Channel 16 (after async load)"
    );
}
