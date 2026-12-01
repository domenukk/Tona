//! Grid Alignment Audit (`tonalang`)
//!
//! Proves that `tonalang` schedules note onsets *exactly* on the musical beat
//! grid, with swing as the **only** permitted deviation. Timing is verified at
//! the beat level (where `tonalang` defines the grid): every base onset is
//! `index * step` in f64 with no accumulating error, and `.swing(amt)` displaces
//! only off-beat (odd-index) steps by exactly `amt * SWING_MAX_NUDGE_BEATS`,
//! leaving on-beat steps precisely on grid.
//!
//! The playback layer converts these exact beat positions to samples by rounding
//! to the nearest sample (see `runtime/mod.rs`), i.e. an additional <= 0.5 sample
//! quantization — the same integer-sample limit proven for the audio-engine
//! sequencer in `audio_engine/tests/grid_alignment_audit_test.rs`.

use tonalang::{compile, types::CompiledGraph};

/// Beat-domain tolerance: onsets must match the ideal grid to within f64 noise.
const EPS_BEATS: f64 = 1e-9;
/// Maximum swing displacement as a fraction of one step (`SPEC.md` §4: `swing * 2/3` of a step).
const SWING_STEP_FRACTION: f64 = 2.0 / 3.0;

fn graph_of(script: &str) -> CompiledGraph {
    compile(script)
        .graph
        .expect("script should compile to a graph")
}

/// All `note_on` onset beats for `target`, sorted ascending. Swing displaces
/// off-beats by < half a step, so sorting preserves step order.
fn sorted_onsets(g: &CompiledGraph, target: &str) -> Vec<f64> {
    let mut onsets: Vec<f64> = g
        .events
        .iter()
        .filter(|e| e.event_type == "note_on" && e.target_id == target)
        .map(|e| e.time_in_beats)
        .collect();
    onsets.sort_by(|a, b| a.partial_cmp(b).expect("onset beats are finite"));
    onsets
}

#[test]
fn test_on_grid_beats_exact_no_drift() {
    // 256 steps over 64 beats => step = 0.25 beat. Long enough that any
    // per-step accumulation would show as a growing deviation.
    let g = graph_of(
        "bpm: 120\nkick = Drum(#kick)\n#main 16bars {\n    kick [x x x x  x x x x  x x x x  x x x x]\n}\n",
    );
    let onsets = sorted_onsets(&g, "kick");
    assert_eq!(onsets.len(), 256, "expected 256 hits, got {}", onsets.len());

    let step = 0.25_f64;
    let mut max_dev = 0.0_f64;
    for (i, &t) in onsets.iter().enumerate() {
        let expected = i as f64 * step;
        let dev = (t - expected).abs();
        max_dev = max_dev.max(dev);
        assert!(
            dev < EPS_BEATS,
            "OFF GRID: step {i}: onset {t} != grid {expected} (dev {dev:e} beats)"
        );
    }
    eprintln!("[vibe on-grid] steps=256 step=0.25beat -> max_dev={max_dev:e} beats");
}

#[test]
fn test_swing_keeps_on_beats_on_grid() {
    // step = 0.5 beat (64 hits over 32 beats), matching the SPEC swing examples.
    let step = 0.5_f64;
    for &amt in &[0.0_f64, 0.3, 0.6, 1.0] {
        let script = format!(
            "bpm: 120\nkick = Drum(#kick)\n#main 8bars {{\n    kick ([x x x x  x x x x]/8 * 8).swing({amt})\n}}\n"
        );
        let g = graph_of(&script);
        let onsets = sorted_onsets(&g, "kick");
        assert_eq!(
            onsets.len(),
            64,
            "swing {amt}: expected 64 hits, got {}",
            onsets.len()
        );

        let swing_off = amt * step * SWING_STEP_FRACTION;
        let mut max_on = 0.0_f64;
        let mut max_off = 0.0_f64;
        for (i, &t) in onsets.iter().enumerate() {
            let grid = i as f64 * step;
            if i.is_multiple_of(2) {
                let dev = (t - grid).abs();
                max_on = max_on.max(dev);
                assert!(
                    dev < EPS_BEATS,
                    "ON-BEAT OFF GRID: swing {amt} step {i}: {t} != {grid} (dev {dev:e})"
                );
            } else {
                let expected = grid + swing_off;
                let dev = (t - expected).abs();
                max_off = max_off.max(dev);
                assert!(
                    dev < EPS_BEATS,
                    "OFF-BEAT SWING DRIFT: swing {amt} step {i}: {t} != {expected} (dev {dev:e})"
                );
            }
        }
        eprintln!(
            "[vibe swing] amt={amt} -> on-beat max_dev={max_on:e}, off-beat max_dev={max_off:e} beats"
        );
    }
}

#[test]
fn test_triplet_positions_are_exact_rationals() {
    // Triplets are intentionally off the binary grid but must be exact rationals
    // (1/3, 2/3), not drifting floats: `[x:4 x:4 [o o o]:4 x:4]` over 4 beats.
    let g = graph_of(
        "bpm: 120\nkick = Drum(#kick)\n#main 1bar {\n    kick [x:4 x:4 [o o o]:4 x:4]\n}\n",
    );
    let onsets = sorted_onsets(&g, "kick");
    let expected = [0.0, 1.0, 2.0, 2.0 + 1.0 / 3.0, 2.0 + 2.0 / 3.0, 3.0];
    assert_eq!(onsets.len(), expected.len(), "triplet hit count");
    let mut max_dev = 0.0_f64;
    for (i, (&got, &want)) in onsets.iter().zip(expected.iter()).enumerate() {
        let dev = (got - want).abs();
        max_dev = max_dev.max(dev);
        assert!(
            dev < EPS_BEATS,
            "triplet step {i}: {got} != {want} (dev {dev:e})"
        );
    }
    eprintln!("[vibe triplet] max_dev={max_dev:e} beats (exact rationals)");
}
