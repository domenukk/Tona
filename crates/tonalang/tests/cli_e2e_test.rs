//! End-to-end integration test verifying the `tona-render` binary execution,
//! argument parsing, WAV file generation, mastering quality reports, and error handling.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn find_tona_render_binary() -> PathBuf {
    if let Some(path) = std::env::var_os("CARGO_BIN_EXE_tona-render") {
        let p = PathBuf::from(path);
        if p.exists() {
            return p;
        }
    }

    let candidates = [
        PathBuf::from("target/debug/tona-render"),
        PathBuf::from("../../target/debug/tona-render"),
        PathBuf::from("../target/debug/tona-render"),
    ];

    for candidate in &candidates {
        if candidate.exists() {
            return candidate.clone();
        }
    }

    // If not found in known paths, try cargo build
    let status = Command::new("cargo")
        .args([
            "--offline",
            "build",
            "-j",
            "2",
            "--package",
            "tonalang",
            "--bin",
            "tona-render",
        ])
        .status();

    match status {
        Ok(st) if st.success() => {
            for candidate in &candidates {
                if candidate.exists() {
                    return candidate.clone();
                }
            }
        }
        Ok(st) => eprintln!("cargo build tona-render exited with status: {st}"),
        Err(err) => eprintln!("failed to spawn cargo build tona-render: {err}"),
    }

    panic!("Could not locate or build `tona-render` binary for E2E tests");
}

fn find_examples_dir() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    if let Some(parent) = manifest_dir.parent()
        && let Some(workspace_root) = parent.parent()
    {
        let dir = workspace_root.join("examples");
        if dir.exists() {
            return dir;
        }
    }

    let candidates = [
        PathBuf::from("../../examples"),
        PathBuf::from("examples"),
        PathBuf::from("../examples"),
    ];

    for candidate in &candidates {
        if candidate.exists() && candidate.is_dir() {
            return candidate.clone();
        }
    }

    panic!("Could not locate `examples` directory");
}

/// Helper to parse a 16-bit, 24-bit, or 32-bit float stereo WAV file header and data.
fn validate_and_decode_wav_with_depth(path: &Path) -> (u32, u16, Vec<f32>, Vec<f32>) {
    let bytes = fs::read(path)
        .unwrap_or_else(|e| panic!("Failed to read WAV file {}: {e}", path.display()));
    assert!(
        bytes.len() >= 44,
        "WAV file too short: {} bytes",
        bytes.len()
    );

    assert_eq!(&bytes[0..4], b"RIFF", "Invalid RIFF magic");
    assert_eq!(&bytes[8..12], b"WAVE", "Invalid WAVE magic");
    assert_eq!(&bytes[12..16], b"fmt ", "Invalid fmt subchunk");
    let fmt_size = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) as usize;
    let audio_format = u16::from_le_bytes([bytes[20], bytes[21]]);
    assert!(
        matches!(audio_format, 1 | 3),
        "Expected PCM (1) or IEEE Float (3) audio format, got {audio_format}"
    );

    let num_channels = u16::from_le_bytes([bytes[22], bytes[23]]);
    assert_eq!(
        num_channels, 2,
        "Expected 2 channels (stereo), got {num_channels}"
    );

    let sample_rate = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
    let bits_per_sample = u16::from_le_bytes([bytes[34], bytes[35]]);
    assert!(
        matches!((audio_format, bits_per_sample), (1, 16 | 24) | (3, 32)),
        "Unsupported WAV format/depth combination: ({audio_format}, {bits_per_sample})"
    );

    let mut offset = 12 + 8 + fmt_size;
    while offset + 8 <= bytes.len() {
        let chunk_id = &bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        if chunk_id == b"data" {
            let pcm_bytes = &bytes[offset + 8..offset + 8 + chunk_size];
            let mut left = Vec::new();
            let mut right = Vec::new();

            match (audio_format, bits_per_sample) {
                (1, 16) => {
                    for chunk in pcm_bytes.as_chunks::<4>().0 {
                        left.push(f32::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32_768.0);
                        right.push(f32::from(i16::from_le_bytes([chunk[2], chunk[3]])) / 32_768.0);
                    }
                }
                (1, 24) => {
                    for chunk in pcm_bytes.as_chunks::<6>().0 {
                        let decode_i24 = |b0: u8, b1: u8, b2: u8| -> f32 {
                            let sign = if b2 & 0x80 != 0 { 0xFF } else { 0x00 };
                            i32::from_le_bytes([b0, b1, b2, sign]) as f32 / 8_388_608.0
                        };
                        left.push(decode_i24(chunk[0], chunk[1], chunk[2]));
                        right.push(decode_i24(chunk[3], chunk[4], chunk[5]));
                    }
                }
                (3, 32) => {
                    for chunk in pcm_bytes.as_chunks::<8>().0 {
                        left.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                        right.push(f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
                    }
                }
                _ => unreachable!(),
            }

            return (sample_rate, bits_per_sample, left, right);
        }
        offset += 8 + chunk_size + (chunk_size & 1);
    }

    panic!("Could not find 'data' chunk in WAV file");
}

fn validate_and_decode_wav(path: &Path) -> (u32, Vec<f32>, Vec<f32>) {
    let (sr, _bps, left, right) = validate_and_decode_wav_with_depth(path);
    (sr, left, right)
}

#[test]
fn test_cli_help_and_version_flags() {
    let bin = find_tona_render_binary();

    // --help
    let output = Command::new(&bin)
        .arg("--help")
        .output()
        .expect("Failed to execute tona-render --help");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("tona-render - Tona Audio & GPU Video Exporter & Analyzer"));
    assert!(stdout.contains("--preset"));
    assert!(stdout.contains("--analyze"));
    for preset_name in ["celestial_magnetosphere", "minimal_spline", "custom_shader"] {
        assert!(
            stdout.contains(preset_name),
            "--help must list video preset `{preset_name}`, got:\n{stdout}"
        );
    }

    // -h
    let output_short = Command::new(&bin)
        .arg("-h")
        .output()
        .expect("Failed to execute tona-render -h");
    assert!(output_short.status.success());

    // --version
    let output_ver = Command::new(&bin)
        .arg("--version")
        .output()
        .expect("Failed to execute tona-render --version");
    assert!(output_ver.status.success());
    let stdout_ver = String::from_utf8_lossy(&output_ver.stdout);
    assert!(stdout_ver.contains("tona-render v") || stdout_ver.contains("tona-render"));
}

#[test]
fn test_cli_list_presets() {
    let bin = find_tona_render_binary();

    let output = Command::new(&bin)
        .arg("--list-presets")
        .output()
        .expect("Failed to execute tona-render --list-presets");

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Available Tona Presets"));
    assert!(stdout.contains("concrete_monolith"));
    assert!(stdout.contains("apex_techno"));
    assert!(stdout.contains("neon_horizon"));
    assert!(stdout.contains("midnight_cellar_nu_jazz"));
    assert!(stdout.contains("pocket_sequencer_cyber_jam"));
    assert!(stdout.contains("titan_protocol"));
}

#[test]
fn test_cli_render_preset_e2e() {
    let bin = find_tona_render_binary();
    let temp_dir = tempfile::tempdir().expect("Failed to create tempdir");
    let out_wav = temp_dir.path().join("monolith_preset.wav");

    let output = Command::new(&bin)
        .args([
            "--preset",
            "concrete_monolith",
            "-o",
            out_wav.to_str().unwrap(),
            "-d",
            "2.0",
            "--analyze",
        ])
        .output()
        .expect("Failed to render preset via CLI");

    assert!(
        output.status.success(),
        "CLI render failed with stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Rendering 2.00 seconds"));
    assert!(stdout.contains("Exported master to:"));
    assert!(stdout.contains("Tona Audio Quality & Mastering Analysis Report"));

    // Deep inspection of the generated WAV file (default 48 kHz / 24-bit Hi-Def)
    assert!(out_wav.exists());
    let (sr, bps, left, right) = validate_and_decode_wav_with_depth(&out_wav);
    assert_eq!(sr, 48_000);
    assert_eq!(bps, 24);
    assert_eq!(left.len(), 48_000 * 2);
    assert_eq!(right.len(), 48_000 * 2);

    // Assert non-silent audio
    let max_peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        max_peak > 0.05,
        "Rendered preset audio too quiet: peak={max_peak}"
    );
    assert!(max_peak <= 1.0, "Audio clipped: peak={max_peak}");

    // Assert zero NaNs or Infinities
    assert!(left.iter().all(|s| s.is_finite()));
    assert!(right.iter().all(|s| s.is_finite()));
}

#[test]
fn test_cli_render_script_file_e2e() {
    let bin = find_tona_render_binary();
    let examples_dir = find_examples_dir();
    let script_path = examples_dir.join("fuego_nocturno.tona");
    assert!(
        script_path.exists(),
        "fuego_nocturno.tona must exist at {}",
        script_path.display()
    );

    let temp_dir = tempfile::tempdir().expect("Failed to create tempdir");
    let out_wav = temp_dir.path().join("fuego_master.wav");

    let output = Command::new(&bin)
        .arg(script_path.to_str().unwrap())
        .args([
            "-o",
            out_wav.to_str().unwrap(),
            "-d",
            "3.0",
            "-s",
            "44100",
            "--analyze",
        ])
        .output()
        .expect("Failed to render .tona script via CLI");

    assert!(
        output.status.success(),
        "CLI render failed with stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Compiling Tona: 'fuego_nocturno.tona'"));
    assert!(stdout.contains("Graph compiled:"));
    assert!(stdout.contains("Rendering 3.00 seconds"));
    assert!(stdout.contains("Tona Audio Quality & Mastering Analysis Report"));

    let (sr, left, right) = validate_and_decode_wav(&out_wav);
    assert_eq!(sr, 44100);
    assert_eq!(left.len(), 44100 * 3);
    assert_eq!(right.len(), 44100 * 3);

    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0f32, |a, &b| a.max(b.abs()));
    assert!(
        peak > 0.0,
        "Fuego Nocturno audio render must have signal, got peak {peak}"
    );
}

#[test]
fn test_cli_error_handling_nonexistent_file() {
    let bin = find_tona_render_binary();

    let output = Command::new(&bin)
        .arg("/non/existent/path/does_not_exist.tona")
        .output()
        .expect("Failed to execute tona-render");

    assert!(
        !output.status.success(),
        "Command must fail for non-existent file"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Error reading file") || stderr.contains("Failed to read"));
}

#[test]
fn test_cli_error_handling_invalid_syntax() {
    let bin = find_tona_render_binary();
    let temp_dir = tempfile::tempdir().expect("Failed to create tempdir");
    let invalid_script = temp_dir.path().join("syntax_error.tona");
    fs::write(
        &invalid_script,
        r#"bpm: 120
syn = UnknownModule {} $$$ invalid syntax"#,
    )
    .expect("write file");

    let output = Command::new(&bin)
        .arg(invalid_script.to_str().unwrap())
        .output()
        .expect("Failed to execute tona-render");

    assert!(
        !output.status.success(),
        "Command must fail for invalid syntax"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Compilation failed") || stderr.contains("Error"));
}

const COMPACT_MULTI_PART_SCRIPT: &str = r#"bpm: 120
root: C3
scale: #minor

kick = Drum(#kick, punch: 0.88)
bass = PolySynth(voices: 1, waveform: #sine, cutoff: 160hz)
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 1.8khz, res: 0.30)
    .reverb(0.20, decay: 0.50)

#intro 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [C2 _ C2 _  Eb2 _ G2 _]
    lead [_ _ _ _]
}

#drop 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    bass [C2 C2 Eb2 C2  F2 F2 G2 G1]
    lead [C4 Eb4 G4 Bb4  C5 Bb4 G4 Eb4]
}

song {
    #intro
    #drop
}
"#;

#[test]
fn test_cli_flac_mp3_ogg_and_negative_target_lufs_e2e() {
    let bin = find_tona_render_binary();
    let temp_dir = tempfile::tempdir().expect("create tempdir");
    let script_path = temp_dir.path().join("codecs_song.tona");
    fs::write(&script_path, COMPACT_MULTI_PART_SCRIPT).expect("write codecs_song.tona");

    let flac_path = temp_dir.path().join("out_norm.flac");
    let flac_out = Command::new(&bin)
        .arg(&script_path)
        .args([
            "-o",
            flac_path.to_str().expect("utf8 path"),
            "-d",
            "1.5",
            "--target-lufs",
            "-14",
        ])
        .output()
        .expect("run tona-render FLAC + --target-lufs -14");
    assert!(
        flac_out.status.success(),
        "FLAC + --target-lufs -14 failed: {}",
        String::from_utf8_lossy(&flac_out.stderr)
    );
    let flac_bytes = fs::read(&flac_path).expect("read flac output");
    assert!(flac_bytes.len() > 42, "FLAC output too short");
    assert_eq!(&flac_bytes[0..4], b"fLaC", "expected fLaC magic header");

    let mp3_path = temp_dir.path().join("out_master.mp3");
    let mp3_out = Command::new(&bin)
        .arg(&script_path)
        .args(["-o", mp3_path.to_str().expect("utf8 path"), "-d", "1.5"])
        .output()
        .expect("run tona-render MP3");
    assert!(
        mp3_out.status.success(),
        "MP3 render failed: {}",
        String::from_utf8_lossy(&mp3_out.stderr)
    );
    let mp3_bytes = fs::read(&mp3_path).expect("read mp3 output");
    assert!(mp3_bytes.len() > 256, "MP3 output too small");
    let has_mpeg_sync_or_id3 =
        &mp3_bytes[0..3] == b"ID3" || (mp3_bytes[0] == 0xFF && (mp3_bytes[1] & 0xE0) == 0xE0);
    assert!(
        has_mpeg_sync_or_id3,
        "expected MPEG frame sync or ID3 header in MP3 output"
    );

    let ogg_path = temp_dir.path().join("out_master.ogg");
    let ogg_out = Command::new(&bin)
        .arg(&script_path)
        .args(["-o", ogg_path.to_str().expect("utf8 path"), "-d", "1.5"])
        .output()
        .expect("run tona-render OGG");
    assert!(
        ogg_out.status.success(),
        "OGG render failed: {}",
        String::from_utf8_lossy(&ogg_out.stderr)
    );
    let ogg_bytes = fs::read(&ogg_path).expect("read ogg output");
    assert!(ogg_bytes.len() > 64, "OGG output too small");
    assert_eq!(&ogg_bytes[0..4], b"OggS", "expected OggS page magic");
}

#[test]
fn test_cli_solo_beat_window_melody_instruments_and_listen_e2e() {
    let bin = find_tona_render_binary();
    let temp_dir = tempfile::tempdir().expect("create tempdir");
    let script_path = temp_dir.path().join("arr_song.tona");
    fs::write(&script_path, COMPACT_MULTI_PART_SCRIPT).expect("write arr_song.tona");

    // 1. `--solo lead` during #intro (beats 0..8 where `lead` rests) must be silent, while
    //    `--solo lead --start-beat 8 --end-beat 12` (#drop where `lead` plays, 4 beats @ 120 BPM = 2.0s)
    //    must render exactly 2.0s of audible lead!
    let solo_intro_wav = temp_dir.path().join("solo_lead_intro.wav");
    let solo_intro_res = Command::new(&bin)
        .arg(&script_path)
        .args([
            "--solo",
            "lead",
            "--start-beat",
            "0",
            "--end-beat",
            "4",
            "-o",
            solo_intro_wav.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run --solo lead on #intro");
    assert!(
        solo_intro_res.status.success(),
        "solo intro failed: {}",
        String::from_utf8_lossy(&solo_intro_res.stderr)
    );
    let (_, intro_l, intro_r) = validate_and_decode_wav(&solo_intro_wav);
    assert_eq!(
        intro_l.len(),
        48_000 * 2,
        "4 beats at 120 BPM must equal 2.0s"
    );
    let intro_peak = intro_l
        .iter()
        .chain(intro_r.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        intro_peak < 1.0e-4,
        "soloing resting `lead` in #intro must be silent, got peak {intro_peak}"
    );

    let solo_drop_wav = temp_dir.path().join("solo_lead_drop.wav");
    let solo_drop_res = Command::new(&bin)
        .arg(&script_path)
        .args([
            "--solo",
            "lead",
            "--start-beat",
            "8",
            "--end-beat",
            "12",
            "--warm-tail-beats",
            "2",
            "-o",
            solo_drop_wav.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run --solo lead on #drop window");
    assert!(
        solo_drop_res.status.success(),
        "solo drop window failed: {}",
        String::from_utf8_lossy(&solo_drop_res.stderr)
    );
    let (_, drop_l, drop_r) = validate_and_decode_wav(&solo_drop_wav);
    assert_eq!(
        drop_l.len(),
        48_000 * 2,
        "4-beat chapter window must render 2.0s"
    );
    let drop_peak = drop_l
        .iter()
        .chain(drop_r.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        drop_peak > 0.02,
        "soloing active `lead` in #drop must be audible, got peak {drop_peak}"
    );

    // 2. `--export-melody` produces audio + .txt + .json symbolic transcriptions.
    let melody_wav = temp_dir.path().join("melody_isolated.wav");
    let melody_res = Command::new(&bin)
        .arg(&script_path)
        .args(["--export-melody", melody_wav.to_str().expect("utf8 path")])
        .output()
        .expect("run --export-melody");
    assert!(
        melody_res.status.success(),
        "--export-melody failed: {}",
        String::from_utf8_lossy(&melody_res.stderr)
    );
    let (_, mel_l, _) = validate_and_decode_wav(&melody_wav);
    assert!(mel_l.len() > 1024);
    let mel_txt = fs::read_to_string(temp_dir.path().join("melody_isolated.txt"))
        .expect("read melody_isolated.txt");
    let mel_json = fs::read_to_string(temp_dir.path().join("melody_isolated.json"))
        .expect("read melody_isolated.json");
    assert!(
        mel_txt.contains("lead"),
        "symbolic melody text must include `lead`"
    );
    assert!(
        mel_json.contains("\"tracks\""),
        "melody JSON must include tracks array"
    );

    // 3. `--export-instruments` produces per-track WAVs, 4 stems, and instruments_report.json.
    let inst_dir = temp_dir.path().join("inst_pack");
    let inst_res = Command::new(&bin)
        .arg(&script_path)
        .args([
            "--export-instruments",
            inst_dir.to_str().expect("utf8 path"),
        ])
        .output()
        .expect("run --export-instruments");
    assert!(
        inst_res.status.success(),
        "--export-instruments failed: {}",
        String::from_utf8_lossy(&inst_res.stderr)
    );
    for expected_file in [
        "kick.wav",
        "bass.wav",
        "lead.wav",
        "stem_drums.wav",
        "stem_bass.wav",
        "stem_melody.wav",
        "stem_pads.wav",
        "melody_score.txt",
        "melody_score.json",
        "instruments_report.json",
    ] {
        assert!(
            inst_dir.join(expected_file).is_file(),
            "--export-instruments missing expected artifact `{expected_file}`"
        );
    }

    // 4. `--listen` produces listening session reports and charts.
    let listen_dir = temp_dir.path().join("listen_out");
    let listen_res = Command::new(&bin)
        .arg(&script_path)
        .args(["--listen", listen_dir.to_str().expect("utf8 path")])
        .output()
        .expect("run --listen");
    assert!(
        listen_res.status.success(),
        "--listen failed: {}",
        String::from_utf8_lossy(&listen_res.stderr)
    );
    let listen_entries: Vec<String> = fs::read_dir(&listen_dir)
        .expect("read listen_dir")
        .map(|e| {
            e.expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let has_ext = |target_ext: &str| {
        listen_entries.iter().any(|n| {
            Path::new(n)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(target_ext))
        })
    };
    assert!(
        has_ext("json") && has_ext("png"),
        "expected JSON report and PNG charts inside --listen dir, found: {listen_entries:?}"
    );
}

#[test]
fn test_cli_rejects_missing_option_value_followed_by_another_flag() {
    let bin = find_tona_render_binary();
    let temp_dir = tempfile::tempdir().expect("create tempdir");
    let script_path = temp_dir.path().join("flag_guard.tona");
    fs::write(&script_path, COMPACT_MULTI_PART_SCRIPT).expect("write flag_guard.tona");

    for bad_tail in [
        vec!["-o", "--analyze"],
        vec!["--output", "-a"],
        vec!["--listen", "--analyze"],
        vec!["--export-melody", "--analyze"],
        vec!["--duration", "--analyze"],
        vec!["--target-lufs", "--analyze"],
    ] {
        let out = Command::new(&bin)
            .current_dir(temp_dir.path())
            .arg(&script_path)
            .args(&bad_tail)
            .output()
            .expect("run tona-render with missing value before flag");
        assert!(
            !out.status.success(),
            "tona-render {bad_tail:?} must fail with non-zero exit code"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("Error: Missing argument for"),
            "expected Missing argument diagnostic for {bad_tail:?}, got stderr: {stderr}"
        );
        assert!(
            !temp_dir.path().join("--analyze").exists() && !temp_dir.path().join("-a").exists(),
            "tona-render {bad_tail:?} must never create `--analyze` or `-a` on disk"
        );
    }
}
