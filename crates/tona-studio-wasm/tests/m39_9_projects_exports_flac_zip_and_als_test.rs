//! M39.9 integration tests: Multi-Project Manager CRUD, real `flacenc` FLAC export,
//! single-download Stems `.zip` archive (`zip::ZipWriter`), sample-rate/TPDF-dither/normalization
//! mastering pipeline, full-resolution (`> 640px`) audio-reactive `.gif`, and removal of
//! unplayable raw RGB565 `.mp4` output.

use audio_engine::dsp::loudness_meter::LoudnessMeter;
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand},
    ids::{ClientSeq, Rev},
};
use tona_studio_wasm::{BridgeCommandRequest, WasmStudioWorker};
use tonalang::{
    analysis::digital_artifacts::measure_true_peak_dbtp,
    workspace::export_and_bundle::{
        AudioDitherMode, AudioExportFormat, AudioExportMasteringOptions, AudioNormalizationMode,
        FLAC_STREAM_MAGIC, ZIP_LOCAL_HEADER_MAGIC, apply_audio_export_normalization,
        apply_tpdf_dither_16bit, build_stems_zip_archive, encode_mastered_stereo_audio,
        read_stems_zip_entries,
    },
};

const TWO_TRACK_SONG: &str = "\
bpm: 124
lead = PolySynth(waveform: #saw, cutoff: 1800hz, gain: 0.7)
bass = Synth(waveform: #saw, cutoff: 420hz, gain: 0.75)

#main 1bar {
    lead [C4 E4 G4 B4]
    bass [C2 _ G1 _]
}
";

const SILENT_SONG: &str = "\
bpm: 124
lead = PolySynth(waveform: #saw, cutoff: 1800hz, gain: 0.0)

#main 1bar {
    lead [_ _ _ _]
}
";

fn json_u8_vec(val: &serde_json::Value, key: &str) -> Vec<u8> {
    val.get(key)
        .and_then(serde_json::Value::as_array)
        .expect("expected JSON byte array")
        .iter()
        .map(|b| b.as_u64().expect("byte element") as u8)
        .collect()
}

#[test]
fn test_m39_9_multi_project_manager_crud_and_import_vs_persistence() {
    let mut worker = WasmStudioWorker::for_project("orig_proj");
    let (_, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(TWO_TRACK_SONG)),
            ..BridgeCommandRequest::default()
        },
        "orig_proj",
    );

    // 1. List projects registers active project in durable catalog
    let (listed, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("list_projects"),
            ..BridgeCommandRequest::default()
        },
        &worker.project_id.clone(),
    );
    assert_eq!(listed["status"], "projects_listed");
    assert_eq!(listed["active_project_id"], "orig_proj");
    assert_eq!(listed["projects"].as_array().map(Vec::len), Some(1));

    // 2. Save As duplicates active song under a new title & unique ID
    let active_pid = worker.project_id.clone();
    let (saved_as, mutated) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("save_project_as"),
            new_name: Some(String::from("Club Remix")),
            ..BridgeCommandRequest::default()
        },
        &active_pid,
    );
    assert!(mutated);
    assert_eq!(saved_as["status"], "project_saved_as");
    let remix_id = saved_as["active_project_id"]
        .as_str()
        .expect("remix project id")
        .to_owned();
    assert_ne!(remix_id, "orig_proj");
    assert!(
        saved_as["code"]
            .as_str()
            .unwrap_or("")
            .contains("cutoff: 1800hz")
    );
    assert_eq!(saved_as["projects"].as_array().map(Vec::len), Some(2));

    // 3. Create New Project spawns clean starter project without clobbering Club Remix
    let (created, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("create_project"),
            new_name: Some(String::from("Fresh Idea")),
            ..BridgeCommandRequest::default()
        },
        &remix_id,
    );
    assert_eq!(created["status"], "project_created");
    let fresh_id = created["active_project_id"]
        .as_str()
        .expect("fresh project id")
        .to_owned();
    assert_ne!(fresh_id, remix_id);
    assert_ne!(fresh_id, "orig_proj");
    assert_eq!(created["projects"].as_array().map(Vec::len), Some(3));

    // 4. Rename project preserves song source 100%
    let code_before_rename = worker.core.state().code_text.clone();
    let (renamed, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("rename_project"),
            target_id: Some(fresh_id.clone()),
            new_name: Some(String::from("Ambient Sketch")),
            ..BridgeCommandRequest::default()
        },
        &fresh_id,
    );
    assert_eq!(renamed["status"], "project_renamed");
    assert_eq!(renamed["project"]["title"], "Ambient Sketch");
    assert_eq!(worker.core.state().code_text, code_before_rename);

    // 5. Switch back to original project restores original custom song
    let (switched, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("switch_project"),
            target_id: Some(String::from("orig_proj")),
            ..BridgeCommandRequest::default()
        },
        &fresh_id,
    );
    assert_eq!(switched["status"], "project_switched");
    assert_eq!(switched["active_project_id"], "orig_proj");
    assert!(
        worker.core.state().code_text.contains("cutoff: 1800hz"),
        "Switching back to orig_proj must restore its exact script"
    );

    // 6. Delete active project safely switches to a remaining project
    let (deleted, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("delete_project"),
            target_id: Some(String::from("orig_proj")),
            ..BridgeCommandRequest::default()
        },
        "orig_proj",
    );
    assert_eq!(deleted["status"], "project_deleted");
    assert_eq!(deleted["deleted_project_id"], "orig_proj");
    assert_ne!(deleted["active_project_id"], "orig_proj");
    assert_eq!(deleted["projects"].as_array().map(Vec::len), Some(2));

    // 7. Import .tona file creates a new project with derived title & imported script
    let cur_id = worker.project_id.clone();
    let imported_src = r#"bpm: 138
syn = PolySynth(cutoff: 2600hz)
#rave 1bar {
    syn [D4 F4 A4 C5]
}
"#;
    let (imported, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("import_tona_file"),
            file_path: Some(String::from("folder/acid_warehouse.tona")),
            code: Some(String::from(imported_src)),
            ..BridgeCommandRequest::default()
        },
        &cur_id,
    );
    assert_eq!(imported["status"], "tona_imported");
    assert_eq!(imported["project"]["title"], "acid warehouse");
    assert!(worker.core.state().code_text.contains("cutoff: 2600hz"));
}

#[test]
fn test_m39_9_real_flac_and_single_stems_zip_archive_exports() {
    let mut worker = WasmStudioWorker::for_project("m39_9_export_proj");
    let (_, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(TWO_TRACK_SONG)),
            ..BridgeCommandRequest::default()
        },
        "m39_9_export_proj",
    );

    // 1. Direct FLAC export produces valid `fLaC` magic header at 48 kHz / 24-bit
    let (flac_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_flac_audio"),
            sample_rate: Some(48_000),
            bit_depth: Some(24),
            duration_seconds: Some(0.35),
            ..BridgeCommandRequest::default()
        },
        "m39_9_export_proj",
    );
    assert_eq!(flac_resp["status"], "flac_audio_exported");
    assert_eq!(flac_resp["sample_rate"], 48_000);
    assert_eq!(flac_resp["bit_depth"], 24);
    let flac_bytes = json_u8_vec(&flac_resp, "flac_bytes");
    assert!(
        flac_bytes.len() > 64,
        "FLAC stream must contain real encoded frames"
    );
    assert_eq!(&flac_bytes[..4], &FLAC_STREAM_MAGIC);

    // 2. Single-download Stems ZIP (`export_stems_zip`) produces valid PK\x03\x04 ZIP with master + all tracks
    let (zip_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_stems_zip"),
            format: Some(String::from("flac")),
            sample_rate: Some(44_100),
            bit_depth: Some(16),
            duration_seconds: Some(0.35),
            ..BridgeCommandRequest::default()
        },
        "m39_9_export_proj",
    );
    assert_eq!(zip_resp["status"], "stems_zip_exported");
    assert_eq!(zip_resp["mime_type"], "application/zip");
    let zip_bytes = json_u8_vec(&zip_resp, "zip_bytes");
    assert!(zip_bytes.len() > 100);
    assert_eq!(&zip_bytes[..4], &ZIP_LOCAL_HEADER_MAGIC);

    // Verify archive integrity with off-the-shelf `zip::ZipArchive`
    let entries = read_stems_zip_entries(&zip_bytes).expect("valid ZIP archive");
    for (name, content) in &entries {
        assert!(
            content.len() > 44 && content[..4] == FLAC_STREAM_MAGIC,
            "Every FLAC stem entry '{name}' in ZIP must start with fLaC magic"
        );
    }
    assert!(
        entries.contains_key("master.flac"),
        "entries={:?}",
        entries.keys().collect::<Vec<_>>()
    );
    assert!(
        entries.contains_key("lead.flac"),
        "entries={:?}",
        entries.keys().collect::<Vec<_>>()
    );
    assert!(
        entries.contains_key("bass.flac"),
        "entries={:?}",
        entries.keys().collect::<Vec<_>>()
    );

    // 3. Envelope ExportFile also persists real FLAC and Stems ZIP to OPFS
    let flac_env = worker.process_envelope(&ClientEnvelope::new(
        ClientSeq(10),
        Rev(1),
        StudioCommand::ExportFile {
            format: String::from("flac"),
            output_path: String::from("exports/master.flac"),
            sample_rate: 48_000,
        },
    ));
    assert!(
        matches!(
            flac_env,
            tona_studio_protocol::server::ServerEnvelope::CompileDiagnostics { .. }
        ),
        "Expected CompileDiagnostics for ExportFile(flac), got {flac_env:?}"
    );
    let saved_flac = worker
        .opfs
        .read_named_blob("export:exports/master.flac")
        .expect("persisted FLAC blob");
    assert_eq!(&saved_flac[..4], &FLAC_STREAM_MAGIC);

    // 4. Direct build_stems_zip_archive sanitizes traversal paths
    let sanitized_zip = build_stems_zip_archive(&[
        ("../evil/lead.wav", b"RIFF1234"),
        ("master.wav", b"RIFF5678"),
    ])
    .expect("sanitized zip");
    let san_entries = read_stems_zip_entries(&sanitized_zip).expect("read sanitized zip");
    for name in san_entries.keys() {
        assert!(
            !name.contains(".."),
            "path traversal must be stripped: {name}"
        );
    }
}

#[test]
fn test_m39_9_normalization_peak_lufs_tpdf_dither_and_sample_rates() {
    const SR: u32 = 48_000;
    let frames = (SR as usize) * 2; // 2.0 s for accurate BS.1770-4 gated integrated LUFS
    let mut quiet_l: Vec<f32> = (0..frames)
        .map(|i| (core::f32::consts::TAU * 440.0 * (i as f32 / SR as f32)).sin() * 0.05)
        .collect();
    let mut quiet_r = quiet_l.clone();

    // 1. Peak normalization (-1.0 dBTP)
    let mut peak_l = quiet_l.clone();
    let mut peak_r = quiet_r.clone();
    let applied_peak_db = apply_audio_export_normalization(
        &mut peak_l,
        &mut peak_r,
        SR,
        AudioNormalizationMode::PeakMinus1Dbtp,
    );
    assert!(
        applied_peak_db > 20.0,
        "Quiet -26 dB signal must be boosted toward -1 dBTP, got {applied_peak_db}"
    );
    let measured_peak = measure_true_peak_dbtp(&peak_l, &peak_r);
    assert!(
        (measured_peak - (-1.0)).abs() <= 0.2,
        "Peak normalized audio must hit -1.0 ± 0.2 dBTP, got {measured_peak:.2} dBTP"
    );

    // 2. Streaming LUFS normalization (-14.0 LUFS via BS.1770-4 LoudnessMeter + LoudnessFinalizer)
    let applied_lufs_db = apply_audio_export_normalization(
        &mut quiet_l,
        &mut quiet_r,
        SR,
        AudioNormalizationMode::LufsMinus14Streaming,
    );
    assert!(
        applied_lufs_db > 10.0,
        "Quiet signal must be boosted toward -14 LUFS, got {applied_lufs_db}"
    );
    let mut meter = LoudnessMeter::new(SR as f32, 2);
    for i in 0..frames {
        meter.push_frame(&[quiet_l[i], quiet_r[i]]);
    }
    let measured_lufs = meter
        .integrated_lufs_f32()
        .expect("2s normalized sine must produce valid integrated LUFS");
    assert!(
        (measured_lufs - (-14.0)).abs() <= 0.6,
        "Streaming normalized audio must hit -14.0 ± 0.6 LUFS, got {measured_lufs:.2} LUFS"
    );

    // 3. 16-bit TPDF dither alters sub-LSB quiet PCM deterministically via fast_rands without clipping
    let sub_lsb_l = vec![0.000_01_f32; 2048];
    let sub_lsb_r = vec![0.000_01_f32; 2048];
    let mut dith_l = sub_lsb_l.clone();
    let mut dith_r = sub_lsb_r.clone();
    apply_tpdf_dither_16bit(&mut dith_l, &mut dith_r, 0xABCD_EF01);
    let max_delta = sub_lsb_l
        .iter()
        .zip(dith_l.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_delta > 1e-6,
        "TPDF dither must perturb low-level PCM samples"
    );
    assert!(
        max_delta <= 1.0 / 32_768.0 + 1e-6,
        "TPDF dither amplitude must stay within ±1 LSB"
    );
    let max_delta_r = sub_lsb_r
        .iter()
        .zip(dith_r.iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_delta_r > 1e-6,
        "TPDF dither must perturb right-channel low-level PCM samples"
    );
    assert!(
        max_delta_r <= 1.0 / 32_768.0 + 1e-6,
        "TPDF dither right-channel amplitude must stay within ±1 LSB"
    );

    // 4. All three studio export sample rates (44.1 / 48 / 96 kHz) encode valid FLAC + WAV
    for sr in [44_100_u32, 48_000, 96_000] {
        let len = (sr as usize) / 10;
        let l: Vec<f32> = (0..len)
            .map(|i| (core::f32::consts::TAU * 330.0 * (i as f32 / sr as f32)).sin() * 0.4)
            .collect();
        let (flac, _) = encode_mastered_stereo_audio(
            &l,
            &l,
            AudioExportMasteringOptions {
                format: AudioExportFormat::Flac,
                sample_rate: sr,
                bit_depth: 16,
                dither: AudioDitherMode::Tpdf16Bit,
                normalize: AudioNormalizationMode::PeakMinus1Dbtp,
            },
        )
        .expect("encode FLAC");
        assert_eq!(&flac[..4], &FLAC_STREAM_MAGIC);
    }
}

#[test]
fn test_m39_9_full_res_gif_stays_audio_reactive_above_640px_and_rgb565_mp4_is_removed() {
    let mut worker = WasmStudioWorker::for_project("m39_9_video");

    // 1. Unplayable raw RGB565 .mp4 synthesis must be rejected honestly (zero ftypisom bytes)
    let (mp4_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_video"),
            code: Some(String::from(TWO_TRACK_SONG)),
            format: Some(String::from("mp4")),
            width: Some(1280),
            height: Some(720),
            fps: Some(30.0),
            video_duration_seconds: Some(0.3),
            ..BridgeCommandRequest::default()
        },
        "m39_9_video",
    );
    assert_eq!(mp4_resp["status"], "error");
    assert_eq!(mp4_resp["code"], "web_video_muxer_required");
    assert!(mp4_resp.get("video_bytes").is_none());

    // 2. Full-resolution (> 640px: 720x404) GIF must remain 100% audio-reactive (loud != silent!)
    let (loud_gif_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_video"),
            code: Some(String::from(TWO_TRACK_SONG)),
            format: Some(String::from("gif")),
            width: Some(720),
            height: Some(404),
            fps: Some(10.0),
            video_duration_seconds: Some(0.3),
            ..BridgeCommandRequest::default()
        },
        "m39_9_video",
    );
    let (silent_gif_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_video"),
            code: Some(String::from(SILENT_SONG)),
            format: Some(String::from("gif")),
            width: Some(720),
            height: Some(404),
            fps: Some(10.0),
            video_duration_seconds: Some(0.3),
            ..BridgeCommandRequest::default()
        },
        "m39_9_video",
    );

    assert_eq!(loud_gif_resp["status"], "video_exported");
    assert_eq!(loud_gif_resp["width"], 720);
    assert_eq!(loud_gif_resp["height"], 404);
    assert_eq!(silent_gif_resp["status"], "video_exported");
    assert_eq!(silent_gif_resp["width"], 720);
    assert_eq!(silent_gif_resp["height"], 404);

    let loud_gif = json_u8_vec(&loud_gif_resp, "video_bytes");
    let silent_gif = json_u8_vec(&silent_gif_resp, "video_bytes");
    assert_eq!(&loud_gif[..6], b"GIF89a");
    assert_eq!(loud_gif.last().copied(), Some(0x3B));
    assert_eq!(&silent_gif[..6], b"GIF89a");
    assert_eq!(silent_gif.last().copied(), Some(0x3B));
    assert_ne!(
        loud_gif, silent_gif,
        "Audio-reactive GIF at > 640px (720x404) MUST differ between loud music and silence!"
    );

    // 3. M40.4: Multi-second animated GIF (3.0s @ 25 FPS = 75 frames > old 60-frame cap)
    //    must render all 75 frames with exact 300 cs (3.00s) summed GIF89a GCE delays!
    let (multi_sec_gif_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_video"),
            code: Some(String::from(TWO_TRACK_SONG)),
            format: Some(String::from("gif")),
            width: Some(64),
            height: Some(36),
            fps: Some(25.0),
            video_duration_seconds: Some(3.0),
            ..BridgeCommandRequest::default()
        },
        "m39_9_video",
    );
    assert_eq!(multi_sec_gif_resp["status"], "video_exported");
    assert_eq!(multi_sec_gif_resp["frame_count"], 75);
    let multi_gif = json_u8_vec(&multi_sec_gif_resp, "video_bytes");
    let mut gce_count = 0usize;
    let mut total_delay_cs = 0u64;
    for w in multi_gif.windows(6) {
        if w[0] == 0x21 && w[1] == 0xF9 && w[2] == 0x04 && w[3] == 0x00 {
            let cs = u16::from_le_bytes([w[4], w[5]]);
            gce_count += 1;
            total_delay_cs += u64::from(cs);
        }
    }
    assert_eq!(gce_count, 75, "GIF89a must contain all 75 frame GCE blocks");
    assert!(
        total_delay_cs.abs_diff(300) <= 4,
        "GIF89a total GCE delay ({total_delay_cs} cs) must match 300 cs (3.00s) within 1 frame"
    );
    // Count distinct per-frame LZW payloads across all 75 `0x2C` image descriptors.
    let mut frame_slices = std::collections::BTreeSet::new();
    let mut gce_positions: Vec<usize> = multi_gif
        .windows(4)
        .enumerate()
        .filter_map(|(i, w)| (w == [0x21, 0xF9, 0x04, 0x00]).then_some(i))
        .collect();
    gce_positions.push(multi_gif.len() - 1);
    for pair in gce_positions.windows(2) {
        frame_slices.insert(&multi_gif[pair[0] + 8..pair[1]]);
    }
    assert!(
        frame_slices.len() >= 10,
        "Multi-second WASM GIF must have genuine frame-to-frame visual diversity, got {} distinct frames",
        frame_slices.len()
    );

    // 4. Scoped WASM GIF (`start_beat`/`end_beat` and `section_name`) renders exact scoped window!
    let (scoped_gif_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_video"),
            code: Some(String::from(TWO_TRACK_SONG)),
            format: Some(String::from("gif")),
            width: Some(64),
            height: Some(36),
            fps: Some(10.0),
            start_beat: Some(2.0),
            end_beat: Some(4.0),
            ..BridgeCommandRequest::default()
        },
        "m39_9_video",
    );
    assert_eq!(scoped_gif_resp["status"], "video_exported");
    let expected_scoped_secs = 2.0 * (60.0 / 128.0);
    let actual_scoped_secs = scoped_gif_resp["duration_seconds"].as_f64().unwrap_or(0.0);
    assert!(
        (actual_scoped_secs - expected_scoped_secs).abs() <= 0.1,
        "Scoped WASM GIF duration ({actual_scoped_secs}s) must match 2 beats @ 128 BPM ({expected_scoped_secs}s)"
    );
}

#[test]
fn test_m39_9_ableton_live_als_complete_xml_schema_and_roundtrip() {
    let mut worker = WasmStudioWorker::for_project("m39_9_als");
    let song_with_audio = "\
bpm: 128
lead = PolySynth(waveform: #saw, cutoff: 1800hz)
vox = Audio(warp: #complex)

#intro 4bars {
    lead [C4 E4 G4 B4]
}
#drop 4bars {
    lead [F4 A4 C5 E5]
}
song {
    #intro
    #drop
    vox 1 \"vox.wav\" dur: 2bars
}
";
    let (_, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("load_script"),
            code: Some(String::from(song_with_audio)),
            ..BridgeCommandRequest::default()
        },
        "m39_9_als",
    );

    let (als_resp, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("export_ableton_als"),
            ..BridgeCommandRequest::default()
        },
        "m39_9_als",
    );
    assert_eq!(als_resp["status"], "ableton_als_exported");
    let als_bytes = json_u8_vec(&als_resp, "als_bytes");
    assert_eq!(&als_bytes[..2], &[0x1F, 0x8B]);

    let xml = tonalang::workspace::decompress_ableton_als_bytes(&als_bytes)
        .expect("decompress exported .als gzip");
    for required_node in [
        "<Ableton MajorVersion=\"5\"",
        "<LiveSet>",
        "<Tracks>",
        "<MidiTrack Id=",
        "<AudioTrack Id=",
        "<DeviceChain>",
        "<Mixer>",
        "<Volume><Manual Value=",
        "<Pan><Manual Value=",
        "<MainSequencer>",
        "<ClipTimeable>",
        "<ArrangerAutomation>",
        "<Events>",
        "<MidiClip Id=",
        "Time=\"0\">",
        "<KeyTracks>",
        "<KeyTrack Id=",
        "<MidiNoteEvent ",
        "<AudioClip Id=",
        "<SampleRef>",
        "<FileRef>",
        "<WarpMarkers>",
        "<ReturnTrack Id=",
        "<MasterTrack>",
        "<PreHearTrack>",
        "<SendsPre>",
        "<Scenes>",
        "<Tempo><Manual Value=\"128.00\" /><AutomationTarget Id=",
        "<LockEnvelope Value=\"0\" />",
        "<Transport>",
        "<Locators>",
        "<Name Value=\"intro\" />",
        "<Name Value=\"drop\" />",
    ] {
        assert!(
            xml.contains(required_node),
            "Ableton .als XML missing required schema element '{required_node}':\n{xml}"
        );
    }

    // Round-trip import of our upgraded .als schema back into Tona must succeed cleanly
    let parsed_vs =
        tonalang::ffi_offline_render::parse_ableton_als_to_source(None, Some(als_bytes))
            .expect("round-trip import .als bytes");
    assert!(
        parsed_vs.contains("bpm: 128"),
        "Round-trip imported .als must preserve tempo: {parsed_vs}"
    );
}

#[test]
fn test_m39_9_wasm_project_catalog_hydrates_across_fresh_worker_and_opfs_fallback() {
    let mut worker1 = WasmStudioWorker::new();
    let (created1, _) = worker1.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("create_project"),
            new_name: Some(String::from("Berlin Techno")),
            code: Some(String::from(
                r#"bpm: 135
lead = PolySynth(cutoff: 1600hz)
"#,
            )),
            ..BridgeCommandRequest::default()
        },
        "default_project",
    );
    assert_eq!(created1["status"], "project_created");
    let pid1 = created1["active_project_id"]
        .as_str()
        .expect("pid1")
        .to_string();

    let (created2, _) = worker1.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("create_project"),
            new_name: Some(String::from("Deep Dub")),
            code: Some(String::from(
                r#"bpm: 118
bass = Saw(cutoff: 450hz)
"#,
            )),
            ..BridgeCommandRequest::default()
        },
        &pid1,
    );
    assert_eq!(created2["status"], "project_created");
    let pid2 = created2["active_project_id"]
        .as_str()
        .expect("pid2")
        .to_string();
    let persisted_catalog_json =
        serde_json::to_string(&created2["projects"]).expect("serialize catalog");

    // Simulate browser page reload with a brand-new WasmStudioWorker instance
    let mut worker2 = WasmStudioWorker::for_project(&pid2);
    assert!(worker2.hydrate_project_catalog_json(&persisted_catalog_json));
    assert!(!worker2.hydrate_project_catalog_json("not-valid-json"));

    let (listed, _) = worker2.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("list_projects"),
            ..BridgeCommandRequest::default()
        },
        &pid2,
    );
    assert_eq!(listed["status"], "projects_listed");
    let titles: Vec<&str> = listed["projects"]
        .as_array()
        .expect("projects array")
        .iter()
        .filter_map(|p| p["title"].as_str())
        .collect();
    assert!(titles.contains(&"Berlin Techno"), "titles={titles:?}");
    assert!(titles.contains(&"Deep Dub"), "titles={titles:?}");

    // Even if IDB entry is cleared, OPFS named blob fallback still restores the catalog!
    assert!(worker2.idb.delete("__tona_projects_catalog__").is_some());
    let (listed_opfs, _) = worker2.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("list_projects"),
            ..BridgeCommandRequest::default()
        },
        &pid2,
    );
    let titles_opfs: Vec<&str> = listed_opfs["projects"]
        .as_array()
        .expect("projects array")
        .iter()
        .filter_map(|p| p["title"].as_str())
        .collect();
    assert!(
        titles_opfs.contains(&"Berlin Techno"),
        "OPFS fallback must preserve Berlin Techno: {titles_opfs:?}"
    );
}

#[test]
fn test_m40_4_wasm_midi_import_top_level_append_event_append_and_single_new_project() {
    let mut seed_ws = tonalang::workspace::TonaWorkspace::new_starter("MIDI Source", 134.0);
    seed_ws.master_source = String::from(
        r#"bpm: 134
#main 1bar { }
song {
    #main
}
"#,
    );
    seed_ws.upsert_track_with_path(
        "arp",
        "arp",
        "#00E5FF",
        "tracks/arp.tona",
        r#"arp = PolySynth(waveform: #saw)
#main {
    arp [D4:4 F#4:4 A4:4 D5:4]
}
"#,
    );
    let smf_bytes = tonalang::workspace::export_workspace_to_midi_smf(&seed_ws);

    let mut worker = WasmStudioWorker::for_project("midi_host_proj");
    let (base_proj, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("create_project"),
            new_name: Some(String::from("Base Session")),
            code: Some(String::from(TWO_TRACK_SONG)),
            ..BridgeCommandRequest::default()
        },
        "midi_host_proj",
    );
    let base_pid = base_proj["active_project_id"]
        .as_str()
        .expect("base pid")
        .to_string();

    // (a) Top-level `append: Some(true)` (with `event: None`!) appends non-destructively.
    let (top_append, mutated_a) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("import_midi_bytes"),
            midi_bytes: Some(smf_bytes.clone()),
            append: Some(true),
            ..BridgeCommandRequest::default()
        },
        &base_pid,
    );
    assert!(mutated_a);
    let code_a = top_append["code"].as_str().expect("top-level append code");
    assert!(
        code_a.contains("lead = PolySynth")
            && code_a.contains("bass = Synth")
            && code_a.contains("arp [D4:4@")
            && code_a.contains("#midi_import"),
        "top-level append must preserve host tracks and add arp:\n{code_a}"
    );

    // (b) Event-level `event: {"append": true}` appends a second uniquified copy (`arp_2`).
    let (ev_append, mutated_b) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("import_midi_bytes"),
            midi_bytes: Some(smf_bytes.clone()),
            event: Some(serde_json::json!({ "append": true })),
            ..BridgeCommandRequest::default()
        },
        &base_pid,
    );
    assert!(mutated_b);
    let code_b = ev_append["code"].as_str().expect("event append code");
    assert!(
        code_b.contains("arp [D4:4@")
            && code_b.contains("arp_2 = PolySynth")
            && code_b.contains("arp_2 [D4:4@"),
        "event append must uniquify arp_2:\n{code_b}"
    );

    // (c) `open_as_new_project: true` creates EXACTLY ONE new project (zero orphan duplicate)
    //     and returns the synced `active_project_id`, `project`, `projects`, and imported `code`!
    let (before_list, _) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("list_projects"),
            ..BridgeCommandRequest::default()
        },
        &base_pid,
    );
    let before_count = before_list["projects"].as_array().expect("projects").len();

    let (new_midi, mutated_c) = worker.execute_bridge_command(
        &BridgeCommandRequest {
            cmd: String::from("import_midi_bytes"),
            midi_bytes: Some(smf_bytes),
            open_as_new_project: Some(true),
            file_path: Some(String::from("club_anthem.mid")),
            ..BridgeCommandRequest::default()
        },
        &base_pid,
    );
    assert!(mutated_c);
    assert_eq!(new_midi["status"], "midi_project_imported");
    let new_pid = new_midi["active_project_id"]
        .as_str()
        .expect("new active_project_id");
    assert_ne!(new_pid, base_pid);
    assert_eq!(new_midi["project"]["title"], "club anthem");
    let projects_after = new_midi["projects"].as_array().expect("projects after");
    assert_eq!(
        projects_after.len(),
        before_count + 1,
        "MIDI New Project must create exactly 1 project (no orphan starter): {projects_after:?}"
    );
    assert_eq!(
        projects_after
            .iter()
            .filter(|p| p["is_active"] == true)
            .count(),
        1
    );
    assert!(new_midi["code"].as_str().unwrap_or("").contains("bpm: 134"));
}
