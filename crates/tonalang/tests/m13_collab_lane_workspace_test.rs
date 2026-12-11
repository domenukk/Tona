//! Integration tests for `M13.7: Multi-user lane workspace sync + peer highlighting`.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use tonalang::collab::{
    CollabClientMessage, CollabClientReplica, CollabIntentOp, CollabServerEvent,
    CollabServerHandle, CollabSessionManager, EphemeralPresenceChannel, OpLogRecord, PeerFocus,
    PeerPresenceFrame, SessionRejectReason, SessionStorageBackend, SurgicalSpanEditOp,
    TextSpanPatch, compute_tree_sha256,
};
use tungstenite::{Message, connect};

type WsClient = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>;

fn connect_ws_client(url: &str) -> WsClient {
    let (mut ws, _) = connect(url).expect("Connect WebSocket client");
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_mut() {
        s.set_read_timeout(Some(Duration::from_millis(250)))
            .expect("Set WS read timeout");
    }
    ws
}

fn read_ws_until<F>(ws: &mut WsClient, predicate: F) -> CollabServerEvent
where
    F: Fn(&CollabServerEvent) -> bool,
{
    for _ in 0..80 {
        match ws.read() {
            Ok(Message::Text(txt)) => {
                let ev: CollabServerEvent =
                    serde_json::from_str(txt.as_ref()).expect("Deserialize CollabServerEvent");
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
            Err(e) => panic!("Unexpected WebSocket read error: {e}"),
        }
    }
    panic!("Timed out waiting for matching CollabServerEvent");
}

fn send_ws_msg(ws: &mut WsClient, msg: &CollabClientMessage) {
    let payload = serde_json::to_string(msg).expect("Serialize CollabClientMessage");
    ws.send(Message::Text(payload.into()))
        .expect("Send WebSocket message");
}

fn seed_three_file_lane_workspace() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    files.insert(
        String::from("main.tona"),
        String::from(
            r#"bpm: 128
root: C3
scale: #minor

use "tracks/kick.tona"
use "tracks/bass.tona"

#intro 4bars { }
#drop 4bars { }

song {
    #intro
    #drop
}
"#,
        ),
    );
    files.insert(
        String::from("tracks/kick.tona"),
        String::from(
            r#"kick = Drum(#kick, punch: 0.75, decay: 180ms)

mix {
    kick  0db  pan: 0
}

#drop {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
}
"#,
        ),
    );
    files.insert(
        String::from("tracks/bass.tona"),
        String::from(
            r#"bass = Saw(cutoff: 320hz, decay: 220ms)
    .lpf(1200hz, res: 0.4)

mix {
    bass  -4db  pan: -0.1
}

#drop {
    bass [C2 C2 Eb2 C2  F2 F2 G2 Bb1]
}
"#,
        ),
    );
    files
}

#[test]
fn test_m13_7_two_ws_clients_concurrent_lane_file_edits_converge_without_cross_file_shift() {
    let unique_suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let temp_dir: PathBuf =
        std::env::temp_dir().join(format!("tona_m13_7_ws_lane_sync_{unique_suffix}"));

    let storage = SessionStorageBackend::new(&temp_dir, None).expect("Create storage");
    let manager = CollabSessionManager::new(storage);
    let server = CollabServerHandle::spawn("127.0.0.1:0", manager).expect("Spawn server");

    let initial_files = seed_three_file_lane_workspace();
    let created = server
        .manager()
        .create_or_get_session(
            Some("m137lanesync"),
            Some("M13.7 Lane Workspace"),
            initial_files.get("main.tona").map(String::as_str),
        )
        .expect("Create session");
    assert_eq!(created.session_hash, "m137lanesync");
    let initial_tree_hash = server
        .manager()
        .seed_multi_file_workspace("m137lanesync", initial_files.clone())
        .expect("Seed 3-file workspace");

    let ws_url = server.ws_session_url("m137lanesync");
    let mut ws_a = connect_ws_client(&ws_url);
    let mut ws_b = connect_ws_client(&ws_url);

    let mut replica_a = CollabClientReplica::new("@alice", 0, "");
    let mut replica_b = CollabClientReplica::new("@bob", 0, "");

    let init_ev_a = read_ws_until(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    let init_ev_b = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    replica_a
        .apply_server_event(&init_ev_a)
        .expect("Apply init SessionState on A");
    replica_b
        .apply_server_event(&init_ev_b)
        .expect("Apply init SessionState on B");
    assert_eq!(replica_a.files.len(), 3);
    assert_eq!(replica_a.files, initial_files);
    assert_eq!(replica_b.files, initial_files);
    assert_eq!(replica_a.tree_hash, initial_tree_hash);

    // Client A edits `tracks/kick.tona` at base_revision: 1 (`0.75` -> `0.925`, +1 byte).
    // Client B concurrently edits `tracks/bass.tona` at stale base_revision: 1 (`1200hz` -> `1850hz`, later byte offset).
    // If cross-file rebase occurred, Client B's span on `tracks/bass.tona` would shift by +1 byte and corrupt `tracks/bass.tona`!
    let kick_src = &initial_files["tracks/kick.tona"];
    let kick_pos = kick_src.find("0.75").expect("find 0.75 in kick.tona");
    let bass_src = &initial_files["tracks/bass.tona"];
    let bass_pos = bass_src.find("1200hz").expect("find 1200hz in bass.tona");
    assert!(
        bass_pos > kick_pos,
        "bass edit offset must be after kick edit offset so any cross-file rebase bug would shift it"
    );

    let edit_kick = CollabClientMessage::SurgicalEdit {
        op: SurgicalSpanEditOp::for_file(
            "@alice",
            1,
            "tracks/kick.tona",
            kick_pos,
            kick_pos + "0.75".len(),
            "0.925",
            "Boost kick punch to 0.925",
        ),
    };
    let edit_bass = CollabClientMessage::SurgicalEdit {
        op: SurgicalSpanEditOp::for_file(
            "@bob",
            1,
            "tracks/bass.tona",
            bass_pos,
            bass_pos + "1200hz".len(),
            "1850hz",
            "Open bass lpf to 1850hz",
        ),
    };

    send_ws_msg(&mut ws_a, &edit_kick);
    let rev2_a = read_ws_until(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 2, .. })
    });
    let rev2_b = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 2, .. })
    });
    if let CollabServerEvent::EditApplied {
        ref relative_path,
        rebased_start_byte,
        ..
    } = rev2_a
    {
        assert_eq!(relative_path, "tracks/kick.tona");
        assert_eq!(rebased_start_byte, kick_pos);
    }
    replica_a.apply_server_event(&rev2_a).expect("replica_a r2");
    replica_b.apply_server_event(&rev2_b).expect("replica_b r2");

    // Client B sends its concurrent edit computed against base_revision: 1
    send_ws_msg(&mut ws_b, &edit_bass);
    let rev3_a = read_ws_until(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 3, .. })
    });
    let rev3_b = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 3, .. })
    });
    if let CollabServerEvent::EditApplied {
        ref relative_path,
        rebased_start_byte,
        rebased_end_byte,
        ..
    } = rev3_a
    {
        assert_eq!(relative_path, "tracks/bass.tona");
        assert_eq!(
            rebased_start_byte, bass_pos,
            "Edit on tracks/bass.tona must not shift due to prior edit on tracks/kick.tona"
        );
        assert_eq!(rebased_end_byte, bass_pos + "1200hz".len());
    }
    replica_a.apply_server_event(&rev3_a).expect("replica_a r3");
    replica_b.apply_server_event(&rev3_b).expect("replica_b r3");

    assert_eq!(replica_a.files, replica_b.files);
    assert_eq!(replica_a.tree_hash, replica_b.tree_hash);
    assert!(
        replica_a.files["tracks/kick.tona"].contains("punch: 0.925"),
        "tracks/kick.tona: {}",
        replica_a.files["tracks/kick.tona"]
    );
    assert!(
        replica_a.files["tracks/bass.tona"].contains(".lpf(1850hz, res: 0.4)"),
        "tracks/bass.tona: {}",
        replica_a.files["tracks/bass.tona"]
    );
    assert_eq!(replica_a.files["main.tona"], initial_files["main.tona"]);

    let server_view = server
        .manager()
        .create_or_get_session(Some("m137lanesync"), None, None)
        .expect("Query server session view");
    assert_eq!(server_view.files, replica_a.files);
    assert_eq!(compute_tree_sha256(&server_view.files), replica_a.tree_hash);
    // The recomposed session source is formatter-canonical (SPEC §18.5: `khz` at 1000 Hz and up),
    // so the raw lane-file edit `1850hz` is written as `1.85khz` there.
    assert!(
        server_view.source.contains("punch: 0.925")
            && server_view.source.contains(".lpf(1.85khz, res: 0.4)"),
        "Recomposed session.source must include edits from tracks/kick.tona and tracks/bass.tona: {}",
        server_view.source
    );
    // The lens reports the literal in its written unit; the canonical source writes `1.85khz`.
    let bass_cutoff_lens = server_view.lens.in_code_values.iter().find(|v| {
        let hz_per_unit = if v.unit.as_deref() == Some("khz") {
            1000.0
        } else {
            1.0
        };
        v.owner_id == "bass"
            && v.param_name == "cutoff"
            && v.numeric_value
                .is_some_and(|n| (n * hz_per_unit - 1850.0).abs() < 0.1)
    });
    assert!(
        bass_cutoff_lens.is_some(),
        "CollabSessionManager::apply_surgical_edit on tracks/bass.tona must refresh server_view.lens via sync_lens_and_hot_reload_runtime: {:?}",
        server_view.lens.in_code_values
    );

    drop(server);
    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
}

#[test]
fn test_m13_7_cross_track_modulation_and_dynamic_registry_bounds_and_enums() {
    let src = r#"bpm: 128
root: C3
scale: #minor

bass = Saw(cutoff: 420hz, decay: 200ms).lpf(1200hz, res: 0.4)
lfo_a = LFO(rate: 0.5hz, depth: 0.35)
lfo_a -> bass.cutoff

#drop 4bars {
    bass [C2 _ Eb2 _  F2 _ G2 _] * 2
}

song {
    #drop
}
"#;
    let lane_ws = tonalang::workspace::lanes::explode_into_lane_files(src)
        .expect("explode_into_lane_files should succeed");
    assert!(
        lane_ws.main_source.contains("lfo_a = LFO(")
            && lane_ws.main_source.contains("lfo_a -> bass.cutoff"),
        "Cross-track modulation `lfo_a -> bass.cutoff` must stay in main.tona after modulator declaration: {}",
        lane_ws.main_source
    );
    let bass_lane = lane_ws.lane("bass").expect("bass lane should exist");
    assert!(
        !bass_lane.source.contains("lfo_a ->"),
        "Cross-track modulation must not be hoisted into tracks/bass.tona before lfo_a is declared"
    );
    let rejoined = tonalang::workspace::lanes::join_lane_files(&lane_ws);
    let lfo_decl_pos = rejoined.find("lfo_a = LFO(").expect("find lfo_a decl");
    let lfo_mod_pos = rejoined
        .find("lfo_a -> bass.cutoff")
        .expect("find lfo_a modulation");
    assert!(
        lfo_mod_pos > lfo_decl_pos,
        "Rejoined script must keep `lfo_a -> bass.cutoff` after `lfo_a = LFO(...)`: {rejoined}"
    );
    let compiled = tonalang::compile(&rejoined)
        .graph
        .expect("compile rejoined script");
    assert!(
        compiled
            .connections
            .iter()
            .any(|c| c.source_id == "lfo_a" && c.target_id.contains("bass")),
        "Rejoined script must preserve lfo_a -> bass modulation connection: {:?}",
        compiled.connections
    );

    let lens = tonalang::lens::extract_document_lens(&rejoined);
    let lfo_rate_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.owner_id == "lfo_a" && v.param_name == "rate")
        .expect("find lfo_a.rate lens");
    assert!(
        lfo_rate_lens.min_value >= 0.0 && lfo_rate_lens.max_value >= 20.0,
        "ModuleRegistry bounds must populate lfo_a.rate lens: {lfo_rate_lens:?}"
    );
}

#[test]
fn test_regression_extract_step_symbol_never_spawns_phantom_x_synth_node() {
    let compiled_default = tonalang::compile(tonalang::DEFAULT_INITIAL_SCRIPT);
    assert!(
        compiled_default.diagnostics.is_empty(),
        "DEFAULT_INITIAL_SCRIPT must compile with 0 diagnostics: {:?}",
        compiled_default.diagnostics
    );
    let graph = compiled_default
        .graph
        .expect("DEFAULT_INITIAL_SCRIPT graph");
    for glyph in ["x", "o", "X"] {
        assert!(
            !graph.nodes.contains_key(glyph),
            "Pattern step multiplication (`{glyph}*2` / `{glyph}*4`) must never provision a phantom `{glyph}` node in graph.nodes: {:?}",
            graph.nodes.keys().collect::<Vec<_>>()
        );
        assert!(
            !graph.events.iter().any(|ev| ev.target_id == glyph),
            "Pattern step multiplication must never schedule events on phantom target `{glyph}`"
        );
    }
    let tracks: Vec<String> = tonalang::stem_export::classify_generator_tracks(&graph)
        .into_iter()
        .map(|d| d.track_id)
        .collect();
    assert_eq!(
        tracks,
        vec![
            String::from("climax_strings"),
            String::from("crash"),
            String::from("dream_bell"),
            String::from("hat_c"),
            String::from("hat_o"),
            String::from("keys"),
            String::from("kick"),
            String::from("lead"),
            String::from("pad"),
            String::from("ride"),
            String::from("rim"),
            String::from("riser"),
            String::from("snare"),
            String::from("tom_fill"),
            String::from("vinyl"),
            String::from("warm_bass"),
        ],
        "Generator track classification must contain only the 16 declared starter tracks, never phantom `x`"
    );

    // Also verify `Cm9*2` and `Gm7*2` inside `harmony [...]` and melodic patterns unwrap `*` cleanly
    let harmony_mult_src = r#"bpm: 126
root: C3
scale: #minor

harmony [Cm9:1bar * 2  Gm7:1bar * 2]
pad = PolySynth(waveform: #saw, cutoff: 1800hz)

#main 4bars {
    pad harmony
}

song {
    #main
}
"#;
    let compiled_h = tonalang::compile(harmony_mult_src);
    assert!(
        compiled_h.diagnostics.is_empty(),
        "harmony with `* 2` step repeats must compile with 0 diagnostics: {:?}",
        compiled_h.diagnostics
    );
    let h_graph = compiled_h.graph.expect("harmony_mult_src graph");
    assert!(
        h_graph.events.iter().any(|ev| ev.target_id == "pad"),
        "pad consuming `harmony [Cm9:1bar * 2 Gm7:1bar * 2]` must schedule chord events"
    );
}

#[test]
fn test_regression_dynamic_module_registry_param_validation_bounds_and_enum_tags() {
    let src = r#"bpm: 128
root: C3
scale: #minor

super_lead = PolySynth(waveform: #supersaw, cutoff: 2400hz, detune: 0.22)
acid_line  = PolySynth(waveform: #acid, cutoff: 680hz, res: 0.55)
flange_fx  = ModEffect(mode: #flanger, rate: 0.45hz, depth: 3.2ms, voices: 3, mix: 0.5)
vib_fx     = ModEffect(mode: #vibrato, rate: 4.5hz, depth: 1.5ms, mix: 0.4)
pan_fx     = ModEffect(mode: #autopan, rate: 1.2hz, depth: 12ms, mix: 0.6)
stretcher  = TimeStretch(time_ratio: 1.25, pitch: -2.0)
perf_fx    = PerformanceFx(stutter: 0.0, tape_stop: 0.0, mix: 0.5)
super_lead -> flange_fx -> vib_fx -> pan_fx -> out
acid_line -> stretcher -> perf_fx -> out

#loop 4bars {
    super_lead [C4 _ Eb4 _  G4 _ Bb4 _] * 2
    acid_line  [C2 _ Eb2 _  G2 _ Bb2 _] * 2
}

song {
    #loop
}
"#;
    let compiled = tonalang::compile(src);
    assert!(
        compiled.diagnostics.is_empty(),
        "Dynamic ModuleRegistry parameter validation and enum tags must compile with 0 diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let (serialized, node_id_map) = tonalang::compile_to_serialized_graph(&graph);

    let find_node = |id: &str| {
        let nid = node_id_map
            .get(id)
            .unwrap_or_else(|| panic!("find node_id for {id}"));
        serialized
            .nodes
            .get(nid)
            .unwrap_or_else(|| panic!("find SerializedNode for {id}"))
    };
    // Verify `#flanger`, `#vibrato`, `#autopan` resolved dynamically via ParameterDefinition.enum_labels ("Chorus,Flanger,Vibrato,Tremolo,AutoPan")
    assert_eq!(
        find_node("flange_fx").parameters.get("mode").copied(),
        Some(1.0)
    );
    assert_eq!(
        find_node("vib_fx").parameters.get("mode").copied(),
        Some(2.0)
    );
    assert_eq!(
        find_node("pan_fx").parameters.get("mode").copied(),
        Some(4.0)
    );

    // Verify `PolySynth(waveform: #supersaw)` and `PolySynth(waveform: #acid)` still populate multi-parameter preset companions
    let super_params = &find_node("super_lead").parameters;
    assert!(
        super_params.contains_key("waveform_secondary")
            && super_params.contains_key("osc_mix")
            && super_params.contains_key("unison")
            && super_params.contains_key("filter_type"),
        "PolySynth(#supersaw) must populate multi-parameter companions: {super_params:?}"
    );
    let acid_params = &find_node("acid_line").parameters;
    assert_eq!(
        acid_params.get("filter_type").copied(),
        Some(8.0),
        "PolySynth(#acid) must set diode/303 filter_type=8.0: {acid_params:?}"
    );

    // Verify `query_numeric_bounds` reads exact (min, max, default) from ModuleRegistry
    let lens = tonalang::lens::extract_document_lens(src);
    let depth_lens = lens
        .in_code_values
        .iter()
        .find(|v| v.owner_id == "flange_fx" && v.param_name == "depth")
        .expect("find flange_fx.depth lens");
    assert!(
        (depth_lens.min_value - 0.0).abs() < 1e-4 && (depth_lens.max_value - 50.0).abs() < 1e-4,
        "ModEffect.depth bounds must come from ModuleRegistry (0.0..50.0 ms): {depth_lens:?}"
    );
}

#[test]
fn test_regression_statement_harmony_and_voice_lyric_named_arg_and_docstring() {
    let src = r#"bpm: 124
root: F3
scale: #minor

harmony [i:1bar  bVI:1bar  bIII:1bar  bVII:1bar]

pad  = Pad(cutoff: 2600hz)
bass = Saw(cutoff: 480hz)
vox  = Voice(voice: #nova, model: #formant)

#verse 4bars {
    pad harmony
    bass.follow(harmony, [1 _ 1 5  1 _ 3 5  1 _ 1 5  1 _ 3 5])
    vox [F4:4 Ab4:4 G4:4 F4:4] lyric: "neon city lights tonight"
}

song {
    #verse
}
"#;
    let compiled = tonalang::compile(src);
    let errors: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == tonalang::types::constants::SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Statement::Harmony and Voice `lyric:` named arg must compile with 0 errors: {errors:?}"
    );
    let graph = compiled.graph.expect("compiled graph");
    let master_node = graph.nodes.get("out").expect("out master node");
    assert!(
        master_node.params.contains_key("song_harmony_spans"),
        "Top-level Statement::Harmony must populate song_harmony_spans on master node"
    );
    assert!(
        graph
            .events
            .iter()
            .any(|ev| ev.target_id == "pad" && ev.event_type == "play_chord"),
        "`pad harmony` must schedule play_chord events from Statement::Harmony"
    );
    assert!(
        graph
            .events
            .iter()
            .any(|ev| ev.target_id == "bass" && ev.event_type == "note_on"),
        "`bass.follow(harmony, ...)` must schedule note_on events from Statement::Harmony"
    );
    assert!(
        graph.events.iter().any(|ev| ev.target_id == "vox"),
        "`vox [...] lyric: ...` must schedule sung vocal events"
    );
}

#[test]
fn test_m13_7_same_file_concurrent_rebase_and_per_lane_lock_enforcement() {
    let unique_suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let temp_dir: PathBuf =
        std::env::temp_dir().join(format!("tona_m13_7_lane_lock_{unique_suffix}"));

    let storage = SessionStorageBackend::new(&temp_dir, None).expect("Create storage");
    let manager = CollabSessionManager::new(storage);
    let server = CollabServerHandle::spawn("127.0.0.1:0", manager).expect("Spawn server");

    let initial_files = seed_three_file_lane_workspace();
    let seeded_hash = server
        .manager()
        .seed_multi_file_workspace("m137lanelock", initial_files.clone())
        .expect("Seed 3-file workspace");
    assert_ne!(seeded_hash, "");

    let ws_url = server.ws_session_url("m137lanelock");
    let mut ws_a = connect_ws_client(&ws_url);
    let mut ws_b = connect_ws_client(&ws_url);

    let mut replica_a = CollabClientReplica::with_files("@alice", 1, initial_files.clone());
    let mut replica_b = CollabClientReplica::with_files("@bob", 1, initial_files.clone());

    let init_a = read_ws_until(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    assert!(matches!(init_a, CollabServerEvent::SessionState { .. }));
    let init_b = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    assert!(matches!(init_b, CollabServerEvent::SessionState { .. }));

    // 1. Same-file concurrent edits on `tracks/kick.tona` at base_revision: 1 across disjoint spans:
    //    Client A changes `0.75` -> `0.955` (+1 byte), Client B changes `180ms` -> `240ms` (shifted by +1 byte).
    let kick_src = &initial_files["tracks/kick.tona"];
    let punch_pos = kick_src.find("0.75").expect("punch pos");
    let decay_pos = kick_src.find("180ms").expect("decay pos");

    send_ws_msg(
        &mut ws_a,
        &CollabClientMessage::SurgicalEdit {
            op: SurgicalSpanEditOp::for_file(
                "@alice",
                1,
                "tracks/kick.tona",
                punch_pos,
                punch_pos + "0.75".len(),
                "0.955",
                "Alice edits kick punch",
            ),
        },
    );
    let r2_a = read_ws_until(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 2, .. })
    });
    let r2_b = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 2, .. })
    });
    replica_a.apply_server_event(&r2_a).expect("apply r2_a");
    replica_b.apply_server_event(&r2_b).expect("apply r2_b");

    send_ws_msg(
        &mut ws_b,
        &CollabClientMessage::SurgicalEdit {
            op: SurgicalSpanEditOp::for_file(
                "@bob",
                1,
                "tracks/kick.tona",
                decay_pos,
                decay_pos + "180ms".len(),
                "240ms",
                "Bob concurrently edits kick decay",
            ),
        },
    );
    let r3_a = read_ws_until(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 3, .. })
    });
    let r3_b = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 3, .. })
    });
    if let CollabServerEvent::EditApplied {
        rebased_start_byte, ..
    } = r3_a
    {
        assert_eq!(
            rebased_start_byte,
            decay_pos + 1,
            "Same-file edit on tracks/kick.tona must rebase by +1 byte"
        );
    }
    replica_a.apply_server_event(&r3_a).expect("apply r3_a");
    replica_b.apply_server_event(&r3_b).expect("apply r3_b");
    assert!(
        replica_a.files["tracks/kick.tona"]
            .starts_with("kick = Drum(#kick, punch: 0.955, decay: 240ms)")
    );
    assert_eq!(replica_a.tree_hash, replica_b.tree_hash);

    // 2. Client A locks lane "kick" via SetTrackLock { track_id: "kick", owner: Some("@alice") }.
    send_ws_msg(
        &mut ws_a,
        &CollabClientMessage::SubmitOp {
            record: OpLogRecord::new_intent(
                "op_lock_kick",
                "@alice",
                3,
                CollabIntentOp::SetTrackLock {
                    track_id: String::from("kick"),
                    owner: Some(String::from("@alice")),
                },
            ),
        },
    );
    let gov_ev = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::GovernanceUpdated { .. })
    });
    if let CollabServerEvent::GovernanceUpdated { track_locks, .. } = gov_ev {
        assert_eq!(track_locks.get("kick").map(String::as_str), Some("@alice"));
    }

    // 3. Client B (`@bob`) attempts to edit locked `tracks/kick.tona` -> rejected with TrackLockedByPeer!
    send_ws_msg(
        &mut ws_b,
        &CollabClientMessage::SurgicalEdit {
            op: SurgicalSpanEditOp::for_file(
                "@bob",
                3,
                "tracks/kick.tona",
                0,
                4,
                "kick",
                "Bob unauthorized kick edit",
            ),
        },
    );
    let reject_ev = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::Reject { .. })
    });
    replica_b
        .apply_server_event(&reject_ev)
        .expect("record rejection");
    assert!(matches!(
        replica_b.last_rejection,
        Some((
            _,
            SessionRejectReason::TrackLockedByPeer {
                ref track_id,
                ref owner
            },
            _
        )) if track_id == "kick" && owner == "@alice"
    ));

    // Also verify SessionActor::submit_op rejects foreign OpLogRecord on `tracks/kick.tona`
    send_ws_msg(
        &mut ws_b,
        &CollabClientMessage::SubmitOp {
            record: OpLogRecord::new_span_patch(
                "op_bob_kick_patch",
                "@bob",
                3,
                TextSpanPatch::for_file("tracks/kick.tona", 0, 4, "kick"),
            ),
        },
    );
    let reject_op_ev = read_ws_until(&mut ws_b, |ev| {
        matches!(
            ev,
            CollabServerEvent::Reject { op_id, .. } if op_id == "op_bob_kick_patch"
        )
    });
    assert!(matches!(
        reject_op_ev,
        CollabServerEvent::Reject {
            reason: SessionRejectReason::TrackLockedByPeer { ref track_id, .. },
            ..
        } if track_id == "kick"
    ));

    // 4. Client B (`@bob`) edits unlocked `tracks/bass.tona` -> succeeds!
    let bass_src = &replica_b.files["tracks/bass.tona"];
    let cutoff_pos = bass_src.find("320hz").expect("320hz in bass.tona");
    send_ws_msg(
        &mut ws_b,
        &CollabClientMessage::SurgicalEdit {
            op: SurgicalSpanEditOp::for_file(
                "@bob",
                3,
                "tracks/bass.tona",
                cutoff_pos,
                cutoff_pos + "320hz".len(),
                "440hz",
                "Bob edits unlocked bass lane",
            ),
        },
    );
    let r4_b = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::EditApplied { revision: 4, .. })
    });
    replica_b.apply_server_event(&r4_b).expect("apply r4_b");
    assert!(replica_b.files["tracks/bass.tona"].contains("cutoff: 440hz"));

    drop(server);
    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
}

#[test]
fn test_m13_7_peer_presence_frame_with_file_and_all_peer_focus_variants_over_ws() {
    let unique_suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time")
        .as_nanos();
    let temp_dir: PathBuf =
        std::env::temp_dir().join(format!("tona_m13_7_presence_focus_{unique_suffix}"));

    let storage = SessionStorageBackend::new(&temp_dir, None).expect("Create storage");
    let manager = CollabSessionManager::new(storage);
    let server = CollabServerHandle::spawn("127.0.0.1:0", manager).expect("Spawn server");

    let ws_url = server.ws_session_url("m137presence");
    let mut ws_a = connect_ws_client(&ws_url);
    let mut ws_b = connect_ws_client(&ws_url);

    let init_a = read_ws_until(&mut ws_a, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    assert!(matches!(init_a, CollabServerEvent::SessionState { .. }));
    let init_b = read_ws_until(&mut ws_b, |ev| {
        matches!(ev, CollabServerEvent::SessionState { .. })
    });
    assert!(matches!(init_b, CollabServerEvent::SessionState { .. }));

    let focus_variants = vec![
        PeerFocus::Lane {
            track: String::from("bass"),
        },
        PeerFocus::Device {
            track: String::from("bass"),
            slot: 1,
        },
        PeerFocus::Param {
            track: String::from("bass"),
            slot: 1,
            name: String::from("cutoff"),
        },
        PeerFocus::Clip {
            track: String::from("bass"),
            start_beat: 4.0,
        },
        PeerFocus::Section {
            tag: String::from("drop"),
        },
        PeerFocus::PatternStep {
            track: String::from("kick"),
            section: String::from("drop"),
            step: 4,
        },
    ];

    let mut channel = EphemeralPresenceChannel::new();

    for (idx, focus) in focus_variants.into_iter().enumerate() {
        let file = if matches!(focus, PeerFocus::PatternStep { .. }) {
            "tracks/kick.tona"
        } else {
            "tracks/bass.tona"
        };
        let frame = PeerPresenceFrame::new(
            format!("peer_{idx}"),
            format!("@user_{idx}"),
            "#38BDF8",
            "U",
        )
        .with_file(file)
        .with_cursor(5, 12)
        .with_selection_range(Some((5, 8)))
        .with_focus(Some(focus.clone()));

        send_ws_msg(&mut ws_a, &CollabClientMessage::PresenceFrame { frame });

        let received = read_ws_until(&mut ws_b, |ev| {
            matches!(
                ev,
                CollabServerEvent::PresenceFrameBroadcast { frame: f }
                    if f.peer_id == format!("peer_{idx}")
            )
        });
        if let CollabServerEvent::PresenceFrameBroadcast { frame: rx_frame } = received {
            assert_eq!(rx_frame.file, file);
            assert_eq!(rx_frame.selection_range, Some((5, 8)));
            assert_eq!(rx_frame.focus, Some(focus));
            channel.ingest_unthrottled(rx_frame, 1_000 + (idx as u64) * 50);
        }
    }

    assert_eq!(channel.peers_in_file("tracks/bass.tona").len(), 5);
    assert_eq!(channel.peers_in_file("tracks/kick.tona").len(), 1);
    assert_eq!(channel.peers_focusing_lane("bass").len(), 5);
    assert_eq!(channel.peers_focusing_device("bass", 1).len(), 2);
    assert_eq!(channel.peers_focusing_param("bass", 1, "cutoff").len(), 1);
    assert_eq!(channel.peers_focusing_clip("bass", 4.0).len(), 1);
    assert_eq!(channel.peers_focusing_section("#drop").len(), 1);
    assert_eq!(
        channel.peers_focusing_pattern_step("kick", "drop", 4).len(),
        1
    );

    drop(server);
    match std::fs::remove_dir_all(&temp_dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", temp_dir.display()),
    }
}
