//! ML.62 verification: `tonalang` bridge string-tag translation delegates to
//! `ParameterDefinition::resolve_enum_tag` as the single source of truth with zero
//! duplicated per-module match tables, and `examples/gothic_cathedral_bells_soundscape.tona`
//! compiles cleanly with symbolic `Fm { algo: #bell }` and `ModalSynth { material: #metal }`.

use std::{fs, path::Path};

use audio_engine::{
    graph::ParamFlags,
    modules::{
        chordifier::ChordType,
        cv_out::CvOutMode,
        delay::DelayMode,
        dj_mixer::CrossfaderCurve,
        envelope::EnvelopeLoopMode,
        fm::{FmAlgorithm, FmLfoDest, FmLfoShape},
        modal_synth::Material,
        multiband_comp::DynamicsMode,
        oversample::{OversampleFactor, OversampleMode},
        reverb::ReverbMode,
        saturation::SaturationMode,
        wavetable::WindowFunction,
    },
};
use hashbrown::HashMap;
use tonalang::{
    audio_engine_bridge::{
        compile_to_serialized_graph,
        instrument_params::{
            encode_envelope_loop_mode_id, encode_oversample_factor_id, encode_oversample_mode_id,
            encode_wavetable_window_id,
        },
        module_registry,
    },
    compile,
    lens::module_params::{ModuleParamKind, find_module_param},
    types::AudioNodeConfig,
};

fn translate_single_tag(module: &str, param: &str, tag: &str) -> HashMap<String, f32> {
    let mut params = HashMap::new();
    params.insert(param.to_string(), serde_json::json!(tag));
    let mut nodes = HashMap::new();
    nodes.insert(
        "probe".to_string(),
        AudioNodeConfig {
            id: "probe".to_string(),
            module_type: module.to_string(),
            params,
        },
    );
    let mut cg = compile("bpm: 120").graph.expect("base graph");
    cg.nodes = nodes;
    let (serialized, name_map) = compile_to_serialized_graph(&cg);
    let nid = name_map.get("probe").expect("probe node id");
    serialized
        .nodes
        .get(nid)
        .expect("serialized probe node")
        .parameters
        .clone()
}

#[test]
fn test_param_enum_ssot_roundtrip_and_zero_bridge_hardcoding() {
    let registry = module_registry();
    let mut total_enum_params = 0usize;
    let mut total_resolved_tags = 0usize;

    // 1. Every registered module parameter carrying `ParamFlags::IS_ENUM` must round-trip all
    //    `enum_labels` (`CANONICAL_TAGS`) and `enum_aliases` (`ALIASES`) through both
    //    `ParameterDefinition::resolve_enum_tag`, `compile_to_serialized_graph`, and `ModuleParamSchema`.
    for desc in registry.get_registered_modules() {
        let Some(node) = registry.create_node(desc.name) else {
            continue;
        };
        for p_def in node.parameters() {
            if !p_def.flags.contains(ParamFlags::IS_ENUM) {
                continue;
            }
            let Some(labels) = p_def.enum_labels.as_ref().filter(|l| !l.is_empty()) else {
                continue;
            };
            total_enum_params += 1;

            let cached_def = registry
                .get_parameter_definition(desc.name, &p_def.name)
                .unwrap_or_else(|| {
                    panic!(
                        "ModuleRegistry::get_parameter_definition missing `{}.{}`",
                        desc.name, p_def.name
                    )
                });

            for (idx, label) in labels.iter().enumerate() {
                let expected = idx as f32;
                let hash_tag = format!("#{}", label.trim_start_matches('#'));
                assert_eq!(
                    cached_def.resolve_enum_tag(&hash_tag),
                    Some(expected),
                    "resolve_enum_tag failed on canonical `{}.{}` tag `{hash_tag}`",
                    desc.name,
                    p_def.name
                );
                total_resolved_tags += 1;

                // Skip legacy non-ParamEnum label tables whose DSP indices remap via custom encoders.
                let rewrites_key = (matches!(desc.name, "PolySynth" | "Synth" | "Oscillator")
                    && p_def.name.contains("waveform"))
                    || (desc.name == "Lfo" && p_def.name == "shape")
                    || (desc.name == "DrumMachine" && p_def.name == "type")
                    || (desc.name == "Warp" && p_def.name == "warp_mode");
                if !rewrites_key {
                    let translated = translate_single_tag(desc.name, &p_def.name, &hash_tag);
                    assert_eq!(
                        translated.get(&p_def.name).copied(),
                        Some(expected),
                        "translate_node_parameters mismatch for `{}.{}` = `{hash_tag}`: got {translated:?}",
                        desc.name,
                        p_def.name
                    );
                }
            }

            for (alias, expected_idx) in &p_def.enum_aliases {
                let expected = *expected_idx as f32;
                let hash_alias = format!("#{alias}");
                assert_eq!(
                    cached_def.resolve_enum_tag(&hash_alias),
                    Some(expected),
                    "resolve_enum_tag failed on alias `{}.{}` `{hash_alias}`",
                    desc.name,
                    p_def.name
                );
                let translated = translate_single_tag(desc.name, &p_def.name, &hash_alias);
                assert_eq!(
                    translated.get(&p_def.name).copied(),
                    Some(expected),
                    "translate_node_parameters failed on alias `{}.{}` = `{hash_alias}`: got {translated:?}",
                    desc.name,
                    p_def.name
                );
                total_resolved_tags += 1;
            }

            if !p_def.flags.contains(ParamFlags::HIDDEN)
                && !p_def.flags.contains(ParamFlags::READONLY)
            {
                let schema = find_module_param(desc.name, &p_def.name)
                    .unwrap_or_else(|e| panic!("schema load failed for `{}`: {e}", desc.name))
                    .unwrap_or_else(|| {
                        panic!("find_module_param missing `{}.{}`", desc.name, p_def.name)
                    });
                match &schema.kind {
                    ModuleParamKind::Enum { tags, .. } => {
                        assert_eq!(
                            tags.len(),
                            labels.len(),
                            "ModuleParamSchema enum tag count mismatch on `{}.{}`",
                            desc.name,
                            p_def.name
                        );
                        for (idx, tag) in tags.iter().enumerate() {
                            assert_eq!(schema.kind.enum_tag_at(idx as f32), Some(tag.as_str()));
                        }
                    }
                    other => panic!(
                        "Expected ModuleParamKind::Enum for `{}.{}`, got {other:?}",
                        desc.name, p_def.name
                    ),
                }
            }
        }
    }
    assert!(
        total_enum_params >= 14 && total_resolved_tags >= 90,
        "Expected >= 14 enum parameters and >= 90 resolved canonical/alias tags, got params={total_enum_params}, tags={total_resolved_tags}"
    );

    // 2. End-to-end Tona compilation across all migrated `ParamEnum` modules, testing both
    //    canonical `#tag`s, enum aliases (`#organ`, `#epiano`, `#pad`, `#marimba`, `#fdn`, `#grain`,
    //    `#valve`, `#hanning`, `#loop_ahd`), and parameter aliases (`algorithm:`, `mat:`, `mode:`/`type:`, `chord_type:`).
    let script = r#"
bpm: 120
fm_bell = Fm(algo: #bell, lfo_shape: #saw, lfo_dest: #filter)
fm_add  = Fm(algo: #additive)
fm_org  = Fm(algorithm: #organ)
fm_ep   = Fm(algo: #epiano)
fm_pad  = Fm(algo: #pad)
modal_m = ModalSynth(material: #metal)
modal_w = ModalSynth(mat: #marimba)
wt_blk  = Wavetable(window: #blackman)
wt_han  = Wavetable(window: #hanning)
dly_spr = Delay(mode: #spring)
dly_grn = Delay(type: #grain)
rev_shm = Reverb(mode: #shimmer)
rev_fdn = Reverb(mode: #fdn)
sat_tub = Saturation(model: #tube)
sat_tap = Saturation(mode: #magnetic)
sat_vlv = Saturation(type: #valve)
mb_ott  = MultibandComp(mode: #ott)
mb_up   = MultibandComp(type: #upward)
mb_dee  = MultibandComp(mode: #de_esser)
djm     = DjMixer(curve: #cut)
chd_m7  = Chordifier(scheme: #maj7)
chd_mn7 = Chordifier(chord_type: #min7)
cv_voct = CvOut(channel: 1, mode: #v_oct)
cv_bip  = CvOut(channel: 2, mode: #bipolar)
env_ad  = Envelope(loop_mode: #ad)
env_ahd = Envelope(loop_mode: #loop_ahd)
zdf_fir = ZdfFilter(type: #svf_morph, oversample_mode: #linear_phase)

fm_bell > dly_spr > rev_shm > sat_tub > mb_ott > zdf_fir > out
#probe 1bar {
    fm_bell [C4:4 E4:4 G4:4 C5:4]
}
"#;
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "Expected 0 diagnostics compiling ParamEnum script, got: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let (serialized, name_map) = compile_to_serialized_graph(&graph);
    let node_param = |id: &str, key: &str| -> Option<f32> {
        let nid = name_map
            .get(id)
            .unwrap_or_else(|| panic!("missing node `{id}`"));
        serialized.nodes.get(nid)?.parameters.get(key).copied()
    };

    assert_eq!(
        node_param("fm_bell", "algo"),
        Some(FmAlgorithm::Bell as u8 as f32)
    );
    assert_eq!(
        node_param("fm_bell", "lfo_shape"),
        Some(FmLfoShape::Saw as u8 as f32)
    );
    assert_eq!(
        node_param("fm_bell", "lfo_dest"),
        Some(FmLfoDest::Filter as u8 as f32)
    );
    assert_eq!(
        node_param("fm_add", "algo"),
        Some(FmAlgorithm::Additive as u8 as f32)
    );
    assert_eq!(
        node_param("fm_org", "algo"),
        Some(FmAlgorithm::Additive as u8 as f32)
    );
    assert_eq!(
        node_param("fm_ep", "algo"),
        Some(FmAlgorithm::DualPair as u8 as f32)
    );
    assert_eq!(
        node_param("fm_pad", "algo"),
        Some(FmAlgorithm::Fanout as u8 as f32)
    );
    assert_eq!(
        node_param("modal_m", "material"),
        Some(Material::Metal as u8 as f32)
    );
    assert_eq!(
        node_param("modal_w", "material"),
        Some(Material::Wood as u8 as f32)
    );
    assert_eq!(
        node_param("wt_blk", "window"),
        Some(WindowFunction::Blackman as u8 as f32)
    );
    assert_eq!(
        node_param("wt_han", "window"),
        Some(WindowFunction::Hann as u8 as f32)
    );
    assert_eq!(
        node_param("dly_spr", "mode"),
        Some(DelayMode::Spring as u8 as f32)
    );
    assert_eq!(
        node_param("dly_grn", "mode"),
        Some(DelayMode::Granular as u8 as f32)
    );
    assert_eq!(
        node_param("rev_shm", "mode"),
        Some(ReverbMode::Shimmer as u8 as f32)
    );
    assert_eq!(
        node_param("rev_fdn", "mode"),
        Some(ReverbMode::Fdn as u8 as f32)
    );
    assert_eq!(
        node_param("sat_tub", "model"),
        Some(SaturationMode::Tube as u8 as f32)
    );
    assert_eq!(
        node_param("sat_tap", "model"),
        Some(SaturationMode::Tape as u8 as f32)
    );
    assert_eq!(
        node_param("sat_vlv", "model"),
        Some(SaturationMode::Tube as u8 as f32)
    );
    assert_eq!(
        node_param("mb_ott", "mode"),
        Some(DynamicsMode::Ott as u8 as f32)
    );
    assert_eq!(
        node_param("mb_up", "mode"),
        Some(DynamicsMode::UpwardCompressor as u8 as f32)
    );
    assert_eq!(
        node_param("mb_dee", "mode"),
        Some(DynamicsMode::DeEsser as u8 as f32)
    );
    assert_eq!(
        node_param("djm", "curve"),
        Some(CrossfaderCurve::Cut as u8 as f32)
    );
    assert_eq!(
        node_param("chd_m7", "scheme"),
        Some(ChordType::Maj7 as u8 as f32)
    );
    assert_eq!(
        node_param("chd_mn7", "scheme"),
        Some(ChordType::Min7 as u8 as f32)
    );
    assert_eq!(
        node_param("cv_voct", "mode"),
        Some(CvOutMode::FrequencyToVoltOct as u8 as f32)
    );
    assert_eq!(
        node_param("cv_bip", "mode"),
        Some(CvOutMode::Linear as u8 as f32)
    );
    assert_eq!(node_param("cv_bip", "min_voltage"), Some(-5.0));
    assert_eq!(node_param("cv_bip", "max_voltage"), Some(5.0));
    assert_eq!(
        node_param("env_ad", "loop_mode"),
        Some(EnvelopeLoopMode::LoopAttackDecay as u8 as f32)
    );
    assert_eq!(
        node_param("env_ahd", "loop_mode"),
        Some(EnvelopeLoopMode::LoopAttackHoldDecay as u8 as f32)
    );
    assert_eq!(
        node_param("zdf_fir", "oversample_mode"),
        Some(OversampleMode::LinearPhaseFir as u8 as f32)
    );

    assert_eq!(
        encode_oversample_mode_id("#minimum_phase"),
        Some(OversampleMode::MinimumPhaseIir as u8 as f32)
    );
    assert_eq!(
        encode_oversample_factor_id("#8x"),
        Some(OversampleFactor::X8 as u8 as f32)
    );
    assert_eq!(
        encode_envelope_loop_mode_id("#oneshot"),
        Some(EnvelopeLoopMode::OneShot as u8 as f32)
    );
    assert_eq!(
        encode_wavetable_window_id("#hamming"),
        Some(WindowFunction::Hamming as u8 as f32)
    );

    // 3. Verify `examples/gothic_cathedral_bells_soundscape.tona` uses symbolic `algo: #bell` &
    //    `material: #metal`, compiles with zero diagnostics, and translates all 7 inline FM bells
    //    to `algo = 1.0` alongside the stdlib `Bell(...)` FM bourdon (`algo = 6.0`) and `ModalSynth` carillon.
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let gothic_path = repo_root.join("examples/gothic_cathedral_bells_soundscape.tona");
    let gothic_src =
        fs::read_to_string(&gothic_path).expect("read gothic_cathedral_bells_soundscape.tona");
    assert!(
        !gothic_src.contains("algo: 1"),
        "gothic_cathedral_bells_soundscape.tona must use symbolic `algo: #bell`, not magic `algo: 1`"
    );
    assert_eq!(
        gothic_src.matches("algo: #bell").count(),
        7,
        "Expected all 7 Fm bell patches in gothic_cathedral_bells_soundscape.tona to use `algo: #bell`"
    );
    let gothic_compiled = compile(&gothic_src);
    assert!(
        gothic_compiled.diagnostics.is_empty(),
        "Expected 0 diagnostics compiling gothic_cathedral_bells_soundscape.tona, got: {:?}",
        gothic_compiled.diagnostics
    );
    let gothic_graph = gothic_compiled.graph.expect("gothic graph");
    assert!(
        !gothic_graph.events.is_empty(),
        "Expected scheduled bell note/automation events on gothic_cathedral_bells_soundscape.tona"
    );
    let (gothic_ser, _) = compile_to_serialized_graph(&gothic_graph);
    let fm_nodes: Vec<_> = gothic_ser
        .nodes
        .values()
        .filter(|n| n.module_type.eq_ignore_ascii_case("Fm"))
        .collect();
    let bell_algo_nodes = fm_nodes
        .iter()
        .filter(|n| n.parameters.get("algo").copied() == Some(FmAlgorithm::Bell as u8 as f32))
        .count();
    assert_eq!(fm_nodes.len(), 8);
    assert_eq!(bell_algo_nodes, 7);
    let modal_node = gothic_ser
        .nodes
        .values()
        .find(|n| n.module_type == "ModalSynth")
        .expect("ModalSynth carillon node");
    assert_eq!(
        modal_node.parameters.get("material").copied(),
        Some(Material::Metal as u8 as f32)
    );

    // 4. Source hygiene: zero duplicated per-module enum match tables or prototype `(desc.factory)()`
    //    allocations in `wiring_and_params/{mod,param_translation}.rs` and `instrument_params.rs`.
    let wiring_mod_src = fs::read_to_string(
        repo_root.join("crates/tonalang/src/audio_engine_bridge/wiring_and_params/mod.rs"),
    )
    .expect("read wiring_and_params/mod.rs");
    let wiring_param_src = fs::read_to_string(
        repo_root
            .join("crates/tonalang/src/audio_engine_bridge/wiring_and_params/param_translation.rs"),
    )
    .expect("read wiring_and_params/param_translation.rs");
    assert!(!wiring_mod_src.is_empty() && !wiring_param_src.is_empty());
    let wiring_src = format!("{wiring_mod_src}\n{wiring_param_src}");
    let inst_dir = repo_root.join("crates/tonalang/src/audio_engine_bridge/instrument_params");
    let mut inst_files: Vec<_> = fs::read_dir(&inst_dir)
        .expect("read instrument_params dir")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .collect();
    inst_files.sort();
    assert!(
        !inst_files.is_empty(),
        "instrument_params module directory must contain .rs files"
    );
    let mut inst_src = String::new();
    for file in &inst_files {
        let part =
            fs::read_to_string(file).unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
        assert!(!part.is_empty(), "{} must not be empty", file.display());
        inst_src.push_str(&part);
        inst_src.push('\n');
    }

    assert!(
        wiring_src.contains(".resolve_enum_tag("),
        "wiring_and_params must delegate to ParameterDefinition::resolve_enum_tag"
    );
    assert!(
        inst_src.contains(".resolve_enum_tag("),
        "instrument_params.rs must delegate to ParameterDefinition::resolve_enum_tag"
    );
    assert!(
        !wiring_src.contains("(desc.factory)()"),
        "wiring_and_params must use cached ModuleRegistry::get_parameter_definition instead of allocating prototype nodes"
    );
    for banned_dup_arm in [
        "\"ping_pong\" | \"pingpong\"",
        "\"hz_volt\" | \"hz_v\"",
        "\"tube\" | \"triode\"",
        "\"metal\" | \"steel\"",
        "\"ad\" | \"loop_ad\"",
        "\"rect\" | \"rectangular\"",
        "\"iir\" | \"min_phase\"",
    ] {
        assert!(
            !wiring_src.contains(banned_dup_dup(banned_dup_arm))
                && !inst_src.contains(banned_dup_dup(banned_dup_arm)),
            "Duplicated enum match arm `{banned_dup_arm}` must be deleted from tonalang bridge"
        );
    }
}

const fn banned_dup_dup(s: &str) -> &str {
    s
}
