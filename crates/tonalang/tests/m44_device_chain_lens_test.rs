//! Gate R integration tests for M4.4 Track Device Chain Lenses and Mutations.
//!
//! Tests:
//! - Inserting `.delay(time: 3/16, feedback: 0.4, mix: 0.25)` on `lead` updates declaration in place.
//! - Bypassing `.delay(...)` sets `bypass: true`.
//! - Unbypassing `.delay(...)` removes `bypass: true`.
//! - Reordering `.delay(...)` after `.reverb(...)` updates chain order.
//! - Removing `.delay(...)` cleanly removes the call with zero leftover orphan declarations.
//! - Inserting into track with zero existing chained devices.
//! - Error cases: track not found, device index out of bounds.

use tonalang::lens::devices::{
    DeviceTarget, extract_track_device_chain, insert_device_in_chain, remove_device_from_chain,
    reorder_device_in_chain, toggle_device_bypass,
};

const INITIAL_LEAD_SCRIPT: &str = r#"bpm: 128
lead = Saw(detune: 12cents).lpf(cutoff: 1.8khz).reverb(room: 0.8)
"#;

#[test]
fn test_extract_track_device_chain() {
    let lens = extract_track_device_chain(INITIAL_LEAD_SCRIPT, "lead")
        .expect("extract_track_device_chain succeeds");
    assert_eq!(lens.track_name, "lead");
    assert_eq!(lens.base_constructor, "Saw(detune: 12cents)");
    assert_eq!(lens.devices.len(), 2);
    assert_eq!(lens.devices[0].method_name, "lpf");
    assert_eq!(lens.devices[1].method_name, "reverb");
}

#[test]
fn test_insert_device_in_chain_updates_declaration_in_place() {
    let result = insert_device_in_chain(
        INITIAL_LEAD_SCRIPT,
        "lead",
        ".delay(time: 3/16, feedback: 0.4, mix: 0.25)",
        1,
    )
    .expect("insert_device_in_chain succeeds");

    assert!(
        result.new_source.contains(
            "lead = Saw(detune: 12cents).lpf(cutoff: 1.8khz).delay(time: 3/16, feedback: 0.4, mix: 0.25).reverb(room: 0.8)"
        ),
        "Source must contain inserted delay in slot 1 in place: {}",
        result.new_source
    );
    assert!(
        !result.new_source.contains("delay_"),
        "Must have zero orphan declarations"
    );
}

#[test]
fn test_toggle_device_bypass_sets_bypass_true() {
    let script_with_delay = r#"bpm: 128
lead = Saw(detune: 12cents).lpf(cutoff: 1.8khz).delay(time: 3/16, feedback: 0.4, mix: 0.25).reverb(room: 0.8)
"#;

    let res = toggle_device_bypass(script_with_delay, "lead", "delay", true)
        .expect("toggle bypass to true succeeds");

    assert!(
        res.new_source
            .contains(".delay(time: 3/16, feedback: 0.4, mix: 0.25, bypass: true)"),
        "Bypassed delay must contain bypass: true: {}",
        res.new_source
    );

    // Now toggle back to false
    let unbypassed = toggle_device_bypass(&res.new_source, "lead", "delay", false)
        .expect("toggle bypass to false succeeds");

    assert!(
        !unbypassed.new_source.contains("bypass: true"),
        "Unbypassed delay must not contain bypass: true: {}",
        unbypassed.new_source
    );
    assert!(
        unbypassed
            .new_source
            .contains(".delay(time: 3/16, feedback: 0.4, mix: 0.25)"),
        "Delay arguments must be cleanly restored: {}",
        unbypassed.new_source
    );
}

#[test]
fn test_reorder_device_updates_chain_order() {
    let script_with_delay = r#"bpm: 128
lead = Saw(detune: 12cents).lpf(cutoff: 1.8khz).delay(time: 3/16, feedback: 0.4, mix: 0.25).reverb(room: 0.8)
"#;

    // Move delay from index 1 to index 2 (after reverb)
    let res = reorder_device_in_chain(script_with_delay, "lead", 1, 2)
        .expect("reorder_device_in_chain succeeds");

    assert!(
        res.new_source.contains(
            "lead = Saw(detune: 12cents).lpf(cutoff: 1.8khz).reverb(room: 0.8).delay(time: 3/16, feedback: 0.4, mix: 0.25)"
        ),
        "Chain order must place delay after reverb: {}",
        res.new_source
    );
}

#[test]
fn test_remove_device_removes_cleanly_zero_orphan_declarations() {
    let script_with_delay = r#"bpm: 128
lead = Saw(detune: 12cents).lpf(cutoff: 1.8khz).reverb(room: 0.8).delay(time: 3/16, feedback: 0.4, mix: 0.25)
"#;

    let res = remove_device_from_chain(script_with_delay, "lead", "delay")
        .expect("remove_device_from_chain succeeds");

    assert!(
        res.new_source
            .contains("lead = Saw(detune: 12cents).lpf(cutoff: 1.8khz).reverb(room: 0.8)"),
        "Delay must be cleanly removed: {}",
        res.new_source
    );
    assert!(
        !res.new_source.contains("delay"),
        "Delay must not be left anywhere: {}",
        res.new_source
    );
}

#[test]
fn test_insert_into_track_with_zero_initial_devices() {
    let script_bare = r#"bpm: 120
bass = Saw(cutoff: 400hz)
"#;

    let res = insert_device_in_chain(script_bare, "bass", "lpf(cutoff: 800hz)", 0)
        .expect("insert into bare track succeeds");

    assert!(
        res.new_source
            .contains("bass = Saw(cutoff: 400hz).lpf(cutoff: 800hz)"),
        "Device must be chained after constructor: {}",
        res.new_source
    );
}

#[test]
fn test_multiline_device_chain_insert_and_remove() {
    let multiline_script = r#"bpm: 120
lead = Saw(cutoff: 2khz)
    .lpf(1.2khz, res: 0.4)
    .reverb(mix: 0.2)
"#;

    let res = insert_device_in_chain(multiline_script, "lead", ".chorus(mix: 0.3)", 1)
        .expect("insert into multiline chain succeeds");

    assert!(
        res.new_source.contains(".chorus(mix: 0.3)"),
        "Multiline must contain chorus: {}",
        res.new_source
    );

    let removed = remove_device_from_chain(&res.new_source, "lead", DeviceTarget::Index(1))
        .expect("remove from multiline chain succeeds");

    assert!(
        !removed.new_source.contains("chorus"),
        "Chorus must be removed: {}",
        removed.new_source
    );
}

#[test]
fn test_error_handling_nonexistent_track_and_index() {
    let err_track = insert_device_in_chain(INITIAL_LEAD_SCRIPT, "nonexistent", ".delay()", 0);
    assert!(err_track.is_err());

    let err_idx = reorder_device_in_chain(INITIAL_LEAD_SCRIPT, "lead", 99, 0);
    assert!(err_idx.is_err());
}

#[test]
fn test_reorder_device_in_pipe_chain() {
    let pipe_script = r#"bpm: 128
lead = PolySynth(waveform: #saw)
flt = LadderFilter(cutoff: 1.2khz)
chor = Chorus(mix: 0.35)
lead > flt > chor > out
"#;

    let res = reorder_device_in_chain(pipe_script, "lead", 1, 0)
        .expect("reorder_device_in_chain on pipe chain succeeds");
    assert!(
        res.new_source.contains("lead > chor > flt > out"),
        "Pipe chain must reorder chor before flt: {}",
        res.new_source
    );
    assert!(
        res.diagnostics.is_empty(),
        "Reordered pipe chain must compile with zero diagnostics: {:?}",
        res.diagnostics
    );
}
