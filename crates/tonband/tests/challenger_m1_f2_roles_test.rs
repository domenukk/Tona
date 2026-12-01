//! CHALLENGER M1 — independent empirical verification of F2 (shared role->level
//! helper), exercised at the ENGINE level (from outside `tonalang`) to prove
//! `tonband::dsp::roles` is a reusable engine citizen.

use tonband::dsp::roles::{
    GAIN_ARP, GAIN_BASS, GAIN_DEFAULT, GAIN_HATS, GAIN_KICK, GAIN_LEAD, GAIN_PAD, GAIN_PERC,
    GAIN_SNARE, GAIN_SUB, InstrumentRole, role_default_gain, role_from_name,
};

const ALL_ROLES: [InstrumentRole; 10] = [
    InstrumentRole::Kick,
    InstrumentRole::Sub,
    InstrumentRole::Bass,
    InstrumentRole::Snare,
    InstrumentRole::Lead,
    InstrumentRole::Arp,
    InstrumentRole::Pad,
    InstrumentRole::Hats,
    InstrumentRole::Perc,
    InstrumentRole::Other,
];

#[test]
fn f2_all_documented_aliases_map_correctly() {
    let cases: &[(&str, InstrumentRole)] = &[
        ("kick", InstrumentRole::Kick),
        ("bd", InstrumentRole::Kick),
        ("sub", InstrumentRole::Sub),
        ("subbass", InstrumentRole::Sub),
        ("sub_bass", InstrumentRole::Sub),
        ("bass", InstrumentRole::Bass),
        ("acid", InstrumentRole::Bass),
        ("bassline", InstrumentRole::Bass),
        ("reese", InstrumentRole::Bass),
        ("snare", InstrumentRole::Snare),
        ("sd", InstrumentRole::Snare),
        ("clap", InstrumentRole::Snare),
        ("cp", InstrumentRole::Snare),
        ("lead", InstrumentRole::Lead),
        ("synth", InstrumentRole::Lead),
        ("melody", InstrumentRole::Lead),
        ("pluck", InstrumentRole::Lead),
        ("arp", InstrumentRole::Arp),
        ("arpeggio", InstrumentRole::Arp),
        ("pad", InstrumentRole::Pad),
        ("dub", InstrumentRole::Pad),
        ("chords", InstrumentRole::Pad),
        ("poly", InstrumentRole::Pad),
        ("chord", InstrumentRole::Pad),
        ("pads", InstrumentRole::Pad),
        ("keys", InstrumentRole::Pad),
        ("hats", InstrumentRole::Hats),
        ("hat", InstrumentRole::Hats),
        ("hh", InstrumentRole::Hats),
        ("hihat", InstrumentRole::Hats),
        ("oh", InstrumentRole::Hats),
        ("ch", InstrumentRole::Hats),
        ("shaker", InstrumentRole::Hats),
        ("closed_hat", InstrumentRole::Hats),
        ("open_hat", InstrumentRole::Hats),
        ("perc", InstrumentRole::Perc),
        ("rim", InstrumentRole::Perc),
        ("tom", InstrumentRole::Perc),
        ("conga", InstrumentRole::Perc),
        ("bongo", InstrumentRole::Perc),
        ("cowbell", InstrumentRole::Perc),
        ("tamb", InstrumentRole::Perc),
        ("tambourine", InstrumentRole::Perc),
        ("ride", InstrumentRole::Perc),
        ("crash", InstrumentRole::Perc),
        ("cymbal", InstrumentRole::Perc),
    ];
    for (name, want) in cases {
        assert_eq!(role_from_name(name), *want, "alias {name:?}");
    }
}

#[test]
fn f2_case_insensitivity() {
    assert_eq!(role_from_name("KICK"), InstrumentRole::Kick);
    assert_eq!(role_from_name("Kick"), InstrumentRole::Kick);
    assert_eq!(role_from_name("kIcK"), InstrumentRole::Kick);
    assert_eq!(role_from_name("Hh"), InstrumentRole::Hats);
    assert_eq!(role_from_name("SubBass"), InstrumentRole::Sub);
    assert_eq!(role_from_name("SUB_BASS"), InstrumentRole::Sub);
    assert_eq!(role_from_name("SNARE"), InstrumentRole::Snare);
    assert_eq!(
        role_from_name("ClosedHat".to_lowercase().as_str()),
        InstrumentRole::Other
    ); // no such alias
    assert_eq!(role_from_name("CLOSED_HAT"), InstrumentRole::Hats);
}

#[test]
fn f2_whitespace_and_hash_trimming() {
    // The specifically-flagged regression case.
    assert_eq!(role_from_name("  #pad  "), InstrumentRole::Pad);
    assert_eq!(role_from_name("  kick "), InstrumentRole::Kick);
    assert_eq!(role_from_name("#lead"), InstrumentRole::Lead);
    assert_eq!(role_from_name("\tkick\n"), InstrumentRole::Kick);
    // Multiple leading '#' are all stripped.
    assert_eq!(role_from_name("##pad"), InstrumentRole::Pad);
    // '#' followed by whitespace then name.
    assert_eq!(role_from_name("# kick"), InstrumentRole::Kick);
    assert_eq!(role_from_name("  #  bass  "), InstrumentRole::Bass);
}

#[test]
fn f2_unknown_maps_to_other() {
    for name in [
        "wobble",
        "",
        "   ",
        "#",
        "##",
        "kick1",
        "1kick",
        "123",
        "!!!",
        "unknown_drum",
    ] {
        assert_eq!(role_from_name(name), InstrumentRole::Other, "name {name:?}");
    }
}

#[test]
fn f2_default_gain_table_exact() {
    assert_eq!(role_default_gain(InstrumentRole::Kick), GAIN_KICK);
    assert_eq!(role_default_gain(InstrumentRole::Sub), GAIN_SUB);
    assert_eq!(role_default_gain(InstrumentRole::Bass), GAIN_BASS);
    assert_eq!(role_default_gain(InstrumentRole::Snare), GAIN_SNARE);
    assert_eq!(role_default_gain(InstrumentRole::Lead), GAIN_LEAD);
    assert_eq!(role_default_gain(InstrumentRole::Arp), GAIN_ARP);
    assert_eq!(role_default_gain(InstrumentRole::Pad), GAIN_PAD);
    assert_eq!(role_default_gain(InstrumentRole::Hats), GAIN_HATS);
    assert_eq!(role_default_gain(InstrumentRole::Perc), GAIN_PERC);
    assert_eq!(role_default_gain(InstrumentRole::Other), GAIN_DEFAULT);
    // Documented literal values (independent of the const aliases).
    assert_eq!(role_default_gain(InstrumentRole::Kick), 1.00);
    assert_eq!(role_default_gain(InstrumentRole::Sub), 0.60);
    assert_eq!(role_default_gain(InstrumentRole::Bass), 0.55);
    assert_eq!(role_default_gain(InstrumentRole::Snare), 0.85);
    assert_eq!(role_default_gain(InstrumentRole::Lead), 0.92);
    assert_eq!(role_default_gain(InstrumentRole::Arp), 0.75);
    assert_eq!(role_default_gain(InstrumentRole::Pad), 0.52);
    assert_eq!(role_default_gain(InstrumentRole::Hats), 0.85);
    assert_eq!(role_default_gain(InstrumentRole::Perc), 0.62);
    assert_eq!(role_default_gain(InstrumentRole::Other), 0.75);
}

#[test]
fn f2_invariants() {
    let g = role_default_gain;
    // Low end descends: kick >= sub >= bass.
    assert!(g(InstrumentRole::Kick) >= g(InstrumentRole::Sub));
    assert!(g(InstrumentRole::Sub) >= g(InstrumentRole::Bass));
    // Leads clearly present above pads.
    assert!(g(InstrumentRole::Lead) > g(InstrumentRole::Pad));
    // Kick is unity reference.
    assert_eq!(g(InstrumentRole::Kick), 1.0);
    // All in (0, 1].
    for role in ALL_ROLES {
        let v = g(role);
        assert!(v > 0.0 && v <= 1.0, "gain {v} for {role:?} out of (0,1]");
    }
}

#[test]
fn f2_default_is_other() {
    assert_eq!(InstrumentRole::default(), InstrumentRole::Other);
    assert_eq!(role_default_gain(InstrumentRole::default()), GAIN_DEFAULT);
}
