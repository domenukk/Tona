//! `vibe fmt` named-value colon spacing (SPEC §18 rule 6: named arguments are `key: value`).
//!
//! The formatter used to leave `bpm:   150`, `bpm:150` and `decay:    200ms` untouched, so
//! `tona-fmt --check` and the corpus `format_script(src) == src` gate accepted them.

use tonalang::format_script;

const CANONICAL_SCRIPT: &str = "bpm: 120
root: C2
scale: #minor

kick = Drum(#kick, decay: 200ms, tone: 0.4)
lead = Synth(waveform: #saw, cutoff: 900hz)

#a 1bar {
    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]
    lead [C3:2 _:2  Eb3@0.8:4  <C3 Eb3 G3>@0.7:2beats]
}

song {
    #a
}
";

fn assert_formats_to_canonical(noisy: &str) {
    assert_ne!(
        noisy, CANONICAL_SCRIPT,
        "fixture must differ from canonical"
    );
    let formatted = format_script(noisy);
    assert_eq!(formatted, CANONICAL_SCRIPT);
}

#[test]
fn canonical_script_is_a_fixed_point() {
    assert_eq!(format_script(CANONICAL_SCRIPT), CANONICAL_SCRIPT);
}

#[test]
fn header_setting_with_extra_spaces_after_colon_is_collapsed() {
    assert_formats_to_canonical(&CANONICAL_SCRIPT.replace("bpm: 120", "bpm:   120"));
    assert_formats_to_canonical(&CANONICAL_SCRIPT.replace("scale: #minor", "scale:    #minor"));
}

#[test]
fn header_setting_without_space_after_colon_gains_one() {
    assert_formats_to_canonical(&CANONICAL_SCRIPT.replace("bpm: 120", "bpm:120"));
    assert_formats_to_canonical(&CANONICAL_SCRIPT.replace("root: C2", "root:C2"));
}

#[test]
fn named_argument_colon_spacing_is_normalized() {
    assert_formats_to_canonical(&CANONICAL_SCRIPT.replace("decay: 200ms", "decay:    200ms"));
    assert_formats_to_canonical(&CANONICAL_SCRIPT.replace("tone: 0.4", "tone:0.4"));
    assert_formats_to_canonical(&CANONICAL_SCRIPT.replace("waveform: #saw", "waveform:#saw"));
}

#[test]
fn step_lengths_strings_and_comments_keep_their_colons() {
    let script = "bpm: 120

// note:   keep   this:spacing
kick = Drum(#kick)
clip = Sample(\"la:  la:la.wav\", gain: 0.5)

#a 1bar {
    kick [x:2 _:2 x _  x _ _ _  x _ _ _  x _ _ _]
}

song {
    #a
}
";
    let formatted = format_script(script);
    assert!(
        formatted.contains("// note:   keep   this:spacing"),
        "{formatted}"
    );
    assert!(formatted.contains("\"la:  la:la.wav\""), "{formatted}");
    assert!(formatted.contains("[x:2 _:2  x _"), "{formatted}");
    assert_eq!(format_script(&formatted), formatted);
}
