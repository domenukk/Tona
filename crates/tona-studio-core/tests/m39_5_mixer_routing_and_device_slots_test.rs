//! `M39.5` Gate R verification suite for `tona_studio_core` & `tonalang::lens`:
//! 1. Duplicate-FX slot-index remove, bypass, reorder, and param editing (never hitting the wrong first match).
//! 2. Slot-0 guard rejecting removing or reordering the instrument generator out of slot 0.
//! 3. Canonical `Bus()` output routing, stereo width (`.width(...)`), phase invert (`Ø`),
//!    pre/post-fader sends, solo-safe returns, and user `macro` CRUD round-trip.

use tona_studio_core::{
    intents::{
        mixer::{is_internal_return_bus_name, is_track_audible_with_solo_safe_returns},
        reduce_intent,
    },
    state::{DeviceState, StudioState, TrackState},
};
use tona_studio_protocol::{
    ids::{DeviceId, ParamId, TrackId},
    intent::StudioIntent,
};
use tonalang::lens::{
    devices::{
        UserMacroSpec, extract_user_macros_from_source, remove_user_macro_from_source,
        rename_user_macro_in_source, upsert_user_macro_in_source,
    },
    mix::{
        extract_track_mix_extensions, list_declared_buses_in_source, route_track_to_bus_in_source,
        set_track_phase_invert_in_source, set_track_send_pre_fader_in_source,
        set_track_stereo_width_in_source,
    },
};

#[test]
fn test_m39_5_duplicate_fx_slot_targeting_and_slot_zero_guard() {
    let mut state = StudioState::new();
    state.code_text = String::from(
        r#"bpm: 128
lead = PolySynth(waveform: #saw).delay(time: 0.25, mix: 0.3).delay(time: 0.5, mix: 0.6)
"#,
    );
    let mut lead = TrackState::new(TrackId(1), String::from("lead"), String::from("Synth"));
    lead.devices = vec![
        DeviceState::new(DeviceId(101), String::from("PolySynth"), 0),
        DeviceState::new(DeviceId(102), String::from("Delay"), 1),
        DeviceState::new(DeviceId(103), String::from("Delay"), 2),
    ];
    state.tracks.push(lead);

    // 1. Slot-0 guard: removing instrument generator at slot 0 MUST fail
    let rem_slot0 = reduce_intent(
        &mut state,
        StudioIntent::RemoveDevice {
            track_id: TrackId(1),
            device_id: DeviceId(101),
        },
    );
    match rem_slot0 {
        Ok(res) => panic!("RemoveDevice on generator slot 0 must be rejected, got {res:?}"),
        Err(err) => assert!(
            err.reason.to_lowercase().contains("slot 0")
                || err.reason.to_lowercase().contains("generator"),
            "expected slot-0 rejection message, got: {}",
            err.reason
        ),
    }

    // 2. Slot-0 guard: reordering slot 0 out OR moving FX into slot 0 MUST fail
    match reduce_intent(
        &mut state,
        StudioIntent::ReorderDevice {
            track_id: TrackId(1),
            device_id: DeviceId(101),
            new_slot_index: 1,
        },
    ) {
        Ok(res) => {
            panic!("Reordering slot 0 generator out of slot 0 must be rejected, got {res:?}")
        }
        Err(err) => assert!(
            err.reason.to_lowercase().contains("slot 0")
                || err.reason.to_lowercase().contains("generator"),
            "expected slot-0 reorder rejection, got: {}",
            err.reason
        ),
    }
    match reduce_intent(
        &mut state,
        StudioIntent::ReorderDevice {
            track_id: TrackId(1),
            device_id: DeviceId(102),
            new_slot_index: 0,
        },
    ) {
        Ok(res) => panic!("Reordering FX into generator slot 0 must be rejected, got {res:?}"),
        Err(err) => assert!(
            err.reason.to_lowercase().contains("slot 0")
                || err.reason.to_lowercase().contains("generator"),
            "expected slot-0 destination rejection, got: {}",
            err.reason
        ),
    }

    // 3. Toggle bypass on the SECOND Delay (slot 2 = DeviceId(103)): must leave first Delay active!
    reduce_intent(
        &mut state,
        StudioIntent::ToggleDeviceBypass {
            track_id: TrackId(1),
            device_id: DeviceId(103),
        },
    )
    .expect("toggle bypass on second delay must succeed");
    assert!(
        state
            .code_text
            .contains(".delay(time: 0.25, mix: 0.3).delay(time: 0.5, mix: 0.6, bypass: true)"),
        "Bypass must target exact slot 2 delay, got:\n{}",
        state.code_text
    );

    // 4. Reorder FX slot 2 before slot 1: swaps the two delays while preserving slot 0!
    reduce_intent(
        &mut state,
        StudioIntent::ReorderDevice {
            track_id: TrackId(1),
            device_id: DeviceId(103),
            new_slot_index: 1,
        },
    )
    .expect("FX-to-FX reorder must succeed");
    assert!(
        state
            .code_text
            .contains(".delay(time: 0.5, mix: 0.6, bypass: true).delay(time: 0.25, mix: 0.3)"),
        "FX reorder must swap slot 2 before slot 1, got:\n{}",
        state.code_text
    );

    // 5. Remove the second delay slot (now DeviceId(102) at slot 2): leaves slot 1 intact!
    reduce_intent(
        &mut state,
        StudioIntent::RemoveDevice {
            track_id: TrackId(1),
            device_id: DeviceId(102),
        },
    )
    .expect("removing second FX slot must succeed");
    assert!(
        state
            .code_text
            .contains(".delay(time: 0.5, mix: 0.6, bypass: true)")
            && !state.code_text.contains("time: 0.25"),
        "RemoveDevice must delete only the targeted duplicate FX slot, got:\n{}",
        state.code_text
    );

    // 6. Named SetDeviceParam on remaining Delay updates by registry param name
    reduce_intent(
        &mut state,
        StudioIntent::SetDeviceParam {
            track_id: TrackId(1),
            device_id: DeviceId(103),
            param_id: ParamId(1),
            value: 0.375,
        },
    )
    .expect("SetDeviceParam on slot 1 delay must succeed");
    assert!(
        state.code_text.contains("0.375") || state.code_text.contains("375"),
        "SetDeviceParam must update named param on targeted slot, got:\n{}",
        state.code_text
    );
}

#[test]
fn test_m39_5_bus_routing_width_phase_pre_fader_solo_safe_and_user_macros() {
    let base = "\
bpm: 128
kick = Drum(#kick)
snare = Drum(#snare)
lead = PolySynth(waveform: #saw)
send_1 = Reverb(room: 0.85, mix: 1.0)
mix {
    kick  0db
    snare -2db
    lead  -1db  send_1: -8db
    send_1 0db
    master 0db
}
";
    // 1. Canonical Bus() output routing
    let with_drums_bus =
        route_track_to_bus_in_source(base, "kick", Some("drums")).expect("route kick -> drums bus");
    let with_both = route_track_to_bus_in_source(&with_drums_bus, "snare", Some("drums"))
        .expect("route snare -> drums bus");
    let buses = list_declared_buses_in_source(&with_both);
    assert_eq!(
        buses,
        vec![(
            String::from("drums"),
            vec![String::from("kick"), String::from("snare")]
        )]
    );
    let kick_back_to_master =
        route_track_to_bus_in_source(&with_both, "kick", None).expect("route kick back to master");
    assert_eq!(
        list_declared_buses_in_source(&kick_back_to_master),
        vec![(String::from("drums"), vec![String::from("snare")])]
    );

    // 2. Stereo width (.width(width: ...)), phase invert, pre-fader send persistence & extraction
    let with_width =
        set_track_stereo_width_in_source(&with_both, "lead", 1.45).expect("set stereo width");
    assert!(with_width.contains(".width(width: 1.45)"));
    let with_phase =
        set_track_phase_invert_in_source(&with_width, "lead", true).expect("set phase invert");
    let with_pre = set_track_send_pre_fader_in_source(&with_phase, "lead", "send_1", true)
        .expect("set pre-fader send");
    let ext = extract_track_mix_extensions(&with_pre, "lead");
    assert_eq!(ext.stereo_width, Some(1.45));
    assert!(ext.phase_inverted);
    assert_eq!(ext.pre_fader_sends, vec![String::from("send_1")]);

    // 3. Solo-safe return buses
    assert!(is_internal_return_bus_name("send_1"));
    assert!(is_internal_return_bus_name("send_2"));
    assert!(is_internal_return_bus_name("return_a"));
    assert!(!is_internal_return_bus_name("lead"));
    let mut t_lead = TrackState::new(TrackId(1), String::from("lead"), String::from("Synth"));
    t_lead.soloed = true;
    let t_bass = TrackState::new(TrackId(2), String::from("bass"), String::from("Synth"));
    let t_ret = TrackState::new(TrackId(3), String::from("send_1"), String::from("Return"));
    let tracks = vec![t_lead, t_bass, t_ret];
    assert!(is_track_audible_with_solo_safe_returns(&tracks, 0));
    assert!(!is_track_audible_with_solo_safe_returns(&tracks, 1));
    assert!(
        is_track_audible_with_solo_safe_returns(&tracks, 2),
        "send_1 return bus must stay solo-safe when lead is soloed"
    );

    // 4. User macro CRUD
    let with_macro = upsert_user_macro_in_source(
        &with_pre,
        &UserMacroSpec {
            name: String::from("energy"),
            value: 0.65,
            mappings: vec![(
                String::from("lead.cutoff"),
                String::from("400hz"),
                String::from("6khz"),
            )],
        },
    )
    .expect("upsert macro");
    let macros = extract_user_macros_from_source(&with_macro);
    assert_eq!(macros.len(), 1);
    assert_eq!(macros[0].name, "energy");
    assert!((macros[0].value - 0.65).abs() < 1e-6);

    let renamed =
        rename_user_macro_in_source(&with_macro, "energy", "brightness").expect("rename macro");
    assert_eq!(
        extract_user_macros_from_source(&renamed)[0].name,
        "brightness"
    );

    let removed = remove_user_macro_from_source(&renamed, "brightness").expect("remove macro");
    assert_eq!(extract_user_macros_from_source(&removed).len(), 0);
}
