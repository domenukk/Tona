#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

use tonband::modules::oscillator::OscillatorNode;

mod harness;
use harness::TestHarness;

fn get_magnitude(data: &[f32], target_freq: f32, sample_rate: f32) -> f32 {
    let n = data.len();
    let mut real = 0.0;
    let mut imag = 0.0;
    let k = target_freq * n as f32 / sample_rate;
    for (i, &sample) in data.iter().enumerate() {
        let angle = -core::f32::consts::TAU * k * i as f32 / n as f32;
        real += sample * angle.cos();
        imag += sample * angle.sin();
    }
    real.hypot(imag) / (n as f32 / 2.0)
}

#[test]
fn test_oscillator_aliasing_suppression() {
    use tonband::graph::DataValue;

    let sample_rate = 44_100.0;
    let mut harness = TestHarness::new()
        .with_sample_rate(sample_rate)
        .with_channels(1);
    harness.set_playing(true);
    let mut node = OscillatorNode {
        waveform: 1.0,   // Sawtooth has infinite harmonics
        oversample: 1.0, // Turn on oversampling to suppress aliasing
        freq: 15_000.0,
        ..Default::default()
    };

    // We generate a fundamental frequency of 15kHz. The 2nd harmonic is 30kHz, which is above Nyquist (22.05kHz). Without anti-aliasing (like BLEP or oversampling), 30kHz reflects down to: 44.1kHz - 30kHz = 14.1kHz.

    let frames = 44_100; // 1 second
    let inputs = vec![
        DataValue::None,
        DataValue::None,
        DataValue::None,
        DataValue::None,
    ];

    let outputs = {
        let batch = tonband::graph::DataBatch::new(inputs);
        let ctx = tonband::graph::ProcessContext {
            active_take: None,
            budget_start_time: None,
            precision: tonband::graph::context::ProcessingPrecision::F32,
            sample_rate: harness.sample_rate,
            transport: &harness.transport,
            delta_time: harness.delta_time,
            channels: harness.channels,
            node_id: tonband::graph::NodeId::default(),
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            budget_micros: u64::MAX,
            hardware_input: None,
            param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            visualizer_config: tonband::graph::context::VisualizerConfig::default(),
            realtime_safety_checks: false,
            subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        };
        tonband::graph::GraphNode::process_buffer(&mut node, batch, frames, &mut harness.pool, &ctx)
            .into_inner()
    };
    let out_data = TestHarness::get_audio_data(&outputs[0]);

    // Measure the aliased 2nd harmonic (expected at 14.1 kHz)
    let aliased_freq = 44_100.0 - 30_000.0;
    let aliased_mag = get_magnitude(&out_data, aliased_freq, sample_rate);

    // Measure fundamental
    let fundamental_mag = get_magnitude(&out_data, 15_000.0, sample_rate);

    // If it's a naive sawtooth, the 2nd harmonic magnitude is 1/2 of the fundamental. We expect it to be heavily suppressed (at least -40dB from where it would be). With 2x oversampling, it is reduced, but a naive sawtooth will still have some aliasing. Let's assert the aliased component is less than 10% of fundamental.
    assert!(
        aliased_mag < fundamental_mag * 0.10,
        "Aliasing suppression failed! Aliased peak at 14.1kHz is too high. Mag: {aliased_mag}, Fundamental: {fundamental_mag}"
    );
}
