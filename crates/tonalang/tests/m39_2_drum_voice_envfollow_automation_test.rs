//! M39.2 Gate R verification: Drum `+ Add Voice`, `+ EnvFollow` / LFO canonical syntax,
//! and unified meter-aware, unit/curve-preserving `song {}` automation lanes.

use tonalang::{
    compile,
    lens::{
        drums::{DrumStepState, add_drum_voice, set_drum_step_cell},
        track_stems::{
            commit_touch_automation_envelope_in_source, delete_song_automation_point_in_source,
            remove_modulator_lfo_from_source, update_modulator_depth_in_source,
            upsert_modulator_lfo_in_source,
        },
    },
    runtime::AudioRuntime,
    types::constants::SEVERITY_ERROR,
};

fn compile_error_messages(src: &str) -> Vec<String> {
    compile(src)
        .diagnostics
        .into_iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.to_string())
        .collect()
}

#[test]
fn m39_2_drum_add_voice_declares_instrument_and_mix_row_and_renders_audible_pcm() {
    let base = concat!(
        "bpm: 128\n",
        "mastering: #raw\n",
        "kick = Drum(#kick)\n",
        "mix {\n",
        "    kick 0db\n",
        "    master 0db\n",
        "}\n",
        "#intro 1bar {\n",
        "    kick [x _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n",
        "}\n",
        "song {\n",
        "    #intro\n",
        "}\n",
    );

    let added = add_drum_voice(base, Some("intro"), "clap")
        .expect("add_drum_voice should succeed for clap");
    assert!(
        added.new_source.contains("clap = Drum(#clap)"),
        "expected canonical Drum(#clap) declaration, got:\n{}",
        added.new_source
    );
    assert!(
        added.new_source.contains("clap") && added.new_source.contains("0db"),
        "expected clap mix row in mix {{}}, got:\n{}",
        added.new_source
    );
    let mix_start = added.new_source.find("mix {").expect("mix block present");
    let mix_end = added.new_source[mix_start..]
        .find('}')
        .map(|rel| mix_start + rel)
        .expect("mix block end");
    let mix_slice = &added.new_source[mix_start..mix_end];
    assert!(
        mix_slice.contains("clap") && mix_slice.contains("0db"),
        "expected clap 0db inside mix block, got:\n{mix_slice}"
    );

    let errors = compile_error_messages(&added.new_source);
    assert!(
        errors.is_empty(),
        "add_drum_voice output must compile with 0 errors, got {errors:?}\nsource:\n{}",
        added.new_source
    );

    // Toggle a hit on the newly added clap row (pattern index 1) and mute kick to confirm clap renders audible PCM.
    let with_hit = set_drum_step_cell(&added.new_source, 1, 0, DrumStepState::Accent, 1.0)
        .expect("set_drum_step_cell on clap row");
    let clap_only = with_hit.new_source.replace(
        "kick [x _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]",
        "kick [_ _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]",
    );
    let hit_errors = compile_error_messages(&clap_only);
    assert!(
        hit_errors.is_empty(),
        "clap hit script must compile with 0 errors, got {hit_errors:?}\nsource:\n{clap_only}"
    );

    let compiled = compile(&clap_only);
    let graph = compiled.graph.expect("compiled graph for clap hit");
    let mut rt = AudioRuntime::new(48_000.0);
    rt.load_graph(graph, false);
    let (left, right) = rt.render_offline(2.0);
    let peak = left
        .iter()
        .chain(right.iter())
        .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
    assert!(
        peak > 0.01,
        "newly added drum voice clap must produce audible PCM (peak={peak})\nsource:\n{clap_only}"
    );
}

#[test]
fn m39_2_envfollow_emits_canonical_envelope_follower_and_compiles_cleanly() {
    let base = concat!(
        "bpm: 128\n",
        "kick = Drum(#kick)\n",
        "lead = PolySynth(waveform: #saw, cutoff: 1200hz)\n",
        "#intro 2bars {\n",
        "    kick [x _ _ _  x _ _ _  x _ _ _  x _ _ _]\n",
        "    lead [C4 _ Eb4 _  G4 _ Bb4 _]\n",
        "}\n",
        "song {\n",
        "    #intro\n",
        "}\n",
    );

    let with_env = upsert_modulator_lfo_in_source(base, "lead", "cutoff", "EnvFollow", 2.0, 0.5);
    assert!(
        with_env.contains("EnvelopeFollower(attack: 10ms, release: 150ms)"),
        "expected canonical EnvelopeFollower constructor, got:\n{with_env}"
    );
    assert!(
        !with_env.contains("EnvFollow("),
        "must not emit invalid EnvFollow() spelling:\n{with_env}"
    );
    assert!(
        with_env.contains("kick -> env_"),
        "expected sidechain audio routing into EnvelopeFollower, got:\n{with_env}"
    );
    assert!(
        with_env.contains("-> lead.cutoff"),
        "expected modulation route into lead.cutoff, got:\n{with_env}"
    );

    let errors = compile_error_messages(&with_env);
    assert!(
        errors.is_empty(),
        "EnvFollow script must compile with 0 errors, got {errors:?}\nsource:\n{with_env}"
    );

    let updated_depth = update_modulator_depth_in_source(&with_env, "lead", Some("cutoff"), -0.5);
    let depth_errors = compile_error_messages(&updated_depth);
    assert!(
        depth_errors.is_empty(),
        "bipolar negative EnvFollow depth must compile cleanly, got {depth_errors:?}\nsource:\n{updated_depth}"
    );
    assert!(
        updated_depth.contains('-'),
        "bipolar negative depth must be reflected in modulation cable:\n{updated_depth}"
    );

    let removed = remove_modulator_lfo_from_source(&updated_depth, "lead", Some("cutoff"));
    assert!(
        !removed.contains("EnvelopeFollower("),
        "removing EnvFollow must clean up its EnvelopeFollower declaration:\n{removed}"
    );
    let removed_errors = compile_error_messages(&removed);
    assert!(
        removed_errors.is_empty(),
        "removing EnvFollow must leave valid script, got {removed_errors:?}\nsource:\n{removed}"
    );
}

#[test]
fn m39_2_master_tempo_writes_canonical_song_bpm_and_delete_targets_exact_lane() {
    let base = concat!(
        "bpm: 120\n",
        "meter: 3/4\n",
        "lead = PolySynth(waveform: #saw, cutoff: 1200hz)\n",
        "#intro 4bars {\n",
        "    lead [C4 _ Eb4 _]\n",
        "}\n",
        "song {\n",
        "    #intro\n",
        "    lead.gain 1: 0.40  2: 0.80\n",
        "    lead.cutoff 1: 400hz  2: 2400hz\n",
        "}\n",
    );

    // 1. Master tempo automation must write canonical `song { bpm ... }` honoring 3/4 meter (beat 3.0 == bar 2!),
    // never legacy `master.bpm.envelope([...])`.
    let with_bpm = commit_touch_automation_envelope_in_source(
        base,
        "master",
        "bpm",
        &[(0.0, 120.0), (3.0, 140.0)],
    );
    assert!(
        !with_bpm.contains("master.bpm.envelope"),
        "Master tempo must never emit legacy master.bpm.envelope:\n{with_bpm}"
    );
    assert!(
        with_bpm.contains("bpm") && with_bpm.contains("2: 140"),
        "expected canonical song {{ bpm 1: 120  2: 140 }} honoring 3/4 meter (3 beats = bar 2), got:\n{with_bpm}"
    );
    let bpm_errors = compile_error_messages(&with_bpm);
    assert!(
        bpm_errors.is_empty(),
        "canonical song {{ bpm ... }} must compile with 0 errors, got {bpm_errors:?}\nsource:\n{with_bpm}"
    );

    // 2. Deleting a point on `lead.cutoff` must NOT touch `lead.gain`!
    let after_del = delete_song_automation_point_in_source(&with_bpm, "lead.cutoff", 0);
    assert!(
        after_del.contains("lead.gain")
            && (after_del.contains("1: 0.4") || after_del.contains("1: 0.40")),
        "deleting point 0 on lead.cutoff must preserve lead.gain untouched:\n{after_del}"
    );
    assert!(
        !after_del.contains("400hz") && after_del.contains("2.4khz"),
        "deleting point 0 on lead.cutoff must remove 400hz and keep 2.4khz:\n{after_del}"
    );
}

#[test]
fn m39_2_lfo_tempo_sync_shape_bipolar_hz_and_chained_fx_curve_preservation() {
    use tonalang::lens::track_stems::{
        ModulatorUpsertSpec, delete_song_automation_point_by_target,
        set_song_automation_curve_by_target, upsert_modulator_in_source,
        upsert_song_automation_point_by_target,
    };

    let base = concat!(
        "bpm: 124\n",
        "meter: 3/4\n",
        "lead = PolySynth(waveform: #saw, cutoff: 1200hz).delay(mix: 0.3)\n",
        "#intro 4bars {\n",
        "    lead [C4 _ Eb4 _]\n",
        "}\n",
        "song {\n",
        "    #intro\n",
        "    lead.cutoff  1: 420hz #step  2: 2400hz #lin\n",
        "}\n",
    );

    // 1. LFO with tempo-synced rate `1/4`, shape `#tri`, bipolar `-0.5` -> `-1200hz` on `lead.cutoff`
    let with_lfo = upsert_modulator_in_source(
        base,
        &ModulatorUpsertSpec {
            ident: "lead",
            param: "cutoff",
            modulator_type: "Lfo",
            rate_expr: Some("1/4"),
            rate_hz: 2.0,
            shape: Some("#tri"),
            depth: -0.5,
            sidechain_source: None,
        },
    );
    assert!(
        with_lfo.contains("Lfo(rate: 1/4, shape: #tri)"),
        "expected tempo-synced Lfo with #tri shape, got:\n{with_lfo}"
    );
    assert!(
        with_lfo.contains("-1.2khz") || with_lfo.contains("-1200hz"),
        "expected bipolar Hz-scaled cutoff depth (-1200hz / -1.2khz), got:\n{with_lfo}"
    );
    let lfo_errors = compile_error_messages(&with_lfo);
    assert!(
        lfo_errors.is_empty(),
        "tempo-synced bipolar LFO must compile with 0 errors, got {lfo_errors:?}\nsource:\n{with_lfo}"
    );

    // 2. SetAutomationCurve on segment 1 must preserve bar 1 value (`420hz`), units (`hz`), and never reset bar 1 to `0.50`!
    let curved = set_song_automation_curve_by_target(&with_lfo, "lead.cutoff", 1, "#exp");
    assert!(
        curved.contains("1: 420hz #step"),
        "SetAutomationCurve on segment 1 must preserve bar 1 value, unit, and curve:\n{curved}"
    );
    assert!(
        curved.contains("2: 2400hz #exp") || curved.contains("2: 2.4khz #exp"),
        "SetAutomationCurve on segment 1 must update segment 1 curve to #exp preserving hz:\n{curved}"
    );
    assert!(
        !curved.contains("0.50"),
        "SetAutomationCurve must never reset bar 1 to 0.50:\n{curved}"
    );

    // 3. Upsert & delete on chained FX target `lead.delay.mix` honors 3/4 meter (beat 6.0 == bar 3!)
    let with_fx = upsert_song_automation_point_by_target(
        &curved,
        "lead.delay.mix",
        None,
        0.0,
        0.2,
        Some("#lin"),
    );
    let with_fx2 = upsert_song_automation_point_by_target(
        &with_fx,
        "lead.delay.mix",
        None,
        6.0,
        0.8,
        Some("#step"),
    );
    assert!(
        with_fx2.contains("lead.delay.mix")
            && with_fx2.contains("1: 0.2 #lin")
            && with_fx2.contains("3: 0.8 #step"),
        "expected chained FX lane lead.delay.mix at bar 1 & bar 3 (3/4 meter = 6 beats), got:\n{with_fx2}"
    );
    let fx_errors = compile_error_messages(&with_fx2);
    assert!(
        fx_errors.is_empty(),
        "chained FX automation lane must compile with 0 errors, got {fx_errors:?}\nsource:\n{with_fx2}"
    );

    let after_fx_del = delete_song_automation_point_by_target(&with_fx2, "lead.delay.mix", 0);
    assert!(
        after_fx_del.contains("lead.cutoff") && after_fx_del.contains("420hz"),
        "deleting from lead.delay.mix must not touch lead.cutoff:\n{after_fx_del}"
    );
    assert!(
        after_fx_del.contains("lead.delay.mix") && !after_fx_del.contains("1: 0.2"),
        "deleting point 0 on lead.delay.mix must remove bar 1 point and keep bar 3:\n{after_fx_del}"
    );
}
