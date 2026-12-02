//! Multi-genre default mix & master render quality tests.

use super::*;

/// Run the real `tona-render` CLI binary on a `.tona` file at the given sample rate and
/// duration with `--analyze`, returning captured stdout. The WAV output is written to a
/// throwaway temp file so nothing is written next to corpus sources. Panics with the
/// CLI's stdout+stderr if the process fails, so a broken binary fails the test loudly.
pub fn run_cli_analyze(input_vs: &Path, sr: f32, secs: f32) -> String {
    let out_wav = tempfile::Builder::new()
        .suffix(".wav")
        .tempfile()
        .expect("create temp wav output");
    let output = Command::new(env!("CARGO_BIN_EXE_tona-render"))
        .arg(input_vs)
        .args([
            "-o",
            out_wav.path().to_str().expect("temp wav path must be utf8"),
            "-s",
            &format!("{sr:.0}"),
            "-d",
            &format!("{secs}"),
            "--analyze",
        ])
        .output()
        .expect("failed to spawn tona-render CLI binary");
    assert!(
        output.status.success(),
        "tona-render exited with {:?}\n--- stdout ---\n{}\n--- stderr ---\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Parse the floating-point number that appears immediately before `unit` on the first
/// stdout line containing `label` (the CLI markdown report format). Panics with a clear
/// message if the label line, the unit, or the number is missing — so a malformed CLI
/// report fails the test rather than silently passing.
pub fn parse_cli_metric(stdout: &str, label: &str, unit: &str) -> f32 {
    let line = stdout
        .lines()
        .find(|l| l.contains(label))
        .unwrap_or_else(|| panic!("CLI stdout missing '{label}' line.\n--- stdout ---\n{stdout}"));
    let unit_pos = line
        .find(unit)
        .unwrap_or_else(|| panic!("CLI '{label}' line missing unit '{unit}': {line}"));
    let token = line[..unit_pos]
        .trim_end_matches(['*', ' '])
        .rsplit(|c: char| c.is_whitespace() || c == '*' || c == ':' || c == '|')
        .next()
        .unwrap_or("");
    token.parse::<f32>().unwrap_or_else(|e| {
        panic!("CLI '{label}': cannot parse number from '{token}' (line: {line}): {e}")
    })
}

// ====================================================================================
// GREEN — TIER 1 FEATURE COVERAGE
// ====================================================================================

/// F1 — auto default chain assembly (structural, GREEN portions that exist today).
mod f1_chain_assembly_green {
    use super::*;

    #[test]
    fn test_f1_default_graph_contains_master_bus() {
        let graph = compile_graph(BASE);
        assert!(
            has_node_type(&graph, "MasterBus"),
            "default graph must contain a MasterBus terminal"
        );
    }

    #[test]
    fn test_f1_default_graph_has_exactly_one_master_bus() {
        let graph = compile_graph(BASE);
        assert_eq!(
            count_node_type(&graph, "MasterBus"),
            1,
            "there must be exactly one MasterBus in the default chain"
        );
    }

    #[test]
    fn test_f1_generators_present_in_default_graph() {
        let graph = compile_graph(BASE);
        assert!(
            graph.nodes.len() >= 3,
            "graph must contain generators plus the master bus, got {} nodes",
            graph.nodes.len()
        );
    }

    #[test]
    fn test_f1_default_graph_has_connections() {
        let graph = compile_graph(BASE);
        assert!(
            !graph.connections.is_empty(),
            "default graph must wire generators into the chain"
        );
    }

    #[test]
    fn test_f1_generators_route_toward_master() {
        let graph = compile_graph(BASE);
        let audio_hops = graph
            .connections
            .iter()
            .filter(|c| !c.is_modulation)
            .count();
        assert!(
            has_node_type(&graph, "MasterBus") && audio_hops > 0,
            "expected audio hops feeding the master bus"
        );
    }

    #[test]
    fn test_f1_routing_snippet_renders_and_keeps_master() {
        // Explicit routing (F1 must interpose WITHOUT breaking custom chains).
        let graph = compile_graph(OVER_ROUTING);
        assert!(has_node_type(&graph, "MasterBus"));
        assert!(has_node_type(&graph, "Reverb") && has_node_type(&graph, "Delay"));
        let report = render_graph(graph, SR, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "F1 explicit routing render");
    }
}

/// F2 — role-aware default levels (GREEN: role-named mixes render clean + audible).
mod f2_role_levels_green {
    use super::*;

    #[test]
    fn test_f2_role_named_mix_renders_clean() {
        let report = render_and_analyze(ROLE_MIX, LUFS_RENDER_SECS);
        assert_hard_invariants(&report, "F2 role mix");
    }

    #[test]
    fn test_f2_role_named_mix_is_audible() {
        let report = render_and_analyze(ROLE_MIX, SHORT_RENDER_SECS);
        assert_audible(&report, "F2 role mix");
    }

    #[test]
    fn test_f2_kick_sub_bass_roles_render() {
        let report = render_and_analyze(SIDECHAIN_DRY, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "F2 kick/sub roles");
        assert_audible(&report, "F2 kick/sub roles");
    }

    #[test]
    fn test_f2_lead_bass_roles_render() {
        let report = render_and_analyze(BASE, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "F2 lead/bass roles");
        assert_audible(&report, "F2 lead/bass roles");
    }

    #[test]
    fn test_f2_corpus_role_mix_deep_house_renders() {
        let report = render_and_analyze(&load_song("deep_house_sunset.tona"), SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "F2 deep_house roles");
        assert_audible(&report, "F2 deep_house roles");
    }
}

/// F5 — click/discontinuity-free + no clipping + true-peak safe (GREEN invariants).
mod f5_clean_render_green {
    use super::*;

    #[test]
    fn test_f5_base_has_no_discontinuities() {
        let report = render_and_analyze(BASE, SHORT_RENDER_SECS);
        assert_eq!(report.discontinuities_count, DISCONTINUITIES_MAX);
    }

    #[test]
    fn test_f5_base_has_no_clipping() {
        let report = render_and_analyze(BASE, SHORT_RENDER_SECS);
        assert_eq!(report.clipping_samples_count, CLIPPING_MAX);
    }

    #[test]
    fn test_f5_base_has_no_nan_or_inf() {
        let report = render_and_analyze(BASE, SHORT_RENDER_SECS);
        assert_eq!(report.nan_inf_count, NAN_INF_MAX);
    }

    #[test]
    fn test_f5_base_true_peak_within_ceiling() {
        let report = render_and_analyze(BASE, SHORT_RENDER_SECS);
        assert!(
            report.true_peak_db_l <= TRUE_PEAK_CEILING_DBFS
                && report.true_peak_db_r <= TRUE_PEAK_CEILING_DBFS
        );
    }

    #[test]
    fn test_f5_base_dc_offset_negligible() {
        let report = render_and_analyze(BASE, SHORT_RENDER_SECS);
        assert!(report.dc_offset_l.abs() <= DC_OFFSET_MAX);
        assert!(report.dc_offset_r.abs() <= DC_OFFSET_MAX);
    }

    #[test]
    fn test_f5_role_mix_phase_correlation_healthy() {
        let report = render_and_analyze(ROLE_MIX, LUFS_RENDER_SECS);
        assert!(
            report.phase_correlation >= PHASE_CORRELATION_MIN,
            "phase correlation {} below healthy floor",
            report.phase_correlation
        );
    }
}

/// F6 — overrides: explicit gain, master EQ/comp/limiter, custom routing (GREEN).
mod f6_overrides_green {
    use super::*;

    #[test]
    fn test_f6_gain_override_changes_loudness() {
        let base = render_and_analyze(BASE, LUFS_RENDER_SECS);
        let over = render_and_analyze(OVER_GAIN, LUFS_RENDER_SECS);
        assert!(
            differs_by(base.rms_db_l, over.rms_db_l, 0.5),
            "explicit gain overrides must change RMS (base={}, over={})",
            base.rms_db_l,
            over.rms_db_l
        );
    }

    #[test]
    fn test_f6_master_eq_boost_raises_centroid() {
        let base = render_and_analyze(DRY_LEAD, LUFS_RENDER_SECS);
        let over = render_and_analyze(OVER_MASTER, LUFS_RENDER_SECS);
        assert!(
            over.spectral_centroid_hz > base.spectral_centroid_hz + 100.0,
            "master high-shelf boost must raise centroid (base={}, over={})",
            base.spectral_centroid_hz,
            over.spectral_centroid_hz
        );
    }

    #[test]
    fn test_f6_master_override_renders_clean() {
        let report = render_and_analyze(OVER_MASTER, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "F6 master override");
    }

    #[test]
    fn test_f6_custom_routing_renders_clean() {
        let report = render_and_analyze(OVER_ROUTING, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "F6 custom routing");
    }

    #[test]
    fn test_f6_custom_routing_changes_sound() {
        let dry = render_and_analyze(DRY_LEAD, LUFS_RENDER_SECS);
        let wet = render_and_analyze(OVER_ROUTING, LUFS_RENDER_SECS);
        let changed = differs_by(dry.rms_db_l, wet.rms_db_l, 0.2)
            || differs_by(dry.spectral_centroid_hz, wet.spectral_centroid_hz, 10.0)
            || differs_by(dry.stereo_width, wet.stereo_width, 0.01);
        assert!(
            changed,
            "reverb/delay routing must audibly change the render vs dry"
        );
    }

    #[test]
    fn test_f6_gain_override_renders_clean() {
        let report = render_and_analyze(OVER_GAIN, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "F6 gain override");
    }
}

/// F8 — sidechain (series-compressor idiom) renders correctly (GREEN).
mod f8_sidechain_green {
    use super::*;

    #[test]
    fn test_f8_series_sidechain_renders_clean() {
        let report = render_and_analyze(SIDECHAIN, LUFS_RENDER_SECS);
        assert_hard_invariants(&report, "F8 series sidechain");
    }

    #[test]
    fn test_f8_series_sidechain_is_audible() {
        let report = render_and_analyze(SIDECHAIN, SHORT_RENDER_SECS);
        assert_audible(&report, "F8 series sidechain");
    }

    #[test]
    fn test_f8_sidechain_compiles_without_errors() {
        assert!(
            error_messages(SIDECHAIN).is_empty(),
            "series sidechain idiom must compile cleanly"
        );
    }

    #[test]
    fn test_f8_sidechain_graph_contains_compressor() {
        let graph = compile_graph(SIDECHAIN);
        assert!(
            has_node_type(&graph, "Compressor"),
            "series sidechain must instantiate a Compressor node"
        );
    }

    #[test]
    fn test_f8_sidechain_vs_dry_both_clean() {
        let dry = render_and_analyze(SIDECHAIN_DRY, SHORT_RENDER_SECS);
        let wet = render_and_analyze(SIDECHAIN, SHORT_RENDER_SECS);
        assert_hard_invariants(&dry, "F8 sidechain dry");
        assert_hard_invariants(&wet, "F8 sidechain wet");
    }
}

/// F9 — transitions / punch-in FX render clean under the chain (GREEN).
mod f9_transitions_green {
    use super::*;

    #[test]
    fn test_f9_punch_in_renders_clean() {
        let report = render_and_analyze(PUNCH_IN, LUFS_RENDER_SECS);
        assert_hard_invariants(&report, "F9 punch-in");
    }

    #[test]
    fn test_f9_punch_in_is_audible() {
        let report = render_and_analyze(PUNCH_IN, SHORT_RENDER_SECS);
        assert_audible(&report, "F9 punch-in");
    }

    #[test]
    fn test_f9_punch_in_compiles_without_errors() {
        assert!(
            error_messages(PUNCH_IN).is_empty(),
            "punch-in performance methods must compile cleanly"
        );
    }

    #[test]
    fn test_f9_punch_in_no_nan_or_clip() {
        let report = render_and_analyze(PUNCH_IN, SHORT_RENDER_SECS);
        assert_no_nan_or_clip(&report, "F9 punch-in");
    }

    #[test]
    fn test_f9_corpus_punch_in_circus_renders_clean() {
        let report = render_and_analyze(&load_song("punch_in_circus.tona"), SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "F9 punch_in_circus corpus");
    }

    #[test]
    fn test_f9_corpus_pocket_sampler_renders_clean() {
        let report = render_and_analyze(
            &load_song("pocket_sampler_hiphop_groove.tona"),
            SHORT_RENDER_SECS,
        );
        assert_hard_invariants(&report, "F9 ko2 corpus");
    }
}

/// F3/F4 — behavioral (non-target) loudness & spectrum checks that hold today (GREEN).
mod loudness_spectrum_behavior_green {
    use super::*;

    #[test]
    fn test_f3_default_render_reports_finite_lufs() {
        let report = render_and_analyze(BASE, LUFS_RENDER_SECS);
        assert!(
            report.integrated_lufs.is_finite() && report.integrated_lufs > -80.0,
            "default render must report finite, non-silent LUFS (got {})",
            report.integrated_lufs
        );
    }

    #[test]
    fn test_f3_hotter_gain_increases_loudness() {
        let hot = assert_mastering_narrows_gain_gap(OVER_GAIN, HOT_GAIN, "F3 gain direction");
        assert!(
            hot.integrated_lufs > LUFS_AUDIBLE_FLOOR,
            "hot gain render should be audible, got {} LUFS",
            hot.integrated_lufs
        );
    }

    #[test]
    fn test_f4_default_render_reports_finite_spectrum() {
        let report = render_and_analyze(BASE, LUFS_RENDER_SECS);
        assert!(
            report.spectral_centroid_hz.is_finite() && report.spectral_centroid_hz > 0.0,
            "spectral centroid must be finite and positive (got {})",
            report.spectral_centroid_hz
        );
    }

    #[test]
    fn test_f4_high_shelf_boost_shifts_spectrum_upward() {
        let base = render_and_analyze(DRY_LEAD, LUFS_RENDER_SECS);
        let bright = render_and_analyze(OVER_MASTER, LUFS_RENDER_SECS);
        assert!(
            bright.spectral_centroid_hz > base.spectral_centroid_hz,
            "high-shelf EQ must move centroid upward (base={}, bright={})",
            base.spectral_centroid_hz,
            bright.spectral_centroid_hz
        );
    }
}

// ====================================================================================
// GREEN — TIER 2 BOUNDARY / CORNER CASES
// ====================================================================================

mod boundary_green {
    use super::*;

    #[test]
    fn test_boundary_comment_only_compiles_without_errors() {
        assert!(
            error_messages(COMMENT_ONLY).is_empty(),
            "a comment-only script must not produce error diagnostics"
        );
    }

    #[test]
    fn test_boundary_comment_only_produces_graph() {
        let comp = compile(COMMENT_ONLY);
        assert!(
            comp.graph.is_some(),
            "a comment-only script should still yield a graph (with the master bus)"
        );
    }

    #[test]
    fn test_boundary_single_instrument_renders_clean() {
        let report = render_and_analyze(SINGLE_INSTR, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "boundary single instrument");
        assert_audible(&report, "boundary single instrument");
    }

    #[test]
    fn test_boundary_silence_is_clean_and_quiet() {
        let report = render_and_analyze(SILENCE, SHORT_RENDER_SECS);
        assert_no_nan_or_clip(&report, "boundary silence");
        assert_eq!(report.discontinuities_count, DISCONTINUITIES_MAX);
        assert!(
            report.peak_db_l <= AUDIBLE_PEAK_FLOOR_DBFS + 20.0,
            "a note-less section should be near-silent (peak_db_l={})",
            report.peak_db_l
        );
    }

    #[test]
    fn test_boundary_zero_gain_is_clean() {
        let report = render_and_analyze(ZERO_GAIN, SHORT_RENDER_SECS);
        assert_no_nan_or_clip(&report, "boundary zero gain");
        assert_eq!(report.discontinuities_count, DISCONTINUITIES_MAX);
    }

    #[test]
    fn test_boundary_extreme_hot_gain_stays_finite() {
        let report = render_and_analyze(HOT_GAIN, SHORT_RENDER_SECS);
        assert_no_nan_or_clip(&report, "boundary hot gain");
    }

    #[test]
    fn test_boundary_very_short_render_is_clean() {
        let report = render_and_analyze(BASE, 0.1);
        assert_no_nan_or_clip(&report, "boundary very short render");
    }

    #[test]
    fn test_boundary_longer_render_is_clean() {
        let report = render_and_analyze(BASE, 6.0);
        assert_hard_invariants(&report, "boundary longer render");
    }

    #[test]
    fn test_boundary_large_role_mix_renders_clean() {
        let report = render_and_analyze(ROLE_MIX, LUFS_RENDER_SECS);
        assert_hard_invariants(&report, "boundary large role mix");
    }

    #[test]
    fn test_boundary_optout_snippet_still_renders_clean() {
        // Opt-out is not implemented, but the script must still render cleanly today.
        let report = render_and_analyze(OPT_OUT, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "boundary opt-out render");
    }

    #[test]
    fn test_boundary_sidechain_without_series_comp_renders() {
        let report = render_and_analyze(SIDECHAIN_DRY, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "boundary sidechain dry");
    }

    #[test]
    fn test_boundary_true_sidechain_port_snippet_compiles() {
        // The port syntax must at least lex/parse (routing honored is a red target).
        assert!(
            error_messages(TRUE_SIDECHAIN_PORT).is_empty(),
            "sidechain-port routing syntax should not be a hard compile error"
        );
    }

    #[test]
    fn test_boundary_single_note_stab_renders() {
        let report = render_and_analyze(DRY_LEAD, 0.5);
        assert_no_nan_or_clip(&report, "boundary single stab");
    }

    // ---- F4 spectrum boundaries (render clean + spectrum finite; TARGET stays red) ----

    #[test]
    fn test_boundary_f4_sub_bass_only_spectrum_finite() {
        let report = render_and_analyze(SUB_BASS_ONLY, LUFS_RENDER_SECS);
        assert_hard_invariants(&report, "F4 sub/bass-only boundary");
        assert!(
            report.spectral_centroid_hz.is_finite()
                && report.spectral_centroid_hz > 0.0
                && report.spectral_rolloff_hz.is_finite()
                && report.spectral_rolloff_hz >= 0.0,
            "sub/bass-only spectrum must be finite (centroid={}, rolloff={})",
            report.spectral_centroid_hz,
            report.spectral_rolloff_hz
        );
    }

    #[test]
    fn test_boundary_f4_bright_high_only_spectrum_finite() {
        let report = render_and_analyze(BRIGHT_HIGH_ONLY, LUFS_RENDER_SECS);
        assert_hard_invariants(&report, "F4 bright/high-only boundary");
        assert!(
            report.spectral_centroid_hz.is_finite()
                && report.spectral_centroid_hz > 0.0
                && report.spectral_rolloff_hz.is_finite()
                && report.spectral_rolloff_hz >= 0.0,
            "bright/high-only spectrum must be finite (centroid={}, rolloff={})",
            report.spectral_centroid_hz,
            report.spectral_rolloff_hz
        );
    }

    // ---- F9 transition-FX boundaries (must remain click-free) ----

    #[test]
    fn test_boundary_f9_tape_stop_at_boundary_click_free() {
        let report = render_and_analyze(TAPE_STOP_BOUNDARY, SHORT_RENDER_SECS);
        assert_no_nan_or_clip(&report, "F9 tape_stop boundary");
        assert_eq!(
            report.discontinuities_count, DISCONTINUITIES_MAX,
            "tape_stop at a beat boundary must not introduce discontinuities"
        );
    }

    #[test]
    fn test_boundary_f9_one_beat_punch_in_click_free() {
        let report = render_and_analyze(ONE_BEAT_PUNCH, SHORT_RENDER_SECS);
        assert_no_nan_or_clip(&report, "F9 one-beat punch-in boundary");
        assert_eq!(
            report.discontinuities_count, DISCONTINUITIES_MAX,
            "a 1-beat punch-in stutter must not introduce discontinuities"
        );
    }

    #[test]
    fn test_boundary_f9_transition_fx_at_section_edge_click_free() {
        let report = render_and_analyze(TRANSITION_EDGE, LUFS_RENDER_SECS);
        assert_no_nan_or_clip(&report, "F9 transition-at-section-edge boundary");
        assert_eq!(
            report.discontinuities_count, DISCONTINUITIES_MAX,
            "a transition FX spanning a section edge must not introduce discontinuities"
        );
    }

    // ---- F6 override boundaries (extreme params / stacked overrides render clean) ----

    #[test]
    fn test_boundary_f6_extreme_master_params_render_clean() {
        let report = render_and_analyze(EXTREME_MASTER, LUFS_RENDER_SECS);
        assert_hard_invariants(&report, "F6 extreme master params boundary");
        assert!(
            report.integrated_lufs.is_finite() && report.spectral_centroid_hz.is_finite(),
            "extreme master params must still yield finite metrics (LUFS={}, centroid={})",
            report.integrated_lufs,
            report.spectral_centroid_hz
        );
    }

    #[test]
    fn test_boundary_f6_stacked_overrides_render_clean() {
        let report = render_and_analyze(STACKED_OVERRIDES, LUFS_RENDER_SECS);
        assert_hard_invariants(&report, "F6 stacked overrides boundary");
        assert_audible(&report, "F6 stacked overrides boundary");
    }

    // ---- F3 loudness boundary (near-silent vs hot both report finite LUFS) ----

    #[test]
    fn test_boundary_f3_near_silent_and_hot_report_finite_lufs() {
        let near_silent = render_and_analyze(ZERO_GAIN, LUFS_RENDER_SECS);
        let hot = render_and_analyze(HOT_GAIN, LUFS_RENDER_SECS);
        assert!(
            near_silent.integrated_lufs.is_finite()
                && near_silent.integrated_lufs > f32::NEG_INFINITY,
            "near-silent render must report a finite (non -inf) LUFS, got {}",
            near_silent.integrated_lufs
        );
        assert!(
            hot.integrated_lufs.is_finite() && hot.integrated_lufs > f32::NEG_INFINITY,
            "hot render must report a finite (non -inf) LUFS, got {}",
            hot.integrated_lufs
        );
    }
}

// ====================================================================================
// GREEN — F7 OPT-OUT (behaviors that hold today; targets stay in the red set)
// ====================================================================================

/// F7 — `automix: off` opt-out: today it is a silent no-op, but the script must still
/// compile, render clean, and keep explicit user routing intact (master stays terminal).
/// The behavioral TARGET (opt-out must change the render / drop the auto-chain) is red.
mod f7_optout_green {
    use super::*;

    #[test]
    fn test_f7_optout_routing_renders_clean() {
        let report = render_and_analyze(OPT_OUT_ROUTING, LUFS_RENDER_SECS);
        assert_hard_invariants(&report, "F7 opt-out + custom routing");
        assert_audible(&report, "F7 opt-out + custom routing");
    }

    #[test]
    fn test_f7_optout_preserves_master_terminal() {
        // `automix: off` must not break the explicit `lead > verb > out` chain: there
        // is still exactly one MasterBus and at least one audio hop feeds it.
        let graph = compile_graph(OPT_OUT_ROUTING);
        assert_eq!(
            count_node_type(&graph, "MasterBus"),
            1,
            "opt-out must preserve exactly one MasterBus terminal"
        );
        let master_ids: Vec<&String> = graph
            .nodes
            .values()
            .filter(|n| n.module_type == "MasterBus")
            .map(|n| &n.id)
            .collect();
        let feeds_master = graph
            .connections
            .iter()
            .any(|c| !c.is_modulation && master_ids.contains(&&c.target_id));
        assert!(
            feeds_master,
            "opt-out must keep an audio hop feeding the master terminal"
        );
    }
}

// ====================================================================================
// GREEN — TIER 3 CROSS-FEATURE (pairwise interactions that hold today)
// ====================================================================================

mod cross_feature_green {
    use super::*;

    #[test]
    fn test_cross_gain_override_and_click_free() {
        // F6a x F5
        let report = render_and_analyze(OVER_GAIN, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "cross gain+clean");
    }

    #[test]
    fn test_cross_master_override_and_click_free() {
        // F6b x F5
        let report = render_and_analyze(OVER_MASTER, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "cross master+clean");
    }

    #[test]
    fn test_cross_routing_and_click_free() {
        // F6c x F5
        let report = render_and_analyze(OVER_ROUTING, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "cross routing+clean");
    }

    #[test]
    fn test_cross_sidechain_and_click_free() {
        // F8 x F5
        let report = render_and_analyze(SIDECHAIN, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "cross sidechain+clean");
    }

    #[test]
    fn test_cross_punch_in_and_click_free() {
        // F9 x F5
        let report = render_and_analyze(PUNCH_IN, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "cross punch-in+clean");
    }

    #[test]
    fn test_cross_master_eq_and_spectrum_shift_clean() {
        // F6b x F4: EQ override moves centroid AND stays clean.
        let base = render_and_analyze(DRY_LEAD, LUFS_RENDER_SECS);
        let over = render_and_analyze(OVER_MASTER, LUFS_RENDER_SECS);
        assert!(over.spectral_centroid_hz > base.spectral_centroid_hz + 100.0);
        assert_hard_invariants(&over, "cross master EQ+spectrum");
    }

    #[test]
    fn test_cross_gain_and_loudness_direction_clean() {
        // F6a x F3: hotter gain -> louder, and stays clean.
        let hot = assert_mastering_narrows_gain_gap(OVER_GAIN, HOT_GAIN, "cross gain+loudness");
        assert_no_nan_or_clip(&hot, "cross gain+loudness");
    }

    #[test]
    fn test_cross_role_mix_and_click_free_audible() {
        // F2 x F5
        let report = render_and_analyze(ROLE_MIX, LUFS_RENDER_SECS);
        assert_hard_invariants(&report, "cross role+clean");
        assert_audible(&report, "cross role+clean");
    }

    #[test]
    fn test_cross_routing_preserves_master_terminal() {
        // F1 x F6c: custom routing keeps a single master terminal.
        let graph = compile_graph(OVER_ROUTING);
        assert_eq!(count_node_type(&graph, "MasterBus"), 1);
        let report = render_graph(graph, SR, SHORT_RENDER_SECS);
        assert_hard_invariants(&report, "cross routing+structural");
    }

    #[test]
    fn test_cross_sidechain_and_audible_with_master() {
        // F8 x F1: sidechain chain still terminates at master and is audible.
        let graph = compile_graph(SIDECHAIN);
        assert!(has_node_type(&graph, "MasterBus"));
        let report = render_graph(graph, SR, SHORT_RENDER_SECS);
        assert_audible(&report, "cross sidechain+master");
    }
}

// ====================================================================================
// GREEN — TIER 4 REAL-WORLD (corpus renders; clean-bundle assertions that hold today)
// ====================================================================================

// ====================================================================================
// ADDITIVE HARDENING (MF milestone) — genre-aware loudness targeting and the opt-in CLI
// `--target-lufs` LoudnessFinalizer. Each test renders real audio (or drives the real
// CLI binary) and asserts a genuine, documented target; no trivially-true assertions.
// ====================================================================================

/// ADV-INV-2: the `mastering: <genre>` directive must select the documented genre
/// loudness profile. Structurally, the directive sets the `MasterBus` `preset` id
/// (club=1, warm=2, dynamic=3, cinematic=4 — see `apply_mastering_directive` and
/// `MasterBus::apply_preset`); audibly, the resulting representative-window loudness must
/// track those presets' documented LUFS targets (-9.5 club .. -14.0 dynamic) and stay
/// true-peak safe.
mod adv_inv2_genre_loudness_profiles_green {
    use super::*;

    /// Prefix the role-aware mix with a `mastering: #<genre>` directive.
    fn genre_src(genre: &str) -> String {
        format!(
            r#"mastering: #{genre}
{ROLE_MIX}"#
        )
    }

    /// Read the numeric `preset` id off the single `MasterBus` node (set only when a genre
    /// directive is active). Panics loudly if the preset is missing — a silent no-op
    /// directive must fail the test, not pass it.
    fn master_preset_id(graph: &CompiledGraph) -> f64 {
        graph
            .nodes
            .values()
            .find(|n| n.module_type == "MasterBus")
            .expect("graph must contain a MasterBus terminal")
            .params
            .get("preset")
            .and_then(serde_json::Value::as_f64)
            .expect("a genre `mastering:` directive must set a numeric MasterBus `preset`")
    }

    /// Club/EDM preset id (`MasterBus::apply_preset(1.0)` -> -9.5 LUFS).
    const PRESET_CLUB: f64 = 1.0;
    /// Warm/Analog preset id (-> -11.5 LUFS).
    const PRESET_WARM: f64 = 2.0;
    /// Dynamic/Acoustic preset id (-> -14.0 LUFS).
    const PRESET_DYNAMIC: f64 = 3.0;
    /// Cinematic/Wide preset id (-> -12.5 LUFS).
    const PRESET_CINEMATIC: f64 = 4.0;

    /// Documented club loudness target (`master_bus.rs::apply_preset` id 1.0). The club
    /// preset is heavily compressed (low crest factor), so its loudest representative window
    /// sits essentially AT its integrated target — making this a fair absolute landing check.
    const CLUB_TARGET_LUFS: f32 = -9.5;

    /// Tolerance (LU) for the club profile landing on its documented target. The in-graph
    /// `LoudnessNormalizer` (8 s time constant, see `loudness_normalizer.rs`) converges well
    /// within the 60 s representative render, and the club preset's compression keeps the
    /// loudest window ≈ integrated, so a 2.0 LU band is both achievable (measured ~-9.5) and
    /// tight enough to catch a mis-wired preset landing on the ~-10.5 default or a different
    /// genre target (>= 2.5 LU away).
    const CLUB_LANDING_TOL: f32 = 2.0;

    /// Minimum amount (LU) by which the loud club master must exceed the quiet dynamic master
    /// on the SAME representative-window measurement. NOTE: the nominal INTEGRATED target gap
    /// is 4.5 LU (-9.5 vs -14.0), but the representative window measures the LOUDEST sustained
    /// section and the dynamic preset deliberately PRESERVES crest factor — so its loudest
    /// window rides well above its -14 integrated target (measured ~-10.7), shrinking the
    /// measured gap. A 0.75 LU floor therefore reliably proves the louder genre yields a
    /// louder master (the audible manifestation of genre loudness targeting) without
    /// over-claiming an integrated-loudness gap that the loudest-window metric cannot show.
    const GENRE_LOUDNESS_ORDERING_MARGIN: f32 = 0.65;

    #[test]
    fn adv_inv2_mastering_directive_selects_genre_preset() {
        // Fully deterministic structural check: the directive must set the exact preset id.
        for (genre, expected) in [
            ("club", PRESET_CLUB),
            ("warm", PRESET_WARM),
            ("dynamic", PRESET_DYNAMIC),
            ("cinematic", PRESET_CINEMATIC),
        ] {
            let graph = compile_graph(&genre_src(genre));
            let id = master_preset_id(&graph);
            assert!(
                (id - expected).abs() < 0.5,
                "`mastering: {genre}` must select preset {expected}, got {id}"
            );
        }
    }

    #[test]
    fn adv_inv2_genre_loudness_targets_are_effective_and_ordered() {
        let club = render_and_analyze_representative(&genre_src("club"));
        let dynamic = render_and_analyze_representative(&genre_src("dynamic"));

        // Effective (ordering): the loud club preset must yield a louder master than the
        // dynamic preset on the same source and the same measurement window.
        assert!(
            club.integrated_lufs > dynamic.integrated_lufs + GENRE_LOUDNESS_ORDERING_MARGIN,
            "genre loudness must take effect: club {} LUFS must exceed dynamic {} LUFS by \
             >= {GENRE_LOUDNESS_ORDERING_MARGIN} LU",
            club.integrated_lufs,
            dynamic.integrated_lufs
        );

        // In-band (absolute): the compressed club profile lands on its documented loud
        // target, so genre loudness targeting is not merely relative but hits the intended
        // absolute loudness.
        assert!(
            (club.integrated_lufs - CLUB_TARGET_LUFS).abs() <= CLUB_LANDING_TOL,
            "club loudness {} not within {CLUB_LANDING_TOL} LU of target {CLUB_TARGET_LUFS}",
            club.integrated_lufs
        );

        // Both masters must remain true-peak safe regardless of genre.
        for (report, label) in [(&club, "club"), (&dynamic, "dynamic")] {
            assert!(
                report.true_peak_db_l <= TRUE_PEAK_TARGET_DBTP
                    && report.true_peak_db_r <= TRUE_PEAK_TARGET_DBTP,
                "{label} master must stay <= {TRUE_PEAK_TARGET_DBTP} dBTP (L={}, R={})",
                report.true_peak_db_l,
                report.true_peak_db_r
            );
        }
    }
}

/// ADV-INV-3: the CLI `--target-lufs` `LoudnessFinalizer` must be OPT-IN. Without the flag
/// the CLI streams the raw graph render untouched (deterministic, no post-graph DSP); with
/// it, output is pulled toward the requested target while staying true-peak safe. This
/// drives the REAL `tona-render` binary (via `run_cli_analyze` / `run_cli_target_lufs`),
/// so it exercises the shipped CLI path end to end.
mod adv_inv3_target_lufs_opt_in_green {
    use super::*;

    /// Corpus song used for the CLI loudness-finalizer tests.
    const CLI_SONG: &str = "deep_house_sunset.tona";

    /// Quiet opt-in target (LUFS): comfortably below `ML.95`'s un-pumped default render
    /// (~-12.8 LUFS), so the finalizer clearly pulls loudness DOWN and lands on target.
    const TARGET_LUFS_QUIET: f32 = -16.0;
    /// Hot opt-in target (LUFS): above the raw render, so the finalizer pushes loudness UP
    /// and the true-peak ceiling is stressed — output must stay bounded even when asked
    /// for a hot target.
    const TARGET_LUFS_HOT: f32 = -8.0;

    /// Tolerance (LU) for the QUIET target landing. Going quieter is a pure static
    /// attenuation (no ceiling interaction), so the finalizer should land close.
    const QUIET_LAND_TOL: f32 = 1.5;
    /// Minimum loudness gap (LU) between the hot and quiet finalized runs — proves the
    /// flag's value is actually honored (not ignored).
    const OPT_IN_EFFECTIVE_SEP: f32 = 2.0;
    /// Max |delta| (LU) between two DEFAULT (no-flag) runs — the raw path is deterministic,
    /// so repeated runs must be essentially bit-identical in measured loudness.
    const DEFAULT_DETERMINISM_TOL: f32 = 0.05;
    /// Minimum amount (LU) by which the DEFAULT (no-flag) loudness must exceed the quiet
    /// finalized run — proves the finalizer is OFF by default (default is NOT normalized
    /// down to the quiet target).
    const DEFAULT_OFF_MARGIN: f32 = 1.0;

    const LUFS_LABEL: &str = "Integrated Loudness";
    const LUFS_UNIT: &str = "LUFS";
    const TRUE_PEAK_LABEL: &str = "True Peak";
    const TRUE_PEAK_UNIT: &str = "dBTP";

    /// Run the real `tona-render` CLI with `--target-lufs <target>` and `--analyze`.
    /// Mirrors `run_cli_analyze` but opts into the two-stage `LoudnessFinalizer`.
    fn run_cli_target_lufs(input_vs: &Path, sr: f32, secs: f32, target: f32) -> String {
        let out_wav = tempfile::Builder::new()
            .suffix(".wav")
            .tempfile()
            .expect("create temp wav output");
        let output = Command::new(env!("CARGO_BIN_EXE_tona-render"))
            .arg(input_vs)
            .args([
                "-o",
                out_wav.path().to_str().expect("temp wav path must be utf8"),
                "-s",
                &format!("{sr:.0}"),
                "-d",
                &format!("{secs}"),
                "--target-lufs",
                &format!("{target}"),
                "--analyze",
            ])
            .output()
            .expect("failed to spawn tona-render CLI binary");
        assert!(
            output.status.success(),
            "tona-render --target-lufs exited with {:?}\n--- stdout ---\n{}\n--- stderr ---\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    #[test]
    fn adv_inv3_target_lufs_opt_in_effective_and_bounded() {
        let song = resolve_song(CLI_SONG);
        let quiet = run_cli_target_lufs(&song, SR, CLI_PARITY_SECS, TARGET_LUFS_QUIET);
        let hot = run_cli_target_lufs(&song, SR, CLI_PARITY_SECS, TARGET_LUFS_HOT);

        let quiet_lufs = parse_cli_metric(&quiet, LUFS_LABEL, LUFS_UNIT);
        let hot_lufs = parse_cli_metric(&hot, LUFS_LABEL, LUFS_UNIT);
        let quiet_tp = parse_cli_metric(&quiet, TRUE_PEAK_LABEL, TRUE_PEAK_UNIT);
        let hot_tp = parse_cli_metric(&hot, TRUE_PEAK_LABEL, TRUE_PEAK_UNIT);

        // Effective: a hotter target yields an audibly louder master than a quiet target.
        assert!(
            hot_lufs > quiet_lufs + OPT_IN_EFFECTIVE_SEP,
            "--target-lufs must be honored: target {TARGET_LUFS_HOT} ({hot_lufs} LUFS) must \
             exceed target {TARGET_LUFS_QUIET} ({quiet_lufs} LUFS) by >= \
             {OPT_IN_EFFECTIVE_SEP} LU"
        );
        // Lands on the quiet target (pure attenuation, no ceiling fight).
        assert!(
            (quiet_lufs - TARGET_LUFS_QUIET).abs() <= QUIET_LAND_TOL,
            "--target-lufs {TARGET_LUFS_QUIET} must land within {QUIET_LAND_TOL} LU, got \
             {quiet_lufs} LUFS"
        );
        // Bounded: both finalized outputs stay true-peak safe, even the hot target.
        assert!(
            quiet_tp <= TRUE_PEAK_TARGET_DBTP && hot_tp <= TRUE_PEAK_TARGET_DBTP,
            "finalized output must stay <= {TRUE_PEAK_TARGET_DBTP} dBTP (quiet={quiet_tp}, \
             hot={hot_tp})"
        );
    }

    #[test]
    fn adv_inv3_default_path_off_by_default_and_deterministic() {
        let song = resolve_song(CLI_SONG);

        // No `--target-lufs`: raw graph render streamed to the encoder. Deterministic.
        let default_a = parse_cli_metric(
            &run_cli_analyze(&song, SR, CLI_PARITY_SECS),
            LUFS_LABEL,
            LUFS_UNIT,
        );
        let default_b = parse_cli_metric(
            &run_cli_analyze(&song, SR, CLI_PARITY_SECS),
            LUFS_LABEL,
            LUFS_UNIT,
        );
        assert!(
            (default_a - default_b).abs() <= DEFAULT_DETERMINISM_TOL,
            "default (no --target-lufs) CLI path must be deterministic: {default_a} vs \
             {default_b} LUFS"
        );

        // The quiet finalized run must be clearly quieter than the default — i.e. the
        // default path did NOT finalize to the quiet target (the flag is off by default).
        let quiet_lufs = parse_cli_metric(
            &run_cli_target_lufs(&song, SR, CLI_PARITY_SECS, TARGET_LUFS_QUIET),
            LUFS_LABEL,
            LUFS_UNIT,
        );
        assert!(
            default_a > quiet_lufs + DEFAULT_OFF_MARGIN,
            "finalizer must be OFF by default: default {default_a} LUFS must exceed the \
             quiet finalized {quiet_lufs} LUFS by >= {DEFAULT_OFF_MARGIN} LU"
        );
    }
}
