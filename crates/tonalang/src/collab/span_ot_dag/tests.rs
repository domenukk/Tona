use super::*;

#[test]
fn test_multi_file_span_ot_commutativity_and_same_file_rebase() {
    let mut initial = BTreeMap::new();
    initial.insert(
        String::from("main.tona"),
        String::from(
            r#"bpm: 128
root: F
scale: #minor
"#,
        ),
    );
    initial.insert(
        String::from("tracks/01_drums.tona"),
        String::from("let kick = Synth { cutoff: 120.hz, gain: 0.80 }\n"),
    );
    initial.insert(
        String::from("tracks/02_bass.tona"),
        String::from("let sub = Synth { cutoff: 400.hz, resonance: 0.35 }\n"),
    );

    let mut dag_a = MultiFileRevisionDag::new(initial.clone());
    let mut dag_b = MultiFileRevisionDag::new(initial);

    // Edit 1 (Peer A on 01_drums.tona at base_rev 1): "120.hz" (27..33) -> "180.5.hz" (+2 bytes)
    let edit_drums_cutoff = MultiFileSurgicalEdit {
        peer_id: String::from("peer_a"),
        base_revision: 1,
        relative_file_path: String::from("tracks/01_drums.tona"),
        start_byte: 27,
        end_byte: 33,
        replacement_text: String::from("180.5.hz"),
        timestamp_us: 1_000,
    };
    // Edit 2 (Peer B on 02_bass.tona at stale base_rev 1): "400.hz" (26..32) -> "850.hz"
    let edit_bass_cutoff = MultiFileSurgicalEdit {
        peer_id: String::from("peer_b"),
        base_revision: 1,
        relative_file_path: String::from("tracks/02_bass.tona"),
        start_byte: 26,
        end_byte: 32,
        replacement_text: String::from("850.hz"),
        timestamp_us: 1_001,
    };
    // Edit 3 (Peer C on 01_drums.tona at stale base_rev 1, later span in same file): "0.80" (41..45) -> "0.95"
    let edit_drums_gain = MultiFileSurgicalEdit {
        peer_id: String::from("peer_c"),
        base_revision: 1,
        relative_file_path: String::from("tracks/01_drums.tona"),
        start_byte: 41,
        end_byte: 45,
        replacement_text: String::from("0.95"),
        timestamp_us: 1_002,
    };

    // Apply in order (1, 2, 3) on dag_a and (2, 1, 3) on dag_b
    dag_a
        .apply_edit(edit_drums_cutoff.clone())
        .expect("dag_a edit 1");
    dag_a
        .apply_edit(edit_bass_cutoff.clone())
        .expect("dag_a edit 2");
    dag_a
        .apply_edit(edit_drums_gain.clone())
        .expect("dag_a edit 3");

    dag_b.apply_edit(edit_bass_cutoff).expect("dag_b edit 2");
    dag_b.apply_edit(edit_drums_cutoff).expect("dag_b edit 1");
    dag_b.apply_edit(edit_drums_gain).expect("dag_b edit 3");

    // Both peers must converge to the exact same tree_hash and file contents
    assert_eq!(dag_a.head_node().tree_hash, dag_b.head_node().tree_hash);
    assert_eq!(
        dag_a.head_node().files_snapshot["tracks/01_drums.tona"],
        "let kick = Synth { cutoff: 180.5.hz, gain: 0.95 }\n"
    );
    assert_eq!(
        dag_a.head_node().files_snapshot["tracks/02_bass.tona"],
        "let sub = Synth { cutoff: 850.hz, resonance: 0.35 }\n"
    );
}

#[test]
fn test_branching_undo_dag_preserves_alternate_take_history() {
    let mut initial = BTreeMap::new();
    initial.insert(
        String::from("tracks/02_bass.tona"),
        String::from("let sub = Synth { cutoff: 200.hz }\n"),
    );
    let mut dag = MultiFileRevisionDag::new(initial);

    // Apply 5 sequential edits on main branch (revisions 2..=6)
    for step in 1..=5_u64 {
        let cur_rev = dag.head_rev_id;
        let new_cutoff = format!("{}00.hz", step + 2);
        dag.apply_edit(MultiFileSurgicalEdit {
            peer_id: String::from("peer_a"),
            base_revision: cur_rev,
            relative_file_path: String::from("tracks/02_bass.tona"),
            start_byte: 26,
            end_byte: 32,
            replacement_text: new_cutoff,
            timestamp_us: 1_000 + step,
        })
        .expect("Apply sequential edit");
    }
    let main_tip_rev = dag.head_rev_id;
    assert_eq!(main_tip_rev, 6);
    assert_eq!(
        dag.head_node().files_snapshot["tracks/02_bass.tona"],
        "let sub = Synth { cutoff: 700.hz }\n"
    );

    // Undo 3 steps back to revision 3 ("400.hz")
    let rev3 = dag.checkout_revision(3).expect("Checkout rev 3");
    assert_eq!(
        rev3.files_snapshot["tracks/02_bass.tona"],
        "let sub = Synth { cutoff: 400.hz }\n"
    );

    // Apply a new variation from revision 3 -> creates alternate branch at revision 7
    let alt_rev = dag
        .apply_edit(MultiFileSurgicalEdit {
            peer_id: String::from("peer_a"),
            base_revision: 3,
            relative_file_path: String::from("tracks/02_bass.tona"),
            start_byte: 26,
            end_byte: 32,
            replacement_text: String::from("1250.hz"),
            timestamp_us: 2_000,
        })
        .expect("Apply variation branch");
    assert_eq!(alt_rev, 7);
    assert_eq!(dag.nodes[&alt_rev].parent_rev_id, Some(3));
    assert_eq!(
        dag.head_node().files_snapshot["tracks/02_bass.tona"],
        "let sub = Synth { cutoff: 1250.hz }\n"
    );

    // Verify original branch tip (rev 6) AND alternate branch tip (rev 7) are both preserved and restorable
    let restored_main = dag
        .checkout_revision(main_tip_rev)
        .expect("Restore original branch tip");
    assert_eq!(
        restored_main.files_snapshot["tracks/02_bass.tona"],
        "let sub = Synth { cutoff: 700.hz }\n"
    );
    let restored_alt = dag
        .checkout_revision(alt_rev)
        .expect("Restore alternate take branch");
    assert_eq!(
        restored_alt.files_snapshot["tracks/02_bass.tona"],
        "let sub = Synth { cutoff: 1250.hz }\n"
    );
}

#[test]
fn test_collab_session_multi_file_span_ot_and_branching_undo_via_ws() {
    use crate::collab::{
        CollabClientMessage, CollabServerEvent, CollabSessionManager, SessionStorageBackend,
    };

    let temp_dir =
        std::env::temp_dir().join(alloc::format!("tona_test_multi_ot_{}", std::process::id()));
    if temp_dir.exists() {
        std::fs::remove_dir_all(&temp_dir).expect("remove stale multi_ot temp_dir");
    }
    let storage = SessionStorageBackend::new(&temp_dir, None).expect("Init storage");
    let manager = CollabSessionManager::new(storage);

    let created = manager
        .create_or_get_session(Some("multiot00001"), Some("Multi-File OT"), None)
        .expect("Create session");
    assert_eq!(created.session_hash, "multiot00001");

    let mut initial = BTreeMap::new();
    initial.insert(
        String::from("main.tona"),
        String::from(
            r#"bpm: 128
root: F
scale: #minor
"#,
        ),
    );
    initial.insert(
        String::from("tracks/01_drums.tona"),
        String::from("let kick = Synth { cutoff: 120.hz, gain: 0.80 }\n"),
    );
    initial.insert(
        String::from("tracks/02_bass.tona"),
        String::from("let sub = Synth { cutoff: 400.hz, resonance: 0.35 }\n"),
    );
    let init_hash = manager
        .seed_multi_file_workspace("multiot00001", initial)
        .expect("Seed multi-file workspace");

    let edits = alloc::vec![
        MultiFileSurgicalEdit {
            peer_id: String::from("peer_1"),
            base_revision: 1,
            relative_file_path: String::from("tracks/01_drums.tona"),
            start_byte: 27,
            end_byte: 33,
            replacement_text: String::from("180.5.hz"),
            timestamp_us: 1_000,
        },
        MultiFileSurgicalEdit {
            peer_id: String::from("peer_2"),
            base_revision: 1,
            relative_file_path: String::from("tracks/02_bass.tona"),
            start_byte: 26,
            end_byte: 32,
            replacement_text: String::from("850.hz"),
            timestamp_us: 1_001,
        },
        MultiFileSurgicalEdit {
            peer_id: String::from("peer_3"),
            base_revision: 1,
            relative_file_path: String::from("tracks/01_drums.tona"),
            start_byte: 41,
            end_byte: 45,
            replacement_text: String::from("0.95"),
            timestamp_us: 1_002,
        },
        MultiFileSurgicalEdit {
            peer_id: String::from("peer_4"),
            base_revision: 1,
            relative_file_path: String::from("main.tona"),
            start_byte: 5,
            end_byte: 8,
            replacement_text: String::from("132"),
            timestamp_us: 1_003,
        },
    ];

    let mut last_hash = String::new();
    for edit in edits {
        let ev = manager
            .handle_client_message("multiot00001", CollabClientMessage::MultiFileEdit { edit })
            .expect("Dispatch MultiFileEdit over WS handler");
        if let CollabServerEvent::MultiFileEditApplied { tree_hash, .. } = ev {
            last_hash = tree_hash;
        } else {
            panic!("Expected MultiFileEditApplied event");
        }
    }
    assert_ne!(last_hash, init_hash);

    // Verify RestoreRevision message and persistence across reload
    let restore_ev = manager
        .handle_client_message(
            "multiot00001",
            CollabClientMessage::RestoreRevision {
                peer_id: String::from("peer_1"),
                target_revision: 1,
            },
        )
        .expect("Dispatch RestoreRevision(1)");
    assert!(matches!(restore_ev, CollabServerEvent::SessionState { .. }));

    let storage_reloaded = SessionStorageBackend::new(&temp_dir, None).expect("Reload storage");
    let manager_reloaded = CollabSessionManager::new(storage_reloaded);
    let rev5_node = manager_reloaded
        .checkout_dag_revision("multiot00001", 5)
        .expect("Checkout persisted rev 5 after reload");
    assert_eq!(rev5_node.tree_hash, last_hash);
    assert_eq!(
        rev5_node.files_snapshot["tracks/01_drums.tona"],
        "let kick = Synth { cutoff: 180.5.hz, gain: 0.95 }\n"
    );
    assert!(rev5_node.files_snapshot["main.tona"].starts_with("bpm: 132"));

    std::fs::remove_dir_all(&temp_dir).expect("cleanup multi_ot temp_dir");
}
