//! `M41.10` integration and adversarial regression suite for `tonalang`:
//! 1. `MasterTempoMap::duration_secs_between` tempo-ramp export duration accuracy across
//!    WAV, FLAC, and Stems ZIP (including scoped windows and `MAX_SERVER_OFFLINE_RENDER_DURATION_SECS` `DoS` guard).
//! 2. Mix-preserving `Stems ZIP` normalization (shared master-derived unity gain scalar preserving
//!    exact relative decibel balance between loud and quiet stems) + 24-bit TPDF dither.
//! 3. Multi-file `jj` tree sync (`sync_working_copy_tree`), LCS `diff_commits` (skipping internal
//!    `.vibe_project_meta.json`), and `JjCheckoutRevision` multi-file restoration.

#![cfg(feature = "server")]

use std::collections::BTreeMap;

use tempfile::TempDir;
use tonalang::{
    compile,
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    ffi_offline_render::{
        MAX_SERVER_OFFLINE_RENDER_DURATION_SECS, OfflineRenderDefaults, OfflineRenderRequest,
        decode_wav_bytes_to_sample_buffer, try_render_offline_audio_window,
    },
    lens::extract_document_lens,
    runtime::subsystems_and_video::MasterTempoMap,
    server_hardening::with_server_plugin_sandbox,
    workspace::{
        TonaJjRepo,
        export_and_bundle::{FLAC_STREAM_MAGIC, read_stems_zip_entries},
    },
};

fn rms_energy(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt()
}

fn count_gif89a_frames(gif_bytes: &[u8]) -> usize {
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

#[test]
fn m41_10_tempo_ramp_ritardando_offline_wav_flac_stems_and_server_dos_guard() {
    // 4 bars (16 beats) slowing smoothly from 120 BPM down to 60 BPM:
    // Naive constant-BPM formula (16 * 60 / 120) = 8.00s (chops final beats!),
    // whereas MasterTempoMap::duration_secs_between(0.0, 16.0) integrates the 120 -> 60 ramp (> 10.5s).
    let ritardando_src = "\
bpm: 120
root: C3
scale: #minor

kick = Drum(#kick, gain: 0.8)
lead = PolySynth(waveform: #saw, cutoff: 1800hz, gain: 0.45)

#rit 4bars {
    kick [X _ X _  X _ X _  X _ X _  X _ X _]
    lead [C4 Eb4 G4 Bb4  C4 Eb4 G4 Bb4  C4 Eb4 G4 Bb4  C4 Eb4 G4 C5]
}

song {
    bpm 1: 120  5: 60
    #rit
}
";
    let compiled = compile(ritardando_src);
    let graph = compiled.graph.expect("ritardando script must compile");
    let tempo_map = MasterTempoMap::from_graph(&graph);
    assert!(
        !tempo_map.is_constant(),
        "song bpm ramp must produce a non-constant MasterTempoMap"
    );
    let expected_full_secs = tempo_map.duration_secs_between(0.0, 16.0);
    assert!(
        expected_full_secs > 10.5,
        "120 -> 60 BPM over 16 beats must exceed 10.5s (naive constant-BPM was 8.0s), got {expected_full_secs:.3}s"
    );

    let lens = extract_document_lens(ritardando_src);
    let empty_samples = BTreeMap::new();
    let defaults = OfflineRenderDefaults {
        sample_rate: 48_000.0,
        bpm: 120.0,
    };

    // 1. Direct `try_render_offline_audio_window` with `duration_seconds: None` AND with UI-computed naive 8.0s:
    for explicit_dur in [None, Some(8.0_f32)] {
        let wav_payload = try_render_offline_audio_window(
            ritardando_src,
            &lens,
            &empty_samples,
            defaults,
            OfflineRenderRequest {
                duration_seconds: explicit_dur,
                sample_rate: Some(48_000),
                bit_depth: Some(24),
                ..OfflineRenderRequest::default()
            },
        )
        .expect("ritardando WAV render must succeed");
        assert!(
            (wav_payload.duration_seconds - expected_full_secs).abs() < 0.05,
            "WAV duration_seconds ({:.3}s) must match MasterTempoMap ({expected_full_secs:.3}s) for explicit_dur={explicit_dur:?}",
            wav_payload.duration_seconds
        );
        let expected_frames = (expected_full_secs * 48_000.0).round() as usize;
        assert!(
            wav_payload.left.len().abs_diff(expected_frames) <= 64,
            "WAV frame count {} must match expected {} frames",
            wav_payload.left.len(),
            expected_frames
        );
        // Verify tail audio beyond the naive 8.0s mark (`[8.5s .. expected_full_secs - 0.2s]`) is audible!
        let tail_start = (8.5 * 48_000.0) as usize;
        let tail_end = ((expected_full_secs - 0.15) * 48_000.0) as usize;
        let tail_rms = rms_energy(&wav_payload.left[tail_start..tail_end]);
        assert!(
            tail_rms > 1.0e-3,
            "Ritardando tail beyond 8.5s must contain audible notes (not chopped early), tail_rms={tail_rms}"
        );
    }

    // 2. Scoped beat range `[8.0, 16.0]` (the slower second half of the ritardando):
    let expected_half2_secs = tempo_map.duration_secs_between(8.0, 16.0);
    assert!(
        expected_half2_secs > 6.0,
        "Second half [8..16] of 120->60 ritardando must exceed 6.0s (naive was 4.0s), got {expected_half2_secs:.3}s"
    );
    let scoped_payload = try_render_offline_audio_window(
        ritardando_src,
        &lens,
        &empty_samples,
        defaults,
        OfflineRenderRequest {
            start_beat: Some(8.0),
            end_beat: Some(16.0),
            sample_rate: Some(24_000),
            ..OfflineRenderRequest::default()
        },
    )
    .expect("scoped ritardando render");
    assert!(
        (scoped_payload.duration_seconds - expected_half2_secs).abs() < 0.05,
        "Scoped [8..16] duration {:.3}s must match MasterTempoMap {expected_half2_secs:.3}s",
        scoped_payload.duration_seconds
    );

    // 3. FFI `export_flac_audio` and `export_stems_zip` honor MasterTempoMap duration:
    let tmp = TempDir::new().expect("tempdir");
    let studio = TonaNativeStudioInstance::new(48_000.0, tmp.path().to_path_buf()).expect("studio");
    let loaded = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(ritardando_src),
        quantized: false,
    });
    assert!(
        !matches!(loaded, StudioBridgeResponse::Error { .. }),
        "LoadScript failed: {loaded:?}"
    );

    let flac_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: serde_json::from_value(serde_json::json!({
            "event_kind": "export_flac_audio",
            "sample_rate": 48_000,
            "bit_depth": 24
        }))
        .expect("parse export_flac_audio"),
    });
    let StudioBridgeResponse::FlacAudioExported {
        flac_bytes,
        duration_seconds: flac_dur,
        ..
    } = flac_resp
    else {
        panic!("expected FlacAudioExported, got {flac_resp:?}");
    };
    assert!(flac_bytes.starts_with(&FLAC_STREAM_MAGIC));
    assert!((flac_dur - expected_full_secs).abs() < 0.05);

    let zip_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: serde_json::from_value(serde_json::json!({
            "event_kind": "export_stems_zip",
            "sample_rate": 24_000,
            "bit_depth": 16
        }))
        .expect("parse export_stems_zip"),
    });
    let StudioBridgeResponse::StemsZipExported {
        duration_seconds: zip_dur,
        ..
    } = zip_resp
    else {
        panic!("expected StemsZipExported, got {zip_resp:?}");
    };
    assert!((zip_dur - expected_full_secs).abs() < 0.05);

    // 4. M41.6 DoS guard preservation: 40 bars (160 beats) starting at 120 BPM would be only 80s
    //    under naive constant-BPM math (< 120s limit), but slowing `120 -> 24 BPM` stretches real
    //    duration well past 120s — server sandbox MUST reject it without allocating PCM!
    let deceptive_slowdown = "\
bpm: 120
kick = Drum(#kick)
#long 40bars {
    kick [x _ _ _]
}
song {
    bpm 1: 120  5: 24
    #long
}
";
    let deceptive_lens = extract_document_lens(deceptive_slowdown);
    with_server_plugin_sandbox(|| {
        let res = try_render_offline_audio_window(
            deceptive_slowdown,
            &deceptive_lens,
            &empty_samples,
            defaults,
            OfflineRenderRequest::default(),
        );
        let err = res.expect_err("ritardando exceeding 120s must be blocked by server DoS guard");
        assert!(
            err.contains("exceeds maximum allowed server limit"),
            "unexpected server guard error: {err} (cap={MAX_SERVER_OFFLINE_RENDER_DURATION_SECS}s)"
        );
    });
}

#[test]
fn m41_10_stems_zip_normalization_preserves_mix_balance_and_applies_24bit_tpdf_dither() {
    let mix_src = "\
bpm: 120
automix: off

kick = Synth(waveform: #sine, attack: 2ms, decay: 250ms, sustain: 0.4, release: 50ms, gain: 0.80)
whisper_pad = Synth(waveform: #triangle, attack: 10ms, decay: 300ms, sustain: 0.7, release: 80ms, gain: 0.025)

kick > out
whisper_pad > out

#loop 2bars {
    kick [C2:2beats C2:2beats C2:2beats C2:2beats]
    whisper_pad [G4:2bars]
}

song {
    #loop
}
";
    let tmp = TempDir::new().expect("tempdir");
    let studio = TonaNativeStudioInstance::new(48_000.0, tmp.path().to_path_buf()).expect("studio");
    let load_resp = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(mix_src),
        quantized: false,
    });
    assert!(
        !matches!(load_resp, StudioBridgeResponse::Error { .. }),
        "LoadScript failed: {load_resp:?}"
    );

    let export_zip = |normalize: &str, dither: &str, bit_depth: u16| -> BTreeMap<String, Vec<u8>> {
        let resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: serde_json::from_value(serde_json::json!({
                "event_kind": "export_stems_zip",
                "format": "wav",
                "sample_rate": 48_000,
                "bit_depth": bit_depth,
                "normalize": normalize,
                "dither": dither
            }))
            .expect("parse export_stems_zip"),
        });
        let StudioBridgeResponse::StemsZipExported { zip_bytes, .. } = resp else {
            panic!("expected StemsZipExported, got {resp:?}");
        };
        read_stems_zip_entries(&zip_bytes).expect("read stems zip")
    };

    let raw_entries = export_zip("off", "off", 24);
    let norm_entries = export_zip("lufs_minus_14", "off", 24);
    let dither24_entries = export_zip("off", "tpdf", 24);

    let kick_off = decode_wav_bytes_to_sample_buffer(&raw_entries["kick.wav"]).expect("kick off");
    let pad_off =
        decode_wav_bytes_to_sample_buffer(&raw_entries["whisper_pad.wav"]).expect("pad off");
    let kick_norm =
        decode_wav_bytes_to_sample_buffer(&norm_entries["kick.wav"]).expect("kick norm");
    let pad_norm =
        decode_wav_bytes_to_sample_buffer(&norm_entries["whisper_pad.wav"]).expect("pad norm");

    let ratio_off_db = 20.0 * (rms_energy(&kick_off.data) / rms_energy(&pad_off.data)).log10();
    let ratio_norm_db = 20.0 * (rms_energy(&kick_norm.data) / rms_energy(&pad_norm.data)).log10();
    assert!(
        ratio_off_db > 18.0,
        "kick must be >18 dB louder than whisper_pad in raw mix, got {ratio_off_db:.2} dB"
    );
    assert!(
        (ratio_off_db - ratio_norm_db).abs() < 0.10,
        "Normalized Stems ZIP must preserve exact relative stem balance (off={ratio_off_db:.3} dB vs norm={ratio_norm_db:.3} dB)"
    );

    // Verify 24-bit TPDF dither actually dithers 24-bit output (`!= off`) within tiny 24-bit LSB noise floor!
    assert_ne!(
        raw_entries["whisper_pad.wav"], dither24_entries["whisper_pad.wav"],
        "24-bit TPDF dither must apply real 24-bit dither noise instead of no-oping"
    );
    let pad_dither24 =
        decode_wav_bytes_to_sample_buffer(&dither24_entries["whisper_pad.wav"]).expect("dither24");
    let max_dither_delta = pad_off
        .data
        .iter()
        .zip(&pad_dither24.data)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_dither_delta > 0.0 && max_dither_delta < 1.0e-5,
        "24-bit TPDF dither delta must stay bounded near 24-bit LSB, got {max_dither_delta}"
    );
}

#[test]
fn m41_10_jj_multifile_tree_sync_lcs_diff_and_checkout_restore() {
    let mut init_files = BTreeMap::new();
    init_files.insert(
        String::from("main.tona"),
        String::from(
            r#"bpm: 120

use "tracks/drums.tona"
use "tracks/bass.tona"

song {
    #groove
}
"#,
        ),
    );
    init_files.insert(
        String::from("tracks/drums.tona"),
        String::from(
            r#"drums = Drum(#kick)

#groove 1bar {
    drums [X _ X _]
}
"#,
        ),
    );
    init_files.insert(
        String::from("tracks/bass.tona"),
        String::from(
            r#"bass = Saw(cutoff: 400hz)

#groove 1bar {
    bass [C2 _ G2 _]
}
"#,
        ),
    );
    init_files.insert(
        String::from(".vibe_project_meta.json"),
        String::from("{\"bpm\":120}"),
    );

    let mut repo = TonaJjRepo::new(
        String::from("peer_1"),
        String::from("Producer"),
        init_files,
        BTreeMap::new(),
        1_000,
    );
    let (_v1_chg, _v1_cid) = repo.create_named_snapshot("v1", "Baseline multi-file", 2_000);

    // Mutate main.tona + tracks/bass.tona, delete tracks/drums.tona, and add tracks/lead.tona:
    let mut v2_files = BTreeMap::new();
    v2_files.insert(
        String::from("main.tona"),
        String::from(
            r#"bpm: 136

use "tracks/bass.tona"
use "tracks/lead.tona"

song {
    #groove
}
"#,
        ),
    );
    v2_files.insert(
        String::from("tracks/bass.tona"),
        String::from(
            r#"bass = Saw(cutoff: 1600hz)

#groove 1bar {
    bass [F2 _ C3 _]
}
"#,
        ),
    );
    v2_files.insert(
        String::from("tracks/lead.tona"),
        String::from(
            r#"lead = PolySynth(waveform: #saw)

#groove 1bar {
    lead [C4 Eb4 G4 Bb4]
}
"#,
        ),
    );
    repo.sync_working_copy_tree(v2_files, None, "Edit v2 multi-file", 3_000);
    assert!(
        !repo
            .working_copy_commit()
            .expect("wc")
            .tree
            .files
            .contains_key("tracks/drums.tona"),
        "sync_working_copy_tree must remove deleted tracks/drums.tona from wc tree"
    );

    let diff = repo
        .diff_commits("v1", repo.wc_commit_id.as_str())
        .expect("multi-file diff");
    assert!(diff.contains("--- a/main.tona\n+++ b/main.tona"));
    assert!(diff.contains(
        r#"-bpm: 120
+bpm: 136"#
    ));
    assert!(diff.contains("--- a/tracks/bass.tona\n+++ b/tracks/bass.tona"));
    assert!(diff.contains("--- a/tracks/drums.tona\n+++ /dev/null"));
    assert!(diff.contains("--- /dev/null\n+++ b/tracks/lead.tona"));
    assert!(
        !diff.contains(".vibe_project_meta.json"),
        "internal project metadata must never pollute user unified diffs:\n{diff}"
    );

    repo.checkout_revision("v1", 4_000)
        .expect("checkout v1 snapshot");
    assert!(repo.working_copy.track_sources.contains_key("drums"));
    assert!(repo.working_copy.track_sources.contains_key("bass"));
    assert!(!repo.working_copy.track_sources.contains_key("lead"));
}

#[test]
fn m41_10_r2_ritardando_gif_and_mp4_video_duration_multifile_and_native_diff_jj_commits() {
    let tmp = TempDir::new().expect("tempdir");
    let studio = TonaNativeStudioInstance::new(48_000.0, tmp.path().to_path_buf()).expect("studio");

    let main_vs = "\
bpm: 120
root: C3
scale: #minor

use \"tracks/drums.tona\"
use \"tracks/bass.tona\"
viz = VideoOut(width: 96, height: 64, fps: 5)

#rit 4bars {
}

song {
    bpm 1: 120  5: 60
    #rit
}
";
    let drums_vs = "\
drums = Drum(#kick, gain: 0.8)

#rit 4bars {
    drums [X _ X _  X _ X _  X _ X _  X _ X _]
}
";
    let bass_vs = "\
bass = PolySynth(waveform: #saw, cutoff: 520hz, gain: 0.45)

#rit 4bars {
    bass [C2 Eb2 G2 Bb2]
}
";
    let load_resp = studio.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(main_vs),
        quantized: false,
    });
    assert!(
        !matches!(load_resp, StudioBridgeResponse::Error { .. }),
        "LoadScript failed: {load_resp:?}"
    );
    for (file_path, track_id, src) in [
        ("tracks/drums.tona", "drums", drums_vs),
        ("tracks/bass.tona", "bass", bass_vs),
    ] {
        let spawn_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
            event: serde_json::from_value(serde_json::json!({
                "event_kind": "spawn_track_file",
                "file_path": file_path,
                "track_id": track_id,
                "track_name": track_id,
                "color_hex": "#38BDF8",
                "initial_source": src
            }))
            .expect("parse spawn_track_file"),
        });
        assert!(
            !matches!(spawn_resp, StudioBridgeResponse::Error { .. }),
            "spawn_track_file failed: {spawn_resp:?}"
        );
    }

    // 1. Both GIF and MP4 on `song { bpm 1: 120  5: 60 }` render the full ~11.09s (>= 54 frames @ 5 fps),
    //    both when `duration_seconds` is `None` AND when caller supplies naive 8.0s!
    for fmt in ["gif", "mp4"] {
        for dur_opt in [None, Some(8.0)] {
            let vid_resp = studio.execute_command(StudioBridgeRequest::ExportVideo {
                format: Some(String::from(fmt)),
                width: Some(96),
                height: Some(64),
                fps: Some(5.0),
                preset: None,
                duration_seconds: dur_opt,
                start_beat: None,
                end_beat: None,
                section_name: None,
            });
            let StudioBridgeResponse::VideoExported {
                video_bytes,
                format: actual_fmt,
                frame_count,
                duration_seconds,
                ..
            } = vid_resp
            else {
                panic!("expected VideoExported for {fmt} dur={dur_opt:?}, got {vid_resp:?}");
            };
            assert_eq!(actual_fmt, fmt);
            assert!(
                duration_seconds > 10.8,
                "{fmt} (dur={dur_opt:?}) must integrate MasterTempoMap (~11.09s, not naive 8.0s), got {duration_seconds:.3}s"
            );
            assert!(
                frame_count >= 54,
                "{fmt} (dur={dur_opt:?}) @ 5fps must render >= 54 frames (not chopped at 40), got {frame_count}"
            );
            if fmt == "gif" {
                let decoded_frames = count_gif89a_frames(&video_bytes);
                assert!(
                    decoded_frames >= 54,
                    "GIF89a byte stream must contain >= 54 frames, got {decoded_frames}"
                );
            } else {
                assert!(
                    video_bytes.len() > 64 && &video_bytes[4..8] == b"ftyp",
                    "MP4 byte stream must start with ISO BMFF ftyp box"
                );
            }
        }
    }

    // 2. Native FFI `diff_jj_commits` (both StudioDomainEvent and top-level `cmd` normalization):
    let snap_resp = studio.execute_command(StudioBridgeRequest::DispatchStudioEvent {
        event: serde_json::from_value(serde_json::json!({
            "event_kind": "jj_create_named_snapshot",
            "bookmark_name": "r2_v1",
            "description": "Baseline multi-file ritardando"
        }))
        .expect("parse jj_create_named_snapshot"),
    });
    assert!(!matches!(snap_resp, StudioBridgeResponse::Error { .. }));

    let mut mutated_ws = BTreeMap::new();
    mutated_ws.insert(String::from("main.tona"), String::from(main_vs));
    mutated_ws.insert(String::from("tracks/drums.tona"), String::from(drums_vs));
    mutated_ws.insert(
        String::from("tracks/bass.tona"),
        String::from(
            r#"bass = PolySynth(waveform: #saw, cutoff: 2100hz, gain: 0.55)

#rit 4bars {
    bass [F2:4 Ab2:4 C3:4 Eb3:4]
}
"#,
        ),
    );

    let top_cmd_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "diff_jj_commits",
        "from_rev": "r2_v1",
        "to_rev": "@",
        "workspace_files": mutated_ws
    }))
    .expect("parse top-level diff_jj_commits");
    let diff_resp = studio.execute_command(top_cmd_req);
    let StudioBridgeResponse::JjDiffComputed {
        unified_diff,
        changed_files,
        ..
    } = diff_resp
    else {
        panic!("expected JjDiffComputed, got {diff_resp:?}");
    };
    assert!(unified_diff.contains("--- a/tracks/bass.tona\n+++ b/tracks/bass.tona"));
    assert!(unified_diff.contains("-bass = PolySynth(waveform: #saw, cutoff: 520hz, gain: 0.45)"));
    assert!(unified_diff.contains("+bass = PolySynth(waveform: #saw, cutoff: 2100hz, gain: 0.55)"));
    assert!(changed_files.iter().any(|f| f == "tracks/bass.tona"));
}
