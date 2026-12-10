//! Integration tests verifying `FM_FACTORY_PRESETS` parity across `tonband`, `tonalang`, and
//! Tondaw's `fm_factory_presets.dart`, plus brand-free naming and zero-error `TonaLang` compilation.

use std::{fs, path::PathBuf};

use audio_engine::modules::fm::{FM_FACTORY_PRESETS, FmPresetCategory};
use tonalang::{compile, lens::presets::get_factory_device_presets};

const FORBIDDEN_BRANDS: &[&str] = &[
    "dx7",
    "dx-7",
    "yamaha",
    "roland",
    "korg",
    "moog",
    "prophet",
    "juno",
    "rhodes",
    "wurlitzer",
    "oberheim",
    "casio",
];

#[test]
fn fm_factory_presets_compile_cleanly_in_tonalang_and_are_brand_free() {
    let from_lens = get_factory_device_presets("Fm");
    let from_alias = get_factory_device_presets("fmsynth");
    assert_eq!(from_lens.len(), FM_FACTORY_PRESETS.len());
    assert_eq!(from_lens, from_alias);

    for cat in FmPresetCategory::ALL {
        assert!(
            from_lens.iter().any(|p| p.category == cat.label()),
            "missing FM preset category {}",
            cat.label()
        );
    }

    for preset in &from_lens {
        let lower_name = preset.name.to_ascii_lowercase();
        let lower_desc = preset
            .description
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        for brand in FORBIDDEN_BRANDS {
            assert!(
                !lower_name.contains(brand) && !lower_desc.contains(brand),
                "FM preset '{}' contains forbidden brand '{brand}'",
                preset.name
            );
        }
        assert!(
            !preset.args.contains("resonance:"),
            "FM preset '{}' must use canonical `res:` arg, got: {}",
            preset.name,
            preset.args
        );

        let src = format!("bpm: 120\nvoice = Fm({})\nvoice > out\n", preset.args);
        let compiled = compile(&src);
        assert!(
            compiled.graph.is_some() && compiled.diagnostics.is_empty(),
            "FM preset '{}' failed to compile cleanly in TonaLang: {:?}\nSource:\n{src}",
            preset.name,
            compiled.diagnostics
        );
    }
}

#[test]
fn tondaw_dart_fm_factory_presets_match_rust_ssot_exactly() {
    let dart_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("workspace root")
        .join("tona/lib/src/features/studio/fm_factory_presets.dart");
    let dart_src = fs::read_to_string(&dart_path)
        .unwrap_or_else(|e| panic!("failed reading {}: {e}", dart_path.display()));

    let mut dart_rows = Vec::new();
    for line in dart_src.lines() {
        let trimmed = line.trim();
        if let Some(inner) = trimmed
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix("',"))
        {
            dart_rows.push(inner.to_string());
        }
    }

    let expected_rows: Vec<String> = FM_FACTORY_PRESETS
        .iter()
        .map(|p| {
            format!(
                "{}|{}|{}|{}",
                p.name,
                p.to_tonalang_args(),
                p.description,
                p.category.label()
            )
        })
        .collect();

    assert_eq!(
        dart_rows, expected_rows,
        "tona/lib/src/features/studio/fm_factory_presets.dart drifted from Rust FM_FACTORY_PRESETS"
    );
}
