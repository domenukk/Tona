//! Integration tests for `M38.3a`:
//! 1. `SongClipMutation::UpdateProperties` adds positive `fade_in:` / `fade_out:` with canonical
//!    dotless `beat`/`beats` units and cleanly strips both fade properties and trailing `#curve`
//!    tags when updated to `<= 0.0` (`0` diagnostics, `format_script` idempotent).
//! 2. `SongClipMutation::UpdateProperties` lowers `warp_enabled` to canonical `#beats` / `#off`
//!    symbol tags while preserving `#complex` / `#complex_pro` when `warp_enabled == Some(true)`,
//!    compiling with `0` diagnostics.

use std::path::{Path, PathBuf};

use tonalang::{
    DiagnosticCode, compile_with_base_dir, format_script,
    lens::{
        extract_document_lens,
        workspace::{SongClipMutation, apply_song_clip_mutation_to_source},
    },
};

fn repo_root() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("crates/tonalang sits two levels under workspace root")
        .to_path_buf()
}

fn apply_props(source: &str, track_id: &str, clip_id: &str, mutation: &SongClipMutation) -> String {
    let lens = extract_document_lens(source);
    let (updated, desc) =
        apply_song_clip_mutation_to_source(source, track_id, clip_id, mutation, &lens)
            .unwrap_or_else(|err| panic!("UpdateProperties failed on {track_id}/{clip_id}: {err}"));
    assert!(
        !desc.is_empty(),
        "Mutation description must be non-empty for {track_id}/{clip_id}"
    );
    updated
}

fn assert_compiles_with_zero_diagnostics(source: &str) {
    let res = compile_with_base_dir(source, &repo_root());
    let bad_diags: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity.eq_ignore_ascii_case("error")
                || d.code == Some(DiagnosticCode::RemovedSpelling)
        })
        .collect();
    assert!(
        bad_diags.is_empty(),
        "Expected 0 error/RemovedSpelling diagnostics, got: {bad_diags:#?}\nSource:\n{source}"
    );
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 total diagnostics, got: {:#?}\nSource:\n{source}",
        res.diagnostics
    );
    assert!(
        res.graph.is_some(),
        "Expected compiled audio graph for:\n{source}"
    );
}

#[test]
fn update_properties_adds_and_strips_zero_fades_cleanly() {
    let base = format_script(
        "bpm: 128\n\
         lead = PolySynth(waveform: #saw, cutoff: 1.4khz, res: 0.3)\n\
         \n\
         #intro 4bars {\n\
             lead [C4 _ E4 G4]\n\
         }\n\
         \n\
         song {\n\
             #intro\n\
             lead  1  #intro\n\
         }\n",
    );
    assert_compiles_with_zero_diagnostics(&base);

    // 1. Add positive fade_in (singular 1beat) and fade_out (plural 2.5beats) with #exp curve.
    let with_fades = apply_props(
        &base,
        "lead",
        "lead_intro",
        &SongClipMutation::UpdateProperties {
            gain_db: None,
            fade_in_beats: Some(1.0),
            fade_out_beats: Some(2.5),
            fade_curve: Some(String::from("exp")),
            loop_enabled: None,
            warp_enabled: None,
            source_bpm: None,
            start_beat: Some(0.0),
            clip_label: Some(String::from("#intro")),
        },
    );
    assert!(
        with_fades.contains("fade_in: 1beat #exp"),
        "Expected singular canonical fade_in: {with_fades}"
    );
    assert!(
        with_fades.contains("fade_out: 2.5beats #exp"),
        "Expected canonical fade_out: {with_fades}"
    );
    assert_compiles_with_zero_diagnostics(&with_fades);

    // 2. Strip fade_in (0.0) first while keeping fade_out intact.
    let stripped_in = apply_props(
        &with_fades,
        "lead",
        "lead_intro",
        &SongClipMutation::UpdateProperties {
            gain_db: None,
            fade_in_beats: Some(0.0),
            fade_out_beats: None,
            fade_curve: Some(String::from("exp")),
            loop_enabled: None,
            warp_enabled: None,
            source_bpm: None,
            start_beat: Some(0.0),
            clip_label: Some(String::from("#intro")),
        },
    );
    assert!(
        !stripped_in.contains("fade_in:"),
        "fade_in <= 0.0 must strip fade_in property: {stripped_in}"
    );
    assert!(
        stripped_in.contains("fade_out: 2.5beats #exp"),
        "Unmodified fade_out must stay intact: {stripped_in}"
    );
    assert_compiles_with_zero_diagnostics(&stripped_in);

    // 3. Also verify stripping after format_script column alignment (double-spaced `#exp`) leaves
    //    zero orphaned `#exp` curve tags and produces format_script-clean output.
    let formatted_mid = format_script(&stripped_in);
    let stripped_both = apply_props(
        &formatted_mid,
        "lead",
        "lead_intro",
        &SongClipMutation::UpdateProperties {
            gain_db: None,
            fade_in_beats: Some(0.0),
            fade_out_beats: Some(0.0),
            fade_curve: Some(String::from("exp")),
            loop_enabled: None,
            warp_enabled: None,
            source_bpm: None,
            start_beat: Some(0.0),
            clip_label: Some(String::from("#intro")),
        },
    );
    assert!(
        !stripped_both.contains("fade_in:") && !stripped_both.contains("fade_out:"),
        "Both fade_in and fade_out must be stripped when updated to 0.0: {stripped_both}"
    );
    assert!(
        !stripped_both.contains("#exp"),
        "Curve tag #exp must be stripped alongside fade_out: {stripped_both}"
    );
    assert_compiles_with_zero_diagnostics(&stripped_both);
    assert_eq!(
        format_script(&stripped_both),
        stripped_both,
        "Stripped song block must be format_script clean"
    );

    // 4. Creating a brand-new song row with 0.0 fades must never emit `0beats` or `0.0beats`.
    let songless = "bpm: 128\n\
                    lead = PolySynth(waveform: #saw)\n\
                    \n\
                    #intro 4bars {\n\
                        lead [C4 _ E4 G4]\n\
                    }\n";
    let inserted_zero = apply_props(
        songless,
        "lead",
        "lead_intro",
        &SongClipMutation::UpdateProperties {
            gain_db: None,
            fade_in_beats: Some(0.0),
            fade_out_beats: Some(0.0),
            fade_curve: Some(String::from("exp")),
            loop_enabled: None,
            warp_enabled: None,
            source_bpm: None,
            start_beat: Some(0.0),
            clip_label: Some(String::from("#intro")),
        },
    );
    assert!(
        !inserted_zero.contains("fade_in:") && !inserted_zero.contains("fade_out:"),
        "Newly materialized song row must omit 0.0 fades: {inserted_zero}"
    );
    assert_compiles_with_zero_diagnostics(&inserted_zero);
}

#[test]
fn update_properties_warp_lowers_canonical_tags_and_preserves_complex() {
    let base = format_script(
        "bpm: 128\n\
         vox = Audio(\"assets/samples/vocal_chop_1.wav\", warp: #beats)\n\
         \n\
         #intro 4bars {\n\
         }\n\
         \n\
         song {\n\
             #intro\n\
             vox  1  \"assets/samples/vocal_chop_1.wav\"  dur: 4bars\n\
         }\n",
    );
    assert_compiles_with_zero_diagnostics(&base);

    // 1. warp_enabled: Some(false) -> canonical `warp: #off` (never `warp: false`).
    let warp_off = apply_props(
        &base,
        "vox",
        "vox_clip",
        &SongClipMutation::UpdateProperties {
            gain_db: None,
            fade_in_beats: None,
            fade_out_beats: None,
            fade_curve: None,
            loop_enabled: None,
            warp_enabled: Some(false),
            source_bpm: None,
            start_beat: Some(0.0),
            clip_label: Some(String::from("assets/samples/vocal_chop_1.wav")),
        },
    );
    assert!(
        warp_off.contains("warp: #off"),
        "Expected canonical warp: #off, got:\n{warp_off}"
    );
    assert!(
        !warp_off.contains("warp: false") && !warp_off.contains("warp: true"),
        "Must never emit boolean warp literal:\n{warp_off}"
    );
    assert_compiles_with_zero_diagnostics(&warp_off);
    assert_eq!(format_script(&warp_off), warp_off);

    // 2. warp_enabled: Some(true) from `#off` -> canonical `warp: #beats`.
    let warp_beats = apply_props(
        &warp_off,
        "vox",
        "vox_clip",
        &SongClipMutation::UpdateProperties {
            gain_db: None,
            fade_in_beats: None,
            fade_out_beats: None,
            fade_curve: None,
            loop_enabled: None,
            warp_enabled: Some(true),
            source_bpm: None,
            start_beat: Some(0.0),
            clip_label: Some(String::from("assets/samples/vocal_chop_1.wav")),
        },
    );
    assert!(
        warp_beats.contains("warp: #beats"),
        "Expected canonical warp: #beats, got:\n{warp_beats}"
    );
    assert_compiles_with_zero_diagnostics(&warp_beats);
    assert_eq!(format_script(&warp_beats), warp_beats);

    // 3. When row already has `#complex` or `#complex_pro`, `warp_enabled: Some(true)` preserves it.
    for mode in ["#complex", "#complex_pro"] {
        let with_mode = warp_beats.replace("warp: #beats", &format!("warp: {mode}"));
        assert_compiles_with_zero_diagnostics(&with_mode);

        let preserved = apply_props(
            &with_mode,
            "vox",
            "vox_clip",
            &SongClipMutation::UpdateProperties {
                gain_db: Some(-1.5),
                fade_in_beats: None,
                fade_out_beats: None,
                fade_curve: None,
                loop_enabled: None,
                warp_enabled: Some(true),
                source_bpm: None,
                start_beat: Some(0.0),
                clip_label: Some(String::from("assets/samples/vocal_chop_1.wav")),
            },
        );
        assert!(
            preserved.contains(&format!("warp: {mode}")),
            "Expected {mode} to be preserved when warp_enabled == Some(true), got:\n{preserved}"
        );
        assert!(
            !preserved.contains("warp: #beats"),
            "Must not overwrite {mode} with #beats:\n{preserved}"
        );
        assert_compiles_with_zero_diagnostics(&preserved);
    }
}
