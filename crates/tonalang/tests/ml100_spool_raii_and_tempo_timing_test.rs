//! Regression tests for `ML.100c`: `MasterSpool` RAII drop cleanup + collision-free spool paths,
//! piecewise master BPM curve integration (`MasterTempoMap`), and warm pre-roll on mid-song
//! section solos in `listening/session.rs` and `render_offline_window`.

use std::{
    collections::HashSet,
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::Mutex,
    thread,
};

use tempfile::tempdir;
use tonalang::{
    analysis::listening::session::{ListenRequest, run_listening_session},
    compile,
    render_output::MasterSpool,
    runtime::{AudioRuntime, subsystems_and_video::MasterTempoMap},
};

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const MAX_CODEC_FRAME_PAD_SAMPLES: usize = 1_152;

#[test]
fn master_spool_unlinks_partial_file_on_early_drop_and_panic_unwind() {
    let dir = tempdir().expect("create tempdir");

    // 1. Early drop (for example on an aborted/errored render) unlinks the partial spool.
    let early_path = dir.path().join("early_abort.tona_spool");
    {
        let mut spool = MasterSpool::create(&early_path).expect("create early spool");
        spool
            .write_stereo(&[0.25, -0.25, 0.5, -0.5], &[-0.25, 0.25, -0.5, 0.5])
            .expect("write partial chunk");
        assert!(early_path.exists(), "spool must exist while active");
    }
    assert!(
        !early_path.exists(),
        "partial MasterSpool must be unlinked automatically on Drop"
    );

    // 2. Panic unwind mid-render also unlinks the partial spool cleanly.
    let panic_path = dir.path().join("panic_abort.tona_spool");
    let unwind_res = catch_unwind(AssertUnwindSafe(|| {
        let mut spool = MasterSpool::create(&panic_path).expect("create panic spool");
        spool
            .write_stereo(&[0.1, 0.2], &[0.1, 0.2])
            .expect("write before panic");
        assert!(panic_path.exists());
        panic!("simulated mid-render failure");
    }));
    assert!(unwind_res.is_err());
    assert!(
        !panic_path.exists(),
        "MasterSpool must unlink partial spool during panic unwinding"
    );

    // 3. Normal `finish()` transfers ownership to `SpooledMaster`, keeping the file readable
    //    until `SpooledMaster` drops.
    let ok_path = dir.path().join("completed.tona_spool");
    let spooled = {
        let mut spool = MasterSpool::create(&ok_path).expect("create completed spool");
        spool
            .write_stereo(&[0.4, -0.4], &[-0.4, 0.4])
            .expect("write completed chunk");
        spool.finish().expect("finish spool")
    };
    assert!(
        ok_path.exists(),
        "finished SpooledMaster must retain file until replay completes"
    );
    assert_eq!(spooled.frames(), 2);
    drop(spooled);
    assert!(
        !ok_path.exists(),
        "SpooledMaster drop must unlink completed spool"
    );
}

#[test]
fn master_spool_create_unique_for_avoids_same_stem_and_concurrent_collisions() {
    let dir = tempdir().expect("create tempdir");
    let sentinel = dir.path().join("track.loudness-spool.f32");
    fs::write(&sentinel, b"keep-existing").expect("seed sentinel");

    let wav_target = dir.path().join("track.wav");
    let flac_target = dir.path().join("track.flac");
    let wav_spool = MasterSpool::create_unique_for(&wav_target).expect("unique wav spool");
    let flac_spool = MasterSpool::create_unique_for(&flac_target).expect("unique flac spool");
    assert_ne!(wav_spool.path(), flac_spool.path());
    assert!(wav_spool.path().exists());
    assert!(flac_spool.path().exists());

    let recorded: Mutex<Vec<(PathBuf, MasterSpool)>> = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let mut s =
                    MasterSpool::create_unique_for(&wav_target).expect("concurrent unique spool");
                s.write_stereo(&[0.2, -0.2], &[-0.2, 0.2])
                    .expect("write concurrent spool");
                let p = s.path().to_path_buf();
                recorded.lock().expect("lock recorded spools").push((p, s));
            });
        }
    });

    let active = recorded.into_inner().expect("unwrap recorded spools");
    let mut all_paths: HashSet<PathBuf> = HashSet::new();
    assert!(all_paths.insert(wav_spool.path().to_path_buf()));
    assert!(all_paths.insert(flac_spool.path().to_path_buf()));
    for (p, _) in &active {
        assert!(p.exists(), "concurrent spool must exist while held: {p:?}");
        assert!(all_paths.insert(p.clone()), "duplicate spool path: {p:?}");
    }

    drop(active);
    drop(wav_spool);
    drop(flac_spool);

    let remaining: Vec<PathBuf> = fs::read_dir(dir.path())
        .expect("read tempdir")
        .map(|entry| entry.expect("dir entry").path())
        .collect();
    assert_eq!(
        remaining,
        vec![sentinel.clone()],
        "all 10 unique spools must clean up on drop without touching unrelated files"
    );
    assert_eq!(
        fs::read(&sentinel).expect("read sentinel"),
        b"keep-existing"
    );
}

#[test]
fn piecewise_master_tempo_map_integrates_ramps_steps_excerpts_and_video_horizon() {
    // 1. Linear master BPM ramp `60 -> 120` over 4 beats:
    //    exact integral = \int_0^4 60 / (60 + 15 b) db = 4 * ln(2) = 2.7725887222 s,
    //    followed by 4 beats held at 120 BPM = 2.0000000 s (total 4.7725887222 s, vs naive 8.0 s).
    let ramp_script = concat!(
        "bpm: 60\n",
        "lead = PolySynth(waveform: #sine, cutoff: 4000hz)\n",
        "#ramp_sec 1bar {\n",
        "    bpm 60 -> 120\n",
        "    lead [C4 E4 G4 C5]\n",
        "}\n",
        "#fast_sec 1bar {\n",
        "    lead [C5 G4 E4 C4]\n",
        "}\n",
        "song {\n",
        "    #ramp_sec\n",
        "    #fast_sec\n",
        "}\n",
    );
    let compiled_ramp = compile(ramp_script);
    assert!(
        compiled_ramp.diagnostics.is_empty(),
        "diagnostics: {:?}",
        compiled_ramp.diagnostics
    );
    let ramp_graph = compiled_ramp.graph.expect("compiled ramp graph");
    let ramp_map = MasterTempoMap::from_graph(&ramp_graph);
    assert!(!ramp_map.is_constant());

    let expected_bar1 = 4.0 * core::f64::consts::LN_2;
    let actual_bar1 = ramp_map.duration_secs_between(0.0, 4.0);
    assert!(
        (actual_bar1 - expected_bar1).abs() < 1.0e-3,
        "bar 1 ramp integral expected {expected_bar1:.6}s, got {actual_bar1:.6}s"
    );
    let actual_bar2 = ramp_map.duration_secs_between(4.0, 8.0);
    assert!(
        (actual_bar2 - 2.0).abs() < 1.0e-4,
        "bar 2 held 120 BPM expected 2.0s, got {actual_bar2:.6}s"
    );
    let roundtrip_beat = ramp_map.beat_after_duration_secs(0.0, expected_bar1 + 2.0);
    assert!(
        (roundtrip_beat - 8.0).abs() < 1.0e-3,
        "beat_after_duration_secs expected 8.0, got {roundtrip_beat:.6}"
    );

    // Ensure offline video event tiling covers accelerated beats beyond naive `dur * base_bpm / 60`.
    let mut video_rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    video_rt.load_graph(ramp_graph, false);
    let end_beat = ramp_map.beat_after_duration_secs(0.0, expected_bar1 + 4.0);
    assert!(
        (end_beat - 12.0).abs() < 1.0e-2,
        "expected 12 beats covered in {:.3}s, got {end_beat:.3}",
        expected_bar1 + 4.0
    );
    video_rt.ensure_events_cover_duration(end_beat);
    let max_scheduled = video_rt
        .sorted_events
        .iter()
        .map(|ev| ev.time_in_beats)
        .fold(0.0_f64, f64::max);
    assert!(
        max_scheduled >= 11.0,
        "ensure_events_cover_duration must tile past beat 11: max={max_scheduled}"
    );

    // 2. Full listening session on a 90 -> 180 BPM step song:
    //    `#intro` (bar 1 @ 90 BPM = 2.6667 s) has only `pad`; `#drop` (bar 2 @ 180 BPM = 1.3333 s)
    //    introduces `sub_bass` (`C2`) and `lead` (`A5`). Verify exact excerpt durations & bar attribution.
    let step_script = concat!(
        "bpm: 90\n",
        "pad = PolySynth(waveform: #triangle, cutoff: 900hz, attack: 10ms, release: 80ms)\n",
        "lead = PolySynth(waveform: #saw, cutoff: 5000hz, attack: 5ms, release: 40ms)\n",
        "#intro 1bar {\n",
        "    pad [C4:1]\n",
        "}\n",
        "#drop 1bar {\n",
        "    bpm 180 -> 180\n",
        "    lead [A5 A5 A5 A5]\n",
        "}\n",
        "song {\n",
        "    #intro\n",
        "    #drop\n",
        "}\n",
    );
    let compiled_step = compile(step_script);
    assert!(
        compiled_step.diagnostics.is_empty(),
        "step diagnostics: {:?}",
        compiled_step.diagnostics
    );
    let step_graph = compiled_step.graph.expect("compiled step graph");

    // Windowed offline render of bar 2 `[4.0, 8.0)` must run at 180 BPM (`1.3333 s` = 64,000 frames),
    // not stale initial 90 BPM (`2.6667 s` = 128,000 frames).
    let mut win_rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    win_rt.load_graph(step_graph.clone(), false);
    let (win_l, _) = win_rt.render_offline_window(4.0, 8.0, 2.0);
    let expected_drop_frames = ((4.0 * 60.0 / 180.0) * f64::from(SAMPLE_RATE_HZ)).round() as usize;
    assert!(
        win_l.len().abs_diff(expected_drop_frames) <= 64,
        "bar 2 window frames {} != expected {} (180 BPM)",
        win_l.len(),
        expected_drop_frames
    );

    let out_dir = tempdir().expect("listen tempdir");
    let outcome = run_listening_session(&ListenRequest {
        graph: &step_graph,
        title: "tempo_step_audit",
        sample_rate: SAMPLE_RATE_HZ,
        window: None,
        out_dir: out_dir.path(),
    })
    .expect("run_listening_session must succeed");
    assert_eq!(outcome.report.sections.len(), 2);
    assert!(
        (outcome.report.duration_secs - 4.0).abs() < 1.0e-3,
        "report duration_secs {} != 4.0s (2.6667s + 1.3333s)",
        outcome.report.duration_secs
    );
    assert!(
        (outcome.report.sections[1].start_secs - (4.0 * 60.0 / 90.0)).abs() < 1.0e-3,
        "section 2 start_secs {} != 2.6667s",
        outcome.report.sections[1].start_secs
    );

    // Excerpt 1 (`#intro` @ 90 BPM) must have ~2x the decoded frames of Excerpt 2 (`#drop` @ 180 BPM).
    let excerpt_files: Vec<PathBuf> = outcome
        .files
        .iter()
        .filter(|p| {
            p.parent()
                .and_then(|d| d.file_name())
                .is_some_and(|n| n == "sections")
        })
        .cloned()
        .collect();
    assert_eq!(excerpt_files.len(), 2, "expected 2 section excerpts");
    let mono_0 = tonalang::runtime::sampler_loader::load_impulse_response_samples(
        excerpt_files[0].to_str().expect("utf8 path 0"),
    )
    .expect("decode excerpt 0");
    let mono_1 = tonalang::runtime::sampler_loader::load_impulse_response_samples(
        excerpt_files[1].to_str().expect("utf8 path 1"),
    )
    .expect("decode excerpt 1");
    let frames_0 = mono_0.len();
    let frames_1 = mono_1.len();
    let expected_intro_frames = ((4.0 * 60.0 / 90.0) * f64::from(SAMPLE_RATE_HZ)).round() as usize;
    assert!(
        frames_0.abs_diff(expected_intro_frames) <= MAX_CODEC_FRAME_PAD_SAMPLES,
        "intro excerpt frames {frames_0} != {expected_intro_frames}"
    );
    assert!(
        frames_1.abs_diff(expected_drop_frames) <= MAX_CODEC_FRAME_PAD_SAMPLES,
        "drop excerpt frames {frames_1} != {expected_drop_frames}"
    );
}

#[test]
fn mid_song_section_solo_applies_warm_preroll_for_sustained_tails() {
    // `#intro` plays four `bass` notes into a high-feedback delay while `lead` rests (so `#verse`,
    // where loud `lead` enters, is `bass`'s loudest mix section). In `#verse`, `bass` plays only on
    // beat 4 (`[_ _ _ C2]`), so beats `4.0..7.0` carry `#intro`'s echoing delay tail — which a cold
    // `warm_tail_beats == 0.0` seek drops completely, under-measuring `bass` `solo_lufs` by > 2.5 LU!
    let script = concat!(
        "bpm: 120\n",
        "lead = PolySynth(waveform: #saw, cutoff: 3200hz, gain: 0db)\n",
        "bass = PolySynth(waveform: #saw, cutoff: 650hz, attack: 5ms, release: 80ms, gain: -6db).delay(time: 375ms, feedback: 0.78, mix: 0.75)\n",
        "#intro 1bar {\n",
        "    lead [_ _ _ _]\n",
        "    bass [C2:1 C2:1 C2:1 C2:1]\n",
        "}\n",
        "#verse 1bar {\n",
        "    lead [C5:1 E5:1 G5:1 B5:1]\n",
        "    bass [_ _ _ C2:1]\n",
        "}\n",
        "song {\n",
        "    #intro\n",
        "    #verse\n",
        "}\n",
    );
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let isolated_bass = tonalang::stem_export::build_isolated_track_graph(
        &graph,
        core::slice::from_ref(&String::from("bass")),
    );

    let measure_window_lufs = |warm_tail: f64| -> f64 {
        let mut rt = AudioRuntime::new(SAMPLE_RATE_HZ);
        rt.load_graph(isolated_bass.clone(), false);
        rt.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
        let (l, r) = rt.render_offline_window(4.0, 8.0, warm_tail);
        let mut meter = tonalang::analysis::listening::BarMeter::new(SAMPLE_RATE_HZ, 120.0, 4.0);
        meter.push(&l, &r);
        let track = meter.finish();
        track.span(1, 2).loudness_lufs()
    };
    let cold_solo_lufs = measure_window_lufs(0.0);
    let warm_solo_lufs = measure_window_lufs(4.0);
    assert!(
        warm_solo_lufs > cold_solo_lufs + 2.0,
        "warm pre-roll ({warm_solo_lufs:.2} LUFS) must exceed cold seek ({cold_solo_lufs:.2} LUFS) by > 2 LU"
    );

    let out_dir = tempdir().expect("solo warm tempdir");
    let outcome = run_listening_session(&ListenRequest {
        graph: &graph,
        title: "warm_solo_audit",
        sample_rate: SAMPLE_RATE_HZ,
        window: None,
        out_dir: out_dir.path(),
    })
    .expect("run_listening_session must succeed");
    let verse = &outcome.report.sections[1];
    let bass_entry = verse
        .levels
        .iter()
        .find(|p| p.part == "bass")
        .expect("bass level entry in #verse");
    let bass_solo_lufs = bass_entry.solo_lufs.expect("bass solo_lufs populated");
    assert!(
        (bass_solo_lufs - warm_solo_lufs).abs() < 0.25,
        "session #verse bass solo ({bass_solo_lufs:.2} LUFS) must match warm pre-roll ({warm_solo_lufs:.2} LUFS), not cold ({cold_solo_lufs:.2} LUFS)"
    );
}

#[test]
fn variable_tempo_warm_preroll_runtime_reuse_and_multi_loop_video_tiling() {
    // `#intro` ramps master BPM `60 -> 120` over 4 beats (`4 * ln(2) = 2.772589 s` = 133,084 frames)
    // while `bass` (`PartRole::Bass`) plays into `#drop` (`120 BPM`, `2.0 s` = 96,000 frames) with
    // four distinct notes `[C2:1 E2:1 G2:1 B2:1]`. If `render_offline_window(4.0, 8.0, 4.0)` used
    // constant-BPM pre-roll (`192,000` frames), it would overrun to beat `6.455`, dropping beats
    // `4.0`, `5.0`, and `6.0`!
    let script = concat!(
        "bpm: 60\n",
        "lead = PolySynth(waveform: #saw, cutoff: 3200hz, gain: 0db)\n",
        "bass = PolySynth(waveform: #saw, cutoff: 700hz, attack: 4ms, decay: 180ms, sustain: 0.7, release: 60ms, gain: -4db)\n",
        "#intro 1bar {\n",
        "    bpm 60 -> 120\n",
        "    lead [_ _ _ _]\n",
        "    bass [C2:1 C2:1 C2:1 C2:1]\n",
        "}\n",
        "#drop 1bar {\n",
        "    lead [C5:1 E5:1 G5:1 B5:1]\n",
        "    bass [C2:1 E2:1 G2:1 B2:1]\n",
        "}\n",
        "song {\n",
        "    #intro\n",
        "    #drop\n",
        "}\n",
    );
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let isolated_bass = tonalang::stem_export::build_isolated_track_graph(
        &graph,
        core::slice::from_ref(&String::from("bass")),
    );
    let tempo_map = MasterTempoMap::from_graph(&isolated_bass);
    let intro_frames =
        (tempo_map.duration_secs_between(0.0, 4.0) * f64::from(SAMPLE_RATE_HZ)).round() as usize;
    let drop_frames =
        (tempo_map.duration_secs_between(4.0, 8.0) * f64::from(SAMPLE_RATE_HZ)).round() as usize;

    // Full `[0.0, 8.0)` isolated render vs `render_offline_window(4.0, 8.0, 4.0)` + runtime reuse.
    let mut full_rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    full_rt.load_graph(isolated_bass.clone(), false);
    full_rt.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    let total_secs = tempo_map.duration_secs_between(0.0, 8.0) as f32;
    let (full_l, full_r) = full_rt.render_offline(total_secs);
    let full_drop_l = &full_l[intro_frames..];
    let full_drop_r = &full_r[intro_frames..];

    let mut win_rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    win_rt.load_graph(isolated_bass, false);
    win_rt.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    let (win_drop_l, win_drop_r) = win_rt.render_offline_window(4.0, 8.0, 4.0);
    assert!(
        win_drop_l.len().abs_diff(drop_frames) <= 8
            && win_drop_r.len().abs_diff(full_drop_r.len()) <= 8,
        "drop window len {} != {drop_frames}",
        win_drop_l.len()
    );
    // Every single beat `[4..5)`, `[5..6)`, `[6..7)`, `[7..8)` in `#drop` must have audible energy
    // matching the full render (proving pre-roll never overran past beat `4.0`!).
    let frames_per_drop_beat = drop_frames / 4;
    for beat_idx in 0..4 {
        let s = beat_idx * frames_per_drop_beat;
        let e = (s + frames_per_drop_beat)
            .min(win_drop_l.len())
            .min(full_drop_l.len());
        let win_rms = (win_drop_l[s..e]
            .iter()
            .map(|&v| f64::from(v) * f64::from(v))
            .sum::<f64>()
            / (e - s) as f64)
            .sqrt();
        let ref_rms = (full_drop_l[s..e]
            .iter()
            .map(|&v| f64::from(v) * f64::from(v))
            .sum::<f64>()
            / (e - s) as f64)
            .sqrt();
        assert!(
            win_rms > 0.01 && (20.0 * (win_rms / ref_rms).log10()).abs() < 0.75,
            "drop beat {} RMS mismatch: win={win_rms:.5} vs ref={ref_rms:.5}",
            4 + beat_idx
        );
    }

    // Reusing `win_rt` (whose `self.bpm` is now `120.0`) for `[0.0, 4.0)` must still read
    // `graph.bpm == 60.0` (`~133,084` frames, never `96,000` frames!).
    let (reused_intro_l, _) = win_rt.render_offline_window(0.0, 4.0, 0.0);
    assert!(
        reused_intro_l.len().abs_diff(intro_frames) <= 8,
        "reused AudioRuntime intro len {} != {intro_frames}",
        reused_intro_l.len()
    );

    // End-to-end `run_listening_session` on this variable-tempo song: verify `bass` `#drop` solo
    // matches `win_drop` LUFS and `spectrum.png` is non-empty.
    let mut ref_meter = tonalang::analysis::listening::BarMeter::new(SAMPLE_RATE_HZ, 120.0, 4.0);
    ref_meter.push(&win_drop_l, &win_drop_r);
    let expected_bass_drop_lufs = ref_meter.finish().span(1, 2).loudness_lufs();

    let out_dir = tempdir().expect("variable tempo solo tempdir");
    let outcome = run_listening_session(&ListenRequest {
        graph: &graph,
        title: "var_tempo_warm_solo",
        sample_rate: SAMPLE_RATE_HZ,
        window: None,
        out_dir: out_dir.path(),
    })
    .expect("run_listening_session on variable-tempo song");
    let drop_sec = &outcome.report.sections[1];
    let bass_level = drop_sec
        .levels
        .iter()
        .find(|p| p.part == "bass")
        .expect("bass level in #drop");
    let session_solo_lufs = bass_level.solo_lufs.expect("bass solo_lufs");
    assert!(
        (session_solo_lufs - expected_bass_drop_lufs).abs() < 0.35,
        "session #drop bass solo ({session_solo_lufs:.2} LUFS) != expected ({expected_bass_drop_lufs:.2} LUFS)"
    );
    let spec_meta = fs::metadata(out_dir.path().join("spectrum.png")).expect("spectrum.png exists");
    assert!(spec_meta.len() > 1_024);

    // Multi-loop decelerating ramp (`bpm 180 -> 90` over 1 bar = 1.8484 s/loop -> ~21.64 beats in 10 s):
    // upper-bound tiling + post-tiling `MasterTempoMap` must cover > 21 beats without running dry.
    let decel_script = concat!(
        "bpm: 180\n",
        "lead = PolySynth(waveform: #sine, cutoff: 3000hz)\n",
        "#loop_bar 1bar {\n",
        "    bpm 180 -> 90\n",
        "    lead [C4 E4 G4 C5]\n",
        "}\n",
        "song { #loop_bar }\n",
    );
    let decel_graph = compile(decel_script).graph.expect("compiled decel graph");
    let mut decel_rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    decel_rt.load_graph(decel_graph.clone(), false);
    let pre = MasterTempoMap::from_automations(decel_graph.bpm, &decel_rt.automations, 4.0);
    let untiled_beat = pre.beat_after_duration_secs(0.0, 10.0);
    let upper = 10.0 * (pre.max_bpm() / 60.0) + 4.0;
    decel_rt.ensure_events_cover_duration(upper);
    let post = MasterTempoMap::from_automations(decel_graph.bpm, &decel_rt.automations, upper);
    let reached_beat = post.beat_after_duration_secs(0.0, 10.0);
    assert!(
        reached_beat > untiled_beat + 2.0,
        "post-tiling 10s beat ({reached_beat:.3}) must exceed untiled ({untiled_beat:.3}) by > 2 beats"
    );
    let max_ev_beat = decel_rt
        .sorted_events
        .iter()
        .map(|ev| ev.time_in_beats)
        .fold(0.0_f64, f64::max);
    assert!(
        max_ev_beat >= reached_beat,
        "tiled events ({max_ev_beat:.2}) must cover reached_beat ({reached_beat:.2})"
    );
}
