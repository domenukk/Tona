use super::*;
use crate::{compile, types::constants::SEVERITY_ERROR as ERROR};

fn assert_compiles(source: &str) {
    let result = compile(source);
    let errors: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|diag| diag.severity.as_str() == ERROR)
        .collect();
    assert!(errors.is_empty(), "compile errors: {errors:?}\n{source}");
}

const KICK: &str = r#"bpm: 120

kick = Drum(#kick, punch: 0.85)
"#;
const LEAD: &str = r#"bpm: 120

lead = Saw(cutoff: 2khz).lpf(1.2khz, res: 0.4)
"#;

#[test]
fn inserts_absent_named_arg_without_touching_others() {
    assert_compiles(KICK);
    let value = ArgValue::Number {
        value: 220.0,
        unit: ParamValueUnit::Milliseconds,
    };
    let edit = set_device_arg(KICK, "kick", 0, "decay", &value).expect("insert decay");
    assert_eq!(
        edit.new_source,
        r#"bpm: 120

kick = Drum(#kick, punch: 0.85, decay: 220ms)
"#
    );
}

#[test]
fn reset_removes_named_arg() {
    let source = r#"bpm: 120

kick = Drum(#kick, punch: 0.85, decay: 220ms)
"#;
    let edit = reset_device_arg(source, "kick", 0, "decay").expect("reset decay");
    assert_eq!(edit.new_source, KICK);
    let edit = reset_device_arg(KICK, "kick", 0, "punch").expect("reset punch");
    assert_eq!(
        edit.new_source,
        r#"bpm: 120

kick = Drum(#kick)
"#
    );
    assert_eq!(
        reset_device_arg(KICK, "kick", 0, "decay"),
        Err(DeviceArgError::ArgumentAbsent {
            param: String::from("decay")
        })
    );
}

#[test]
fn updates_positional_cutoff_in_place() {
    let value = ArgValue::Number {
        value: 900.0,
        unit: ParamValueUnit::Hertz,
    };
    let edit = set_device_arg(LEAD, "lead", 1, "cutoff", &value).expect("set cutoff");
    assert_eq!(
        edit.new_source,
        r#"bpm: 120

lead = Saw(cutoff: 2khz).lpf(900hz, res: 0.4)
"#
    );
}

#[test]
fn updates_aliased_named_arg() {
    let value = ArgValue::Number {
        value: 0.7,
        unit: ParamValueUnit::Plain,
    };
    let edit = set_device_arg(LEAD, "lead", 1, "resonance", &value).expect("set res");
    assert_eq!(
        edit.new_source,
        r#"bpm: 120

lead = Saw(cutoff: 2khz).lpf(1.2khz, res: 0.7)
"#
    );
}

#[test]
fn writes_tag_and_bool_values() {
    let tagged =
        set_device_arg(LEAD, "lead", 1, "type", &ArgValue::Tag("ladder".into())).expect("set type");
    assert_eq!(
        tagged.new_source,
        r#"bpm: 120

lead = Saw(cutoff: 2khz).lpf(1.2khz, res: 0.4, type: #ladder)
"#
    );
    let bypassed =
        set_device_arg(LEAD, "lead", 1, "bypass", &ArgValue::Bool(true)).expect("set bypass");
    assert_eq!(
        bypassed.new_source,
        r#"bpm: 120

lead = Saw(cutoff: 2khz).lpf(1.2khz, res: 0.4, bypass: true)
"#
    );
}

#[test]
fn edits_legacy_config_block() {
    let source = r#"bpm: 120

kick = DrumMachine { type: #kick, punch: 0.9 }
"#;
    let value = ArgValue::Number {
        value: 0.5,
        unit: ParamValueUnit::Plain,
    };
    let inserted = set_device_arg(source, "kick", 0, "tone", &value).expect("insert tone");
    assert_eq!(
        inserted.new_source,
        r#"bpm: 120

kick = DrumMachine { type: #kick, punch: 0.9, tone: 0.5 }
"#
    );
    let removed = reset_device_arg(&inserted.new_source, "kick", 0, "punch").expect("reset");
    assert_eq!(
        removed.new_source,
        r#"bpm: 120

kick = DrumMachine { type: #kick, tone: 0.5 }
"#
    );
}

#[test]
fn addresses_second_device_of_same_type() {
    let source = r#"bpm: 120

keys = Saw()
    .eq(low: -2db)
    .eq(high: 1db)
    .reverb(0.35)
"#;
    let value = ArgValue::Number {
        value: 4.0,
        unit: ParamValueUnit::Decibels,
    };
    let edit = set_device_arg(source, "keys", 2, "high", &value).expect("set second eq");
    assert_eq!(
        edit.new_source,
        r#"bpm: 120

keys = Saw()
    .eq(low: -2db)
    .eq(high: 4db)
    .reverb(0.35)
"#
    );
}

#[test]
fn canonical_number_spelling() {
    let cases = [
        (1200.0, ParamValueUnit::Hertz, "1.2khz"),
        (440.0, ParamValueUnit::Hertz, "440hz"),
        (1500.0, ParamValueUnit::Milliseconds, "1.5s"),
        (0.25, ParamValueUnit::Seconds, "250ms"),
        (-3.0, ParamValueUnit::Decibels, "-3db"),
        (1.0, ParamValueUnit::Semitones, "1semitone"),
        (0.500_000_02, ParamValueUnit::Plain, "0.5"),
    ];
    for (value, unit, expected) in cases {
        let written = format_arg_value(&ArgValue::Number { value, unit }).expect("format");
        assert_eq!(written, expected);
    }
    assert!(format_arg_value(&ArgValue::Tag("bad tag".into())).is_err());
    assert!(format_arg_value(&ArgValue::Path("a\"b".into())).is_err());
}

#[test]
fn rejects_unknown_slot_and_track() {
    let value = ArgValue::Bool(true);
    assert_eq!(
        set_device_arg(KICK, "kick", 3, "bypass", &value),
        Err(DeviceArgError::SlotOutOfRange { slot: 3, slots: 1 })
    );
    assert!(matches!(
        set_device_arg(KICK, "snare", 0, "bypass", &value),
        Err(DeviceArgError::TrackNotFound(_))
    ));
}

#[test]
fn lists_calls_with_canonical_modules() {
    let calls = list_device_calls(LEAD, "lead").expect("calls");
    let modules: Vec<_> = calls.iter().map(|c| c.canonical_module.as_str()).collect();
    assert_eq!(
        modules,
        [
            resolve_canonical_module("Saw"),
            resolve_canonical_module("lpf")
        ]
    );
    assert_eq!(calls[1].callee, "lpf");
}

#[test]
fn edits_device_arg_when_unrelated_draft_line_has_compile_error() {
    let source = r#"// Initial project draft
fn main() { return; }
t_303_acid_lead = PolySynth(waveform: #saw).lpf()
"#;
    let value = ArgValue::Number {
        value: 0.82,
        unit: ParamValueUnit::Hertz,
    };
    let edit = set_device_arg(source, "t_303_acid_lead", 1, "cutoff", &value)
        .expect("set cutoff on draft script");
    assert!(
        edit.new_source
            .contains("t_303_acid_lead = PolySynth(waveform: #saw).lpf(cutoff: 0.82hz)")
    );
}

#[test]
fn set_device_arg_on_clap_and_vst3_preserves_plugin_path() {
    let source = r#"bpm: 120

tonarack_vst3 = Vst3("TonaRack.vst3", cutoff: 1.8khz, res: 0.4)
tonarack_clap = Clap("TonaRack.clap")
"#;
    let cutoff_val = ArgValue::Number {
        value: 2400.0,
        unit: ParamValueUnit::Hertz,
    };
    let edit1 =
        set_device_arg(source, "tonarack_vst3", 0, "cutoff", &cutoff_val).expect("update cutoff");
    assert_eq!(
        edit1.new_source,
        r#"bpm: 120

tonarack_vst3 = Vst3("TonaRack.vst3", cutoff: 2.4khz, res: 0.4)
tonarack_clap = Clap("TonaRack.clap")
"#
    );
    let edit2 = set_device_arg(&edit1.new_source, "tonarack_clap", 0, "cutoff", &cutoff_val)
        .expect("insert cutoff on Clap");
    assert_eq!(
        edit2.new_source,
        r#"bpm: 120

tonarack_vst3 = Vst3("TonaRack.vst3", cutoff: 2.4khz, res: 0.4)
tonarack_clap = Clap("TonaRack.clap", cutoff: 2.4khz)
"#
    );
}

#[test]
fn transitions_between_three_and_four_args_keep_canonical_struct_style() {
    let three_args = r#"bpm: 120

kick = Drum(#kick, punch: 0.85, decay: 220ms)
"#;
    assert_eq!(format_script(three_args), three_args);

    // 3 -> 4 args expands to struct-style with trailing comma.
    let four = set_device_arg(
        three_args,
        "kick",
        0,
        "tone",
        &ArgValue::Number {
            value: 0.45,
            unit: ParamValueUnit::Plain,
        },
    )
    .expect("insert 4th arg tone");
    let expected_four = r#"bpm: 120

kick = Drum(
    #kick,
    punch: 0.85,
    decay: 220ms,
    tone: 0.45,
)
"#;
    assert_eq!(four.new_source, expected_four);
    assert_eq!(format_script(&four.new_source), four.new_source);
    assert_compiles(&four.new_source);

    // 4 -> 5 args inserts cleanly into struct-style call with trailing comma.
    let five = set_device_arg(
        &four.new_source,
        "kick",
        0,
        "gain",
        &ArgValue::Number {
            value: 0.9,
            unit: ParamValueUnit::Plain,
        },
    )
    .expect("insert 5th arg gain");
    let expected_five = r#"bpm: 120

kick = Drum(
    #kick,
    punch: 0.85,
    decay: 220ms,
    tone: 0.45,
    gain: 0.9,
)
"#;
    assert_eq!(five.new_source, expected_five);
    assert_eq!(format_script(&five.new_source), five.new_source);

    // Update existing arg inside struct-style call preserves struct-style.
    let updated = set_device_arg(
        &five.new_source,
        "kick",
        0,
        "decay",
        &ArgValue::Number {
            value: 300.0,
            unit: ParamValueUnit::Milliseconds,
        },
    )
    .expect("update decay inside struct-style call");
    assert!(updated.new_source.contains("    decay: 300ms,\n"));
    assert_eq!(format_script(&updated.new_source), updated.new_source);

    // 5 -> 4 -> 3 resets collapse cleanly back to single-line inline form.
    let back_four = reset_device_arg(&five.new_source, "kick", 0, "gain").expect("reset gain");
    assert_eq!(back_four.new_source, expected_four);
    let back_three =
        reset_device_arg(&back_four.new_source, "kick", 0, "tone").expect("reset tone");
    assert_eq!(back_three.new_source, three_args);
    assert_eq!(format_script(&back_three.new_source), back_three.new_source);

    // Chained device 3 -> 4 splits chain and formats chained call struct-style at 8-space args.
    let chain_three = r#"bpm: 120

lead = Saw(cutoff: 2khz).lpf(1.2khz, res: 0.4, type: #ladder)
"#;
    assert_eq!(format_script(chain_three), chain_three);
    let chain_four = set_device_arg(
        chain_three,
        "lead",
        1,
        "drive",
        &ArgValue::Number {
            value: 1.5,
            unit: ParamValueUnit::Plain,
        },
    )
    .expect("insert 4th arg on chained .lpf");
    let expected_chain_four = r#"bpm: 120

lead = Saw(cutoff: 2khz)
    .lpf(
        1.2khz,
        res: 0.4,
        type: #ladder,
        drive: 1.5,
    )
"#;
    assert_eq!(chain_four.new_source, expected_chain_four);
    assert_eq!(format_script(&chain_four.new_source), chain_four.new_source);
    assert_compiles(&chain_four.new_source);

    let chain_back =
        reset_device_arg(&chain_four.new_source, "lead", 1, "drive").expect("reset drive");
    assert_eq!(format_script(&chain_back.new_source), chain_back.new_source);
    assert_compiles(&chain_back.new_source);
}
