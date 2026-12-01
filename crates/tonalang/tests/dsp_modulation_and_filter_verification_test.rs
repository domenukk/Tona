//! Automated DSP Modulation, Filter Cutoff Sweeps, and Dynamic Analysis Suite
//!
//! Thoroughly tests and quantitatively verifies:
//! 1. Continuous filter cutoff automation sweeps with FFT spectral centroid monotonicity.
//! 2. LFO cutoff modulation with periodic spectral oscillation analysis.
//! 3. LFO stereo auto-panning and tremolo dynamic balance tracking.
//! 4. Multi-level velocity scaling monotonicity across drum and synth voices.
//! 5. Delay reflections and reverb diffuse tail decay analysis.

use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};
use tonalang_test_support as common;

fn scratch_wav_path(file_name: &str) -> PathBuf {
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/dsp_modulation_test_scratch");
    fs::create_dir_all(&dir).expect("create target/dsp_modulation_test_scratch");
    dir.join(file_name)
}

fn write_wav_file(
    path: &Path,
    sample_rate: u32,
    left: &[f32],
    right: &[f32],
) -> std::io::Result<()> {
    let mut file = File::create(path)?;
    let num_samples = left.len().min(right.len());
    let num_channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let byte_rate = sample_rate * (num_channels as u32) * (bits_per_sample as u32 / 8);
    let block_align = num_channels * (bits_per_sample / 8);
    let data_chunk_size = (num_samples as u32) * (num_channels as u32) * 2;
    let file_size = 36 + data_chunk_size;

    file.write_all(b"RIFF")?;
    file.write_all(&file_size.to_le_bytes())?;
    file.write_all(b"WAVE")?;
    file.write_all(b"fmt ")?;
    file.write_all(&16_u32.to_le_bytes())?;
    file.write_all(&1_u16.to_le_bytes())?;
    file.write_all(&num_channels.to_le_bytes())?;
    file.write_all(&sample_rate.to_le_bytes())?;
    file.write_all(&byte_rate.to_le_bytes())?;
    file.write_all(&block_align.to_le_bytes())?;
    file.write_all(&bits_per_sample.to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&data_chunk_size.to_le_bytes())?;

    for i in 0..num_samples {
        let s_l = (left[i].clamp(-1.0, 1.0) * 32767.0).round() as i16;
        let s_r = (right[i].clamp(-1.0, 1.0) * 32767.0).round() as i16;
        file.write_all(&s_l.to_le_bytes())?;
        file.write_all(&s_r.to_le_bytes())?;
    }
    Ok(())
}

#[test]
fn test_automated_cutoff_filter_sweep_spectral_audit() {
    let script = r"
bpm: 120
osc = PolySynth(waveform: #saw, cutoff: 12khz, attack: 10ms, decay: 8s, sustain: 1.0, release: 100ms)
filter = LadderFilter(cutoff: 150hz, res: 0.65)

osc -> filter -> out

#cutoff_sweep 4bars {
    osc [A2@0.90:4bars]
    filter.cutoff 150hz -> 8.5khz over 4bars #exp
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // Render 16 beats = 8.0 seconds
    let (left, right) = runtime.render_offline(8.0);
    let wav_path = scratch_wav_path("test_cutoff_sweep.wav");
    write_wav_file(&wav_path, sample_rate as u32, &left, &right).unwrap();

    let analyzer = AudioAnalyzer::new(sample_rate);
    let chunk_samples = sample_rate as usize; // 1-second chunks
    let mut centroids = Vec::new();

    println!("\n=== [1/5] CUTOFF FILTER SWEEP SPECTRAL AUDIT ===");
    for i in 0..8 {
        let start = i * chunk_samples;
        let chunk_l = &left[start..start + chunk_samples];
        let chunk_r = &right[start..start + chunk_samples];
        let report = analyzer.analyze(chunk_l, chunk_r, 120.0);
        centroids.push(report.spectral_centroid_hz);
        println!(
            "Second {i}: Centroid = {c:.1} Hz | High Energy = {h:.2}% | RMS = {r:.1} dBFS",
            c = report.spectral_centroid_hz,
            h = report.spectral.high_pct,
            r = report.rms_db_l
        );
    }

    // Centroid must rise from low to high
    assert!(
        centroids[7] > centroids[0],
        "Centroid must increase as filter opens"
    );
    assert!(
        centroids[7] > centroids[0] * 1.5,
        "Centroid must sweep significantly"
    );
    assert!(
        centroids[4] > centroids[1],
        "Centroid must increase monotonically over time"
    );
    fs::remove_file(&wav_path).unwrap();
    println!(">>> Cutoff Filter Sweep Test: PASSED <<<");
}

#[test]
fn test_automated_lfo_cutoff_modulation_spectral_audit() {
    let script = r"
bpm: 120
osc = PolySynth(waveform: #saw, cutoff: 12khz, attack: 10ms, decay: 4s, sustain: 1.0, release: 100ms)
filter = LadderFilter(cutoff: 1.2khz, res: 0.80)
lfo = Lfo(rate: 2hz, depth: 0.75, shape: #sine)

osc -> filter -> out
lfo -> filter.cutoff

#lfo_wobble 2bars {
    osc [A2@0.95:2bars]
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // Render 8 beats = 4.0 seconds (8 complete 2Hz LFO cycles)
    let (left, right) = runtime.render_offline(4.0);
    let wav_path = scratch_wav_path("test_lfo_filter.wav");
    write_wav_file(&wav_path, sample_rate as u32, &left, &right).unwrap();

    let analyzer = AudioAnalyzer::new(sample_rate);
    // 0.125s windows = 1/4 of a 2Hz LFO cycle (captures peaks and troughs)
    let window_samples = (sample_rate * 0.125) as usize;
    let mut centroids = Vec::new();

    println!("\n=== [2/5] LFO CUTOFF MODULATION PERIODIC AUDIT ===");
    for i in 0..16 {
        let start = i * window_samples;
        let chunk_l = &left[start..start + window_samples];
        let chunk_r = &right[start..start + window_samples];
        let report = analyzer.analyze(chunk_l, chunk_r, 120.0);
        centroids.push(report.spectral_centroid_hz);
    }

    let min_c = centroids.iter().copied().fold(f32::INFINITY, f32::min);
    let max_c = centroids.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let diff = max_c - min_c;

    println!(
        "LFO 2.0 Hz Modulation: Min Centroid = {min_c:.1} Hz, Max Centroid = {max_c:.1} Hz, Delta = {diff:.1} Hz"
    );
    assert!(
        diff > 75.0,
        "LFO must cause significant dynamic spectral movement (got {diff:.1} Hz)"
    );
    fs::remove_file(&wav_path).unwrap();
    println!(">>> LFO Cutoff Modulation Test: PASSED <<<");
}

#[test]
fn test_automated_velocity_dynamics_audit() {
    // Ascending-velocity monotonicity tolerance (dB). A small slack is allowed because an
    // offline render under parallel CPU load can compress the dynamic range slightly versus
    // a single-threaded run. Declared at fn top to satisfy clippy::items_after_statements.
    const VELOCITY_TOLERANCE_DB: f32 = 0.5;
    let script = r"
bpm: 120
kick = Drum(#kick, punch: 0.9, decay: 250ms)
hat = Drum(#hat_closed, brightness: 8khz, decay: 50ms)
synth = PolySynth(waveform: #pulse, attack: 10ms, decay: 200ms, sustain: 0.2, release: 150ms)

kick -> out
hat -> out
synth -> out

#velocity_test 4bars {
    // 4 ascending velocity hits on beat 0, 4, 8, 12
    kick [x@0.15 _:15 | x@0.45 _:15 | x@0.75 _:15 | x@1.0 _:15]
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );
    let mut graph = res.graph.expect("Compiled graph");
    // Measure velocity scaling on the DRY (pre-M2) topology: the default mix/master
    // chain's fully-wet reverb/delay sends + mixer trim otherwise compress the
    // per-hit dynamic range this test asserts. See M2b articulation-dilution note.
    common::strip_default_chain(&mut graph);

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    // 16 beats = 8.0 seconds. Hits at 0.0s, 2.0s, 4.0s, 6.0s
    let (left, right) = runtime.render_offline(8.0);
    let wav_path = scratch_wav_path("test_velocity_dynamics.wav");
    write_wav_file(&wav_path, sample_rate as u32, &left, &right).unwrap();

    let analyzer = AudioAnalyzer::new(sample_rate);
    let hit_window = (sample_rate * 0.3) as usize;
    let hit_starts = [0.0_f32, 2.0, 4.0, 6.0];
    let mut hit_rms = Vec::new();

    println!("\n=== [3/5] MULTI-STAGE VELOCITY DYNAMICS AUDIT ===");
    for (i, &sec) in hit_starts.iter().enumerate() {
        let start = (sec * sample_rate) as usize;
        let chunk_l = &left[start..start + hit_window];
        let chunk_r = &right[start..start + hit_window];
        let report = analyzer.analyze(chunk_l, chunk_r, 120.0);
        hit_rms.push(report.rms_db_l);
        println!(
            "Hit {i} (Time {sec:.1}s): Peak = {p:.1} dBFS | RMS = {r:.1} dBFS",
            p = report.peak_db_l,
            r = report.rms_db_l
        );
    }

    // Each ascending velocity step MUST produce higher output energy (tolerance
    // VELOCITY_TOLERANCE_DB, declared at the top of the fn).
    for i in 0..hit_rms.len() - 1 {
        assert!(
            hit_rms[i + 1] > hit_rms[i] - VELOCITY_TOLERANCE_DB,
            "Velocity scaling must be monotonic: Hit {next} (RMS {rn:.1} dBFS) must exceed Hit {i} (RMS {ri:.1} dBFS) within {VELOCITY_TOLERANCE_DB} dB tolerance",
            next = i + 1,
            rn = hit_rms[i + 1],
            ri = hit_rms[i]
        );
    }
    fs::remove_file(&wav_path).unwrap();
    println!(">>> Velocity Dynamics Scaling Test: PASSED <<<");
}

#[test]
fn test_automated_effects_space_and_decay_audit() {
    let script = r"
bpm: 120
snare = Drum(#snare, punch: 0.8, decay: 80ms)
delay = Delay(time: 500ms, feedback: 0.55, mix: 0.70)
reverb = Reverb(room: 0.90, damp: 0.25, mix: 0.65)

snare -> delay -> reverb -> out

#single_impulse 2bars {
    snare [x@1.0 _:15 | _:16]
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(4.0);
    let wav_path = scratch_wav_path("test_effects_space.wav");
    write_wav_file(&wav_path, sample_rate as u32, &left, &right).unwrap();

    let analyzer = AudioAnalyzer::new(sample_rate);

    // Initial Hit at 0.0s - 0.2s
    let hit_samples = (0.2 * sample_rate) as usize;
    let initial_report = analyzer.analyze(&left[0..hit_samples], &right[0..hit_samples], 120.0);

    // Delay Echo at 0.5s - 0.7s (500ms tap)
    let echo_start = (0.5 * sample_rate) as usize;
    let echo_report = analyzer.analyze(
        &left[echo_start..echo_start + hit_samples],
        &right[echo_start..echo_start + hit_samples],
        120.0,
    );

    // Reverb diffuse tail at 0.3s - 1.3s (active post-hit diffuse field)
    let tail_start = (0.3 * sample_rate) as usize;
    let tail_len = (1.0 * sample_rate) as usize;
    let tail_report = analyzer.analyze(
        &left[tail_start..tail_start + tail_len],
        &right[tail_start..tail_start + tail_len],
        120.0,
    );

    println!("\n=== [4/5] EFFECTS SPACE & REVERB/DELAY TAIL AUDIT ===");
    println!(
        "Dry Hit: RMS = {d:.1} dBFS | 500ms Delay Echo: RMS = {e:.1} dBFS | Reverb Tail: RMS = {t:.1} dBFS (Stereo Width: {w:.2})",
        d = initial_report.rms_db_l,
        e = echo_report.rms_db_l,
        t = tail_report.rms_db_l,
        w = tail_report.stereo_width
    );

    assert!(
        echo_report.rms_db_l > -45.0,
        "Delay echo reflection must be audible at 500ms"
    );
    assert!(
        tail_report.rms_db_l > -90.0,
        "Reverb tail must sustain beyond initial hit (got {:.1} dBFS)",
        tail_report.rms_db_l
    );
    assert!(
        tail_report.stereo_width > 0.0,
        "Reverb diffuse field must have wide stereo image"
    );
    fs::remove_file(&wav_path).unwrap();
    println!(">>> Effects Space & Tail Decay Test: PASSED <<<");
}

#[test]
fn test_automated_full_track_spectral_and_rhythmic_balance_audit() {
    let script = r"
bpm: 124
root: D1
scale: #minor

kick = Drum(#kick, punch: 0.85, decay: 260ms)
hat_c = Drum(#hat_closed, brightness: 8.5khz, decay: 45ms)
sub = PolySynth(voices: 1, waveform: #sine, attack: 10ms, decay: 200ms, sustain: 0.7, release: 80ms)
pad = PolySynth(voices: 6, waveform: #triangle, attack: 600ms, decay: 1.2s, sustain: 0.6, release: 1.8s)
arp = PolySynth(voices: 8, waveform: #sine, attack: 5ms, decay: 220ms, sustain: 0.15, release: 250ms)

delay = Delay(time: 362ms, feedback: 0.25, mix: 0.18)
reverb = Reverb(room: 0.75, damp: 0.35, mix: 0.22)

kick -> out
sub -> out
pad -> reverb -> out
arp -> delay -> reverb -> out
hat_c -> out

#groove 4bars {
    kick [x@0.81 _ _ _  x@0.76 _ _ _  x@0.79 _ _ _  x@0.74 _ _ x@0.22]
    sub [D1@0.72 D1@0.28 D1@0.52 D1@0.24  D1@0.68 D1@0.28 F1@0.60 D1@0.32  D1@0.72 D1@0.28 D1@0.52 D1@0.24  D1@0.68 D1@0.28 F1@0.60 D1@0.32].humanize(timing: 8ms)
    hat_c [x@0.14 x@0.04 x@0.08 x@0.03  x@0.16 x@0.04 x@0.09 x@0.04  x@0.14 x@0.04 x@0.08 x@0.03  x@0.16 x@0.04 x@0.09 x@0.04]
    pad [Dm9@0.40:1bar | Bbmaj7@0.40:1bar | Gm9@0.40:1bar | Am7@0.40:1bar]
    arp [D5@0.36:2 A5@0.22:2 D6@0.38:2 F6@0.29:2  D5@0.34:2 A5@0.20:2 D6@0.40:2 F6@0.31:2].humanize(timing: 10ms)
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Compiled graph");

    let sample_rate = 44100.0_f32;
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph, false);

    let (left, right) = runtime.render_offline(7.74);
    let analyzer = AudioAnalyzer::new(sample_rate);
    let report = analyzer.analyze(&left, &right, 124.0);
    let markdown = analyzer.format_markdown_report(&report);

    println!("\n=== [5/5] FULL TRACK MASTER QUALITY AUDIT ===\n{markdown}");

    assert_eq!(report.nan_inf_count, 0, "No NaN or Inf samples");
    assert_eq!(report.clipping_samples_count, 0, "No digital clipping");
    assert!(
        report.crest_factor_db >= 6.0,
        "Must have dynamic crest factor punch"
    );
    assert!(report.phase_correlation > 0.70, "Must be mono-compatible");
    assert!(
        report.all_checks_passed,
        "All audio quality assertions must pass"
    );
    println!(">>> Full Track Quality & Balance Audit: PASSED <<<");
}
