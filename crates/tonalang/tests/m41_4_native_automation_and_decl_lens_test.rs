//! `M41.4` Native Automation Parity & Decl-Invariant Incremental Lens Span Tests:
//! 1. Native `upsert_automation_point` and `set_automation_curve` match Web WASM 1:1 — honoring
//!    explicit `target` (`lead.cutoff`, `bpm`, `master.gain`), `bar`, unclamped domain `value`
//!    (`1200.0` Hz, `2400.0` Hz, `140.0` BPM), dynamic meter (`3/4` -> `bpb = 3.0`), omitted
//!    `point_index` (inserting new point instead of overwriting index `0`), and curve updates.
//! 2. `try_incremental_decl_invariant_lens` shifts all post-`mix {}` spans across `instruments`,
//!    `device_chains` (`leading_ws_start_byte` + `span`), `eq_lenses`, `filter_lenses`, and
//!    `adsr_lenses` byte-for-byte and line-for-line when `mix {}` byte/line length changes.

#![cfg(feature = "server")]

use std::path::PathBuf;

use tonalang::{
    ffi::{StudioBridgeRequest, StudioBridgeResponse, TonaNativeStudioInstance},
    lens::{extract_document_lens, extract_document_lens_arc},
};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("tona_m41_4_{tag}_{}_{nanos}", std::process::id()))
}

fn cleanup_temp_dir(path: &std::path::Path) {
    match std::fs::remove_dir_all(path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", path.display()),
    }
}

#[test]
fn m41_4_native_upsert_automation_point_and_set_curve_match_wasm_parity_in_3_4_meter() {
    let dir = unique_temp_dir("native_auto");
    let instance = TonaNativeStudioInstance::new(48_000.0, dir.clone()).expect("create instance");

    let script = "\
bpm: 120
meter: 3/4
lead = PolySynth(waveform: #saw, cutoff: 800hz)
#intro 4bars {
    lead [C4 Eb4 G4]
}
song {
    1 #intro
}
";
    let load_resp = instance.execute_command(StudioBridgeRequest::LoadScript {
        code: String::from(script),
        quantized: false,
    });
    assert!(!matches!(load_resp, StudioBridgeResponse::Error { .. }));

    // 1. Insert point 1 on `lead.cutoff` at bar 1 (`1200.0` Hz unclamped, `point_index` omitted).
    let ev1: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "upsert_automation_point",
            "track_id": "lead",
            "target": "lead.cutoff",
            "bar": 1.0,
            "value": 1200.0,
            "curve_type": "#smooth"
        }
    }))
    .expect("parse ev1");
    let r1 = instance.execute_command(ev1);
    assert!(!matches!(r1, StudioBridgeResponse::Error { .. }), "{r1:?}");

    // 2. Insert point 2 on `lead.cutoff` at `beat: 3.0` (which is bar 2 in `3/4` meter, NOT bar 1.75!)
    //    with `point_index` omitted -> MUST insert a second point, NOT overwrite point 0!
    let ev2: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "upsert_automation_point",
            "track_id": "lead",
            "target": "lead.cutoff",
            "beat": 3.0,
            "value": 2400.0,
            "curve_type": "#lin"
        }
    }))
    .expect("parse ev2");
    let r2 = instance.execute_command(ev2);
    assert!(!matches!(r2, StudioBridgeResponse::Error { .. }), "{r2:?}");

    // 3. Update segment 0's curve via `set_automation_curve` to `#exp` without clobbering values!
    let ev3: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "set_automation_curve",
            "track_id": "lead",
            "target": "lead.cutoff",
            "segment_index": 0,
            "curve_type": "#exp"
        }
    }))
    .expect("parse ev3");
    let r3 = instance.execute_command(ev3);
    assert!(!matches!(r3, StudioBridgeResponse::Error { .. }), "{r3:?}");

    // 4. Upsert unclamped `bpm` automation point (`140.0` BPM at bar 3).
    let ev4: StudioBridgeRequest = serde_json::from_value(serde_json::json!({
        "cmd": "dispatch_studio_event",
        "event": {
            "event_kind": "upsert_automation_point",
            "target": "bpm",
            "bar": 3.0,
            "value": 140.0,
            "curve_type": "#smooth"
        }
    }))
    .expect("parse ev4");
    let r4 = instance.execute_command(ev4);
    let StudioBridgeResponse::DocumentUpdated { code, .. } = r4 else {
        panic!("expected DocumentUpdated, got {r4:?}");
    };

    assert!(
        (code.contains("1.2khz") || code.contains("1200hz"))
            && (code.contains("2.4khz") || code.contains("2400hz")),
        "both unclamped cutoff points (1.2khz @ bar 1 and 2.4khz @ bar 2 in 3/4) must coexist:\n{code}"
    );
    assert!(
        code.contains("2: 2.4khz") || code.contains("2: 2400hz"),
        "beat 3.0 in 3/4 meter must map to bar 2, never hardcoded 4/4:\n{code}"
    );
    assert!(
        code.contains("#exp"),
        "set_automation_curve must update segment 0 curve to #exp:\n{code}"
    );
    assert!(
        code.contains("bpm") && code.contains("140"),
        "bpm target must preserve unclamped 140 BPM:\n{code}"
    );

    cleanup_temp_dir(&dir);
}

#[test]
fn m41_4_decl_invariant_incremental_lens_shifts_all_post_mix_device_eq_filter_adsr_spans() {
    let v1 = "\
bpm: 128
verb = Reverb(room: 0.7)
mix {
    lead -3db
}
lead = PolySynth(waveform: #saw, attack: 15ms, decay: 220ms, sustain: 0.72, release: 340ms)
    .lpf(cutoff: 1200hz, res: 0.45)
    .eq(low_freq: 120hz, low_gain: +3db, low_q: 0.8, low_shape: #low_shelf)
lead > verb > out
#intro 2bars {
    lead [C4 Eb4 G4 Bb4]
}
song {
    1 #intro
}
";
    // Populate `LAST_LENS_CACHE` with `v1`.
    let _cached_v1 = extract_document_lens_arc(v1);

    // Expand `mix { ... }` by 3 extra lines and >50 bytes while keeping pre-`mix` and post-`mix`
    // declarations identical up to `song { ... }`, exercising `try_incremental_decl_invariant_lens`.
    let v2 = "\
bpm: 128
verb = Reverb(room: 0.7)
mix {
    lead -6.5db pan: -0.25
    verb -9db pan: 0.1
    master -1db
}
lead = PolySynth(waveform: #saw, attack: 15ms, decay: 220ms, sustain: 0.72, release: 340ms)
    .lpf(cutoff: 1200hz, res: 0.45)
    .eq(low_freq: 120hz, low_gain: +3db, low_q: 0.8, low_shape: #low_shelf)
lead > verb > out
#intro 2bars {
    lead [C4 Eb4 G4 Bb4]
}
song {
    1 #intro x2
}
";
    let incremental = extract_document_lens_arc(v2);
    let fresh = extract_document_lens(v2);

    assert_eq!(
        incremental.instruments, fresh.instruments,
        "post-mix InstrumentRoutingLens spans (declaration_span, pipe_span, hop_span) must shift identically"
    );
    assert_eq!(
        incremental.device_chains, fresh.device_chains,
        "post-mix TrackDeviceChainLens spans (base_span, declaration_span, leading_ws_start_byte, span) must shift identically"
    );
    assert_eq!(
        incremental.eq_lenses, fresh.eq_lenses,
        "post-mix TrackEqLens spans (call_span, freq_span, gain_span, q_span, shape_span) must shift identically"
    );
    assert_eq!(
        incremental.filter_lenses, fresh.filter_lenses,
        "post-mix TrackFilterLens spans (cutoff_span, resonance_span, call_span) must shift identically"
    );
    assert_eq!(
        incremental.adsr_lenses, fresh.adsr_lenses,
        "post-mix TrackAdsrLens spans (attack_span, decay_span, sustain_span, release_span, call_span) must shift identically"
    );
}
