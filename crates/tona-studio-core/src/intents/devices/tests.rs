use alloc::string::String;

use tona_studio_protocol::{
    ids::{DeviceId, ParamId, TrackId},
    intent::StudioIntent,
};

use super::canonical_fx_method_for_device_type;
use crate::{intents::reduce_intent, state::StudioState};

#[test]
fn canonical_fx_method_maps_aliases_and_camel_case_to_spec_names() {
    for filter_alias in [
        "filter",
        "Filter",
        "LowPass",
        "LadderFilter",
        "ZdfFilter",
        "ladder",
        "zdf",
        "svf",
    ] {
        assert_eq!(canonical_fx_method_for_device_type(filter_alias), "lpf");
    }
    assert_eq!(canonical_fx_method_for_device_type("HighPass"), "hpf");
    assert_eq!(canonical_fx_method_for_device_type("BandPass"), "bpf");
    assert_eq!(canonical_fx_method_for_device_type("Notch"), "notch");
    assert_eq!(canonical_fx_method_for_device_type("NotchFilter"), "notch");
    assert_eq!(
        canonical_fx_method_for_device_type("Compressor"),
        "compress"
    );
    assert_eq!(canonical_fx_method_for_device_type("Limiter"), "limit");
    assert_eq!(canonical_fx_method_for_device_type("Saturator"), "saturate");
    assert_eq!(
        canonical_fx_method_for_device_type("Saturation"),
        "saturate"
    );
    assert_eq!(
        canonical_fx_method_for_device_type("Bitcrusher"),
        "bitcrush"
    );
    assert_eq!(
        canonical_fx_method_for_device_type("PingPongDelay"),
        "ping_pong"
    );
    assert_eq!(canonical_fx_method_for_device_type("AutoPan"), "auto_pan");
    assert_eq!(
        canonical_fx_method_for_device_type("StereoWidener"),
        "width"
    );
    assert_eq!(canonical_fx_method_for_device_type("Reverb"), "reverb");
    assert_eq!(canonical_fx_method_for_device_type("Chorus"), "chorus");
    assert_eq!(canonical_fx_method_for_device_type("Delay"), "delay");
    assert_eq!(canonical_fx_method_for_device_type("Eq"), "eq");
    assert_eq!(
        canonical_fx_method_for_device_type("DynamicEq"),
        "dynamic_eq"
    );
    assert_eq!(
        canonical_fx_method_for_device_type("GrainDelay"),
        "grain_delay"
    );
}

#[test]
fn sanitized_track_name_inserts_device_and_updates_param_in_script() {
    let mut state = StudioState::new();
    state.code_text = String::from("bpm: 128\n");

    reduce_intent(
        &mut state,
        StudioIntent::AddTrack {
            name: String::from("303 Acid Lead"),
            track_type: String::from("synth"),
        },
    )
    .expect("AddTrack must succeed");
    assert!(state.code_text.contains("t_303_acid_lead"));

    reduce_intent(
        &mut state,
        StudioIntent::InsertDevice {
            track_id: TrackId(11),
            device_id: Some(DeviceId(101)),
            device_type: String::from("filter"),
            slot_index: 0,
        },
    )
    .expect("InsertDevice must succeed");
    #[cfg(feature = "tonalang")]
    {
        assert!(
            state.code_text.contains(".lpf("),
            "Expected canonical .lpf( in code_text, got:\n{}",
            state.code_text
        );
        assert!(!state.code_text.contains(".filter("));
    }
    reduce_intent(
        &mut state,
        StudioIntent::SetDeviceParam {
            track_id: TrackId(11),
            device_id: DeviceId(101),
            param_id: ParamId(1),
            value: 0.82,
        },
    )
    .expect("SetDeviceParam must succeed");
    let track = state.find_track(TrackId(11));
    assert!(track.is_some());
    assert_eq!(
        track.and_then(|t| t.devices.first()?.params.get(&ParamId(1)).copied()),
        Some(0.82)
    );

    reduce_intent(
        &mut state,
        StudioIntent::ToggleDeviceBypass {
            track_id: TrackId(11),
            device_id: DeviceId(101),
        },
    )
    .expect("ToggleDeviceBypass must succeed");
    #[cfg(feature = "tonalang")]
    assert!(state.code_text.contains("bypass: true"));

    reduce_intent(
        &mut state,
        StudioIntent::RemoveDevice {
            track_id: TrackId(11),
            device_id: DeviceId(101),
        },
    )
    .expect("RemoveDevice must succeed");
    #[cfg(feature = "tonalang")]
    assert!(
        !state.code_text.contains(".lpf("),
        "RemoveDevice must remove canonical .lpf( from code_text, got:\n{}",
        state.code_text
    );
}

#[test]
fn draft_code_text_allows_rename_insert_device_and_set_param() {
    let mut state = StudioState::new();
    state.code_text = String::from(
        r#"// Initial project draft
fn main() { return; }
"#,
    );

    reduce_intent(
        &mut state,
        StudioIntent::AddTrack {
            name: String::from("Acid Synth"),
            track_type: String::from("synth"),
        },
    )
    .expect("AddTrack must succeed");
    reduce_intent(
        &mut state,
        StudioIntent::RenameTrack {
            track_id: TrackId(11),
            name: String::from("303 Acid Lead"),
        },
    )
    .expect("RenameTrack must succeed");
    reduce_intent(
        &mut state,
        StudioIntent::InsertDevice {
            track_id: TrackId(11),
            device_id: Some(DeviceId(101)),
            device_type: String::from("filter"),
            slot_index: 0,
        },
    )
    .expect("InsertDevice must succeed");
    reduce_intent(
        &mut state,
        StudioIntent::SetDeviceParam {
            track_id: TrackId(11),
            device_id: DeviceId(101),
            param_id: ParamId(1),
            value: 0.82,
        },
    )
    .expect("SetDeviceParam must succeed");
    let track = state.find_track(TrackId(11));
    assert!(track.is_some());
    assert_eq!(
        track.and_then(|t| t.devices.first()?.params.get(&ParamId(1)).copied()),
        Some(0.82)
    );
}

#[test]
fn slot0_generator_toggle_device_bypass_roundtrips_paren_and_brace_constructors() {
    let mut state = StudioState::new();
    state.code_text = String::from(
        r#"bpm: 122
keys = ElectricPiano { tine: 0.55, decay: 1.1s }.reverb(room: 0.4)
lead = PolySynth(waveform: #saw, cutoff: 1800hz)
#intro 2bars {
    keys [C4 E4 G4 B4]
    lead [C3 _ G3 _]
}
"#,
    );
    let lens = tonalang::lens::extract_document_lens(&state.code_text);
    crate::sync_state_with_document_lens(&mut state, &lens);

    let keys_id = state
        .tracks
        .iter()
        .find(|t| t.name == "keys")
        .expect("keys track")
        .id;
    let keys_gen_id = state
        .find_track(keys_id)
        .and_then(|t| t.devices.first().map(|d| d.id))
        .expect("keys slot 0 generator");

    reduce_intent(
        &mut state,
        StudioIntent::ToggleDeviceBypass {
            track_id: keys_id,
            device_id: keys_gen_id,
        },
    )
    .expect("bypass brace-body slot 0 generator");
    assert!(
        state.code_text.contains(
            "keys = ElectricPiano { tine: 0.55, decay: 1.1s, bypass: true }.reverb(room: 0.4)"
        ),
        "brace-body constructor must preserve braces when bypassed: {}",
        state.code_text
    );
    let bypassed_lens = tonalang::lens::extract_document_lens(&state.code_text);
    crate::sync_state_with_document_lens(&mut state, &bypassed_lens);
    assert!(
        state
            .find_track(keys_id)
            .and_then(|t| t.devices.first())
            .is_some_and(|d| d.bypassed),
        "code_sync must hydrate slot 0 generator bypassed = true"
    );

    reduce_intent(
        &mut state,
        StudioIntent::ToggleDeviceBypass {
            track_id: keys_id,
            device_id: keys_gen_id,
        },
    )
    .expect("un-bypass brace-body slot 0 generator");
    assert!(
        state
            .code_text
            .contains("keys = ElectricPiano { tine: 0.55, decay: 1.1s }.reverb(room: 0.4)"),
        "un-bypassing must strip bypass: true while keeping braces: {}",
        state.code_text
    );
    let active_lens = tonalang::lens::extract_document_lens(&state.code_text);
    crate::sync_state_with_document_lens(&mut state, &active_lens);
    assert!(
        state
            .find_track(keys_id)
            .and_then(|t| t.devices.first())
            .is_some_and(|d| !d.bypassed),
        "code_sync must hydrate slot 0 generator bypassed = false"
    );
}
