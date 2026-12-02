//! `M40.8` `WasmStudioWorker` 24-track / 64-bar single-pass batched multi-clip mutation
//! (`move`, `trim`, `paste_selection`, `delete_selection`, `consolidate_selection`), single-step
//! `jj_undo` atomicity, and `< 25 ms` per-event release latency test suite.

use std::time::Instant;

use serde_json::json;
use tona_studio_wasm::{BridgeCommandRequest, WasmStudioWorker};

const PROJECT_ID: &str = "m40_8_perf_session";
const RELEASE_BUDGET_MS: f64 = 25.0;
const DEBUG_BUDGET_MS: f64 = 350.0;

const fn active_budget_ms() -> f64 {
    if cfg!(debug_assertions) {
        DEBUG_BUDGET_MS
    } else {
        RELEASE_BUDGET_MS
    }
}

fn build_24_track_64_bar_script() -> String {
    let mut lines = vec![String::from(
        r#"bpm: 128
meter: 4/4
root: C3
scale: #minor
"#,
    )];
    for idx in 0..8_usize {
        lines.push(format!(
            "drum_{idx:02} = Drum(#kick, decay: {}ms).compress(ratio: 4)",
            180 + idx * 12
        ));
    }
    for idx in 0..16_usize {
        let cutoff = 640 + idx * 120;
        lines.push(format!(
            "syn_{idx:02} = Saw(cutoff: {cutoff}hz, res: 0.22).lpf(cutoff: {}hz).reverb(mix: 0.12)",
            cutoff + 320
        ));
    }
    lines.push(String::from("\nmix {"));
    for idx in 0..8_usize {
        lines.push(format!("    drum_{idx:02}  -6db"));
    }
    for idx in 0..16_usize {
        lines.push(format!("    syn_{idx:02}   -8db"));
    }
    lines.push(String::from("    master   0db\n}"));

    let sections = [
        ("intro", 8_u32),
        ("build", 8),
        ("drop_a", 16),
        ("break_a", 8),
        ("drop_b", 16),
        ("outro", 8),
    ];
    for (sec, bars) in sections {
        lines.push(format!("\n#{sec} {bars}bars {{"));
        for idx in 0..8_usize {
            lines.push(format!(
                "    drum_{idx:02}  [x _ _ _  x _ _ _  x _ _ _  x _ _ _]"
            ));
        }
        for idx in 0..16_usize {
            lines.push(format!("    syn_{idx:02}   [C3 _ Eb3 _  G3 _ Bb3 _]"));
        }
        lines.push(String::from("}"));
    }
    lines.push(String::from(
        r#"
song {
    loop 1..65"#,
    ));
    for (sec, _) in sections {
        lines.push(format!("    #{sec}"));
    }
    lines.push(String::from("    syn_00  1  _       dur: 64bars"));
    for step in 0..6_u32 {
        let start_bar = 5 + step * 4;
        lines.push(format!(
            "    syn_00  {start_bar}  #build  dur: 4bars  name: \"batch_seg_{step}\""
        ));
    }
    lines.push(String::from("}\n"));
    tonalang::format_script(&lines.join("\n"))
}

fn dispatch(worker: &mut WasmStudioWorker, event: serde_json::Value) -> (serde_json::Value, bool) {
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(event),
            ..BridgeCommandRequest::default()
        },
        PROJECT_ID,
    )
}

fn record_budget(violations: &mut Vec<String>, label: &str, ms: f64) {
    let budget = active_budget_ms();
    eprintln!("[M40.8 WasmStudioWorker] {label}: {ms:.2} ms (budget < {budget:.1} ms)");
    if ms >= budget {
        violations.push(format!(
            "{label} took {ms:.2} ms, exceeding budget {budget:.1} ms (release SLA < {RELEASE_BUDGET_MS:.1} ms)"
        ));
    }
}

fn record_median_budget(violations: &mut Vec<String>, label: &str, mut samples: [f64; 3]) {
    let raw = samples;
    samples.sort_by(f64::total_cmp);
    let median_ms = samples[1];
    let budget = active_budget_ms();
    eprintln!(
        "[M40.8 WasmStudioWorker] {label}: {median_ms:.2} ms median (trials=[{:.2}, {:.2}, {:.2}] ms, budget < {budget:.1} ms)",
        raw[0], raw[1], raw[2]
    );
    if median_ms >= budget {
        violations.push(format!(
            "{label} median took {median_ms:.2} ms (trials={raw:?}), exceeding budget {budget:.1} ms (release SLA < {RELEASE_BUDGET_MS:.1} ms)"
        ));
    }
}

#[test]
fn m40_8_wasm_worker_24_track_64_bar_batched_move_trim_delete_and_atomic_undo() {
    let mut violations = Vec::new();
    let mut worker = WasmStudioWorker::for_project(PROJECT_ID);
    let initial = build_24_track_64_bar_script();
    let t_load = Instant::now();
    let (load_resp, loaded) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(initial),
            ..BridgeCommandRequest::default()
        },
        PROJECT_ID,
    );
    eprintln!(
        "[M40.8 WasmStudioWorker] bootstrap load_script: {:.2} ms",
        t_load.elapsed().as_secs_f64() * 1_000.0
    );
    assert!(loaded);
    drop(load_resp);
    let baseline_compiled = tonalang::lens::compile_cached_arc(&worker.core.state().code_text);
    assert!(
        baseline_compiled.graph.is_some(),
        "24-track / 64-bar baseline must compile cleanly without errors: {:?}",
        baseline_compiled.diagnostics
    );

    // 1. Batched 6-clip ADJACENT move across 3 distinct uncached bar shifts (+4, +8, +12 bars,
    // each overlapping pre-move sibling spans!) + single-step atomic jj_undo on every trial.
    let before_move = worker.core.state().code_text.clone();
    let move_base_bars = [9_u32, 13, 17];
    let mut move_trials = [0.0_f64; 3];
    for (trial_idx, base_bar) in move_base_bars.into_iter().enumerate() {
        let move_ops: Vec<serde_json::Value> = (0..6_u32)
            .map(|i| {
                json!({
                    "kind": "move",
                    "track_id": "syn_00",
                    "clip_id": format!("batch_seg_{i}"),
                    "new_start_bar": f64::from(base_bar + i * 4),
                })
            })
            .collect();
        let t_move = Instant::now();
        let (move_resp, move_mut) = dispatch(
            &mut worker,
            json!({
                "event_kind": "batch_clip_mutations",
                "mutations": move_ops,
            }),
        );
        move_trials[trial_idx] = t_move.elapsed().as_secs_f64() * 1_000.0;
        assert!(move_mut, "batch_clip_mutations move must mutate source");
        let after_move = move_resp["source"].as_str().expect("source after move");
        for i in 0..6_u32 {
            assert!(
                after_move.contains(&format!("\"batch_seg_{i}\"")),
                "adjacent batch move clobbered batch_seg_{i}:\n{after_move}"
            );
        }
        let expected_last = format!("{}", base_bar + 20);
        assert!(after_move.contains(&expected_last) && after_move.contains("\"batch_seg_5\""));
        drop(move_resp);

        let (undo_resp, undo_mut) = dispatch(&mut worker, json!({ "event_kind": "jj_undo" }));
        assert!(undo_mut);
        assert_eq!(
            undo_resp["source"].as_str().expect("source after undo"),
            before_move
        );
        drop(undo_resp);
    }
    record_median_budget(
        &mut violations,
        "WasmStudioWorker batch_clip_mutations(6 adjacent moves)",
        move_trials,
    );

    // 2. Batched 6-clip trim across 3 distinct uncached lengths (2.0, 2.5, 3.0 bars), keeping 3.0 bars.
    let trim_lengths = [2.0_f64, 2.5, 3.0];
    let mut trim_trials = [0.0_f64; 3];
    for (trial_idx, len_bars) in trim_lengths.into_iter().enumerate() {
        let trim_ops: Vec<serde_json::Value> = (0..6_u32)
            .map(|i| {
                json!({
                    "kind": "trim",
                    "track_id": "syn_00",
                    "clip_id": format!("batch_seg_{i}"),
                    "new_start_bar": f64::from(5 + i * 4),
                    "new_length_bars": len_bars,
                })
            })
            .collect();
        let t_trim = Instant::now();
        let (trim_resp, trim_mut) = dispatch(
            &mut worker,
            json!({
                "event_kind": "batch_clip_mutations",
                "mutations": trim_ops,
            }),
        );
        trim_trials[trial_idx] = t_trim.elapsed().as_secs_f64() * 1_000.0;
        assert!(trim_mut, "batch_clip_mutations trim must mutate source");
        let after_trim = trim_resp["source"].as_str().expect("source after trim");
        if (len_bars - 3.0).abs() < 1e-6 {
            assert_eq!(after_trim.matches("dur: 3bars").count(), 6);
        }
        drop(trim_resp);
        if trial_idx < 2 {
            let (u_resp, u_mut) = dispatch(&mut worker, json!({ "event_kind": "jj_undo" }));
            assert!(u_mut);
            drop(u_resp);
        }
    }
    record_median_budget(
        &mut violations,
        "WasmStudioWorker batch_clip_mutations(6 trims)",
        trim_trials,
    );

    // 3. Batched 6-clip paste_selection across 3 distinct uncached target beats + single jj_undo atomicity.
    let clip_ids_6: Vec<String> = (0..6_u32).map(|i| format!("batch_seg_{i}")).collect();
    let before_paste = worker.core.state().code_text.clone();
    let paste_beats = [128.0_f64, 144.0, 136.0];
    let mut paste_trials = [0.0_f64; 3];
    for (trial_idx, target_beat) in paste_beats.into_iter().enumerate() {
        let t_paste = Instant::now();
        let (paste_resp, paste_mut) = dispatch(
            &mut worker,
            json!({
                "event_kind": "paste_selection",
                "track_id": "syn_00",
                "clip_ids": clip_ids_6,
                "target_beat": target_beat,
            }),
        );
        paste_trials[trial_idx] = t_paste.elapsed().as_secs_f64() * 1_000.0;
        assert!(paste_mut, "batched paste_selection must mutate source");
        let after_paste = paste_resp["source"].as_str().expect("source after paste");
        for i in 0..6_u32 {
            assert!(
                after_paste.contains(&format!("\"batch_seg_{i}_paste\"")),
                "paste_selection missed batch_seg_{i}_paste:\n{after_paste}"
            );
        }
        drop(paste_resp);
        let (undo_paste_resp, undo_paste_mut) =
            dispatch(&mut worker, json!({ "event_kind": "jj_undo" }));
        assert!(undo_paste_mut);
        assert_eq!(
            undo_paste_resp["source"]
                .as_str()
                .expect("source after paste undo"),
            before_paste
        );
        drop(undo_paste_resp);
    }
    record_median_budget(
        &mut violations,
        "WasmStudioWorker paste_selection(6 clips)",
        paste_trials,
    );

    // 4. Batched 6-clip consolidate_selection across 3 distinct uncached spans + single jj_undo atomicity.
    let before_cons = worker.core.state().code_text.clone();
    let cons_end_beats: [Option<f64>; 3] = [Some(120.0), Some(128.0), None];
    let mut cons_trials = [0.0_f64; 3];
    for (trial_idx, end_beat_opt) in cons_end_beats.into_iter().enumerate() {
        let payload = match end_beat_opt {
            Some(eb) => json!({
                "event_kind": "consolidate_selection",
                "track_id": "syn_00",
                "clip_ids": clip_ids_6,
                "end_beat": eb,
            }),
            None => json!({
                "event_kind": "consolidate_selection",
                "track_id": "syn_00",
                "clip_ids": clip_ids_6,
            }),
        };
        let t_cons = Instant::now();
        let (cons_resp, cons_mut) = dispatch(&mut worker, payload);
        cons_trials[trial_idx] = t_cons.elapsed().as_secs_f64() * 1_000.0;
        assert!(cons_mut, "batched consolidate_selection must mutate source");
        let after_cons = cons_resp["source"]
            .as_str()
            .expect("source after consolidate");
        assert!(
            after_cons.contains("syn_00_consolidated") || !after_cons.contains("\"batch_seg_1\""),
            "consolidate_selection must collapse 6 clips into 1:\n{after_cons}"
        );
        if after_cons.contains("#syn_00_consolidated") {
            let mels = cons_resp["lens"]["melodic_sequences"]
                .as_array()
                .expect("serialized lens.melodic_sequences array");
            assert!(
                mels.iter()
                    .any(|m| m["section_name"].as_str() == Some("syn_00_consolidated")),
                "WasmStudioWorker lens.melodic_sequences must include appended #syn_00_consolidated"
            );
        }
        drop(cons_resp);
        let (undo_cons_resp, undo_cons_mut) =
            dispatch(&mut worker, json!({ "event_kind": "jj_undo" }));
        assert!(undo_cons_mut);
        assert_eq!(
            undo_cons_resp["source"]
                .as_str()
                .expect("source after consolidate undo"),
            before_cons
        );
        drop(undo_cons_resp);
    }
    record_median_budget(
        &mut violations,
        "WasmStudioWorker consolidate_selection(6 clips)",
        cons_trials,
    );

    // 5. Batched 6-clip delete_selection in ONE pass + single jj_undo atomicity.
    let before_del = worker.core.state().code_text.clone();
    let t_del = Instant::now();
    let (del_resp, del_mut) = dispatch(
        &mut worker,
        json!({
            "event_kind": "delete_selection",
            "track_id": "syn_00",
            "clip_ids": clip_ids_6,
        }),
    );
    let del_ms = t_del.elapsed().as_secs_f64() * 1_000.0;
    assert!(del_mut, "batched delete_selection must mutate source");
    record_budget(
        &mut violations,
        "WasmStudioWorker delete_selection(6 clips)",
        del_ms,
    );
    let after_del = del_resp["source"].as_str().expect("source after delete");
    assert!(!after_del.contains("batch_seg_"));
    drop(del_resp);
    let (undo_del_resp, undo_del_mut) = dispatch(&mut worker, json!({ "event_kind": "jj_undo" }));
    assert!(undo_del_mut);
    assert_eq!(
        undo_del_resp["source"]
            .as_str()
            .expect("source after delete undo"),
        before_del
    );
    assert!(
        violations.is_empty(),
        "M40.8 WasmStudioWorker latency violations:\n{}",
        violations.join("\n")
    );
}
