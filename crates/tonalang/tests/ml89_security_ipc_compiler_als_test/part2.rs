use super::*;

#[test]
fn ml89_bridge_command_gating_cross_tenant_isolation_ssrf_and_fallback_master() {
    // 1. SSRF checks on RFC1918, CGNAT, ULA, IPv4-mapped, NAT64, link-local, multicast, unspecified, DNS loopback.
    for blocked in [
        "http://10.0.0.1:8080/v1",
        "http://172.16.5.4:8080/v1",
        "http://172.31.255.1:8080/v1",
        "http://192.168.1.10:11434/v1",
        "http://100.64.0.1:8080/v1",
        "http://100.100.100.200/latest/meta-data/",
        "http://[fc00::1]:8080/v1",
        "http://[fd12:3456::1]:8080/v1",
        "http://[::ffff:10.0.0.1]:8080/v1",
        "http://[::ffff:127.0.0.1]:8080/v1",
        "http://[::ffff:192.168.1.1]:8080/v1",
        "http://[64:ff9b::0a00:0001]:8080/v1",
        "http://[64:ff9b::a9fe:a9fe]/latest",
        "http://169.254.169.254/latest",
        "http://[fe80::1]:8080/v1",
        "http://224.0.0.1:8080/v1",
        "http://0.0.0.0:8080/v1",
        "http://[::]:8080/v1",
        "http://127.0.0.1:6379/v1",
        "http://[::1]:6379/v1",
        "http://localhost:8080/v1",
    ] {
        for allow_remote in [false, true] {
            let res = sanitize_http_client_agent_endpoint(Some(blocked), allow_remote);
            assert!(
                res.is_err(),
                "SSRF URL '{blocked}' (allow_remote={allow_remote}) must be rejected, got {res:?}"
            );
        }
    }
    // LoopbackOnly rejects unconfigured remote endpoints too.
    assert!(
        sanitize_http_client_agent_endpoint(Some("https://93.184.216.34/v1"), false).is_err(),
        "LoopbackOnly must reject unconfigured remote client endpoint_url"
    );

    // 2. Server command gating: hardware commands rejected, cross-session tampering rejected, RunCoProducerAgent SSRF rejected.
    let srv = spawn_tona_server(&[], &[]);
    for hw_cmd in [
        r#"{"cmd":"configure_audio_device","sample_rate":96000,"buffer_size":64}"#,
        r#"{"cmd":"set_calibration_test_tone","enabled":true,"frequency_hz":1000.0}"#,
        r#"{"cmd":"dispatch_studio_event","event":{"event_kind":"play_test_tone","enabled":true}}"#,
    ] {
        let (st, _, _) = raw_http(
            srv.port,
            "POST",
            "/api/vibe/command",
            Some(hw_cmd.as_bytes()),
            &[("Content-Type", "application/json")],
        );
        assert_eq!(
            st, 403,
            "Host hardware command must be rejected on server: {hw_cmd}"
        );
    }

    // Cross-tenant session isolation: caller in session_alpha trying to tamper with session_victim.
    for cross_cmd in [
        r#"{"cmd":"cancel_co_producer_agent","session_hash":"session_victim"}"#,
        r#"{"cmd":"collab_surgical_edit","session_hash":"session_victim","op":{"op_id":"1","peer_id":"p","base_revision":0,"start_byte":0,"end_byte":0,"replacement_text":"bpm: 99\n","description":"tamper","timestamp_ms":1}}"#,
        r#"{"cmd":"collab_restore_revision","session_hash":"session_victim","peer_id":"p","target_revision":0}"#,
    ] {
        let (st, _, body) = raw_http(
            srv.port,
            "POST",
            "/api/vibe/command",
            Some(cross_cmd.as_bytes()),
            &[
                ("Content-Type", "application/json"),
                ("X-Tona-Session-Id", "session_alpha"),
            ],
        );
        assert_eq!(
            st, 403,
            "Cross-session command must be rejected with 403: {cross_cmd} -> {body}"
        );
    }

    // SSRF via RunCoProducerAgent on POST /api/vibe/command.
    let ssrf_bridge = r#"{"cmd":"run_co_producer_agent","prompt":"hello","endpoint_url":"http://10.0.0.1:8080/v1"}"#;
    let (st_ssrf, _, _) = raw_http(
        srv.port,
        "POST",
        "/api/vibe/command",
        Some(ssrf_bridge.as_bytes()),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(
        st_ssrf, 400,
        "SSRF endpoint_url in RunCoProducerAgent must return 400"
    );
}

#[test]
fn ml89_oom_bombs_render_zstd_als_midi_and_collab_cloud_capped() {
    // 1. /api/vibe/render duration cap.
    let srv = spawn_tona_server(&[], &[]);
    for bad_dur in [
        r#"{"code":"bpm: 120\n","duration":0.0}"#,
        r#"{"code":"bpm: 120\n","duration":-5.0}"#,
        r#"{"code":"bpm: 120\n","duration":121.0}"#,
        r#"{"code":"bpm: 120\n","duration":999999.0}"#,
    ] {
        let (st, _, _) = raw_http(
            srv.port,
            "POST",
            "/api/vibe/render",
            Some(bad_dur.as_bytes()),
            &[("Content-Type", "application/json")],
        );
        assert_eq!(
            st, 400,
            "Invalid/excessive render duration must return 400: {bad_dur}"
        );
    }

    // Offline render direct overflow / non-finite / negative guards.
    let mut rt = tonalang::runtime::AudioRuntime::new(44_100.0);
    for invalid_dur in [0.0_f32, -1.0, f32::NAN, f32::NEG_INFINITY] {
        let (l, r) = rt.render_offline(invalid_dur);
        assert!(
            l.is_empty() && r.is_empty(),
            "invalid duration {invalid_dur} must return empty"
        );
    }

    // 2. .tona V3 Zstd decompression bomb (20 MiB of zeros compresses to < 2 KiB).
    let huge_zeros = vec![b' '; 20 * 1024 * 1024];
    let zstd_bomb = zstd::stream::encode_all(huge_zeros.as_slice(), 3).expect("encode zstd bomb");
    assert!(zstd_bomb.len() < 16 * 1024);
    let toc = TonaBundleIndex {
        entries: vec![TonaBundleTocEntry {
            name: String::from("main.tona"),
            sha256_hex: compute_sha256_bytes_hex(&huge_zeros),
            byte_offset: 0,
            byte_len: zstd_bomb.len() as u64,
            compression: TonaBundleCompression::ZstdText,
            inline_overview_peaks: Vec::new(),
        }],
        root_hash_hex: String::from("00"),
    };
    let toc_json = serde_json::to_vec(&toc).expect("serialize toc");
    let data_offset = (TONA_BUNDLE_V3_HEADER_SIZE + toc_json.len()) as u64;
    let mut toc_fixed = toc;
    toc_fixed.entries[0].byte_offset = data_offset;
    let toc_fixed_json = serde_json::to_vec(&toc_fixed).expect("serialize fixed toc");
    // Re-compute exact offset once length stabilizes.
    toc_fixed.entries[0].byte_offset = (TONA_BUNDLE_V3_HEADER_SIZE + toc_fixed_json.len()) as u64;
    let toc_final = serde_json::to_vec(&toc_fixed).expect("serialize final toc");
    toc_fixed.entries[0].byte_offset = (TONA_BUNDLE_V3_HEADER_SIZE + toc_final.len()) as u64;
    let toc_bytes = serde_json::to_vec(&toc_fixed).expect("serialize exact toc");
    let mut bundle = vec![0_u8; TONA_BUNDLE_V3_HEADER_SIZE];
    bundle[0..6].copy_from_slice(TONA_BUNDLE_MAGIC_V3);
    bundle[6..8].copy_from_slice(&3_u16.to_le_bytes());
    bundle[8..16].copy_from_slice(&(TONA_BUNDLE_V3_HEADER_SIZE as u64).to_le_bytes());
    bundle[16..24].copy_from_slice(&(toc_bytes.len() as u64).to_le_bytes());
    bundle[24..32]
        .copy_from_slice(&((TONA_BUNDLE_V3_HEADER_SIZE + toc_bytes.len()) as u64).to_le_bytes());
    bundle.extend_from_slice(&toc_bytes);
    bundle.extend_from_slice(&zstd_bomb);
    let reader = TonaBundleReader::open(&bundle).expect("open v3 bundle");
    let bomb_res = reader.read_text_entry("main.tona");
    assert!(
        bomb_res.is_err(),
        "Zstd bomb in .tona v3 must be rejected cleanly"
    );

    // 3. Ableton .als gzip bomb (36 MiB zeros compresses to ~36 KiB).
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    let chunk = vec![b' '; 1024 * 1024];
    for _ in 0..36 {
        gz.write_all(&chunk).expect("write gzip bomb chunk");
    }
    let als_bomb = gz.finish().expect("finish gzip bomb");
    assert_eq!(&als_bomb[0..2], &ABLETON_ALS_GZIP_MAGIC);
    assert!(
        decompress_ableton_als_bytes(&als_bomb).is_err(),
        "Oversized .als gzip bomb must be rejected"
    );

    // 4. MIDI SMF: negative SMPTE division, >4-byte VLQ, huge step bomb, and extreme BPM clamping.
    let mut smpte_smf = Vec::new();
    smpte_smf.extend_from_slice(b"MThd\x00\x00\x00\x06\x00\x01\x00\x00\xE7\x28");
    assert!(
        import_midi_smf_to_workspace(&smpte_smf).is_err(),
        "SMPTE negative division must be rejected cleanly"
    );

    let mut bad_vlq_smf = Vec::new();
    bad_vlq_smf.extend_from_slice(b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x01\xE0");
    let bad_trk = [0x81_u8, 0x80, 0x80, 0x80, 0x01, 0xFF, 0x2F, 0x00];
    bad_vlq_smf.extend_from_slice(b"MTrk");
    bad_vlq_smf.extend_from_slice(&(bad_trk.len() as u32).to_be_bytes());
    bad_vlq_smf.extend_from_slice(&bad_trk);
    assert!(
        import_midi_smf_to_workspace(&bad_vlq_smf).is_err(),
        ">4-byte MIDI VLQ overflow must be rejected"
    );

    let mut step_bomb_smf = Vec::new();
    step_bomb_smf.extend_from_slice(b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x00\x01");
    // ppqn=1, delta = 0x0FFF_FFFF (268M ticks) -> > 65536 steps!
    let bomb_trk = [
        0xFF_u8, 0xFF, 0xFF, 0x7F, 0x90, 60, 100, 0x01, 0x80, 60, 0, 0x00, 0xFF, 0x2F, 0x00,
    ];
    step_bomb_smf.extend_from_slice(b"MTrk");
    step_bomb_smf.extend_from_slice(&(bomb_trk.len() as u32).to_be_bytes());
    step_bomb_smf.extend_from_slice(&bomb_trk);
    assert!(
        import_midi_smf_to_workspace(&step_bomb_smf).is_err(),
        "MIDI step bomb (> MAX_MIDI_IMPORT_STEPS) must be rejected"
    );

    // Extreme tempo (us_per_qn = 1 -> 60_000_000 BPM) must clamp to <= 300 BPM.
    let mut fast_tempo_smf = Vec::new();
    fast_tempo_smf.extend_from_slice(b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x01\xE0");
    let fast_trk = [
        0x00_u8, 0xFF, 0x51, 0x03, 0x00, 0x00, 0x01, 0x00, 0x90, 60, 100, 0x78, 0x80, 60, 0, 0x00,
        0xFF, 0x2F, 0x00,
    ];
    fast_tempo_smf.extend_from_slice(b"MTrk");
    fast_tempo_smf.extend_from_slice(&(fast_trk.len() as u32).to_be_bytes());
    fast_tempo_smf.extend_from_slice(&fast_trk);
    let fast_ws = import_midi_smf_to_workspace(&fast_tempo_smf).expect("import fast tempo smf");
    assert!(
        (20.0..=300.0).contains(&fast_ws.manifest.metadata.bpm),
        "Imported BPM must be clamped to [20, 300], got {}",
        fast_ws.manifest.metadata.bpm
    );

    // 5. CollabServerHandle cloud_objects count cap.
    let collab_tmp = tempfile::tempdir().expect("collab tmp");
    let mgr = CollabServer::with_storage(collab_tmp.path()).expect("collab mgr");
    let mut handle = CollabServerHandle::spawn("127.0.0.1:0", mgr).expect("spawn collab");
    let cport = handle.local_addr().port();
    let mut rejected = false;
    for idx in 0..1_040 {
        let (st, _, _) = raw_http(cport, "PUT", &format!("/cloud/obj_{idx}"), Some(b"x"), &[]);
        if st == 413 || st == 507 {
            rejected = true;
            break;
        }
    }
    handle.stop();
    assert!(
        rejected,
        "Collab /cloud/ object store must enforce entry count cap"
    );
}

#[test]
fn ml89_als_and_midi_export_xml_escape_note_ids_chords_gm_drums_and_meta_events() {
    let mut ws = TonaWorkspace::new_starter("Export Correctness", 126.0);
    ws.manifest.metadata.time_signature = (3, 4);
    ws.master_source = String::from(
        r#"bpm: 126
meter: 3/4
root: C3
scale: #minor

harmony [Cm:3beats Ab:3beats]

#main 2bars { }

song {
    #main
}
"#,
    );
    ws.upsert_track_with_path(
        "drums",
        "Drums & \"Kit\" <1> 'A'",
        "#FF4081",
        "tracks/drums.tona",
        r#"drums = DrumMachine()

mix {
    drums  0db
}

#main {
    drums [C2 _ C2 _ C2 _]
}
"#,
    );
    ws.upsert_track_with_path(
        "chords",
        "Pad & <Chords>",
        "#00E5FF",
        "tracks/chords.tona",
        r#"// Comment mentioning Audio(warp: #complex) and Warp must NOT make this an AudioTrack!
chords = PolySynth(waveform: #saw)

mix {
    chords  0db
}

#main {
    chords [Cm:3beats Ab:3beats]
}
"#,
    );
    ws.upsert_track_with_path(
        "harm_follow",
        "Harmony Follower",
        "#7C4DFF",
        "tracks/harm_follow.tona",
        r#"harm_follow = PolySynth(waveform: #triangle)

mix {
    harm_follow  0db
}

#main {
    harm_follow harmony
}
"#,
    );
    // Add 10 melodic stub tracks to verify melodic assignment skips channel 9.
    for i in 0..10 {
        let tid = format!("mel_{i}");
        let path = format!("tracks/{tid}.tona");
        let code = format!(
            r#"{tid} = Synth(waveform: #sine)

mix {{
    {tid}  -12db
}}

#main {{
    {tid} [C4:3beats G4:3beats]
}}
"#
        );
        ws.upsert_track_with_path(&tid, &tid, "#26C6DA", &path, &code);
    }

    let xml = export_workspace_to_ableton_als_xml(&ws);
    // XML escaping
    assert!(
        xml.contains("Drums &amp; &quot;Kit&quot; &lt;1&gt; &apos;A&apos;"),
        "Track name must be properly XML-escaped in .als:\n{xml}"
    );
    assert!(
        xml.contains("Pad &amp; &lt;Chords&gt;"),
        "Chord track name must be XML-escaped:\n{xml}"
    );
    // Comment mentioning Audio(/Warp must NOT produce <AudioTrack>
    assert!(
        !xml.contains("<AudioTrack"),
        "Commented-out Audio(/Warp must not misclassify MidiTrack as AudioTrack:\n{xml}"
    );
    // Repeated C2 notes on drums must get distinct monotonically increasing NoteIds, not all NoteId="36"
    let drums_section = xml
        .split("<MidiTrack Id=\"0\">")
        .nth(1)
        .and_then(|s| s.split("</MidiTrack>").next())
        .expect("drums MidiTrack");
    let note_ids: Vec<u32> = drums_section
        .lines()
        .filter_map(|line| {
            let after = line.split("NoteId=\"").nth(1)?;
            let raw_id = after.split('"').next()?;
            Some(
                raw_id
                    .parse::<u32>()
                    .unwrap_or_else(|err| panic!("invalid NoteId '{raw_id}': {err}")),
            )
        })
        .collect();
    assert!(
        note_ids.len() >= 3,
        "Expected >= 3 drum notes, got {note_ids:?}"
    );
    for win in note_ids.windows(2) {
        assert!(
            win[0] < win[1],
            "NoteId must strictly increase per clip, got {note_ids:?}"
        );
    }
    // Both `chords [Cm:3beats Ab:3beats]` and `harm_follow harmony` must have non-empty <MidiNoteEvent>s!
    for trk_idx in [1_usize, 2_usize] {
        let sec = xml
            .split(&format!("<MidiTrack Id=\"{trk_idx}\">"))
            .nth(1)
            .and_then(|s| s.split("</MidiTrack>").next())
            .expect("chord MidiTrack");
        let count = sec.matches("<MidiNoteEvent ").count();
        assert!(
            count >= 6,
            "Track Id={trk_idx} playing chords/harmony must export >= 6 chord notes, got {count}:\n{sec}"
        );
    }

    // MIDI SMF verification: FF 51 tempo, FF 58 time signature (3/4 -> 03 02 18 08),
    // drum track on channel 9 (0x99), melodic tracks NEVER on channel 9, chord notes present!
    let smf = export_workspace_to_midi_smf(&ws);
    assert!(
        smf.windows(3).any(|w| w == [0xFF, 0x51, 0x03]),
        "SMF must contain FF 51 03 tempo meta event"
    );
    assert!(
        smf.windows(7)
            .any(|w| w == [0xFF, 0x58, 0x04, 0x03, 0x02, 0x18, 0x08]),
        "SMF must contain FF 58 04 time-signature meta event for 3/4"
    );

    // Parse each MTrk chunk and inspect note-on channels per track name.
    let mut pos = 14_usize;
    let mut track_channels: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut trk_num = 0_usize;
    while pos + 8 <= smf.len() {
        assert_eq!(&smf[pos..pos + 4], b"MTrk");
        let len =
            u32::from_be_bytes([smf[pos + 4], smf[pos + 5], smf[pos + 6], smf[pos + 7]]) as usize;
        pos += 8;
        let chunk = &smf[pos..pos + len];
        pos += len;
        if trk_num > 0 {
            let mut cur = 0_usize;
            let mut name = String::new();
            let mut note_on_channels = Vec::new();
            while cur < chunk.len() {
                // read VLQ
                while cur < chunk.len() && (chunk[cur] & 0x80) != 0 {
                    cur += 1;
                }
                cur += 1;
                if cur >= chunk.len() {
                    break;
                }
                let st = chunk[cur];
                cur += 1;
                if st == 0xFF {
                    let mt = chunk[cur];
                    cur += 1;
                    let mut mlen = 0_usize;
                    loop {
                        let b = chunk[cur];
                        cur += 1;
                        mlen = (mlen << 7) | usize::from(b & 0x7F);
                        if (b & 0x80) == 0 {
                            break;
                        }
                    }
                    if mt == 0x03 {
                        name = String::from_utf8_lossy(&chunk[cur..cur + mlen]).into_owned();
                    } else if mt == 0x2F {
                        break;
                    }
                    cur += mlen;
                } else if (st & 0xF0) == 0x90 {
                    note_on_channels.push(st & 0x0F);
                    cur += 2;
                } else if (st & 0xF0) == 0x80 {
                    cur += 2;
                }
            }
            track_channels.insert(name, note_on_channels);
        }
        trk_num += 1;
    }

    assert!(
        track_channels.get("drums").is_some_and(|v| !v.is_empty()),
        "drums track must be non-empty"
    );
    let drum_chs = track_channels.get("drums").expect("drums track in SMF");
    assert!(
        drum_chs.iter().all(|&ch| ch == 9),
        "Drum track must map exclusively to MIDI channel 9 (GM Ch 10), got {drum_chs:?}"
    );
    assert!(
        track_channels.get("chords").expect("chords SMF").len() >= 6,
        "Chords track must export chord NoteOn events into SMF"
    );
    assert!(
        track_channels
            .get("harm_follow")
            .expect("harm_follow SMF")
            .len()
            >= 6,
        "Harmony follower track must export chord NoteOn events into SMF"
    );
    for (name, chs) in &track_channels {
        if name != "drums" {
            assert!(
                chs.iter().all(|&ch| ch != 9),
                "Melodic track '{name}' must never use GM drum channel 9, got {chs:?}"
            );
        }
    }
}

#[test]
fn ml89_serve_wasm_py_loopback_default_dotdir_block_and_q0_gzip() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root");
    let script: PathBuf = repo_root.join("scripts").join("serve_wasm.py");
    let web_tmp = tempfile::tempdir().expect("web tempdir");
    std::fs::create_dir_all(web_tmp.path().join(".git")).expect("mkdir .git");
    std::fs::write(
        web_tmp.path().join(".git").join("config"),
        b"[core]\nsecret=1\n",
    )
    .expect("write .git/config");
    std::fs::create_dir_all(web_tmp.path().join("subdir")).expect("mkdir subdir");
    let raw_js = b"export const answer = 42;\n";
    std::fs::write(web_tmp.path().join("app.js"), raw_js).expect("write app.js");
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(raw_js).expect("gz write");
    let gz_bytes = gz.finish().expect("gz finish");
    std::fs::write(web_tmp.path().join("app.js.gz"), &gz_bytes).expect("write app.js.gz");

    let port = find_free_loopback_port();
    let python_exe = if cfg!(windows) {
        match Command::new("python").arg("--version").status() {
            Ok(status) if status.success() => "python",
            Ok(status) => {
                eprintln!("python --version exited {status}; falling back to python3");
                "python3"
            }
            Err(err) => {
                eprintln!("python probe failed ({err}); falling back to python3");
                "python3"
            }
        }
    } else {
        "python3"
    };
    let mut child = Command::new(python_exe)
        .arg(&script)
        .arg("--port")
        .arg(port.to_string())
        .arg("--root")
        .arg(web_tmp.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn serve_wasm.py");

    let started = Instant::now();
    let mut up = false;
    while started.elapsed() < Duration::from_secs(4) {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            up = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    if !up {
        let kill_res = child.kill();
        assert!(
            kill_res.is_ok() || kill_res.unwrap_err().kind() == std::io::ErrorKind::InvalidInput
        );
        let _wait = child.wait().expect("wait");
        panic!("serve_wasm.py did not accept --port/--root and bind on 127.0.0.1:{port}");
    }

    // 1. /.git/config and hidden dot-dir blocked with 403.
    let (st_git, _, body_git) = raw_http(port, "GET", "/.git/config", None, &[]);
    assert_eq!(st_git, 403, "/.git/config must be forbidden");
    assert!(!body_git.contains("secret=1"));

    // 2. Directory listing disabled (403).
    let (st_dir, _, _) = raw_http(port, "GET", "/subdir/", None, &[]);
    assert_eq!(st_dir, 403, "Directory listing must be forbidden");

    // 3. Accept-Encoding: gzip;q=0 must serve uncompressed app.js without Content-Encoding: gzip.
    let (st_q0, hdr_q0, body_q0) = raw_http(
        port,
        "GET",
        "/app.js",
        None,
        &[("Accept-Encoding", "gzip;q=0, identity;q=1")],
    );
    assert_eq!(st_q0, 200);
    assert!(
        !hdr_q0
            .to_ascii_lowercase()
            .contains("content-encoding: gzip"),
        "gzip;q=0 must NOT return gzipped response:\n{hdr_q0}"
    );
    assert_eq!(body_q0.as_bytes(), raw_js);

    // 4. Accept-Encoding: gzip;q=0.8 must serve precompressed app.js.gz with Content-Encoding: gzip.
    let (st_gz, hdr_gz, _) = raw_http(
        port,
        "GET",
        "/app.js",
        None,
        &[("Accept-Encoding", "gzip;q=0.8")],
    );
    assert_eq!(st_gz, 200);
    assert!(
        hdr_gz
            .to_ascii_lowercase()
            .contains("content-encoding: gzip"),
        "gzip;q=0.8 must return precompressed gzip:\n{hdr_gz}"
    );
    assert!(
        hdr_gz
            .to_ascii_lowercase()
            .contains("cross-origin-opener-policy: same-origin"),
        "COOP header must be attached"
    );

    if let Err(err) = child.kill() {
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }
    let wait_res = child.wait();
    assert!(wait_res.is_ok(), "wait serve_wasm.py: {wait_res:?}");
}
