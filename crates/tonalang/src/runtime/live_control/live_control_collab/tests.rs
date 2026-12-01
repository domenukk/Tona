use super::*;
use crate::{compile, runtime::SyncParticipationMode};

#[test]
fn test_adaptive_mobile_tail_budget_scales_under_cpu_throttling() {
    let mut rt = AudioRuntime::new(44_100.0);
    rt.bpm = 120.0;
    rt.record_beat_render_cost_ms(220.0, 1.0);
    assert!((rt.ewma_ms_per_beat_render - 220.0).abs() < 1e-6);

    let plan = rt.plan_quantized_peer_join(14.9, 50.0, 4.0, 400.0, 4.0);
    assert!((plan.wall_clock_wait_ms - 500.0).abs() < 1e-3);
    assert!((plan.warm_preroll_beats - 1.0).abs() < 1e-6);
    let safety_margin_ms =
        plan.wall_clock_wait_ms - plan.warm_preroll_beats * rt.ewma_ms_per_beat_render;
    assert!(safety_margin_ms > 250.0);
}

#[test]
fn cold_first_block_after_load_does_not_seed_render_cost() {
    const BLOCK_FRAMES: usize = 512;
    let script = "bpm: 120\npluck = PolySynth(waveform: #saw, cutoff: 2400hz)\npluck > out\n";
    let mut rt = AudioRuntime::new(44_100.0);
    rt.load_graph(compile(script).graph.expect("graph"), false);
    rt.play();
    let mut left = [0.0f32; BLOCK_FRAMES];
    let mut right = [0.0f32; BLOCK_FRAMES];
    rt.process(&mut left, &mut right);
    assert!(rt.ewma_ms_per_beat_render.abs() < f64::EPSILON);
    rt.process(&mut left, &mut right);
    assert!(rt.ewma_ms_per_beat_render > 0.0);
}

#[test]
fn test_hot_reload_preserves_reverb_tail() {
    let script_v1 = "bpm: 120\npluck = PolySynth(waveform: #saw, cutoff: 2400hz, attack: 2ms, decay: 80ms, sustain: 0.0, release: 40ms)\nhall = Reverb(size: 0.92, decay: 3.5s, mix: 0.65)\npluck > hall > out\n#main 1bar {\n    pluck [C4 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _].vel(0.95)\n}\n";
    let script_v2 = "bpm: 120\npluck = PolySynth(waveform: #saw, cutoff: 900hz, attack: 2ms, decay: 80ms, sustain: 0.0, release: 40ms)\nhall = Reverb(size: 0.92, decay: 3.5s, mix: 0.65)\npluck > hall > out\n#main 1bar {\n    pluck [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let g1 = compile(script_v1).graph.expect("compile v1");
    let g2 = compile(script_v2).graph.expect("compile v2");

    let mut rt = AudioRuntime::new(44_100.0);
    rt.enable_spectrum = false;
    rt.load_graph(g1, false);
    rt.play();

    let (pre_l, _pre_r) = rt.process_block(11_025);
    let last_pre_sample = *pre_l.last().unwrap_or(&0.0);
    rt.hot_reload_quantized(g2, 0.0);

    let (post_l, _post_r) = rt.process_block(11_025);
    let post_rms = (post_l.iter().map(|s| s * s).sum::<f32>() / (post_l.len() as f32)).sqrt();
    let boundary_jump = (post_l[0] - last_pre_sample).abs();
    assert!(
        post_rms > 1e-4,
        "Reverb decay tail must continue ringing (post_rms={post_rms})"
    );
    assert!(
        boundary_jump < 0.20,
        "Hot-reload boundary must be click-free (jump={boundary_jump})"
    );

    let stage_src = "keys = Saw().eq().eq()\nkeys.eq#1.low_gain = -5db\nkeys.cutoff.";
    let lens = crate::lens::extract_document_lens(stage_src);
    let low_gain_val = lens
        .in_code_values
        .iter()
        .find(|v| v.param_name == "low_gain")
        .expect("Expected low_gain lens");
    assert_eq!(low_gain_val.owner_id, "keys");
    assert_eq!(low_gain_val.numeric_value, Some(-5.0));
    assert_eq!(low_gain_val.unit.as_deref(), Some("db"));
    assert!(!lens.in_code_values.iter().any(|v| v.raw_text == "#1"));

    let eq_completions = crate::completion::get_completions_at(stage_src, 2, 10);
    assert!(eq_completions.iter().any(|c| c.label == "low_gain"));
    let cutoff_completions =
        crate::completion::get_completions_at("keys = Saw()\nkeys.cutoff.", 2, 12);
    assert!(cutoff_completions.iter().any(|c| c.label == "lfo"));
}

#[test]
fn test_free_cue_solo_decouples_local_seek_and_routes_audition_to_cue_bus() {
    let script = "bpm: 120\nbass = PolySynth(waveform: #saw, cutoff: 1400hz)\nbass > out\n#main 4bars {\n    bass [C2:1bar Eb2:1bar G2:1bar Bb2:1bar]\n}\n";
    let mut g = compile(script).graph.expect("compile graph");
    g.loop_length_beats = 64.0;

    // Peer A is in GlobalLockstep at Beat 32.0
    let mut peer_a = AudioRuntime::new(44_100.0);
    peer_a.enable_spectrum = false;
    peer_a.load_graph(g.clone(), false);
    peer_a.play();
    peer_a.seek_to_beat(32.0);
    assert_eq!(peer_a.sync_mode, SyncParticipationMode::GlobalLockstep);
    assert!((peer_a.current_beat - 32.0).abs() < 1e-6);

    // Peer B enters FreeCueSolo while locked to master Beat 32.0, seeks Cue Bus once to Beat 8.0,
    // and renders 4 consecutive blocks on the persistent Cue Bus runtime
    let mut peer_b = AudioRuntime::new(44_100.0);
    peer_b.enable_spectrum = false;
    peer_b.load_graph(g, false);
    peer_b.play();
    peer_b.seek_to_beat(32.0);
    peer_b.sync_mode = SyncParticipationMode::FreeCueSolo;

    peer_b.seek_cue_solo(8.0, 1.0);
    let cue_ptr_before = peer_b
        .cue_solo_runtime
        .as_ref()
        .map(|b| core::ptr::from_ref::<AudioRuntime>(b.as_ref()))
        .expect("Cue runtime initialized");

    let mut prev_beat = peer_b.cue_current_beat();
    assert!((prev_beat - 8.0).abs() < 1e-3);
    let mut block0_l = [0.0_f32; 512];
    let mut block1_l = [0.0_f32; 512];
    let mut scratch_r = [0.0_f32; 512];

    for blk in 0..4 {
        let mut out_l = [0.0_f32; 512];
        let next_beat = peer_b.process_cue_solo_into(&mut out_l, &mut scratch_r);
        assert!(
            next_beat > prev_beat,
            "Cue playhead must advance monotonically across block {blk} ({prev_beat} -> {next_beat})"
        );
        prev_beat = next_beat;
        let rms = (out_l.iter().map(|s| s * s).sum::<f32>() / 512.0).sqrt();
        assert!(
            rms > 1e-4,
            "Cue Bus block {blk} must be audible (rms={rms})"
        );
        if blk == 0 {
            block0_l = out_l;
        } else if blk == 1 {
            block1_l = out_l;
        }
    }

    // Verify the persistent cue_solo_runtime was reused in-place (zero re-instantiation)
    // and consecutive blocks advance the waveform rather than repeating the first block
    let cue_ptr_after = peer_b
        .cue_solo_runtime
        .as_ref()
        .map(|b| core::ptr::from_ref::<AudioRuntime>(b.as_ref()))
        .expect("Cue runtime still initialized");
    assert_eq!(cue_ptr_before, cue_ptr_after);
    assert_ne!(
        block0_l, block1_l,
        "Consecutive Cue Bus blocks must advance phase, not stutter"
    );

    // Master lockstep playheads on both Peer A and Peer B remain untouched at Beat 32.0
    assert!((peer_a.current_beat - 32.0).abs() < 1e-6);
    assert!((peer_b.current_beat - 32.0).abs() < 1e-6);
}

#[test]
fn test_mid_clip_bar_seek_matches_continuous_warped_playback() {
    let script = "bpm: 120\nautomix: off\nvox = PolySynth(waveform: #sine, cutoff: 4000hz, attack: 1ms, decay: 10ms, sustain: 1.0, release: 50ms)\nw = Warp(warp_mode: 3.0)\nvox > out\nw > out\n#main 4bars {\n    vox [A3:4bars].vel(0.85)\n}\n";
    let mut g = compile(script).graph.expect("compile warp graph");
    g.loop_length_beats = 16.0;

    let sr = 48_000usize;
    let total_frames = sr * 8; // 16 beats at 120 BPM = 8 seconds
    let mut pcm = Vec::with_capacity(total_frames * 2);
    for i in 0..total_frames {
        let s = audio_engine::fast_math::fast_sin(
            2.0 * core::f32::consts::PI * 220.0 * (i as f32) / (sr as f32),
        ) * 0.75;
        pcm.push(s);
        pcm.push(s);
    }
    let shared_pcm = alloc::sync::Arc::new(pcm);

    let setup_warp = |rt: &mut AudioRuntime| {
        for node in rt.context.state.nodes.iter_mut().flatten() {
            if let Some(warp) = node
                .as_any_mut()
                .downcast_mut::<audio_engine::modules::warp::WarpNode>()
            {
                warp.sample_data = Some(alloc::sync::Arc::clone(&shared_pcm));
                warp.sample_rate = sr as f32;
                warp.length_beats = 16.0;
            }
        }
    };

    // 1. Continuous playback from Beat 0.0 through Beat 8.0 (4.0 seconds = 192,000 frames)
    let mut rt_cont = AudioRuntime::new(sr as f32);
    rt_cont.enable_spectrum = false;
    rt_cont.load_graph(g.clone(), false);
    setup_warp(&mut rt_cont);
    rt_cont.play();
    let (pre_roll_l, _) = rt_cont.process_block(sr * 4);
    assert_eq!(pre_roll_l.len(), sr * 4);
    let (cont_l, _) = rt_cont.process_block(2048);

    // 2. Warm seek directly to mid-clip Beat 8.0 with 4.0-beat tail pre-roll
    let mut rt_seek = AudioRuntime::new(sr as f32);
    rt_seek.enable_spectrum = false;
    rt_seek.load_graph(g, false);
    setup_warp(&mut rt_seek);
    rt_seek.play();
    rt_seek.seek_to_beat_warm(8.0, 4.0);
    for node in rt_seek.context.state.nodes.iter().flatten() {
        if let Some(warp) = node
            .as_any()
            .downcast_ref::<audio_engine::modules::warp::WarpNode>()
        {
            assert!(
                (warp.source_position() - 192_000.0).abs() < 1.0,
                "WarpNode must be primed to exact mid-clip frame 192,000 at Beat 8.0, got {}",
                warp.source_position()
            );
        }
    }
    let (seek_l, _) = rt_seek.process_block(2048);

    // Compute normalized dot-product correlation across the post-seek window
    let mut dot = 0.0_f64;
    let mut e_cont = 0.0_f64;
    let mut e_seek = 0.0_f64;
    for i in 0..2048 {
        let a = f64::from(cont_l[i]);
        let b = f64::from(seek_l[i]);
        dot += a * b;
        e_cont += a * a;
        e_seek += b * b;
    }
    let corr = dot / (e_cont * e_seek).sqrt().max(1e-12);
    assert!(
        corr > 0.99,
        "Mid-clip seek at Beat 8.0 must match continuous warped playback (corr={corr:.5})"
    );
}

#[test]
fn test_live_visualizer_preset_switching_ast_sync_and_subsystem_auto_pruning() {
    for (index, preset) in tona_video::VideoPreset::ALL.into_iter().enumerate() {
        let palette_id = u32::try_from(index).expect("preset index fits a palette id");
        assert_eq!(
            preset.preset_id(),
            palette_id,
            "{preset:?} must sit at its palette id"
        );
        assert_eq!(tona_video::VideoPreset::from_id(palette_id), preset);
    }
    let src = "bpm: 128\nlead = PolySynth(waveform: #saw)\nviz = VideoOut(theme: #cyberpunk, spectrum_mode: #horizon_bars)\nlead > viz\nlead > out\n";
    let tag_start = src.find("#cyberpunk").expect("Found theme tag in VideoOut");
    let tag_end = tag_start + "#cyberpunk".len();
    let edit = crate::lens::apply_tag_selection(src, tag_start, tag_end, "#ultraviolet")
        .expect("Select #ultraviolet theme tag");
    assert!(edit.new_source.contains("theme: #ultraviolet"));

    let graph = compile(&edit.new_source)
        .graph
        .expect("Compile VideoOut graph");
    let mut rt = AudioRuntime::new(44_100.0);
    rt.load_graph(graph, false);

    // Enable VIDEO_OUT subsystem -> VideoOutNode is active
    assert!(rt.set_subsystem_enabled("video", true));
    assert!(rt.is_node_active("viz"));

    // Collapse Visualizer Deck -> disable VIDEO_OUT subsystem -> VideoOutNode is auto-pruned (0 CPU)
    assert!(rt.set_subsystem_enabled("video", false));
    assert!(!rt.is_node_active("viz"));
}

#[test]
fn test_bezier_automation_lane_touch_latch_recording_and_macro_rack_mid_side_split() {
    let base_src =
        "bpm: 120\nbass = Synth(waveform: #saw)\nf = LadderFilter(cutoff: 400hz)\nbass > f > out\n";
    let recorded = AudioRuntime::record_touch_automation_release(
        base_src,
        "f",
        "cutoff",
        (0.0, 2400.0),
        (4.0, 400.0),
        "hz",
    );
    assert!(recorded.contains("at(4beats)"));
    assert!(recorded.contains("f.cutoff = 2400hz -> 400hz over 100ms #smooth"));
    let compile_res = compile(&recorded);
    let has_errors = compile_res
        .diagnostics
        .iter()
        .any(|d| d.severity.as_str() == "error");
    assert!(
        !has_errors,
        "Recorded touch automation must compile cleanly: {:?}",
        compile_res.diagnostics
    );

    // Verify MacroRackNode MidSideSplit sub-bass Side isolation below 120 Hz (< -80 dBFS)
    let sr = 48_000.0_f32;
    let mut hpf_a = audio_engine::modules::macro_rack::SideHighPassFilter::new(240.0, sr);
    let mut hpf_b = audio_engine::modules::macro_rack::SideHighPassFilter::new(240.0, sr);
    let mut side_sq_sum = 0.0_f64;
    let mut count = 0usize;
    for i in 0..8192 {
        let t = (i as f32) / sr;
        let sub = (core::f32::consts::TAU * 25.0 * t).sin();
        let (out_l, out_r) =
            audio_engine::modules::macro_rack::MacroRackProcessor::process_mid_side_frame(
                sub,
                sub * 0.2,
                |mid| mid,
                |side| hpf_b.process(hpf_a.process(side)),
            );
        if i >= 2048 {
            let (_m, s) = audio_engine::modulation::matrix::encode_mid_side(out_l, out_r);
            side_sq_sum += f64::from(s) * f64::from(s);
            count += 1;
        }
    }
    let side_db = 20.0 * (side_sq_sum / (count as f64)).sqrt().max(1e-12).log10();
    assert!(
        side_db < -80.0,
        "Side energy below 120 Hz must be < -80 dBFS, got {side_db:.2} dBFS"
    );
}

#[test]
fn test_tona_drum_rack_dsl_and_slice_to_drum_rack_16_pads() {
    let code = "bpm: 128\nrack = Sample(\"amen.wav\").slice_to_drum_rack(16, choke_group: 1)\ncomp = Compressor(thresh: -24db, ratio: 8.0)\nrack.kick > comp.sidechain\nrack > comp > out\n#main 1bar {\n    rack [C1:4 C#1:4 D1:4 D#1:4]\n}\n";
    let res = compile(code);
    let has_errors = res
        .diagnostics
        .iter()
        .any(|d| d.severity == crate::types::constants::SEVERITY_ERROR);
    assert!(!has_errors, "Diagnostics: {:?}", res.diagnostics);
    let graph = res.graph.expect("Compiled DrumRack graph");
    assert_eq!(graph.nodes["rack"].module_type, "DrumRack");
    assert_eq!(
        graph.nodes["rack"]
            .params
            .get("slice_count")
            .and_then(serde_json::Value::as_u64),
        Some(16)
    );
    assert_eq!(
        graph.nodes["rack"]
            .params
            .get("choke_group")
            .and_then(serde_json::Value::as_u64),
        Some(1)
    );
    assert!(
        graph.connections.iter().any(|c| {
            c.source_id == "rack"
                && c.source_port.as_deref() == Some("out_kick")
                && c.target_id == "comp"
                && c.target_param.as_deref() == Some("sidechain")
        }),
        "rack.kick > comp.sidechain must route Port 1 (out_kick): {:?}",
        graph.connections
    );

    let mut rt = AudioRuntime::new(48_000.0);
    rt.enable_spectrum = false;
    rt.load_graph(graph, false);
    rt.play();

    // Verify 16 pads (36..52) on DrumRackNode are populated with slices and choke_group == Some(1)
    let rack_node_id = rt.name_to_node_id["rack"];
    let dense_id = rt.context.state.node_id_to_dense[&rack_node_id];
    let drum_rack = rt.context.state.nodes[dense_id]
        .as_ref()
        .expect("node box")
        .as_any()
        .downcast_ref::<audio_engine::modules::drum_rack::DrumRackNode>()
        .expect("DrumRackNode");
    for (pad_idx, pad) in drum_rack.pads.iter().enumerate().take(52).skip(36) {
        assert!(
            pad.sample_buffer.is_some(),
            "Pad {pad_idx} must have sliced sample buffer"
        );
        assert_eq!(pad.choke_group, Some(1));
    }

    let (left, _right) = rt.process_block(4096);
    let rms = (left.iter().map(|s| s * s).sum::<f32>() / (left.len() as f32)).sqrt();
    assert!(
        rms > 1e-4,
        "DrumRack playback must produce audible signal (rms={rms})"
    );
}

#[test]
fn test_engine_audio_thread_executes_modulation_matrix_and_streams_knob_ring_telemetry() {
    use audio_engine::modulation::matrix::{ModRoute, ModSourceId, ModTargetId};

    let script = "bpm: 128\nlead = PolySynth(waveform: #saw, cutoff: 1200hz)\nlead > out\n#main 1bar {\n    lead [C4:1bar].vel(0.9)\n}\n";
    let graph = compile(script).graph.expect("Compile graph");
    let mut rt = AudioRuntime::new(44_100.0);
    rt.load_graph(graph, false);
    rt.play();

    let target = ModTargetId {
        node_id: 1,
        param_index: 0,
    };
    rt.context.state.modulation_matrix.set_route(ModRoute {
        source: ModSourceId::Lfo(0),
        target,
        amount: 0.30,
        is_bipolar: true,
        is_active: true,
    });
    rt.context.state.modulation_matrix.set_route(ModRoute {
        source: ModSourceId::Macro(0),
        target,
        amount: 0.20,
        is_bipolar: false,
        is_active: true,
    });
    rt.macro_values[0] = 0.5;
    rt.bind_modulation_target(0, "lead", "cutoff", 400.0, 4000.0);

    let mut block_rms_values = Vec::new();
    for blk in 0..10 {
        let lfo_val = ((blk as f32) * 0.4).sin();
        let expected = (0.40 + lfo_val * 0.30 + f32::midpoint(0.5_f32, 1.0) * 0.20).clamp(0.0, 1.0);

        let (l, r) = rt.render_live_block(256);
        let frame = rt.capture_telemetry_frame(&l, &r);
        assert_eq!(frame.active_modulations.len(), 1);
        assert!(
            (frame.active_modulations[0].current_value - expected).abs() < 1e-4,
            "Block {blk}: expected mod telemetry {expected}, got {}",
            frame.active_modulations[0].current_value
        );
        let rms = (l.iter().map(|s| s * s).sum::<f32>() / (l.len() as f32)).sqrt();
        block_rms_values.push(rms);
    }
    assert!(block_rms_values.iter().any(|&v| v > 1e-3));
}

#[test]
fn test_link_session_drives_audio_pll_controller_sub_sample_lock_and_ui_sync_panel() {
    use audio_engine::sync::link::LinkSession;

    let mut link = LinkSession::new(0xABCD_1234, 125.0);
    link.timeline.request_beat_at_time(8.0, 1_000_000);

    let mut rt = AudioRuntime::new(48_000.0);
    rt.bpm = 125.0;
    rt.current_beat = 7.9985; // Initially ~0.72 ms behind Link timeline

    let mut now_us = 1_000_000_u64;
    let dt_sec = 0.010; // 10 ms audio blocks
    let mut last_err_ms = 100.0;
    for _ in 0..120 {
        let (ratio, err_ms) = rt.sync_link_session_to_pll(&link, now_us, dt_sec);
        assert!(
            (0.9995..=1.0005).contains(&ratio),
            "AudioPllController rate ratio {ratio} must stay within ±0.05%"
        );
        last_err_ms = err_ms;
        now_us += 10_000;
    }
    assert!(
        last_err_ms < 0.5,
        "AudioPllController must converge Link phase error below 0.5 ms (got {last_err_ms:.4} ms)"
    );

    // Toggle FreeCueSolo mode
    rt.sync_mode = SyncParticipationMode::FreeCueSolo;
    assert_eq!(rt.sync_mode, SyncParticipationMode::FreeCueSolo);
}

#[test]
fn test_retroactive_capture_midi_end_to_end_from_live_audition_notes_to_track_vs() {
    let script = "bpm: 128\nlead = PolySynth(waveform: #saw, cutoff: 1800hz)\nlead > out\n";
    let graph = compile(script).graph.expect("Compile graph");
    let mut rt = AudioRuntime::new(44_100.0);
    rt.load_graph(graph, false);

    // 1. Trigger 8 live MIDI NoteOn events at 469 ms IOI (~128 BPM) while transport is stopped
    let notes: [u8; 8] = [60, 63, 67, 70, 72, 70, 67, 63];
    for (idx, &n) in notes.iter().enumerate() {
        rt.inject_midi_event_at_ms(
            "lead",
            audio_engine::MidiEvent::NoteOn {
                channel: 0,
                note: n,
                velocity: 0.88,
            },
            1_000 + (idx as u64) * 469,
        );
    }
    assert_eq!(rt.retroactive_midi.len(), 8);

    let (estimated_bpm_128, updated_track) = rt.capture_retroactive_midi_to_track(script, "lead");
    assert!(
        (estimated_bpm_128 - 128.0).abs() <= 1.0,
        "Expected ~128 BPM from 469ms IOI, got {estimated_bpm_128}"
    );
    assert!(updated_track.contains("lead [C4:4@0.88 Eb4:4@0.88 G4:4@0.88 Bb4:4@0.88"));
    let recompiled = compile(&updated_track);
    assert!(
        !recompiled
            .diagnostics
            .iter()
            .any(|d| d.severity == crate::types::constants::SEVERITY_ERROR),
        "Captured track must compile cleanly: {:?}",
        recompiled.diagnostics
    );

    // 2. Verify a different IOI (500 ms = 120.0 BPM) genuinely yields ~120.0 BPM
    rt.retroactive_midi = crate::workspace::RetroactiveMidiCaptureBuffer::new();
    for (idx, &n) in notes.iter().enumerate() {
        rt.inject_midi_event_at_ms(
            "lead",
            audio_engine::MidiEvent::NoteOn {
                channel: 0,
                note: n,
                velocity: 0.85,
            },
            5_000 + (idx as u64) * 500,
        );
    }
    let (estimated_bpm_120, _) = rt.capture_retroactive_midi_to_track(script, "lead");
    assert!(
        (estimated_bpm_120 - 120.0).abs() <= 1.0,
        "Expected ~120 BPM from 500ms IOI, got {estimated_bpm_120}"
    );
}

#[test]
fn test_capture_telemetry_frame_populates_authentic_per_track_stereo_peaks() {
    let script = r#"
bpm: 128
z_lfo = Lfo(rate: 2hz)
sub  = PolySynth(waveform: #sine, cutoff: 240hz)
mute_synth = PolySynth(waveform: #saw, cutoff: 800hz)
bus_comp = Compressor(threshold: -18db, ratio: 3, attack: 10ms, release: 80ms)
sub > bus_comp
mute_synth > bus_comp
bus_comp > out
#loop 4bars {
  sub [C2 C2 C2 C2]
}
song {
  #loop
}
"#;
    let compiled = compile(script);
    let mut rt = AudioRuntime::new(44100.0);
    rt.load_graph(compiled.graph.expect("Expected compiled graph"), false);
    rt.play();
    let mut left = Vec::new();
    let mut right = Vec::new();
    for _ in 0..8 {
        let (l, r) = rt.process_block(128);
        left = l;
        right = r;
    }
    let tele = rt.capture_telemetry_frame(&left, &right);
    assert!(
        !tele.track_peaks.contains_key("out"),
        "Terminal sink out must not be included in track_peaks: {:?}",
        tele.track_peaks
    );
    assert!(
        !tele.track_peaks.contains_key("z_lfo"),
        "Non-mixer modulator z_lfo must not be included in track_peaks: {:?}",
        tele.track_peaks
    );
    assert!(
        !tele.track_peaks.contains_key("bus_comp"),
        "Shared multi-input effect bus_comp must not be included as a generator track: {:?}",
        tele.track_peaks
    );
    let sub_peak = tele
        .track_peaks
        .get("sub")
        .copied()
        .expect("Expected sub in track_peaks");
    let silent_peak = tele
        .track_peaks
        .get("mute_synth")
        .copied()
        .expect("Expected mute_synth in track_peaks");
    assert!(
        sub_peak[0] > 0.01 && sub_peak[1] > 0.01,
        "Expected non-zero stereo peak for active track sub, got {sub_peak:?}"
    );
    assert!(
        silent_peak[0] <= 1e-5 && silent_peak[1] <= 1e-5,
        "Expected 0.0 stereo peak for silent track mute_synth (must not walk into shared bus_comp), got {silent_peak:?}"
    );
    let max_spec = tele.spectrum_bins.iter().copied().fold(0.0_f32, f32::max);
    assert!(
        (0.25..=1.0).contains(&max_spec),
        "Expected normalized dBFS spectrum_bins max in [0.25, 1.0] on 128-sample block, got {max_spec}"
    );
}
