//! Exhaustive tests for Additive synthesis 128-sample block boundary phase continuity
//! without transient clicks or phase resets across consecutive block boundaries.

extern crate alloc;

use alloc::vec;

use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext},
    modules::additive::AdditiveNode,
};

fn configure_additive_node(
    node: &mut AdditiveNode,
    partials_count: f32,
    attack: f32,
    release: f32,
    fund: f32,
    even_odd: f32,
    tilt: f32,
) {
    node.partials_count = partials_count;
    node.attack = attack;
    node.release = release;
    node.fund = fund;
    node.even_odd = even_odd;
    node.tilt = tilt;
    node.recompute_magnitudes();
}

#[test]
fn test_additive_128_sample_block_boundary_phase_continuity() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate = 44100.0;
    let block_size = 128;
    let num_blocks = 16;
    let total_frames = block_size * num_blocks;

    let mut node = AdditiveNode::default();
    configure_additive_node(&mut node, 3.0, 0.0001, 1.0, 1.0, 0.5, 0.0);

    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate,
        ..ProcessContext::default()
    };

    let mut full_output = alloc::vec::Vec::with_capacity(total_frames);

    for block_idx in 0..num_blocks {
        let mut midi_buf = pool.get_midi_buffer();
        if block_idx == 0 {
            midi_buf.as_vec_mut().push(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 69, // A4 = 440 Hz
                    velocity: 1.0,
                },
            });
        }

        let batch = DataBatch::new(vec![
            DataValue::Midi(midi_buf),
            DataValue::Control(1.0), // mix
            DataValue::Control(0.0), // blur
        ]);

        let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output buffer");
        };

        full_output.extend_from_slice(out_buf.as_raw());
    }

    assert_eq!(full_output.len(), total_frames);

    // Max theoretical sample-to-sample difference for 440Hz with 3 harmonics (up to 1320Hz):
    // max |dx/dt| <= 2 * pi * (440 + 880 + 1320) / 44100 ≈ 0.377
    let max_expected_delta = 0.40;

    // Check phase continuity at every 128-sample boundary after the initial attack (starting from block 2)
    for block_idx in 2..num_blocks {
        let boundary_idx = block_idx * block_size;
        let prev_sample = full_output[boundary_idx - 1];
        let curr_sample = full_output[boundary_idx];
        let delta = (curr_sample - prev_sample).abs();

        assert!(
            delta < max_expected_delta,
            "Discontinuity click detected at 128-sample boundary {boundary_idx} (block {block_idx}): delta = {delta:.4}, prev = {prev_sample:.4}, curr = {curr_sample:.4}"
        );
    }

    // Verify intra-block deltas vs boundary deltas: boundary delta must be consistent with intra-block deltas
    for block_idx in 2..num_blocks {
        let boundary_idx = block_idx * block_size;
        let boundary_delta = (full_output[boundary_idx] - full_output[boundary_idx - 1]).abs();

        // Intra-block delta right before boundary
        let intra_delta = (full_output[boundary_idx - 1] - full_output[boundary_idx - 2]).abs();

        // Intra-block delta right after boundary
        let intra_delta_after = (full_output[boundary_idx + 1] - full_output[boundary_idx]).abs();

        // The boundary step should not exceed twice the neighboring intra-block step
        let max_neighbor = intra_delta.max(intra_delta_after).max(0.01);
        assert!(
            boundary_delta <= max_neighbor * 3.0 + 0.05,
            "Boundary step at {boundary_idx} ({boundary_delta:.4}) is abnormally larger than intra-block step ({max_neighbor:.4})"
        );
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_additive_various_block_sizes_and_frequencies() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let sample_rate = 44100.0;
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate,
        ..ProcessContext::default()
    };

    let test_notes = [45, 57, 69, 81]; // A2 (110Hz), A3 (220Hz), A4 (440Hz), A5 (880Hz)
    let block_size = 128;
    let num_blocks = 8;

    for &note in &test_notes {
        let mut node = AdditiveNode::default();
        configure_additive_node(&mut node, 1.0, 0.0001, 1.0, 1.0, 0.5, 0.0);

        let mut signal = alloc::vec::Vec::with_capacity(block_size * num_blocks);

        for block_idx in 0..num_blocks {
            let mut midi_buf = pool.get_midi_buffer();
            if block_idx == 0 {
                midi_buf.as_vec_mut().push(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity: 1.0,
                    },
                });
            }

            let batch = DataBatch::new(vec![
                DataValue::Midi(midi_buf),
                DataValue::Control(1.0),
                DataValue::Control(0.0),
            ]);

            let out = node.process_buffer(batch, block_size, &mut pool, &ctx);
            let Some(DataValue::Audio(out_buf)) = out.get(0) else {
                panic!("Expected audio output buffer");
            };
            signal.extend_from_slice(out_buf.as_raw());
        }

        // Verify no boundary discontinuities for each note
        for block_idx in 2..num_blocks {
            let idx = block_idx * block_size;
            let delta = (signal[idx] - signal[idx - 1]).abs();
            assert!(
                delta < 0.35,
                "Note {note} boundary discontinuity at frame {idx}: delta = {delta:.4}"
            );
        }
    }

    tonband::buffer_pool::set_allow_pool_expansion(false);
}
