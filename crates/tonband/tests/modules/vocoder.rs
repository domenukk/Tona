use tonband::{
    graph::{DataValue, GraphNode},
    modules::vocoder::VocoderNode,
};

use crate::harness::TestHarness;

const FRAMES: usize = 1024;
const SAMPLE_RATE: f32 = 44_100.0;

#[test]
fn test_vocoder_processes_without_crash() {
    let mut harness = TestHarness::new().with_channels(2);
    let mut node = VocoderNode::default();

    let modulator: Vec<f32> = (0..FRAMES * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * 200.0 / SAMPLE_RATE).sin())
        .collect();
    let carrier: Vec<f32> = (0..FRAMES * 2)
        .map(|i| ((i as f32 / 2.0) * std::f32::consts::TAU * 1000.0 / SAMPLE_RATE).sin())
        .collect();

    let mod_in = harness.create_audio(&modulator, 2);
    let car_in = harness.create_audio(&carrier, 2);
    let outputs = harness.process(&mut node, vec![mod_in, car_in], FRAMES);
    assert_eq!(outputs.len(), 1, "Vocoder should produce one output");
}

/// Single-bin (Goertzel-style) magnitude of a mono `signal` at `freq`.
fn bin_magnitude(signal: &[f32], freq: f32) -> f32 {
    let mut re = 0.0f32;
    let mut im = 0.0f32;
    for (i, &s) in signal.iter().enumerate() {
        let angle = -std::f32::consts::TAU * freq * (i as f32) / SAMPLE_RATE;
        re += s * angle.cos();
        im += s * angle.sin();
    }
    re.hypot(im)
}

/// The vocoder must impose the modulator's spectral envelope onto the carrier.
/// Drive it with a narrow-band modulator (1 kHz sine) and a broadband carrier
/// (100 Hz sawtooth, harmonics across the spectrum). The output should retain
/// carrier energy near the modulator's band (1 kHz) while strongly suppressing
/// bands where the modulator has no energy (5 kHz).
#[test]
fn test_vocoder_shapes_carrier_by_modulator_spectrum() {
    let mut harness = TestHarness::new().with_channels(1);
    let mut node = VocoderNode::default();
    node.set_parameter("mix", DataValue::Control(1.0));

    let mod_freq = 1000.0;
    let mut phase = 0usize;
    let mut last_out: Vec<f32> = Vec::new();

    // Process several blocks so the per-band envelope followers settle.
    for _ in 0..8 {
        let modulator: Vec<f32> = (0..FRAMES)
            .map(|_| {
                let t = phase as f32 / SAMPLE_RATE;
                let s = 0.8 * (std::f32::consts::TAU * mod_freq * t).sin();
                phase += 1;
                s
            })
            .collect();
        // Broadband carrier: 100 Hz sawtooth (harmonics at every 100 Hz).
        let carrier: Vec<f32> = (0..FRAMES)
            .map(|i| {
                let global = (phase - FRAMES + i) as f32;
                let ph = (100.0 * global / SAMPLE_RATE).fract();
                0.5 * (2.0 * ph - 1.0)
            })
            .collect();

        let mod_in = harness.create_audio(&modulator, 1);
        let car_in = harness.create_audio(&carrier, 1);
        let outputs = harness.process(&mut node, vec![mod_in, car_in], FRAMES);
        last_out = TestHarness::get_audio_data(&outputs[0]);
    }

    let mag_in_band = bin_magnitude(&last_out, mod_freq); // 1 kHz: modulator active
    let mag_out_band = bin_magnitude(&last_out, 5000.0); // 5 kHz: modulator silent

    assert!(
        mag_in_band > 3.0 * mag_out_band,
        "Vocoder should pass carrier energy where the modulator is active (1kHz={mag_in_band}) \
         and suppress it elsewhere (5kHz={mag_out_band})"
    );
}

/// Shift-based regression (complements the static test above): the vocoder must
/// *follow* a moving modulator spectrum, not merely pass a fixed band. With a
/// carrier carrying equal energy at 1 kHz and 5 kHz, shifting the modulator's
/// spectral energy from 1 kHz to 5 kHz must **raise** the output's 5 kHz band
/// and **lower** its 1 kHz band (challenger measured 5k 277→884, 1k 913→254 at
/// 48 kHz — here we assert the direction, which is sample-rate-robust).
#[test]
fn test_vocoder_follows_modulator_spectral_shift() {
    /// Per-segment block count — enough for the slow band envelopes to settle
    /// AND to fully re-settle after the shift.
    const BLOCKS: usize = 16;

    let mut harness = TestHarness::new().with_channels(1);
    let mut node = VocoderNode::default();
    node.set_parameter("mix", DataValue::Control(1.0));

    // Carrier: equal-amplitude 1 kHz + 5 kHz sines. Both probe bins land on real
    // carrier energy, so the vocoder can only shape (never invent) energy there.
    let mut carrier_phase = 0usize;
    let carrier_block = |phase: &mut usize| -> Vec<f32> {
        (0..FRAMES)
            .map(|_| {
                let t = *phase as f32 / SAMPLE_RATE;
                *phase += 1;
                f32::midpoint(
                    (std::f32::consts::TAU * 1000.0 * t).sin(),
                    (std::f32::consts::TAU * 5000.0 * t).sin(),
                )
            })
            .collect()
    };

    // Drive `BLOCKS` blocks with a single-tone modulator at `mod_freq`, returning
    // the final (settled) output block.
    let run_segment = |node: &mut VocoderNode,
                       harness: &mut TestHarness,
                       carrier_phase: &mut usize,
                       mod_freq: f32|
     -> Vec<f32> {
        let mut mod_phase = 0usize;
        let mut last = Vec::new();
        for _ in 0..BLOCKS {
            let modulator: Vec<f32> = (0..FRAMES)
                .map(|_| {
                    let t = mod_phase as f32 / SAMPLE_RATE;
                    mod_phase += 1;
                    0.8 * (std::f32::consts::TAU * mod_freq * t).sin()
                })
                .collect();
            let carrier = carrier_block(carrier_phase);
            let mod_in = harness.create_audio(&modulator, 1);
            let car_in = harness.create_audio(&carrier, 1);
            let outputs = harness.process(node, vec![mod_in, car_in], FRAMES);
            last = TestHarness::get_audio_data(&outputs[0]);
        }
        last
    };

    // Segment 1: modulator energy at 1 kHz. Segment 2: shifted to 5 kHz.
    let seg1 = run_segment(&mut node, &mut harness, &mut carrier_phase, 1000.0);
    let seg2 = run_segment(&mut node, &mut harness, &mut carrier_phase, 5000.0);

    let s1_1k = bin_magnitude(&seg1, 1000.0);
    let s1_5k = bin_magnitude(&seg1, 5000.0);
    let s2_1k = bin_magnitude(&seg2, 1000.0);
    let s2_5k = bin_magnitude(&seg2, 5000.0);

    // The shift must raise 5 kHz and lower 1 kHz in the output.
    assert!(
        s2_5k > s1_5k,
        "5kHz output band must RISE as the modulator shifts 1k→5k: seg1_5k={s1_5k}, seg2_5k={s2_5k}"
    );
    assert!(
        s2_1k < s1_1k,
        "1kHz output band must FALL as the modulator leaves 1k: seg1_1k={s1_1k}, seg2_1k={s2_1k}"
    );
    // Within each segment the output tracks the currently-active modulator band.
    assert!(
        s1_1k > s1_5k,
        "seg1 output should track the 1kHz modulator: 1k={s1_1k}, 5k={s1_5k}"
    );
    assert!(
        s2_5k > s2_1k,
        "seg2 output should track the 5kHz modulator: 1k={s2_1k}, 5k={s2_5k}"
    );
}
