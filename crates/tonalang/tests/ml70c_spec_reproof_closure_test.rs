//! `ML.70c` Shard-1 Gate R integration tests covering Round-2 `SPEC.md` executable-proof findings:
//! - `RF-01`: Undeclared track pattern/clip errors (`top-level`, `#section`, sub-blocks), complete
//!   10-voice `kit: #punchy_dance` (`kick`, `snare`, `clap`, `hat_c`, `hat_o`, `ride`, `crash`, `tom_lo`,
//!   `tom_hi`, `perc`), and `SEVERITY_ERROR` on drum glyphs over melodic tracks (purging stale refs).
//! - `RF-02.1`–`RF-02.4`: `.dynamics(min, max)`, `.nudge(offset)`, and `.accent(every:, boost:)` on
//!   pattern values (`RuntimeValue::Array` literals and variables), `.convolution(ir:)` loading, and
//!   `Lfo(shape: #snh | #smooth_random)` (`SPEC.md` §11 L469).
//! - `RF-03.1`–`RF-03.3`: `C3:4(cutoff: 4khz)` step modifier order (`SPEC.md` §5.2), `0(reverse: true)`,
//!   and out-of-the-box `C3(pressure: 0.9)` expression on `PolySynth`.
//! - `RF-04.1`–`RF-04.3`: `Wavetable(position: / morph:)` rendered PCM survival across `reset()`,
//!   bridge mappings for `Additive(harmonics:)` and `Waveguide(decay:, brightness:)`, and pruning dead
//!   `Waveguide` envelope/voice aliases.
//! - `RF-05`: Direct & nested (`fn`, `macro`, `song`, `mix`, `live`) Appendix B `RemovedSpelling` errors.
//! - `RF-06`: Section `VideoOut` scene validation, file-level live commands, `macro` & `song` validation,
//!   and `.quantize(#tag)` validation.
//! - `RF-07` & `RF-09.4`: `tona_fmt_fix` rewrites (`75%`, `k.duck [a b]`, `.pitch_lock` kwargs,
//!   `PitchLock`), `tona_fmt` Order-5 track copy-override ordering, and `undocumented_names.md` hygiene.
//! - `RF-08` & `RF-09`: Every fenced `tona` block in `SPEC.md` (27) and `GRAMMAR.md` (10)
//!   compiles with 0 errors and 0 warnings and satisfies `format_script(&block) == block`, plus
//!   `SPEC.md` clarity alignment (routing `->` vs `>`, `VideoOut` Row 24, §8.2, `Voice(phrase:)`).

use std::{fs, path::Path};

use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph,
    compile,
    formatter::{format_script, tona_fmt, tona_fmt_fix},
    runtime::AudioRuntime,
    types::{
        DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;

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
    let Some(graph) = res.graph else {
        panic!("Expected compiled graph for script:\n{script}");
    };
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph, false);
    runtime.render_offline(duration_secs)
}

fn slice_rms(samples: &[f32], start_sec: f32, end_sec: f32) -> f32 {
    let s = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let e = ((end_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    if e <= s {
        return 0.0;
    }
    let energy: f64 = samples[s..e]
        .iter()
        .map(|&x| {
            let v = f64::from(x);
            v * v
        })
        .sum();
    (energy / ((e - s) as f64)).sqrt() as f32
}

fn hf_brightness_ratio(samples: &[f32], start_sec: f32, end_sec: f32) -> f32 {
    let s = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let e = ((end_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    if e <= s + 2 {
        return 0.0;
    }
    let sig_rms = slice_rms(samples, start_sec, end_sec);
    if sig_rms <= 1e-6 {
        return 0.0;
    }
    let diff_energy: f64 = samples[s..e]
        .windows(2)
        .map(|w| {
            let d = f64::from(w[1] - w[0]);
            d * d
        })
        .sum();
    let diff_rms = (diff_energy / ((e - s - 1) as f64)).sqrt() as f32;
    diff_rms / sig_rms
}

fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

fn assert_strict_error(case_name: &str, script: &str) {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR),
        "[{case_name}] Expected SEVERITY_ERROR diagnostic, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
}

fn assert_removed_spelling(case_name: &str, script: &str, expected_hint_substr: &str) {
    let res = compile(script);
    let removed: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::RemovedSpelling))
        .collect();
    assert!(
        !removed.is_empty(),
        "[{case_name}] Expected RemovedSpelling SEVERITY_ERROR, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
    let joined = removed
        .iter()
        .map(|d| {
            format!(
                "{} {} {}",
                d.message,
                d.suggestion.as_deref().unwrap_or(""),
                d.help.as_deref().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
        .to_ascii_lowercase();
    assert!(
        joined.contains(&expected_hint_substr.to_ascii_lowercase()),
        "[{case_name}] Expected RemovedSpelling hint '{expected_hint_substr}', got: {joined}"
    );
}

fn assert_zero_diags(case_name: &str, script: &str) {
    let res = compile(script);
    let bad: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .collect();
    assert!(
        bad.is_empty(),
        "[{case_name}] Expected 0 errors and 0 warnings, got: {bad:?}\nScript:\n{script}"
    );
}

#[test]
fn rf01_undeclared_tracks_complete_10_voice_tr909_kit_and_melodic_drum_glyph_errors() {
    assert_strict_error(
        "undeclared_top_level_pattern",
        "bpm: 120\nkick = Drum(#kick)\nkick [X _ _ _]\ntypo_bass [C2 _ E2 _]\n",
    );
    assert_strict_error(
        "undeclared_section_pattern",
        "bpm: 120\nkick = Drum(#kick)\n#v 4bars {\n    kick [X _ _ _]\n    typo_bass [C2 _ E2 _]\n}\n",
    );
    assert_strict_error(
        "undeclared_section_ident_clip",
        "bpm: 120\nriff = [C2 _ E2 _]\n#v 4bars {\n    typo_lead riff\n}\n",
    );
    assert_strict_error(
        "undeclared_subblock_pattern",
        "bpm: 120\nkick = Drum(#kick)\n#v 4bars {\n    kick [X _ _ _]\n    last(1bar) {\n        typo_snare [x x X X]\n    }\n}\n",
    );

    // Valid Order-4 / Order-5 declarations and helper function params must compile with 0 diags.
    let tr909_all_10 = r"
bpm: 128
mastering: #raw
kit: #punchy_dance

kick   [X _ _ _  X _ _ _  X _ _ _  X _ _ _]
snare  [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
clap   [_ _ _ _  x _ _ _  _ _ _ _  x _ _ _]
hat_c  [x x x x  x x x x  x x x x  x x x x]
hat_o  [_ _ o _  _ _ o _  _ _ o _  _ _ o _]
ride   [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
crash  [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
tom_lo [_ _ _ x  _ _ _ _  _ _ _ x  _ _ _ _]
tom_hi [_ _ _ _  _ _ _ x  _ _ _ _  _ _ _ x]
perc   [_ x _ _  _ x _ _  _ x _ _  _ x _ _]
";
    assert_zero_diags("tr909_10_voices", tr909_all_10);
    let (kit_l, _) = render_pcm(tr909_all_10, 1.5);
    assert!(
        slice_rms(&kit_l, 0.0, 1.4) > 0.02,
        "RF-01: 10-voice #punchy_dance kit must render audible audio"
    );

    // Drum glyphs on a melodic track must emit SEVERITY_ERROR with zero stale §0.6 / .notes / .degrees text.
    let glyph_res = compile("bpm: 120\nlead = Saw()\nlead [X _ x o]\n");
    assert!(
        glyph_res
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "RF-01: drum glyphs on Saw() melodic track must emit SEVERITY_ERROR, got: {:?}",
        glyph_res.diagnostics
    );
    for d in &glyph_res.diagnostics {
        let low = d.message.to_ascii_lowercase();
        assert!(
            !low.contains("§0.6") && !low.contains(".notes") && !low.contains(".degrees"),
            "RF-01: drum-glyph diagnostic must not cite non-existent SPEC §0.6 or removed .notes/.degrees: {}",
            d.message
        );
    }
}

#[test]
fn rf02_pattern_value_dynamics_nudge_accent_and_convolution_ir() {
    // 1. `.dynamics(min, max)` on both literal and named variable
    let base_dyn = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(attack: 2ms, decay: 120ms, sustain: 0.7, release: 15ms)\np = [C3@0.12 _ _ _  C3@1.0 _ _ _  _ _ _ _  _ _ _ _]\nlead p\n";
    let var_dyn = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(attack: 2ms, decay: 120ms, sustain: 0.7, release: 15ms)\np = [C3@0.12 _ _ _  C3@1.0 _ _ _  _ _ _ _  _ _ _ _]\nr = p.dynamics(0.65, 0.75)\nlead r\n";
    let lit_dyn = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(attack: 2ms, decay: 120ms, sustain: 0.7, release: 15ms)\nlead [C3@0.12 _ _ _  C3@1.0 _ _ _  _ _ _ _  _ _ _ _].dynamics(0.65, 0.75)\n";
    assert_zero_diags("dynamics_on_ident", var_dyn);
    assert_zero_diags("dynamics_on_lit", lit_dyn);
    let (base_l, _) = render_pcm(base_dyn, 1.2);
    let (var_l, _) = render_pcm(var_dyn, 1.2);
    let (lit_l, _) = render_pcm(lit_dyn, 1.2);
    let base_ratio = slice_rms(&base_l, 0.50, 0.85) / slice_rms(&base_l, 0.0, 0.35).max(1e-6);
    let var_ratio = slice_rms(&var_l, 0.50, 0.85) / slice_rms(&var_l, 0.0, 0.35).max(1e-6);
    assert!(
        slice_rms(&var_l, 0.0, 0.9) > 0.02
            && var_ratio < base_ratio * 0.65
            && max_abs_diff(&var_l, &lit_l) < 1e-5,
        "RF-02.1: `.dynamics(0.65, 0.75)` must render audibly and compress velocity ratio (base_ratio={base_ratio:.3}, var_ratio={var_ratio:.3})"
    );

    // 2. `.nudge(+30ms)` on both literal and named variable
    let base_nudge = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(attack: 2ms, decay: 90ms, sustain: 0.5, release: 10ms)\np = [C3 _ _ _  C3 _ _ _]\nlead p\n";
    let var_nudge = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(attack: 2ms, decay: 90ms, sustain: 0.5, release: 10ms)\np = [C3 _ _ _  C3 _ _ _]\nr = p.nudge(+30ms)\nlead r\n";
    let lit_nudge = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(attack: 2ms, decay: 90ms, sustain: 0.5, release: 10ms)\nlead [C3 _ _ _  C3 _ _ _].nudge(+30ms)\n";
    assert_zero_diags("nudge_on_ident", var_nudge);
    assert_zero_diags("nudge_on_lit", lit_nudge);
    let (bn_l, _) = render_pcm(base_nudge, 1.0);
    let (vn_l, _) = render_pcm(var_nudge, 1.0);
    let (ln_l, _) = render_pcm(lit_nudge, 1.0);
    assert!(
        slice_rms(&vn_l, 0.0, 0.8) > 0.02
            && slice_rms(&vn_l, 0.0, 0.025) < slice_rms(&bn_l, 0.0, 0.025) * 0.25
            && max_abs_diff(&bn_l, &vn_l) > 0.05
            && max_abs_diff(&vn_l, &ln_l) < 1e-5,
        "RF-02.1: `.nudge(+30ms)` on pattern value must delay note onset by 30ms without silencing"
    );

    // 3. `.accent(every: 2, boost: 1.8)` on named pattern variable
    let base_acc = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(attack: 2ms, decay: 80ms, sustain: 0.6, release: 10ms)\np = [C3@0.4 _ _ _  C3@0.4 _ _ _  C3@0.4 _ _ _  C3@0.4 _ _ _]\nlead p\n";
    let var_acc = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(attack: 2ms, decay: 80ms, sustain: 0.6, release: 10ms)\np = [C3@0.4 _ _ _  C3@0.4 _ _ _  C3@0.4 _ _ _  C3@0.4 _ _ _]\nr = p.accent(every: 2, boost: 1.8)\nlead r\n";
    assert_zero_diags("accent_on_ident", var_acc);
    let (ba_l, _) = render_pcm(base_acc, 2.0);
    let (va_l, _) = render_pcm(var_acc, 2.0);
    assert!(
        max_abs_diff(&ba_l, &va_l) > 0.03,
        "RF-02.2: `.accent(every: 2, boost: 1.8)` on pattern value must audibly boost accented steps"
    );

    // 4. `.convolution(ir: "vocal_chop_1.wav", mix: 1.0)`
    let conv_ir = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(decay: 150ms).convolution(ir: \"vocal_chop_1.wav\", mix: 1.0)\nlead [C3 _ _ _  _ _ _ _]\n";
    let conv_no_ir = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(decay: 150ms).convolution(mix: 1.0)\nlead [C3 _ _ _  _ _ _ _]\n";
    assert_zero_diags("convolution_ir", conv_ir);
    let (ir_l, _) = render_pcm(conv_ir, 1.0);
    let (noir_l, _) = render_pcm(conv_no_ir, 1.0);
    assert!(
        slice_rms(&ir_l, 0.0, 0.9) > 0.005 && max_abs_diff(&ir_l, &noir_l) > 0.02,
        "RF-02.3: `.convolution(ir: \"vocal_chop_1.wav\", mix: 1.0)` must load IR partitions and render non-silent convolved audio"
    );
}

#[test]
fn rf03_step_modifier_order_length_then_lock_and_reverse_bool_lock() {
    let low_cut = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(cutoff: 2khz, res: 0.25, sustain: 0.9)\nlead [C3:4(cutoff: 500hz) _ _ _ _  _ _ _ _  _ _ _ _]\n";
    let high_cut = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(cutoff: 2khz, res: 0.25, sustain: 0.9)\nlead [C3:4(cutoff: 6khz) _ _ _ _  _ _ _ _  _ _ _ _]\n";
    let plain_len = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(cutoff: 6khz, res: 0.25, sustain: 0.9)\nlead [C3:4 _ _ _ _  _ _ _ _  _ _ _ _]\n";
    assert_zero_diags("c3_len4_lock_500hz", low_cut);
    assert_zero_diags("c3_len4_lock_6khz", high_cut);
    let (low_l, _) = render_pcm(low_cut, 1.0);
    let (high_l, _) = render_pcm(high_cut, 1.0);
    let (plain_l, _) = render_pcm(plain_len, 1.0);
    let hf_low = hf_brightness_ratio(&low_l, 0.05, 0.45);
    let hf_high = hf_brightness_ratio(&high_l, 0.05, 0.45);
    assert!(
        max_abs_diff(&low_l, &high_l) > 0.05 && hf_high > hf_low * 1.8,
        "RF-03.1: `C3:4(cutoff: ...)` must apply cutoff lock (maxDiff={}, hf_low={hf_low:.4}, hf_high={hf_high:.4})",
        max_abs_diff(&low_l, &high_l)
    );
    assert!(
        slice_rms(&high_l, 0.30, 0.45) > slice_rms(&plain_l, 0.30, 0.45) * 0.75,
        "RF-03.1: `C3:4(cutoff: ...)` must preserve 4-step (1-beat = 0.5s) duration"
    );

    // Also verify `@vel(lock)`, `?prob(lock)`, and `F#2->A2(lock)` compile with 0 diags.
    assert_zero_diags(
        "all_modifier_orders_with_lock",
        "bpm: 120\nlead = Saw(glide: 40ms)\nlead [C3:2@0.8?1.0(cutoff: 4khz) _ F#2->A2(cutoff: 3khz) _]\n",
    );

    // `0(reverse: true)` must match `0.rev` and differ from forward `0`.
    let fwd_slice = "bpm: 120\nmastering: #raw\nautomix: false\ns = Sample(\"vocal_chop_1.wav\").slice(4)\ns [0 _ _ _]\n";
    let rev_dot = "bpm: 120\nmastering: #raw\nautomix: false\ns = Sample(\"vocal_chop_1.wav\").slice(4)\ns [0.rev _ _ _]\n";
    let rev_bool = "bpm: 120\nmastering: #raw\nautomix: false\ns = Sample(\"vocal_chop_1.wav\").slice(4)\ns [0(reverse: true) _ _ _]\n";
    assert_zero_diags("slice_reverse_bool", rev_bool);
    let (fwd_l, _) = render_pcm(fwd_slice, 0.5);
    let (dot_l, _) = render_pcm(rev_dot, 0.5);
    let (bool_l, _) = render_pcm(rev_bool, 0.5);
    assert!(
        max_abs_diff(&fwd_l, &bool_l) > 0.05 && max_abs_diff(&dot_l, &bool_l) < 1e-5,
        "RF-03.2: `0(reverse: true)` must reverse slice playback identically to `0.rev` (diff_vs_fwd={}, diff_vs_rev={})",
        max_abs_diff(&fwd_l, &bool_l),
        max_abs_diff(&dot_l, &bool_l)
    );
}

#[test]
fn rf04_bridge_wavetable_position_additive_harmonics_and_waveguide_params() {
    // 1. Wavetable `position:` maps to serialized `morph` parameter
    let wt_res = compile("bpm: 120\nwt = Wavetable(position: 0.72)\nwt [C3 _ _ _]\n");
    assert!(wt_res.diagnostics.is_empty(), "{:?}", wt_res.diagnostics);
    let Some(wt_graph) = wt_res.graph else {
        panic!("expected Wavetable graph");
    };
    let (serialized, name_to_id) = compile_to_serialized_graph(&wt_graph);
    let wt_id = name_to_id["wt"];
    let morph_val = serialized.nodes[&wt_id]
        .parameters
        .get("morph")
        .copied()
        .unwrap_or(-1.0);
    assert!(
        (morph_val - 0.72).abs() < 1e-4,
        "RF-04.2: Wavetable(position: 0.72) must map to engine 'morph' = 0.72, got {morph_val}"
    );

    // 2. Additive(harmonics: 1) vs Additive(harmonics: 16)
    let add_1 =
        "bpm: 120\nmastering: #raw\nautomix: false\na = Additive(harmonics: 1)\na [C3:4 _ _ _]\n";
    let add_16 =
        "bpm: 120\nmastering: #raw\nautomix: false\na = Additive(harmonics: 16)\na [C3:4 _ _ _]\n";
    assert_zero_diags("additive_harmonics_1", add_1);
    assert_zero_diags("additive_harmonics_16", add_16);
    let (a1_l, _) = render_pcm(add_1, 0.8);
    let (a16_l, _) = render_pcm(add_16, 0.8);
    let hf_1 = hf_brightness_ratio(&a1_l, 0.05, 0.45);
    let hf_16 = hf_brightness_ratio(&a16_l, 0.05, 0.45);
    assert!(
        max_abs_diff(&a1_l, &a16_l) > 0.05 && hf_16 > hf_1 * 1.8,
        "RF-04.2: Additive(harmonics: 1) vs Additive(harmonics: 16) must render distinct harmonic spectra (diff={}, hf1={hf_1:.4}, hf16={hf_16:.4})",
        max_abs_diff(&a1_l, &a16_l)
    );

    // 3. Waveguide(decay:, brightness:) + rejection of dead attack/sustain/release/voices
    let wg_short = "bpm: 120\nmastering: #raw\nautomix: false\nwg = Waveguide(decay: 0.1, brightness: 0.2)\nwg [C3 _ _ _  _ _ _ _]\n";
    let wg_long = "bpm: 120\nmastering: #raw\nautomix: false\nwg = Waveguide(decay: 0.95, brightness: 0.9)\nwg [C3 _ _ _  _ _ _ _]\n";
    assert_zero_diags("waveguide_short", wg_short);
    assert_zero_diags("waveguide_long", wg_long);
    let (wgs_l, _) = render_pcm(wg_short, 1.0);
    let (wgl_l, _) = render_pcm(wg_long, 1.0);
    assert!(
        max_abs_diff(&wgs_l, &wgl_l) > 0.02,
        "RF-04.3: Waveguide(decay:, brightness:) must map onto feedback/tone and produce distinct PCM"
    );
    for dead_param in [
        "attack: 10ms",
        "sustain: 0.5",
        "release: 100ms",
        "voices: 4",
    ] {
        assert_strict_error(
            dead_param,
            &format!("bpm: 120\nwg = Waveguide({dead_param})\nwg [C3 _ _ _]\n"),
        );
    }
}

#[test]
fn rf05_direct_and_nested_appendix_b_removed_spellings() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "r14_caret_pitch_slice",
            "bpm: 120\ns = Sample(\"vocal_chop_1.wav\").slice(16)\ns [0 1 12^+5 3]\n",
            "pitch:",
        ),
        (
            "r19_lower_voice",
            "bpm: 120\nvox = voice(voice: #nova)\nvox [C4 _ _ _]\n",
            "Voice",
        ),
        (
            "r19_voice_lyric_array",
            "bpm: 120\nvox = Voice()\nvox [C4:4 D4:4]\n    [\"we\", \"are\"]\n",
            "lyric",
        ),
        (
            "r24_video_preset",
            "bpm: 120\nvis = VideoOut(preset: #neon_tunnel)\n",
            "scene:",
        ),
        (
            "r24_shr_stem",
            "bpm: 120\nk = Drum(#kick)\nvis = VideoOut(scene: #neon_tunnel)\nk >> vis.stem(1)\nk [X _ _ _]\n",
            ".env",
        ),
        (
            "nest_fn_removed_param",
            "bpm: 120\nfn make_lead() {\n    Saw(cut: 800hz, resonance: 0.5)\n}\nlead = make_lead()\nlead [C3 _ _ _]\n",
            "cutoff",
        ),
        (
            "nest_macro_removed_param",
            "bpm: 120\nx = Saw()\nmacro m = 0.5 { x.cut: 200hz..2khz }\nx [C3 _ _ _]\n",
            "cutoff",
        ),
        (
            "nest_song_lane_removed_param",
            "bpm: 120\nx = Saw()\n#v 4bars { x [C3 _ _ _] }\nsong {\n    #v\n    x.cut 1: 400hz 5: 2khz\n}\n",
            "cutoff",
        ),
        (
            "nest_song_clip_removed_length_prop",
            "bpm: 120\nx = Saw()\n#v 4bars { x [C3 _ _ _] }\nsong {\n    #v length: 2bars\n}\n",
            "dur",
        ),
        (
            "nest_song_clip_dot_unit",
            "bpm: 120\nx = Saw()\n#v 4bars { x [C3 _ _ _] }\nsong {\n    #v dur: 2.bars\n}\n",
            "bars",
        ),
        (
            "nest_mix_dot_db",
            "bpm: 120\nk = Drum(#kick)\nk [X _ _ _]\nmix {\n    k -2.db\n}\n",
            "db",
        ),
        (
            "nest_live_dot_unit",
            "bpm: 120\nk = Drum(#kick)\n#v 4bars { k [X _ _ _] }\nlive {\n    launch: 1.bar\n    #v then stop\n}\n",
            "bar",
        ),
    ];

    for &(name, src, hint) in cases {
        assert_removed_spelling(name, src, hint);
    }

    // Speech-vocoder `Voice(phrase: ...)` kwargs (`bars:`, `pitch:`, `slice:`) stay valid in Shard 1.
    let vitalic_phrase = "bpm: 128\nvox = Voice(phrase: \"stamina\", voice: #robot, pitch: C3, bars: 2, slice: 4)\nvox [0 1 2 3]\n";
    let vit_res = compile(vitalic_phrase);
    assert!(
        vit_res
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "RF-05: Voice(phrase: ...) speech-vocoder kwargs must remain error-free in Shard 1, got: {:?}",
        vit_res.diagnostics
    );
}

#[test]
fn rf06_unknown_section_video_scene_live_commands_and_macro_song_quantize_targets() {
    let error_probes: &[(&str, &str)] = &[
        (
            "section_video_fake_scene",
            "bpm: 120\nvis = VideoOut()\n#v 4bars {\n    vis #fake_scene_xyz\n}\n",
        ),
        (
            "file_live_cmd_play",
            "bpm: 120\nk = Drum(#kick)\n#drop 4bars { k [X _ _ _] }\nplay #drop\n",
        ),
        (
            "file_live_cmd_go",
            "bpm: 120\nk = Drum(#kick)\n#drop 4bars { k [X _ _ _] }\ngo 49\n",
        ),
        (
            "file_live_cmd_stop",
            "bpm: 120\nk = Drum(#kick)\nk [X _ _ _]\nstop\n",
        ),
        (
            "file_live_cmd_back",
            "bpm: 120\nk = Drum(#kick)\nk [X _ _ _]\nback\n",
        ),
        (
            "file_live_cmd_record",
            "bpm: 120\nk = Drum(#kick)\nk [X _ _ _]\nrecord\n",
        ),
        (
            "macro_unknown_param",
            "bpm: 120\nx = Saw()\nmacro m = 0.5 { x.totally_fake_param: 0..1 }\nx [C3 _ _ _]\n",
        ),
        (
            "song_unknown_track_row",
            "bpm: 120\nx = Saw()\n#v 4bars { x [C3 _ _ _] }\nsong {\n    #v\n    fake_track 1 #v\n}\n",
        ),
        (
            "song_unknown_lane_track",
            "bpm: 120\nx = Saw()\n#v 4bars { x [C3 _ _ _] }\nsong {\n    #v\n    fake_track.cutoff 1: 200hz 5: 2khz\n}\n",
        ),
        (
            "song_unknown_lane_param",
            "bpm: 120\nx = Saw()\n#v 4bars { x [C3 _ _ _] }\nsong {\n    #v\n    x.totally_fake_param 1: 0 5: 1\n}\n",
        ),
        (
            "song_unknown_clip_prop",
            "bpm: 120\nx = Saw()\n#v 4bars { x [C3 _ _ _] }\nsong {\n    #v totally_fake_prop: 1\n}\n",
        ),
        (
            "song_unknown_warp_tag",
            "bpm: 120\na = Audio()\n#v 4bars { }\nsong {\n    #v\n    a 1 \"vocal_chop_1.wav\" warp: #fake_warp\n}\n",
        ),
        (
            "song_unknown_transition_tag",
            "bpm: 120\nvis = VideoOut()\n#v 4bars { }\nsong {\n    #v\n    vis 1 #neon_tunnel transition: #fake_trans\n}\n",
        ),
        (
            "song_unknown_lane_curve_tag",
            "bpm: 120\nx = Saw()\n#v 4bars { x [C3 _ _ _] }\nsong {\n    #v\n    x.cutoff 1: 400hz 5: 2khz #fake_curve\n}\n",
        ),
        (
            "quantize_unknown_tag",
            "bpm: 120\nx = Saw()\nx [C3 D3 E3].quantize(#fake_quant)\n",
        ),
    ];

    for &(name, src) in error_probes {
        assert_strict_error(name, src);
    }
}

#[test]
fn rf07_and_rf09_tona_fmt_fix_rewrites_copy_override_order5_and_undocumented_names() {
    // 1. `75%` outside `[...]` -> `0.75`
    let fixed_pct =
        tona_fmt_fix("bpm: 120\nx = Saw(cutoff: 400.hz).reverb(mix: 75%)\nx [C3 _ _ _]\n");
    assert!(
        fixed_pct.contains("0.75") && !fixed_pct.contains("75%"),
        "RF-07.1: expected `75%` -> `0.75`, got:\n{fixed_pct}"
    );
    assert_zero_diags("fixed_pct_compiles", &fixed_pct);

    // 2. `k.duck [a b]` -> `k.duck(a, b)`
    let fixed_duck = tona_fmt_fix(
        "bpm: 120\nk = Drum(#kick)\na = Saw()\nb = Saw()\nk.duck [a b]\nk [X _ _ _]\na [C2 _ _ _]\nb [C3 _ _ _]\n",
    );
    assert!(
        fixed_duck.contains("k.duck(a, b)"),
        "RF-07.2: expected `k.duck(a, b)`, got:\n{fixed_duck}"
    );
    assert_zero_diags("fixed_duck_compiles", &fixed_duck);

    // 3. `.pitch_lock` kwargs `key:`/`formant_shift:`/`pitch_shift:` -> `root:`/`formant:`/`transpose:`
    let fixed_pl = tona_fmt_fix(
        "bpm: 120\nvox = Voice().pitch_lock(#scale, key: C3, formant_shift: 2, pitch_shift: 2)\nvox [C4 _ _ _]\n",
    );
    assert!(
        fixed_pl.contains("root: C3")
            && fixed_pl.contains("formant: 2")
            && fixed_pl.contains("transpose: 2"),
        "RF-07.3: expected canonical `.pitch_lock` kwargs, got:\n{fixed_pl}"
    );
    assert_zero_diags("fixed_pitch_lock_compiles", &fixed_pl);

    // 4. Standalone `PitchLock(#scale)` must NOT be lowercased into invalid `pitch_lock(#scale)`
    let fixed_standalone_pl = tona_fmt_fix("bpm: 120\np = PitchLock(#scale)\n");
    assert!(
        !fixed_standalone_pl.contains("= pitch_lock("),
        "RF-07.4: standalone `PitchLock(...)` must not be corrupted into `= pitch_lock(...)`, got:\n{fixed_standalone_pl}"
    );

    // 5. `tona_fmt` keeps `kick2 = kick { decay: 80ms }` in Order 5 AFTER `kick = Drum(...)`
    let copy_override_src = "bpm: 128\nriff = [C3 _ Eb3 G3]\nkick = Drum(#kick, punch: 0.85, decay: 220ms)\nkick2 = kick { decay: 80ms }\nbass = Saw(cutoff: 320hz)\n#v 4bars {\n    kick [X _ _ _]\n    kick2 [_ _ x _]\n    bass riff\n}\n";
    let formatted = tona_fmt(copy_override_src);
    let riff_pos = formatted.find("riff").expect("riff present in formatted");
    let kick_pos = formatted
        .find("kick  =")
        .or_else(|| formatted.find("kick ="))
        .expect("kick present in formatted");
    let kick2_pos = formatted
        .find("kick2 =")
        .expect("kick2 present in formatted");
    assert!(
        riff_pos < kick_pos && kick_pos < kick2_pos,
        "RF-07.5: `kick2 = kick {{ ... }}` must stay in Order 5 after `kick = Drum(...)`, got:\n{formatted}"
    );
    assert_eq!(
        tona_fmt(&formatted),
        formatted,
        "RF-07.5: tona_fmt must be idempotent on track copy-override"
    );
    assert_zero_diags("copy_override_formatted_compiles", &formatted);

    // 6. `docs/reference/undocumented_names.md` must omit removed Appendix B `tune` and `dotted`
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let undoc_path = manifest_dir.join("../../docs/reference/undocumented_names.md");
    let undoc = match fs::read_to_string(&undoc_path) {
        Ok(text) => text,
        Err(err) => panic!("Failed to read {}: {err}", undoc_path.display()),
    };
    assert!(
        !undoc.contains("brightness / q / tune") && !undoc.contains("measures / dotted"),
        "RF-09.4: docs/reference/undocumented_names.md still lists removed Appendix B `tune` or `dotted`"
    );
}

fn ensure_flm_voice_cache_for_spec_tests() {
    if audio_engine::dsp::vocal_synth::is_ferrislm_pocket_tts_available() {
        return;
    }
    let cache_dir = std::env::temp_dir().join("flm_voice_cache");
    if let Err(err) = fs::create_dir_all(&cache_dir) {
        panic!("Failed to create {}: {err}", cache_dir.display());
    }
    let seed_wav = cache_dir.join("flm_pocket_conformance_seed.wav");
    if !seed_wav.exists() {
        let sample_src =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/samples/vocal_chop_1.wav");
        if let Err(err) = fs::copy(&sample_src, &seed_wav) {
            panic!(
                "Failed to copy {} to {}: {err}",
                sample_src.display(),
                seed_wav.display()
            );
        }
    }
    // SAFETY: Test-scoped initialization of FLM_VOICE_CACHE_DIR so `model: #flm` snippets compile cleanly.
    unsafe {
        std::env::set_var("FLM_VOICE_CACHE_DIR", &cache_dir);
    }
}

fn extract_fenced_tona_blocks(markdown: &str) -> Vec<(usize, String)> {
    let mut blocks = Vec::new();
    let mut in_block = false;
    let mut start_line = 0_usize;
    let mut current = String::new();

    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim();
        if !in_block && trimmed == "```tona" {
            in_block = true;
            start_line = idx + 1;
            current.clear();
        } else if in_block && trimmed == "```" {
            in_block = false;
            blocks.push((start_line, current.clone()));
        } else if in_block {
            current.push_str(line);
            current.push('\n');
        }
    }
    blocks
}

fn collect_doc_block_failures(doc_label: &str, blocks: &[(usize, String)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (idx, (start_line, block)) in blocks.iter().enumerate() {
        let res = compile(block);
        let bad_diags: Vec<_> = res
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
            .collect();
        if !bad_diags.is_empty() {
            failures.push(format!(
                "{doc_label} block #{} (L{start_line}) emitted compile diagnostics: {bad_diags:?}",
                idx + 1
            ));
        }
        let formatted = format_script(block);
        if formatted != *block {
            failures.push(format!(
                "{doc_label} block #{} (L{start_line}) failed format_script(&block) == block:\n--- ACTUAL ---\n{block}--- FORMATTED ---\n{formatted}",
                idx + 1
            ));
        }
    }
    failures
}

#[test]
fn rf08_all_spec_and_grammar_tona_blocks_compile_and_pass_tona_fmt_check() {
    ensure_flm_voice_cache_for_spec_tests();
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let spec_content = match fs::read_to_string(manifest_dir.join("SPEC.md")) {
        Ok(s) => s,
        Err(err) => panic!("Failed to read SPEC.md: {err}"),
    };
    let grammar_content = match fs::read_to_string(manifest_dir.join("GRAMMAR.md")) {
        Ok(s) => s,
        Err(err) => panic!("Failed to read GRAMMAR.md: {err}"),
    };

    let spec_blocks = extract_fenced_tona_blocks(&spec_content);
    let grammar_blocks = extract_fenced_tona_blocks(&grammar_content);
    assert_eq!(
        spec_blocks.len(),
        27,
        "Expected 27 fenced ```tona blocks in SPEC.md"
    );
    assert_eq!(
        grammar_blocks.len(),
        10,
        "Expected 10 fenced ```tona blocks in GRAMMAR.md"
    );

    let mut failures = collect_doc_block_failures("SPEC.md", &spec_blocks);
    failures.extend(collect_doc_block_failures("GRAMMAR.md", &grammar_blocks));

    assert!(
        failures.is_empty(),
        "RF-08: {} fenced tona block check(s) failed:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

#[test]
fn rf09_spec_clarity_headings_flm_rvq_preservation_and_zero_contradictions() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let spec = match fs::read_to_string(manifest_dir.join("SPEC.md")) {
        Ok(s) => s,
        Err(err) => panic!("Failed to read SPEC.md: {err}"),
    };

    let line_count = spec.lines().count();
    assert!(
        line_count < 1180,
        "SPEC.md must remain strictly < 1,180 lines (got {line_count})"
    );

    for sec_num in 1..=20 {
        let prefix = format!("\n## {sec_num}. ");
        assert!(
            spec.contains(&prefix),
            "SPEC.md missing section heading `## {sec_num}. `"
        );
    }
    for appendix in [
        "# Appendix A — Grammar summary",
        "# Appendix B — Removed spellings",
        "# Appendix C — Moved out of this spec",
    ] {
        assert!(spec.contains(appendix), "SPEC.md missing `{appendix}`");
    }

    // Preserve ML.73 #flm_rvq / #edge0 content in §14.4
    assert!(
        spec.contains("#flm_rvq") && spec.contains("#edge0"),
        "SPEC.md §14.4 must preserve ML.73 #flm_rvq and #edge0 documentation"
    );

    // RF-09.1..4 clarity & zero compiler contradictions
    assert!(
        !spec.contains("pan(-0.3)"),
        "RF-09.3: SPEC.md §8.2 must not use removed `pan(-0.3)` illustration"
    );
    assert!(
        !spec.contains("`scene:` aliases `palette:` `preset:`")
            && spec.contains("`palette:` / `preset:` on `VideoOut`")
            && spec.contains("`theme:` / `scene:`"),
        "RF-09.2: Appendix B Row 24 must map `palette:` -> `theme:` and `preset:` -> `scene:`"
    );
    assert!(
        spec.contains("Voice(phrase: ..., bars:, line_dur:, pitch:, slice:)"),
        "RF-09.4: SPEC.md §14.4 must document speech-phrase `Voice(phrase: ..., bars:, line_dur:, pitch:, slice:)`"
    );
    let Some(app_b_idx) = spec.find("# Appendix B — Removed spellings") else {
        panic!("Appendix B heading missing");
    };
    let app_b = &spec[app_b_idx..];
    let Some(voice_row) = app_b
        .lines()
        .find(|l| l.contains("`Voice(\"words\", ...)`"))
    else {
        panic!("Appendix B Voice row missing");
    };
    assert!(
        voice_row.contains("`voice(...)`")
            && voice_row.contains("`[\"we\", \"are\"]`")
            && !voice_row.contains("`bars:`")
            && !voice_row.contains("`line_dur:`")
            && !voice_row.contains("`pitch:`")
            && !voice_row.contains("`slice:`"),
        "RF-09.4: Appendix B Row 19 must keep `voice(...)` and lyric arrays while omitting live speech-phrase kwargs: {voice_row}"
    );

    // Formatter edge-case guards for SPEC.md §17 (`///` doc comment) and §5.4 (`.vel(0.3 -> 1)`)
    let doc_preset = "/// Warm electric piano.\npreset Rhodes = PolySynth(waveform: #tine_piano)\n";
    assert_eq!(format_script(doc_preset), doc_preset);
    let ornaments = "lead.arp(\n    Cm9,\n    1/16,\n    mode: #updown,\n    octaves: 2,\n)\nsnare.roll(16, dur: 2bars).vel(0.3 -> 1)\n";
    assert_eq!(format_script(ornaments), ornaments);
}

#[test]
fn rf02_4_lfo_snh_and_smooth_random_compile_and_modulate_distinctly() {
    let base_script = "bpm: 120\nmastering: #raw\nautomix: false\nlead = Saw(cutoff: 1200hz, filter_env_amount: 0, vel_to_cutoff: 0, sustain: 1.0)\n#v 1bar {\n    lead [C3:16]\n}\n";
    let snh_script = "bpm: 120\nmastering: #raw\nautomix: false\nwob = Lfo(rate: 4hz, shape: #snh)\nlead = Saw(cutoff: 1200hz, filter_env_amount: 0, vel_to_cutoff: 0, sustain: 1.0)\nwob * 600hz -> lead.cutoff\n#v 1bar {\n    lead [C3:16]\n}\n";
    let smooth_script = "bpm: 120\nmastering: #raw\nautomix: false\nwob = Lfo(rate: 4hz, shape: #smooth_random)\nlead = Saw(cutoff: 1200hz, filter_env_amount: 0, vel_to_cutoff: 0, sustain: 1.0)\nwob * 600hz -> lead.cutoff\n#v 1bar {\n    lead [C3:16]\n}\n";

    assert_zero_diags("lfo_snh_named", snh_script);
    assert_zero_diags("lfo_smooth_random_named", smooth_script);
    assert_zero_diags(
        "lfo_snh_and_smooth_random_positional",
        "bpm: 120\na = Lfo(4hz, 0.8, #snh)\nb = Lfo(4hz, 0.8, #smooth_random)\n",
    );

    let (base_l, _) = render_pcm(base_script, 1.8);
    let (snh_l, _) = render_pcm(snh_script, 1.8);
    let (smooth_l, _) = render_pcm(smooth_script, 1.8);

    assert!(
        slice_rms(&snh_l, 0.05, 1.7) > 0.02 && slice_rms(&smooth_l, 0.05, 1.7) > 0.02,
        "RF-02.4: #snh and #smooth_random LFO-modulated Saw() must render non-silent audio"
    );
    let diff_snh_vs_base = max_abs_diff(&base_l, &snh_l);
    let diff_smooth_vs_base = max_abs_diff(&base_l, &smooth_l);
    let diff_snh_vs_smooth = max_abs_diff(&snh_l, &smooth_l);
    assert!(
        diff_snh_vs_base > 0.02 && diff_smooth_vs_base > 0.02 && diff_snh_vs_smooth > 0.02,
        "RF-02.4: #snh and #smooth_random must modulate distinctly vs unmodulated and each other (snh_vs_base={diff_snh_vs_base:.5}, smooth_vs_base={diff_smooth_vs_base:.5}, snh_vs_smooth={diff_snh_vs_smooth:.5})"
    );
}

#[test]
fn rf03_3_step_lock_pressure_modulates_polysynth_out_of_the_box() {
    let plain_script =
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw()\n#v 1bar {\n    x [C3 C3 _ _]\n}\n";
    let press_script = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw()\n#v 1bar {\n    x [C3(pressure: 0.9) C3 _ _]\n}\n";

    assert_zero_diags("pressure_step_lock_plain", plain_script);
    assert_zero_diags("pressure_step_lock_0_9", press_script);

    let (plain_l, _) = render_pcm(plain_script, 1.2);
    let (press_l, _) = render_pcm(press_script, 1.2);

    let step1_end = ((0.45 * TEST_SAMPLE_RATE) as usize).min(plain_l.len());
    let step1_diff = max_abs_diff(&plain_l[..step1_end], &press_l[..step1_end]);
    assert!(
        slice_rms(&press_l, 0.02, 0.45) > 0.02 && step1_diff > 0.02,
        "RF-03.3: `C3(pressure: 0.9)` on default `Saw()` must audibly modulate step 1 out of the box (step1_diff={step1_diff:.6})"
    );
}

#[test]
fn rf04_1_wavetable_position_and_morph_modulate_rendered_audio() {
    let pos_0 = "bpm: 120\nmastering: #raw\nautomix: false\nwt = Wavetable(position: 0.0)\nwt [C3:4 _ _ _]\n";
    let pos_9 = "bpm: 120\nmastering: #raw\nautomix: false\nwt = Wavetable(position: 0.9)\nwt [C3:4 _ _ _]\n";
    let morph_0 =
        "bpm: 120\nmastering: #raw\nautomix: false\nwt = Wavetable(morph: 0.0)\nwt [C3:4 _ _ _]\n";
    let morph_9 =
        "bpm: 120\nmastering: #raw\nautomix: false\nwt = Wavetable(morph: 0.9)\nwt [C3:4 _ _ _]\n";

    assert_zero_diags("wavetable_position_0", pos_0);
    assert_zero_diags("wavetable_position_9", pos_9);
    assert_zero_diags("wavetable_morph_0", morph_0);
    assert_zero_diags("wavetable_morph_9", morph_9);

    let (pos0_l, _) = render_pcm(pos_0, 0.8);
    let (pos9_l, _) = render_pcm(pos_9, 0.8);
    let (morph0_l, _) = render_pcm(morph_0, 0.8);
    let (morph9_l, _) = render_pcm(morph_9, 0.8);

    assert!(
        slice_rms(&pos0_l, 0.05, 0.45) > 0.02 && slice_rms(&pos9_l, 0.05, 0.45) > 0.02,
        "RF-04.1: Wavetable(position:) must render non-silent audio"
    );
    let diff_pos = max_abs_diff(&pos0_l, &pos9_l);
    let diff_morph = max_abs_diff(&morph0_l, &morph9_l);
    let diff_alias_parity = max_abs_diff(&pos9_l, &morph9_l);
    assert!(
        diff_pos > 0.05 && diff_morph > 0.05 && diff_alias_parity < 1e-5,
        "RF-04.1: Wavetable position:/morph: 0.0 vs 0.9 must produce genuinely distinct PCM (diff_pos={diff_pos:.6}, diff_morph={diff_morph:.6}, alias_parity={diff_alias_parity:.6})"
    );
}
