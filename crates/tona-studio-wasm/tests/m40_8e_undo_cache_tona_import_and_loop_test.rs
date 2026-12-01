//! `M40.8e` regression suite covering:
//! 1. `[Rust P0-1]` Monotonic `StudioCore::undo()` / `redo()` revisions, diffed `last_changed_files`,
//!    `jj` working-copy lane sync on undo, store hydration revision ordering, and project-keyed
//!    `WORKSPACE_MAPS_JSON_CACHE`.
//! 2. `[Rust P0-4]` Unlooped `song {}` edits preserving `transport.loop_enabled = false`, loop-row
//!    deletion resetting `loop_enabled = false` + `loop_region = (0.0, 4.0 * bpb)`, and odd-meter
//!    `set_loop_region` without pre-mutating `loop_enabled`.
//! 3. `[Rust P0-3]` Multi-file `use "tracks/..."` `.tona` v3 export/import roundtrip, full-graph
//!    `.als` / `.mid` export without `DuplicateTrackBinding`, and `jj` lane conflict restore.
//! 4. `[Rust P1-3]` Single-step undo hygiene in `delete_track`, `rename_track`,
//!    `delete_automation_point`, `set_scene_follow_action`, and atomic multi-track `consolidate_selection`.
//! 5. `[Rust P2-1]` & `[Rust P2-3]` `lens.markers -> StudioState.markers`, `bpb` section length
//!    division, `sample_bank_generation` cache invalidation + deleted-track eviction, and device
//!    sample-rate invariance (`96_000` Hz).

use serde_json::json;
use tona_studio_core::SliceVersions;
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand},
    ids::{Beat, ClientSeq, Rev},
    intent::StudioIntent,
};
use tona_studio_wasm::{
    BridgeCommandRequest, WasmStudioWorker, tona_studio_wasm_execute_bridge_command_json,
    tona_studio_wasm_init_for_project, tona_studio_wasm_load_snapshot,
    tona_studio_wasm_load_state_json,
};

fn assert_all_slices_strictly_greater(prev: SliceVersions, next: SliceVersions) {
    assert!(next.workspace.0 > prev.workspace.0);
    assert!(next.arrangement.0 > prev.arrangement.0);
    assert!(next.tracks_mixer.0 > prev.tracks_mixer.0);
    assert!(next.devices.0 > prev.devices.0);
    assert!(next.pattern_editor.0 > prev.pattern_editor.0);
    assert!(next.live.0 > prev.live.0);
    assert!(next.transport.0 > prev.transport.0);
    assert!(next.collab.0 > prev.collab.0);
    assert!(next.agent_chat.0 > prev.agent_chat.0);
    assert!(next.preferences.0 > prev.preferences.0);
}

fn dispatch_event(
    worker: &mut WasmStudioWorker,
    project_id: &str,
    event: serde_json::Value,
) -> (serde_json::Value, bool) {
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("dispatch_studio_event"),
            event: Some(event),
            ..BridgeCommandRequest::default()
        },
        project_id,
    )
}

fn load_script_cmd(
    worker: &mut WasmStudioWorker,
    project_id: &str,
    code: impl Into<String>,
) -> (serde_json::Value, bool) {
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(code.into()),
            ..BridgeCommandRequest::default()
        },
        project_id,
    )
}

fn simple_cmd(
    worker: &mut WasmStudioWorker,
    project_id: &str,
    cmd: &str,
) -> (serde_json::Value, bool) {
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from(cmd),
            ..BridgeCommandRequest::default()
        },
        project_id,
    )
}

fn build_mono_wav_16bit(sample_rate: u32, num_frames: usize, amp: i16) -> Vec<u8> {
    let data_len = (num_frames * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..num_frames {
        let sample = if i % 2 == 0 { amp } else { -amp };
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

#[test]
fn m40_8e_p0_1_monotonic_undo_redo_diffed_changed_files_and_project_keyed_workspace_cache() {
    let proj_a = "m40_8e_proj_a";
    let proj_b = "m40_8e_proj_b";
    let mut worker = WasmStudioWorker::for_project(proj_a);

    let s0 = "\
bpm: 124
kick = Drum(#kick)
bass = Saw(cutoff: 400hz)
lead = Saw(cutoff: 750hz)

#main 4bars {
    kick [x _ x _]
    bass [C2 _ C2 _]
    lead [C4 E4 G4 B4]
}

song {
    #main
}
";
    load_script_cmd(&mut worker, proj_a, s0);
    worker.core.clear_history();

    // S0 -> S1: edit `bass` cutoff (changes `tracks/bass.tona` + `main.tona` or `tracks/bass.tona`).
    let s1 = s0.replace("cutoff: 400hz", "cutoff: 650hz");
    load_script_cmd(&mut worker, proj_a, s1);
    let rev_s1 = worker.core.state().revision.0;
    let op_s1 = worker.core.state().op_seq;
    let ws_s1 = worker.core.state().workspace_rev;
    let slices_s1 = worker.core.state().slice_versions;
    assert!(
        worker
            .core
            .state()
            .last_changed_files
            .contains(&String::from("tracks/bass.tona"))
    );

    // S1 -> S2: edit `lead` cutoff (changes `tracks/lead.tona`, NOT `tracks/bass.tona`!).
    let s2 = worker
        .core
        .state()
        .code_text
        .replace("cutoff: 750hz", "cutoff: 950hz");
    load_script_cmd(&mut worker, proj_a, s2);
    let rev_s2 = worker.core.state().revision.0;
    let op_s2 = worker.core.state().op_seq;
    let ws_s2 = worker.core.state().workspace_rev;
    let slices_s2 = worker.core.state().slice_versions;
    let pre_undo_bytes = serde_json::to_vec(&worker.core.state).expect("serialize pre-undo state");
    assert!(rev_s2 > rev_s1 && op_s2 > op_s1 && ws_s2 > ws_s1);

    // Undo S2 -> S1: must advance revision, op_seq, workspace_rev, and all slice_versions monotonically,
    // and report `tracks/lead.tona` (NOT `S1`'s old `tracks/bass.tona`) so cache & jj revert `tracks/lead.tona`!
    let (undo_resp, _) = simple_cmd(&mut worker, proj_a, "undo");
    let rev_u1 = worker.core.state().revision.0;
    let op_u1 = worker.core.state().op_seq;
    let ws_u1 = worker.core.state().workspace_rev;
    let slices_u1 = worker.core.state().slice_versions;
    assert!(rev_u1 > rev_s2, "undo revision must be strictly monotonic");
    assert!(op_u1 > op_s2, "undo op_seq must be strictly monotonic");
    assert!(
        ws_u1 > ws_s2,
        "undo workspace_rev must be strictly monotonic"
    );
    assert_all_slices_strictly_greater(slices_s1, slices_u1);
    assert_all_slices_strictly_greater(slices_s2, slices_u1);
    assert!(
        worker
            .core
            .state()
            .last_changed_files
            .contains(&String::from("tracks/lead.tona")),
        "undo S2->S1 must mark tracks/lead.tona changed, got {:?}",
        worker.core.state().last_changed_files
    );
    assert!(
        !worker
            .core
            .state()
            .last_changed_files
            .contains(&String::from("tracks/bass.tona")),
        "undo S2->S1 must NOT report S1's old tracks/bass.tona entry"
    );
    let cached_lead_src = undo_resp["track_sources"]["lead"]
        .as_str()
        .expect("lead in track_sources");
    assert!(
        cached_lead_src.contains("750hz") && !cached_lead_src.contains("950hz"),
        "WORKSPACE_MAPS_JSON_CACHE must update tracks/lead.tona on undo, got:\n{cached_lead_src}"
    );
    let jj_lead_src = worker
        .jj_repo
        .working_copy_commit()
        .and_then(|wc| wc.tree.files.get("tracks/lead.tona"))
        .expect("tracks/lead.tona in jj wc")
        .active_value();
    assert!(
        jj_lead_src.contains("750hz") && !jj_lead_src.contains("950hz"),
        "sync_working_copy_to_jj_repo must revert tracks/lead.tona on undo, got:\n{jj_lead_src}"
    );

    // Verify store hydration prefers post-undo state (higher monotonic revision) over stale pre-undo OPFS!
    let post_undo_bytes =
        serde_json::to_vec(&worker.core.state).expect("serialize post-undo state");
    let mut hydrated = WasmStudioWorker::new();
    hydrated.opfs.set_project_id(String::from(proj_a));
    hydrated
        .opfs
        .save_snapshot(&pre_undo_bytes)
        .expect("seed stale pre-undo OPFS");
    hydrated.idb.set_project_id(proj_a);
    hydrated
        .idb
        .put_project_snapshot(rev_u1, post_undo_bytes, 1_000.0);
    hydrated.bind_or_switch_project(proj_a);
    assert!(
        hydrated.core.state().code_text.contains("750hz"),
        "hydration must pick post-undo snapshot (rev {rev_u1}) over pre-undo snapshot (rev {rev_s2})"
    );

    // Redo S1 -> S2: strictly monotonic again!
    let (redo_resp, _) = simple_cmd(&mut worker, proj_a, "redo");
    let rev_r1 = worker.core.state().revision.0;
    let op_r1 = worker.core.state().op_seq;
    let ws_r1 = worker.core.state().workspace_rev;
    let slices_r1 = worker.core.state().slice_versions;
    assert!(rev_r1 > rev_u1 && op_r1 > op_u1 && ws_r1 > ws_u1);
    assert_all_slices_strictly_greater(slices_u1, slices_r1);
    assert!(
        redo_resp["track_sources"]["lead"]
            .as_str()
            .expect("lead after redo")
            .contains("950hz")
    );

    // Switch to a 3-track Project B (same file_count = 4: main.tona + 3 tracks!) and ensure Project A never leaks!
    worker.bind_or_switch_project(proj_b);
    let proj_b_code = "\
bpm: 98
arp = Sine()
pad = Saw(cutoff: 900hz)
sub = Sine()

#chill 4bars {
    arp [C4 G4]
    pad [C3:4bars]
    sub [C1:4bars]
}

song {
    #chill
}
";
    let (resp_b, _) = load_script_cmd(&mut worker, proj_b, proj_b_code);
    let ts_b = resp_b["track_sources"]
        .as_object()
        .expect("proj_b track_sources");
    assert!(ts_b.contains_key("arp") && ts_b.contains_key("pad") && ts_b.contains_key("sub"));
    assert!(
        !ts_b.contains_key("kick") && !ts_b.contains_key("bass") && !ts_b.contains_key("lead"),
        "WORKSPACE_MAPS_JSON_CACHE must be keyed by project_id so Project A never leaks into Project B"
    );
}

#[test]
fn m40_8e_p0_4_unlooped_song_edits_preserve_loop_disabled_and_odd_meter_set_loop_region() {
    let pid = "m40_8e_loop_proj";
    let mut worker = WasmStudioWorker::for_project(pid);
    let unlooped_3_4 = "\
bpm: 120
meter: 3/4
kick = Drum(#kick)

#waltz 4bars {
    kick [x _ _]
}

song {
    #waltz
    kick 1 #waltz dur: 4bars name: \"waltz_clip\"
}
";
    load_script_cmd(&mut worker, pid, unlooped_3_4);
    worker.core.clear_history();
    assert!(
        !worker.core.state().transport.loop_enabled,
        "unlooped song must start with loop_enabled == false"
    );
    assert_eq!(
        worker.core.state().transport.loop_region,
        (Beat(0.0), Beat(12.0)),
        "3/4 meter default unlooped region must be 4 * 3.0 = 12.0 beats"
    );

    // Move clip inside `song {}` (FastSongUndoEntry path): must NOT flip loop_enabled to true!
    dispatch_event(
        &mut worker,
        pid,
        json!({
            "event_kind": "batch_clip_mutations",
            "mutations": [{
                "kind": "move",
                "track_id": "kick",
                "clip_id": "waltz_clip",
                "new_start_bar": 2.0
            }]
        }),
    );
    assert!(
        !worker.core.state().transport.loop_enabled,
        "song {{}} clip move in unlooped song must NOT force loop_enabled = true"
    );

    // Undo and redo song edit: loop_enabled must stay false throughout!
    simple_cmd(&mut worker, pid, "undo");
    assert!(!worker.core.state().transport.loop_enabled);
    simple_cmd(&mut worker, pid, "redo");
    assert!(!worker.core.state().transport.loop_enabled);

    // Dispatch `set_loop_region` with bars 2..6 in 3/4 (`bpb = 3.0` -> beats `3.0..15.0`)
    // and verify 1-step undo cleanly restores `loop_enabled = false`!
    let depth_before = worker.core.undo_depth();
    dispatch_event(
        &mut worker,
        pid,
        json!({
            "event_kind": "set_loop_region",
            "start_bar": 2.0,
            "end_bar": 6.0,
            "enabled": true
        }),
    );
    assert_eq!(worker.core.undo_depth(), depth_before + 1);
    assert!(worker.core.state().transport.loop_enabled);
    assert_eq!(
        worker.core.state().transport.loop_region,
        (Beat(3.0), Beat(15.0)),
        "set_loop_region must convert bars using bpb (3.0) rather than hardcoded 4.0"
    );

    simple_cmd(&mut worker, pid, "undo");
    assert!(
        !worker.core.state().transport.loop_enabled,
        "undoing set_loop_region must restore prior loop_enabled = false"
    );

    // Removing an explicit `loop 1..5` row in code must reset loop_enabled = false and loop_region = 0..12!
    let looped_src = worker
        .core
        .state()
        .code_text
        .replace("song {\n", "song {\n    loop 1..5\n");
    load_script_cmd(&mut worker, pid, looped_src.clone());
    assert!(worker.core.state().transport.loop_enabled);
    let unlooped_again = looped_src.replace("    loop 1..5\n", "");
    load_script_cmd(&mut worker, pid, unlooped_again);
    assert!(
        !worker.core.state().transport.loop_enabled,
        "deleting loop row in code must reset loop_enabled = false"
    );
    assert_eq!(
        worker.core.state().transport.loop_region,
        (Beat(0.0), Beat(12.0))
    );
}

#[test]
fn m40_8e_p0_3_tona_v3_use_tracks_roundtrip_als_mid_full_graph_and_jj_lane_conflict_restore() {
    let pid = "m40_8e_tona_jj";
    let mut worker = WasmStudioWorker::for_project(pid);
    let src = "\
bpm: 126
kick = Drum(#kick)
bass = Saw(cutoff: 700hz)

mix {
    kick -4db
    bass -6db
}

#groove 4bars {
    kick [x _ x _]
    bass [C2 E2 G2 Bb2]
}

song {
    #groove
}
";
    load_script_cmd(&mut worker, pid, src);

    // 1. Export `.als`, `.mid`, and `.tona` v3 from multi-file exploded workspace without DuplicateTrackBinding!
    let (als_resp, _) = simple_cmd(&mut worker, pid, "export_ableton_als");
    assert_eq!(als_resp["status"], "ableton_als_exported");
    assert_eq!(als_resp["track_count"], 2);
    let als_xml = als_resp["als_xml"].as_str().expect("als_xml");
    assert!(als_xml.contains("MidiTrack") || als_xml.contains("Ableton"));

    let (mid_resp, _) = simple_cmd(&mut worker, pid, "export_midi_smf");
    assert_eq!(mid_resp["status"], "midi_smf_exported");
    let midi_bytes: Vec<u8> =
        serde_json::from_value(mid_resp["midi_bytes"].clone()).expect("midi_bytes array");
    assert!(midi_bytes.starts_with(b"MThd") && midi_bytes.len() > 32);

    let (tona_resp, _) = simple_cmd(&mut worker, pid, "export_seekable_tona_bundle_v3");
    assert_eq!(tona_resp["status"], "tona_bundle_v3_exported");
    let bundle_bytes: Vec<u8> =
        serde_json::from_value(tona_resp["bundle_bytes"].clone()).expect("bundle_bytes");

    // Import into a brand-new worker: `use "tracks/..."` lanes must rejoin into `code_text`!
    let mut imported_worker = WasmStudioWorker::for_project("m40_8e_imported");
    let (imp_resp, _) = imported_worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("import_seekable_tona_bundle_v3"),
            bundle_bytes: Some(bundle_bytes),
            ..BridgeCommandRequest::default()
        },
        "m40_8e_imported",
    );
    assert_eq!(imp_resp["status"], "document_updated");
    let imported_code = imported_worker.core.state().code_text.clone();
    assert!(
        imported_code.contains("kick = Drum(#kick)") && imported_code.contains("cutoff: 700hz"),
        "import_seekable_tona_bundle_v3 must inline `use \"tracks/...\"` lanes into code_text, got:\n{imported_code}"
    );
    assert_eq!(
        imported_worker
            .core
            .state()
            .tracks
            .iter()
            .filter(|t| !t.name.eq_ignore_ascii_case("master"))
            .count(),
        2
    );

    // 2. Create a `jj` conflict on `tracks/bass.tona` while `main.tona` is self-contained, resolve to Side B (`D2 F2 A2 C3`),
    //    and verify `apply_jj_working_copy_to_studio` overlays `tracks/bass.tona` into `code_text`!
    dispatch_event(
        &mut worker,
        pid,
        json!({ "event_kind": "create_named_snapshot_bookmark", "bookmark_name": "base_snap" }),
    );
    let base_cid = worker
        .jj_repo
        .bookmarks
        .get("base_snap")
        .expect("base_snap bookmark")
        .as_str()
        .to_owned();

    // Side A: edit `tracks/bass.tona` directly to `[F2 A2 C3 Eb3]` while `main.tona` stays self-contained at `base_snap`!
    let base_main = worker.core.state().code_text.clone();
    let base_ws = worker.core.state().workspace_files();
    let mut side_a_files: Vec<(String, String)> =
        vec![(String::from("main.tona"), base_main.clone())];
    for (k, v) in &base_ws {
        if k == "tracks/bass.tona" {
            side_a_files.push((k.clone(), v.replace("C2 E2 G2 Bb2", "F2 A2 C3 Eb3")));
        } else if k != "main.tona" {
            side_a_files.push((k.clone(), v.clone()));
        }
    }
    let side_a_cid = worker
        .jj_repo
        .snapshot_working_copy_multi(side_a_files, None, "side_a lane edit", 1_700_000_040_000)
        .as_str()
        .to_owned();

    // Fork from `base_snap` and modify ONLY `tracks/bass.tona` to `[D2 F2 A2 C3]` (leaving `main.tona` self-contained at base!)
    dispatch_event(
        &mut worker,
        pid,
        json!({ "event_kind": "fork_jj_branch", "fork_name": "side_b_branch", "target_rev": "base_snap" }),
    );
    let mut side_b_files: Vec<(String, String)> = vec![(String::from("main.tona"), base_main)];
    for (k, v) in &base_ws {
        if k == "tracks/bass.tona" {
            side_b_files.push((k.clone(), v.replace("C2 E2 G2 Bb2", "D2 F2 A2 C3")));
        } else if k != "main.tona" {
            side_b_files.push((k.clone(), v.clone()));
        }
    }
    let side_b_cid = worker
        .jj_repo
        .snapshot_working_copy_multi(side_b_files, None, "side_b lane edit", 1_700_000_050_000)
        .as_str()
        .to_owned();

    let (merge_resp, _) = dispatch_event(
        &mut worker,
        pid,
        json!({
            "event_kind": "merge_jj_commits",
            "base_commit_id": base_cid,
            "side_a_commit_id": side_a_cid,
            "side_b_commit_id": side_b_cid
        }),
    );
    assert_eq!(merge_resp["has_conflicts"], true);

    let (resolved_resp, _) = dispatch_event(
        &mut worker,
        pid,
        json!({
            "event_kind": "resolve_merge_conflict",
            "file_path": "tracks/bass.tona",
            "chosen_side_index": 1
        }),
    );
    assert_eq!(resolved_resp["resolved_file_path"], "tracks/bass.tona");
    assert!(
        worker.core.state().code_text.contains("D2 F2 A2 C3"),
        "resolved tracks/bass.tona edit (D2 F2 A2 C3) must be overlaid into StudioCore code_text, got:\n{}",
        worker.core.state().code_text
    );
    assert!(
        worker
            .core
            .state()
            .workspace_files
            .get("tracks/bass.tona")
            .expect("tracks/bass.tona after resolve")
            .contains("D2 F2 A2 C3")
    );
}

#[test]
fn m40_8e_p1_3_single_step_undo_hygiene_and_atomic_multitrack_consolidate() {
    let pid = "m40_8e_single_undo";
    let mut worker = WasmStudioWorker::for_project(pid);
    let src = "\
bpm: 128
kick = Drum(#kick)
bass = Saw(cutoff: 500hz)

#sec_a 2bars {
    kick [x _ x _]
    bass [C2 _ G2 _]
}

song {
    #sec_a
    kick 1 #sec_a dur: 2bars name: \"k_seg_1\"
    kick 3 #sec_a dur: 2bars name: \"k_seg_2\"
    bass 1 #sec_a dur: 2bars name: \"b_seg_1\"
    bass 3 #sec_a dur: 2bars name: \"b_seg_2\"
}
";
    load_script_cmd(&mut worker, pid, src);
    worker.core.clear_history();

    // 1. `rename_track`: preserves runtime `soloed` flag, adds 1 undo step, and 1 undo restores old name!
    let bass_id = worker
        .core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "bass")
        .expect("bass track")
        .id;
    worker
        .core
        .apply_intent(StudioIntent::ToggleTrackSolo { track_id: bass_id })
        .expect("solo bass");
    let d0 = worker.core.undo_depth();
    dispatch_event(
        &mut worker,
        pid,
        json!({ "event_kind": "rename_track", "track_id": "bass", "new_name": "sub_bass" }),
    );
    assert_eq!(worker.core.undo_depth(), d0 + 1);
    let renamed = worker
        .core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "sub_bass")
        .expect("sub_bass track synced");
    assert!(renamed.soloed, "soloed flag must survive rename_track");
    simple_cmd(&mut worker, pid, "undo");
    assert!(
        worker.core.state().tracks.iter().any(|t| t.name == "bass"),
        "1 undo must restore original 'bass' track in StudioState.tracks"
    );

    // 2. `delete_track`: adds 1 undo step, and 1 undo restores `bass` in `StudioState.tracks`!
    let d1 = worker.core.undo_depth();
    dispatch_event(
        &mut worker,
        pid,
        json!({ "event_kind": "delete_track", "track_id": "bass" }),
    );
    assert_eq!(worker.core.undo_depth(), d1 + 1);
    assert!(!worker.core.state().tracks.iter().any(|t| t.name == "bass"));
    simple_cmd(&mut worker, pid, "undo");
    assert!(
        worker.core.state().tracks.iter().any(|t| t.name == "bass"),
        "1 undo after delete_track must restore 'bass' in StudioState.tracks"
    );

    // 3. `delete_automation_point`: adds 1 undo step (not 2!), and 1 undo restores automation!
    dispatch_event(
        &mut worker,
        pid,
        json!({
            "event_kind": "upsert_automation_point",
            "track_id": "bass",
            "target": "bass.cutoff",
            "beat": 0.0,
            "value": 800.0
        }),
    );
    dispatch_event(
        &mut worker,
        pid,
        json!({
            "event_kind": "upsert_automation_point",
            "track_id": "bass",
            "target": "bass.cutoff",
            "beat": 8.0,
            "value": 950.0
        }),
    );
    let code_with_two_pts = worker.core.state().code_text.clone();
    let d2 = worker.core.undo_depth();
    dispatch_event(
        &mut worker,
        pid,
        json!({
            "event_kind": "delete_automation_point",
            "track_id": "bass",
            "target": "bass.cutoff",
            "point_index": 0
        }),
    );
    assert_eq!(
        worker.core.undo_depth(),
        d2 + 1,
        "delete_automation_point must push exactly 1 undo step"
    );
    simple_cmd(&mut worker, pid, "undo");
    assert_eq!(worker.core.state().code_text, code_with_two_pts);

    // 4. `set_follow_action` / `set_scene_follow_action`: adds 1 undo step (not 2!)!
    let d3 = worker.core.undo_depth();
    dispatch_event(
        &mut worker,
        pid,
        json!({
            "event_kind": "set_follow_action",
            "scene_index": 0,
            "section_name": "sec_a",
            "action": "next"
        }),
    );
    assert_eq!(
        worker.core.undo_depth(),
        d3 + 1,
        "set_follow_action must push exactly 1 undo step"
    );
    simple_cmd(&mut worker, pid, "undo");
    assert!(
        worker
            .core
            .state()
            .scenes
            .first()
            .and_then(|s| s.follow_action.as_ref())
            .is_none()
    );

    // 5. Multi-track `consolidate_selection` across `kick` + `bass` in 1 atomic undo step!
    let d4 = worker.core.undo_depth();
    let pre_consolidate_code = worker.core.state().code_text.clone();
    dispatch_event(
        &mut worker,
        pid,
        json!({
            "event_kind": "consolidate_selection",
            "clip_ids": ["k_seg_1", "k_seg_2", "b_seg_1", "b_seg_2"]
        }),
    );
    assert_eq!(
        worker.core.undo_depth(),
        d4 + 1,
        "multi-track consolidate_selection must push 1 atomic undo step"
    );
    let post_code = worker.core.state().code_text.clone();
    assert!(
        !post_code.contains("k_seg_2") && !post_code.contains("b_seg_2"),
        "both tracks must be consolidated atomically:\n{post_code}"
    );
    simple_cmd(&mut worker, pid, "undo");
    assert_eq!(worker.core.state().code_text, pre_consolidate_code);
}

#[test]
fn m40_8e_p2_markers_bpb_sections_sample_bank_generation_and_sample_rate_invariance() {
    let pid = "m40_8e_p2_proj";
    let mut worker = WasmStudioWorker::for_project(pid);
    worker.core.state_mut().preferences.device.sample_rate = 96_000;

    let src = "\
bpm: 120
meter: 3/4
vox = Audio(\"samples/loop.wav\")
pad = Sine()

#intro 4bars {
    pad [C3:3beats]
}

song {
    marker 1 \"Start\"
    marker 5 \"Verse\"
    #intro
    vox 1 _ dur: 4bars
}
";
    let wav_short = build_mono_wav_16bit(96_000, 96_000, 12_000);
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_custom_sample_wav"),
            sample_name: Some(String::from("samples/loop.wav")),
            wav_bytes: Some(wav_short),
            ..BridgeCommandRequest::default()
        },
        pid,
    );
    let gen_after_first = worker.sample_bank_generation;
    let bank_len_first = worker.sample_bank.len();

    let (resp1, _) = load_script_cmd(&mut worker, pid, src);
    worker.core.clear_history();

    // 1. Section bars in 3/4 (`duration_beats = 12.0 / bpb(3.0) = 4.0`, NOT `12.0 / 4.0 = 3.0`) & Markers synced!
    assert_eq!(worker.core.state().sections.len(), 1);
    assert!(
        (worker.core.state().sections[0].length_bars - 4.0).abs() < 1e-6,
        "3/4 4-bar section must keep length_bars == 4.0, got {}",
        worker.core.state().sections[0].length_bars
    );
    assert_eq!(worker.core.state().markers.len(), 2);
    assert_eq!(worker.core.state().markers[0].label, "Start");
    assert_eq!(worker.core.state().markers[1].label, "Verse");

    // Add a 3rd marker in `song {}` (FastSongUndoEntry) and verify undo/redo preserves markers!
    let with_outro_marker = worker.core.state().code_text.replace(
        "marker 5 \"Verse\"",
        "marker 5 \"Verse\"\n    marker 9 \"Outro\"",
    );
    load_script_cmd(&mut worker, pid, with_outro_marker);
    assert_eq!(worker.core.state().markers.len(), 3);
    simple_cmd(&mut worker, pid, "undo");
    assert_eq!(
        worker.core.state().markers.len(),
        2,
        "FastSongUndoEntry undo must restore prior markers"
    );

    // 2. Overwrite `samples/loop.wav` with longer 96kHz audio (same `sample_bank.len()`!) and verify
    //    `sample_bank_generation` bumps and invalidates `ARRANGEMENT_CLIPS_JSON_CACHE`!
    assert_eq!(resp1["status"], "document_updated");
    let wav_long = build_mono_wav_16bit(96_000, 96_000 * 4, 18_000);
    worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_custom_sample_wav"),
            sample_name: Some(String::from("samples/loop.wav")),
            wav_bytes: Some(wav_long),
            ..BridgeCommandRequest::default()
        },
        pid,
    );
    assert_eq!(
        worker.sample_bank.len(),
        bank_len_first,
        "in-place sample replacement keeps identical sample_bank.len()"
    );
    assert!(
        worker.sample_bank_generation > gen_after_first,
        "sample_bank_generation must bump on in-place sample overwrite"
    );

    // Delete `pad` track and verify `pad` is evicted from cached `arrangement_clips`!
    let (del_resp, _) = dispatch_event(
        &mut worker,
        pid,
        json!({ "event_kind": "delete_track", "track_id": "pad" }),
    );
    let arr_clips = del_resp["studio_state"]["metadata"]["arrangement_clips"]
        .as_object()
        .expect("arrangement_clips map");
    assert!(
        !arr_clips.contains_key("pad"),
        "ARRANGEMENT_CLIPS_JSON_CACHE must evict deleted tracks"
    );

    // 3. `96_000` Hz sample-rate invariance in `create_empty_lane_clip` and `add_warp_marker`!
    dispatch_event(
        &mut worker,
        pid,
        json!({
            "event_kind": "create_empty_lane_clip",
            "track_id": "vox",
            "start_beat": 12.0,
            "duration_beats": 3.0
        }),
    );
    if let Some(silence_buf) = worker
        .sample_bank
        .get(tonalang::lens::workspace::SILENCE_CLIP_WAV_REL_PATH)
    {
        assert!(
            (silence_buf.sample_rate - 96_000.0).abs() < 1.0,
            "silence clip WAV must use device sample_rate (96_000), got {}",
            silence_buf.sample_rate
        );
    }

    // At 120 BPM (2 beats/sec) and 96_000 Hz, sample_frame 96_000 == 1.0 sec == source_beat 2.0 (NOT 4.0 at 48kHz!).
    dispatch_event(
        &mut worker,
        pid,
        json!({
            "event_kind": "add_warp_marker",
            "track_id": "vox",
            "clip_start_beat": 0.0,
            "warp_markers": [
                { "sample_frame": 0, "target_beat": 0.0 },
                { "sample_frame": 96_000, "target_beat": 2.5 }
            ]
        }),
    );
    let (wm_resp, _) = dispatch_event(
        &mut worker,
        pid,
        json!({ "event_kind": "get_clip_warp_markers" }),
    );
    let wm_json = wm_resp.to_string();
    assert!(
        wm_json.contains("2.0") || wm_json.contains("\"source_beat\":2"),
        "add_warp_marker at 96kHz must convert sample_frame 96_000 -> source_beat 2.0, got: {wm_json}"
    );
}

#[test]
fn m40_8e_b1_multi_step_workspace_rev_gap_and_jj_checkout_never_poison_workspace_cache() {
    let pid = "m40_8e_b1_gap_proj";
    let mut worker = WasmStudioWorker::for_project(pid);
    let base_src = "\
bpm: 124
kick = Drum(#kick, decay: 180ms)
bass = Saw(cutoff: 400hz)
lead = Saw(cutoff: 750hz)

#main 4bars {
    kick [x _ x _]
    bass [C2 _ C2 _]
    lead [C4 E4 G4 B4]
}

song {
    #main
}
";
    let (init_resp, _) = load_script_cmd(&mut worker, pid, base_src);
    assert!(
        init_resp["track_sources"]["bass"]
            .as_str()
            .expect("initial bass source")
            .contains("400hz")
    );
    let rev_r = worker.core.state().workspace_rev;

    // Save a named jj snapshot at R so we can also verify clean +1 workspace_rev on jj checkout.
    dispatch_event(
        &mut worker,
        pid,
        json!({ "event_kind": "create_named_snapshot_bookmark", "bookmark_name": "r0_snap" }),
    );

    // Step 1 (R -> R+1 WITHOUT calling build_document_updated_response):
    // `process_envelope` ApplyIntent(EditCodeText) mutates `bass` (400hz -> 620hz).
    let step1_src = worker
        .core
        .state()
        .code_text
        .replace("cutoff: 400hz", "cutoff: 620hz");
    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(1),
        worker.core.state().revision,
        StudioCommand::ApplyIntent(StudioIntent::EditCodeText {
            new_text: step1_src,
        }),
    ));
    let rev_r1 = worker.core.state().workspace_rev;
    assert_eq!(rev_r1, rev_r + 1);

    // Step 2 (R+1 -> R+2 WITH build_document_updated_response):
    // `execute_bridge_command` mutates ONLY `lead` (750hz -> 980hz), so `last_changed_files` is `["tracks/lead.tona"]`!
    let step2_src = worker
        .core
        .state()
        .code_text
        .replace("cutoff: 750hz", "cutoff: 980hz");
    let (step2_resp, _) = load_script_cmd(&mut worker, pid, step2_src);
    assert_eq!(worker.core.state().workspace_rev, rev_r + 2);
    assert_eq!(
        worker.core.state().last_changed_files,
        vec![String::from("tracks/lead.tona")]
    );
    let bass_track_src = step2_resp["track_sources"]["bass"]
        .as_str()
        .expect("bass in track_sources after R->R+2 gap");
    let bass_ws_src = step2_resp["workspace_files"]["tracks/bass.tona"]
        .as_str()
        .expect("tracks/bass.tona in workspace_files after R->R+2 gap");
    let lead_track_src = step2_resp["track_sources"]["lead"]
        .as_str()
        .expect("lead in track_sources after R->R+2 gap");
    assert!(
        bass_track_src.contains("620hz") && !bass_track_src.contains("400hz"),
        "R->R+2 gap must NOT poison track_sources['bass'] with stale R content:\n{bass_track_src}"
    );
    assert!(
        bass_ws_src.contains("620hz") && !bass_ws_src.contains("400hz"),
        "R->R+2 gap must NOT poison workspace_files['tracks/bass.tona']:\n{bass_ws_src}"
    );
    assert!(lead_track_src.contains("980hz"));

    // Step 3: `process_envelope(StudioCommand::Undo)` advances R+2 -> R+3 (reverting `lead` to 750hz)
    // without calling `build_document_updated_response`, followed by `kick` edit (R+3 -> R+4).
    worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(2),
        worker.core.state().revision,
        StudioCommand::Undo,
    ));
    assert_eq!(worker.core.state().workspace_rev, rev_r + 3);
    let step4_src = worker
        .core
        .state()
        .code_text
        .replace("decay: 180ms", "decay: 260ms");
    let (step4_resp, _) = load_script_cmd(&mut worker, pid, step4_src);
    assert_eq!(worker.core.state().workspace_rev, rev_r + 4);
    assert!(
        step4_resp["track_sources"]["lead"]
            .as_str()
            .expect("lead after envelope undo + kick edit")
            .contains("750hz")
    );
    assert!(
        step4_resp["track_sources"]["kick"]
            .as_str()
            .expect("kick after edit")
            .contains("260ms")
    );

    // Step 4: `checkout_snapshot_bookmark` back to `r0_snap` advances `workspace_rev` cleanly by +1 (no double-bump)
    // and refreshes all tracks (`bass` -> 400hz, `kick` -> 180ms).
    let pre_checkout_ws_rev = worker.core.state().workspace_rev;
    let (co_resp, _) = dispatch_event(
        &mut worker,
        pid,
        json!({ "event_kind": "checkout_snapshot_bookmark", "bookmark_name": "r0_snap" }),
    );
    assert_eq!(
        worker.core.state().workspace_rev,
        pre_checkout_ws_rev + 1,
        "apply_jj_working_copy_to_studio must advance workspace_rev cleanly by +1 without double-bumping"
    );
    assert!(
        co_resp["track_sources"]["bass"]
            .as_str()
            .expect("bass after jj checkout")
            .contains("400hz")
    );
    assert!(
        co_resp["track_sources"]["kick"]
            .as_str()
            .expect("kick after jj checkout")
            .contains("180ms")
    );
}

#[test]
fn m40_8e_b2_cross_worker_and_post_hydrate_epoch_isolates_identical_exploded_main_vs_and_tona_extra_files()
 {
    let same_pid = "m40_8e_b2_same_pid";
    let script_alpha = "\
bpm: 122
kick = Drum(#kick)
bass = Saw(cutoff: 330hz)
lead = Saw(cutoff: 710hz)

#main 4bars {
    kick [x _ x _]
    bass [C2 _ C2 _]
    lead [C4 E4 G4 B4]
}

song {
    #main
}
";
    let script_beta = "\
bpm: 122
kick = Drum(#kick)
bass = Saw(cutoff: 550hz)
lead = Saw(cutoff: 920hz)

#main 4bars {
    kick [x _ x _]
    bass [G1 _ G1 _]
    lead [D4 F#4 A4 C#5]
}

song {
    #main
}
";

    // 1. Two independent WasmStudioWorker instances sharing identical `(project_id, workspace_rev, file_count)`
    //    and byte-identical exploded `use "tracks/..."` `main.tona`!
    let mut worker_a = WasmStudioWorker::for_project(same_pid);
    let (resp_a, _) = load_script_cmd(&mut worker_a, same_pid, script_alpha);
    assert!(
        resp_a["track_sources"]["lead"]
            .as_str()
            .expect("alpha lead")
            .contains("710hz")
    );

    let mut worker_b = WasmStudioWorker::for_project(same_pid);
    let (resp_b, _) = load_script_cmd(&mut worker_b, same_pid, script_beta);
    assert_eq!(
        worker_a.core.state().workspace_rev,
        worker_b.core.state().workspace_rev
    );
    assert_eq!(
        worker_a.core.state().workspace_files.get("main.tona"),
        worker_b.core.state().workspace_files.get("main.tona"),
        "exploded main.tona contains only use \"tracks/...\" imports and is byte-identical"
    );
    let beta_lead = resp_b["track_sources"]["lead"].as_str().expect("beta lead");
    let beta_ws_lead = resp_b["workspace_files"]["tracks/lead.tona"]
        .as_str()
        .expect("beta tracks/lead.tona");
    assert!(
        beta_lead.contains("920hz") && !beta_lead.contains("710hz"),
        "Cross-worker WORKSPACE_MAPS_JSON_CACHE must never bleed worker_a's lead into worker_b:\n{beta_lead}"
    );
    assert!(beta_ws_lead.contains("920hz") && !beta_ws_lead.contains("710hz"));

    // 2. Global WASM entrypoints: `tona_studio_wasm_load_state_json` (identical workspace_rev == R)
    //    AND `tona_studio_wasm_load_snapshot` (consecutive workspace_rev == R + 1 with disjoint changed_files)!
    let global_pid = "m40_8e_b2_global_pid";
    tona_studio_wasm_init_for_project(global_pid);
    let load_alpha_req = serde_json::to_string(&BridgeCommandRequest {
        cmd: String::from("load_script"),
        code: Some(String::from(script_alpha)),
        ..BridgeCommandRequest::default()
    })
    .expect("serialize load_script");
    let prime_json = tona_studio_wasm_execute_bridge_command_json(&load_alpha_req, global_pid);
    assert!(prime_json.contains("710hz"));

    // 2a. `tona_studio_wasm_load_state_json` with full `StudioState` at identical `workspace_rev == R`:
    let mut state_beta = worker_b.core.state.clone();
    state_beta.revision = Rev(10);
    let state_beta_json = serde_json::to_string(&state_beta).expect("serialize state_beta");
    assert!(tona_studio_wasm_load_state_json(&state_beta_json));
    let get_state_req = r#"{"cmd":"get_studio_state"}"#;
    let after_load_state: serde_json::Value = serde_json::from_str(
        &tona_studio_wasm_execute_bridge_command_json(get_state_req, global_pid),
    )
    .expect("parse get_studio_state after load_state_json");
    assert!(
        after_load_state["track_sources"]["lead"]
            .as_str()
            .expect("lead after load_state_json")
            .contains("920hz"),
        "tona_studio_wasm_load_state_json must bump workspace_cache_epoch so stale 710hz never leaks"
    );

    // 2b. Re-prime cache on `global_pid` with `script_alpha` (workspace_rev == R, lead = 710hz), then load snapshot via
    //     `tona_studio_wasm_load_snapshot` at `workspace_rev == R + 1` with `last_changed_files = ["tracks/bass.tona"]`
    //     while `tracks/lead.tona` is `960hz` (verifying `workspace_cache_epoch` guards the +1 delta branch too!).
    tona_studio_wasm_init_for_project(global_pid);
    let reprime_json = tona_studio_wasm_execute_bridge_command_json(&load_alpha_req, global_pid);
    assert!(reprime_json.contains("710hz"));
    let script_gamma = script_beta.replace("cutoff: 920hz", "cutoff: 960hz");
    let mut worker_c = WasmStudioWorker::for_project(global_pid);
    load_script_cmd(&mut worker_c, global_pid, script_gamma);
    let mut snap_gamma = worker_c.core.state.clone();
    snap_gamma.workspace_rev = worker_a.core.state().workspace_rev + 1;
    snap_gamma.last_changed_files = vec![String::from("tracks/bass.tona")];
    let snap_gamma_bytes = serde_json::to_vec(&snap_gamma).expect("serialize snap_gamma");
    assert!(tona_studio_wasm_load_snapshot(&snap_gamma_bytes));
    let after_snap: serde_json::Value = serde_json::from_str(
        &tona_studio_wasm_execute_bridge_command_json(get_state_req, global_pid),
    )
    .expect("parse get_studio_state after load_snapshot");
    let snap_lead = after_snap["track_sources"]["lead"]
        .as_str()
        .expect("lead after load_snapshot");
    assert!(
        snap_lead.contains("960hz") && !snap_lead.contains("710hz"),
        "tona_studio_wasm_load_snapshot must bump workspace_cache_epoch so R+1 delta never patches onto worker_a:\n{snap_lead}"
    );

    // 3. `.tona` v3 import with an extra non-lane `ZstdText` file returns it immediately in `resp["workspace_files"]`!
    let mut extra_ws = tonalang::workspace::TonaWorkspace::new_starter("Extra Bundle", 122.0);
    extra_ws.master_source =
        String::from("bpm: 122\n\nuse \"tracks/kick.tona\"\n\nsong {\n    #main\n}\n");
    extra_ws.upsert_track(
        "kick",
        "Kick",
        "#00E5FF",
        "kick = Drum(#kick)\n\n#main 4bars {\n    kick [x _ x _]\n}\n",
    );
    extra_ws.upsert_track(
        "scratch_notes",
        "Notes",
        "#FFAA00",
        "// extra bundle note\n",
    );
    let extra_rel_path = extra_ws
        .manifest
        .tracks
        .iter()
        .find(|t| t.id == "scratch_notes")
        .expect("scratch_notes manifest entry")
        .source_file
        .clone();
    let bundle_bytes = tonalang::workspace::SeekableTonaBundle::package_v3(
        &extra_ws,
        &std::collections::BTreeMap::new(),
    )
    .expect("package .tona v3 with extra track file");
    let mut imp_worker = WasmStudioWorker::for_project("m40_8e_extra_tona");
    let (imp_resp, _) = imp_worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("import_seekable_tona_bundle_v3"),
            bundle_bytes: Some(bundle_bytes),
            ..BridgeCommandRequest::default()
        },
        "m40_8e_extra_tona",
    );
    assert_eq!(
        imp_resp["workspace_files"][extra_rel_path.as_str()].as_str(),
        Some("// extra bundle note\n"),
        "import_seekable_tona_bundle_v3 response workspace_files must immediately match state.workspace_files"
    );
    assert_eq!(
        imp_worker
            .core
            .state()
            .workspace_files
            .get(&extra_rel_path)
            .map(String::as_str),
        Some("// extra bundle note\n")
    );
}
