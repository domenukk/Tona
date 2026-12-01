//! Gate R integration tests for `StudioCore` arrangement timeline & `song { }` `StudioIntent` lowering.

use tona_studio_core::StudioCore;
use tona_studio_protocol::{
    ids::{Beat, Db},
    intent::StudioIntent,
};

const FIXTURE: &str = "\
bpm: 124
acid_303 = PolySynth(waveform: #saw, cutoff: 1200hz)
pad      = PolySynth(waveform: #triangle, cutoff: 2000hz)

#intro 4bars {
    acid_303 [C2 _ Eb2 _]
}

#drop 4bars {
    acid_303 [G2 _ Bb2 _]
}

song {
    #intro
    #drop
}
";

fn assert_canonical(code: &str, step: &str) {
    let formatted = tonalang::formatter::format_script(code);
    assert_eq!(
        formatted, code,
        "[{step}] StudioCore code_text must be tona_fmt-canonical:\n--- got ---\n{code}\n--- formatted ---\n{formatted}"
    );
}

#[test]
fn studio_core_all_timeline_clip_section_loop_and_multifile_intents_succeed_without_drift() {
    let mut core = StudioCore::new();
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: tonalang::formatter::format_script(FIXTURE),
    })
    .expect("EditCodeText seed");

    let acid_track = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "acid_303")
        .expect("acid_303 track")
        .clone();
    let pad_id = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "pad")
        .expect("pad track")
        .id;

    assert_eq!(
        acid_track.clips.len(),
        2,
        "acid_303 must derive 2 distinct clips (#intro and #drop)"
    );
    assert_ne!(
        acid_track.clips[0].id, acid_track.clips[1].id,
        "numbered track acid_303 must NEVER collide ClipId across multiple clips!"
    );

    let acid_id = acid_track.id;
    let intro_cid = acid_track.clips[0].id;

    // 1. SetClipGainDb on section-derived clip (whose display name is `#intro · acid_303 [...]`)
    core.apply_intent(StudioIntent::SetClipGainDb {
        track_id: acid_id,
        clip_id: intro_cid,
        gain: Db(-3.0),
    })
    .expect("SetClipGainDb on section-derived clip must not 422");
    assert_canonical(&core.state().code_text, "SetClipGainDb");

    // 2. SetClipFade
    let intro_cid = core.state().find_track(acid_id).expect("acid").clips[0].id;
    core.apply_intent(StudioIntent::SetClipFade {
        track_id: acid_id,
        clip_id: intro_cid,
        fade_in: Beat(1.0),
        fade_out: Beat(2.0),
    })
    .expect("SetClipFade");
    assert_canonical(&core.state().code_text, "SetClipFade");

    // 3. ToggleClipMute (on then off)
    let intro_cid = core.state().find_track(acid_id).expect("acid").clips[0].id;
    core.apply_intent(StudioIntent::ToggleClipMute {
        track_id: acid_id,
        clip_id: intro_cid,
    })
    .expect("ToggleClipMute on");
    let intro_cid = core.state().find_track(acid_id).expect("acid").clips[0].id;
    core.apply_intent(StudioIntent::ToggleClipMute {
        track_id: acid_id,
        clip_id: intro_cid,
    })
    .expect("ToggleClipMute off");
    assert_canonical(&core.state().code_text, "ToggleClipMute");

    // 4. SetClipColor with hex #FF5500
    let intro_cid = core.state().find_track(acid_id).expect("acid").clips[0].id;
    core.apply_intent(StudioIntent::SetClipColor {
        track_id: acid_id,
        clip_id: intro_cid,
        color_hex: String::from("#FF5500"),
    })
    .expect("SetClipColor #FF5500 must map to canonical Tona color tag");
    assert_canonical(&core.state().code_text, "SetClipColor");

    // 5. RenameClip with quotes (must NOT corrupt code via raw string .replace!)
    let intro_cid = core.state().find_track(acid_id).expect("acid").clips[0].id;
    core.apply_intent(StudioIntent::RenameClip {
        track_id: acid_id,
        clip_id: intro_cid,
        name: String::from("Acid \"Hook\""),
    })
    .expect("RenameClip with quotes");
    assert_canonical(&core.state().code_text, "RenameClip");

    // 6. TrimClipStart & TrimClipEnd & SlipClipContent
    let intro_cid = core.state().find_track(acid_id).expect("acid").clips[0].id;
    core.apply_intent(StudioIntent::TrimClipStart {
        track_id: acid_id,
        clip_id: intro_cid,
        new_start: Beat(4.0),
    })
    .expect("TrimClipStart");
    let intro_cid = core.state().find_track(acid_id).expect("acid").clips[0].id;
    core.apply_intent(StudioIntent::TrimClipEnd {
        track_id: acid_id,
        clip_id: intro_cid,
        new_end: Beat(12.0),
    })
    .expect("TrimClipEnd");
    let intro_cid = core.state().find_track(acid_id).expect("acid").clips[0].id;
    core.apply_intent(StudioIntent::SlipClipContent {
        track_id: acid_id,
        clip_id: intro_cid,
        offset: Beat(2.0),
    })
    .expect("SlipClipContent");
    assert_canonical(&core.state().code_text, "Trim/Slip");

    // 7. SplitClip then follow-up MoveClip on right half (verifying _L/_R re-sync!)
    let intro_cid = core.state().find_track(acid_id).expect("acid").clips[0].id;
    core.apply_intent(StudioIntent::SplitClip {
        track_id: acid_id,
        clip_id: intro_cid,
        split_at: Beat(8.0),
    })
    .expect("SplitClip");
    let acid_clips = &core.state().find_track(acid_id).expect("acid").clips;
    assert!(
        acid_clips.len() >= 3,
        "SplitClip must sync both _L and _R clips"
    );
    let right_half_id = acid_clips[1].id;
    core.apply_intent(StudioIntent::MoveClip {
        track_id: acid_id,
        clip_id: right_half_id,
        new_start: Beat(10.0),
        target_track_id: None,
    })
    .expect("MoveClip on _R split half must succeed without 404/422");

    // 8. DuplicateClip
    let drop_clip = core
        .state()
        .find_track(acid_id)
        .expect("acid")
        .clips
        .last()
        .expect("drop clip")
        .clone();
    core.apply_intent(StudioIntent::DuplicateClip {
        track_id: acid_id,
        clip_id: drop_clip.id,
        target_start: None,
    })
    .expect("DuplicateClip");

    // 9. Cross-track PasteClips onto `pad`
    let src_clip_for_paste = core.state().find_track(acid_id).expect("acid").clips[0].id;
    core.apply_intent(StudioIntent::PasteClips {
        target_track_id: pad_id,
        paste_at: Beat(0.0),
        clip_ids: vec![src_clip_for_paste],
    })
    .expect("Cross-track PasteClips from acid_303 onto pad must succeed");
    assert!(
        !core
            .state()
            .find_track(pad_id)
            .expect("pad")
            .clips
            .is_empty(),
        "pad must have pasted clip"
    );
    assert_canonical(&core.state().code_text, "Cross-track PasteClips");

    // 10. DeleteClips
    let del_cid = core.state().find_track(pad_id).expect("pad").clips[0].id;
    core.apply_intent(StudioIntent::DeleteClips {
        track_id: pad_id,
        clip_ids: vec![del_cid],
    })
    .expect("DeleteClips on pad");
    assert_canonical(&core.state().code_text, "DeleteClips");

    // 11. AddSection & DeleteSection (must also remove #sec from song {} so compile never fails!)
    core.apply_intent(StudioIntent::AddSection {
        name: String::from("outro"),
        length_bars: 4.0,
    })
    .expect("AddSection outro");
    assert!(
        core.state().code_text.contains("#outro 4bars")
            && core.state().code_text.contains("    #outro"),
        "AddSection must insert #outro before song {{}} AND append #outro into song {{}}:\n{}",
        core.state().code_text
    );
    assert_canonical(&core.state().code_text, "AddSection");

    let outro_sec_id = core
        .state()
        .sections
        .iter()
        .find(|s| s.name == "outro")
        .expect("outro section")
        .id;
    core.apply_intent(StudioIntent::DeleteSection {
        section_id: outro_sec_id,
    })
    .expect("DeleteSection outro must remove #outro from song {{}} and compile cleanly");
    assert!(!core.state().code_text.contains("#outro"));
    assert_canonical(&core.state().code_text, "DeleteSection");

    // 12. ToggleLoop off before any loop row exists, then SetLoopRegion
    core.apply_intent(StudioIntent::ToggleLoop {
        enabled: Some(false),
    })
    .expect("ToggleLoop off");
    assert!(
        core.state().code_text.contains("loop ") && core.state().code_text.contains("off"),
        "ToggleLoop(false) must materialize loop ... off in song {{}}:\n{}",
        core.state().code_text
    );
    core.apply_intent(StudioIntent::SetLoopRegion {
        start: Beat(0.0),
        end: Beat(16.0),
    })
    .expect("SetLoopRegion");
    assert_canonical(&core.state().code_text, "SetLoopRegion");
}

#[test]
fn multifile_workspace_tracks_vs_reconciliation_and_validation() {
    let joined = tonalang::formatter::format_script(
        "bpm: 128\nkick = Drum(#kick)\nlead = PolySynth(waveform: #saw)\npad  = PolySynth(waveform: #triangle)\n\n#intro 4bars {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    lead [C4:4 E4:4 G4:4 B4:4]\n}\n\nsong {\n    #intro\n}\n",
    );
    let mut core = StudioCore::new();
    core.apply_intent(StudioIntent::EditCodeText { new_text: joined })
        .expect("seed multi-lane fixture");

    let before_kick_lane = core
        .state()
        .workspace_files()
        .get("tracks/kick.tona")
        .expect("tracks/kick.tona")
        .clone();

    let lead_track = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead")
        .clone();
    let pad_id = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "pad")
        .expect("pad")
        .id;

    // Cross-track PasteClips from lead onto pad materializes `#pad_intro_clip` in `main.tona`
    // AND updates `tracks/pad.tona` while keeping `tracks/kick.tona` untouched!
    core.apply_intent(StudioIntent::PasteClips {
        target_track_id: pad_id,
        paste_at: Beat(0.0),
        clip_ids: vec![lead_track.clips[0].id],
    })
    .expect("cross-track PasteClips in multi-lane workspace");

    let after_files = core.state().workspace_files();
    assert_eq!(
        after_files
            .get("tracks/kick.tona")
            .expect("tracks/kick.tona"),
        &before_kick_lane,
        "untouched sibling lane tracks/kick.tona must stay byte-identical"
    );
    assert!(
        after_files
            .get("main.tona")
            .expect("main.tona")
            .contains("#pad_intro_clip"),
        "reconcile_workspace_files_after_intent must copy updated main.tona into isolated workspace_files"
    );
}
