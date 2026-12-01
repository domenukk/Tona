//! M2b ROOT A regression guard: gain → loudness MONOTONICITY through the FULL default
//! master chain.
//!
//! Owned by `worker_m2b_mastering_r2`. This is the class of test that would have caught the
//! `+6 dB static maximizer drive` brick-wall defect: with the brick-wall, every render —
//! quiet or loud — was slammed into the true-peak ceiling, so integrated loudness became
//! roughly CONSTANT regardless of input gain (and, for dense material, a quieter-but-denser
//! input could even end up LOUDER than a hotter input, inverting the expected relationship).
//!
//! The invariant asserted here: with the transparent true-peak limiter (drive removed),
//! feeding a progressively HOTTER input gain through the *default* auto-interposed master
//! chain (mixer + master EQ/comp/limiter + true-peak maximizer) must produce a STRICTLY
//! HIGHER integrated LUFS, as long as the loudest input stays below the maximizer ceiling.
//!
//! Properties: uses only the public `compile` + `AudioRuntime` render path (identical to the
//! shipping render), so it exercises the real default mastering chain; fully deterministic
//! (offline render); no test re-blessing.

use tonalang::{analysis::AudioAnalyzer, compile, runtime::AudioRuntime};

/// 48 kHz: the analyzer's K-weighting LUFS coefficients are pinned to 48 kHz.
const SR: f32 = 48_000.0;

/// Render length (seconds): long enough for integrated LUFS to settle, short enough to be
/// cheap. Matches the behavioral-loudness render length used by the E2E suite.
const RENDER_SECS: f32 = 4.0;

/// Ascending input gains for a single lead voice. Deliberately kept below the level at which
/// the master limiter/maximizer saturates the output, so that (with a transparent limiter)
/// output loudness tracks input gain. Each step is a doubling (~+6 dB) of input.
const ASCENDING_GAINS: [f32; 3] = [0.20, 0.40, 0.80];

/// Minimum LUFS increase (dB) required per doubling step. A transparent chain yields ~+6 dB;
/// we require a conservative, non-flaky floor well above measurement noise but far below the
/// ideal, so the guard is robust yet still fails hard on a brick-wall plateau (~0 dB step).
const MIN_LUFS_STEP_DB: f32 = 1.0;

/// A render is "audible" (not digital silence / not below the analyzer's -70 LUFS gate) when
/// its integrated LUFS exceeds this floor.
const AUDIBLE_LUFS_FLOOR: f32 = -60.0;

/// Build a minimal single-lead song at a given input gain. No explicit `MasterBus` is declared,
/// so the default auto-interposed master chain (including the true-peak maximizer) is applied
/// — exactly the path a normal user's song takes.
fn lead_song(gain: f32) -> String {
    format!(
        r"
bpm: 120
lead = PolySynth(voices: 4, waveform: #saw, cutoff: 3000hz, gain: {gain})
lead > out
#a 4beats {{
  lead [Cmaj7:2beats Fmaj7:2beats]
}}
"
    )
}

/// Compile + render a script through the full default chain and return its integrated LUFS.
fn integrated_lufs(src: &str) -> f32 {
    let compiled = compile(src);
    let errors: Vec<_> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == "error")
        .collect();
    assert!(errors.is_empty(), "script must compile cleanly: {errors:?}");
    let graph = compiled.graph.expect("compiled graph");
    let bpm = graph.bpm;

    let mut runtime = AudioRuntime::new(SR);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(RENDER_SECS);

    AudioAnalyzer::new(SR)
        .analyze(&left, &right, bpm)
        .integrated_lufs
}

#[test]
fn hotter_input_gain_yields_strictly_louder_master_output() {
    let lufs: Vec<f32> = ASCENDING_GAINS
        .iter()
        .map(|&g| {
            let l = integrated_lufs(&lead_song(g));
            println!("gain={g:.2} -> integrated LUFS={l:.3}");
            l
        })
        .collect();

    // Each render must be genuinely audible (guards against a silent chain trivially
    // "passing" a monotonicity check on garbage).
    for (g, &l) in ASCENDING_GAINS.iter().zip(&lufs) {
        assert!(
            l.is_finite() && l > AUDIBLE_LUFS_FLOOR,
            "gain={g:.2} render must be audible, got LUFS={l:.3}"
        );
    }

    // Strict monotonic increase with a real margin: this FAILS on the brick-wall plateau
    // (constant/inverted loudness) that the +6 dB static drive produced.
    for pair in lufs.windows(2) {
        let (lo, hi) = (pair[0], pair[1]);
        assert!(
            hi > lo + MIN_LUFS_STEP_DB,
            "hotter input gain must raise integrated LUFS by > {MIN_LUFS_STEP_DB} dB \
             (got {lo:.3} -> {hi:.3}); a smaller/negative step indicates the master chain is \
             brick-walling to the ceiling instead of limiting transparently"
        );
    }
}
