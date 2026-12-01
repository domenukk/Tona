use super::*;
use crate::{
    buffer_pool::AudioBufferPool,
    graph::{GraphNode, ProcessContext},
};

#[cfg(feature = "all_modules")]
#[test]
fn test_ml61_migrated_param_enums_roundtrip_and_resolve_tags() {
    use crate::{
        graph::ParamEnum,
        modules::{
            chordifier::{ChordType, ChordifierNode},
            cv_out::{ControlVoltageOutNode, CvOutMode},
            delay::{DelayMode, DelayNode},
            dj_mixer::{CrossfaderCurve, DjMixerNode},
            envelope::{EnvelopeLoopMode, EnvelopeNode},
            fm::{FmAlgorithm, FmLfoDest, FmLfoShape, FmSynthNode},
            modal_synth::{Material, ModalSynthNode},
            oversample::{OversampleFactor, OversampleMode},
            reverb::{ReverbMode, ReverbNode},
            saturation::{SaturationMode, SaturationNode},
            wavetable::{WavetableNode, WindowFunction},
        },
    };

    assert_eq!(
        FmAlgorithm::CANONICAL_TAGS,
        &[
            "cascade",
            "bell",
            "split",
            "dual_pair",
            "stack_plus_sub",
            "pair_plus_two",
            "additive",
            "fanout"
        ]
    );
    assert_eq!(FmLfoDest::CANONICAL_TAGS, &["pitch", "amp", "filter"]);
    assert_eq!(
        FmLfoShape::CANONICAL_TAGS,
        &["saw", "square", "triangle", "sine"]
    );
    assert_eq!(
        Material::CANONICAL_TAGS,
        &[
            "metal",
            "wood",
            "glass",
            "membrane",
            "marimba_bar",
            "tona_bar",
            "bronze",
            "timpani"
        ]
    );
    assert_eq!(
        DelayMode::CANONICAL_TAGS,
        &["normal", "ping_pong", "granular", "spring"]
    );
    assert_eq!(
        ReverbMode::CANONICAL_TAGS,
        &["hall", "spring", "shimmer", "plate", "gated"]
    );
    assert_eq!(
        crate::modules::chorus::ChorusMode::CANONICAL_TAGS,
        &["classic", "ensemble", "dimension"]
    );
    assert_eq!(
        CrossfaderCurve::CANONICAL_TAGS,
        &["linear", "constant_power", "cut"]
    );
    assert_eq!(DynamicsMode::COUNT, 6);
    assert_eq!(ChordType::COUNT, 9);
    assert_eq!(CvOutMode::CANONICAL_TAGS, &["linear", "hz_volt", "v_oct"]);
    assert_eq!(
        WindowFunction::CANONICAL_TAGS,
        &["rect", "hann", "blackman", "hamming"]
    );
    assert_eq!(SaturationMode::CANONICAL_TAGS, &["tape", "tube"]);
    assert_eq!(OversampleMode::CANONICAL_TAGS, &["iir", "fir"]);
    assert_eq!(OversampleFactor::CANONICAL_TAGS, &["2x", "4x", "8x"]);
    assert_eq!(EnvelopeLoopMode::CANONICAL_TAGS, &["oneshot", "ad", "ahd"]);

    let check_param =
        |params: &[crate::graph::ParameterDefinition], name: &str, tag: &str, expected_idx: f32| {
            let def = params
                .iter()
                .find(|p| p.name == name)
                .unwrap_or_else(|| panic!("missing parameter `{name}`"));
            assert!(
                def.flags.contains(crate::graph::ParamFlags::IS_ENUM),
                "`{name}` must carry IS_ENUM flag"
            );
            assert_eq!(
                def.resolve_enum_tag(tag),
                Some(expected_idx),
                "`{name}` failed to resolve `{tag}`"
            );
        };

    let fm_params = FmSynthNode::new(4).parameters();
    check_param(&fm_params, "algo", "#bell", 1.0);
    check_param(&fm_params, "algo", "#additive", 6.0);
    check_param(&fm_params, "lfo_dest", "#filter", 2.0);
    check_param(&fm_params, "lfo_shape", "#sq", 1.0);

    let modal_p = ModalSynthNode::default().parameters();
    let delay_p = DelayNode::default().parameters();
    let rev_p = ReverbNode::default().parameters();
    let djm_p = DjMixerNode::default().parameters();
    let mbc_p = MultibandCompNode::default().parameters();
    let chd_p = ChordifierNode::default().parameters();
    let cvo_p = ControlVoltageOutNode::default().parameters();
    let wt_p = WavetableNode::default().parameters();
    let sat_p = SaturationNode::default().parameters();
    let env_p = EnvelopeNode::default().parameters();

    check_param(&modal_p, "material", "#marimba", 1.0);
    check_param(&delay_p, "mode", "#pingpong", 1.0);
    check_param(&delay_p, "mode", "#spring", 3.0);
    check_param(&rev_p, "mode", "#hall", 0.0);
    check_param(&rev_p, "mode", "#fdn", 0.0);
    check_param(&rev_p, "mode", "#shimmer", 2.0);
    check_param(&djm_p, "curve", "#constant_power", 1.0);
    check_param(&mbc_p, "mode", "#ott", 5.0);
    check_param(&chd_p, "scheme", "#min7", 3.0);
    check_param(&cvo_p, "mode", "#1v_oct", 2.0);
    check_param(&wt_p, "window", "#blackman", 2.0);
    check_param(&sat_p, "model", "#triode", 1.0);
    check_param(&env_p, "loop_mode", "#ahd", 2.0);
}

#[test]
fn test_dynamics_transfer_curve_evaluation() {
    let comp = DynamicsTransferCurve::new(-20.0, 4.0, 0.0, DynamicsMode::Compressor);
    assert_eq!(comp.evaluate_curve_db(-30.0), -30.0);
    assert_eq!(comp.evaluate_curve_db(-8.0), -17.0);

    let exp = DynamicsTransferCurve::new(-20.0, 2.0, 0.0, DynamicsMode::UpwardExpander);
    assert_eq!(exp.evaluate_curve_db(-10.0), 0.0);

    let up_comp = DynamicsTransferCurve::new(-20.0, 2.0, 0.0, DynamicsMode::UpwardCompressor);
    assert_eq!(up_comp.evaluate_curve_db(-30.0), -25.0);
    assert_eq!(up_comp.evaluate_curve_db(-20.0), -20.0);
    assert_eq!(up_comp.evaluate_curve_db(-10.0), -10.0);
}

#[test]
fn test_lr4_four_way_crossover_reconstruction() {
    let mut xover = Lr4FourWayCrossover::default();
    let sample_rate = 44100.0;
    xover.set_freqs(120.0, 1200.0, 6000.0, sample_rate);

    // Sweep frequencies across all 4 bands: 50Hz (low), 500Hz (low-mid), 3000Hz (high-mid), 10000Hz (high)
    for freq in [50.0, 120.0, 500.0, 1200.0, 3000.0, 6000.0, 12000.0] {
        xover.reset();
        let mut in_energy = 0.0f32;
        let mut sum_energy = 0.0f32;
        for i in 0..4096 {
            let t = i as f32 / sample_rate;
            let input = (t * freq * core::f32::consts::TAU).sin();
            let (b0, b1, b2, b3) = xover.process(input);
            let sum = b0 + b1 + b2 + b3;
            if i >= 1024 {
                in_energy += input * input;
                sum_energy += sum * sum;
            }
        }
        let diff = (sum_energy - in_energy).abs() / in_energy;
        assert!(
            diff < 0.01,
            "4-Way sum at {freq} Hz should match input power within 1%: in={in_energy}, sum={sum_energy}, diff={diff}"
        );
    }
}

#[test]
fn test_multiband_comp_process_buffer() {
    let mut pool = AudioBufferPool::new();
    let mut comp = MultibandCompNode::new();

    let mut in_audio = pool.get_audio_buffer(128, 2);
    in_audio.as_raw_mut().fill(0.8);

    let mut batch = pool.get_data_batch(1);
    batch.truncate(0);
    batch.push(DataValue::Audio(in_audio));

    let ctx = ProcessContext::new(44100.0, 0, 0);
    let out_batch = comp.process_buffer(batch, 128, &mut pool, &ctx);

    let out_audio = out_batch.get(0).unwrap().as_audio().unwrap();
    assert!(out_audio.get(0, 0).unwrap().is_finite());
}
