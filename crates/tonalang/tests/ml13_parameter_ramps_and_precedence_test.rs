//! Comprehensive test suite for ML.13:
//! Perceptual-scale parameter ramps (#smooth default) & precedence
//! (`song lane > section ramp/lock > declaration default`, `SPEC.md` §11 & §13).

use tonalang::{
    compile,
    evaluator::methods::automation::{ParamUnit, RampCurve, interpolate_param_value, ramp_easing},
    types::constants::SEVERITY_WARNING,
};

#[test]
fn test_interpolate_param_value_direct_units_and_curves() {
    // 1. Log-Hz interpolation
    // 100 Hz to 1600 Hz (4 octaves). Midpoint t = 0.5 in log space should be 400 Hz (2 octaves up).
    let mid_lin_curve = interpolate_param_value(100.0, 1600.0, 0.5, ParamUnit::Hz, RampCurve::Lin);
    assert!(
        (mid_lin_curve - 400.0).abs() < 1e-6,
        "Log-Hz at t=0.5 with Lin curve should be 400 Hz, got {mid_lin_curve}"
    );

    // 2. Decibel interpolation
    // -12 dB to 0 dB. Midpoint t = 0.5 in linear-dB space should be -6 dB.
    let mid_db = interpolate_param_value(-12.0, 0.0, 0.5, ParamUnit::Decibels, RampCurve::Lin);
    assert!(
        (mid_db - (-6.0)).abs() < 1e-6,
        "Decibels at t=0.5 with Lin curve should be -6 dB, got {mid_db}"
    );

    // 3. Unitless / linear interpolation
    // 0.2 to 0.8. Midpoint t = 0.5 should be 0.5.
    let mid_unitless = interpolate_param_value(0.2, 0.8, 0.5, ParamUnit::Unitless, RampCurve::Lin);
    assert!(
        (mid_unitless - 0.5).abs() < 1e-6,
        "Unitless at t=0.5 with Lin curve should be 0.5, got {mid_unitless}"
    );

    // 4. Curve easing progress u(t)
    // Smooth easing: half-cosine ease in/out
    assert_eq!(ramp_easing(0.0, RampCurve::Smooth), 0.0);
    assert!((ramp_easing(0.5, RampCurve::Smooth) - 0.5).abs() < 1e-6);
    assert_eq!(ramp_easing(1.0, RampCurve::Smooth), 1.0);

    // Exp easing: cubic u(t) = t^3
    assert_eq!(ramp_easing(0.0, RampCurve::Exp), 0.0);
    assert!((ramp_easing(0.5, RampCurve::Exp) - 0.125).abs() < 1e-6);
    assert_eq!(ramp_easing(1.0, RampCurve::Exp), 1.0);

    // Step easing: 0 for t < 1.0, 1 for t >= 1.0
    assert_eq!(ramp_easing(0.0, RampCurve::Step), 0.0);
    assert_eq!(ramp_easing(0.5, RampCurve::Step), 0.0);
    assert_eq!(ramp_easing(0.999, RampCurve::Step), 0.0);
    assert_eq!(ramp_easing(1.0, RampCurve::Step), 1.0);
}

#[test]
fn test_smooth_ramp_log_hz_and_derivatives() {
    // 400hz -> 4khz over 8bars (32 beats). Default curve is #smooth.
    let script = r"
bpm: 120
lead = Saw()
#intro 8bars {
    lead.cutoff 400hz -> 4khz over 8bars
}
song {
    #intro
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    // Endpoint values
    let val_0 = graph
        .param_at_beat("lead", "cutoff", 0.0)
        .expect("cutoff at beat 0");
    assert!(
        (val_0 - 400.0).abs() < 1e-3,
        "Expected 400 Hz at beat 0, got {val_0}"
    );

    let val_32 = graph
        .param_at_beat("lead", "cutoff", 32.0)
        .expect("cutoff at beat 32");
    assert!(
        (val_32 - 4000.0).abs() < 1e-3,
        "Expected 4000 Hz at beat 32, got {val_32}"
    );

    // Midpoint check at beat 16 (t = 0.5):
    // f(0.5) = 400 * (4000/400)^0.5 = 400 * sqrt(10) ≈ 1264.911 Hz
    let val_16 = graph
        .param_at_beat("lead", "cutoff", 16.0)
        .expect("cutoff at beat 16");
    assert!(
        (val_16 - 1264.911).abs() < 1.0,
        "Expected ~1264.91 Hz at midpoint beat 16 for #smooth log-Hz, got {val_16}"
    );

    // Smooth zero-slope derivatives at endpoints:
    // Near beat 0 (delta = 0.1 beat out of 32 beats):
    let val_eps_0 = graph
        .param_at_beat("lead", "cutoff", 0.1)
        .expect("cutoff at beat 0.1");
    let slope_0 = (val_eps_0 - val_0) / 0.1;
    // With smooth cosine, u'(0) = 0, so rate of change is tiny (< 1.5 Hz/beat vs average ~112.5 Hz/beat)
    assert!(
        slope_0 < 1.5,
        "Derivative |f'(0)| should be near 0 with smooth ease-in, got {slope_0} Hz/beat"
    );

    // Near beat 32 (delta = 0.1 beat before 32):
    let val_eps_32 = graph
        .param_at_beat("lead", "cutoff", 31.9)
        .expect("cutoff at beat 31.9");
    let slope_32 = (val_32 - val_eps_32) / 0.1;
    assert!(
        slope_32 < 5.0,
        "Derivative |f'(32)| should be near 0 with smooth ease-out, got {slope_32} Hz/beat"
    );
}

#[test]
fn test_linear_ramp_log_hz_octave_slope() {
    // 400hz -> 4khz over 8bars with explicit #lin
    let script = r"
bpm: 120
lead = Saw()
#intro 8bars {
    lead.cutoff 400hz -> 4khz over 8bars #lin
}
song {
    #intro
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    // Midpoint check at beat 16 (t = 0.5):
    let val_16 = graph
        .param_at_beat("lead", "cutoff", 16.0)
        .expect("cutoff at beat 16");
    assert!(
        (val_16 - 1264.911).abs() < 1.0,
        "Expected ~1264.91 Hz at midpoint beat 16 for #lin log-Hz, got {val_16}"
    );

    // Constant octave slope check:
    // Octave position = log2(f(t) / 400.0)
    let val_8 = graph
        .param_at_beat("lead", "cutoff", 8.0)
        .expect("cutoff at beat 8");
    let val_24 = graph
        .param_at_beat("lead", "cutoff", 24.0)
        .expect("cutoff at beat 24");
    let val_32 = graph
        .param_at_beat("lead", "cutoff", 32.0)
        .expect("cutoff at beat 32");

    let oct_8 = (val_8 / 400.0).log2();
    let oct_16 = (val_16 / 400.0).log2();
    let oct_24 = (val_24 / 400.0).log2();
    let oct_32 = (val_32 / 400.0).log2();

    let d_oct_1 = oct_8;
    let d_oct_2 = oct_16 - oct_8;
    let d_oct_3 = oct_24 - oct_16;
    let d_oct_4 = oct_32 - oct_24;

    // Each 8-beat segment should cover exactly the same octave interval
    assert!(
        (d_oct_1 - d_oct_2).abs() < 1e-4,
        "Octave slope must be constant: d1={d_oct_1}, d2={d_oct_2}"
    );
    assert!(
        (d_oct_2 - d_oct_3).abs() < 1e-4,
        "Octave slope must be constant: d2={d_oct_2}, d3={d_oct_3}"
    );
    assert!(
        (d_oct_3 - d_oct_4).abs() < 1e-4,
        "Octave slope must be constant: d3={d_oct_3}, d4={d_oct_4}"
    );
}

#[test]
fn test_linear_db_ramp() {
    // -12db -> 0db over 4bars (16 beats)
    let script = r"
bpm: 120
lead = Saw()
#intro 4bars {
    lead.gain(-12db -> 0db over 4bars)
}
song {
    #intro
}
";
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("Expected compiled graph");

    let val_0 = graph
        .param_at_beat("lead", "gain", 0.0)
        .expect("gain at beat 0");
    assert!(
        (20.0 * val_0.log10() - (-12.0)).abs() < 1e-3,
        "Expected -12 dB (~0.2512 linear) at beat 0, got {val_0}"
    );

    let val_8 = graph
        .param_at_beat("lead", "gain", 8.0)
        .expect("gain at beat 8");
    assert!(
        (20.0 * val_8.log10() - (-6.0)).abs() < 1e-3,
        "Expected -6 dB (~0.5012 linear, linear-in-dB midpoint) at beat 8, got {val_8}"
    );

    let val_16 = graph
        .param_at_beat("lead", "gain", 16.0)
        .expect("gain at beat 16");
    assert!(
        (20.0 * val_16.log10() - 0.0).abs() < 1e-3,
        "Expected 0 dB (1.0 linear) at beat 16, got {val_16}"
    );
}

#[test]
fn test_exp_and_step_curve_tags() {
    // #exp curve tag
    let exp_script = r"
bpm: 120
lead = Saw()
#intro 8bars {
    lead.cutoff 400hz -> 4khz over 8bars #exp
    lead.res 0.0 -> 1.0 over 8bars #exp
}
song {
    #intro
}
";
    let exp_res = compile(exp_script);
    assert!(
        exp_res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        exp_res.diagnostics
    );
    let exp_graph = exp_res.graph.expect("Expected compiled graph");

    // SPEC §11: #exp on positive frequency bounds applies quadratic easing in perceptual log-Hz
    // space (f(p) = from * (to / from)^(p^2)): f(8) = 400 * 10^0.0625 ≈ 461.913 Hz,
    // f(16) = 400 * 10^0.25 ≈ 711.312 Hz; unitless 0.0..1.0 uses cubic u(0.5) = 0.5^3 = 0.125.
    let exp_val_8 = exp_graph
        .param_at_beat("lead", "cutoff", 8.0)
        .expect("cutoff at beat 8");
    assert!(
        (exp_val_8 - 461.913).abs() < 1.0,
        "Expected ~461.91 Hz for #exp at quarter-point beat 8, got {exp_val_8}"
    );
    let exp_val_16 = exp_graph
        .param_at_beat("lead", "cutoff", 16.0)
        .expect("cutoff at beat 16");
    assert!(
        (exp_val_16 - 711.312).abs() < 1.0,
        "Expected ~711.31 Hz for #exp at midpoint, got {exp_val_16}"
    );
    let exp_res_16 = exp_graph
        .param_at_beat("lead", "res", 16.0)
        .expect("res at beat 16");
    assert!(
        (exp_res_16 - 0.125).abs() < 1e-3,
        "Expected 0.125 for 0..1 #exp cubic ramp at midpoint, got {exp_res_16}"
    );

    // #step curve tag
    let step_script = r"
bpm: 120
lead = Saw()
#intro 8bars {
    lead.cutoff 400hz -> 4khz over 8bars #step
}
song {
    #intro
}
";
    let step_res = compile(step_script);
    assert!(
        step_res.diagnostics.is_empty(),
        "Diagnostics: {:?}",
        step_res.diagnostics
    );
    let step_graph = step_res.graph.expect("Expected compiled graph");

    // For t < 1.0, #step stays at initial value 400 Hz
    let step_val_0 = step_graph
        .param_at_beat("lead", "cutoff", 0.0)
        .expect("cutoff at beat 0");
    assert!((step_val_0 - 400.0).abs() < 1e-3);

    let step_val_16 = step_graph
        .param_at_beat("lead", "cutoff", 16.0)
        .expect("cutoff at beat 16");
    assert!((step_val_16 - 400.0).abs() < 1e-3);

    let step_val_31 = step_graph
        .param_at_beat("lead", "cutoff", 31.9)
        .expect("cutoff at beat 31.9");
    assert!((step_val_31 - 400.0).abs() < 1e-3);

    // At t = 1.0 (beat 32), #step jumps to target value 4000 Hz
    let step_val_32 = step_graph
        .param_at_beat("lead", "cutoff", 32.0)
        .expect("cutoff at beat 32");
    assert!((step_val_32 - 4000.0).abs() < 1e-3);
}

#[test]
fn test_precedence_hierarchy_and_warning() {
    // Precedence rule (SPEC.md §11 & §13):
    // song lane > section ramp/lock > declaration default
    // Compiler must emit SEVERITY_WARNING on overlapping lane and section automation.
    let script = r"
bpm: 120
lead = Saw(cutoff: 800hz)

#verse 8bars {
    lead.cutoff 200hz -> 2khz over 8bars
}

song {
    #verse
    lead.cutoff  5: 1khz  7: 3khz
}
";
    let res = compile(script);

    // 1. Diagnostic warning check:
    // Overlapping automation between song lane (bars 5..7 = beats 16..24) and section ramp (beats 0..32)
    let has_warning = res.diagnostics.iter().any(|d| {
        d.severity == SEVERITY_WARNING
            && d.message.contains("Overlapping automation")
            && d.message.contains("lead.cutoff")
    });
    assert!(
        has_warning,
        "Expected SEVERITY_WARNING diagnostic for overlapping lane and section automation, got: {:?}",
        res.diagnostics
    );

    let graph = res.graph.expect("Expected compiled graph");

    // 2. Tier 2 (Section) wins before lane:
    // At beat 8 (in section beats 0..32, before lane start beat 16):
    // Section ramp is split around the lane: the left segment (beats 0..16) ramps
    // from 200 Hz to 632.46 Hz with #smooth easing. At beat 8 (midpoint t = 0.5 of left segment):
    // f(8) = 200 * (632.46/200)^0.5 ≈ 355.66 Hz
    let val_8 = graph
        .param_at_beat("lead", "cutoff", 8.0)
        .expect("cutoff at beat 8");
    assert!(
        (val_8 - 355.66).abs() < 2.0,
        "Tier 2: section ramp must win before lane start, expected ~355.66 Hz, got {val_8}"
    );

    // 3. Tier 1 (Lane) wins during overlap:
    // At beat 20 (midpoint of lane beats 16..24, t = 0.5):
    // Lane ramps 1000 Hz -> 3000 Hz with #smooth:
    // f(20) = 1000 * (3000/1000)^0.5 ≈ 1732.05 Hz
    // (Note: section ramp alone at beat 20 would be ~894 Hz, so lane clearly overrides)
    let val_20 = graph
        .param_at_beat("lead", "cutoff", 20.0)
        .expect("cutoff at beat 20");
    assert!(
        (val_20 - 1732.05).abs() < 2.0,
        "Tier 1: song lane must override section ramp during overlap, expected ~1732.05 Hz, got {val_20}"
    );

    // 4. Tier 3 (Declaration default) wins outside:
    // At beat 40 (after section ends at beat 32, outside all automation):
    let val_40 = graph
        .param_at_beat("lead", "cutoff", 40.0)
        .expect("cutoff at beat 40");
    assert_eq!(
        val_40, 800.0,
        "Tier 3: declaration default (800 Hz) must win outside automation"
    );
}
