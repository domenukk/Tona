//! Integration tests for `M8.6` (Real `jj` Version History & Branch/Fork Graph) and
//! `M8.7` (Code & Timeline Review Comments in `.tona/comments.json`).

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use tonalang::{
    collab::comments::{
        CommentStatus, CommentThread, ReviewCommentRequest, load_comments_from_tona_dir,
        resolve_comment_in_tona_dir, upsert_comment_in_tona_dir,
    },
    workspace::{TonaJjRepo, jj_vcs::AutoSnapshotTrigger},
};

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use core::fmt::Write as _;
        write!(&mut hex, "{b:02x}").expect("write hex byte into String");
    }
    hex
}

#[test]
fn m86_jj_snapshot_delete_track_restore_pre_drop_and_persist_tona_commits() {
    let temp_dir = std::env::temp_dir().join(format!(
        "tona_m86_history_test_{}_{}",
        std::process::id(),
        101
    ));
    if temp_dir.exists() {
        std::fs::remove_dir_all(&temp_dir).expect("clean old temp_dir");
    }
    std::fs::create_dir_all(&temp_dir).expect("create temp_dir");

    let mut initial_files = BTreeMap::new();
    initial_files.insert(
        String::from("main.tona"),
        String::from(
            r#"bpm: 128
import "tracks/drums.tona"
import "tracks/lead.tona"
"#,
        ),
    );
    initial_files.insert(
        String::from("tracks/drums.tona"),
        String::from(
            r#"kick = DrumMachine
kick.four()
kick > out;
"#,
        ),
    );
    initial_files.insert(
        String::from("tracks/lead.tona"),
        String::from(
            r#"lead = PolySynth( waveform: #saw, cutoff: 2400.hz )
lead > out;
loop(1.bars) {
  lead.play([C4 E4 G4 B4], dur: 1.bars);
}
"#,
        ),
    );

    let mut repo = TonaJjRepo::new(
        String::from("peer_alice"),
        String::from("Alice"),
        initial_files,
        BTreeMap::new(),
        1_791_000_000_000,
    );
    assert_eq!(repo.rev, 1);
    assert!(repo.has_track("drums"));
    assert!(repo.has_track("lead"));

    // 1. Create snapshot "Pre-Drop"
    let (_pre_drop_chg, pre_drop_cid) = repo.create_snapshot("Pre-Drop", 1_791_000_001_000);
    let rev_after_snapshot = repo.rev;
    assert_eq!(rev_after_snapshot, 2);

    // 2. Delete the 'lead' track and auto-snapshot arrangement structure change
    let delete_commit_id = repo.delete_track("lead", 1_791_000_002_000);
    assert!(!repo.has_track("lead"));
    let (_auto_chg, auto_cid) = repo.auto_snapshot(
        AutoSnapshotTrigger::ArrangementStructureChange,
        "Deleted Lead Synth track",
        1_791_000_002_500,
    );
    let rev_after_delete = repo.rev;
    assert!(rev_after_delete > rev_after_snapshot);
    assert_ne!(pre_drop_cid, delete_commit_id);

    // Verify unified diff preview between Pre-Drop and post-delete commit
    let unified_diff = repo
        .diff_commits(pre_drop_cid.as_str(), auto_cid.as_str())
        .expect("diff_commits should succeed");
    assert!(
        unified_diff.contains("--- a/tracks/lead.tona"),
        "Unified diff must show removed lead track: {unified_diff}"
    );
    assert!(
        unified_diff.contains("-lead = PolySynth"),
        "Unified diff must include deleted track lines: {unified_diff}"
    );

    // 3. Persist to .tona/commits/<commit_id>.json and .tona/bookmarks.json
    repo.save_to_tona_dir(&temp_dir)
        .expect("save_to_tona_dir should succeed");
    assert!(
        temp_dir
            .join(".tona")
            .join("commits")
            .join(format!("{}.json", pre_drop_cid.as_str()))
            .exists(),
        ".tona/commits/<pre_drop_cid>.json must exist on disk"
    );
    assert!(
        temp_dir
            .join(".tona")
            .join("commits")
            .join(format!("{}.json", auto_cid.as_str()))
            .exists(),
        ".tona/commits/<auto_cid>.json must exist on disk"
    );
    assert!(
        temp_dir.join(".tona").join("bookmarks.json").exists(),
        ".tona/bookmarks.json must exist on disk"
    );

    // Reload from disk and verify state
    let mut loaded_repo =
        TonaJjRepo::load_from_tona_dir(&temp_dir).expect("load_from_tona_dir should succeed");
    assert!(!loaded_repo.has_track("lead"));
    assert_eq!(loaded_repo.rev, rev_after_delete);

    // 4. Restore "Pre-Drop" snapshot and verify deleted track reappears and rev increments cleanly
    let (_restored_chg, restored_cid) = loaded_repo
        .restore_snapshot("Pre-Drop", 1_791_000_003_000)
        .expect("restore_snapshot('Pre-Drop') should succeed");
    assert!(
        loaded_repo.has_track("lead"),
        "Deleted track 'lead' must reappear after restoring Pre-Drop"
    );
    let wc_commit = loaded_repo
        .working_copy_commit()
        .expect("working copy commit present");
    assert_eq!(wc_commit.commit_id, restored_cid);
    assert!(
        wc_commit
            .tree
            .files
            .get("tracks/lead.tona")
            .expect("tracks/lead.tona present")
            .active_value()
            .contains("PolySynth"),
        "Restored lead track source must match Pre-Drop snapshot"
    );
    assert_eq!(
        loaded_repo.rev,
        rev_after_delete + 1,
        "repo.rev must increment cleanly on restore"
    );

    // 5. Create Branch / Fork from Pre-Drop and verify bookmark + rev increment
    let (_fork_chg, fork_cid) = loaded_repo
        .create_branch_or_fork("Pre-Drop", "fork/acid-lead", 1_791_000_004_000)
        .expect("create_branch_or_fork should succeed");
    assert_eq!(loaded_repo.bookmarks.get("fork/acid-lead"), Some(&fork_cid));
    assert_eq!(loaded_repo.rev, rev_after_delete + 2);

    std::fs::remove_dir_all(&temp_dir).expect("cleanup temp_dir");
}

#[test]
fn m87_review_comments_pin_code_line_and_timeline_bar_without_mutating_vs_files() {
    let temp_dir = std::env::temp_dir().join(format!(
        "tona_m87_comments_test_{}_{}",
        std::process::id(),
        202
    ));
    if temp_dir.exists() {
        std::fs::remove_dir_all(&temp_dir).expect("clean old temp_dir");
    }
    std::fs::create_dir_all(&temp_dir).expect("create temp_dir");

    // Write a 16-line main.tona file and record its exact SHA-256 before pinning comments
    let main_vs_path = temp_dir.join("main.tona");
    let main_vs_content = "\
bpm: 128
root: C
scale: #minor

let kick = DrumMachine
kick.four()
kick > out;

synth sub: PolySynth {
  waveform: #saw,
  cutoff: 1200.hz,
  resonance: 0.35
}
sub > out;
loop(4.bars) {
  sub.play([C2, Eb2, G2, Bb2], dur: 4.bars);
}
";
    std::fs::write(&main_vs_path, main_vs_content.as_bytes()).expect("write main.tona");
    let sha_before = sha256_bytes(&std::fs::read(&main_vs_path).expect("read main.tona before"));

    // 1. Pin a comment on line 12 of main.tona
    let line12_comment = CommentThread::new_review_comment(ReviewCommentRequest {
        id: "comment_line_12",
        session_hash: "sess_m87",
        author_peer_id: "peer_alice",
        author_name: "Alice",
        author_color: "#00E5FF",
        timestamp_ms: 1_791_000_100_000,
        file_path: Some(String::from("main.tona")),
        line: Some(12),
        track_id: None,
        bar_beat: None,
        initial_message_markdown: "Dial resonance down to 0.25 on line 12 so the filter doesn't whistle.",
    });
    upsert_comment_in_tona_dir(&temp_dir, line12_comment)
        .expect("upsert line 12 comment into .tona/comments.json");

    // 2. Pin a second comment at Bar 17 (beat = 64.0)
    let bar17_comment = CommentThread::new_review_comment(ReviewCommentRequest {
        id: "comment_bar_17",
        session_hash: "sess_m87",
        author_peer_id: "peer_bob",
        author_name: "Bob",
        author_color: "#FF007F",
        timestamp_ms: 1_791_000_200_000,
        file_path: None,
        line: None,
        track_id: Some(String::from("sub")),
        bar_beat: Some(64.0),
        initial_message_markdown: "Bring in the drop sub fill right at Bar 17 (beat 64.0).",
    });
    let persisted = upsert_comment_in_tona_dir(&temp_dir, bar17_comment)
        .expect("upsert Bar 17 comment into .tona/comments.json");
    assert_eq!(persisted.len(), 2);

    // 3. Assert .tona/comments.json exists and contains both threads with full contract fields
    let comments_json_path = temp_dir.join(".tona").join("comments.json");
    assert!(
        comments_json_path.exists(),
        ".tona/comments.json must exist on disk"
    );
    let loaded =
        load_comments_from_tona_dir(&temp_dir).expect("load_comments_from_tona_dir should succeed");
    assert_eq!(loaded.len(), 2);

    let c_line = loaded
        .iter()
        .find(|t| t.id == "comment_line_12")
        .expect("comment_line_12 present");
    assert_eq!(c_line.file_path.as_deref(), Some("main.tona"));
    assert_eq!(c_line.line, Some(12));
    assert_eq!(c_line.status, CommentStatus::Open);
    assert_eq!(c_line.messages.len(), 1);
    assert!(c_line.messages[0].content_markdown.contains("line 12"));

    let c_bar = loaded
        .iter()
        .find(|t| t.id == "comment_bar_17")
        .expect("comment_bar_17 present");
    assert_eq!(c_bar.bar_beat, Some(64.0));
    assert_eq!(c_bar.track_id.as_deref(), Some("sub"));
    assert_eq!(c_bar.status, CommentStatus::Open);
    assert_eq!(c_bar.messages.len(), 1);
    assert!(c_bar.messages[0].content_markdown.contains("Bar 17"));

    // 4. Resolve comment_line_12 and verify status update in .tona/comments.json
    let after_resolve = resolve_comment_in_tona_dir(&temp_dir, "comment_line_12")
        .expect("resolve_comment_in_tona_dir should succeed");
    let resolved_thread = after_resolve
        .iter()
        .find(|t| t.id == "comment_line_12")
        .expect("resolved thread present");
    assert_eq!(resolved_thread.status, CommentStatus::Resolved);

    // 5. Assert main.tona byte content is strictly unchanged (sha256 before == after)
    let sha_after = sha256_bytes(&std::fs::read(&main_vs_path).expect("read main.tona after"));
    assert_eq!(
        sha_before, sha_after,
        "main.tona SHA-256 must be strictly unchanged after pinning and resolving comments"
    );

    std::fs::remove_dir_all(&temp_dir).expect("cleanup temp_dir");
}
