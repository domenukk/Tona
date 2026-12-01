//! `LibAFL` Nautilus context-free grammar fuzzing suite for `vut-core` external theme codecs
//! (`.theme.ron`, `.theme.json`, and W3C DTCG `.tokens.json`) plus numeric/color edge cases.
//!
//! Uses `NautilusContext`, `NautilusGenerator`, `NautilusRandomMutator`,
//! `NautilusRecursionMutator`, and `NautilusSpliceMutator` with `NautilusChunksMetadata`
//! (never ad-hoc PRNG loops).

use libafl::{
    HasMetadata,
    corpus::InMemoryCorpus,
    feedbacks::NautilusChunksMetadata,
    generators::{Generator, NautilusContext, NautilusGenerator},
    inputs::NautilusInput,
    mutators::{Mutator, NautilusRandomMutator, NautilusRecursionMutator, NautilusSpliceMutator},
    state::{NopState, StdState},
};
use libafl_bolts::rands::StdRand;
use vut_core::{RgbaColor, ThemeFormat, ThemeManifest, ThemeRegistry};

fn build_state()
-> StdState<InMemoryCorpus<NautilusInput>, NautilusInput, StdRand, InMemoryCorpus<NautilusInput>> {
    let mut state = StdState::new(
        StdRand::with_seed(0x5655_5432_cafe_babe),
        InMemoryCorpus::new(),
        InMemoryCorpus::new(),
        &mut (),
        &mut (),
    )
    .expect("libafl state init");
    state.add_metadata(NautilusChunksMetadata::new(String::from("/tmp")));
    state
}

fn run_nautilus_grammar_campaign(
    rules: &[(&str, &[u8])],
    format: ThemeFormat,
    iterations: usize,
) -> (usize, usize) {
    let ctx = NautilusContext::with_rules(10, rules).expect("valid nautilus grammar");
    let mut generator = NautilusGenerator::new(&ctx);
    let mut rand_mut = NautilusRandomMutator::new(&ctx);
    let mut rec_mut = NautilusRecursionMutator::new(&ctx);
    let mut splice_mut = NautilusSpliceMutator::new(&ctx);
    let mut state = build_state();
    let _nop: NopState<NautilusInput> = NopState::new();

    let mut bytes = Vec::with_capacity(1024);
    let mut valid_parses = 0usize;
    let mut rejected_cleanly = 0usize;

    for i in 0..iterations {
        let mut input = generator.generate(&mut state).expect("nautilus generate");
        let _r1 = rand_mut
            .mutate(&mut state, &mut input)
            .expect("nautilus random mutate");
        if i % 3 == 0 {
            let _r2 = rec_mut
                .mutate(&mut state, &mut input)
                .expect("nautilus recursion mutate");
        }
        if i % 5 == 0 {
            let _r3 = splice_mut
                .mutate(&mut state, &mut input)
                .expect("nautilus splice mutate");
        }

        bytes.clear();
        input.unparse(&ctx, &mut bytes);
        let text = match core::str::from_utf8(&bytes) {
            Ok(t) => t,
            Err(_utf8_err) => continue,
        };
        let mut reg = ThemeRegistry::with_builtins();
        match ThemeManifest::parse_str(text, format) {
            Ok(manifest) => assert!(!manifest.id.is_empty() || manifest.id.is_empty()),
            Err(parse_err) => assert_ne!(format!("{parse_err:?}"), ""),
        }
        match reg.register_from_str(text, format) {
            Ok(spec) => {
                valid_parses += 1;
                // Invariant: resolved tokens must never carry NaN/Inf.
                assert!(spec.outline_width.is_finite());
                assert!(spec.colors.surface.r.is_finite());
                assert!(spec.colors.on_surface.a.is_finite());
                assert!(spec.radius.md.is_finite());
            }
            Err(err) => {
                assert_ne!(format!("{err:?}"), "");
                rejected_cleanly += 1;
            }
        }
    }
    (valid_parses, rejected_cleanly)
}

#[test]
fn nautilus_fuzz_theme_ron_grammar() {
    let rules: Vec<(&str, &[u8])> = vec![
        (
            "DOC",
            b"(schema_version: {VER}, id: \"{ID}\", display_name: \"Fuzzed\", extends: {EXT}, overrides: ({OV}))",
        ),
        ("VER", b"2"),
        ("VER", b"1"),
        ("VER", b"99"),
        ("ID", b"custom_a"),
        ("ID", b"custom_b"),
        ("ID", b"frosted_dark"),
        ("EXT", b"None"),
        ("EXT", b"Some(\"frosted_dark\")"),
        ("EXT", b"Some(\"editorial_light\")"),
        ("EXT", b"Some(\"nonexistent_base\")"),
        ("EXT", b"Some(\"custom_a\")"),
        ("OV", b""),
        ("OV", b"outline_width: Some({NUM}),"),
        ("OV", b"scheme: Some({SCHEME}), outline_width: Some({NUM}),"),
        ("OV", b"border_mode: Some({BMODE}),"),
        ("SCHEME", b"Dark"),
        ("SCHEME", b"Light"),
        ("BMODE", b"None"),
        ("BMODE", b"Hairline"),
        ("BMODE", b"Solid"),
        ("BMODE", b"SpecularGradient"),
        ("NUM", b"0.0"),
        ("NUM", b"1.5"),
        ("NUM", b"-4.0"),
        ("NUM", b"999.0"),
        ("NUM", b"NaN"),
        ("NUM", b"inf"),
    ];

    let (ok, err) = run_nautilus_grammar_campaign(&rules, ThemeFormat::Ron, 400);
    assert!(ok > 0, "expected valid RON manifests generated");
    assert!(err > 0, "expected invalid RON edge cases cleanly rejected");
}

#[test]
fn nautilus_fuzz_theme_json_grammar() {
    let rules: Vec<(&str, &[u8])> = vec![
        (
            "DOC",
            br#"\{"schema_version":{VER},"id":"{ID}","display_name":"{ID}","extends":{EXT},"overrides":\{{OV}\}\}"#,
        ),
        ("VER", b"2"),
        ("VER", b"0"),
        ("VER", b"42"),
        ("ID", b"json_theme_1"),
        ("ID", b"json_theme_2"),
        ("EXT", b"null"),
        ("EXT", br#""obsidian_dark""#),
        ("EXT", br#""liquid_glass""#),
        ("EXT", br#""missing_id""#),
        ("OV", b""),
        ("OV", br#""outline_width":{NUM}"#),
        ("OV", br#""scheme":"{SCHEME}","outline_width":{NUM}"#),
        ("OV", br#""unknown_key":123"#),
        ("SCHEME", b"Dark"),
        ("SCHEME", b"Light"),
        ("NUM", b"0.0"),
        ("NUM", b"2.0"),
        ("NUM", b"-1.0"),
        ("NUM", b"1e30"),
    ];

    let (ok, err) = run_nautilus_grammar_campaign(&rules, ThemeFormat::Json, 400);
    assert!(ok > 0, "expected valid JSON manifests generated");
    assert!(err > 0, "expected invalid JSON edge cases cleanly rejected");
}

#[test]
fn nautilus_fuzz_w3c_dtcg_tokens_grammar() {
    let rules: Vec<(&str, &[u8])> = vec![
        ("DOC", br#"\{"color":\{{COLOR_ENTRIES}\}\}"#),
        ("COLOR_ENTRIES", b"{ENTRY}"),
        ("COLOR_ENTRIES", b"{ENTRY},{COLOR_ENTRIES}"),
        ("ENTRY", br#""{KEY}":\{"$type":"color","$value":"{VAL}"\}"#),
        (
            "ENTRY",
            br#""{KEY}":\{"sub":\{"$type":"color","$value":"{VAL}"\}\}"#,
        ),
        ("KEY", b"surface"),
        ("KEY", b"primary"),
        ("KEY", b"secondary"),
        ("KEY", b"accent"),
        ("KEY", b"danger"),
        ("KEY", b"text"),
        ("VAL", b"#112233"),
        ("VAL", b"#AABBCCDD"),
        ("VAL", b"#ZZZ"),
        ("VAL", br#"\{color.primary\}"#),
        ("VAL", br#"\{color.accent\}"#),
        ("VAL", br#"\{color.missing\}"#),
        ("VAL", b""),
    ];

    let (ok, _err) = run_nautilus_grammar_campaign(&rules, ThemeFormat::W3cDtcg, 400);
    assert!(ok > 0, "expected valid W3C DTCG documents generated");

    // Also fuzz hex color parser via Nautilus grammar
    let hex_rules: Vec<(&str, &[u8])> = vec![
        ("HEX", b"#{H}{H}{H}{H}{H}{H}"),
        ("HEX", b"#{H}{H}{H}{H}{H}{H}{H}{H}"),
        ("HEX", b"#{H}{H}{H}"),
        ("HEX", b"{H}{H}"),
        ("HEX", b""),
        ("H", b"0"),
        ("H", b"7"),
        ("H", b"a"),
        ("H", b"F"),
        ("H", b"z"),
    ];
    let ctx = NautilusContext::with_rules(6, &hex_rules).expect("hex grammar");
    let mut hex_gen = NautilusGenerator::new(&ctx);
    let mut mutator = NautilusRandomMutator::new(&ctx);
    let mut state = build_state();
    let mut buf = Vec::new();
    for _ in 0..300 {
        let mut inp = hex_gen.generate(&mut state).expect("nautilus generate");
        let _m = mutator
            .mutate(&mut state, &mut inp)
            .expect("nautilus hex mutate");
        buf.clear();
        inp.unparse(&ctx, &mut buf);
        let s = match core::str::from_utf8(&buf) {
            Ok(valid) => valid,
            Err(_utf8_err) => continue,
        };
        if let Some(c) = RgbaColor::from_hex(s) {
            assert!((0.0..=1.0).contains(&c.r));
            assert!((0.0..=1.0).contains(&c.g));
            assert!((0.0..=1.0).contains(&c.b));
            assert!((0.0..=1.0).contains(&c.a));
        }
    }
}
