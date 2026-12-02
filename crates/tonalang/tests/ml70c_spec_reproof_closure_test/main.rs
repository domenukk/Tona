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
        r#"bpm: 120
kick = Drum(#kick)
kick [X _ _ _]
typo_bass [C2 _ E2 _]
"#,
    );
    assert_strict_error(
        "undeclared_section_pattern",
        r#"bpm: 120
kick = Drum(#kick)
#v 4bars {
    kick [X _ _ _]
    typo_bass [C2 _ E2 _]
}
"#,
    );
    assert_strict_error(
        "undeclared_section_ident_clip",
        r#"bpm: 120
riff = [C2 _ E2 _]
#v 4bars {
    typo_lead riff
}
"#,
    );
    assert_strict_error(
        "undeclared_subblock_pattern",
        r#"bpm: 120
kick = Drum(#kick)
#v 4bars {
    kick [X _ _ _]
    last(1bar) {
        typo_snare [x x X X]
    }
}
"#,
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
    let glyph_res = compile(
        r#"bpm: 120
lead = Saw()
lead [X _ x o]
"#,
    );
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
    let base_dyn = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(attack: 2ms, decay: 120ms, sustain: 0.7, release: 15ms)
p = [C3@0.12 _ _ _  C3@1.0 _ _ _  _ _ _ _  _ _ _ _]
lead p
"#;
    let var_dyn = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(attack: 2ms, decay: 120ms, sustain: 0.7, release: 15ms)
p = [C3@0.12 _ _ _  C3@1.0 _ _ _  _ _ _ _  _ _ _ _]
r = p.dynamics(0.65, 0.75)
lead r
"#;
    let lit_dyn = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(attack: 2ms, decay: 120ms, sustain: 0.7, release: 15ms)
lead [C3@0.12 _ _ _  C3@1.0 _ _ _  _ _ _ _  _ _ _ _].dynamics(0.65, 0.75)
"#;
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
    let base_nudge = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(attack: 2ms, decay: 90ms, sustain: 0.5, release: 10ms)
p = [C3 _ _ _  C3 _ _ _]
lead p
"#;
    let var_nudge = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(attack: 2ms, decay: 90ms, sustain: 0.5, release: 10ms)
p = [C3 _ _ _  C3 _ _ _]
r = p.nudge(+30ms)
lead r
"#;
    let lit_nudge = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(attack: 2ms, decay: 90ms, sustain: 0.5, release: 10ms)
lead [C3 _ _ _  C3 _ _ _].nudge(+30ms)
"#;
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
    let base_acc = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(attack: 2ms, decay: 80ms, sustain: 0.6, release: 10ms)
p = [C3@0.4 _ _ _  C3@0.4 _ _ _  C3@0.4 _ _ _  C3@0.4 _ _ _]
lead p
"#;
    let var_acc = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(attack: 2ms, decay: 80ms, sustain: 0.6, release: 10ms)
p = [C3@0.4 _ _ _  C3@0.4 _ _ _  C3@0.4 _ _ _  C3@0.4 _ _ _]
r = p.accent(every: 2, boost: 1.8)
lead r
"#;
    assert_zero_diags("accent_on_ident", var_acc);
    let (ba_l, _) = render_pcm(base_acc, 2.0);
    let (va_l, _) = render_pcm(var_acc, 2.0);
    assert!(
        max_abs_diff(&ba_l, &va_l) > 0.03,
        "RF-02.2: `.accent(every: 2, boost: 1.8)` on pattern value must audibly boost accented steps"
    );

    // 4. `.convolution(ir: "vocal_chop_1.wav", mix: 1.0)`
    let conv_ir = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(decay: 150ms).convolution(ir: "vocal_chop_1.wav", mix: 1.0)
lead [C3 _ _ _  _ _ _ _]
"#;
    let conv_no_ir = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(decay: 150ms).convolution(mix: 1.0)
lead [C3 _ _ _  _ _ _ _]
"#;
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
    let low_cut = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(cutoff: 2khz, res: 0.25, sustain: 0.9)
lead [C3:4(cutoff: 500hz) _ _ _ _  _ _ _ _  _ _ _ _]
"#;
    let high_cut = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(cutoff: 2khz, res: 0.25, sustain: 0.9)
lead [C3:4(cutoff: 6khz) _ _ _ _  _ _ _ _  _ _ _ _]
"#;
    let plain_len = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(cutoff: 6khz, res: 0.25, sustain: 0.9)
lead [C3:4 _ _ _ _  _ _ _ _  _ _ _ _]
"#;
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
        r#"bpm: 120
lead = Saw(glide: 40ms)
lead [C3:2@0.8?1.0(cutoff: 4khz) _ F#2->A2(cutoff: 3khz) _]
"#,
    );

    // `0(reverse: true)` must match `0.rev` and differ from forward `0`.
    let fwd_slice = r#"bpm: 120
mastering: #raw
automix: false
s = Sample("vocal_chop_1.wav").slice(4)
s [0 _ _ _]
"#;
    let rev_dot = r#"bpm: 120
mastering: #raw
automix: false
s = Sample("vocal_chop_1.wav").slice(4)
s [0.rev _ _ _]
"#;
    let rev_bool = r#"bpm: 120
mastering: #raw
automix: false
s = Sample("vocal_chop_1.wav").slice(4)
s [0(reverse: true) _ _ _]
"#;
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
    let wt_res = compile(
        r#"bpm: 120
wt = Wavetable(position: 0.72)
wt [C3 _ _ _]
"#,
    );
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
    let add_1 = r#"bpm: 120
mastering: #raw
automix: false
a = Additive(harmonics: 1)
a [C3:4 _ _ _]
"#;
    let add_16 = r#"bpm: 120
mastering: #raw
automix: false
a = Additive(harmonics: 16)
a [C3:4 _ _ _]
"#;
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
    let wg_short = r#"bpm: 120
mastering: #raw
automix: false
wg = Waveguide(decay: 0.1, brightness: 0.2)
wg [C3 _ _ _  _ _ _ _]
"#;
    let wg_long = r#"bpm: 120
mastering: #raw
automix: false
wg = Waveguide(decay: 0.95, brightness: 0.9)
wg [C3 _ _ _  _ _ _ _]
"#;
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
            &format!(
                r#"bpm: 120
wg = Waveguide({dead_param})
wg [C3 _ _ _]
"#
            ),
        );
    }
}

#[test]
fn rf05_direct_and_nested_appendix_b_removed_spellings() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "r14_caret_pitch_slice",
            r#"bpm: 120
s = Sample("vocal_chop_1.wav").slice(16)
s [0 1 12^+5 3]
"#,
            "pitch:",
        ),
        (
            "r19_lower_voice",
            r#"bpm: 120
vox = voice(voice: #nova)
vox [C4 _ _ _]
"#,
            "Voice",
        ),
        (
            "r19_voice_lyric_array",
            r#"bpm: 120
vox = Voice()
vox [C4:4 D4:4]
    ["we", "are"]
"#,
            "lyric",
        ),
        (
            "r24_video_preset",
            r#"bpm: 120
vis = VideoOut(preset: #neon_tunnel)
"#,
            "scene:",
        ),
        (
            "r24_shr_stem",
            r#"bpm: 120
k = Drum(#kick)
vis = VideoOut(scene: #neon_tunnel)
k >> vis.stem(1)
k [X _ _ _]
"#,
            ".env",
        ),
        (
            "nest_fn_removed_param",
            r#"bpm: 120
fn make_lead() {
    Saw(cut: 800hz, resonance: 0.5)
}
lead = make_lead()
lead [C3 _ _ _]
"#,
            "cutoff",
        ),
        (
            "nest_macro_removed_param",
            r#"bpm: 120
x = Saw()
macro m = 0.5 { x.cut: 200hz..2khz }
x [C3 _ _ _]
"#,
            "cutoff",
        ),
        (
            "nest_song_lane_removed_param",
            r#"bpm: 120
x = Saw()
#v 4bars { x [C3 _ _ _] }
song {
    #v
    x.cut 1: 400hz 5: 2khz
}
"#,
            "cutoff",
        ),
        (
            "nest_song_clip_removed_length_prop",
            r#"bpm: 120
x = Saw()
#v 4bars { x [C3 _ _ _] }
song {
    #v length: 2bars
}
"#,
            "dur",
        ),
        (
            "nest_song_clip_dot_unit",
            r#"bpm: 120
x = Saw()
#v 4bars { x [C3 _ _ _] }
song {
    #v dur: 2.bars
}
"#,
            "bars",
        ),
        (
            "nest_mix_dot_db",
            r#"bpm: 120
k = Drum(#kick)
k [X _ _ _]
mix {
    k -2.db
}
"#,
            "db",
        ),
        (
            "nest_live_dot_unit",
            r#"bpm: 120
k = Drum(#kick)
#v 4bars { k [X _ _ _] }
live {
    launch: 1.bar
    #v then stop
}
"#,
            "bar",
        ),
    ];

    for &(name, src, hint) in cases {
        assert_removed_spelling(name, src, hint);
    }

    // Speech-vocoder `Voice(phrase: ...)` kwargs (`bars:`, `pitch:`, `slice:`) stay valid in Shard 1.
    let voice_phrase = r#"bpm: 128
vox = Voice(phrase: "stamina", voice: #robot, pitch: C3, bars: 2, slice: 4)
vox [0 1 2 3]
"#;
    let voice_res = compile(voice_phrase);
    assert!(
        voice_res
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "RF-05: Voice(phrase: ...) speech-vocoder kwargs must remain error-free in Shard 1, got: {:?}",
        voice_res.diagnostics
    );
}

mod part2;
