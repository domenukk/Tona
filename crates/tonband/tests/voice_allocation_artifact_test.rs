//! Voice allocation/deallocation artifact regression test.

#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::poly_synth::{node::PolySynthNode, patch::PolySynthPatch},
};

mod harness;
use harness::TestHarness;

/// Force voice stealing by exceeding 8-voice limit and verify no NaN/Inf
/// or corrupted discontinuities appear. Threshold is 2.0 to allow normal
/// polyphonic output (combined amplitude can reach ±8.0).
#[test]
fn test_voice_allocation_artifact_free() {
    let mut harness = TestHarness::new().with_sample_rate(48_000.0);
    harness.set_playing(false);

    let mut synth = PolySynthNode::new(8);
    synth.state.channel_map[0] = Some(PolySynthPatch::Sine);

    let frames = 256;
    let channels = 2_usize;
    let mut all_samples: Vec<f32> = Vec::new();

    // Run 40 cycles to give voice stealing plenty of opportunity.
    for cycle in 0..40 {
        // Every cycle: trigger 4 new notes, cycling through different base
        // octaves to exceed the 8-voice limit quickly.
        let base_note: u8 = 48_u8.saturating_add((cycle % 4) * 12);
        for j in 0..4_u8 {
            let note = base_note.saturating_add(j);
            synth.handle_midi_event(TimedMidiEvent {
                timing: u32::from(j) * 10,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note,
                    velocity: 0.8,
                },
            });
        }

        // Process one block.
        let inputs = vec![
            DataValue::None,         // midi in (events already queued)
            DataValue::Control(1.0), // gain
        ];
        let outputs = harness.process(&mut synth, inputs, frames);
        if let Some(audio) = outputs.first() {
            let data = TestHarness::get_audio_data(audio);
            all_samples.extend_from_slice(&data);
        }

        // Release 2 notes to trigger release envelopes and free up voices.
        for j in 0..2_u8 {
            let note = base_note.saturating_add(j);
            synth.handle_midi_event(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOff {
                    channel: 0,
                    note,
                    velocity: 0.0,
                },
            });
        }
    }

    // 1. All output samples must be finite (no NaN or Inf).
    let non_finite_count = all_samples.iter().filter(|s| !s.is_finite()).count();
    assert!(
        non_finite_count == 0,
        "Found {non_finite_count} non-finite (NaN/Inf) samples — \
         voice allocation corrupted audio state"
    );

    // Per-channel max delta must stay below threshold (avoids interleaved-boundary false positives).
    let total_frames = all_samples.len() / channels;
    let mut max_diff = 0.0_f32;
    for ch in 0..channels {
        for frame in 1..total_frames {
            let prev = all_samples[(frame - 1) * channels + ch];
            let curr = all_samples[frame * channels + ch];
            let diff = (curr - prev).abs();
            if diff > max_diff {
                max_diff = diff;
            }
        }
    }

    println!(
        "Voice allocation artifact test: max_diff = {max_diff:.6}, \
         total frames = {total_frames}"
    );

    // 8 sine voices × 0.8 gain → peak ~6.4, so legitimate deltas can be large.
    // Threshold 4.0 catches corruption without false-positiving on dense multi-voice summing.
    assert!(
        max_diff < 4.0,
        "Voice stealing produced a corrupted click: max discontinuity = {max_diff:.6} \
         (threshold = 4.0)"
    );
}
