#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::modules::{lfo::LfoNode, oscillator::OscillatorNode, sampler::node::SamplerNode};

mod harness;
use harness::TestHarness;

#[test]
fn test_long_term_phase_drift() {
    let mut harness = TestHarness::new().with_sample_rate(48_000.0);
    harness.set_playing(false);

    let mut osc1 = OscillatorNode::new(None);
    let mut osc2 = OscillatorNode::new(None);

    let frames_per_block = 1024;
    let num_blocks = 1000;

    for _ in 0..num_blocks {
        let out1_controls = vec![
            harness.create_control(1.0), // freq
            harness.create_control(0.5), // pw
            harness.create_control(0.0), // waveform
            harness.create_control(0.0), // oversample
        ];
        let out2_controls = vec![
            harness.create_control(1.0), // freq
            harness.create_control(0.5), // pw
            harness.create_control(0.0), // waveform
            harness.create_control(0.0), // oversample
        ];
        let _out1 = harness.process(&mut osc1, out1_controls, frames_per_block);
        let _out2 = harness.process(&mut osc2, out2_controls, frames_per_block);
    }

    let sample_rate_inv = 1.0_f64 / 48_000.0;
    // The oscillator accumulates phase as f32 in [0, 1). Compute expected fractional phase:
    let total_phase = 1.0_f64 * sample_rate_inv * (frames_per_block * num_blocks) as f64;
    let expected_phase = (total_phase % 1.0) as f32;

    // f32 phase accumulation drifts slightly over many samples (~1-2% over 1M).
    // This tolerance validates it stays within acceptable bounds.
    assert!(
        (osc2.osc.phase - expected_phase).abs() < 0.05,
        "Oscillator phase did not match expected fractional value! got={}, expected={}",
        osc2.osc.phase,
        expected_phase
    );

    let mut osc3 = OscillatorNode::new(None);
    let mut osc4 = OscillatorNode::new(None);

    for _ in 0..num_blocks {
        let out3_controls = vec![
            harness.create_control(100.0), // freq
            harness.create_control(0.5),   // pw
            harness.create_control(0.0),   // waveform
            harness.create_control(0.0),   // oversample
        ];
        let out4_controls = vec![
            harness.create_control(100.0), // freq
            harness.create_control(0.5),   // pw
            harness.create_control(0.0),   // waveform
            harness.create_control(0.0),   // oversample
        ];
        let _out3 = harness.process(&mut osc3, out3_controls, frames_per_block);
        let _out4 = harness.process(&mut osc4, out4_controls, frames_per_block);
    }

    assert_eq!(osc3.osc.phase, osc4.osc.phase);
}

#[test]
fn test_lfo_long_term_phase_drift() {
    let mut harness = TestHarness::new().with_sample_rate(48_000.0);
    harness.set_playing(false);

    let mut lfo1 = LfoNode::default();
    let mut lfo2 = LfoNode::default();
    lfo1.sample_rate = 48_000.0;
    lfo2.sample_rate = 48_000.0;

    let frames_per_block = 1024;
    let num_blocks = 1000;

    for _ in 0..num_blocks {
        let _out1 = harness.process(&mut lfo1, vec![], frames_per_block);
        let _out2 = harness.process(&mut lfo2, vec![], frames_per_block);
    }

    // Both LFOs started at phase 0 with identical parameters.
    // With u64 phase tracking, they must be bit-identical.
    assert_eq!(
        lfo1.phase,
        lfo2.phase,
        "LFO phases diverged after {} samples! lfo1={}, lfo2={}",
        frames_per_block * num_blocks,
        lfo1.phase,
        lfo2.phase
    );

    // Verify the phase matches the expected f64-reciprocal SampleRatePhaseScale u64 accumulation
    let sr_scale = tonband::fast_math::SampleRatePhaseScale::from_sample_rate(48_000.0);
    let expected_inc = sr_scale.hz_to_inc_u64(1.0);
    let total_samples = (frames_per_block * num_blocks) as u64;
    let expected_phase = expected_inc.wrapping_mul(total_samples);

    assert_eq!(
        lfo1.phase, expected_phase,
        "LFO phase did not match exact expected u64 accumulation! got={}, expected={}",
        lfo1.phase, expected_phase
    );

    let mut sampler = SamplerNode::new(1);
    let mut sampler2 = SamplerNode::new(1);
    sampler.speed = 1.0;
    sampler.engine_sample_rate = 48_000.0;
    sampler2.speed = 1.0;
    sampler2.engine_sample_rate = 48_000.0;

    for _ in 0..num_blocks {
        let _out1 = harness.process(&mut sampler, vec![], frames_per_block);
        let _out2 = harness.process(&mut sampler2, vec![], frames_per_block);
    }

    assert_eq!(sampler.voices[0].pos, sampler2.voices[0].pos);
}
