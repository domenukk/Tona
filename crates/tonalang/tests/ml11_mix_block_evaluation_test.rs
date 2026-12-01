//! Comprehensive test suite for ML.11:
//! Parse, evaluate, format, and lower the `mix { }` block and return buses (`SPEC.md` §10, `TODO_TONALANG.md` §ML.11).

use tonalang::{
    compile,
    formatter::tona_fmt,
    runtime::AudioRuntime,
    types::{DiagnosticCode, ast::Statement},
};

fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|&s| s * s).sum();
    (sum / samples.len() as f32).sqrt()
}

fn compute_peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |max, &s| max.max(s.abs()))
}

#[test]
fn test_spec_mix_block_ast_and_property_parsing() {
    let script = r"
kick  = Drum(#kick)
snare = Drum(#snare)
hats  = Drum(#hat_closed)
bass  = Saw(cutoff: 300hz)
pad   = Saw(cutoff: 500hz)
lead  = Saw(cutoff: 1200hz)
drums = Bus(kick, snare, hats).compress(ratio: 4, thresh: -16db)
space = Bus().reverb(room: 0.9)

mix {
    kick    -1.5db
    snare   -3db   space: -10db
    hats    -8db   pan: 0.2
    drums   -1db
    bass    -4db
    pad     -9db   space: -6db   mute
    lead    -6db   space: -14db  color: #amber
    space   -8db
    master  -2db
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );

    let mix_stmt = res
        .ast
        .as_ref()
        .expect("Program AST should exist")
        .body
        .iter()
        .find_map(|s| match s {
            Statement::Mix(mb) => Some(mb),
            _ => None,
        })
        .expect("Program must contain Statement::Mix");

    assert_eq!(mix_stmt.rows.len(), 9, "mix block must parse 9 rows");

    // Row 0: kick -1.5db
    let r0 = &mix_stmt.rows[0];
    assert_eq!(r0.target, "kick");
    assert_eq!(r0.gain_db, Some(-1.5));
    assert!(r0.pan().is_none());
    assert_eq!(r0.sends().count(), 0);
    assert!(!r0.is_muted());

    // Row 1: snare -3db space: -10db
    let r1 = &mix_stmt.rows[1];
    assert_eq!(r1.target, "snare");
    assert_eq!(r1.gain_db, Some(-3.0));
    let r1_sends: Vec<_> = r1.sends().collect();
    assert_eq!(r1_sends.len(), 1);
    assert_eq!(r1_sends[0].bus, "space");
    assert_eq!(r1_sends[0].gain_db, -10.0);

    // Row 2: hats -8db pan: 0.2
    let r2 = &mix_stmt.rows[2];
    assert_eq!(r2.target, "hats");
    assert_eq!(r2.gain_db, Some(-8.0));
    assert!((r2.pan().unwrap() - 0.2).abs() < 1e-5);

    // Row 5: pad -9db space: -6db mute
    let r5 = &mix_stmt.rows[5];
    assert_eq!(r5.target, "pad");
    assert_eq!(r5.gain_db, Some(-9.0));
    assert!(r5.is_muted());
    let r5_sends: Vec<_> = r5.sends().collect();
    assert_eq!(r5_sends.len(), 1);
    assert_eq!(r5_sends[0].bus, "space");
    assert_eq!(r5_sends[0].gain_db, -6.0);

    // Row 6: lead -6db space: -14db color: #amber
    let r6 = &mix_stmt.rows[6];
    assert_eq!(r6.target, "lead");
    assert_eq!(r6.gain_db, Some(-6.0));
    assert_eq!(r6.color(), Some("amber"));

    // Row 8: master -2db
    let r8 = &mix_stmt.rows[8];
    assert_eq!(r8.target, "master");
    assert_eq!(r8.gain_db, Some(-2.0));
    assert!(r8.is_master());
}

#[test]
fn test_solo_in_mix_block_rejected_with_diagnostic() {
    let script_trailing_solo = r"
kick = Drum(#kick)
mix {
    kick -3db solo
}
";
    let res = compile(script_trailing_solo);
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::SoloInMixBlock)),
        "Expected SoloInMixBlock diagnostic for trailing solo, got: {:?}",
        res.diagnostics
    );
    let diag = res
        .diagnostics
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::SoloInMixBlock))
        .unwrap();
    assert!(
        diag.message
            .contains("'solo' is not allowed inside 'mix { }'"),
        "Message should explain solo constraint: {}",
        diag.message
    );

    let script_leading_solo = r"
kick = Drum(#kick)
mix {
    solo kick -3db
}
";
    let res2 = compile(script_leading_solo);
    assert!(
        res2.diagnostics
            .iter()
            .any(|d| d.code == Some(DiagnosticCode::SoloInMixBlock)),
        "Expected SoloInMixBlock diagnostic for leading solo, got: {:?}",
        res2.diagnostics
    );
}

#[test]
fn test_mix_block_track_gain_attenuation_audio_render() {
    let script_loud = r"
synth = Saw(cutoff: 400hz)
#beat 1bar {
    synth [C3 _ _ _]
}
mix {
    synth -6db
}
";

    let script_quiet = r"
synth = Saw(cutoff: 400hz)
#beat 1bar {
    synth [C3 _ _ _]
}
mix {
    synth -12db
}
";

    let sr = 44100.0;
    let res_loud = compile(script_loud);
    assert!(
        res_loud.diagnostics.is_empty(),
        "{:?}",
        res_loud.diagnostics
    );
    let mut rt_loud = AudioRuntime::new(sr);
    rt_loud.load_graph(res_loud.graph.unwrap(), false);
    let (l_loud, r_loud) = rt_loud.render_offline(1.0);
    let peak_loud = compute_peak(&l_loud).max(compute_peak(&r_loud));

    let res_quiet = compile(script_quiet);
    assert!(
        res_quiet.diagnostics.is_empty(),
        "{:?}",
        res_quiet.diagnostics
    );
    let mut rt_quiet = AudioRuntime::new(sr);
    rt_quiet.load_graph(res_quiet.graph.unwrap(), false);
    let (l_quiet, r_quiet) = rt_quiet.render_offline(1.0);
    let peak_quiet = compute_peak(&l_quiet).max(compute_peak(&r_quiet));

    assert!(
        peak_loud > 0.05,
        "Loud synth should produce audible audio, got {peak_loud}"
    );
    assert!(
        peak_quiet > 0.01,
        "Quiet synth should produce audible audio, got {peak_quiet}"
    );

    let ratio = peak_quiet / peak_loud;
    // -6 dB corresponds to 10^(-6/20) ~= 0.501
    assert!(
        (ratio - 0.501).abs() < 0.08,
        "Expected -6dB ratio ~0.501, got ratio {ratio:.3} (loud: {peak_loud}, quiet: {peak_quiet})"
    );
}

#[test]
fn test_mix_block_stereo_panning_audio_render() {
    let script_right = r"
mastering: #raw
synth = Saw(cutoff: 400hz)
#beat 1bar {
    synth [C3 C3 C3 C3]
}
mix {
    synth 0db pan: 1.0
}
";

    let script_left = r"
mastering: #raw
synth = Saw(cutoff: 400hz)
#beat 1bar {
    synth [C3 C3 C3 C3]
}
mix {
    synth 0db pan: -1.0
}
";

    let script_center = r"
mastering: #raw
synth = Saw(cutoff: 400hz)
#beat 1bar {
    synth [C3 C3 C3 C3]
}
mix {
    synth 0db pan: 0.0
}
";

    let sr = 44100.0;

    // Hard right
    let res_r = compile(script_right);
    assert!(res_r.diagnostics.is_empty(), "{:?}", res_r.diagnostics);
    let mut rt_r = AudioRuntime::new(sr);
    rt_r.load_graph(res_r.graph.unwrap(), false);
    let (l_r, r_r) = rt_r.render_offline(1.0);
    let rms_l_r = compute_rms(&l_r);
    let rms_r_r = compute_rms(&r_r);
    assert!(
        rms_r_r > 0.01,
        "Right channel should have energy: {rms_r_r}"
    );
    assert!(
        rms_l_r < rms_r_r * 0.1,
        "Left channel should be suppressed when panned hard right: L={rms_l_r}, R={rms_r_r}"
    );

    // Hard left
    let res_l = compile(script_left);
    assert!(res_l.diagnostics.is_empty(), "{:?}", res_l.diagnostics);
    let mut rt_l = AudioRuntime::new(sr);
    rt_l.load_graph(res_l.graph.unwrap(), false);
    let (l_l, r_l) = rt_l.render_offline(1.0);
    let rms_l_l = compute_rms(&l_l);
    let rms_r_l = compute_rms(&r_l);
    assert!(rms_l_l > 0.01, "Left channel should have energy: {rms_l_l}");
    assert!(
        rms_r_l < rms_l_l * 0.1,
        "Right channel should be suppressed when panned hard left: L={rms_l_l}, R={rms_r_l}"
    );

    // Center
    let res_c = compile(script_center);
    assert!(res_c.diagnostics.is_empty(), "{:?}", res_c.diagnostics);
    let mut rt_c = AudioRuntime::new(sr);
    rt_c.load_graph(res_c.graph.unwrap(), false);
    let (l_c, r_c) = rt_c.render_offline(1.0);
    let rms_l_c = compute_rms(&l_c);
    let rms_r_c = compute_rms(&r_c);
    assert!(
        (rms_l_c - rms_r_c).abs() < 0.015,
        "Center panned audio should be balanced: L={rms_l_c}, R={rms_r_c}"
    );
}

#[test]
fn test_mix_block_post_fader_return_bus_send_audio_render() {
    let script_dry_send = r"
pad = Saw(cutoff: 500hz)
space = Bus().reverb(room: 0.9)
#beat 1bar {
    pad [C3 _ _ _]
}
mix {
    pad -6db space: 0db
}
";

    let script_attenuated_send = r"
pad = Saw(cutoff: 500hz)
space = Bus().reverb(room: 0.9)
#beat 1bar {
    pad [C3 _ _ _]
}
mix {
    pad -6db space: -12db
}
";

    let sr = 44100.0;

    let res_dry = compile(script_dry_send);
    assert!(res_dry.diagnostics.is_empty(), "{:?}", res_dry.diagnostics);
    let mut rt_dry = AudioRuntime::new(sr);
    rt_dry.load_graph(res_dry.graph.unwrap(), false);
    let (l_dry, r_dry) = rt_dry.render_offline(1.5);
    let rms_dry = compute_rms(&l_dry).max(compute_rms(&r_dry));

    let res_att = compile(script_attenuated_send);
    assert!(res_att.diagnostics.is_empty(), "{:?}", res_att.diagnostics);
    let mut rt_att = AudioRuntime::new(sr);
    rt_att.load_graph(res_att.graph.unwrap(), false);
    let (l_att, r_att) = rt_att.render_offline(1.5);
    let rms_att = compute_rms(&l_att).max(compute_rms(&r_att));

    assert!(
        rms_dry > 0.01,
        "0dB send should produce audible audio: {rms_dry}"
    );
    assert!(
        rms_att < rms_dry,
        "Attenuated send (-12dB) should produce lower RMS than 0dB send (dry: {rms_dry}, att: {rms_att})"
    );

    // Verify post-fader property: lowering channel fader to -12dB also lowers the post-fader send
    let script_post_fader = r"
pad = Saw(cutoff: 500hz)
space = Bus().reverb(room: 0.9)
#beat 1bar {
    pad [C3 _ _ _]
}
mix {
    pad -12db space: 0db
}
";
    let res_pf = compile(script_post_fader);
    assert!(res_pf.diagnostics.is_empty(), "{:?}", res_pf.diagnostics);
    let mut rt_pf = AudioRuntime::new(sr);
    rt_pf.load_graph(res_pf.graph.unwrap(), false);
    let (l_pf, r_pf) = rt_pf.render_offline(1.5);
    let rms_pf = compute_rms(&l_pf).max(compute_rms(&r_pf));
    eprintln!("POST-FADER RMS: DRY={rms_dry}, PF={rms_pf}");
    assert!(
        rms_pf < rms_dry,
        "Lowering channel fader must attenuate post-fader send (dry: {rms_dry}, pf: {rms_pf})"
    );
}

#[test]
fn test_mix_block_mute_produces_silence_audio_render() {
    let script_muted = r"
synth = Saw(cutoff: 500hz)
#beat 1bar {
    synth [C3 C3 C3 C3]
}
mix {
    synth 0db mute
}
";

    let script_unmuted = r"
synth = Saw(cutoff: 500hz)
#beat 1bar {
    synth [C3 C3 C3 C3]
}
mix {
    synth 0db
}
";

    let sr = 44100.0;

    let res_muted = compile(script_muted);
    assert!(
        res_muted.diagnostics.is_empty(),
        "{:?}",
        res_muted.diagnostics
    );
    let mut rt_muted = AudioRuntime::new(sr);
    rt_muted.load_graph(res_muted.graph.unwrap(), false);
    let (l_muted, r_muted) = rt_muted.render_offline(1.0);
    let peak_muted = compute_peak(&l_muted).max(compute_peak(&r_muted));
    let rms_muted = compute_rms(&l_muted).max(compute_rms(&r_muted));
    assert!(
        rms_muted < 1e-6,
        "Muted synth must render absolute silence (< 1e-6 RMS), got RMS: {rms_muted}"
    );
    assert!(
        peak_muted < 1e-6,
        "Muted synth must render absolute silence, got peak: {peak_muted}"
    );

    let res_unmuted = compile(script_unmuted);
    assert!(
        res_unmuted.diagnostics.is_empty(),
        "{:?}",
        res_unmuted.diagnostics
    );
    let mut rt_unmuted = AudioRuntime::new(sr);
    rt_unmuted.load_graph(res_unmuted.graph.unwrap(), false);
    let (l_unmuted, r_unmuted) = rt_unmuted.render_offline(1.0);
    let peak_unmuted = compute_peak(&l_unmuted).max(compute_peak(&r_unmuted));
    assert!(
        peak_unmuted > 0.05,
        "Unmuted synth must render audible audio, got peak: {peak_unmuted}"
    );
}

#[test]
fn test_mix_block_master_fader_attenuation_audio_render() {
    let script_minus_6db = r"
mastering: #raw
synth = Saw(cutoff: 400hz)
#beat 1bar {
    synth [C3 _ _ _]
}
mix {
    master -6db
}
";

    let script_minus_18db = r"
mastering: #raw
synth = Saw(cutoff: 400hz)
#beat 1bar {
    synth [C3 _ _ _]
}
mix {
    master -18db
}
";

    let sr = 44100.0;

    let res_6 = compile(script_minus_6db);
    assert!(res_6.diagnostics.is_empty(), "{:?}", res_6.diagnostics);
    let mut rt_6 = AudioRuntime::new(sr);
    rt_6.load_graph(res_6.graph.unwrap(), false);
    let (l_6, r_6) = rt_6.render_offline(1.0);
    let peak_6 = compute_peak(&l_6).max(compute_peak(&r_6));

    let res_18 = compile(script_minus_18db);
    assert!(res_18.diagnostics.is_empty(), "{:?}", res_18.diagnostics);
    let mut rt_18 = AudioRuntime::new(sr);
    rt_18.load_graph(res_18.graph.unwrap(), false);
    let (l_18, r_18) = rt_18.render_offline(1.0);
    let peak_18 = compute_peak(&l_18).max(compute_peak(&r_18));

    assert!(
        peak_6 > 0.05,
        "-6dB master should produce audible audio: {peak_6}"
    );
    assert!(
        peak_18 > 0.01,
        "-18dB master should produce audible audio: {peak_18}"
    );

    let ratio = peak_18 / peak_6;
    // -12 dB corresponds to 10^(-12/20) ~= 0.251
    assert!(
        (ratio - 0.251).abs() < 0.08,
        "Expected master -12dB ratio ~0.251, got ratio {ratio:.3} (-6dB: {peak_6}, -18dB: {peak_18})"
    );
}

#[test]
fn test_mix_block_formatter_alignment_roundtrip() {
    let unformatted = r"
bpm: 120
kick = Drum(#kick)
snare = Drum(#snare)
space = Bus().reverb(room: 0.8)

mix {
kick -2db pan: -0.1
snare -4db pan: 0.2 space: -6db
space -6db
master -1db
}
";

    let formatted = tona_fmt(unformatted);
    // Formatter must align columns
    assert!(
        formatted.contains("    kick    -2db    pan: -0.1"),
        "{formatted}"
    );
    assert!(
        formatted.contains("    snare   -4db    pan: 0.2  space: -6db"),
        "{formatted}"
    );
    assert!(formatted.contains("    space   -6db"), "{formatted}");
    assert!(formatted.contains("    master  -1db"), "{formatted}");

    // Idempotency: formatting already-formatted code must return the same string
    let formatted_twice = tona_fmt(&formatted);
    assert_eq!(
        formatted, formatted_twice,
        "tona_fmt on mix {{ }} must be strictly idempotent"
    );

    // Formatted code must compile with 0 diagnostics
    let res = compile(&formatted);
    assert!(
        res.diagnostics.is_empty(),
        "Formatted code must compile cleanly: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_mix_block_partial_properties_without_gain() {
    let script = r"
kick = Drum(#kick)
snare = Drum(#snare)
mix {
    kick   pan: -0.3
    snare  mute
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

    let mix_stmt = res
        .ast
        .as_ref()
        .expect("Program AST should exist")
        .body
        .iter()
        .find_map(|s| match s {
            Statement::Mix(mb) => Some(mb),
            _ => None,
        })
        .expect("Program must contain Statement::Mix");

    assert_eq!(mix_stmt.rows.len(), 2);
    let r0 = &mix_stmt.rows[0];
    assert_eq!(r0.target, "kick");
    assert_eq!(r0.gain_db, None);
    assert!((r0.pan().unwrap() - -0.3).abs() < 1e-5);
    assert!(!r0.is_muted());

    let r1 = &mix_stmt.rows[1];
    assert_eq!(r1.target, "snare");
    assert_eq!(r1.gain_db, None);
    assert!(r1.is_muted());
}
