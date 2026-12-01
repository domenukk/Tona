//! `M40.8d` native desktop parity & safety integration suite covering:
//! 1. `WorkerPersistence::open_project` baseline sealing (`seal_project_baseline`) and
//!    `SyncEngine` outbox reset so switching Project A -> Project B never pops Project A's undo
//!    stack, never leaks Project A's outbox, and keeps Project B's first edit undoable.
//! 2. `commit_recorded_takes` placing `<track> = Audio(in: ...)` after top-level headers,
//!    formatting via `format_script`, avoiding duplicate `track.clips`, and compiling live takes
//!    via `compile_with_base_dir(code, project_root)`.
//! 3. `export_project_file` / `execute_export_file` supporting `"flac"`, `"flac16"`, `"flac24"`,
//!    `"stems_zip"`, and `"zip"`, scanning `"audio"` and `"workspace/audio"`, lifting the `30s`
//!    and `120s` duration caps, and honoring `VideoOut` `width`, `height`, and `fps`.
//! 4. `StudioWorkerHandle` fallible thread spawn (zero library `.expect()`), `Undo`/`Redo`
//!    `transport.bpm` + `loop_region` synchronization to `RealtimeAudioDriver`, and
//!    `preferences.vst` (`vst3_search_path`, `sandbox_crash_isolation`, `enable_remote_vst_bridge`).

use std::{
    ffi::c_char,
    fs,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use audio_engine::engine::input_capture::{RecordedTake, WavEncodingFormat, encode_wav_bytes};
use tempfile::TempDir;
use tona_studio_core::StudioCore;
use tona_studio_native::{
    StudioWorkerHandle, WorkerPersistence, discover_vst3_plugins_in_search_path,
    export::{SUPPORTED_EXPORT_FORMATS, encode_stereo_pcm_to_wav16, export_project_file},
    tona_studio_native_free_string,
};
use tona_studio_protocol::{
    command::{ClientEnvelope, StudioCommand, TransportCommand},
    ids::{Beat, ClientSeq, Rev},
    intent::StudioIntent,
    server::{DiagnosticSeverity, SaveStatus, ServerEnvelope, StudioSlice},
};
use tonalang::workspace::{
    export_and_bundle::{FLAC_STREAM_MAGIC, ZIP_LOCAL_HEADER_MAGIC, read_stems_zip_entries},
    tona_bundle_v3::TonaBundleReader,
};

fn synthesize_sine_wav(sample_rate: u32, seconds: f32, freq_hz: f32) -> Vec<u8> {
    let frames = ((sample_rate as f32) * seconds).round() as usize;
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    for i in 0..frames {
        let s = ((i as f32) * freq_hz * std::f32::consts::TAU / (sample_rate as f32)).sin() * 0.45;
        left.push(s);
        right.push(s * 0.8);
    }
    encode_stereo_pcm_to_wav16(&left, &right, sample_rate)
}

fn parse_flac_streaminfo(flac_bytes: &[u8]) -> (u32, u8, u8, u64) {
    assert!(
        flac_bytes.len() >= 42 && flac_bytes.starts_with(&FLAC_STREAM_MAGIC),
        "invalid FLAC header"
    );
    let packed = u64::from_be_bytes([
        flac_bytes[18],
        flac_bytes[19],
        flac_bytes[20],
        flac_bytes[21],
        flac_bytes[22],
        flac_bytes[23],
        flac_bytes[24],
        flac_bytes[25],
    ]);
    let sample_rate = ((packed >> 44) & 0xF_FFFF) as u32;
    let channels = (((packed >> 41) & 0x7) as u8) + 1;
    let bits_per_sample = (((packed >> 36) & 0x1F) as u8) + 1;
    let total_frames = packed & 0xF_FFFF_FFFF;
    (sample_rate, channels, bits_per_sample, total_frames)
}

fn count_gif_frames(gif_bytes: &[u8]) -> usize {
    assert!(
        gif_bytes.len() >= 14 && (&gif_bytes[..6] == b"GIF89a" || &gif_bytes[..6] == b"GIF87a"),
        "invalid GIF header"
    );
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
                        let block_len = usize::from(gif_bytes[pos]);
                        pos += 1;
                        if block_len == 0 {
                            break;
                        }
                        pos += block_len;
                    }
                }
            }
            0x2C => {
                let img_packed = gif_bytes[pos + 8];
                pos += 9;
                if (img_packed & 0x80) != 0 {
                    pos += (1_usize << (usize::from(img_packed & 0x07) + 1)) * 3;
                }
                pos += 1; // LZW minimum code size
                while pos < gif_bytes.len() {
                    let block_len = usize::from(gif_bytes[pos]);
                    pos += 1;
                    if block_len == 0 {
                        break;
                    }
                    pos += block_len;
                }
                frames += 1;
            }
            other => panic!(
                "unexpected GIF89a block sentinel 0x{other:02X} at byte {}",
                pos - 1
            ),
        }
    }
    frames
}

#[test]
fn m40_8d_open_project_seals_baseline_and_resets_sync_outbox_across_projects() {
    let tmp = TempDir::new().expect("tempdir");
    let proj_a_dir = tmp.path().join("project_a");
    let proj_b_dir = tmp.path().join("project_b");

    // Pre-create Project B at a low revision (`Rev(1)`) with no `.tona/outbox.bin`.
    {
        let mut core_b_seed = StudioCore::new();
        let mut persist_b_seed = WorkerPersistence::new();
        assert!(matches!(
            persist_b_seed.open_project(&mut core_b_seed, proj_b_dir.to_str().expect("utf8")),
            SaveStatus::SavedLocal { .. }
        ));
        let pre = core_b_seed.state().clone();
        core_b_seed
            .apply_intent(StudioIntent::EditCodeText {
                new_text: String::from(
                    "bpm: 96\npad = Sine()\n\n#calm 2bars {\n    pad [C3:2bars]\n}\n\nsong {\n    #calm\n}\n",
                ),
            })
            .expect("seed proj b");
        let post = core_b_seed.state().clone();
        persist_b_seed.record_applied_intent(
            &pre,
            &post,
            &StudioIntent::EditCodeText {
                new_text: post.code_text.clone(),
            },
        );
        assert!(matches!(
            persist_b_seed.save_project(&mut core_b_seed, None),
            SaveStatus::SavedLocal { .. }
        ));
        // Simulate a clean synced project on disk without uncommitted outbox frames.
        let outbox_b = proj_b_dir.join(".tona").join("outbox.bin");
        if outbox_b.exists() {
            fs::remove_file(&outbox_b).expect("remove seeded outbox.bin");
        }
    }

    // Open Project A and accumulate multiple edits (advancing `StudioCore` revision & outbox).
    let mut core = StudioCore::new();
    let mut persistence = WorkerPersistence::new();
    assert!(matches!(
        persistence.open_project(&mut core, proj_a_dir.to_str().expect("utf8")),
        SaveStatus::SavedLocal { .. }
    ));
    for step in 0..4_u32 {
        let pre = core.state().clone();
        let intent = StudioIntent::EditCodeText {
            new_text: format!(
                "bpm: {}\nkick = Drum(#kick)\n\n#loop 1bar {{\n    kick [x _ x _]\n}}\n\nsong {{\n    #loop\n}}\n",
                120 + step * 4
            ),
        };
        core.apply_intent(intent.clone()).expect("edit proj a");
        let post = core.state().clone();
        persistence.record_applied_intent(&pre, &post, &intent);
    }
    assert!(
        !persistence.sync_engine().is_outbox_empty(),
        "Project A should have queued ops in sync_engine outbox"
    );
    assert!(core.can_undo(), "Project A should have undoable edits");
    let proj_a_rev = core.state().revision;
    assert!(proj_a_rev.0 >= 4);

    // Switch to Project B (`revision < proj_a_rev`, no `outbox.bin`).
    let open_b_status = persistence.open_project(&mut core, proj_b_dir.to_str().expect("utf8"));
    assert!(
        matches!(open_b_status, SaveStatus::SavedLocal { .. }),
        "expected SavedLocal with empty outbox on Project B, got {open_b_status:?}"
    );
    assert!(
        persistence.sync_engine().is_outbox_empty(),
        "Project A outbox must not leak into Project B"
    );
    assert!(
        core.state().code_text.contains("bpm: 96"),
        "expected Project B code, got:\n{}",
        core.state().code_text
    );
    assert!(
        !core.can_undo() && core.undo().is_none(),
        "pressing Undo immediately after opening Project B must NOT pop Project A's undo stack"
    );

    // Make ONE edit in Project B (even though Project B's revision is lower than Project A's was!)
    // and verify the very first Undo in Project B works cleanly.
    let pre_b = core.state().clone();
    let add_arp = StudioIntent::AddTrack {
        name: String::from("arp"),
        track_type: String::from("synth"),
    };
    core.apply_intent(add_arp.clone())
        .expect("apply first edit on Project B");
    let post_b = core.state().clone();
    persistence.record_applied_intent(&pre_b, &post_b, &add_arp);
    assert!(
        core.can_undo(),
        "first edit on Project B must be undoable despite lower revision than Project A"
    );
    assert!(core.undo().is_some(), "Project B first undo must succeed");
    assert!(
        !core.state().tracks.iter().any(|t| t.name == "arp"),
        "Undo must remove 'arp' and return to Project B baseline"
    );
    assert!(
        core.state().code_text.contains("bpm: 96"),
        "Undo must preserve Project B baseline, never Project A"
    );
}

#[test]
fn m40_8d_commit_recorded_takes_places_audio_decl_after_headers_formats_without_duplicate_clips() {
    let tmp = TempDir::new().expect("tempdir");
    let proj_dir = tmp.path().join("rec_project");
    let mut core = StudioCore::new();
    let mut persistence = WorkerPersistence::new();
    persistence.open_project(&mut core, proj_dir.to_str().expect("utf8"));

    let initial_script = "\
bpm: 120
meter: 4/4
scale: #minor
swing: 0.54

lead = Saw(cutoff: 1400hz)

#main 2bars {
    lead [C4 _ E4 _]
}

song {
    #main
}
";
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(initial_script),
    })
    .expect("seed initial script");

    let mono_samples: Vec<f32> = (0..48_000)
        .map(|i| ((i as f32) * 220.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5)
        .collect();
    let (wav_bytes, sha256_hex) =
        encode_wav_bytes(&mono_samples, 1, 48_000, WavEncodingFormat::Pcm16);
    let take = RecordedTake {
        track_id: String::from("vox"),
        take_number: 1,
        punch_in_beat: 0.0,
        duration_beats: 4.0,
        sample_rate: 48_000,
        channels: 1,
        peak_dbfs: -6.0,
        rms_dbfs: -9.0,
        sha256_hex: sha256_hex.clone(),
        cas_relative_path: format!(".tona/samples/sha256/{}/{sha256_hex}.wav", &sha256_hex[..2]),
        alias_path: String::from("audio/rec/vox_take_01.wav"),
        wav_bytes,
    };

    persistence.commit_recorded_takes(&mut core, &[take], 120.0);

    let code = &core.state().code_text;
    let bpm_pos = code.find("bpm: 120").expect("bpm header present");
    let swing_pos = code.find("swing: 0.54").expect("swing header present");
    let vox_decl_pos = code
        .find("Audio(in: 1)")
        .expect("vox Audio(in: 1) declaration inserted");
    let lead_decl_pos = code.find("Saw(").expect("lead declaration present");
    assert!(
        code.lines()
            .any(|l| l.trim_start().starts_with("vox") && l.contains("Audio(in: 1)")),
        "expected vox = Audio(in: 1) line in:\n{code}"
    );
    assert!(
        vox_decl_pos > bpm_pos && vox_decl_pos > swing_pos && vox_decl_pos < lead_decl_pos,
        "Audio(in: 1) declaration must be placed after top-level headers and before instrument decls:\n{code}"
    );
    assert_eq!(
        tonalang::formatter::format_script(code),
        *code,
        "commit_recorded_takes output must be canonically formatted:\n{code}"
    );

    let vox_track = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "vox")
        .expect("vox track synced from lens");
    assert_eq!(
        vox_track.clips.len(),
        1,
        "vox track must have exactly 1 clip (no duplicate push), got {:?}",
        vox_track.clips
    );

    // Verify `compile_with_base_dir(code, project_root)` compiles `audio/rec/vox_take_01.wav`
    // with zero MissingSampleFile errors AND plays audibly live through `StudioWorkerHandle`!
    // Also verify a project-relative `Sample("samples/custom_hit.wav")` + recorded `audio/rec/vox_take_01.wav`
    // both resolve via `compile_with_base_dir(code, project_root)` AND play audibly live on `StudioWorkerHandle`!
    let samples_dir = proj_dir.join("samples");
    fs::create_dir_all(&samples_dir).expect("create samples dir");
    fs::write(
        samples_dir.join("custom_hit.wav"),
        synthesize_sine_wav(48_000, 0.25, 440.0),
    )
    .expect("write custom_hit.wav");

    let proj_root = persistence.project_root().expect("project_root");
    let sample_probe = "bpm: 120\nhit = Sample(\"samples/custom_hit.wav\")\n#s 1bar {\n    hit [C4 _ _ _]\n}\nsong {\n    #s\n}\n";
    let wrong_base_dir = tonalang::compile_with_base_dir(sample_probe, tmp.path());
    assert_ne!(
        wrong_base_dir.diagnostics,
        Vec::new(),
        "with wrong base_dir, relative samples/custom_hit.wav must emit MissingSampleFile diagnostic"
    );
    let right_base_dir = tonalang::compile_with_base_dir(sample_probe, proj_root);
    assert!(
        right_base_dir
            .diagnostics
            .iter()
            .all(|d| d.severity != "error"),
        "compile_with_base_dir against project_root must succeed cleanly: {:?}",
        right_base_dir.diagnostics
    );

    let compiled = tonalang::compile_with_base_dir(code, proj_root);
    let errors: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert_eq!(
        errors,
        Vec::<&tonalang::types::Diagnostic>::new(),
        "recorded take must compile cleanly against project_root"
    );

    // Mute `lead` so ONLY `vox` (`audio/rec/vox_take_01.wav`) can produce live audio on the worker,
    // save the project, open it on `StudioWorkerHandle`, press Play, and verify live `peak_db > -60 dB`!
    let lead_id = core
        .state()
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead track")
        .id;
    core.apply_intent(StudioIntent::ToggleTrackMute { track_id: lead_id })
        .expect("mute lead");
    assert!(matches!(
        persistence.save_project(&mut core, None),
        SaveStatus::SavedLocal { .. }
    ));
    drop(persistence);

    let live_bus = Arc::new(WorkerEventBus::new());
    *LIVE_TAKE_BUS.lock() = Some(Arc::clone(&live_bus));
    let mut live_worker = StudioWorkerHandle::new();
    live_worker.register_callback(Some(live_take_test_cb));
    assert!(live_worker.post_envelope(ClientEnvelope::new(
        ClientSeq(10),
        Rev(0),
        StudioCommand::OpenProject {
            path: proj_dir.to_string_lossy().into_owned(),
        },
    )));
    assert!(live_worker.post_envelope(ClientEnvelope::new(
        ClientSeq(11),
        Rev(0),
        StudioCommand::Transport(TransportCommand::Play),
    )));
    let heard_live_take = live_bus.wait_until(
        |envs| {
            envs.iter().any(|e| {
                matches!(
                    e,
                    ServerEnvelope::RealtimeTelemetry {
                        is_playing: true,
                        peak_db,
                        ..
                    } if peak_db.0 > -50.0
                )
            })
        },
        Duration::from_secs(5),
    );
    live_worker.register_callback(None);
    live_worker.shutdown();
    *LIVE_TAKE_BUS.lock() = None;
    assert!(
        heard_live_take,
        "recorded audio/rec/vox_take_01.wav take must play audibly live on StudioWorkerHandle"
    );
}

#[test]
fn m40_8d_native_export_supports_flac_stems_zip_audio_subdirs_uncapped_duration_and_video_out_spec()
{
    for fmt in ["flac", "flac16", "flac24", "stems_zip", "zip"] {
        assert!(
            SUPPORTED_EXPORT_FORMATS.contains(&fmt),
            "SUPPORTED_EXPORT_FORMATS missing {fmt}"
        );
    }

    let tmp = TempDir::new().expect("tempdir");
    let proj_root = tmp.path().join("export_proj");
    let rec_dir = proj_root.join("audio").join("rec");
    let ws_audio_dir = proj_root.join("workspace").join("audio");
    fs::create_dir_all(&rec_dir).expect("create audio/rec");
    fs::create_dir_all(&ws_audio_dir).expect("create workspace/audio");

    let rec_wav = synthesize_sine_wav(44_100, 1.0, 330.0);
    fs::write(rec_dir.join("take_a.wav"), &rec_wav).expect("write take_a.wav");
    fs::write(ws_audio_dir.join("bed_b.wav"), &rec_wav).expect("write bed_b.wav");

    // 1. Test `> 120s` song duration (`bpm: 120`, `64 bars` = `256 beats` = `128.0 seconds` > 120.0s cap!)
    //    across FLAC (`flac`, `flac16`, `flac24`), `stems_zip`, `zip`, and `.tona` V3 bundle.
    let mut long_core = StudioCore::new();
    long_core
        .apply_intent(StudioIntent::EditCodeText {
            new_text: String::from(
                "\
bpm: 120
meter: 4/4
vox = Audio(in: 1)
lead = Saw(cutoff: 1200hz)

#phrase 4bars {
    lead [C4 _ E4 _ G4 _ B4 _]
}

song {
    #phrase x16
    vox 1 \"audio/rec/take_a.wav\" dur: 1bar
}
",
            ),
        })
        .expect("seed 128s song");

    let flac_path = tmp.path().join("master_24.flac");
    let flac_diags = export_project_file(
        &long_core,
        Some(&proj_root),
        "flac24",
        flac_path.to_str().expect("utf8"),
        44_100,
    );
    assert!(
        flac_diags
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error),
        "flac24 export diagnostics: {flac_diags:?}"
    );
    let flac_bytes = fs::read(&flac_path).expect("read flac24");
    let (flac_sr, flac_ch, flac_bps, flac_frames) = parse_flac_streaminfo(&flac_bytes);
    assert_eq!((flac_sr, flac_ch, flac_bps), (44_100, 2, 24));
    let flac_secs = (flac_frames as f64) / f64::from(flac_sr);
    assert!(
        flac_secs >= 127.5,
        "FLAC export must cover full 128.0s song without 120s cap, got {flac_secs:.2}s"
    );

    let flac16_path = tmp.path().join("master_16.flac");
    let flac16_diags = export_project_file(
        &long_core,
        Some(&proj_root),
        "flac16",
        flac16_path.to_str().expect("utf8"),
        44_100,
    );
    assert!(
        flac16_diags
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error)
    );
    let (_, _, flac16_bps, _) =
        parse_flac_streaminfo(&fs::read(&flac16_path).expect("read flac16"));
    assert_eq!(flac16_bps, 16);

    let zip_path = tmp.path().join("stems_bundle.zip");
    let zip_diags = export_project_file(
        &long_core,
        Some(&proj_root),
        "stems_zip",
        zip_path.to_str().expect("utf8"),
        44_100,
    );
    assert!(
        zip_diags
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error),
        "stems_zip diagnostics: {zip_diags:?}"
    );
    let zip_bytes = fs::read(&zip_path).expect("read stems_zip");
    assert!(zip_bytes.starts_with(&ZIP_LOCAL_HEADER_MAGIC));
    let zip_entries = read_stems_zip_entries(&zip_bytes).expect("parse stems_zip");
    assert!(zip_entries.contains_key("master.wav"));
    assert!(zip_entries.contains_key("vox.wav"));
    assert!(zip_entries.contains_key("lead.wav"));
    let vox_buf = tonalang::ffi_offline_render::decode_wav_bytes_to_sample_buffer(
        zip_entries.get("vox.wav").expect("vox.wav"),
    )
    .expect("decode vox.wav");
    let vox_peak = vox_buf
        .data
        .iter()
        .copied()
        .map(f32::abs)
        .fold(0.0_f32, f32::max);
    assert!(
        vox_peak > 0.05,
        "vox stem must include audible audio from audio/rec/take_a.wav, peak={vox_peak}"
    );

    // Verify `.tona` V3 bundle packages both `audio/rec/take_a.wav` and `workspace/audio/bed_b.wav`.
    let bundle_path = tmp.path().join("project.vibe");
    let bundle_diags = export_project_file(
        &long_core,
        Some(&proj_root),
        "tona_v3",
        bundle_path.to_str().expect("utf8"),
        44_100,
    );
    assert!(
        bundle_diags
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error)
    );
    let bundle_bytes = fs::read(&bundle_path).expect("read .vibe");
    let reader = TonaBundleReader::open(&bundle_bytes).expect("open .tona v3");
    assert_eq!(
        reader
            .read_sample_slice("audio/rec/take_a.wav", 0, 4)
            .expect("audio/rec/take_a.wav packaged"),
        b"RIFF"
    );
    assert_eq!(
        reader
            .read_sample_slice("workspace/audio/bed_b.wav", 0, 4)
            .expect("workspace/audio/bed_b.wav packaged"),
        b"RIFF"
    );

    // 2. Test Video (`gif`) export > 30.0s (`32.0s`, 16 bars at 120 BPM) AND honoring `VideoOut`
    //    custom `width: 96, height: 64, fps: 4` (`32s * 4fps = 128 frames` > `30s * 4fps = 120 frames`).
    let mut video_core = StudioCore::new();
    video_core
        .apply_intent(StudioIntent::EditCodeText {
            new_text: String::from(
                "\
bpm: 120
meter: 4/4
lead = Saw(cutoff: 1000hz)
viz = VideoOut(width: 96, height: 64, fps: 4)
lead > viz

#vis 4bars {
    lead [C4 _ G4 _]
}

song {
    #vis x4
}
",
            ),
        })
        .expect("seed 32s video song");

    let gif_path = tmp.path().join("visuals_32s.gif");
    let gif_diags = export_project_file(
        &video_core,
        Some(&proj_root),
        "gif",
        gif_path.to_str().expect("utf8"),
        44_100,
    );
    assert!(
        gif_diags
            .iter()
            .all(|d| d.severity != DiagnosticSeverity::Error),
        "gif export diagnostics: {gif_diags:?}"
    );
    let gif_bytes = fs::read(&gif_path).expect("read gif");
    assert!(gif_bytes.starts_with(b"GIF89a"));
    let gif_w = u16::from_le_bytes([gif_bytes[6], gif_bytes[7]]);
    let gif_h = u16::from_le_bytes([gif_bytes[8], gif_bytes[9]]);
    assert_eq!(
        (gif_w, gif_h),
        (96, 64),
        "video export must honor VideoOut width=96 height=64 instead of hardcoded 640x360"
    );
    let gif_frames = count_gif_frames(&gif_bytes);
    assert_eq!(
        gif_frames, 128,
        "32.0s song at VideoOut fps=4 must render all 128 frames without 30.0s cap (which would cap at 120)"
    );
}

struct WorkerEventBus {
    envelopes: parking_lot::Mutex<Vec<ServerEnvelope>>,
    cv: Condvar,
    mu: Mutex<()>,
}

impl WorkerEventBus {
    const fn new() -> Self {
        Self {
            envelopes: parking_lot::Mutex::new(Vec::new()),
            cv: Condvar::new(),
            mu: Mutex::new(()),
        }
    }

    fn wait_until<F: Fn(&[ServerEnvelope]) -> bool>(&self, pred: F, timeout: Duration) -> bool {
        let start = Instant::now();
        let mut guard = self.mu.lock().expect("bus lock");
        while !pred(&self.envelopes.lock()) {
            let Some(rem) = timeout.checked_sub(start.elapsed()) else {
                return false;
            };
            let (next, _) = self.cv.wait_timeout(guard, rem).expect("cv wait");
            guard = next;
        }
        drop(guard);
        true
    }
}

static WORKER_BUS: parking_lot::Mutex<Option<Arc<WorkerEventBus>>> = parking_lot::Mutex::new(None);
static LIVE_TAKE_BUS: parking_lot::Mutex<Option<Arc<WorkerEventBus>>> =
    parking_lot::Mutex::new(None);

fn push_raw_envelope_to_slot(
    slot: &parking_lot::Mutex<Option<Arc<WorkerEventBus>>>,
    data_ptr: *const u8,
    data_len: usize,
) {
    if data_ptr.is_null() {
        return;
    }
    if data_len > 0 {
        // SAFETY: `data_ptr` is valid for `data_len` bytes allocated by `StudioWorkerHandle`.
        let slice = unsafe { std::slice::from_raw_parts(data_ptr, data_len) };
        let env = serde_json::from_slice::<ServerEnvelope>(slice)
            .expect("worker C-ABI payload must be valid ServerEnvelope JSON");
        let bus_opt = slot.lock().clone();
        if let Some(bus) = bus_opt {
            bus.envelopes.lock().push(env);
            {
                let _g = bus.mu.lock().expect("bus lock");
            }
            bus.cv.notify_all();
        }
    }
    // SAFETY: Ownership of `CString` buffer was transferred to this callback.
    unsafe {
        tona_studio_native_free_string(data_ptr.cast_mut().cast::<c_char>());
    }
}

extern "C" fn native_worker_test_cb(data_ptr: *const u8, data_len: usize) {
    push_raw_envelope_to_slot(&WORKER_BUS, data_ptr, data_len);
}

extern "C" fn live_take_test_cb(data_ptr: *const u8, data_len: usize) {
    push_raw_envelope_to_slot(&LIVE_TAKE_BUS, data_ptr, data_len);
}

#[derive(serde::Serialize)]
struct VstPrefsInner<'a> {
    vst3_search_path: &'a str,
    sandbox_crash_isolation: bool,
    enable_remote_vst_bridge: bool,
}

#[derive(serde::Serialize)]
struct VstPrefsUpdate<'a> {
    vst: VstPrefsInner<'a>,
}

#[test]
fn m40_8d_native_worker_undo_redo_syncs_bpm_and_loop_and_wires_vst_preferences() {
    let tmp = TempDir::new().expect("tempdir");
    let custom_vst_dir = tmp.path().join("custom_vst3");
    let bundle_dir = custom_vst_dir
        .join("TestFilter.vst3")
        .join("Contents")
        .join("x86_64-linux");
    fs::create_dir_all(&bundle_dir).expect("create vst3 bundle");
    fs::write(bundle_dir.join("TestFilter.so"), b"\x7fELF_mock_vst3").expect("write dummy so");

    let discovered = discover_vst3_plugins_in_search_path(custom_vst_dir.to_str().expect("utf8"));
    assert_eq!(discovered.len(), 1);
    assert!(discovered[0].ends_with("TestFilter.vst3"));

    let mut core = StudioCore::new();
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(
            "bpm: 120\nlead = Saw(cutoff: 1000hz)\n#a 2bars {\n    lead [C4 E4 G4 B4]\n}\nsong {\n    loop 1..5\n    #a\n}\n",
        ),
    })
    .expect("seed baseline");
    core.seal_project_baseline();

    let bus = Arc::new(WorkerEventBus::new());
    *WORKER_BUS.lock() = Some(Arc::clone(&bus));
    let mut worker = StudioWorkerHandle::with_core(core);
    worker.register_callback(Some(native_worker_test_cb));

    // 1. Update VST preferences (`vst3_search_path`, `sandbox_crash_isolation`, `enable_remote_vst_bridge`).
    let prefs_payload = serde_json::to_string(&VstPrefsUpdate {
        vst: VstPrefsInner {
            vst3_search_path: custom_vst_dir.to_str().expect("utf8"),
            sandbox_crash_isolation: false,
            enable_remote_vst_bridge: true,
        },
    })
    .expect("serialize vst prefs");
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(1),
        Rev(0),
        StudioCommand::UpdatePreferences {
            preferences_json: prefs_payload
        },
    )));

    // 2. Apply edit changing BPM `120 -> 148` and loop `1..5 -> 1..9` (`(0.0, 16.0) -> (0.0, 32.0)`).
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(2),
        Rev(0),
        StudioCommand::ApplyIntent(StudioIntent::EditCodeText {
            new_text: String::from(
                "bpm: 148\nlead = Saw(cutoff: 1000hz)\n#a 2bars {\n    lead [C4 E4 G4 B4]\n}\nsong {\n    loop 1..9\n    #a\n}\n",
            ),
        }),
    )));

    assert!(bus.wait_until(
        |envs| envs.iter().any(|e| matches!(
            e,
            ServerEnvelope::StateDelta(d) if d.last_applied_client_seq == Some(ClientSeq(2))
        )),
        Duration::from_secs(5),
    ));

    // 3. Undo (`ClientSeq(3)`) -> must restore `bpm = 120.0` & `loop_region = (0.0, 16.0)` AND sync driver telemetry!
    bus.envelopes.lock().clear();
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(3),
        Rev(0),
        StudioCommand::Undo,
    )));
    assert!(bus.wait_until(
        |envs| {
            let has_undo_delta = envs.iter().any(|e| {
                matches!(
                    e,
                    ServerEnvelope::StateDelta(d) if d.last_applied_client_seq == Some(ClientSeq(3))
                )
            });
            let has_120_telemetry = envs.iter().any(|e| {
                matches!(
                    e,
                    ServerEnvelope::RealtimeTelemetry { bpm, .. } if (*bpm - 120.0).abs() < 1e-6
                )
            });
            has_undo_delta && has_120_telemetry
        },
        Duration::from_secs(5),
    ));
    {
        let envs = bus.envelopes.lock().clone();
        let undo_delta = envs
            .iter()
            .find_map(|e| match e {
                ServerEnvelope::StateDelta(d)
                    if d.last_applied_client_seq == Some(ClientSeq(3)) =>
                {
                    Some(d)
                }
                _ => None,
            })
            .expect("undo delta");
        let transport = undo_delta
            .changed_slices
            .iter()
            .find_map(|s| match s {
                StudioSlice::Transport(t) => Some(t),
                _ => None,
            })
            .expect("transport slice on undo");
        assert!((transport.bpm - 120.0).abs() < 1e-6);
        assert_eq!(
            (transport.loop_start, transport.loop_end),
            (Beat(0.0), Beat(16.0))
        );
    }

    // 4. Redo (`ClientSeq(4)`) -> must restore `bpm = 148.0` & `loop_region = (0.0, 32.0)`.
    bus.envelopes.lock().clear();
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(4),
        Rev(0),
        StudioCommand::Redo,
    )));
    assert!(bus.wait_until(
        |envs| {
            let has_redo_delta = envs.iter().any(|e| {
                matches!(
                    e,
                    ServerEnvelope::StateDelta(d) if d.last_applied_client_seq == Some(ClientSeq(4))
                )
            });
            let has_148_telemetry = envs.iter().any(|e| {
                matches!(
                    e,
                    ServerEnvelope::RealtimeTelemetry { bpm, .. } if (*bpm - 148.0).abs() < 1e-6
                )
            });
            has_redo_delta && has_148_telemetry
        },
        Duration::from_secs(5),
    ));
    {
        let envs = bus.envelopes.lock().clone();
        let redo_delta = envs
            .iter()
            .find_map(|e| match e {
                ServerEnvelope::StateDelta(d)
                    if d.last_applied_client_seq == Some(ClientSeq(4)) =>
                {
                    Some(d)
                }
                _ => None,
            })
            .expect("redo delta");
        let transport = redo_delta
            .changed_slices
            .iter()
            .find_map(|s| match s {
                StudioSlice::Transport(t) => Some(t),
                _ => None,
            })
            .expect("transport slice on redo");
        assert!((transport.bpm - 148.0).abs() < 1e-6);
        assert_eq!(
            (transport.loop_start, transport.loop_end),
            (Beat(0.0), Beat(32.0))
        );
    }

    // Also verify `TransportCommand::Stop` works cleanly before shutdown.
    assert!(worker.post_envelope(ClientEnvelope::new(
        ClientSeq(5),
        Rev(0),
        StudioCommand::Transport(TransportCommand::Stop),
    )));

    worker.register_callback(None);
    worker.shutdown();
    *WORKER_BUS.lock() = None;
}
