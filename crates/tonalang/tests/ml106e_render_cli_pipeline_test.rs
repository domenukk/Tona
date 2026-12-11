//! Track `ML.106e` end-to-end CLI pipeline integration tests for `tona-render`:
//! - Single-pass `--stems <DIR>` preserving kick->bass sidechain ducking, hard-L/hard-R pan,
//!   return sends, and sample-accurate pre-master null sum.
//! - `--analyze` & `--analyze-json <PATH>` with 4-device playback translation summary and full
//!   `AudioAnalysisReport` JSON deserialization.
//! - `--compare-reference <AUDIO>` with `--auto-align`, `--reference-offset`, `--compare-json`,
//!   leading-silence alignment (>98/100 self-score + non-empty `SxS` windows), and transposed drop.
//! - Constant-RAM streaming beat-window (`--start-beat` / `--end-beat` / `--warm-tail-beats`)
//!   and streaming GPU `--video <PATH>` export.
//! - Strict CLI flag-value guards and error exits for invalid/missing combinations.

use std::{
    fs::{self, File},
    path::Path,
    process::{Command, Output},
};

use audio_engine::io::{BitDepth, DitherType, WavWriter};
use serde::de::DeserializeOwned;
use tonalang::{
    analysis::{
        AudioAnalysisReport, ReferenceComparisonReport, decode_audio_file,
        device_translation::PlaybackDevice,
    },
    compile,
    runtime::AudioRuntime,
};

const BIN_ENV_PATH: &str = env!("CARGO_BIN_EXE_tona-render");
const SR_48K: u32 = 48_000;
const SR_48K_F32: f32 = 48_000.0;
const STEREO_CH: u16 = 2;
const STEM_SUM_RMS_TOL: f64 = 1.0e-4;
const WINDOW_PARITY_RMS_TOL: f64 = 1.0e-5;
const DELAY_SECS: f64 = 0.75;

fn stems_sidechain_song(kick_gain: f32) -> String {
    format!(
        r"
bpm: 120
automix: off
out = Amplifier(gain: 1.0)

kick = Drum(#kick, gain: {kick_gain:.2})
snare = PolySynth(waveform: #triangle, cutoff: 2600hz, gain: 0.45)
hat = PolySynth(waveform: #square, cutoff: 4200hz, gain: 0.35)
bass = PolySynth(waveform: #saw, cutoff: 320hz, gain: 0.55)
    .compress(sidechain: kick, ratio: 8, thresh: -26db, attack: 1ms, release: 70ms)
lead = PolySynth(waveform: #saw, cutoff: 2200hz, gain: 0.40)
space = Bus().reverb(room: 0.9, mix: 1.0)

kick [X _ X _  X _ X _]
snare [_ C4 _ C4  _ E4 _ C4]
hat [G5 G5 G5 G5  A5 G5 A5 G5]
bass [C2:2 C2:2]
lead [C4 E4 G4 B4]

mix {{
    kick -1db
    snare -2db pan: -1.0
    hat -3db pan: 1.0
    bass -1db
    lead -2db space: 0db
    space 0db
}}
"
    )
}

const FOUR_BAR_REFERENCE_SONG: &str = r"
bpm: 120
root: A2
scale: #minor

kick = Drum(#kick, punch: 0.88, gain: 0.85)
hat = Drum(#hat, gain: 0.35)
bass = PolySynth(voices: 1, waveform: #saw, cutoff: 360hz, res: 0.25, gain: 0.55)
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 2400hz, res: 0.25, gain: 0.42)
pad = PolySynth(voices: 4, waveform: #triangle, cutoff: 1400hz, attack: 20ms, release: 120ms, gain: 0.32)

#bar_a 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
    hat  [_ _ X _  _ _ X _  _ _ X _  _ _ X _]
    bass [A1 _ A1 _  C2 _ G1 _  A1 _ C2 _  E2 _ G1 _]
    lead [A4 C5 E5 G5  A5 G5 E5 C5  D5 E5 G5 E5  C5 A4 G4 E4]
    pad  [A3:4 C4:4]
}

#bar_b 2bars {
    kick [X _ _ _  X _ _ _  X _ _ _  X _ X _]
    hat  [_ X X _  _ X X _  _ X X _  _ X X _]
    bass [F1 _ F1 _  G1 _ G1 _  A1 _ A1 _  E1 _ G1 _]
    lead [F5 E5 D5 C5  D5 E5 G5 A5  E5 D5 C5 A4  G4 A4 C5 E5]
    pad  [F3:4 G3:4]
}

song {
    #bar_a
    #bar_b
}
";

const FOUR_BAR_TRANSPOSED_SONG: &str = r"
bpm: 120
root: Eb3
scale: #major

kick = Drum(#kick, punch: 0.40, gain: 0.20)
hat = Drum(#hat, gain: 0.70)
bass = PolySynth(voices: 1, waveform: #square, cutoff: 900hz, res: 0.40, gain: 0.55)
lead = PolySynth(voices: 4, waveform: #square, cutoff: 3800hz, res: 0.35, gain: 0.45)
pad = PolySynth(voices: 4, waveform: #saw, cutoff: 2400hz, attack: 10ms, release: 80ms, gain: 0.36)

#bar_a 2bars {
    kick [_ _ X _  _ _ _ _  _ _ X _  _ _ _ _]
    hat  [X X X X  X X X X  X X X X  X X X X]
    bass [Eb2 _ Bb1 _  Ab1 _ Eb2 _  F2 _ Bb1 _  Db2 _ Ab1 _]
    lead [Eb5 Bb5 Ab5 Gb5  F5 Db5 Bb4 Ab4  Gb5 F5 Eb5 Db5  Bb4 Ab4 Gb4 F4]
    pad  [Eb4:4 Bb3:4]
}

#bar_b 2bars {
    kick [_ _ _ X  _ _ X _  _ _ _ X  _ _ X _]
    hat  [X _ X X  X _ X X  X _ X X  X _ X X]
    bass [Bb1 _ Db2 _  Gb1 _ Ab1 _  Eb2 _ F2 _  Bb1 _ Eb2 _]
    lead [Bb5 Ab5 Gb5 F5  Eb5 Db5 Bb4 Gb4  Ab5 Gb5 F5 Eb5  Db5 Bb4 Ab4 Gb4]
    pad  [Db4:4 Gb3:4]
}

song {
    #bar_a
    #bar_b
}
";

fn run_tona_render(args: &[&str]) -> Output {
    Command::new(BIN_ENV_PATH)
        .args(args)
        .output()
        .expect("spawn tona-render binary")
}

fn assert_success(out: &Output, label: &str) {
    assert!(
        out.status.success(),
        "{label} failed (code {:?})\n--- stdout ---\n{}\n--- stderr ---\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn read_json<T: DeserializeOwned>(path: &Path) -> T {
    let raw = fs::read_to_string(path)
        .unwrap_or_else(|err| panic!("failed to read JSON '{}': {err}", path.display()));
    serde_json::from_str(&raw)
        .unwrap_or_else(|err| panic!("failed to parse JSON '{}': {err}", path.display()))
}

fn rms(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt()
}

fn diff_rms(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len(), "signal lengths must match");
    if a.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| {
            let d = f64::from(x) - f64::from(y);
            d * d
        })
        .sum();
    (sum_sq / (a.len() as f64)).sqrt()
}

fn write_stereo_f32_wav(path: &Path, left: &[f32], right: &[f32], sample_rate: u32) {
    let n = left.len().min(right.len());
    let mut interleaved = Vec::with_capacity(n * usize::from(STEREO_CH));
    for (&l, &r) in left[..n].iter().zip(&right[..n]) {
        interleaved.push(l);
        interleaved.push(r);
    }
    let file = File::create(path).expect("create stereo f32 WAV");
    let mut writer = WavWriter::new(
        file,
        sample_rate,
        STEREO_CH,
        DitherType::None,
        BitDepth::Float32,
    )
    .expect("init WavWriter");
    writer
        .write_samples(&interleaved)
        .expect("write WAV samples");
    writer.finalize().expect("finalize WAV");
}

#[test]
fn cli_single_pass_stems_preserves_sidechain_pan_return_and_pre_master_sum() {
    let tmp = tempfile::tempdir().expect("create tempdir");
    let song_on = tmp.path().join("stems_on.tona");
    let song_muted = tmp.path().join("stems_muted.tona");
    let stems_dir = tmp.path().join("stems_out");
    let stems_muted_dir = tmp.path().join("stems_muted_out");
    let master_wav = tmp.path().join("pre_master.wav");

    fs::write(&song_on, stems_sidechain_song(0.75)).expect("write stems_on.tona");
    fs::write(&song_muted, stems_sidechain_song(0.0)).expect("write stems_muted.tona");

    let stems_out = run_tona_render(&[
        song_on.to_str().expect("utf8"),
        "--stems",
        stems_dir.to_str().expect("utf8"),
        "-o",
        master_wav.to_str().expect("utf8"),
        "-s",
        "48000",
        "-b",
        "32f",
        "-d",
        "1.5",
    ]);
    assert_success(&stems_out, "tona-render --stems + master");
    let stdout = String::from_utf8_lossy(&stems_out.stdout);
    assert!(
        stdout.contains("single graph pass"),
        "expected single-pass banner in stdout:\n{stdout}"
    );

    let muted_out = run_tona_render(&[
        song_muted.to_str().expect("utf8"),
        "--stems",
        stems_muted_dir.to_str().expect("utf8"),
        "-s",
        "48000",
        "-b",
        "32f",
        "-d",
        "1.5",
    ]);
    assert_success(&muted_out, "tona-render --stems (kick muted)");

    let master_dec = decode_audio_file(&master_wav).expect("decode pre-master WAV");
    let (master_l, master_r) = master_dec.to_stereo();
    assert_eq!(master_dec.sample_rate, SR_48K);
    assert_eq!(master_l.len(), (SR_48K as usize * 3) / 2);

    let mut sum_l = vec![0.0_f32; master_l.len()];
    let mut sum_r = vec![0.0_f32; master_r.len()];
    for name in ["bass", "hat", "kick", "lead", "snare", "space"] {
        let stem_path = stems_dir.join(format!("{name}.wav"));
        assert!(
            stem_path.is_file(),
            "missing stem WAV: {}",
            stem_path.display()
        );
        assert!(stdout.contains(name), "stdout missing stem `{name}`");
        let dec = decode_audio_file(&stem_path).expect("decode stem WAV");
        assert_eq!(dec.sample_rate, SR_48K);
        let (sl, sr) = dec.to_stereo();
        assert_eq!(
            sl.len(),
            master_l.len(),
            "stem `{name}` frame count mismatch"
        );
        assert!(
            rms(&sl).max(rms(&sr)) > 1.0e-3,
            "stem `{name}` must be audible"
        );
        for i in 0..master_l.len() {
            sum_l[i] += sl[i];
            sum_r[i] += sr[i];
        }
    }

    let (snare_l, snare_r) = decode_audio_file(&stems_dir.join("snare.wav"))
        .expect("decode snare.wav")
        .to_stereo();
    assert!(rms(&snare_l) > rms(&snare_r) * 20.0, "snare must stay L");
    let (hat_l, hat_r) = decode_audio_file(&stems_dir.join("hat.wav"))
        .expect("decode hat.wav")
        .to_stereo();
    assert!(rms(&hat_r) > rms(&hat_l) * 20.0, "hat must stay R");

    let (bass_ducked_l, _) = decode_audio_file(&stems_dir.join("bass.wav"))
        .expect("decode ducked bass.wav")
        .to_stereo();
    let (bass_free_l, _) = decode_audio_file(&stems_muted_dir.join("bass.wav"))
        .expect("decode free bass.wav")
        .to_stereo();
    let attack_win = (SR_48K as usize) / 16;
    assert!(
        rms(&bass_ducked_l[..attack_win]) < rms(&bass_free_l[..attack_win]) * 0.85,
        "kick->bass sidechain ducking must be preserved in single-pass bass stem"
    );

    // Verify CLI `-o` master matches `AudioRuntime` master AND summed CLI `--stems` WAVs null
    // against the pre-master bus (`__user_master`, before the mandatory MasterBus safety limiter).
    let song_graph = compile(&stems_sidechain_song(0.75))
        .graph
        .expect("compile stems song");
    let pre_master_tap = [tonalang::stem_export::MixerChannelStem {
        channel_id: String::from("__user_master"),
        tail_node_ids: vec![String::from("__user_master")],
    }];
    let mut ref_rt = AudioRuntime::new(SR_48K_F32);
    ref_rt.load_graph(song_graph, false);
    let mut pre_master_l = Vec::new();
    let mut pre_master_r = Vec::new();
    let mut ref_master_l = Vec::new();
    let mut ref_master_r = Vec::new();
    let mut master_cb = |l: &[f32], r: &[f32]| -> Result<(), std::convert::Infallible> {
        ref_master_l.extend_from_slice(l);
        ref_master_r.extend_from_slice(r);
        Ok(())
    };
    ref_rt
        .render_mixer_stems_single_pass(
            &pre_master_tap,
            1.5,
            None,
            |_, l, r| {
                pre_master_l.extend_from_slice(l);
                pre_master_r.extend_from_slice(r);
                Ok(())
            },
            Some(&mut master_cb),
        )
        .unwrap_or_else(|never| match never {});

    let (m_err_l, m_err_r) = (
        diff_rms(&master_l, &ref_master_l),
        diff_rms(&master_r, &ref_master_r),
    );
    assert!(
        m_err_l < STEM_SUM_RMS_TOL && m_err_r < STEM_SUM_RMS_TOL,
        "CLI master WAV must match runtime master: err_l={m_err_l:.3e}, err_r={m_err_r:.3e}"
    );
    let (err_l, err_r) = (
        diff_rms(&sum_l, &pre_master_l),
        diff_rms(&sum_r, &pre_master_r),
    );
    assert!(
        err_l < STEM_SUM_RMS_TOL && err_r < STEM_SUM_RMS_TOL,
        "stems must sum cleanly to pre-master: err_l={err_l:.3e}, err_r={err_r:.3e}"
    );
}

#[test]
fn cli_analyze_json_prints_device_translation_and_writes_deserializable_report() {
    let tmp = tempfile::tempdir().expect("create tempdir");
    let song_path = tmp.path().join("analyze_song.tona");
    let out_wav = tmp.path().join("analyze_master.wav");
    let json_path = tmp
        .path()
        .join("nested")
        .join("reports")
        .join("analysis.json");
    let standalone_json = tmp.path().join("standalone_analysis.json");
    fs::write(&song_path, FOUR_BAR_REFERENCE_SONG).expect("write analyze_song.tona");

    let out = run_tona_render(&[
        song_path.to_str().expect("utf8"),
        "-o",
        out_wav.to_str().expect("utf8"),
        "-d",
        "2.0",
        "-s",
        "48000",
        "--analyze",
        "--analyze-json",
        json_path.to_str().expect("utf8"),
    ]);
    assert_success(&out, "tona-render --analyze --analyze-json");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Multi-Device Playback Translation"));
    for label in ["Studio", "Laptop", "Phone", "Earbuds"] {
        assert!(stdout.contains(label), "missing device `{label}` in stdout");
    }

    let report: AudioAnalysisReport = read_json(&json_path);
    assert_eq!(report.total_samples, SR_48K as usize * 2);
    assert!(report.integrated_lufs.is_finite());
    assert!(report.limiter_load_db.is_some());
    let dt = report
        .device_translation
        .as_ref()
        .expect("device_translation must be Some");
    let devices: Vec<PlaybackDevice> = dt.devices.iter().map(|d| d.device).collect();
    assert_eq!(devices, PlaybackDevice::EVALUATED);

    // `--analyze-json` alone (without `-a`) automatically enables retained master analysis.
    let solo_out = run_tona_render(&[
        song_path.to_str().expect("utf8"),
        "-o",
        out_wav.to_str().expect("utf8"),
        "-d",
        "1.5",
        "-s",
        "48000",
        "--analyze-json",
        standalone_json.to_str().expect("utf8"),
    ]);
    assert_success(&solo_out, "tona-render --analyze-json standalone");
    assert!(
        String::from_utf8_lossy(&solo_out.stdout).contains("Multi-Device Playback Translation")
    );
    let solo_report: AudioAnalysisReport = read_json(&standalone_json);
    assert_eq!(
        solo_report
            .device_translation
            .as_ref()
            .expect("device_translation present")
            .devices
            .len(),
        4
    );
}

#[test]
fn cli_compare_reference_auto_align_exact_offset_and_transposed_drop() {
    let tmp = tempfile::tempdir().expect("create tempdir");
    let base_song = tmp.path().join("ref_base.tona");
    let shifted_song = tmp.path().join("ref_shifted.tona");
    let base_wav = tmp.path().join("base_render.wav");
    let delayed_ref_wav = tmp.path().join("delayed_ref.wav");
    let cand_wav = tmp.path().join("cand_render.wav");
    let auto_json = tmp.path().join("cmp_out").join("auto_compare.json");
    let exact_json = tmp.path().join("cmp_out").join("exact_compare.json");
    let mismatch_json = tmp.path().join("cmp_out").join("mismatch_compare.json");

    fs::write(&base_song, FOUR_BAR_REFERENCE_SONG).expect("write ref_base.tona");
    fs::write(&shifted_song, FOUR_BAR_TRANSPOSED_SONG).expect("write ref_shifted.tona");

    let base_out = run_tona_render(&[
        base_song.to_str().expect("utf8"),
        "-o",
        base_wav.to_str().expect("utf8"),
        "-s",
        "48000",
        "-b",
        "32f",
    ]);
    assert_success(&base_out, "render base reference wav");

    let (base_l, base_r) = decode_audio_file(&base_wav)
        .expect("decode base_render.wav")
        .to_stereo();
    let pad_frames = (DELAY_SECS * f64::from(SR_48K)).round() as usize;
    let mut ref_l = vec![0.0_f32; pad_frames];
    let mut ref_r = vec![0.0_f32; pad_frames];
    ref_l.extend_from_slice(&base_l);
    ref_r.extend_from_slice(&base_r);
    write_stereo_f32_wav(&delayed_ref_wav, &ref_l, &ref_r, SR_48K);

    let auto_out = run_tona_render(&[
        base_song.to_str().expect("utf8"),
        "-o",
        cand_wav.to_str().expect("utf8"),
        "-s",
        "48000",
        "--compare-reference",
        delayed_ref_wav.to_str().expect("utf8"),
        "--auto-align",
        "--compare-json",
        auto_json.to_str().expect("utf8"),
    ]);
    assert_success(&auto_out, "tona-render --compare-reference --auto-align");
    let auto_stdout = String::from_utf8_lossy(&auto_out.stdout);
    assert!(auto_stdout.contains("# Reference Audio Comparison Report"));
    assert!(auto_stdout.contains("### Suggested SxS Listening Windows"));

    let auto_report: ReferenceComparisonReport = read_json(&auto_json);
    assert!(
        (auto_report.applied_ref_offset_secs - DELAY_SECS).abs() < 0.08,
        "auto-align must locate ~{DELAY_SECS}s delay, got {:.4}s",
        auto_report.applied_ref_offset_secs
    );
    assert!(
        auto_report.stem_comparison.overall_score_100 > 98.0,
        "self-comparison score must exceed 98.0, got {:.2}",
        auto_report.stem_comparison.overall_score_100
    );
    assert_ne!(
        auto_report.stem_comparison.suggested_sxs_windows.len(),
        0,
        "suggested_sxs_windows must be non-empty"
    );
    assert!(auto_report.stem_comparison.bars_compared >= 4);

    let exact_out = run_tona_render(&[
        base_song.to_str().expect("utf8"),
        "-o",
        cand_wav.to_str().expect("utf8"),
        "-s",
        "48000",
        "--compare-reference",
        delayed_ref_wav.to_str().expect("utf8"),
        "--reference-offset",
        "0.75",
        "--compare-json",
        exact_json.to_str().expect("utf8"),
    ]);
    assert_success(&exact_out, "tona-render --reference-offset 0.75");
    let exact_report: ReferenceComparisonReport = read_json(&exact_json);
    assert!((exact_report.applied_ref_offset_secs - DELAY_SECS).abs() < 1.0e-6);
    assert!(exact_report.stem_comparison.overall_score_100 > 98.0);

    let mismatch_out = run_tona_render(&[
        shifted_song.to_str().expect("utf8"),
        "-o",
        cand_wav.to_str().expect("utf8"),
        "-s",
        "48000",
        "--compare-reference",
        delayed_ref_wav.to_str().expect("utf8"),
        "--auto-align",
        "--compare-json",
        mismatch_json.to_str().expect("utf8"),
    ]);
    assert_success(&mismatch_out, "tona-render transposed comparison");
    let mismatch_report: ReferenceComparisonReport = read_json(&mismatch_json);
    assert!(
        mismatch_report.stem_comparison.overall_score_100 < 80.0
            && mismatch_report.stem_comparison.overall_score_100 + 15.0
                < auto_report.stem_comparison.overall_score_100,
        "transposed song must drop score sharply: mismatch={:.2} vs self={:.2}",
        mismatch_report.stem_comparison.overall_score_100,
        auto_report.stem_comparison.overall_score_100
    );
}

#[test]
fn cli_streaming_chapter_window_and_video_export_match_expected_output() {
    let tmp = tempfile::tempdir().expect("create tempdir");
    let song_path = tmp.path().join("window_song.tona");
    let window_wav = tmp.path().join("window_4_8.wav");
    fs::write(&song_path, FOUR_BAR_REFERENCE_SONG).expect("write window_song.tona");

    let win_out = run_tona_render(&[
        song_path.to_str().expect("utf8"),
        "--start-beat",
        "4",
        "--end-beat",
        "8",
        "--warm-tail-beats",
        "4",
        "-s",
        "48000",
        "-b",
        "32f",
        "-o",
        window_wav.to_str().expect("utf8"),
    ]);
    assert_success(&win_out, "tona-render streaming beat window");

    let dec = decode_audio_file(&window_wav).expect("decode window_4_8.wav");
    assert_eq!(dec.sample_rate, SR_48K);
    assert_eq!(dec.channel_count(), 2);
    let (win_l, win_r) = dec.to_stereo();
    assert_eq!(win_l.len(), SR_48K as usize * 2);
    assert!(rms(&win_l) > 0.02 && rms(&win_r) > 0.02);
    assert!(win_l.iter().chain(&win_r).all(|s| s.is_finite()));

    let graph = compile(FOUR_BAR_REFERENCE_SONG)
        .graph
        .expect("compile FOUR_BAR_REFERENCE_SONG");
    let mut rt = AudioRuntime::new(SR_48K_F32);
    rt.load_graph(graph, false);
    let (ref_l, ref_r) = rt.render_offline_window(4.0, 8.0, 4.0);
    assert!(
        diff_rms(&win_l, &ref_l) < WINDOW_PARITY_RMS_TOL
            && diff_rms(&win_r, &ref_r) < WINDOW_PARITY_RMS_TOL,
        "streaming CLI beat window must match render_offline_window sample-for-sample"
    );

    let vid_wav = tmp.path().join("vid_audio.wav");
    let vid_y4m = tmp.path().join("vid_stream.y4m");
    let vid_out = run_tona_render(&[
        song_path.to_str().expect("utf8"),
        "-o",
        vid_wav.to_str().expect("utf8"),
        "--video",
        vid_y4m.to_str().expect("utf8"),
        "--video-resolution",
        "64x36",
        "--video-fps",
        "10",
        "-d",
        "0.3",
        "-s",
        "48000",
    ]);
    assert_success(&vid_out, "tona-render streaming --video .y4m");
    let y4m_bytes = fs::read(&vid_y4m).expect("read vid_stream.y4m");
    assert!(y4m_bytes.starts_with(b"YUV4MPEG2 W64 H36 F10:1"));
    let vid_audio = decode_audio_file(&vid_wav).expect("decode vid_audio.wav");
    assert_eq!(vid_audio.frame_count(), (SR_48K as usize * 3) / 10);
}

#[test]
fn cli_rejects_invalid_flag_combinations_and_missing_reference_loudly() {
    let tmp = tempfile::tempdir().expect("create tempdir");
    let song_path = tmp.path().join("guard_song.tona");
    let dummy_ref = tmp.path().join("dummy_ref.wav");
    let orphan_json = tmp.path().join("should_not_exist.json");
    let blocked_parent_file = tmp.path().join("not_a_dir");
    let blocked_json = blocked_parent_file.join("analysis.json");
    let out_wav = tmp.path().join("guard_out.wav");

    fs::write(&song_path, FOUR_BAR_REFERENCE_SONG).expect("write guard_song.tona");
    write_stereo_f32_wav(&dummy_ref, &[0.0; 256], &[0.0; 256], SR_48K);
    fs::write(&blocked_parent_file, "blocker").expect("write blocker file");

    let help_out = run_tona_render(&["--help"]);
    assert_success(&help_out, "tona-render --help");
    let help_stdout = String::from_utf8_lossy(&help_out.stdout);
    for flag in [
        "--analyze-json",
        "--compare-reference",
        "--reference-offset",
        "--auto-align",
        "--compare-json",
    ] {
        assert!(help_stdout.contains(flag), "--help missing `{flag}`");
    }

    let song_str = song_path.to_str().expect("utf8");
    let ref_str = dummy_ref.to_str().expect("utf8");
    let orphan_str = orphan_json.to_str().expect("utf8");
    for (label, args, expected_stderr) in [
        (
            "--compare-json without --compare-reference",
            vec![song_str, "--compare-json", orphan_str],
            "--compare-reference",
        ),
        (
            "--reference-offset without --compare-reference",
            vec![song_str, "--reference-offset", "1.0"],
            "--compare-reference",
        ),
        (
            "--auto-align without --compare-reference",
            vec![song_str, "--auto-align"],
            "--compare-reference",
        ),
        (
            "--auto-align combined with --reference-offset",
            vec![
                song_str,
                "--compare-reference",
                ref_str,
                "--auto-align",
                "--reference-offset",
                "1.0",
            ],
            "Cannot combine --auto-align with --reference-offset",
        ),
        (
            "--compare-reference followed by another flag",
            vec![song_str, "--compare-reference", "--analyze"],
            "Error: Missing argument for --compare-reference",
        ),
        (
            "--analyze-json followed by another flag",
            vec![song_str, "--analyze-json", "--analyze"],
            "Error: Missing argument for --analyze-json",
        ),
        (
            "--compare-json followed by short flag",
            vec![song_str, "--compare-json", "-a"],
            "Error: Missing argument for --compare-json",
        ),
        (
            "negative --reference-offset",
            vec![
                song_str,
                "--compare-reference",
                ref_str,
                "--reference-offset",
                "-1.0",
            ],
            "Error: Invalid --reference-offset",
        ),
        (
            "missing reference audio file",
            vec![
                song_str,
                "--compare-reference",
                "/nonexistent/path/missing_reference_file.wav",
            ],
            "Reference audio file",
        ),
    ] {
        let out = run_tona_render(&args);
        assert!(!out.status.success(), "{label} must exit non-zero");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(expected_stderr),
            "{label}: expected `{expected_stderr}` in stderr:\n{stderr}"
        );
    }
    assert!(!orphan_json.exists());

    let bad_json_out = run_tona_render(&[
        song_str,
        "-o",
        out_wav.to_str().expect("utf8"),
        "-d",
        "0.25",
        "--analyze-json",
        blocked_json.to_str().expect("utf8"),
    ]);
    assert!(!bad_json_out.status.success());
    assert!(String::from_utf8_lossy(&bad_json_out.stderr).contains("Error during audio analysis"));
}
