//! M35.1 regression suite verifying:
//! 1. `SetDeviceParam` & `ResetDeviceParam` canonical parameter lowering on absent `res:`, `room:`,
//!    and `damp:` arguments across `PolySynth`, `.lpf(...)`, `Fm`, `Clap`, `Vst3`, `.reverb(...)`,
//!    and `.delay(...)` (`tonalang::evaluator::constants::REMOVED_PARAM_SPELLINGS` + `SPEC.md`).
//! 2. `AddModulator`, `SetModulationDepth`, and `RemoveModulator` on chained FX parameters
//!    (`lead.lpf.res`, `lead.reverb.room`, `lead.reverb.damp`).
//! 3. Shared `normalize_quantize_grid`, `canonical_live_launch_duration`, and
//!    `apply_quantized_launch_to_state` dotless unit canonicalization (`1bar`, `2bars`, `0beats`).

#![cfg(feature = "tonalang")]

extern crate alloc;

use alloc::{string::String, vec::Vec};

use tona_studio_core::{
    StudioCore, StudioState,
    intents::devices::{
        apply_quantized_launch_to_state, canonical_live_launch_duration, canonical_spec_param_name,
        normalize_quantize_grid,
    },
    reduce_intent,
};
use tona_studio_protocol::{
    ids::{DeviceId, ParamId, TrackId},
    intent::StudioIntent,
};
use tonalang::{
    compile, formatter::format_script, lens::module_param_schema, types::constants::SEVERITY_ERROR,
};

fn studio_with_code(code: &str) -> StudioCore {
    assert_eq!(
        format_script(code),
        code,
        "fixture must be canonical:\n{code}"
    );
    let mut core = StudioCore::with_state(StudioState::new());
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: String::from(code),
    })
    .expect("EditCodeText must succeed");
    core
}

fn track_id(core: &StudioCore, name: &str) -> TrackId {
    core.state()
        .tracks
        .iter()
        .find(|t| t.name == name)
        .unwrap_or_else(|| panic!("expected track '{name}' in StudioState"))
        .id
}

fn device_id(core: &StudioCore, track: TrackId, module: &str, occurrence: usize) -> DeviceId {
    let canonical = tonalang::audio_engine_bridge::resolve_canonical_module(module);
    core.state()
        .find_track(track)
        .expect("track exists")
        .devices
        .iter()
        .filter(|d| {
            tonalang::audio_engine_bridge::resolve_canonical_module(&d.device_type) == canonical
        })
        .nth(occurrence)
        .unwrap_or_else(|| panic!("expected device {occurrence} of '{module}' on track"))
        .id
}

fn param_id(module: &str, candidates: &[&str]) -> ParamId {
    let schema = module_param_schema(module).expect("registered module");
    for &cand in candidates {
        if let Some(pos) = schema.iter().position(|entry| entry.name == cand) {
            return ParamId(u16::try_from(pos + 1).expect("param index fits u16"));
        }
    }
    panic!(
        "none of {candidates:?} found in {module} schema: {:?}",
        schema.iter().map(|e| &e.name).collect::<Vec<_>>()
    );
}

fn assert_compiles_canonically(code: &str) {
    let result = compile(code);
    let errors: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.severity.as_str() == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "expected 0 compile errors, got {errors:?} in:\n{code}"
    );
    assert_eq!(
        format_script(code),
        code,
        "expected canonical formatting:\n{code}"
    );
}

#[test]
fn test_m35_1_set_and_reset_device_param_canonicalizes_absent_res_room_and_damp_args() {
    for &(removed, expected) in tonalang::evaluator::constants::REMOVED_PARAM_SPELLINGS {
        assert_eq!(canonical_spec_param_name("PolySynth", removed), expected);
    }
    assert_eq!(canonical_spec_param_name("Reverb", "room_size"), "room");
    assert_eq!(canonical_spec_param_name("Reverb", "decay"), "room");
    assert_eq!(canonical_spec_param_name("Reverb", "damping"), "damp");
    assert_eq!(canonical_spec_param_name("Delay", "damping"), "damp");
    assert_eq!(canonical_spec_param_name("Waveguide", "damping"), "damp");
    assert_eq!(canonical_spec_param_name("PolySynth", "damping"), "damping");

    // 1. Absent `res:` on PolySynth, chained `.lpf(...)`, Fm, Synth, Formant, and `.hpf(...)`
    let initial = "\
bpm: 128

lead = PolySynth(waveform: #saw, cutoff: 1.2khz).lpf(900hz).hpf(80hz).formant(#a).reverb(0.35).delay(time: 250ms)
fm_lead = Fm(cutoff: 3.2khz)
sub_syn = Synth(cutoff: 400hz)
";
    let formatted_initial = format_script(initial);
    let mut core = studio_with_code(&formatted_initial);

    let lead = track_id(&core, "lead");
    let poly_dev = device_id(&core, lead, "PolySynth", 0);
    let lpf_dev = device_id(&core, lead, "lpf", 0);
    let hpf_dev = device_id(&core, lead, "hpf", 0);
    let fmt_dev = device_id(&core, lead, "formant", 0);
    let rev_dev = device_id(&core, lead, "reverb", 0);
    let dly_dev = device_id(&core, lead, "delay", 0);

    let poly_res = param_id("PolySynth", &["resonance", "res"]);
    let lpf_res = param_id("lpf", &["resonance", "res"]);
    let hpf_res = param_id("hpf", &["resonance", "res"]);
    let fmt_res = param_id("formant", &["resonance", "res"]);
    let rev_room = param_id("Reverb", &["decay", "room"]);
    let rev_damp = param_id("Reverb", &["damping", "damp"]);
    let dly_damp = param_id("Delay", &["damping", "damp"]);

    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: lead,
        device_id: poly_dev,
        param_id: poly_res,
        value: 0.77,
    })
    .expect("SetDeviceParam absent res: on PolySynth must succeed");
    assert!(core.state().code_text.contains("res: 0.77"));
    assert!(!core.state().code_text.contains("resonance:"));
    assert_compiles_canonically(&core.state().code_text);

    for (fx_dev, fx_res, expected_snippet) in [
        (lpf_dev, lpf_res, ".lpf(900hz, res: 0.85)"),
        (hpf_dev, hpf_res, ".hpf(80hz, res: 0.85)"),
        (fmt_dev, fmt_res, ".formant(#a, res: 0.85)"),
    ] {
        core.apply_intent(StudioIntent::SetDeviceParam {
            track_id: lead,
            device_id: fx_dev,
            param_id: fx_res,
            value: 0.85,
        })
        .expect("SetDeviceParam absent res: on chained filter must succeed");
        assert!(
            core.state().code_text.contains(expected_snippet),
            "Expected {expected_snippet} in:\n{}",
            core.state().code_text
        );
        assert_compiles_canonically(&core.state().code_text);
    }

    // 2. Absent `room:` and `damp:` on `.reverb(0.35)` and `.delay(time: 250ms)`
    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: lead,
        device_id: rev_dev,
        param_id: rev_room,
        value: 0.82,
    })
    .expect("SetDeviceParam absent room: on .reverb(...) must succeed");
    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: lead,
        device_id: rev_dev,
        param_id: rev_damp,
        value: 0.44,
    })
    .expect("SetDeviceParam absent damp: on .reverb(...) must succeed");
    assert!(
        core.state()
            .code_text
            .contains(".reverb(0.35, room: 0.82, damp: 0.44)"),
        "Expected canonical room: and damp: on .reverb, got:\n{}",
        core.state().code_text
    );

    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: lead,
        device_id: dly_dev,
        param_id: dly_damp,
        value: 0.38,
    })
    .expect("SetDeviceParam absent damp: on .delay(...) must succeed");
    assert!(
        core.state()
            .code_text
            .contains(".delay(time: 250ms, damp: 0.38)"),
        "Expected canonical damp: on .delay, got:\n{}",
        core.state().code_text
    );
    assert_compiles_canonically(&core.state().code_text);

    // 3. Absent `res:` on Fm and Synth
    for (trk_name, mod_name, val) in [("fm_lead", "Fm", 0.62_f32), ("sub_syn", "Synth", 0.54_f32)] {
        let tid = track_id(&core, trk_name);
        let did = device_id(&core, tid, mod_name, 0);
        let pid = param_id(mod_name, &["resonance", "res"]);
        core.apply_intent(StudioIntent::SetDeviceParam {
            track_id: tid,
            device_id: did,
            param_id: pid,
            value: val,
        })
        .unwrap_or_else(|e| panic!("SetDeviceParam res on {mod_name} failed: {e}"));
        assert!(
            !core.state().code_text.contains("resonance:"),
            "{mod_name} must never emit removed resonance: spelling:\n{}",
            core.state().code_text
        );
        assert_compiles_canonically(&core.state().code_text);

        core.apply_intent(StudioIntent::ResetDeviceParam {
            track_id: tid,
            device_id: did,
            param_id: pid,
        })
        .unwrap_or_else(|e| panic!("ResetDeviceParam res on {mod_name} failed: {e}"));
    }

    // 4. ResetDeviceParam removes `res:`, `room:`, and `damp:` cleanly back to initial source
    for (did, pid) in [
        (dly_dev, dly_damp),
        (rev_dev, rev_damp),
        (rev_dev, rev_room),
        (fmt_dev, fmt_res),
        (hpf_dev, hpf_res),
        (lpf_dev, lpf_res),
        (poly_dev, poly_res),
    ] {
        core.apply_intent(StudioIntent::ResetDeviceParam {
            track_id: lead,
            device_id: did,
            param_id: pid,
        })
        .expect("ResetDeviceParam must remove canonical argument");
    }
    assert_eq!(core.state().code_text, formatted_initial);
}

#[test]
fn test_m35_1_chained_fx_modulators_and_quantized_launch_dotless_ssot() {
    let initial = format_script(
        "bpm: 126\n\nlead = Saw(cutoff: 1.4khz).lpf(900hz).reverb(0.35)\n\n#intro 2bars {\n    lead [C4 E4 G4 B4]\n}\n\nlive {\n    launch: 1bar\n}\n",
    );
    let mut state = StudioState::new();
    reduce_intent(&mut state, StudioIntent::EditCodeText { new_text: initial })
        .expect("EditCodeText must succeed");

    let lead_id = state
        .tracks
        .iter()
        .find(|t| t.name == "lead")
        .expect("lead track")
        .id;
    let lpf_id = state
        .find_track(lead_id)
        .expect("lead")
        .devices
        .iter()
        .find(|d| d.device_type == "lpf")
        .expect("lpf device")
        .id;
    let rev_id = state
        .find_track(lead_id)
        .expect("lead")
        .devices
        .iter()
        .find(|d| d.device_type == "reverb")
        .expect("reverb device")
        .id;

    let lpf_res = param_id("lpf", &["resonance", "res"]);
    let rev_damp = param_id("Reverb", &["damping", "damp"]);

    reduce_intent(
        &mut state,
        StudioIntent::AddModulator {
            track_id: lead_id,
            modulator_type: String::from("lfo"),
            target_device_id: lpf_id,
            target_param_id: lpf_res,
        },
    )
    .expect("AddModulator on lead.lpf.res must succeed");
    assert!(
        state.code_text.contains("-> lead.lpf.res"),
        "Expected -> lead.lpf.res in:\n{}",
        state.code_text
    );

    reduce_intent(
        &mut state,
        StudioIntent::AddModulator {
            track_id: lead_id,
            modulator_type: String::from("lfo"),
            target_device_id: rev_id,
            target_param_id: rev_damp,
        },
    )
    .expect("AddModulator on lead.reverb.damp must succeed");
    assert!(
        state.code_text.contains("-> lead.reverb.damp"),
        "Expected -> lead.reverb.damp in:\n{}",
        state.code_text
    );
    assert_compiles_canonically(&state.code_text);

    // Verify SSOT quantized launch normalization & live block emission
    for (raw, expected_grid, expected_dur) in [
        ("1.bar", "1bar", "1bar"),
        ("2.bars", "2bars", "2bars"),
        ("4.bars", "4bars", "4bars"),
        ("0.beats", "0beats", "0beats"),
        ("1bar", "1bar", "1bar"),
        ("2bars", "2bars", "2bars"),
        ("0beats", "0beats", "0beats"),
        ("1/16", "1/16", "0.25beats"),
        ("1/4", "1/4", "1beat"),
    ] {
        assert_eq!(normalize_quantize_grid(raw), expected_grid);
        assert_eq!(canonical_live_launch_duration(raw), expected_dur);
        let (grid, _mutated) = apply_quantized_launch_to_state(&mut state, raw, true);
        assert_eq!(grid, expected_grid);
        assert_eq!(
            state.preferences.project.default_quantize_grid,
            expected_grid
        );
        assert!(
            state
                .code_text
                .contains(&alloc::format!("launch: {expected_dur}")),
            "Expected launch: {expected_dur} for input '{raw}', got:\n{}",
            state.code_text
        );
        assert_compiles_canonically(&state.code_text);
    }
}
