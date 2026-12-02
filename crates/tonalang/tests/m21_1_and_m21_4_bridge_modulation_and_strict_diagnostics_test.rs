//! Integration and Gate R verification tests for M21.1 (`F7.1`, `F7.2`, `F7.4`, `F7.8`, `F7.9`,
//! `F2.1`) and M21.4 (`F7.7`, `F8.5`, `F8.4`, `F8.6`).

use std::{fs, path::PathBuf};

use audio_engine::{
    graph::{DataValue, GraphNode},
    modules::{
        ModMapCurve,
        ladder_filter::LadderFilterNode,
        mod_map::{PARAM_CENTER, PARAM_CURVE, PARAM_SCALE},
        names::{MODULE_LADDER_FILTER, MODULE_MIXER, MODULE_MOD_MAP, MODULE_ZDF_FILTER},
        poly_synth::PolySynthNode,
    },
};
use tonalang::{
    DiagnosticCode, audio_engine_bridge::compile_to_serialized_graph, compile,
    completion::get_completions_at, runtime::AudioRuntime, types::constants::SEVERITY_ERROR,
};

const SAMPLE_RATE: f32 = 44_100.0;
const BLOCK_FRAMES: usize = 256;

fn render_mono(script: &str, total_frames: usize) -> Vec<f32> {
    let prog = tonalang::parse_script(script).expect("parse script");
    let mut eval = tonalang::evaluator::Evaluator::new();
    let graph = eval.compile(&prog);
    let mut runtime = AudioRuntime::new(SAMPLE_RATE);
    runtime.enable_spectrum = false;
    runtime.load_graph(graph, false);
    runtime.play();

    let mut out = Vec::with_capacity(total_frames);
    let mut buf_l = vec![0.0_f32; BLOCK_FRAMES];
    let mut buf_r = vec![0.0_f32; BLOCK_FRAMES];
    while out.len() < total_frames {
        let n = (total_frames - out.len()).min(BLOCK_FRAMES);
        buf_l[..n].fill(0.0);
        buf_r[..n].fill(0.0);
        runtime.process(&mut buf_l[..n], &mut buf_r[..n]);
        for i in 0..n {
            out.push(f32::midpoint(buf_l[i], buf_r[i]));
        }
    }
    out
}

/// Computes the spectral centroid (Hz) of a windowed frame via direct DFT over `20 Hz .. 12 kHz`.
fn frame_spectral_centroid_hz(frame: &[f32], sample_rate: f32) -> f32 {
    let n = frame.len();
    if n < 8 {
        return 0.0;
    }
    let mut weighted_sum = 0.0_f64;
    let mut mag_sum = 0.0_f64;
    let max_bin = ((12_000.0 / sample_rate) * (n as f32)).ceil() as usize;
    let max_bin = max_bin.min(n / 2);
    for k in 1..=max_bin {
        let freq = (k as f64) * f64::from(sample_rate) / (n as f64);
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        for (i, &s) in frame.iter().enumerate() {
            let hann =
                0.5 * (1.0 - (2.0 * std::f64::consts::PI * (i as f64) / ((n - 1) as f64)).cos());
            let angle = -2.0 * std::f64::consts::PI * (k as f64) * (i as f64) / (n as f64);
            re += f64::from(s) * hann * angle.cos();
            im += f64::from(s) * hann * angle.sin();
        }
        let mag = re.hypot(im);
        weighted_sum += freq * mag;
        mag_sum += mag;
    }
    if mag_sum > 1e-9 {
        (weighted_sum / mag_sum) as f32
    } else {
        0.0
    }
}

/// Computes band energy (dB) between `f_low` and `f_high` Hz using a 4-term Blackman-Harris window
/// (-92 dB sidelobes) so low-frequency fundamental leakage never masks high-frequency filter roll-off.
fn band_energy_db(samples: &[f32], sample_rate: f32, f_low: f32, f_high: f32) -> f64 {
    let n = samples.len();
    let k_low = ((f_low / sample_rate) * (n as f32)).floor().max(1.0) as usize;
    let k_high = ((f_high / sample_rate) * (n as f32)).ceil() as usize;
    let k_high = k_high.min(n / 2);
    let windowed: Vec<f64> = samples
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            let phase = 2.0 * std::f64::consts::PI * (i as f64) / ((n - 1) as f64);
            let w = 0.35875 - 0.48829 * phase.cos() + 0.14128 * (2.0 * phase).cos()
                - 0.01168 * (3.0 * phase).cos();
            f64::from(s) * w
        })
        .collect();
    let mut power = 0.0_f64;
    for k in k_low..=k_high {
        let mut re = 0.0_f64;
        let mut im = 0.0_f64;
        for (i, &ws) in windowed.iter().enumerate() {
            let angle = -2.0 * std::f64::consts::PI * (k as f64) * (i as f64) / (n as f64);
            re += ws * angle.cos();
            im += ws * angle.sin();
        }
        power += (re * re + im * im) / ((n as f64) * (n as f64));
    }
    10.0 * (power.max(1e-18)).log10()
}

#[test]
fn test_f7_1_polysynth_cutoff_unit_hz_and_mod_map_linear_scale() {
    let poly = PolySynthNode::new(16);
    let cutoff_param = poly
        .parameters()
        .into_iter()
        .find(|p| p.name == "cutoff")
        .expect("PolySynth cutoff parameter definition");
    assert_eq!(
        cutoff_param.unit, "Hz",
        "PolySynth cutoff port must declare unit = \"Hz\""
    );

    let script = r#"bpm: 120
lead = Saw(cutoff: 800hz)
wob = Lfo(rate: 2hz)
wob * 350hz -> lead.cutoff
#a 4bars { lead [C3:16] }
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("CompiledGraph");
    let (serialized, _) = compile_to_serialized_graph(&graph);

    let mod_map = serialized
        .nodes
        .values()
        .find(|n| n.module_type == MODULE_MOD_MAP)
        .expect("Expected ModMap node for wob * 350hz -> lead.cutoff");
    let center = mod_map.parameters[PARAM_CENTER];
    let scale = mod_map.parameters[PARAM_SCALE];
    let curve = mod_map.parameters[PARAM_CURVE];
    assert!(
        (center - 800.0).abs() < 1e-3,
        "Expected ModMap center == 800 Hz, got {center}"
    );
    assert!(
        (scale - 350.0).abs() < 1e-3,
        "Expected ModMap scale == 350 Hz (not 3.5e6), got {scale}"
    );
    assert!(
        (curve - ModMapCurve::Linear.to_f32()).abs() < 1e-3,
        "Expected Linear curve for depth in Hz, got {curve}"
    );

    // Render 1.5 s and check 20 ms frame spectral centroids stay smooth within < 2.5 kHz
    let pcm = render_mono(script, (SAMPLE_RATE * 1.5) as usize);
    let win = (SAMPLE_RATE * 0.020) as usize;
    let centroids: Vec<f32> = pcm[win * 2..]
        .chunks_exact(win)
        .map(|frame| frame_spectral_centroid_hz(frame, SAMPLE_RATE))
        .collect();
    let max_centroid = centroids.iter().copied().fold(0.0_f32, f32::max);
    let max_jump = centroids
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_centroid < 2_500.0 && max_centroid > 300.0,
        "Expected max centroid in 300..2500 Hz for 800 ± 350 Hz sweep, got {max_centroid}"
    );
    assert!(
        max_jump < 600.0,
        "Expected smooth frame-to-frame centroid jump < 600 Hz, got {max_jump}"
    );
}

#[test]
fn test_f7_2_inline_modulation_single_base_centering_and_ms_conversion() {
    let script = r#"bpm: 120
lead = Saw(cutoff: 800hz + Lfo(2hz) * 350hz)
#a 2bars { lead [C3:8] }
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("CompiledGraph");
    let (serialized, _) = compile_to_serialized_graph(&graph);

    let mod_map = serialized
        .nodes
        .values()
        .find(|n| n.module_type == MODULE_MOD_MAP)
        .expect("Expected ModMap node for inline cutoff modulation");
    let center = mod_map.parameters[PARAM_CENTER];
    let scale = mod_map.parameters[PARAM_SCALE];
    assert!(
        (center - 800.0).abs() < 1.0,
        "Expected inline ModMap center == 800 Hz (not double-counted 1600 Hz), got {center}"
    );
    assert!(
        (scale - 350.0).abs() < 1.0,
        "Expected inline ModMap scale == 350 Hz, got {scale}"
    );

    // Mean spectral centroid over 1 full LFO cycle (0.5 s at 2 Hz, skipping first 0.25 s attack)
    // must match unmodulated Saw(cutoff: 800hz) within ±15%.
    let ref_script = r#"bpm: 120
lead = Saw(cutoff: 800hz)
#a 2bars { lead [C3:8] }
"#;
    let mod_pcm = render_mono(script, (SAMPLE_RATE * 1.0) as usize);
    let ref_pcm = render_mono(ref_script, (SAMPLE_RATE * 1.0) as usize);
    let win = (SAMPLE_RATE * 0.025) as usize;
    let start = (SAMPLE_RATE * 0.25) as usize;
    let end = (SAMPLE_RATE * 0.75) as usize;
    let mod_mean: f32 = mod_pcm[start..end]
        .chunks_exact(win)
        .map(|f| frame_spectral_centroid_hz(f, SAMPLE_RATE))
        .sum::<f32>()
        / 20.0;
    let ref_mean: f32 = ref_pcm[start..end]
        .chunks_exact(win)
        .map(|f| frame_spectral_centroid_hz(f, SAMPLE_RATE))
        .sum::<f32>()
        / 20.0;
    let rel_diff = ((mod_mean - ref_mean) / ref_mean.max(1.0)).abs();
    assert!(
        rel_diff <= 0.15,
        "Mean centroid {mod_mean} Hz differed from 800 Hz reference {ref_mean} Hz by {:.1}% (> 15%)",
        rel_diff * 100.0
    );

    // Milliseconds target parameter: Compressor(release: 250ms + Lfo(2hz) * 15ms)
    let ms_script = r#"bpm: 120
lead = Saw()
comp = Compressor(release: 250ms + Lfo(2hz) * 15ms)
lead > comp > out
#a 1bar { lead [C3] }
"#;
    let ms_graph = compile(ms_script).graph.expect("ms graph");
    let (ms_ser, _) = compile_to_serialized_graph(&ms_graph);
    let ms_map = ms_ser
        .nodes
        .values()
        .find(|n| n.module_type == MODULE_MOD_MAP)
        .expect("ModMap for Compressor.release");
    assert!(
        (ms_map.parameters[PARAM_CENTER] - 250.0).abs() < 0.5,
        "Expected Compressor.release ModMap center == 250 ms, got {}",
        ms_map.parameters[PARAM_CENTER]
    );
    assert!(
        (ms_map.parameters[PARAM_SCALE] - 15.0).abs() < 0.1,
        "Expected Compressor.release ModMap scale == 15 ms, got {}",
        ms_map.parameters[PARAM_SCALE]
    );
}

#[test]
fn test_f7_4_shared_modulator_per_cable_signed_attenuverter_without_source_mutation() {
    let script = r#"bpm: 120
wob = Lfo(rate: 2hz)
a = Synth(cutoff: 1200hz)
b = Synth(cutoff: 1200hz)
wob * 0.5 -> a.cutoff
wob * -0.5 -> b.cutoff
#s 2bars { a [C3:8]; b [C3:8] }
"#;
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Unexpected diagnostics: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("CompiledGraph");
    let (serialized, name_to_id) = compile_to_serialized_graph(&graph);

    let lfo_node = &serialized.nodes[&name_to_id["wob"]];
    let lfo_depth = lfo_node.parameters.get("depth").copied().unwrap_or(1.0);
    assert!(
        (lfo_depth - 1.0).abs() < 1e-4,
        "Shared Lfo depth must remain 1.0 (not mutated to 0.25), got {lfo_depth}"
    );

    let mut scales: Vec<f32> = serialized
        .nodes
        .values()
        .filter(|n| n.module_type == MODULE_MOD_MAP)
        .map(|n| n.parameters[PARAM_SCALE])
        .collect();
    scales.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    assert_eq!(
        scales,
        vec![-0.5, 0.5],
        "Expected two per-cable ModMap stages with scales -0.5 and +0.5"
    );

    // Render voice a (+0.5) and voice b (-0.5) separately and assert their log-spectral-centroid
    // trajectories are anti-correlated (correlation < -0.8).
    let script_a = r#"bpm: 120
automix: off
wob = Lfo(rate: 2hz)
a = Saw(cutoff: 1200hz, filter_env_amount: 0, vel_to_cutoff: 0, sustain: 1.0)
wob * 0.5 -> a.cutoff
#s 2bars { a [C3:16] }
"#;
    let script_b = r#"bpm: 120
automix: off
wob = Lfo(rate: 2hz)
b = Saw(cutoff: 1200hz, filter_env_amount: 0, vel_to_cutoff: 0, sustain: 1.0)
wob * -0.5 -> b.cutoff
#s 2bars { b [C3:16] }
"#;
    let pcm_a = render_mono(script_a, (SAMPLE_RATE * 1.25) as usize);
    let pcm_b = render_mono(script_b, (SAMPLE_RATE * 1.25) as usize);
    let win = (SAMPLE_RATE * 0.020) as usize;
    let start = (SAMPLE_RATE * 0.25) as usize;
    let traj_a: Vec<f32> = pcm_a[start..]
        .chunks_exact(win)
        .map(|f| frame_spectral_centroid_hz(f, SAMPLE_RATE).max(20.0).log2())
        .collect();
    let traj_b: Vec<f32> = pcm_b[start..]
        .chunks_exact(win)
        .map(|f| frame_spectral_centroid_hz(f, SAMPLE_RATE).max(20.0).log2())
        .collect();
    let mean_a = traj_a.iter().sum::<f32>() / (traj_a.len() as f32);
    let mean_b = traj_b.iter().sum::<f32>() / (traj_b.len() as f32);
    let mut cov = 0.0_f32;
    let mut var_a = 0.0_f32;
    let mut var_b = 0.0_f32;
    for (&ca, &cb) in traj_a.iter().zip(traj_b.iter()) {
        let da = ca - mean_a;
        let db = cb - mean_b;
        cov += da * db;
        var_a += da * da;
        var_b += db * db;
    }
    let corr = cov / (var_a * var_b).sqrt().max(1e-9);
    assert!(
        corr < -0.8,
        "Expected inverted spectral-centroid correlation < -0.8 between +0.5 and -0.5 cables, got {corr}"
    );
}

#[test]
fn test_f2_1_and_f7_8_lpf_filter_topology_selection_and_spectral_slope() {
    // 1. LadderFilter LP18 reachability (index 5)
    let mut ladder = LadderFilterNode::default();
    ladder.set_parameter("filter_type", DataValue::Control(5.0));
    assert_eq!(
        ladder.get_parameter("filter_type"),
        Some(DataValue::Control(5.0)),
        "LadderFilter filter_type must reach index 5 (LowPass18)"
    );

    // 2. .lpf(1khz, type: #ladder) -> LadderFilter with filter_type 0 (LowPass24)
    let ladder_res = compile(
        r#"bpm: 120
lead = Saw().lpf(1khz, type: #ladder)
#a 1bar { lead [C2:4] }
"#,
    );
    assert!(
        ladder_res.diagnostics.is_empty(),
        "Unexpected diagnostics for type: #ladder: {:?}",
        ladder_res.diagnostics
    );
    let (ladder_ser, _) = compile_to_serialized_graph(&ladder_res.graph.expect("graph"));
    let ladder_node = ladder_ser
        .nodes
        .values()
        .find(|n| n.module_type == MODULE_LADDER_FILTER)
        .expect("Expected LadderFilter node for .lpf(1khz, type: #ladder)");
    assert_eq!(
        ladder_node.parameters.get("filter_type").copied(),
        Some(0.0),
        "Expected LadderFilter filter_type == 0.0 (LowPass24)"
    );

    // 3. .lpf(800hz, res: 0.8, type: #diode) -> ZdfFilter with filter_type 8 (DiodeLadder)
    let diode_res = compile(
        r#"bpm: 120
lead = Saw().lpf(800hz, res: 0.8, type: #diode)
#a 1bar { lead [C2:4] }
"#,
    );
    assert!(
        diode_res.diagnostics.is_empty(),
        "Unexpected diagnostics for type: #diode: {:?}",
        diode_res.diagnostics
    );
    let (diode_ser, _) = compile_to_serialized_graph(&diode_res.graph.expect("graph"));
    let diode_node = diode_ser
        .nodes
        .values()
        .find(|n| n.module_type == MODULE_ZDF_FILTER)
        .expect("Expected ZdfFilter node for .lpf(800hz, type: #diode)");
    assert_eq!(
        diode_node.parameters.get("filter_type").copied(),
        Some(8.0),
        "Expected ZdfFilter filter_type == 8.0 (DiodeLadder)"
    );

    // 4. Audio check: 110 Hz (A2) saw through .lpf(1khz, type: #ladder) (24 dB/oct) vs default SVF .lpf(1khz) (12 dB/oct)
    let pcm_ladder = render_mono(
        r#"bpm: 120
lead = Saw(cutoff: 20khz).lpf(1khz, type: #ladder)
#a 1bar { lead [A2:4] }
"#,
        (SAMPLE_RATE * 0.5) as usize,
    );
    let pcm_svf = render_mono(
        r#"bpm: 120
lead = Saw(cutoff: 20khz).lpf(1khz)
#a 1bar { lead [A2:4] }
"#,
        (SAMPLE_RATE * 0.5) as usize,
    );
    let seg_ladder = &pcm_ladder[4096..4096 + 8192];
    let seg_svf = &pcm_svf[4096..4096 + 8192];
    let e_2k_ladder = band_energy_db(seg_ladder, SAMPLE_RATE, 1800.0, 2200.0);
    let e_4k_ladder = band_energy_db(seg_ladder, SAMPLE_RATE, 3600.0, 4400.0);
    let slope_ladder_db = e_4k_ladder - e_2k_ladder;

    let e_high_ladder = band_energy_db(seg_ladder, SAMPLE_RATE, 2000.0, 8000.0);
    let e_high_svf = band_energy_db(seg_svf, SAMPLE_RATE, 2000.0, 8000.0);
    let log_spectral_diff = (e_high_svf - e_high_ladder).abs();
    assert!(
        slope_ladder_db < -18.0,
        "Expected 4-pole ladder 4kHz/2kHz octave slope < -18 dB (~ -24 dB/oct), got {slope_ladder_db:.2} dB"
    );
    assert!(
        log_spectral_diff > 1.0,
        "Expected > 1 dB spectral difference above 2x cutoff between #ladder (24 dB/oct) and default SVF (12 dB/oct), got {log_spectral_diff:.2} dB"
    );

    // 5. Unknown filter type tag emits diagnostic
    let bogus = compile(
        r#"bpm: 120
lead = Saw().lpf(1khz, type: #bogus)
#a 1bar { lead [C3] }
"#,
    );
    assert!(
        bogus
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("bogus")),
        "Expected error diagnostic for type: #bogus, got: {:?}",
        bogus.diagnostics
    );
}

#[test]
fn test_f7_9_automatic_summing_submixer_unity_channel_gain() {
    let two_src = r#"bpm: 120
automix: off
a = Sine(cutoff: 20khz, gain: 0.5)
b = Sine(cutoff: 20khz, gain: 0.0)
fx = Amplifier(gain: 1.0)
a > fx > out
b > fx > out
#s 1bar { a [A4:4]; b [A4:4] }
"#;
    let one_src = r#"bpm: 120
automix: off
a = Sine(cutoff: 20khz, gain: 0.5)
fx = Amplifier(gain: 1.0)
a > fx > out
#s 1bar { a [A4:4] }
"#;

    let graph = compile(two_src).graph.expect("two_src graph");
    let (serialized, _) = compile_to_serialized_graph(&graph);
    let mixer = serialized
        .nodes
        .values()
        .find(|n| n.module_type == MODULE_MIXER)
        .expect("Expected automatic summing Mixer node");
    assert_eq!(mixer.parameters.get("gain0").copied(), Some(1.0));
    assert_eq!(mixer.parameters.get("gain1").copied(), Some(1.0));

    let pcm_two = render_mono(two_src, (SAMPLE_RATE * 0.5) as usize);
    let pcm_one = render_mono(one_src, (SAMPLE_RATE * 0.5) as usize);
    let rms = |s: &[f32]| -> f64 {
        let sum_sq: f64 = s[2048..].iter().map(|&x| f64::from(x) * f64::from(x)).sum();
        (sum_sq / ((s.len() - 2048) as f64)).sqrt()
    };
    let db_diff = 20.0 * (rms(&pcm_two) / rms(&pcm_one).max(1e-12)).log10();
    assert!(
        db_diff.abs() < 0.1,
        "Expected < 0.1 dB difference between 1-source and 2-source unity sum (was -1.94 dB), got {db_diff:.3} dB"
    );
}

#[test]
fn test_f7_7_and_f8_5_module_scoped_parameter_validation_and_removed_param_spellings() {
    // 1. Cross-module parameter on constructor: Saw(room: 0.9) and Saw(threshold: -20db)
    let saw_room = compile(
        r#"lead = Saw(room: 0.9)
lead [C3]
"#,
    );
    let room_diag = saw_room
        .diagnostics
        .iter()
        .find(|d| d.severity == SEVERITY_ERROR && d.message.contains("room"))
        .expect("Expected error diagnostic for Saw(room: 0.9)");
    assert_eq!(room_diag.line, 1);
    assert!(
        room_diag.column > 1,
        "Expected argument span column > 1, got {}",
        room_diag.column
    );

    let saw_thresh = compile(
        r#"lead = Saw(threshold: -20db)
lead [C3]
"#,
    );
    assert!(
        saw_thresh
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.message.contains("threshold")),
        "Expected error diagnostic for Saw(threshold: -20db), got: {:?}",
        saw_thresh.diagnostics
    );

    // 2. Cross-module parameter on chain method: Saw().reverb(cutoff: 2khz)
    let rev_cutoff = compile(
        r#"lead = Saw().reverb(cutoff: 2khz)
lead [C3]
"#,
    );
    let rev_diag = rev_cutoff
        .diagnostics
        .iter()
        .find(|d| d.severity == SEVERITY_ERROR && d.message.contains("cutoff"))
        .expect("Expected error diagnostic for .reverb(cutoff: 2khz)");
    assert_eq!(rev_diag.line, 1);
    assert!(rev_diag.column > 1);

    // 3. Audio proof: Saw(room: 0.9) vs Saw() are bit-identical because room is a no-op on PolySynth
    let pcm_with_room = render_mono(
        r#"bpm: 120
automix: off
synth_a = Saw(room: 0.9)
#s 1bar { synth_a [C3:4] }
"#,
        4096,
    );
    let pcm_plain = render_mono(
        r#"bpm: 120
automix: off
synth_a = Saw()
#s 1bar { synth_a [C3:4] }
"#,
        4096,
    );
    assert_eq!(
        pcm_with_room, pcm_plain,
        "Saw(room: 0.9) and Saw() must render bit-identical audio"
    );

    // 4. Removed Appendix B parameter spellings emit DiagnosticCode::RemovedSpelling
    for (removed, canonical) in [
        ("cut", "cutoff"),
        ("dec", "decay"),
        ("att", "attack"),
        ("sus", "sustain"),
        ("rel", "release"),
        ("vol", "gain"),
        ("level", "gain"),
    ] {
        let src = format!(
            r#"lead = Saw({removed}: 0.5)
lead [C3]
"#
        );
        let res = compile(&src);
        let diag = res
            .diagnostics
            .iter()
            .find(|d| d.code == Some(DiagnosticCode::RemovedSpelling))
            .unwrap_or_else(|| {
                panic!(
                    "Expected RemovedSpelling diagnostic for `{removed}:`, got {:?}",
                    res.diagnostics
                )
            });
        assert_eq!(
            diag.suggestion.as_ref().map(|s| s.as_str()),
            Some(canonical)
        );
    }
}

#[test]
fn test_f8_4_removed_ramp_spellings_and_unknown_curve_tag_diagnostics() {
    // 1. `in <dur>` on ramp -> RemovedSpelling suggesting `over`
    let in_res = compile(
        r#"lead = Saw()
#a 4bars { lead [C3]; lead.cutoff -> 4khz in 2bars }
"#,
    );
    let in_diag = in_res
        .diagnostics
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::RemovedSpelling) && d.message.contains("'in'"))
        .expect("Expected RemovedSpelling for `in 2bars`");
    assert_eq!(
        in_diag.suggestion.as_ref().map(|s| s.as_str()),
        Some("over")
    );

    // 2. `curve: #exp` on ramp -> RemovedSpelling suggesting `over 2bars #exp`
    let curve_res = compile(
        r#"lead = Saw()
#a 4bars { lead [C3]; lead.cutoff -> 4khz over 2bars curve: #exp }
"#,
    );
    let curve_diag = curve_res
        .diagnostics
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::RemovedSpelling) && d.message.contains("curve:"))
        .expect("Expected RemovedSpelling for `curve: #exp`");
    assert!(
        curve_diag
            .suggestion
            .as_ref()
            .is_some_and(|s| s.contains("#exp")),
        "Expected suggestion containing `#exp`, got {:?}",
        curve_diag.suggestion
    );

    // 3. Unknown curve tag `#expo` -> error listing valid curve tags
    let expo_res = compile(
        r#"lead = Saw()
#a 4bars { lead [C3]; lead.cutoff -> 4khz over 2bars #expo }
"#,
    );
    assert!(
        expo_res.diagnostics.iter().any(|d| {
            d.severity == SEVERITY_ERROR
                && d.message.contains("#expo")
                && d.message.contains("#smooth")
        }),
        "Expected error diagnostic for unknown curve tag `#expo`, got: {:?}",
        expo_res.diagnostics
    );

    // 4. `n -> n > C3` lambda inside call arguments -> RemovedSpelling suggesting `=>`
    let arrow_lambda = compile(
        r#"lead = Saw()
riff = [C3 E3 G3]
#a 1bar { lead (riff.filter(n -> n > C3)) }
"#,
    );
    let lam_diag = arrow_lambda
        .diagnostics
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::RemovedSpelling) && d.message.contains("=>"))
        .expect("Expected RemovedSpelling for `n -> n > C3` lambda");
    assert_eq!(lam_diag.suggestion.as_ref().map(|s| s.as_str()), Some("=>"));
}

#[test]
fn test_f8_6_removed_methods_diagnostics_and_completion_filtering() {
    let mute_res = compile(
        r#"kick = Drum(#kick)
#a 1bar { kick [x _ _ _]; kick.mute() }
"#,
    );
    let mute_diag = mute_res
        .diagnostics
        .iter()
        .find(|d| d.code == Some(DiagnosticCode::RemovedSpelling) && d.message.contains(".mute()"))
        .expect("Expected RemovedSpelling for `kick.mute()`");
    assert_eq!(mute_diag.severity, SEVERITY_ERROR);
    assert!(
        mute_diag
            .suggestion
            .as_ref()
            .is_some_and(|s| s.contains("mix { kick mute }"))
    );

    let mel_res = compile(
        r#"lead = Saw()
#a 1bar { lead.melody([C3 E3]) }
"#,
    );
    let mel_diag = mel_res
        .diagnostics
        .iter()
        .find(|d| {
            d.code == Some(DiagnosticCode::RemovedSpelling) && d.message.contains(".melody()")
        })
        .expect("Expected RemovedSpelling for `lead.melody(...)`");
    assert_eq!(mel_diag.severity, SEVERITY_ERROR);
    assert!(
        mel_diag
            .suggestion
            .as_ref()
            .is_some_and(|s| s.contains("lead [C3 E3]"))
    );

    // Completion filtering check
    let lead_dot = get_completions_at(
        r#"lead = Saw()
lead."#,
        2,
        5,
    );
    for removed_method in [
        "mute",
        "solo",
        "melody",
        "chords",
        "progression",
        "step",
        "lfo",
        "euclid",
        "riff",
        "stab",
    ] {
        assert!(
            !lead_dot.iter().any(|c| c.label == removed_method),
            "Completions for `lead.` must not suggest removed method `{removed_method}`"
        );
    }

    let saw_call = get_completions_at("Saw(", 1, 4);
    for removed_param in ["cut", "dec", "att", "sus", "rel", "vol"] {
        assert!(
            !saw_call
                .iter()
                .any(|c| c.label.trim_end_matches(':') == removed_param),
            "Completions for `Saw(` must not suggest removed param shorthand `{removed_param}`"
        );
    }
}

#[test]
fn test_all_examples_and_stdlib_compile_with_zero_errors() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root");

    let mut files = Vec::new();
    for entry in fs::read_dir(workspace_root.join("examples")).expect("read examples/") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) == Some("tona") {
            files.push(path);
        }
    }
    for sub in ["instruments", "fx", "kits", "patterns"] {
        let dir = manifest_dir.join("stdlib").join(sub);
        if dir.is_dir() {
            for entry in fs::read_dir(dir).expect("read stdlib subdir") {
                let path = entry.expect("dir entry").path();
                if path.extension().and_then(|e| e.to_str()) == Some("tona") {
                    files.push(path);
                }
            }
        }
    }
    files.sort();
    assert!(
        !files.is_empty(),
        "Expected .tona files in examples/ and stdlib/"
    );

    let mut all_failures = Vec::new();
    for path in files {
        let src = fs::read_to_string(&path).expect("read .tona file");
        let res = compile(&src);
        let errors: Vec<_> = res
            .diagnostics
            .into_iter()
            .filter(|d| {
                d.severity == SEVERITY_ERROR && d.code != Some(DiagnosticCode::ModelNotInstalled)
            })
            .collect();
        if !errors.is_empty() {
            all_failures.push((path.display().to_string(), errors));
        }
    }
    assert!(
        all_failures.is_empty(),
        "Files produced compilation errors: {all_failures:#?}"
    );
}
