//! Gate R integration tests for `DrumMachine` `Tona` bridge parameter translation:
//! 1. Canonical `brightness:` vs `pitch:` split when both are given (`brightness` -> metallic/idiophone
//!    voices, `pitch` -> membrane voices) so `pitch: 0.56` never overwrites `brightness: 11.8khz`.
//! 2. `#rim` / `#rimshot` / `#woodblock` `2.4 kHz` default click pitch preserved regardless of `tone:`.
//! 3. Top-level `seed:` forwarded into every `DrumMachineNode` `"seed"` parameter unless overridden
//!    per `Drum(..., seed: ...)`.

use audio_engine::modules::drum_machine::{
    PAD_IDX_CLOSED_HAT, PAD_IDX_COWBELL, PAD_IDX_CRASH, PAD_IDX_KICK, PAD_IDX_OPEN_HAT,
    PAD_IDX_RIDE, PAD_IDX_SNARE,
};
use tonalang::{compile, compile_to_serialized_graph, runtime::AudioRuntime};

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const SEED_RENDER_DURATION_SECS: f32 = 0.75;
const EXPECTED_HAT_11K8_PITCH: f32 = 0.5 + (11_800.0 - 6_400.0) / 13_600.0;
const EXPECTED_OPEN_HAT_12K6_PITCH: f32 = 0.5 + (12_600.0 - 6_400.0) / 13_600.0;
const EXPECTED_RIM_DEFAULT_PITCH: f32 = 2_400.0 / 1_600.0;
const PARAM_TOLERANCE: f32 = 1.0e-4;

fn compile_drum_node_params(script: &str, node_name: &str) -> hashbrown::HashMap<String, f32> {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Unexpected compile errors: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let (serialized, name_to_id) = compile_to_serialized_graph(&graph);
    let node_id = name_to_id
        .get(node_name)
        .copied()
        .unwrap_or_else(|| panic!("Missing node '{node_name}' in {name_to_id:?}"));
    serialized
        .nodes
        .get(&node_id)
        .unwrap_or_else(|| panic!("Missing serialized node {node_id:?}"))
        .parameters
        .clone()
}

#[test]
fn brightness_controls_metallic_voices_and_pitch_controls_membrane_voices_when_both_given() {
    let script = r#"
bpm: 150
mastering: #raw

hat_c = Drum(#hat_closed, pitch: 0.56, decay: 40ms, brightness: 11.8khz, tone: 0.68)
hat_o = Drum(#hat_open, brightness: 12.6khz, pitch: 0.48, decay: 175ms, tone: 0.62)
ride_v = Drum(#ride, pitch: 0.54, decay: 620ms, brightness: 8.2khz, tone: 0.56)
crash_v = Drum(#crash, pitch: 0.48, decay: 1550ms, brightness: 9.5khz, tone: 0.64)
kick_v = Drum(#kick, pitch: 0.22, decay: 280ms, brightness: 0.76)
snare_v = Drum(#snare, pitch: 0.52, decay: 255ms, brightness: 4.8khz)
kit_v = Drum(pitch: 0.34, brightness: 11.8khz)

#main 1bars {
    hat_c [x _ _ _]
    hat_o [_ x _ _]
    ride_v [_ _ x _]
    crash_v [_ _ _ x]
    kick_v [x _ _ _]
    snare_v [_ x _ _]
    kit_v [x _ _ _]
}
"#;

    let hat_c = compile_drum_node_params(script, "hat_c");
    let hat_c_pitch = hat_c[&format!("pad{PAD_IDX_CLOSED_HAT}_pitch")];
    assert!(
        (hat_c_pitch - EXPECTED_HAT_11K8_PITCH).abs() < PARAM_TOLERANCE,
        "hat_c brightness: 11.8khz must map to {EXPECTED_HAT_11K8_PITCH:.4} without pitch: 0.56 overwrite, got {hat_c_pitch:.4}"
    );
    assert!(
        (hat_c[&format!("pad{PAD_IDX_CLOSED_HAT}_tone")] - 0.68).abs() < PARAM_TOLERANCE,
        "hat_c explicit tone: 0.68 must remain intact"
    );

    let hat_o = compile_drum_node_params(script, "hat_o");
    let hat_o_pitch = hat_o[&format!("pad{PAD_IDX_OPEN_HAT}_pitch")];
    assert!(
        (hat_o_pitch - EXPECTED_OPEN_HAT_12K6_PITCH).abs() < PARAM_TOLERANCE,
        "hat_o brightness: 12.6khz must map to {EXPECTED_OPEN_HAT_12K6_PITCH:.4} without pitch: 0.48 overwrite, got {hat_o_pitch:.4}"
    );

    let ride_v = compile_drum_node_params(script, "ride_v");
    assert!(
        ride_v[&format!("pad{PAD_IDX_RIDE}_pitch")] > 1.5,
        "ride brightness: 8.2khz must remain bright (> 1.5 before engine clamp), got {}",
        ride_v[&format!("pad{PAD_IDX_RIDE}_pitch")]
    );

    let crash_v = compile_drum_node_params(script, "crash_v");
    assert!(
        crash_v[&format!("pad{PAD_IDX_CRASH}_pitch")] > 2.0,
        "crash brightness: 9.5khz must remain bright (> 2.0 before engine clamp), got {}",
        crash_v[&format!("pad{PAD_IDX_CRASH}_pitch")]
    );

    let kick_v = compile_drum_node_params(script, "kick_v");
    assert!(
        (kick_v[&format!("pad{PAD_IDX_KICK}_pitch")] - 0.22).abs() < PARAM_TOLERANCE,
        "membrane kick pitch: 0.22 must own pad0_pitch when brightness is also given, got {}",
        kick_v[&format!("pad{PAD_IDX_KICK}_pitch")]
    );
    assert!(
        (kick_v[&format!("pad{PAD_IDX_KICK}_tone")] - 0.76).abs() < PARAM_TOLERANCE,
        "membrane kick brightness: 0.76 should still shape pad0_tone when tone: is omitted"
    );

    let snare_v = compile_drum_node_params(script, "snare_v");
    assert!(
        (snare_v[&format!("pad{PAD_IDX_SNARE}_pitch")] - 0.52).abs() < PARAM_TOLERANCE,
        "membrane snare pitch: 0.52 must NOT be overwritten by Hz brightness: 4.8khz, got {}",
        snare_v[&format!("pad{PAD_IDX_SNARE}_pitch")]
    );

    let kit_v = compile_drum_node_params(script, "kit_v");
    assert!(
        (kit_v[&format!("pad{PAD_IDX_KICK}_pitch")] - 0.34).abs() < PARAM_TOLERANCE,
        "kit-wide pitch: 0.34 must apply to membrane pad 0, got {}",
        kit_v[&format!("pad{PAD_IDX_KICK}_pitch")]
    );
    assert!(
        (kit_v[&format!("pad{PAD_IDX_CLOSED_HAT}_pitch")] - EXPECTED_HAT_11K8_PITCH).abs()
            < PARAM_TOLERANCE,
        "kit-wide brightness: 11.8khz must apply to metallic closed-hat pad 2, got {}",
        kit_v[&format!("pad{PAD_IDX_CLOSED_HAT}_pitch")]
    );
}

#[test]
fn rim_2400hz_default_pitch_applies_regardless_of_tone() {
    let script = r#"
bpm: 150
mastering: #raw

rim_toned = Drum(#rim, decay: 72ms, tone: 0.7)
rimshot_toned = Drum(#rimshot, decay: 65ms, tone: 0.62)
woodblock_toned = Drum(#woodblock, decay: 55ms, tone: 0.58)
rim_pitched = Drum(#rim, pitch: 0.64, decay: 72ms, tone: 0.7)

#main 1bars {
    rim_toned [x _ _ _]
    rimshot_toned [_ x _ _]
    woodblock_toned [_ _ x _]
    rim_pitched [_ _ _ x]
}
"#;

    for name in ["rim_toned", "rimshot_toned", "woodblock_toned"] {
        let params = compile_drum_node_params(script, name);
        let pitch = params
            .get(&format!("pad{PAD_IDX_COWBELL}_pitch"))
            .copied()
            .expect("rim default pitch parameter must be emitted");
        assert!(
            (pitch - EXPECTED_RIM_DEFAULT_PITCH).abs() < PARAM_TOLERANCE,
            "{name} must keep 2.4 kHz default pitch ({EXPECTED_RIM_DEFAULT_PITCH}) even when tone: is set, got {pitch}"
        );
    }

    let rim_pitched = compile_drum_node_params(script, "rim_pitched");
    assert!(
        (rim_pitched[&format!("pad{PAD_IDX_COWBELL}_pitch")] - 0.64).abs() < PARAM_TOLERANCE,
        "explicit pitch: 0.64 on #rim must override the 2.4 kHz default"
    );
}

#[test]
fn top_level_seed_forwards_to_drum_machine_unless_overridden_per_drum() {
    let script_a = r#"
bpm: 150
seed: 150
mastering: #raw

hat_shared = Drum(#hat_closed, analog_drift: 0.45, decay: 45ms, brightness: 11.8khz)
hat_custom = Drum(#hat_closed, analog_drift: 0.45, decay: 45ms, brightness: 11.8khz, seed: 999)

#main 1bars {
    hat_shared [x x x x]
    hat_custom [_ _ _ _]
}
"#;

    let shared_params = compile_drum_node_params(script_a, "hat_shared");
    assert_eq!(
        shared_params.get("seed").copied(),
        Some(150.0),
        "top-level seed: 150 must forward to DrumMachineNode 'seed' when Drum(...) omits seed:"
    );

    let custom_params = compile_drum_node_params(script_a, "hat_custom");
    assert_eq!(
        custom_params.get("seed").copied(),
        Some(999.0),
        "per-Drum seed: 999 must take precedence over top-level seed: 150"
    );

    let script_b = script_a.replace("seed: 150", "seed: 4242");
    let render_mono = |src: &str| -> Vec<f32> {
        let graph = compile(src).graph.expect("compiled graph");
        let mut rt = AudioRuntime::new(SAMPLE_RATE_HZ);
        rt.load_graph(graph, false);
        let (left, right) = rt.render_offline(SEED_RENDER_DURATION_SECS);
        left.into_iter()
            .zip(right)
            .map(|(l, r)| f32::midpoint(l, r))
            .collect()
    };
    let a1 = render_mono(script_a);
    let a2 = render_mono(script_a);
    let b1 = render_mono(&script_b);
    assert_eq!(a1, a2, "same top-level seed must render bit-identically");
    assert_ne!(
        a1, b1,
        "different top-level seed: values must change analog_drift micro-variation stream"
    );
}
