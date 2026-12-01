//! Grid Alignment Audit
//!
//! Proves that sequencer note-ons are placed *exactly* on the musical grid
//! (sample-accurate), with swing as the **only** permitted deviation.
//!
//! Unlike `timing_precision_audit_test.rs` — which tolerates up to a full
//! processing block (`CHUNK_SIZE`) of drift — every assertion here is tight to
//! `MAX_GRID_DRIFT` (1 sample, the unavoidable slack from mapping a fractional
//! samples-per-step onto integer sample offsets via `floor`/`round`).
//!
//! Coverage:
//! * On-grid placement is sample-exact across a BPM × sample-rate × block-size
//!   matrix (including *variable* block sizes, mirroring real host buffers).
//! * With swing engaged, on-beat (even) steps remain exactly on grid, while
//!   off-beat (odd) steps are displaced by exactly the MPC swing offset.

use tonband::{
    constants::SWING_FACTOR,
    data_model::sequencer::{NoteEvent, Pattern},
    events::MidiEvent,
    graph::DataValue,
    modules::sequencer::{SequencerNode, clock::SequencerClock},
};

mod harness;
use harness::TestHarness;

const SR_44100: f64 = 44_100.0;
const SR_48000: f64 = 48_000.0;
const NOTE_C4: u8 = 60;
const STEPS_PER_BAR: usize = 16;

/// One sample of slack for `floor`/`round` when samples-per-step is fractional.
const MAX_GRID_DRIFT: i64 = 1;

/// Samples per sixteenth-note step at a given tempo and sample rate.
fn samples_per_step(bpm: f64, sr: f64) -> f64 {
    (sr * 60.0 / bpm) / 4.0
}

/// The exact on-grid sample position of the straight (un-swung) step `idx`:
/// the nearest integer sample to the ideal grid position `idx * samples_per_step`.
/// This mirrors the production scheduler (`round`, see `graph/playback.rs`) and
/// is the optimal integer placement (<= 0.5 sample from the fractional ideal).
fn grid_sample(idx: usize, sps: f64) -> i64 {
    libm::round(idx as f64 * sps) as i64
}

#[derive(Clone, Copy)]
struct OnGridNote {
    sample: i64,
    note: u8,
}

/// Builds a pattern that triggers `NOTE_C4` on every one of `steps` steps.
fn every_step_pattern(steps: usize) -> Pattern {
    let mut pattern = Pattern {
        length: steps,
        time_division: 1.0,
        ..Default::default()
    };
    for step in 0..steps {
        pattern.notes.push(NoteEvent {
            step: step as f32,
            trigger: true,
            note: NOTE_C4,
            duration: 0.5,
            velocity: 1.0,
            ..Default::default()
        });
    }
    pattern
}

/// Wraps `pattern` in a single-track sequencer.
fn make_single_track_sequencer(pattern: Pattern) -> SequencerNode {
    let mut seq = SequencerNode::new();
    seq.track_count = 1;
    seq.default_steps = pattern.length;
    seq.sequence_data.resize_tracks(1);
    seq.sequence_data.tracks[0].patterns[0] = pattern;
    seq
}

/// Runs the sequencer until `total_samples`, cycling through `blocks` for the
/// per-call frame count (a single-element slice yields a fixed block size).
/// Returns every `NoteOn` tagged with its absolute sample position.
fn collect_note_ons(
    harness: &mut TestHarness,
    seq: &mut SequencerNode,
    blocks: &[usize],
    total_samples: i64,
) -> Vec<OnGridNote> {
    let mut ons = Vec::new();
    let mut abs_start: i64 = 0;
    let mut block_idx = 0_usize;
    while abs_start < total_samples {
        let block = blocks[block_idx % blocks.len()];
        block_idx += 1;
        let outputs = harness.process(seq, vec![], block);
        if let Some(DataValue::Midi(buf)) = outputs.first() {
            for ev in buf.as_ref() {
                if let MidiEvent::NoteOn { note, velocity, .. } = ev.event
                    && velocity > 0.0
                {
                    ons.push(OnGridNote {
                        sample: abs_start + i64::from(ev.timing),
                        note,
                    });
                }
            }
        }
        abs_start += block as i64;
    }
    ons
}

/// Drives a straight (no-swing) pattern and asserts every note is on grid,
/// returning the worst observed drift for reporting.
fn measure_on_grid(bpm: f64, sr: f64, blocks: &[usize], bars: usize) -> i64 {
    let sps = samples_per_step(bpm, sr);
    let total_steps = bars * STEPS_PER_BAR;
    let total_samples = (total_steps as f64 * sps) as i64 + sps as i64;

    let mut harness = TestHarness::new().with_sample_rate(sr as f32);
    harness.transport.bpm = bpm as f32;
    harness.set_playing(true);

    let mut seq = make_single_track_sequencer(every_step_pattern(STEPS_PER_BAR));
    let ons = collect_note_ons(&mut harness, &mut seq, blocks, total_samples);

    assert!(
        ons.len() >= total_steps,
        "bpm={bpm} sr={sr} blocks={blocks:?}: expected >= {total_steps} NoteOns, got {}",
        ons.len()
    );

    let mut max_drift = 0_i64;
    for (idx, on) in ons.iter().enumerate().take(total_steps) {
        let expected = grid_sample(idx, sps);
        let drift = (on.sample - expected).abs();
        max_drift = max_drift.max(drift);
        assert!(
            drift <= MAX_GRID_DRIFT,
            "OFF GRID: bpm={bpm} sr={sr} blocks={blocks:?} step {idx}: \
             drift={drift} samples (expected {expected}, got {})",
            on.sample
        );
        assert_eq!(on.note, NOTE_C4, "unexpected note at step {idx}");
    }
    max_drift
}

#[test]
fn test_on_grid_sample_exact_matrix() {
    // Tempos chosen to exercise both integer (120 @ 48k) and irrational
    // (90/128/133/174) samples-per-step values.
    let bpms = [90.0, 120.0, 128.0, 133.0, 174.0];
    let srs = [SR_44100, SR_48000];
    let block = [128_usize];

    let mut worst = 0_i64;
    for &bpm in &bpms {
        for &sr in &srs {
            let drift = measure_on_grid(bpm, sr, &block, 64);
            worst = worst.max(drift);
            eprintln!("[on-grid] bpm={bpm} sr={sr} block=128 -> max_drift={drift} sample(s)");
        }
    }
    eprintln!("[on-grid] worst-case drift across matrix = {worst} sample(s)");
    assert!(
        worst <= MAX_GRID_DRIFT,
        "worst-case on-grid drift {worst} > {MAX_GRID_DRIFT}"
    );
}

#[test]
fn test_on_grid_block_size_independent() {
    // A range of fixed block sizes: a real host may use any of these.
    for &block in &[16_usize, 32, 64, 128, 256, 512, 1024] {
        let drift = measure_on_grid(120.0, SR_44100, &[block], 32);
        eprintln!("[block-indep] block={block} -> max_drift={drift} sample(s)");
        assert!(
            drift <= MAX_GRID_DRIFT,
            "block={block}: on-grid drift {drift} > {MAX_GRID_DRIFT}"
        );
    }
}

#[test]
fn test_on_grid_variable_block_size() {
    // Cycle irregular block sizes to emulate a host that changes buffer size
    // between callbacks. Grid alignment must be independent of block boundaries.
    let blocks = [61_usize, 128, 37, 200, 512, 13, 333];
    let drift = measure_on_grid(133.0, SR_44100, &blocks, 48);
    eprintln!("[variable-block] blocks={blocks:?} -> max_drift={drift} sample(s)");
    assert!(
        drift <= MAX_GRID_DRIFT,
        "variable block: on-grid drift {drift} > {MAX_GRID_DRIFT}"
    );
}

/// Drives a swung pattern and asserts on-beats stay on grid while off-beats are
/// displaced by exactly the MPC swing offset. Returns `(max_even, max_odd)`.
fn measure_swing(swing: f32, blocks: &[usize]) -> (i64, i64) {
    let bpm = 120.0_f64;
    let sr = SR_44100;
    let sps = samples_per_step(bpm, sr);
    let bars = 32_usize;
    let total_steps = bars * STEPS_PER_BAR;
    let total_samples = (total_steps as f64 * sps) as i64 + sps as i64;

    let mut harness = TestHarness::new().with_sample_rate(sr as f32);
    harness.transport.bpm = bpm as f32;
    harness.set_playing(true);

    let mut pattern = every_step_pattern(STEPS_PER_BAR);
    pattern.swing = swing;
    let mut seq = make_single_track_sequencer(pattern);
    let ons = collect_note_ons(&mut harness, &mut seq, blocks, total_samples);

    assert!(
        ons.len() >= total_steps,
        "swing={swing}: expected >= {total_steps} NoteOns, got {}",
        ons.len()
    );

    // The engine applies an MPC swing curve, delaying odd steps by
    // `mpc_swing_curve(swing) * SWING_FACTOR * samples_per_step`.
    let mpc = f64::from(SequencerClock::mpc_swing_curve(swing));
    let swing_off = libm::round(mpc * SWING_FACTOR * sps) as i64;

    let mut max_even = 0_i64;
    let mut max_odd = 0_i64;
    for (idx, on) in ons.iter().enumerate().take(total_steps) {
        let grid = grid_sample(idx, sps);
        if (idx % STEPS_PER_BAR).is_multiple_of(2) {
            let drift = (on.sample - grid).abs();
            max_even = max_even.max(drift);
            assert!(
                drift <= MAX_GRID_DRIFT,
                "ON-BEAT OFF GRID: swing={swing} step {idx}: drift={drift} \
                 (expected {grid}, got {})",
                on.sample
            );
        } else {
            let expected = grid + swing_off;
            let drift = (on.sample - expected).abs();
            max_odd = max_odd.max(drift);
            assert!(
                drift <= MAX_GRID_DRIFT,
                "OFF-BEAT SWING DRIFT: swing={swing} step {idx}: drift={drift} \
                 (expected grid {grid} + swing {swing_off} = {expected}, got {})",
                on.sample
            );
        }
    }
    (max_even, max_odd)
}

#[test]
fn test_swing_keeps_on_beats_on_grid() {
    for &swing in &[0.25_f32, 0.5, 0.66, 0.75, 1.0] {
        let (max_even, max_odd) = measure_swing(swing, &[128]);
        eprintln!(
            "[swing] amt={swing} -> on-beat max_drift={max_even}, off-beat max_drift={max_odd}"
        );
        assert!(
            max_even <= MAX_GRID_DRIFT,
            "swing={swing}: on-beat steps drifted {max_even} samples off grid"
        );
        assert!(
            max_odd <= MAX_GRID_DRIFT,
            "swing={swing}: off-beat steps deviated {max_odd} samples from grid+swing"
        );
    }
}

#[test]
fn test_zero_swing_is_exactly_straight() {
    // Swing of exactly 0 must be indistinguishable from a straight grid: every
    // step (even and odd) lands precisely on grid.
    let (max_even, max_odd) = measure_swing(0.0, &[128]);
    eprintln!("[swing] amt=0.0 -> on-beat max_drift={max_even}, off-beat max_drift={max_odd}");
    assert!(max_even <= MAX_GRID_DRIFT && max_odd <= MAX_GRID_DRIFT);
}
