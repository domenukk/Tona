use super::*;

#[test]
fn test_tona_workspace_creation_and_track_compilation() {
    let mut ws = TonaWorkspace::new_starter("Hypernova Anthem", 130.0);
    ws.upsert_track(
        "kick",
        "Kick Drum",
        "#F43F5E",
        r"
        kick_synth = Synth(waveform: #sine, gain: 0.8)
        kick_synth > out
        #main 4bars {
            kick_synth [C1 C1 C1 C1]/4
        }
        ",
    );

    ws.upsert_track(
        "sub_bass",
        "Sub Bass",
        "#2DD4BF",
        r"
        bass_synth = Synth(waveform: #saw, gain: 0.8)
        bass_synth > out
        #main {
            bass_synth [C1 C1 Eb1 G1]/4
        }
        ",
    );

    let full_res = ws.compile_full_workspace();
    let has_errors = full_res
        .diagnostics
        .iter()
        .any(|d| d.severity.as_str() == "error");
    assert!(!has_errors, "Diagnostics: {:?}", full_res.diagnostics);
    let graph = full_res.graph.expect("Expected full workspace graph");
    assert_eq!(graph.bpm, 130.0);

    let track_graph = ws
        .compile_isolated_track("kick")
        .expect("Isolated kick graph");
    assert_eq!(track_graph.bpm, 130.0);
}

#[test]
fn test_tona_bundle_roundtrip_parallel_stem_null_sum_and_ableton_als_xml_validity() {
    let mut ws = TonaWorkspace::new_starter("Bundle & Stems Test", 128.0);
    ws.upsert_track(
        "drums",
        "Drums",
        "#F43F5E",
        "kick_synth = Synth(waveform: #sine, gain: 0.9, attack: 1ms, decay: 180ms, sustain: 0.0, release: 40ms)\nkick_synth > out\n#main 2bars {\n    kick_synth [C1:2beats C1:2beats C1:2beats C1:2beats]\n}\n",
    );
    ws.upsert_track(
        "bass",
        "Bass",
        "#2DD4BF",
        "bass_synth = Synth(waveform: #saw, gain: 0.65, attack: 1ms, sustain: 1.0)\nbass_comp = Compressor(thresh: -30db, ratio: 12.0, attack: 1ms, release: 80ms)\nkick_synth > bass_comp.sidechain\nbass_synth > bass_comp > out\n#main {\n    bass_synth [C2:2beats Eb2:2beats G2:2beats Bb2:2beats]\n}\n",
    );

    // 1. Verify .tona bundle roundtrip with two distinct non-UTF8 binary audio buffers
    let bin_sample_a: &[u8] = &[0xFF, 0x00, 0x80, 0x01, 0xFE];
    let bin_sample_b: &[u8] = &[0xFF, 0x00, 0x80, 0x02, 0xFE];
    let bundle_bytes = TonaBundleArchive::create_bundle_bytes(
        &ws,
        &[
            ("kick_a.wav", bin_sample_a),
            ("kick_a_dup.wav", bin_sample_a),
            ("bass_b.wav", bin_sample_b),
        ],
    );
    let (extracted_ws, dedup_map) =
        TonaBundleArchive::extract_bundle_bytes(&bundle_bytes).expect("Extract .vibe");
    assert_eq!(extracted_ws.manifest.metadata.title, "Bundle & Stems Test");
    assert_eq!(
        dedup_map.len(),
        2,
        "Two distinct non-UTF8 binary samples must produce 2 distinct SHA-256 entries"
    );
    let hash_a = compute_sha256_bytes_hex(bin_sample_a);
    let hash_b = compute_sha256_bytes_hex(bin_sample_b);
    assert_ne!(hash_a, hash_b);
    assert_eq!(
        dedup_map.get(&hash_a).map(Vec::as_slice),
        Some(bin_sample_a)
    );
    assert_eq!(
        dedup_map.get(&hash_b).map(Vec::as_slice),
        Some(bin_sample_b)
    );

    // 2. Verify unified single-pass parallel stem render, cross-track sidechain ducking & Null Test
    let (stems_active, (pre_master_l, pre_master_r)) =
        render_workspace_stems_parallel(&extracted_ws, 0.25, 44_100.0)
            .expect("Parallel stem bounce");
    assert_eq!(stems_active.len(), 2);
    for i in 0..pre_master_l.len() {
        let sum_l: f32 = stems_active.values().map(|(l, _)| l[i]).sum();
        let sum_r: f32 = stems_active.values().map(|(_, r)| r[i]).sum();
        assert!((sum_l - pre_master_l[i]).abs() < 1e-5);
        assert!((sum_r - pre_master_r[i]).abs() < 1e-5);
    }

    // Compare bass stem energy when kick hits vs when kick track is muted
    let mut ws_kick_muted = extracted_ws.clone();
    ws_kick_muted.manifest.tracks[0].is_muted = true;
    let (stems_muted, _) = render_workspace_stems_parallel(&ws_kick_muted, 0.25, 44_100.0)
        .expect("Muted kick stem bounce");
    let bass_energy_ducked: f64 = stems_active["bass"]
        .0
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum();
    let bass_energy_unducked: f64 = stems_muted["bass"]
        .0
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum();
    assert!(
        bass_energy_ducked < bass_energy_unducked * 0.92,
        "Expected cross-track sidechain (kick_synth > bass_comp.sidechain) to duck bass stem: ducked={bass_energy_ducked:.4}, unducked={bass_energy_unducked:.4}"
    );

    // 3. Verify Gzipped Ableton Live 12 .als binary container & XML decompression + Type-1 .mid
    let als_bytes = export_workspace_to_ableton_als_bytes(&extracted_ws);
    assert!(als_bytes.len() > 2);
    assert_eq!(als_bytes[0..2], [0x1F, 0x8B]);
    let als_xml = decompress_ableton_als_bytes(&als_bytes).expect("Decompress Gzipped .als bytes");
    assert!(als_xml.contains("<Ableton MajorVersion=\"5\""));
    assert!(als_xml.contains("<MidiTrack Id=\"0\">"));
    assert!(als_xml.contains("<MidiClip"));
    assert!(als_xml.contains("<KeyTracks>"));

    let mut ws_with_audio = extracted_ws.clone();
    ws_with_audio.upsert_track_with_path(
        "vox_audio",
        "Vocal Clip",
        "#FF007F",
        "tracks/vox_audio.tona",
        "// markers: [(0.0: 0.0), (1.0: 2.0)]\nvox_audio = Audio(warp: #complex)\n\nsong {\n    vox_audio  1  \"kick_a.wav\"  dur: 2bars\n}\n",
    );
    let als_audio_xml =
        decompress_ableton_als_bytes(&export_workspace_to_ableton_als_bytes(&ws_with_audio))
            .expect("Decompress Gzipped audio .als bytes");
    assert!(als_audio_xml.contains("<AudioTrack"));
    assert!(als_audio_xml.contains("<WarpMarkers>"));

    let mid_bytes = export_workspace_to_midi_smf(&extracted_ws);
    assert_eq!(&mid_bytes[0..4], b"MThd");
}

#[test]
fn test_audio_groove_extraction_and_retroactive_midi_capture_to_tona() {
    let sample_rate = 48_000.0f32;
    let bpm = 120.0; // 1 quarter = 0.5s, 1 16th = 0.125s = 6000 samples
    let mut loop_pcm = vec![0.0f32; 48_000];
    // Place swung transient spikes on odd 16th steps (+16.6 ms = +797 samples) with alternating velocities
    for step in 0..8 {
        let nominal = step * 6000;
        let swung = if step % 2 == 1 {
            nominal + 797
        } else {
            nominal
        };
        loop_pcm[swung] = if step % 2 == 0 { 0.95 } else { 0.45 };
    }
    let groove = extract_groove_offsets_ms_from_pcm(&loop_pcm, sample_rate, bpm, 8);
    assert!(groove.timing_offsets_ms[0].abs() < 0.5);
    assert!((groove.timing_offsets_ms[1] - 16.6).abs() < 0.5);
    assert_eq!(groove.velocity_weights.len(), 8);
    assert!(
        groove.velocity_weights[0] > groove.velocity_weights[1],
        "Accented downbeat should have higher velocity weight than ghost offbeat"
    );
    for &w in &groove.velocity_weights {
        assert!(
            (0.2..=1.2).contains(&w),
            "Velocity weight {w} out of [0.2, 1.2]"
        );
    }

    // Retroactive MIDI capture ring buffer O(1) wrap-around & tempo detection at 128 BPM (468.75 ms/beat)
    let mut retro = RetroactiveMidiCaptureBuffer::new();
    assert_eq!(retro.ring.len(), MAX_RETROACTIVE_MIDI_EVENTS);
    for i in 0..(MAX_RETROACTIVE_MIDI_EVENTS + 8) {
        retro.record_note((i as f64 * 468.75).round() as u64, 60 + (i % 4) as u8, 0.90);
    }
    assert_eq!(retro.len(), MAX_RETROACTIVE_MIDI_EVENTS);
    assert_eq!(retro.head, 8);

    let mut short_retro = RetroactiveMidiCaptureBuffer::new();
    for i in 0..8 {
        short_retro.record_note((i as f64 * 468.75).round() as u64, 60 + (i % 4) as u8, 0.90);
    }
    let (detected_bpm, code) = short_retro.capture_to_tona("lead");
    assert!((detected_bpm - 128.0).abs() <= 0.5);
    assert!(code.starts_with("lead [C4:4@0.90"), "got: {code}");
}

#[test]
fn test_workspace_incremental_single_track_re_eval_preserves_other_track_voices() {
    let master_src = "// @title: Modular Live Set\nbpm: 120\nroot: C3\nscale: #minor\n";
    let pad_src = "/// @track_name: \"Warm Pad\"\n/// @track_color: \"#7C4DFF\"\npad = PolySynth(waveform: #saw, cutoff: 1800hz, attack: 5ms, decay: 200ms, sustain: 0.8, release: 300ms)\nhall = Reverb(size: 0.90, decay: 3.0s, mix: 0.60)\npad > hall > out\n#main 1bar {\n    pad [C4:2beats _ _  _ _ _ _].vel(0.9)\n}\n";
    let bass_v1 = "/// @track_name: \"Sub Bass\"\n/// @track_color: \"#00E5FF\"\nsub = Synth(waveform: #saw, cutoff: 400hz)\nsub > out\n#main {\n    sub [C2 C2 C2 C2]/4.vel(0.8)\n}\n";
    let bass_v2 = "/// @track_name: \"Sub Bass\"\n/// @track_color: \"#00E5FF\"\nsub = Synth(waveform: #saw, cutoff: 1200hz)\nsub > out\n#main {\n    sub [G2 G2 Eb2 C2]/4.vel(0.85)\n}\n";

    let mut ws = TonaWorkspace::from_directory_sources(
        master_src,
        &[
            ("tracks/01_pad.tona", pad_src),
            ("tracks/02_bass.tona", bass_v1),
        ],
        None,
    )
    .expect("Bare directory workspace load");
    assert_eq!(ws.manifest.tracks.len(), 2);
    assert_eq!(ws.manifest.tracks[0].name, "Warm Pad");

    let g1 = ws
        .compile_full_workspace()
        .graph
        .expect("Compile full workspace v1");
    let mut rt = crate::runtime::AudioRuntime::new(44_100.0);
    rt.enable_spectrum = false;
    rt.load_graph(g1.clone(), false);
    rt.play();

    // Render 0.5 beats so pad voice and hall reverb are actively sounding
    let (pre_l, _) = rt.process_block(11_025);
    let pre_rms = (pre_l.iter().map(|s| s * s).sum::<f32>() / (pre_l.len() as f32)).sqrt();
    assert!(pre_rms > 1e-3);

    // Incrementally re-evaluate only 02_bass and splice into g1
    let g2 = ws
        .compile_and_splice_track(&g1, "02_bass", bass_v2)
        .expect("Incremental single-track splice");
    assert_eq!(
        g2.nodes["bass__sub"]
            .params
            .get("cutoff")
            .and_then(serde_json::Value::as_f64),
        Some(1200.0)
    );
    rt.hot_reload_quantized(g2, 0.0);

    let (post_l, _) = rt.process_block(11_025);
    let post_rms = (post_l.iter().map(|s| s * s).sum::<f32>() / (post_l.len() as f32)).sqrt();
    assert!(
        post_rms > 1e-3,
        "Pad voice and reverb tail must remain active across incremental track splice"
    );
}

#[test]
fn test_workspace_two_tracks_with_identical_local_node_names_do_not_collide() {
    let master_src =
        "// @title: Collision Isolation Test\nbpm: 128\nroot: C3\nscale: #minor\n#main 2bars {}\n";
    let drums_src = "kick = Drum(#kick)\nfilter = LadderFilter(cutoff: 1400hz, res: 0.35)\nkick > filter > out\n#main {\n    kick.four()\n}\n";
    let bass_src = "sub = Synth(waveform: #saw)\nfilter = LadderFilter(cutoff: 260hz, res: 0.65)\ncomp = Compressor(thresh: -24db, ratio: 8.0)\ndrums.kick > comp.sidechain\nsub > filter > comp > out\n#main {\n    sub [C2:2beats Eb2:2beats G2:2beats Bb2:2beats]\n}\n";

    let ws = TonaWorkspace::from_directory_sources(
        master_src,
        &[
            ("tracks/01_drums.tona", drums_src),
            ("tracks/02_bass.tona", bass_src),
        ],
        None,
    )
    .expect("Workspace load");

    let res = ws.compile_full_workspace();
    let has_errors = res
        .diagnostics
        .iter()
        .any(|d| d.severity == crate::types::constants::SEVERITY_ERROR);
    assert!(!has_errors, "Diagnostics: {:?}", res.diagnostics);
    let graph = res.graph.expect("CompiledGraph");

    assert!(
        graph.nodes.contains_key("drums__filter"),
        "Expected drums__filter in {:?}",
        graph.nodes.keys().collect::<Vec<_>>()
    );
    assert!(
        graph.nodes.contains_key("bass__filter"),
        "Expected bass__filter in {:?}",
        graph.nodes.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        graph.nodes["drums__filter"]
            .params
            .get("cutoff")
            .and_then(serde_json::Value::as_f64),
        Some(1400.0)
    );
    assert_eq!(
        graph.nodes["bass__filter"]
            .params
            .get("cutoff")
            .and_then(serde_json::Value::as_f64),
        Some(260.0)
    );
    assert!(
        graph.connections.iter().any(|c| {
            c.source_id == "drums__kick"
                && c.target_id == "bass__comp"
                && c.target_param.as_deref() == Some("sidechain")
        }),
        "Cross-track sidechain drums.kick > comp.sidechain should connect drums__kick to bass__comp: {:?}",
        graph.connections
    );
}

#[test]
fn test_workspace_bare_directory_zero_config_import_discovery() {
    let master_src = String::from(
        "// @title: Zero Config Bare Workspace\nbpm: 128\nroot: F\nscale: #minor\n\nuse \"tracks/01_drums.tona\" as drums\nuse \"tracks/02_bass.tona\" as bass\nuse \"tracks/03_chords.tona\" as chords\n\nmaster_lim = Limiter(ceiling: -1.0, release: 50ms)\nmaster_lim > out\n#main 4bars {}\n",
    );

    let discovered = discover_tracks_from_main_imports(&master_src);
    assert_eq!(
        discovered,
        alloc::vec![
            (String::from("tracks/01_drums.tona"), String::from("drums")),
            (String::from("tracks/02_bass.tona"), String::from("bass")),
            (
                String::from("tracks/03_chords.tona"),
                String::from("chords")
            ),
        ]
    );

    let mut track_files = BTreeMap::new();
    track_files.insert(
        String::from("tracks/01_drums.tona"),
        String::from(
            "/// @track_name: \"909 Drums\"\n/// @track_color: \"#00E5FF\"\nkick = Drum(#kick)\nkick.four()\n",
        ),
    );
    track_files.insert(
        String::from("tracks/02_bass.tona"),
        String::from(
            "/// @track_name: \"Acid Sub\"\n/// @track_color: \"#7C4DFF\"\nsub = Synth(waveform: #saw, cutoff: 420hz)\nsub > out\n#main {\n    sub [F1:2beats F1:2beats Eb1:2beats C1:2beats]\n}\n",
        ),
    );
    track_files.insert(
        String::from("tracks/03_chords.tona"),
        String::from(
            "/// @track_name: \"Warm Chords\"\n/// @track_color: \"#FF007F\"\npad = PolySynth(waveform: #saw, cutoff: 1600hz)\npad > out\n#main {\n    pad [F3:1bar Ab3:1bar C4:1bar Eb4:1bar]\n}\n",
        ),
    );

    let mut ws = TonaWorkspace::from_bare_sources(master_src, track_files);
    assert_eq!(ws.manifest.metadata.title, "Zero Config Bare Workspace");
    assert_eq!(ws.manifest.metadata.bpm, 128.0);
    assert_eq!(ws.manifest.tracks.len(), 3);
    assert_eq!(ws.manifest.tracks[0].id, "drums");
    assert_eq!(ws.manifest.tracks[0].source_file, "tracks/01_drums.tona");
    assert_eq!(ws.manifest.tracks[0].name, "909 Drums");
    assert_eq!(ws.manifest.tracks[1].id, "bass");
    assert_eq!(ws.manifest.tracks[1].source_file, "tracks/02_bass.tona");
    assert_eq!(ws.manifest.tracks[2].id, "chords");
    assert_eq!(ws.manifest.tracks[2].source_file, "tracks/03_chords.tona");

    // Verify full workspace compiles cleanly without project.json
    let full_res = ws.compile_full_workspace();
    let has_errors = full_res
        .diagnostics
        .iter()
        .any(|d| d.severity.as_str() == "error");
    assert!(!has_errors, "Diagnostics: {:?}", full_res.diagnostics);
    assert!(full_res.graph.is_some());

    // Verify per-track hash caching in recompile_single_track
    let g_bass_1 = ws.recompile_single_track("bass").expect("Compile bass #1");
    let cached_hash_1 = ws
        .track_cache
        .get("bass")
        .map(|(h, _)| h.clone())
        .expect("Cached hash present");
    let g_bass_2 = ws
        .recompile_single_track("bass")
        .expect("Compile bass #2 (cache hit)");
    assert_eq!(
        g_bass_1.nodes["sub"].params.get("cutoff"),
        g_bass_2.nodes["sub"].params.get("cutoff")
    );
    assert_eq!(
        ws.track_cache.get("bass").map(|(h, _)| h.as_str()),
        Some(cached_hash_1.as_str())
    );
}
