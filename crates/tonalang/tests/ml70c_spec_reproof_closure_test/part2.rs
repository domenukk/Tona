use super::*;

#[test]
fn rf06_unknown_section_video_scene_live_commands_and_macro_song_quantize_targets() {
    let error_probes: &[(&str, &str)] = &[
        (
            "section_video_fake_scene",
            r#"bpm: 120
vis = VideoOut()
#v 4bars {
    vis #fake_scene_xyz
}
"#,
        ),
        (
            "file_live_cmd_play",
            r#"bpm: 120
k = Drum(#kick)
#drop 4bars { k [X _ _ _] }
play #drop
"#,
        ),
        (
            "file_live_cmd_go",
            r#"bpm: 120
k = Drum(#kick)
#drop 4bars { k [X _ _ _] }
go 49
"#,
        ),
        (
            "file_live_cmd_stop",
            r#"bpm: 120
k = Drum(#kick)
k [X _ _ _]
stop
"#,
        ),
        (
            "file_live_cmd_back",
            r#"bpm: 120
k = Drum(#kick)
k [X _ _ _]
back
"#,
        ),
        (
            "file_live_cmd_record",
            r#"bpm: 120
k = Drum(#kick)
k [X _ _ _]
record
"#,
        ),
        (
            "macro_unknown_param",
            r#"bpm: 120
x = Saw()
macro m = 0.5 { x.totally_fake_param: 0..1 }
x [C3 _ _ _]
"#,
        ),
        (
            "song_unknown_track_row",
            r#"bpm: 120
x = Saw()
#v 4bars { x [C3 _ _ _] }
song {
    #v
    fake_track 1 #v
}
"#,
        ),
        (
            "song_unknown_lane_track",
            r#"bpm: 120
x = Saw()
#v 4bars { x [C3 _ _ _] }
song {
    #v
    fake_track.cutoff 1: 200hz 5: 2khz
}
"#,
        ),
        (
            "song_unknown_lane_param",
            r#"bpm: 120
x = Saw()
#v 4bars { x [C3 _ _ _] }
song {
    #v
    x.totally_fake_param 1: 0 5: 1
}
"#,
        ),
        (
            "song_unknown_clip_prop",
            r#"bpm: 120
x = Saw()
#v 4bars { x [C3 _ _ _] }
song {
    #v totally_fake_prop: 1
}
"#,
        ),
        (
            "song_unknown_warp_tag",
            r#"bpm: 120
a = Audio()
#v 4bars { }
song {
    #v
    a 1 "vocal_chop_1.wav" warp: #fake_warp
}
"#,
        ),
        (
            "song_unknown_transition_tag",
            r#"bpm: 120
vis = VideoOut()
#v 4bars { }
song {
    #v
    vis 1 #neon_tunnel transition: #fake_trans
}
"#,
        ),
        (
            "song_unknown_lane_curve_tag",
            r#"bpm: 120
x = Saw()
#v 4bars { x [C3 _ _ _] }
song {
    #v
    x.cutoff 1: 400hz 5: 2khz #fake_curve
}
"#,
        ),
        (
            "quantize_unknown_tag",
            r#"bpm: 120
x = Saw()
x [C3 D3 E3].quantize(#fake_quant)
"#,
        ),
    ];

    for &(name, src) in error_probes {
        assert_strict_error(name, src);
    }
}

#[test]
fn rf07_and_rf09_tona_fmt_fix_rewrites_copy_override_order5_and_undocumented_names() {
    // 1. `75%` outside `[...]` -> `0.75`
    let fixed_pct = tona_fmt_fix(
        r#"bpm: 120
x = Saw(cutoff: 400.hz).reverb(mix: 75%)
x [C3 _ _ _]
"#,
    );
    assert!(
        fixed_pct.contains("0.75") && !fixed_pct.contains("75%"),
        "RF-07.1: expected `75%` -> `0.75`, got:\n{fixed_pct}"
    );
    assert_zero_diags("fixed_pct_compiles", &fixed_pct);

    // 2. `k.duck [a b]` -> `k.duck(a, b)`
    let fixed_duck = tona_fmt_fix(
        r#"bpm: 120
k = Drum(#kick)
a = Saw()
b = Saw()
k.duck [a b]
k [X _ _ _]
a [C2 _ _ _]
b [C3 _ _ _]
"#,
    );
    assert!(
        fixed_duck.contains("k.duck(a, b)"),
        "RF-07.2: expected `k.duck(a, b)`, got:\n{fixed_duck}"
    );
    assert_zero_diags("fixed_duck_compiles", &fixed_duck);

    // 3. `.pitch_lock` kwargs `key:`/`formant_shift:`/`pitch_shift:` -> `root:`/`formant:`/`transpose:`
    let fixed_pl = tona_fmt_fix(
        r#"bpm: 120
vox = Voice().pitch_lock(#scale, key: C3, formant_shift: 2, pitch_shift: 2)
vox [C4 _ _ _]
"#,
    );
    assert!(
        fixed_pl.contains("root: C3")
            && fixed_pl.contains("formant: 2")
            && fixed_pl.contains("transpose: 2"),
        "RF-07.3: expected canonical `.pitch_lock` kwargs, got:\n{fixed_pl}"
    );
    assert_zero_diags("fixed_pitch_lock_compiles", &fixed_pl);

    // 4. Standalone `PitchLock(#scale)` must NOT be lowercased into invalid `pitch_lock(#scale)`
    let fixed_standalone_pl = tona_fmt_fix(
        r#"bpm: 120
p = PitchLock(#scale)
"#,
    );
    assert!(
        !fixed_standalone_pl.contains("= pitch_lock("),
        "RF-07.4: standalone `PitchLock(...)` must not be corrupted into `= pitch_lock(...)`, got:\n{fixed_standalone_pl}"
    );

    // 5. `tona_fmt` keeps `kick2 = kick { decay: 80ms }` in Order 5 AFTER `kick = Drum(...)`
    let copy_override_src = r#"bpm: 128
riff = [C3 _ Eb3 G3]
kick = Drum(#kick, punch: 0.85, decay: 220ms)
kick2 = kick { decay: 80ms }
bass = Saw(cutoff: 320hz)
#v 4bars {
    kick [X _ _ _]
    kick2 [_ _ x _]
    bass riff
}
"#;
    let formatted = tona_fmt(copy_override_src);
    let riff_pos = formatted.find("riff").expect("riff present in formatted");
    let kick_pos = formatted
        .find("kick  =")
        .or_else(|| formatted.find("kick ="))
        .expect("kick present in formatted");
    let kick2_pos = formatted
        .find("kick2 =")
        .expect("kick2 present in formatted");
    assert!(
        riff_pos < kick_pos && kick_pos < kick2_pos,
        "RF-07.5: `kick2 = kick {{ ... }}` must stay in Order 5 after `kick = Drum(...)`, got:\n{formatted}"
    );
    assert_eq!(
        tona_fmt(&formatted),
        formatted,
        "RF-07.5: tona_fmt must be idempotent on track copy-override"
    );
    assert_zero_diags("copy_override_formatted_compiles", &formatted);

    // 6. `docs/reference/undocumented_names.md` must omit removed Appendix B `tune` and `dotted`
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let undoc_path = manifest_dir.join("../../docs/reference/undocumented_names.md");
    let undoc = match fs::read_to_string(&undoc_path) {
        Ok(text) => text,
        Err(err) => panic!("Failed to read {}: {err}", undoc_path.display()),
    };
    assert!(
        !undoc.contains("brightness / q / tune") && !undoc.contains("measures / dotted"),
        "RF-09.4: docs/reference/undocumented_names.md still lists removed Appendix B `tune` or `dotted`"
    );
}

fn ensure_flm_voice_cache_for_spec_tests() {
    if audio_engine::dsp::vocal_synth::is_ferrislm_pocket_tts_available() {
        return;
    }
    let cache_dir = std::env::temp_dir().join("flm_voice_cache");
    if let Err(err) = fs::create_dir_all(&cache_dir) {
        panic!("Failed to create {}: {err}", cache_dir.display());
    }
    let seed_wav = cache_dir.join("flm_pocket_conformance_seed.wav");
    if !seed_wav.exists() {
        let sample_src =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/samples/vocal_chop_1.wav");
        if let Err(err) = fs::copy(&sample_src, &seed_wav) {
            panic!(
                "Failed to copy {} to {}: {err}",
                sample_src.display(),
                seed_wav.display()
            );
        }
    }
    // SAFETY: Test-scoped initialization of FLM_VOICE_CACHE_DIR so `model: #flm` snippets compile cleanly.
    unsafe {
        std::env::set_var("FLM_VOICE_CACHE_DIR", &cache_dir);
    }
}

fn extract_fenced_tona_blocks(markdown: &str) -> Vec<(usize, String)> {
    let mut blocks = Vec::new();
    let mut in_block = false;
    let mut start_line = 0_usize;
    let mut current = String::new();

    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim();
        if !in_block && trimmed == "```tona" {
            in_block = true;
            start_line = idx + 1;
            current.clear();
        } else if in_block && trimmed == "```" {
            in_block = false;
            blocks.push((start_line, current.clone()));
        } else if in_block {
            current.push_str(line);
            current.push('\n');
        }
    }
    blocks
}

fn collect_doc_block_failures(doc_label: &str, blocks: &[(usize, String)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (idx, (start_line, block)) in blocks.iter().enumerate() {
        let res = compile(block);
        let bad_diags: Vec<_> = res
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
            .collect();
        if !bad_diags.is_empty() {
            failures.push(format!(
                "{doc_label} block #{} (L{start_line}) emitted compile diagnostics: {bad_diags:?}",
                idx + 1
            ));
        }
        let formatted = format_script(block);
        if formatted != *block {
            failures.push(format!(
                "{doc_label} block #{} (L{start_line}) failed format_script(&block) == block:\n--- ACTUAL ---\n{block}--- FORMATTED ---\n{formatted}",
                idx + 1
            ));
        }
    }
    failures
}

#[test]
fn rf08_all_spec_and_grammar_tona_blocks_compile_and_pass_tona_fmt_check() {
    ensure_flm_voice_cache_for_spec_tests();
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let spec_content = match fs::read_to_string(manifest_dir.join("SPEC.md")) {
        Ok(s) => s,
        Err(err) => panic!("Failed to read SPEC.md: {err}"),
    };
    let grammar_content = match fs::read_to_string(manifest_dir.join("GRAMMAR.md")) {
        Ok(s) => s,
        Err(err) => panic!("Failed to read GRAMMAR.md: {err}"),
    };

    let spec_blocks = extract_fenced_tona_blocks(&spec_content);
    let grammar_blocks = extract_fenced_tona_blocks(&grammar_content);
    assert_eq!(
        spec_blocks.len(),
        27,
        "Expected 27 fenced ```tona blocks in SPEC.md"
    );
    assert_eq!(
        grammar_blocks.len(),
        10,
        "Expected 10 fenced ```tona blocks in GRAMMAR.md"
    );

    let mut failures = collect_doc_block_failures("SPEC.md", &spec_blocks);
    failures.extend(collect_doc_block_failures("GRAMMAR.md", &grammar_blocks));

    assert!(
        failures.is_empty(),
        "RF-08: {} fenced tona block check(s) failed:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

#[test]
fn rf09_spec_clarity_headings_flm_rvq_preservation_and_zero_contradictions() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let spec = match fs::read_to_string(manifest_dir.join("SPEC.md")) {
        Ok(s) => s,
        Err(err) => panic!("Failed to read SPEC.md: {err}"),
    };

    let line_count = spec.lines().count();
    assert!(
        line_count < 1180,
        "SPEC.md must remain strictly < 1,180 lines (got {line_count})"
    );

    for sec_num in 1..=20 {
        let prefix = format!("\n## {sec_num}. ");
        assert!(
            spec.contains(&prefix),
            "SPEC.md missing section heading `## {sec_num}. `"
        );
    }
    for appendix in [
        "# Appendix A — Grammar summary",
        "# Appendix B — Removed spellings",
        "# Appendix C — Moved out of this spec",
    ] {
        assert!(spec.contains(appendix), "SPEC.md missing `{appendix}`");
    }

    // Preserve ML.73 #flm_rvq / #edge0 content in §14.4
    assert!(
        spec.contains("#flm_rvq") && spec.contains("#edge0"),
        "SPEC.md §14.4 must preserve ML.73 #flm_rvq and #edge0 documentation"
    );

    // RF-09.1..4 clarity & zero compiler contradictions
    assert!(
        !spec.contains("pan(-0.3)"),
        "RF-09.3: SPEC.md §8.2 must not use removed `pan(-0.3)` illustration"
    );
    assert!(
        !spec.contains("`scene:` aliases `palette:` `preset:`")
            && spec.contains("`palette:` / `preset:` on `VideoOut`")
            && spec.contains("`theme:` / `scene:`"),
        "RF-09.2: Appendix B Row 24 must map `palette:` -> `theme:` and `preset:` -> `scene:`"
    );
    assert!(
        spec.contains("Voice(phrase: ..., bars:, line_dur:, pitch:, slice:)"),
        "RF-09.4: SPEC.md §14.4 must document speech-phrase `Voice(phrase: ..., bars:, line_dur:, pitch:, slice:)`"
    );
    let Some(app_b_idx) = spec.find("# Appendix B — Removed spellings") else {
        panic!("Appendix B heading missing");
    };
    let app_b = &spec[app_b_idx..];
    let Some(voice_row) = app_b
        .lines()
        .find(|l| l.contains("`Voice(\"words\", ...)`"))
    else {
        panic!("Appendix B Voice row missing");
    };
    assert!(
        voice_row.contains("`voice(...)`")
            && voice_row.contains("`[\"we\", \"are\"]`")
            && !voice_row.contains("`bars:`")
            && !voice_row.contains("`line_dur:`")
            && !voice_row.contains("`pitch:`")
            && !voice_row.contains("`slice:`"),
        "RF-09.4: Appendix B Row 19 must keep `voice(...)` and lyric arrays while omitting live speech-phrase kwargs: {voice_row}"
    );

    // Formatter edge-case guards for SPEC.md §17 (`///` doc comment) and §5.4 (`.vel(0.3 -> 1)`)
    let doc_preset = r#"/// Warm electric piano.
preset Rhodes = PolySynth(waveform: #tine_piano)
"#;
    assert_eq!(format_script(doc_preset), doc_preset);
    let ornaments = "lead.arp(\n    Cm9,\n    1/16,\n    mode: #updown,\n    octaves: 2,\n)\nsnare.roll(16, dur: 2bars).vel(0.3 -> 1)\n";
    assert_eq!(format_script(ornaments), ornaments);
}

#[test]
fn rf02_4_lfo_snh_and_smooth_random_compile_and_modulate_distinctly() {
    let base_script = r#"bpm: 120
mastering: #raw
automix: false
lead = Saw(cutoff: 1200hz, filter_env_amount: 0, vel_to_cutoff: 0, sustain: 1.0)
#v 1bar {
    lead [C3:16]
}
"#;
    let snh_script = r#"bpm: 120
mastering: #raw
automix: false
wob = Lfo(rate: 4hz, shape: #snh)
lead = Saw(cutoff: 1200hz, filter_env_amount: 0, vel_to_cutoff: 0, sustain: 1.0)
wob * 600hz -> lead.cutoff
#v 1bar {
    lead [C3:16]
}
"#;
    let smooth_script = r#"bpm: 120
mastering: #raw
automix: false
wob = Lfo(rate: 4hz, shape: #smooth_random)
lead = Saw(cutoff: 1200hz, filter_env_amount: 0, vel_to_cutoff: 0, sustain: 1.0)
wob * 600hz -> lead.cutoff
#v 1bar {
    lead [C3:16]
}
"#;

    assert_zero_diags("lfo_snh_named", snh_script);
    assert_zero_diags("lfo_smooth_random_named", smooth_script);
    assert_zero_diags(
        "lfo_snh_and_smooth_random_positional",
        r#"bpm: 120
a = Lfo(4hz, 0.8, #snh)
b = Lfo(4hz, 0.8, #smooth_random)
"#,
    );

    let (base_l, _) = render_pcm(base_script, 1.8);
    let (snh_l, _) = render_pcm(snh_script, 1.8);
    let (smooth_l, _) = render_pcm(smooth_script, 1.8);

    assert!(
        slice_rms(&snh_l, 0.05, 1.7) > 0.02 && slice_rms(&smooth_l, 0.05, 1.7) > 0.02,
        "RF-02.4: #snh and #smooth_random LFO-modulated Saw() must render non-silent audio"
    );
    let diff_snh_vs_base = max_abs_diff(&base_l, &snh_l);
    let diff_smooth_vs_base = max_abs_diff(&base_l, &smooth_l);
    let diff_snh_vs_smooth = max_abs_diff(&snh_l, &smooth_l);
    assert!(
        diff_snh_vs_base > 0.02 && diff_smooth_vs_base > 0.02 && diff_snh_vs_smooth > 0.02,
        "RF-02.4: #snh and #smooth_random must modulate distinctly vs unmodulated and each other (snh_vs_base={diff_snh_vs_base:.5}, smooth_vs_base={diff_smooth_vs_base:.5}, snh_vs_smooth={diff_snh_vs_smooth:.5})"
    );
}

#[test]
fn rf03_3_step_lock_pressure_modulates_polysynth_out_of_the_box() {
    let plain_script = r#"bpm: 120
mastering: #raw
automix: false
x = Saw()
#v 1bar {
    x [C3 C3 _ _]
}
"#;
    let press_script = r#"bpm: 120
mastering: #raw
automix: false
x = Saw()
#v 1bar {
    x [C3(pressure: 0.9) C3 _ _]
}
"#;

    assert_zero_diags("pressure_step_lock_plain", plain_script);
    assert_zero_diags("pressure_step_lock_0_9", press_script);

    let (plain_l, _) = render_pcm(plain_script, 1.2);
    let (press_l, _) = render_pcm(press_script, 1.2);

    let step1_end = ((0.45 * TEST_SAMPLE_RATE) as usize).min(plain_l.len());
    let step1_diff = max_abs_diff(&plain_l[..step1_end], &press_l[..step1_end]);
    assert!(
        slice_rms(&press_l, 0.02, 0.45) > 0.02 && step1_diff > 0.02,
        "RF-03.3: `C3(pressure: 0.9)` on default `Saw()` must audibly modulate step 1 out of the box (step1_diff={step1_diff:.6})"
    );
}

#[test]
fn rf04_1_wavetable_position_and_morph_modulate_rendered_audio() {
    let pos_0 = r#"bpm: 120
mastering: #raw
automix: false
wt = Wavetable(position: 0.0)
wt [C3:4 _ _ _]
"#;
    let pos_9 = r#"bpm: 120
mastering: #raw
automix: false
wt = Wavetable(position: 0.9)
wt [C3:4 _ _ _]
"#;
    let morph_0 = r#"bpm: 120
mastering: #raw
automix: false
wt = Wavetable(morph: 0.0)
wt [C3:4 _ _ _]
"#;
    let morph_9 = r#"bpm: 120
mastering: #raw
automix: false
wt = Wavetable(morph: 0.9)
wt [C3:4 _ _ _]
"#;

    assert_zero_diags("wavetable_position_0", pos_0);
    assert_zero_diags("wavetable_position_9", pos_9);
    assert_zero_diags("wavetable_morph_0", morph_0);
    assert_zero_diags("wavetable_morph_9", morph_9);

    let (pos0_l, _) = render_pcm(pos_0, 0.8);
    let (pos9_l, _) = render_pcm(pos_9, 0.8);
    let (morph0_l, _) = render_pcm(morph_0, 0.8);
    let (morph9_l, _) = render_pcm(morph_9, 0.8);

    assert!(
        slice_rms(&pos0_l, 0.05, 0.45) > 0.02 && slice_rms(&pos9_l, 0.05, 0.45) > 0.02,
        "RF-04.1: Wavetable(position:) must render non-silent audio"
    );
    let diff_pos = max_abs_diff(&pos0_l, &pos9_l);
    let diff_morph = max_abs_diff(&morph0_l, &morph9_l);
    let diff_alias_parity = max_abs_diff(&pos9_l, &morph9_l);
    assert!(
        diff_pos > 0.05 && diff_morph > 0.05 && diff_alias_parity < 1e-5,
        "RF-04.1: Wavetable position:/morph: 0.0 vs 0.9 must produce genuinely distinct PCM (diff_pos={diff_pos:.6}, diff_morph={diff_morph:.6}, alias_parity={diff_alias_parity:.6})"
    );
}
