//! `ML.76a` Gate R end-to-end integration test suite covering `ML.76` Items (1)–(4):
//! 1. `FormantNode` `"mix"` / `"wet"` parameter aliases (`min = 0.0`, `max = 1.0`), independent
//!    `q_factor` scaling (`4.0 + 14.0 * res`), section automation (`lead.formant.mix`), and
//!    `Param::modulated` excursions down to `0.0`.
//! 2. $O(1)$ `AutomationCurve::is_db` precomputation in `parse_automation_event` and perceptual
//!    decibel ramp interpolation (`-18db -> 0db` midpoint `-9 dB` -> linear `10^(-9/20)`).
//! 3. Per-target-node step-lock pass-boundary scoping in `AudioRuntime::event_needs_pass_boundary`.
//! 4. Sample-rate-invariant `VocoderNode` envelope follower (`sample_rate_envelope_coeff`) across
//!    `44.1 kHz`, `48 kHz`, and `96 kHz`.

use audio_engine::{
    buffer_pool::AudioBufferPool,
    commands::AudioCommand,
    graph::{
        DataBatch, DataValue, GraphNode, ProcessContext, context::MAX_NODE_PARAMS, generate_node_id,
    },
    modules::{
        audio_in::AudioInNode, formant::FormantNode, names::MODULE_FORMANT,
        oscillator::OscillatorNode, vocoder::VocoderNode,
    },
    offline_renderer::OfflineRenderContext,
    persistence::{SerializedWire, compile_topology},
};
use tonalang::{
    compile, compile_to_serialized_graph, module_registry,
    runtime::{AudioRuntime, types::parse_automation_event},
    types::{
        CompiledGraph,
        constants::{EVENT_AUTOMATE, PARAM_PARAMETER, SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_44K1: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const SR_96K: f32 = 96_000.0;
const ONE_BAR_SECS_AT_120BPM: f32 = 2.0;
const THREE_BARS_SECS_AT_120BPM: f32 = 6.0;
const OUTER_BLOCK_FRAMES: usize = 512;
const VOCODER_ATK_44K1: f32 = 0.005;
const VOCODER_REL_44K1: f32 = 0.02;

#[must_use]
fn compile_clean(script: &str) -> CompiledGraph {
    let res = compile(script);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .map(|d| format!("[{}] L{}:C{} {}", d.severity, d.line, d.column, d.message))
        .collect();
    assert!(issues.is_empty(), "Diagnostics: {issues:?}\n{script}");
    res.graph.expect("Expected compiled graph")
}

#[must_use]
fn render_mono(script: &str, sample_rate: f32, duration_secs: f32) -> (Vec<f32>, CompiledGraph) {
    let graph = compile_clean(script);
    let mut runtime = AudioRuntime::new(sample_rate);
    runtime.load_graph(graph.clone(), false);
    let (left, right) = runtime.render_offline(duration_secs);
    assert_eq!(left.len(), right.len());
    let mono = left
        .iter()
        .zip(&right)
        .map(|(&l, &r)| f32::midpoint(l, r))
        .collect();
    (mono, graph)
}

#[must_use]
fn rms_f64(slice: &[f32]) -> f64 {
    if slice.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = slice.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    (sum_sq / (slice.len() as f64)).sqrt()
}

#[must_use]
fn band_power(signal: &[f32], center_hz: f32, half_bw_hz: f32, step_hz: f32, sr: f32) -> f64 {
    let steps = ((2.0 * half_bw_hz) / step_hz).round() as usize;
    let mut power = 0.0_f64;
    for step_idx in 0..=steps {
        let freq = (center_hz - half_bw_hz) + (step_idx as f32) * step_hz;
        let (mut re, mut im) = (0.0_f64, 0.0_f64);
        for (n, &sample) in signal.iter().enumerate() {
            let angle = -core::f64::consts::TAU * f64::from(freq) * (n as f64) / f64::from(sr);
            re += f64::from(sample) * angle.cos();
            im += f64::from(sample) * angle.sin();
        }
        power += re * re + im * im;
    }
    power / ((steps + 1) as f64)
}

#[must_use]
fn formant_saw_script(fx_chain: &str, extra_section_line: &str) -> String {
    format!(
        "bpm: 120\nmastering: #raw\nautomix: false\n\
         lead = PolySynth(waveform: #saw, cutoff: 20khz, res: 0.0, attack: 1ms, decay: 50ms, sustain: 1.0, release: 50ms, pitch_drift: 0.0, gain: 0.25){fx_chain}\n\
         #main 1bar {{\n    lead [D1:16]\n{extra_section_line}}}\n"
    )
}

#[test]
fn test_ml76_formant_mix_wet_aliases_and_independent_q_factor_scaling() {
    let registry = module_registry();
    for alias in ["mix", "wet", "resonance"] {
        assert_eq!(
            registry.resolve_parameter_name(MODULE_FORMANT, alias),
            "resonance"
        );
        let def = registry
            .get_parameter_definition(MODULE_FORMANT, alias)
            .unwrap_or_else(|| panic!("MODULE_FORMANT missing parameter definition for {alias}"));
        assert_eq!(def.name, "resonance");
        assert!((def.min - 0.0).abs() < 1.0e-6 && (def.max - 1.0).abs() < 1.0e-6);
    }

    // 1. `.formant(vowel: #a, res: 0.90, mix: 0.0)`, standalone `Formant(vowel: #a, emphasis: 0.90, mix: 0.0)`, and `wet: 1.0`:
    let (dry_pcm, _) = render_mono(&formant_saw_script("", ""), SR_48K, ONE_BAR_SECS_AT_120BPM);
    let (mix_zero_pcm, mix_zero_graph) = render_mono(
        &formant_saw_script(".formant(vowel: #a, res: 0.90, mix: 0.0)", ""),
        SR_48K,
        ONE_BAR_SECS_AT_120BPM,
    );
    let standalone_script = "bpm: 120\nmastering: #raw\nautomix: false\n\
        lead = PolySynth(waveform: #saw, cutoff: 20khz, res: 0.0, attack: 1ms, decay: 50ms, sustain: 1.0, release: 50ms, pitch_drift: 0.0, gain: 0.25)\n\
        fmt = Formant(vowel: #a, emphasis: 0.90, mix: 0.0)\nlead -> fmt -> out\n#main 1bar {\n    lead [D1:16]\n}\n";
    let (standalone_pcm, mut canon_res_graph) =
        render_mono(standalone_script, SR_48K, ONE_BAR_SECS_AT_120BPM);
    let fmt_cfg = canon_res_graph.nodes.get_mut("fmt").expect("fmt node");
    let emp_v = fmt_cfg.params.remove("emphasis").expect("emphasis key");
    fmt_cfg.params.insert("resonance".to_string(), emp_v);
    let (full_wet_pcm, wet_alias_graph) = render_mono(
        &formant_saw_script(".formant(vowel: #a, res: 0.90, wet: 1.0)", ""),
        SR_48K,
        ONE_BAR_SECS_AT_120BPM,
    );

    let expected_q_90 = 4.0 + 14.0 * 0.90_f32;
    for (label, graph, expected_wet) in [
        ("res+mix:0.0", &mix_zero_graph, 0.0_f32),
        ("resonance+mix:0.0", &canon_res_graph, 0.0_f32),
        ("res+wet:1.0", &wet_alias_graph, 1.0_f32),
    ] {
        let (serialized, _) = compile_to_serialized_graph(graph);
        let fnode = serialized
            .nodes
            .values()
            .find(|n| n.module_type == MODULE_FORMANT)
            .expect("Serialized graph must contain Formant node");
        let q_factor = *fnode
            .parameters
            .get("q_factor")
            .expect("must emit q_factor");
        let resonance = *fnode
            .parameters
            .get("resonance")
            .expect("must emit resonance");
        assert!(
            (q_factor - expected_q_90).abs() < 1.0e-4,
            "{label}: got q={q_factor}"
        );
        assert!(
            (resonance - expected_wet).abs() < 1.0e-5,
            "{label}: got res={resonance}"
        );
    }

    let settle = (0.05 * SR_48K) as usize;
    assert!(rms_f64(&dry_pcm[settle..]) > 0.02);
    for (label, pcm) in [
        ("res+mix:0", &mix_zero_pcm),
        ("emphasis+mix:0", &standalone_pcm),
    ] {
        let max_diff = dry_pcm[settle..]
            .iter()
            .zip(&pcm[settle..])
            .map(|(&a, &b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 1.0e-5,
            "{label}: mix 0.0 must match dry, got {max_diff}"
        );
    }

    // 2. High-Q (`res: 0.95`, Q=17.3) vs Low-Q (`res: 0.05`, Q=4.7) spectral sharpness on `#a`:
    let (hi_q_pcm, hi_q_graph) = render_mono(
        &formant_saw_script(".formant(vowel: #a, res: 0.95, mix: 1.0)", ""),
        SR_48K,
        ONE_BAR_SECS_AT_120BPM,
    );
    let (lo_q_pcm, lo_q_graph) = render_mono(
        &formant_saw_script(".formant(vowel: #a, res: 0.05, mix: 1.0)", ""),
        SR_48K,
        ONE_BAR_SECS_AT_120BPM,
    );
    for (expected_q, graph) in [(17.3_f32, &hi_q_graph), (4.7_f32, &lo_q_graph)] {
        let (serialized, _) = compile_to_serialized_graph(graph);
        let fnode = serialized
            .nodes
            .values()
            .find(|n| n.module_type == MODULE_FORMANT)
            .expect("Formant node must exist");
        assert!((fnode.parameters["q_factor"] - expected_q).abs() < 1.0e-4);
    }

    let win = (0.25 * SR_48K) as usize..(1.50 * SR_48K) as usize;
    let peak_to_valley_db = |pcm: &[f32]| -> f64 {
        let slice = &pcm[win.clone()];
        let peaks = (band_power(slice, 730.0, 30.0, 10.0, SR_48K)
            + band_power(slice, 1090.0, 30.0, 10.0, SR_48K)
            + band_power(slice, 2440.0, 40.0, 10.0, SR_48K))
            / 3.0;
        let valleys = f64::midpoint(
            band_power(slice, 400.0, 30.0, 10.0, SR_48K),
            band_power(slice, 1600.0, 40.0, 10.0, SR_48K),
        );
        10.0 * (peaks / valleys.max(1.0e-18)).log10()
    };
    let (ptv_hi_q, ptv_lo_q) = (peak_to_valley_db(&hi_q_pcm), peak_to_valley_db(&lo_q_pcm));
    assert!(
        ptv_hi_q > ptv_lo_q + 5.0,
        "res: 0.95 (Q=17.3) must yield >5 dB sharper #a peaks than res: 0.05 (Q=4.7): hi={ptv_hi_q:.2} dB vs lo={ptv_lo_q:.2} dB"
    );

    // 3. Section automation `lead.formant.mix 0.0 -> 1.0 over 1bar` + `Param::modulated` to 0.0:
    let (ramp_pcm, _) = render_mono(
        &formant_saw_script(
            ".formant(vowel: #a, res: 0.90, mix: 0.0)",
            "    lead.formant.mix 0.0 -> 1.0 over 1bar #lin\n",
        ),
        SR_48K,
        ONE_BAR_SECS_AT_120BPM,
    );
    let estimate_wet = |start_sec: f32, end_sec: f32| -> f64 {
        let (s, e) = ((start_sec * SR_48K) as usize, (end_sec * SR_48K) as usize);
        let (mut num, mut den) = (0.0_f64, 0.0_f64);
        for idx in s..e {
            let dw = f64::from(full_wet_pcm[idx]) - f64::from(dry_pcm[idx]);
            let dr = f64::from(ramp_pcm[idx]) - f64::from(dry_pcm[idx]);
            num += dr * dw;
            den += dw * dw;
        }
        assert!(den > 1.0e-6);
        num / den
    };
    let (early_wet, mid_wet, late_wet) = (
        estimate_wet(0.05, 0.15),
        estimate_wet(0.95, 1.05),
        estimate_wet(1.85, 1.95),
    );
    assert!(
        early_wet < 0.15,
        "Early-bar wet must be < 0.15 (unclamped), got {early_wet:.4}"
    );
    assert!(
        (0.40..=0.60).contains(&mid_wet),
        "Mid-bar wet must cross ~0.50, got {mid_wet:.4}"
    );
    assert!(
        late_wet > 0.88,
        "Late-bar wet must approach 1.0, got {late_wet:.4}"
    );
    let max_step = ramp_pcm
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(ramp_pcm.iter().all(|s| s.is_finite()) && max_step < 0.25);

    // Direct `Param::modulated` excursion down to `0.0` on `FormantNode::resonance`:
    let mut node = FormantNode::default();
    node.set_parameter("resonance", DataValue::Control(0.85));
    let frames = 512_usize;
    let mod_offsets = vec![-0.90_f32; frames];
    let mut param_slices = [None; MAX_NODE_PARAMS];
    let res_idx = FormantNode::parameter_index("resonance").expect("resonance index");
    param_slices[res_idx as usize] = Some(&mod_offsets[..]);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        channels: 1,
        sample_rate: f64::from(SR_48K),
        param_slices: &param_slices,
        ..ProcessContext::default()
    };
    let mut in_buf = pool.get_audio_buffer_zeroed(frames, 1);
    let dry_ref: Vec<f32> = (0..frames)
        .map(|i| 0.4 * (core::f32::consts::TAU * 220.0 * (i as f32) / SR_48K).sin())
        .collect();
    in_buf.as_raw_mut().copy_from_slice(&dry_ref);
    let batch = DataBatch::new(vec![
        DataValue::Audio(in_buf),
        DataValue::None,
        DataValue::None,
    ]);
    let out = node.process_buffer(batch, frames, &mut pool, &ctx);
    let out_raw = out[0]
        .as_audio()
        .expect("FormantNode audio output")
        .as_raw();
    assert!(
        node.smoothed_resonance < 1.0e-3,
        "got {}",
        node.smoothed_resonance
    );
    let tail_diff = out_raw[frames / 2..]
        .iter()
        .zip(&dry_ref[frames / 2..])
        .map(|(&a, &b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(tail_diff < 1.0e-3, "got tail_diff={tail_diff}");
    out.return_to_pool(&mut pool);

    // 4. `FormantNode` ports (`vowel`, `resonance`) are registered in `NATIVE_RELATIVE_MOD_TARGETS`
    // so modulation cables (`lfo -> formant.vowel`) use relative offsets (`center = 0.0`) rather
    // than inserting an absolute `ModMap` that `FormantNode` would double-add to `self.vowel`:
    let unity_mod_graph = compile(
        "bpm: 120\nmastering: #raw\nautomix: false\nwob = Lfo(rate: 2hz, depth: 0.3)\nlead = Saw().formant(vowel: 0.5, res: 0.8)\nwob -> lead.formant.vowel\nlead [D1:16]\n",
    );
    assert!(
        unity_mod_graph.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        unity_mod_graph.diagnostics
    );
    let (unity_serialized, _) =
        compile_to_serialized_graph(unity_mod_graph.graph.as_ref().expect("compiled graph"));
    assert!(
        !unity_serialized
            .nodes
            .values()
            .any(|n| n.module_type == "ModMap"),
        "Unity modulation cable into Formant.vowel must stay direct without a ModMap"
    );

    let atten_mod_graph = compile(
        "bpm: 120\nmastering: #raw\nautomix: false\nwob = Lfo(rate: 2hz, depth: 1.0)\nlead = Saw().formant(vowel: 0.5, res: 0.8)\nwob * 0.4 -> lead.formant.vowel\nlead [D1:16]\n",
    );
    assert!(
        atten_mod_graph.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        atten_mod_graph.diagnostics
    );
    let (atten_serialized, _) =
        compile_to_serialized_graph(atten_mod_graph.graph.as_ref().expect("compiled graph"));
    let mod_map_node = atten_serialized
        .nodes
        .values()
        .find(|n| n.module_type == "ModMap")
        .expect("Attenuverted Formant.vowel modulation must emit relative attenuverter ModMap");
    let center = mod_map_node
        .parameters
        .get("center")
        .copied()
        .unwrap_or(1.0);
    let scale = mod_map_node.parameters.get("scale").copied().unwrap_or(0.0);
    assert!(
        center.abs() < 1.0e-6 && (scale - 0.4).abs() < 1.0e-6,
        "Formant.vowel ModMap must be centered at 0.0 (relative offset, not 0.5 base), got center={center}, scale={scale}"
    );
}

#[test]
fn test_ml76_automation_curve_precomputes_is_db_in_o1_and_interpolates_db_ramps() {
    let script = "\
bpm: 120
mastering: #raw
automix: false
lead = PolySynth(waveform: #sine, cutoff: 20khz, res: 0.0, attack: 1ms, decay: 20ms, sustain: 1.0, release: 50ms, pitch_drift: 0.0, gain: -18db)
#main 3bars {
    lead [A2:48]
    lead.gain -18db -> 0db over 2bars #lin
    lead.cutoff 400hz -> 3.2khz over 2bars #lin
}
";
    let (mono, graph) = render_mono(script, SR_48K, THREE_BARS_SECS_AT_120BPM);

    let (mut saw_db_curve, mut saw_hz_curve) = (false, false);
    for ev in graph
        .events
        .iter()
        .filter(|e| e.event_type == EVENT_AUTOMATE)
    {
        let curve = parse_automation_event(ev).expect("EVENT_AUTOMATE must parse");
        let param = ev
            .params
            .get(PARAM_PARAMETER)
            .and_then(serde_json::Value::as_str);
        if param == Some("gain") {
            assert!(curve.is_db && !curve.is_log_hz);
            saw_db_curve = true;
        } else if param == Some("cutoff") {
            assert!(!curve.is_db && curve.is_log_hz);
            saw_hz_curve = true;
        }
    }
    assert!(saw_db_curve && saw_hz_curve);

    let mut runtime = AudioRuntime::new(SR_48K);
    runtime.load_graph(graph, false);
    assert!(
        runtime
            .automations
            .iter()
            .any(|c| c.parameter == "gain" && c.is_db)
    );
    assert!(
        runtime
            .automations
            .iter()
            .any(|c| c.parameter == "cutoff" && !c.is_db)
    );

    let window_rms = |center_sec: f32| -> f64 {
        let half_win = (0.04 * SR_48K) as usize;
        let center = (center_sec * SR_48K) as usize;
        rms_f64(&mono[center - half_win..center + half_win])
    };
    let rms_mid_beat4 = window_rms(2.00);
    let rms_end_beat8 = window_rms(4.08);
    assert!(
        rms_end_beat8 > 0.05,
        "Endpoint at 0 dB must be audible: {rms_end_beat8}"
    );

    let ratio_mid_to_end = rms_mid_beat4 / rms_end_beat8;
    let ratio_db = 20.0 * ratio_mid_to_end.max(1.0e-12).log10();
    let expected_lin = 10.0_f64.powf(-9.0 / 20.0);
    assert!(
        (ratio_db - (-9.0)).abs() <= 1.5,
        "Midpoint (-9 dB -> ~{expected_lin:.4}) vs endpoint (0 dB) mismatch: ratio={ratio_mid_to_end:.4} ({ratio_db:.2} dB)"
    );
}

#[test]
fn test_ml76_step_lock_pass_boundary_scoped_per_target_node() {
    let make_lock_script = |lead_pat: &str, arp_pat: &str| -> String {
        format!(
            "bpm: 120\nmastering: #raw\nautomix: false\n\
             locked_lead = PolySynth(waveform: #saw, cutoff: 4khz, res: 0.2, attack: 1ms, decay: 100ms, sustain: 0.8, release: 40ms, pitch_drift: 0.0, gain: 0.2)\n\
             unrelated_arp = PolySynth(waveform: #triangle, cutoff: 3khz, res: 0.1, attack: 1ms, decay: 40ms, sustain: 0.5, release: 20ms, pitch_drift: 0.0, gain: 0.2)\n\
             #main 1bar {{\n    locked_lead {lead_pat}\n    unrelated_arp {arp_pat}\n}}\n"
        )
    };
    let script_a = make_lock_script(
        "[C4(cutoff: 700hz) _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]",
        "[C3 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]",
    );
    let script_b = make_lock_script(
        "[C4(cutoff: 700hz) _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]",
        "[C3 D3 E3 F3 G3 A3 B3 C4]/32 * 4",
    );
    let script_c = make_lock_script(
        "[C4(cutoff: 700hz) _ _ C4  _ _ _ _  _ _ _ _  _ _ _ _]",
        "[C3 D3 E3 F3 G3 A3 B3 C4]/32 * 4",
    );

    let step_blocks = |script: &str| -> (AudioRuntime, Vec<f32>) {
        let graph = compile_clean(script);
        let mut rt = AudioRuntime::new(SR_48K);
        rt.load_graph(graph, false);
        rt.play();
        let num_blocks = 187_usize;
        let mut mono = Vec::with_capacity(num_blocks * OUTER_BLOCK_FRAMES);
        for _ in 0..num_blocks {
            let (l, r) = rt.process_block(OUTER_BLOCK_FRAMES);
            mono.extend(l.iter().zip(&r).map(|(&a, &b)| f32::midpoint(a, b)));
        }
        (rt, mono)
    };

    let (rt_a, pcm_a) = step_blocks(&script_a);
    let (rt_b, pcm_b) = step_blocks(&script_b);
    let (rt_c, pcm_c) = step_blocks(&script_c);

    let (id_a, id_b, id_c) = (
        rt_a.name_to_node_id["locked_lead"],
        rt_b.name_to_node_id["locked_lead"],
        rt_c.name_to_node_id["locked_lead"],
    );
    assert!(
        rt_a.active_step_locks
            .contains(&(id_a, "cutoff".to_string()))
    );
    assert!(
        rt_b.active_step_locks
            .contains(&(id_b, "cutoff".to_string()))
    );
    assert_eq!(
        rt_b.engine_pass_count(),
        rt_a.engine_pass_count(),
        "Unrelated mid-block note_ons forced extra passes: a={}, b={}",
        rt_a.engine_pass_count(),
        rt_b.engine_pass_count()
    );
    assert!(
        rms_f64(&pcm_b[24_000..]) > rms_f64(&pcm_a[24_000..]) * 4.0
            && rms_f64(&pcm_b[24_000..]) > 0.01
    );

    // Locked node's own mid-block unlocked note_on at beat 0.75 (frame 18,000) splits +1 pass:
    assert_eq!(rt_c.engine_pass_count(), rt_a.engine_pass_count() + 1);
    assert!(
        !rt_c
            .active_step_locks
            .contains(&(id_c, "cutoff".to_string()))
    );
    let hi_c = band_power(&pcm_c[18_500..22_500], 2_200.0, 400.0, 50.0, SR_48K);
    let hi_b = band_power(&pcm_b[18_500..22_500], 2_200.0, 400.0, 50.0, SR_48K);
    assert!(
        hi_c > hi_b * 4.0,
        "Baseline 4kHz cutoff not restored: c={hi_c:.4}, b={hi_b:.4}"
    );
}

#[test]
fn test_ml76_vocoder_envelope_coeff_sample_rate_invariance() {
    assert_eq!(
        (VocoderNode::sample_rate_envelope_coeff(VOCODER_ATK_44K1, SR_44K1) - VOCODER_ATK_44K1)
            .abs(),
        0.0
    );
    assert_eq!(
        (VocoderNode::sample_rate_envelope_coeff(VOCODER_REL_44K1, SR_44K1) - VOCODER_REL_44K1)
            .abs(),
        0.0
    );

    let one_minus_inv_e = 1.0 - (-1.0_f64).exp();
    let step_time_63pct_sec = |coeff: f32, sr: f32| -> f64 {
        let (mut env, alpha) = (0.0_f64, f64::from(coeff));
        for frames in 1..=100_000_usize {
            env += alpha * (1.0 - env);
            if env >= one_minus_inv_e {
                return (frames as f64) / f64::from(sr);
            }
        }
        panic!("Envelope failed to reach 1 - 1/e within 100k frames");
    };

    for base_coeff in [VOCODER_ATK_44K1, VOCODER_REL_44K1] {
        let times: Vec<f64> = [SR_44K1, SR_48K, SR_96K]
            .iter()
            .map(|&sr| {
                step_time_63pct_sec(VocoderNode::sample_rate_envelope_coeff(base_coeff, sr), sr)
            })
            .collect();
        let span_ms = (times.iter().copied().fold(0.0_f64, f64::max)
            - times.iter().copied().fold(f64::INFINITY, f64::min))
            * 1_000.0;
        assert!(
            span_ms < 0.10,
            "coeff={base_coeff} step-time span={span_ms:.4} ms ({times:?})"
        );
    }

    let measure_post_gate_decay_db = |sr: f32| -> f64 {
        let mut ctx = OfflineRenderContext::new(f64::from(sr), 1);
        let (mod_id, car_id, voc_id) = (generate_node_id(), generate_node_id(), generate_node_id());

        let mod_node = Box::new(AudioInNode::default());
        let mut car_node = Box::new(OscillatorNode::default());
        car_node.set_parameter("freq", DataValue::Control(110.0));
        car_node.set_parameter("waveform", DataValue::Control(1.0));
        let mut voc_node = Box::new(VocoderNode::default());
        voc_node.set_parameter("bands", DataValue::Control(6.0));
        voc_node.set_parameter("mix", DataValue::Control(1.0));

        let definitions = vec![
            (mod_id, mod_node.definition()),
            (car_id, car_node.definition()),
            (voc_id, voc_node.definition()),
        ];
        let wire = |s_node, s_port: &str, t_node, t_port: &str| SerializedWire {
            source_node: s_node,
            source_port: s_port.to_string(),
            target_node: t_node,
            target_port: t_port.to_string(),
        };
        let serialized_wires = vec![
            wire(mod_id, "out", voc_id, "input"),
            wire(car_id, "out", voc_id, "carrier"),
        ];
        let (wires, execution_order) =
            compile_topology(&[mod_id, car_id, voc_id], &serialized_wires, &definitions)
                .expect("Vocoder AudioGraph topology must compile");

        let sender = ctx.command_sender();
        let rx = sender.receiver();
        for cmd in [
            AudioCommand::SpawnNode(mod_id, mod_node),
            AudioCommand::SpawnNode(car_id, car_node),
            AudioCommand::SpawnNode(voc_id, voc_node),
            AudioCommand::UpdateTopology {
                wires,
                execution_order,
                definitions,
                modulations: Vec::new(),
            },
            AudioCommand::SetMasterOutput(Some(voc_id)),
        ] {
            sender.send(cmd).expect("send Vocoder graph setup command");
        }
        ctx.state.process_incoming_commands(&rx);
        ctx.state.compute_active_nodes_for_subsystems();

        let on_frames = (0.020 * sr).round() as usize;
        let total_frames = on_frames + (0.040 * sr).round() as usize;
        let modulator_pcm: Vec<f32> = (0..total_frames)
            .map(|n| {
                if n < on_frames {
                    0.22 * (core::f32::consts::TAU * 500.0 * (n as f32) / sr).sin()
                } else {
                    0.0
                }
            })
            .collect();

        let mut rendered = Vec::with_capacity(total_frames);
        for mod_chunk in modulator_pcm.chunks(64) {
            let mut out_block = vec![0.0_f32; mod_chunk.len()];
            ctx.state.process(&mut out_block, Some(mod_chunk), &rx);
            rendered.extend_from_slice(&out_block);
        }

        let steady =
            rms_f64(&rendered[(0.014 * sr).round() as usize..(0.019 * sr).round() as usize]);
        let decay =
            rms_f64(&rendered[(0.024 * sr).round() as usize..(0.026 * sr).round() as usize]);
        assert!(steady > 1.0e-3 && decay > 1.0e-7, "sr={sr}");
        20.0 * (decay / steady).log10()
    };

    let d44 = measure_post_gate_decay_db(SR_44K1);
    let d48 = measure_post_gate_decay_db(SR_48K);
    let d96 = measure_post_gate_decay_db(SR_96K);
    let span_db = d44.max(d48).max(d96) - d44.min(d48).min(d96);
    assert!(
        span_db < 1.5,
        "Vocoder decay at t=+5 ms diverged across sample rates: 44.1k={d44:.2} dB, 48k={d48:.2} dB, 96k={d96:.2} dB (span={span_db:.2} dB)"
    );
}
