//! Integration and `Gate R` verification suite for `ML.77`:
//! - `WasmModularGraph` / `WasmAudioEngine` modular DSP graph SDK (`spawn_node`, `despawn_node`,
//!   `connect_nodes`, `set_master_output`, `set_node_parameter`, `note_on` / `note_off`,
//!   `render_planar_block`, `render_interleaved_block`, `total_latency_samples`, `reset`).
//! - `tonalang` WASM interpreter SDK (`validate_tona_script_json`, `format_tona_script_wasm`,
//!   `format_tona_script_fix_wasm`, `scrub_tona_value_in_source_wasm`, `WasmAudioRuntime`
//!   bar-quantized hot-reload + LKG retention, `render_tona_script_offline_wav16_wasm`, `encode_flac`).
//! - Canonical zero-diagnostic verification of `examples/web_embedding/tona_live_embed/starter_patch.tona`.

use std::{
    f64::consts::PI,
    fs,
    path::{Path, PathBuf},
};

use tonalang::{compile_file, format_script};
use tonband_wasm::{
    WasmAudioEngine, WasmAudioRuntime, WasmCompileValidationReport, WasmModularGraph, encode_flac,
    format_tona_script_fix_wasm, format_tona_script_wasm, render_tona_script_offline_wav16_wasm,
    scrub_tona_value_in_source_wasm, validate_tona_script_json,
};

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const BLOCK_FRAMES: usize = 128;
const CENTROID_FFT_LEN: usize = 4_096;
const STARTER_PATCH_REL_PATH: &str = "examples/web_embedding/tona_live_embed/starter_patch.tona";

const NODE_SYNTH: u32 = 1;
const NODE_FILTER: u32 = 2;
const NODE_REVERB: u32 = 3;
const NODE_MASTER: u32 = 4;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root above crates/tonband-wasm")
        .to_path_buf()
}

fn stereo_rms_and_peak(left: &[f32], right: &[f32]) -> (f32, f32) {
    let frames = left.len().min(right.len());
    assert!(frames > 0, "expected non-empty audio buffers");
    let mut sum_sq = 0.0_f64;
    let mut peak = 0.0_f32;
    for i in 0..frames {
        let l = left[i];
        let r = right[i];
        assert!(
            l.is_finite() && r.is_finite(),
            "non-finite PCM sample at frame {i}: ({l}, {r})"
        );
        peak = peak.max(l.abs()).max(r.abs());
        sum_sq += f64::midpoint(f64::from(l) * f64::from(l), f64::from(r) * f64::from(r));
    }
    (((sum_sq / (frames as f64)).sqrt()) as f32, peak)
}

fn max_second_difference(samples: &[f32]) -> f32 {
    samples
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max)
}

/// Computes the Hann-windowed DFT magnitude spectral centroid in Hz over `samples[..n]`.
fn compute_spectral_centroid_hz(samples: &[f32], sample_rate_hz: f32) -> f64 {
    let n = samples.len().min(CENTROID_FFT_LEN);
    assert!(n >= 512, "need at least 512 samples for spectral centroid");
    let mut windowed = vec![0.0_f64; n];
    for (i, &s) in samples.iter().take(n).enumerate() {
        let w = 0.5 * (1.0 - ((2.0 * PI * (i as f64)) / ((n - 1) as f64)).cos());
        windowed[i] = f64::from(s) * w;
    }

    let max_bin = n / 2;
    let mut weighted_freq_sum = 0.0_f64;
    let mut mag_sum = 0.0_f64;
    // Evaluate every 2nd DFT bin up to 12 kHz for crisp, exact spectral centroid comparison.
    let top_bin =
        (((12_000.0 / f64::from(sample_rate_hz)) * (n as f64)).ceil() as usize).clamp(16, max_bin);
    for bin in (1..=top_bin).step_by(2) {
        let omega = (2.0 * PI * (bin as f64)) / (n as f64);
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        for (t, &x) in windowed.iter().enumerate() {
            let angle = omega * (t as f64);
            re += x * angle.cos();
            im -= x * angle.sin();
        }
        let mag = re.hypot(im);
        let freq_hz = (bin as f64) * f64::from(sample_rate_hz) / (n as f64);
        weighted_freq_sum += freq_hz * mag;
        mag_sum += mag;
    }
    assert!(mag_sum > 1e-9, "signal had zero spectral magnitude");
    weighted_freq_sum / mag_sum
}

#[test]
fn test_wasm_modular_graph_lifecycle_midi_and_planar_rendering() {
    let mut graph = WasmModularGraph::new(SAMPLE_RATE_HZ);
    let alias_engine = WasmAudioEngine::new(SAMPLE_RATE_HZ);
    assert_eq!(alias_engine.node_count(), 0);

    assert!(
        graph.spawn_node(99, "UnknownQuantumOscillator").is_err(),
        "unknown module must be rejected"
    );
    assert!(
        graph.spawn_node(99, "   ").is_err(),
        "empty module name must be rejected"
    );
    assert_eq!(graph.node_count(), 0);

    assert_eq!(graph.spawn_node(NODE_SYNTH, "PolySynth"), Ok(true));
    assert_eq!(graph.spawn_node(NODE_FILTER, "ZdfFilter"), Ok(true));
    assert_eq!(graph.spawn_node(NODE_REVERB, "Reverb"), Ok(true));
    assert_eq!(graph.spawn_node(NODE_MASTER, "MasterBus"), Ok(true));
    assert_eq!(graph.node_count(), 4);

    assert!(
        graph
            .connect_nodes(NODE_SYNTH, "nonexistent_out", NODE_FILTER, "in")
            .is_err(),
        "unknown output port must be rejected"
    );
    assert!(
        graph.connect_nodes(777, "out", NODE_FILTER, "in").is_err(),
        "unspawned source node must be rejected"
    );
    assert!(!graph.set_master_output(777));

    assert_eq!(
        graph.connect_nodes(NODE_SYNTH, "out", NODE_FILTER, "in"),
        Ok(true)
    );
    assert_eq!(
        graph.connect_nodes(NODE_FILTER, "out", NODE_REVERB, "in"),
        Ok(true)
    );
    assert_eq!(
        graph.connect_nodes(NODE_REVERB, "out", NODE_MASTER, "in"),
        Ok(true)
    );
    assert!(graph.set_master_output(NODE_MASTER));

    // Non-finite and unknown parameters must be rejected cleanly.
    assert!(!graph.set_node_parameter(NODE_FILTER, "cutoff", f32::NAN));
    assert!(!graph.set_node_parameter(NODE_FILTER, "cutoff", f32::INFINITY));
    assert!(!graph.set_node_parameter(NODE_FILTER, "cutoff", f32::NEG_INFINITY));
    assert!(!graph.set_node_parameter(777, "cutoff", 1_000.0));
    assert!(!graph.set_node_parameter(NODE_FILTER, "not_a_real_param", 0.5));

    assert!(graph.set_node_parameter(NODE_SYNTH, "cutoff", 16_000.0));
    assert!(graph.set_node_parameter(NODE_FILTER, "cutoff", 3_200.0));
    assert!(graph.set_node_parameter(NODE_FILTER, "resonance", 0.30));
    assert!(graph.set_node_parameter(NODE_REVERB, "mix", 0.22));
    graph.set_tempo(126.0);

    // Reject invalid MIDI notes (> 127) and NaN velocity.
    assert!(!graph.note_on(NODE_SYNTH, 0, 128, 0.8, 0));
    assert!(!graph.note_on(NODE_SYNTH, 0, 60, f32::NAN, 0));
    assert!(!graph.note_on(777, 0, 60, 0.8, 0));

    // Trigger a C-minor triad across sample-accurate offsets.
    assert!(graph.note_on(NODE_SYNTH, 0, 60, 0.85, 0));
    assert!(graph.note_on(NODE_SYNTH, 0, 63, 0.82, 16));
    assert!(graph.note_on(NODE_SYNTH, 0, 67, 0.80, 32));

    let total_frames = BLOCK_FRAMES * 32;
    let mut all_left = Vec::with_capacity(total_frames);
    let mut all_right = Vec::with_capacity(total_frames);
    let mut block_l = vec![0.0_f32; BLOCK_FRAMES];
    let mut block_r = vec![0.0_f32; BLOCK_FRAMES];
    let mut max_reported_peak_l = 0.0_f32;
    let mut max_reported_peak_r = 0.0_f32;

    for _ in 0..32 {
        let written = graph.render_planar_block(&mut block_l, &mut block_r);
        assert_eq!(written, BLOCK_FRAMES);
        max_reported_peak_l = max_reported_peak_l.max(graph.peak_left());
        max_reported_peak_r = max_reported_peak_r.max(graph.peak_right());
        all_left.extend_from_slice(&block_l);
        all_right.extend_from_slice(&block_r);
    }

    let (rms, peak) = stereo_rms_and_peak(&all_left, &all_right);
    assert!(
        rms > 0.01,
        "expected planar render RMS > 0.01, got {rms:.5}"
    );
    assert!(
        peak > 0.05,
        "expected planar render peak > 0.05, got {peak:.5}"
    );
    assert!(max_reported_peak_l > 0.05 && max_reported_peak_r > 0.05);

    let interleaved = graph.render_interleaved_block(BLOCK_FRAMES);
    assert_eq!(interleaved.len(), BLOCK_FRAMES * 2);
    let interleaved_peak = interleaved
        .iter()
        .copied()
        .map(f32::abs)
        .fold(0.0_f32, f32::max);
    assert!(
        interleaved_peak > 0.05,
        "expected interleaved render peak > 0.05, got {interleaved_peak:.5}"
    );

    assert!(graph.note_off(NODE_SYNTH, 0, 60, 0));
    assert!(graph.note_off(NODE_SYNTH, 0, 63, 0));
    assert!(graph.note_off(NODE_SYNTH, 0, 67, 0));

    // Pausing transport must silence planar block output cleanly.
    graph.set_playing(false);
    let paused_frames = graph.render_planar_block(&mut block_l, &mut block_r);
    assert_eq!(paused_frames, BLOCK_FRAMES);
    assert!(block_l.iter().all(|&s| s == 0.0));
    assert!(block_r.iter().all(|&s| s == 0.0));
    graph.set_playing(true);

    assert!(graph.despawn_node(NODE_REVERB));
    assert!(!graph.despawn_node(NODE_REVERB));
    assert_eq!(graph.node_count(), 3);
}

#[test]
fn test_wasm_modular_graph_cutoff_sweep_spectral_centroid_and_click_free() {
    let mut graph = WasmModularGraph::new(SAMPLE_RATE_HZ);
    assert_eq!(graph.spawn_node(NODE_SYNTH, "PolySynth"), Ok(true));
    assert_eq!(graph.spawn_node(NODE_FILTER, "ZdfFilter"), Ok(true));
    assert_eq!(graph.spawn_node(NODE_MASTER, "MasterBus"), Ok(true));
    assert_eq!(
        graph.connect_nodes(NODE_SYNTH, "out", NODE_FILTER, "in"),
        Ok(true)
    );
    assert_eq!(
        graph.connect_nodes(NODE_FILTER, "out", NODE_MASTER, "in"),
        Ok(true)
    );
    assert!(graph.set_master_output(NODE_MASTER));
    assert!(graph.set_node_parameter(NODE_SYNTH, "cutoff", 18_000.0));
    assert!(graph.set_node_parameter(NODE_FILTER, "resonance", 0.20));

    // Pass 1: Low cutoff (280 Hz).
    assert!(graph.set_node_parameter(NODE_FILTER, "cutoff", 280.0));
    assert!(graph.note_on(NODE_SYNTH, 0, 48, 0.90, 0));
    assert!(graph.note_on(NODE_SYNTH, 0, 55, 0.85, 0));
    let mut low_l = vec![0.0_f32; CENTROID_FFT_LEN];
    let mut low_r = vec![0.0_f32; CENTROID_FFT_LEN];
    assert_eq!(
        graph.render_planar_block(&mut low_l, &mut low_r),
        CENTROID_FFT_LEN
    );
    let low_cutoff_centroid = compute_spectral_centroid_hz(&low_l, SAMPLE_RATE_HZ);

    // Pass 2: High cutoff (7,200 Hz) from an identical reset state.
    graph.reset();
    assert!(graph.set_node_parameter(NODE_FILTER, "cutoff", 7_200.0));
    assert!(graph.note_on(NODE_SYNTH, 0, 48, 0.90, 0));
    assert!(graph.note_on(NODE_SYNTH, 0, 55, 0.85, 0));
    let mut high_l = vec![0.0_f32; CENTROID_FFT_LEN];
    let mut high_r = vec![0.0_f32; CENTROID_FFT_LEN];
    assert_eq!(
        graph.render_planar_block(&mut high_l, &mut high_r),
        CENTROID_FFT_LEN
    );
    let high_cutoff_centroid = compute_spectral_centroid_hz(&high_l, SAMPLE_RATE_HZ);

    assert!(
        high_cutoff_centroid > low_cutoff_centroid * 1.5,
        "expected high cutoff spectral centroid ({high_cutoff_centroid:.1} Hz) > 1.5x low cutoff ({low_cutoff_centroid:.1} Hz)"
    );

    // Continuous live cutoff sweep across 32 blocks must remain click-free.
    let mut sweep_l = Vec::with_capacity(BLOCK_FRAMES * 32);
    let mut sweep_r = Vec::with_capacity(BLOCK_FRAMES * 32);
    let mut block_l = vec![0.0_f32; BLOCK_FRAMES];
    let mut block_r = vec![0.0_f32; BLOCK_FRAMES];
    for step in 0..32 {
        let t = (step as f32) / 31.0;
        let cutoff_hz = 320.0 * (20.0_f32).powf(t);
        assert!(graph.set_node_parameter(NODE_FILTER, "cutoff", cutoff_hz));
        assert_eq!(
            graph.render_planar_block(&mut block_l, &mut block_r),
            BLOCK_FRAMES
        );
        sweep_l.extend_from_slice(&block_l);
        sweep_r.extend_from_slice(&block_r);
    }
    let max_d2 = max_second_difference(&sweep_l).max(max_second_difference(&sweep_r));
    assert!(
        max_d2 < 0.45,
        "expected click-free live cutoff modulation (max second diff < 0.45), got {max_d2:.4}"
    );
}

#[test]
fn test_wasm_modular_graph_pdc_latency_and_reset_bit_determinism() {
    let mut pdc_graph = WasmModularGraph::new(SAMPLE_RATE_HZ);
    assert_eq!(pdc_graph.spawn_node(1, "PolySynth"), Ok(true));
    assert_eq!(pdc_graph.spawn_node(2, "LinearPhaseEq"), Ok(true));
    assert_eq!(pdc_graph.spawn_node(3, "MasterBus"), Ok(true));
    assert_eq!(pdc_graph.connect_nodes(1, "out", 2, "in"), Ok(true));
    assert_eq!(pdc_graph.connect_nodes(2, "out", 3, "in"), Ok(true));
    assert!(pdc_graph.set_master_output(3));
    assert!(pdc_graph.set_node_parameter(2, "peak1_gain", 3.0));
    let mut warm_l = vec![0.0_f32; BLOCK_FRAMES];
    let mut warm_r = vec![0.0_f32; BLOCK_FRAMES];
    assert_eq!(
        pdc_graph.render_planar_block(&mut warm_l, &mut warm_r),
        BLOCK_FRAMES
    );
    assert!(
        pdc_graph.total_latency_samples() > 0,
        "expected LinearPhaseEq path to report positive PDC latency, got {}",
        pdc_graph.total_latency_samples()
    );

    // Deterministic reset test on full 4-node graph.
    let mut graph = WasmModularGraph::new(SAMPLE_RATE_HZ);
    assert_eq!(graph.spawn_node(NODE_SYNTH, "PolySynth"), Ok(true));
    assert_eq!(graph.spawn_node(NODE_FILTER, "ZdfFilter"), Ok(true));
    assert_eq!(graph.spawn_node(NODE_REVERB, "Reverb"), Ok(true));
    assert_eq!(graph.spawn_node(NODE_MASTER, "MasterBus"), Ok(true));
    assert_eq!(
        graph.connect_nodes(NODE_SYNTH, "out", NODE_FILTER, "in"),
        Ok(true)
    );
    assert_eq!(
        graph.connect_nodes(NODE_FILTER, "out", NODE_REVERB, "in"),
        Ok(true)
    );
    assert_eq!(
        graph.connect_nodes(NODE_REVERB, "out", NODE_MASTER, "in"),
        Ok(true)
    );
    assert!(graph.set_master_output(NODE_MASTER));
    assert!(graph.set_node_parameter(NODE_FILTER, "cutoff", 2_100.0));
    assert!(graph.set_node_parameter(NODE_FILTER, "resonance", 0.35));
    assert!(graph.set_node_parameter(NODE_REVERB, "mix", 0.25));

    let render_sequence = |g: &mut WasmModularGraph| -> (Vec<f32>, Vec<f32>) {
        assert!(g.note_on(NODE_SYNTH, 0, 60, 0.85, 0));
        assert!(g.note_on(NODE_SYNTH, 0, 67, 0.80, 29));
        let mut out_l = Vec::with_capacity(BLOCK_FRAMES * 24);
        let mut out_r = Vec::with_capacity(BLOCK_FRAMES * 24);
        let mut bl = vec![0.0_f32; BLOCK_FRAMES];
        let mut br = vec![0.0_f32; BLOCK_FRAMES];
        for block_idx in 0..24 {
            if block_idx == 12 {
                assert!(g.note_off(NODE_SYNTH, 0, 60, 17));
                assert!(g.note_off(NODE_SYNTH, 0, 67, 53));
            }
            assert_eq!(g.render_planar_block(&mut bl, &mut br), BLOCK_FRAMES);
            out_l.extend_from_slice(&bl);
            out_r.extend_from_slice(&br);
        }
        (out_l, out_r)
    };

    let (run1_l, run1_r) = render_sequence(&mut graph);
    let (rms1, _) = stereo_rms_and_peak(&run1_l, &run1_r);
    assert!(rms1 > 0.01);

    graph.reset();
    let (run2_l, run2_r) = render_sequence(&mut graph);

    let bits_l1: Vec<u32> = run1_l.iter().map(|v| v.to_bits()).collect();
    let bits_l2: Vec<u32> = run2_l.iter().map(|v| v.to_bits()).collect();
    let bits_r1: Vec<u32> = run1_r.iter().map(|v| v.to_bits()).collect();
    let bits_r2: Vec<u32> = run2_r.iter().map(|v| v.to_bits()).collect();
    assert_eq!(
        bits_l1, bits_l2,
        "reset() must reproduce identical left-channel PCM"
    );
    assert_eq!(
        bits_r1, bits_r2,
        "reset() must reproduce identical right-channel PCM"
    );
}

#[test]
fn test_tona_wasm_validation_formatting_and_byte_span_scrubbing() {
    let valid_vs = concat!(
        "bpm: 124\n",
        "lead = PolySynth(waveform: #saw, cutoff: 1.5khz, res: 0.35)\n",
        "\n",
        "#main 4bars {\n",
        "    lead [C4 Eb4 G4 Bb4]\n",
        "}\n",
        "\n",
        "song {\n",
        "    #main\n",
        "}\n",
    );
    let report_json = validate_tona_script_json(valid_vs).expect("serialize validation report");
    let report: WasmCompileValidationReport =
        serde_json::from_str(&report_json).expect("deserialize validation report");
    assert!(report.ok, "expected valid script ok=true, got {report:?}");
    assert!(
        report.diagnostics.is_empty(),
        "expected 0 diagnostics on valid script, got {:?}",
        report.diagnostics
    );
    assert!((report.bpm - 124.0).abs() < 1e-6);
    assert!(report.node_count >= 1);
    assert!(report.event_count >= 4);

    // Removed Appendix B legacy spelling (`.` rest and `80%` step velocity) must report ok=false + RemovedSpelling.
    let legacy_appendix_b = concat!(
        "bpm: 124\n",
        "lead = PolySynth(waveform: #saw, cutoff: 1.5khz, res: 0.35)\n",
        "#main 4bars {\n",
        "    lead [C4@80% . G4 .]\n",
        "}\n",
        "song {\n",
        "    #main\n",
        "}\n",
    );
    let bad_json =
        validate_tona_script_json(legacy_appendix_b).expect("serialize legacy validation report");
    let bad_report: WasmCompileValidationReport =
        serde_json::from_str(&bad_json).expect("deserialize legacy validation report");
    assert!(
        !bad_report.ok,
        "legacy Appendix B script must fail validation"
    );
    assert!(
        bad_report
            .diagnostics
            .iter()
            .any(|d| d.code.as_deref() == Some("RemovedSpelling") && d.severity == "error"),
        "expected RemovedSpelling error diagnostic, got {:?}",
        bad_report.diagnostics
    );

    // `format_tona_script_fix_wasm` upgrades Appendix B syntax into valid canonical SPEC.md syntax,
    // and both formatters are idempotent.
    let fixed_vs = format_tona_script_fix_wasm(legacy_appendix_b);
    assert_eq!(format_tona_script_fix_wasm(&fixed_vs), fixed_vs);
    assert_eq!(format_tona_script_wasm(&fixed_vs), fixed_vs);
    let fixed_report: WasmCompileValidationReport = serde_json::from_str(
        &validate_tona_script_json(&fixed_vs).expect("validate upgraded script"),
    )
    .expect("parse upgraded report");
    assert!(
        fixed_report.ok && fixed_report.diagnostics.is_empty(),
        "expected upgraded script to compile with 0 diagnostics, got {fixed_report:?}"
    );

    // Surgical byte-span value & tag scrubbing.
    let cutoff_start = valid_vs.find("1.5khz").expect("find 1.5khz");
    let cutoff_end = cutoff_start + "1.5khz".len();
    let scrubbed_num =
        scrub_tona_value_in_source_wasm(valid_vs, cutoff_start, cutoff_end, "2.4khz")
            .expect("scrub numeric unit literal");
    assert!(scrubbed_num.contains("cutoff: 2.4khz"));

    let tag_start = scrubbed_num.find("#saw").expect("find #saw");
    let tag_end = tag_start + "#saw".len();
    let scrubbed_tag =
        scrub_tona_value_in_source_wasm(&scrubbed_num, tag_start, tag_end, "#square")
            .expect("scrub #tag literal");
    assert!(scrubbed_tag.contains("waveform: #square"));
    let scrubbed_report: WasmCompileValidationReport = serde_json::from_str(
        &validate_tona_script_json(&scrubbed_tag).expect("validate scrubbed script"),
    )
    .expect("parse scrubbed report");
    assert!(scrubbed_report.ok && scrubbed_report.diagnostics.is_empty());

    // Reject mid-identifier and out-of-bounds spans.
    assert!(scrub_tona_value_in_source_wasm(valid_vs, 1, 3, "99").is_err());
    assert!(scrub_tona_value_in_source_wasm(valid_vs, 0, valid_vs.len() + 10, "99").is_err());
    assert!(scrub_tona_value_in_source_wasm(valid_vs, cutoff_start, cutoff_end, "").is_err());
}

#[test]
fn test_wasm_audio_runtime_quantized_hot_reload_lkg_wav_and_flac_export() {
    let patch_a = concat!(
        "bpm: 120\n",
        "lead = PolySynth(waveform: #saw, cutoff: 1.8khz, res: 0.3, gain: 1.1)\n",
        "#loop 1bars {\n",
        "    lead [C4 E4 G4 C5]@0.9\n",
        "}\n",
        "song {\n",
        "    #loop\n",
        "}\n",
    );
    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    let summary_a = rt
        .load_script_quantized(patch_a, 0.0)
        .expect("load patch_a");
    assert!(summary_a.contains("\"ok\":true"));

    let mut left = vec![0.0_f32; BLOCK_FRAMES];
    let mut right = vec![0.0_f32; BLOCK_FRAMES];
    let mut pre_l = Vec::with_capacity(BLOCK_FRAMES * 64);
    let mut pre_r = Vec::with_capacity(BLOCK_FRAMES * 64);
    for _ in 0..64 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), BLOCK_FRAMES);
        pre_l.extend_from_slice(&left);
        pre_r.extend_from_slice(&right);
    }
    let (rms_pre, _) = stereo_rms_and_peak(&pre_l, &pre_r);
    assert!(
        rms_pre > 0.01,
        "expected audible initial runtime output, got {rms_pre:.5}"
    );

    // Syntax error during live coding must fail cleanly while keeping LKG audio playing!
    let broken_patch = r#"bpm: 120
lead = PolySynth(
#loop 1bars {
"#;
    assert!(rt.load_script_quantized(broken_patch, 1.0).is_err());

    let mut lkg_l = Vec::with_capacity(BLOCK_FRAMES * 64);
    let mut lkg_r = Vec::with_capacity(BLOCK_FRAMES * 64);
    for _ in 0..64 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), BLOCK_FRAMES);
        lkg_l.extend_from_slice(&left);
        lkg_r.extend_from_slice(&right);
    }
    let (rms_lkg, _) = stereo_rms_and_peak(&lkg_l, &lkg_r);
    assert!(
        rms_lkg > 0.01,
        "LKG audio must keep playing across failed reloads, got {rms_lkg:.5}"
    );

    // Valid bar-quantized hot-reload schedules swap at next bar boundary and transitions cleanly.
    let patch_b = concat!(
        "bpm: 120\n",
        "lead = PolySynth(waveform: #square, cutoff: 2.6khz, res: 0.35, gain: 1.1)\n",
        "#loop 1bars {\n",
        "    lead [G4 B4 D5 G5]@0.9\n",
        "}\n",
        "song {\n",
        "    #loop\n",
        "}\n",
    );
    let summary_b = rt
        .load_script_quantized(patch_b, 1.0)
        .expect("schedule quantized patch_b");
    assert!(summary_b.contains("\"ok\":true"));
    assert!(
        rt.pending_bar_swap_beat() > 0.0,
        "expected positive pending bar swap beat, got {}",
        rt.pending_bar_swap_beat()
    );

    // Advance > 1 bar (4 beats at 120 BPM = 2.0 s = 96,000 frames = 750 blocks of 128 frames).
    let mut post_l = Vec::with_capacity(BLOCK_FRAMES * 800);
    let mut post_r = Vec::with_capacity(BLOCK_FRAMES * 800);
    for _ in 0..800 {
        assert_eq!(rt.render_planar_block(&mut left, &mut right), BLOCK_FRAMES);
        post_l.extend_from_slice(&left);
        post_r.extend_from_slice(&right);
    }
    assert!(
        rt.pending_bar_swap_beat() < 0.0,
        "expected quantized swap to have committed after crossing bar boundary"
    );
    let (rms_post, _) = stereo_rms_and_peak(&post_l, &post_r);
    assert!(rms_post > 0.01);

    // Offline WAV16 export + FLAC export verification.
    let wav_bytes = render_tona_script_offline_wav16_wasm(patch_a, 1.0, SAMPLE_RATE_HZ)
        .expect("offline WAV16 render");
    assert!(wav_bytes.len() > 44);
    assert_eq!(&wav_bytes[0..4], b"RIFF");
    assert_eq!(&wav_bytes[8..12], b"WAVE");
    assert_eq!(&wav_bytes[12..16], b"fmt ");
    assert_eq!(&wav_bytes[36..40], b"data");

    let expected_frames = SAMPLE_RATE_HZ as usize;
    let pcm_bytes = &wav_bytes[44..];
    assert_eq!(pcm_bytes.len(), expected_frames * 4);
    let mut decoded_l = Vec::with_capacity(expected_frames);
    let mut decoded_r = Vec::with_capacity(expected_frames);
    for &[b0, b1, b2, b3] in pcm_bytes.as_chunks::<4>().0 {
        let sl = i16::from_le_bytes([b0, b1]);
        let sr = i16::from_le_bytes([b2, b3]);
        decoded_l.push(f32::from(sl) / 32_768.0);
        decoded_r.push(f32::from(sr) / 32_768.0);
    }
    let (wav_rms, wav_peak) = stereo_rms_and_peak(&decoded_l, &decoded_r);
    assert!(wav_rms > 0.01 && wav_peak > 0.05);

    let flac_bytes = encode_flac(&decoded_l, &decoded_r, SAMPLE_RATE_HZ as u32, 16);
    assert!(flac_bytes.len() > 128, "expected non-trivial FLAC stream");
    assert_eq!(&flac_bytes[0..4], b"fLaC");
    // Verify FLAC STREAMINFO block (type 0, length 34 bytes at [4..42]):
    assert_eq!(
        flac_bytes[4] & 0x7F,
        0,
        "first metadata block must be STREAMINFO"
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
    let flac_sr = (packed >> 44) as u32;
    let flac_channels = (((packed >> 41) & 0x07) as u8) + 1;
    let flac_bps = (((packed >> 36) & 0x1F) as u8) + 1;
    let flac_total_samples = packed & 0x000F_FFFF_FFFF;
    assert_eq!(flac_sr, SAMPLE_RATE_HZ as u32);
    assert_eq!(flac_channels, 2);
    assert_eq!(flac_bps, 16);
    assert_eq!(flac_total_samples, expected_frames as u64);
}

#[test]
fn test_starter_patch_vs_zero_diagnostics_and_canonical_tona_fmt() {
    let starter_path = workspace_root().join(STARTER_PATCH_REL_PATH);
    let src = fs::read_to_string(&starter_path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", starter_path.display()));
    let formatted = format_script(&src);
    assert_eq!(
        formatted, src,
        "{STARTER_PATCH_REL_PATH} is not formatted canonically with `tona-fmt`"
    );
    let compiled = compile_file(&starter_path);
    assert!(
        compiled.diagnostics.is_empty(),
        "expected 0 diagnostics on {STARTER_PATCH_REL_PATH}, got {:?}",
        compiled.diagnostics
    );
    let graph = compiled
        .graph
        .expect("compiled graph for starter_patch.tona");
    assert!(
        graph.events.len() >= 16,
        "expected starter_patch.tona to schedule >= 16 musical events, got {}",
        graph.events.len()
    );
}

#[test]
fn test_sdk_introspection_live_macro_sweep_interleaved_chunks_flac_and_completions() {
    use tonband_wasm::{
        MAX_WORKLET_PLANAR_FRAMES, WasmCompletionItem, WasmMacroScaling, WasmMacroSummary,
        WasmSectionSummary, WasmTrackSummary, get_tona_script_completions_json,
        render_tona_script_offline_flac_wasm,
    };

    let adaptive_song = concat!(
        "bpm: 120\n",
        "root: D3\n",
        "scale: #minor\n",
        "\n",
        "bass = PolySynth(waveform: #saw, cutoff: 260hz, res: 0.20, sustain: 0.85)\n",
        "lead = PolySynth(waveform: #saw, cutoff: 600hz, res: 0.30, sustain: 0.90)\n",
        "    .reverb(0.18, decay: 0.50)\n",
        "kick = Drum(#kick, punch: 0.85)\n",
        "\n",
        "macro energy = 0.20 { lead.cutoff: 320hz..7.5khz, lead.drive: 0.05..0.55 }\n",
        "\n",
        "#explore 2bars {\n",
        "    bass [D2:8]\n",
        "    lead [D4:8]\n",
        "}\n",
        "\n",
        "#combat 2bars {\n",
        "    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n",
        "    bass [D2 D2 F2 G2  A2 G2 F2 E2]\n",
        "    lead [D5 A4 F4 D4  F4 A4 C5 D5]\n",
        "}\n",
        "\n",
        "song {\n",
        "    #explore\n",
        "    #combat\n",
        "}\n",
    );

    let mut rt = WasmAudioRuntime::new(SAMPLE_RATE_HZ);
    assert_eq!(rt.max_planar_frames(), MAX_WORKLET_PLANAR_FRAMES);
    assert_eq!(rt.render_interleaved_block(0), [] as [f32; 0]);

    let load_json = rt
        .load_script_quantized(adaptive_song, 0.0)
        .expect("compile adaptive song");
    assert!(load_json.contains("\"ok\":true"));

    // 1. Track, section, and macro introspection DTOs.
    let tracks: Vec<WasmTrackSummary> =
        serde_json::from_str(&rt.list_tracks_json().expect("list_tracks_json"))
            .expect("parse WasmTrackSummary");
    assert!(tracks.iter().any(|t| t.name == "lead"
        && t.module_type == "PolySynth"
        && t.is_generator
        && t.fx_count >= 1));
    assert!(tracks.iter().any(|t| t.name == "bass" && t.is_generator));
    assert!(tracks.iter().any(|t| t.name == "kick" && t.is_generator));

    let sections: Vec<WasmSectionSummary> =
        serde_json::from_str(&rt.list_sections_json().expect("list_sections_json"))
            .expect("parse WasmSectionSummary");
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].name, "explore");
    assert!((sections[0].start_beat - 0.0).abs() < 1e-6);
    assert!((sections[0].duration_beats - 8.0).abs() < 1e-6);
    assert!((sections[0].duration_bars - 2.0).abs() < 1e-6);
    assert!(sections[0].active_tracks.iter().any(|t| t == "lead"));
    assert_eq!(sections[1].name, "combat");
    assert!((sections[1].start_beat - 8.0).abs() < 1e-6);
    assert!(sections[1].active_tracks.iter().any(|t| t == "kick"));

    let macros: Vec<WasmMacroSummary> =
        serde_json::from_str(&rt.list_macros_json().expect("list_macros_json"))
            .expect("parse WasmMacroSummary");
    assert_eq!(macros.len(), 1);
    assert_eq!(macros[0].name, "energy");
    assert!((macros[0].value - 0.20).abs() < 1e-4);
    assert_eq!(macros[0].targets.len(), 2);
    assert!(macros[0].targets.iter().any(|t| {
        t.target_node == "lead"
            && t.target_param == "cutoff"
            && t.scaling == WasmMacroScaling::LogHz
            && (t.min_value - 320.0).abs() < 1.0
            && (t.max_value - 7_500.0).abs() < 1.0
    }));

    // 2. Live set_macro_value must audibly brighten lead cutoff AND update list_macros_json.
    assert!(rt.set_macro_value("energy", 0.0));
    assert!(!rt.set_macro_value("energy", f32::NAN));
    let low_interleaved = rt.render_interleaved_block(2_048);
    assert_eq!(low_interleaved.len(), 4_096);
    let low_left: Vec<f32> = low_interleaved.iter().step_by(2).copied().collect();

    assert!(rt.set_macro_value("energy", 1.0));
    assert_eq!(rt.get_macro_value("energy"), Some(1.0));
    let updated_macros: Vec<WasmMacroSummary> =
        serde_json::from_str(&rt.list_macros_json().expect("updated list_macros_json"))
            .expect("parse updated macros");
    assert!((updated_macros[0].value - 1.0).abs() < 1e-5);

    // Multi-chunk render_interleaved_block (> MAX_WORKLET_PLANAR_FRAMES = 4096).
    let multi_chunk_frames = MAX_WORKLET_PLANAR_FRAMES + 1_024;
    let high_interleaved = rt.render_interleaved_block(multi_chunk_frames);
    assert_eq!(high_interleaved.len(), multi_chunk_frames * 2);
    let high_left: Vec<f32> = high_interleaved.iter().step_by(2).copied().collect();

    let low_diff_energy: f64 = low_left
        .windows(2)
        .skip(256)
        .take(1_024)
        .map(|w| f64::from(w[1] - w[0]).powi(2))
        .sum();
    let high_diff_energy: f64 = high_left
        .windows(2)
        .skip(512)
        .take(1_024)
        .map(|w| f64::from(w[1] - w[0]).powi(2))
        .sum();
    assert!(
        high_diff_energy > low_diff_energy * 2.0,
        "macro energy=1.0 must produce substantially higher HF energy than energy=0.0 (low={low_diff_energy:.5}, high={high_diff_energy:.5})"
    );

    // 3. One-call offline lossless FLAC export (and input validation).
    let flac = render_tona_script_offline_flac_wasm(adaptive_song, 0.5, SAMPLE_RATE_HZ)
        .expect("offline FLAC render");
    assert_eq!(&flac[0..4], b"fLaC");
    let packed = u64::from_be_bytes([
        flac[18], flac[19], flac[20], flac[21], flac[22], flac[23], flac[24], flac[25],
    ]);
    assert_eq!((packed >> 44) as u32, SAMPLE_RATE_HZ as u32);
    assert_eq!((((packed >> 41) & 0x07) as u8) + 1, 2);
    assert_eq!((((packed >> 36) & 0x1F) as u8) + 1, 16);
    assert_eq!(packed & 0x000F_FFFF_FFFF, (SAMPLE_RATE_HZ as u64) / 2);
    assert!(render_tona_script_offline_flac_wasm(adaptive_song, 0.0, SAMPLE_RATE_HZ).is_err());
    assert!(render_tona_script_offline_flac_wasm("bad = (\n", 0.5, SAMPLE_RATE_HZ).is_err());

    // 4. Context-aware Tona editor completions (assignment RHS, dot chain, and mid-UTF-8 safety).
    let rhs_code = r#"// ♪
pad = "#;
    let rhs_items: Vec<WasmCompletionItem> = serde_json::from_str(
        &get_tona_script_completions_json(rhs_code, rhs_code.len()).expect("RHS completions"),
    )
    .expect("parse WasmCompletionItem");
    assert!(
        rhs_items.iter().any(|item| item.label == "PolySynth"),
        "expected PolySynth in assignment RHS completions, got count={}",
        rhs_items.len()
    );

    let dot_code = r#"pad = PolySynth()
pad.rev"#;
    let dot_items: Vec<WasmCompletionItem> = serde_json::from_str(
        &get_tona_script_completions_json(dot_code, dot_code.len()).expect("dot completions"),
    )
    .expect("parse dot WasmCompletionItem");
    assert!(
        dot_items.iter().any(|item| item.label == "reverb"),
        "expected reverb in receiver dot completions"
    );

    // Mid-multibyte UTF-8 offset and out-of-bounds offset must never panic.
    let mid_utf8 =
        get_tona_script_completions_json(rhs_code, 4).expect("mid-UTF-8 completion safe");
    assert!(mid_utf8.starts_with('['));
    let oob_utf8 =
        get_tona_script_completions_json(rhs_code, 99_999).expect("OOB offset completion safe");
    assert!(oob_utf8.contains("PolySynth"));
}
