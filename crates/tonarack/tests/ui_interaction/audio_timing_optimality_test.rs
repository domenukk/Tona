use std::{sync::atomic::Ordering, time::Duration};

use audio_engine::{
    commands::AudioCommand,
    data_model::{NoteEvent, Pattern},
    engine::AudioThreadState,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode, NodeId, ProcessContext, Transport as EngineTransport},
    modules::{oscillator::OscillatorNode, sequencer::SequencerNode},
    queues::CommandQueue,
    status::StatusUpdate,
};
use bevy::prelude::*;
use tonarack::audio::{
    backend::{
        AudioBackend, StatusUpdateEvent,
        ring_policy::{
            ADAPTIVE_LEAD_STEP_DOWN_FRAMES, ADAPTIVE_LEAD_STEP_UP_FRAMES,
            ADAPTIVE_RELAX_HOLD_FRAMES, AdaptiveRingLead, AdaptiveRingProfile,
            DESKTOP_BASE_LEAD_FRAMES, DESKTOP_MAX_LEAD_FRAMES, MOBILE_BASE_LEAD_FRAMES,
            MOBILE_MAX_LEAD_FRAMES, RingLeadUpdate,
        },
    },
    music::{MusicPlugin, Transport, TransportSyncBridge},
};

const SAMPLE_RATE_44_1K: f32 = 44_100.0;
const SAMPLE_RATE_48K: f32 = 48_000.0;
const SAMPLE_RATE_96K: f32 = 96_000.0;
const SAMPLE_RATE_48K_HZ: u32 = 48_000;
const STEREO_CHANNELS: usize = 2;
const BLOCK_FRAMES: usize = 256;
const PITCH_MEASURE_BLOCKS: usize = 24;
const TARGET_A4_HZ: f64 = 440.0;
const MAX_PITCH_ERR_HZ: f64 = 2.5;
const SEQUENCER_STEPS: usize = 16;
const BASE_STEP_MIDI_NOTE: u8 = 60;
const MIDI_CLOCK_TICKS_PER_BEAT: u64 = 24;
const US_PER_MINUTE: u64 = 60_000_000;
const STALL_EXTRAPOLATION_CLAMP_SECS: f64 = 0.080;

fn build_music_test_app() -> (App, CommandQueue) {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.add_message::<StatusUpdateEvent>();
    app.init_resource::<tonarack::core::state::TonaRackState>();

    let tx = CommandQueue::with_capacity(256);
    let rx = tx.clone();
    let backend = AudioBackend {
        command_sender: tx,
        ..Default::default()
    };
    backend
        .diagnostics
        .sample_rate_hz
        .store(SAMPLE_RATE_48K_HZ, Ordering::Release);
    app.insert_resource(backend);
    app.add_plugins(MusicPlugin);
    (app, rx)
}

#[test]
fn test_bpm_drag_and_loop_toggle_preserve_live_playhead_phase() {
    let (mut app, rx) = build_music_test_app();
    let mut engine = AudioThreadState::new(STEREO_CHANNELS, f64::from(SAMPLE_RATE_48K));
    let mut pcm = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];

    // Initial sync frame establishes baseline transport at beat 0.0.
    {
        let mut t = app.world_mut().resource_mut::<Transport>();
        t.is_playing = true;
        t.bpm = 120.0;
    }
    app.update();
    engine.process(&mut pcm, None, &rx);

    // Simulate the real-time audio thread advancing ahead to beat 6.5 (`156,000` frames at 48 kHz)
    // while UI still holds an older status reading at beat 6.0 (`144,000` frames).
    engine.handle_command(AudioCommand::UpdateTransport(EngineTransport {
        playing: true,
        bpm: 120.0,
        position: 6.5,
        position_samples: 156_000,
        bar_beat: 6.5,
        loop_enabled: false,
        loop_start: 0.0,
        loop_end: 16.0,
        ..Default::default()
    }));
    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: 24,
            position_samples: 144_000,
            position_beats: 6.0,
            bpm: 120.0,
            playing: true,
            loop_enabled: false,
            loop_start: 0.0,
            loop_end: 16.0,
        }));
    app.update();

    // Drag BPM 120 -> 96 and toggle 4-bar looping ON without seeking.
    {
        let mut t = app.world_mut().resource_mut::<Transport>();
        t.bpm = 96.0;
        t.loop_enabled = true;
    }
    app.update();

    // Drain commands onto `engine` without advancing audio frames so we inspect pure command effect.
    while let Some(cmd) = rx.pop() {
        assert!(
            !matches!(cmd, AudioCommand::UpdateTransport(_)),
            "Non-seeking BPM/Loop edits must never emit full-overwrite UpdateTransport: {cmd:?}"
        );
        engine.handle_command(cmd);
    }

    assert!(
        (engine.transport.position - 6.5).abs() < 1.0e-6,
        "Audio thread beat position must stay at 6.5 across BPM drag, got {}",
        engine.transport.position
    );
    let expected_96bpm_samples = ((6.5 * 60.0 / 96.0) * f64::from(SAMPLE_RATE_48K)).round() as i64;
    assert!(
        (engine.transport.position_samples - expected_96bpm_samples).abs() <= 1,
        "position_samples must rescale to {} at 96 BPM so SequencerNode keeps step phase, got {}",
        expected_96bpm_samples,
        engine.transport.position_samples
    );
    assert!(engine.transport.loop_enabled);
    assert!((engine.transport.loop_end - 16.0).abs() < 1.0e-6);
}

#[test]
fn test_latency_compensated_playhead_subtracts_ring_lead_and_wraps_loop_seamlessly() {
    let (mut app, rx) = build_music_test_app();
    // 2,400 frames at 48 kHz = 50 ms = 0.10 beats at 120 BPM.
    app.world()
        .resource::<AudioBackend>()
        .diagnostics
        .output_latency_frames
        .store(2_400, Ordering::Release);

    {
        let mut t = app.world_mut().resource_mut::<Transport>();
        t.is_playing = true;
        t.bpm = 120.0;
        t.loop_enabled = true;
        t.loop_start = 0.0;
        t.loop_end = 16.0;
    }
    app.update();
    while rx.pop().is_some() {}

    // Engine reports render cursor at beat 2.10 -> speaker output is at beat 2.00.
    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: 8,
            position_samples: 50_400,
            position_beats: 2.10,
            bpm: 120.0,
            playing: true,
            loop_enabled: true,
            loop_start: 0.0,
            loop_end: 16.0,
        }));
    app.update();
    let compensated = app.world().resource::<Transport>().position_beats;
    assert!(
        (compensated - 2.00).abs() < 1.0e-4,
        "Expected audible playhead 2.00 beats (2.10 - 0.10 ring lead), got {compensated}"
    );

    // Between status packets, visual playhead advances smoothly via Time without triggering a seek!
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_millis(16));
    let prev_beats = app.world().resource::<Transport>().position_beats;
    app.update();
    let smoothed_beats = app.world().resource::<Transport>().position_beats;
    assert!(
        smoothed_beats >= prev_beats,
        "Smooth playhead must never move backward between status packets ({prev_beats} -> {smoothed_beats})"
    );
    assert!(
        rx.pop().is_none(),
        "Smooth visual playhead interpolation must never emit spurious UpdateTransport seeks"
    );

    // Engine render cursor wraps past 16.0 to 0.04 while last 0.06 beats of bar 4 are still playing!
    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: 0,
            position_samples: 960,
            position_beats: 0.04,
            bpm: 120.0,
            playing: true,
            loop_enabled: true,
            loop_start: 0.0,
            loop_end: 16.0,
        }));
    app.update();
    let wrapped_audible = app.world().resource::<Transport>().position_beats;
    assert!(
        (wrapped_audible - 15.94).abs() < 1.0e-4,
        "Audible playhead must finish bar 4 at 15.94 beats before wrapping, got {wrapped_audible}"
    );
}

#[test]
fn test_hot_swap_sample_rate_rescales_transport_samples_and_pending_nodes() {
    let mut state = AudioThreadState::new(STEREO_CHANNELS, 44_100.0);
    let osc_id = NodeId(uuid::Uuid::new_v4());
    state.handle_command(AudioCommand::SpawnNode(
        osc_id,
        Box::new(OscillatorNode::default()),
    ));
    state.handle_command(AudioCommand::UpdateTransport(EngineTransport {
        playing: true,
        bpm: 120.0,
        position: 4.0,
        position_samples: 88_200,
        bar_beat: 4.0,
        ..Default::default()
    }));

    // Switch hardware driver rate from default 44.1 kHz to 48 kHz before first process block.
    state.hot_swap_sample_rate_and_channels(SAMPLE_RATE_48K, STEREO_CHANNELS);
    assert!((state.sample_rate - 48_000.0).abs() < 1.0e-6);
    assert_eq!(
        state.transport.position_samples, 96_000,
        "Beat 4.0 at 120 BPM must rescale from 88,200 (44.1 kHz) to 96,000 (48 kHz)"
    );

    let rx = CommandQueue::with_capacity(16);
    rx.send(AudioCommand::SetMasterOutput(Some(osc_id)))
        .expect("set master");
    rx.send(AudioCommand::InjectMidiEvent(
        osc_id,
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 69,
                velocity: 0.9,
            },
        },
    ))
    .expect("inject note");

    // Isolated warmup using a private empty queue must NOT drain `rx` or advance beat 4.0!
    let empty_rx = CommandQueue::with_capacity(1);
    let saved_playing = state.transport.playing;
    state.transport.playing = false;
    let mut scratch = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
    for _ in 0..8 {
        scratch.fill(0.0);
        state.process(&mut scratch, None, &empty_rx);
    }
    state.transport.playing = saved_playing;
    assert!(
        (state.transport.position - 4.0).abs() < 1.0e-6,
        "Isolated warmup must not advance transport position"
    );

    // Real render pass consumes `rx` intact and produces audible 440 Hz tone on block 0.
    let mut out = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
    state.process(&mut out, None, &rx);
    let peak = out.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    assert!(
        peak > 1.0e-3,
        "Queued SpawnNode + NoteOn must survive warmup and sound immediately on block 0 (peak={peak})"
    );
}

#[test]
fn test_desktop_ring_policy_low_latency_base_and_max_clamp() {
    let mut lead = AdaptiveRingLead::new(AdaptiveRingProfile::DesktopWorker);
    assert_eq!(lead.target_lead_frames(), DESKTOP_BASE_LEAD_FRAMES);
    assert!(
        lead.target_lead_frames() <= 2048,
        "Desktop worker base lead ({DESKTOP_BASE_LEAD_FRAMES}) must stay tight (<= 42.7 ms at 48 kHz)"
    );
    let step = lead.observe(256, 1);
    assert_eq!(
        step,
        RingLeadUpdate::Expanded {
            previous: DESKTOP_BASE_LEAD_FRAMES,
            current: DESKTOP_BASE_LEAD_FRAMES + ADAPTIVE_LEAD_STEP_UP_FRAMES,
            underrun_delta: 1,
        }
    );
    let clamped = lead.observe(512, 50);
    assert_eq!(
        clamped,
        RingLeadUpdate::Expanded {
            previous: DESKTOP_BASE_LEAD_FRAMES + ADAPTIVE_LEAD_STEP_UP_FRAMES,
            current: DESKTOP_MAX_LEAD_FRAMES,
            underrun_delta: 49,
        }
    );
}

#[test]
fn test_audible_transport_position_scales_samples_with_playback_speed_and_zero_speed_guard() {
    let (mut app, rx) = build_music_test_app();
    app.world()
        .resource::<AudioBackend>()
        .diagnostics
        .output_latency_frames
        .store(4_800, Ordering::Release); // 100 ms at 48 kHz

    {
        let mut t = app.world_mut().resource_mut::<Transport>();
        t.is_playing = true;
        t.bpm = 120.0;
        t.playback_speed = 2.0; // 4.0 beats/sec -> 12,000 samples/beat
        t.loop_enabled = true;
        t.loop_start = 0.0;
        t.loop_end = 16.0;
    }
    app.update();
    while rx.pop().is_some() {}

    // First packet past 0.25 beats marks `has_completed_first_loop = true`.
    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: 60,
            position_samples: 180_000,
            position_beats: 15.0,
            bpm: 120.0,
            playing: true,
            loop_enabled: true,
            loop_start: 0.0,
            loop_end: 16.0,
        }));
    app.update();

    // Engine wraps to beat 0.2 (`2,400` frames at 2x speed), while speakers (`-4,800` frames = `-0.4` beats)
    // are still at beat `15.8` (`3.95 s` = `189,600` frames at 48 kHz, NOT `379,200` frames).
    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: 0,
            position_samples: 2_400,
            position_beats: 0.2,
            bpm: 120.0,
            playing: true,
            loop_enabled: true,
            loop_start: 0.0,
            loop_end: 16.0,
        }));
    app.update();
    {
        let t = app.world().resource::<Transport>();
        assert!(
            (t.position_beats - 15.8).abs() < 1.0e-6,
            "Expected wrapped audible beat 15.8 at 2x speed, got {}",
            t.position_beats
        );
        assert_eq!(
            t.position_samples, 189_600,
            "audible_samples must scale by playback_speed=2.0 (189,600 frames at 4.0 beats/s), got {}",
            t.position_samples
        );
    }

    // Smooth visual extrapolation (10 ms -> +0.04 beats -> 15.84 beats -> +480 frames = 190,080)
    // must keep `position_samples` phase-locked without triggering any spurious `UpdateTransport` seek.
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_millis(10),
    ));
    app.update();
    while let Some(cmd) = rx.pop() {
        assert!(
            !matches!(cmd, AudioCommand::UpdateTransport(_)),
            "2x playback_speed visual extrapolation must never trigger a false seek: {cmd:?}"
        );
    }
    assert_eq!(
        app.world().resource::<Transport>().position_samples,
        190_080
    );

    // Zero-speed guard (`playback_speed = 0.0`): stationary playhead must preserve `raw.position_samples`.
    {
        let mut t = app.world_mut().resource_mut::<Transport>();
        t.playback_speed = 0.0;
    }
    app.update();
    while rx.pop().is_some() {}
    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: 16,
            position_samples: 96_000,
            position_beats: 4.0,
            bpm: 120.0,
            playing: true,
            loop_enabled: true,
            loop_start: 0.0,
            loop_end: 16.0,
        }));
    app.update();
    let t = app.world().resource::<Transport>();
    assert!((t.position_beats - 4.0).abs() < 1.0e-6);
    assert_eq!(t.position_samples, 96_000);
}

fn measure_sine_freq_hz(interleaved_stereo: &[f32], sample_rate_hz: f64) -> f64 {
    let mut crossings = Vec::new();
    let frames = interleaved_stereo.len() / STEREO_CHANNELS;
    for f in 1..frames {
        let prev = f64::from(interleaved_stereo[(f - 1) * STEREO_CHANNELS]);
        let curr = f64::from(interleaved_stereo[f * STEREO_CHANNELS]);
        if prev <= 0.0 && curr > 0.0 {
            let frac = -prev / (curr - prev);
            crossings.push((f - 1) as f64 + frac);
        }
    }
    assert!(
        crossings.len() >= 8,
        "Expected >= 8 positive zero crossings, got {}",
        crossings.len()
    );
    let first = crossings[1];
    let last = *crossings.last().expect("non-empty crossings");
    let periods = (crossings.len() - 2) as f64;
    let avg_period_samples = (last - first) / periods;
    sample_rate_hz / avg_period_samples
}

#[test]
fn test_hot_swap_sample_rate_preserves_oscillator_440hz_pitch_across_44k_48k_96k() {
    let mut state = AudioThreadState::new(STEREO_CHANNELS, f64::from(SAMPLE_RATE_44_1K));
    let osc_id = NodeId(uuid::Uuid::new_v4());
    let mut osc = OscillatorNode::default();
    osc.set_parameter("frequency", DataValue::Control(TARGET_A4_HZ as f32));
    state.handle_command(AudioCommand::SpawnNode(osc_id, Box::new(osc)));
    state.handle_command(AudioCommand::SetMasterOutput(Some(osc_id)));
    state.handle_command(AudioCommand::UpdateTransport(EngineTransport {
        playing: true,
        bpm: 120.0,
        position: 2.0,
        position_samples: 44_100,
        bar_beat: 2.0,
        ..Default::default()
    }));

    let rx = CommandQueue::with_capacity(16);
    // Hot-swap BEFORE first block (`osc` is still in `pending_nodes`!) to 48 kHz, then 96 kHz,
    // then back to 44.1 kHz, asserting exact 440 Hz sine pitch and finite samples at every rate.
    for (target_sr, expected_pos_samples_before_render) in [
        (SAMPLE_RATE_48K, 48_000_i64),
        (SAMPLE_RATE_96K, 0_i64),
        (SAMPLE_RATE_44_1K, 0_i64),
    ] {
        state.hot_swap_sample_rate_and_channels(target_sr, STEREO_CHANNELS);
        if expected_pos_samples_before_render > 0 {
            assert_eq!(
                state.transport.position_samples,
                expected_pos_samples_before_render
            );
        }
        // Discard 2 warmup blocks, then capture `PITCH_MEASURE_BLOCKS` blocks of steady sine.
        let mut warmup = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
        for _ in 0..2 {
            warmup.fill(0.0);
            state.process(&mut warmup, None, &rx);
        }
        let mut captured =
            Vec::with_capacity(PITCH_MEASURE_BLOCKS * BLOCK_FRAMES * STEREO_CHANNELS);
        let mut blk = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
        for _ in 0..PITCH_MEASURE_BLOCKS {
            blk.fill(0.0);
            state.process(&mut blk, None, &rx);
            assert!(
                blk.iter().all(|s| s.is_finite()),
                "Non-finite audio sample at {target_sr} Hz"
            );
            captured.extend_from_slice(&blk);
        }
        let measured_hz = measure_sine_freq_hz(&captured, f64::from(target_sr));
        assert!(
            (measured_hz - TARGET_A4_HZ).abs() <= MAX_PITCH_ERR_HZ,
            "Oscillator pitch drifted after hot_swap to {target_sr} Hz: expected {TARGET_A4_HZ} Hz, got {measured_hz:.2} Hz"
        );
    }
}

#[test]
fn test_live_sequencer_erratic_bpm_changes_and_midi_clock_ticks_never_skip_or_burst_steps() {
    let mut engine = AudioThreadState::new(STEREO_CHANNELS, f64::from(SAMPLE_RATE_48K));
    engine.handle_command(AudioCommand::UpdateTransport(EngineTransport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        bar_beat: 0.0,
        loop_enabled: false,
        loop_start: 0.0,
        loop_end: 16.0,
        ..Default::default()
    }));

    let mut pattern = Pattern {
        length: SEQUENCER_STEPS,
        time_division: 1.0,
        ..Default::default()
    };
    for step in 0..SEQUENCER_STEPS {
        pattern.notes.push(NoteEvent {
            step: step as f32,
            trigger: true,
            note: BASE_STEP_MIDI_NOTE + step as u8,
            duration: 0.5,
            velocity: 0.9,
            ..Default::default()
        });
    }
    let mut seq = SequencerNode::new();
    seq.track_count = 1;
    seq.default_steps = SEQUENCER_STEPS;
    seq.sequence_data.resize_tracks(1);
    seq.sequence_data.tracks[0].patterns[0] = pattern;

    let rx = CommandQueue::with_capacity(64);
    let mut pcm = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
    let mut fired_notes = Vec::new();
    let mut clock_now_us = 1_000_000_u64;

    for block_idx in 0..420 {
        match block_idx {
            45 => {
                assert!(
                    !engine.handle_command(AudioCommand::SetTransportTempo(180.0)),
                    "SetTransportTempo(180.0) must not force a topology rebuild"
                );
            }
            105 => {
                assert!(
                    !engine.handle_command(AudioCommand::SetTransportTempo(72.0)),
                    "SetTransportTempo(72.0) must not force a topology rebuild"
                );
            }
            195 => {
                assert!(
                    !engine.handle_command(AudioCommand::SetTransportTempo(144.0)),
                    "SetTransportTempo(144.0) must not force a topology rebuild"
                );
            }
            260..=270 => {
                // External MIDI clock ticks at 150 BPM (`16,666 us` per 24-PPQN tick).
                let tick_period_us = US_PER_MINUTE / (150 * MIDI_CLOCK_TICKS_PER_BEAT);
                clock_now_us += tick_period_us;
                assert!(
                    !engine.handle_command(AudioCommand::MidiClockTick(clock_now_us)),
                    "MidiClockTick must not force a topology rebuild"
                );
            }
            _ => {}
        }

        let ctx = ProcessContext {
            active_take: None,
            sample_rate: engine.sample_rate,
            channels: STEREO_CHANNELS,
            transport: &engine.transport,
            parameters: &[],
            param_slices: &audio_engine::graph::context::EMPTY_PARAM_SLICES,
            parameter_registry: &[],
            delta_time: BLOCK_FRAMES as f32 / SAMPLE_RATE_48K,
            budget_micros: 0,
            hardware_input: None,
            visualizer_config: audio_engine::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            ..ProcessContext::default()
        };
        let empty_in = engine.pool.get_data_batch(0);
        let outputs = seq.process_buffer_impl(empty_in, BLOCK_FRAMES, &mut engine.pool, &ctx);
        if let Some(DataValue::Midi(midi_buf)) = outputs.get(0) {
            for ev in midi_buf.as_ref() {
                if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                    && velocity > 0.0
                {
                    fired_notes.push(note);
                }
            }
        }
        outputs.return_to_pool(&mut engine.pool);

        pcm.fill(0.0);
        engine.process(&mut pcm, None, &rx);
    }

    assert!(
        fired_notes.len() >= SEQUENCER_STEPS + 4,
        "Expected > 1 full bar of steps across BPM & MIDI clock ramps, got {}",
        fired_notes.len()
    );
    for (idx, &note) in fired_notes.iter().enumerate() {
        let expected = BASE_STEP_MIDI_NOTE + (idx % SEQUENCER_STEPS) as u8;
        assert_eq!(
            note, expected,
            "Step sequence broke at trigger #{idx} (expected note {expected}, got {note}): {fired_notes:?}"
        );
    }
}

#[test]
fn test_non_4_4_meter_and_nonzero_loop_start_latency_compensation_and_extrapolation_clamp() {
    let (mut app, rx) = build_music_test_app();
    // 100 ms ring lead at 48 kHz = 4,800 frames.
    app.world()
        .resource::<AudioBackend>()
        .diagnostics
        .output_latency_frames
        .store(4_800, Ordering::Release);

    // 7/8 meter (`loop_start = 4.0`, `loop_end = 18.0`, span = `14.0` beats), `1.5x` speed.
    // Effective beat rate: `120 * 1.5 / 60 = 3.0` beats/sec (`16,000` samples/beat).
    {
        let mut t = app.world_mut().resource_mut::<Transport>();
        t.is_playing = true;
        t.bpm = 120.0;
        t.playback_speed = 1.5;
        t.time_sig_map = vec![(0.0, 7, 8)];
        t.loop_enabled = true;
        t.loop_start = 4.0;
        t.loop_end = 18.0;
    }
    app.update();
    while rx.pop().is_some() {}

    // Establish `has_completed_first_loop = true` inside `[4.0, 18.0)`.
    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: 40,
            position_samples: 160_000,
            position_beats: 10.0,
            bpm: 120.0,
            playing: true,
            loop_enabled: true,
            loop_start: 4.0,
            loop_end: 18.0,
        }));
    app.update();

    // Engine wraps to `4.1` beats while speakers (`-0.3` beats at 3.0 beats/sec) are still at `17.8` beats.
    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: 16,
            position_samples: 65_600,
            position_beats: 4.1,
            bpm: 120.0,
            playing: true,
            loop_enabled: true,
            loop_start: 4.0,
            loop_end: 18.0,
        }));
    app.update();
    {
        let t = app.world().resource::<Transport>();
        assert!(
            (t.position_beats - 17.8).abs() < 1.0e-6,
            "Expected wrapped audible beat 17.8 in [4.0, 18.0), got {}",
            t.position_beats
        );
        let expected_samples = ((17.8 / 3.0) * f64::from(SAMPLE_RATE_48K)).round() as i64;
        assert_eq!(t.position_samples, expected_samples);
    }

    // Stall for 250 ms without status packets -> extrapolation MUST clamp at 80 ms (+0.24 beats -> 4.04).
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
        Duration::from_millis(250),
    ));
    app.update();
    let expected_clamped_beats = 4.0 + (17.8 + STALL_EXTRAPOLATION_CLAMP_SECS * 3.0 - 4.0) % 14.0;
    let after_stall_beats = app.world().resource::<Transport>().position_beats;
    assert!(
        (after_stall_beats - expected_clamped_beats).abs() < 1.0e-6,
        "Playhead must clamp at 80 ms extrapolation ({expected_clamped_beats}), got {after_stall_beats}"
    );
    // Second 250 ms tick with still no audio packet must NOT drift any further!
    app.update();
    assert!(
        (app.world().resource::<Transport>().position_beats - after_stall_beats).abs() < 1.0e-9,
        "Stalled audio driver must not extrapolate past the 80 ms cap"
    );

    // Pausing must perform zero `ResMut<Transport>` change ticks on steady packets.
    {
        let mut t = app.world_mut().resource_mut::<Transport>();
        t.is_playing = false;
    }
    app.update();
    let (paused_step, paused_samples, paused_beats) = {
        let t = app.world().resource::<Transport>();
        (t.current_step, t.position_samples, t.position_beats)
    };
    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: paused_step,
            position_samples: paused_samples,
            position_beats: paused_beats,
            bpm: 120.0,
            playing: false,
            loop_enabled: true,
            loop_start: 4.0,
            loop_end: 18.0,
        }));
    app.update();
    let changed_when_paused_steady = app.world().resource_ref::<Transport>().is_changed();
    assert!(
        !changed_when_paused_steady,
        "Steady paused transport status must not trigger DerefMut / is_changed()"
    );
}

#[test]
fn test_deterministic_rewind_near_zero_beats_forces_seek_and_settles_cleanly() {
    let (mut app, rx) = build_music_test_app();
    {
        let mut t = app.world_mut().resource_mut::<Transport>();
        t.is_playing = true;
        t.bpm = 120.0;
    }
    app.update();
    while rx.pop().is_some() {}

    // Engine is at beat 0.015 (strictly below `USER_SEEK_THRESHOLD_BEATS = 0.05`!).
    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: 0,
            position_samples: 360,
            position_beats: 0.015,
            bpm: 120.0,
            playing: true,
            loop_enabled: false,
            loop_start: 0.0,
            loop_end: 16.0,
        }));
    app.update();

    // User clicks Rewind -> `request_seek_to_beat(..., 0.0)` MUST emit `UpdateTransport` even from 0.015!
    app.world_mut()
        .resource_scope(|world, mut bridge: Mut<TransportSyncBridge>| {
            let mut transport = world.resource_mut::<Transport>();
            bridge.request_seek_to_beat(&mut transport, 0.0);
        });
    app.update();

    let mut saw_seek_cmd = false;
    while let Some(cmd) = rx.pop() {
        if let AudioCommand::UpdateTransport(t) = cmd {
            assert!((t.position - 0.0).abs() < 1.0e-9);
            assert_eq!(t.position_samples, 0);
            saw_seek_cmd = true;
        }
    }
    assert!(
        saw_seek_cmd,
        "request_seek_to_beat(0.0) from beat 0.015 must still dispatch AudioCommand::UpdateTransport"
    );

    // Stale pre-seek packet (`0.08` beats) must be ignored during settle window, then fresh `0.005` re-locks.
    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: 0,
            position_samples: 1_920,
            position_beats: 0.08,
            bpm: 120.0,
            playing: true,
            loop_enabled: false,
            loop_start: 0.0,
            loop_end: 16.0,
        }));
    app.update();
    assert!(
        app.world().resource::<Transport>().position_beats < 0.02,
        "Stale in-flight status packet must not overwrite fresh rewind to 0.0"
    );

    app.world_mut()
        .write_message(StatusUpdateEvent(StatusUpdate::TransportPosition {
            current_step: 0,
            position_samples: 120,
            position_beats: 0.005,
            bpm: 120.0,
            playing: true,
            loop_enabled: false,
            loop_start: 0.0,
            loop_end: 16.0,
        }));
    app.update();
    assert!((app.world().resource::<Transport>().position_beats - 0.005).abs() < 1.0e-6);
}

#[test]
fn test_mobile_and_desktop_ring_policy_hysteresis_and_u32_cursor_wraparound() {
    for (profile, base_lead, max_lead) in [
        (
            AdaptiveRingProfile::DesktopWorker,
            DESKTOP_BASE_LEAD_FRAMES,
            DESKTOP_MAX_LEAD_FRAMES,
        ),
        (
            AdaptiveRingProfile::MobileWorker,
            MOBILE_BASE_LEAD_FRAMES,
            MOBILE_MAX_LEAD_FRAMES,
        ),
    ] {
        let mut lead = AdaptiveRingLead::new(profile);
        assert_eq!(lead.target_lead_frames(), base_lead);

        // Proactive floor boost widens immediately and clamps at `max_lead`.
        assert!(lead.apply_proactive_floor(base_lead + ADAPTIVE_LEAD_STEP_UP_FRAMES));
        assert_eq!(
            lead.target_lead_frames(),
            base_lead + ADAPTIVE_LEAD_STEP_UP_FRAMES
        );
        assert!(!lead.apply_proactive_floor(base_lead));

        // Cursor crossing `u32::MAX -> 0` with zero underruns must relax cleanly after hold window.
        let mut cursor = u32::MAX - 512;
        lead.observe(cursor, 0);
        let step_frames = 4_096_u32;
        let ticks_needed = (ADAPTIVE_RELAX_HOLD_FRAMES / u64::from(step_frames)) + 2;
        let mut relaxed = false;
        for _ in 0..ticks_needed {
            cursor = cursor.wrapping_add(step_frames);
            if let RingLeadUpdate::Relaxed { previous, current } = lead.observe(cursor, 0) {
                assert_eq!(previous - current, ADAPTIVE_LEAD_STEP_DOWN_FRAMES);
                relaxed = true;
                break;
            }
        }
        assert!(
            relaxed,
            "Profile {profile:?} must relax after sustained clean playback across u32 wrap"
        );

        // Massive burst underrun clamps strictly to `max_lead`.
        let burst = lead.observe(cursor.wrapping_add(256), 100);
        assert!(matches!(burst, RingLeadUpdate::Expanded { current, .. } if current == max_lead));
        assert_eq!(lead.target_lead_frames(), max_lead);
    }
}
