//! Integration tests for `ML.67`:
//! 1. Zero-warning `DEFAULT_INITIAL_SCRIPT` & `AppConstants.defaultStarterScript` (`clap [x(3, 8)]`),
//! 2. Accurate descriptions on `microtonal_19edo_chillhop`, `punch_in_circus`, and `midnight_cellar_nu_jazz`,
//! 3. Canonical zero-warning `VstFallbackEngine` codegen in `remote_vst/fallback.rs`, and
//! 4. `ParamEnum` SSOT in `extract_in_code_values` + `O(1)` `query_numeric_bounds` without `(desc.factory)()`.

use std::{fs, path::PathBuf};

use audio_engine::{
    graph::ParamEnum,
    modules::{delay::DelayMode, fm::FmAlgorithm, modal_synth::Material, reverb::ReverbMode},
};
use tonalang::{
    DEFAULT_INITIAL_SCRIPT, compile, format_script,
    lens::{
        InCodeTokenKind, extract_in_code_values,
        module_params::{ModuleParamKind, find_module_param},
    },
    lexer::Lexer,
    presets::get_presets,
    remote_vst::{PluginArchetype, VstFallbackEngine},
};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("tonalang manifest must sit two levels below repo root")
        .to_path_buf()
}

fn extract_dart_default_starter_script(dart_src: &str) -> &str {
    const MARKER: &str = "static const String defaultStarterScript = '''\n";
    let start_idx = dart_src
        .find(MARKER)
        .expect("app_constants.dart must define defaultStarterScript")
        + MARKER.len();
    let tail = &dart_src[start_idx..];
    let end_idx = tail
        .find("''';")
        .expect("defaultStarterScript triple-quoted literal must close with ''';");
    &tail[..end_idx]
}

#[test]
fn test_ml67_starter_script_canonical_euclid_zero_warnings_and_dart_parity() {
    assert!(
        DEFAULT_INITIAL_SCRIPT.contains("// Neon Arcade 1994"),
        "DEFAULT_INITIAL_SCRIPT must start with the Neon Arcade 1994 header"
    );
    assert!(
        DEFAULT_INITIAL_SCRIPT.contains("kick -> music_sc.sidechain"),
        "DEFAULT_INITIAL_SCRIPT must use canonical explicit inline sidechain routing"
    );
    assert!(
        !DEFAULT_INITIAL_SCRIPT.contains(".euclid("),
        "DEFAULT_INITIAL_SCRIPT must not use deprecated `.euclid(...)` calls"
    );

    let dart_path = repo_root().join("tona/lib/src/core/constants/app_constants.dart");
    let dart_src = fs::read_to_string(&dart_path).expect("read app_constants.dart");
    let dart_starter = extract_dart_default_starter_script(&dart_src);
    assert_eq!(
        dart_starter, DEFAULT_INITIAL_SCRIPT,
        "AppConstants.defaultStarterScript must match DEFAULT_INITIAL_SCRIPT byte-for-byte"
    );

    assert_eq!(
        format_script(DEFAULT_INITIAL_SCRIPT),
        DEFAULT_INITIAL_SCRIPT,
        "DEFAULT_INITIAL_SCRIPT must be format_script idempotent"
    );

    let res = compile(DEFAULT_INITIAL_SCRIPT);
    assert!(
        res.diagnostics.is_empty(),
        "DEFAULT_INITIAL_SCRIPT must compile with 0 errors and 0 warnings, got: {:?}",
        res.diagnostics
    );
    assert!(res.graph.is_some());

    for preset in get_presets() {
        let compiled = compile(&preset.code);
        assert!(
            compiled.diagnostics.is_empty(),
            "Preset '{}' emitted diagnostics: {:?}",
            preset.id,
            compiled.diagnostics
        );
    }
}

#[test]
fn test_ml67_preset_descriptions_accurately_match_tona_sources() {
    let presets = get_presets();

    let chillhop = presets
        .iter()
        .find(|p| p.id == "microtonal_19edo_chillhop")
        .expect("microtonal_19edo_chillhop preset");
    assert!(
        chillhop.description.contains("78 BPM") && chillhop.description.contains("Eb Dorian"),
        "chillhop description must state 78 BPM and Eb Dorian: {}",
        chillhop.description
    );
    assert!(
        !chillhop.description.contains("19-EDO"),
        "chillhop description must not falsely claim 19-EDO microtonal tuning: {}",
        chillhop.description
    );

    let circus = presets
        .iter()
        .find(|p| p.id == "punch_in_circus")
        .expect("punch_in_circus preset");
    assert!(
        circus.description.contains("126 BPM") && circus.description.contains("A Minor"),
        "punch_in_circus description must state 126 BPM and A Minor: {}",
        circus.description
    );
    for absent_fx in ["stutter", "tape_stop", "scratch", "sub_drop"] {
        assert!(
            !circus.description.contains(absent_fx),
            "punch_in_circus description must not claim absent punch-in FX `{absent_fx}`: {}",
            circus.description
        );
    }

    let vanguard = presets
        .iter()
        .find(|p| p.id == "midnight_cellar_nu_jazz")
        .expect("midnight_cellar_nu_jazz preset");
    assert!(
        vanguard.description.contains("110 BPM") && vanguard.description.contains("C Dorian"),
        "midnight_cellar_nu_jazz description must state exact 110 BPM and C Dorian: {}",
        vanguard.description
    );
    assert!(
        !vanguard.description.contains("114 BPM")
            && !vanguard.description.contains("hollow-body guitar"),
        "midnight_cellar_nu_jazz description must not state 114 BPM or absent acoustic instruments: {}",
        vanguard.description
    );
}

#[test]
fn test_ml67_remote_vst_fallback_generates_canonical_zero_warning_tona() {
    let engine = VstFallbackEngine::new();
    let serum_params = vec![
        (String::from("cutoff"), 1420.0),
        (String::from("resonance"), 0.65),
        (String::from("unison"), 0.90),
    ];
    let serum = engine.resolve("Serum", &serum_params);
    assert_eq!(serum.archetype, PluginArchetype::SubtractiveSynth);
    assert_eq!(
        serum.tona_fallback_code,
        "PolySynth(waveform: #saw, unison: 0.90, detune: 0.20).lpf(cutoff: 1420hz, res: 0.65)"
    );

    for plugin in [
        "Serum",
        "Dexed FM",
        "Kontakt Sampler",
        "FabFilter Pro-Q3",
        "ValhallaVintageVerb",
        "Teletronix LA-2A",
        "FabFilter Saturn",
        "GenericExternalProcessor",
    ] {
        let plan = engine.resolve(plugin, &serum_params);
        assert!(
            !plan.tona_fallback_code.contains('{') && !plan.tona_fallback_code.contains('>'),
            "Fallback for `{plugin}` must not use removed brace/pipe syntax: `{}`",
            plan.tona_fallback_code
        );
        let script = format!(
            r#"bpm: 120
inst = {}
"#,
            plan.tona_fallback_code
        );
        let res = compile(&script);
        assert!(
            res.diagnostics.is_empty() && res.graph.is_some(),
            "Fallback script for `{plugin}` (`{}`) must compile with 0 errors and 0 warnings, got: {:?}",
            plan.tona_fallback_code,
            res.diagnostics
        );
    }
}

#[test]
fn test_ml67_lens_extract_in_code_values_param_enum_ssot_and_o1_bounds() {
    // 1. Verify ModuleParamKind::Enum exposes enum_aliases from ParameterDefinition::enum_aliases
    let fm_algo = find_module_param("Fm", "algo")
        .expect("Fm module")
        .expect("Fm.algo param");
    match &fm_algo.kind {
        ModuleParamKind::Enum { tags, aliases, .. } => {
            assert!(tags.contains(&String::from("bell")));
            assert!(
                !aliases.is_empty(),
                "Fm.algo ModuleParamKind::Enum must expose enum_aliases"
            );
            assert!(fm_algo.kind.resolve_enum_tag_index("#organ").is_some());
            assert!(fm_algo.kind.resolve_enum_tag_index("#epiano").is_some());
        }
        other => panic!("Expected ModuleParamKind::Enum for Fm.algo, got {other:?}"),
    }

    // 2. Verify extract_in_code_values resolves exact ParamEnum tags across constructors and chains
    let src = "\
bpm: 120
fm_bell = Fm(algo: #bell)
modal   = ModalSynth(material: #metal)
rev     = Reverb(mode: #shimmer)
dly     = Delay(mode: #ping_pong)
zdf     = ZdfFilter(type: #svf_morph, drive: 6)
lead    = PolySynth(waveform: #saw, cutoff: 1400hz).reverb(mode: #plate).delay(mode: #tape)
";
    let tokens = Lexer::new(src).tokenize().expect("lex");
    let values = extract_in_code_values(src, &tokens);

    let expected_hash_tags =
        |tags: &[&str]| -> Vec<String> { tags.iter().map(|t| format!("#{t}")).collect() };

    let find_tag = |raw: &str| {
        values
            .iter()
            .find(|v| v.kind == InCodeTokenKind::SymbolTag && v.raw_text == raw)
            .unwrap_or_else(|| panic!("Missing SymbolTag lens for `{raw}` in {values:?}"))
    };

    let bell_lens = find_tag("#bell");
    assert_eq!(
        bell_lens.allowed_tags,
        expected_hash_tags(FmAlgorithm::CANONICAL_TAGS)
    );

    let metal_lens = find_tag("#metal");
    assert_eq!(
        metal_lens.allowed_tags,
        expected_hash_tags(Material::CANONICAL_TAGS)
    );

    let shimmer_lens = find_tag("#shimmer");
    assert_eq!(
        shimmer_lens.allowed_tags,
        expected_hash_tags(ReverbMode::CANONICAL_TAGS)
    );
    assert!(
        !shimmer_lens
            .allowed_tags
            .contains(&String::from("#overdrive")),
        "Reverb(mode: #shimmer) must not fall back to generic distortion tags: {:?}",
        shimmer_lens.allowed_tags
    );

    let ping_pong_lens = find_tag("#ping_pong");
    assert_eq!(
        ping_pong_lens.allowed_tags,
        expected_hash_tags(DelayMode::CANONICAL_TAGS)
    );
    assert!(
        !ping_pong_lens
            .allowed_tags
            .contains(&String::from("#overdrive"))
    );

    let svf_morph_lens = find_tag("#svf_morph");
    assert!(
        svf_morph_lens
            .allowed_tags
            .contains(&String::from("#svf_morph"))
    );
    assert!(
        svf_morph_lens
            .allowed_tags
            .contains(&String::from("#sallen_key_lp"))
    );
    assert!(
        !svf_morph_lens.allowed_tags.contains(&String::from("#kick")),
        "ZdfFilter(type: #svf_morph) must not fall back to drum voice tags: {:?}",
        svf_morph_lens.allowed_tags
    );

    // Chained method calls `.reverb(mode: #plate)` and `.delay(mode: #tape)` must also resolve their module enums
    let plate_lens = find_tag("#plate");
    assert_eq!(plate_lens.allowed_tags, shimmer_lens.allowed_tags);
    let tape_lens = find_tag("#tape");
    assert_eq!(tape_lens.allowed_tags, ping_pong_lens.allowed_tags);

    // 3. Verify O(1) registry numeric bounds lookup (ZdfFilter drive is 0..36 dB, not generic 0..4)
    let zdf_drive = values
        .iter()
        .find(|v| v.owner_id == "zdf" && v.param_name == "drive")
        .expect("zdf drive numeric lens");
    assert!(
        (zdf_drive.max_value - 36.0).abs() < 1e-6,
        "ZdfFilter.drive max_value should come from ParameterDefinition (36.0), got {}",
        zdf_drive.max_value
    );

    let scrub_src =
        fs::read_to_string(repo_root().join("crates/tonalang/src/lens/values/scrub_and_tags.rs"))
            .expect("read scrub_and_tags.rs");
    assert!(
        !scrub_src.contains("(desc.factory)()"),
        "scrub_and_tags.rs must not allocate GraphNodes via `(desc.factory)()`"
    );
}
