//! `ML.74-F3` Defect 2 (Gate R): performance velocity/dynamics methods (`.vel`, `.accent`,
//! `.dynamics`) must resolve through `routing_graph::find_root_generator` so tracks whose binding
//! points to a post-generator stage — notably `Voice(..., gain: 2)` — update scheduled note events
//! just like plain synths.

use tonalang::{
    compile,
    types::{CompiledGraph, ScheduledEvent},
};

const VEL_TOLERANCE: f64 = 1e-4;
const RAMP_START_VEL: f64 = 0.30;
const RAMP_END_VEL: f64 = 1.00;
const DYN_MIN_VEL: f64 = 0.45;
const DYN_MAX_VEL: f64 = 0.85;

fn compile_clean(script: &str) -> CompiledGraph {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Expected zero diagnostics, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
    res.graph
        .expect("Clean compilation must yield a CompiledGraph")
}

fn note_velocities(graph: &CompiledGraph, root_target_id: &str) -> Vec<f64> {
    let mut evs: Vec<&ScheduledEvent> = graph
        .events
        .iter()
        .filter(|e| e.target_id == root_target_id && e.event_type == "note_on")
        .collect();
    evs.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
    evs.into_iter()
        .map(|e| {
            e.params["velocity"]
                .as_f64()
                .expect("note_on event must carry numeric velocity")
        })
        .collect()
}

#[test]
fn voice_with_gain_and_lyric_pattern_applies_vel_ramp_and_matches_plain_synth() {
    let script = r#"
bpm: 120
mastering: #raw
automix: false

lead  = Voice(model: #formant, gain: 2)
synth = Saw()

#verse 1bar {
    lead [C4:4 E4:4 G4:4 C5:4]
        "la la la la"
    lead.vel(0.3 -> 1)

    synth [C4:4 E4:4 G4:4 C5:4]
    synth.vel(0.3 -> 1)
}
"#;
    let graph = compile_clean(script);
    let lead_vels = note_velocities(&graph, "lead");
    let synth_vels = note_velocities(&graph, "synth");

    assert_eq!(lead_vels.len(), 4, "Expected 4 lyric note_on events");
    assert_eq!(synth_vels.len(), 4, "Expected 4 synth note_on events");

    assert!(
        (lead_vels[0] - RAMP_START_VEL).abs() < VEL_TOLERANCE,
        "Expected first Voice(gain: 2) lyric note velocity ~ {RAMP_START_VEL}, got {}",
        lead_vels[0]
    );
    assert!(
        (lead_vels[3] - RAMP_END_VEL).abs() < VEL_TOLERANCE,
        "Expected last Voice(gain: 2) lyric note velocity ~ {RAMP_END_VEL}, got {}",
        lead_vels[3]
    );
    for (idx, (&lv, &sv)) in lead_vels.iter().zip(synth_vels.iter()).enumerate() {
        assert!(
            (lv - sv).abs() < VEL_TOLERANCE,
            "Note {idx}: Voice(gain: 2) velocity ({lv:.4}) must match plain Saw() ({sv:.4})"
        );
    }
}

#[test]
fn voice_with_gain_supports_accent_and_dynamics_methods() {
    let accent_script = r#"
bpm: 120
mastering: #raw
automix: false

lead = Voice(model: #formant, gain: 2)

#verse 1bar {
    lead [C4@0.6:4 E4@0.6:4 G4@0.6:4 C5@0.6:4]
        "la la la la"
    lead.accent(every: 2, boost: 1.5)
}
"#;
    let accent_graph = compile_clean(accent_script);
    let accent_vels = note_velocities(&accent_graph, "lead");
    assert_eq!(accent_vels.len(), 4);
    let unaccented = accent_vels[1];
    let expected_accented = unaccented * 1.5;
    assert!(
        (accent_vels[0] - expected_accented).abs() < VEL_TOLERANCE
            && (accent_vels[2] - expected_accented).abs() < VEL_TOLERANCE
            && (accent_vels[3] - unaccented).abs() < VEL_TOLERANCE,
        "Expected periodic .accent(every: 2, boost: 1.5) to boost steps 0 and 2 by 1.5x (base={unaccented:.4}, want={expected_accented:.4}), got {accent_vels:?}"
    );

    let dynamics_script = r#"
bpm: 120
mastering: #raw
automix: false

lead = Voice(model: #formant, gain: 2)

#verse 1bar {
    lead [C4@0.0:4 E4@0.5:4 G4@1.0:4 C5@0.25:4]
        "la la la la"
    lead.dynamics(0.45, 0.85)
}
"#;
    let dyn_graph = compile_clean(dynamics_script);
    let dyn_vels = note_velocities(&dyn_graph, "lead");
    assert_eq!(dyn_vels.len(), 4);
    // Nominal lyric velocities are `step_vel * DEFAULT_VELOCITY (0.85)`: `[0.0, 0.425, 0.85, 0.2125]`.
    let expected_high = DYN_MIN_VEL + 0.85 * (DYN_MAX_VEL - DYN_MIN_VEL);
    assert!(
        (dyn_vels[0] - DYN_MIN_VEL).abs() < VEL_TOLERANCE
            && (dyn_vels[2] - expected_high).abs() < VEL_TOLERANCE,
        "Expected .dynamics(0.45, 0.85) to compress nominal [0.0, 0.85] into [{DYN_MIN_VEL}, {expected_high}], got {dyn_vels:?}"
    );
}
