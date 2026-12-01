use super::*;
use crate::data_model::NodeState;

#[test]
fn test_master_bus_presets_and_mono_maker() {
    let mut node = MasterBusNode::default();
    assert_eq!(node.preset, 0.0);
    assert!(node.mono_maker.enabled);
    assert_eq!(node.mono_maker.crossover, 120.0);

    // Apply Club preset
    node.set_parameter("preset", DataValue::Control(1.0));
    assert_eq!(node.preset, 1.0);
    assert_eq!(node.mono_maker.crossover, 135.0);
    assert_eq!(node.mono_maker.stereo_width, 1.15);
    assert_eq!(node.comp_node.sidechain_hpf, 85.0);
    assert_eq!(node.loudness_node.target_lufs, -9.5);

    // Apply Warm preset by name
    node.apply_named_preset("warm");
    assert_eq!(node.preset, 2.0);
    assert_eq!(node.mono_maker.crossover, 110.0);
    assert_eq!(node.comp_node.sidechain_hpf, 60.0);
    assert_eq!(node.loudness_node.target_lufs, -11.5);

    // Apply Cinematic preset by name
    node.apply_named_preset("cinematic");
    assert_eq!(node.preset, 4.0);
    assert_eq!(node.mono_maker.stereo_width, 1.30);
    assert_eq!(node.comp_node.sidechain_hpf, 80.0);

    // Query parameters
    assert_eq!(node.get_parameter("preset"), Some(DataValue::Control(4.0)));
    assert_eq!(
        node.get_parameter("comp_sc_hpf"),
        Some(DataValue::Control(80.0))
    );
    assert_eq!(
        node.get_parameter("mono_crossover"),
        Some(DataValue::Control(110.0))
    );
    assert_eq!(
        node.get_parameter("mono_width"),
        Some(DataValue::Control(1.30))
    );
}

#[test]
fn test_master_bus_mono_maker_centers_sub_bass() {
    let mut node = MasterBusNode::default();
    let mut pool = AudioBufferPool::new();
    let channels = 2;
    let frames = 256;
    let sample_rate = 44100.0;
    let ctx = ProcessContext {
        channels,
        sample_rate: sample_rate as f64,
        ..Default::default()
    };

    // Out-of-phase 60 Hz sub-bass: Left = +0.5, Right = -0.5
    let mut in_buf = pool.get_audio_buffer(frames, channels);
    let raw = in_buf.as_raw_mut();
    let tau = core::f32::consts::TAU;
    for i in 0..frames {
        let s = 0.5 * libm::sinf(tau * 60.0 * (i as f32) / sample_rate);
        raw[i * 2] = s;
        raw[i * 2 + 1] = -s;
    }

    let mut batch = pool.get_data_batch(1);
    batch.push(DataValue::Audio(in_buf));
    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let out_buf = out[0].as_audio().expect("expected audio");
    let raw_out = out_buf.as_raw();

    // In the steady state after filter initialization, the sub-bass L and R must be summed/centered
    // so that L and R are identical (mono) and phase-aligned
    let last_frame_l = raw_out[(frames - 1) * 2];
    let last_frame_r = raw_out[(frames - 1) * 2 + 1];
    let diff = (last_frame_l - last_frame_r).abs();
    assert!(
        diff < 0.05,
        "Sub-bass out-of-phase bass was not centered: L={last_frame_l}, R={last_frame_r}, diff={diff}"
    );
}

#[test]
fn test_master_bus_definition_has_correct_ports() {
    let node = MasterBusNode::default();
    let def = node.definition();
    assert_eq!(def.name, "MasterBus");
    assert_eq!(def.inputs.len(), 2, "Should have main in + sidechain");
    assert_eq!(def.outputs.len(), 1, "Should have one output");
    assert_eq!(def.inputs[0].name, "in");
    assert_eq!(def.inputs[1].name, "sidechain");
    assert_eq!(def.outputs[0].name, "out");
}

#[test]
fn test_master_bus_has_parameters() {
    let node = MasterBusNode::default();
    let params = node.parameters();
    assert!(!params.is_empty(), "MasterBus should expose parameters");
    // Check that EQ, compressor, and limiter params are present
    let names: Vec<&str> = params.iter().map(|p| p.name.as_str()).collect();
    assert!(names.contains(&"eq_low_freq"), "Should have EQ low freq");
    assert!(
        names.contains(&"comp_thresh"),
        "Should have compressor threshold"
    );
    assert!(
        names.contains(&"limiter_ceiling"),
        "Should have limiter ceiling"
    );
}

#[test]
fn test_master_bus_parameter_routing_eq() {
    let mut node = MasterBusNode::default();
    node.set_parameter("eq_low_gain", DataValue::Control(6.0));
    let val = node.get_parameter("eq_low_gain");
    match val {
        Some(DataValue::Control(v)) => {
            assert!(
                (v - 6.0).abs() < f32::EPSILON,
                "EQ low gain should be 6.0, got {v}"
            );
        }
        _ => panic!("Expected Control value for eq_low_gain"),
    }
}

#[test]
fn test_master_bus_parameter_routing_compressor() {
    let mut node = MasterBusNode::default();
    node.set_parameter("comp_thresh", DataValue::Control(-10.0));
    let val = node.get_parameter("comp_thresh");
    match val {
        Some(DataValue::Control(v)) => {
            assert!(
                (v - (-10.0)).abs() < f32::EPSILON,
                "Comp threshold should be -10.0, got {v}"
            );
        }
        _ => panic!("Expected Control value for comp_thresh"),
    }
}

#[test]
fn test_master_bus_parameter_routing_limiter() {
    let mut node = MasterBusNode::default();
    node.set_parameter("limiter_ceiling", DataValue::Control(-3.0));
    let val = node.get_parameter("limiter_ceiling");
    match val {
        Some(DataValue::Control(v)) => {
            assert!(
                (v - (-3.0)).abs() < f32::EPSILON,
                "Limiter ceiling should be -3.0, got {v}"
            );
        }
        _ => panic!("Expected Control value for limiter_ceiling"),
    }
}

#[test]
fn test_master_bus_unknown_parameter_returns_none() {
    let node = MasterBusNode::default();
    assert!(
        node.get_parameter("nonexistent").is_none(),
        "Unknown parameter should return None"
    );
}

#[test]
fn test_master_bus_state_parameter_routing() {
    let mut state = MasterBusState::default();
    state.set_parameter("eq_low_gain", DataValue::Control(3.0));
    let val = state.get_parameter("eq_low_gain");
    match val {
        Some(DataValue::Control(v)) => {
            assert!(
                (v - 3.0).abs() < f32::EPSILON,
                "State eq_low_gain should be 3.0, got {v}"
            );
        }
        _ => panic!("Expected Control value from state eq_low_gain"),
    }
}

#[test]
fn test_master_bus_state_unknown_parameter() {
    let state = MasterBusState::default();
    assert!(
        state.get_parameter("unknown_param").is_none(),
        "Unknown state parameter should return None"
    );
}

#[test]
fn test_master_bus_poll_counter_cycles() {
    let mut node = MasterBusNode::default();
    // Poll 3 times to go through the cycle
    node.poll_status();
    assert_eq!(node.poll_counter, 1);
    node.poll_status();
    assert_eq!(node.poll_counter, 2);
    node.poll_status();
    assert_eq!(node.poll_counter, 0);
}

#[cfg(test)]
mod f3_default_master_tests {
    use super::*;
    use crate::graph::{AudioBufferPool, DataValue, GraphNode, ProcessContext};

    #[test]
    fn master_bus_default_has_neutral_transparent_field_values() {
        let n = MasterBusNode::default();
        // Spectrally flat zero-config EQ curve.
        assert_eq!(n.eq_node.low_freq, MASTER_EQ_LOW_FREQ);
        assert_eq!(n.eq_node.low_gain, MASTER_EQ_LOW_GAIN);
        assert_eq!(n.eq_node.peak1_freq, MASTER_EQ_PEAK1_FREQ);
        assert_eq!(n.eq_node.peak1_gain, MASTER_EQ_PEAK1_GAIN);
        assert_eq!(n.eq_node.peak1_q, MASTER_EQ_PEAK1_Q);
        assert_eq!(n.eq_node.peak2_freq, MASTER_EQ_PEAK2_FREQ);
        assert_eq!(n.eq_node.peak2_gain, MASTER_EQ_PEAK2_GAIN);
        assert_eq!(n.eq_node.peak2_q, MASTER_EQ_PEAK2_Q);
        assert_eq!(n.eq_node.high_freq, MASTER_EQ_HIGH_FREQ);
        assert_eq!(n.eq_node.high_gain, MASTER_EQ_HIGH_GAIN);
        // Compressor glue + sub-bass mono + neutral bypass defaults.
        assert_eq!(n.comp_node.thresh, MASTER_COMP_THRESH);
        assert_eq!(n.comp_node.ratio, MASTER_COMP_RATIO);
        assert_eq!(n.comp_node.attack, MASTER_COMP_ATTACK);
        assert_eq!(n.comp_node.release, MASTER_COMP_RELEASE);
        assert_eq!(n.comp_node.makeup, MASTER_COMP_MAKEUP);
        assert_eq!(n.comp_node.knee, MASTER_COMP_KNEE);
        assert_eq!(n.comp_node.sidechain_hpf, MASTER_COMP_SC_HPF);
        assert!(!n.balancer_node.enabled);
        assert!(!n.loudness_node.enabled);
        assert_eq!(n.exciter_node.bypass, MASTER_STAGE_BYPASSED);
        // Limiter & true-peak ceiling safety.
        assert_eq!(n.limiter_node.ceiling, MASTER_LIMITER_CEILING);
        assert_eq!(n.limiter_node.release, MASTER_LIMITER_RELEASE);
        assert_eq!(n.maximizer_node.ceiling, MASTER_MAXIMIZER_CEILING_DBTP);
        assert_eq!(n.maximizer_node.drive, TRANSPARENT_MAXIMIZER_DRIVE_DB);
    }

    #[test]
    fn eq_node_default_stays_flat() {
        // Guard: the bus-level defaults must NOT change the standalone EqNode.
        let eq = EqNode::default();
        assert_eq!(eq.low_gain, 0.0);
        assert_eq!(eq.peak1_gain, 0.0);
        assert_eq!(eq.peak2_gain, 0.0);
        assert_eq!(eq.high_gain, 0.0);
    }

    #[test]
    fn master_eq_smoothers_start_at_targets() {
        // No audible start-up ramp: smoother current values equal the targets.
        let n = MasterBusNode::default();
        assert_eq!(
            n.eq_node.low_gain_smoother.current_value,
            MASTER_EQ_LOW_GAIN
        );
        assert_eq!(
            n.eq_node.high_gain_smoother.current_value,
            MASTER_EQ_HIGH_GAIN
        );
        assert_eq!(
            n.eq_node.peak1_gain_smoother.current_value,
            MASTER_EQ_PEAK1_GAIN
        );
    }

    #[test]
    fn limiter_oversampling_on_by_default() {
        let n = MasterBusNode::default();
        assert_eq!(n.limiter_node.oversample, MASTER_LIMITER_OVERSAMPLE);
        assert!(
            n.limiter_node.oversample > 0.5,
            "oversampling should be enabled"
        );
        // And the parameter metadata exposes it, defaulting to on.
        let params = n.parameters();
        let p = params
            .iter()
            .find(|p| p.name == "limiter_oversample")
            .expect("limiter_oversample param should exist");
        assert_eq!(p.default, MASTER_LIMITER_OVERSAMPLE);
    }

    /// Aggregate stats captured from a full render, used by the peak-safety and
    /// multi-sample-rate stability tests.
    struct SignalStats {
        /// Integrated LUFS reported by the built-in loudness meter.
        integrated_lufs: f32,
        /// Sample-peak of the whole render, in dBFS.
        peak_db: f32,
        /// Largest adjacent-sample step on the left channel (click detector).
        max_abs_delta: f32,
        /// Sample-peak of the final rendered block, linear (collapse detector).
        final_window_peak: f32,
        /// True iff every rendered output sample was finite (NaN/Inf detector).
        /// `f32::max` silently ignores NaN, so peak/RMS alone cannot detect it.
        all_finite: bool,
    }

    /// Runs a representative stereo mix (1 kHz + 100 Hz tones) through the node
    /// for `seconds` and returns aggregate loudness/peak/click/collapse stats.
    fn run_signal(node: &mut MasterBusNode, sample_rate: f32, seconds: f32) -> SignalStats {
        let channels = 2;
        // The non-expanding pool caps audio buffers at MAX_FRAMES*MAX_CHANNELS,
        // so keep each block small (128 stereo frames = 256 samples).
        let block = 128usize;
        let total = (sample_rate * seconds) as usize;
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels,
            sample_rate: f64::from(sample_rate),
            ..Default::default()
        };
        let dp1 = core::f32::consts::TAU * 1000.0 / sample_rate;
        let dp2 = core::f32::consts::TAU * 100.0 / sample_rate;
        let mut ph1 = 0.0f32;
        let mut ph2 = 0.0f32;
        let mut peak = 0.0f32;
        let mut max_abs_delta = 0.0f32;
        let mut prev_left = 0.0f32;
        let mut final_window_peak = 0.0f32;
        let mut all_finite = true;
        let mut done = 0usize;
        while done < total {
            let frames = block.min(total - done);
            let mut audio_in = pool.get_audio_buffer(frames, channels);
            {
                let raw = audio_in.as_raw_mut();
                for i in 0..frames {
                    let s = 0.4 * libm::sinf(ph1) + 0.4 * libm::sinf(ph2);
                    ph1 += dp1;
                    ph2 += dp2;
                    raw[i * channels] = s;
                    raw[i * channels + 1] = s;
                }
            }
            let mut batch = pool.get_data_batch(1);
            batch.push(DataValue::Audio(audio_in));
            let out = node.process_buffer(batch, frames, &mut pool, &ctx);
            let is_final = done + frames >= total;
            if let Some(a) = out[0].as_audio() {
                let raw = a.as_raw();
                for &v in raw {
                    if !v.is_finite() {
                        all_finite = false;
                    }
                    peak = peak.max(v.abs());
                }
                // Track click delta + final-window peak on the left channel.
                for i in 0..frames {
                    let left = raw[i * channels];
                    let d = (left - prev_left).abs();
                    if d > max_abs_delta {
                        max_abs_delta = d;
                    }
                    prev_left = left;
                    if is_final {
                        final_window_peak = final_window_peak.max(left.abs());
                    }
                }
            }
            done += frames;
        }
        let peak_db = 20.0 * libm::log10f(peak.max(1e-9));
        SignalStats {
            integrated_lufs: node.lufs_node.integrated_lufs,
            peak_db,
            max_abs_delta,
            final_window_peak,
            all_finite,
        }
    }

    #[test]
    fn master_bus_default_is_peak_safe_and_loud() {
        let mut node = MasterBusNode::default();
        let stats = run_signal(&mut node, 44_100.0, 1.0);
        // The oversampled limiter must keep the output at/under its ceiling.
        assert!(
            stats.peak_db <= MASTER_LIMITER_CEILING + 0.5,
            "output peak {} dBFS exceeds ceiling {MASTER_LIMITER_CEILING} dBTP",
            stats.peak_db
        );
        // For this hot two-tone input (two 0.4 peak sines), the neutral default
        // chain passes programme level cleanly under the -1.2 dBTP ceiling without
        // non-finite telemetry or unexpected attenuation.
        assert!(stats.integrated_lufs.is_finite(), "LUFS should be finite");
        assert!(
            (-12.0..0.0).contains(&stats.integrated_lufs),
            "integrated LUFS {} not in the expected hot-input range",
            stats.integrated_lufs
        );
    }

    /// Regression (Challenger B, HIGH severity): the default `MasterBus` must
    /// be peak-safe, click-free and stable across sample rates — including the
    /// sub-24 kHz rates where high-shelf bands approach or exceed Nyquist. Before
    /// the EQ Nyquist clamp, 16 kHz/22.05 kHz overshot to +0.02 dBFS, clicked
    /// (Δ≈1.50), then collapsed to silence. This closes the earlier 44.1 kHz-only
    /// coverage gap.
    #[test]
    fn master_bus_default_is_stable_across_sample_rates() {
        for &sr in &[16_000.0_f32, 22_050.0, 44_100.0, 48_000.0, 96_000.0] {
            let mut node = MasterBusNode::default();
            let stats = run_signal(&mut node, sr, 0.5);
            // 1. Peak-safe: within the limiter ceiling (+ estimator tolerance).
            assert!(
                stats.peak_db <= MASTER_LIMITER_CEILING + 0.5,
                "sr={sr}: peak {} dBFS exceeds ceiling {MASTER_LIMITER_CEILING} dBTP",
                stats.peak_db
            );
            // 2. Finite LUFS (no NaN/Inf anywhere in the loudness path).
            assert!(
                stats.integrated_lufs.is_finite(),
                "sr={sr}: integrated LUFS must be finite, got {}",
                stats.integrated_lufs
            );
            // 3. No collapse to silence: the final block must still carry signal.
            assert!(
                stats.final_window_peak > 1e-4,
                "sr={sr}: master collapsed to silence (final-window peak {})",
                stats.final_window_peak
            );
            // 4. No click: adjacent-sample step stays well below the 1.5 threshold.
            assert!(
                stats.max_abs_delta < 1.5,
                "sr={sr}: click detected (max |delta| {})",
                stats.max_abs_delta
            );
        }
    }

    #[test]
    fn compressor_makeup_increases_loudness() {
        // Isolate the makeup contribution: identical neutral default chain, +2.0 dB makeup vs default 0.0 dB.
        const TEST_COMP_MAKEUP_DB: f32 = 2.0;
        let sample_rate = 44_100.0;
        let mut with_makeup = MasterBusNode::default();
        with_makeup.set_parameter("comp_makeup", DataValue::Control(TEST_COMP_MAKEUP_DB));
        let loud_lufs = run_signal(&mut with_makeup, sample_rate, 1.0).integrated_lufs;

        let mut no_makeup = MasterBusNode::default();
        let quiet_lufs = run_signal(&mut no_makeup, sample_rate, 1.0).integrated_lufs;

        assert!(
            loud_lufs > quiet_lufs,
            "makeup gain ({loud_lufs} LUFS) should be louder than no makeup ({quiet_lufs} LUFS)"
        );
    }

    /// Regression (Challenger B REFUTE, iter2, HIGH): `MasterBus::set_parameter`
    /// does NOT range-clamp, so a user override such as `eq_high_freq = -500`
    /// reaches `EqNode::calc_coeffs` directly. Before the `MIN_FREQ_HZ`
    /// lower-bound clamp this produced `Inf`/`NaN` coefficients and collapsed the
    /// master to silence at EVERY sample rate (incl. 44.1k/48k), on all bands.
    /// The clamp must keep the master finite, loud and peak-safe regardless of a
    /// degenerate user freq override.
    #[test]
    fn master_bus_negative_eq_freq_override_does_not_collapse() {
        for &param in &["eq_low_freq", "eq_high_freq"] {
            for &sr in &[44_100.0_f32, 48_000.0, 96_000.0] {
                let mut node = MasterBusNode::default();
                // set_parameter does NOT range-clamp: -500 reaches the EqNode.
                node.set_parameter(param, DataValue::Control(-500.0));
                let stats = run_signal(&mut node, sr, 0.5);
                // 1. Every output sample finite (no NaN/Inf leaking downstream).
                assert!(
                    stats.all_finite,
                    "{param}@{sr}: output must be finite (no NaN/Inf)"
                );
                // 2. Peak-safe: finite and within the limiter ceiling (+tolerance).
                assert!(
                    stats.peak_db.is_finite() && stats.peak_db <= MASTER_LIMITER_CEILING + 0.5,
                    "{param}@{sr}: peak {} dBFS exceeds ceiling {MASTER_LIMITER_CEILING} dBTP",
                    stats.peak_db
                );
                // 3. Finite LUFS (loudness path has no NaN/Inf).
                assert!(
                    stats.integrated_lufs.is_finite(),
                    "{param}@{sr}: integrated LUFS must be finite, got {}",
                    stats.integrated_lufs
                );
                // 4. No collapse to silence: the final block still carries signal.
                assert!(
                    stats.final_window_peak > 1e-4,
                    "{param}@{sr}: master collapsed to silence (final-window peak {})",
                    stats.final_window_peak
                );
            }
        }
    }

    #[test]
    fn master_bus_parameter_hydration_is_order_independent() {
        const OVERRIDE_HIGH_GAIN_DB: f32 = 2.5;
        const OVERRIDE_PEAK2_GAIN_DB: f32 = -1.5;
        let mut state = MasterBusState::default();
        state.eq.high_gain = OVERRIDE_HIGH_GAIN_DB;
        state.eq.peak2_gain = OVERRIDE_PEAK2_GAIN_DB;
        state.comp.threshold_db = -6.0;
        state.comp.attack_ms = 1.0;
        state.comp.knee_db = 0.0;
        state.limiter.ceiling = -0.1;
        state.limiter.oversample = 0.0;

        let proto = MasterBusNode::default();
        let pairs: Vec<(alloc::string::String, f32)> = proto
            .parameters()
            .into_iter()
            .filter_map(|def| {
                crate::data_model::NodeState::get_parameter(&state, &def.name)
                    .and_then(|v| v.as_control())
                    .map(|v| (def.name, v))
            })
            .collect();

        let mut forward_node = MasterBusNode::default();
        for (k, v) in &pairs {
            forward_node.set_parameter(k, DataValue::Control(*v));
        }

        let mut reverse_node = MasterBusNode::default();
        for (k, v) in pairs.iter().rev() {
            reverse_node.set_parameter(k, DataValue::Control(*v));
        }

        assert_eq!(forward_node.eq_node.high_gain, OVERRIDE_HIGH_GAIN_DB);
        assert_eq!(reverse_node.eq_node.high_gain, OVERRIDE_HIGH_GAIN_DB);
        assert_eq!(forward_node.eq_node.peak2_gain, OVERRIDE_PEAK2_GAIN_DB);
        assert_eq!(reverse_node.eq_node.peak2_gain, OVERRIDE_PEAK2_GAIN_DB);
        assert_eq!(forward_node.comp_node.thresh, -6.0);
        assert_eq!(reverse_node.comp_node.thresh, -6.0);
        assert_eq!(forward_node.comp_node.attack, 1.0);
        assert_eq!(reverse_node.comp_node.attack, 1.0);
        assert_eq!(forward_node.limiter_node.oversample, 0.0);
        assert_eq!(reverse_node.limiter_node.oversample, 0.0);

        // Explicitly changing to another preset (1.0) and back (0.0) still applies the preset bundle.
        reverse_node.set_parameter("preset", DataValue::Control(1.0));
        assert_eq!(reverse_node.preset, 1.0);
        reverse_node.set_parameter("preset", DataValue::Control(0.0));
        assert_eq!(reverse_node.eq_node.high_gain, MASTER_EQ_HIGH_GAIN);
    }

    #[test]
    fn master_bus_transparent_preset_and_override_roundtrip() {
        let mut node = MasterBusNode::default();
        node.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
        assert_eq!(node.get_parameter("preset"), Some(DataValue::Control(5.0)));
        assert_eq!(
            node.get_parameter("eq_low_gain"),
            Some(DataValue::Control(0.0))
        );
        assert_eq!(
            node.get_parameter("eq_peak1_gain"),
            Some(DataValue::Control(0.0))
        );
        assert_eq!(
            node.get_parameter("eq_peak2_gain"),
            Some(DataValue::Control(0.0))
        );
        assert_eq!(
            node.get_parameter("eq_high_gain"),
            Some(DataValue::Control(0.0))
        );
        assert_eq!(
            node.get_parameter("exciter_off"),
            Some(DataValue::Control(1.0))
        );
        assert_eq!(
            node.get_parameter("balance_off"),
            Some(DataValue::Control(1.0))
        );
        assert_eq!(
            node.get_parameter("loudness_off"),
            Some(DataValue::Control(1.0))
        );
        assert_eq!(
            node.get_parameter("mono_off"),
            Some(DataValue::Control(0.0))
        );
        assert_eq!(
            node.get_parameter("mono_crossover"),
            Some(DataValue::Control(120.0))
        );
        assert_eq!(
            node.get_parameter("mono_width"),
            Some(DataValue::Control(1.0))
        );
        assert_eq!(
            node.get_parameter("comp_thresh"),
            Some(DataValue::Control(-14.0))
        );
        assert_eq!(
            node.get_parameter("comp_ratio"),
            Some(DataValue::Control(1.5))
        );
        assert_eq!(
            node.get_parameter("comp_attack"),
            Some(DataValue::Control(25.0))
        );
        assert_eq!(
            node.get_parameter("comp_release"),
            Some(DataValue::Control(160.0))
        );
        assert_eq!(
            node.get_parameter("comp_knee"),
            Some(DataValue::Control(6.0))
        );
        assert_eq!(
            node.get_parameter("comp_makeup"),
            Some(DataValue::Control(0.0))
        );
        assert_eq!(
            node.get_parameter("comp_sc_hpf"),
            Some(DataValue::Control(110.0))
        );
        assert_eq!(
            node.get_parameter("limiter_ceiling"),
            Some(DataValue::Control(-1.2))
        );
        assert_eq!(
            node.get_parameter("maximizer_ceiling"),
            Some(DataValue::Control(-1.2))
        );
        assert_eq!(
            node.get_parameter("maximizer_drive"),
            Some(DataValue::Control(0.0))
        );

        // Customizing a parameter on Transparent preset resists redundant preset=5.0 hydration.
        node.set_parameter("eq_high_gain", DataValue::Control(1.25));
        node.set_parameter("preset", DataValue::Control(PRESET_TRANSPARENT_ID));
        assert_eq!(
            node.get_parameter("eq_high_gain"),
            Some(DataValue::Control(1.25))
        );

        // Switching to Club (1.0) engages genre coloration/auto-gain; switching back to Default
        // (0.0) restores neutral zero-config bypasses and unified -1.2 dBTP ceiling.
        node.set_parameter("preset", DataValue::Control(1.0));
        assert_eq!(
            node.get_parameter("balance_off"),
            Some(DataValue::Control(MASTER_STAGE_ENABLED))
        );
        assert_eq!(
            node.get_parameter("loudness_off"),
            Some(DataValue::Control(MASTER_STAGE_ENABLED))
        );
        assert_eq!(
            node.get_parameter("exciter_off"),
            Some(DataValue::Control(MASTER_STAGE_ENABLED))
        );
        node.set_parameter("preset", DataValue::Control(0.0));
        assert_eq!(
            node.get_parameter("balance_off"),
            Some(DataValue::Control(MASTER_STAGE_BYPASSED))
        );
        assert_eq!(
            node.get_parameter("loudness_off"),
            Some(DataValue::Control(MASTER_STAGE_BYPASSED))
        );
        assert_eq!(
            node.get_parameter("exciter_off"),
            Some(DataValue::Control(MASTER_STAGE_BYPASSED))
        );
        assert_eq!(
            node.get_parameter("maximizer_ceiling"),
            Some(DataValue::Control(MASTER_MAXIMIZER_CEILING_DBTP))
        );

        // Named preset resolves `#transparent` / `"transparent"`.
        node.apply_named_preset("transparent");
        assert_eq!(node.preset, PRESET_TRANSPARENT_ID);
        assert_eq!(
            node.get_parameter("balance_off"),
            Some(DataValue::Control(1.0))
        );
    }

    #[test]
    fn test_master_bus_comp_makeup_smoother_sample_rate_invariant() {
        let mut ratios = Vec::new();
        for &sr in &[44_100.0_f64, 48_000.0, 96_000.0, 192_000.0] {
            let mut bus = MasterBusNode::default();
            if (sr - f64::from(crate::constants::DEFAULT_SAMPLE_RATE)).abs() > 0.5 {
                bus.activate_impl(sr, 256);
            }
            bus.comp_node.makeup_smoother.set_immediate(0.0);
            bus.comp_node.makeup_smoother.set_target(1.0);
            let steps = (MAKEUP_SMOOTH_TIME_SECS as f64 * sr).round() as usize;
            let mut cur = 0.0_f32;
            for _ in 0..steps {
                cur = bus.comp_node.makeup_smoother.process();
            }
            let expected = 1.0 - libm::expf(-1.0);
            assert!(
                (cur - expected).abs() < 0.01,
                "MasterBus makeup_smoother @{sr}Hz after 1 tau expected ~{expected:.4}, got {cur:.4}"
            );
            ratios.push(cur);
        }
        let min_r = ratios.iter().copied().fold(f32::INFINITY, f32::min);
        let max_r = ratios.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_r - min_r < 0.005,
            "MasterBus makeup_smoother not sample-rate invariant: {ratios:?}"
        );
    }
}
