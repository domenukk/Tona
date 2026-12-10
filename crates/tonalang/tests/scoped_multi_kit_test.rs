//! Scoped multi-kit bindings (`name = kit { ... }`, `SPEC.md` §8):
//! - multiple kits coexist in one file with colliding voice names (`dry.kick`, `boom.kick`);
//! - each voice starts cleanly from `Drum(#voice, ...)` engine defaults (identical PCM to the
//!   equivalent standalone `Drum(...)` declarations + `Bus(...)`);
//! - trailing `.device(...)` chains attach to the kit's summing `Bus`;
//! - voices work with juxtaposition play (`dry.kick [...]`), shorthand methods (`.four()`,
//!   `.backbeat()`), section automation (`boom.kick.decay = 620ms`), sidechain ducking
//!   (`dry.kick.duck(...)`), macros (`dry.kick.decay: ...`), and `mix { dry -2db; dry.hat_c ... }`;
//! - empty kits, duplicate voices, reserved kit names, and unknown voices are rejected cleanly;
//! - `tona-fmt` preserves and formats scoped kits idempotently.

use std::collections::BTreeMap;

use tonalang::{
    compile, compile_with_base_dir, compile_with_virtual_files,
    formatter::tona_fmt,
    runtime::AudioRuntime,
    types::constants::{SEVERITY_ERROR, SEVERITY_WARNING},
};

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const RENDER_SECS: f32 = 2.0;
const MIN_AUDIBLE_RMS: f32 = 1.0e-3;

fn stereo_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

fn render_clean(src: &str, secs: f32) -> Vec<f32> {
    let result = compile(src);
    let problems: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .collect();
    assert!(
        problems.is_empty(),
        "expected 0 diagnostics, got {problems:?}\n--- source ---\n{src}"
    );
    let graph = result.graph.expect("compiled graph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    rt.load_graph(graph, false);
    rt.play();
    let (left, right) = rt.render_offline(secs);
    left.into_iter()
        .zip(right)
        .flat_map(<[f32; 2]>::from)
        .collect()
}

#[test]
fn two_scoped_kits_coexist_with_distinct_timbres_and_idempotent_format() {
    let src = "\
bpm: 120
mastering: #raw

macro dry_len = 0.2 {
    dry.kick.decay: 100ms..320ms
}

dry = kit {
    kick  (punch: 0.9, decay: 120ms, pitch: 0.45)
    snare (snap: 0.85, decay: 130ms)
    hat_c #hat_closed (decay: 35ms)
}
    .compress(thresh: -16db, ratio: 3)

boom = kit {
    kick  #kick (punch: 0.35, decay: 580ms, pitch: 0.14)
    snare #snare (snap: 0.3, decay: 340ms)
    hat_c #hat_closed (decay: 80ms)
}

bass = Saw(voices: 1, cutoff: 420hz)

dry.kick.duck(bass, amount: 0.5, release: 70ms)

mix {
    dry        -2db
    boom       -2db
    dry.hat_c  -4db    pan: 0.35
    bass       -6db
}

#verse 1bar {
    dry.kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    dry.snare.backbeat()
    dry.hat_c [x _ x _  x _ x _  x _ x _  x _ x _]
    bass      [E2 ~ ~ ~  ~ ~ ~ ~  E2 ~ ~ ~  ~ ~ ~ ~]
    dry_len   0.2 -> 0.8
}

#chorus 1bar {
    boom.kick.four()
    boom.snare.backbeat()
    boom.hat_c      [x _ x _  x _ x _  x _ x _  x _ x x]
    boom.kick.decay = 640ms
    bass            [E2 ~ ~ ~  ~ ~ ~ ~  G2 ~ ~ ~  ~ ~ ~ ~]
}

song {
    #verse
    #chorus
}
";
    let formatted = tona_fmt(src);
    assert_eq!(
        tona_fmt(&formatted),
        formatted,
        "scoped kit formatting must be idempotent:\n{formatted}"
    );
    let pcm = render_clean(src, 4.0);
    let half = pcm.len() / 2;
    let verse_rms = stereo_rms(&pcm[..half]);
    let chorus_rms = stereo_rms(&pcm[half..]);
    assert!(verse_rms > MIN_AUDIBLE_RMS, "verse silent: {verse_rms}");
    assert!(chorus_rms > MIN_AUDIBLE_RMS, "chorus silent: {chorus_rms}");
    assert_ne!(
        pcm[..half],
        pcm[half..],
        "distinct scoped kits must produce distinct audio"
    );
    // Formatting must preserve the rendered PCM bit-for-bit.
    assert_eq!(render_clean(&formatted, 4.0), pcm);
}

#[test]
fn scoped_kit_matches_explicit_drum_declarations_and_bus_bit_for_bit() {
    let scoped = "\
bpm: 120
mastering: #raw
automix: off

dry = kit {
    kick  (punch: 0.8, decay: 220ms)
    snare #snare (decay: 180ms)
    hat_c #hat_closed (decay: 40ms)
}

mix {
    dry -2db
}

#a 1bar {
    dry.kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    dry.snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    dry.hat_c [x _ x _  x _ x _  x _ x _  x _ x _]
}

song {
    #a
}
";
    let explicit = "\
bpm: 120
mastering: #raw
automix: off

dry__kick  = Drum(#kick, punch: 0.8, decay: 220ms)
dry__snare = Drum(#snare, decay: 180ms)
dry__hat_c = Drum(#hat_closed, decay: 40ms)
dry        = Bus(dry__kick, dry__snare, dry__hat_c)

mix {
    dry -2db
}

#a 1bar {
    dry__kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    dry__snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]
    dry__hat_c [x _ x _  x _ x _  x _ x _  x _ x _]
}

song {
    #a
}
";
    let pcm_scoped = render_clean(scoped, RENDER_SECS);
    let pcm_explicit = render_clean(explicit, RENDER_SECS);
    assert!(stereo_rms(&pcm_scoped) > MIN_AUDIBLE_RMS);
    assert_eq!(
        pcm_scoped, pcm_explicit,
        "scoped kit must match standalone Drum(...) + Bus(...) defaults bit-for-bit"
    );
}

#[test]
fn scoped_kit_rejects_empty_duplicate_keyword_and_unknown_voice() {
    let cases = [
        (
            "bpm: 120\nempty = kit {\n}\n",
            "must declare at least one voice",
        ),
        (
            "bpm: 120\ndup = kit {\n    kick (decay: 100ms)\n    kick (decay: 200ms)\n}\n",
            "Duplicate voice 'kick'",
        ),
        (
            "bpm: 120\nslow = kit {\n    kick (decay: 100ms)\n}\n",
            "cannot be used as a binding name",
        ),
        (
            "bpm: 120\ndry = kit {\n    kick (decay: 100ms)\n}\nmix {\n    dry.snare -2db\n}\n#a 1bar {\n    dry.kick.four()\n}\nsong {\n    #a\n}\n",
            "Unknown channel 'dry.snare'",
        ),
        (
            "bpm: 120\ndry = kit {\n    kick (decay: 100ms)\n}\n#a 1bar {\n    dry.snare [X _ _ _]\n}\nsong {\n    #a\n}\n",
            "Unknown voice 'snare' in scoped kit 'dry'",
        ),
        (
            "bpm: 120\ndry = kit {\n    kick (decay: 100ms)\n}\n#a 1bar {\n    dry.snare.four()\n}\nsong {\n    #a\n}\n",
            "Unknown voice 'snare' in scoped kit 'dry'",
        ),
        (
            "bpm: 120\ndry = kit {\n    kick (decay: 100ms)\n}\n#a 1bar {\n    dry.snare.decay = 200ms\n}\nsong {\n    #a\n}\n",
            "Unknown voice 'snare' in scoped kit 'dry'",
        ),
    ];
    for (src, expected) in cases {
        let errs: Vec<String> = compile(src)
            .diagnostics
            .into_iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .map(|d| d.message.to_string())
            .collect();
        assert!(
            errs.iter().any(|m| m.contains(expected)),
            "expected error containing `{expected}`, got {errs:?}\n--- source ---\n{src}"
        );
    }
}

#[test]
fn bare_kit_and_scoped_kit_stay_isolated() {
    let src = "\
bpm: 120
mastering: #raw

kit {
    kick #kick (decay: 120ms, pitch: 0.5)
}

alt = kit {
    kick #kick (decay: 600ms, pitch: 0.12)
}

#a 1bar {
    kick     [X _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]
    alt.kick [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
}

song {
    #a
}
";
    let graph = compile(src).graph.expect("graph");
    let global_decay = graph.nodes["kick"].params["decay"]
        .as_f64()
        .expect("global kick decay");
    let alt_decay = graph.nodes["alt__kick"].params["decay"]
        .as_f64()
        .expect("alt kick decay");
    assert!((global_decay - 0.12).abs() < 1.0e-4, "got {global_decay}");
    assert!((alt_decay - 0.6).abs() < 1.0e-4, "got {alt_decay}");
    let pcm = render_clean(src, RENDER_SECS);
    assert!(stereo_rms(&pcm) > MIN_AUDIBLE_RMS);
}

fn render_result_clean(
    result: tonalang::CompileResult,
    secs: f32,
) -> (tonalang::types::CompiledGraph, Vec<f32>) {
    let problems: Vec<_> = result
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .collect();
    assert!(
        problems.is_empty(),
        "expected 0 diagnostics, got {problems:?}"
    );
    let graph = result.graph.expect("compiled graph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE_HZ);
    rt.load_graph(graph.clone(), false);
    rt.play();
    let (left, right) = rt.render_offline(secs);
    let pcm = left
        .into_iter()
        .zip(right)
        .flat_map(<[f32; 2]>::from)
        .collect();
    (graph, pcm)
}

#[test]
fn cross_file_use_supports_wildcard_selective_alias_and_transitive_scoped_kits() {
    let kits_lib = "\
dry = kit {
    kick  (punch: 0.85, decay: 130ms, pitch: 0.45)
    snare (snap: 0.8, decay: 140ms)
    hat_c #hat_closed (decay: 35ms)
}
    .compress(thresh: -14db, ratio: 2.5)

boom = kit {
    kick  #kick (punch: 0.3, decay: 600ms, pitch: 0.12)
}
";
    let mid_lib = "\
use \"./kits.tona\"
";
    let mut files = BTreeMap::new();
    files.insert("kits.tona".to_string(), kits_lib.to_string());
    files.insert("mid.tona".to_string(), mid_lib.to_string());

    // 1. Wildcard import (via virtual files) matches inline definition bit-for-bit.
    let wildcard_song = "\
bpm: 120
mastering: #raw
automix: off

use \"./kits.tona\"

mix {
    dry       -2db
    dry.hat_c -4db
    boom      -3db
}

#a 1bar {
    dry.kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    dry.snare.backbeat()
    dry.hat_c [x _ x _  x _ x _  x _ x _  x _ x _]
    boom.kick [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ _]
}

song {
    #a
}
";
    let inline_song = format!(
        "bpm: 120\nmastering: #raw\nautomix: off\n\n{kits_lib}\nmix {{\n    dry       -2db\n    dry.hat_c -4db\n    boom      -3db\n}}\n\n#a 1bar {{\n    dry.kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n    dry.snare.backbeat()\n    dry.hat_c [x _ x _  x _ x _  x _ x _  x _ x _]\n    boom.kick [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n}}\n\nsong {{\n    #a\n}}\n"
    );
    let (_, pcm_wildcard) = render_result_clean(
        compile_with_virtual_files(wildcard_song, &files),
        RENDER_SECS,
    );
    let pcm_inline = render_clean(&inline_song, RENDER_SECS);
    assert!(stereo_rms(&pcm_wildcard) > MIN_AUDIBLE_RMS);
    assert_eq!(
        pcm_wildcard, pcm_inline,
        "wildcard cross-file scoped kit import must match inline definition bit-for-bit"
    );

    // 2. Selective import keeps `dry` + its voices while pruning unselected `boom`.
    let selective_song = "\
bpm: 120
mastering: #raw
automix: off

use { dry } from \"./kits.tona\"

mix {
    dry       -2db
    dry.snare -3db
}

#a 1bar {
    dry.kick.four()
    dry.snare.backbeat()
}

song {
    #a
}
";
    let (sel_graph, sel_pcm) = render_result_clean(
        compile_with_virtual_files(selective_song, &files),
        RENDER_SECS,
    );
    assert!(stereo_rms(&sel_pcm) > MIN_AUDIBLE_RMS);
    assert!(sel_graph.nodes.contains_key("dry"));
    assert!(sel_graph.nodes.contains_key("dry__kick"));
    assert!(sel_graph.nodes.contains_key("dry__snare"));
    assert!(!sel_graph.nodes.contains_key("boom"));
    assert!(!sel_graph.nodes.contains_key("boom__kick"));

    // 3. Aliased selective import rewrites patterns, shorthand, automation, and mix rows.
    let aliased_song = "\
bpm: 120
mastering: #raw
automix: off

use { dry as tight } from \"./kits.tona\"

mix {
    tight       -2db
    tight.snare -3db
}

#a 1bar {
    tight.kick.four()
    tight.snare.backbeat()
    tight.kick.decay = 200ms
}

song {
    #a
}
";
    let (_, alias_pcm) = render_result_clean(
        compile_with_virtual_files(aliased_song, &files),
        RENDER_SECS,
    );
    assert!(stereo_rms(&alias_pcm) > MIN_AUDIBLE_RMS);

    // 4. Transitive import (`song -> mid.tona -> kits.tona`) works identically to wildcard import.
    let transitive_song = wildcard_song.replace("./kits.tona", "./mid.tona");
    let (_, trans_pcm) = render_result_clean(
        compile_with_virtual_files(&transitive_song, &files),
        RENDER_SECS,
    );
    assert_eq!(trans_pcm, pcm_wildcard);

    // 5. Filesystem `use "./kits.tona"` works via `compile_with_base_dir`.
    let unique = format!(
        "tona_scoped_kit_use_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("unix epoch")
            .as_nanos()
    );
    let tmp_dir = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&tmp_dir).expect("create temp dir");
    std::fs::write(tmp_dir.join("kits.tona"), kits_lib).expect("write kits.tona");
    let (_, fs_pcm) =
        render_result_clean(compile_with_base_dir(wildcard_song, &tmp_dir), RENDER_SECS);
    let remove_res = std::fs::remove_dir_all(&tmp_dir);
    assert!(remove_res.is_ok(), "cleanup temp dir: {remove_res:?}");
    assert_eq!(fs_pcm, pcm_wildcard);

    // 6. Undeclared voice on an imported scoped kit reports a single clear error diagnostic.
    let bad_song = "\
bpm: 120
use { dry as tight } from \"./kits.tona\"
#a 1bar {
    tight.clap [X _ _ _]
}
song {
    #a
}
";
    let bad_errs: Vec<String> = compile_with_virtual_files(bad_song, &files)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == SEVERITY_ERROR && d.message.contains("Unknown voice 'clap'"))
        .map(|d| d.message.to_string())
        .collect();
    assert_eq!(
        bad_errs.len(),
        1,
        "expected exactly 1 unknown-voice error, got {bad_errs:?}"
    );
    assert!(bad_errs[0].contains("scoped kit 'tight'"));
}

#[test]
fn cross_file_scoped_kit_module_alias_diamond_shadowing_and_fmt_round_trip() {
    let kits_a = "\
dry = kit {
    kick  (punch: 0.85, decay: 120ms, pitch: 0.45)
    snare (snap: 0.8, decay: 140ms)
}
";
    let kits_b = "\
dry = kit {
    kick (punch: 0.3, decay: 520ms, pitch: 0.14)
    clap (decay: 180ms)
}
";
    let left_branch = "\
use \"./kits_a.tona\"
";
    let right_branch = "\
use \"./kits_a.tona\"
";
    let mut files = BTreeMap::new();
    files.insert("kits_a.tona".to_string(), kits_a.to_string());
    files.insert("kits_b.tona".to_string(), kits_b.to_string());
    files.insert("left.tona".to_string(), left_branch.to_string());
    files.insert("right.tona".to_string(), right_branch.to_string());

    // 1. Module-aliased import (`as k`) with direct `k.dry.*` usage + `tona-fmt` round-trip.
    let mod_alias_song = "\
bpm: 120
mastering: #raw
automix: off

use \"./kits_a.tona\" as k

mix {
    k.dry.snare -3db
}

#a 1bar {
    k.dry.kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    k.dry.snare.backbeat()
    k.dry.kick.decay = 200ms
}

song {
    #a
}
";
    let fmt_alias = tona_fmt(mod_alias_song);
    assert_eq!(tona_fmt(&fmt_alias), fmt_alias, "module-alias fmt must be idempotent");
    let (alias_graph, alias_pcm) = render_result_clean(
        compile_with_virtual_files(mod_alias_song, &files),
        RENDER_SECS,
    );
    assert!(stereo_rms(&alias_pcm) > MIN_AUDIBLE_RMS);
    assert!(alias_graph.nodes.contains_key("k__dry__kick"));
    assert!(alias_graph.nodes.contains_key("k__dry__snare"));
    let (_, fmt_alias_pcm) = render_result_clean(
        compile_with_virtual_files(&fmt_alias, &files),
        RENDER_SECS,
    );
    assert_eq!(fmt_alias_pcm, alias_pcm);

    // 2. Module-aliased import re-exported via `use { dry } from k`.
    let reexport_song = "\
bpm: 120
mastering: #raw
automix: off

use \"./kits_a.tona\" as k
use { dry } from k

#a 1bar {
    dry.kick.four()
    dry.snare.backbeat()
}

song {
    #a
}
";
    let (_, reexport_pcm) = render_result_clean(
        compile_with_virtual_files(reexport_song, &files),
        RENDER_SECS,
    );
    assert!(stereo_rms(&reexport_pcm) > MIN_AUDIBLE_RMS);

    // 3. Unknown voice on module-aliased scoped kit (`k.dry.clap`) yields 1 error.
    let bad_alias_song = "\
bpm: 120
use \"./kits_a.tona\" as k
#a 1bar {
    k.dry.clap [X _ _ _]
}
song {
    #a
}
";
    let bad_alias_errs: Vec<String> = compile_with_virtual_files(bad_alias_song, &files)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == SEVERITY_ERROR && d.message.contains("Unknown voice 'clap'"))
        .map(|d| d.message.to_string())
        .collect();
    assert_eq!(bad_alias_errs.len(), 1, "got {bad_alias_errs:?}");
    assert!(bad_alias_errs[0].contains("scoped kit 'k.dry'"));

    // 4. Cached diamond import (`left.tona` + `right.tona` + direct `kits_a.tona`).
    let diamond_song = "\
bpm: 120
mastering: #raw
automix: off

use \"./left.tona\"
use \"./right.tona\"
use \"./kits_a.tona\"

#a 1bar {
    dry.kick.four()
    dry.snare.backbeat()
}

song {
    #a
}
";
    let (_, diamond_pcm) = render_result_clean(
        compile_with_virtual_files(diamond_song, &files),
        RENDER_SECS,
    );
    assert!(stereo_rms(&diamond_pcm) > MIN_AUDIBLE_RMS);

    // 5. Shadowing: second selective import of `dry` replaces voice set (`clap` valid, `snare` rejected).
    let shadow_ok = "\
bpm: 120
mastering: #raw
automix: off

use { dry } from \"./kits_a.tona\"
use { dry } from \"./kits_b.tona\"

#a 1bar {
    dry.kick.four()
    dry.clap.backbeat()
}

song {
    #a
}
";
    let (_, shadow_pcm) = render_result_clean(
        compile_with_virtual_files(shadow_ok, &files),
        RENDER_SECS,
    );
    assert!(stereo_rms(&shadow_pcm) > MIN_AUDIBLE_RMS);

    let shadow_bad = "\
bpm: 120
use { dry } from \"./kits_a.tona\"
use { dry } from \"./kits_b.tona\"
#a 1bar {
    dry.snare.backbeat()
}
song {
    #a
}
";
    let shadow_errs: Vec<String> = compile_with_virtual_files(shadow_bad, &files)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == SEVERITY_ERROR && d.message.contains("Unknown voice 'snare'"))
        .map(|d| d.message.to_string())
        .collect();
    assert_eq!(shadow_errs.len(), 1, "got {shadow_errs:?}");

    // 6. `tona-fmt` round-trip on aliased selective import (`use { dry as tight }`).
    let selective_alias = "\
bpm: 120
use { dry as tight } from \"./kits_a.tona\"
mix {
    tight.snare -3db
}
#a 1bar {
    tight.kick  [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]
    tight.snare.backbeat()
}
song {
    #a
}
";
    let fmt_sel = tona_fmt(selective_alias);
    assert_eq!(tona_fmt(&fmt_sel), fmt_sel);
}
