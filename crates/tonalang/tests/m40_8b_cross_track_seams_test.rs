//! Integration regression suite for `M40.8b` Step-4 Cross-Track Seam Closure:
//! 1. Collab `Join` optional `title` initializing untitled rooms while preserving custom room titles.
//! 2. Live 12 `.als` export of `song {}` and constructor `warp_markers:` with unique monotonic `Id`s.
//! 3. Abutting (`gap == 0`) audio clip crossfade true dual-voice overlap with zero silence dip.
//! 4. Brand-free autocomplete catalog (`acid` & all completion items).
//! 5. `--no-web-resources-cdn` (without deprecated `--pwa-strategy`) in `RELEASING.md` & CI workflows.

use std::{
    collections::{BTreeMap, BTreeSet},
    f64::consts::TAU,
    path::Path,
};

use tempfile::tempdir;
use tonalang::{
    collab::{
        CollabClientMessage, CollabServerEvent, CollabSessionManager, DEFAULT_SESSION_TITLE,
        SessionRole, SessionStorageBackend, current_unix_ms,
    },
    compile,
    completion::{get_completions_at, get_hover_info, receiver_method_completions},
    ffi_offline_render::prepare_offline_runtime_window,
    get_completions,
    lens::{
        extract_document_lens, get_touch_completions,
        modulators::{
            AdjacentClipCrossfadeSpec, WarpMarkerPointSpec, set_adjacent_clip_crossfade_ast,
            upsert_clip_warp_markers_ast,
        },
        presets::get_factory_device_presets,
        workspace::{SongClipMutation, apply_song_clip_mutation_to_source},
    },
    runtime::{AudioRuntime, SampleBuffer},
    types::{CompletionItem, constants::SEVERITY_ERROR},
    workspace::{
        TonaWorkspace, decompress_ableton_als_bytes, export_workspace_to_ableton_als_bytes,
    },
};

const SR: u32 = 48_000;
const SPB: usize = 24_000; // 120 BPM @ 48 kHz = 0.5 s/beat

fn make_sine_buffer(freq_hz: f64, amp: f32, frames: usize) -> SampleBuffer {
    let mut data = Vec::with_capacity(frames);
    for idx in 0..frames {
        let phase = TAU * freq_hz * (idx as f64) / f64::from(SR);
        data.push((phase.sin() as f32) * amp);
    }
    SampleBuffer {
        data,
        sample_rate: f64::from(SR) as f32,
        channels: 1,
        slices: Vec::new(),
    }
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

fn goertzel_mag(samples: &[f32], freq_hz: f64, sr_hz: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let k = ((samples.len() as f64) * freq_hz / sr_hz).round();
    let omega = TAU * k / (samples.len() as f64);
    let coeff = 2.0 * omega.cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &x in samples {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    (2.0 * power.max(0.0).sqrt()) / (samples.len() as f64)
}

fn render_with_bank(source: &str, bank: &BTreeMap<String, SampleBuffer>, beats: f64) -> Vec<f32> {
    let compiled = compile(source);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "compile failed:\n{source}\ndiags: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let mut rt = AudioRuntime::new(SR as f32);
    for (k, buf) in bank {
        rt.sample_bank.insert(k.clone(), buf.clone());
    }
    rt.load_graph(graph, true);
    prepare_offline_runtime_window(&mut rt, 0.0, beats);
    rt.is_running = true;
    let total_frames = ((beats * (SPB as f64)).round() as usize).max(256);
    let mut left = Vec::with_capacity(total_frames + 256);
    while left.len() < total_frames {
        let (l, _) = rt.process_block(256);
        left.extend_from_slice(&l);
    }
    left.truncate(total_frames);
    left
}

fn parse_als_warp_markers(xml: &str) -> Vec<(u32, f64, f64)> {
    let mut out = Vec::new();
    for line in xml.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("<WarpMarker ") {
            continue;
        }
        let attr = |name: &str| -> Option<&str> {
            let pat = format!("{name}=\"");
            let rest = &trimmed[trimmed.find(&pat)? + pat.len()..];
            Some(&rest[..rest.find('"')?])
        };
        let id: u32 = attr("Id")
            .expect("WarpMarker Id attr")
            .parse()
            .expect("WarpMarker Id");
        let sec: f64 = attr("SecTime")
            .expect("WarpMarker SecTime attr")
            .parse()
            .expect("WarpMarker SecTime");
        let beat: f64 = attr("BeatTime")
            .expect("WarpMarker BeatTime attr")
            .parse()
            .expect("WarpMarker BeatTime");
        out.push((id, sec, beat));
    }
    out
}

#[test]
fn m40_8b_collab_join_initial_title_adoption_persistence_and_bounds() {
    let dir = tempdir().expect("tempdir");
    let mgr =
        CollabSessionManager::new(SessionStorageBackend::new(dir.path(), None).expect("storage"));
    let _seeded_untitled = mgr
        .create_or_get_session(Some("room_alpha01"), None, Some("bpm: 120\n"))
        .expect("seed untitled room");

    // 1. Legacy JSON without `title` deserializes and keeps DEFAULT_SESSION_TITLE
    let legacy_join: CollabClientMessage = serde_json::from_str(
        r##"{"type":"join","peer_id":"p1","display_name":"Ada","color_hex":"#00E5FF"}"##,
    )
    .expect("deserialize legacy Join without title");
    let ev1 = mgr
        .handle_client_message("room_alpha01", legacy_join)
        .expect("legacy join");
    let CollabServerEvent::SessionState { session: s1 } = ev1 else {
        panic!("expected SessionState");
    };
    assert_eq!(s1.title, DEFAULT_SESSION_TITLE);

    // 2. Placeholder / blank titles never replace DEFAULT_SESSION_TITLE
    for placeholder in ["   ", DEFAULT_SESSION_TITLE, "Untitled", "untitled project"] {
        let ev = mgr
            .handle_client_message(
                "room_alpha01",
                CollabClientMessage::Join {
                    peer_id: String::from("p1b"),
                    display_name: String::from("Ada"),
                    color_hex: String::from("#00E5FF"),
                    title: Some(String::from(placeholder)),
                },
            )
            .expect("placeholder join");
        let CollabServerEvent::SessionState { session } = ev else {
            panic!("expected SessionState");
        };
        assert_eq!(session.title, DEFAULT_SESSION_TITLE);
    }

    // 3. Peer joining an untitled room with a custom title initializes and persists `session.title`
    let join_with_title: CollabClientMessage = serde_json::from_str(
        r##"{"type":"join","peer_id":"p2","display_name":"Grace","color_hex":"#FF3399","title":"  Berlin Dub Session  "}"##,
    )
    .expect("deserialize Join with title");
    let ev2 = mgr
        .handle_client_message("room_alpha01", join_with_title)
        .expect("titled join");
    let CollabServerEvent::SessionState { session: s2 } = ev2 else {
        panic!("expected SessionState");
    };
    assert_eq!(s2.title, "Berlin Dub Session");

    // 4. Subsequent peer joining an already-titled room must NOT clobber its established title
    let ev3 = mgr
        .handle_client_message(
            "room_alpha01",
            CollabClientMessage::Join {
                peer_id: String::from("p3"),
                display_name: String::from("Linus"),
                color_hex: String::from("#33FF99"),
                title: Some(String::from("Attempted Overwrite")),
            },
        )
        .expect("third join");
    let CollabServerEvent::SessionState { session: s3 } = ev3 else {
        panic!("expected SessionState");
    };
    assert_eq!(s3.title, "Berlin Dub Session");

    // Reload manager from disk -> persisted title survives restart
    let reloaded = CollabSessionManager::new(
        SessionStorageBackend::new(dir.path(), None).expect("reload storage"),
    );
    let persisted = reloaded
        .create_or_get_session(Some("room_alpha01"), None, None)
        .expect("reload room");
    assert_eq!(persisted.title, "Berlin Dub Session");

    // 5. Oversized titles with control chars are safely sanitized and bounded to <= 128 chars
    let long_title = format!("Neon\n{}\t", "X".repeat(300));
    let ev_long = mgr
        .handle_client_message(
            "room_bounded1",
            CollabClientMessage::Join {
                peer_id: String::from("p4"),
                display_name: String::from("Max"),
                color_hex: String::from("#FFAA00"),
                title: Some(long_title),
            },
        )
        .expect("bounded join");
    let CollabServerEvent::SessionState { session: s_long } = ev_long else {
        panic!("expected SessionState");
    };
    assert_eq!(s_long.title.chars().count(), 128);
    assert!(!s_long.title.chars().any(char::is_control));
}

#[test]
fn m40_8b_als12_export_serializes_song_row_and_constructor_warp_markers_accurately() {
    let mut ws = TonaWorkspace::new_starter("Warp Export Test", 120.0);
    ws.master_source = String::from(
        "\
bpm: 120
vox = Audio(warp: #complex_pro)
chop = AudioClip(\"audio/loop.wav\", warp: #beats, warp_markers: \"0->0, 1.5->2, 4->4\")

song {
    vox 1 \"audio/vox_take.wav\" from: 2beats dur: 4beats bpm: 120 warp_markers: \"0->0, 1->1.5, 2.5->3, 4->4\"
    chop 2 \"audio/loop.wav\" dur: 4beats
}
",
    );
    ws.upsert_track_with_path(
        "vox",
        "Vox",
        "#00E5FF",
        "tracks/vox.tona",
        "vox = Audio(warp: #complex_pro)\n",
    );
    ws.upsert_track_with_path(
        "chop",
        "Chop",
        "#FF8800",
        "tracks/chop.tona",
        "chop = AudioClip(\"audio/loop.wav\", warp: #beats, warp_markers: \"0->0, 1.5->2, 4->4\")\n",
    );

    let als_bytes = export_workspace_to_ableton_als_bytes(&ws);
    let xml = decompress_ableton_als_bytes(&als_bytes).expect("decompress .als");

    // Verify globally unique monotonic element Ids across the entire LiveSet
    let mut seen_ids = BTreeSet::new();
    let mut max_id = 0_u32;
    for chunk in xml.split(" Id=\"").skip(1) {
        if let Some(end_q) = chunk.find('"') {
            let token = &chunk[..end_q];
            if !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit()) {
                let id: u32 = token.parse().expect("numeric Live 12 Id");
                assert!(seen_ids.insert(id), "duplicate Live 12 Id={id}");
                max_id = max_id.max(id);
            }
        }
    }
    assert!(!seen_ids.is_empty());
    let next_pointee: u32 = xml
        .split("<NextPointeeId Value=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .expect("NextPointeeId attr")
        .parse()
        .expect("NextPointeeId");
    assert!(next_pointee > max_id);

    let markers = parse_als_warp_markers(&xml);
    // Clip 1 (`vox`, from_beat=2, bpm=120 -> 0.5s/beat):
    //   (2+0)*0.5=1.0 -> 0.0, (2+1)*0.5=1.5 -> 1.5, (2+2.5)*0.5=2.25 -> 3.0, (2+4)*0.5=3.0 -> 4.0
    // Clip 2 (`chop`, from_beat=0, bpm=120 -> 0.5s/beat):
    //   0.0 -> 0.0, 0.75 -> 2.0, 2.0 -> 4.0
    assert_eq!(
        markers.len(),
        7,
        "expected 4 vox + 3 chop WarpMarkers, got: {markers:?}"
    );
    let vox_m = &markers[..4];
    let expected_vox = [(1.0, 0.0), (1.5, 1.5), (2.25, 3.0), (3.0, 4.0)];
    for (idx, &(exp_sec, exp_beat)) in expected_vox.iter().enumerate() {
        assert!((vox_m[idx].1 - exp_sec).abs() < 1e-3, "vox[{idx}] sec");
        assert!((vox_m[idx].2 - exp_beat).abs() < 1e-3, "vox[{idx}] beat");
        if idx > 0 {
            assert!(vox_m[idx].0 > vox_m[idx - 1].0, "monotonic WarpMarker Id");
            assert!(
                vox_m[idx].1 > vox_m[idx - 1].1,
                "strictly increasing SecTime"
            );
            assert!(
                vox_m[idx].2 > vox_m[idx - 1].2,
                "strictly increasing BeatTime"
            );
        }
    }
    let chop_m = &markers[4..];
    let expected_chop = [(0.0, 0.0), (0.75, 2.0), (2.0, 4.0)];
    for (idx, &(exp_sec, exp_beat)) in expected_chop.iter().enumerate() {
        assert!((chop_m[idx].1 - exp_sec).abs() < 1e-3, "chop[{idx}] sec");
        assert!((chop_m[idx].2 - exp_beat).abs() < 1e-3, "chop[{idx}] beat");
    }
}

#[test]
fn m40_8b_abutting_audio_clip_crossfade_renders_true_dual_voice_equal_power_overlap() {
    let bank = BTreeMap::from([
        (
            String::from("audio/take_a.wav"),
            make_sine_buffer(440.0, 0.5, 10 * SPB),
        ),
        (
            String::from("audio/take_b.wav"),
            make_sine_buffer(660.0, 0.5, 10 * SPB),
        ),
    ]);

    // Case A: Two split abutting audio clips (gap == 0, incoming `from: 4beats`) -> centered [3.0, 5.0] overlap
    let split_abutting = "\
bpm: 120
automix: off
vox = Audio()
song {
    vox 1 \"audio/take_a.wav\" dur: 4beats name: \"part_a\"
    vox 2 \"audio/take_b.wav\" from: 4beats dur: 4beats name: \"part_b\"
}
";
    let with_markers = upsert_clip_warp_markers_ast(
        split_abutting,
        "vox",
        "part_a",
        Some(0.0),
        Some(4.0),
        &[
            WarpMarkerPointSpec {
                source_beat: 0.0,
                target_beat: 0.0,
            },
            WarpMarkerPointSpec {
                source_beat: 4.0,
                target_beat: 4.0,
            },
        ],
    )
    .expect("attach warp_markers");
    let lens = extract_document_lens(&with_markers);
    let crossfaded = set_adjacent_clip_crossfade_ast(
        &with_markers,
        &lens,
        &AdjacentClipCrossfadeSpec {
            track_id: "vox",
            outgoing_clip_id: "part_a",
            outgoing_start_beat: Some(0.0),
            outgoing_fade_in_beats: 0.0,
            incoming_clip_id: "part_b",
            incoming_start_beat: Some(4.0),
            incoming_fade_out_beats: 0.0,
            crossfade_beats: 2.0,
            curve_tag: Some("#equal_power"),
        },
    )
    .expect("apply 2-beat crossfade to abutting split clips");
    assert!(
        crossfaded.contains("warp_markers: \"0->0, 4->4\""),
        "must preserve sibling warp_markers:\n{crossfaded}"
    );
    assert!(
        crossfaded.contains("crossfade: #equal_power")
            && crossfaded.contains("fade_out: 2beats")
            && crossfaded.contains("fade_in: 2beats"),
        "expected crossfade props:\n{crossfaded}"
    );

    let pcm = render_with_bank(&crossfaded, &bank, 8.0);
    let steady_a = rms(&pcm[SPB..2 * SPB]);
    let steady_b = rms(&pcm[6 * SPB..7 * SPB]);
    assert!(steady_a > 0.25 && (steady_a - steady_b).abs() < 0.015);

    // Midpoint [3.75..4.25] beats AND every 100ms slice across [3.0..5.0] must stay within 1.5 dB (0 silence dip!)
    let mid_slice = &pcm[(4 * SPB - SPB / 4)..(4 * SPB + SPB / 4)];
    let mid_db = 20.0 * (rms(mid_slice) / steady_a).log10();
    assert!(
        mid_db.abs() <= 1.5,
        "midpoint crossfade RMS drifted by {mid_db:+.2} dB (expected within +-1.5 dB):\n{crossfaded}"
    );
    for (w_idx, win) in pcm[3 * SPB..5 * SPB]
        .as_chunks::<4_800>()
        .0
        .iter()
        .enumerate()
    {
        let win_db = 20.0 * (rms(win) / steady_a).log10();
        assert!(
            win_db.abs() <= 1.5,
            "crossfade window {w_idx} dipped/peaked {win_db:+.2} dB (expected within +-1.5 dB)"
        );
    }
    // Both outgoing 440 Hz and incoming 660 Hz voices sound simultaneously at ~0.707x amplitude
    let ref_440 = goertzel_mag(&pcm[SPB..2 * SPB], 440.0, f64::from(SR));
    let mid_440 = goertzel_mag(mid_slice, 440.0, f64::from(SR)) / ref_440;
    let mid_660 = goertzel_mag(mid_slice, 660.0, f64::from(SR)) / ref_440;
    assert!(
        (0.55..=0.85).contains(&mid_440) && (0.55..=0.85).contains(&mid_660),
        "expected simultaneous dual voices (~0.707), got 440={mid_440:.3} 660={mid_660:.3}"
    );

    // Case B: Two abutting clips with `from == 0` -> extends outgoing across [4.0, 5.0] keeping incoming from >= 0
    let zero_from_src = "\
bpm: 120
automix: off
vox = Audio()
song {
    vox 1 \"audio/take_a.wav\" dur: 4beats name: \"head\"
    vox 2 \"audio/take_b.wav\" dur: 4beats name: \"tail\"
}
";
    let zero_from_xf = set_adjacent_clip_crossfade_ast(
        zero_from_src,
        &extract_document_lens(zero_from_src),
        &AdjacentClipCrossfadeSpec {
            track_id: "vox",
            outgoing_clip_id: "head",
            outgoing_start_beat: Some(0.0),
            outgoing_fade_in_beats: 0.0,
            incoming_clip_id: "tail",
            incoming_start_beat: Some(4.0),
            incoming_fade_out_beats: 0.0,
            crossfade_beats: 1.0,
            curve_tag: Some("#equal_power"),
        },
    )
    .expect("apply crossfade with from == 0");
    let pcm_b = render_with_bank(&zero_from_xf, &bank, 8.0);
    let mid_b = &pcm_b[(4 * SPB + SPB / 4)..(4 * SPB + 3 * SPB / 4)];
    let mid_b_db = 20.0 * (rms(mid_b) / steady_a).log10();
    assert!(
        mid_b_db.abs() <= 1.5,
        "from==0 abutting crossfade midpoint drifted {mid_b_db:+.2} dB:\n{zero_from_xf}"
    );

    // Case C: Single sine clip physically split via SongClipMutation::Split then crossfaded -> zero silence dip
    let single_clip = r#"bpm: 120
automix: off
vox = Audio()
song {
    vox 1 "audio/take_a.wav" dur: 2bars name: "take"
}
"#;
    let (split_src, _) = apply_song_clip_mutation_to_source(
        single_clip,
        "vox",
        "take",
        &SongClipMutation::Split { split_bar: 2.0 },
        &extract_document_lens(single_clip),
    )
    .expect("split clip at bar 2");
    let split_xf = set_adjacent_clip_crossfade_ast(
        &split_src,
        &extract_document_lens(&split_src),
        &AdjacentClipCrossfadeSpec {
            track_id: "vox",
            outgoing_clip_id: "vox_1",
            outgoing_start_beat: Some(0.0),
            outgoing_fade_in_beats: 0.0,
            incoming_clip_id: "vox_2",
            incoming_start_beat: Some(4.0),
            incoming_fade_out_beats: 0.0,
            crossfade_beats: 1.0,
            curve_tag: Some("#lin"),
        },
    )
    .expect("crossfade split sine clip");
    let pcm_c = render_with_bank(&split_xf, &bank, 8.0);
    let mid_c_db = 20.0 * (rms(&pcm_c[(4 * SPB - 4_800)..(4 * SPB + 4_800)]) / steady_a).log10();
    assert!(
        mid_c_db.abs() <= 1.5,
        "split single-file crossfade drifted {mid_c_db:+.2} dB:\n{split_xf}"
    );
}

#[test]
fn m40_8b_collab_join_title_enforces_rbac_and_broadcasts_adopted_state_to_room_peers() {
    let dir = tempdir().expect("tempdir");
    let mgr =
        CollabSessionManager::new(SessionStorageBackend::new(dir.path(), None).expect("storage"));
    let now_s = current_unix_ms() / 1_000;

    let _seeded_rbac = mgr
        .create_or_get_session(Some("room_rbac_bcast01"), None, Some("bpm: 120\n"))
        .expect("seed untitled RBAC room");
    // (a) ReadOnlyViewer and CommentOnly joining an untitled room with `title: Some(...)`
    // join presence normally WITHOUT mutating or persisting `session.title`.
    let (_, initial_view, peer1_rx) = mgr
        .subscribe_session_with_id("room_rbac_bcast01")
        .expect("Peer 1 subscribe untitled room");
    assert_eq!(initial_view.title, DEFAULT_SESSION_TITLE);

    let viewer_tok =
        mgr.mint_capability_token("room_rbac_bcast01", SessionRole::ReadOnlyViewer, 600);
    let viewer_join_ev = mgr
        .handle_authenticated_client_message(
            "room_rbac_bcast01",
            Some(SessionRole::ReadOnlyViewer),
            Some(&viewer_tok),
            now_s,
            CollabClientMessage::Join {
                peer_id: String::from("viewer_1"),
                display_name: String::from("Eve"),
                color_hex: String::from("#888888"),
                title: Some(String::from("Hijacked Title")),
            },
        )
        .expect("viewer join");
    let CollabServerEvent::SessionState {
        session: viewer_view,
    } = viewer_join_ev
    else {
        panic!("expected SessionState for ReadOnlyViewer Join, got: {viewer_join_ev:?}");
    };
    assert_eq!(viewer_view.title, DEFAULT_SESSION_TITLE);
    assert!(
        viewer_view.peers.iter().any(|p| p.peer_id == "viewer_1"),
        "viewer should still join presence"
    );

    let comment_join_ev = mgr
        .handle_role_checked_client_message(
            "room_rbac_bcast01",
            SessionRole::CommentOnly,
            CollabClientMessage::Join {
                peer_id: String::from("commenter_1"),
                display_name: String::from("Mallory"),
                color_hex: String::from("#AAAAAA"),
                title: Some(String::from("Commenter Hijack")),
            },
        )
        .expect("comment-only join");
    let CollabServerEvent::SessionState {
        session: comment_view,
    } = comment_join_ev
    else {
        panic!("expected SessionState for CommentOnly Join");
    };
    assert_eq!(comment_view.title, DEFAULT_SESSION_TITLE);

    // Also verify a ReadOnlyViewer joining a brand-new room before anyone else never hijacks its default title
    let viewer_new_ev = mgr
        .handle_role_checked_client_message(
            "room_viewer_first1",
            SessionRole::ReadOnlyViewer,
            CollabClientMessage::Join {
                peer_id: String::from("viewer_first"),
                display_name: String::from("Eve"),
                color_hex: String::from("#888888"),
                title: Some(String::from("Hijacked Fresh Room")),
            },
        )
        .expect("viewer first join");
    let CollabServerEvent::SessionState {
        session: viewer_new_view,
    } = viewer_new_ev
    else {
        panic!("expected SessionState");
    };
    let expected_default_title =
        tonalang::collab::resolve_session_display_title(None, tonalang::DEFAULT_INITIAL_SCRIPT);
    assert_eq!(viewer_new_view.title, expected_default_title);

    let reloaded_check = CollabSessionManager::new(
        SessionStorageBackend::new(dir.path(), None).expect("reload storage after viewer"),
    );
    assert_eq!(
        reloaded_check
            .create_or_get_session(Some("room_rbac_bcast01"), None, None)
            .expect("load room_rbac_bcast01")
            .title,
        DEFAULT_SESSION_TITLE
    );
    assert_eq!(
        reloaded_check
            .create_or_get_session(Some("room_viewer_first1"), None, None)
            .expect("load room_viewer_first1")
            .title,
        expected_default_title
    );
    // Drain any presence events emitted by the viewer/commenter joins before Peer 2 joins
    let mut leaked_title_bcast = false;
    while let Ok(ev) = peer1_rx.try_recv() {
        if let CollabServerEvent::SessionState { session } = ev
            && session.title != DEFAULT_SESSION_TITLE
        {
            leaked_title_bcast = true;
        }
    }
    assert!(
        !leaked_title_bcast,
        "unprivileged joins must never broadcast a mutated SessionState title"
    );

    // (b) Write-authorized Peer 2 joins the untitled room with `title: Some("Neon Bass Session")`:
    // Peer 1's broadcast receiver immediately receives `CollabServerEvent::SessionState` with the adopted title!
    let producer_tok = mgr.mint_capability_token("room_rbac_bcast01", SessionRole::Producer, 600);
    let peer2_ev = mgr
        .handle_authenticated_client_message(
            "room_rbac_bcast01",
            Some(SessionRole::Producer),
            Some(&producer_tok),
            now_s,
            CollabClientMessage::Join {
                peer_id: String::from("peer_2"),
                display_name: String::from("Grace"),
                color_hex: String::from("#FF3399"),
                title: Some(String::from("Neon Bass Session")),
            },
        )
        .expect("Producer Peer 2 join");
    let CollabServerEvent::SessionState {
        session: peer2_view,
    } = peer2_ev
    else {
        panic!("expected SessionState for Peer 2");
    };
    assert_eq!(peer2_view.title, "Neon Bass Session");

    let mut broadcasted_events = Vec::new();
    while let Ok(ev) = peer1_rx.try_recv() {
        broadcasted_events.push(ev);
    }
    let adopted_state = broadcasted_events.iter().find_map(|ev| match ev {
        CollabServerEvent::SessionState { session } => Some(session.as_ref()),
        _ => None,
    });
    let adopted = adopted_state.expect(
        "Peer 1 subscriber must immediately receive CollabServerEvent::SessionState when Peer 2 adopts room title",
    );
    assert_eq!(adopted.title, "Neon Bass Session");
    assert!(
        adopted.peers.iter().any(|p| p.peer_id == "peer_2"),
        "broadcasted SessionState must include joining Peer 2 in peers"
    );

    // Reload from disk confirms Producer's adopted title persisted atomically
    let reloaded_after_prod = CollabSessionManager::new(
        SessionStorageBackend::new(dir.path(), None).expect("reload storage after producer"),
    );
    assert_eq!(
        reloaded_after_prod
            .create_or_get_session(Some("room_rbac_bcast01"), None, None)
            .expect("reload room after producer")
            .title,
        "Neon Bass Session"
    );
}

#[test]
fn m40_8b_brand_free_completion_catalog_and_pwa_strategy_none_docs_ci() {
    let banned_brands = [
        "tb-303",
        "tr-808",
        "tr-909",
        "rhodes",
        "wurlitzer",
        "juno",
        "moog",
        "dx7",
        "op-1",
        "mpc",
        "ableton",
        "serum",
        "massive",
        "fabfilter",
        "pro-q",
        "pro_q",
        "proq",
        "roland",
        "yamaha",
        "korg",
        "fender",
        "minimoog",
        "prophet",
        "oberheim",
    ];
    let assert_brand_free_items = |surface: &str, items: &[CompletionItem]| {
        assert!(!items.is_empty(), "{surface} returned empty completions");
        for item in items {
            let detail = item.detail.as_deref().unwrap_or("");
            let hay = format!("{} {detail}", item.label).to_ascii_lowercase();
            for brand in banned_brands {
                assert!(
                    !hay.contains(brand),
                    "{surface} item '{}' leaked commercial brand '{brand}': {hay}",
                    item.label
                );
            }
        }
    };

    let all_items = get_completions("");
    let acid = all_items
        .iter()
        .find(|item| item.label == "acid" && item.kind == "instrument")
        .expect("acid toolkit completion");
    assert_eq!(
        acid.detail.as_deref(),
        Some("Pre-loaded resonant acid bass synth with drive saturation")
    );
    assert_brand_free_items("get_completions(\"\")", &all_items);
    assert_brand_free_items(
        "get_completions_at(\"x = \", 1, 4)",
        &get_completions_at("x = ", 1, 4),
    );
    assert_brand_free_items(
        "get_completions_at(\"lead = Saw()\\nlead.\", 2, 5)",
        &get_completions_at(
            r#"lead = Saw()
lead."#,
            2,
            5,
        ),
    );
    assert_brand_free_items(
        "get_completions_at(\"kick = Drum(#kick)\\nkick.\", 2, 5)",
        &get_completions_at(
            r#"kick = Drum(#kick)
kick."#,
            2,
            5,
        ),
    );
    assert_brand_free_items(
        "get_completions_at(\"vox = Sample(\\\"a.wav\\\")\\nvox.\", 2, 4)",
        &get_completions_at(
            r#"vox = Sample("a.wav")
vox."#,
            2,
            4,
        ),
    );
    assert_brand_free_items(
        "get_completions_at(\"bus = Bus(lead)\\nbus.\", 2, 4)",
        &get_completions_at(
            r#"bus = Bus(lead)
bus."#,
            2,
            4,
        ),
    );
    assert_brand_free_items(
        "get_touch_completions(\"x = \", 4)",
        &get_touch_completions("x = ", 4),
    );
    assert_brand_free_items(
        "get_touch_completions(\"lead = Saw()\\nlead.\", 18)",
        &get_touch_completions(
            r#"lead = Saw()
lead."#,
            18,
        ),
    );
    for recv_kind in [
        "synth",
        "drum",
        "sample",
        "bus",
        "pattern",
        "number_unit",
        "fx_eq",
        "fx_filter",
        "fx_comp",
        "fx_time",
        "param_target",
        "generic",
    ] {
        assert_brand_free_items(
            &format!("receiver_method_completions({recv_kind})"),
            &receiver_method_completions(recv_kind),
        );
    }
    for device_type in [
        "Reverb",
        "TinePiano",
        "ReedPiano",
        "LadderFilter",
        "Delay",
        "PolySynth",
        "Chorus",
    ] {
        for preset in get_factory_device_presets(device_type) {
            let hay = format!(
                "{} {}",
                preset.name,
                preset.description.as_deref().unwrap_or("")
            )
            .to_ascii_lowercase();
            for brand in banned_brands {
                assert!(
                    !hay.contains(brand),
                    "factory preset '{}' on {device_type} leaked commercial brand '{brand}': {hay}",
                    preset.name
                );
            }
        }
    }
    for hover_symbol in [
        "Warp",
        "MultibandComp",
        "DynamicEq",
        "Acid303",
        "LadderFilter",
        "ZdfFilter",
        "Nitro",
        "PhaseDistortion",
        "Subharmonic",
        "Synth",
        "Fm",
        "FilterSelection",
    ] {
        let src = format!("node = {hover_symbol}()\n");
        let col = src.find(hover_symbol).expect("symbol offset") + 1;
        let hover = get_hover_info(&src, 1, col)
            .unwrap_or_else(|| panic!("expected hover info for {hover_symbol}"));
        let hay = format!(
            "{} {} {}",
            hover.title.as_deref().unwrap_or(""),
            hover.contents,
            hover.detail.as_deref().unwrap_or("")
        )
        .to_ascii_lowercase();
        for brand in banned_brands {
            assert!(
                !hay.contains(brand),
                "hover on '{hover_symbol}' leaked commercial brand '{brand}': {hay}"
            );
        }
    }

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let catalog_src =
        std::fs::read_to_string(repo_root.join("crates/tonalang/src/completion/catalog/mod.rs"))
            .expect("read catalog/mod.rs");
    assert!(
        !catalog_src.contains("BRAND_DOC_REPLACEMENTS")
            && !catalog_src.contains("scrub_commercial_brand_terms"),
        "completion catalog must not use post-hoc string replacement tables"
    );
    for rel in [
        "RELEASING.md",
        ".github/workflows/rust.yml",
        ".github/workflows/release.yml",
        ".github/workflows/pages.yml",
    ] {
        let content = std::fs::read_to_string(repo_root.join(rel)).expect(rel);
        let build_lines: Vec<&str> = content
            .lines()
            .filter(|l| l.contains("flutter build web --wasm --release"))
            .collect();
        assert!(!build_lines.is_empty(), "{rel} missing flutter build web");
        for line in build_lines {
            assert!(
                line.contains("--no-web-resources-cdn") && !line.contains("--pwa-strategy"),
                "{rel} must pass `--no-web-resources-cdn` without deprecated `--pwa-strategy`: {line}"
            );
        }
    }
}
