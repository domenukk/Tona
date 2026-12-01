use super::*;
use crate::audio::graph::{DataType, NodeId, Wire};

fn dummy_port(node_id: NodeId, pin_id: &str, is_input: bool, data_type: DataType) -> Port {
    Port {
        node_id,
        pin_id: pin_id.to_string(),
        data_type,
        is_input,
    }
}

fn test_should_show(
    port: &Port,
    is_connected: bool,
    full_port_expand: bool,
    first_signal_input_pin: Option<&str>,
    spare_output_pin: Option<&str>,
    lane_ctx: &FlexibleLaneContext,
) -> bool {
    should_show_flexible_port(
        port,
        is_connected,
        full_port_expand,
        first_signal_input_pin,
        None,
        spare_output_pin,
        lane_ctx,
    )
}

#[test]
fn test_voice_combiner_flexible_input_lanes_n_plus_one() {
    let nid = NodeId(uuid::Uuid::from_u128(10));
    let other = NodeId(uuid::Uuid::from_u128(20));
    let mut graph = AudioGraph::default();
    // Unconnected Voice Combiner -> spare lane is 0 (only in0 visible)
    let ctx_empty = build_flexible_lane_context(nid, "Voice Combiner", &graph, None, None);
    assert_eq!(ctx_empty.spare_voice_lane, Some(0));
    assert!(test_should_show(
        &dummy_port(nid, "in0", true, DataType::Audio),
        false,
        false,
        Some("in0"),
        None,
        &ctx_empty
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "in1", true, DataType::Audio),
        false,
        false,
        Some("in0"),
        None,
        &ctx_empty
    ));

    // Connect in0 -> spare lane becomes 1 (both in0 and in1 visible even when collapsed!)
    graph.wires.push(Wire {
        source_node: other,
        source_pin: "out".to_string(),
        target_node: nid,
        target_pin: "in0".to_string(),
    });
    let ctx_one = build_flexible_lane_context(nid, "Voice Combiner", &graph, None, None);
    assert_eq!(ctx_one.spare_voice_lane, Some(1));
    assert!(test_should_show(
        &dummy_port(nid, "in1", true, DataType::Audio),
        false,
        false,
        Some("in0"),
        None,
        &ctx_one
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "in2", true, DataType::Audio),
        false,
        true,
        Some("in0"),
        None,
        &ctx_one
    ));
}

#[test]
fn test_clip_launcher_flexible_output_lanes_collapsed_and_expanded() {
    let nid = NodeId(uuid::Uuid::from_u128(30));
    let other = NodeId(uuid::Uuid::from_u128(40));
    let mut graph = AudioGraph::default();
    graph.wires.push(Wire {
        source_node: nid,
        source_pin: "pattern_cv_out_0".to_string(),
        target_node: other,
        target_pin: "in".to_string(),
    });
    let ctx = build_flexible_lane_context(nid, "Clip Launcher", &graph, None, None);
    assert_eq!(ctx.spare_clip_lane, Some(1));

    // Collapsed: connected pattern_cv_out_0 and spare pattern_cv_out_1 shown; volume_cv_out_0 hidden
    assert!(test_should_show(
        &dummy_port(nid, "pattern_cv_out_1", false, DataType::Audio),
        false,
        false,
        None,
        Some("pattern_cv_out_1"),
        &ctx
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "volume_cv_out_0", false, DataType::Audio),
        false,
        false,
        None,
        Some("pattern_cv_out_1"),
        &ctx
    ));

    // Expanded: lane 0 and lane 1 CV outputs shown; lane 2+ hidden (no 48-port wall!)
    assert!(test_should_show(
        &dummy_port(nid, "volume_cv_out_0", false, DataType::Audio),
        false,
        true,
        None,
        Some("pattern_cv_out_1"),
        &ctx
    ));
    assert!(test_should_show(
        &dummy_port(nid, "length_cv_out_1", false, DataType::Audio),
        false,
        true,
        None,
        Some("pattern_cv_out_1"),
        &ctx
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "pattern_cv_out_2", false, DataType::Audio),
        false,
        true,
        None,
        Some("pattern_cv_out_1"),
        &ctx
    ));
}

#[test]
fn test_mixer_flexible_output_lanes_n_plus_one() {
    let nid = NodeId(uuid::Uuid::from_u128(50));
    let dest1 = NodeId(uuid::Uuid::from_u128(51));
    let dest2 = NodeId(uuid::Uuid::from_u128(52));
    let dest3 = NodeId(uuid::Uuid::from_u128(53));
    let mut graph = AudioGraph::default();

    // 0 cables plugged in: only primary "out" visible, spare is Some(0)
    let ctx0 = build_flexible_lane_context(nid, "Mixer", &graph, None, None);
    assert_eq!(ctx0.spare_mixer_out_lane, Some(0));
    assert!(test_should_show(
        &dummy_port(nid, "out", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx0
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "out1", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx0
    ));

    // 1 cable plugged into "out": "out" (connected) and spare "out1" visible (2 ports)
    graph.wires.push(Wire {
        source_node: nid,
        source_pin: "out".to_string(),
        target_node: dest1,
        target_pin: "in".to_string(),
    });
    let ctx1 = build_flexible_lane_context(nid, "Mixer", &graph, None, None);
    assert_eq!(ctx1.spare_mixer_out_lane, Some(1));
    assert!(test_should_show(
        &dummy_port(nid, "out", false, DataType::Audio),
        true,
        false,
        None,
        None,
        &ctx1
    ));
    assert!(test_should_show(
        &dummy_port(nid, "out1", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx1
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "out2", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx1
    ));

    // 2 cables plugged into "out" and "out1": "out", "out1", and spare "out2" visible (3 ports)
    graph.wires.push(Wire {
        source_node: nid,
        source_pin: "out1".to_string(),
        target_node: dest2,
        target_pin: "in".to_string(),
    });
    let ctx2 = build_flexible_lane_context(nid, "Mixer", &graph, None, None);
    assert_eq!(ctx2.spare_mixer_out_lane, Some(2));
    assert!(test_should_show(
        &dummy_port(nid, "out2", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx2
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "out3", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx2
    ));

    // 3 cables plugged into "out", "out1", "out2": a 4th port "out3" must spawn (4 ports)
    graph.wires.push(Wire {
        source_node: nid,
        source_pin: "out2".to_string(),
        target_node: dest3,
        target_pin: "in".to_string(),
    });
    let ctx3 = build_flexible_lane_context(nid, "Mixer", &graph, None, None);
    assert_eq!(ctx3.spare_mixer_out_lane, Some(3));
    assert!(test_should_show(
        &dummy_port(nid, "out", false, DataType::Audio),
        true,
        false,
        None,
        None,
        &ctx3
    ));
    assert!(test_should_show(
        &dummy_port(nid, "out1", false, DataType::Audio),
        true,
        false,
        None,
        None,
        &ctx3
    ));
    assert!(test_should_show(
        &dummy_port(nid, "out2", false, DataType::Audio),
        true,
        false,
        None,
        None,
        &ctx3
    ));
    assert!(test_should_show(
        &dummy_port(nid, "out3", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx3
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "out4", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx3
    ));

    // Unplugging the 3rd cable immediately collapses "out3" back down
    graph.wires.pop();
    let ctx_reverted = build_flexible_lane_context(nid, "Mixer", &graph, None, None);
    assert_eq!(ctx_reverted.spare_mixer_out_lane, Some(2));
    assert!(!test_should_show(
        &dummy_port(nid, "out3", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx_reverted
    ));

    // Connecting beyond 7 output cables (e.g. 12 cables out0..=out11) spawns out12 with no cap
    for lane in 2..=11 {
        graph.wires.push(Wire {
            source_node: nid,
            source_pin: format!("out{lane}"),
            target_node: dest3,
            target_pin: "in".to_string(),
        });
    }
    let ctx_twelve = build_flexible_lane_context(nid, "Mixer", &graph, None, None);
    assert_eq!(ctx_twelve.spare_mixer_out_lane, Some(12));
    assert!(test_should_show(
        &dummy_port(nid, "out12", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx_twelve
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "out13", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx_twelve
    ));
}

#[test]
fn test_audio_mod_matrix_flexible_inputs_and_outputs_n_plus_one() {
    let nid = NodeId(uuid::Uuid::from_u128(60));
    let other = NodeId(uuid::Uuid::from_u128(61));
    let mut graph = AudioGraph::default();

    // 0 wires: only in0 and out0 visible
    let ctx0 = build_flexible_lane_context(nid, "AudioModMatrix", &graph, None, None);
    assert_eq!(ctx0.spare_mod_matrix_in, Some(0));
    assert_eq!(ctx0.spare_mod_matrix_out, Some(0));
    assert!(test_should_show(
        &dummy_port(nid, "in0", true, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx0
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "in1", true, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx0
    ));
    assert!(test_should_show(
        &dummy_port(nid, "out0", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx0
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "out1", false, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx0
    ));

    // Wire connected to in0 -> in0 (connected) and in1 (spare) visible
    graph.wires.push(Wire {
        source_node: other,
        source_pin: "out".to_string(),
        target_node: nid,
        target_pin: "in0".to_string(),
    });
    let ctx1 = build_flexible_lane_context(nid, "AudioModMatrix", &graph, None, None);
    assert_eq!(ctx1.spare_mod_matrix_in, Some(1));
    assert!(test_should_show(
        &dummy_port(nid, "in1", true, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx1
    ));
    assert!(!test_should_show(
        &dummy_port(nid, "in2", true, DataType::Audio),
        false,
        false,
        None,
        None,
        &ctx1
    ));
}

#[test]
fn test_generic_multi_input_and_output_n_plus_one() {
    let nid = NodeId(uuid::Uuid::from_u128(99));
    let ctx = FlexibleLaneContext {
        module_name: "GenericProcessor".to_string(),
        ..Default::default()
    };

    let in0 = dummy_port(nid, "in0", true, DataType::Audio);
    let in1 = dummy_port(nid, "in1", true, DataType::Audio);
    let in2 = dummy_port(nid, "in2", true, DataType::Audio);

    // 0 inputs connected: in0 is the primary signal input and spare (visible), in1 and in2 collapsed
    assert!(should_show_flexible_port(
        &in0,
        false,
        false,
        Some("in0"),
        Some("in0"),
        None,
        &ctx
    ));
    assert!(!should_show_flexible_port(
        &in1,
        false,
        false,
        Some("in0"),
        Some("in0"),
        None,
        &ctx
    ));
    assert!(!should_show_flexible_port(
        &in2,
        false,
        false,
        Some("in0"),
        Some("in0"),
        None,
        &ctx
    ));

    // 1 input connected (in0 connected, in1 spare): in0 and in1 visible, in2 collapsed
    assert!(should_show_flexible_port(
        &in0,
        true,
        false,
        Some("in0"),
        Some("in1"),
        None,
        &ctx
    ));
    assert!(should_show_flexible_port(
        &in1,
        false,
        false,
        Some("in0"),
        Some("in1"),
        None,
        &ctx
    ));
    assert!(!should_show_flexible_port(
        &in2,
        false,
        false,
        Some("in0"),
        Some("in1"),
        None,
        &ctx
    ));

    // 2 inputs connected (in0, in1 connected, in2 spare): in0, in1, in2 visible (N+1 = 3!)
    assert!(should_show_flexible_port(
        &in0,
        true,
        false,
        Some("in0"),
        Some("in2"),
        None,
        &ctx
    ));
    assert!(should_show_flexible_port(
        &in1,
        true,
        false,
        Some("in0"),
        Some("in2"),
        None,
        &ctx
    ));
    assert!(should_show_flexible_port(
        &in2,
        false,
        false,
        Some("in0"),
        Some("in2"),
        None,
        &ctx
    ));

    // When full_port_expand is selected, all inputs are visible
    assert!(should_show_flexible_port(
        &in2,
        false,
        true,
        Some("in0"),
        None,
        None,
        &ctx
    ));
}

#[test]
fn test_generic_overview_plan_eurorack_vibes_archetypes_and_budgets() {
    use std::collections::HashSet;

    use super::overview::{
        OverviewArchetype, OverviewSurfaceTraits, compute_overview_plan,
        compute_overview_plan_from_knob_names, derive_overview_surface_traits,
    };
    use crate::core::module::TonaRackModule;

    let empty_lanes = HashSet::new();
    let default_traits = OverviewSurfaceTraits::default();

    // Rule 1: Pure Telemetry / Routing Surface -> 0 knobs
    let seq_node = crate::modules::universal_sequencer::UniversalSequencerModule.spawn_audio_node();
    let seq_def = seq_node.definition();
    let seq_traits = derive_overview_surface_traits(Some(&seq_def), &[], true, false, true);
    let seq_plan = compute_overview_plan(Some(&seq_def), &[], seq_traits, &empty_lanes);
    assert_eq!(
        seq_plan.archetype,
        OverviewArchetype::PureTelemetryOrRouting
    );
    assert_eq!(seq_plan.budget, 0);

    let vis_plan = compute_overview_plan_from_knob_names(
        &["smoothing", "zoom"],
        OverviewSurfaceTraits {
            has_dedicated_visual_overview: true,
            has_xy_morph_pad: false,
        },
        &empty_lanes,
    );
    assert_eq!(vis_plan.budget, 0);

    // Rule 2: Dynamic Indexed-Lane Modules (Mixer) -> 4 when unconnected or 0..=2 connected, growing up to 8!
    let mixer_knobs = [
        "gain0",
        "pan0",
        "gain1",
        "pan1",
        "gain2",
        "pan2",
        "gain3",
        "pan3",
        "gain4",
        "pan4",
        "gain5",
        "pan5",
        "gain6",
        "pan6",
        "gain7",
        "pan7",
        "master_gain",
    ];
    let mixer_unconnected =
        compute_overview_plan_from_knob_names(&mixer_knobs, default_traits, &empty_lanes);
    assert_eq!(
        mixer_unconnected.archetype,
        OverviewArchetype::DynamicIndexedLanes
    );
    assert_eq!(mixer_unconnected.budget, 4);
    assert_eq!(
        mixer_unconnected.preferred_slice(),
        &["gain0", "gain1", "gain2", "master_gain"]
    );

    let three_lanes: HashSet<usize> = [0, 1, 2].into_iter().collect();
    let mixer_eurorack =
        compute_overview_plan_from_knob_names(&mixer_knobs, default_traits, &three_lanes);
    assert_eq!(mixer_eurorack.budget, 4);

    let five_lanes: HashSet<usize> = [0, 1, 2, 4].into_iter().collect();
    let mixer_five =
        compute_overview_plan_from_knob_names(&mixer_knobs, default_traits, &five_lanes);
    assert_eq!(mixer_five.budget, 6);
    assert_eq!(
        mixer_five.preferred_slice(),
        &["gain0", "gain1", "gain2", "gain3", "gain4", "master_gain"]
    );

    let eight_lanes: HashSet<usize> = (0..8).collect();
    let mixer_capped =
        compute_overview_plan_from_knob_names(&mixer_knobs, default_traits, &eight_lanes);
    assert_eq!(mixer_capped.budget, 8);
    assert_eq!(
        mixer_capped.preferred_slice(),
        &[
            "gain0",
            "gain1",
            "gain2",
            "gain3",
            "gain4",
            "gain5",
            "gain6",
            "master_gain"
        ]
    );

    // Rule 3: 4-Stage Envelope Contour -> 4 knobs
    let env_plan = compute_overview_plan_from_knob_names(
        &["attack", "decay", "sustain", "release"],
        default_traits,
        &empty_lanes,
    );
    assert_eq!(env_plan.archetype, OverviewArchetype::EnvelopeContour);
    assert_eq!(env_plan.budget, 4);

    // Rule 4: 2D XY Morph-Pad Synth -> 4 complementary knobs (deduplicating cutoff/resonance)
    let synth_plan = compute_overview_plan_from_knob_names(
        &[
            "cutoff",
            "resonance",
            "gain",
            "unison",
            "detune",
            "attack",
            "decay",
            "sustain",
            "release",
        ],
        OverviewSurfaceTraits {
            has_dedicated_visual_overview: false,
            has_xy_morph_pad: true,
        },
        &empty_lanes,
    );
    assert_eq!(synth_plan.archetype, OverviewArchetype::XyMorphPadSynth);
    assert_eq!(synth_plan.budget, 4);
    assert_eq!(
        synth_plan.preferred_slice(),
        &["gain", "attack", "decay", "release"]
    );

    // Rule 5: Multi-Band Tone / EQ -> 4 band controls
    let eq_plan = compute_overview_plan_from_knob_names(
        &["low_gain", "mid_gain", "high_gain", "mid_freq", "gain"],
        default_traits,
        &empty_lanes,
    );
    assert_eq!(eq_plan.archetype, OverviewArchetype::MultiBandTone);
    assert_eq!(eq_plan.budget, 4);

    // Rule 6: 2-knob archetypes (Output, Amplifier, Limiter, LFO, Tona)
    for two_knob_params in [
        &["gain", "pan"][..],
        &["gain", "pan", "bias"][..],
        &["ceiling", "release", "lookahead"][..],
        &["rate", "depth", "phase"][..],
        &["program", "recursion", "seed"][..],
    ] {
        let plan =
            compute_overview_plan_from_knob_names(two_knob_params, default_traits, &empty_lanes);
        assert_eq!(
            plan.budget, 2,
            "Expected 2 knobs for {two_knob_params:?}, got {}",
            plan.budget
        );
    }

    // Rule 6: 3-knob DSP generators & processors (Wavetable, Ladder Filter, Compressor, Drum Machine, Effects Processor, Mod Effect)
    for three_knob_params in [
        &["freq", "morph", "unison", "detune", "gain"][..],
        &["cutoff", "resonance", "drive", "mix"][..],
        &["threshold", "ratio", "attack", "release", "makeup"][..],
        &[
            "gain",
            "pan",
            "swing",
            "pad0_pitch",
            "pad0_decay",
            "pad1_pitch",
        ][..],
        &["drive", "crush", "bit_depth", "mix"][..],
        &["rate", "depth", "feedback", "mix"][..],
    ] {
        let plan =
            compute_overview_plan_from_knob_names(three_knob_params, default_traits, &empty_lanes);
        assert_eq!(
            plan.budget, 3,
            "Expected 3 knobs for {three_knob_params:?}, got {}",
            plan.budget
        );
    }
}
