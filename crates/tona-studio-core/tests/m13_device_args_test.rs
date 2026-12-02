//! M13.3 integration tests: `SetDeviceParam` / `ResetDeviceParam` address device parameters by
//! registry name and set, insert or remove that argument on the owning call (SPEC §8.2, §19
//! "Turn a knob"). Parameter ids are derived from `tonalang::lens::module_param_schema`, so
//! the tests follow the engine registry instead of hardcoding indices.

#![cfg(feature = "tonalang")]

extern crate alloc;

use tona_studio_core::StudioCore;
use tona_studio_protocol::{
    ids::{DeviceId, ParamId, TrackId},
    intent::StudioIntent,
};
use tonalang::{
    compile,
    formatter::format_script,
    lens::{
        ArgValue, ModuleParamKind, ParamValueUnit, find_module_param, module_param_schema,
        reset_device_arg, set_device_arg,
    },
    runtime::AudioRuntime,
    types::constants::SEVERITY_ERROR,
};

/// Sample rate of the offline renders.
const RENDER_SAMPLE_RATE: f32 = 44_100.0;
/// Length of each offline render.
const RENDER_SECS: f32 = 1.0;
/// Minimum RMS a render must reach to count as audible.
const AUDIBLE_RMS: f32 = 1e-4;
/// Minimum relative RMS change that counts as an audible parameter change.
const MIN_RELATIVE_RMS_CHANGE: f32 = 0.05;

const KICK_SOURCE: &str = r#"bpm: 120

kick = Drum(#kick, punch: 0.85)
"#;
const LEAD_SOURCE: &str = r#"bpm: 120

lead = Saw().lpf(1.2khz)
"#;

fn studio_with_code(code: &str) -> StudioCore {
    assert_eq!(format_script(code), code, "fixture must be canonical");
    let mut core = StudioCore::with_state(tona_studio_core::StudioState::new());
    core.apply_intent(StudioIntent::EditCodeText {
        new_text: code.to_string(),
    })
    .expect("EditCodeText succeeds");
    core
}

fn track_id(core: &StudioCore, name: &str) -> TrackId {
    core.state()
        .tracks
        .iter()
        .find(|track| track.name == name)
        .unwrap_or_else(|| panic!("track '{name}' synced from code"))
        .id
}

/// Id of the `occurrence`-th studio device on `track` whose type resolves to `module`.
fn device_id(core: &StudioCore, track: TrackId, module: &str, occurrence: usize) -> DeviceId {
    let canonical = tonalang::audio_engine_bridge::resolve_canonical_module(module);
    core.state()
        .find_track(track)
        .expect("track exists")
        .devices
        .iter()
        .filter(|device| {
            tonalang::audio_engine_bridge::resolve_canonical_module(&device.device_type)
                == canonical
        })
        .nth(occurrence)
        .unwrap_or_else(|| panic!("device {occurrence} of '{module}' on track"))
        .id
}

/// 1-based registry id of `param` on `module`.
fn param_id(module: &str, param: &str) -> ParamId {
    let schema = module_param_schema(module).expect("registered module");
    let index = schema
        .iter()
        .position(|entry| entry.name == param)
        .unwrap_or_else(|| panic!("'{param}' in {module} schema: {schema:?}"));
    ParamId(u16::try_from(index + 1).expect("small schema"))
}

fn assert_valid(code: &str) {
    let result = compile(code);
    let errors: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|diag| diag.severity.as_str() == SEVERITY_ERROR)
        .collect();
    assert!(errors.is_empty(), "compile errors {errors:?} in\n{code}");
    assert_eq!(format_script(code), code, "edit must stay canonical");
}

#[test]
fn decay_knob_inserts_decay_without_touching_punch_and_reset_removes_it() {
    let mut core = studio_with_code(KICK_SOURCE);
    let kick = track_id(&core, "kick");
    let drum = device_id(&core, kick, "Drum", 0);
    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: kick,
        device_id: drum,
        param_id: param_id("Drum", "decay"),
        value: 0.3,
    })
    .expect("SetDeviceParam decay");
    assert_eq!(
        core.state().code_text,
        r#"bpm: 120

kick = Drum(#kick, punch: 0.85, decay: 0.3)
"#
    );
    assert_valid(&core.state().code_text);

    core.apply_intent(StudioIntent::ResetDeviceParam {
        track_id: kick,
        device_id: drum,
        param_id: param_id("Drum", "decay"),
    })
    .expect("ResetDeviceParam decay");
    assert_eq!(core.state().code_text, KICK_SOURCE);
}

#[test]
fn knob_on_bare_constructor_inserts_the_argument() {
    let source = r#"bpm: 120

hat = Drum(#hat_closed)
"#;
    let mut core = studio_with_code(source);
    let hat = track_id(&core, "hat");
    let drum = device_id(&core, hat, "Drum", 0);
    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: hat,
        device_id: drum,
        param_id: param_id("Drum", "tone"),
        value: 0.6,
    })
    .expect("SetDeviceParam tone");
    assert_eq!(
        core.state().code_text,
        r#"bpm: 120

hat = Drum(#hat_closed, tone: 0.6)
"#
    );
}

#[test]
fn positional_cutoff_is_updated_in_place() {
    let mut core = studio_with_code(LEAD_SOURCE);
    let lead = track_id(&core, "lead");
    let lpf = device_id(&core, lead, "lpf", 0);
    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: lead,
        device_id: lpf,
        param_id: param_id("lpf", "cutoff"),
        value: 900.0,
    })
    .expect("SetDeviceParam cutoff");
    assert_eq!(
        core.state().code_text,
        r#"bpm: 120

lead = Saw().lpf(900hz)
"#
    );
    assert_valid(&core.state().code_text);
}

#[test]
fn bool_switch_parameter_writes_true() {
    let schema = module_param_schema("Synth").expect("Synth registered");
    let switch = schema
        .iter()
        .find(|entry| matches!(entry.kind, ModuleParamKind::Bool { .. }))
        .expect("Synth declares an integer 0..1 switch");
    let source = r#"bpm: 120

pad = Synth()
"#;
    let mut core = studio_with_code(source);
    let pad = track_id(&core, "pad");
    let synth = device_id(&core, pad, "Synth", 0);
    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: pad,
        device_id: synth,
        param_id: param_id("Synth", &switch.name),
        value: 1.0,
    })
    .expect("SetDeviceParam switch");
    assert_eq!(
        core.state().code_text,
        format!(
            r#"bpm: 120

pad = Synth({}: true)
"#,
            switch.name
        )
    );
    assert_valid(&core.state().code_text);
}

#[test]
fn enum_tag_argument_is_written_on_lpf() {
    let edit = set_device_arg(
        LEAD_SOURCE,
        "lead",
        1,
        "type",
        &ArgValue::Tag("ladder".into()),
    )
    .expect("set type tag");
    assert_eq!(
        edit.new_source,
        r#"bpm: 120

lead = Saw().lpf(1.2khz, type: #ladder)
"#
    );
    assert_valid(&edit.new_source);
    let reset = reset_device_arg(&edit.new_source, "lead", 1, "type").expect("reset type");
    assert_eq!(reset.new_source, LEAD_SOURCE);
}

#[test]
fn legacy_config_block_constructor_is_edited() {
    let source = r#"bpm: 120

kick = DrumMachine { type: #kick, punch: 0.9 }
"#;
    let mut core = studio_with_code(source);
    let kick = track_id(&core, "kick");
    let drum = device_id(&core, kick, "DrumMachine", 0);
    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: kick,
        device_id: drum,
        param_id: param_id("DrumMachine", "decay"),
        value: 0.25,
    })
    .expect("SetDeviceParam decay on config block");
    assert_eq!(
        core.state().code_text,
        r#"bpm: 120

kick = DrumMachine { type: #kick, punch: 0.9, decay: 0.25 }
"#
    );
}

#[test]
fn second_device_of_same_type_is_addressed() {
    let source = r#"bpm: 120

keys = Saw()
    .eq(low: -2db)
    .eq(high: 1db)
    .reverb(0.35)
"#;
    let mut core = studio_with_code(source);
    let keys = track_id(&core, "keys");
    let second_eq = device_id(&core, keys, "eq", 1);
    let high = find_module_param("eq", "high")
        .expect("eq registered")
        .expect("eq declares a `high` parameter or alias");
    let ModuleParamKind::Number(number) = high.kind else {
        panic!("eq high is numeric: {high:?}");
    };
    assert_eq!(number.unit, ParamValueUnit::Decibels);
    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: keys,
        device_id: second_eq,
        param_id: param_id("eq", &high.name),
        value: 4.0,
    })
    .expect("SetDeviceParam on second eq");
    assert_eq!(
        core.state().code_text,
        r#"bpm: 120

keys = Saw()
    .eq(low: -2db)
    .eq(high: 4db)
    .reverb(0.35)
"#
    );
}

fn render_rms(code: &str) -> f32 {
    let result = compile(code);
    let graph = result.graph.expect("graph compiles");
    let mut runtime = AudioRuntime::new(RENDER_SAMPLE_RATE);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(RENDER_SECS);
    let energy: f32 = left.iter().chain(right.iter()).map(|s| s * s).sum();
    let count = (left.len() + right.len()).max(1) as f32;
    (energy / count).sqrt()
}

#[test]
fn rendered_pcm_changes_after_knob_edit() {
    let source = r#"bpm: 120

lead = Saw().lpf(8khz)

#beat 1bar {
    lead [C3 C3 C3 C3]
}
"#;
    let mut core = studio_with_code(source);
    let lead = track_id(&core, "lead");
    let lpf = device_id(&core, lead, "lpf", 0);
    let before = render_rms(&core.state().code_text);
    core.apply_intent(StudioIntent::SetDeviceParam {
        track_id: lead,
        device_id: lpf,
        param_id: param_id("lpf", "cutoff"),
        value: 120.0,
    })
    .expect("SetDeviceParam cutoff");
    assert!(core.state().code_text.contains(".lpf(120hz)"));
    let after = render_rms(&core.state().code_text);
    assert!(before > AUDIBLE_RMS, "source render is audible: {before}");
    let relative_change = (before - after).abs() / before;
    assert!(
        relative_change > MIN_RELATIVE_RMS_CHANGE,
        "closing the filter changes the PCM (before {before}, after {after})"
    );
}
