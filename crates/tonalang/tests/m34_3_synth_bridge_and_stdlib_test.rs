//! `M34.3a` Gate R integration tests covering synth bridge honesty, `stdlib/instruments/*.tona`
//! calibration, and Tona `PolySynth` UI knob sync:
//! 1. `mode: #poly | #mono | #legato` wired on `PolySynth` (`Saw`/`Pulse`/etc.) and `Synth`,
//!    producing verified parameter maps and distinct rendered PCM on chords vs legato overlaps.
//! 2. `.lpf(type: #ladder | #ladder12 | #ladder18 | #ladder24, res:)` scaling normalized `0..1`
//!    onto `0..4` (`res * 4.0`) while preserving explicit `> 1.0` values.
//! 3. `PolySynth` `glide` `ms`/`s` scaling (`Saw(glide: 30ms)` -> true ~30 ms portamento,
//!    `Saw(glide: 300ms)` -> true ~300 ms portamento).
//! 4. `stdlib/instruments/*.tona` (excluding `plucks.tona`) free of dead phantom params and redundant
//!    `spread:` overrides on `PolySynth`.
//! 5. `crates/tonarack/src/modules/poly_synth.rs` synced with `PolySynthNode` parameter ranges.

use std::{fs, path::PathBuf};

use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph, compile, compile_file, runtime::AudioRuntime,
    types::constants::SEVERITY_ERROR,
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .to_path_buf()
}

fn render_pcm(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}\nScript:\n{script}"
    );
    let graph = res.graph.expect("compiled graph");
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph, false);
    runtime.render_offline(duration_secs)
}

fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

fn estimate_zero_crossing_freq_hz(samples: &[f32], start_sec: f32, end_sec: f32) -> f32 {
    let s = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let e = ((end_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    if e <= s + 4 {
        return 0.0;
    }
    let mut crossings = Vec::new();
    for i in s..(e - 1) {
        let y0 = samples[i];
        let y1 = samples[i + 1];
        if y0 <= 0.0 && y1 > 0.0 {
            let denom = y1 - y0;
            let frac = if denom.abs() > 1e-12 {
                -y0 / denom
            } else {
                0.0
            };
            crossings.push((i as f64) + f64::from(frac));
        }
    }
    if crossings.len() < 2 {
        return 0.0;
    }
    let span_samples = crossings[crossings.len() - 1] - crossings[0];
    let periods = (crossings.len() - 1) as f64;
    if span_samples <= 1e-9 {
        0.0
    } else {
        (periods * f64::from(TEST_SAMPLE_RATE) / span_samples) as f32
    }
}

#[test]
fn mode_poly_mono_legato_wired_on_polysynth_and_synth_with_distinct_pcm() {
    for ctor in ["Saw", "Synth"] {
        let poly_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ns = {ctor}(mode: #poly, attack: 60ms, decay: 200ms, sustain: 0.7, release: 80ms)\ns [<C3 G3>:4]\n"
        );
        let mono_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ns = {ctor}(mode: #mono, attack: 60ms, decay: 200ms, sustain: 0.7, release: 80ms)\ns [<C3 G3>:4]\n"
        );
        let (poly_l, _) = render_pcm(&poly_src, 1.0);
        let (mono_l, _) = render_pcm(&mono_src, 1.0);
        let chord_diff = max_abs_diff(&poly_l, &mono_l);
        assert!(
            chord_diff > 0.05,
            "{ctor}(mode: #poly) vs {ctor}(mode: #mono) on 2-note chord must render distinct PCM, got maxDiff={chord_diff:.6}"
        );

        let mono_overlap = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ns = {ctor}(mode: #mono, attack: 55ms, decay: 140ms, sustain: 0.2, release: 80ms, filter_env_amount: 36, cutoff: 450hz)\ns [C3:6 _ _ _ _ _ _ _]\ns [_ _ _ _ E3:6 _ _ _]\n"
        );
        let legato_overlap = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ns = {ctor}(mode: #legato, attack: 55ms, decay: 140ms, sustain: 0.2, release: 80ms, filter_env_amount: 36, cutoff: 450hz)\ns [C3:6 _ _ _ _ _ _ _]\ns [_ _ _ _ E3:6 _ _ _]\n"
        );
        let (m_ov_l, _) = render_pcm(&mono_overlap, 2.0);
        let (l_ov_l, _) = render_pcm(&legato_overlap, 2.0);
        let legato_diff = max_abs_diff(&m_ov_l, &l_ov_l);
        assert!(
            legato_diff > 0.02,
            "{ctor}(mode: #mono) vs {ctor}(mode: #legato) on overlapping notes must differ in envelope retrigger, got maxDiff={legato_diff:.6}"
        );
    }
}

#[test]
fn ladder_filter_chain_scales_normalized_res_0_to_1_onto_0_to_4_while_preserving_explicit_gt_1() {
    let norm_src = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw().lpf(900hz, type: #ladder24, res: 0.75)\nx [C2:4]\n";
    let res = compile(norm_src);
    let graph = res.graph.expect("compiled graph");
    let (state, _) = compile_to_serialized_graph(&graph);
    let ladder_node = state
        .nodes
        .values()
        .find(|n| n.module_type == "LadderFilter")
        .expect("LadderFilter node in engine state");
    let ladder_res = ladder_node
        .parameters
        .get("resonance")
        .or_else(|| ladder_node.parameters.get("res"))
        .copied()
        .unwrap_or(0.0);
    assert!(
        (ladder_res - 3.0).abs() < 1e-4,
        "Expected normalized `.lpf(type: #ladder24, res: 0.75)` to map to LadderFilter res=3.0 (0..4 scale), got {ladder_res}"
    );

    let explicit_src = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw().lpf(900hz, type: #ladder24, res: 3.2)\nx [C2:4]\n";
    let exp_graph = compile(explicit_src)
        .graph
        .expect("compiled explicit graph");
    let (exp_state, _) = compile_to_serialized_graph(&exp_graph);
    let exp_ladder = exp_state
        .nodes
        .values()
        .find(|n| n.module_type == "LadderFilter")
        .expect("LadderFilter node");
    let exp_res = exp_ladder
        .parameters
        .get("resonance")
        .or_else(|| exp_ladder.parameters.get("res"))
        .copied()
        .unwrap_or(0.0);
    assert!(
        (exp_res - 3.2).abs() < 1e-4,
        "Expected explicit `.lpf(type: #ladder24, res: 3.2)` (> 1.0) to preserve 3.2, got {exp_res}"
    );

    let low_res_src = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw().lpf(900hz, type: #ladder24, res: 0.1)\nx [C2:4]\n";
    let (high_pcm, _) = render_pcm(norm_src, 0.5);
    let (low_pcm, _) = render_pcm(low_res_src, 0.5);
    assert!(
        max_abs_diff(&high_pcm, &low_pcm) > 0.05,
        "LadderFilter res: 0.75 vs res: 0.1 must produce strongly distinct resonant PCM"
    );
}

#[test]
fn polysynth_glide_ms_and_seconds_produce_true_portamento_duration() {
    // At 120 BPM, 4 sixteenth steps = 1 beat = 0.5s (C2 = 65.41 Hz), followed by 12 sixteenth steps = 1.5s (C4 = 261.63 Hz).
    let make_glide_src = |glide_lit: &str| {
        format!(
            "bpm: 120\nmastering: #raw\nautomix: false\nx = Sine(mode: #legato, glide: {glide_lit}, attack: 1ms, sustain: 1.0, release: 50ms, cutoff: 18khz)\npat = [C2:4 C4:12].gate(1.2)\nx pat\n"
        )
    };

    let (pcm_30ms, _) = render_pcm(&make_glide_src("30ms"), 1.5);
    let (pcm_400ms, _) = render_pcm(&make_glide_src("400ms"), 1.5);

    // Measure pitch in window [0.56s, 0.62s] (60..120ms after note change at 0.50s):
    // - `glide: 30ms` MUST already be settled near C4 (~261.6 Hz, > 245 Hz).
    // - `glide: 400ms` MUST still be mid-glide well below C4 (< 215 Hz, > 90 Hz).
    let f_30ms_after_60ms = estimate_zero_crossing_freq_hz(&pcm_30ms, 0.56, 0.62);
    let f_400ms_after_60ms = estimate_zero_crossing_freq_hz(&pcm_400ms, 0.56, 0.62);
    assert!(
        f_30ms_after_60ms > 245.0,
        "Saw/Sine(glide: 30ms) should reach C4 (~261.6 Hz) within 60ms of note change, got {f_30ms_after_60ms:.2} Hz"
    );
    assert!(
        f_400ms_after_60ms > 90.0 && f_400ms_after_60ms < 215.0,
        "Saw/Sine(glide: 400ms) should still be mid-portamento 60..120ms after note change (90..215 Hz), got {f_400ms_after_60ms:.2} Hz"
    );

    // Also verify `glide: 1.5s` does NOT clamp identically to `glide: 400ms`!
    let (pcm_1500ms, _) = render_pcm(&make_glide_src("1.5s"), 1.5);
    let f_1500ms_after_250ms = estimate_zero_crossing_freq_hz(&pcm_1500ms, 0.72, 0.80);
    let f_400ms_after_250ms = estimate_zero_crossing_freq_hz(&pcm_400ms, 0.72, 0.80);
    assert!(
        f_1500ms_after_250ms < f_400ms_after_250ms - 25.0,
        "PolySynth `glide: 1.5s` must glide slower than `glide: 400ms` (got 1.5s={f_1500ms_after_250ms:.1} Hz vs 400ms={f_400ms_after_250ms:.1} Hz)"
    );
}

#[test]
fn stdlib_instruments_free_of_phantom_params_and_redundant_spread_overrides() {
    let instruments_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("stdlib")
        .join("instruments");
    let mut checked = 0usize;
    for entry in fs::read_dir(&instruments_dir).expect("read stdlib/instruments") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|s| s.to_str()) != Some("tona") {
            continue;
        }
        let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let src = fs::read_to_string(&path).expect("read instrument preset file");
        for (line_no, line) in src.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            if let Some(after_glide) = code.split("glide:").nth(1) {
                let token = after_glide
                    .trim_start()
                    .split(|c: char| c == ',' || c == ')' || c.is_whitespace())
                    .next()
                    .unwrap_or("");
                assert!(
                    token == "0" || token.ends_with("ms") || token.ends_with('s'),
                    "{fname}:{} retains bare unitless `glide: {token}` (must use physical `ms`/`s` unit per SPEC.md §1.2): {code}",
                    line_no + 1
                );
            }
            if fname != "plucks.tona" {
                let poly_span = code
                    .split_once("PolySynth(")
                    .and_then(|(_, rest)| rest.split_once(')'))
                    .map_or("", |(inner, _)| inner);
                if let Some(after_spread) = poly_span.split("spread:").nth(1) {
                    let spread_tok = after_spread
                        .trim_start()
                        .split(|c: char| c == ',' || c == ')' || c.is_whitespace())
                        .next()
                        .unwrap_or("");
                    let is_default_one = spread_tok
                        .parse::<f64>()
                        .is_ok_and(|v| (v - 1.0).abs() < 1.0e-6);
                    assert!(
                        !is_default_one,
                        "{fname}:{} retains redundant default `spread: {spread_tok}` override on PolySynth: {code}",
                        line_no + 1
                    );
                }
                for phantom in [
                    "warmth:",
                    "sub_octave:",
                    "pwm_rate:",
                    "pwm_depth:",
                    "filter_slope:",
                ] {
                    let target = if phantom == "warmth:" {
                        poly_span
                    } else {
                        code
                    };
                    assert!(
                        !target.contains(phantom),
                        "{fname}:{} retains phantom param `{phantom}`: {code}",
                        line_no + 1
                    );
                }
            }
        }
        let res = compile_file(&path);
        assert!(
            res.diagnostics.is_empty(),
            "Expected 0 diagnostics compiling stdlib instrument {}, got: {:?}",
            path.display(),
            res.diagnostics
        );
        checked += 1;
    }
    assert!(
        checked >= 6,
        "Expected >= 6 stdlib instrument files, checked {checked}"
    );
}

#[test]
fn tona_poly_synth_ui_knobs_match_polysynth_node_definitions() {
    let poly_synth_ui = workspace_root().join("crates/tonarack/src/modules/poly_synth.rs");
    let src =
        fs::read_to_string(&poly_synth_ui).expect("read crates/tonarack/src/modules/poly_synth.rs");
    assert!(
        !src.contains("-48.0, 48.0"),
        "crates/tonarack/src/modules/poly_synth.rs still contains stale -48..48 st range instead of PolySynthNode's -60..60 / -96..96 ranges"
    );
    assert!(
        src.contains("-96.0, 96.0") && src.contains("-60.0, 60.0"),
        "crates/tonarack/src/modules/poly_synth.rs must sync -96..96 (filter_env_amount / MPE cutoff) and -60..60 (vel_to_cutoff) with PolySynthNode"
    );
}
