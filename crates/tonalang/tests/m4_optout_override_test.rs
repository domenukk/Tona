//! M4 — Customization, Opt-out & Overrides.
//!
//! Genuine behavioral tests for the M4 feature set. Each test states, in its name and
//! body, exactly what breaks if it fails:
//!
//! * `automix: off` — disables the WHOLE auto mix/master interpose (no auto role-gain, no
//!   auto `Mixer`, no auto `MasterBus` tonal mastering), while KEEPING the in-graph
//!   DC-blocker and the final true-peak safety clamp.
//! * `mastering: raw` — disables ONLY the `MasterBus` mastering (EQ/comp/limiter, spectral
//!   auto-EQ, exciter, mono maker, loudness auto-makeup), keeping the mix interpose
//!   (`Mixer`/sends/`LufsMeter`) plus DC-block and true-peak safety.
//! * Overrides — explicit user params (per-instrument `gain`/`volume`/`level` aliases,
//!   `let master = MasterBus { .. }`) WIN over the auto system and over the opt-outs; partial
//!   master overrides preserve the other warm-mastering defaults.
//! * Non-breaking — the interpose retargets only terminal-targeting plain-audio hops to the
//!   mixer; explicit chains, modulation/`target_param` edges and series-compressor sidechain
//!   routing are preserved.
//! * Diagnostics — compile errors use the lowercase canonical severity (`"error"`); unknown
//!   directive values warn (not error) and are ignored.
//!
//! All renders use the realtime `render_offline` path (no post-processing), so structural
//! and audible assertions here are exactly the live == render signal.

use tonalang::{
    DiagnosticCode,
    analysis::{AudioAnalysisReport, AudioAnalyzer},
    compile,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{MODULE_LUFS_METER, MODULE_MIXER, NODE_MASTER, SEVERITY_ERROR},
    },
};

/// Pinned sample rate (the analyzer's K-weighting is tuned for 48 kHz).
const SR: f32 = 48_000.0;
/// Render length for A/B audible-delta and safety assertions. Long enough for the mastering
/// chain / meters to settle, short enough to keep the suite fast.
const RENDER_SECS: f32 = 2.5;
/// The auto-mixer node id created by the interpose (mirrors `mix_master::AUTO_MIXER_ID`).
const AUTO_MIXER_ID: &str = "__automix";
/// Minimum relative-RMS difference (fraction of the default render's RMS) that proves an
/// opt-out genuinely changed the *rendered signal*. We measure the RMS of the sample-wise
/// difference `default - optout`, not the gross RMS: the final true-peak maximizer
/// re-normalizes overall loudness, so two very differently-processed mixes end up at nearly
/// the same gross RMS while their waveforms differ substantially. A 2% relative difference
/// is ~1000x above f32 quantization noise and reflects a real, audible processing change.
const MIN_RELATIVE_RENDER_DIFF: f32 = 0.02;
/// Hard true-peak ceiling: no render may exceed 0 dBFS (inter-sample clipping).
const TRUE_PEAK_CEILING_DBFS: f32 = 0.0;

// ------------------------------------------------------------------------------------
// Test scripts. BASE is a normal two-instrument song; the opt-out variants add exactly
// one directive so any A/B delta is attributable to that directive alone.
// ------------------------------------------------------------------------------------

const BASE: &str = r#"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
bass = PolySynth(voices: 1, waveform: #square, cutoff: 500hz)
lead > out
bass > out
#a 1bar {
  bass [C2:2 E2:2 G2:2 E2:2  F2:2 A2:2 C3:2 A2:2]
  lead [Cmaj7:8 Fmaj7:8]
}
"#;

const AUTOMIX_OFF: &str = r#"
automix: off
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
bass = PolySynth(voices: 1, waveform: #square, cutoff: 500hz)
lead > out
bass > out
#a 1bar {
  bass [C2:2 E2:2 G2:2 E2:2  F2:2 A2:2 C3:2 A2:2]
  lead [Cmaj7:8 Fmaj7:8]
}
"#;

/// Same as `AUTOMIX_OFF` but the directive appears AFTER the instrument declarations, to
/// prove the pre-scan makes the flag position-independent (role-gain is injected during
/// evaluation).
const AUTOMIX_OFF_LATE: &str = r#"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
bass = PolySynth(voices: 1, waveform: #square, cutoff: 500hz)
automix: off
lead > out
bass > out
#a 1bar {
  bass [C2:2 E2:2 G2:2 E2:2  F2:2 A2:2 C3:2 A2:2]
  lead [Cmaj7:8 Fmaj7:8]
}
"#;

const MASTERING_RAW: &str = r#"
mastering: #raw
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
bass = PolySynth(voices: 1, waveform: #square, cutoff: 500hz)
lead > out
bass > out
#a 1bar {
  bass [C2:2 E2:2 G2:2 E2:2  F2:2 A2:2 C3:2 A2:2]
  lead [Cmaj7:8 Fmaj7:8]
}
"#;

// ------------------------------------------------------------------------------------
// Helpers
// ------------------------------------------------------------------------------------

/// Compile a source, asserting no error-severity diagnostics, and return the graph.
fn compile_clean(src: &str) -> CompiledGraph {
    let comp = compile(src);
    let errors: Vec<String> = comp
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.to_string())
        .collect();
    assert!(errors.is_empty(), "unexpected compile errors: {errors:?}");
    comp.graph.expect("clean compile must produce a graph")
}

/// Render a source offline (realtime path, no post-processing) → raw stereo buffers.
fn render_raw(src: &str, secs: f32) -> (Vec<f32>, Vec<f32>) {
    let graph = compile_clean(src);
    let mut runtime = AudioRuntime::new(SR);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(secs);
    assert_eq!(left.len(), right.len(), "stereo channels must match length");
    assert!(!left.is_empty(), "render must produce samples");
    (left, right)
}

/// Render + analyze a source.
fn analyze(src: &str, secs: f32) -> AudioAnalysisReport {
    let bpm = compile_clean(src).bpm;
    let (left, right) = render_raw(src, secs);
    AudioAnalyzer::new(SR).analyze(&left, &right, bpm)
}

fn count_type(graph: &CompiledGraph, module_type: &str) -> usize {
    graph
        .nodes
        .values()
        .filter(|n| n.module_type == module_type)
        .count()
}

/// Fetch a numeric parameter from the `master` node config, if present.
fn master_param(graph: &CompiledGraph, key: &str) -> Option<f64> {
    graph.nodes.get(NODE_MASTER)?.params.get(key)?.as_f64()
}

/// True if a plain-audio (non-modulation, no `target_param`) edge exists from → to.
fn has_plain_edge(graph: &CompiledGraph, from: &str, to: &str) -> bool {
    graph.connections.iter().any(|c| {
        c.source_id == from && c.target_id == to && !c.is_modulation && c.target_param.is_none()
    })
}

/// Relative-RMS difference between two renders of the same length: the RMS of the sample-wise
/// difference divided by the RMS of the reference (both channels pooled). `0.0` means the two
/// renders are bit-identical; larger values mean the *waveforms* diverge, independent of the
/// gross loudness (which the maximizer normalizes). Panics if the reference is silent.
fn relative_render_difference(
    reference: &(Vec<f32>, Vec<f32>),
    other: &(Vec<f32>, Vec<f32>),
) -> f32 {
    let ref_iter = reference.0.iter().chain(reference.1.iter());
    let other_iter = other.0.iter().chain(other.1.iter());
    let mut diff_sq = 0.0f64;
    let mut ref_sq = 0.0f64;
    for (&r, &o) in ref_iter.zip(other_iter) {
        let d = f64::from(r) - f64::from(o);
        diff_sq += d * d;
        ref_sq += f64::from(r) * f64::from(r);
    }
    assert!(ref_sq > 0.0, "reference render must not be silent");
    (diff_sq / ref_sq).sqrt() as f32
}

// ------------------------------------------------------------------------------------
// Structural: automix: off vs mastering: raw vs default
// ------------------------------------------------------------------------------------

/// Sanity anchor: the DEFAULT graph gains the auto mix chain (`Mixer` + `LufsMeter`).
/// If this fails, the interpose itself regressed and the opt-out deltas are meaningless.
#[test]
fn default_graph_has_auto_mix_chain() {
    let g = compile_clean(BASE);
    assert_eq!(
        count_type(&g, MODULE_MIXER),
        1,
        "default must interpose a Mixer"
    );
    assert!(
        count_type(&g, MODULE_LUFS_METER) >= 1,
        "default must add the auto LufsMeter visualizer"
    );
}

/// `automix: off` must remove the WHOLE auto mix chain: no auto `Mixer`, no auto
/// `LufsMeter`. If this fails, the interpose was not gated.
#[test]
fn automix_off_removes_auto_mix_chain() {
    let g = compile_clean(AUTOMIX_OFF);
    assert_eq!(
        count_type(&g, MODULE_MIXER),
        0,
        "automix: off must NOT interpose a Mixer"
    );
    assert_eq!(
        count_type(&g, MODULE_LUFS_METER),
        0,
        "automix: off must NOT add the auto LufsMeter"
    );
    // Master still terminal; generators fall back to connecting straight to it.
    assert!(
        has_plain_edge(&g, "lead", NODE_MASTER) && has_plain_edge(&g, "bass", NODE_MASTER),
        "automix: off must leave the pre-automix instrument->master routing intact"
    );
}

/// `mastering: #raw` keeps the mix interpose (this is what distinguishes it from
/// `automix: off`): the `Mixer` and `LufsMeter` are still present.
#[test]
fn mastering_raw_keeps_auto_mix_chain() {
    let g = compile_clean(MASTERING_RAW);
    assert_eq!(
        count_type(&g, MODULE_MIXER),
        1,
        "mastering: #raw must KEEP the mix interpose Mixer"
    );
    assert!(
        count_type(&g, MODULE_LUFS_METER) >= 1,
        "mastering: #raw must KEEP the auto LufsMeter"
    );
}

/// Both opt-outs neutralize the master params (EQ flat, comp 1:1, no makeup, tonal limiter
/// ceiling at 0, adaptive balancer/exciter/mono-maker/loudness stages bypassed). The
/// DC-blocker + true-peak maximizer are NOT touched here — that invariant is checked audibly
/// in the safety test below.
#[test]
fn opt_outs_neutralize_master_tonal_params() {
    for (label, src) in [
        ("automix: off", AUTOMIX_OFF),
        ("mastering: #raw", MASTERING_RAW),
    ] {
        let g = compile_clean(src);
        assert_eq!(
            master_param(&g, "comp_ratio"),
            Some(1.0),
            "{label}: compressor must be neutralized to 1:1"
        );
        assert_eq!(
            master_param(&g, "comp_makeup"),
            Some(0.0),
            "{label}: makeup gain must be neutralized"
        );
        for eq in [
            "eq_low_gain",
            "eq_peak1_gain",
            "eq_peak2_gain",
            "eq_high_gain",
        ] {
            assert_eq!(
                master_param(&g, eq),
                Some(0.0),
                "{label}: {eq} must be flat"
            );
        }
        for bypass in ["balance_off", "exciter_off", "mono_off", "loudness_off"] {
            assert_eq!(
                master_param(&g, bypass),
                Some(1.0),
                "{label}: adaptive stage `{bypass}` must be bypassed"
            );
        }
    }
}

// ------------------------------------------------------------------------------------
// Audible: opt-outs change the render, but stay safe
// ------------------------------------------------------------------------------------

/// `automix: off` must genuinely change the rendered signal vs default (removing role-gain,
/// the mixer bus and tonal mastering). We compare the difference-signal relative RMS, which
/// — unlike gross RMS — is not masked by the maximizer's loudness normalization.
#[test]
fn automix_off_render_differs_from_default() {
    let base = render_raw(BASE, RENDER_SECS);
    let off = render_raw(AUTOMIX_OFF, RENDER_SECS);
    assert_ne!(
        base.0, off.0,
        "automix: off must not render bit-identically to default"
    );
    let rel = relative_render_difference(&base, &off);
    assert!(
        rel > MIN_RELATIVE_RENDER_DIFF,
        "automix: off should change the rendered signal (relative diff {rel} <= {MIN_RELATIVE_RENDER_DIFF})"
    );
}

/// `mastering: #raw` must genuinely change the rendered signal vs default (removing EQ/comp/
/// makeup) while still going through the mixer. Measured via difference-signal relative RMS.
#[test]
fn mastering_raw_render_differs_from_default() {
    let base = render_raw(BASE, RENDER_SECS);
    let raw = render_raw(MASTERING_RAW, RENDER_SECS);
    assert_ne!(
        base.0, raw.0,
        "mastering: #raw must not render bit-identically to default"
    );
    let rel = relative_render_difference(&base, &raw);
    assert!(
        rel > MIN_RELATIVE_RENDER_DIFF,
        "mastering: #raw should change the rendered signal (relative diff {rel} <= {MIN_RELATIVE_RENDER_DIFF})"
    );
}

/// Under BOTH opt-outs the signal-hygiene safety nets stay live: no NaN/Inf, no clipping,
/// and true peak stays at or below 0 dBFS — proving the DC-blocker and final true-peak
/// maximizer are preserved (neutralization is by params, never node removal).
#[test]
fn opt_out_renders_stay_clean_and_peak_safe() {
    for (label, src) in [
        ("automix: off", AUTOMIX_OFF),
        ("mastering: #raw", MASTERING_RAW),
    ] {
        let r = analyze(src, RENDER_SECS);
        assert_eq!(r.nan_inf_count, 0, "{label}: NaN/Inf present");
        assert_eq!(r.clipping_samples_count, 0, "{label}: clipping present");
        assert!(
            r.true_peak_db_l <= TRUE_PEAK_CEILING_DBFS
                && r.true_peak_db_r <= TRUE_PEAK_CEILING_DBFS,
            "{label}: true peak exceeds 0 dBFS (L={}, R={}) — safety clamp missing",
            r.true_peak_db_l,
            r.true_peak_db_r
        );
    }
}

/// live == render / determinism proxy: rendering an opt-out graph twice yields byte-identical
/// output. There is no hidden CLI/offline post-pass — the opt-out lives entirely in the
/// compiled graph.
#[test]
fn opt_out_renders_are_deterministic() {
    for src in [AUTOMIX_OFF, MASTERING_RAW] {
        let a = render_raw(src, RENDER_SECS);
        let b = render_raw(src, RENDER_SECS);
        assert_eq!(a.0, b.0, "left channel must be deterministic");
        assert_eq!(a.1, b.1, "right channel must be deterministic");
    }
}

// ------------------------------------------------------------------------------------
// Override precedence
// ------------------------------------------------------------------------------------

/// Precedence ruling: an explicit `master = MasterBus(...)` param WINS over
/// `mastering: #raw`; only the params the user did NOT set are neutralized.
#[test]
fn mastering_raw_respects_explicit_master_override() {
    let src = r#"
mastering: #raw
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
lead > out
master = MasterBus(eq_high_gain: 12db)
#a 1bar { lead [Cmaj7:8 Fmaj7:8] }
"#;
    let g = compile_clean(src);
    assert_eq!(
        master_param(&g, "eq_high_gain"),
        Some(12.0),
        "user eq_high_gain must WIN over mastering: #raw neutralization"
    );
    assert_eq!(
        master_param(&g, "comp_ratio"),
        Some(1.0),
        "un-set comp_ratio must still be neutralized under mastering: #raw"
    );
}

/// A partial `master = MasterBus(...)` override sets ONLY the overridden key; the
/// other warm-mastering defaults live in `MasterBusNode::default()` and must remain (i.e.
/// they must NOT appear as neutralized/zeroed node params).
#[test]
fn master_partial_override_preserves_other_defaults() {
    let src = r#"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
lead > out
master = MasterBus(eq_high_gain: 6db)
#a 1bar { lead [Cmaj7:8 Fmaj7:8] }
"#;
    let g = compile_clean(src);
    assert_eq!(
        master_param(&g, "eq_high_gain"),
        Some(6.0),
        "explicit eq_high_gain must be applied"
    );
    assert!(
        master_param(&g, "comp_ratio").is_none(),
        "partial override must NOT inject a comp_ratio param — the default warm compressor \
         from MasterBusNode::default() must remain in force"
    );
}

/// Even aggressive master overrides cannot breach the true-peak ceiling: the final
/// maximizer's fixed safety clamp is not script-overridable.
#[test]
fn aggressive_master_override_keeps_true_peak_safe() {
    let src = r#"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
bass = PolySynth(voices: 1, waveform: #square, cutoff: 500hz)
lead > out
bass > out
master = MasterBus(comp_makeup: 24db, eq_high_gain: 24db, eq_low_gain: 24db)
#a 1bar {
  bass [C2:2 E2:2 G2:2 E2:2  F2:2 A2:2 C3:2 A2:2]
  lead [Cmaj7:8 Fmaj7:8]
}
"#;
    let r = analyze(src, RENDER_SECS);
    assert_eq!(r.nan_inf_count, 0, "aggressive override: NaN/Inf present");
    assert!(
        r.true_peak_db_l <= TRUE_PEAK_CEILING_DBFS && r.true_peak_db_r <= TRUE_PEAK_CEILING_DBFS,
        "aggressive master override breached the true-peak ceiling (L={}, R={})",
        r.true_peak_db_l,
        r.true_peak_db_r
    );
}

/// Per-instrument removed level aliases (`volume:` / `level:`) emit `RemovedSpelling` pointing to
/// canonical `gain:` in single-dialect compilation, while evaluator lowering maps all three to the
/// identical linear gain value byte-for-byte.
#[test]
fn volume_and_level_aliases_match_gain() {
    let with_gain = r#"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz, gain: 0.30)
lead > out
#a 1bar { lead [Cmaj7:8 Fmaj7:8] }
"#;
    let with_volume = with_gain.replace("gain: 0.30", "volume: 0.30");
    let with_level = with_gain.replace("gain: 0.30", "level: 0.30");

    for (alias_name, alias_src) in [("volume", &with_volume), ("level", &with_level)] {
        let comp = compile(alias_src);
        assert!(
            comp.diagnostics.iter().any(|d| {
                d.code == Some(DiagnosticCode::RemovedSpelling)
                    && d.suggestion.as_deref() == Some("gain")
            }),
            "Removed `{alias_name}:` alias must emit RemovedSpelling suggesting `gain`, got: {:?}",
            comp.diagnostics
        );
    }

    let render_eval = |script: &str| -> (Vec<f32>, Vec<f32>) {
        let prog = tonalang::parse_script(script).expect("parse script");
        let mut ev = tonalang::evaluator::Evaluator::new();
        let graph = ev.compile(&prog);
        let mut runtime = AudioRuntime::new(SR);
        runtime.load_graph(graph, false);
        runtime.render_offline(RENDER_SECS)
    };

    let g = render_raw(with_gain, RENDER_SECS);
    let v = render_eval(&with_volume);
    let l = render_eval(&with_level);

    assert_eq!(g.0, v.0, "`volume:` must render identically to `gain:` (L)");
    assert_eq!(g.1, v.1, "`volume:` must render identically to `gain:` (R)");
    assert_eq!(g.0, l.0, "`level:` must render identically to `gain:` (L)");
    assert_eq!(g.1, l.1, "`level:` must render identically to `gain:` (R)");
}

// ------------------------------------------------------------------------------------
// Non-breaking interpose regressions
// ------------------------------------------------------------------------------------

/// The interpose retargets the terminal-targeting plain-audio hops to the mixer: no direct
/// `lead -> out` / `bass -> out` plain-audio edge survives, instead they feed the
/// mixer, and the mixer feeds the master.
#[test]
fn interpose_retargets_terminal_plain_audio_to_mixer() {
    let g = compile_clean(BASE);
    assert!(
        !has_plain_edge(&g, "lead", NODE_MASTER),
        "lead->master plain-audio hop should have been retargeted to the mixer"
    );
    assert!(
        !has_plain_edge(&g, "bass", NODE_MASTER),
        "bass->master plain-audio hop should have been retargeted to the mixer"
    );
    assert!(
        has_plain_edge(&g, "lead", AUTO_MIXER_ID) && has_plain_edge(&g, "bass", AUTO_MIXER_ID),
        "instruments should feed the auto mixer"
    );
    assert!(
        has_plain_edge(&g, AUTO_MIXER_ID, NODE_MASTER),
        "the auto mixer should feed the master"
    );
}

/// Explicit multi-hop routing (`lead > delay > verb > out`) must be preserved: the
/// user's internal chain is untouched; only the FINAL hop into the terminal is retargeted.
#[test]
fn interpose_preserves_explicit_internal_routing() {
    let src = r#"
bpm: 124
lead  = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
verb  = Reverb(room: 0.85, damp: 0.3, mix: 0.5)
delay = Delay(time: 300ms, feedback: 0.4, mix: 0.3)
lead > delay > verb > out
#a 1bar { lead [Cmaj7:8 Fmaj7:8] }
"#;
    let g = compile_clean(src);
    assert!(
        has_plain_edge(&g, "lead", "delay"),
        "explicit lead->delay hop must be preserved"
    );
    assert!(
        has_plain_edge(&g, "delay", "verb"),
        "explicit delay->verb hop must be preserved"
    );
    assert!(
        !has_plain_edge(&g, "verb", NODE_MASTER),
        "the final verb->master hop should be retargeted to the mixer"
    );
    assert!(
        has_plain_edge(&g, "verb", AUTO_MIXER_ID),
        "verb should now feed the auto mixer"
    );
}

/// A `target_param` control edge (sidechain port routing `kick > out.sidechain`) must
/// NOT be retargeted by the interpose — the predicate skips modulation / `target_param`
/// edges. The kick keeps its control hop into the master.
#[test]
fn interpose_preserves_target_param_edge() {
    let src = r#"
bpm: 128
kick = Drum(#kick, punch: 0.92)
sub  = PolySynth(voices: 1, waveform: #sine, cutoff: 140hz, gain: 0.9)
kick > out
sub > out
kick > out.sidechain
#a 1bar {
  kick.four()
  sub [C1:4 C1:4 G1:4 C1:4]
}
"#;
    let g = compile_clean(src);
    let sidechain_edge_preserved = g.connections.iter().any(|c| {
        c.source_id == "kick"
            && c.target_id == NODE_MASTER
            && c.target_param.as_deref() == Some("sidechain")
    });
    assert!(
        sidechain_edge_preserved,
        "the kick->master.sidechain target_param edge must survive the interpose unchanged"
    );
}

/// The series-compressor sidechain idiom must compile and render cleanly (routing
/// regression only; audible ducking DSP is out of M4 scope).
#[test]
fn sidechain_series_compressor_renders_clean() {
    let src = r#"
bpm: 128
kick      = Drum(#kick, punch: 0.92)
sub       = PolySynth(voices: 1, waveform: #sine, cutoff: 140hz, gain: 0.9)
sidechain = Compressor(thresh: -18db, ratio: 6.0, attack: 4ms, release: 110ms)
kick > out
sub > sidechain > out
#a 1bar {
  kick.four()
  sub [C1:4 C1:4 G1:4 C1:4]
}
"#;
    let r = analyze(src, RENDER_SECS);
    assert_eq!(r.nan_inf_count, 0, "sidechain routing: NaN/Inf present");
    assert_eq!(
        r.clipping_samples_count, 0,
        "sidechain routing: clipping present"
    );
}

// ------------------------------------------------------------------------------------
// Directive robustness & diagnostics (T3)
// ------------------------------------------------------------------------------------

/// The opt-out directive is position-independent: `automix: off` placed AFTER the
/// instrument declarations still disables the auto chain (the flag is pre-scanned before
/// the eval loop that would otherwise inject role gain).
#[test]
fn automix_off_is_position_independent() {
    let g = compile_clean(AUTOMIX_OFF_LATE);
    assert_eq!(
        count_type(&g, MODULE_MIXER),
        0,
        "automix: off must disable the mixer even when declared after the instruments"
    );
}

/// An unknown directive VALUE emits a strict error diagnostic (`SPEC.md` §1, §20) and in raw
/// evaluator compilation leaves the auto mixer ON rather than flipping `automix_off`.
#[test]
fn unknown_directive_value_warns_and_is_ignored() {
    let src = r#"
automix: bogus
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
lead > out
#a 1bar { lead [Cmaj7:8 Fmaj7:8] }
"#;
    let comp = compile(src);
    assert!(
        comp.diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("automix")),
        "an unknown automix value must emit a strict error diagnostic, got: {:?}",
        comp.diagnostics
    );
    assert!(
        comp.graph.is_none(),
        "an unknown directive value must suppress compile() graph output"
    );
    let prog = tonalang::parse_script(src).expect("parse script");
    let mut ev = tonalang::evaluator::Evaluator::new();
    let g = ev.compile(&prog);
    assert_eq!(
        count_type(&g, MODULE_MIXER),
        1,
        "an ignored bogus automix value must leave the auto mixer ON"
    );
}

/// Regression for the diagnostics-severity bug: the canonical error severity is the
/// lowercase `"error"`, and a genuinely malformed script produces exactly that severity
/// (never a capitalized `"Error"`) and suppresses graph output.
#[test]
fn compile_errors_use_lowercase_error_severity() {
    assert_eq!(
        SEVERITY_ERROR, "error",
        "canonical error severity must be lowercase"
    );

    // Unterminated string literal → guaranteed lexer error.
    let comp = compile(
        r#"bpm: 120
bad = "unterminated"#,
    );
    assert!(
        comp.diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "a malformed script must yield an error-severity diagnostic"
    );
    assert!(
        comp.diagnostics.iter().all(|d| d.severity != "Error"),
        "no diagnostic may use the vacuous capitalized \"Error\" severity"
    );
    assert!(
        comp.graph.is_none(),
        "a script with compile errors must not produce a graph"
    );
}

/// Any custom master assignment (non-`MasterBus` module assigned to `master`,
/// post-`master` FX chain, or chained method on `MasterBus`) must still terminate
/// in a true-peak safety limiter so no chain can clip past `0 dBFS` or silence itself.
#[test]
fn custom_master_chains_always_end_with_safety_limiter_without_clipping() {
    let cases = [
        (
            "master = Amplifier(gain: 4.0)",
            r#"
bpm: 120
k = Drum(#kick, gain: 8.0)
master = Amplifier(gain: 4.0)
k -> master
#a 2bars { k [X X X X]/4 }
song { #a }
"#,
        ),
        (
            "post-master amp (k -> master -> amp)",
            r#"
bpm: 120
k = Drum(#kick, gain: 8.0)
amp = Amplifier(gain: 4.0)
k -> master -> amp
#a 2bars { k [X X X X]/4 }
song { #a }
"#,
        ),
        (
            "chained MasterBus().eq(low: 12db)",
            r#"
bpm: 120
k = Drum(#kick, gain: 8.0)
master = MasterBus().eq(low: 12db)
k -> master
#a 2bars { k [X X X X]/4 }
song { #a }
"#,
        ),
    ];

    for (label, src) in cases {
        let g = compile_clean(src);
        let master_node = g
            .nodes
            .get(NODE_MASTER)
            .unwrap_or_else(|| panic!("{label}: compiled graph missing terminal master node"));
        assert_eq!(
            master_node.module_type,
            tonalang::types::constants::MODULE_MASTER_BUS,
            "{label}: terminal master node must be a MasterBus safety stage"
        );
        let r = analyze(src, RENDER_SECS);
        assert_eq!(r.nan_inf_count, 0, "{label}: NaN/Inf present");
        assert_eq!(r.clipping_samples_count, 0, "{label}: clipping present");
        assert!(
            r.integrated_lufs > -45.0,
            "{label}: audio must remain audible (got {:.1} LUFS — possible feedback/cycle silence)",
            r.integrated_lufs
        );
        assert!(
            r.true_peak_db_l <= TRUE_PEAK_CEILING_DBFS
                && r.true_peak_db_r <= TRUE_PEAK_CEILING_DBFS,
            "{label}: true peak exceeds 0 dBFS (L={}, R={}) — safety limiter bypassed",
            r.true_peak_db_l,
            r.true_peak_db_r
        );
    }
}

/// Implicitly wired tracks (no `mix { }` block and no explicit `-> out` / `-> master` edge) must
/// route through a custom `master = ...` / `out = ...` stage (`__user_master`) instead of
/// bypassing it straight to the terminal safety `MasterBus`.
#[test]
fn implicit_tracks_route_through_custom_master_stage_without_mix_block() {
    let unity_src = r#"
bpm: 120
automix: off
out = Amplifier(gain: 1.0)
k = Drum(#kick, gain: 0.45)
#a 1bar { k [X _ X _] }
song { #a }
"#;
    let attenuated_src = r#"
bpm: 120
automix: off
out = Amplifier(gain: 0.25)
k = Drum(#kick, gain: 0.45)
#a 1bar { k [X _ X _] }
song { #a }
"#;

    let g = compile_clean(attenuated_src);
    assert!(
        g.connections
            .iter()
            .any(|c| c.source_id == "k" && c.target_id == "__user_master" && !c.is_modulation),
        "Implicit track `k` must connect into `__user_master`, got connections: {:?}",
        g.connections
    );
    assert!(
        g.connections.iter().any(|c| c.source_id == "__user_master"
            && c.target_id == NODE_MASTER
            && !c.is_modulation),
        "`__user_master` must connect into terminal `{NODE_MASTER}`"
    );
    assert!(
        !g.connections
            .iter()
            .any(|c| c.source_id == "k" && c.target_id == NODE_MASTER && !c.is_modulation),
        "Implicit track `k` must never bypass `__user_master` straight to `{NODE_MASTER}`"
    );

    let r_unity = analyze(unity_src, RENDER_SECS);
    let r_atten = analyze(attenuated_src, RENDER_SECS);
    // 0.25 linear gain is -12.04 dB; verifying >= 10 dB drop proves `k` passes through `out`.
    assert!(
        r_unity.rms_db_l - r_atten.rms_db_l > 10.0,
        "Expected ~12 dB attenuation through custom `out = Amplifier(gain: 0.25)`: unity={:.2} dB, atten={:.2} dB",
        r_unity.rms_db_l,
        r_atten.rms_db_l
    );
}

/// Edge-case closure for wrapped custom masters:
/// 1. Chained `out = Amplifier(gain: 0.25).eq(...)` and `master = MasterBus().eq(...)` without
///    explicit `-> master` or `mix { }` must still receive implicitly wired tracks.
/// 2. `classify_mixer_channel_stems` & `build_isolated_mixer_channel_graph` must exclude post-master
///    FX stages (`__user_master -> eq -> master`) from stems while keeping isolated stems audible.
/// 3. `mastering: #club` metadata (`graph.mastering_target()`) must survive wrapped custom masters.
/// 4. `mix { master -6db }` alongside `out = Amplifier(gain: 1.0)` must attenuate and preserve stems.
#[test]
fn wrapped_custom_master_chains_preserve_implicit_routing_stems_and_mastering_target() {
    let chained_unity = r#"
bpm: 120
automix: off
out = Amplifier(gain: 1.0).eq(high: 1db)
k = Drum(#kick, gain: 0.45)
b = PolySynth(waveform: #saw, cutoff: 420hz, gain: 0.35)
#a 1bar {
    k [X _ X _]
    b [C2:4]
}
song { #a }
"#;
    let chained_atten = r#"
bpm: 120
automix: off
out = Amplifier(gain: 0.25).eq(high: 1db)
k = Drum(#kick, gain: 0.45)
b = PolySynth(waveform: #saw, cutoff: 420hz, gain: 0.35)
#a 1bar {
    k [X _ X _]
    b [C2:4]
}
song { #a }
"#;
    let g_chained = compile_clean(chained_atten);
    assert!(
        g_chained
            .connections
            .iter()
            .any(|c| c.source_id == "k" && c.target_id == "__user_master" && !c.is_modulation),
        "Chained custom `out = Amplifier(...).eq(...)` must receive implicit `k`: {:?}",
        g_chained.connections
    );
    let r_c_unity = analyze(chained_unity, RENDER_SECS);
    let r_c_atten = analyze(chained_atten, RENDER_SECS);
    assert!(
        r_c_unity.rms_db_l - r_c_atten.rms_db_l > 10.0,
        "Expected ~12 dB attenuation through chained `out = Amplifier(gain: 0.25).eq(...)`: unity={:.2} dB, atten={:.2} dB",
        r_c_unity.rms_db_l,
        r_c_atten.rms_db_l
    );

    // Stem classification must exclude post-master EQ stages and keep isolated stems audible.
    let stems = tonalang::stem_export::classify_mixer_channel_stems(&g_chained);
    let stem_names: Vec<&str> = stems.iter().map(|s| s.channel_id.as_str()).collect();
    assert_eq!(
        stem_names,
        vec!["b", "k"],
        "Post-master FX chain stages must not appear as bogus mixer stems: {stem_names:?}"
    );
    for ch in &stems {
        let iso = tonalang::stem_export::build_isolated_mixer_channel_graph(&g_chained, ch);
        let mut rt = tonalang::runtime::AudioRuntime::new(44_100.0);
        rt.load_graph(iso, false);
        let (l, r) = rt.render_offline(1.0);
        let peak = l
            .iter()
            .chain(r.iter())
            .fold(0.0_f32, |acc, &x| acc.max(x.abs()));
        assert!(
            peak > 1.0e-3,
            "Isolated stem `{}` through post-master FX chain must remain audible (peak={peak})",
            ch.channel_id
        );
    }

    // `mastering: #club` delivery target metadata must survive a custom wrapped master.
    let targeted_src = r#"
bpm: 124
mastering: #club
master = TapeEffect(drive: 0.4)
k = Drum(#kick, gain: 0.5)
#a 1bar { k [X _ X _] }
song { #a }
"#;
    let g_targeted = compile_clean(targeted_src);
    assert_eq!(g_targeted.mastering_target(), Some("club"));
    assert_eq!(
        g_targeted.delivery_target(),
        tonalang::analysis::DeliveryTarget::Club
    );

    // `mix { master -6db }` alongside custom `out = Amplifier(gain: 1.0)` must attenuate cleanly.
    let mix_unity_src = r#"
bpm: 120
automix: off
out = Amplifier(gain: 1.0)
k = Drum(#kick, gain: 0.45)
mix {
    master 0db
    k 0db
}
#a 1bar { k [X _ X _] }
song { #a }
"#;
    let mix_atten_src = r#"
bpm: 120
automix: off
out = Amplifier(gain: 1.0)
k = Drum(#kick, gain: 0.45)
mix {
    master -6db
    k 0db
}
#a 1bar { k [X _ X _] }
song { #a }
"#;
    let g_mix = compile_clean(mix_atten_src);
    let mix_stems: Vec<String> = tonalang::stem_export::classify_mixer_channel_stems(&g_mix)
        .into_iter()
        .map(|s| s.channel_id)
        .collect();
    assert_eq!(mix_stems, vec!["k"]);
    let r_m_unity = analyze(mix_unity_src, RENDER_SECS);
    let r_m_atten = analyze(mix_atten_src, RENDER_SECS);
    assert!(
        (r_m_unity.rms_db_l - r_m_atten.rms_db_l - 6.0).abs() < 1.5,
        "Expected ~6 dB attenuation via `mix {{ master -6db }}`: unity={:.2} dB, atten={:.2} dB",
        r_m_unity.rms_db_l,
        r_m_atten.rms_db_l
    );
}

fn wav_f32_rms(wav_bytes: &[u8]) -> f32 {
    let decoded = tonalang::ffi_offline_render::decode_wav_bytes_to_sample_buffer(wav_bytes)
        .expect("frozen stem WAV must decode cleanly");
    assert!(
        !decoded.data.is_empty(),
        "frozen stem WAV must be non-empty"
    );
    let sum_sq: f64 = decoded
        .data
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum();
    (sum_sq / decoded.data.len() as f64).sqrt() as f32
}

#[test]
fn custom_master_preserves_pre_master_freeze_bus_isolation_and_workspace_splice() {
    use std::collections::HashMap;

    use tonalang::{
        evaluator::bounce::freeze_track_with_rendered_stem, runtime::SampleBuffer,
        workspace::TonaWorkspace,
    };

    // 1. Single-track pre-master bounce/freeze tap must stop before `__user_master`, so freezing
    //    `lead` produces identical pre-master level regardless of custom master gain (1.0 vs 0.25).
    let single_unity = r#"
bpm: 120
automix: off
out = Amplifier(gain: 1.0).eq(high: 1db)
lead = PolySynth(wave: #saw, gain: 0.45, cutoff: 1400hz)
#a 1bar { lead [C4 _ E4 _] }
song { #a }
"#;
    let single_atten = single_unity.replace("gain: 1.0", "gain: 0.25");
    let empty_bank: HashMap<String, SampleBuffer> = HashMap::new();
    let frozen_unity =
        freeze_track_with_rendered_stem(single_unity, "lead", None, 44_100, &empty_bank)
            .expect("freeze single track (unity master)");
    let frozen_atten =
        freeze_track_with_rendered_stem(&single_atten, "lead", None, 44_100, &empty_bank)
            .expect("freeze single track (attenuated custom master)");
    let rms_u = wav_f32_rms(&frozen_unity.wav_bytes);
    let rms_a = wav_f32_rms(&frozen_atten.wav_bytes);
    assert!(
        rms_u > 0.02 && (rms_u - rms_a).abs() / rms_u < 0.05,
        "Pre-master frozen stem must NOT walk into __user_master: unity_rms={rms_u:.5}, atten_rms={rms_a:.5}"
    );

    // 2. Freezing a `Bus(k, s)` in a song with a custom chained master must isolate ONLY the bus
    //    members and never walk backwards through `__user_master` into unrelated sibling tracks.
    let bus_with_lead = r#"
bpm: 120
automix: off
out = Amplifier(gain: 0.25).eq(high: 1db)
k = Drum(#kick, gain: 0.45)
s = Drum(#snare, gain: 0.40)
drums = Bus(k, s)
lead = PolySynth(wave: #saw, gain: 0.90, cutoff: 2600hz)
#a 1bar {
    k [X _ _ _]
    s [_ _ X _]
    lead [C5 E5 G5 B5]
}
song { #a }
"#;
    let bus_silent_lead = bus_with_lead.replace("gain: 0.90", "gain: 0.0");
    let frozen_bus_with_lead =
        freeze_track_with_rendered_stem(bus_with_lead, "drums", None, 44_100, &empty_bank)
            .expect("freeze drums bus with loud sibling lead");
    let frozen_bus_no_lead =
        freeze_track_with_rendered_stem(&bus_silent_lead, "drums", None, 44_100, &empty_bank)
            .expect("freeze drums bus with silent sibling lead");
    let bus_rms_a = wav_f32_rms(&frozen_bus_with_lead.wav_bytes);
    let bus_rms_b = wav_f32_rms(&frozen_bus_no_lead.wav_bytes);
    assert!(
        bus_rms_a > 0.01 && (bus_rms_a - bus_rms_b).abs() / bus_rms_a < 0.05,
        "Bus freeze must not bleed sibling tracks through __user_master: with_lead={bus_rms_a:.5}, silent_lead={bus_rms_b:.5}"
    );

    // 3. Multi-file incremental track splice (`compile_and_splice_track`) must retarget spliced
    //    tracks into the workspace's `__user_master` sink (never dangling `__automix` or bypassing
    //    straight to terminal `out`).
    let mut ws = TonaWorkspace::new_starter("CustomMasterSplice", 120.0);
    ws.master_source = r#"
bpm: 120
import "tracks/01_lead.tona"
out = Amplifier(gain: 0.25)
"#
    .to_string();
    ws.set_track_source(
        "01_lead",
        r#"
lead = PolySynth(wave: #saw, gain: 0.45, cutoff: 1400hz)
#a 1bar { lead [C4 _ E4 _] }
"#,
    );
    let base_res = ws.compile_full_workspace();
    assert!(
        !base_res.diagnostics.iter().any(|d| d.severity == "error"),
        "workspace compile diagnostics: {:?}",
        base_res.diagnostics
    );
    let base_graph = base_res
        .graph
        .expect("workspace with custom master must produce graph");
    assert!(
        base_graph.nodes.contains_key("__user_master"),
        "expected __user_master in base workspace graph: {:?}",
        base_graph.nodes.keys().collect::<Vec<_>>()
    );
    let updated_lead = r#"
lead = PolySynth(wave: #saw, gain: 0.45, cutoff: 1800hz)
#a 1bar { lead [C4 E4 G4 C5] }
"#;
    let spliced = ws
        .compile_and_splice_track(&base_graph, "01_lead", updated_lead)
        .expect("incremental splice must succeed");
    assert!(
        spliced.connections.iter().any(|c| !c.is_modulation
            && c.source_id == "lead__lead"
            && c.target_id == "__user_master"),
        "spliced track must connect into __user_master: {:?}",
        spliced
            .connections
            .iter()
            .map(|c| (&c.source_id, &c.target_id))
            .collect::<Vec<_>>()
    );
    assert!(
        !spliced
            .connections
            .iter()
            .any(|c| c.target_id == "__automix"
                || (c.source_id == "lead__lead" && c.target_id == "out")),
        "spliced track must never dangle on __automix or bypass __user_master"
    );
}
