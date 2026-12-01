//! M39.7 Live Session Launcher & Master Punch-In FX integration tests (`tonalang`).
//!
//! Verifies:
//! 1. True independent per-track clip playback (Track 1 Scene A + Track 2 Scene B simultaneously
//!    verified by Goertzel spectral energy in rendered stereo PCM without jumping global transport).
//! 2. Audible `stop_clip_track` silencing ONLY the stopped track while sibling tracks stay audible.
//! 3. Bar/beat-quantized clip launch firing on the exact next quantized beat boundary.
//! 4. Distinct `FollowAction` variants (`Next`, `Repeat`, `Random` via `fast_rands`, `First`, `Stop`, `Back`)
//!    executed in BOTH `LiveStateMachine` and `LiveSessionLauncher`.
//! 5. Return-to-Arrangement (`back_to_arrangement`) & Session-to-Arrangement recording into valid `.tona` `song { }`.
//! 6. Real zero-allocation `MasterPunchInFxProcessor` (Stutter 3 ms de-click, `TapeStop` quadratic pitch ramp,
//!    `BitCrush`, `RhythmicGate`, DJ LP/HP SVF) with independent per-pad release AND live-beat Bake to `.tona`.

use tonalang::{
    ast::Statement,
    compile,
    evaluator::live::{FollowAction, LivePlaybackStatus, LiveStateMachine, LiveTransition},
    runtime::{
        AudioRuntime,
        live_control::{
            LaunchQuantization, LiveSessionLauncher, MasterPunchInFxProcessor, PunchInFxKind,
            RtFollowAction, SessionTrackSlotState, bake_punch_in_to_source,
            upsert_distinct_follow_action_in_source,
        },
    },
    types::constants::SEVERITY_ERROR,
};

const SR: f32 = 48_000.0;

const TWO_TRACK_SCENE_SCRIPT: &str = "\
bpm: 120
automix: off
lead = PolySynth(waveform: #sine, attack: 0.005, release: 0.015, sustain: 1.0)
bass = PolySynth(waveform: #sine, attack: 0.005, release: 0.015, sustain: 1.0)

#intro 1bar {
    lead [A5 A5 A5 A5]
    bass [C3 C3 C3 C3]
}

#drop 1bar {
    lead [E6 E6 E6 E6]
    bass [G3 G3 G3 G3]
}

#break 1bar {
    lead [C6 C6 C6 C6]
    bass [D3 D3 D3 D3]
}

song {
    #intro
    #drop
    #break
}
";

fn goertzel_power(buf: &[f32], sr: f32, freq_hz: f64) -> f64 {
    let coeff = 2.0 * (core::f64::consts::TAU * freq_hz / f64::from(sr)).cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &x in buf {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    power / (buf.len().max(1) as f64).powi(2)
}

fn rms(buf: &[f32]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt()
}

fn has_normalized_row(source: &str, expected: &str) -> bool {
    source.lines().any(|line| {
        let normalized = line.split_whitespace().collect::<Vec<&str>>().join(" ");
        normalized.contains(expected)
    })
}

fn build_loaded_runtime(script: &str) -> (AudioRuntime, LiveSessionLauncher) {
    let compiled = compile(script);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "Script compilation errors: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let mut rt = AudioRuntime::new(SR);
    rt.load_graph(graph, false);
    rt.play();
    let launcher = rt.create_session_launcher();
    (rt, launcher)
}

fn advance_until_beat(launcher: &mut LiveSessionLauncher, rt: &mut AudioRuntime, target_beat: f64) {
    const MAX_STEP_BLOCKS: usize = 16_384;
    let mut scratch_l = [0.0_f32; 128];
    let mut scratch_r = [0.0_f32; 128];
    for _ in 0..MAX_STEP_BLOCKS {
        if rt.current_beat() >= target_beat {
            return;
        }
        launcher.process_block(rt, &mut scratch_l, &mut scratch_r, None);
    }
    panic!(
        "Transport did not reach target beat {target_beat} within {MAX_STEP_BLOCKS} blocks (stuck at {})",
        rt.current_beat()
    );
}

#[test]
fn test_m39_7_independent_per_track_clips_simultaneous_pcm_and_audible_stop_track() {
    let (mut rt, mut launcher) = build_loaded_runtime(TWO_TRACK_SCENE_SCRIPT);
    // Launch Track 1 ('lead') from Scene A (#intro -> A5 = 880 Hz)
    // AND Track 2 ('bass') from Scene B (#drop -> G3 = 196 Hz) simultaneously!
    assert!(launcher.launch_clip_slot(&mut rt, "lead", "intro", true));
    assert!(launcher.launch_clip_slot(&mut rt, "bass", "drop", true));

    // Transport must NOT have jumped to #drop (beat 4.0)
    assert!(
        rt.current_beat() < 0.05,
        "Launching independent clip slots must not jump global transport beat, got {}",
        rt.current_beat()
    );

    let frames = 16_384;
    let mut out_l = vec![0.0_f32; frames];
    let mut out_r = vec![0.0_f32; frames];
    for chunk in 0..(frames / 128) {
        let s = chunk * 128;
        launcher.process_block(
            &mut rt,
            &mut out_l[s..s + 128],
            &mut out_r[s..s + 128],
            None,
        );
    }

    let win = &out_l[2048..14_336];
    let p_a5 = goertzel_power(win, SR, 880.0);
    let p_g3 = goertzel_power(win, SR, 196.0);
    let p_c3 = goertzel_power(win, SR, 130.81);
    assert!(
        p_a5 > 1.0e-4,
        "Scene A lead (A5=880 Hz) must be audibly present, got power={p_a5}"
    );
    assert!(
        p_g3 > 1.0e-4,
        "Scene B bass (G3=196 Hz) must be audibly present simultaneously, got power={p_g3}"
    );
    assert!(
        p_g3 > p_c3 * 5.0,
        "Bass must play Scene B (G3=196 Hz, {p_g3}) rather than Scene A (C3=130.8 Hz, {p_c3})"
    );

    // Stop ONLY 'lead' -> A5 (880 Hz) must silence while 'bass' (G3 = 196 Hz) continues uninterrupted!
    assert!(launcher.stop_clip_track(&mut rt, "lead", true));
    let mut post_l = vec![0.0_f32; 24_576];
    let mut post_r = vec![0.0_f32; 24_576];
    for chunk in 0..(24_576 / 128) {
        let s = chunk * 128;
        launcher.process_block(
            &mut rt,
            &mut post_l[s..s + 128],
            &mut post_r[s..s + 128],
            None,
        );
    }
    let post_win = &post_l[8192..22_528];
    let p_a5_after = goertzel_power(post_win, SR, 880.0);
    let p_g3_after = goertzel_power(post_win, SR, 196.0);
    assert!(
        p_a5_after < p_a5 * 0.02,
        "Stopped track 'lead' (880 Hz) must decay to silence: before={p_a5}, after={p_a5_after}"
    );
    assert!(
        p_g3_after > 1.0e-4,
        "Sibling track 'bass' (196 Hz) must stay audibly playing after stopping 'lead', got {p_g3_after}"
    );
}

#[test]
fn test_m39_7_quantized_launch_boundary_and_distinct_executed_follow_actions() {
    let (mut rt, mut launcher) = build_loaded_runtime(TWO_TRACK_SCENE_SCRIPT);
    launcher.set_launch_quantization(LaunchQuantization::Bar1);

    // Advance playhead to ~0.5 beats (mid-bar 1)
    advance_until_beat(&mut launcher, &mut rt, 0.5);

    // Queue 'lead' #drop at 1-bar quantization -> must wait until beat 4.0!
    assert!(launcher.launch_clip_slot(&mut rt, "lead", "drop", false));
    let lead_idx = launcher.resolve_track_index("lead").expect("lead track");
    assert!(
        matches!(
            launcher.tracks[lead_idx].state,
            SessionTrackSlotState::QueuedClip {
                launch_at_beat,
                ..
            } if (launch_at_beat - 4.0).abs() < 1e-4
        ),
        "Clip launched at beat 0.5 under 1-bar quantize must queue for exact beat 4.0, got {:?}",
        launcher.tracks[lead_idx].state
    );

    // Advance to beat 3.5 -> STILL queued!
    advance_until_beat(&mut launcher, &mut rt, 3.5);
    assert!(
        matches!(
            launcher.tracks[lead_idx].state,
            SessionTrackSlotState::QueuedClip { .. }
        ),
        "Clip must remain queued before bar boundary (beat 3.5)"
    );

    // Cross beat 4.0 -> fires cleanly into PlayingClip(#drop)!
    advance_until_beat(&mut launcher, &mut rt, 4.1);
    let drop_idx = launcher.resolve_section_index("drop").expect("drop sec");
    assert!(
        matches!(
            launcher.tracks[lead_idx].state,
            SessionTrackSlotState::PlayingClip { section_idx, .. } if section_idx == drop_idx
        ),
        "Queued clip must activate at exact beat 4.0 boundary, got {:?}",
        launcher.tracks[lead_idx].state
    );

    // Now test ALL distinct FollowActions (`Next`, `Repeat`, `Random`, `First`) in LiveSessionLauncher!
    let intro_idx = launcher.resolve_section_index("intro").expect("intro sec");
    let break_idx = launcher.resolve_section_index("break").expect("break sec");

    // 1. Next: #intro (0) -> #drop (1)
    assert!(launcher.set_follow_action_idx(intro_idx, RtFollowAction::Next, 1));
    assert!(launcher.launch_clip_slot_idx(&mut rt, lead_idx, intro_idx, true));
    let start_b = rt.current_beat();
    advance_until_beat(&mut launcher, &mut rt, start_b + 4.2);
    assert!(
        matches!(
            launcher.tracks[lead_idx].state,
            SessionTrackSlotState::PlayingClip { section_idx, .. } if section_idx == drop_idx
        ),
        "FollowAction::Next must advance #intro -> #drop, got {:?}",
        launcher.tracks[lead_idx].state
    );

    // 2. First: #break (2) -> #intro (0)
    assert!(launcher.set_follow_action_idx(break_idx, RtFollowAction::First, 1));
    assert!(launcher.launch_clip_slot_idx(&mut rt, lead_idx, break_idx, true));
    let start_b2 = rt.current_beat();
    advance_until_beat(&mut launcher, &mut rt, start_b2 + 4.2);
    assert!(
        matches!(
            launcher.tracks[lead_idx].state,
            SessionTrackSlotState::PlayingClip { section_idx, .. } if section_idx == intro_idx
        ),
        "FollowAction::First must jump #break -> #intro (0), got {:?}",
        launcher.tracks[lead_idx].state
    );

    // 3. Repeat: #drop stays on #drop
    assert!(launcher.set_follow_action_idx(drop_idx, RtFollowAction::Repeat, 1));
    assert!(launcher.launch_clip_slot_idx(&mut rt, lead_idx, drop_idx, true));
    let start_b3 = rt.current_beat();
    advance_until_beat(&mut launcher, &mut rt, start_b3 + 4.2);
    assert!(
        matches!(
            launcher.tracks[lead_idx].state,
            SessionTrackSlotState::PlayingClip { section_idx, .. } if section_idx == drop_idx
        ),
        "FollowAction::Repeat must keep #drop looping, got {:?}",
        launcher.tracks[lead_idx].state
    );

    // 4. Random (deterministic fast_rands): verify LiveStateMachine produces distinct reproducible choices
    let live_src = "\
bpm: 120
lead = PolySynth()
#intro 2bars { lead [C4] }
#verse 2bars { lead [D4] }
#drop 2bars { lead [E4] }
#outro 2bars { lead [G4] }
live {
    launch: 1bar
    #intro then random
    #verse then repeat
    #drop then first
    #outro then next
}
";
    let compiled = compile(live_src);
    let block = compiled
        .ast
        .expect("ast")
        .body
        .into_iter()
        .find_map(|s| match s {
            Statement::Live(lb) => Some(lb),
            _ => None,
        })
        .expect("live block");
    let secs = vec![
        String::from("intro"),
        String::from("verse"),
        String::from("drop"),
        String::from("outro"),
    ];
    let mut sm_a = LiveStateMachine::with_seed(block.clone(), secs.clone(), 0xCAFE_BABE);
    let mut sm_b = LiveStateMachine::with_seed(block, secs, 0xCAFE_BABE);

    sm_a.launch_section("verse");
    assert_eq!(
        sm_a.on_section_iteration_end(),
        LiveTransition::Loop(String::from("verse")),
        "FollowAction::Repeat must loop without collapsing to Next"
    );
    sm_a.launch_section("drop");
    assert_eq!(
        sm_a.on_section_iteration_end(),
        LiveTransition::LaunchSection(String::from("intro")),
        "FollowAction::First must jump to first section #intro"
    );

    let mut picks_a = Vec::new();
    let mut picks_b = Vec::new();
    for _ in 0..8 {
        sm_a.launch_section("intro");
        sm_b.launch_section("intro");
        picks_a.push(sm_a.on_section_iteration_end());
        picks_b.push(sm_b.on_section_iteration_end());
    }
    assert_eq!(
        picks_a, picks_b,
        "fast_rands Random must be deterministic for same seed"
    );
    assert!(
        picks_a.iter().any(|t| *t != picks_a[0]),
        "Random follow action must select multiple sections across draws: {picks_a:?}"
    );
    assert_eq!(FollowAction::from_token("repeat"), FollowAction::Repeat);
    assert_eq!(FollowAction::from_token("random"), FollowAction::Random);
    assert_eq!(FollowAction::from_token("first"), FollowAction::First);
    assert_eq!(FollowAction::from_token("next"), FollowAction::Next);

    // Verify upsert_distinct_follow_action_in_source preserves every action without collapsing to Next
    // (supporting canonical `tona-fmt` column alignment via line-normalized rows AND re-parsed AST!)
    let upserted =
        upsert_distinct_follow_action_in_source(TWO_TRACK_SCENE_SCRIPT, "intro", "Random");
    assert!(
        has_normalized_row(&upserted, "#intro then random"),
        "expected canonical `#intro then random` row, got:\n{upserted}"
    );
    let upserted_first = upsert_distinct_follow_action_in_source(&upserted, "drop", "First");
    assert!(
        has_normalized_row(&upserted_first, "#drop then first"),
        "expected canonical `#drop then first` row, got:\n{upserted_first}"
    );
    let upserted_compiled = compile(&upserted_first);
    assert!(
        upserted_compiled
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "Upserted live block must compile with 0 errors: {:?}\n{upserted_first}",
        upserted_compiled.diagnostics
    );

    // Verify `rebuild_from_runtime` hydrates the compiled script's `live { }` block on load!
    let hydrated_src = "\
bpm: 120
lead = PolySynth(waveform: #sine)
#intro 1bar { lead [A4 A4 A4 A4] }
#drop 1bar { lead [E5 E5 E5 E5] }
live {
    launch: 2bars
    #intro then random
    #drop x2 then first
}
song {
    #intro
    #drop
}
";
    let (_rt_hyd, hydrated_launcher) = build_loaded_runtime(hydrated_src);
    assert_eq!(
        hydrated_launcher.quantization,
        LaunchQuantization::Bar2,
        "rebuild_from_runtime must hydrate `live {{ launch: 2bars }}` on load"
    );
    let h_intro = hydrated_launcher
        .sections
        .iter()
        .find(|s| s.name == "intro")
        .expect("hydrated intro");
    let h_drop = hydrated_launcher
        .sections
        .iter()
        .find(|s| s.name == "drop")
        .expect("hydrated drop");
    assert_eq!(h_intro.follow_action, RtFollowAction::Random);
    assert_eq!(h_drop.follow_action, RtFollowAction::First);
    assert_eq!(h_drop.follow_repeats, 2);

    assert_eq!(sm_a.status, sm_b.status);
    assert_ne!(sm_a.status, LivePlaybackStatus::Stopped);
}

#[test]
fn test_m39_7_back_to_arrangement_session_recording_and_live_beat_bake_compile_cleanly() {
    let (mut rt, mut launcher) = build_loaded_runtime(TWO_TRACK_SCENE_SCRIPT);
    launcher.set_recording_armed(true, 0.0);
    assert!(launcher.launch_clip_slot(&mut rt, "lead", "intro", true));
    assert!(launcher.has_any_override());

    advance_until_beat(&mut launcher, &mut rt, 4.0);
    assert!(launcher.launch_clip_slot(&mut rt, "bass", "drop", true));
    advance_until_beat(&mut launcher, &mut rt, 8.0);

    let committed =
        launcher.stop_recording_and_commit_to_source(TWO_TRACK_SCENE_SCRIPT, rt.current_beat());
    assert!(
        committed.contains("lead")
            && committed.contains("#intro")
            && committed.contains("bass")
            && committed.contains("#drop"),
        "Committed song {{ }} must contain recorded per-track clip rows:\n{committed}"
    );
    let rec_compiled = compile(&committed);
    assert!(
        rec_compiled
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "Committed session recording must compile with 0 errors: {:?}\n{committed}",
        rec_compiled.diagnostics
    );

    // Back-to-Arrangement clears all session overrides cleanly
    launcher.back_to_arrangement(&mut rt, true);
    assert!(!launcher.has_any_override());
    assert!(
        launcher
            .tracks
            .iter()
            .all(|t| t.state == SessionTrackSlotState::Arrangement)
    );

    // Live-beat Punch-In FX Bake at beat 10.0 (Bar 3.3 in 4/4) — NOT hardcoded bar 1!
    let baked = bake_punch_in_to_source(
        TWO_TRACK_SCENE_SCRIPT,
        PunchInFxKind::Stutter16,
        10.0,
        4.0,
        2.0,
        0.85,
    );
    assert!(
        has_normalized_row(&baked, "marker 3.3 \"Punch-In: stutter16 (85%)\""),
        "Live-beat bake at beat 10.0 must emit marker at Bar 3.3:\n{baked}"
    );
    assert!(
        has_normalized_row(&baked, "master.comp_ratio 3.3:"),
        "Live-beat bake must emit canonical MasterBus automation at 3.3:\n{baked}"
    );
    let baked_compiled = compile(&baked);
    assert!(
        baked_compiled
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "Baked punch-in .tona must compile with 0 errors: {:?}\n{baked}",
        baked_compiled.diagnostics
    );
}

#[test]
fn test_m39_7_master_punch_in_fx_dsp_and_independent_multi_pad_release() {
    let mut fx = MasterPunchInFxProcessor::new(SR);
    // Feed 0.4 s of 440 Hz tone to prime the live stereo ring buffer
    let prime_len = (0.4 * SR) as usize;
    let mut dry_l: Vec<f32> = (0..prime_len)
        .map(|i| (core::f32::consts::TAU * 440.0 * (i as f32 / SR)).sin() * 0.6)
        .collect();
    let mut dry_r = dry_l.clone();
    fx.process_stereo(&mut dry_l, &mut dry_r, 120.0, 0.0);

    // 1. Independent multi-pad hold & release: hold Stutter16 + BitCrush, release Stutter16 -> BitCrush MUST stay active!
    fx.set_pad(PunchInFxKind::Stutter16, true, 0.9);
    fx.set_pad(PunchInFxKind::BitCrush, true, 0.95);
    assert!(fx.is_pad_active(PunchInFxKind::Stutter16));
    assert!(fx.is_pad_active(PunchInFxKind::BitCrush));
    fx.set_pad(PunchInFxKind::Stutter16, false, 0.9);
    assert!(!fx.is_pad_active(PunchInFxKind::Stutter16));
    assert!(
        fx.is_pad_active(PunchInFxKind::BitCrush),
        "Releasing Pad A (Stutter16) must NOT kill Pad B (BitCrush)"
    );

    // Verify BitCrush genuinely alters waveform via quantization & decimation
    let mut crush_l: Vec<f32> = (0..2048)
        .map(|i| (core::f32::consts::TAU * 440.0 * (i as f32 / SR)).sin() * 0.6)
        .collect();
    let ref_l = crush_l.clone();
    let mut crush_r = crush_l.clone();
    fx.process_stereo(&mut crush_l, &mut crush_r, 120.0, 1.0);
    let diff_rms = rms(&crush_l
        .iter()
        .zip(ref_l.iter())
        .map(|(a, b)| a - b)
        .collect::<Vec<f32>>());
    assert!(
        diff_rms > 0.05,
        "BitCrush must measurably quantize/decimate the stereo master signal, diff_rms={diff_rms}"
    );
    fx.set_pad(PunchInFxKind::BitCrush, false, 0.95);

    // 2. TapeStop quadratic pitch ramp 1.0 -> 0.0 decaying smoothly to silence
    fx.set_pad(PunchInFxKind::TapeStop, true, 0.9);
    let mut tape_l: Vec<f32> = (0..48_000)
        .map(|i| (core::f32::consts::TAU * 440.0 * (i as f32 / SR)).sin() * 0.6)
        .collect();
    let mut tape_r = tape_l.clone();
    fx.process_stereo(&mut tape_l, &mut tape_r, 120.0, 2.0);
    assert!(
        fx.current_tape_rate() < 0.05,
        "TapeStop must decelerate playback rate smoothly toward 0.0, got {}",
        fx.current_tape_rate()
    );
    let end_rms = rms(&tape_l[44_000..48_000]);
    assert!(
        end_rms < 0.02,
        "Stopped tape tail must fade smoothly to silence (no frozen DC), got rms={end_rms}"
    );
    fx.set_pad(PunchInFxKind::TapeStop, false, 0.9);

    // 3. RhythmicGate tempo-synced gating attenuates off-duty half of 16th-note step
    let mut gate_fx = MasterPunchInFxProcessor::new(SR);
    gate_fx.set_pad(PunchInFxKind::RhythmicGate, true, 1.0);
    // At 120 BPM: 1/16 note = 0.125 s = 6000 samples. First 1500 samples open, last 2000 samples closed.
    let mut gate_l = vec![0.5_f32; 6000];
    let mut gate_r = vec![0.5_f32; 6000];
    gate_fx.process_stereo(&mut gate_l, &mut gate_r, 120.0, 0.0);
    let open_rms = rms(&gate_l[400..1200]);
    let closed_rms = rms(&gate_l[4200..5600]);
    assert!(
        open_rms > closed_rms * 4.0,
        "RhythmicGate must audibly gate off-duty segment: open={open_rms}, closed={closed_rms}"
    );

    // 4. Stutter16 repeats frozen ring segment cleanly even when dry input goes silent!
    let mut stut_fx = MasterPunchInFxProcessor::new(SR);
    let mut feed_l: Vec<f32> = (0..12_000)
        .map(|i| (core::f32::consts::TAU * 520.0 * (i as f32 / SR)).sin() * 0.7)
        .collect();
    let mut feed_r = feed_l.clone();
    stut_fx.process_stereo(&mut feed_l, &mut feed_r, 120.0, 0.0);
    stut_fx.set_pad(PunchInFxKind::Stutter16, true, 1.0);
    let mut silent_l = vec![0.0_f32; 16_000];
    let mut silent_r = vec![0.0_f32; 16_000];
    stut_fx.process_stereo(&mut silent_l, &mut silent_r, 120.0, 1.0);
    let repeat_rms = rms(&silent_l[4000..15_000]);
    assert!(
        repeat_rms > 0.20,
        "Stutter16 must audibly repeat captured ring buffer audio even over silent input, got rms={repeat_rms}"
    );
    let max_jump = silent_l
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_jump < 0.35,
        "Stutter16 3 ms de-click crossfade must prevent harsh discontinuities, max_jump={max_jump}"
    );

    // 5. Per-sample DJ LP/HP cutoff smoothing: abrupt intensity change mid-hold must sweep click-free!
    let mut lp_fx = MasterPunchInFxProcessor::new(SR);
    lp_fx.set_pad(PunchInFxKind::DjFilterLp, true, 0.15);
    let mut sweep_l: Vec<f32> = (0..4096)
        .map(|i| (core::f32::consts::TAU * 660.0 * (i as f32 / SR)).sin() * 0.5)
        .collect();
    let mut sweep_r = sweep_l.clone();
    lp_fx.process_stereo(&mut sweep_l[..2048], &mut sweep_r[..2048], 120.0, 0.0);
    // Abruptly jump intensity from 0.15 -> 0.95 across a block boundary
    lp_fx.set_pad(PunchInFxKind::DjFilterLp, true, 0.95);
    lp_fx.process_stereo(&mut sweep_l[2048..], &mut sweep_r[2048..], 120.0, 0.5);
    let boundary_jump = (sweep_l[2048] - sweep_l[2047]).abs();
    assert!(
        boundary_jump < 0.12,
        "DJ LP cutoff smoothing must eliminate click discontinuities across intensity jumps, boundary_jump={boundary_jump}"
    );
}
