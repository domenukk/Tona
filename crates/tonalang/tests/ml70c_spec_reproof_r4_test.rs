//! `ML.70c` Round-4 Gate R integration tests covering `R4-F01` through `R4-F06`:
//! - `R4-F01`: `LfoNode` `SampleAndHold` (`shape: #snh`) holds a constant flat step per cycle
//!   without `t < 0.05` audio-rate white-noise bursts across CLI/script and live `0..=6 -> 5` sweeps.
//! - `R4-F02`: `FmSynthNode` `algo: 4` (`#stack_plus_sub`) outputs Op 2 (`FM_CARRIERS[4] = [true, true, false, false]`)
//!   and `Fm(algo: 0..=7, index: 0.0 vs 4.0)` modulates audibly across all 8 algorithms.
//! - `R4-F03`: Chord-symbol pattern steps support `*n` ratchets (`Cm9*2`, `Cm9*2(cutoff: 300hz)`)
//!   and standalone parameter locks (`Cm9(cutoff: 300hz)` vs `Cm9(cutoff: 7khz)`).
//! - `R4-F04`: `#section` parameter assignments/ramps and `->` modulation pipes reject Appendix B
//!   removed parameter spellings (`x.cut = ...`, `x.cut ... -> ...`, `l * 200hz -> x.cut`), and
//!   `PresetBody::Fragment` validates `.filter(...)`, `.pitch_lock(key:)`, and `#tag` arguments.
//! - `R4-F05`: Generator parameter wiring for `Drum(#kick, pitch: ±Nsemitones)`,
//!   `Saw(detune:, osc_mix:)`, `PolySynth(spread: 0.0 vs 1.0)`, and `Osc(#sine, freq: 220hz)`.
//! - `R4-F06`: `LfoNode` and `LoFiDeckNode` `dirty -> reset() -> render` bit-identity across
//!   `44.1 / 48 / 96 kHz`.

use audio_engine::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    fast_rands::StdRand,
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{LfoNode, lofi_deck::LoFiDeckNode},
};
use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{
        DiagnosticCode,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const MULTI_SAMPLE_RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];
const AUDIBLE_DIFF_MIN: f32 = 0.05;
const RESET_TOLERANCE: f32 = 1.0e-6;
const LFO_SHARED_SEED: u64 = 0x5EED_CAFE;

#[must_use]
fn render_pcm(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>) {
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 compile errors, got: {errors:?}\nScript:\n{script}"
    );
    let Some(graph) = res.graph else {
        panic!("Expected compiled graph for script:\n{script}");
    };
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph, false);
    runtime.render_offline(duration_secs)
}

#[must_use]
fn slice_rms(samples: &[f32], start_sec: f32, end_sec: f32) -> f32 {
    let s = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let e = ((end_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    if e <= s {
        return 0.0;
    }
    let energy: f64 = samples[s..e]
        .iter()
        .map(|&x| {
            let v = f64::from(x);
            v * v
        })
        .sum();
    (energy / ((e - s) as f64)).sqrt() as f32
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

fn assert_strict_error(case_name: &str, script: &str) {
    let res = compile(script);
    assert!(
        res.diagnostics.iter().any(|d| d.severity == SEVERITY_ERROR),
        "[{case_name}] Expected SEVERITY_ERROR diagnostic, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
}

fn assert_removed_spelling(case_name: &str, script: &str, expected_hint_substr: &str) {
    let res = compile(script);
    let removed: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR && d.code == Some(DiagnosticCode::RemovedSpelling))
        .collect();
    assert!(
        !removed.is_empty(),
        "[{case_name}] Expected RemovedSpelling SEVERITY_ERROR, got: {:?}\nScript:\n{script}",
        res.diagnostics
    );
    let joined = removed
        .iter()
        .map(|d| {
            format!(
                "{} {} {}",
                d.message,
                d.suggestion.as_deref().unwrap_or(""),
                d.help.as_deref().unwrap_or("")
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
        .to_ascii_lowercase();
    assert!(
        joined.contains(&expected_hint_substr.to_ascii_lowercase()),
        "[{case_name}] Expected RemovedSpelling hint '{expected_hint_substr}', got: {joined}"
    );
}

fn assert_zero_diags(case_name: &str, script: &str) {
    let res = compile(script);
    let bad: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .collect();
    assert!(
        bad.is_empty(),
        "[{case_name}] Expected 0 errors and 0 warnings, got: {bad:?}\nScript:\n{script}"
    );
}

#[test]
fn r4_f01_lfo_sample_and_hold_holds_flat_step_without_white_noise_bursts() {
    // 1. End-to-end Tona `Lfo(rate: 1hz, shape: #snh)` across first 200ms (includes 0..50ms t < 0.05).
    let snh_script =
        "bpm: 120\nmastering: #raw\nautomix: false\nl = Lfo(rate: 1hz, shape: #snh)\nl > out\n";
    assert_zero_diags("lfo_snh_script", snh_script);
    let (snh_l, _) = render_pcm(snh_script, 0.2);
    // Pre-fix `Lfo(rate: 1hz, shape: #snh)` re-drew white noise on every sample of `0..50 ms`
    // (`0..2,400` samples, producing >1,000 jumps > 0.20). With one-shot seeding, at most the single
    // `t = 0` DC step transition exits MasterBus lookahead (~1,024 samples), and `1,600..8,640`
    // (covering `t in [0.012, 0.05)` and out to 180 ms) has 0 noise jumps (`max_d1 < 5e-3`).
    let big_jumps = snh_l[..8_640]
        .windows(2)
        .filter(|w| (w[1] - w[0]).abs() > 0.20)
        .count();
    let post_lat_max_d1 = snh_l[1_600..8_640]
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        big_jumps <= 4 && post_lat_max_d1 < 5.0e-3,
        "R4-F01: Lfo(rate: 1hz, shape: #snh) emitted audio-rate noise during t < 0.05 (big_jumps={big_jumps}, post_lat_max_d1={post_lat_max_d1})"
    );

    // Direct LfoNode across `0..4,800` samples (`t in [0.0, 0.10)`, covering 100% of `t < 0.05` with no MasterBus):
    set_allow_pool_expansion(true);
    let mut direct_pool = AudioBufferPool::new();
    let mut direct_ctx = ProcessContext::new(TEST_SAMPLE_RATE, 1, 0);
    direct_ctx.channels = 1;
    let mut direct_lfo = LfoNode {
        rng: StdRand::with_seed(LFO_SHARED_SEED),
        ..LfoNode::default()
    };
    direct_lfo.activate(f64::from(TEST_SAMPLE_RATE), 256);
    direct_lfo.set_parameter("rate", DataValue::Control(1.0));
    direct_lfo.set_parameter("shape", DataValue::Control(5.0));
    direct_lfo.reset();
    let mut direct_pcm = Vec::with_capacity(5_120);
    for _ in 0..20 {
        let mut out =
            direct_lfo.process_buffer(DataBatch::default(), 256, &mut direct_pool, &direct_ctx);
        let buf = out.take_audio(0, &mut direct_pool).expect("direct lfo snh");
        direct_pcm.extend_from_slice(buf.as_raw());
        direct_pool.return_audio_buffer(buf);
    }
    let direct_max_d1 = direct_pcm
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert_eq!(
        direct_max_d1, 0.0,
        "R4-F01: direct LfoNode #snh must hold exact constant value across entire first cycle (max_d1={direct_max_d1})"
    );

    // 2. Live in-process transitions from all 7 shapes `0..=6` -> `5` (`SampleAndHold`) without reset().
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(TEST_SAMPLE_RATE, 1, 0);
    ctx.channels = 1;
    let frames = 128_usize;
    for from_shape in 0..=6 {
        let mut lfo = LfoNode {
            rng: StdRand::with_seed(LFO_SHARED_SEED + from_shape as u64),
            ..LfoNode::default()
        };
        lfo.activate(f64::from(TEST_SAMPLE_RATE), frames);
        lfo.set_parameter("rate", DataValue::Control(1.0));
        lfo.set_parameter("depth", DataValue::Control(1.0));
        lfo.set_parameter("shape", DataValue::Control(from_shape as f32));
        lfo.reset();
        for _ in 0..2 {
            let out = lfo.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
            pool.return_data_batch(out);
        }
        lfo.set_parameter("shape", DataValue::Control(5.0));
        let mut post = Vec::with_capacity(frames * 4);
        for _ in 0..4 {
            let mut out = lfo.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
            let buf = out.take_audio(0, &mut pool).expect("lfo snh audio");
            post.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
        let sweep_d1 = post[1..]
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            sweep_d1 < 1.0e-5,
            "R4-F01: live shape transition {from_shape} -> 5 (#snh) emitted noise jumps (max_d1={sweep_d1})"
        );
    }
}

#[test]
fn r4_f02_fm_algo_4_stack_plus_sub_and_all_algorithms_index_modulation() {
    // 1. `Fm(algo: 4)` (`#stack_plus_sub`) must connect its 3-op stack `4 -> 3 -> 2` to output!
    let fm4_dry = "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: 4, index: 0.0, feedback: 0.0)\nf [C3:4 _ _ _]\n";
    let fm4_idx = "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: 4, index: 6.0, feedback: 0.0)\nf [C3:4 _ _ _]\n";
    let fm4_fb = "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: 4, index: 2.0, feedback: 0.95)\nf [C3:4 _ _ _]\n";
    let fm4_no_fb = "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: 4, index: 2.0, feedback: 0.0)\nf [C3:4 _ _ _]\n";
    let (f4_0, _) = render_pcm(fm4_dry, 0.5);
    let (f4_i, _) = render_pcm(fm4_idx, 0.5);
    let (f4_fb1, _) = render_pcm(fm4_fb, 0.5);
    let (f4_fb0, _) = render_pcm(fm4_no_fb, 0.5);
    assert!(
        max_abs_diff(&f4_0, &f4_i) > AUDIBLE_DIFF_MIN,
        "R4-F02: Fm(algo: 4, index: 0.0 vs 6.0) stack disconnected (maxDiff={})",
        max_abs_diff(&f4_0, &f4_i)
    );
    assert!(
        max_abs_diff(&f4_fb0, &f4_fb1) > AUDIBLE_DIFF_MIN,
        "R4-F02: Fm(algo: 4, feedback: 0.0 vs 0.95) stack disconnected (maxDiff={})",
        max_abs_diff(&f4_fb0, &f4_fb1)
    );

    // 2. Across ALL 8 algorithms `0..=7`, `Fm(algo: a, index: 0.0)` vs `Fm(algo: a, index: 4.0)` must modulate audibly.
    for algo in 0..=7 {
        let s0 = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: {algo}, index: 0.0)\nf [C3:4 _ _ _]\n"
        );
        let s4 = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: {algo}, index: 4.0)\nf [C3:4 _ _ _]\n"
        );
        let (l0, _) = render_pcm(&s0, 0.5);
        let (l4, _) = render_pcm(&s4, 0.5);
        let diff = max_abs_diff(&l0, &l4);
        assert!(
            diff > AUDIBLE_DIFF_MIN,
            "R4-F02: Fm(algo: {algo}, index: 0.0 vs 4.0) produced silent no-op (maxDiff={diff})"
        );
    }
}

#[test]
fn r4_f03_chord_symbol_ratchets_and_parameter_locks_render_audibly() {
    // 1. `Cm9*2` and `Cm9*2(cutoff: ...)` must schedule non-zero chord hits with audible `*2` ratchet AND cutoff lock!
    let cm9_single = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, attack: 1ms, decay: 55ms, sustain: 0.0, release: 8ms, cutoff: 7khz)\nx [Cm9(cutoff: 7khz) _ _ _]\n";
    let cm9_ratchet_hi = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, attack: 1ms, decay: 55ms, sustain: 0.0, release: 8ms, cutoff: 2khz)\nx [Cm9*2(cutoff: 7khz) _ _ _]\n";
    let cm9_ratchet_lo = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, attack: 1ms, decay: 55ms, sustain: 0.0, release: 8ms, cutoff: 2khz)\nx [Cm9*2(cutoff: 300hz) _ _ _]\n";
    let cm9_plain_ratchet = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, cutoff: 2khz)\nx [Cm9*2 _ _ _]\n";
    assert_zero_diags("cm9_plain_ratchet", cm9_plain_ratchet);
    let (pr_l, _) = render_pcm(cm9_plain_ratchet, 0.4);
    assert!(
        slice_rms(&pr_l, 0.0, 0.12) > 0.02,
        "R4-F03: `x [Cm9*2 _ _ _]` rendered dead silence (rms={})",
        slice_rms(&pr_l, 0.0, 0.12)
    );

    let (cs_l, _) = render_pcm(cm9_single, 0.4);
    let (crh_l, _) = render_pcm(cm9_ratchet_hi, 0.4);
    let (crl_l, _) = render_pcm(cm9_ratchet_lo, 0.4);
    assert!(
        max_abs_diff(&crl_l, &crh_l) > AUDIBLE_DIFF_MIN,
        "R4-F03: `Cm9*2(cutoff: 300hz vs 7khz)` dropped cutoff lock (maxDiff={})",
        max_abs_diff(&crl_l, &crh_l)
    );
    let r_second = slice_rms(&crh_l, 0.065, 0.115);
    let s_second = slice_rms(&cs_l, 0.065, 0.115);
    assert!(
        r_second > s_second * 2.0,
        "R4-F03: `Cm9*2` failed to re-articulate second ratchet hit (ratchet={r_second:.4}, single={s_second:.4})"
    );

    // 2. Standalone locked chord symbols `Cm9(cutoff: 300hz)` vs `Cm9(cutoff: 7khz)` and `pan:` lock restoration.
    let chord_lo = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, cutoff: 2khz)\nx [Cm9(cutoff: 280hz, pan: -0.85) Fm9 _ _]\n";
    let chord_hi = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, cutoff: 2khz)\nx [Cm9(cutoff: 7khz, pan: 0.85) Fm9 _ _]\n";
    assert_zero_diags("chord_lock_lo", chord_lo);
    assert_zero_diags("chord_lock_hi", chord_hi);
    let (clo_l, clo_r) = render_pcm(chord_lo, 0.6);
    let (chi_l, chi_r) = render_pcm(chord_hi, 0.6);
    let st_diff = max_abs_diff(&clo_l, &chi_l).max(max_abs_diff(&clo_r, &chi_r));
    assert!(
        st_diff > AUDIBLE_DIFF_MIN
            && slice_rms(&clo_l, 0.0, 0.11) > slice_rms(&clo_r, 0.0, 0.11) * 1.5
            && slice_rms(&chi_r, 0.0, 0.11) > slice_rms(&chi_l, 0.0, 0.11) * 1.5,
        "R4-F03: standalone `Cm9(cutoff:, pan:)` dropped parameter locks (diff={st_diff})"
    );
}

#[test]
fn r4_f04_section_and_pipe_removed_params_and_preset_fragment_validation() {
    // 1. `#section` parameter assignments, ramps, and `->` modulation pipes with Appendix B removed spellings.
    assert_removed_spelling(
        "section_assign_cut",
        "bpm: 120\nx = Saw()\n#v 4bars {\n    x [C3 _ _ _]\n    x.cut = 800hz\n}\n",
        "cutoff",
    );
    assert_removed_spelling(
        "section_ramp_cut",
        "bpm: 120\nx = Saw()\n#v 4bars {\n    x [C3 _ _ _]\n    x.cut 200hz -> 2khz over 4bars\n}\n",
        "cutoff",
    );
    assert_removed_spelling(
        "section_assign_dec",
        "bpm: 120\nx = Saw()\n#v 4bars {\n    x [C3 _ _ _]\n    x.dec = 200ms\n}\n",
        "decay",
    );
    assert_removed_spelling(
        "pipe_removed_cut",
        "bpm: 120\nx = Saw()\nl = Lfo(rate: 2hz)\nl * 200hz -> x.cut\nx [C3 _ _ _]\n",
        "cutoff",
    );

    // 2. `PresetBody::Fragment` must reject `.filter(...)`, `.pitch_lock(key:)`, `.vel(+...)`, and bogus `#tag`s.
    assert_removed_spelling(
        "preset_fragment_filter_method",
        "bpm: 120\npreset warm = .filter(cutoff: 800hz)\nk = Drum(#kick)\nk [X _ _ _]\n",
        "lpf",
    );
    assert_removed_spelling(
        "preset_fragment_pitch_lock_key",
        "bpm: 120\npreset vox_fx = .pitch_lock(#hard, key: C3)\nk = Drum(#kick)\nk [X _ _ _]\n",
        "root",
    );
    assert_strict_error(
        "preset_fragment_fake_distortion_tag",
        "bpm: 120\npreset grit = .distortion(#fake_dist_xyz, drive: 0.5)\nk = Drum(#kick)\nk [X _ _ _]\n",
    );
    assert_strict_error(
        "preset_fragment_fake_pitch_lock_tag",
        "bpm: 120\npreset tune = .pitch_lock(#fake_plock_xyz)\nk = Drum(#kick)\nk [X _ _ _]\n",
    );
}

#[test]
fn r4_f05_drum_semitones_saw_osc_mix_detune_polysynth_spread_and_osc_tag() {
    // 1. `Drum(#kick, pitch: -6semitones)` vs `Drum(#kick, pitch: +6semitones)`
    let kick_lo = "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#kick, pitch: -6semitones)\nk [X _ _ _]\n";
    let kick_hi = "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#kick, pitch: +6semitones)\nk [X _ _ _]\n";
    assert_zero_diags("drum_kick_minus_6st", kick_lo);
    assert_zero_diags("drum_kick_plus_6st", kick_hi);
    let (kl_l, _) = render_pcm(kick_lo, 0.4);
    let (kh_l, _) = render_pcm(kick_hi, 0.4);
    assert!(
        max_abs_diff(&kl_l, &kh_l) > AUDIBLE_DIFF_MIN,
        "R4-F05: Drum(#kick, pitch: -6semitones vs +6semitones) collapsed to identical pitch (maxDiff={})",
        max_abs_diff(&kl_l, &kh_l)
    );

    // 2. `Saw(detune: 0cents, osc_mix: 0.5)` vs `Saw(detune: 50cents, osc_mix: 0.5)`
    let saw_mix_0 = "bpm: 120\nmastering: #raw\nautomix: false\ns = Saw(detune: 0cents, osc_mix: 0.5)\ns [C3:4 _ _ _]\n";
    let saw_mix_50 = "bpm: 120\nmastering: #raw\nautomix: false\ns = Saw(detune: 50cents, osc_mix: 0.5)\ns [C3:4 _ _ _]\n";
    let (sm0_l, _) = render_pcm(saw_mix_0, 0.5);
    let (sm50_l, _) = render_pcm(saw_mix_50, 0.5);
    assert!(
        max_abs_diff(&sm0_l, &sm50_l) > AUDIBLE_DIFF_MIN,
        "R4-F05: Saw(detune: 0cents vs 50cents, osc_mix: 0.5) dropped detune (maxDiff={})",
        max_abs_diff(&sm0_l, &sm50_l)
    );

    // 3. `PolySynth(waveform: #saw, unison: 0.8, detune: 20cents, spread: 0.0 vs 1.0)`
    let ps_mono = "bpm: 120\nmastering: #raw\nautomix: false\np = PolySynth(waveform: #saw, unison: 0.8, detune: 20cents, spread: 0.0)\np [C3:4 _ _ _]\n";
    let ps_wide = "bpm: 120\nmastering: #raw\nautomix: false\np = PolySynth(waveform: #saw, unison: 0.8, detune: 20cents, spread: 1.0)\np [C3:4 _ _ _]\n";
    let (pm_l, pm_r) = render_pcm(ps_mono, 0.5);
    let (pw_l, pw_r) = render_pcm(ps_wide, 0.5);
    assert!(
        max_abs_diff(&pm_l, &pm_r) < 1.0e-5,
        "R4-F05: PolySynth(spread: 0.0) must collapse unison to mono L == R (diff={})",
        max_abs_diff(&pm_l, &pm_r)
    );
    assert!(
        max_abs_diff(&pw_l, &pw_r) > AUDIBLE_DIFF_MIN
            && max_abs_diff(&pm_l, &pw_l) > AUDIBLE_DIFF_MIN
            && max_abs_diff(&pm_r, &pw_r) > AUDIBLE_DIFF_MIN,
        "R4-F05: PolySynth(spread: 0.0 vs 1.0) must widen stereo unison (L diff={}, R diff={})",
        max_abs_diff(&pm_l, &pw_l),
        max_abs_diff(&pm_r, &pw_r)
    );

    // 4. `Osc(#sine, freq: 220hz)` vs `Osc(#sine, freq: 440hz)` and `Osc(#saw)` (`SPEC.md:340`)
    let osc_220 =
        "bpm: 120\nmastering: #raw\nautomix: false\no = Osc(#sine, freq: 220hz)\no > out\n";
    let osc_440 =
        "bpm: 120\nmastering: #raw\nautomix: false\no = Osc(#sine, freq: 440hz)\no > out\n";
    let osc_saw = "bpm: 120\nmastering: #raw\nautomix: false\no = Osc(#saw)\no > out\n";
    assert_zero_diags("osc_sine_220", osc_220);
    assert_zero_diags("osc_saw", osc_saw);
    let (o220_l, _) = render_pcm(osc_220, 0.25);
    let (o440_l, _) = render_pcm(osc_440, 0.25);
    let (osaw_l, _) = render_pcm(osc_saw, 0.25);
    assert!(
        slice_rms(&o220_l, 0.02, 0.22) > 0.1
            && max_abs_diff(&o220_l, &o440_l) > AUDIBLE_DIFF_MIN
            && max_abs_diff(&o440_l, &osaw_l) > AUDIBLE_DIFF_MIN,
        "R4-F05: Osc(#sine, freq: 220hz) vs 440hz vs #saw failed to wire leading #waveform tag"
    );
}

#[test]
fn r4_f06_lfo_and_lofi_deck_reset_bit_identity_across_sample_rates() {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let frames = 128_usize;

    for &sr in &MULTI_SAMPLE_RATES {
        let mut ctx = ProcessContext::new(sr, 2, 0);
        ctx.channels = 2;

        // 1. `LfoNode`: `dirty -> warmup -> reset() -> render` vs `fresh -> set_parameter -> reset() -> render`
        // AND vs `fresh -> set_parameter -> activate -> render` (without stale 1.0 smoother ramp!).
        let mut lfo_dirty = LfoNode {
            rng: StdRand::with_seed(LFO_SHARED_SEED),
            ..LfoNode::default()
        };
        let mut lfo_fresh = LfoNode {
            rng: StdRand::with_seed(LFO_SHARED_SEED),
            ..LfoNode::default()
        };
        lfo_dirty.activate(f64::from(sr), frames);
        lfo_fresh.activate(f64::from(sr), frames);
        for node in [&mut lfo_dirty, &mut lfo_fresh] {
            node.set_parameter("rate", DataValue::Control(3.5));
            node.set_parameter("depth", DataValue::Control(0.85));
            node.set_parameter("shape", DataValue::Control(5.0)); // SampleAndHold
        }
        // Dirty warmup with port Control overrides too (must not corrupt base parameters!)
        for _ in 0..8 {
            let warm_batch = DataBatch::new(vec![
                DataValue::Control(9.2),
                DataValue::Control(0.35),
                DataValue::Control(2.0),
                DataValue::Control(2.0),
                DataValue::Control(0.5),
            ]);
            let out = lfo_dirty.process_buffer(warm_batch, frames, &mut pool, &ctx);
            pool.return_data_batch(out);
        }
        lfo_dirty.reset();
        lfo_dirty.rng = StdRand::with_seed(LFO_SHARED_SEED);
        lfo_fresh.rng = StdRand::with_seed(LFO_SHARED_SEED);

        let mut d_out = lfo_dirty.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
        let mut f_out = lfo_fresh.process_buffer(DataBatch::default(), frames, &mut pool, &ctx);
        let d_buf = d_out.take_audio(0, &mut pool).expect("lfo dirty out");
        let f_buf = f_out.take_audio(0, &mut pool).expect("lfo fresh out");
        let lfo_diff = max_abs_diff(d_buf.as_raw(), f_buf.as_raw());
        assert!(
            lfo_diff <= RESET_TOLERANCE,
            "R4-F06a: LfoNode diverged after dirty -> reset() at {sr} Hz (maxDiff={lfo_diff})"
        );
        pool.return_audio_buffer(d_buf);
        pool.return_audio_buffer(f_buf);

        // 2. `LoFiDeckNode`: `dirty -> warmup -> reset() -> render` vs `fresh -> set_parameter -> reset() -> render`
        let mut lofi_dirty = LoFiDeckNode::default();
        let mut lofi_fresh = LoFiDeckNode::default();
        lofi_dirty.activate(f64::from(sr), frames);
        lofi_fresh.activate(f64::from(sr), frames);
        for node in [&mut lofi_dirty, &mut lofi_fresh] {
            node.set_parameter("head_bump", DataValue::Control(0.8));
            node.set_parameter("azimuth", DataValue::Control(0.6));
            node.set_parameter("dropouts", DataValue::Control(0.75));
            node.set_parameter("crackle", DataValue::Control(0.85));
            node.set_parameter("pops", DataValue::Control(0.8));
            node.set_parameter("wear", DataValue::Control(0.65));
        }
        for _ in 0..8 {
            let mut in_sig = pool.get_audio_buffer_zeroed(frames, 2);
            for (idx, s) in in_sig.as_raw_mut().iter_mut().enumerate() {
                *s = ((idx as f32) * 0.17).sin() * 0.7;
            }
            let out = lofi_dirty.process_buffer(
                DataBatch::new(vec![DataValue::Audio(in_sig)]),
                frames,
                &mut pool,
                &ctx,
            );
            pool.return_data_batch(out);
        }
        lofi_dirty.reset();
        lofi_fresh.reset();

        let mut test_sig_a = pool.get_audio_buffer_zeroed(frames, 2);
        let mut test_sig_b = pool.get_audio_buffer_zeroed(frames, 2);
        for idx in 0..(frames * 2) {
            let v = ((idx as f32) * 0.11).sin() * 0.6;
            test_sig_a.as_raw_mut()[idx] = v;
            test_sig_b.as_raw_mut()[idx] = v;
        }
        let mut ld_out = lofi_dirty.process_buffer(
            DataBatch::new(vec![DataValue::Audio(test_sig_a)]),
            frames,
            &mut pool,
            &ctx,
        );
        let mut lf_out = lofi_fresh.process_buffer(
            DataBatch::new(vec![DataValue::Audio(test_sig_b)]),
            frames,
            &mut pool,
            &ctx,
        );
        let ld_buf = ld_out.take_audio(0, &mut pool).expect("lofi dirty out");
        let lf_buf = lf_out.take_audio(0, &mut pool).expect("lofi fresh out");
        let lofi_diff = max_abs_diff(ld_buf.as_raw(), lf_buf.as_raw());
        assert_eq!(
            lofi_diff, 0.0,
            "R4-F06b: LoFiDeckNode diverged after dirty -> reset() at {sr} Hz (maxDiff={lofi_diff})"
        );
        pool.return_audio_buffer(ld_buf);
        pool.return_audio_buffer(lf_buf);
    }
}
