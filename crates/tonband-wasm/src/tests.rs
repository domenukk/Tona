use super::*;

#[test]
fn test_to_int_boundary_values() {
    assert_eq!(to_int(0.0, 32767.0, 32768.0), 0);
    assert_eq!(to_int(1.0, 32767.0, 32768.0), 32767);
    assert_eq!(to_int(-1.0, 32767.0, 32768.0), -32768);
    assert_eq!(to_int(1.5, 32767.0, 32768.0), 32767);
    assert_eq!(to_int(-1.5, 32767.0, 32768.0), -32768);
}

#[test]
fn test_encode_flac_stereo_mono_and_24bit() {
    let frames = 256;
    let mut left = vec![0.0f32; frames];
    let mut right = vec![0.0f32; frames];
    for i in 0..frames {
        let t = i as f32 / 48000.0;
        left[i] = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.8;
        right[i] = (2.0 * std::f32::consts::PI * 880.0 * t).sin() * 0.5;
    }
    let stereo_flac = encode_flac(&left, &right, 48000, 16);
    assert_eq!(&stereo_flac[..4], b"fLaC");

    let mono_flac = encode_flac(&left, &[], 48000, 16);
    assert_eq!(&mono_flac[..4], b"fLaC");

    let flac_24 = encode_flac(&left, &right, 96000, 24);
    assert_eq!(&flac_24[..4], b"fLaC");
}

#[test]
fn test_wasm_audio_runtime_hot_path_note_off_and_telemetry_buffer_reuse() {
    let mut rt = WasmAudioRuntime::new(48_000.0);
    let summary = rt
        .load_script(
            r#"bpm: 128
lead = PolySynth(waveform: #saw)
lead > out
"#,
        )
        .expect("compile script");
    assert!(summary.contains("\"ok\":true"));

    let sched = r#"{"bpm":132.0,"totalBeats":16.0,"drums":[],"synths":[],"samplers":[]}"#;
    assert!(rt.set_schedule(sched));
    assert!(
        rt.set_schedule(sched),
        "Identical schedule fast-path must succeed"
    );
    assert!((rt.bpm() - 132.0).abs() < 1e-6);

    assert!(rt.set_node_parameter("lead", "cutoff", 1800.0));
    rt.set_synth_params(12.0, 180.0, 0.75, 220.0, 0.25, 0.15);

    rt.set_playing(false);
    assert!(rt.play_note("C4", 0.02, "sawtooth", 0.9));
    let mut left = [0.0_f32; 128];
    let mut right = [0.0_f32; 128];
    let mut max_peak = 0.0_f32;
    for _ in 0..16 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), 128);
        for (&l, &r) in left.iter().zip(right.iter()) {
            max_peak = max_peak.max(l.abs()).max(r.abs());
        }
    }
    assert!(
        max_peak > 1e-4,
        "Paused audition must render audible synth signal"
    );
    assert!(
        rt.pending_note_offs.is_empty(),
        "Short 20ms note-off must expire within 16x128 frames at 48 kHz"
    );

    let tel1 = rt.capture_telemetry_json().expect("telemetry 1");
    let cap_after_first = rt.telemetry_json_buf.capacity();
    let tel2 = rt.capture_telemetry_json().expect("telemetry 2");
    assert_eq!(
        rt.telemetry_json_buf.capacity(),
        cap_after_first,
        "telemetry_json_buf must reuse its heap capacity across frames"
    );
    assert!(tel1.contains("\"current_beat\"") && tel2.contains("\"current_beat\""));

    // Verify pre-loop intro preservation (0.0..4.0 plays into loop) & end-of-loop [4.0, 8.0) wrap
    rt.set_playing(true);
    let pre_loop_beat = rt.current_beat();
    assert!((0.0..4.0).contains(&pre_loop_beat));
    rt.set_loop(4.0, 4.0);
    assert!(
        (rt.current_beat() - pre_loop_beat).abs() < 1e-6,
        "set_loop(4.0, 4.0) must preserve pre-loop play-in beat {pre_loop_beat}, got {}",
        rt.current_beat()
    );
    rt.seek_to_beat_warm(0.0, 0.0);
    assert!(
        rt.current_beat().abs() < 1e-6,
        "Seeking to 0.0 before loop start 4.0 must stay at 0.0 for intro play-in, got {}",
        rt.current_beat()
    );
    rt.runtime.current_beat = 8.5;
    assert_eq!(rt.render_planar_block(&mut left, &mut right), 128);
    assert!(
        (4.0..8.0).contains(&rt.current_beat()),
        "render_planar_block past loop end must wrap current_beat into [4.0, 8.0), got {}",
        rt.current_beat()
    );

    // Verify disabling a non-zero-start loop never teleports playhead to beat 2048
    rt.set_loop(16.0, 2048.0);
    assert!(!rt.loop_enabled());
    rt.seek_to_beat_warm(0.0, 0.0);
    assert!(
        rt.current_beat().abs() < 1e-6,
        "Stop/seek(0.0) with loop disabled at start=16 must land at 0.0 (never 2048), got {}",
        rt.current_beat()
    );
}

#[test]
fn test_wasm_loop_off_script_and_clear_solo_states_across_projects() {
    let mut rt = WasmAudioRuntime::new(48_000.0);
    let project_a = "\
bpm: 120
drums = Drum(#kick)
bass  = PolySynth(waveform: #saw, cutoff: 600hz)
#a 1bar {
  drums [x _ x _]
  bass  [C2 C2 C2 C2]
}
#b 1bar {
  drums [x x x x]
  bass  [G1 G1 G1 G1]
}
song {
  #a
  #b
  loop 1..2 off
}
";
    let summary = rt.load_script(project_a).expect("load project_a");
    assert!(summary.contains("\"loop_enabled\":false"));
    assert!(!rt.loop_enabled());

    // Advance past bar 2 (beat 4.0): because `loop 1..2 off` is disabled, playback must NOT wrap
    // back to 0.0 at beat 4.0 and must advance smoothly into #b (beats 4.0..5.0).
    rt.seek_to_beat_warm(3.9, 0.0);
    rt.set_playing(true);
    let mut left = [0.0_f32; 128];
    let mut right = [0.0_f32; 128];
    for _ in 0..80 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), 128);
    }
    assert!(
        rt.current_beat() > 4.2,
        "Disabled `loop 1..2 off` must advance past beat 4.0 into bar 2, got {}",
        rt.current_beat()
    );

    // Solo `drums` in Project A, then call `clear_solo_states()` before switching to Project B:
    // `bass` in Project B must be fully audible instead of silently muted by leaked solo state.
    assert!(rt.set_track_solo("drums", true));
    assert!(rt.lookup.tracks.iter().any(|t| t.is_soloed));
    rt.clear_solo_states();
    assert!(rt.lookup.tracks.iter().all(|t| !t.is_soloed));

    let project_b = "\
bpm: 120
drums = Drum(#kick)
bass  = PolySynth(waveform: #saw, cutoff: 900hz)
#main 1bar {
  drums [_ _ _ _]
  bass  [C3 C3 C3 C3]
}
song {
  #main
}
";
    let summary_b = rt.load_script(project_b).expect("load project_b");
    assert!(summary_b.contains("\"ok\":true"));
    rt.seek_to_beat_warm(0.0, 0.0);
    rt.set_playing(true);
    let mut bass_energy = 0.0_f64;
    for _ in 0..64 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), 128);
        for (&l, &r) in left.iter().zip(right.iter()) {
            bass_energy += f64::from(l * l + r * r);
        }
    }
    assert!(
        bass_energy > 1e-3,
        "After clear_solo_states(), Project B non-drums tracks must play audibly (energy={bass_energy})"
    );
}

#[test]
fn test_wasm_multi_round_loop_cross_track_and_sampler() {
    let mut rt = WasmAudioRuntime::new(48_000.0);
    let script = "\
bpm: 120
sub = PolySynth(waveform: #saw, cutoff: 1800hz)
lead = PolySynth(waveform: #square, cutoff: 2600hz)
brk = Sample(\"drum_break_120bpm.wav\").slice(16)
#drop 1bar {
  sub [C2 E2 G2 C3]
  lead [C4 _ G4 _]
  brk [0 1 2 3]
}
song {
  1..2 #drop
  loop 1..2
}
";
    let summary = rt.load_script(script).expect("load script");
    assert!(summary.contains("\"loop_start_beat\":0.0"));
    assert!(summary.contains("\"loop_length_beats\":4.0"));
    assert!(summary.contains("\"loop_enabled\":true"));
    rt.set_playing(true);

    // Render 4 full loop rounds (4 beats each = 2.0 sec = 96,000 frames per round)
    let mut left = [0.0_f32; 128];
    let mut right = [0.0_f32; 128];
    for round in 1..=4 {
        let mut round_energy = 0.0_f64;
        for _ in 0..750 {
            assert_eq!(rt.render_planar_block(&mut left, &mut right), 128);
            for (&l, &r) in left.iter().zip(right.iter()) {
                round_energy += f64::from(l * l + r * r);
            }
        }
        let rms = (round_energy / (750.0 * 128.0 * 2.0)).sqrt();
        assert!(
            rms > 1e-3,
            "Loop round {round} must produce audible non-zero RMS, got {rms}"
        );
    }
}

#[test]
fn regression_ui_clicks_mute_solo_and_synth_params_do_not_corrupt_other_tracks() {
    let mut rt = WasmAudioRuntime::new(48_000.0);
    let script = "\
bpm: 174
root: C3
scale: #minor

chorus = Chorus(rate: 0.8hz, depth: 0.82, mix: 0.72)
sub = PolySynth(waveform: #sine, cutoff: 140hz, res: 0.15, attack: 0.005, release: 0.08)
lead = PolySynth(waveform: #saw, cutoff: 1450hz, res: 0.45, drive: 0.35)
kick = Drum(#kick, punch: 0.85)
lead > chorus

#drop 2bars {
    kick [X _ _ _  X _ _ _]
    sub [C2@0.95 C2@0.95 Eb2@0.95 G2@0.95]
    lead [C4@0.90 Eb4@0.90 G4@0.90 Bb4@0.90]
}

mix {
    kick  0.0db
    sub   0.0db
    lead  -1.5db
}
";
    let summary1 = rt.load_script(script).expect("initial load_script");
    assert!((rt.bpm() - 174.0).abs() < 1e-6);

    // 1. Redundant load_script (e.g. from UI click / selection change) must be a fast no-op
    let summary2 = rt
        .load_script(script)
        .expect("redundant load_script should succeed");
    assert_eq!(summary1, summary2);
    assert!((rt.bpm() - 174.0).abs() < 1e-6);

    let read_live_param = |rt: &WasmAudioRuntime, node_name: &str, param: &str| -> Option<f32> {
        let node_id = *rt.runtime.name_to_node_id.get(node_name)?;
        let dense_id = *rt.runtime.context.state.node_id_to_dense.get(&node_id)?;
        rt.runtime
            .context
            .state
            .nodes
            .get(dense_id)?
            .as_ref()?
            .get_parameter(param)?
            .as_control()
    };

    // 2. set_synth_params must only update the lead synth / Reverb, never clobbering sub or chorus
    rt.set_synth_params(250.0, 400.0, 0.25, 800.0, 0.85, 0.10);
    assert!(
        (read_live_param(&rt, "lead", "attack").expect("lead attack") - 0.25).abs() < 1e-4,
        "lead attack must update to 0.25s"
    );
    assert!(
        (read_live_param(&rt, "sub", "attack").expect("sub attack") - 0.005).abs() < 1e-4,
        "sub attack must not be overwritten by set_synth_params"
    );
    assert!(
        (read_live_param(&rt, "chorus", "mix").expect("chorus mix") - 0.72).abs() < 1e-4,
        "chorus mix must not be overwritten by set_synth_params"
    );

    // 3. Muting kick via set_node_parameter must also mute kick_strip and preserve 174 BPM
    assert!(rt.set_node_parameter("kick", "muted", 1.0));
    assert_eq!(
        read_live_param(&rt, "kick_strip", "gain"),
        Some(0.0),
        "muting kick must set live kick_strip gain to 0.0"
    );
    assert!(rt.set_node_parameter("kick", "muted", 0.0));
    assert_eq!(
        read_live_param(&rt, "kick_strip", "gain"),
        Some(1.0),
        "unmuting kick must restore live kick_strip gain to 1.0"
    );
    assert!((rt.bpm() - 174.0).abs() < 1e-6);
}

#[test]
fn test_rust_slice_audition_peaks_csv_and_wav16_encoding() {
    let mut rt = WasmAudioRuntime::new(48_000.0);
    rt.set_playing(false);

    // Register a 4800-sample sine wave sample in the runtime's sample bank
    let pcm: Vec<f32> = (0..4800).map(|i| ((i as f32) * 0.05).sin() * 0.8).collect();
    rt.register_sample_pcm("samples/amen_break_168bpm.wav", &pcm, 48_000.0, 1);

    // Audition slice 2 of 8 even when no Sampler node is declared in the script
    assert!(rt.play_sample_slice(
        "amen_break_168bpm.wav",
        &[2.0, 8.0, 0.0, 1.0, 0.25, 0.0, 6500.0, 1.2, 0.9, 1.0],
        false,
        "lowpass",
    ));

    let mut left = [0.0_f32; 128];
    let mut right = [0.0_f32; 128];
    rt.render_planar_block(&mut left, &mut right);
    let max_amp = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        max_amp > 0.1,
        "Rust slice audition voice must render non-silent PCM from sample_bank, got {max_amp}"
    );

    let csv = crate::compute_peaks_csv_wasm(&pcm, &pcm, 16);
    assert_eq!(csv.split(',').count(), 16);

    let wav_bytes = crate::encode_pcm_to_wav16_wasm(&pcm[..64], &pcm[..64], 48_000);
    assert_eq!(&wav_bytes[0..4], b"RIFF");
    assert_eq!(&wav_bytes[8..12], b"WAVE");
    assert_eq!(wav_bytes.len(), 44 + 64 * 2 * 2);
}

#[test]
fn test_heavy_ui_stress_live_script_reloads_seeks_and_param_sweeps_never_glitch_or_stall() {
    let mut rt = WasmAudioRuntime::new(48_000.0);
    let base_script = "\
bpm: 128
root: C3
scale: #minor
kick = Drum(#kick, punch: 0.85)
sub = PolySynth(waveform: #sine, cutoff: 180hz, res: 0.20, attack: 0.005, release: 0.12)
lead = PolySynth(waveform: #saw, cutoff: 1600hz, res: 0.35, drive: 0.25)
space = Reverb(mix: 0.22, room: 0.65)
lead > space
#drop 2bars {
    kick [X _ X _  X _ X _]
    sub [C2@0.90 C2@0.90 Eb2@0.90 G2@0.90]
    lead [C4@0.85 Eb4@0.85 G4@0.85 Bb4@0.85]
}
";
    rt.load_script(base_script).expect("initial load_script");
    rt.set_playing(true);

    let mut left = [0.0_f32; 128];
    let mut right = [0.0_f32; 128];
    let mut prev_l = 0.0_f32;
    let mut prev_r = 0.0_f32;
    let mut has_prev = false;
    let mut max_jump = 0.0_f32;
    let mut active_blocks = 0usize;

    // Render 600 blocks (1.6 seconds at 48 kHz) while hammering the runtime with heavy UI operations:
    // - parameter sweeps every 3 blocks
    // - live script hot-reloads every 25 blocks
    // - live seeks every 80 blocks
    // - momentary punch-in FX toggles every 40 blocks
    for blk in 0..600 {
        if blk % 3 == 0 {
            let cutoff = 400.0 + ((blk as f32) * 19.0) % 3200.0;
            rt.set_node_parameter("lead", "cutoff", cutoff);
            rt.set_node_parameter("sub", "pan", ((blk as f32) * 0.07).sin() * 0.4);
        }
        if blk > 0 && blk % 25 == 0 {
            let cutoff_hz = 900 + (blk * 13) % 2400;
            let mutated = base_script.replace("cutoff: 1600hz", &format!("cutoff: {cutoff_hz}hz"));
            rt.load_script(&mutated).expect("hot reload script");
        }
        if blk > 0 && blk % 40 == 0 {
            let active = (blk / 40) % 2 == 1;
            rt.trigger_punch_in_fx("dj_filter_lp", active, 0.65)
                .expect("punch-in fx");
        }
        if blk > 0 && blk % 80 == 0 {
            let target_beat = ((blk / 80) as f64 * 1.5) % 8.0;
            rt.seek_to_beat_warm(target_beat, 4.0);
        }

        assert_eq!(rt.render_planar_block(&mut left, &mut right), 128);
        let mut blk_peak = 0.0_f32;
        for i in 0..128 {
            let l = left[i];
            let r = right[i];
            assert!(
                l.is_finite() && r.is_finite(),
                "Non-finite sample at block {blk}"
            );
            blk_peak = blk_peak.max(l.abs()).max(r.abs());
            if has_prev {
                let jump = (l - prev_l).abs().max((r - prev_r).abs());
                if jump > max_jump {
                    max_jump = jump;
                }
            }
            prev_l = l;
            prev_r = r;
            has_prev = true;
        }
        if blk_peak > 1e-4 {
            active_blocks += 1;
        }
    }

    assert!(
        active_blocks > 550,
        "Expected continuous non-silent audio across >550/600 blocks under heavy UI stress, got {active_blocks}"
    );
    assert!(
        max_jump < 0.85,
        "Expected click-free sample transitions (<0.85) across live hot-reloads and seeks, got {max_jump}"
    );
}

#[test]
fn test_wasm_live_edit_takes_over_at_next_bar_and_persists_across_loop_wraps() {
    let mut rt = WasmAudioRuntime::new(48_000.0);
    // v1 has a kick ONLY on Beat 0.0 of Bar 1 (Beats 1..4 are silent rests) and Bar 2 is silent.
    let script_v1 = "\
bpm: 120
kick = Drum(#kick, punch: 0.90, decay: 100ms)
#groove 2bars {
    kick [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
song {
    1..3 #groove
    loop 1..3
}
";
    rt.load_script(script_v1).expect("load v1");
    rt.set_playing(true);

    let mut left = [0.0_f32; 128];
    let mut right = [0.0_f32; 128];

    // Advance 1.5 beats into Bar 1 (1.5 beats @ 120 BPM = 0.75s = 36,000 frames = 281.25 blocks of 128)
    for _ in 0..280 {
        rt.render_planar_block(&mut left, &mut right);
    }
    assert!(
        (1.4..1.6).contains(&rt.current_beat()),
        "Expected playhead around beat 1.5, got {}",
        rt.current_beat()
    );

    // While playing at Beat ~1.5 (middle of Bar 1), user edits Drums & Timeline so:
    // - Beat 2.0 (inside current Bar 1) has a kick hit
    // - Beat 4.0 (downbeat of Bar 2, the NEXT bar!) has a kick hit
    let script_v2 = "\
bpm: 120
kick = Drum(#kick, punch: 0.90, decay: 100ms)
#groove 2bars {
    kick [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _  X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
}
song {
    1..3 #groove
    loop 1..3
}
";
    rt.load_script(script_v2)
        .expect("live hot-reload v2 at beat 1.5");

    // 1. Because playback is active at beat ~1.5, the reload is quantized to the next bar (Beat 4.0)!
    assert!(
        (rt.pending_bar_swap_beat() - 4.0).abs() < 1e-6,
        "Expected pending_bar_swap_beat() == 4.0, got {}",
        rt.pending_bar_swap_beat()
    );

    // 2. Render across Beat 2.0..2.5 (still inside Bar 1): Beat 2.0 must NOT fire yet (current bar finishes v1!)
    let mut energy_beat_2_round_1 = 0.0_f64;
    let mut samples_beat_2_round_1 = 0usize;
    for _ in 0..4096 {
        if rt.current_beat() >= 3.95 {
            break;
        }
        let beat_before = rt.current_beat();
        rt.render_planar_block(&mut left, &mut right);
        if (2.0..2.35).contains(&beat_before) {
            for (&l, &r) in left.iter().zip(right.iter()) {
                energy_beat_2_round_1 += f64::from(l * l + r * r);
                samples_beat_2_round_1 += 2;
            }
        }
    }
    let rms_beat_2_round_1 =
        (energy_beat_2_round_1 / (samples_beat_2_round_1.max(1) as f64)).sqrt();
    assert!(
        rms_beat_2_round_1 < 0.01,
        "Current Bar 1 [1.5, 4.0) must finish v1 schedule without mid-bar takeover at beat 2.0 (rms={rms_beat_2_round_1})"
    );

    // 3. Cross Beat 4.0 (start of Bar 2): v2 takes over at Beat 4.0 and fires the new Bar 2 downbeat kick!
    let mut energy_beat_4_bar_2 = 0.0_f64;
    let mut samples_beat_4_bar_2 = 0usize;
    for _ in 0..4096 {
        if rt.current_beat() >= 5.0 {
            break;
        }
        let beat_before = rt.current_beat();
        rt.render_planar_block(&mut left, &mut right);
        if (4.0..4.35).contains(&beat_before) {
            for (&l, &r) in left.iter().zip(right.iter()) {
                energy_beat_4_bar_2 += f64::from(l * l + r * r);
                samples_beat_4_bar_2 += 2;
            }
        }
    }
    let rms_beat_4_bar_2 = (energy_beat_4_bar_2 / (samples_beat_4_bar_2.max(1) as f64)).sqrt();
    assert!(
        rt.pending_bar_swap_beat() < 0.0,
        "pending_bar_swap_beat must clear once Beat 4.0 is reached"
    );
    assert!(
        rms_beat_4_bar_2 > 0.08 && energy_beat_4_bar_2 > energy_beat_2_round_1 * 25.0,
        "Next bar (Beat 4.0) must immediately play the new v2 downbeat kick (rms={rms_beat_4_bar_2}, energy={energy_beat_4_bar_2})"
    );

    // 4. Advance past loop wrap (Beat 8.0 -> 0.0) into Round 2 Beat 2.0..2.5:
    // Now Beat 2.0 MUST fire because the full v2 schedule replaced Bar 1 after the bar swap!
    let mut prev_beat = rt.current_beat();
    let mut wrapped = false;
    while !wrapped {
        rt.render_planar_block(&mut left, &mut right);
        if rt.current_beat() < prev_beat {
            wrapped = true;
        }
        prev_beat = rt.current_beat();
    }
    let mut energy_beat_2_round_2 = 0.0_f64;
    let mut samples_beat_2_round_2 = 0usize;
    for _ in 0..4096 {
        if rt.current_beat() >= 3.0 {
            break;
        }
        let beat_before = rt.current_beat();
        rt.render_planar_block(&mut left, &mut right);
        if (2.0..2.35).contains(&beat_before) {
            for (&l, &r) in left.iter().zip(right.iter()) {
                energy_beat_2_round_2 += f64::from(l * l + r * r);
                samples_beat_2_round_2 += 2;
            }
        }
    }
    let rms_beat_2_round_2 =
        (energy_beat_2_round_2 / (samples_beat_2_round_2.max(1) as f64)).sqrt();
    assert!(
        rms_beat_2_round_2 > 0.08 && energy_beat_2_round_2 > energy_beat_2_round_1 * 25.0,
        "On subsequent loop round, Beat 2.0 from v2 must fire cleanly (rms={rms_beat_2_round_2}, energy={energy_beat_2_round_2})"
    );
}

#[test]
fn test_wasm_track_solo_metronome_and_live_macro_scrub() {
    let mut rt = WasmAudioRuntime::new(48_000.0);
    let script = "\
bpm: 120
macro filter_open = 0.2 {
    acid.cutoff: 200hz..6000hz
}
kick = Drum(#kick)
acid = Saw(cutoff: 400hz)
#loop 1bar {
    kick [x _ _ _]
    acid [C3 C3 C3 C3]
}
";
    rt.load_script_quantized(script, 0.0)
        .expect("script with macro should load");

    // 1. Verify metronome click renders audible PCM even on an otherwise silent script
    let mut silent_rt = WasmAudioRuntime::new(48_000.0);
    silent_rt
        .load_script_quantized(
            r#"bpm: 120
pad = Saw()
#s 1bar {
    pad [_ _ _ _]
}
"#,
            0.0,
        )
        .expect("silent script should load");
    let mut l = vec![0.0_f32; 2048];
    let mut r = vec![0.0_f32; 2048];
    silent_rt.render_planar_block(&mut l, &mut r);
    let peak_no_metro = l.iter().fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    assert!(
        peak_no_metro < 1e-4,
        "Expected silence when metronome is off"
    );

    let mut metro_rt = WasmAudioRuntime::new(48_000.0);
    metro_rt
        .load_script_quantized(
            r#"bpm: 120
pad = Saw()
#s 1bar {
    pad [_ _ _ _]
}
"#,
            0.0,
        )
        .expect("silent script should load");
    metro_rt.set_metronome(true, -3.0);
    assert!(metro_rt.is_metronome_enabled());
    metro_rt.render_planar_block(&mut l, &mut r);
    let peak_metro = l.iter().fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    assert!(
        peak_metro > 0.05,
        "Expected audible metronome downbeat click, got peak={peak_metro}"
    );

    // 2. Verify set_track_solo silences non-soloed tracks and restores them on un-solo
    let mut solo_rt = WasmAudioRuntime::new(48_000.0);
    solo_rt
        .load_script_quantized(
            r#"bpm: 120
arp = Saw()
#s 1bar {
    arp [_ C4:3]
}
bass = Saw()
"#,
            0.0,
        )
        .expect("load two-track script");
    assert!(solo_rt.set_track_solo("bass", true));
    let mut warmup = vec![0.0_f32; 24_000];
    let mut warmup_r = vec![0.0_f32; 24_000];
    solo_rt.render_planar_block(&mut warmup, &mut warmup_r);
    let mut sl = vec![0.0_f32; 4096];
    let mut sr = vec![0.0_f32; 4096];
    solo_rt.render_planar_block(&mut sl, &mut sr);
    let peak_when_other_soloed = sl.iter().fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    assert!(
        peak_when_other_soloed < 1e-4,
        "Non-soloed playing track 'arp' must be silenced when 'bass' is soloed, got {peak_when_other_soloed}"
    );
    assert!(solo_rt.set_track_solo("bass", false));
    solo_rt.seek_to_beat_warm(0.0, 0.0);
    solo_rt.render_planar_block(&mut warmup, &mut warmup_r);
    solo_rt.render_planar_block(&mut sl, &mut sr);
    let peak_unsoloed = sl.iter().fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    assert!(
        peak_unsoloed > 0.02,
        "Un-soloing 'bass' must restore 'arp' audibility, got {peak_unsoloed}"
    );

    // 3. Verify live macro scrubbing routes through AudioRuntime::update_parameter_live
    assert!(
        rt.set_node_parameter("filter_open", "filter_open", 0.95),
        "Live macro scrub must return true and update mapped target parameters"
    );
}

#[test]
fn test_m25_3_play_sample_slice_isolates_unrelated_sampler_and_never_falls_back_to_saw() {
    let mut rt = WasmAudioRuntime::new(48_000.0);
    let script = "\
bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 1800hz)
brk = Sample(\"drum_break_120bpm.wav\", cutoff: 4200hz, pitch: 0.0).slice(16)
#drop 1bar {
    lead [_ _ _ _]
    brk [_ _ _ _]
}
";
    rt.load_script_quantized(script, 0.0)
        .expect("load script with sampler and synth");
    rt.set_playing(false);

    // 1. Absent sample must return false and render silence (never falling back to `lead` saw synth!)
    assert!(
        !rt.play_sample_slice(
            "nonexistent_absent_sample.wav",
            &[0.0, 16.0, 0.0, 1.0, 0.25, 7.0, 1200.0, 2.0, 0.9, 1.0],
            false,
            "lowpass",
        ),
        "play_sample_slice must return false when sample is neither in Sampler node nor in sample_bank"
    );
    let mut left = [0.0_f32; 128];
    let mut right = [0.0_f32; 128];
    rt.render_planar_block(&mut left, &mut right);
    let absent_peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    assert!(
        absent_peak < 1e-6,
        "Absent sample must never trigger a fake sawtooth synth note, got peak={absent_peak}"
    );

    // 2. Custom uploaded sample in sample_bank must route through AuditionSliceVoice without mutating `brk`
    let custom_pcm: Vec<f32> = (0..4800)
        .map(|i| ((i as f32) * 0.09).sin() * 0.75)
        .collect();
    rt.register_sample_pcm("custom_upload_chop.wav", &custom_pcm, 48_000.0, 1);

    let brk_pitch_before = rt
        .runtime
        .current_graph
        .as_ref()
        .and_then(|g| g.nodes.get("brk"))
        .and_then(|n| n.params.get("pitch"))
        .cloned();

    assert!(
        rt.play_sample_slice(
            "custom_upload_chop.wav",
            &[1.0, 8.0, 0.1, 0.9, 0.25, 11.0, 900.0, 4.0, 0.9, 1.0],
            false,
            "lowpass",
        ),
        "Registered custom sample in sample_bank must play via audition voice"
    );

    let brk_pitch_after = rt
        .runtime
        .current_graph
        .as_ref()
        .and_then(|g| g.nodes.get("brk"))
        .and_then(|n| n.params.get("pitch"))
        .cloned();
    assert_eq!(
        brk_pitch_before, brk_pitch_after,
        "Auditioning custom_upload_chop.wav must never overwrite unrelated Sampler `brk` parameters"
    );

    rt.render_planar_block(&mut left, &mut right);
    let custom_peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |acc, &x| acc.max(x.abs()));
    assert!(
        custom_peak > 0.1,
        "Expected audible PCM from custom_upload_chop.wav audition voice, got {custom_peak}"
    );
}

#[test]
fn test_m25_3_seek_to_beat_warm_reuses_preallocated_crossfade_buffers_without_reallocation() {
    let mut rt = WasmAudioRuntime::new(48_000.0);
    rt.load_script(
        r#"bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 1800hz)
#main 4bars {
    lead [C4 E4 G4 B4]
}
"#,
    )
    .expect("load script");
    rt.set_playing(true);

    let ptr_l = rt.seek_xfade_l.as_ptr();
    let ptr_r = rt.seek_xfade_r.as_ptr();
    let cap_l = rt.seek_xfade_l.capacity();
    let cap_r = rt.seek_xfade_r.capacity();
    assert!(cap_l >= 16 && cap_r >= 16);

    let mut left = [0.0_f32; 128];
    let mut right = [0.0_f32; 128];
    for i in 0..64 {
        rt.render_planar_block(&mut left, &mut right);
        let target = f64::from((i * 3) % 16) + 0.25;
        rt.seek_to_beat_warm(target, 0.25);
        assert_eq!(rt.seek_xfade_l.as_ptr(), ptr_l);
        assert_eq!(rt.seek_xfade_r.as_ptr(), ptr_r);
        assert_eq!(rt.seek_xfade_l.capacity(), cap_l);
        assert_eq!(rt.seek_xfade_r.capacity(), cap_r);
    }
}

#[test]
fn test_flac_96khz_ceiling_and_offline_flac_bounds() {
    const MAX_FLAC_SR: u32 = crate::constants::MAX_FLAC_SAMPLE_RATE_HZ;
    assert_eq!(MAX_FLAC_SR, 96_000);

    let frames = 256usize;
    let left: Vec<f32> = (0..frames)
        .map(|i| ((i as f32) * 0.05).sin() * 0.6)
        .collect();
    let right: Vec<f32> = (0..frames)
        .map(|i| ((i as f32) * 0.07).cos() * 0.5)
        .collect();

    // 96 kHz succeeds across 8, 16, and 24 bits.
    for bits in VALID_FLAC_BIT_DEPTHS {
        let encoded =
            try_encode_flac(&left, &right, MAX_FLAC_SR, bits).expect("96 kHz FLAC must succeed");
        assert_eq!(&encoded[..4], b"fLaC");
    }

    // > 96 kHz and 0 Hz are cleanly rejected without panic.
    for bad_sr in [0_u32, MAX_FLAC_SR + 1, 176_400, 192_000, 655_350] {
        assert_eq!(
            try_encode_flac(&left, &right, bad_sr, 16),
            Err(TonbandWasmError::InvalidSampleRateHz(bad_sr))
        );
        assert_eq!(encode_flac(&left, &right, bad_sr, 16), [] as [u8; 0]);
    }

    // Offline Tona FLAC renders at 8 kHz and 96 kHz and rejects < 8 kHz, > 96 kHz, and NaN.
    let script = r#"bpm: 120
lead = PolySynth(waveform: #saw)
#a 1bar { lead [C4 E4 G4 C5] }
song { #a }
"#;
    let flac_96k = render_tona_script_offline_flac_wasm(script, 0.1, 96_000.0)
        .expect("offline FLAC at 96 kHz must succeed");
    assert_eq!(&flac_96k[..4], b"fLaC");
    let flac_8k = render_tona_script_offline_flac_wasm(script, 0.1, 8_000.0)
        .expect("offline FLAC at 8 kHz must succeed");
    assert_eq!(&flac_8k[..4], b"fLaC");

    for bad_offline_sr in [
        0.0_f32,
        4_000.0,
        96_001.0,
        192_000.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ] {
        assert!(
            render_tona_script_offline_flac_wasm(script, 0.1, bad_offline_sr).is_err(),
            "offline FLAC must reject sample_rate={bad_offline_sr}"
        );
    }
    for bad_dur in [0.0_f32, -1.0, f32::NAN, f32::INFINITY] {
        assert!(render_tona_script_offline_flac_wasm(script, bad_dur, 48_000.0).is_err());
        assert!(render_tona_script_offline_wav16_wasm(script, bad_dur, 48_000.0).is_err());
    }
}

#[test]
fn test_wasm_runtime_non_finite_float_guards_preserve_state_and_valid_json() {
    const INITIAL_BPM: f64 = 128.0;
    const MACRO_INITIAL: f32 = 0.35;

    #[derive(serde::Deserialize)]
    struct TelemetryHeaderProbe {
        bpm: f64,
        current_beat: f64,
    }

    let mut rt = WasmAudioRuntime::new(f32::NAN);
    assert!(rt.sample_rate.is_finite() && rt.sample_rate > 0.0);

    let script = "\
bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 1400hz, attack: 0.02)
kick = Drum(#kick)
space = Reverb(mix: 0.25)
lead > space
macro energy = 0.35 { lead.cutoff: 400hz..4000hz }
#explore 1bar {
    kick [X _ X _]
    lead [C4 E4 G4 B4]
}
#combat 1bar {
    kick [X X X X]
    lead [C5 B4 G4 E4]
}
song {
    #explore
    #combat
}
";
    rt.load_script_quantized(script, f64::NAN)
        .expect("initial load with NaN quantize_bars must sanitize to 0.0");

    // 1. `set_bpm` rejects NaN / +-Infinity and preserves valid JSON telemetry.
    for non_finite_bpm in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        rt.set_bpm(non_finite_bpm);
        assert!(
            (rt.bpm() - INITIAL_BPM).abs() < 1.0e-6,
            "set_bpm({non_finite_bpm}) corrupted bpm to {}",
            rt.bpm()
        );
    }
    let telem_json = rt
        .capture_telemetry_json()
        .expect("telemetry JSON must succeed");
    let parsed_telem: TelemetryHeaderProbe =
        serde_json::from_str(&telem_json).expect("telemetry must be valid RFC 8259 JSON");
    assert!((parsed_telem.bpm - INITIAL_BPM).abs() < 1.0e-6);
    assert!(parsed_telem.current_beat.is_finite());

    // 2. Audition & sample bank reject non-finite floats cleanly with `false`.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(!rt.play_note("C4", 0.25, "lead", bad));
        assert!(!rt.play_note("C4", bad, "lead", 0.8));
        assert!(!rt.play_drum("kick", bad));
        assert!(!rt.register_sample_pcm("bad.wav", &[0.1, -0.1, 0.2, -0.2], bad, 2));
        assert!(!rt.set_macro_value("energy", bad));
        assert!(!rt.set_node_parameter("lead", "cutoff", bad));
        assert!(!rt.play_sample_slice(
            "bad.wav",
            &[0.0, 4.0, 0.0, 1.0, bad, 0.0, 2000.0, 1.0, 0.8, 1.0],
            false,
            "lowpass",
        ));
    }
    assert!(!rt.register_sample_pcm("neg.wav", &[0.1, -0.1], -48_000.0, 2));
    assert!(!rt.register_sample_pcm("zero_ch.wav", &[0.1, -0.1], 48_000.0, 0));
    assert!(rt.register_sample_pcm("ok.wav", &[0.25, -0.25, 0.5, -0.5], 48_000.0, 2));
    assert!((rt.get_macro_value("energy").unwrap_or(0.0) - MACRO_INITIAL).abs() < 1.0e-5);

    // 3. `set_synth_params`, `set_metronome`, `set_calibration_test_tone`, `set_launch_quantize`,
    //    `morph_to_section`, `trigger_punch_in_fx`, `seek_to_beat_warm`, and `load_script_quantized`.
    rt.set_synth_params(
        f32::NAN,
        f32::INFINITY,
        f32::NAN,
        f32::NEG_INFINITY,
        f32::NAN,
        f32::NAN,
    );
    rt.set_metronome(true, f32::NAN);
    rt.set_calibration_test_tone(true, f32::NAN, f32::INFINITY);
    rt.set_calibration_test_tone(false, 440.0, -12.0);
    rt.set_launch_quantize(f64::NAN);
    rt.set_launch_quantize(f64::INFINITY);
    let morph_beats = rt
        .morph_to_section("combat", f64::NAN)
        .expect("morph_to_section with NaN morph_bars must sanitize cleanly");
    assert!(morph_beats.is_finite() && morph_beats > 0.0);
    rt.trigger_punch_in_fx("dj_filter_lp", true, f32::NAN)
        .expect("trigger_punch_in_fx with NaN intensity must sanitize");
    rt.clear_all_punch_in_pads();

    // Paused and running seeks with NaN / Infinity pre-roll and target.
    rt.set_playing(false);
    rt.seek_to_beat_warm(2.0, f64::NAN);
    assert!((rt.current_beat() - 2.0).abs() < 1.0e-6);
    rt.seek_to_beat_warm(f64::NAN, f64::INFINITY);
    assert!(rt.current_beat().abs() < 1.0e-6);

    rt.set_playing(true);
    let reload_script = script.replace("cutoff: 1400hz", "cutoff: 1800hz");
    rt.load_script_quantized(&reload_script, f64::INFINITY)
        .expect("hot-reload with +Inf quantize_bars must sanitize to 0.0");
    assert!(
        rt.pending_bar_swap_beat() < 0.0,
        "non-finite quantize_bars must apply immediately instead of scheduling at +Inf"
    );

    let out = rt.render_interleaved_block(256);
    assert_eq!(out.len(), 512);
    assert!(out.iter().all(|s| s.is_finite()));
}

#[test]
fn test_encode_pcm_to_wav16_and_flac_mismatched_stereo_consistency() {
    let left = [0.5_f32, -0.5, 0.25, -0.25];
    let short_right = [-0.5_f32, 0.5];

    // Non-empty shorter right channel encodes as 2-channel stereo with trailing 0.0 padding.
    let wav = encode_pcm_to_wav16_wasm(&left, &short_right, 48_000);
    assert_eq!(&wav[0..4], b"RIFF");
    let channels = u16::from_le_bytes([wav[22], wav[23]]);
    let data_bytes = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]);
    assert_eq!(channels, 2, "non-empty ch1 must produce stereo WAV16");
    assert_eq!(data_bytes, 4 * 2 * 2);
    // Samples: [L0, R0, L1, R1, L2, 0, L3, 0]
    let sample_at = |idx: usize| -> i16 {
        let base = 44 + idx * 2;
        i16::from_le_bytes([wav[base], wav[base + 1]])
    };
    assert!(sample_at(0) > 16_000 && sample_at(1) < -16_000);
    assert!(sample_at(2) < -16_000 && sample_at(3) > 16_000);
    assert!(sample_at(4) > 8_000 && sample_at(5) == 0);
    assert!(sample_at(6) < -8_000 && sample_at(7) == 0);

    // Longer right channel pads missing left samples with 0.0 as well.
    let wav_r_longer = encode_pcm_to_wav16_wasm(&short_right, &left, 48_000);
    let ch_r = u16::from_le_bytes([wav_r_longer[22], wav_r_longer[23]]);
    let bytes_r = u32::from_le_bytes([
        wav_r_longer[40],
        wav_r_longer[41],
        wav_r_longer[42],
        wav_r_longer[43],
    ]);
    assert_eq!(ch_r, 2);
    assert_eq!(bytes_r, 4 * 2 * 2);
    assert_eq!(i16::from_le_bytes([wav_r_longer[52], wav_r_longer[53]]), 0);
    assert!(i16::from_le_bytes([wav_r_longer[54], wav_r_longer[55]]) > 8_000);

    // Matching FLAC encoding produces 2 channels and 4 total frames for both cases.
    let flac_a = try_encode_flac(&left, &short_right, 48_000, 16).expect("stereo padded FLAC A");
    let flac_b = try_encode_flac(&short_right, &left, 48_000, 16).expect("stereo padded FLAC B");
    for flac in [&flac_a, &flac_b] {
        let hi = u32::from_be_bytes([flac[18], flac[19], flac[20], flac[21]]);
        let lo = u32::from_be_bytes([flac[22], flac[23], flac[24], flac[25]]);
        let packed = (u64::from(hi) << 32) | u64::from(lo);
        assert_eq!(((packed >> 41) & 0x07) + 1, 2, "FLAC must be stereo");
        assert_eq!(packed & 0x000F_FFFF_FFFF, 4, "FLAC must encode 4 frames");
    }

    // Empty `ch1` still produces mono WAV16; both empty returns empty `Vec`.
    let mono = encode_pcm_to_wav16_wasm(&left, &[], 48_000);
    assert_eq!(u16::from_le_bytes([mono[22], mono[23]]), 1);
    assert_eq!(encode_pcm_to_wav16_wasm(&[], &[], 48_000), [] as [u8; 0]);
}

#[test]
fn test_live_drum_machine_hz_and_ms_param_updates_in_place() {
    let mut rt = WasmAudioRuntime::new(48_000.0);
    let summary = rt
        .load_script(
            r#"bpm: 76
snare = Drum(#snare, pitch: 172hz, decay: 255ms, snap: 0.46)
snare > out
#main 1bar {
  snare [ _ x _ x ]
}
song { #main }
"#,
        )
        .expect("compile drum script");
    assert!(summary.contains("\"ok\":true"));
    assert!(
        rt.set_node_parameter("snare", "pitch", 240.0),
        "live snare.pitch Hz update must resolve directly to pad1_pitch"
    );
    assert!(
        rt.set_node_parameter("snare", "decay", 310.0),
        "live snare.decay ms update must resolve directly to pad1_decay"
    );
    assert!(
        rt.set_node_parameter("snare", "snap", 0.62),
        "live snare.snap update must resolve directly to pad1_snap"
    );
    let mut left = [0.0_f32; 128];
    let mut right = [0.0_f32; 128];
    rt.set_playing(true);
    assert_eq!(rt.render_planar_block(&mut left, &mut right), 128);
    assert!(
        left.iter().chain(right.iter()).all(|s| s.is_finite()),
        "rendered audio after live drum param edits must stay finite"
    );
}
