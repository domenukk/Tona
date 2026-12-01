//! `M41.10` integration suite for `vibe-studio-wasm`:
//! 1. Multi-file `use "tracks/..."` WASM exports across WAV (`16`/`24`/`32f`), FLAC, mix-preserving
//!    Stems ZIP, MIDI (`.mid`), Ableton Live Set (`.als`), `.vibe` v3 bundle, and tempo-ramped GIF/Video.
//! 2. Multi-file `jj` snapshot, `diff_jj_commits`, `delete_track` tree pruning, and `restore_jj_snapshot`.

use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand},
    ids::{ClientSeq, Rev},
    server::{DiagnosticSeverity, ServerEnvelope},
};
use tona_studio_wasm::WasmStudioWorker;
use tonalang::{
    ffi_offline_render::decode_wav_bytes_to_sample_buffer,
    workspace::{
        decompress_ableton_als_bytes,
        export_and_bundle::{FLAC_STREAM_MAGIC, read_stems_zip_entries},
    },
};

fn exec_json(
    worker: &mut WasmStudioWorker,
    project_id: &str,
    body: serde_json::Value,
) -> serde_json::Value {
    let raw = worker.execute_bridge_command_json(&body.to_string(), project_id);
    serde_json::from_str(&raw).expect("valid bridge JSON")
}

fn count_gif_frames(gif_bytes: &[u8]) -> usize {
    assert!(gif_bytes.len() >= 14 && &gif_bytes[..6] == b"GIF89a");
    let mut pos = 13_usize;
    let packed = gif_bytes[10];
    if (packed & 0x80) != 0 {
        pos += (1_usize << (usize::from(packed & 0x07) + 1)) * 3;
    }
    let mut frames = 0_usize;
    while pos < gif_bytes.len() {
        let sentinel = gif_bytes[pos];
        pos += 1;
        match sentinel {
            0x3B => break,
            0x21 => {
                let label = gif_bytes[pos];
                pos += 1;
                if label == 0xF9 {
                    pos += 6;
                } else {
                    while pos < gif_bytes.len() {
                        let bl = usize::from(gif_bytes[pos]);
                        pos += 1;
                        if bl == 0 {
                            break;
                        }
                        pos += bl;
                    }
                }
            }
            0x2C => {
                let ip = gif_bytes[pos + 8];
                pos += 9;
                if (ip & 0x80) != 0 {
                    pos += (1_usize << (usize::from(ip & 0x07) + 1)) * 3;
                }
                pos += 1;
                while pos < gif_bytes.len() {
                    let bl = usize::from(gif_bytes[pos]);
                    pos += 1;
                    if bl == 0 {
                        break;
                    }
                    pos += bl;
                }
                frames += 1;
            }
            other => panic!("unexpected GIF89a sentinel 0x{other:02X}"),
        }
    }
    frames
}

fn rms_f32(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    (sum_sq / (samples.len() as f64)).sqrt()
}

#[test]
fn m41_10_wasm_multifile_use_tracks_exports_wav_flac_stems_midi_als_and_tempo_ramp_gif() {
    let mut worker = WasmStudioWorker::new();
    let main_vs = "\
bpm: 120
root: C3
scale: #minor
automix: off

use \"tracks/drums.tona\"
use \"tracks/bass.tona\"

song {
    bpm 1: 120  3: 60
    #groove
}
";
    let drums_vs = "\
drums = Synth(waveform: #sine, attack: 2ms, decay: 200ms, sustain: 0.4, release: 40ms, gain: 0.80)
drums > out

#groove 2bars {
    drums [C2:2beats C2:2beats C2:2beats C2:2beats]
}
";
    let bass_vs = "\
bass = Synth(waveform: #triangle, attack: 8ms, decay: 260ms, sustain: 0.65, release: 60ms, gain: 0.03)
bass > out

#groove 2bars {
    bass [G3:2bars]
}
";

    // Seed bare `main.tona` + multi-file `workspace_files` map into `StudioCore` and `jj_repo`.
    let load_mf_resp = exec_json(
        &mut worker,
        "m41_10_wasm_mf",
        serde_json::json!({
            "cmd": "load_script",
            "code": main_vs,
            "revision": 1
        }),
    );
    assert!(
        load_mf_resp.is_object(),
        "load_script must return JSON object: {load_mf_resp}"
    );
    worker
        .core
        .state_mut()
        .workspace_files
        .insert(String::from("main.tona"), String::from(main_vs));
    worker
        .core
        .state_mut()
        .workspace_files
        .insert(String::from("tracks/drums.tona"), String::from(drums_vs));
    worker
        .core
        .state_mut()
        .workspace_files
        .insert(String::from("tracks/bass.tona"), String::from(bass_vs));

    // 1. Offline 32-bit float WAV render resolves `use "tracks/..."` AND ritardando duration (> 5.0s vs naive 4.0s)!
    let wav_resp = exec_json(
        &mut worker,
        "m41_10_wasm_mf",
        serde_json::json!({
            "cmd": "render_offline_audio",
            "sample_rate": 48_000,
            "bit_depth": 32
        }),
    );
    assert_eq!(wav_resp["status"], "offline_audio_rendered");
    let wav_dur = wav_resp["duration_seconds"]
        .as_f64()
        .expect("duration_seconds");
    assert!(
        wav_dur > 5.1,
        "120->60 BPM 2-bar ritardando WAV must exceed 5.1s (naive constant-BPM was 4.0s), got {wav_dur:.3}s"
    );
    let wav_bytes: Vec<u8> = wav_resp["wav_bytes"]
        .as_array()
        .expect("wav_bytes array")
        .iter()
        .map(|v| v.as_u64().expect("u8") as u8)
        .collect();
    assert_eq!(&wav_bytes[0..4], b"RIFF");
    assert_eq!(
        u16::from_le_bytes([wav_bytes[20], wav_bytes[21]]),
        3,
        "32-bit float WAV must encode IEEE_FLOAT format tag 3"
    );
    let decoded_master = decode_wav_bytes_to_sample_buffer(&wav_bytes).expect("decode 32f wav");
    assert!(
        rms_f32(&decoded_master.data) > 0.02,
        "Multi-file WAV export must include audio from tracks/drums.tona and tracks/bass.tona"
    );

    // 2. Lossless FLAC export resolves multi-file `use "tracks/..."`:
    let flac_resp = exec_json(
        &mut worker,
        "m41_10_wasm_mf",
        serde_json::json!({
            "cmd": "export_flac_audio",
            "sample_rate": 48_000,
            "bit_depth": 24,
            "event": { "dither": "tpdf", "normalize": "lufs_minus_14" }
        }),
    );
    assert_eq!(flac_resp["status"], "flac_audio_exported");
    let flac_bytes: Vec<u8> = flac_resp["flac_bytes"]
        .as_array()
        .expect("flac_bytes")
        .iter()
        .map(|v| v.as_u64().expect("u8") as u8)
        .collect();
    assert!(flac_bytes.starts_with(&FLAC_STREAM_MAGIC));

    // 3. Stems ZIP with `-14 LUFS` normalization exports `master.wav`, `drums.wav`, AND `bass.wav`
    //    while preserving exact relative mix balance between loud `drums` and quiet `bass`!
    let zip_off_resp = exec_json(
        &mut worker,
        "m41_10_wasm_mf",
        serde_json::json!({
            "cmd": "export_stems_zip",
            "sample_rate": 24_000,
            "bit_depth": 24,
            "event": { "normalize": "off" }
        }),
    );
    let zip_norm_resp = exec_json(
        &mut worker,
        "m41_10_wasm_mf",
        serde_json::json!({
            "cmd": "export_stems_zip",
            "sample_rate": 24_000,
            "bit_depth": 24,
            "event": { "normalize": "lufs_minus_14" }
        }),
    );
    let zip_off_bytes: Vec<u8> = zip_off_resp["zip_bytes"]
        .as_array()
        .expect("zip off")
        .iter()
        .map(|v| v.as_u64().expect("u8") as u8)
        .collect();
    let zip_norm_bytes: Vec<u8> = zip_norm_resp["zip_bytes"]
        .as_array()
        .expect("zip norm")
        .iter()
        .map(|v| v.as_u64().expect("u8") as u8)
        .collect();
    let entries_off = read_stems_zip_entries(&zip_off_bytes).expect("parse off zip");
    let entries_norm = read_stems_zip_entries(&zip_norm_bytes).expect("parse norm zip");
    assert!(entries_norm.contains_key("master.wav"));
    assert!(entries_norm.contains_key("drums.wav"));
    assert!(entries_norm.contains_key("bass.wav"));

    let drums_off =
        decode_wav_bytes_to_sample_buffer(&entries_off["drums.wav"]).expect("drums off");
    let bass_off = decode_wav_bytes_to_sample_buffer(&entries_off["bass.wav"]).expect("bass off");
    let drums_norm =
        decode_wav_bytes_to_sample_buffer(&entries_norm["drums.wav"]).expect("drums norm");
    let bass_norm =
        decode_wav_bytes_to_sample_buffer(&entries_norm["bass.wav"]).expect("bass norm");
    let bal_off_db = 20.0 * (rms_f32(&drums_off.data) / rms_f32(&bass_off.data)).log10();
    let bal_norm_db = 20.0 * (rms_f32(&drums_norm.data) / rms_f32(&bass_norm.data)).log10();
    assert!(
        (bal_off_db - bal_norm_db).abs() < 0.12,
        "WASM Stems ZIP normalization must preserve mix balance: off={bal_off_db:.3} dB vs norm={bal_norm_db:.3} dB"
    );

    // 4. MIDI (.mid) & Ableton (.als) exports include all multi-file `use "tracks/..."` tracks:
    let midi_resp = exec_json(
        &mut worker,
        "m41_10_wasm_mf",
        serde_json::json!({ "cmd": "export_midi_smf" }),
    );
    assert_eq!(midi_resp["status"], "midi_smf_exported");
    let midi_track_count = midi_resp["track_count"].as_u64().expect("track_count u64");
    assert!(
        midi_track_count >= 3,
        "MIDI export must include tempo track + drums + bass: {midi_resp}"
    );

    let als_resp = exec_json(
        &mut worker,
        "m41_10_wasm_mf",
        serde_json::json!({ "cmd": "export_ableton_als" }),
    );
    assert_eq!(als_resp["status"], "ableton_als_exported");
    let als_bytes: Vec<u8> = als_resp["als_bytes"]
        .as_array()
        .expect("als_bytes")
        .iter()
        .map(|v| v.as_u64().expect("u8") as u8)
        .collect();
    let als_xml = decompress_ableton_als_bytes(&als_bytes).expect("decompress als");
    assert!(als_xml.to_ascii_lowercase().contains("drums"));
    assert!(als_xml.to_ascii_lowercase().contains("bass"));

    // 5. `StudioCommand::ExportFile` (`gif`) & production `export_video` render full tempo-ramped GIF!
    let gif_resp = exec_json(
        &mut worker,
        "m41_10_wasm_mf",
        serde_json::json!({
            "cmd": "export_video",
            "format": "gif",
            "width": 64,
            "height": 36,
            "fps": 4.0
        }),
    );
    assert_eq!(gif_resp["status"], "video_exported");
    let gif_bytes: Vec<u8> = gif_resp["video_bytes"]
        .as_array()
        .expect("gif bytes")
        .iter()
        .map(|v| v.as_u64().expect("u8") as u8)
        .collect();
    let gif_frames = count_gif_frames(&gif_bytes);
    assert!(
        gif_frames >= 21,
        "Ritardando GIF (>5.2s @ 4fps) must render >= 21 frames (naive 4.0s would render only 16), got {gif_frames}"
    );

    let env_bytes = serde_json::to_vec(&ClientEnvelope::new(
        ClientSeq(7),
        Rev(1),
        StudioCommand::ExportFile {
            format: String::from("wav32f"),
            output_path: String::from("exports/master_32f.wav"),
            sample_rate: 48_000,
        },
    ))
    .expect("serialize ExportFile");
    let out_env: ServerEnvelope =
        serde_json::from_slice(&worker.handle_envelope_bytes(&env_bytes)).expect("ServerEnvelope");
    let ServerEnvelope::CompileDiagnostics { diagnostics, .. } = out_env else {
        panic!("expected CompileDiagnostics from ExportFile, got {out_env:?}");
    };
    assert!(
        diagnostics
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error),
        "handle_export_file on multi-file project must succeed with zero errors: {diagnostics:?}"
    );
}

#[test]
fn m41_10_wasm_jj_multifile_snapshot_diff_and_restore() {
    let mut worker = WasmStudioWorker::new();
    let initial = "\
bpm: 124
drums = Drum(#kick)
bass = Saw(cutoff: 420hz)
lead = PolySynth(waveform: #saw, cutoff: 1400hz)

#main 2bars {
    drums [X _ X _]
    bass [C2 _ Eb2 _]
    lead [C4 Eb4 G4 Bb4]
}

song {
    #main
}
";
    let load_jj_resp = exec_json(
        &mut worker,
        "m41_10_jj",
        serde_json::json!({ "cmd": "load_script", "code": initial, "revision": 1 }),
    );
    assert!(
        load_jj_resp.is_object(),
        "load_script must return JSON object: {load_jj_resp}"
    );
    let snap = exec_json(
        &mut worker,
        "m41_10_jj",
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": { "event_kind": "create_jj_snapshot", "label": "baseline_3trk" }
        }),
    );
    let snap_chg = snap["change_id"].as_str().expect("change_id").to_string();

    // Edit `tracks/bass.tona` and delete `lead`:
    let edit_bass_resp = exec_json(
        &mut worker,
        "m41_10_jj",
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "apply_workspace_file_edit",
                "relative_path": "tracks/bass.tona",
                "content": "bass = Saw(cutoff: 2200hz)\n\n#main 2bars {\n    bass [G2 _ Bb2 _]\n}\n"
            }
        }),
    );
    assert!(
        edit_bass_resp.is_object(),
        "apply_workspace_file_edit must succeed: {edit_bass_resp}"
    );
    let del_lead_resp = exec_json(
        &mut worker,
        "m41_10_jj",
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": { "event_kind": "delete_track", "track_id": "lead" }
        }),
    );
    assert!(
        del_lead_resp.is_object(),
        "delete_track must succeed: {del_lead_resp}"
    );
    assert!(
        !worker
            .core
            .state()
            .workspace_files
            .contains_key("tracks/lead.tona")
    );

    let diff_resp = exec_json(
        &mut worker,
        "m41_10_jj",
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": { "event_kind": "diff_jj_commits", "from_rev": snap_chg, "to_rev": "@" }
        }),
    );
    assert_eq!(diff_resp["status"], "jj_diff_computed");
    let unified_diff = diff_resp["unified_diff"].as_str().expect("unified_diff");
    assert!(unified_diff.contains("--- a/tracks/bass.tona"));
    assert!(unified_diff.contains("--- a/tracks/lead.tona\n+++ /dev/null"));

    // Restore `baseline_3trk` and verify `tracks/lead.tona` and `420hz` bass are restored cleanly!
    let restored = exec_json(
        &mut worker,
        "m41_10_jj",
        serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": { "event_kind": "restore_jj_snapshot", "target_rev": "baseline_3trk" }
        }),
    );
    let restored_code = restored["code"].as_str().expect("restored code");
    assert!(
        restored_code.contains("lead") && restored_code.contains("PolySynth"),
        "restored code must contain restored lead PolySynth track:\n{restored_code}"
    );
    assert!(restored_code.contains("420hz"));
    assert!(
        worker
            .core
            .state()
            .workspace_files
            .contains_key("tracks/lead.tona")
    );
    assert_eq!(
        tonalang::lens::extract_document_lens(restored_code)
            .instruments
            .len(),
        3
    );
}

#[test]
fn m41_10_r2_wasm_4bar_ritardando_gif_and_mp4_video_duration_never_chopped_at_8s() {
    let mut worker = WasmStudioWorker::new();
    let rit_4bar = "\
bpm: 120
kick = Drum(#kick, gain: 0.8)
lead = PolySynth(waveform: #saw, cutoff: 1400hz)
viz = VideoOut(width: 64, height: 36, fps: 5)

#rit 4bars {
    kick [X _ X _  X _ X _  X _ X _  X _ X _]
    lead [C4 Eb4 G4 Bb4  C4 Eb4 G4 Bb4  C4 Eb4 G4 Bb4  C4 Eb4 G4 C5]
}

song {
    bpm 1: 120  5: 60
    #rit
}
";
    let load_resp = exec_json(
        &mut worker,
        "m41_10_rit4",
        serde_json::json!({ "cmd": "load_script", "code": rit_4bar, "revision": 1 }),
    );
    assert!(load_resp.is_object());

    for naive_dur in [serde_json::Value::Null, serde_json::json!(8.0)] {
        let gif_resp = exec_json(
            &mut worker,
            "m41_10_rit4",
            serde_json::json!({
                "cmd": "export_video",
                "format": "gif",
                "width": 64,
                "height": 36,
                "fps": 5.0,
                "duration_seconds": naive_dur
            }),
        );
        assert_eq!(gif_resp["status"], "video_exported");
        let gif_dur = gif_resp["duration_seconds"].as_f64().expect("gif dur");
        assert!(
            gif_dur > 10.8,
            "4-bar 120->60 ritardando GIF must span ~11.09s (not naive 8.0s), got {gif_dur:.3}s"
        );
        let gif_bytes: Vec<u8> = gif_resp["video_bytes"]
            .as_array()
            .expect("gif bytes")
            .iter()
            .map(|v| v.as_u64().expect("u8") as u8)
            .collect();
        let gif_frames = count_gif_frames(&gif_bytes);
        assert!(
            gif_frames >= 54,
            "4-bar 120->60 ritardando GIF @ 5fps must render >= 54 frames (not chopped at 40), got {gif_frames}"
        );

        let mp4_resp = exec_json(
            &mut worker,
            "m41_10_rit4",
            serde_json::json!({
                "cmd": "export_video",
                "format": "mp4",
                "width": 64,
                "height": 36,
                "fps": 5.0,
                "duration_seconds": naive_dur
            }),
        );
        let mp4_dur = mp4_resp["duration_seconds"].as_f64().expect("mp4 dur");
        assert!(
            mp4_dur > 10.8,
            "4-bar 120->60 ritardando MP4 mux spec must resolve ~11.09s (not naive 8.0s), got {mp4_dur:.3}s"
        );
    }
}
