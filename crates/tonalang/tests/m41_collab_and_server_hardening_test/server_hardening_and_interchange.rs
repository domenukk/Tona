use super::*;

#[test]
fn gate_r_server_hardening_blobs_rate_limit_headers_and_default_prefs() {
    assert_eq!(UserPrefs::default().agent_endpoint_url, "");

    let ip = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10));
    let rl = SlidingWindowRateLimiter::new(2, Duration::from_secs(60));
    let t0 = Instant::now();
    assert!(rl.check_and_record(ip, t0).is_ok());
    assert!(rl.check_and_record(ip, t0).is_ok());
    assert!(rl.check_and_record(ip, t0).is_err());

    let q_dir = tempfile::tempdir().expect("q");
    let q_cfg = BlobQuotaConfig {
        max_session_bytes: 512,
        max_global_bytes: 512,
    };
    assert!(matches!(
        check_blob_disk_quota(q_dir.path(), None, SHA_TEST_B, 1_024, q_cfg),
        Err(BlobQuotaError::GlobalQuotaExceeded { .. })
    ));

    let tok = "m41-secret-token";
    let samples: Vec<f32> = (0..480)
        .map(|i| (core::f32::consts::TAU * 440.0 * (i as f32) / 48_000.0).sin() * 0.4)
        .collect();
    let (wav, sha) = encode_wav_bytes(&samples, 1, 48_000, WavEncodingFormat::Pcm16);
    let q_str = (wav.len() + 64).to_string();
    let srv = EphemeralServer::spawn(
        &["--auth-token", tok],
        &[
            (ENV_TONA_SERVER_AUTH_RATE_LIMIT, "2"),
            (ENV_TONA_SERVER_RENDER_RATE_LIMIT, "2"),
            (ENV_TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES, &q_str),
            (ENV_TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES, &q_str),
        ],
    );
    let bearer = format!("Bearer {tok}");
    let auth = [("Authorization", bearer.as_str())];
    let viewer = [
        ("Authorization", bearer.as_str()),
        ("X-Tona-Role", "viewer"),
    ];

    let (st_idx, h_idx, _) = srv.req("GET", "/index.html", None, &[]);
    assert_eq!(st_idx, 200);
    assert!(hdr_val(&h_idx, HEADER_CONTENT_SECURITY_POLICY).is_some());
    assert_eq!(
        hdr_val(&h_idx, HEADER_REFERRER_POLICY).as_deref(),
        Some(HEADER_VALUE_REFERRER_NO_REFERRER)
    );
    assert_eq!(
        hdr_val(&h_idx, HEADER_CROSS_ORIGIN_RESOURCE_POLICY).as_deref(),
        Some(HEADER_VALUE_CORP_SAME_ORIGIN)
    );
    let (st_emb, h_emb, _) = srv.req("GET", "/index.html?embed=1", None, &[]);
    assert_eq!(st_emb, 200);
    assert_eq!(
        hdr_val(&h_emb, HEADER_CROSS_ORIGIN_RESOURCE_POLICY).as_deref(),
        Some(HEADER_VALUE_CORP_CROSS_ORIGIN)
    );

    let put_a = format!("/api/tona/blobs/{sha}?session_id=room_a&name=vox.wav");
    assert_eq!(
        srv.status(
            "POST",
            "/api/samples/upload?name=test.wav&session_id=room_a",
            Some(&wav),
            &viewer
        ),
        403
    );
    assert_eq!(srv.status("PUT", &put_a, Some(&wav), &viewer), 403);
    assert_eq!(srv.status("PUT", &put_a, Some(&wav), &auth), 200);
    assert!(srv.data_dir.path().join("blobs").join(&sha).is_file());
    let dup_path = srv
        .data_dir
        .path()
        .join("studio/sessions_studio/room_a/blobs")
        .join(&sha);
    assert!(!dup_path.exists());

    let put_b = format!("/api/tona/blobs/{sha}?session_id=room_b&name=vox_copy.wav");
    let (st2, _, b2) = srv.req("PUT", &put_b, Some(&wav), &auth);
    assert_eq!(st2, 200);
    assert!(String::from_utf8_lossy(&b2).contains("\"deduplicated\": true"));

    let (st_ok, _, body_ok) = srv.req(
        "GET",
        &format!("/api/tona/blobs/{sha}?session_hash=room_a"),
        None,
        &auth,
    );
    assert_eq!(st_ok, 200);
    assert_eq!(body_ok, wav);
    assert_eq!(
        srv.status(
            "GET",
            &format!("/api/tona/blobs/{sha}?session_hash=room_other"),
            None,
            &auth
        ),
        404
    );
    // [C1] Omitting session_id on GET existing blob -> 403, and omitting on PUT -> 400!
    assert_eq!(
        srv.status("GET", &format!("/api/tona/blobs/{sha}"), None, &auth),
        403
    );
    let unscoped_extra = vec![0x66_u8; 32];
    let unscoped_sha = compute_sha256_bytes_hex(&unscoped_extra);
    assert_eq!(
        srv.status(
            "PUT",
            &format!("/api/tona/blobs/{unscoped_sha}"),
            Some(&unscoped_extra),
            &auth
        ),
        400
    );

    let extra = vec![0x55_u8; 512];
    let extra_sha = compute_sha256_bytes_hex(&extra);
    let extra_put = format!("/api/tona/blobs/{extra_sha}?session_id=room_a");
    assert_eq!(
        srv.status("PUT", &extra_put, Some(&extra), &auth),
        STATUS_INSUFFICIENT_STORAGE
    );

    let r_body = br#"{"code":"bpm: 120\nkick = Drum(#kick)\n#main 1bar { kick [x _ x _] }\n","duration":0.2}"#;
    let r_hdrs = [
        ("Authorization", bearer.as_str()),
        ("Content-Type", "application/json"),
    ];
    for _ in 0..2 {
        assert_eq!(
            srv.status("POST", "/api/tona/render", Some(r_body), &r_hdrs),
            200
        );
    }
    let (st_r429, h_r429, _) = srv.req("POST", "/api/tona/render", Some(r_body), &r_hdrs);
    assert_eq!(st_r429, STATUS_TOO_MANY_REQUESTS);
    assert!(hdr_val(&h_r429, HEADER_RETRY_AFTER).is_some());
    // [M2] RenderOfflineAudio and ExportVideo via POST /api/tona/command MUST share render_window limit!
    for cmd_body in [
        br#"{"cmd":"render_offline_audio","duration_seconds":0.2}"#.as_slice(),
        br#"{"cmd":"export_video","duration_seconds":0.2}"#.as_slice(),
    ] {
        let (st_c429, h_c429, _) = srv.req("POST", "/api/tona/command", Some(cmd_body), &r_hdrs);
        assert_eq!(st_c429, STATUS_TOO_MANY_REQUESTS);
        assert!(hdr_val(&h_c429, HEADER_RETRY_AFTER).is_some());
    }

    let bad = [("Authorization", "Bearer wrong")];
    for _ in 0..2 {
        assert_eq!(srv.status("GET", "/api/sessions", None, &bad), 401);
    }
    let (st_a429, h_a429, _) = srv.req("GET", "/api/sessions", None, &bad);
    assert_eq!(st_a429, STATUS_TOO_MANY_REQUESTS);
    assert!(hdr_val(&h_a429, HEADER_RETRY_AFTER).is_some());
}

#[test]
fn gate_r_midi_smf_export_and_ableton_als_import_interchange_fidelity() {
    let mut ws = TonaWorkspace::new_starter("Interchange Fidelity", 120.0);
    ws.master_source = String::from(concat!(
        "bpm: 120\nmeter: 4/4\nroot: C3\nscale: #minor\n\n",
        "#main 4bars { }\n\n",
        "song {\n    #main\n    meter 1: 4/4  3: 3/4\n    bpm 1: 120 #step  3: 144 #step\n}\n",
    ));
    ws.upsert_track_with_path(
        "lead",
        "Lead",
        "#00E5FF",
        "tracks/lead.tona",
        concat!(
            "lead = PolySynth(waveform: #saw)\n\n",
            "#main {\n",
            "    lead [C4:4 Eb4:4 G4:4 Bb4:4 | C5:4 Bb4:4 G4:4 Eb4:4 | C4:4 G4:4 Eb4:4 C4:4 | G3:4 C4:4 Eb4:4 G4:4]\n",
            "}\n\n",
            "song {\n",
            "    lead.vibrato_depth 1: 0.25  2: 0.85\n",
            "    lead.sustain_pedal 1: 1  2: 0\n",
            "    lead.mpe_bend 1: 0  2: 1.5\n",
            "}\n",
        ),
    );
    let smf = export_workspace_to_midi_smf(&ws);
    assert_eq!(&smf[0..4], b"MThd");

    let tempo_n = smf.windows(3).filter(|w| *w == [0xFF, 0x51, 0x03]).count();
    let ts_n = smf.windows(3).filter(|w| *w == [0xFF, 0x58, 0x04]).count();
    assert!(
        tempo_n >= 2,
        "Expected >= 2 FF 51 tempo events, found {tempo_n}"
    );
    assert!(
        ts_n >= 2,
        "Expected >= 2 FF 58 time-sig events, found {ts_n}"
    );
    assert!(
        smf.windows(2)
            .any(|w| (w[0] & 0xF0) == 0xB0 && w[1] == 0x01)
    );
    assert!(
        smf.windows(2)
            .any(|w| (w[0] & 0xF0) == 0xB0 && w[1] == 0x40)
    );
    assert!(
        smf.windows(3)
            .any(|w| (w[0] & 0xF0) == 0xE0 && w[1] < 0x80 && w[2] < 0x80)
    );

    let imp = import_midi_smf_to_workspace(&smf).expect("re-import SMF");
    let ast = tonalang::parse_script(&imp.master_source).expect("parse master");
    let (mut s120, mut s144, mut s34) = (false, false, false);
    for stmt in &ast.body {
        if let tonalang::ast::Statement::Song(sb) = stmt {
            for row in &sb.rows {
                if let tonalang::ast::SongRow::Automation(lane) = row {
                    if lane.target.eq_ignore_ascii_case("bpm") {
                        s120 |= lane
                            .points
                            .iter()
                            .any(|p| p.value.num.is_some_and(|v| (v - 120.0).abs() < 0.5));
                        s144 |= lane
                            .points
                            .iter()
                            .any(|p| p.value.num.is_some_and(|v| (v - 144.0).abs() < 0.5));
                    } else if lane.target.eq_ignore_ascii_case("meter") {
                        s34 |= lane.points.iter().any(|p| p.value.fraction == Some((3, 4)));
                    }
                }
            }
        }
    }
    assert!(
        s120 && s144,
        "Missing re-imported BPM lane:\n{}",
        imp.master_source
    );
    assert!(s34, "Missing re-imported 3/4 meter:\n{}", imp.master_source);
    let lead_re = imp.get_track_source("lead").expect("lead track");
    assert!(lead_re.contains("lead.mpe_bend") && lead_re.contains("lead.vibrato_depth"));

    let als_xml = concat!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Ableton MajorVersion="5" MinorVersion="12.0"><LiveSet><Tracks>"#,
        r#"<MidiTrack Id="0"><Name><EffectiveName Value="808 Kick &amp; Sub" /></Name>"#,
        r#"<DeviceChain><DeviceChain><Devices><DrumGroupDevice Id="10" /></Devices></DeviceChain></DeviceChain>"#,
        r#"<MainSequencer><ClipTimeable><ArrangerAutomation><Events><MidiClip Time="0"><Notes><KeyTracks>"#,
        r#"<KeyTrack><MidiKey Value="36" /><Notes><MidiNoteEvent Time="0" Duration="0.25" Velocity="115" /></Notes></KeyTrack>"#,
        r#"</KeyTracks></Notes></MidiClip></Events></ArrangerAutomation></ClipTimeable></MainSequencer></MidiTrack>"#,
        r#"<MidiTrack Id="1"><Name><EffectiveName Value="Lead &lt;Saw&gt; &amp; Pad" /></Name><DeviceChain>"#,
        r#"<MainSequencer><ClipTimeable><ArrangerAutomation><Events><MidiClip Time="0"><Notes><KeyTracks>"#,
        r#"<KeyTrack><MidiKey Value="60" /><Notes><MidiNoteEvent Time="0" Duration="1" Velocity="100" /></Notes></KeyTrack>"#,
        r#"</KeyTracks></Notes></MidiClip></Events></ArrangerAutomation></ClipTimeable></MainSequencer></DeviceChain></MidiTrack>"#,
        r#"<AudioTrack Id="2"><Name><EffectiveName Value="Vox &quot;Main&quot;" /></Name></AudioTrack></Tracks>"#,
        r#"<MasterTrack><DeviceChain><Mixer><Tempo><Manual Value="132" /></Tempo>"#,
        r#"<TimeSignature><TimeSignatures><RemoteableTimeSignature Id="20"><Numerator Value="3" /><Denominator Value="4" />"#,
        r#"</RemoteableTimeSignature></TimeSignatures></TimeSignature></Mixer></DeviceChain></MasterTrack>"#,
        r#"<ScaleInformation><RootNote Value="5" /><Name Value="Dorian" /></ScaleInformation>"#,
        r#"<Locators><Locators><Locator Id="30"><Time Value="0" /><Name Value="Intro &amp; &quot;Drop&quot; &apos;A&apos;" /></Locator></Locators></Locators>"#,
        r#"</LiveSet></Ableton>"#,
    );
    let als = parse_ableton_als_to_source(Some(String::from(als_xml)), None).expect("import ALS");
    for needle in [
        "bpm: 132",
        "meter: 3/4",
        "root: F3",
        "scale: #dorian",
        "= Drum(#kick)",
        "= PolySynth(",
        "= Audio()",
        r#"Intro & \"Drop\" 'A'"#,
    ] {
        assert!(
            als.contains(needle),
            "Missing '{needle}' in imported ALS:\n{als}"
        );
    }
    let errs: Vec<_> = tonalang::compile(&als)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(
        errs.is_empty(),
        "Imported ALS compile errors: {errs:?}\n{als}"
    );
}
