//! Adversarial verification test suite for M3 Consolidated Milestone.
//! Authored by Challenger 2 (`m3_regate3_chal2`).

use audio_engine::dsp::oscillator::{LiteOscillator, Waveform};
use tonalang::{compile, types::CompiledGraph};

fn compile_clean(code: &str) -> CompiledGraph {
    let res = compile(code);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == tonalang::types::constants::SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Unexpected compilation errors for script:\n{code}\nDiagnostics: {errors:?}"
    );
    res.graph.expect("Expected compiled graph")
}

// =========================================================================
// 1. Empirical Dynamics Tests (X=1.0, x=0.8, o=0.35)
// =========================================================================

#[test]
fn test_drum_velocity_empirical_scaling_exactness() {
    // Test default base velocity (0.85)
    let code_default = r"
        kick = Drum(#kick)
        #part 1beat {
            kick [X x o _]
        }
    ";
    let graph = compile_clean(code_default);
    let events: Vec<_> = graph
        .events
        .iter()
        .filter(|e| e.target_id == "kick")
        .collect();

    assert_eq!(events.len(), 3, "Rest '_' should not generate an event");

    let vel_accent_x = events[0]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    let vel_x = events[1]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    let vel_o = events[2]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();

    let expected_accent_x = 0.85 * 1.0;
    let expected_x = 0.85 * 0.8;
    let expected_o = 0.85 * 0.35;

    assert!(
        (vel_accent_x - expected_accent_x).abs() < 1e-6,
        "Accent 'X' velocity expected {expected_accent_x}, got {vel_accent_x}"
    );
    assert!(
        (vel_x - expected_x).abs() < 1e-6,
        "Hit 'x' velocity expected {expected_x}, got {vel_x}"
    );
    assert!(
        (vel_o - expected_o).abs() < 1e-6,
        "Ghost 'o' velocity expected {expected_o}, got {vel_o}"
    );

    // Test explicit unit velocity scaling (`1.0 / 0.85` restores unscaled glyph velocities 1.0, 0.8, 0.35)
    let code_unit = r"
        snare = Drum(#snare)
        #part 1beat {
            snare [X x o _]
            snare.vel(1.0 / 0.85)
        }
    ";
    let graph_unit = compile_clean(code_unit);
    let snare_events: Vec<_> = graph_unit
        .events
        .iter()
        .filter(|e| e.target_id == "snare")
        .collect();

    assert_eq!(snare_events.len(), 3);
    let u_accent_x = snare_events[0]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    let u_x = snare_events[1]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();
    let u_o = snare_events[2]
        .params
        .get("velocity")
        .and_then(|v| v.as_f64())
        .unwrap();

    assert!(
        (u_accent_x - 1.0).abs() < 1e-6,
        "Unit X expected 1.0, got {u_accent_x}"
    );
    assert!((u_x - 0.8).abs() < 1e-6, "Unit x expected 0.8, got {u_x}");
    assert!((u_o - 0.35).abs() < 1e-6, "Unit o expected 0.35, got {u_o}");
}

// =========================================================================
// 2. Stress Test Phase Wrapping & Block Boundary Continuity
// =========================================================================

#[test]
fn test_lite_oscillator_phase_wrapping_and_block_boundary_continuity() {
    let sample_rate = 48000.0;
    let test_freqs = [20.0, 110.0, 440.0, 1000.0, 5000.0, 15000.0, 22000.0];
    let waveforms = [
        Waveform::Sine,
        Waveform::Saw,
        Waveform::Square,
        Waveform::Triangle,
    ];
    let block_sizes = [
        1, 3, 7, 13, 31, 63, 64, 65, 127, 128, 129, 255, 256, 257, 511, 512, 513, 1023, 1024, 1025,
    ];
    let total_samples = 4096;

    for &wave in &waveforms {
        for &freq in &test_freqs {
            let phase_inc = freq / sample_rate;

            // Generate ground truth: sample-by-sample continuous rendering
            let mut ground_truth = Vec::with_capacity(total_samples);
            let mut osc_continuous = LiteOscillator::new();
            for _ in 0..total_samples {
                ground_truth.push(osc_continuous.process_sample_pw(phase_inc, 0.5, wave));
                assert!(
                    osc_continuous.phase >= 0.0 && osc_continuous.phase < 1.0,
                    "Phase out of bounds [0, 1) during continuous run: {}",
                    osc_continuous.phase
                );
            }

            // Test across each odd and even block size
            for &block_size in &block_sizes {
                let mut block_output = Vec::with_capacity(total_samples);
                let mut osc_blocked = LiteOscillator::new();

                let mut remaining = total_samples;
                while remaining > 0 {
                    let chunk_len = remaining.min(block_size);
                    for _ in 0..chunk_len {
                        block_output.push(osc_blocked.process_sample_pw(phase_inc, 0.5, wave));
                    }
                    assert!(
                        osc_blocked.phase >= 0.0 && osc_blocked.phase < 1.0,
                        "Phase out of bounds at block boundary for block_size {}: {}",
                        block_size,
                        osc_blocked.phase
                    );
                    remaining -= chunk_len;
                }

                assert_eq!(ground_truth.len(), block_output.len());

                // Assert zero sample-level drift or discontinuity between continuous and block rendering
                for (idx, (g, b)) in ground_truth.iter().zip(block_output.iter()).enumerate() {
                    assert!(
                        (g - b).abs() < 1e-6,
                        "Mismatch at sample {idx} for wave {wave:?}, freq {freq}, block_size {block_size}: ground={g}, block={b}"
                    );
                }

                // Check boundary delta continuity
                let max_slope = (2.0 * std::f32::consts::PI * freq / sample_rate * 2.5).max(2.1);
                let mut offset = 0;
                while offset + block_size < total_samples {
                    let boundary_idx = offset + block_size;
                    let prev = block_output[boundary_idx - 1];
                    let curr = block_output[boundary_idx];
                    let delta = (curr - prev).abs();
                    assert!(
                        delta <= max_slope || wave == Waveform::Saw || wave == Waveform::Square,
                        "Boundary click exceeded max expected slope at boundary {boundary_idx} (block size {block_size}): delta={delta}, max_slope={max_slope}"
                    );
                    offset += block_size;
                }
            }
        }
    }
}

#[test]
fn test_lite_oscillator_extreme_frequencies_and_wrap_robustness() {
    let mut osc = LiteOscillator::new();
    let extreme_incs = [
        0.0, 1e-7, 0.49999, 0.5, 0.99999, 1.0, 1.5, 2.0, 10.25, 100.33,
        -0.1, // negative increment should wrap cleanly
    ];

    for &inc in &extreme_incs {
        for _ in 0..1000 {
            let s = osc.process_sample_pw(inc, 0.5, Waveform::Saw);
            assert!(
                osc.phase >= 0.0 && osc.phase < 1.0,
                "Phase {} out of [0, 1) for increment {inc}",
                osc.phase
            );
            assert!(!s.is_nan(), "Sample returned NaN for increment {inc}");
        }
    }
}

// =========================================================================
// 3. stdlib Presets and Macro Expansion Tests
// =========================================================================

#[test]
fn test_std_vs_all_presets_and_complex_expansion() {
    let script = r"
        kit: #lofi
        kit: #chillhop

        r  = TinePiano
        sb = SubBass
        ac = AcidBass
        t  = Saw().telephone()

        #intro 2bars {
            kick.four()
            r  [Cmaj7:1bar Am7:1bar]
            sb [C1:1bar A0:1bar]
            ac [C2->G2:1bar C2->F2:1bar]
        }
    ";

    let graph = compile_clean(script);
    assert!(graph.nodes.contains_key("r"), "TinePiano missing");
    assert!(graph.nodes.contains_key("sb"), "SubBass missing");
    assert!(graph.nodes.contains_key("ac"), "AcidBass missing");
    assert!(graph.nodes.contains_key("kick"), "Kit kick missing");
    assert!(
        graph.events.len() > 10,
        "Events not generated for complex section"
    );
}

#[test]
fn test_std_vs_macro_and_preset_shadowing() {
    let script = r"
        preset AcidBass = Sine(cutoff: 333hz)
        ac = AcidBass
        #part 1bar {
            ac [C2]
        }
    ";
    let graph = compile_clean(script);
    let ac_node = &graph.nodes["ac"];
    assert_eq!(
        ac_node.params.get("cutoff").and_then(|v| v.as_f64()),
        Some(333.0),
        "User preset should shadow stdlib AcidBass"
    );
}

// =========================================================================
// 4. D3 Deprecations and Diagnostic Emissions
// =========================================================================

#[test]
fn test_d3_deprecations_and_glyph_diagnostics() {
    // 1. Quoted step string should emit D3 deprecation warning
    let quoted_code = r#"
        hat = Drum(#hat_closed)
        #groove 1bar {
            hat "X _ x _ o _"
        }
    "#;
    let res = compile(quoted_code);
    let has_d3_warn = res.diagnostics.iter().any(|d| {
        d.severity == tonalang::types::constants::SEVERITY_WARNING
            && d.message
                .contains("quoted step-string is deprecated (SPEC §0.2 D3)")
    });
    assert!(has_d3_warn, "Expected D3 warning for quoted step string");

    // 2. Unquoted bracket glyph run should NOT emit any diagnostics
    let bracket_code = r"
        hat = Drum(#hat_closed)
        #groove 1bar {
            hat [X _ x _ o _]
        }
    ";
    let res_bracket = compile(bracket_code);
    assert!(
        res_bracket.diagnostics.is_empty(),
        "Expected NO diagnostics for canonical unquoted bracket run, got: {:?}",
        res_bracket.diagnostics
    );

    // 3. Melodic voice misused with drum glyphs should emit drum-only diagnostic (SPEC §5.1)
    let melodic_code = r"
        lead = PolySynth(waveform: #saw)
        #groove 1bar {
            lead [X x o _]
        }
    ";
    let res_melodic = compile(melodic_code);
    let has_melodic_diag = res_melodic.diagnostics.iter().any(|d| {
        d.severity == tonalang::types::constants::SEVERITY_ERROR
            && d.message
                .contains("accent/ghost glyphs `X`/`x`/`o` are drum-only")
    });
    assert!(
        has_melodic_diag,
        "Expected drum-only glyph error diagnostic on melodic voice, got: {:?}",
        res_melodic.diagnostics
    );
}
