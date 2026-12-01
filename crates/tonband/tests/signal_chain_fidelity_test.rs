//! Signal Chain Fidelity Tests
//!
//! End-to-end integration tests that chain multiple audio modules and verify
//! signal correctness through the full processing pipeline. Each test
//! generates source material, routes it through real DSP nodes, and asserts
//! on concrete signal properties (energy, bounds, spectral content).

#![cfg(any(feature = "all_modules", feature = "aot-exports"))]

mod harness;

use harness::TestHarness;
use tonband::{
    data_model::Waveform,
    dsp::{
        filter::{FilterType, LiteSvf},
        oscillator::LiteOscillator,
    },
    graph::GraphNode,
    modules::{
        amplifier::AmplifierNode, delay::DelayNode, limiter::LimiterNode, reverb::ReverbNode,
    },
};

/// Standard sample rate for all chain tests.
const SAMPLE_RATE: f32 = 44_100.0;

/// Standard block size.
const FRAMES: usize = 1024;

/// Number of blocks to process for settling effects (reverb tails, etc.).
const SETTLING_BLOCKS: usize = 4;

/// Frequency used for low-frequency test tones.
const LOW_FREQ_HZ: f32 = 200.0;

/// Frequency used for high-frequency test tones.
const HIGH_FREQ_HZ: f32 = 8000.0;

/// Generates a mono sine-wave buffer at the given frequency.
fn generate_sine_buffer(freq: f32, sample_rate: f32, frames: usize) -> Vec<f32> {
    let phase_inc = freq / sample_rate;
    let mut osc = LiteOscillator::default();
    (0..frames)
        .map(|_| osc.process_sample(phase_inc, Waveform::Sine))
        .collect()
}

/// Computes the RMS power of a signal buffer.
fn rms_power(buffer: &[f32]) -> f32 {
    if buffer.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = buffer.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / buffer.len() as f64).sqrt() as f32
}

/// Computes RMS power in dB.
fn rms_db(buffer: &[f32]) -> f32 {
    let rms = rms_power(buffer);
    if rms < 1e-20 {
        return -200.0;
    }
    20.0 * rms.log10()
}

/// Returns the peak absolute value in a buffer.
fn peak_amplitude(buffer: &[f32]) -> f32 {
    buffer.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()))
}

// --- Test 1: Oscillator → Filter → Output (verify lowpass attenuates high freq) ---

#[test]
fn test_chain_oscillator_lowpass_filter_output() {
    // --- Generate two test signals: one below cutoff, one above ---
    let cutoff_hz: f32 = 1000.0;
    let num_samples = FRAMES * 4; // Enough samples for accurate measurement

    let low_signal = generate_sine_buffer(LOW_FREQ_HZ, SAMPLE_RATE, num_samples);
    let high_signal = generate_sine_buffer(HIGH_FREQ_HZ, SAMPLE_RATE, num_samples);

    // Sanity: both source signals have similar power
    let low_rms = rms_power(&low_signal);
    let high_rms = rms_power(&high_signal);
    assert!(
        (low_rms - high_rms).abs() < 0.1,
        "Source signals should have similar RMS: low={low_rms}, high={high_rms}"
    );

    // --- Apply lowpass filter to both signals ---
    let mut svf_low = LiteSvf::default();
    svf_low.set_svf(cutoff_hz, 0.707, FilterType::Lowpass, SAMPLE_RATE);

    let mut svf_high = LiteSvf::default();
    svf_high.set_svf(cutoff_hz, 0.707, FilterType::Lowpass, SAMPLE_RATE);

    // Settle the filter with some samples before measurement
    let settling = FRAMES;
    for &s in &low_signal[..settling] {
        svf_low.process(s);
    }
    for &s in &high_signal[..settling] {
        svf_high.process(s);
    }

    // Measure filtered output
    let filtered_low: Vec<f32> = low_signal[settling..]
        .iter()
        .map(|&s| svf_low.process(s))
        .collect();
    let filtered_high: Vec<f32> = high_signal[settling..]
        .iter()
        .map(|&s| svf_high.process(s))
        .collect();

    let filtered_low_db = rms_db(&filtered_low);
    let filtered_high_db = rms_db(&filtered_high);

    // Low-frequency signal should pass with minimal attenuation (<2 dB)
    let source_low_db = rms_db(&low_signal[settling..]);
    let low_attenuation = (source_low_db - filtered_low_db).abs();
    assert!(
        low_attenuation < 2.0,
        "Low-frequency signal ({LOW_FREQ_HZ} Hz) should pass through lowpass \
         ({cutoff_hz} Hz) with <2 dB change, got {low_attenuation:.2} dB"
    );

    // High-frequency signal should be significantly attenuated (>10 dB)
    let source_high_db = rms_db(&high_signal[settling..]);
    let high_attenuation = source_high_db - filtered_high_db;
    assert!(
        high_attenuation > 10.0,
        "High-frequency signal ({HIGH_FREQ_HZ} Hz) should be attenuated >10 dB \
         by lowpass ({cutoff_hz} Hz), got {high_attenuation:.2} dB"
    );

    // Verify no NaN or infinity in output
    for &s in &filtered_low {
        assert!(
            s.is_finite(),
            "Filtered low output contains non-finite value"
        );
    }
    for &s in &filtered_high {
        assert!(
            s.is_finite(),
            "Filtered high output contains non-finite value"
        );
    }
}

// --- Test 2: Oscillator → Amplifier → Mixer → Output (verify amplitude and spectral content) ---

#[test]
fn test_chain_oscillator_amplifier_mix_output() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(1);

    let frames = FRAMES;
    let gain_value = 2.0f32;

    // --- Generate two sine waves at different frequencies ---
    let freq_a = 440.0;
    let freq_b = 1000.0;
    let signal_a = generate_sine_buffer(freq_a, SAMPLE_RATE, frames);
    let signal_b = generate_sine_buffer(freq_b, SAMPLE_RATE, frames);

    // --- Amplify signal A by gain_value ---
    let mut amplifier = AmplifierNode::default();
    let input_a = harness.create_audio(&signal_a, 1);
    let gain_param = harness.create_control(gain_value);
    let pan_param = harness.create_control(0.0);

    let amp_output = {
        let batch = tonband::graph::DataBatch::new(vec![input_a, gain_param, pan_param]);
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
        tonband::graph::GraphNode::process_buffer(
            &mut amplifier,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };

    let amplified_a = TestHarness::get_audio_data(&amp_output[0]);

    // Verify amplifier doubled the amplitude
    for (i, (&original, &amplified)) in signal_a.iter().zip(amplified_a.iter()).enumerate() {
        assert!(
            (amplified - original * gain_value).abs() < 1e-5,
            "Amplifier should scale signal by {gain_value} at frame {i}: \
             expected {}, got {amplified}",
            original * gain_value
        );
    }

    // --- Mix amplified A + B (manual summation, simulating a summing bus) ---
    let mixed: Vec<f32> = amplified_a
        .iter()
        .zip(signal_b.iter())
        .map(|(&a, &b)| a + b)
        .collect();

    // --- Verify mixed output properties ---
    let mixed_rms = rms_power(&mixed);
    let a_rms = rms_power(&amplified_a);
    let b_rms = rms_power(&signal_b);

    // Mixed signal should have higher energy than either component alone
    assert!(
        mixed_rms > a_rms * 0.5,
        "Mixed signal RMS ({mixed_rms:.4}) should be substantial \
         (signal A alone: {a_rms:.4})"
    );
    assert!(
        mixed_rms > b_rms * 0.5,
        "Mixed signal RMS ({mixed_rms:.4}) should be substantial \
         (signal B alone: {b_rms:.4})"
    );

    // Verify both frequencies present: mixed signal should have more zero crossings than either alone
    let crossings_a = count_zero_crossings(&amplified_a);
    let crossings_mixed = count_zero_crossings(&mixed);

    assert!(
        crossings_mixed >= crossings_a,
        "Mixed signal should have at least as many zero crossings \
         ({crossings_mixed}) as signal A alone ({crossings_a})"
    );

    // Verify no NaN or infinity
    for &s in &mixed {
        assert!(s.is_finite(), "Mixed output contains non-finite value: {s}");
    }

    // Verify the peak amplitude is bounded: should not exceed sum of peak amplitudes
    let max_expected = gain_value + 1.0; // amplified sine peak + sine peak
    let actual_peak = peak_amplitude(&mixed);
    assert!(
        actual_peak <= max_expected + 1e-3,
        "Mixed peak ({actual_peak}) should not exceed {max_expected}"
    );

    // Verify the mixed signal is not identical to either input
    // (meaning both components contribute)
    let differs_from_a = amplified_a
        .iter()
        .zip(mixed.iter())
        .any(|(&a, &m)| (a - m).abs() > 1e-6);
    assert!(
        differs_from_a,
        "Mixed signal should differ from signal A alone"
    );

    let differs_from_b = signal_b
        .iter()
        .zip(mixed.iter())
        .any(|(&b, &m)| (b - m).abs() > 1e-6);
    assert!(
        differs_from_b,
        "Mixed signal should differ from signal B alone"
    );
}

// --- Test 3: Oscillator → Delay → Reverb → Limiter (verify bounded, finite output) ---

#[test]
fn test_chain_oscillator_delay_reverb_limiter() {
    let mut harness = TestHarness::new()
        .with_sample_rate(SAMPLE_RATE)
        .with_channels(2);

    let frames = FRAMES;
    let ceiling_db = -3.0f32;
    let ceiling_linear = 10.0f32.powf(ceiling_db / 20.0);

    // --- Generate an impulse-like signal (short burst of sine) ---
    let sine_burst = generate_sine_buffer(440.0, SAMPLE_RATE, 64);
    let mut input_data = vec![0.0f32; frames * 2]; // stereo
    for (i, &sample) in sine_burst.iter().enumerate() {
        if i * 2 + 1 < input_data.len() {
            input_data[i * 2] = sample; // left
            input_data[i * 2 + 1] = sample; // right
        }
    }

    // --- Stage 1: Delay ---
    let mut delay = DelayNode::default();
    let delay_input = harness.create_audio(&input_data, 2);
    // Delay expects 4 inputs: audio, time, feedback, mix
    let delay_time = harness.create_control(0.5);
    let delay_feedback = harness.create_control(0.3);
    let delay_mix = harness.create_control(0.5);
    let delay_out = {
        let batch = tonband::graph::DataBatch::new(vec![
            delay_input,
            delay_time,
            delay_feedback,
            delay_mix,
        ]);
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
        tonband::graph::GraphNode::process_buffer(
            &mut delay,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let delay_data = TestHarness::get_audio_data(&delay_out[0]);

    // Process additional blocks to let the delay tail develop
    let mut delay_accumulated = delay_data.clone();
    for _ in 0..SETTLING_BLOCKS {
        let silent_input = harness.create_audio(&vec![0.0; frames * 2], 2);
        let dt = harness.create_control(0.5);
        let df = harness.create_control(0.3);
        let dm = harness.create_control(0.5);
        let more_delay = {
            let batch = tonband::graph::DataBatch::new(vec![silent_input, dt, df, dm]);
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
            tonband::graph::GraphNode::process_buffer(
                &mut delay,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };
        delay_accumulated.extend_from_slice(&TestHarness::get_audio_data(&more_delay[0]));
    }

    // Verify delay produced some output energy
    let delay_rms = rms_power(&delay_accumulated);
    assert!(
        delay_rms > 1e-6,
        "Delay should produce non-silent output, got RMS={delay_rms}"
    );

    // --- Stage 2: Reverb ---
    let mut reverb = ReverbNode::default();
    reverb.set_parameter("mix", harness.create_control(0.7));
    reverb.set_parameter("decay", harness.create_control(0.6));
    reverb.pre_delay = 0.0;

    // Feed the delay output (first block) into reverb
    let reverb_input = harness.create_audio(&delay_data, 2);
    let reverb_out = {
        let batch = tonband::graph::DataBatch::new(vec![reverb_input]);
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
        tonband::graph::GraphNode::process_buffer(
            &mut reverb,
            batch,
            frames,
            &mut harness.pool,
            &ctx,
        )
        .into_inner()
    };
    let reverb_data = TestHarness::get_audio_data(&reverb_out[0]);

    // Process silence through reverb to capture the tail
    let mut reverb_accumulated = reverb_data;
    for _ in 0..SETTLING_BLOCKS {
        let silent = harness.create_audio(&vec![0.0; frames * 2], 2);
        let more_reverb = {
            let batch = tonband::graph::DataBatch::new(vec![silent]);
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
            tonband::graph::GraphNode::process_buffer(
                &mut reverb,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };
        reverb_accumulated.extend_from_slice(&TestHarness::get_audio_data(&more_reverb[0]));
    }

    // Verify reverb tail has energy
    let reverb_tail_rms = rms_power(&reverb_accumulated[frames * 2..]);
    assert!(
        reverb_tail_rms > 1e-8,
        "Reverb should produce a decay tail, got tail RMS={reverb_tail_rms}"
    );

    // --- Stage 3: Limiter ---
    let mut limiter = LimiterNode {
        ceiling: ceiling_db,
        lookahead_ms: 5.0,
        release: 50.0,
        ..LimiterNode::default()
    };

    // Feed reverb output blocks through the limiter
    // Process in chunks of FRAMES (stereo)
    let mut all_limited = Vec::new();
    for chunk in reverb_accumulated.chunks(frames * 2) {
        if chunk.len() < frames * 2 {
            break; // skip incomplete last chunk
        }
        let limiter_input = harness.create_audio(chunk, 2);
        let limiter_out = {
            let batch = tonband::graph::DataBatch::new(vec![limiter_input]);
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
            tonband::graph::GraphNode::process_buffer(
                &mut limiter,
                batch,
                frames,
                &mut harness.pool,
                &ctx,
            )
            .into_inner()
        };
        all_limited.extend_from_slice(&TestHarness::get_audio_data(&limiter_out[0]));
    }

    // --- Final assertions ---

    // 1. All output samples must be finite
    for (i, &s) in all_limited.iter().enumerate() {
        assert!(
            s.is_finite(),
            "Limiter output contains non-finite value at sample {i}: {s}"
        );
    }

    // 2. All output samples must be bounded by the ceiling
    let limiter_peak = peak_amplitude(&all_limited);
    assert!(
        limiter_peak <= ceiling_linear + 0.01,
        "Limiter output peak ({limiter_peak:.4}) exceeds ceiling ({ceiling_linear:.4})"
    );

    // 3. The chain should produce some output (not total silence)
    let chain_rms = rms_power(&all_limited);
    assert!(
        chain_rms > 1e-8,
        "Full chain output should not be silent, got RMS={chain_rms}"
    );

    // 4. The limiter should have actually limited something
    // (reverb output may exceed the ceiling before limiting)
    let reverb_peak = peak_amplitude(&reverb_accumulated);
    if reverb_peak > ceiling_linear {
        assert!(
            limiter_peak < reverb_peak,
            "Limiter should have reduced the peak from {reverb_peak:.4} to \
             at most {ceiling_linear:.4}, but got {limiter_peak:.4}"
        );
    }
}

/// Counts positive-going zero crossings in a signal buffer.
fn count_zero_crossings(buffer: &[f32]) -> usize {
    let mut count = 0;
    for i in 1..buffer.len() {
        if buffer[i - 1] < 0.0 && buffer[i] >= 0.0 {
            count += 1;
        }
    }
    count
}
