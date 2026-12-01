#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::{
    graph::GraphNode,
    modules::multiband_comp::{
        DynamicsBand, DynamicsMode, DynamicsTransferCurve, Lr4FourWayCrossover, MultibandCompNode,
    },
    status::StatusUpdate,
};

const SAMPLE_RATE: f32 = 44_100.0;
const FRAMES: usize = 4096;

#[test]
fn test_crossover_four_band_sum_reconstruction() {
    use tonband::dsp::crossover::Lr4Allpass;

    let mut xover = Lr4FourWayCrossover::default();
    xover.set_freqs(150.0, 1500.0, 6000.0, SAMPLE_RATE);

    let mut ap1 = Lr4Allpass::default();
    let mut ap2 = Lr4Allpass::default();
    let mut ap3 = Lr4Allpass::default();
    ap1.set_freq(150.0, SAMPLE_RATE);
    ap2.set_freq(1500.0, SAMPLE_RATE);
    ap3.set_freq(6000.0, SAMPLE_RATE);

    // Test a multitone signal spanning all 4 bands
    let freqs = [80.0, 500.0, 3000.0, 10000.0];
    let mut sum_energy = 0.0f32;
    let mut sample_energy = 0.0f32;

    for i in 0..1000 {
        let t = i as f32 / SAMPLE_RATE;
        let mut sample = 0.0f32;
        for &f in &freqs {
            sample += (2.0 * core::f32::consts::PI * f * t).sin() * 0.25;
        }

        let (b0, b1, b2, b3) = xover.process(sample);
        let sum = b0 + b1 + b2 + b3;
        let ref_sample = ap3.process(ap2.process(ap1.process(sample)));

        // Skip initial filter settle
        if i > 200 {
            assert!(
                (sum - ref_sample).abs() < 1e-4,
                "Crossover allpass-compensated reconstruction error at frame {i}: sum={sum}, ref={ref_sample}"
            );
            sum_energy += sum * sum;
            sample_energy += sample * sample;
        }
    }

    assert!(
        (sum_energy - sample_energy).abs() / sample_energy < 0.01,
        "Crossover flat magnitude energy error: sum_energy={sum_energy}, sample_energy={sample_energy}"
    );
}

#[test]
fn test_dynamics_modes_transfer_curves() {
    // 1. Compressor: ratio 4:1, threshold -10 dB, knee 0 dB
    let comp = DynamicsTransferCurve::new(-10.0, 4.0, 0.0, DynamicsMode::Compressor);
    assert!((comp.evaluate_curve_db(-20.0) - (-20.0)).abs() < 1e-4);
    assert!((comp.evaluate_curve_db(6.0) - (-10.0 + 16.0 / 4.0)).abs() < 1e-4); // -6 dB

    // 2. Upward Expander: ratio 2:1, threshold -10 dB
    let up_exp = DynamicsTransferCurve::new(-10.0, 2.0, 0.0, DynamicsMode::UpwardExpander);
    assert!((up_exp.evaluate_curve_db(-20.0) - (-20.0)).abs() < 1e-4);
    assert!((up_exp.evaluate_curve_db(0.0) - (-10.0 + 10.0 * 2.0)).abs() < 1e-4); // +10 dB

    // 3. Downward Expander: ratio 2:1, threshold -20 dB
    let down_exp = DynamicsTransferCurve::new(-20.0, 2.0, 0.0, DynamicsMode::DownwardExpander);
    assert!((down_exp.evaluate_curve_db(-10.0) - (-10.0)).abs() < 1e-4);
    assert!((down_exp.evaluate_curve_db(-30.0) - (-20.0 + (-10.0) * 2.0)).abs() < 1e-4); // -40 dB

    // 4. De-Esser behaves as high-ratio compressor
    let de_ess = DynamicsTransferCurve::new(-15.0, 8.0, 0.0, DynamicsMode::DeEsser);
    assert!((de_ess.evaluate_curve_db(-5.0) - (-15.0 + 10.0 / 8.0)).abs() < 1e-4);
}

#[test]
fn test_multiband_comp_frequency_selective_compression() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut comp = MultibandCompNode::new();
    // Configure Band 0 (Low band < 120 Hz) with heavy compression
    comp.bands[0] = DynamicsBand {
        transfer: DynamicsTransferCurve::new(-20.0, 10.0, 0.0, DynamicsMode::Compressor),
        attack_ms: 1.0,
        release_ms: 50.0,
        makeup_db: 0.0,
        use_sidechain: false,
        envelope: 0.0,
        current_gr_db: 0.0,
    };
    // Configure Band 3 (High band > 6000 Hz) with NO compression (high threshold)
    comp.bands[3] = DynamicsBand {
        transfer: DynamicsTransferCurve::new(0.0, 1.0, 0.0, DynamicsMode::Compressor),
        attack_ms: 1.0,
        release_ms: 50.0,
        makeup_db: 0.0,
        use_sidechain: false,
        envelope: 0.0,
        current_gr_db: 0.0,
    };

    // Feed a loud low tone (60 Hz at 0 dBFS / 1.0 amp)
    let low_sine: Vec<f32> = (0..FRAMES)
        .map(|i| (2.0 * core::f32::consts::PI * 60.0 * (i as f32) / SAMPLE_RATE).sin())
        .collect();

    let out_low = harness.process(&mut comp, vec![harness.create_audio(&low_sine, 1)], FRAMES);
    let data_low = TestHarness::get_audio_data(&out_low[0]);

    // Check steady-state compressed amplitude (compressed significantly below input amp of 1.0)
    let steady_low_peak = data_low[FRAMES / 2..]
        .iter()
        .map(|x| x.abs())
        .fold(0.0f32, f32::max);
    assert!(
        steady_low_peak < 0.60,
        "Low band should be heavily compressed below 0.60, got peak {steady_low_peak}"
    );

    // Verify status update returns meter readings
    if let Some(StatusUpdate::CompressorMeters(meters)) = comp.poll_status() {
        assert!(
            meters[0] < -5.0,
            "Band 0 gain reduction should be active (got {} dB)",
            meters[0]
        );
    } else {
        panic!("Expected CompressorMeters status update");
    }
}

#[test]
fn test_multiband_comp_sidechain() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let mut comp = MultibandCompNode::new();
    // Enable sidechain on band 0
    comp.bands[0].use_sidechain = true;
    comp.bands[0].transfer = DynamicsTransferCurve::new(-20.0, 8.0, 0.0, DynamicsMode::Compressor);
    comp.bands[0].attack_ms = 1.0;

    // Main audio: quiet low sine
    let main_audio: Vec<f32> = (0..FRAMES)
        .map(|i| (2.0 * core::f32::consts::PI * 60.0 * (i as f32) / SAMPLE_RATE).sin() * 0.05)
        .collect();
    // Loud sidechain trigger
    let sc_audio: Vec<f32> = vec![1.0; FRAMES];

    let outputs = harness.process(
        &mut comp,
        vec![
            harness.create_audio(&main_audio, 1),
            harness.create_audio(&sc_audio, 1),
        ],
        FRAMES,
    );

    let out_data = TestHarness::get_audio_data(&outputs[0]);
    assert_eq!(out_data.len(), FRAMES);
    // Verify sidechain triggered gain reduction
    if let Some(StatusUpdate::CompressorMeters(meters)) = comp.poll_status() {
        assert!(
            meters[0] < -10.0,
            "Sidechain should trigger strong gain reduction on band 0, got {} dB",
            meters[0]
        );
    }
}
