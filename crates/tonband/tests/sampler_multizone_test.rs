#![cfg(feature = "super-nodes")]

use std::sync::Arc;

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphMessage, GraphNode, LoopMode},
    modules::sampler::{SampleData, SampleZone, SamplerNode},
};

mod harness;
use harness::TestHarness;

const FILTER_TEST_TONE_HZ: f32 = 1_000.0;
const FILTER_TEST_SR: f32 = 44_100.0;
const FILTER_TEST_FRAMES: usize = 1_000;
const STEADY_TAIL_START: usize = 500;

fn create_sampler_inputs(
    _gate: f32,
    cutoff: f32,
    res: f32,
    pitch: f32,
    _fine: f32,
    speed: f32,
) -> DataBatch {
    let mut inputs = DataBatch::new(Vec::new());
    inputs.push(DataValue::Control(0.0)); // 0: MIDI
    inputs.push(DataValue::Control(pitch)); // 1: pitch_in
    inputs.push(DataValue::Control(cutoff)); // 2: cutoff_in
    inputs.push(DataValue::Control(res)); // 3: res_in
    inputs.push(DataValue::Control(0.0)); // 4: Unused
    inputs.push(DataValue::Control(speed)); // 5: speed_in
    inputs
}

#[test]
fn test_sampler_multizone_mapping() {
    let mut harness = TestHarness::new().with_sample_rate(100.0);
    harness.channels = 1;
    let mut sampler = SamplerNode {
        engine_sample_rate: 100.0,
        ..SamplerNode::new(8)
    };
    sampler.attack = 0.0;
    sampler.sustain = 1.0;
    sampler.cutoff = 1.0;

    // Zone 1: Note 0-60, Velocity 0-1. Data = [1.0]
    let zone1 = SampleZone {
        layer: 0,
        data: SampleData::Ram(Arc::new(vec![1.0; 100])),
        channels: 1,
        sample_rate: 100.0,
        root_note: 60,
        note_range: (0, 60),
        velocity_range: (0.0, 1.0),
        loop_mode: LoopMode::Off,
        loop_start: 0.0,
        loop_end: 1.0,
        offset: 0.0,
        end: 1.0,
        attenuation_db: 0.0,
        tune_cents: 0,
        ampeg_attack: None,
        ampeg_decay: None,
        ampeg_sustain: None,
        ampeg_release: None,
        base_bpm: None,
        pan: 0.0,
        loop_crossfade_samples: 0,
    };

    // Zone 2: Note 61-127, Velocity 0-1. Data = [2.0]
    let zone2 = SampleZone {
        layer: 0,
        data: SampleData::Ram(Arc::new(vec![2.0; 100])),
        channels: 1,
        sample_rate: 100.0,
        root_note: 72,
        note_range: (61, 127),
        velocity_range: (0.0, 1.0),
        loop_mode: LoopMode::Off,
        loop_start: 0.0,
        loop_end: 1.0,
        offset: 0.0,
        end: 1.0,
        attenuation_db: 0.0,
        tune_cents: 0,
        ampeg_attack: None,
        ampeg_decay: None,
        ampeg_sustain: None,
        ampeg_release: None,
        base_bpm: None,
        pan: 0.0,
        loop_crossfade_samples: 0,
    };

    sampler.zones = vec![zone1, zone2];

    let mut inputs = create_sampler_inputs(0.0, 1.0, 0.0, 0.0, 0.0, 1.0);
    *inputs.get_mut(0).unwrap() =
        DataValue::Midi(tonband::AudioBufferPool::midi_from(vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }]));

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    let max_amp = TestHarness::max_amplitude(&outputs[0]);
    assert!(
        (max_amp - 1.0).abs() < 0.3,
        "Expected Zone 1 (1.0), got max amp: {max_amp}"
    );

    // Reset and Trigger Zone 2 (Note 72)
    sampler.voices.iter_mut().for_each(|v| v.playing = false);

    let mut inputs = create_sampler_inputs(0.0, 1.0, 0.0, 0.0, 0.0, 1.0);
    *inputs.get_mut(0).unwrap() =
        DataValue::Midi(tonband::AudioBufferPool::midi_from(vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 72,
                velocity: 1.0,
            },
        }]));

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    let max_amp = TestHarness::max_amplitude(&outputs[0]);
    assert!(
        (max_amp - 2.0).abs() < 0.5,
        "Expected Zone 2 (2.0), got max amp: {max_amp}"
    );
}

#[test]
fn test_sampler_velocity_mapping() {
    let mut harness = TestHarness::new().with_sample_rate(100.0);
    harness.channels = 1;
    let mut sampler = SamplerNode {
        engine_sample_rate: 100.0,
        ..SamplerNode::new(8)
    };
    sampler.attack = 0.0;
    sampler.sustain = 1.0;
    sampler.cutoff = 1.0;

    // Zone 1: Velocity 0.0-0.5. Data = [0.5]
    let zone1 = SampleZone {
        layer: 0,
        data: SampleData::Ram(Arc::new(vec![1.0; 100])),
        channels: 1,
        sample_rate: 100.0,
        root_note: 60,
        note_range: (0, 127),
        velocity_range: (0.0, 0.5),
        loop_mode: LoopMode::Off,
        loop_start: 0.0,
        loop_end: 1.0,
        offset: 0.0,
        end: 1.0,
        attenuation_db: 0.0,
        tune_cents: 0,
        ampeg_attack: None,
        ampeg_decay: None,
        ampeg_sustain: None,
        ampeg_release: None,
        base_bpm: None,
        pan: 0.0,
        loop_crossfade_samples: 0,
    };

    // Zone 2: Velocity 0.51-1.0. Data = [1.0]
    let zone2 = SampleZone {
        layer: 0,
        data: SampleData::Ram(Arc::new(vec![2.0; 100])),
        channels: 1,
        sample_rate: 100.0,
        root_note: 60,
        note_range: (0, 127),
        velocity_range: (0.51, 1.0),
        loop_mode: LoopMode::Off,
        loop_start: 0.0,
        loop_end: 1.0,
        offset: 0.0,
        end: 1.0,
        attenuation_db: 0.0,
        tune_cents: 0,
        ampeg_attack: None,
        ampeg_decay: None,
        ampeg_sustain: None,
        ampeg_release: None,
        base_bpm: None,
        pan: 0.0,
        loop_crossfade_samples: 0,
    };

    sampler.zones = vec![zone1, zone2];

    // Trigger Soft (Velocity 0.4) -> Zone 1
    let mut inputs = create_sampler_inputs(0.0, 1.0, 0.0, 0.0, 0.0, 1.0);
    *inputs.get_mut(0).unwrap() =
        DataValue::Midi(tonband::AudioBufferPool::midi_from(vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.4,
            },
        }]));

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    let max_amp = TestHarness::max_amplitude(&outputs[0]);
    assert!(
        (max_amp - 0.16).abs() < 0.05,
        "Expected Zone 1 (1.0) with quadratic velocity 0.4^2 = 0.16, got max amp: {max_amp}"
    );

    // Reset and Trigger Loud (Velocity 1.0) -> Zone 2
    sampler.voices.iter_mut().for_each(|v| v.playing = false);

    let mut inputs = create_sampler_inputs(0.0, 1.0, 0.0, 0.0, 0.0, 1.0);
    *inputs.get_mut(0).unwrap() =
        DataValue::Midi(tonband::AudioBufferPool::midi_from(vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }]));

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs.into_inner());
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
        tonband::graph::GraphNode::process_buffer(&mut sampler, batch, 100, &mut harness.pool, &ctx)
            .into_inner()
    };
    let max_amp = TestHarness::max_amplitude(&outputs[0]);
    assert!(
        (max_amp - 2.0).abs() < 0.5,
        "Expected Zone 2 (2.0), got max amp: {max_amp}"
    );
}

#[test]
fn test_sampler_resonant_filter() {
    let mut harness = TestHarness::new().with_sample_rate(44_100.0);
    harness.channels = 1;
    let mut sampler = SamplerNode {
        engine_sample_rate: 44_100.0,
        ..SamplerNode::new(8)
    };
    sampler.attack = 0.0;
    sampler.sustain = 1.0;

    let sample_data: Vec<f32> = (0..FILTER_TEST_FRAMES)
        .map(|i| (core::f32::consts::TAU * FILTER_TEST_TONE_HZ * (i as f32) / FILTER_TEST_SR).sin())
        .collect();
    sampler.handle_message(GraphMessage::LoadSample {
        layer: 0,
        data: sample_data.into(),
        sample_rate: Some(FILTER_TEST_SR),
        channels: Some(1),
        note: 60,
        note_range: Some((0, 127)),
        velocity_range: Some((0, 127)),
        base_bpm: None,
    });

    sampler.cutoff = 1.0; // Fully open

    let mut inputs1 = create_sampler_inputs(0.0, 1.0, 0.0, 0.0, 0.0, 1.0);
    *inputs1.get_mut(0).unwrap() =
        DataValue::Midi(tonband::AudioBufferPool::midi_from(vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }]));

    let outputs1 = {
        let batch = tonband::graph::DataBatch::new(inputs1.into_inner());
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
            &mut sampler,
            batch,
            FILTER_TEST_FRAMES,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out1 = TestHarness::get_audio_data(&outputs1[0]);
    let peak1 = out1[STEADY_TAIL_START..]
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        (peak1 - 1.0).abs() < 0.2,
        "Cutoff 1.0 should pass 1 kHz tone near unity, got steady peak {peak1}"
    );

    sampler.voices.iter_mut().for_each(|v| v.playing = false);

    sampler.cutoff = 0.001; // Filter heavily
    sampler.cutoff_smoother.set_immediate(0.001);

    let mut inputs2 = create_sampler_inputs(0.0, 0.001, 0.0, 0.0, 0.0, 1.0);
    *inputs2.get_mut(0).unwrap() =
        DataValue::Midi(tonband::AudioBufferPool::midi_from(vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }]));

    let outputs2 = {
        let batch = tonband::graph::DataBatch::new(inputs2.into_inner());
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
            &mut sampler,
            batch,
            FILTER_TEST_FRAMES,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let out2 = TestHarness::get_audio_data(&outputs2[0]);
    let peak2 = out2[STEADY_TAIL_START..]
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak2 < peak1 * 0.5,
        "Low cutoff should significantly attenuate 1 kHz tone, got {peak2} vs {peak1}"
    );
}
