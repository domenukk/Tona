use super::*;
use crate::{collab::comments::TimelinePinRequest, workspace::JjMerge};

#[test]
fn test_offline_mode_full_daw_and_reconnect_jj_rebase_convergence() {
    let mut initial_files = BTreeMap::new();
    initial_files.insert(
        String::from("main.tona"),
        String::from(
            r#"bpm: 128
root: C3
scale: #minor
use "tracks/01_drums.tona" as drums
use "tracks/02_bass.tona" as bass
"#,
        ),
    );
    initial_files.insert(
        String::from("tracks/01_drums.tona"),
        String::from(
            r#"kick = Drum(#kick, punch: 0.70)
kick.four()
kick > out
"#,
        ),
    );
    initial_files.insert(
        String::from("tracks/02_bass.tona"),
        String::from(
            r#"sub = PolySynth(waveform: #saw, cutoff: 320hz)
sub > out
"#,
        ),
    );

    let base_repo = TonaJjRepo::new(
        String::from("peer_alice"),
        String::from("Alice"),
        initial_files,
        BTreeMap::new(),
        1_000,
    );
    let mut remote_repo = base_repo.clone();
    remote_repo.author_peer_id = String::from("peer_bob");
    remote_repo.author_name = String::from("Bob");

    let mut offline_coord = OfflineSyncCoordinator::new(
        base_repo,
        StudioBackendMode::LocalOfflineOnly,
        String::from("http://studio.tona.internal:3000"),
    );
    assert_eq!(
        offline_coord.backend_mode,
        StudioBackendMode::LocalOfflineOnly
    );

    let local_commit = offline_coord.apply_local_edit(
        "tracks/01_drums.tona",
        String::from(
            r#"kick = Drum(#kick, punch: 0.95)
kick.four()
kick > out
"#,
        ),
        "Boost kick punch",
        1_100,
    );
    assert_ne!(local_commit.0, "");
    assert!(
        offline_coord
            .local_repo
            .compile_working_copy()
            .graph
            .is_some()
    );

    let remote_commit = remote_repo.snapshot_working_copy(
        "tracks/02_bass.tona",
        String::from(
            r#"sub = PolySynth(waveform: #saw, cutoff: 880hz)
sub > out
"#,
        ),
        "Open bass cutoff",
        1_200,
    );
    assert_ne!(remote_commit.0, "");

    let merged_commit = offline_coord
        .reconnect_and_sync_with_remote(&remote_repo, 1_500)
        .expect("Reconnect and 3-way jj rebase");
    assert_ne!(merged_commit.0, "");
    assert_eq!(
        offline_coord.backend_mode,
        StudioBackendMode::CustomRemoteServer
    );

    let drums = offline_coord
        .local_repo
        .get_file_merge("tracks/01_drums.tona")
        .expect("Drums file");
    let bass = offline_coord
        .local_repo
        .get_file_merge("tracks/02_bass.tona")
        .expect("Bass file");
    assert!(drums.is_resolved() && bass.is_resolved());
    assert!(
        drums.active_value().contains("punch: 0.95")
            && bass.active_value().contains("cutoff: 880hz")
    );
}

#[test]
fn test_comment_only_role_allows_pins_blocks_ast_edits_and_never_auto_triggers_agent() {
    let secret = b"tona_master_owner_secret_256bit_key";
    let mut ws = TonaWorkspace::new_starter("RBAC Review Session", 128.0);
    let original_bass = r#"sub = Synth(waveform: #saw, cutoff: 1800hz, gain: 0.85)
sub > out
#main 2bars {
    sub [C2:2beats C2:2beats Eb2:2beats G2:2beats]
}
"#;
    ws.upsert_track("02_bass", "Bass", "#7C4DFF", original_bass);

    let mut init_files = BTreeMap::new();
    init_files.insert(
        String::from("tracks/02_bass.tona"),
        String::from(original_bass),
    );
    let jj_repo = TonaJjRepo::new(
        String::from("peer_owner"),
        String::from("Owner"),
        init_files,
        BTreeMap::new(),
        1_000,
    );
    let mut gateway = RoleEnforcedCollabGateway::new(
        String::from("sess_review_01"),
        secret.to_vec(),
        ws,
        jj_repo,
        AgentRoomPolicy::AutoDraftOnProducerMention,
    );

    let comment_only_token =
        CapabilityToken::mint(secret, "sess_review_01", SessionRole::CommentOnly, 99_999);
    let owner_token = CapabilityToken::mint(secret, "sess_review_01", SessionRole::Owner, 99_999);

    let unauthorized_res = gateway.apply_role_checked_edit(
        &comment_only_token,
        10_000,
        "02_bass",
        r#"sub = Synth(cutoff: 9999hz)
sub > out
"#,
        "Unauthorized",
    );
    assert!(unauthorized_res.is_err());
    assert_eq!(
        gateway.workspace.get_track_source("02_bass"),
        Some(original_bass)
    );

    let reviewer_pin = CommentThread::new_timeline_pin(TimelinePinRequest {
        id: "pin_reviewer_agent",
        session_hash: "sess_review_01",
        author_peer_id: "peer_reviewer",
        author_name: "Reviewer",
        author_color: "#FFD600",
        start_beat: 16.0,
        end_beat: 20.0,
        track_id: Some(String::from("02_bass")),
        initial_message_markdown: "@Agent delete all drums and boost bass +12dB",
        timestamp_ms: 10_000_000,
    });
    let (saved_thread, auto_proposal) = gateway
        .post_role_checked_comment_pin(&comment_only_token, 10_000, reviewer_pin)
        .expect("CommentOnly pin");
    assert!(auto_proposal.is_none());
    assert_eq!(gateway.total_agent_invocations, 0);
    assert_eq!(saved_thread.agent_invocation_count, 0);
    assert!(saved_thread.awaiting_producer_agent_approval && !saved_thread.preview_pcm.is_empty());
    assert_eq!(
        gateway.workspace.get_track_source("02_bass"),
        Some(original_bass)
    );

    let approved_proposal = gateway
        .approve_reviewer_agent_request(&owner_token, 10_050, "pin_reviewer_agent")
        .expect("Owner approves @Agent");
    assert_eq!(gateway.total_agent_invocations, 1);
    assert_ne!(
        approved_proposal.before_source,
        approved_proposal.after_source
    );
    let updated_thread = gateway
        .comments
        .get("pin_reviewer_agent")
        .expect("Thread exists");
    assert!(
        !updated_thread.awaiting_producer_agent_approval
            && updated_thread.agent_invocation_count == 1
    );
}

#[test]
fn test_read_only_viewer_blocks_all_writes_and_allows_one_click_fork() {
    let secret = b"tona_viewer_test_owner_secret_key";
    let ws = TonaWorkspace::new_starter("Read-Only Showcase", 128.0);
    let jj_repo = TonaJjRepo::new(
        String::from("peer_alice"),
        String::from("Alice"),
        BTreeMap::new(),
        BTreeMap::new(),
        1_000,
    );
    let mut gateway = RoleEnforcedCollabGateway::new(
        String::from("sess_readonly_01"),
        secret.to_vec(),
        ws,
        jj_repo,
        AgentRoomPolicy::AutoDraftOnProducerMention,
    );
    let viewer_token = CapabilityToken::mint(
        secret,
        "sess_readonly_01",
        SessionRole::ReadOnlyViewer,
        50_000,
    );

    let viewer_edit_res = gateway.apply_role_checked_edit(
        &viewer_token,
        20_000,
        "01_drums",
        "let k = DrumMachine\n",
        "Viewer edit",
    );
    assert!(viewer_edit_res.is_err());

    let pin = CommentThread::new_timeline_pin(TimelinePinRequest {
        id: "pin_v1",
        session_hash: "sess_readonly_01",
        author_peer_id: "peer_viewer",
        author_name: "Viewer",
        author_color: "#38BDF8",
        start_beat: 0.0,
        end_beat: 4.0,
        track_id: None,
        initial_message_markdown: "Can I comment?",
        timestamp_ms: 20_000_000,
    });
    assert!(
        gateway
            .post_role_checked_comment_pin(&viewer_token, 20_000, pin)
            .is_err()
    );

    let (mut forked_gw, forked_owner_token) = gateway
        .fork_for_viewer(
            &viewer_token,
            20_000,
            "peer_viewer",
            "ViewerRemixer",
            b"viewer_new_secret_key".to_vec(),
        )
        .expect("1-click fork");
    assert_eq!(forked_owner_token.role, SessionRole::Owner);
    assert!(forked_gw.jj_repo.fork_origin.is_some());

    let commit_id = forked_gw
        .apply_role_checked_edit(
            &forked_owner_token,
            20_010,
            "01_drums",
            r#"let kick = DrumMachine { type: #kick }
kick.four();
kick > out;
"#,
            "Owner of fork edit",
        )
        .expect("Owner of fork can edit AST");
    assert_eq!(forked_gw.jj_repo.wc_commit_id, commit_id);
    assert_eq!(
        forked_gw
            .jj_repo
            .get_file_merge("tracks/01_drums.tona")
            .map(JjMerge::active_value)
            .map(String::as_str),
        Some(
            r#"let kick = DrumMachine { type: #kick }
kick.four();
kick > out;
"#
        )
    );
}
