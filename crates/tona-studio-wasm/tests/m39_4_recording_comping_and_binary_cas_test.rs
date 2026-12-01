//! M39.4 Integration Tests: Auto-numbered Web take recording into `song {}`, strict WAV decoding
//! (zero unsafe raw-`i16le` static fallback), multi-take equal-power crossfade comping
//! (`comp_takes_with_equal_power_crossfade`), and per-asset binary OPFS / `IndexedDB` CAS storage.

use std::fmt::Write as _;

use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand, TransportCommand},
    ids::{ClientSeq, Rev},
    intent::StudioIntent,
};
use tona_studio_wasm::{
    WasmStudioWorker,
    samples_sync::{
        CompTakeSegmentSpec, FinalizeRecordedTakeRequest, SampleDecodeError,
        decode_pcm_or_wav_bytes, decode_wav_strict,
    },
};
use tonalang::workspace::compute_sha256_bytes_hex;

fn build_constant_wav(amplitude: f32, frames: usize, sample_rate: u32) -> Vec<u8> {
    let mut pcm = Vec::with_capacity(frames * 2);
    for _ in 0..frames {
        pcm.push(amplitude);
        pcm.push(amplitude);
    }
    let (wav_bytes, _) = encode_wav_bytes(&pcm, 2, sample_rate, WavEncodingFormat::Pcm16);
    wav_bytes
}

#[test]
fn test_m39_4_auto_numbered_takes_insert_audio_track_and_song_rows_with_latency_comp() {
    let mut worker = WasmStudioWorker::for_project("#s=m39_4_takes");
    let seed = "bpm: 120\nlead = Saw()\n\n#intro 4bars {\n    lead [C4 _ E4 _]\n}\n\nsong {\n    #intro\n}\n";
    let env = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(1),
        Rev(1),
        StudioCommand::ApplyIntent(StudioIntent::EditCodeText {
            new_text: String::from(seed),
        }),
    ));
    assert!(format!("{env:?}").contains("StateDelta"));

    // 1. First take at beat 4 with 128-frame latency comp leading silence trimmed away
    let mut pcm_l1 = vec![0.0_f32; 128];
    pcm_l1.extend(vec![0.4_f32; 24_000]); // 0.5s @ 48kHz = 1 beat @ 120 BPM
    let pcm_r1 = pcm_l1.clone();
    let res1 = worker
        .finalize_recorded_take_into_song(&FinalizeRecordedTakeRequest {
            track_id: "vox",
            requested_take_name: "vox_take",
            pcm_left: &pcm_l1,
            pcm_right: &pcm_r1,
            sample_rate: 48_000.0,
            start_beat: 4.0,
            latency_comp_frames: 128,
        })
        .expect("first take finalize");
    assert_eq!(res1.take_path, "audio/rec/vox_take1.wav");
    assert_eq!(res1.frames, 24_000);
    assert!(
        res1.updated_source
            .lines()
            .any(|l| l.split_whitespace().eq(["vox", "=", "Audio(in:", "1)"])),
        "Missing Audio(in: 1) track decl:\n{}",
        res1.updated_source
    );
    assert!(
        res1.updated_source.contains("\"audio/rec/vox_take1.wav\""),
        "Missing take1 row in song block:\n{}",
        res1.updated_source
    );
    let decoded1 = decode_wav_strict(&res1.wav_bytes).expect("valid take1 wav");
    assert!(
        (decoded1.data[0] - 0.4).abs() < 0.01,
        "Leading 128 latency frames must be trimmed, got sample[0]={}",
        decoded1.data[0]
    );

    // 2. Second take on same track must NOT overwrite take1; auto-numbers to take2
    let pcm_l2 = vec![0.7_f32; 24_000];
    let pcm_r2 = vec![0.7_f32; 24_000];
    let res2 = worker
        .finalize_recorded_take_into_song(&FinalizeRecordedTakeRequest {
            track_id: "vox",
            requested_take_name: "vox_take",
            pcm_left: &pcm_l2,
            pcm_right: &pcm_r2,
            sample_rate: 48_000.0,
            start_beat: 8.0,
            latency_comp_frames: 0,
        })
        .expect("second take finalize");
    assert_eq!(res2.take_path, "audio/rec/vox_take2.wav");
    assert!(res2.updated_source.contains("\"audio/rec/vox_take1.wav\""));
    assert!(res2.updated_source.contains("\"audio/rec/vox_take2.wav\""));
    assert!(worker.opfs.has_cas_blob(&res1.sha256));
    assert!(worker.opfs.has_cas_blob(&res2.sha256));
    assert!(worker.idb.has_binary_blob(&res1.sha256));
    assert!(worker.idb.has_binary_blob(&res2.sha256));

    // 3. TransportCommand::SetRecording guards against duplicate start/stop dispatches
    let drained_before = worker.drain_audio_worklet_messages();
    assert_ne!(drained_before, [] as [String; 0]);
    let r1 = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(2),
        Rev(worker.core.state().revision.0),
        StudioCommand::Transport(TransportCommand::SetRecording { enabled: true }),
    ));
    let r2 = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(3),
        Rev(worker.core.state().revision.0),
        StudioCommand::Transport(TransportCommand::SetRecording { enabled: true }),
    ));
    assert!(format!("{r1:?}").contains("StateDelta"));
    assert!(format!("{r2:?}").contains("StateDelta"));
    let start_msgs = worker.drain_audio_worklet_messages();
    let start_count = start_msgs
        .iter()
        .filter(|m| m.contains("\"type\":\"start_take_recording\""))
        .count();
    assert_eq!(
        start_count, 1,
        "Duplicate SetRecording(true) must emit only once"
    );

    let s1 = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(4),
        Rev(worker.core.state().revision.0),
        StudioCommand::Transport(TransportCommand::SetRecording { enabled: false }),
    ));
    let s2 = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(5),
        Rev(worker.core.state().revision.0),
        StudioCommand::Transport(TransportCommand::SetRecording { enabled: false }),
    ));
    assert!(format!("{s1:?}").contains("StateDelta"));
    assert!(format!("{s2:?}").contains("StateDelta"));
    let stop_msgs = worker.drain_audio_worklet_messages();
    let stop_count = stop_msgs
        .iter()
        .filter(|m| m.contains("\"type\":\"stop_take_recording\""))
        .count();
    assert_eq!(
        stop_count, 1,
        "Duplicate SetRecording(false) must emit only once"
    );
}

#[test]
fn test_m39_4_malformed_wav_fails_loudly_without_raw_i16le_static_fallback() {
    // 1. Truncated/corrupt RIFF WAV header (even byte length!) must fail loudly — NEVER raw i16le static
    let corrupt_riff = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00CORRUPT!!!";
    assert!(corrupt_riff.len().is_multiple_of(2));
    assert!(matches!(
        decode_wav_strict(corrupt_riff),
        Err(SampleDecodeError::MalformedWav(_))
    ));
    let err = decode_pcm_or_wav_bytes(corrupt_riff, 48_000.0)
        .expect_err("Corrupt RIFF WAV must fail loudly instead of decoding as i16le static");
    assert!(err.contains("Malformed WAV"));

    // 2. HTML 404 page (even byte length) must fail loudly
    let html_404 = b"<html><body>404 Not Found!</body></html>";
    assert!(html_404.len().is_multiple_of(2));
    assert!(decode_pcm_or_wav_bytes(html_404, 48_000.0).is_err());

    // 3. Random non-WAV garbage bytes (even length, not valid normalized f32) must fail loudly
    let garbage: [u8; 18] = [
        0xDE, 0xAD, 0xBE, 0xEF, 0xFF, 0x7F, 0x00, 0x80, 0xCA, 0xFE, 0xBA, 0xBE, 0xAA, 0x55, 0x13,
        0x37, 0x99, 0x88,
    ];
    assert!(decode_pcm_or_wav_bytes(&garbage, 48_000.0).is_err());

    // 4. Empty buffer fails with EmptyPayload
    assert_eq!(decode_wav_strict(&[]), Err(SampleDecodeError::EmptyPayload));
}

#[test]
fn test_m39_4_multi_take_comping_crossfades_slices_into_song_and_binary_cas() {
    let mut worker = WasmStudioWorker::for_project("#s=m39_4_comping");
    let seed = "bpm: 120\nvox = Audio(in: 1)\n\nsong {\n    vox 1 \"audio/rec/vox_take1.wav\" dur: 4beats\n}\n";
    let env = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(1),
        Rev(1),
        StudioCommand::ApplyIntent(StudioIntent::EditCodeText {
            new_text: String::from(seed),
        }),
    ));
    assert!(format!("{env:?}").contains("StateDelta"));

    // Register 3 distinct takes (48,000 frames = 1.0s = 2 beats @ 120 BPM each)
    let wav1 = build_constant_wav(0.25, 48_000, 48_000);
    let wav2 = build_constant_wav(0.75, 48_000, 48_000);
    let wav3 = build_constant_wav(-0.50, 48_000, 48_000);
    assert!(
        worker
            .register_sample_wav_bytes("audio/rec/vox_take1.wav", &wav1, false)
            .is_ok()
    );
    assert!(
        worker
            .register_sample_wav_bytes("audio/rec/vox_take2.wav", &wav2, false)
            .is_ok()
    );
    assert!(
        worker
            .register_sample_wav_bytes("audio/rec/vox_take3.wav", &wav3, false)
            .is_ok()
    );

    let segments = [
        CompTakeSegmentSpec {
            take_path: String::from("audio/rec/vox_take1.wav"),
            start_beat: 0.0,
            end_beat: 1.0,
            source_offset_beats: 0.0,
        },
        CompTakeSegmentSpec {
            take_path: String::from("audio/rec/vox_take2.wav"),
            start_beat: 1.0,
            end_beat: 2.0,
            source_offset_beats: 0.0,
        },
        CompTakeSegmentSpec {
            take_path: String::from("audio/rec/vox_take3.wav"),
            start_beat: 2.0,
            end_beat: 3.0,
            source_offset_beats: 0.0,
        },
    ];
    let comp = worker
        .comp_takes_into_song("vox", &segments, 4.0)
        .expect("comp_takes_into_song must render equal-power comp");
    assert_eq!(comp.comp_path, "audio/rec/vox_comp1.wav");
    assert_eq!(comp.total_frames, 72_000); // 3 beats @ 120 BPM @ 48 kHz
    assert!(
        comp.updated_source.contains("\"audio/rec/vox_comp1.wav\""),
        "Comp clip missing from song block:\n{}",
        comp.updated_source
    );
    assert!(worker.opfs.has_cas_blob(&comp.sha256));

    // Verify smooth equal-power transition around boundary frame 24,000 (take1 0.25 -> take2 0.75)
    let decoded = decode_wav_strict(&comp.wav_bytes).expect("valid comp WAV");
    let before_boundary = decoded.data[100 * 2];
    let mid_boundary = decoded.data[24_000 * 2];
    let after_boundary = decoded.data[30_000 * 2];
    let third_seg = decoded.data[60_000 * 2];
    assert!((before_boundary - 0.25).abs() < 0.02);
    assert!(
        mid_boundary > 0.45 && mid_boundary < 0.85,
        "Expected equal-power crossfade midpoint around ~0.707*(0.25+0.75), got {mid_boundary}"
    );
    assert!((after_boundary - 0.75).abs() < 0.02);
    assert!((third_seg - (-0.50)).abs() < 0.02);
}

#[test]
fn test_m39_4_binary_cas_eliminates_hex_json_bloat_and_migrates_legacy_hex_manifests() {
    let mut worker = WasmStudioWorker::for_project("#s=m39_4_cas_roundtrip");
    let wav_bytes = build_constant_wav(0.35, 24_000, 48_000); // ~96 KB WAV
    assert!(wav_bytes.len() > 90_000);
    let expected_sha = compute_sha256_bytes_hex(&wav_bytes);

    let registered = worker
        .register_binary_cas_blob("audio/rec/bass_take1.wav", &expected_sha, &wav_bytes)
        .expect("register_binary_cas_blob");
    assert_eq!(registered.sha256, expected_sha);
    assert_eq!(registered.byte_len, wav_bytes.len());

    // Serialized v2 manifest MUST be lightweight metadata only (ZERO wav_hex / wav_bytes bloat!)
    let manifest_json = worker.save_samples_manifest_json();
    assert!(manifest_json.contains("\"version\":2"));
    assert!(manifest_json.contains(&expected_sha));
    assert!(
        !manifest_json.contains("wav_hex"),
        "v2 manifest must NOT embed 2x hex audio blobs: {manifest_json}"
    );
    assert!(
        manifest_json.len() < 512,
        "v2 manifest for 96KB WAV must stay tiny metadata (<512B), got {}B",
        manifest_json.len()
    );

    // IdbStore::to_json() MUST NOT embed standalone binary blobs either
    let idb_json = worker.idb.to_json().expect("idb to_json");
    assert!(
        idb_json.len() < 4096,
        "IdbStore JSON must not inline binary blobs, got {}B",
        idb_json.len()
    );
    assert_eq!(worker.idb.blob_count(), 1);

    // Roundtrip reload into fresh worker resolves binary blob by sha256 from binary CAS
    let mut reloaded = WasmStudioWorker::for_project("#s=m39_4_cas_reloaded");
    assert!(reloaded.load_samples_manifest_json(&manifest_json));
    assert!(
        reloaded
            .sample_bank
            .contains_key("audio/rec/bass_take1.wav")
    );

    // Evicting the binary CAS blob reports it as missing for collaborator remote fetch
    assert!(reloaded.opfs.evict_cas_blob(&expected_sha));
    let mut missing_worker = WasmStudioWorker::for_project("#s=m39_4_cas_missing");
    let missing = missing_worker
        .find_missing_cas_manifest_entries(&manifest_json)
        .expect("find missing");
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].sha256, expected_sha);
    assert!(!missing_worker.load_samples_manifest_json(&manifest_json));

    // Legacy v1 hex manifest migrates cleanly into v2 binary CAS on load
    let small_wav = build_constant_wav(0.2, 256, 48_000);
    let mut legacy_hex = String::with_capacity(small_wav.len() * 2);
    for b in &small_wav {
        if let Err(err) = write!(&mut legacy_hex, "{b:02x}") {
            panic!("hex write failed: {err}");
        }
    }
    let legacy_manifest = format!(
        "{{\"version\":1,\"project_id\":\"legacy\",\"samples\":[{{\"name\":\"legacy_loop.wav\",\"wav_hex\":\"{legacy_hex}\"}}]}}"
    );
    let mut migrated = WasmStudioWorker::for_project("#s=m39_4_cas_migrated");
    assert!(migrated.load_samples_manifest_json(&legacy_manifest));
    assert!(migrated.sample_bank.contains_key("legacy_loop.wav"));
    let upgraded_json = migrated.save_samples_manifest_json();
    assert!(upgraded_json.contains("\"version\":2"));
    assert!(!upgraded_json.contains("wav_hex"));

    // SHA-256 mismatch on register_binary_cas_blob fails loudly
    let wrong_sha = "0".repeat(64);
    let mismatch = migrated
        .register_binary_cas_blob("audio/rec/bad.wav", &wrong_sha, &small_wav)
        .expect_err("mismatched sha256 must fail loudly");
    assert!(mismatch.contains("SHA-256 mismatch"));
}

#[test]
fn test_m39_4_wasm_bridge_routes_render_comp_takes_cas_assets_and_multi_stem_placement() {
    let mut worker = WasmStudioWorker::for_project("#s=m39_4_bridge_router");
    let seed = "bpm: 120\nvox = Audio(in: 1)\n\nsong {\n    vox 1 \"audio/rec/vox_take1.wav\" dur: 4beats\n}\n";
    let load_json = serde_json::json!({ "cmd": "load_script", "code": seed }).to_string();
    let load_resp = worker.execute_bridge_command_json(&load_json, "#s=m39_4_bridge_router");
    assert!(load_resp.contains("\"status\":\"document_updated\""));

    let wav1 = build_constant_wav(0.25, 48_000, 48_000);
    let wav2 = build_constant_wav(0.75, 48_000, 48_000);
    let sha1 = compute_sha256_bytes_hex(&wav1);
    let sha2 = compute_sha256_bytes_hex(&wav2);

    // 1. Register both takes via `dispatch_studio_event` -> `register_sample_cas_asset`
    for (path, sha, bytes) in [
        ("audio/rec/vox_take1.wav", &sha1, &wav1),
        ("audio/rec/vox_take2.wav", &sha2, &wav2),
    ] {
        let reg_cmd = serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "register_sample_cas_asset",
                "logical_path": path,
                "sha256_hex": sha,
                "byte_data": bytes,
            }
        })
        .to_string();
        let reg_raw = worker.execute_bridge_command_json(&reg_cmd, "#s=m39_4_bridge_router");
        let reg_val: serde_json::Value =
            serde_json::from_str(&reg_raw).expect("register_sample_cas_asset json");
        assert_eq!(reg_val["status"], "sample_cas_registered");
        assert_eq!(reg_val["entry"]["sha256"], sha.as_str());
    }

    // 2. Dispatch `render_comp_takes` through the WASM bridge event router
    let comp_cmd = serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "render_comp_takes",
            "track_id": "vox",
            "crossfade_ms": 4.0,
            "segments": [
                {
                    "take_id": "take1",
                    "start_beat": 0.0,
                    "end_beat": 1.0,
                    "source_offset_beats": 0.0
                },
                {
                    "take_id": "take2",
                    "start_beat": 1.0,
                    "end_beat": 2.0,
                    "source_offset_beats": 0.0
                }
            ]
        }
    })
    .to_string();
    let comp_raw = worker.execute_bridge_command_json(&comp_cmd, "#s=m39_4_bridge_router");
    let comp_val: serde_json::Value =
        serde_json::from_str(&comp_raw).expect("render_comp_takes json");
    assert_eq!(comp_val["status"], "document_updated");
    let updated_code = comp_val["code"].as_str().expect("updated code");
    assert!(
        updated_code.contains("\"audio/rec/vox_comp1.wav\""),
        "WASM render_comp_takes must insert comp clip into song block:\n{updated_code}"
    );
    let vox_clips = comp_val["studio_state"]["metadata"]["arrangement_clips"]["vox"]
        .as_array()
        .expect("vox arrangement clips");
    assert!(
        vox_clips
            .iter()
            .any(|c| c["sample_path"] == "audio/rec/vox_comp1.wav"
                && c["waveform_pyramid"].is_object()),
        "Rendered comp clip must include derived sample_path + real waveform_pyramid: {vox_clips:?}"
    );

    // 3. `find_missing_cas_manifest_entries` reports uncached remote peer hashes
    let remote_sha = "c".repeat(64);
    let remote_manifest = serde_json::json!({
        "version": 2,
        "project_id": "#s=m39_4_bridge_router",
        "samples": [
            { "name": "audio/rec/vox_take1.wav", "sha256": sha1, "byte_len": wav1.len(), "sample_rate": 48_000, "channels": 2 },
            { "name": "audio/rec/peer_take9.wav", "sha256": remote_sha, "byte_len": 1024, "sample_rate": 48_000, "channels": 2 }
        ]
    })
    .to_string();
    let missing_cmd = serde_json::json!({
        "cmd": "find_missing_cas_manifest_entries",
        "content": remote_manifest,
    })
    .to_string();
    let missing_raw = worker.execute_bridge_command_json(&missing_cmd, "#s=m39_4_bridge_router");
    let missing_val: serde_json::Value =
        serde_json::from_str(&missing_raw).expect("missing_cas_entries json");
    assert_eq!(missing_val["status"], "missing_cas_entries");
    let missing_arr = missing_val["missing"].as_array().expect("missing array");
    assert_eq!(missing_arr.len(), 1);
    assert_eq!(missing_arr[0]["name"], "audio/rec/peer_take9.wav");
    assert_eq!(missing_arr[0]["sha256"], remote_sha);

    // 4. `place_multi_stem_audio_clips` via bridge creates separate canonical Audio() tracks
    let multi_cmd = serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "place_multi_stem_audio_clips",
            "start_beat": 8.0,
            "stems": [
                { "sample_path": "stems/drums_stem.wav", "duration_beats": 8.0 },
                { "sample_path": "stems/bass_stem.wav", "duration_beats": 8.0 }
            ]
        }
    })
    .to_string();
    let multi_raw = worker.execute_bridge_command_json(&multi_cmd, "#s=m39_4_bridge_router");
    let multi_val: serde_json::Value =
        serde_json::from_str(&multi_raw).expect("place_multi_stem json");
    assert_eq!(multi_val["status"], "document_updated");
    let multi_code = multi_val["code"].as_str().expect("multi_stem code");
    assert!(multi_code.contains("drums_stem = Audio()"));
    assert!(multi_code.contains("bass_stem = Audio()"));
    assert!(multi_code.contains("\"stems/drums_stem.wav\""));
    assert!(multi_code.contains("\"stems/bass_stem.wav\""));
}
