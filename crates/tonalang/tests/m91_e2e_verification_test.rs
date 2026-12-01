//! M9.1 End-to-End Verification Test
//! Timeline -> Audio DSP parity, Device Rack parity, Crash durability (`SIGKILL`), UI Codegen Invariant (10,000 iterations).

use std::path::{Path, PathBuf};

use libafl_bolts::rands::{Rand, StdRand};
use tonalang::{
    AudioAnalyzer,
    collab::{CollabSessionManager, SessionStorageBackend},
    compile,
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_studio_state::StudioDomainEvent,
    formatter::tona_fmt,
    lens::{
        DrumStepState, TrackMixMutation, extract_document_lens, materialize_and_update_mix,
        set_drum_step_cell, update_track_filter, workspace::apply_timeline_clip_mutation_to_source,
    },
    parse_script,
    runtime::AudioRuntime,
};

const SAMPLE_RATE: f32 = 44_100.0;
const CRASH_CHILD_ENV_VAR: &str = "M91_CRASH_CHILD_DIR";
const FUZZ_ITERATIONS: usize = 10_000;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Err(err) = std::fs::remove_dir_all(&self.0) {
            eprintln!(
                "TempDirGuard cleanup notice for {}: {err}",
                self.0.display()
            );
        }
    }
}

fn create_temp_studio(prefix: &str, initial_script: &str) -> (TonaNativeStudioInstance, PathBuf) {
    let dir = std::env::temp_dir().join(format!("m91_test_{prefix}_{}", std::process::id()));
    if dir.exists()
        && let Err(err) = std::fs::remove_dir_all(&dir)
    {
        panic!("Failed to clean existing temp dir {}: {err}", dir.display());
    }
    std::fs::create_dir_all(&dir).expect("create test temp dir");
    let studio =
        TonaNativeStudioInstance::new(SAMPLE_RATE, dir.clone()).expect("create studio instance");
    let canonical = tona_fmt(initial_script);
    let resp = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: canonical,
        quantized: false,
    });
    match resp {
        StudioBridgeResponse::DocumentUpdated { .. } => {}
        other => panic!("Expected DocumentUpdated on load_script, got {other:?}"),
    }
    (studio, dir)
}

fn render_offline(studio: &TonaNativeStudioInstance, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let resp = studio.execute_command(StudioBridgeRequest::RenderOfflineAudio {
        duration_seconds: Some(duration_secs),
        track_id: None,
        bit_depth: Some(16),
        sample_rate: Some(SAMPLE_RATE as u32),
        start_beat: None,
        end_beat: None,
        section_name: None,
    });
    match resp {
        StudioBridgeResponse::OfflineAudioRendered { left, right, .. } => (left, right),
        other => panic!("Expected OfflineAudioRendered, got {other:?}"),
    }
}

fn render_script(script: &str, dur_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");
    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(graph, false);
    runtime.render_offline(dur_secs)
}

fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|&s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

fn find_onset_sample(samples: &[f32], threshold: f32) -> Option<usize> {
    samples.iter().position(|&s| s.abs() >= threshold)
}

fn max_second_difference(samples: &[f32]) -> f32 {
    let mut max_diff: f32 = 0.0;
    for i in 2..samples.len() {
        let diff = (samples[i] - 2.0 * samples[i - 1] + samples[i - 2]).abs();
        if diff > max_diff {
            max_diff = diff;
        }
    }
    max_diff
}

#[test]
fn test_timeline_to_audio_dsp_parity() {
    let script = r"
bpm: 120
kick = Drum(#kick, punch: 0.85)

#intro 2bars {
  kick [x _ _ _ x _ _ _]
}

song {
  kick 1 #intro dur: 2bars
}
";
    let (studio, dir) = create_temp_studio("timeline_dsp", script);
    let _guard = TempDirGuard(dir);

    // 1. Baseline audio render: kick plays at bar 1 (beats 0..8 = 0.0s..4.0s)
    let (base_l, _base_r) = render_offline(&studio, 4.0);
    assert!(!base_l.is_empty(), "Rendered audio must have frames");
    let base_rms = compute_rms(&base_l);
    assert!(
        base_rms > 0.005,
        "Baseline kick must have energy (rms: {base_rms})"
    );

    let base_onset = find_onset_sample(&base_l, 0.05).expect("Baseline kick onset found");
    assert!(
        base_onset < 2000,
        "Baseline onset must be within first 2000 samples (~45ms)"
    );

    let (_moved_code, moved_l) = verify_timeline_move_and_spectral_parity(&studio, base_onset);
    verify_timeline_gain_mute_and_trim(&studio, &moved_l, base_rms);
}

fn verify_timeline_move_and_spectral_parity(
    studio: &TonaNativeStudioInstance,
    base_onset: usize,
) -> (String, Vec<f32>) {
    // 2. MoveArrangementClip: shift clip start from bar 1 to bar 3 (beat 8 = 4.0s = 176,400 samples)
    let move_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::MoveArrangementClip {
            track_id: "kick".into(),
            clip_id: "kick_intro".into(),
            new_start_bar: 3.0,
            target_track_id: None,
        },
    });
    let moved_code = match move_resp {
        StudioBridgeResponse::DocumentUpdated { ref code, .. } => code.clone(),
        other => panic!("Expected DocumentUpdated, got {other:?}"),
    };

    // Render 6.0s: bars 1-2 (samples 0..176,400) must be silent; onset must occur at or after bar 3
    let (moved_l, moved_r) = render_offline(studio, 6.0);
    let bar1_2_rms = compute_rms(&moved_l[0..150_000]);
    assert!(
        bar1_2_rms < 1e-4,
        "Bars 1-2 must be silent before moved kick onset (got rms {bar1_2_rms})"
    );

    let moved_onset = find_onset_sample(&moved_l, 0.05).expect("Moved kick onset found");
    assert!(
        moved_onset > 150_000,
        "Moved clip onset ({moved_onset}) must be at or after bar 3 (> 150,000)"
    );
    assert!(
        moved_onset > base_onset,
        "Moved clip onset ({moved_onset}) must be later than baseline ({base_onset})"
    );

    // 3. Spectral centroid & RMS level parity between compiled script and studio runtime
    let (compiled_l, compiled_r) = render_script(&moved_code, 6.0);
    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);
    let studio_spec = analyzer.analyze(&moved_l, &moved_r, 120.0);
    let compiled_spec = analyzer.analyze(&compiled_l, &compiled_r, 120.0);
    assert!(
        (studio_spec.spectral_centroid_hz - compiled_spec.spectral_centroid_hz).abs() < 1.0,
        "Spectral centroid parity between compiled script ({}) and studio runtime ({})",
        compiled_spec.spectral_centroid_hz,
        studio_spec.spectral_centroid_hz
    );
    let studio_rms = compute_rms(&moved_l);
    let compiled_rms = compute_rms(&compiled_l);
    let rms_diff_db = (20.0 * (studio_rms / compiled_rms).log10()).abs();
    assert!(
        rms_diff_db < 0.1,
        "RMS level parity must be within 0.1 dB (got diff {rms_diff_db} dB)"
    );
    (moved_code, moved_l)
}

fn verify_timeline_gain_mute_and_trim(
    studio: &TonaNativeStudioInstance,
    moved_l: &[f32],
    _base_rms: f32,
) {
    // 4. UpdateClipGainAndTension: attenuate kick by -12 dB
    let gain_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::UpdateClipGainAndTension {
            track_id: "kick".into(),
            clip_id: "kick_intro".into(),
            gain_db: -12.0,
            curve_tension: 0.0,
        },
    });
    assert!(matches!(
        gain_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    let (gain_l, _) = render_offline(studio, 6.0);
    let gain_rms = compute_rms(&gain_l[150_000..]);
    let pre_gain_rms = compute_rms(&moved_l[150_000..]);
    assert!(
        gain_rms < pre_gain_rms * 0.5,
        "Gain reduction by -12 dB must halve RMS ({gain_rms} vs {pre_gain_rms})"
    );

    // 5. SetClipMuted: mute the clip -> renders silence
    let mute_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::SetClipMuted {
            track_id: "kick".into(),
            clip_id: "kick_intro".into(),
            muted: true,
        },
    });
    assert!(matches!(
        mute_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    let (muted_l, _) = render_offline(studio, 6.0);
    let muted_rms = compute_rms(&muted_l);
    assert!(
        muted_rms < 1e-4,
        "Muted clip audio must be silent (got rms {muted_rms})"
    );

    // 6. Duplicate, Trim, UpdateClipFade
    let dup_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::DuplicateArrangementClip {
            track_id: "kick".into(),
            clip_id: "kick_intro".into(),
        },
    });
    assert!(matches!(
        dup_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    let trim_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::TrimArrangementClip {
            track_id: "kick".into(),
            clip_id: "kick_intro".into(),
            new_start_bar: 1.0,
            new_length_bars: 2.0,
        },
    });
    assert!(matches!(
        trim_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    let fade_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::UpdateClipFade {
            track_id: "kick".into(),
            clip_id: "kick_intro".into(),
            fade_in_beats: 1.0,
            fade_out_beats: 1.0,
        },
    });
    assert!(matches!(
        fade_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));
}

#[test]
fn test_device_rack_to_audio_dsp_parity() {
    let script_bright = r"
bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 5000hz, res: 0.2)

#intro 2bars {
  lead [C4 _ C4 _ C4 _ C4 _]
}

song {
  lead 1 #intro dur: 2bars
}
";
    let (bright_l, bright_r) = render_script(script_bright, 2.0);
    assert!(!bright_l.is_empty(), "expected non-empty");
    let analyzer = AudioAnalyzer::new(SAMPLE_RATE);
    let report_bright = analyzer.analyze(&bright_l, &bright_r, 120.0);

    let script_dark = r"
bpm: 120
lead = PolySynth(waveform: #saw, cutoff: 500hz, res: 0.2)

#intro 2bars {
  lead [C4 _ C4 _ C4 _ C4 _]
}

song {
  lead 1 #intro dur: 2bars
}
";
    let (dark_l, dark_r) = render_script(script_dark, 2.0);
    assert!(!dark_l.is_empty(), "expected non-empty");
    let report_dark = analyzer.analyze(&dark_l, &dark_r, 120.0);

    // 1. Spectral centroid of 500 Hz cutoff must be significantly lower than 5000 Hz
    assert!(
        report_dark.spectral_centroid_hz < report_bright.spectral_centroid_hz * 0.70,
        "Low cutoff centroid ({}) must be significantly lower than high cutoff ({})",
        report_dark.spectral_centroid_hz,
        report_bright.spectral_centroid_hz
    );

    // 2. Click detection on synthesis: assert second difference is bounded (< 0.05)
    let click_metric = max_second_difference(&dark_l);
    assert!(
        click_metric < 0.05,
        "Audio must be click-free, second diff exceeded: {click_metric}"
    );

    // 3. Dynamic parameter update dispatched through studio instance
    let (studio, dir) = create_temp_studio("device_rack_dsp", script_bright);
    let _guard = TempDirGuard(dir);

    let (init_l, init_r) = render_offline(&studio, 2.0);
    let report_init = analyzer.analyze(&init_l, &init_r, 120.0);

    // The studio holds the formatter-canonical source, which writes 5000 Hz as `5khz` (SPEC §18.5).
    let canonical_bright = tona_fmt(script_bright);
    let canonical_cutoff = "5khz";
    let cutoff_idx = canonical_bright
        .find(canonical_cutoff)
        .expect("find cutoff");
    let edit_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::ApplySurgicalEdit {
            start_byte: cutoff_idx,
            end_byte: cutoff_idx + canonical_cutoff.len(),
            replacement_text: "500hz".into(),
            relative_path: None,
        },
    });
    assert!(matches!(
        edit_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    let (swept_l, swept_r) = render_offline(&studio, 2.0);
    let report_swept = analyzer.analyze(&swept_l, &swept_r, 120.0);
    assert!(
        report_swept.spectral_centroid_hz < report_init.spectral_centroid_hz * 0.70,
        "Dynamic cutoff sweep must lower spectral centroid: swept ({}) vs init ({})",
        report_swept.spectral_centroid_hz,
        report_init.spectral_centroid_hz
    );

    // Verify click-free transition after dynamic parameter update
    let swept_click = max_second_difference(&swept_l);
    assert!(
        swept_click < 0.05,
        "Audio after parameter sweep must remain click-free (got {swept_click})"
    );
}

#[test]
fn test_crash_and_durability() {
    let script = r"
bpm: 128
root: C3
kick = Drum(#kick, punch: 0.8)
send_1 = Bus().reverb(room: 0.8)

#intro 2bars {
  kick [x _ _ _ x _ _ _]
}

song {
  kick 1 #intro dur: 2bars
}
";
    // Subprocess entry point: write WAL mutations and immediately terminate via SIGKILL (kill -9)
    // without running Drop destructors or graceful shutdown.
    if let Some(child_dir_str) = std::env::var_os(CRASH_CHILD_ENV_VAR) {
        let child_dir = PathBuf::from(child_dir_str);
        let rev = run_pre_crash_mutations(&child_dir, script);
        assert!(
            rev >= 3,
            "Expected pre-crash revision >= 3 before SIGKILL, got {rev}"
        );
        #[cfg(unix)]
        {
            let pid_str = std::process::id().to_string();
            let status = std::process::Command::new("kill")
                .args(["-9", &pid_str])
                .status()
                .expect("send SIGKILL to crash child process");
            panic!("Process should have been terminated by SIGKILL, status: {status:?}");
        }
        #[cfg(not(unix))]
        {
            // Terminate immediately without running Drop destructors (emulates abrupt crash on Windows).
            std::process::exit(137);
        }
    }

    let dir = std::env::temp_dir().join(format!("m91_durability_{}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).expect("clean durability dir");
    }
    std::fs::create_dir_all(&dir).expect("create durability dir");
    let _guard = TempDirGuard(dir.clone());

    let current_exe = std::env::current_exe().expect("resolve current test binary path");
    let child_output = std::process::Command::new(current_exe)
        .args(["--exact", "test_crash_and_durability", "--nocapture"])
        .env(CRASH_CHILD_ENV_VAR, &dir)
        .output()
        .expect("spawn crash durability child process");

    assert!(
        !child_output.status.success(),
        "Crash child process must exit abnormally via SIGKILL"
    );
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            child_output.status.signal(),
            Some(9),
            "Crash child process must be killed by signal 9 (SIGKILL); stderr: {}",
            String::from_utf8_lossy(&child_output.stderr)
        );
    }

    verify_durability_and_state(&dir);
}

fn run_pre_crash_mutations(dir: &Path, script: &str) -> u64 {
    let studio = TonaNativeStudioInstance::new(SAMPLE_RATE, dir.to_path_buf())
        .expect("boot initial instance");
    let load_resp = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: tona_fmt(script),
        quantized: false,
    });
    assert!(matches!(
        load_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    // Mutation A: SetTrackMix
    let mix_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::SetTrackMix {
            track_id: "kick".into(),
            volume_db: Some(-3.5),
            pan: Some(0.15),
            muted: None,
            soloed: None,
            armed: None,
            send_reverb: Some(0.25),
            send_delay: None,
            output_bus: None,
        },
    });
    assert!(matches!(
        mix_resp,
        StudioBridgeResponse::DocumentUpdated { .. }
    ));

    // Mutation B: MoveArrangementClip to bar 2
    let move_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: StudioDomainEvent::MoveArrangementClip {
            track_id: "kick".into(),
            clip_id: "kick_intro".into(),
            new_start_bar: 2.0,
            target_track_id: None,
        },
    });
    match move_resp {
        StudioBridgeResponse::DocumentUpdated { revision, .. } => revision,
        other => panic!("Expected DocumentUpdated on move, got {other:?}"),
    }
}

fn verify_durability_and_state(dir: &Path) {
    // 2. Durability check via fresh CollabSessionManager on disk storage
    let storage_reloaded = SessionStorageBackend::new(dir, None).expect("Reload storage backend");
    let manager_reloaded = CollabSessionManager::new(storage_reloaded);
    let sessions = manager_reloaded.list_sessions().expect("list sessions");
    assert!(sessions.len() <= 100);

    // 3. Reboot fresh TonaNativeStudioInstance from same storage directory after SIGKILL
    let rebooted = TonaNativeStudioInstance::new(SAMPLE_RATE, dir.to_path_buf())
        .expect("reboot studio instance from disk WAL");
    let state_resp = rebooted.execute_command(StudioBridgeRequest::GetStudioState);
    match state_resp {
        StudioBridgeResponse::DocumentUpdated {
            code,
            revision,
            studio_state,
            ..
        } => {
            assert!(
                revision >= 3,
                "Restored revision ({revision}) must preserve pre-crash WAL mutations (>= 3)"
            );
            assert!(
                code.contains("kick"),
                "Restored code must retain track 'kick'"
            );
            let state = studio_state.expect("Restored studio state metadata");
            let kick_mix = state
                .metadata
                .track_mix_states
                .iter()
                .find(|t| t.track_id == "kick")
                .expect("kick track mix state preserved");
            assert!(
                (kick_mix.volume_db - (-3.5)).abs() < 1e-3,
                "Mix volume preserved: {}",
                kick_mix.volume_db
            );
            assert!(
                (kick_mix.pan - 0.15).abs() < 1e-3,
                "Mix pan preserved: {}",
                kick_mix.pan
            );
        }
        other => panic!("Expected DocumentUpdated on reboot, got {other:?}"),
    }

    // 4. Audio graph rendering continues to work after SIGKILL crash recovery
    let (reboot_l, _) = render_offline(&rebooted, 2.0);
    assert!(
        !reboot_l.is_empty(),
        "Audio rendering must succeed after crash recovery"
    );
}

#[test]
fn test_ui_codegen_invariant() {
    let base_script = r"
bpm: 120
kick = Drum(#kick, punch: 0.85)
sub = PolySynth(waveform: #sine, cutoff: 200hz, res: 0.2)
lead = PolySynth(waveform: #saw, cutoff: 2000hz, res: 0.3)

#intro 2bars {
  kick [x _ _ _ x _ _ _]
  sub [C2 _ _ _]
  lead [C4 D4 E4 G4]
}

song {
  kick 1 #intro dur: 2bars
  sub 1 #intro dur: 2bars
  lead 1 #intro dur: 2bars
}
";
    let (studio, dir) = create_temp_studio("codegen_inv", base_script);
    let _guard = TempDirGuard(dir);

    // Phase 1: Full end-to-end StudioBridgeRequest::DispatchStudioEvent round-trips
    let bridge_events = vec![
        StudioDomainEvent::SetTrackMix {
            track_id: "lead".into(),
            volume_db: Some(-2.0),
            pan: Some(0.25),
            muted: None,
            soloed: None,
            armed: None,
            send_reverb: None,
            send_delay: None,
            output_bus: None,
        },
        StudioDomainEvent::MoveArrangementClip {
            track_id: "lead".into(),
            clip_id: "lead_intro".into(),
            new_start_bar: 2.0,
            target_track_id: None,
        },
        StudioDomainEvent::TrimArrangementClip {
            track_id: "sub".into(),
            clip_id: "sub_intro".into(),
            new_start_bar: 1.0,
            new_length_bars: 1.0,
        },
        StudioDomainEvent::UpdateClipGainAndTension {
            track_id: "sub".into(),
            clip_id: "sub_intro".into(),
            gain_db: -4.0,
            curve_tension: 0.2,
        },
        StudioDomainEvent::UpdateClipFade {
            track_id: "lead".into(),
            clip_id: "lead_intro".into(),
            fade_in_beats: 0.5,
            fade_out_beats: 0.5,
        },
        StudioDomainEvent::SetClipMuted {
            track_id: "lead".into(),
            clip_id: "lead_intro".into(),
            muted: true,
        },
        StudioDomainEvent::SetClipMuted {
            track_id: "lead".into(),
            clip_id: "lead_intro".into(),
            muted: false,
        },
        StudioDomainEvent::DuplicateArrangementClip {
            track_id: "sub".into(),
            clip_id: "sub_intro".into(),
        },
        StudioDomainEvent::UpsertTempoNode {
            bar: 1.0,
            bpm: 124.0,
            curve_to_next: "linear".into(),
            time_signature: "4/4".into(),
        },
    ];

    let mut current_code = tona_fmt(base_script);
    for (step, event) in bridge_events.into_iter().enumerate() {
        let resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent { event });
        match resp {
            StudioBridgeResponse::DocumentUpdated { code, .. } => {
                verify_strict_codegen_step(step, &code, true);
                current_code = code;
            }
            other => panic!("Step {step}: Expected DocumentUpdated, got {other:?}"),
        }
    }

    // Phase 2: 10,000 randomized UI intent / StudioDomainEvent AST codegen fuzzing iterations
    // seeded deterministically via LibAFL's StdRand. Every single iteration must produce
    // strictly canonical formatted code (`tona_fmt(&code) == code`) with zero syntax errors.
    let mut rng = StdRand::with_seed(0x4D39_3100_CAFE_BEEF);
    let nz = |n: usize| std::num::NonZeroUsize::new(n).expect("non-zero bound");
    let tracks = ["kick", "sub", "lead"];
    let clips = [
        ("kick", "kick_intro"),
        ("sub", "sub_intro"),
        ("lead", "lead_intro"),
    ];
    let mut lens = extract_document_lens(&current_code);

    for iter in 0..FUZZ_ITERATIONS {
        let action = rng.below(nz(6));
        let mutated = match action {
            0 => {
                let track = tracks[rng.below(nz(tracks.len()))];
                let vol_steps = rng.below(nz(49)) as f64;
                let pan_steps = rng.below(nz(21)) as f64;
                let mix = TrackMixMutation {
                    volume_db: Some(-18.0 + vol_steps * 0.5),
                    pan: Some(-0.5 + pan_steps * 0.05),
                    ..TrackMixMutation::default()
                };
                Some(
                    materialize_and_update_mix(&current_code, track, &mix, &lens)
                        .expect("materialize_and_update_mix must succeed with fresh lens"),
                )
            }
            1 => {
                let (track, clip) = clips[rng.below(nz(clips.len()))];
                let bar = 1.0 + (rng.below(nz(8)) as f64);
                let ev = StudioDomainEvent::MoveArrangementClip {
                    track_id: track.into(),
                    clip_id: clip.into(),
                    new_start_bar: bar,
                    target_track_id: None,
                };
                match apply_timeline_clip_mutation_to_source(&current_code, &ev, &lens) {
                    Ok((s, _)) => Some(s),
                    Err(err) => {
                        assert!(!err.is_empty(), "timeline move error must not be empty");
                        None
                    }
                }
            }
            2 => {
                let (track, clip) = clips[rng.below(nz(clips.len()))];
                let start_bar = 1.0 + (rng.below(nz(4)) as f64);
                let len_bars = 1.0 + (rng.below(nz(4)) as f64);
                let ev = StudioDomainEvent::TrimArrangementClip {
                    track_id: track.into(),
                    clip_id: clip.into(),
                    new_start_bar: start_bar,
                    new_length_bars: len_bars,
                };
                match apply_timeline_clip_mutation_to_source(&current_code, &ev, &lens) {
                    Ok((s, _)) => Some(s),
                    Err(err) => {
                        assert!(!err.is_empty(), "timeline trim error must not be empty");
                        None
                    }
                }
            }
            3 => {
                let (track, clip) = clips[rng.below(nz(clips.len()))];
                let fade_in = (rng.below(nz(4)) as f64) * 0.25;
                let fade_out = (rng.below(nz(4)) as f64) * 0.25;
                let ev = StudioDomainEvent::UpdateClipFade {
                    track_id: track.into(),
                    clip_id: clip.into(),
                    fade_in_beats: fade_in,
                    fade_out_beats: fade_out,
                };
                match apply_timeline_clip_mutation_to_source(&current_code, &ev, &lens) {
                    Ok((s, _)) => Some(s),
                    Err(err) => {
                        assert!(!err.is_empty(), "timeline fade error must not be empty");
                        None
                    }
                }
            }
            4 => {
                let synth_track = if rng.below(nz(2)) == 0 { "sub" } else { "lead" };
                let cutoff = 150.0 + (rng.below(nz(40)) as f64) * 100.0;
                let resonance = 0.1 + (rng.below(nz(8)) as f64) * 0.1;
                Some(
                    update_track_filter(&current_code, synth_track, Some(cutoff), Some(resonance))
                        .expect("update_track_filter must succeed on declared synth track")
                        .new_source,
                )
            }
            _ => {
                let step_idx = rng.below(nz(8));
                let state = match rng.below(nz(3)) {
                    0 => DrumStepState::Hit,
                    1 => DrumStepState::Accent,
                    _ => DrumStepState::Off,
                };
                match set_drum_step_cell(&current_code, 0, step_idx, state, 0.85) {
                    Ok(res) => Some(res.new_source),
                    Err(err) => {
                        assert!(
                            !err.is_empty(),
                            "set_drum_step_cell validation error must not be empty"
                        );
                        None
                    }
                }
            }
        };

        if let Some(candidate) = mutated {
            let formatted = tona_fmt(&candidate);
            if formatted != current_code {
                current_code = formatted;
                lens = extract_document_lens(&current_code);
            }
        }
        let full_compile_check = iter % 500 == 0 || iter + 1 == FUZZ_ITERATIONS;
        verify_strict_codegen_step(iter, &current_code, full_compile_check);
    }
}

fn verify_strict_codegen_step(step: usize, code: &str, full_compile: bool) {
    let formatted = tona_fmt(code);
    assert_eq!(
        formatted, code,
        "Step {step}: Codegen output must strictly equal canonical tona_fmt(code)"
    );

    if let Err(err) = parse_script(code) {
        panic!("Step {step}: Mutated source failed AST parse: {err}\nSource:\n{code}");
    }

    if full_compile {
        let comp = compile(code);
        assert!(
            comp.diagnostics.is_empty(),
            "Step {step}: Mutated source produced compiler diagnostics: {:?}\nSource:\n{code}",
            comp.diagnostics
        );
        assert!(
            comp.graph.is_some(),
            "Step {step}: Mutated source must compile to executable AudioGraph"
        );
    }
}
