//! Regression guard for the `poly_synth` post-filter harmonic saturation
//! (`OscillatorVoice::saturate_voice`, milestone M6 HF fix-forward).
//!
//! The corrected scalar state-variable lowpass in the poly synth voice removes the upper
//! harmonics of a subtractive source. To keep the engine's hi-fi character, the voice
//! re-generates those harmonics with a driven soft-clip stage *after* the filter. Without
//! that stage a bright saw lead collapses to almost no high-frequency energy
//! (`high_pct + air_pct` ~= 0.006 of total power); with it the same lead carries several
//! times more HF. This test renders a canonical saw lead through the public runtime and the
//! shared analyzer and asserts the restored HF content, so that any regression which removes
//! or neuters the saturation (or over-filters the source) is caught.

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime, types::CompiledGraph};

const SR: f32 = 48_000.0;
const RENDER_SECS: f32 = 4.0;

/// A bright, sustained saw lead — the canonical high-frequency source in the corpus.
const SAW_LEAD: &str = r"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 8khz)
#a 1bar {
    lead [Cmaj7:2beats Fmaj7:2beats]
}
";

/// Low-passed version of the same saw lead proving clean post-filter headroom respects the cutoff.
const FILTERED_SAW_LEAD: &str = r"
bpm: 124
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3khz)
#a 1bar {
    lead [Cmaj7:2beats Fmaj7:2beats]
}
";

/// Genuine floor for the open bright saw lead's high-frequency fraction (energy above 4 kHz).
const MIN_HF_FRACTION: f32 = 0.015;

fn compile_graph(src: &str) -> CompiledGraph {
    let comp = compile(src);
    let errors: Vec<String> = comp
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .map(|d| d.message.to_string())
        .collect();
    assert!(errors.is_empty(), "unexpected compile errors: {errors:?}");
    comp.graph.expect("clean compile must produce a graph")
}

#[test]
fn saw_lead_retains_high_frequency_harmonics() {
    let graph = compile_graph(SAW_LEAD);
    let bpm = graph.bpm;
    let mut runtime = AudioRuntime::new(SR);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(RENDER_SECS);

    // The render must be audible and finite before spectral claims mean anything.
    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |m, s| m.max(s.abs()));
    assert!(
        peak.is_finite() && peak > 1e-3,
        "saw lead render must be audible and finite (peak={peak})"
    );

    let report = AudioAnalyzer::new(SR).analyze(&left, &right, bpm);
    let hf_fraction = report.spectral.high_pct + report.spectral.air_pct;
    assert!(
        hf_fraction.is_finite(),
        "HF fraction must be finite (got {hf_fraction})"
    );
    assert!(
        hf_fraction >= MIN_HF_FRACTION,
        "saw lead HF fraction {hf_fraction:.5} fell below the restored-harmonics floor \
         {MIN_HF_FRACTION} — the post-filter voice saturation is missing or too weak \
         (a pure lowpass alone yields ~0.006)",
    );

    // The regenerated harmonics must also brighten the tone, not just add sub-band energy.
    assert!(
        report.spectral_centroid_hz.is_finite() && report.spectral_centroid_hz > 400.0,
        "saw lead spectral centroid {:.1} Hz is implausibly dark for a bright lead",
        report.spectral_centroid_hz,
    );

    // Verify clean low-pass attenuation when cutoff is tightened to 3 kHz.
    let filtered_graph = compile_graph(FILTERED_SAW_LEAD);
    let filtered_bpm = filtered_graph.bpm;
    let mut filtered_runtime = AudioRuntime::new(SR);
    filtered_runtime.load_graph(filtered_graph, false);
    let (f_left, f_right) = filtered_runtime.render_offline(RENDER_SECS);
    let filtered_report = AudioAnalyzer::new(SR).analyze(&f_left, &f_right, filtered_bpm);
    let filtered_hf = filtered_report.spectral.high_pct + filtered_report.spectral.air_pct;
    assert!(
        hf_fraction > filtered_hf * 2.0,
        "open 8 kHz saw lead HF ({hf_fraction:.5}) must cleanly exceed 3 kHz low-passed saw HF ({filtered_hf:.5})"
    );
}
