use super::*;
use crate::graph::ProcessContext;

#[test]
fn test_parameter_smoother_stability() {
    let mut smoother = GraphParameterSmoother::new(0.0);
    smoother.set_target(1.0);
    let mut steps = 0;
    while !smoother.is_stable() && steps < 10000 {
        let _val = smoother.next_value();
        steps += 1;
    }
    #[cfg(feature = "std")]
    println!(
        "Value: {}, Target: {}, stable: {}",
        smoother.current_value,
        smoother.target_value,
        smoother.is_stable()
    );
    assert!(
        smoother.is_stable(),
        "Failed to reach stability. Value was {}",
        smoother.current_value
    );
}

#[test]
fn test_parameter_smoother_denormal() {
    let _guard = crate::dsp::ScopedFlushDenormal::new();
    let mut smoother = GraphParameterSmoother::new(1e-5);
    smoother.set_target(1e-41);
    smoother.coefficient = 0.5;

    for _ in 0..100 {
        let _val = smoother.next_value();
    }

    assert_eq!(smoother.current_value, 0.0);
}

#[test]
fn test_smoother_underflow_prevention_large() {
    let mut smoother = GraphParameterSmoother::new(10.0);
    smoother.set_target(1e-35); // Close to subnormal

    for _ in 0..1000 {
        let _val = smoother.next_value();
    }
}

#[test]
fn test_parameter_smoother_oob() {
    let mut smoother = GraphParameterSmoother::new(0.0);
    let mut output = [0.0; 64];
    let mut context = ProcessContext::default();
    let param_buffer = [0.5, 0.6, 0.7];
    let mut param_slices_array: [Option<&[f32]>; 32] = [None; 32];
    param_slices_array[0] = Some(&param_buffer);
    context.param_slices = &param_slices_array;
    smoother.get_smoothed_parameter_buffer(&context, Some(0), None, 64, &mut output);

    // The rest of the buffer should be backfilled with the last value (0.7)
    assert!((output[2] - 0.7).abs() < 1e-5);
    assert!((output[63] - 0.7).abs() < 1e-5);
    assert!((smoother.current_value - 0.7).abs() < 1e-5);
}

#[test]
fn test_smoother_sample_rate_awareness() {
    // At 48kHz and 96kHz with the same time constant, the smoother should
    // reach the same value after the same wall-clock time (i.e. 2× more
    // samples at 96kHz).
    let time_ms = 5.0;
    let wall_time_ms = 10.0;
    let samples_48k = (wall_time_ms * 0.001 * 48000.0) as usize;
    let samples_96k = (wall_time_ms * 0.001 * 96000.0) as usize;

    let mut s48 = GraphParameterSmoother::new(0.0);
    s48.set_smoothing_time_ms(time_ms, 48000.0);
    s48.set_target(1.0);
    s48.advance_by(samples_48k);

    let mut s96 = GraphParameterSmoother::new(0.0);
    s96.set_smoothing_time_ms(time_ms, 96000.0);
    s96.set_target(1.0);
    s96.advance_by(samples_96k);

    let diff = (s48.current_value - s96.current_value).abs();
    assert!(
        diff < 0.01,
        "48kHz and 96kHz smoothers should reach the same value \
             after the same wall-clock time. 48k={}, 96k={}, diff={diff}",
        s48.current_value,
        s96.current_value
    );
}

#[test]
fn test_smoother_fill_ramp_and_advance_by_recover_from_nan_and_match_iterative() {
    let mut nan_ramp = GraphParameterSmoother::new(0.25);
    nan_ramp.current_value = f32::NAN;
    nan_ramp.target_value = 0.75;
    let mut buf = [0.0_f32; 16];
    nan_ramp.get_smoothed_buffer(None, 16, &mut buf);
    assert!(
        buf.iter()
            .all(|s| s.is_finite() && (*s - 0.75).abs() < 1e-6)
    );

    let mut nan_adv = GraphParameterSmoother::new(0.0);
    nan_adv.current_value = f32::INFINITY;
    nan_adv.target_value = f32::NAN;
    nan_adv.advance_by(64);
    assert_eq!(nan_adv.current_value, 0.0);
    assert_eq!(nan_adv.target_value, 0.0);

    let mut instant = GraphParameterSmoother::with_time_ms(0.0, 0.0);
    instant.set_target(0.9);
    instant.advance_by(32);
    assert_eq!(instant.current_value, 0.9);

    let mut iterative = GraphParameterSmoother::with_time_ms(0.0, 5.0);
    iterative.set_sample_rate(48_000.0);
    iterative.set_target(1.0);
    let mut closed_form = iterative.clone();
    for _ in 0..256 {
        let _val = iterative.next_value();
    }
    closed_form.advance_by(256);
    let err = (iterative.current_value - closed_form.current_value).abs();
    assert!(
        err < 1e-3,
        "O(1) advance_by drifted from iterative stepping: iter={}, closed={}, err={err}",
        iterative.current_value,
        closed_form.current_value
    );
}

// ── ParamFlags Tests ──────────────────────────────────────────────────

#[test]
fn test_param_flags_bitwise_ops() {
    let flags = ParamFlags::STEPPED | ParamFlags::AUTOMATABLE;
    assert!(flags.contains(ParamFlags::STEPPED));
    assert!(flags.contains(ParamFlags::AUTOMATABLE));
    assert!(!flags.contains(ParamFlags::HIDDEN));
}

#[test]
fn test_param_flags_clap_alignment() {
    // Verify our bit positions match CLAP's clap_param_info_flags
    assert_eq!(ParamFlags::STEPPED.0, 1 << 0);
    assert_eq!(ParamFlags::PERIODIC.0, 1 << 1);
    assert_eq!(ParamFlags::HIDDEN.0, 1 << 2);
    assert_eq!(ParamFlags::READONLY.0, 1 << 3);
    assert_eq!(ParamFlags::BYPASS.0, 1 << 4);
    assert_eq!(ParamFlags::AUTOMATABLE.0, 1 << 5);
    assert_eq!(ParamFlags::MODULATABLE.0, 1 << 10);
    assert_eq!(ParamFlags::IS_ENUM.0, 1 << 16);
}

#[test]
fn test_param_flags_union() {
    let combined = ParamFlags::STEPPED.union(ParamFlags::IS_ENUM);
    assert!(combined.contains(ParamFlags::STEPPED));
    assert!(combined.contains(ParamFlags::IS_ENUM));
    assert_eq!(combined.0, (1 << 0) | (1 << 16));
}

#[test]
fn test_param_flags_default_is_none() {
    assert_eq!(ParamFlags::default(), ParamFlags::NONE);
    assert_eq!(ParamFlags::NONE.0, 0);
}

#[test]
fn test_param_flags_bitor_assign() {
    let mut flags = ParamFlags::AUTOMATABLE;
    flags |= ParamFlags::MODULATABLE;
    assert!(flags.contains(ParamFlags::AUTOMATABLE));
    assert!(flags.contains(ParamFlags::MODULATABLE));
}

// ── ParamFormat / value_to_text Tests ─────────────────────────────────

#[test]
fn test_format_frequency() {
    let p = ParameterDefinition::new("freq", "Frequency", 20.0, 20000.0, 440.0).with_unit("Hz");
    assert_eq!(p.value_to_text(440.0), "440 Hz");
    assert_eq!(p.value_to_text(1200.0), "1.2 kHz");
    assert_eq!(p.value_to_text(20000.0), "20 kHz");
}

#[test]
fn test_format_decibels() {
    let p = ParameterDefinition::new("gain", "Gain", -96.0, 6.0, 0.0).with_unit("dB");
    assert_eq!(p.value_to_text(0.0), "0 dB");
    assert_eq!(p.value_to_text(-3.5), "-3.5 dB");
    assert_eq!(p.value_to_text(-96.0), "-inf dB");
}

#[test]
fn test_format_percentage() {
    let p = ParameterDefinition::new("mix", "Mix", 0.0, 1.0, 0.5).with_unit("%");
    assert_eq!(p.value_to_text(0.5), "50%");
    assert_eq!(p.value_to_text(1.0), "100%");
    assert_eq!(p.value_to_text(0.0), "0%");
}

#[test]
fn test_format_time() {
    let p = ParameterDefinition::new("attack", "Attack", 0.0, 5000.0, 100.0).with_unit("ms");
    assert_eq!(p.value_to_text(100.0), "100 ms");
    assert_eq!(p.value_to_text(1500.0), "1.5 s");
}

#[test]
fn test_format_enum() {
    let p = ParameterDefinition::new_enum(
        "mode",
        "Mode",
        vec!["LPF".into(), "HPF".into(), "BPF".into()],
        0,
    );
    assert_eq!(p.value_to_text(0.0), "LPF");
    assert_eq!(p.value_to_text(1.0), "HPF");
    assert_eq!(p.value_to_text(2.0), "BPF");
}

#[test]
fn test_format_plain_with_unit() {
    let p =
        ParameterDefinition::new("ratio", "Ratio", 1.0, 20.0, 4.0).with_format(ParamFormat::Ratio);
    assert_eq!(p.value_to_text(4.0), "4:1");
}

#[test]
fn test_format_semitones() {
    let p = ParameterDefinition::new("tune", "Tune", -24.0, 24.0, 0.0).with_unit("st");
    assert_eq!(p.value_to_text(3.0), "+3 st");
    assert_eq!(p.value_to_text(-12.0), "-12 st");
    assert_eq!(p.value_to_text(0.0), "0 st");
}

// ── text_to_value Tests ───────────────────────────────────────────────

#[test]
fn test_text_to_value_frequency() {
    let p = ParameterDefinition::new("freq", "Frequency", 20.0, 20000.0, 440.0).with_unit("Hz");
    assert_eq!(p.text_to_value("440 Hz"), Some(440.0));
    assert_eq!(p.text_to_value("1.2 kHz"), Some(1200.0));
}

#[test]
fn test_text_to_value_decibels() {
    let p = ParameterDefinition::new("gain", "Gain", -96.0, 6.0, 0.0).with_unit("dB");
    assert_eq!(p.text_to_value("-3.5 dB"), Some(-3.5));
    assert_eq!(p.text_to_value("-inf dB"), Some(-96.0));
}

#[test]
fn test_text_to_value_enum() {
    let p = ParameterDefinition::new_enum(
        "mode",
        "Mode",
        vec!["LPF".into(), "HPF".into(), "BPF".into()],
        0,
    );
    assert_eq!(p.text_to_value("HPF"), Some(1.0));
    assert_eq!(p.text_to_value("lpf"), Some(0.0)); // Case insensitive
}

#[test]
fn test_text_to_value_clamps_to_range() {
    let p = ParameterDefinition::new("vol", "Volume", 0.0, 1.0, 0.5);
    assert_eq!(p.text_to_value("2.0"), Some(1.0)); // Clamped to max
    assert_eq!(p.text_to_value("-1.0"), Some(0.0)); // Clamped to min
}

#[test]
fn test_text_to_value_invalid() {
    let p = ParameterDefinition::new("vol", "Volume", 0.0, 1.0, 0.5);
    assert_eq!(p.text_to_value("abc"), None);
}

// ── ParameterDefinition Builder Tests ─────────────────────────────────

#[test]
fn test_param_def_default_flags() {
    let p = ParameterDefinition::new("test", "Test", 0.0, 1.0, 0.5);
    assert!(p.flags.contains(ParamFlags::AUTOMATABLE));
    assert!(!p.flags.contains(ParamFlags::STEPPED));
}

#[test]
fn test_param_def_int_flags() {
    let p = ParameterDefinition::new_int("steps", "Steps", 1.0, 16.0, 4.0);
    assert!(p.flags.contains(ParamFlags::STEPPED));
    assert!(p.is_integer);
}

#[test]
fn test_param_def_enum_flags() {
    let p = ParameterDefinition::new_enum("mode", "Mode", vec!["A".into(), "B".into()], 0);
    assert!(p.flags.contains(ParamFlags::STEPPED));
    assert!(p.flags.contains(ParamFlags::IS_ENUM));
    assert_eq!(p.format, ParamFormat::Enum);
}

#[test]
fn test_param_def_auto_format_from_unit() {
    let hz = ParameterDefinition::new("f", "F", 20.0, 20000.0, 440.0).with_unit("Hz");
    assert_eq!(hz.format, ParamFormat::Frequency);

    let db = ParameterDefinition::new("g", "G", -96.0, 6.0, 0.0).with_unit("dB");
    assert_eq!(db.format, ParamFormat::Decibels);

    let ms = ParameterDefinition::new("t", "T", 0.0, 5000.0, 100.0).with_unit("ms");
    assert_eq!(ms.format, ParamFormat::TimeMs);
}

#[test]
fn test_param_def_with_module() {
    let p = ParameterDefinition::new("cutoff", "Cutoff", 20.0, 20000.0, 1000.0)
        .with_module("Oscillator/Filter");
    assert_eq!(p.module, "Oscillator/Filter");
}

#[test]
fn test_param_def_with_flags() {
    let p = ParameterDefinition::new("phase", "Phase", 0.0, 1.0, 0.0)
        .with_flags(ParamFlags::AUTOMATABLE | ParamFlags::PERIODIC);
    assert!(p.flags.contains(ParamFlags::PERIODIC));
    assert!(p.flags.contains(ParamFlags::AUTOMATABLE));
}

// ── NoteExpression Tests ──────────────────────────────────────────────

#[test]
fn test_note_expression_clap_ids() {
    assert_eq!(NoteExpression::Volume(1.0).clap_id(), 0);
    assert_eq!(NoteExpression::Pan(0.5).clap_id(), 1);
    assert_eq!(NoteExpression::Tuning(0.0).clap_id(), 2);
    assert_eq!(NoteExpression::Vibrato(0.5).clap_id(), 3);
    assert_eq!(NoteExpression::Expression(0.5).clap_id(), 4);
    assert_eq!(NoteExpression::Brightness(0.5).clap_id(), 5);
    assert_eq!(NoteExpression::Pressure(0.5).clap_id(), 6);
}

#[test]
fn test_note_expression_value() {
    let expr = NoteExpression::Tuning(-12.0);
    assert_eq!(expr.value(), -12.0);
}

mod tests_param_enum {
    use audio_engine_macros::{ParamEnum, audio_node};

    use super::*;
    use crate::graph::{AudioBufferPool, GraphNode, ProcessContext};

    #[derive(Debug, Clone, Copy, PartialEq, Eq, ParamEnum)]
    #[repr(u8)]
    enum TestFmAlgo {
        #[param_enum(tag = "cascade", aliases = ["serial", "4_3_2_1"])]
        Cascade = 0,
        #[param_enum(tag = "bell", aliases = ["branched", "dual_mod"])]
        Bell = 1,
        DualPair = 2,
        StackPlusSub = 3,
    }

    #[audio_node]
    #[node(name = "TestParamEnumNode", doc = "docs/test.md")]
    #[inputs(algo(Control, enum_type = TestFmAlgo, default = 1.0, doc = "FM routing algorithm."))]
    #[outputs(out(Audio, doc = "Output audio."))]
    #[derive(Debug)]
    struct TestParamEnumNode {
        #[parameter(label = "Secondary", enum_type = TestFmAlgo, default = 2.0, doc = "Secondary.")]
        pub secondary_algo: f32,
    }

    impl TestParamEnumNode {
        fn process(
            &mut self,
            inputs: TestParamEnumNodeInputs<'_>,
            _outputs: &mut TestParamEnumNodeOutputsWriter<'_>,
            _frames: usize,
            _pool: &mut AudioBufferPool,
            _ctx: &ProcessContext<'_>,
        ) {
            self.secondary_algo = inputs.algo.base();
        }
    }

    #[test]
    fn test_derive_param_enum_metadata_and_roundtrip() {
        assert_eq!(TestFmAlgo::COUNT, 4);
        assert_eq!(
            TestFmAlgo::CANONICAL_TAGS,
            &["cascade", "bell", "dual_pair", "stack_plus_sub"]
        );
        assert_eq!(
            TestFmAlgo::ALIASES,
            &[
                ("serial", 0),
                ("4_3_2_1", 0),
                ("branched", 1),
                ("dual_mod", 1)
            ]
        );
        for idx in 0..TestFmAlgo::COUNT {
            let v = TestFmAlgo::from_index(idx).expect("valid index");
            assert_eq!(v.to_index(), idx);
            assert_eq!(TestFmAlgo::from_param(idx as f32), v);
        }
        assert_eq!(TestFmAlgo::from_index(4), None);
        assert_eq!(TestFmAlgo::from_param(-3.0), TestFmAlgo::Cascade);
        assert_eq!(TestFmAlgo::from_param(f32::NAN), TestFmAlgo::Cascade);
        assert_eq!(TestFmAlgo::from_param(1.49), TestFmAlgo::Bell);
        assert_eq!(TestFmAlgo::from_param(1.51), TestFmAlgo::DualPair);
        assert_eq!(TestFmAlgo::from_param(99.0), TestFmAlgo::StackPlusSub);
    }

    #[test]
    fn test_resolve_enum_tag_canonical_and_aliases() {
        let def = ParameterDefinition::new("algo", "Algorithm", 0.0, 3.0, 0.0)
            .with_param_enum::<TestFmAlgo>();
        assert!(
            def.is_integer
                && def
                    .flags
                    .contains(ParamFlags::STEPPED | ParamFlags::IS_ENUM)
        );
        assert_eq!(def.format, ParamFormat::Enum);
        for (tag, expected) in [
            ("cascade", Some(0.0)),
            ("#bell", Some(1.0)),
            (":BELL", Some(1.0)),
            ("dual_pair", Some(2.0)),
            ("#dual-pair", Some(2.0)),
            ("DualPair", Some(2.0)),
            ("#stack_plus_sub", Some(3.0)),
            ("serial", Some(0.0)),
            ("#4_3_2_1", Some(0.0)),
            ("#branched", Some(1.0)),
            ("dual-mod", Some(1.0)),
            ("unknown_tag", None),
            ("#", None),
        ] {
            assert_eq!(def.resolve_enum_tag(tag), expected, "tag={tag}");
        }
    }

    #[test]
    fn test_audio_node_enum_type_codegen_and_accessors() {
        let node = TestParamEnumNode {
            algo: 1.0,
            secondary_algo: 2.0,
        };
        assert_eq!(node.algo_enum(), TestFmAlgo::Bell);
        assert_eq!(node.secondary_algo_enum(), TestFmAlgo::DualPair);
        let params = node.parameters();
        assert_eq!(params.len(), 2);
        for p in &params {
            assert_eq!((p.min, p.max, p.is_integer), (0.0, 3.0, true));
            assert!(p.flags.contains(ParamFlags::IS_ENUM));
            assert_eq!(p.resolve_enum_tag("#bell"), Some(1.0));
            assert_eq!(p.resolve_enum_tag("#branched"), Some(1.0));
            assert_eq!(p.resolve_enum_tag("#stack_plus_sub"), Some(3.0));
        }
    }
}
