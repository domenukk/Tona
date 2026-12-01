//! Health checks for the embedded standard library: every unit parses cleanly, every catalogued
//! definition is documented and uniquely named, and catalog metadata is derived correctly.

use alloc::{string::String, vec::Vec};

use super::{StdlibEntryKind, StdlibGroup, StdlibUnit, catalog, parsed_units, units};

#[test]
fn every_unit_parses_without_errors() {
    assert!(
        !units().is_empty(),
        "the stdlib must embed at least one unit"
    );
    for parsed in parsed_units() {
        assert!(
            parsed.errors.is_empty(),
            "stdlib/{} has errors: {:?}",
            parsed.unit.path,
            parsed.errors
        );
        assert!(
            !parsed.program.body.is_empty(),
            "stdlib/{} defines nothing",
            parsed.unit.path
        );
    }
}

#[test]
fn units_are_sorted_by_path() {
    let paths: Vec<&str> = units().iter().map(|unit| unit.path).collect();
    let mut sorted = paths.clone();
    sorted.sort_unstable();
    assert_eq!(
        paths, sorted,
        "evaluation order must be the sorted library path order"
    );
}

#[test]
fn every_entry_is_documented() {
    for entry in catalog() {
        assert!(
            !entry.summary.is_empty(),
            "stdlib entry `{}` ({}/{}) needs a `///` doc comment",
            entry.name,
            entry.group.dir_name(),
            entry.topic
        );
    }
}

#[test]
fn entry_names_are_unique_case_insensitively() {
    let mut seen: Vec<(StdlibEntryKind, String)> = Vec::new();
    for entry in catalog() {
        let key = (entry.kind, entry.name.to_ascii_lowercase());
        assert!(
            !seen.contains(&key),
            "stdlib entry `{}` ({:?}) is defined twice (names are case-insensitive)",
            entry.name,
            entry.kind
        );
        seen.push(key);
    }
}

#[test]
fn catalog_covers_every_library_area() {
    let entries = catalog();
    for group in StdlibGroup::ALL {
        assert!(
            entries.iter().any(|entry| entry.group == group),
            "no catalog entries in library area {group:?}"
        );
    }
    for kind in [
        StdlibEntryKind::Instrument,
        StdlibEntryKind::FxChain,
        StdlibEntryKind::Kit,
        StdlibEntryKind::Pattern,
    ] {
        assert!(
            entries.iter().any(|entry| entry.kind == kind),
            "no catalog entries of kind {kind:?}"
        );
    }
}

#[test]
fn instruments_live_in_the_instruments_area_and_kits_in_kit_areas() {
    for entry in catalog() {
        match entry.kind {
            StdlibEntryKind::Instrument => assert_eq!(
                entry.group,
                StdlibGroup::Instruments,
                "instrument preset `{}` must live under stdlib/instruments/",
                entry.name
            ),
            StdlibEntryKind::Kit => assert!(
                matches!(entry.group, StdlibGroup::Drums | StdlibGroup::Kits),
                "kit macro `{}` must live under stdlib/drums/ or stdlib/kits/",
                entry.name
            ),
            StdlibEntryKind::FxChain | StdlibEntryKind::Pattern => {}
        }
    }
}

#[test]
fn group_matches_the_unit_directory_and_topic_the_file_stem() {
    for unit in units() {
        let (directory, _) = unit
            .path
            .split_once('/')
            .expect("every unit lives inside an area directory");
        assert_eq!(unit.group.dir_name(), directory, "unit {}", unit.path);
    }
    let unit = StdlibUnit {
        path: "instruments/strings.tona",
        group: StdlibGroup::Instruments,
        source: "",
    };
    assert_eq!(unit.topic(), "strings");
}

#[test]
fn doc_comments_and_aliases_reach_the_catalog() {
    let entries = catalog();
    let lofi = entries
        .iter()
        .find(|entry| entry.name == "lofi" && entry.kind == StdlibEntryKind::Kit)
        .expect("the lofi production kit must be catalogued");
    assert_eq!(lofi.kind, StdlibEntryKind::Kit);
    assert!(
        lofi.aliases.iter().any(|alias| alias == "boombap"),
        "aliases declared with `alias #lofi = …` must be attached: {:?}",
        lofi.aliases
    );
    assert!(
        !lofi.summary.starts_with("///"),
        "doc markers must be stripped"
    );
}

#[test]
fn stdlib_has_zero_brand_or_trademark_names() {
    const BANNED_BRAND_TOKENS: &[&str] = &[
        "moog",
        "roland",
        "yamaha",
        "korg",
        "arp2600",
        "cs80",
        "cs-80",
        "jupiter",
        "sh2000",
        "sh-2000",
        "dx7",
        "vcs3",
        "synthi",
        "eminent",
        "solina",
        "juno",
        "oberheim",
        "ob-x",
        "small_stone",
        "linndrum",
        "minipops",
        "rhodes",
        "wurlitzer",
        "wurli",
        "acid303",
        "tb-303",
        "tb303",
        "tr808",
        "tr-808",
        "tr909",
        "tr-909",
        "berghain",
        "autotune",
        "auto-tune",
    ];
    for unit in units() {
        let lower = unit.source.to_ascii_lowercase();
        for &banned in BANNED_BRAND_TOKENS {
            assert!(
                !lower.contains(banned),
                "stdlib/{} contains banned brand/hardware token `{banned}`",
                unit.path
            );
        }
    }
}
