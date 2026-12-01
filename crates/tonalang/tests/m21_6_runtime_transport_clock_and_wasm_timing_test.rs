//! M21.6 Integration & Gate R Verification Suite:
//! Runtime Transport, Clock & WASM Timing (`F6.1`, `F6.6`–`F6.10`).

use audio_engine::{
    commands::AudioCommand,
    data_model::{MidiEvent, TimedMidiEvent},
    engine::{AudioThreadState, CommandReceiver},
    graph::{GraphNode, NodeId},
    modules::poly_synth::PolySynthNode,
    persistence::compile_topology,
};
use tonalang::{
    compile,
    runtime::{AudioRuntime, PunchInFxKind},
};

struct EmptyCmdReceiver;

impl CommandReceiver for EmptyCmdReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

/// `F6.1`: `AudioRuntime` updates engine `Transport` (`bpm`, `playing`, `position`,
/// `position_samples`) on every slice, preserves active tempo across punch-in release,
/// and drives tempo-synced `PerformanceFx` stutter at the active section's BPM.
#[test]
fn test_f6_1_runtime_updates_engine_transport_bpm_playing_position_and_stutter_period() {
    let script = "\
bpm: 120
mastering: raw
automix: off
lead = PolySynth(waveform: #saw, cutoff: 4000hz, attack: 1ms, decay: 50ms, sustain: 1.0, release: 20ms)
fx = PerformanceFx(stutter: 0, stutter_div: 2, mix: 1.0)
dly = Delay(time: 250ms, feedback: 0.35, mix: 0.25)
lead > fx > dly > out

#intro 1bars {
    lead [C4 E4 G4 C5]
}

#fast 2bars, bpm: 180 {
    lead [C4 _ _ _  C4 _ _ _]
}

song {
    1..2 #intro
    2..4 #fast
}
";
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");

    let mut runtime = AudioRuntime::new(48_000.0);
    runtime.load_graph(graph, false);
    assert!(!runtime.context.state.transport.playing);
    assert!((runtime.context.state.transport.bpm - 120.0).abs() < 1e-4);

    runtime.play();
    assert!(runtime.context.state.transport.playing);

    // Render 4 beats of #intro at 120 BPM (2.0 seconds = 96,000 samples) + 256 samples into #fast
    let mut left = vec![0.0_f32; 96_000 + 256];
    let mut right = vec![0.0_f32; 96_000 + 256];
    runtime.process(&mut left, &mut right);

    assert!(
        (runtime.bpm - 180.0).abs() < 1e-4,
        "Runtime BPM inside #fast must be 180.0, got {}",
        runtime.bpm
    );
    assert!(
        (runtime.context.state.transport.bpm - 180.0).abs() < 1e-3,
        "Engine Transport BPM inside #fast must be 180.0, got {}",
        runtime.context.state.transport.bpm
    );
    assert!(
        runtime.context.state.transport.playing,
        "Engine Transport.playing must be true while AudioRuntime is running"
    );
    assert!(
        (runtime.context.state.transport.position - runtime.current_beat).abs() < 1e-5,
        "Engine Transport.position ({}) must match runtime.current_beat ({})",
        runtime.context.state.transport.position,
        runtime.current_beat
    );
    assert_eq!(
        runtime.context.state.transport.position_samples,
        (96_000 + 256) as i64,
        "Engine Transport.position_samples must match rendered_frames"
    );

    // Trigger and release a momentary punch-in inside #fast; tempo must remain 180.0 BPM
    runtime.trigger_momentary_punch_in(PunchInFxKind::Stutter16, true, 1.0);
    runtime.trigger_momentary_punch_in(PunchInFxKind::Stutter16, false, 1.0);
    assert!(
        (runtime.bpm - 180.0).abs() < 1e-4
            && (runtime.context.state.transport.bpm - 180.0).abs() < 1e-3,
        "Releasing punch-in inside #fast must preserve 180.0 BPM, got runtime={} transport={}",
        runtime.bpm,
        runtime.context.state.transport.bpm
    );

    // Audio measurement of stutter16 repeat period inside #fast (180 BPM):
    // 1/16 beat at 180 BPM = (60 / 180) / 4 = 1/12 s = 4,000 samples at 48 kHz
    // (whereas at compile-time 120 BPM it would be 6,000 samples).
    let stutter_script = "\
bpm: 120
mastering: raw
automix: off
lead = PolySynth(waveform: #saw, cutoff: 6000hz, attack: 1ms, decay: 40ms, sustain: 0.0, release: 10ms)
fx = PerformanceFx(stutter: 0, stutter_div: 2, mix: 1.0)
lead > fx > out

#intro 1bars {
    lead [C4 _ _ _]
}

#fast 2bars, bpm: 180 {
    lead [C4 _ _ _  _ _ _ _]
}

song {
    1..2 #intro
    2..4 #fast
}
";
    let stutter_graph = compile(stutter_script).graph.expect("stutter graph");
    let mut stutter_rt = AudioRuntime::new(48_000.0);
    stutter_rt.load_graph(stutter_graph, false);
    let fx_id = *stutter_rt.name_to_node_id.get("fx").expect("fx node id");
    stutter_rt
        .context
        .command_sender()
        .send(AudioCommand::SetMasterOutput(Some(fx_id)))
        .expect("set master output to fx");
    stutter_rt.play();
    // Advance to beat 4.0 (start of #fast, 96,000 samples at 120 BPM) + 4,000 samples so the C4
    // pluck is captured in `PerformanceFx`'s stutter ring buffer before stutter engages.
    let (_pre_l, _pre_r) = stutter_rt.process_block(96_000 + 4_000);
    // Engage PerformanceFx stutter (stutter = 1.0) inside #fast
    stutter_rt.update_parameter_live("fx", "stutter", 1.0);
    let (st_l, _) = stutter_rt.process_block(16_000);

    // Measure autocorrelation of the stuttered region [2000..10000] at lag 4000 (180 BPM) vs lag 6000 (120 BPM)
    let region = &st_l[2_000..10_000];
    let autocorr_at = |lag: usize| -> f64 {
        let mut sum = 0.0_f64;
        let count = st_l.len().saturating_sub(2_000 + lag).min(region.len());
        for i in 0..count {
            sum += f64::from(st_l[2_000 + i]) * f64::from(st_l[2_000 + i + lag]);
        }
        sum / (count.max(1) as f64)
    };
    let corr_180 = autocorr_at(4_000);
    let corr_120 = autocorr_at(6_000);
    assert!(
        corr_180 > 1e-5 && corr_180 > corr_120 * 2.0,
        "Stutter repeat autocorrelation inside #fast (180 BPM) must peak at 4000 samples (corr_180={corr_180:.6}, corr_120={corr_120:.6})"
    );

    // Verify stop() resets transport state
    runtime.stop();
    assert!(!runtime.context.state.transport.playing);
    assert!(runtime.context.state.transport.position.abs() < 1e-9);
    assert_eq!(runtime.context.state.transport.position_samples, 0);
}

/// `F6.6`: `CompiledGraph::beats_per_bar()` and `AudioRuntime::beats_per_bar` honour `meter: 7/8`
/// (`3.5` beats/bar) for quantized hot-reload bar swaps and `ensure_events_cover_duration`.
#[test]
fn test_f6_6_meter_7_8_bar_quantized_hot_reload_and_auto_loop_length() {
    let script_v1 = "\
bpm: 120
meter: 7/8
mastering: raw
automix: off
lead = PolySynth(waveform: #saw, cutoff: 5000hz, attack: 1ms, sustain: 1.0, release: 20ms)
#bar1 1bars {
    lead [_ _ _ _ _ _ _]
}
song {
    1..3 #bar1
}
";
    let compiled_v1 = compile(script_v1);
    assert!(
        compiled_v1.diagnostics.is_empty(),
        "v1 diagnostics: {:?}",
        compiled_v1.diagnostics
    );
    let graph_v1 = compiled_v1.graph.expect("graph v1");
    assert!(
        (graph_v1.beats_per_bar() - 3.5).abs() < 1e-6,
        "Expected beats_per_bar() == 3.5 for meter: 7/8, got {}",
        graph_v1.beats_per_bar()
    );

    let mut runtime = AudioRuntime::new(48_000.0);
    runtime.load_graph(graph_v1, false);
    assert!(
        (runtime.beats_per_bar - 3.5).abs() < 1e-6,
        "Expected runtime.beats_per_bar == 3.5, got {}",
        runtime.beats_per_bar
    );
    runtime.play();

    // Advance 1.0 beat (24,000 samples at 120 BPM, 48 kHz)
    let (_beat1_l, _beat1_r) = runtime.process_block(24_000);
    assert!((runtime.current_beat - 1.0).abs() < 1e-4);

    // Hot-reload v2 with a sustained synth note starting at bar 2 (beat 3.5 in 7/8)
    let script_v2 = "\
bpm: 120
meter: 7/8
mastering: raw
automix: off
lead = PolySynth(waveform: #saw, cutoff: 5000hz, attack: 1ms, sustain: 1.0, release: 20ms)
#bar1 1bars {
    lead [_ _ _ _ _ _ _]
}
#bar2 1bars {
    lead [C5 C5 C5 C5 C5 C5 C5]
}
song {
    1..2 #bar1
    2..3 #bar2
}
";
    let graph_v2 = compile(script_v2).graph.expect("graph v2");
    runtime.hot_reload_quantized(graph_v2, 1.0);

    let (swap_beat, _, _) = runtime
        .pending_quantized_events
        .as_ref()
        .expect("pending quantized swap must be scheduled");
    assert!(
        (*swap_beat - 3.5).abs() < 1e-6,
        "In 7/8 meter, 1-bar quantized hot-reload at beat 1.0 must swap at beat 3.5 (not 4.0), got {swap_beat}"
    );

    // Render from beat 1.0 to beat 4.0 (3.0 beats = 72,000 samples):
    // - Samples 0..60,000 correspond to beats 1.0..3.5 (must be silent)
    // - Samples 60,000..72,000 correspond to beats 3.5..4.0 (must contain the new pattern onset at beat 3.5!)
    let (out_l, _) = runtime.process_block(72_000);
    let pre_swap_peak = out_l[..59_900]
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    let post_swap_rms = (out_l[60_000..66_000]
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum::<f64>()
        / 6_000.0)
        .sqrt();
    assert!(
        pre_swap_peak < 1e-4,
        "Audio before beat 3.5 (sample 60,000) must remain silent, got peak {pre_swap_peak}"
    );
    assert!(
        post_swap_rms > 1e-2,
        "New pattern must become audible at beat 3.5 (sample 60,000, before beat 4.0), got rms {post_swap_rms}"
    );

    // Verify ensure_events_cover_duration tiles 1-bar 7/8 patterns at multiples of 3.5 beats
    let script_tile = "\
bpm: 120
meter: 7/8
mastering: raw
automix: off
kick = Drum(#kick)
kick [X _ _ _ _ _ _]
";
    let graph_tile = compile(script_tile).graph.expect("graph tile");
    let mut tile_rt = AudioRuntime::new(48_000.0);
    tile_rt.load_graph(graph_tile, false);
    tile_rt.ensure_events_cover_duration(10.5);
    let onset_beats: Vec<f64> = tile_rt
        .sorted_events
        .iter()
        .filter(|ev| ev.is_onset())
        .map(|ev| ev.time_in_beats)
        .collect();
    assert!(
        onset_beats.iter().any(|&b| (b - 3.5).abs() < 1e-6)
            && onset_beats.iter().any(|&b| (b - 7.0).abs() < 1e-6),
        "Auto-loop in 7/8 must repeat at beats 3.5 and 7.0 (not 4.0 and 8.0), got {onset_beats:?}"
    );
}

/// `F6.7`: Engine MIDI Clock (24 PPQN) & MTC quarter-frame emission preserves exact tick count
/// across loop wraps and stamps each tick with its sample-accurate sub-block offset.
#[test]
fn test_f6_7_midi_clock_24ppqn_and_mtc_no_dropped_ticks_on_loop_wrap_and_exact_sample_timing() {
    let mut state = AudioThreadState::new(2, 48_000.0);
    state.handle_command(AudioCommand::SetTransportPlaying(true));
    state.transport.bpm = 120.0;
    state.transport.loop_enabled = true;
    state.transport.loop_start = 0.0;
    state.transport.loop_end = 1.0;
    state.transport.smpte_frame_rate = 24.0;

    let status_queue = std::sync::Arc::new(audio_engine::queues::StatusQueue::new());
    state.status_queue = Some(status_queue.clone());

    let empty_rx = EmptyCmdReceiver;
    let block_frames = 512usize;
    let total_blocks = 375usize; // 375 * 512 = 192,000 samples = 4.0 s = 8.0 beats at 120 BPM
    let mut out_buf = vec![0.0_f32; block_frames * 2];

    let mut clock_abs_samples = Vec::new();
    let mut clock_subblock_timings = Vec::new();
    let mut mtc_count = 0usize;

    for blk in 0..total_blocks {
        let block_start_sample = blk * block_frames;
        state.process(&mut out_buf, None, &empty_rx);
        while let Some(msg) = status_queue.try_receive() {
            if let audio_engine::status::StatusUpdate::MidiEvent(evt) = msg {
                match evt.event {
                    MidiEvent::Clock => {
                        assert!(
                            (evt.timing as usize) < block_frames,
                            "Clock timing {} must be < block_frames {}",
                            evt.timing,
                            block_frames
                        );
                        clock_subblock_timings.push(evt.timing);
                        clock_abs_samples.push(block_start_sample + evt.timing as usize);
                    }
                    MidiEvent::MidiTimeCode { .. } => {
                        mtc_count += 1;
                    }
                    _ => {}
                }
            }
        }
    }

    // 8.0 beats * 24 PPQN = 192 MIDI Clock ticks
    assert_eq!(
        clock_abs_samples.len(),
        192,
        "Expected exactly 192 MIDI Clock ticks across 8 looped beats (4.0s @ 120 BPM), got {}",
        clock_abs_samples.len()
    );
    assert!(
        clock_subblock_timings.iter().any(|&t| t > 0),
        "MIDI Clock events must carry non-zero sample-accurate sub-block offsets"
    );

    // At 120 BPM and 48 kHz, 1 beat = 24,000 samples, so each 1/24-beat tick is 1,000 samples apart.
    for (idx, &abs_sample) in clock_abs_samples.iter().enumerate() {
        let expected_sample = (idx + 1) * 1_000;
        let diff = (abs_sample as isize - expected_sample as isize).abs();
        assert!(
            diff <= 1,
            "Tick {} landed at sample {}, expected {} (±1 sample)",
            idx + 1,
            abs_sample,
            expected_sample
        );
    }

    // 4.0 seconds * 24 fps * 4 quarter-frames/frame = 384 MTC quarter-frames across the 8 loops
    assert_eq!(
        mtc_count, 384,
        "Expected 384 MTC quarter-frame messages across 8 looped beats, got {mtc_count}"
    );
}

/// `F6.8`: `UnifiedEventQueue` sub-block splitter pops events at `frames_processed` before
/// computing `next_event_frame`, preventing a zero-length iteration from recycling and dropping
/// deferred `InjectMidi` events timed after a mid-block `ParamChange`.
#[test]
fn test_f6_8_unified_event_queue_subblock_splitter_preserves_deferred_midi_after_param_change() {
    let mut state = AudioThreadState::new(2, 48_000.0);
    state.realtime_safety_checks = false;

    let synth_id = NodeId::new();
    let mut synth = Box::new(PolySynthNode::new(8));
    synth.set_parameter("attack", audio_engine::graph::DataValue::Control(0.001));
    synth.set_parameter("sustain", audio_engine::graph::DataValue::Control(1.0));
    let synth_def = synth.definition();

    state.handle_command(AudioCommand::SpawnNode(synth_id, synth));
    let (wires, exec_order) =
        compile_topology(&[synth_id], &[], &[(synth_id, synth_def)]).expect("compile topology");
    state.handle_command(AudioCommand::UpdateTopology {
        wires,
        execution_order: exec_order,
        definitions: Vec::new(),
        modulations: Vec::new(),
    });
    state.handle_command(AudioCommand::SetMasterOutput(Some(synth_id)));

    let empty_rx = EmptyCmdReceiver;
    // Warm up 1 block so topology and dense node IDs are committed
    let mut warm_buf = vec![0.0_f32; 256 * 2];
    state.process(&mut warm_buf, None, &empty_rx);

    let synth_dense = *state
        .node_id_to_dense
        .get(&synth_id)
        .expect("synth dense id");

    // Inject a NoteOn at sample 200 via InjectMidi AND push a ParamChange at sample 100 to UnifiedEventQueue
    state.handle_command(AudioCommand::InjectMidi(
        synth_id,
        vec![TimedMidiEvent {
            timing: 200,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 69,
                velocity: 1.0,
            },
        }],
    ));
    assert!(
        state
            .unified_event_queue
            .push_param_change(100, synth_dense, 0, 12_000.0),
        "push_param_change at frame 100 must succeed"
    );

    let mut out_buf = vec![0.0_f32; 256 * 2];
    state.process(&mut out_buf, None, &empty_rx);

    let pre_note_peak = out_buf[..200 * 2]
        .iter()
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    let post_note_rms = (out_buf[200 * 2..256 * 2]
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum::<f64>()
        / (56.0 * 2.0))
        .sqrt();

    assert!(
        pre_note_peak < 1e-6,
        "Frames 0..200 before NoteOn must be silent, got peak {pre_note_peak}"
    );
    assert!(
        post_note_rms > 1e-2,
        "Frames 200..256 after NoteOn (following ParamChange at 100) must be audible, got rms {post_note_rms}"
    );
}

/// `F6.9`: Modulation-matrix LFO phase is derived from `rendered_frames / sample_rate`
/// rather than `engine_pass_count`, making the modulation frequency invariant across
/// 64-, 128-, and 256-frame host block sizes.
#[test]
fn test_f6_9_modulation_matrix_lfo_phase_is_block_size_invariant() {
    use audio_engine::modulation::matrix::{ModRoute, ModSourceId, ModTargetId};

    let build_runtime = || -> AudioRuntime {
        let script = "\
bpm: 120
mastering: raw
automix: off
lead = PolySynth(waveform: #saw, cutoff: 1200hz)
#loop 4bars {
    lead [C4 E4 G4 C5]
}
";
        let graph = compile(script).graph.expect("graph");
        let mut rt = AudioRuntime::new(48_000.0);
        rt.load_graph(graph, false);
        rt.play();
        let target = ModTargetId {
            node_id: 1,
            param_index: 0,
        };
        rt.context.state.modulation_matrix.set_route(ModRoute {
            source: ModSourceId::Lfo(0),
            target,
            amount: 0.40,
            is_bipolar: true,
            is_active: true,
        });
        rt.bind_modulation_target(0, "lead", "cutoff", 400.0, 4000.0);
        rt
    };

    let mut rt_64 = build_runtime();
    let mut rt_128 = build_runtime();
    let mut rt_256 = build_runtime();

    let total_256_steps = 100usize;
    for step in 0..total_256_steps {
        // At the start of each 256-sample boundary, the first pass of rt_64, rt_128, and rt_256
        // all start at the exact same `rendered_frames = step * 256`.
        let (l64_0, r64_0) = rt_64.process_block(64);
        let mod_at_boundary_64 = rt_64
            .capture_telemetry_frame(&l64_0, &r64_0)
            .active_modulations[0]
            .current_value;
        for _ in 0..3 {
            let (_s64_l, _s64_r) = rt_64.process_block(64);
        }

        let (l128_0, r128_0) = rt_128.process_block(128);
        let mod_at_boundary_128 = rt_128
            .capture_telemetry_frame(&l128_0, &r128_0)
            .active_modulations[0]
            .current_value;
        let (_s128_l, _s128_r) = rt_128.process_block(128);

        let (l256, r256) = rt_256.process_block(256);
        let mod_at_boundary_256 = rt_256
            .capture_telemetry_frame(&l256, &r256)
            .active_modulations[0]
            .current_value;

        assert!(
            (mod_at_boundary_64 - mod_at_boundary_256).abs() < 1e-6
                && (mod_at_boundary_128 - mod_at_boundary_256).abs() < 1e-6,
            "Step {step} (frame {}): LFO modulation value diverged across block sizes: 64={mod_at_boundary_64}, 128={mod_at_boundary_128}, 256={mod_at_boundary_256}",
            step * 256
        );
    }
}

/// `F6.10`: `AudioRuntime::inject_midi_event_at_frame` schedules a `NoteOff` at the exact
/// sub-block sample offset (`504 = 3 * 128 + 120`) rather than truncating the note at the start
/// of the 4th 128-frame block (`sample 384`).
#[test]
fn test_f6_10_inject_midi_event_at_frame_sample_accurate_note_off() {
    let render_with_note_off = |note_off_timing: Option<u32>| -> Vec<f32> {
        let script = "\
bpm: 120
mastering: raw
automix: off
lead = PolySynth(waveform: #saw, cutoff: 8000hz, attack: 1ms, decay: 10ms, sustain: 1.0, release: 1ms)
lead > out
";
        let graph = compile(script).graph.expect("graph");
        let mut rt = AudioRuntime::new(48_000.0);
        rt.load_graph(graph, false);
        let lead_id = *rt.name_to_node_id.get("lead").expect("lead node id");
        rt.context
            .command_sender()
            .send(AudioCommand::SetMasterOutput(Some(lead_id)))
            .expect("set master output to lead");
        rt.play();

        rt.inject_midi_event(
            "lead",
            MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.9,
            },
        );
        let rx = rt.context.command_sender().receiver();
        rt.context.state.process_incoming_commands(&rx);

        let mut samples = Vec::with_capacity(640);
        // Render 3 blocks of 128 frames (384 frames)
        for _ in 0..3 {
            let (l, _) = rt.process_block(128);
            samples.extend_from_slice(&l);
        }

        // In block 3 (frames 384..512), optionally inject NoteOff at `timing`
        if let Some(timing) = note_off_timing {
            rt.inject_midi_event_at_frame(
                "lead",
                MidiEvent::NoteOff {
                    channel: 0,
                    note: 60,
                    velocity: 0.0,
                },
                timing,
            );
            let rx = rt.context.command_sender().receiver();
            rt.context.state.process_incoming_commands(&rx);
        }

        // Render blocks 3 and 4 (frames 384..640)
        for _ in 0..2 {
            let (l, _) = rt.process_block(128);
            samples.extend_from_slice(&l);
        }
        samples
    };

    let sustained_ref = render_with_note_off(None);
    let timed_504 = render_with_note_off(Some(120));

    // Before sample 504 (384 + 120), `timed_504` must match the sustaining reference bit-for-bit
    let max_diff_before_504 = timed_504[..504]
        .iter()
        .zip(sustained_ref[..504].iter())
        .fold(0.0_f32, |acc, (&a, &b)| acc.max((a - b).abs()));
    assert!(
        max_diff_before_504 < 1e-6,
        "Samples 0..504 before timed NoteOff must match sustained reference, max_diff={max_diff_before_504}"
    );

    // Measure the first sample index where release envelope diverges from the sustaining reference
    let release_onset_sample = timed_504
        .iter()
        .zip(sustained_ref.iter())
        .position(|(&a, &b)| (a - b).abs() > 1e-4)
        .expect("NoteOff at sample 504 must trigger release decay");
    assert!(
        (504..=505).contains(&release_onset_sample),
        "Release onset sample index must be 504±1, got {release_onset_sample}"
    );

    let rms_post_release = (timed_504[580..640]
        .iter()
        .map(|&x| f64::from(x) * f64::from(x))
        .sum::<f64>()
        / 60.0)
        .sqrt();
    assert!(
        rms_post_release < 0.01,
        "Note must decay to silence after 1ms release starting at sample 504, got rms={rms_post_release}"
    );
}
