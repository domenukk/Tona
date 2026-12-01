//! `ML.104` Gate R integration suite verifying:
//! 1. `GranularCloudPad` `size: 160ms` fix (no `60,000 ms` 60-second grain exhaustion/drone bug,
//!    clean post-`NoteOff` release, `|L - R| < 1.0 dB`, calibrated solo RMS, `TP < 0.85`).
//! 2. `Strings` & `TriadEnsemblePad` solo mono-compatibility (`corr >= +0.30` with lush width),
//!    `GlassBowls` zero narrowband ultrasonic modal spurs (`hf_spur_count == 0`), and
//!    `CathedralOrgan` / `DeepHouseChords` (`44.1 kHz` & `48 kHz`) RMS calibration.
//! 3. `Waveguide` call-site filter (`cutoff:`, `res:`, `drive:`, `lpf:`, `hpf:`) & `decay:`
//!    overrides across `AcousticGuitar` / `ArchtopJazzGuitar`, plus strict non-hijacking of
//!    downstream `.compress(attack:, release:)` when `attack:` / `release:` is passed.
//! 4. `KettleDrum(cutoff: ...)` preserving `.hpf(42hz)` while attaching a genuine lowpass stage,
//!    and `VelvetChoir` / `AngelicChoir` (`Voice`) routing `cutoff:` / `res:` / `lpf:` / `hpf:`
//!    onto their `.lpf(...)` / `.hpf(...)` stages instead of `Eq`.
//! 5. `Fm` carrier envelope (`attack:`, `decay:`, `sustain:`, `release:`) overrides across
//!    `FmBrass` / `FmPiano` / `FmBass`, `FmBass(cutoff: 4000hz)` &
//!    `CleanElectricGuitar(cutoff: 8000hz)` centroid opening, `ModalSynth` `decay:`/`release:` ->
//!    `damping` & ghost-param rejection, and `DubChordThrow` `.gain(-6db)` / root `gain:` fidelity.

use tonalang::{
    analysis::{AudioAnalyzer, streaming::StreamingMasterMeter},
    audio_engine_bridge::compile_to_serialized_graph,
    compile,
    runtime::AudioRuntime,
    types::constants::SEVERITY_ERROR,
};

const SR_44K: f32 = 44_100.0;
const SR_48K: f32 = 48_000.0;
const DEFAULT_BPM: f64 = 120.0;

const EXPECTED_GRAIN_SIZE_MS: f32 = 160.0;
const GRAIN_SIZE_TOL_MS: f32 = 0.5;
const MIN_SOLO_PAD_RMS_DBFS: f32 = -20.5;
const MAX_SOLO_PAD_RMS_DBFS: f32 = -14.5;
const MAX_GRANULAR_PEAK: f32 = 0.85;
const MAX_GRANULAR_LR_DB: f32 = 1.0;
const MIN_GRANULAR_DECAY_DROP_DB: f32 = 15.0;

const MIN_SOLO_ENSEMBLE_CORR: f64 = 0.30;
const MIN_SOLO_ENSEMBLE_WIDTH: f32 = 0.25;
const MIN_GLASS_CHIME_HIGH_MID_DB: f32 = -36.0;

const MIN_CALIB_RMS_DBFS: f32 = -21.0;
const MAX_CALIB_RMS_DBFS: f32 = -14.0;
const MAX_CATHEDRAL_SOLO_DBFS: f32 = -14.2;
const MIN_DEEP_HOUSE_48K_DBFS: f32 = -20.5;

const MIN_CUTOFF_CENTROID_LIFT_HZ: f32 = 220.0;
const MIN_PCM_DIFF: f32 = 0.005;
const EXPECTED_ARCHTOP_COMP_ATTACK_S: f64 = 0.006;
const EXPECTED_KET_HPF_HZ: f64 = 42.0;
const PARAM_TOL: f64 = 1.0e-4;

const MIN_FM_SLOW_ATTACK_ATTEN_RATIO: f32 = 1.6;
const MIN_FM_LONG_RELEASE_BOOST_RATIO: f32 = 1.8;
const EXPECTED_MINUS_6DB: f64 = -6.0206;
const GAIN_DB_TOL: f64 = 0.35;

const AMP_DB_SCALE_F32: f32 = 20.0;
const AMP_DB_SCALE_F64: f64 = 20.0;
const EPS_F32: f32 = 1.0e-9;
const EPS_POW_F64: f64 = 1.0e-18;

#[must_use]
fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn window_rms(left: &[f32], right: &[f32], sr: f32, t0: f32, t1: f32) -> f32 {
    let i0 = ((t0 * sr) as usize).min(left.len());
    let i1 = ((t1 * sr) as usize).min(left.len());
    if i1 <= i0 {
        return 0.0;
    }
    f32::midpoint(slice_rms(&left[i0..i1]), slice_rms(&right[i0..i1]))
}

#[must_use]
fn stereo_corr(left: &[f32], right: &[f32]) -> f64 {
    let mut l_sq = 0.0_f64;
    let mut r_sq = 0.0_f64;
    let mut dot = 0.0_f64;
    for (&l, &r) in left.iter().zip(right) {
        let lf = f64::from(l);
        let rf = f64::from(r);
        l_sq += lf * lf;
        r_sq += rf * rf;
        dot += lf * rf;
    }
    dot / (l_sq * r_sq).sqrt().max(EPS_POW_F64)
}

#[must_use]
fn max_stereo_diff(al: &[f32], ar: &[f32], bl: &[f32], br: &[f32]) -> f32 {
    let dl = al
        .iter()
        .zip(bl)
        .map(|(&a, &b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    let dr = ar
        .iter()
        .zip(br)
        .map(|(&a, &b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    dl.max(dr)
}

fn compile_and_render_sr(script: &str, secs: f32, sr: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Expected 0 diagnostics for script:\n{script}\ngot: {:?}",
        res.diagnostics
    );
    let graph = res.graph.expect("compiled graph");
    let mut rt = AudioRuntime::new(sr);
    rt.load_graph(graph, false);
    rt.set_subsystem_mask(audio_engine::RenderSubsystemMask::HEADLESS_AUDIO_ONLY);
    rt.render_offline(secs)
}

fn assert_has_compile_error(label: &str, script: &str) {
    let res = compile(script);
    let has_err = res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR);
    assert!(
        has_err,
        "{label}: expected strict compile error diagnostic, got: {:?}",
        res.diagnostics
    );
}

#[test]
fn test_ml104_granular_cloud_pad_160ms_grain_release_lr_balance_and_rms() {
    let solo_script = "\
mastering: #raw
automix: false
bpm: 120
pad = GranularCloudPad
#s 2bars {
    pad [C4:2beats _:2beats | _:1bar]
}
";
    let res = compile(solo_script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);
    let graph = res.graph.expect("GranularCloudPad graph");
    let (ser_graph, name_to_id) = compile_to_serialized_graph(&graph);
    let gran_id = graph
        .nodes
        .iter()
        .find_map(|(k, n)| (n.module_type == "Granular").then_some(k))
        .and_then(|k| name_to_id.get(k))
        .expect("Granular node id in GranularCloudPad");
    let translated = &ser_graph.nodes[gran_id].parameters;
    let size_ms = translated.get("size").copied().unwrap_or(0.0);
    assert!(
        (size_ms - EXPECTED_GRAIN_SIZE_MS).abs() <= GRAIN_SIZE_TOL_MS,
        "GranularCloudPad grain size should translate to {EXPECTED_GRAIN_SIZE_MS} ms, got {size_ms} ms"
    );

    let (left, right) = compile_and_render_sr(solo_script, 4.5, SR_44K);
    let i_2s = (2.0 * SR_44K) as usize;
    let mut meter = StreamingMasterMeter::new(SR_44K);
    meter.push(&left[..i_2s], &right[..i_2s]);
    let rep_2s = meter.report();
    let peak = left
        .iter()
        .chain(&right)
        .fold(0.0_f32, |a, s| a.max(s.abs()));
    let lr_db = AMP_DB_SCALE_F32
        * (slice_rms(&right[..i_2s]).max(EPS_F32) / slice_rms(&left[..i_2s]).max(EPS_F32)).log10();

    let hold_rms = window_rms(&left, &right, SR_44K, 0.25, 0.95);
    let tail_rms = window_rms(&left, &right, SR_44K, 3.80, 4.45);
    let decay_drop_db = AMP_DB_SCALE_F32 * (hold_rms.max(EPS_F32) / tail_rms.max(EPS_F32)).log10();

    assert!(
        (MIN_SOLO_PAD_RMS_DBFS..=MAX_SOLO_PAD_RMS_DBFS).contains(&rep_2s.rms_dbfs),
        "GranularCloudPad solo 1s+1s RMS {:.2} dBFS outside [{MIN_SOLO_PAD_RMS_DBFS}, {MAX_SOLO_PAD_RMS_DBFS}]",
        rep_2s.rms_dbfs
    );
    assert!(
        peak < MAX_GRANULAR_PEAK,
        "GranularCloudPad peak {peak:.3} >= {MAX_GRANULAR_PEAK}"
    );
    assert!(
        lr_db.abs() < MAX_GRANULAR_LR_DB,
        "GranularCloudPad |L-R| imbalance {lr_db:+.2} dB >= {MAX_GRANULAR_LR_DB} dB"
    );
    assert!(
        decay_drop_db >= MIN_GRANULAR_DECAY_DROP_DB,
        "GranularCloudPad post-NoteOff failed to decay cleanly (drop={decay_drop_db:.2} dB, hold={hold_rms:.5}, tail={tail_rms:.5})"
    );
}

#[test]
fn test_ml104_strings_triad_mono_compat_glass_bowls_spurs_and_keys_calibration() {
    for preset in ["Strings", "TriadEnsemblePad"] {
        let src = format!(
            "mastering: #raw\nautomix: false\nbpm: 120\ninst = {preset}\n#s 1bar {{\n    inst [C4:2beats _:2beats]\n}}\n"
        );
        let (l, r) = compile_and_render_sr(&src, 2.0, SR_44K);
        let corr = stereo_corr(&l, &r);
        let rep = AudioAnalyzer::analyze_samples(&l, &r, SR_44K, DEFAULT_BPM);
        let mut meter = StreamingMasterMeter::new(SR_44K);
        meter.push(&l, &r);
        let mrep = meter.report();
        assert!(
            corr >= MIN_SOLO_ENSEMBLE_CORR,
            "{preset} 1s+1s solo correlation {corr:.3} < {MIN_SOLO_ENSEMBLE_CORR}"
        );
        assert!(
            rep.stereo_width >= MIN_SOLO_ENSEMBLE_WIDTH,
            "{preset} stereo width {:.3} < {MIN_SOLO_ENSEMBLE_WIDTH}",
            rep.stereo_width
        );
        assert!(
            (MIN_SOLO_PAD_RMS_DBFS..=MAX_SOLO_PAD_RMS_DBFS).contains(&mrep.rms_dbfs),
            "{preset} 1s+1s solo RMS {:.2} dBFS outside [{MIN_SOLO_PAD_RMS_DBFS}, {MAX_SOLO_PAD_RMS_DBFS}]",
            mrep.rms_dbfs
        );
    }

    let glass_src = "mastering: #raw\nautomix: false\nbpm: 120\ng = GlassBowls\n#s 1bar {\n    g [C4:2beats _:2beats]\n}\n";
    let (gl, gr) = compile_and_render_sr(glass_src, 2.5, SR_44K);
    let glass_rep = AudioAnalyzer::analyze_samples(&gl, &gr, SR_44K, DEFAULT_BPM);
    assert_eq!(
        glass_rep.hf_spur_count, 0,
        "GlassBowls emitted narrowband ultrasonic modal spurs: {:?}",
        glass_rep.diagnostics
    );
    assert!(
        glass_rep.spectral.high_mid_db >= MIN_GLASS_CHIME_HIGH_MID_DB,
        "GlassBowls lost glassy chime overtones: high_mid_db {:.1} dB < {MIN_GLASS_CHIME_HIGH_MID_DB} dB",
        glass_rep.spectral.high_mid_db
    );
    let glass_phrase = "bpm: 120\ninst = GlassBowls\n#audition 2bars {\n    inst ([C3:4 E3:4 [F3 A3 C4]:4 G3:4 | C4:4 [C4 E4 G4]:4 E4:4 C4:4].gate(0.9))\n}\n";
    let (gpl, gpr) = compile_and_render_sr(glass_phrase, 4.5, SR_44K);
    let mut g_meter = StreamingMasterMeter::new(SR_44K);
    g_meter.push(&gpl, &gpr);
    let g_mrep = g_meter.report();
    assert!(
        (MIN_SOLO_PAD_RMS_DBFS..=MAX_SOLO_PAD_RMS_DBFS).contains(&g_mrep.rms_dbfs),
        "GlassBowls RMS {:.2} dBFS outside [{MIN_SOLO_PAD_RMS_DBFS}, {MAX_SOLO_PAD_RMS_DBFS}]",
        g_mrep.rms_dbfs
    );

    let organ_src = "mastering: #raw\nautomix: false\nbpm: 120\no = CathedralOrgan\n#s 1bar {\n    o [C4:1bar]\n}\n";
    let (ol, or_ch) = compile_and_render_sr(organ_src, 2.0, SR_44K);
    let mut o_meter = StreamingMasterMeter::new(SR_44K);
    o_meter.push(&ol, &or_ch);
    let o_rms = o_meter.report().rms_dbfs;
    assert!(
        (MIN_CALIB_RMS_DBFS..=MAX_CATHEDRAL_SOLO_DBFS).contains(&o_rms),
        "CathedralOrgan 2s C4 RMS {o_rms:.2} dBFS outside [{MIN_CALIB_RMS_DBFS}, {MAX_CATHEDRAL_SOLO_DBFS}]"
    );

    let dh_src = "bpm: 120\ninst = DeepHouseChords\n#audition 2bars {\n    inst ([C3:4 E3:4 [F3 A3 C4]:4 G3:4 | C4:4 [C4 E4 G4]:4 E4:4 C4:4].gate(0.9))\n}\n";
    for sr in [SR_44K, SR_48K] {
        let (dl, dr) = compile_and_render_sr(dh_src, 4.5, sr);
        let mut d_meter = StreamingMasterMeter::new(sr);
        d_meter.push(&dl, &dr);
        let d_rms = d_meter.report().rms_dbfs;
        assert!(
            (MIN_DEEP_HOUSE_48K_DBFS..=MAX_CALIB_RMS_DBFS).contains(&d_rms),
            "DeepHouseChords @ {sr} Hz RMS {d_rms:.2} dBFS outside [{MIN_DEEP_HOUSE_48K_DBFS}, {MAX_CALIB_RMS_DBFS}]"
        );
    }
}

#[test]
fn test_ml104_waveguide_filter_and_decay_overrides_and_non_hijacked_compressor() {
    for preset in [
        "AcousticGuitar",
        "Harp",
        "NylonPluck",
        "Pizzicato",
        "ArchtopJazzGuitar",
    ] {
        let dark = format!(
            "mastering: #raw\nautomix: false\nbpm: 120\ng = {preset}(cutoff: 900hz, res: 0.05)\n#s 1bar {{\n    g [E4 G4 B4 E5]\n}}\n"
        );
        let bright = format!(
            "mastering: #raw\nautomix: false\nbpm: 120\ng = {preset}(cutoff: 9000hz, res: 0.05)\n#s 1bar {{\n    g [E4 G4 B4 E5]\n}}\n"
        );
        let (dl, dr) = compile_and_render_sr(&dark, 2.0, SR_44K);
        let (bl, br) = compile_and_render_sr(&bright, 2.0, SR_44K);
        let rep_d = AudioAnalyzer::analyze_samples(&dl, &dr, SR_44K, DEFAULT_BPM);
        let rep_b = AudioAnalyzer::analyze_samples(&bl, &br, SR_44K, DEFAULT_BPM);
        assert!(
            max_stereo_diff(&dl, &dr, &bl, &br) > MIN_PCM_DIFF
                && rep_b.spectral_centroid_hz > rep_d.spectral_centroid_hz + 20.0
                && rep_b.spectral.high_mid_db > rep_d.spectral.high_mid_db + 10.0,
            "{preset} cutoff override failed: c_dark={:.1} Hz, c_bright={:.1} Hz, hm_dark={:.1} dB, hm_bright={:.1} dB",
            rep_d.spectral_centroid_hz,
            rep_b.spectral_centroid_hz,
            rep_d.spectral.high_mid_db,
            rep_b.spectral.high_mid_db
        );
    }

    let short_wg = "mastering: #raw\nautomix: false\nbpm: 120\ng = ArchtopJazzGuitar(decay: 80ms)\n#s 1bar {\n    g [C3:1 _ _ _]\n}\n";
    let long_wg = "mastering: #raw\nautomix: false\nbpm: 120\ng = ArchtopJazzGuitar(decay: 3s)\n#s 1bar {\n    g [C3:1 _ _ _]\n}\n";
    let (sl, sr) = compile_and_render_sr(short_wg, 1.4, SR_44K);
    let (ll, lr) = compile_and_render_sr(long_wg, 1.4, SR_44K);
    let short_tail = window_rms(&sl, &sr, SR_44K, 0.55, 1.25);
    let long_tail = window_rms(&ll, &lr, SR_44K, 0.55, 1.25);
    assert!(
        long_tail > short_tail * 1.35,
        "ArchtopJazzGuitar(decay:) failed to update Waveguide feedback: short_tail={short_tail:.5}, long_tail={long_tail:.5}"
    );

    // CRITICAL: Bare `attack:` / `release:` on `ArchtopJazzGuitar` must NEVER hijack `.compress(...)`!
    let bad_attack = compile("bpm: 120\ng = ArchtopJazzGuitar(attack: 250ms)\ng [C3]\n");
    assert!(
        bad_attack
            .diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR),
        "ArchtopJazzGuitar(attack: 250ms) must emit an error rather than hijacking Compressor.attack: {:?}",
        bad_attack.diagnostics
    );
    if let Some(ref g) = bad_attack.graph {
        for node in g.nodes.values().filter(|n| n.module_type == "Compressor") {
            let comp_att = node
                .params
                .get("attack")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(EXPECTED_ARCHTOP_COMP_ATTACK_S);
            assert!(
                (comp_att - EXPECTED_ARCHTOP_COMP_ATTACK_S).abs() <= PARAM_TOL,
                "Compressor attack was hijacked to {comp_att}s!"
            );
        }
    }
    assert_has_compile_error(
        "archtop_bare_release_rejected",
        "bpm: 120\ng = ArchtopJazzGuitar(release: 900ms)\ng [C3]\n",
    );
}

#[test]
fn test_ml104_kettle_drum_hpf_plus_auto_lpf_and_voice_choir_filter_overrides() {
    let kd_dark_src = "mastering: #raw\nautomix: false\nbpm: 120\nkd = KettleDrum(cutoff: 500hz)\n#s 1bar {\n    kd [C4:2beats _:2beats]\n}\n";
    let kd_bright_src = "mastering: #raw\nautomix: false\nbpm: 120\nkd = KettleDrum(cutoff: 9000hz)\n#s 1bar {\n    kd [C4:2beats _:2beats]\n}\n";
    let kd_res = compile(kd_dark_src);
    assert!(kd_res.diagnostics.is_empty(), "{:?}", kd_res.diagnostics);
    let kd_graph = kd_res.graph.expect("KettleDrum graph");
    let hpf_node = kd_graph
        .nodes
        .values()
        .find(|n| n.module_type == "HighPass")
        .expect("KettleDrum HighPass node must remain intact");
    let hpf_cut = hpf_node
        .params
        .get("cutoff")
        .and_then(serde_json::Value::as_f64)
        .expect("HighPass cutoff");
    assert!(
        (hpf_cut - EXPECTED_KET_HPF_HZ).abs() <= PARAM_TOL,
        "KettleDrum .hpf(42hz) was disturbed: got {hpf_cut}"
    );
    assert!(
        kd_graph.nodes.contains_key("kd_filter"),
        "KettleDrum(cutoff: 500hz) must attach companion lowpass `kd_filter`, got: {:?}",
        kd_graph.nodes.keys().collect::<Vec<_>>()
    );

    let (kdl, kdr) = compile_and_render_sr(kd_dark_src, 1.5, SR_44K);
    let (kbl, kbr) = compile_and_render_sr(kd_bright_src, 1.5, SR_44K);
    let kc_dark =
        AudioAnalyzer::analyze_samples(&kdl, &kdr, SR_44K, DEFAULT_BPM).spectral_centroid_hz;
    let kc_bright =
        AudioAnalyzer::analyze_samples(&kbl, &kbr, SR_44K, DEFAULT_BPM).spectral_centroid_hz;
    assert!(
        max_stereo_diff(&kdl, &kdr, &kbl, &kbr) > 0.25 && kc_bright > kc_dark + 65.0,
        "KettleDrum(cutoff: 500hz vs 9000hz) failed: diff={}, c_dark={kc_dark:.1}, c_bright={kc_bright:.1}",
        max_stereo_diff(&kdl, &kdr, &kbl, &kbr)
    );

    for choir in ["VelvetChoir", "AngelicChoir"] {
        let dark_v = format!(
            "mastering: #raw\nautomix: false\nbpm: 120\nvc = {choir}(cutoff: 900hz, res: 0.4, hpf: 320hz)\n#s 1bar {{\n    vc [C4:1bar]\n}}\n"
        );
        let open_v = format!(
            "mastering: #raw\nautomix: false\nbpm: 120\nvc = {choir}(lpf: 12khz)\n#s 1bar {{\n    vc [C4:1bar]\n}}\n"
        );
        let dark_g = compile(&dark_v).graph.expect("choir dark graph");
        for eq_n in dark_g.nodes.values().filter(|n| n.module_type == "Eq") {
            assert!(
                !eq_n.params.contains_key("cutoff"),
                "{choir}(cutoff: 900hz) leaked `cutoff` onto Eq node: {:?}",
                eq_n.params
            );
        }
        let (vdl, vdr) = compile_and_render_sr(&dark_v, 1.5, SR_44K);
        let (vol, vor) = compile_and_render_sr(&open_v, 1.5, SR_44K);
        let vrep_d = AudioAnalyzer::analyze_samples(&vdl, &vdr, SR_44K, DEFAULT_BPM);
        let vrep_o = AudioAnalyzer::analyze_samples(&vol, &vor, SR_44K, DEFAULT_BPM);
        assert!(
            max_stereo_diff(&vdl, &vdr, &vol, &vor) > MIN_PCM_DIFF
                && vrep_o.spectral_centroid_hz > vrep_d.spectral_centroid_hz + 75.0
                && vrep_o.spectral.high_mid_db > vrep_d.spectral.high_mid_db + 6.0,
            "{choir} filter override failed: vc_dark={:.1} Hz, vc_open={:.1} Hz, hm_dark={:.1} dB, hm_open={:.1} dB",
            vrep_d.spectral_centroid_hz,
            vrep_o.spectral_centroid_hz,
            vrep_d.spectral.high_mid_db,
            vrep_o.spectral.high_mid_db
        );
    }
}

#[test]
fn test_ml104_fm_envelope_fmbass_cleanguitar_modal_ghost_params_and_dub_chord_gain() {
    let fm_hdr = "\
mastering: #raw
automix: false
bpm: 120
preset FmBrass = Fm(algo: 0, op1_ratio: 1, op1_level: 0.9, op1_attack: 0.006, op1_decay: 0.4, op1_sustain: 0.78, op1_release: 0.08, op2_ratio: 1, op2_level: 0.62, op2_attack: 0.012, op2_decay: 0.35, op2_sustain: 0.5, op2_release: 0.08, fm_depth: 1.35, gain: 0.85)
";
    let fm_base = format!("{fm_hdr}b = FmBrass\n#s 1bar {{\n    b [C4:4 _:4 _:2]\n}}\n");
    let fm_slow = format!(
        "{fm_hdr}b = FmBrass(attack: 250ms, release: 900ms)\n#s 1bar {{\n    b [C4:4 _:4 _:2]\n}}\n"
    );
    let slow_graph = compile(&fm_slow).graph.expect("FmBrass slow graph");
    let (slow_ser, slow_ids) = compile_to_serialized_graph(&slow_graph);
    let fm_translated = &slow_ser.nodes[&slow_ids["b"]].parameters;
    assert!(
        !fm_translated.contains_key("attack") && !fm_translated.contains_key("release"),
        "Translated Fm parameters must strip bare attack/release after carrier mapping: {fm_translated:?}"
    );
    assert!((fm_translated["op1_attack"] - 0.25).abs() < 1.0e-4);
    assert!((fm_translated["op1_release"] - 0.90).abs() < 1.0e-4);

    let (fbl, fbr) = compile_and_render_sr(&fm_base, 1.5, SR_44K);
    let (fsl, fsr) = compile_and_render_sr(&fm_slow, 1.5, SR_44K);
    let onset_fast = window_rms(&fbl, &fbr, SR_44K, 0.005, 0.055);
    let onset_slow = window_rms(&fsl, &fsr, SR_44K, 0.005, 0.055);
    let rel_fast = window_rms(&fbl, &fbr, SR_44K, 0.65, 1.15);
    let rel_slow = window_rms(&fsl, &fsr, SR_44K, 0.65, 1.15);
    assert!(
        onset_fast > onset_slow * MIN_FM_SLOW_ATTACK_ATTEN_RATIO
            && rel_slow > rel_fast * MIN_FM_LONG_RELEASE_BOOST_RATIO,
        "FmBrass(attack: 250ms, release: 900ms) failed: onset_fast={onset_fast:.5} vs {onset_slow:.5}, rel_fast={rel_fast:.5} vs {rel_slow:.5}"
    );

    // Dual-carrier `FmPiano` (`algo: 3` -> carriers op1 & op3) must update both carriers!
    let fmp_g = compile("bpm: 120\np = FmPiano(attack: 250ms, release: 900ms)\np [C4]\n")
        .graph
        .expect("FmPiano graph");
    let (fmp_ser, fmp_ids) = compile_to_serialized_graph(&fmp_g);
    let fmp_tr = &fmp_ser.nodes[&fmp_ids["p"]].parameters;
    assert!((fmp_tr["op1_attack"] - 0.25).abs() < 1.0e-4);
    assert!((fmp_tr["op3_attack"] - 0.25).abs() < 1.0e-4);
    assert!((fmp_tr["op1_release"] - 0.90).abs() < 1.0e-4);
    assert!((fmp_tr["op3_release"] - 0.90).abs() < 1.0e-4);

    // `FmBass(cutoff: 4000hz)` and `CleanElectricGuitar(cutoff: 8000hz)` must open centroid!
    let (fb0_l, fb0_r) = compile_and_render_sr(
        "mastering: #raw\nautomix: false\nbpm: 120\nb = FmBass\n#s 1bar {\n    b [C3 E3 G3 C4]\n}\n",
        2.0,
        SR_44K,
    );
    let (fb1_l, fb1_r) = compile_and_render_sr(
        "mastering: #raw\nautomix: false\nbpm: 120\nb = FmBass(cutoff: 4000hz)\n#s 1bar {\n    b [C3 E3 G3 C4]\n}\n",
        2.0,
        SR_44K,
    );
    let c_fb0 =
        AudioAnalyzer::analyze_samples(&fb0_l, &fb0_r, SR_44K, DEFAULT_BPM).spectral_centroid_hz;
    let c_fb1 =
        AudioAnalyzer::analyze_samples(&fb1_l, &fb1_r, SR_44K, DEFAULT_BPM).spectral_centroid_hz;
    assert!(
        c_fb1 - c_fb0 >= MIN_CUTOFF_CENTROID_LIFT_HZ,
        "FmBass(cutoff: 4000hz) stayed clamped: c_base={c_fb0:.1} Hz, c_open={c_fb1:.1} Hz"
    );

    let (cg0_l, cg0_r) = compile_and_render_sr(
        "mastering: #raw\nautomix: false\nbpm: 120\ng = CleanElectricGuitar(cutoff: 700hz)\n#s 1bar {\n    g [E4 G4 B4 E5]\n}\n",
        2.0,
        SR_44K,
    );
    let (cg1_l, cg1_r) = compile_and_render_sr(
        "mastering: #raw\nautomix: false\nbpm: 120\ng = CleanElectricGuitar(cutoff: 8000hz)\n#s 1bar {\n    g [E4 G4 B4 E5]\n}\n",
        2.0,
        SR_44K,
    );
    let c_cg0 =
        AudioAnalyzer::analyze_samples(&cg0_l, &cg0_r, SR_44K, DEFAULT_BPM).spectral_centroid_hz;
    let c_cg1 =
        AudioAnalyzer::analyze_samples(&cg1_l, &cg1_r, SR_44K, DEFAULT_BPM).spectral_centroid_hz;
    assert!(
        c_cg1 - c_cg0 >= 300.0,
        "CleanElectricGuitar(cutoff: 8000hz) stayed clamped: c_700={c_cg0:.1} Hz, c_8000={c_cg1:.1} Hz"
    );

    // `ModalSynth` `release:` / `decay:` -> `damping`, and unwired ghost `attack:` rejected!
    let (vm_short_l, vm_short_r) = compile_and_render_sr(
        "mastering: #raw\nautomix: false\nbpm: 120\nm = TonaMallet(release: 80ms)\n#s 1bar {\n    m [C4:2beats _:2beats]\n}\n",
        2.0,
        SR_44K,
    );
    let (vm_long_l, vm_long_r) = compile_and_render_sr(
        "mastering: #raw\nautomix: false\nbpm: 120\nm = TonaMallet(release: 950ms)\n#s 1bar {\n    m [C4:2beats _:2beats]\n}\n",
        2.0,
        SR_44K,
    );
    assert!(
        max_stereo_diff(&vm_short_l, &vm_short_r, &vm_long_l, &vm_long_r) > MIN_PCM_DIFF,
        "TonaMallet(release:) produced zero PCM diff"
    );
    assert_has_compile_error(
        "modal_ghost_attack_rejected",
        "bpm: 120\nm = TonaMallet(attack: 250ms)\nm [C4]\n",
    );
    assert_has_compile_error(
        "granular_ghost_attack_rejected",
        "bpm: 120\ng = GranularCloudPad(attack: 250ms)\ng [C4]\n",
    );

    // `DubChordThrow` post-chain `.gain(-6db)` attenuates by `-6.02 dB` while `DubChordThrow(gain: 0.5)` sets root `gain = 0.5` (`SPEC.md`).
    let (dub0_l, dub0_r) = compile_and_render_sr(
        "mastering: #raw\nautomix: false\nbpm: 120\nd = DubChordThrow\n#s 1bar {\n    d [<C4 Eb4 G4>:2beats _:2beats]\n}\n",
        2.0,
        SR_44K,
    );
    let (dub_trim_l, dub_trim_r) = compile_and_render_sr(
        "mastering: #raw\nautomix: false\nbpm: 120\nd = DubChordThrow().gain(-6db)\n#s 1bar {\n    d [<C4 Eb4 G4>:2beats _:2beats]\n}\n",
        2.0,
        SR_44K,
    );
    let dub0_rms = f64::from(window_rms(&dub0_l, &dub0_r, SR_44K, 0.0, 2.0));
    let dub_trim_rms = f64::from(window_rms(&dub_trim_l, &dub_trim_r, SR_44K, 0.0, 2.0));
    let trim_db = AMP_DB_SCALE_F64 * (dub_trim_rms / dub0_rms).log10();
    assert!(
        (trim_db - EXPECTED_MINUS_6DB).abs() <= GAIN_DB_TOL,
        "DubChordThrow().gain(-6db) expected ~ -6.02 dB, got {trim_db:+.2} dB"
    );
    let dub_ovr_g = compile("bpm: 120\nd = DubChordThrow(gain: 0.5)\nd [C4]\n")
        .graph
        .expect("DubChordThrow(gain: 0.5)");
    let dub_root_gain = dub_ovr_g.nodes["d"].params["gain"]
        .as_f64()
        .expect("root gain");
    assert!((dub_root_gain - 0.5).abs() <= PARAM_TOL);
}

#[test]
fn test_ml104_companion_auto_filter_env_mapper_default_zero_res_ssot() {
    let cases = [
        (
            "wt_ramp_mapper",
            "wt",
            "mastering: #raw\nautomix: false\nbpm: 120\nwt = Wavetable(position: 0.45)\n#s 1bar {\n    wt [C4:2beats _:2beats]\n    wt.filter_env_amount 0.15 -> 0.85 #lin over 1bar\n}\nsong {\n    #s\n}\n",
            true,
        ),
        (
            "wt_clone_override",
            "wt_c",
            "mastering: #raw\nautomix: false\nbpm: 120\nbase = Wavetable(position: 0.45)\nwt_c = base(filter_env_amount: 0.75, filter_decay: 180ms)\n#s 1bar {\n    wt_c [C4:2beats _:2beats]\n}\nsong {\n    #s\n}\n",
            false,
        ),
        (
            "kd_cutoff_override",
            "kd",
            "mastering: #raw\nautomix: false\nbpm: 120\nkd = KettleDrum(cutoff: 1200hz)\n#s 1bar {\n    kd [C4:2beats _:2beats]\n}\nsong {\n    #s\n}\n",
            false,
        ),
        (
            "wt_bind_override",
            "wt",
            "mastering: #raw\nautomix: false\nbpm: 120\nwt = Wavetable(position: 0.45, filter_env_amount: 0.75, filter_decay: 180ms)\n#s 1bar {\n    wt [C4:2beats _:2beats]\n}\nsong {\n    #s\n}\n",
            false,
        ),
    ];

    for (label, root_id, script, expects_mapper) in cases {
        let res = compile(script);
        assert!(
            res.diagnostics.is_empty(),
            "{label} diagnostics: {:?}",
            res.diagnostics
        );
        let graph = res.graph.expect("compiled graph");
        let filter_key = format!("{root_id}_filter");
        let map_key = format!("{root_id}_fenv_map");
        if expects_mapper {
            assert!(
                graph.nodes.contains_key(&map_key),
                "{label}: expected `{map_key}` from ensure_companion_filter_env_mapper, got {:?}",
                graph.nodes.keys().collect::<Vec<_>>()
            );
        }
        let filter_cfg = graph
            .nodes
            .get(&filter_key)
            .unwrap_or_else(|| panic!("{label}: missing auto-attached `{filter_key}`"));
        let ast_res = filter_cfg
            .params
            .get("resonance")
            .or_else(|| filter_cfg.params.get("res"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(-1.0);
        assert!(
            ast_res.abs() <= PARAM_TOL,
            "{label}: `{filter_key}` AST resonance expected 0.0 (not 0.5), got {ast_res}"
        );

        let (ser_graph, ids) = compile_to_serialized_graph(&graph);
        let ser_filter = &ser_graph.nodes[&ids[&filter_key]];
        let ser_res = f64::from(
            ser_filter
                .parameters
                .get("res")
                .or_else(|| ser_filter.parameters.get("resonance"))
                .copied()
                .unwrap_or(-1.0),
        );
        assert!(
            ser_res.abs() <= PARAM_TOL,
            "{label}: `{filter_key}` ({}) serialized `res` expected 0.0 (not 0.5), got {ser_res}",
            ser_filter.module_type
        );

        let (left, right) = compile_and_render_sr(script, 2.0, SR_44K);
        assert!(left.iter().chain(&right).all(|s| s.is_finite()));
        let peak = left
            .iter()
            .chain(&right)
            .fold(0.0_f32, |a, s| a.max(s.abs()));
        let rms = window_rms(&left, &right, SR_44K, 0.0, 2.0);
        let rep = AudioAnalyzer::analyze_samples(&left, &right, SR_44K, DEFAULT_BPM);
        assert!(
            rms > 1.0e-4 && peak < 0.95 && rep.hf_spur_count == 0,
            "{label}: expected finite un-ringing audio, got rms={rms:.5}, peak={peak:.3}, spurs={}",
            rep.hf_spur_count
        );
    }
}
