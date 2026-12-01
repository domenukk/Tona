extern crate alloc;

use alloc::string::String;

#[cfg(feature = "tonalang")]
use tona_studio_core::reduce_intent;
use tona_studio_core::{
    intents::automation::{AutomationCurveType, AutomationLaneParameter, handle_automation_intent},
    state::{StudioState, TrackState},
};
use tona_studio_protocol::{
    ids::{Beat, TrackId},
    intent::StudioIntent,
};

const EXPECTED_ZERO_BASED_LANES: [(u32, AutomationLaneParameter, &str, Option<&str>); 7] = [
    (0, AutomationLaneParameter::Cutoff, "cutoff", Some("hz")),
    (1, AutomationLaneParameter::Resonance, "res", None),
    (2, AutomationLaneParameter::Gain, "gain", None),
    (3, AutomationLaneParameter::Pan, "pan", None),
    (4, AutomationLaneParameter::Drive, "drive", None),
    (5, AutomationLaneParameter::Mix, "mix", None),
    (6, AutomationLaneParameter::Bpm, "bpm", None),
];

#[test]
fn m41_8a_lane_id_mapping_aligns_zero_based_with_dart_and_wasm_defaults() {
    for (lane_id, expected_param, expected_ident, expected_unit) in EXPECTED_ZERO_BASED_LANES {
        let resolved = AutomationLaneParameter::from_lane_id(lane_id);
        assert_eq!(
            resolved, expected_param,
            "lane_id {lane_id} must map to {expected_param:?}, got {resolved:?}"
        );
        assert_eq!(resolved.lane_id(), lane_id);
        assert_eq!(resolved.as_param_str(), expected_ident);
        assert_eq!(resolved.unit_suffix(), expected_unit);
    }

    for out_of_range_id in [7_u32, 8_u32, 99_u32] {
        assert_eq!(
            AutomationLaneParameter::from_lane_id(out_of_range_id),
            AutomationLaneParameter::Gain,
            "out-of-range lane_id {out_of_range_id} must fall back to Gain"
        );
    }

    let cutoff_mid = AutomationLaneParameter::from_lane_id(0).resolve_domain_value(0.5);
    assert!(
        (cutoff_mid - 632.455_532).abs() < 0.05,
        "lane_id 0 (Cutoff) normalized 0.5 must scale logarithmically to ~632.46 Hz, got {cutoff_mid}"
    );
    let gain_mid = AutomationLaneParameter::from_lane_id(2).resolve_domain_value(0.5);
    assert!(
        (gain_mid - 0.5).abs() < 1e-6,
        "lane_id 2 (Gain) 0.5 must stay linear 0.5, got {gain_mid}"
    );
}

#[test]
fn m41_8a_spec_curve_tags_accept_four_canonical_curves_and_reject_log() {
    for (tag, expected) in [
        ("#smooth", AutomationCurveType::Smooth),
        ("#lin", AutomationCurveType::Lin),
        ("#exp", AutomationCurveType::Exp),
        ("#step", AutomationCurveType::Step),
    ] {
        let parsed = AutomationCurveType::parse(tag).expect("valid SPEC curve tag must parse");
        assert_eq!(parsed, expected);
        assert_eq!(parsed.tag_str(), tag);
    }

    let invalid_log = AutomationCurveType::parse("#log");
    assert!(
        invalid_log.is_err(),
        "Non-SPEC '#log' automation curve tag must be rejected"
    );

    let mut state = StudioState::new();
    let track_id = TrackId(1);
    state
        .tracks
        .push(TrackState::new(track_id, "lead", "synth"));
    let upsert_res = handle_automation_intent(
        &mut state,
        StudioIntent::UpsertAutomationPoint {
            track_id,
            lane_id: 0,
            position: Beat(0.0),
            value: 0.5,
        },
    );
    assert!(
        upsert_res.is_ok(),
        "upsert on lane 0 failed: {upsert_res:?}"
    );

    let reject_log = handle_automation_intent(
        &mut state,
        StudioIntent::SetAutomationCurve {
            track_id,
            lane_id: 0,
            segment_index: 0,
            curve_type: String::from("#log"),
            tension: 0.0,
        },
    );
    assert!(
        reject_log.is_err(),
        "SetAutomationCurve('#log') must return 400 bad_request"
    );
}

#[cfg(feature = "tonalang")]
#[test]
fn m41_8a_all_seven_lane_ids_sync_exact_tonalang_targets_and_units() {
    let mut state = StudioState::new();
    let initial_vs = "\
bpm: 124
lead = PolySynth(waveform: #saw, cutoff: 1200hz, res: 0.25, drive: 0.1)

#intro 4bars {
    lead [C4 E4 G4 B4]
}

song {
    1 #intro
}
";
    let init_res = reduce_intent(
        &mut state,
        StudioIntent::EditCodeText {
            new_text: String::from(initial_vs),
        },
    );
    assert!(init_res.is_ok(), "EditCodeText failed: {init_res:?}");

    let lead_id = state
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead track must exist")
        .id;

    for (lane_id, beat, raw_val, expected_target, expected_val_substr) in [
        (0_u32, 0.0, 0.5_f32, "lead.cutoff", "632.46hz"),
        (1_u32, 4.0, 0.42_f32, "lead.res", "0.42"),
        (2_u32, 4.0, 0.75_f32, "lead.gain", "0.75"),
        (3_u32, 4.0, -0.35_f32, "lead.pan", "-0.35"),
        (4_u32, 4.0, 0.55_f32, "lead.drive", "0.55"),
        (5_u32, 4.0, 0.30_f32, "lead.mix", "0.3"),
        (6_u32, 8.0, 136.0_f32, "bpm", "136"),
    ] {
        let res = reduce_intent(
            &mut state,
            StudioIntent::UpsertAutomationPoint {
                track_id: lead_id,
                lane_id,
                position: Beat(beat),
                value: raw_val,
            },
        );
        assert!(
            res.is_ok(),
            "UpsertAutomationPoint(lane_id={lane_id}) failed: {res:?}"
        );
        assert!(
            state.code_text.contains(expected_target),
            "lane_id {lane_id} must write '{expected_target}' in code_text, got:\n{}",
            state.code_text
        );
        assert!(
            state.code_text.contains(expected_val_substr),
            "lane_id {lane_id} must write '{expected_val_substr}' in code_text, got:\n{}",
            state.code_text
        );
    }

    let add_second_cutoff = reduce_intent(
        &mut state,
        StudioIntent::UpsertAutomationPoint {
            track_id: lead_id,
            lane_id: 0,
            position: Beat(8.0),
            value: 2400.0,
        },
    );
    assert!(add_second_cutoff.is_ok());

    let set_exp_curve = reduce_intent(
        &mut state,
        StudioIntent::SetAutomationCurve {
            track_id: lead_id,
            lane_id: 0,
            segment_index: 0,
            curve_type: String::from("#exp"),
            tension: 0.45,
        },
    );
    assert!(set_exp_curve.is_ok());
    assert!(
        state.code_text.contains("#exp"),
        "SetAutomationCurve(lane_id=0, '#exp') must update lead.cutoff curve in code_text:\n{}",
        state.code_text
    );
}
