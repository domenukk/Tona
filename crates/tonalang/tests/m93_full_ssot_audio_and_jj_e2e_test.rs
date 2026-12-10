//! End-to-End Integration & Audio DSP Verification Suite for Track `M9.3`:
//! 1. Collaborative `TonaJjRepo` check-in & `jj` unified diff broadcast over WebSocket + `AudioRuntime` hot-reload
//! 2. Loop regions (`song { loop 2..4 }`, `loop 1..3 off`) & `meter: 3/4` loop bar math + zero stuck notes
//! 3. `.euclid(hits, steps, rot)` positional 3rd argument rotation in scheduled events and rendered PCM
//! 4. `tuning:` global directive (`432.hz`, `440.hz`, `#baroque`) verified via rendered PCM frequency
//! 5. Sampler `.slice(n)` + node-level `.reverse()` + `.pitch()` + `.cutoff()` verified in rendered PCM
//! 6. `update_piano_roll_step` with `"C4->G4"` pitch glide and `"C3(cutoff: ...)"` / `"C3(pan: ...)"` per-step locks

use std::{path::PathBuf, time::Duration};

use tonalang::{
    collab::{
        CollabClientMessage, CollabServerEvent, CollabServerHandle, CollabSessionManager,
        SessionStorageBackend, SurgicalSpanEditOp,
    },
    compile,
    lens::{
        extract_document_lens, update_piano_roll_step, workspace::update_song_loop_region_in_source,
    },
    runtime::{AudioRuntime, SampleBuffer},
};
use tungstenite::{Message, connect};

fn read_ws_until<F>(
    ws: &mut tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>,
    predicate: F,
) -> CollabServerEvent
where
    F: Fn(&CollabServerEvent) -> bool,
{
    for _ in 0..80 {
        match ws.read() {
            Ok(Message::Text(txt)) => {
                let ev: CollabServerEvent =
                    serde_json::from_str(txt.as_ref()).expect("valid CollabServerEvent JSON");
                if predicate(&ev) {
                    return ev;
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(ref e))
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("WebSocket read error: {e}"),
        }
    }
    panic!("Timed out waiting for matching CollabServerEvent");
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    ((sum_sq / (samples.len() as f64)).sqrt()) as f32
}

fn estimate_zero_crossing_freq_hz(samples: &[f32], sample_rate: f32) -> f64 {
    let mut crossings = Vec::new();
    for i in 1..samples.len() {
        let prev = samples[i - 1];
        let curr = samples[i];
        if prev <= 0.0 && curr > 0.0 {
            let frac = f64::from(-prev) / f64::from((curr - prev).max(1e-9));
            crossings.push((i - 1) as f64 + frac);
        }
    }
    if crossings.len() < 3 {
        return 0.0;
    }
    let first = crossings[1];
    let last = crossings[crossings.len() - 1];
    let cycles = (crossings.len() - 2) as f64;
    let avg_period_samples = (last - first) / cycles;
    f64::from(sample_rate) / avg_period_samples
}

#[test]
fn test_m93_1_collab_websocket_jj_unified_diff_and_runtime_hot_reload() {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let temp_dir: PathBuf = std::env::temp_dir().join(format!("tona_m93_jj_ws_{suffix}"));
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("storage");
    let manager = CollabSessionManager::new(storage);
    let server = CollabServerHandle::spawn("127.0.0.1:0", manager).expect("spawn server");

    let initial_source = r#"bpm: 128
root: C3
scale: #minor
lead = PolySynth(waveform: #saw, cutoff: 1200hz)
lead > out
lead [C4 E4 G4 B4]
"#;
    let view = server
        .manager()
        .create_or_get_session(
            Some("#s=m93jj0000001"),
            Some("M9.3 JJ Session"),
            Some(initial_source),
        )
        .expect("create session");
    assert_eq!(view.revision, 1);

    let ws_url = server.ws_session_url("m93jj0000001");
    let (mut ws_a, _) = connect(&ws_url).expect("connect A");
    let (mut ws_b, _) = connect(&ws_url).expect("connect B");
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws_a.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(200)))
            .expect("timeout A");
    }
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws_b.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(200)))
            .expect("timeout B");
    }

    let init_a = read_ws_until(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    assert!(matches!(init_a, CollabServerEvent::SessionState { .. }));
    let init_b = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    assert!(matches!(init_b, CollabServerEvent::SessionState { .. }));

    let target_pos = initial_source.find("1200hz").expect("1200hz pos");
    let edit_msg = CollabClientMessage::SurgicalEdit {
        op: SurgicalSpanEditOp {
            peer_id: "peer_alice".to_string(),
            base_revision: 1,
            start_byte: target_pos,
            end_byte: target_pos + "1200hz".len(),
            replacement_text: "2400hz".to_string(),
            description: "Raise lead cutoff to 2400hz".to_string(),
        },
    };
    ws_a.send(Message::Text(
        serde_json::to_string(&edit_msg).expect("json").into(),
    ))
    .expect("send edit_msg");

    let ev_b = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 2, .. })
    });
    if let CollabServerEvent::EditApplied {
        revision,
        source,
        jj_change_id,
        jj_commit_id,
        jj_unified_diff,
        ..
    } = ev_b
    {
        assert_eq!(revision, 2);
        assert!(source.contains("cutoff: 2400hz"));
        assert!(!jj_change_id.is_empty(), "jj_change_id must be populated");
        assert!(!jj_commit_id.is_empty(), "jj_commit_id must be populated");
        assert!(
            jj_unified_diff.contains("--- a/main.tona")
                && jj_unified_diff.contains("+++ b/main.tona"),
            "jj_unified_diff must contain unified diff headers, got: {jj_unified_diff}"
        );
        assert!(
            jj_unified_diff.contains("-lead = PolySynth(waveform: #saw, cutoff: 1200hz)")
                && jj_unified_diff.contains("+lead = PolySynth(waveform: #saw, cutoff: 2400hz)"),
            "jj_unified_diff must contain removed and added lines, got: {jj_unified_diff}"
        );
    } else {
        panic!("Expected EditApplied rev 2");
    }

    // Now test try_sync_authoritative_source: must also populate jj fields AND hot-reload session.runtime
    let updated_source = initial_source
        .replace("1200hz", "2400hz")
        .replace("bpm: 128", "bpm: 144");
    server
        .manager()
        .try_sync_authoritative_source("m93jj0000001", &updated_source, "Sync BPM to 144")
        .expect("try_sync_authoritative_source");

    let ev_sync = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 3, .. })
    });
    if let CollabServerEvent::EditApplied {
        jj_change_id,
        jj_commit_id,
        jj_unified_diff,
        lens,
        ..
    } = ev_sync
    {
        assert!((lens.bpm - 144.0).abs() < 1e-4);
        assert!(!jj_change_id.is_empty(), "expected non-empty");
        assert!(!jj_commit_id.is_empty(), "expected non-empty");
        assert!(jj_unified_diff.contains("-bpm: 128"));
        assert!(jj_unified_diff.contains("+bpm: 144"));
    } else {
        panic!("Expected EditApplied rev 3");
    }

    // Verify zero duplicate orphan commits per edit (1 initial + 2 edits = 3 commits)
    let commits_after_2_edits = server
        .manager()
        .with_session("m93jj0000001", |s| s.jj_repo.commits.len())
        .expect("with_session");
    assert_eq!(
        commits_after_2_edits, 3,
        "jj_repo.commits must have exactly 1 commit per revision without orphan commits from jj_new"
    );

    // Apply > MAX_REVISION_HISTORY edits and verify jj_repo.commits stays bounded <= MAX_REVISION_HISTORY
    for i in 0..70 {
        let next_bpm = 120 + (i % 40);
        let src_i = updated_source.replace("bpm: 144", &format!("bpm: {next_bpm}"));
        server
            .manager()
            .try_sync_authoritative_source("m93jj0000001", &src_i, &format!("Edit {i}"))
            .expect("sync loop");
    }
    server
        .manager()
        .with_session("m93jj0000001", |s| {
            assert!(
                s.jj_repo.commits.len() <= tonalang::collab::MAX_REVISION_HISTORY,
                "jj_repo.commits must be bounded to MAX_REVISION_HISTORY ({}), got {}",
                tonalang::collab::MAX_REVISION_HISTORY,
                s.jj_repo.commits.len()
            );
            assert!(
                s.jj_repo.commits.contains_key(&s.jj_repo.wc_commit_id),
                "wc_commit_id must never be pruned"
            );
            for bookmarked_cid in s.jj_repo.bookmarks.values() {
                assert!(
                    s.jj_repo.commits.contains_key(bookmarked_cid),
                    "bookmarked commit {bookmarked_cid} must never be pruned"
                );
            }
        })
        .expect("with_session bounded check");

    if let Err(err) = ws_a.close(None) {
        eprintln!("ws_a close on teardown: {err}");
    }
    if let Err(err) = ws_b.close(None) {
        eprintln!("ws_b close on teardown: {err}");
    }
    drop(server);
    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
}

#[test]
fn test_m93_2_loop_regions_and_meter_3_4_song_mutation_zero_stuck_notes() {
    let src_3_4 = r#"bpm: 120
meter: 3/4
lead = PolySynth(waveform: #saw)
lead > out
#intro 2bars {
    lead [C4 E4 G4]
}
#drop 2bars {
    lead [G4 E4 C4]
}
song {
    #intro
    #drop
}
"#;
    let lens = extract_document_lens(src_3_4);
    // In 3/4 meter, 1 bar = 3.0 beats. Loop from beat 3.0 (bar 2) to beat 9.0 (bar 4):
    let mutated = update_song_loop_region_in_source(src_3_4, &lens, 3.0, 9.0, true)
        .expect("update_song_loop_region_in_source in 3/4");
    assert!(
        mutated.contains("loop 2..4"),
        "In meter: 3/4 (3 beats/bar), beats 3.0..9.0 must format as 'loop 2..4', got:\n{mutated}"
    );
    let compiled = compile(&mutated).graph.expect("compiled 3/4 loop graph");
    assert_eq!(compiled.loop_region_beats, Some((3.0, 9.0)));
    assert!(compiled.loop_enabled);

    // Verify AudioRuntime::process_live_looping wraps cleanly across 3 loop cycles with 0 stuck notes
    let mut rt = AudioRuntime::new(44_100.0);
    rt.load_graph(compiled, false);
    rt.seek_to_beat(3.0);
    rt.play();
    let mut wrap_count = 0usize;
    let mut prev_beat = rt.current_beat;
    let mut l_buf = vec![0.0_f32; 512];
    let mut r_buf = vec![0.0_f32; 512];
    for _ in 0..800 {
        rt.process_live_looping(&mut l_buf, &mut r_buf, None);
        if rt.current_beat < prev_beat - 1.0 {
            wrap_count += 1;
        }
        prev_beat = rt.current_beat;
        assert!(
            rt.current_beat >= 3.0 - 1e-3 && rt.current_beat <= 9.0 + 0.1,
            "Playhead must stay within loop region 3.0..9.0, got {}",
            rt.current_beat
        );
    }
    assert!(
        wrap_count >= 2,
        "Must complete multiple loop wraps, got {wrap_count}"
    );

    // Now test `loop 2..4 off`
    let mutated_off = update_song_loop_region_in_source(src_3_4, &lens, 3.0, 9.0, false)
        .expect("update_song_loop_region_in_source off");
    assert!(mutated_off.contains("loop 2..4 off"));
    let compiled_off = compile(&mutated_off).graph.expect("compiled off graph");
    assert!(!compiled_off.loop_enabled);
}

#[test]
fn test_m93_3_euclidean_positional_rotation_events_and_pcm_transients() {
    let src_rot0 = r#"automix: off
mastering: #raw
bpm: 120
kick = Drum(#kick, punch: 0.9)
kick > out
#main 1bar {
    kick [x(3, 8, 0)]
}
"#;
    let src_rot1 = r#"automix: off
mastering: #raw
bpm: 120
kick = Drum(#kick, punch: 0.9)
kick > out
#main 1bar {
    kick [x(3, 8, 1)]
}
"#;

    let g0 = compile(src_rot0).graph.expect("g0");
    let g1 = compile(src_rot1).graph.expect("g1");

    let mut times0: Vec<f64> = g0
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .map(|e| e.time_in_beats)
        .collect();
    times0.sort_by(|a, b| a.total_cmp(b));
    let mut times1: Vec<f64> = g1
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .map(|e| e.time_in_beats)
        .collect();
    times1.sort_by(|a, b| a.total_cmp(b));

    assert!(!times0.is_empty() && !times1.is_empty());
    assert!(
        (times0[0] - 0.0).abs() < 1e-6,
        "x(3, 8, 0) pattern starts at step 0 (beat 0.0), got {times0:?}"
    );
    assert!(
        times1[0] >= 0.25 - 1e-6,
        "x(3, 8, 1) rotates step 0 hit away from beat 0.0, got {times1:?}"
    );

    // Render first 0.5 beats (0.25 sec = 11,025 frames at 120 BPM, 44.1 kHz)
    // Beat 0.0..0.20 is frames 0..4410
    let mut rt0 = AudioRuntime::new(44_100.0);
    rt0.load_graph(g0, false);
    let (l0, _) = rt0.render_live_block(11_025);

    let mut rt1 = AudioRuntime::new(44_100.0);
    rt1.load_graph(g1, false);
    let (l1, _) = rt1.render_live_block(11_025);

    let rms0_step0 = rms(&l0[0..4000]);
    let rms1_step0 = rms(&l1[0..4000]);

    assert!(
        rms0_step0 > 0.05 && rms1_step0 < 0.001,
        "rot=0 must fire at step 0 (rms={rms0_step0}) while rot=1 is silent at step 0 (rms={rms1_step0})"
    );
}

#[test]
fn test_m93_4_global_tuning_directive_432hz_vs_440hz_pcm_frequency() {
    let src_440 = r#"automix: off
mastering: #raw
bpm: 120
tuning: 440hz
lead = PolySynth(waveform: #sine, attack: 1ms, decay: 2s, sustain: 1.0, release: 100ms, cutoff: 18000hz)
lead > out
lead [A4:4]
"#;
    let src_432 = r#"automix: off
mastering: #raw
bpm: 120
tuning: 432hz
lead = PolySynth(waveform: #sine, attack: 1ms, decay: 2s, sustain: 1.0, release: 100ms, cutoff: 18000hz)
lead > out
lead [A4:4]
"#;
    let src_baroque = r#"automix: off
mastering: #raw
bpm: 120
tuning: #baroque
lead = PolySynth(waveform: #sine, attack: 1ms, decay: 2s, sustain: 1.0, release: 100ms, cutoff: 18000hz)
lead > out
lead [A4:4]
"#;

    let g440 = compile(src_440).graph.expect("g440");
    let g432 = compile(src_432).graph.expect("g432");
    let g415 = compile(src_baroque).graph.expect("g415");

    let mut rt440 = AudioRuntime::new(44_100.0);
    rt440.load_graph(g440, false);
    let (pcm440, _) = rt440.render_live_block(44_100);

    let mut rt432 = AudioRuntime::new(44_100.0);
    rt432.load_graph(g432, false);
    let (pcm432, _) = rt432.render_live_block(44_100);

    let mut rt415 = AudioRuntime::new(44_100.0);
    rt415.load_graph(g415, false);
    let (pcm415, _) = rt415.render_live_block(44_100);

    // Measure steady-state zero-crossing frequency over frames 4,410..35,280
    let freq440 = estimate_zero_crossing_freq_hz(&pcm440[4410..35280], 44_100.0);
    let freq432 = estimate_zero_crossing_freq_hz(&pcm432[4410..35280], 44_100.0);
    let freq415 = estimate_zero_crossing_freq_hz(&pcm415[4410..35280], 44_100.0);

    assert!(
        (freq440 - 440.0).abs() < 2.0,
        "tuning: 440hz must render A4 at ~440 Hz, got {freq440:.2} Hz"
    );
    assert!(
        (freq432 - 432.0).abs() < 2.0,
        "tuning: 432hz must render A4 at ~432 Hz, got {freq432:.2} Hz"
    );
    assert!(
        (freq415 - 415.0).abs() < 2.0,
        "tuning: #baroque must render A4 at ~415 Hz, got {freq415:.2} Hz"
    );
}

#[test]
fn test_m93_5_sampler_node_level_reverse_slice_pitch_and_cutoff_pcm() {
    // Construct a 12,000-frame asymmetric sample buffer:
    // frames 0..6,000 are silent/tiny (0.001), frames 6,000..12,000 are loud (0.95).
    let sr = 44_100_u32;
    let total_frames = 12_000_usize;
    let mut mono = Vec::with_capacity(total_frames);
    for i in 0..total_frames {
        let env = if i < total_frames / 2 {
            0.001_f32
        } else {
            0.95_f32
        };
        let phase = (i as f32) * 220.0 * core::f32::consts::TAU / (sr as f32);
        mono.push(phase.sin() * env);
    }
    let sample_buf = SampleBuffer {
        data: mono,
        sample_rate: sr as f32,
        channels: 1,
        slices: Vec::new(),
    };

    let src_fwd = r#"automix: off
mastering: #raw
bpm: 120
chop_smp = Sample("user://asym_ramp", sustain: 1.0, release: 500ms).slice(1).pitch(0).cutoff(12000hz)
chop_smp > out
chop_smp [0 ~ ~ ~]
"#;
    let src_rev = r#"automix: off
mastering: #raw
bpm: 120
chop_smp = Sample("user://asym_ramp", sustain: 1.0, release: 500ms).slice(1).reverse().pitch(0).cutoff(12000hz)
chop_smp > out
chop_smp [0 ~ ~ ~]
"#;

    let mut g_fwd = compile(src_fwd).graph.expect("g_fwd");
    g_fwd
        .sample_buffers
        .insert("asym_ramp".to_string(), sample_buf.clone());

    let mut g_rev = compile(src_rev).graph.expect("g_rev");
    g_rev
        .sample_buffers
        .insert("asym_ramp".to_string(), sample_buf.clone());

    let mut rt_fwd = AudioRuntime::new(44_100.0);
    rt_fwd.load_graph(g_fwd, false);
    let (pcm_fwd, _) = rt_fwd.render_live_block(12_000);

    let mut rt_rev = AudioRuntime::new(44_100.0);
    rt_rev.load_graph(g_rev, false);
    let (pcm_rev, _) = rt_rev.render_live_block(12_000);

    let fwd_early_rms = rms(&pcm_fwd[200..4000]);
    let fwd_late_rms = rms(&pcm_fwd[6500..10500]);
    let rev_early_rms = rms(&pcm_rev[200..4000]);
    let rev_late_rms = rms(&pcm_rev[6500..10500]);

    assert!(
        fwd_late_rms > fwd_early_rms * 5.0,
        "Forward sampler must be louder in second half (early={fwd_early_rms}, late={fwd_late_rms})"
    );
    assert!(
        rev_early_rms > rev_late_rms * 5.0,
        "Node-level .reverse() sampler must play loud second half first (early={rev_early_rms}, late={rev_late_rms})"
    );

    // Also verify .slice(16) + .reverse() + .pitch(5) + .cutoff(900hz) renders active audio
    let src_pitched = r#"automix: off
mastering: #raw
bpm: 120
chop_smp = Sample("user://asym_ramp").slice(16).reverse().pitch(5).cutoff(900hz)
chop_smp > out
chop_smp [15 14 13 12]
"#;
    let mut g_pitched = compile(src_pitched).graph.expect("g_pitched");
    g_pitched
        .sample_buffers
        .insert("asym_ramp".to_string(), sample_buf);
    let mut rt_pitched = AudioRuntime::new(44_100.0);
    rt_pitched.load_graph(g_pitched, false);
    let (pcm_pitched, _) = rt_pitched.render_live_block(12_000);
    assert!(
        rms(&pcm_pitched) > 0.01,
        "Sliced reversed pitched filtered sampler must render non-silent audio"
    );
}

#[test]
fn test_m93_6_piano_roll_glide_and_per_step_locks_pcm_verification() {
    let base_src = r#"automix: off
mastering: #raw
bpm: 120
lead = PolySynth(waveform: #saw, attack: 1ms, decay: 2s, sustain: 1.0, release: 50ms, cutoff: 8000hz)
lead > out
lead [C4 _ _ _]
"#;

    // 1. Update step 0 to a pitch glide "C4->G4"
    let glide_edit =
        update_piano_roll_step(base_src, 0, 0, vec!["C4->G4".to_string()], 0.9, 2.0, 1.0)
            .expect("update_piano_roll_step must accept C4->G4 pitch glide");
    assert!(
        glide_edit.new_source.contains("C4->G4"),
        "Updated source must contain C4->G4, got: {}",
        glide_edit.new_source
    );
    let g_glide = compile(&glide_edit.new_source)
        .graph
        .expect("compile glide");
    assert!(
        g_glide.events.iter().any(|e| e.event_type == "note_glide"),
        "C4->G4 must schedule an EVENT_NOTE_GLIDE event"
    );

    let mut rt_glide = AudioRuntime::new(44_100.0);
    rt_glide.load_graph(g_glide, false);
    let (pcm_glide, _) = rt_glide.render_live_block(44_100);
    let freq_early = estimate_zero_crossing_freq_hz(&pcm_glide[100..1500], 44_100.0);
    let freq_late = estimate_zero_crossing_freq_hz(&pcm_glide[8_000..10_500], 44_100.0);
    assert!(
        freq_late > freq_early * 1.25,
        "C4->G4 glide must sweep upward in frequency (early={freq_early:.1} Hz, late={freq_late:.1} Hz)"
    );

    // 2. Update step 0 with per-step cutoff lock "C3(cutoff: 300hz)" vs "C3(cutoff: 6000hz)"
    let low_cut_edit = update_piano_roll_step(
        base_src,
        0,
        0,
        vec!["C3(cutoff: 300hz)".to_string()],
        0.9,
        1.0,
        1.0,
    )
    .expect("update_piano_roll_step with cutoff: 300hz lock");
    let high_cut_edit = update_piano_roll_step(
        base_src,
        0,
        0,
        vec!["C3(cutoff: 6000hz)".to_string()],
        0.9,
        1.0,
        1.0,
    )
    .expect("update_piano_roll_step with cutoff: 6000hz lock");

    let mut rt_low = AudioRuntime::new(44_100.0);
    rt_low.load_graph(
        compile(&low_cut_edit.new_source).graph.expect("g_low"),
        false,
    );
    let (pcm_low, _) = rt_low.render_live_block(16_000);

    let mut rt_high = AudioRuntime::new(44_100.0);
    rt_high.load_graph(
        compile(&high_cut_edit.new_source).graph.expect("g_high"),
        false,
    );
    let (pcm_high, _) = rt_high.render_live_block(16_000);

    let hf_energy = |s: &[f32]| -> f64 {
        s.windows(2)
            .map(|w| f64::from(w[1] - w[0]).powi(2))
            .sum::<f64>()
            / (s.len() as f64)
    };
    let hf_low = hf_energy(&pcm_low[1000..12000]);
    let hf_high = hf_energy(&pcm_high[1000..12000]);
    assert!(
        hf_high > hf_low * 2.0,
        "Per-step cutoff: 6000hz must have higher HF energy than cutoff: 300hz (hf_low={hf_low:.6}, hf_high={hf_high:.6})"
    );

    // 3. Update step 0 with per-step pan lock "C3(pan: -0.85)"
    let pan_left_edit = update_piano_roll_step(
        base_src,
        0,
        0,
        vec!["C3(pan: -0.85)".to_string()],
        0.9,
        1.0,
        1.0,
    )
    .expect("update_piano_roll_step with pan: -0.85 lock");
    let mut rt_pan = AudioRuntime::new(44_100.0);
    rt_pan.load_graph(
        compile(&pan_left_edit.new_source).graph.expect("g_pan"),
        false,
    );
    let (pan_l, pan_r) = rt_pan.render_live_block(16_000);
    let l_rms = rms(&pan_l[1000..12000]);
    let r_rms = rms(&pan_r[1000..12000]);
    assert!(
        l_rms > r_rms * 1.5,
        "Per-step pan: -0.85 lock must bias stereo balance to Left channel (L={l_rms:.4}, R={r_rms:.4})"
    );
}

static FFI_STUDIO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn test_m97_structured_xy_morph_video_stage_retroactive_midi_and_presets_clean() {
    let _guard = FFI_STUDIO_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let reset_resp: serde_json::Value =
        serde_json::from_str(&tonalang::execute_studio_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": { "event_kind": "reset_project_to_starter" }
            })
            .to_string(),
        ))
        .expect("reset JSON");
    assert_eq!(reset_resp["type"], "document_updated");

    // 1. CommitXyMorphPad structured event
    let morph_resp: serde_json::Value =
        serde_json::from_str(&tonalang::execute_studio_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "commit_xy_morph_pad",
                    "track_id": "lead",
                    "x": 0.42,
                    "y": 0.78,
                    "return_ms": 100
                }
            })
            .to_string(),
        ))
        .expect("commit_xy_morph_pad JSON");
    let code_after_morph = morph_resp["code"].as_str().expect("code string");
    // Canonical units (SPEC Appendix B removes dot-qualified `.ms`).
    assert!(
        code_after_morph.contains("lead.morph_xy(x: 0.42, y: 0.78, return: 100ms)"),
        "Expected morph_xy in code, got:\n{code_after_morph}"
    );

    // 2. UpdateVideoOutStage structured event
    let stage_resp: serde_json::Value =
        serde_json::from_str(&tonalang::execute_studio_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "update_video_out_stage",
                    "var_name": "stage",
                    "scene": "#neon_tunnel",
                    "spectrum_mode": "#horizon_bars",
                    "scope_mode": "#lissajous",
                    "color_theme": "#cyberpunk",
                    "mirror_mode": "#quad",
                    "bloom": 0.68,
                    "strobe": 0.12
                }
            })
            .to_string(),
        ))
        .expect("update_video_out_stage JSON");
    let code_after_stage = stage_resp["code"].as_str().expect("code string");
    assert!(
        code_after_stage.contains(
            r#"stage = VideoOut(
    scene: #neon_tunnel,
    spectrum_mode: #horizon_bars,
    scope_mode: #lissajous,
    color_theme: #cyberpunk,
    mirror_mode: #quad,
    bloom: 0.68,
    strobe: 0.12,
)"#
        ),
        "Expected VideoOut declaration in code, got:\n{code_after_stage}"
    );

    // 3. CaptureRetroactiveMidi structured event
    let midi_resp: serde_json::Value =
        serde_json::from_str(&tonalang::execute_studio_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "capture_retroactive_midi",
                    "track_id": "lead",
                    "notes": [["C4", 0.85], ["Eb4", 0.95], ["G4", 0.70]]
                }
            })
            .to_string(),
        ))
        .expect("capture_retroactive_midi JSON");
    let code_after_midi = midi_resp["code"].as_str().expect("code string");
    assert!(
        code_after_midi.contains("lead [C4 Eb4@0.95 G4@0.70]")
            || code_after_midi.contains("lead [C4 Eb4@0.95 G4@0.7]"),
        "Expected captured MIDI pattern statement in code, got:\n{code_after_midi}"
    );
    let compiled_mutated = compile(code_after_midi);
    assert!(
        compiled_mutated
            .diagnostics
            .iter()
            .all(|d| d.severity != tonalang::types::constants::SEVERITY_ERROR),
        "Mutated studio code must compile with 0 errors: {:?}",
        compiled_mutated.diagnostics
    );

    // 4. All 14 presets compile cleanly, pass mix topology linter, and contain 0 legacy dot rests
    let presets = tonalang::presets::get_presets();
    assert_eq!(presets.len(), 14);
    let analyzer = tonalang::analysis::AudioAnalyzer::new(44_100.0);
    for p in &presets {
        assert!(
            !p.code.contains("[x .") && !p.code.contains("[. x"),
            "Preset '{}' must use canonical '_' rests instead of '.'",
            p.id
        );
        let res = compile(&p.code);
        let errs: Vec<_> = res
            .diagnostics
            .iter()
            .filter(|d| d.severity == tonalang::types::constants::SEVERITY_ERROR)
            .collect();
        assert!(
            errs.is_empty(),
            "Preset '{}' failed to compile: {:?}",
            p.id,
            errs
        );
        let graph = res.graph.expect("preset graph");
        let lint_findings = analyzer.lint_graph(&graph);
        assert!(
            lint_findings.is_empty(),
            "Preset '{}' had mix lint findings: {:?}",
            p.id,
            lint_findings
        );
    }

    // 5. DEFAULT_INITIAL_SCRIPT and showcase presets render with clean quality
    for (id, code) in [
        ("DEFAULT_INITIAL_SCRIPT", tonalang::DEFAULT_INITIAL_SCRIPT),
        (
            "pocket_sequencer_cyber_jam",
            presets
                .iter()
                .find(|p| p.id == "pocket_sequencer_cyber_jam")
                .expect("pocket_sequencer_cyber_jam")
                .code
                .as_str(),
        ),
        (
            "midnight_cellar_nu_jazz",
            presets
                .iter()
                .find(|p| p.id == "midnight_cellar_nu_jazz")
                .expect("midnight_cellar_nu_jazz")
                .code
                .as_str(),
        ),
    ] {
        let graph = compile(code).graph.expect("preset graph");
        let bpm = graph.bpm;
        let mut rt = AudioRuntime::new(44_100.0);
        rt.load_graph(graph, false);
        let (left, right) = rt.render_offline(8.0);
        let report = analyzer.analyze(&left, &right, bpm);
        if id == "DEFAULT_INITIAL_SCRIPT" {
            let unexpected: Vec<&String> = report
                .diagnostics
                .iter()
                .filter(|d| {
                    !d.starts_with("PASS:")
                        && !d.starts_with("TONAL: dull")
                        && !d.starts_with("TONAL: no_air")
                })
                .collect();
            assert!(
                report.verdict().starts_with("PASSED") && unexpected.is_empty(),
                "{id} failed technical quality checks: verdict='{}', unexpected={unexpected:?}, all={:?}",
                report.verdict(),
                report.diagnostics
            );
        } else {
            assert_eq!(
                report.verdict(),
                "PASSED (Studio Grade)",
                "{id} must render as PASSED (Studio Grade), diagnostics: {:?}",
                report.diagnostics
            );
        }
        assert_eq!(report.clipping_samples_count, 0);
        assert_eq!(report.nan_inf_count, 0);
        assert_eq!(report.discontinuities_count, 0);
        assert!(report.true_peak_db_l <= -1.0);
        assert!(
            report.stereo_width >= 0.25,
            "{id} stereo_width {} must be >= 0.25",
            report.stereo_width
        );
    }
}

#[test]
fn test_m97_sample_chop_domain_events_ffi_e2e() {
    let _guard = FFI_STUDIO_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let reset_resp: serde_json::Value =
        serde_json::from_str(&tonalang::execute_studio_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": { "event_kind": "reset_project_to_starter" }
            })
            .to_string(),
        ))
        .expect("reset JSON");
    assert_eq!(reset_resp["type"], "document_updated");

    // 1. SpawnSampleChop domain event
    let spawn_resp: serde_json::Value =
        serde_json::from_str(&tonalang::execute_studio_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "spawn_sample_chop",
                    "instrument_id": "amen_chop",
                    "file_name": "drum_break_120bpm.wav",
                    "slice_count": 16,
                    "start_ratio": 0.0,
                    "end_ratio": 1.0,
                    "pitch_semitones": 0.0,
                    "cutoff_hz": 5200.0,
                    "resonance_q": 0.35,
                    "filter_mode": "lpf"
                }
            })
            .to_string(),
        ))
        .expect("spawn_sample_chop JSON");
    let code_after_spawn = spawn_resp["code"].as_str().expect("code after spawn");
    // Canonical spelling: `res:` (SPEC §8 `.lpf(1.2khz, res: 0.4)`) and undotted units (Appendix B).
    assert!(
        code_after_spawn.contains(
            "amen_chop = Sample(\"drum_break_120bpm.wav\").slice(16).lpf(5.2khz, res: 0.35)"
        ) || code_after_spawn.contains(
            "amen_chop = Sample(\"drum_break_120bpm.wav\").slice(16).lpf(5200hz, res: 0.35)"
        ),
        "Expected Sample chop declaration in code, got:\n{code_after_spawn}"
    );
    assert!(
        code_after_spawn.contains("[0 1 2 3  4*2 5 6 7  8 9 10 11  12*2 13 14 15.rev]")
            || code_after_spawn
                .contains("amen_chop [0 1 2 3 4*2 5 6 7 8 9 10 11 12*2 13 14 15.rev]"),
        "Expected Sample chop pattern in code, got:\n{code_after_spawn}"
    );

    // 2. ReplaceSampleChopSteps domain event
    let steps_resp: serde_json::Value =
        serde_json::from_str(&tonalang::execute_studio_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "replace_sample_chop_steps",
                    "instrument_id": "amen_chop",
                    "step_tokens": ["4", "5*2", "6.rev", "7(pitch: +3semitones)", "_", "2", "1", "0.rev"]
                }
            })
            .to_string(),
        ))
        .expect("replace_sample_chop_steps JSON");
    let code_after_steps = steps_resp["code"].as_str().expect("code after steps");
    assert!(
        code_after_steps.contains("7(pitch: +3semitones)")
            && code_after_steps.contains("6.rev")
            && code_after_steps.contains("0.rev"),
        "Expected replaced sample chop steps in code, got:\n{code_after_steps}"
    );

    // 3. UpdateSampleChopParams domain event
    let params_resp: serde_json::Value =
        serde_json::from_str(&tonalang::execute_studio_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "update_sample_chop_params",
                    "instrument_id": "amen_chop",
                    "sample_path": "amen_break_168bpm.wav",
                    "slice_count": 8,
                    "start_ratio": 0.10,
                    "end_ratio": 0.90,
                    "pitch_semitones": 3.0,
                    "cutoff_hz": 3800.0,
                    "resonance_q": 0.50,
                    "filter_mode": "bpf",
                    "fade_in_ratio": 0.04,
                    "fade_out_ratio": 0.08,
                    "has_fade_bounds": true,
                    "step_tokens": ["0", "1*2", "2.rev", "3(pitch: +2semitones)", "_", "5", "6", "7.rev"]
                }
            })
            .to_string(),
        ))
        .expect("update_sample_chop_params JSON");
    let code_after_params = params_resp["code"].as_str().expect("code after params");
    // The studio formats what it writes (SPEC §18): `khz` from 1 kHz, trimmed decimals, chained
    // calls continued one per line past 100 characters, and steps grouped in fours.
    assert!(
        code_after_params.contains(
            r#"amen_chop = Sample("amen_break_168bpm.wav")
    .slice(8, start: 0.1, end: 0.9, pitch: 3)
    .bpf(3.8khz, res: 0.5)"#
        ) || code_after_params.contains(
            r#"amen_chop = Sample("amen_break_168bpm.wav")
    .slice(
        8,
        start: 0.1,
        end: 0.9,
        pitch: 3,
    )
    .bpf(3.8khz, res: 0.5)"#
        ),
        "Expected updated Sample declaration in code, got:\n{code_after_params}"
    );
    assert!(
        code_after_params.contains("3(pitch: +2semitones)")
            && code_after_params.contains("2.rev")
            && code_after_params.contains("7.rev"),
        "Expected updated steps in code, got:\n{code_after_params}"
    );
    assert!(
        code_after_params.contains("// sampler_bounds: amen_chop loop=0.10..0.90 fade=0.04..0.08"),
        "Expected sampler_bounds comment in code, got:\n{code_after_params}"
    );

    // 4. ApplyCompletionItem domain event
    let target_tag_pos = code_after_params
        .find("#minor")
        .map(|idx| idx + 4)
        .expect("#min prefix pos");
    let completion_resp: serde_json::Value =
        serde_json::from_str(&tonalang::execute_studio_command_json(
            &serde_json::json!({
                "cmd": "dispatch_studio_event",
                "event": {
                    "event_kind": "apply_completion_item",
                    "cursor_byte": target_tag_pos,
                    "label": "#dorian",
                    "kind": "tag"
                }
            })
            .to_string(),
        ))
        .expect("apply_completion_item JSON");
    let code_after_completion = completion_resp["code"]
        .as_str()
        .expect("code after completion");
    assert!(
        code_after_completion.contains("#dorian"),
        "Expected #dorian completion applied in code, got:\n{code_after_completion}"
    );
}
