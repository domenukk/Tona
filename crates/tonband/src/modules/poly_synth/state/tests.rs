use super::*;
use crate::data_model::NodeState;

#[test]
fn test_default_channel_map_first_16_are_pulse() {
    let state = PolySynthState::default();
    for (i, patch) in state.channel_map.iter().enumerate().take(16) {
        assert!(patch.is_some(), "Channel {i} should have a patch");
    }
}

#[test]
fn test_default_channel_map_special_patches() {
    let state = PolySynthState::default();
    assert_eq!(state.channel_map[2], Some(PolySynthPatch::Pad));
    assert_eq!(state.channel_map[3], Some(PolySynthPatch::Pluck));
    assert_eq!(state.channel_map[4], Some(PolySynthPatch::Fire));
    assert_eq!(state.channel_map[11], Some(PolySynthPatch::Jump));
    assert_eq!(state.channel_map[16], Some(PolySynthPatch::Goal));
}

#[test]
fn test_default_gain() {
    let state = PolySynthState::default();
    assert_eq!(state.gain, 0.5);
}

#[test]
fn test_default_adsr_values() {
    let state = PolySynthState::default();
    assert_eq!(state.attack, 0.01);
    assert_eq!(state.decay, 0.1);
    assert_eq!(state.sustain, 0.5);
    assert_eq!(state.release, 0.2);
}

#[test]
fn test_default_filter_envelope() {
    let state = PolySynthState::default();
    assert_eq!(state.filter_sustain, 0.8);
    assert_eq!(state.filter_env_amount, 0.0);
}

#[test]
fn test_default_mpe_bend_range() {
    let state = PolySynthState::default();
    assert_eq!(state.mpe_bend_range, 48.0);
}

#[test]
fn test_set_parameter_gain() {
    let mut state = PolySynthState::default();
    state.set_parameter("gain", DataValue::Control(0.75));
    assert_eq!(state.gain, 0.75);
}

#[test]
fn test_set_parameter_attack_clamps_to_minimum() {
    let mut state = PolySynthState::default();
    state.set_parameter("attack", DataValue::Control(-1.0));
    assert!(
        state.attack >= MIN_ENVELOPE_STAGE_SECS,
        "Attack should be clamped to at least MIN_ENVELOPE_STAGE_SECS"
    );
}

#[test]
fn test_set_parameter_sustain_clamps_range() {
    let mut state = PolySynthState::default();
    state.set_parameter("sustain", DataValue::Control(2.0));
    assert_eq!(state.sustain, 1.0, "Sustain should clamp to 1.0 max");

    state.set_parameter("sustain", DataValue::Control(-0.5));
    assert_eq!(state.sustain, 0.0, "Sustain should clamp to 0.0 min");
}

#[test]
fn test_set_parameter_mpe_bend_clamps_range() {
    let mut state = PolySynthState::default();
    state.set_parameter("mpe_bend", DataValue::Control(200.0));
    assert_eq!(
        state.mpe_bend_range, 96.0,
        "mpe_bend should clamp to 96.0 max"
    );

    state.set_parameter("mpe_bend", DataValue::Control(-5.0));
    assert_eq!(
        state.mpe_bend_range, 0.0,
        "mpe_bend should clamp to 0.0 min"
    );
}

#[test]
fn test_set_parameter_patch_sets_channel_0() {
    let mut state = PolySynthState::default();
    state.set_parameter("patch", DataValue::Control(3.0));
    assert_eq!(state.channel_map[0], Some(PolySynthPatch::Sine));

    state.set_parameter("patch", DataValue::Control(0.0));
    assert_eq!(state.channel_map[0], Some(PolySynthPatch::Saw));
}

#[test]
fn test_set_parameter_patch_b_sets_secondary() {
    let mut state = PolySynthState::default();
    state.set_parameter("patch_b", DataValue::Control(2.0));
    assert_eq!(state.waveform_secondary, Some(PolySynthPatch::Triangle));
}

#[test]
fn test_get_parameter_round_trip() {
    let mut state = PolySynthState::default();
    state.set_parameter("cutoff", DataValue::Control(5000.0));
    let val = state.get_parameter("cutoff");
    assert_eq!(val.and_then(|v| v.as_control()), Some(5000.0));
}

#[test]
fn test_get_parameter_resonance_alias() {
    let state = PolySynthState::default();
    let res1 = state
        .get_parameter("resonance")
        .and_then(|v| v.as_control());
    let res2 = state.get_parameter("res").and_then(|v| v.as_control());
    assert_eq!(res1, res2, "resonance and res should return the same value");
}

#[test]
fn test_get_parameter_unknown_returns_none() {
    let state = PolySynthState::default();
    assert!(state.get_parameter("nonexistent").is_none());
}

#[test]
fn test_set_parameter_ignores_non_control() {
    let mut state = PolySynthState::default();
    let original_gain = state.gain;
    state.set_parameter("gain", DataValue::None);
    assert_eq!(
        state.gain, original_gain,
        "Non-Control DataValue should be ignored"
    );
}

#[test]
fn test_set_parameter_voice_mode() {
    let mut state = PolySynthState::default();
    state.set_parameter("voice_mode", DataValue::Control(1.0));
    assert_eq!(state.voice_mode, 1.0);
}

#[test]
fn test_set_parameter_glide() {
    let mut state = PolySynthState::default();
    state.set_parameter("glide", DataValue::Control(0.5));
    assert_eq!(state.glide, 0.5);
}

#[test]
fn test_set_parameter_vibrato_is_routed_and_clamped() {
    let mut state = PolySynthState::default();
    state.set_parameter(PARAM_VIBRATO_RATE, DataValue::Control(5.5));
    state.set_parameter(PARAM_VIBRATO_DEPTH, DataValue::Control(9.0));
    state.set_parameter(PARAM_VIBRATO_DELAY, DataValue::Control(0.4));
    assert_eq!(state.vibrato_rate, 5.5);
    assert_eq!(state.vibrato_depth, MAX_VIBRATO_DEPTH_SEMITONES);
    assert_eq!(state.vibrato_delay, 0.4);
    let depth_idx = state
        .parameter_index(PARAM_VIBRATO_DEPTH)
        .expect("vibrato_depth must have a fast-path index");
    state.set_parameter_fast(depth_idx, 0.25);
    assert_eq!(
        state.get_parameter(PARAM_VIBRATO_DEPTH),
        Some(DataValue::Control(0.25))
    );
}

#[test]
fn test_set_parameter_decay_keytrack_is_routed_and_clamped() {
    const PIZZICATO_KEYTRACK: f32 = 1.1;
    let mut state = PolySynthState::default();
    assert_eq!(
        state.decay_keytrack, 0.0,
        "decay keytracking must default off"
    );
    state.set_parameter(PARAM_DECAY_KEYTRACK, DataValue::Control(PIZZICATO_KEYTRACK));
    assert_eq!(state.decay_keytrack, PIZZICATO_KEYTRACK);
    state.set_parameter(PARAM_DECAY_KEYTRACK, DataValue::Control(-1.0));
    assert_eq!(state.decay_keytrack, 0.0);
    let keytrack_idx = state
        .parameter_index(PARAM_DECAY_KEYTRACK)
        .expect("decay_keytrack must have a fast-path index");
    state.set_parameter_fast(keytrack_idx, 2.0 * MAX_DECAY_KEYTRACK);
    assert_eq!(
        state.get_parameter(PARAM_DECAY_KEYTRACK),
        Some(DataValue::Control(MAX_DECAY_KEYTRACK))
    );
}

#[test]
fn test_state_equality() {
    let a = PolySynthState::default();
    let b = PolySynthState::default();
    assert_eq!(a, b, "Two default states should be equal");
}

#[test]
fn test_poly_waveform_alias_sets_channel_0() {
    let mut state = PolySynthState::default();
    state.set_parameter("poly_waveform", DataValue::Control(3.0));
    assert_eq!(state.channel_map[0], Some(PolySynthPatch::Sine));

    state.set_parameter("poly_waveform", DataValue::Control(0.0));
    assert_eq!(state.channel_map[0], Some(PolySynthPatch::Saw));

    state.set_parameter("poly_waveform", DataValue::Control(4.0));
    assert_eq!(state.channel_map[0], Some(PolySynthPatch::Pluck));
}

#[test]
fn test_poly_adsr_aliases_wire_correctly() {
    let mut state = PolySynthState::default();

    state.set_parameter("poly_attack", DataValue::Control(0.05));
    assert!(
        (state.attack - 0.05).abs() < 1e-5,
        "poly_attack should map to attack"
    );

    state.set_parameter("poly_decay", DataValue::Control(0.2));
    assert!(
        (state.decay - 0.2).abs() < 1e-5,
        "poly_decay should map to decay"
    );

    state.set_parameter("poly_sustain", DataValue::Control(0.7));
    assert!(
        (state.sustain - 0.7).abs() < 1e-5,
        "poly_sustain should map to sustain"
    );

    state.set_parameter("poly_release", DataValue::Control(0.3));
    assert!(
        (state.release - 0.3).abs() < 1e-5,
        "poly_release should map to release"
    );
}

#[test]
fn test_poly_adsr_aliases_clamp() {
    let mut state = PolySynthState::default();

    state.set_parameter("poly_attack", DataValue::Control(-1.0));
    assert!(
        state.attack >= MIN_ENVELOPE_STAGE_SECS,
        "poly_attack should clamp to MIN_ENVELOPE_STAGE_SECS"
    );

    state.set_parameter("poly_sustain", DataValue::Control(2.0));
    assert_eq!(state.sustain, 1.0, "poly_sustain should clamp to max 1.0");
}

#[test]
fn test_poly_get_parameter_roundtrip() {
    let mut state = PolySynthState::default();

    state.set_parameter("poly_attack", DataValue::Control(0.05));
    let got = state
        .get_parameter("poly_attack")
        .and_then(|v| v.as_control());
    assert!((got.unwrap() - 0.05).abs() < 1e-5, "poly_attack roundtrip");

    state.set_parameter("poly_decay", DataValue::Control(0.2));
    let got = state
        .get_parameter("poly_decay")
        .and_then(|v| v.as_control());
    assert!((got.unwrap() - 0.2).abs() < 1e-5, "poly_decay roundtrip");

    state.set_parameter("poly_sustain", DataValue::Control(0.7));
    let got = state
        .get_parameter("poly_sustain")
        .and_then(|v| v.as_control());
    assert!((got.unwrap() - 0.7).abs() < 1e-5, "poly_sustain roundtrip");

    state.set_parameter("poly_release", DataValue::Control(0.3));
    let got = state
        .get_parameter("poly_release")
        .and_then(|v| v.as_control());
    assert!((got.unwrap() - 0.3).abs() < 1e-5, "poly_release roundtrip");
}

#[test]
fn test_detune_amt_alias_roundtrip() {
    let mut state = PolySynthState::default();

    state.set_parameter("detune_amt", DataValue::Control(0.42));
    assert!(
        (state.osc_detune - 0.42).abs() < 1e-5,
        "detune_amt should map to osc_detune"
    );

    let got = state
        .get_parameter("detune_amt")
        .and_then(|v| v.as_control());
    assert!(
        (got.unwrap() - 0.42).abs() < 1e-5,
        "detune_amt get should return osc_detune value"
    );

    let via_detune = state.get_parameter("detune").and_then(|v| v.as_control());
    assert_eq!(
        got, via_detune,
        "detune and detune_amt must read the same field"
    );
}

#[test]
fn test_voices_parameter_enables_mono_mode_when_one() {
    let mut state = PolySynthState::default();
    assert_eq!(state.max_voices, 16);
    assert!((state.voice_mode - 0.0).abs() < f32::EPSILON);

    state.set_parameter("voices", DataValue::Control(1.0));
    assert_eq!(state.max_voices, 1);
    assert!(
        (state.voice_mode - 1.0).abs() < f32::EPSILON,
        "voices: 1 must switch PolySynth into monophonic voice_mode (1.0)"
    );
    assert_eq!(
        state.get_parameter("voices").and_then(|v| v.as_control()),
        Some(1.0)
    );
}

#[test]
fn test_default_mpe_pressure_to_cutoff_and_fast_roundtrip() {
    let mut state = PolySynthState::default();
    assert!(
        (state.mod_pressure_to_cutoff - DEFAULT_MPE_PRESSURE_TO_CUTOFF_ST).abs() < f32::EPSILON
    );
    let idx = state
        .parameter_index("mpe_p_cutoff")
        .expect("mpe_p_cutoff index");
    state.set_parameter_fast(idx, 24.0);
    assert_eq!(
        state
            .get_parameter("mpe_p_cutoff")
            .and_then(|v| v.as_control()),
        Some(24.0)
    );
}

#[test]
fn test_slop_osc_sync_and_fm_amount_roundtrip_and_clamp() {
    let mut state = PolySynthState::default();
    assert_eq!(state.slop, 0.0);
    assert_eq!(state.osc_sync, 0.0);
    assert_eq!(state.fm_amount, 0.0);

    for (param, target) in [
        (PARAM_SLOP, 0.65_f32),
        (PARAM_OSC_SYNC, 0.45),
        (PARAM_FM_AMOUNT, 0.55),
    ] {
        state.set_parameter(param, DataValue::Control(target));
        assert_eq!(state.get_parameter(param), Some(DataValue::Control(target)));
        let idx = state.parameter_index(param).expect("fast param index");
        state.set_parameter_fast(idx, 2.5);
        assert_eq!(state.get_parameter(param), Some(DataValue::Control(1.0)));
        state.set_parameter_fast(idx, -0.5);
        assert_eq!(state.get_parameter(param), Some(DataValue::Control(0.0)));
    }
}

#[test]
fn test_unison_and_stereo_spread_persist_through_serde_json() {
    let mut state = PolySynthState::default();
    state.set_parameter("unison", DataValue::Control(0.7));
    state.set_parameter("spread", DataValue::Control(0.85));

    let json = serde_json::to_string(&state).expect("serialize PolySynthState");
    let reloaded: PolySynthState = serde_json::from_str(&json).expect("deserialize PolySynthState");
    assert_eq!(reloaded, state);
    assert!((reloaded.unison - 0.7).abs() < 1e-6);
    assert!((reloaded.stereo_spread - 0.85).abs() < 1e-6);
    assert!(reloaded.unison_explicit);
}
