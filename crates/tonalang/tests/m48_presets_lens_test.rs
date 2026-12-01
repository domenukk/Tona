//! Gate R integration tests for M4.8 Per-device preset browser and save-as-preset.
//!
//! Verifies:
//! - Applying a preset to `TinePiano` on `keys` updates constructor arguments in `.tona` in place.
//! - Applying a preset to an effect (`Reverb` on `lead`) updates its arguments.
//! - Extracting current device state formats valid preset args and saveable snippets.
//! - Error cases: nonexistent track or device.

use tonalang::lens::presets::{
    DevicePresetTarget, apply_device_preset, extract_device_preset_args,
    save_device_as_preset_snippet,
};

const INITIAL_KEYS_SCRIPT: &str = r#"bpm: 120
keys = TinePiano(tine: 0.2, cutoff: 2.4.khz)
"#;

const INITIAL_LEAD_SCRIPT: &str = r#"bpm: 128
lead = Saw(detune: 12.cents).reverb(room: 0.2)
"#;

const MULTI_DEVICE_SCRIPT: &str = r#"bpm: 124
lead = Saw(cutoff: 3.khz)
    .lpf(cutoff: 1.5.khz, resonance: 0.3)
    .reverb(room: 0.4, mix: 0.2)
"#;

#[test]
fn test_apply_preset_to_tine_piano_on_keys_updates_constructor_in_place() {
    let preset_args = "tine_mix: 0.4, tremolo_rate: 4.5.hz, drive: 0.15";
    let res = apply_device_preset(INITIAL_KEYS_SCRIPT, "keys", "TinePiano", preset_args)
        .expect("apply_device_preset to TinePiano succeeds");

    assert!(
        res.new_source
            .contains("keys = TinePiano(tine_mix: 0.4, tremolo_rate: 4.5.hz, drive: 0.15)"),
        "Constructor arguments must be updated in place, got:\n{}",
        res.new_source
    );
    assert!(
        res.new_source.starts_with("bpm: 120\n"),
        "Surrounding code must be preserved"
    );
}

#[test]
fn test_apply_preset_to_chained_tine_piano_updates_method_call() {
    let script = r#"bpm: 120
keys = PolySynth().tine_piano(tine: 0.1)
"#;
    let preset_args = "tine_mix: 0.4, tremolo_rate: 4.5.hz, drive: 0.15";
    let res = apply_device_preset(script, "keys", "tine_piano", preset_args)
        .expect("apply_device_preset to chained tine_piano succeeds");

    assert!(
        res.new_source.contains(
            "keys = PolySynth().tine_piano(tine_mix: 0.4, tremolo_rate: 4.5.hz, drive: 0.15)"
        ),
        "Chained device call must be updated in place, got:\n{}",
        res.new_source
    );
}

#[test]
fn test_apply_preset_to_reverb_on_lead_updates_arguments() {
    let preset_args = "room: 0.9, damp: 0.3, mix: 0.45";
    let res = apply_device_preset(INITIAL_LEAD_SCRIPT, "lead", "Reverb", preset_args)
        .expect("apply_device_preset to Reverb succeeds");

    assert!(
        res.new_source
            .contains("lead = Saw(detune: 12.cents).reverb(room: 0.9, damp: 0.3, mix: 0.45)"),
        "Reverb arguments must be updated in place, got:\n{}",
        res.new_source
    );
}

#[test]
fn test_apply_preset_by_slot_index() {
    let preset_args = "room: 0.85, damp: 0.2, mix: 0.5";
    // In MULTI_DEVICE_SCRIPT, slot 1 is reverb
    let res = apply_device_preset(
        MULTI_DEVICE_SCRIPT,
        "lead",
        DevicePresetTarget::Index(1),
        preset_args,
    )
    .expect("apply_device_preset by index succeeds");

    assert!(
        res.new_source
            .contains(".reverb(room: 0.85, damp: 0.2, mix: 0.5)"),
        "Reverb slot 1 must be updated, got:\n{}",
        res.new_source
    );
    assert!(
        res.new_source
            .contains(".lpf(cutoff: 1.5.khz, resonance: 0.3)"),
        "Other chained devices must remain intact"
    );
}

#[test]
fn test_extract_current_device_state_formats_valid_preset_args() {
    let args = extract_device_preset_args(INITIAL_KEYS_SCRIPT, "keys", "TinePiano")
        .expect("extract args succeeds");
    assert_eq!(args, "tine: 0.2, cutoff: 2.4.khz");

    let snippet =
        save_device_as_preset_snippet(INITIAL_KEYS_SCRIPT, "keys", "TinePiano", "WarmVelvet")
            .expect("save snippet succeeds");
    assert_eq!(
        snippet,
        "preset WarmVelvet = TinePiano(tine: 0.2, cutoff: 2.4.khz)"
    );

    let fx_args = extract_device_preset_args(INITIAL_LEAD_SCRIPT, "lead", "reverb")
        .expect("extract fx args succeeds");
    assert_eq!(fx_args, "room: 0.2");

    let fx_snippet =
        save_device_as_preset_snippet(INITIAL_LEAD_SCRIPT, "lead", "reverb", "DeepSpace")
            .expect("save fx snippet succeeds");
    assert_eq!(fx_snippet, "preset DeepSpace = Reverb(room: 0.2)");
}

#[test]
fn test_error_handling_nonexistent_track_and_device() {
    let err_track = apply_device_preset(
        INITIAL_KEYS_SCRIPT,
        "missing_track",
        "TinePiano",
        "room: 0.5",
    );
    assert!(err_track.is_err());

    let err_dev = apply_device_preset(INITIAL_KEYS_SCRIPT, "keys", "missing_device", "room: 0.5");
    assert!(err_dev.is_err());
}
