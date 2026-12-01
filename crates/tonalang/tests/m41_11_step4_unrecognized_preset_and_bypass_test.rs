//! `M41.11` Step-4 Native FFI Parity Regression Tests:
//! 1. `StudioDomainEvent::UnrecognizedEvent` is a clean no-op (`revision`, `jj_op_count`,
//!    `jj_working_copy_commit_id`, `recent_events`, and on-disk `studio_state.json` stay untouched).
//! 2. `apply_device_preset` and `toggle_device_bypass` (`slot_index == 0` generator + `slot_index > 0`
//!    chained FX) handle Dart's simultaneous `track_name` + `instrument_id` wire keys cleanly,
//!    preserving brace-body `ElectricPiano { ... }` syntax, leading positional `Drum(#kick, ...)`
//!    arguments, and `bypass: true` state.

#![cfg(feature = "server")]

use std::path::{Path, PathBuf};

use tonalang::ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("tona_m41_11_{tag}_{}_{nanos}", std::process::id()))
}

fn cleanup_temp_dir(path: &Path) {
    match std::fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", path.display()),
    }
}

fn extract_source_and_snapshot(
    resp: StudioBridgeResponse,
) -> (String, tonalang::ffi_studio_state::StudioStateSnapshot) {
    match resp {
        StudioBridgeResponse::DocumentUpdated {
            code, studio_state, ..
        } => (code, *studio_state.expect("studio_state snapshot")),
        other => panic!("expected DocumentUpdated, got {other:?}"),
    }
}

#[test]
fn m41_11_step4_native_unrecognized_event_is_pure_noop_without_jj_or_disk_mutation() {
    let dir = unique_temp_dir("unrecognized_noop");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("create instance");

    let script = "\
bpm: 124
keys = ElectricPiano { tine: 0.5, decay: 1.2s }.reverb(room: 0.4)
#intro 2bars {
    keys [C4 E4 G4 B4]
}
song {
    1 #intro
}
";
    let (loaded_code, snap_before) =
        extract_source_and_snapshot(instance.execute_command(StudioBridgeRequest::LoadScript {
            code: String::from(script),
            quantized: false,
        }));
    let state_path = dir.join("studio_state.json");
    let disk_before = std::fs::read(&state_path).expect("studio_state.json persisted");

    let unknown_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "totally_unknown_future_ui_telemetry_ping",
            "payload": 42
        }
    }))
    .expect("parse unrecognized event");
    let (after_code, snap_after) =
        extract_source_and_snapshot(instance.execute_command(unknown_req));
    let disk_after = std::fs::read(&state_path).expect("studio_state.json readable");

    assert_eq!(after_code, loaded_code);
    assert_eq!(snap_after.revision, snap_before.revision);
    assert_eq!(snap_after.jj_op_count, snap_before.jj_op_count);
    assert_eq!(
        snap_after.jj_working_copy_commit_id,
        snap_before.jj_working_copy_commit_id
    );
    assert_eq!(
        snap_after.recent_events.len(),
        snap_before.recent_events.len()
    );
    assert_eq!(disk_after, disk_before);

    drop(instance);
    cleanup_temp_dir(&dir);
}

#[test]
fn m41_11_step4_native_apply_device_preset_and_slot0_bypass_preserve_braces_and_positional_args() {
    let dir = unique_temp_dir("preset_and_bypass");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("create instance");

    let script = "\
bpm: 126
keys = ElectricPiano { tine: 0.45, decay: 0.9s }.reverb(room: 0.35)
kick = Drum(#kick, punch: 0.75)
#intro 2bars {
    keys [C4 E4 G4 B4]
    kick [X _ X _]
}
song {
    1 #intro
}
";
    let (initial_code, _) =
        extract_source_and_snapshot(instance.execute_command(StudioBridgeRequest::LoadScript {
            code: String::from(script),
            quantized: false,
        }));
    assert!(initial_code.contains("ElectricPiano"));

    // 1. Bypass slot 0 brace-body generator with simultaneous track_name + instrument_id keys.
    let b0_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "toggle_device_bypass",
        "track_id": 1,
        "device_id": 101,
        "track_name": "keys",
        "instrument_id": "keys",
        "slot_index": 0,
        "bypassed": true
    }))
    .expect("parse toggle_device_bypass slot 0");
    let (code_b0, _) = extract_source_and_snapshot(instance.execute_command(b0_req));
    assert!(
        code_b0.contains("ElectricPiano { tine: 0.45, decay: 0.9s, bypass: true }"),
        "slot 0 brace-body generator bypass must preserve braces: {code_b0}"
    );

    // 2. Apply preset to bypassed brace-body generator -> preserves braces AND bypass: true.
    let p0_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "apply_device_preset",
        "track_name": "keys",
        "instrument_id": "keys",
        "slot_index": 0,
        "device_type": "ElectricPiano",
        "preset_args": "tine: 0.85, bark: 0.4"
    }))
    .expect("parse apply_device_preset slot 0");
    let (code_p0, _) = extract_source_and_snapshot(instance.execute_command(p0_req));
    assert!(
        code_p0.contains("ElectricPiano { tine: 0.85, bark: 0.4, bypass: true }"),
        "preset on bypassed brace-body generator must preserve braces and bypass: {code_p0}"
    );

    // 3. Bypass slot 1 FX (.reverb) and apply preset -> preserves .reverb(..., bypass: true).
    let b1_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "toggle_device_bypass",
        "track_id": 1,
        "device_id": 102,
        "track_name": "keys",
        "instrument_id": "keys",
        "slot_index": 1,
        "effect_id": "reverb",
        "bypassed": true
    }))
    .expect("parse toggle_device_bypass slot 1");
    let (code_b1, _) = extract_source_and_snapshot(instance.execute_command(b1_req));
    assert!(code_b1.contains(".reverb(room: 0.35, bypass: true)"));

    let p1_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "apply_device_preset",
        "track_name": "keys",
        "instrument_id": "keys",
        "slot_index": 1,
        "device_type": "Reverb",
        "preset_args": "room: 0.88, damp: 0.25, mix: 0.42"
    }))
    .expect("parse apply_device_preset slot 1");
    let (code_p1, _) = extract_source_and_snapshot(instance.execute_command(p1_req));
    assert!(
        code_p1.contains(".reverb(room: 0.88, damp: 0.25, mix: 0.42, bypass: true)"),
        "preset on bypassed FX must preserve bypass: true: {code_p1}"
    );

    // 4. Apply preset to Drum(#kick, ...) -> preserves leading positional #kick tag.
    let pk_req: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "apply_device_preset",
        "track_name": "kick",
        "instrument_id": "kick",
        "slot_index": 0,
        "device_type": "Drum",
        "preset_args": "punch: 0.92, decay: 380ms"
    }))
    .expect("parse apply_device_preset kick");
    let (code_pk, _) = extract_source_and_snapshot(instance.execute_command(pk_req));
    assert!(
        code_pk.contains("Drum(#kick, punch: 0.92, decay: 380ms)"),
        "preset on Drum(#kick, ...) must preserve leading positional #kick: {code_pk}"
    );

    drop(instance);
    cleanup_temp_dir(&dir);
}
