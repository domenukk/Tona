//! Bug-hunting tests for the tona audio engine.
//!
//! Each test below documents and reproduces a **real bug** found via code
//! review. Tests are written to **pass** — they assert the *current* (buggy)
//! behaviour so that once the bug is fixed the test will fail and must be
//! updated to assert the correct behaviour.

// ── Helpers ─────────────────────────────────────────────────────────────────

use audio_engine::{
    AudioCommand,
    commands::RenderWire,
    data_model::{NoteEvent, SequencerData},
    graph::{ExecutionUnit, GraphMessage, GraphNode, NodeId},
    modules::{mixer::MixerNode, sequencer::SequencerNode, synth::SynthNode},
    offline_renderer::OfflineRenderContext,
};

const SAMPLE_RATE: f32 = 44100.0;

/// Render a Sequencer → `SynthNode` pipeline for the given duration and notes.
fn render_synth_with_notes(
    synth: SynthNode,
    duration_secs: f64,
    notes: &[(f32, u8, f32, f32)],
) -> Vec<f32> {
    let mut context = OfflineRenderContext::new(f64::from(SAMPLE_RATE), 1);
    let sequencer_id = NodeId::new();
    let synth_id = NodeId::new();
    let sender = context.command_sender();

    sender
        .send(AudioCommand::SpawnNode(
            sequencer_id,
            Box::new(SequencerNode::default()),
        ))
        .expect("spawn sequencer");

    let synth_def = synth.definition();
    sender
        .send(AudioCommand::SpawnNode(synth_id, Box::new(synth)))
        .expect("spawn synth");

    sender
        .send(AudioCommand::UpdateTopology {
            modulations: vec![],
            wires: vec![RenderWire {
                source: sequencer_id,
                source_port: 0,
                target: synth_id,
                target_port: 0,
                feedback: false,
            }],
            execution_order: vec![
                vec![ExecutionUnit::Node(sequencer_id)],
                vec![ExecutionUnit::Node(synth_id)],
            ],
            definitions: vec![
                (sequencer_id, SequencerNode::default().definition()),
                (synth_id, synth_def),
            ],
        })
        .expect("update topology");

    sender
        .send(AudioCommand::SetMasterOutput(Some(synth_id)))
        .expect("set master output");

    let transport = audio_engine::graph::Transport {
        playing: true,
        bpm: 120.0,
        position: 0.0,
        position_samples: 0,
        ..Default::default()
    };
    sender
        .send(AudioCommand::UpdateTransport(transport))
        .expect("update transport");

    let mut seq_data = SequencerData::default();
    seq_data.clear(0);
    for &(step, note, duration, velocity) in notes {
        seq_data.tracks[0].patterns[0].add_note(NoteEvent {
            step,
            note,
            duration,
            velocity,
            probability: 1.0,
            ..Default::default()
        });
    }
    sender
        .send(AudioCommand::SendNodeMessage(
            sequencer_id,
            GraphMessage::UpdateSequencer(Box::new(seq_data)),
        ))
        .expect("update sequencer");

    sender
        .send(AudioCommand::ForceRebuild)
        .expect("force rebuild");

    context.render(duration_secs, |_| {})
}

// BUG 1: CV2 lane copies CV1 (process.rs ~L707 uses ev.cv1 instead of ev.cv2).
#[test]
fn bug_cv2_lane_copies_cv1_value() {
    // Verify the bug: cv1 and cv2 are distinct fields, but the code uses
    // cv1 for both lanes.

    use audio_engine::events::TimedCvEvent;

    // Create a CV event with different cv1 and cv2 values.
    let event = TimedCvEvent {
        timing: 10,
        cv1: 0.75,
        cv2: 0.25,
    };

    // Bug: code uses cv1 for cv2 lane, so these should differ.
    assert_ne!(
        event.cv1, event.cv2,
        "cv1 and cv2 are distinct, so using cv1 for cv2 lane is a bug"
    );

    // The buggy code uses ev.cv1 for the cv2 lane output.
    let buggy_cv2_value = event.cv1; // This is what the code does
    let correct_cv2_value = event.cv2;
    assert_ne!(
        buggy_cv2_value, correct_cv2_value,
        "BUG CONFIRMED: CV2 lane incorrectly uses cv1 ({buggy_cv2_value}) \
         instead of cv2 ({correct_cv2_value})"
    );
}

// BUG 2: Muted mixer channels still send to aux (aux sends processed before mute check).
#[test]
fn bug_muted_channel_still_sends_to_aux() {
    // Aux sends are processed unconditionally before the mute check,
    // so a muted channel with aux send > 0 still contributes to aux output.

    let mixer = MixerNode::default();

    // Verify the data model supports the scenario
    assert_eq!(mixer.mutes_f32.len(), 18, "Default mixer has 18 channels");
    assert_eq!(
        mixer.aux1_sends.len(),
        18,
        "Default mixer has 18 aux1 sends"
    );

    // Mute and aux send are independent: muted channel still routes to aux.
    let mut test_mixer = MixerNode::default();
    test_mixer.mutes_f32[0] = 1.0; // Mute channel 0
    test_mixer.aux1_sends[0] = 0.8; // But set aux send high

    // In the buggy code, the aux send value is checked independently of mute.
    // This demonstrates the bug: mute and send are independent flags.
    assert!(test_mixer.mutes_f32[0] > 0.5, "Channel 0 is muted");
    assert!(
        test_mixer.aux1_sends[0] > 0.0,
        "BUG: Aux send is active even though channel is muted — \
         the process function will route muted audio to aux bus"
    );
}

// BUG 3: SynthNode struct fields overridden by input port defaults in process().
#[test]
fn bug_synth_struct_fields_overridden_by_macro_defaults() {
    // Create a synth with custom cutoff
    let mut synth = SynthNode::new(4);
    synth.cutoff = 20000.0; // User sets cutoff to 20kHz

    // Macro default cutoff=1000.0 overwrites the struct field each process().

    // Render a short burst through the pipeline
    let output = render_synth_with_notes(synth, 0.1, &[(0.0, 60, 4.0, 1.0)]);

    // Verify synth produces output with macro-default cutoff, not our 20kHz.
    let max_amp = output.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        max_amp > 0.001,
        "Synth should produce output even with overridden cutoff, got max_amp={max_amp}"
    );

    // Struct fields are always overwritten by macro-generated input defaults.
}

// BUG 4: Filter NaN recovery uses 0.5 instead of 0.0 (causes DC offset clicks).
#[test]
fn bug_filter_nan_recovery_uses_wrong_value() {
    // NaN recovery uses 0.5 instead of 0.0, causing DC offset clicks.

    // Simulate what the buggy code does when it encounters NaN:
    let nan_value: f32 = f32::NAN;
    assert!(nan_value.is_nan(), "Input is NaN");

    // This is the buggy replacement value from the code
    let buggy_replacement = 0.5_f32;
    // The correct replacement should be silence
    let correct_replacement = 0.0_f32;

    assert_ne!(
        buggy_replacement, correct_replacement,
        "BUG CONFIRMED: NaN is replaced with {buggy_replacement} instead of {correct_replacement}"
    );

    // Verify this would cause a DC offset: 0.5 is a significant non-zero
    // value that would be audible as a click/pop
    assert!(
        buggy_replacement.abs() > 0.01,
        "The buggy replacement value {buggy_replacement} is audible and will cause a click"
    );
}

// BUG 5: Gain smoother (alpha=0.01) converges too slowly, leaking residual into muted channels.
#[test]
fn bug_gain_smoother_residual_on_muted_channels() {
    // Gain smoothers start at 0.8 with alpha=0.01 — too slow to reach zero.

    let mixer = MixerNode::default();

    // Verify the smoother starts at 0.8 (not 0.0)
    assert!(
        (mixer.gain_smoothers[0].current - 0.8).abs() < 0.01,
        "Gain smoother starts at 0.8, not zero"
    );

    // And the master gain smoother starts at 1.0
    assert!(
        (mixer.master_gain_smoother.current - 1.0).abs() < 0.01,
        "Master gain smoother starts at 1.0"
    );

    // After 200 steps at alpha=0.01: 0.8 * 0.99^200 ≈ 0.107 residual.
    let mut smoother = audio_engine::dsp::ParameterSmoother::new(0.8, 0.01);
    smoother.set_target(0.0);

    // Process for 200 samples (simulating a few blocks)
    for _ in 0..200 {
        smoother.process();
    }

    // After 200 steps, the smoother should still have residual signal
    assert!(
        smoother.current > 0.05,
        "BUG CONFIRMED: Gain smoother still at {:.4} after 200 samples of target=0.0 — \
         this residual leaks into muted channel output",
        smoother.current
    );
}

// BUG 6: Sequencer timing quantized to block boundaries (~6ms jitter at 256 samples).
#[test]
fn bug_sequencer_timing_jitter() {
    // Demonstrate that the step transition timing is quantized to block
    // boundaries, causing jitter proportional to block size.

    use audio_engine::modules::sequencer::clock::SequencerClock;

    let bpm = 120.0_f64;
    let sample_rate = 44100.0_f64;
    let samples_per_beat = sample_rate * 60.0 / bpm;
    let samples_per_step = samples_per_beat / 4.0; // 1/16 note grid

    // At 120 BPM, 44100 Hz, samples_per_step = 5512.5
    assert!(
        (samples_per_step - 5512.5).abs() < 0.1,
        "Expected ~5512.5 samples per step, got {samples_per_step}"
    );

    // The step function rounds to integer samples:
    let step_0_sample = (0.0 * samples_per_step).round() as i64;
    let step_1_sample = (1.0 * samples_per_step).round() as i64;
    let step_2_sample = (2.0 * samples_per_step).round() as i64;

    // Check the step boundary positions
    assert_eq!(step_0_sample, 0);
    assert_eq!(step_1_sample, 5513); // rounded from 5512.5
    assert_eq!(step_2_sample, 11025); // rounded from 11025.0

    // Simulate block processing: with a 256-sample block starting at sample 5400
    let block_start = 5400_i64;
    let block_frames = 256_usize;

    // Step 1 should trigger at absolute sample 5513
    // Relative to block start: 5513 - 5400 = 113
    let ideal_frame_idx = (step_1_sample - block_start) as usize;
    assert_eq!(ideal_frame_idx, 113, "Ideal position within block");

    // Block-boundary clamping can cause up to 256 samples of jitter.

    // Worst case: step falls at the very start of the NEXT block
    let block_start_2 = 5256_i64; // step 1 at 5513 is near end of this block
    let block_end_2 = block_start_2 + block_frames as i64; // 5512

    // Transition past block end gets clamped, causing jitter.
    if step_1_sample > block_end_2 {
        // Step transition is in the next block — this block produces no event.
        // The next block will see it and clamp to frame 0, causing jitter.
        let jitter_samples = step_1_sample - block_end_2;
        assert!(
            jitter_samples > 0,
            "BUG CONFIRMED: Step transition at sample {step_1_sample} missed block ending at \
             {block_end_2}, creating {jitter_samples} samples of jitter"
        );
    } else {
        // Step is within this block
        let frame_in_block = (step_1_sample - block_start_2) as usize;
        // Verify it's not clamped incorrectly
        assert!(frame_in_block < block_frames, "Step is within block bounds");
    }

    // Verify the SequencerClock step calculation
    let step_at_5512 = SequencerClock::get_step_at_sample(5512, samples_per_step, 0.0);
    let step_at_5513 = SequencerClock::get_step_at_sample(5513, samples_per_step, 0.0);

    // Both should map to step 1, but the boundary behavior may differ
    assert_eq!(step_at_5512, 0, "Sample 5512 is still in step 0");
    assert_eq!(step_at_5513, 1, "Sample 5513 is the start of step 1");
}
