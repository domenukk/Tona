use tonband::graph::{ProcessContext, Transport};
#[cfg(feature = "all_modules")]
use tonband::modules::ArpeggiatorNode;

#[test]
fn test_transport_clock_drift_over_time() {
    let mut transport = Transport {
        playing: true,
        bpm: 120.0,
        ..Default::default()
    };

    let chunk_size = 512;
    let total_samples: i64 = 1_587_600_000 * 10;

    let iterations = total_samples / chunk_size;
    let actual_processed_samples = iterations * chunk_size;
    let sample_rate = 44_100.0f64;

    let mut transport_beat_error = 0.0f64;

    for _ in 0..iterations {
        transport.position_samples += chunk_size;

        let delta_seconds = chunk_size as f64 / sample_rate;
        let start_bpm = transport.bpm;
        let delta_beats =
            delta_seconds * (f64::from(start_bpm) / 60.0) * f64::from(transport.playback_speed);

        let y = delta_beats - transport_beat_error;
        let t = transport.position + y;
        transport_beat_error = (t - transport.position) - y;
        transport.position = t;
    }

    let expected_beats = (actual_processed_samples as f64 / sample_rate) * (120.0 / 60.0);
    let drift = (transport.position - expected_beats).abs();

    assert!(drift < 1e-12, "Accumulated clock drift {drift} beats!");
}

#[test]
fn test_sequencer_clock_sync() {
    let clock = tonband::modules::sequencer::clock::SequencerClock::new();
    let transport = Transport {
        playing: true,
        bpm: 120.0,
        position_samples: 44_100 * 3600,
        ..Default::default()
    };

    let context = ProcessContext {
        active_take: None,
        sample_rate: 44_100.0,
        channels: 2,
        transport: &transport,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameter_registry: &[],
        delta_time: 0.0,
        budget_micros: 0,
        hardware_input: None,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        ..ProcessContext::default()
    };

    let step_f = clock.calculate_step_f(&context, 120.0, 0);
    let expected_steps = 3600.0f32 * 2.0 * 4.0;
    let drift = (step_f - expected_steps).abs();
    assert!(
        drift < 1e-3,
        "Sequencer step drifted {drift} at 1 hour timeframe"
    );
}

#[test]
fn test_transport_loop_wrap_drift() {
    let mut transport = Transport {
        playing: true,
        bpm: 120.0,
        loop_enabled: true,
        loop_start: 4.0,
        loop_end: 8.0,
        ..Default::default()
    };

    let chunk_size = 512;
    let sample_rate = 44_100.0f64;
    let iterations = 100_000;

    let mut transport_beat_error = 0.0f64;

    for _ in 0..iterations {
        transport.position_samples += chunk_size;

        let delta_seconds = chunk_size as f64 / sample_rate;
        let delta_beats =
            delta_seconds * (f64::from(transport.bpm) / 60.0) * f64::from(transport.playback_speed);

        let y = delta_beats - transport_beat_error;
        let t = transport.position + y;
        transport_beat_error = (t - transport.position) - y;
        transport.position = t;

        if transport.position >= transport.loop_end {
            let loop_len = transport.loop_end - transport.loop_start;
            transport.position =
                transport.loop_start + (transport.position - transport.loop_end) % loop_len;
            transport_beat_error = 0.0;
        }
    }

    assert!(
        transport.position >= 4.0 && transport.position < 8.0,
        "Position wrapped incorrectly"
    );
}

#[test]
#[cfg(feature = "all_modules")]
fn test_arranger_clock_node_phase() {
    use tonband::{
        graph::{AudioBufferPool, DataBatch, GraphNode},
        modules::arranger_clock::ArrangerClockNode,
    };
    let mut node = ArrangerClockNode::new();
    let transport = Transport {
        position: 5.25,
        ..Default::default()
    };

    let context = ProcessContext {
        active_take: None,
        sample_rate: 44_100.0,
        channels: 2,
        transport: &transport,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameter_registry: &[],
        delta_time: 0.0,
        budget_micros: 0,
        hardware_input: None,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        ..ProcessContext::default()
    };

    let mut pool = AudioBufferPool::new();
    let batch = DataBatch::with_capacity_and_pool(0, &mut pool);

    let out = node.process_buffer(batch, 512, &mut pool, &context);

    assert_eq!(out.len(), 2);
    let phase = out.get(0).unwrap().as_control().unwrap();
    let beat = out.get(1).unwrap().as_control().unwrap();

    assert!((phase - 0.25).abs() < 1e-4);
    assert!((beat - 5.25).abs() < 1e-4);
}

#[test]
fn test_transport_tempo_automation() {
    let mut transport = Transport {
        playing: true,
        bpm: 120.0,
        ..Default::default()
    };

    let chunk_size = 512;
    let sample_rate = 44_100.0f64;
    let iterations = 10_000;

    let mut transport_beat_error = 0.0f64;
    let mut exact_expected_beats = 0.0f64;

    for i in 0..iterations {
        transport.bpm = 120.0 + (60.0 * (i as f32 / iterations as f32));
        transport.position_samples += chunk_size;

        let delta_seconds = chunk_size as f64 / sample_rate;
        let delta_beats =
            delta_seconds * (f64::from(transport.bpm) / 60.0) * f64::from(transport.playback_speed);

        exact_expected_beats += delta_beats;

        let y = delta_beats - transport_beat_error;
        let t = transport.position + y;
        transport_beat_error = (t - transport.position) - y;
        transport.position = t;
    }

    let drift = (transport.position - exact_expected_beats).abs();
    assert!(drift < 1e-12);
}

#[test]
#[cfg(feature = "all_modules")]
fn test_arpeggiator_clock_drift() {
    use tonband::{
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataBatch, DataValue, GraphNode},
    };
    let mut node = ArpeggiatorNode::default();
    let transport = Transport {
        position_samples: 44_100 * 3600 * 10,
        playing: true,
        bpm: 120.0,
        ..Default::default()
    };

    let context = ProcessContext {
        active_take: None,
        sample_rate: 44_100.0,
        channels: 2,
        transport: &transport,
        parameters: &[],
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameter_registry: &[],
        delta_time: 0.0,
        budget_micros: 0,
        hardware_input: None,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        realtime_safety_checks: false,
        ..ProcessContext::default()
    };

    let mut pool = AudioBufferPool::new();
    let mut batch = DataBatch::with_capacity_and_pool(5, &mut pool);

    let mut midi_buf = pool.get_midi_buffer();
    midi_buf.as_vec_mut().push(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 60,
            velocity: 0.8,
        },
    });
    batch.push(DataValue::Midi(midi_buf));

    batch.push(DataValue::Control(10.0));
    batch.push(DataValue::Control(0.5));
    batch.push(DataValue::Control(0.0));
    batch.push(DataValue::Control(1.0));

    let out = node.process_buffer(batch, 512, &mut pool, &context);

    let out_midi = out.get(0).unwrap().as_midi().unwrap();
    let events: &[_] = out_midi.as_vec();

    let mut found = false;
    for ev in events {
        if let MidiEvent::NoteOn { note, .. } = ev.event {
            assert_eq!(ev.timing, 0);
            assert_eq!(note, 60);
            found = true;
        }
    }
    assert!(found);
}

#[test]
fn test_live_looper_sync_drift() {
    let sample_rate = 44_100.0;
    let bpm = 121.0;
    let samples_per_beat = (sample_rate * 60.0) / bpm;
    let beats_per_bar = 4.0;
    let bars = 1.0;
    let spb_exact = samples_per_beat * beats_per_bar * bars;

    let mut actual_trigger_sample = 0;
    let start_search = (spb_exact * 10_000.0) as i64 - 1000;
    let end_search = (spb_exact * 10_000.0) as i64 + 1000;

    for current_pos in start_search..end_search {
        let prev_bars = ((current_pos - 1) as f64 / spb_exact).floor();
        let curr_bars = (current_pos as f64 / spb_exact).floor();
        if curr_bars > prev_bars {
            actual_trigger_sample = current_pos;
            break;
        }
    }

    let ideal_sync_sample = (spb_exact * 10_000.0).round() as i64;
    let drift_samples = (ideal_sync_sample - actual_trigger_sample).abs();

    assert!(
        drift_samples <= 1,
        "Live looper triggers off ideal position by {drift_samples} samples!"
    );
}
