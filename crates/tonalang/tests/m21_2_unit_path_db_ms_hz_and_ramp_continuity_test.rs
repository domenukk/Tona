//! M21.2 integration tests: One Unit Path for dB / ms / Hz Across Declarations, Section Ramps
//! & Automation (`F7.3`, `F7.5`, `F7.6`, `F8.1`, `F8.7`).

use audio_engine::graph::DataValue;
use tonalang::{audio_engine_bridge::compile_to_serialized_graph, compile, runtime::AudioRuntime};

const SAMPLE_RATE: f32 = 48_000.0;

fn read_node_param(rt: &AudioRuntime, node_name: &str, param: &str) -> f32 {
    let node_id = *rt.name_to_node_id.get(node_name).expect("node id by name");
    let dense_id = rt.context.state.node_id_to_dense[&node_id];
    let node = rt.context.state.nodes[dense_id]
        .as_ref()
        .expect("dense node slot");
    match node.get_parameter(param) {
        Some(DataValue::Control(f)) => f,
        other => panic!("Expected Control({param}) on `{node_name}`, got {other:?}"),
    }
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

/// Computes the pre-emphasized spectral centroid (Hz) of a sawtooth frame via Hann-windowed DFT.
/// Because a sawtooth's natural harmonic amplitudes decay as $1/f$, weighting each bin's magnitude
/// by $f$ flattens the source spectrum so the centroid tracks the low-pass filter cutoff `f_c` 1:1.
fn spectral_centroid_hz(frame: &[f32], sample_rate: f32) -> f32 {
    let n = frame.len();
    if n < 16 {
        return 0.0;
    }
    let min_bin = ((100.0 / sample_rate) * (n as f32)).ceil() as usize;
    let max_bin = (((12_000.0 / sample_rate) * (n as f32)).ceil() as usize).min(n / 2);
    let mut num = 0.0_f64;
    let mut den = 0.0_f64;
    for k in min_bin.max(1)..=max_bin {
        let freq = (k as f64) * f64::from(sample_rate) / (n as f64);
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        for (i, &s) in frame.iter().enumerate() {
            let hann =
                0.5 * (1.0 - (2.0 * core::f64::consts::PI * (i as f64) / ((n - 1) as f64)).cos());
            let angle = -2.0 * core::f64::consts::PI * (k as f64) * (i as f64) / (n as f64);
            re += f64::from(s) * hann * angle.cos();
            im += f64::from(s) * hann * angle.sin();
        }
        let mag = re.hypot(im);
        let flat_weight = freq * mag;
        num += freq * flat_weight;
        den += flat_weight;
    }
    if den <= 1e-12 {
        0.0
    } else {
        (num / den) as f32
    }
}

/// Measures the time in seconds from the peak of a transient until the windowed RMS envelope
/// drops 40 dB below peak (`1e-2` of peak amplitude).
fn decay_time_to_minus_40db_secs(samples: &[f32], sample_rate: f32) -> f32 {
    let win = (sample_rate * 0.005) as usize; // 5 ms RMS window
    if samples.len() <= win {
        return 0.0;
    }
    let mut env = Vec::with_capacity(samples.len() / (win / 2).max(1));
    let hop = (win / 2).max(1);
    let mut idx = 0;
    while idx + win <= samples.len() {
        env.push((idx, rms(&samples[idx..idx + win])));
        idx += hop;
    }
    let peak = env.iter().map(|&(_, v)| v).fold(0.0_f32, f32::max);
    assert!(peak > 1e-4, "Expected audible drum transient, peak={peak}");
    let threshold = peak * 0.01; // -40 dB
    let peak_pos = env
        .iter()
        .position(|&(_, v)| v >= peak * 0.99)
        .expect("envelope must attain >= 99% of its own maximum");
    let mut last_above_sample = env[peak_pos].0;
    for &(sample_idx, val) in &env[peak_pos..] {
        if val >= threshold {
            last_above_sample = sample_idx;
        }
    }
    (last_above_sample.saturating_sub(env[peak_pos].0)) as f32 / sample_rate
}

#[test]
fn test_f7_3_lfo_method_applies_depth_once() {
    let script = r#"lead = Synth()
wob = Lfo(rate: 1hz)
wob * 0.5 -> lead.cutoff
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.iter().all(|d| d.severity != "error"),
        "Unexpected error diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let (serialized, _name_to_id) = compile_to_serialized_graph(&graph);

    let lfo_node = serialized
        .nodes
        .values()
        .find(|n| n.module_type == "Lfo")
        .expect("serialized Lfo node");
    let lfo_depth = lfo_node.parameters.get("depth").copied().unwrap_or(1.0);
    assert!(
        (lfo_depth - 1.0).abs() < 1e-5,
        "Lfo node must remain at unity depth (1.0) so depth is not applied twice, got {lfo_depth}"
    );

    let mod_map_node = serialized
        .nodes
        .values()
        .find(|n| n.module_type == "ModMap")
        .expect("ModMap node spliced for cutoff modulation");
    let mod_scale = mod_map_node
        .parameters
        .get("scale")
        .copied()
        .expect("ModMap scale parameter");
    assert!(
        (mod_scale - 0.5).abs() < 1e-5,
        "ModMap scale must carry the user's depth (0.5) once, got {mod_scale}"
    );

    // Render 2 seconds of a held saw note with a 1 Hz LFO at depth 0.5 on cutoff (1200 Hz center)
    let render_script = r#"automix: off
bpm: 120
lead = Synth(cutoff: 1200hz, res: 0.2)
wob = Lfo(rate: 1hz)
wob * 0.5 -> lead.cutoff
#a 1bar { lead [C1:4] }
"#;
    let render_res = compile(render_script);
    let render_graph = render_res.graph.expect("render graph");
    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.load_graph(render_graph, false);
    runtime.play();

    let total_frames = (SAMPLE_RATE * 2.0) as usize;
    let mut left = vec![0.0_f32; total_frames];
    let mut right = vec![0.0_f32; total_frames];
    for (l_chunk, r_chunk) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
        runtime.process(l_chunk, r_chunk);
    }

    // Measure spectral centroid in 40 ms windows across the second LFO cycle (0.2s .. 1.8s)
    let win_frames = (SAMPLE_RATE * 0.04) as usize;
    let start_frame = (SAMPLE_RATE * 0.2) as usize;
    let end_frame = (SAMPLE_RATE * 1.8) as usize;
    let mut min_centroid = f32::MAX;
    let mut max_centroid = 0.0_f32;
    let mut f = start_frame;
    while f + win_frames <= end_frame {
        let c = spectral_centroid_hz(&left[f..f + win_frames], SAMPLE_RATE);
        if c > 10.0 {
            min_centroid = min_centroid.min(c);
            max_centroid = max_centroid.max(c);
        }
        f += win_frames / 2;
    }
    let octave_swing = (max_centroid / min_centroid.max(1.0)).log2();
    assert!(
        octave_swing >= 2.4,
        "Expected spectral centroid swing >= 2.4 octaves across one 1 Hz LFO cycle at depth 0.5, got {octave_swing:.3} octaves (min={min_centroid:.1} Hz, max={max_centroid:.1} Hz)"
    );
}

#[test]
fn test_f7_5_declaration_db_gain_0db_is_unity_and_plus6db_is_double() {
    let res_0db = compile(
        r#"automix: off
lead = Saw(gain: 0db)
lead [C3]
"#,
    );
    assert!(
        res_0db.diagnostics.is_empty(),
        "Unexpected diagnostics for 0db: {:?}",
        res_0db.diagnostics
    );
    let graph_0db = res_0db.graph.expect("0db graph");
    let (ser_0db, ids_0db) = compile_to_serialized_graph(&graph_0db);
    let lead_0db = &ser_0db.nodes[&ids_0db["lead"]];
    let gain_0db = lead_0db
        .parameters
        .get("gain")
        .copied()
        .expect("PolySynth gain for 0db");
    assert!(
        (gain_0db - 1.0).abs() <= 5e-3,
        "Expected Saw(gain: 0db) to compile to linear gain 1.0 ± 5e-3, got {gain_0db}"
    );

    let res_6db = compile(
        r#"automix: off
lead = Saw(gain: +6db)
lead [C3]
"#,
    );
    assert!(
        res_6db.diagnostics.is_empty(),
        "Unexpected diagnostics for +6db: {:?}",
        res_6db.diagnostics
    );
    let graph_6db = res_6db.graph.expect("+6db graph");
    let (ser_6db, ids_6db) = compile_to_serialized_graph(&graph_6db);
    let lead_6db = &ser_6db.nodes[&ids_6db["lead"]];
    let gain_6db = lead_6db
        .parameters
        .get("gain")
        .copied()
        .expect("PolySynth gain for +6db");
    assert!(
        (gain_6db - 1.995).abs() <= 5e-3,
        "Expected Saw(gain: +6db) to compile to linear gain 1.995 ± 5e-3, got {gain_6db}"
    );

    // Render 1 s comparing Saw(gain: 0db) vs Saw() with no gain arg
    let res_default = compile(
        r#"automix: off
lead = Saw()
lead [C3]
"#,
    );
    let graph_default = res_default.graph.expect("default graph");

    let frames_1s = SAMPLE_RATE as usize;
    let mut rt_0db = AudioRuntime::new(SAMPLE_RATE);
    rt_0db.load_graph(graph_0db, false);
    rt_0db.play();
    let (l_0db, _) = rt_0db.process_block(frames_1s);

    let mut rt_def = AudioRuntime::new(SAMPLE_RATE);
    rt_def.load_graph(graph_default, false);
    rt_def.play();
    let (l_def, _) = rt_def.process_block(frames_1s);

    let rms_0db = rms(&l_0db);
    let rms_def = rms(&l_def);
    assert!(rms_0db > 1e-3 && rms_def > 1e-3, "Expected audible renders");
    let ratio_db = 20.0 * (rms_0db / rms_def).log10();
    assert!(
        ratio_db.abs() <= 0.2,
        "Expected RMS(gain: 0db) / RMS(no gain arg) within ±0.2 dB, got {ratio_db:.4} dB (rms_0db={rms_0db}, rms_def={rms_def})"
    );
}

#[test]
fn test_f7_6_section_and_automation_ms_ports_and_drum_decay_match_build_time() {
    // Part 1: Compressor release in ms across build time (#a: 80ms) and section snap (#b: 300ms)
    let comp_script = r"
bpm: 120
lead = Saw()
c = Compressor(release: 80ms)
lead > c > out
#a 1bar {
    lead [C3:4]
}
#b 1bar {
    lead [C3:4]
    c.release = 300ms
}
";
    let comp_res = compile(comp_script);
    assert!(
        comp_res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        comp_res.diagnostics
    );
    let comp_graph = comp_res.graph.expect("comp graph");
    let mut rt = AudioRuntime::new(SAMPLE_RATE);
    rt.load_graph(comp_graph, false);
    rt.play();

    // Step 1 block into #a (beat 0..1)
    let (blk_l, blk_r) = rt.process_block(512);
    assert_eq!(blk_l.len(), blk_r.len());
    let release_in_a = read_node_param(&rt, "c", "release");
    assert!(
        (release_in_a - 80.0).abs() <= 1.0,
        "Expected Compressor release 80.0 ± 1.0 ms in #a, got {release_in_a}"
    );

    // Advance past beat 4.0 into #b (at 120 BPM, 1 bar = 4 beats = 2.0 s = 96,000 samples)
    let mut rendered = 512;
    while rendered < 100_000 {
        let (step_l, step_r) = rt.process_block(512);
        assert_eq!(step_l.len(), step_r.len());
        rendered += 512;
    }
    let release_in_b = read_node_param(&rt, "c", "release");
    assert!(
        (release_in_b - 300.0).abs() <= 1.0,
        "Expected Compressor release 300.0 ± 1.0 ms in #b, got {release_in_b}"
    );

    // Part 2: Drum(#kick, decay: 220ms) at build time in #a vs section set `kick.decay = 220ms` in #b
    let drum_script = r"
automix: off
bpm: 120
kick = Drum(#kick, decay: 220ms)
#a 1bar {
    kick [x _ _ _]
}
#b 1bar {
    kick [x _ _ _]
    kick.decay = 220ms
}
";
    let drum_res = compile(drum_script);
    assert!(
        drum_res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        drum_res.diagnostics
    );
    let drum_graph = drum_res.graph.expect("drum graph");
    let mut drum_rt = AudioRuntime::new(SAMPLE_RATE);
    drum_rt.load_graph(drum_graph, false);
    drum_rt.play();

    let bar_frames = (SAMPLE_RATE * 2.0) as usize; // 1 bar at 120 BPM = 2.0 s
    let mut full_l = vec![0.0_f32; bar_frames * 2];
    let mut full_r = vec![0.0_f32; bar_frames * 2];
    for (lc, rc) in full_l.chunks_mut(256).zip(full_r.chunks_mut(256)) {
        drum_rt.process(lc, rc);
    }

    let decay_bar1 = decay_time_to_minus_40db_secs(&full_l[..bar_frames], SAMPLE_RATE);
    let decay_bar2 = decay_time_to_minus_40db_secs(&full_l[bar_frames..], SAMPLE_RATE);
    let rel_diff = ((decay_bar2 - decay_bar1) / decay_bar1.max(1e-4)).abs();
    assert!(
        rel_diff <= 0.10,
        "Expected -40 dB decay time in bar 2 ({decay_bar2:.4}s) to match bar 1 ({decay_bar1:.4}s) within ±10%, got {:.2}%",
        rel_diff * 100.0
    );
}

#[test]
fn test_f8_1_section_gain_ramps_in_db_fade_in_to_unity_and_fade_out_smoothly() {
    // 1. Fade-in `-30db -> 0db over 4bars` reaches unity (within 1 dB of static `gain: 0db` over last 100 ms)
    let fade_in_script = r"
automix: off
bpm: 120
pad = Saw()
#a 4bars {
    pad [C3:16]
    pad.gain -30db -> 0db over 4bars
}
";
    let static_script = r"
automix: off
bpm: 120
pad = Saw(gain: 0db)
#a 4bars {
    pad [C3:16]
}
";
    let fade_in_graph = compile(fade_in_script).graph.expect("fade in graph");
    let static_graph = compile(static_script).graph.expect("static graph");

    // 4 bars at 120 BPM = 16 beats = 8.0 seconds
    let total_frames = (SAMPLE_RATE * 8.0) as usize;
    let tail_frames = (SAMPLE_RATE * 0.1) as usize; // last 100 ms

    let mut rt_in = AudioRuntime::new(SAMPLE_RATE);
    rt_in.load_graph(fade_in_graph, false);
    rt_in.play();
    let mut in_l = vec![0.0_f32; total_frames];
    let mut in_r = vec![0.0_f32; total_frames];
    for (lc, rc) in in_l.chunks_mut(64).zip(in_r.chunks_mut(64)) {
        rt_in.process(lc, rc);
    }

    let mut rt_static = AudioRuntime::new(SAMPLE_RATE);
    rt_static.load_graph(static_graph, false);
    rt_static.play();
    let mut st_l = vec![0.0_f32; total_frames];
    let mut st_r = vec![0.0_f32; total_frames];
    for (lc, rc) in st_l.chunks_mut(64).zip(st_r.chunks_mut(64)) {
        rt_static.process(lc, rc);
    }

    let rms_in_tail = rms(&in_l[total_frames - tail_frames..]);
    let rms_st_tail = rms(&st_l[total_frames - tail_frames..]);
    assert!(
        rms_in_tail > 1e-3 && rms_st_tail > 1e-3,
        "Expected non-silent tail on `-30db -> 0db` fade-in, got rms_in_tail={rms_in_tail}, rms_st_tail={rms_st_tail}"
    );
    let tail_diff_db = (20.0 * (rms_in_tail / rms_st_tail).log10()).abs();
    assert!(
        tail_diff_db <= 1.0,
        "Expected last 100 ms RMS of `-30db -> 0db` ramp within 1 dB of static `gain: 0db`, got {tail_diff_db:.3} dB"
    );

    // 2. Fade-out `0db -> -30db over 4bars`: check node gain parameter step across every consecutive
    // 64-sample control slice is < 1 dB (no jump from 0.0 to 1.0 at start!)
    let fade_out_script = r"
automix: off
bpm: 120
pad = Saw()
#a 4bars {
    pad [C3:16]
    pad.gain 0db -> -30db over 4bars
}
";
    let fade_out_graph = compile(fade_out_script).graph.expect("fade out graph");
    let mut rt_out = AudioRuntime::new(SAMPLE_RATE);
    rt_out.load_graph(fade_out_graph, false);
    rt_out.play();

    let mut prev_gain_db: Option<f32> = None;
    let mut max_step_db = 0.0_f32;
    let mut buf_l = [0.0_f32; 64];
    let mut buf_r = [0.0_f32; 64];
    let num_slices = total_frames / 64;
    for slice_idx in 0..num_slices {
        rt_out.process(&mut buf_l, &mut buf_r);
        let gain_lin = read_node_param(&rt_out, "pad", "gain");
        assert!(
            gain_lin > 0.0,
            "Gain on slice {slice_idx} must be > 0.0 (never 0.0 silence on 0db -> -30db), got {gain_lin}"
        );
        let gain_db = 20.0 * gain_lin.log10();
        if let Some(prev) = prev_gain_db {
            let step_db = (gain_db - prev).abs();
            max_step_db = max_step_db.max(step_db);
        }
        prev_gain_db = Some(gain_db);
    }
    assert!(
        max_step_db < 1.0,
        "Expected max |gain step| between consecutive 64-sample slices < 1 dB, got {max_step_db:.4} dB"
    );
}

#[test]
fn test_f8_7_ramp_handover_mid_exp_and_smooth_has_zero_discontinuity() {
    let exp_script = r"
bus = Bus().reverb(mix: 0.1)
#a 8bars {
    bus.reverb.mix 0.1 -> 0.9 over 8bars #exp
    at(4bars) {
        bus.reverb.mix -> 0.5 over 4bars
    }
}
";
    let exp_res = compile(exp_script);
    assert!(
        exp_res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        exp_res.diagnostics
    );
    let exp_graph = exp_res.graph.expect("exp graph");
    let mut rt_exp = AudioRuntime::new(SAMPLE_RATE);
    rt_exp.load_graph(exp_graph, false);

    let mix_autos: Vec<_> = rt_exp
        .automations
        .iter()
        .filter(|a| a.parameter == "mix")
        .collect();
    assert_eq!(
        mix_autos.len(),
        2,
        "Expected 2 mix automations, got {mix_autos:?}"
    );
    let first_val_before_handover = mix_autos[0].value_at_beat(16.0 - 1e-4);
    let second_planned_from = mix_autos[1].from;
    let diff_exp = (first_val_before_handover - second_planned_from).abs();
    assert!(
        diff_exp < 1e-3,
        "Expected #exp mid-ramp handover difference < 1e-3 at beat 16, got {diff_exp} (first={first_val_before_handover}, second.from={second_planned_from})"
    );

    // Also verify #smooth mid-ramp handover at 2bars (beat 8 of 32, progress = 0.25)
    let smooth_script = r"
bus = Bus().reverb(mix: 0.1)
#a 8bars {
    bus.reverb.mix 0.1 -> 0.9 over 8bars #smooth
    at(2bars) {
        bus.reverb.mix -> 0.5 over 6bars
    }
}
";
    let smooth_graph = compile(smooth_script).graph.expect("smooth graph");
    let mut rt_smooth = AudioRuntime::new(SAMPLE_RATE);
    rt_smooth.load_graph(smooth_graph, false);
    let smooth_autos: Vec<_> = rt_smooth
        .automations
        .iter()
        .filter(|a| a.parameter == "mix")
        .collect();
    assert_eq!(smooth_autos.len(), 2);
    let smooth_before = smooth_autos[0].value_at_beat(8.0 - 1e-4);
    let smooth_from = smooth_autos[1].from;
    let diff_smooth = (smooth_before - smooth_from).abs();
    assert!(
        diff_smooth < 1e-3,
        "Expected #smooth mid-ramp handover difference < 1e-3 at beat 8, got {diff_smooth} (first={smooth_before}, second.from={smooth_from})"
    );
}
