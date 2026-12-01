//! `ML.70c` Round-5 Gate R integration tests covering `R5-F01` through `R5-F06` and `R5-P2-01`:
//! - `R5-F01`: Inverted chord steps (`Cm9^1` / `Cm9.inv(1)`) preserve glued `(param: val)` locks
//!   and render ratcheted inverted chords (`Cm9^1*2(cutoff:)` / `Cm9.inv(1)*2(cutoff:)`).
//! - `R5-F02`: `Drum(..., pitch: ±Nsemitones / 0st / 0.5 / Hz)` maps `0st` to neutral `0.5` and
//!   monotonically maps `-12st ..= +12st` to `0.5 + st / 24.0` across drum voices.
//! - `R5-F03`: Strict diagnostics reject unknown `#tag`s on all `ParamEnum` selectors and
//!   unknown chained FX methods inside `preset` (`Instrument` and `Fragment`) definitions.
//! - `R5-F04`: Inline `Lfo(...)` modulator expressions wire onto chained `.device(...)` parameters
//!   and positional constructor/device arguments (`Saw().lpf(...)`, `Osc(...)`).
//! - `R5-F05`: `KickSynthNode` and `HiHatSynthNode` `dirty -> reset() -> render` bit-identity
//!   across `44.1 / 48 / 96 kHz` even after `Control` port overrides and triggers.
//! - `R5-F06`: `Howler.unison` port declares `[1.0..8.0]` integer metadata & preserves `unison`,
//!   and `OscOut.arg_count`, `DmxOut.channel`, `DmxOut.slot_count`, `ShmOut.channels` set `is_integer`.
//! - `R5-P2-01`: `LowPass`, `HighPass`, `DynamicEq`, `LoFiDeck`, `Overdrive`, and `Wavefolder`
//!   recover cleanly with `0` `NaN`/`Inf` samples after raw `NaN`/`Inf` audio injection.

use audio_engine::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{
        DmxOutNode, DynamicEqNode, HiHatSynthNode, HighPassNode, HowlerNode, KickSynthNode,
        LoFiDeckNode, LowPassNode, ModuleRegistry, OscOutNode, OverdriveNode, ShmSinkNode,
        WavefolderNode,
    },
};
use tonalang::{
    audio_engine_bridge::compile_to_serialized_graph,
    compile,
    runtime::AudioRuntime,
    types::constants::{SEVERITY_ERROR, SEVERITY_WARNING},
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const MULTI_SAMPLE_RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];
const AUDIBLE_DIFF_LOCK_MIN: f32 = 0.01;
const AUDIBLE_DIFF_MOD_MIN: f32 = 0.02;
const AUDIBLE_DIFF_DRUM_MIN: f32 = 0.05;
const MIN_RATCHET_RMS: f32 = 0.01;
const RESET_TOLERANCE: f32 = 1.0e-6;
const PARAM_TOLERANCE: f32 = 1.0e-5;
const BLOCK_FRAMES: usize = 128;
const RECOVERY_BLOCKS: usize = 8;
const STEREO_CHANNELS: usize = 2;
const MONO_CHANNELS: usize = 1;
const DRUM_NEUTRAL_PITCH: f32 = 0.5;
const DRUM_SEMITONE_SPAN: f32 = 24.0;
const SINE_PHASE_STEP: f32 = 0.13;
const SINE_AMP: f32 = 0.6;
const WARMUP_BLOCKS: usize = 6;
const TRIGGER_HIGH: f32 = 1.0;
const TRIGGER_LOW: f32 = 0.0;
const KICK_BASE_TUNE_HZ: f32 = 62.0;
const KICK_BASE_DECAY_S: f32 = 0.45;
const KICK_DIRTY_TUNE_HZ: f32 = 185.0;
const KICK_DIRTY_DECAY_S: f32 = 1.8;
const HIHAT_BASE_TONE_HZ: f32 = 11_200.0;
const HIHAT_BASE_DECAY_S: f32 = 0.09;
const HIHAT_DIRTY_TONE_HZ: f32 = 3_200.0;
const HIHAT_DIRTY_DECAY_S: f32 = 1.4;
const HOWLER_UNISON_MIN: f32 = 1.0;
const HOWLER_UNISON_MAX: f32 = 8.0;
const HOWLER_UNISON_DEFAULT: f32 = 1.0;
const HOWLER_UNISON_TEST_VAL: f32 = 4.0;
const RENDER_SHORT_SECS: f32 = 0.4;
const RENDER_MOD_SECS: f32 = 0.5;
const RATCHET_WINDOW_END_SEC: f32 = 0.12;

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

#[must_use]
fn compiled_drum_pad_pitch(script: &str, binding_name: &str, pad_param: &str) -> f32 {
    let res = compile(script);
    let errors: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .collect();
    assert!(
        errors.is_empty(),
        "Expected 0 errors for drum script:\n{script}\ngot: {errors:?}"
    );
    let Some(graph) = res.graph else {
        panic!("Missing compiled graph for drum script:\n{script}");
    };
    let (serialized, name_to_id) = compile_to_serialized_graph(&graph);
    let Some(&node_id) = name_to_id.get(binding_name) else {
        panic!("Missing node id for '{binding_name}'");
    };
    let Some(node) = serialized.nodes.get(&node_id) else {
        panic!("Missing serialized node for '{binding_name}'");
    };
    let Some(&val) = node.parameters.get(pad_param) else {
        panic!(
            "Missing parameter '{pad_param}' on '{binding_name}'; params: {:?}",
            node.parameters
        );
    };
    val
}

fn assert_effect_nan_recovery<N: GraphNode>(
    label: &str,
    node: &mut N,
    pool: &mut AudioBufferPool,
    ctx: &ProcessContext<'_>,
) {
    node.activate(ctx.sample_rate, BLOCK_FRAMES);
    node.reset();

    let mut poison = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
    for (idx, sample) in poison.as_raw_mut().iter_mut().enumerate() {
        *sample = if idx % 2 == 0 {
            f32::NAN
        } else {
            f32::INFINITY
        };
    }
    let poison_out = node.process_buffer(
        DataBatch::new(vec![DataValue::Audio(poison)]),
        BLOCK_FRAMES,
        pool,
        ctx,
    );
    pool.return_data_batch(poison_out);

    for blk in 0..RECOVERY_BLOCKS {
        let mut clean = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
        for (idx, sample) in clean.as_raw_mut().iter_mut().enumerate() {
            *sample = (((blk * BLOCK_FRAMES + idx) as f32) * SINE_PHASE_STEP).sin() * SINE_AMP;
        }
        let mut out = node.process_buffer(
            DataBatch::new(vec![DataValue::Audio(clean)]),
            BLOCK_FRAMES,
            pool,
            ctx,
        );
        let Some(buf) = out.take_audio(0, pool) else {
            panic!("{label}: expected audio output on clean recovery block {blk}");
        };
        let non_finite = buf.as_raw().iter().filter(|s| !s.is_finite()).count();
        pool.return_audio_buffer(buf);
        assert_eq!(
            non_finite, 0,
            "R5-P2-01: {label} emitted {non_finite} NaN/Inf samples on clean recovery block {blk}"
        );
    }
}

#[test]
fn r5_f01_inverted_chord_locks_and_ratchets_render_audibly() {
    let caret_lo = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, cutoff: 2khz)\nx [Cm9^1(cutoff: 280hz) _ _ _]\n";
    let caret_hi = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, cutoff: 2khz)\nx [Cm9^1(cutoff: 7khz) _ _ _]\n";
    assert_zero_diags("caret_inv_lock_lo", caret_lo);
    assert_zero_diags("caret_inv_lock_hi", caret_hi);
    let (cl_l, _) = render_pcm(caret_lo, RENDER_SHORT_SECS);
    let (ch_l, _) = render_pcm(caret_hi, RENDER_SHORT_SECS);
    assert!(
        max_abs_diff(&cl_l, &ch_l) > AUDIBLE_DIFF_LOCK_MIN,
        "R5-F01: Cm9^1(cutoff: 280hz vs 7khz) dropped lock (maxDiff={})",
        max_abs_diff(&cl_l, &ch_l)
    );

    let inv_lo = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, cutoff: 2khz)\nx [Cm9.inv(1)(cutoff: 280hz) _ _ _]\n";
    let inv_hi = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, cutoff: 2khz)\nx [Cm9.inv(1)(cutoff: 7khz) _ _ _]\n";
    assert_zero_diags("method_inv_lock_lo", inv_lo);
    assert_zero_diags("method_inv_lock_hi", inv_hi);
    let (il_l, _) = render_pcm(inv_lo, RENDER_SHORT_SECS);
    let (ih_l, _) = render_pcm(inv_hi, RENDER_SHORT_SECS);
    assert!(
        max_abs_diff(&il_l, &ih_l) > AUDIBLE_DIFF_LOCK_MIN,
        "R5-F01: Cm9.inv(1)(cutoff: 280hz vs 7khz) dropped lock (maxDiff={})",
        max_abs_diff(&il_l, &ih_l)
    );

    let r_caret_lo = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, cutoff: 2khz)\n#s 1bar {\n    x [Cm9^1*2(cutoff: 280hz) _ _ _]\n}\n";
    let r_caret_hi = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, cutoff: 2khz)\n#s 1bar {\n    x [Cm9^1*2(cutoff: 7khz) _ _ _]\n}\n";
    let r_inv_lo = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, cutoff: 2khz)\n#s 1bar {\n    x [Cm9.inv(1)*2(cutoff: 280hz) _ _ _]\n}\n";
    let r_inv_hi = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(voices: 8, cutoff: 2khz)\n#s 1bar {\n    x [Cm9.inv(1)*2(cutoff: 7khz) _ _ _]\n}\n";
    let (rcl_l, _) = render_pcm(r_caret_lo, RENDER_SHORT_SECS);
    let (rch_l, _) = render_pcm(r_caret_hi, RENDER_SHORT_SECS);
    let (ril_l, _) = render_pcm(r_inv_lo, RENDER_SHORT_SECS);
    let (rih_l, _) = render_pcm(r_inv_hi, RENDER_SHORT_SECS);
    assert!(
        slice_rms(&rcl_l, 0.0, RATCHET_WINDOW_END_SEC) > MIN_RATCHET_RMS
            && max_abs_diff(&rcl_l, &rch_l) > AUDIBLE_DIFF_LOCK_MIN,
        "R5-F01: Cm9^1*2(cutoff:) failed to render ratcheted locked chord"
    );
    assert!(
        slice_rms(&ril_l, 0.0, RATCHET_WINDOW_END_SEC) > MIN_RATCHET_RMS
            && max_abs_diff(&ril_l, &rih_l) > AUDIBLE_DIFF_LOCK_MIN,
        "R5-F01: Cm9.inv(1)*2(cutoff:) failed to render ratcheted locked chord"
    );
}

#[test]
fn r5_f02_drum_semitone_zero_and_positive_offsets_preserve_monotonic_pitch() {
    let k_def = "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#kick)\nk [X _ _ _]\n";
    let k_half =
        "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#kick, pitch: 0.5)\nk [X _ _ _]\n";
    let k_0sem = "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#kick, pitch: 0semitones)\nk [X _ _ _]\n";
    let k_0st =
        "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#kick, pitch: 0st)\nk [X _ _ _]\n";
    let k_m12 = "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#kick, pitch: -12semitones)\nk [X _ _ _]\n";
    let (def_l, _) = render_pcm(k_def, RENDER_SHORT_SECS);
    let (half_l, _) = render_pcm(k_half, RENDER_SHORT_SECS);
    let (zsem_l, _) = render_pcm(k_0sem, RENDER_SHORT_SECS);
    let (zst_l, _) = render_pcm(k_0st, RENDER_SHORT_SECS);
    let (m12_l, _) = render_pcm(k_m12, RENDER_SHORT_SECS);
    assert!(
        max_abs_diff(&zsem_l, &def_l) < RESET_TOLERANCE
            && max_abs_diff(&zsem_l, &half_l) < RESET_TOLERANCE
            && max_abs_diff(&zst_l, &half_l) < RESET_TOLERANCE
            && max_abs_diff(&zsem_l, &m12_l) > AUDIBLE_DIFF_DRUM_MIN,
        "R5-F02: Drum(#kick, pitch: 0semitones/0st) must match neutral 0.5 rather than -12semitones"
    );

    let voices = [
        ("kick", "pad0_pitch"),
        ("snare", "pad1_pitch"),
        ("tom", "pad8_pitch"),
        ("cowbell", "pad7_pitch"),
    ];
    let st_steps: [(&str, f32); 7] = [
        ("-12st", -12.0),
        ("-2st", -2.0),
        ("0st", 0.0),
        ("+1st", 1.0),
        ("+2st", 2.0),
        ("+7st", 7.0),
        ("+12st", 12.0),
    ];
    for (voice, pad_key) in voices {
        let mut prev_pitch = -1.0_f32;
        for (st_lit, st_num) in st_steps {
            let script = format!("bpm: 120\nd = Drum(#{voice}, pitch: {st_lit})\nd [X _ _ _]\n");
            let actual = compiled_drum_pad_pitch(&script, "d", pad_key);
            let expected = (DRUM_NEUTRAL_PITCH + st_num / DRUM_SEMITONE_SPAN).clamp(0.0, 1.0);
            assert!(
                (actual - expected).abs() <= PARAM_TOLERANCE && actual > prev_pitch,
                "R5-F02: Drum(#{voice}, pitch: {st_lit}) got {pad_key}={actual}, expected {expected} (> {prev_pitch})"
            );
            prev_pitch = actual;
        }
    }

    for norm in [0.0_f32, 0.5, 1.0] {
        let script = format!("bpm: 120\nd = Drum(#kick, pitch: {norm:.1})\nd [X _ _ _]\n");
        let actual = compiled_drum_pad_pitch(&script, "d", "pad0_pitch");
        assert!((actual - norm).abs() <= PARAM_TOLERANCE);
    }
    let k_60hz =
        "bpm: 120\nmastering: #raw\nautomix: false\nd = Drum(#kick, pitch: 60hz)\nd [X _ _ _]\n";
    let t_110hz =
        "bpm: 120\nmastering: #raw\nautomix: false\nd = Drum(#tom, pitch: 110hz)\nd [X _ _ _]\n";
    assert!((compiled_drum_pad_pitch(k_60hz, "d", "pad0_pitch") - 0.60).abs() <= PARAM_TOLERANCE);
    assert!((compiled_drum_pad_pitch(t_110hz, "d", "pad8_pitch") - 0.30).abs() <= PARAM_TOLERANCE);
}

#[test]
fn r5_f03_param_enum_unknown_tags_and_preset_unknown_methods_rejected() {
    assert_strict_error(
        "fm_bogus_algo",
        "bpm: 120\nf = Fm(algo: #completely_bogus_algo)\nf [C3 _ _ _]\n",
    );
    assert_strict_error(
        "modal_bogus_material",
        "bpm: 120\nm = Modal(material: #bogus_mat)\nm [C3 _ _ _]\n",
    );
    assert_strict_error(
        "reverb_bogus_mode",
        "bpm: 120\nx = Saw().reverb(mode: #bogus_rev)\nx [C3 _ _ _]\n",
    );
    assert_strict_error(
        "delay_bogus_mode",
        "bpm: 120\nx = Saw().delay(mode: #bogus_del)\nx [C3 _ _ _]\n",
    );
    assert_strict_error(
        "saturate_bogus_mode",
        "bpm: 120\nx = Saw().saturate(#bogus_sat)\nx [C3 _ _ _]\n",
    );
    assert_strict_error(
        "preset_frag_unknown_method",
        "bpm: 120\npreset bad_frag = .completely_bogus_fx(drive: 0.5)\nk = Drum(#kick)\nk [X _ _ _]\n",
    );
    assert_strict_error(
        "preset_inst_unknown_method",
        "bpm: 120\npreset bad_inst = Saw().completely_bogus_fx(drive: 0.5)\nk = Drum(#kick)\nk [X _ _ _]\n",
    );

    assert_zero_diags(
        "valid_param_enums_and_presets",
        "bpm: 120\n\
         preset ok_frag = .lpf(cutoff: 1200hz).reverb(mode: #hall, mix: 0.2)\n\
         preset ok_inst = Saw().lpf(cutoff: 1200hz).saturate(#tube)\n\
         f = Fm(algo: #dx_epiano)\n\
         m = Modal(material: #glass)\n\
         x = Saw().reverb(mode: #plate).delay(mode: #tape).saturate(#tape)\n\
         f [C3 _ _ _]\n\
         m [C3 _ _ _]\n\
         x [C3 _ _ _]\n",
    );
}

#[test]
fn r5_f04_inline_lfo_modulators_work_on_chained_devices_and_positional_args() {
    let chain_named_0 = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw().lpf(cutoff: 800hz + Lfo(4hz) * 0hz, res: 0.3)\nx [C3:8]\n";
    let chain_named_mod = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw().lpf(cutoff: 800hz + Lfo(4hz) * 600hz, res: 0.3)\nx [C3:8]\n";
    assert_zero_diags("chain_named_0", chain_named_0);
    assert_zero_diags("chain_named_mod", chain_named_mod);
    let (cn0_l, _) = render_pcm(chain_named_0, RENDER_MOD_SECS);
    let (cnm_l, _) = render_pcm(chain_named_mod, RENDER_MOD_SECS);
    assert!(
        max_abs_diff(&cn0_l, &cnm_l) > AUDIBLE_DIFF_MOD_MIN,
        "R5-F04: Saw().lpf(cutoff: 800hz + Lfo(4hz) * 600hz) dropped inline modulator (maxDiff={})",
        max_abs_diff(&cn0_l, &cnm_l)
    );

    let chain_pos_0 = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw().lpf(800hz + Lfo(4hz) * 0hz)\nx [C3:8]\n";
    let chain_pos_mod = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw().lpf(800hz + Lfo(4hz) * 600hz)\nx [C3:8]\n";
    assert_zero_diags("chain_pos_0", chain_pos_0);
    assert_zero_diags("chain_pos_mod", chain_pos_mod);
    let (cp0_l, _) = render_pcm(chain_pos_0, RENDER_MOD_SECS);
    let (cpm_l, _) = render_pcm(chain_pos_mod, RENDER_MOD_SECS);
    assert!(
        max_abs_diff(&cp0_l, &cpm_l) > AUDIBLE_DIFF_MOD_MIN,
        "R5-F04: Saw().lpf(800hz + Lfo(4hz) * 600hz) positional arg dropped inline modulator (maxDiff={})",
        max_abs_diff(&cp0_l, &cpm_l)
    );

    let osc_pos_0 =
        "bpm: 120\nmastering: #raw\nautomix: false\no = Osc(220hz + Lfo(5hz) * 0hz)\no > out\n";
    let osc_pos_mod =
        "bpm: 120\nmastering: #raw\nautomix: false\no = Osc(220hz + Lfo(5hz) * 80hz)\no > out\n";
    assert_zero_diags("osc_pos_0", osc_pos_0);
    assert_zero_diags("osc_pos_mod", osc_pos_mod);
    let (op0_l, _) = render_pcm(osc_pos_0, RENDER_SHORT_SECS);
    let (opm_l, _) = render_pcm(osc_pos_mod, RENDER_SHORT_SECS);
    assert!(
        max_abs_diff(&op0_l, &opm_l) > AUDIBLE_DIFF_MOD_MIN,
        "R5-F04: Osc(220hz + Lfo(5hz) * 80hz) positional arg dropped inline modulator (maxDiff={})",
        max_abs_diff(&op0_l, &opm_l)
    );
}

fn assert_kick_reset_at_sr(sr: f32, pool: &mut AudioBufferPool, ctx: &ProcessContext<'_>) {
    let mut kick_dirty = KickSynthNode::default();
    let mut kick_fresh = KickSynthNode::default();
    kick_dirty.activate(f64::from(sr), BLOCK_FRAMES);
    kick_fresh.activate(f64::from(sr), BLOCK_FRAMES);
    for node in [&mut kick_dirty, &mut kick_fresh] {
        node.set_parameter("tune", DataValue::Control(KICK_BASE_TUNE_HZ));
        node.set_parameter("decay", DataValue::Control(KICK_BASE_DECAY_S));
    }
    for blk in 0..WARMUP_BLOCKS {
        let trig = if blk % 2 == 0 {
            TRIGGER_HIGH
        } else {
            TRIGGER_LOW
        };
        let warm = DataBatch::new(vec![
            DataValue::Control(trig),
            DataValue::Control(KICK_DIRTY_TUNE_HZ),
            DataValue::Control(KICK_DIRTY_DECAY_S),
        ]);
        let out = kick_dirty.process_buffer(warm, BLOCK_FRAMES, pool, ctx);
        pool.return_data_batch(out);
    }
    kick_dirty.reset();
    let mut kd_out = kick_dirty.process_buffer(
        DataBatch::new(vec![DataValue::Control(TRIGGER_HIGH)]),
        BLOCK_FRAMES,
        pool,
        ctx,
    );
    let mut kf_out = kick_fresh.process_buffer(
        DataBatch::new(vec![DataValue::Control(TRIGGER_HIGH)]),
        BLOCK_FRAMES,
        pool,
        ctx,
    );
    let (Some(kd_buf), Some(kf_buf)) = (kd_out.take_audio(0, pool), kf_out.take_audio(0, pool))
    else {
        panic!("KickSynthNode missing output buffer");
    };
    let kick_diff = max_abs_diff(kd_buf.as_raw(), kf_buf.as_raw());
    pool.return_audio_buffer(kd_buf);
    pool.return_audio_buffer(kf_buf);
    assert!(
        kick_diff <= RESET_TOLERANCE,
        "R5-F05: KickSynthNode diverged after dirty -> reset() at {sr} Hz (maxDiff={kick_diff})"
    );
}

fn assert_hihat_reset_at_sr(sr: f32, pool: &mut AudioBufferPool, ctx: &ProcessContext<'_>) {
    let mut hh_dirty = HiHatSynthNode::default();
    let mut hh_fresh = HiHatSynthNode::default();
    hh_dirty.activate(f64::from(sr), BLOCK_FRAMES);
    hh_fresh.activate(f64::from(sr), BLOCK_FRAMES);
    for node in [&mut hh_dirty, &mut hh_fresh] {
        node.set_parameter("tone", DataValue::Control(HIHAT_BASE_TONE_HZ));
        node.set_parameter("decay", DataValue::Control(HIHAT_BASE_DECAY_S));
    }
    for blk in 0..WARMUP_BLOCKS {
        let trig = if blk % 2 == 0 {
            TRIGGER_HIGH
        } else {
            TRIGGER_LOW
        };
        let warm = DataBatch::new(vec![
            DataValue::Control(trig),
            DataValue::Control(TRIGGER_LOW),
            DataValue::Control(TRIGGER_HIGH),
            DataValue::Control(HIHAT_DIRTY_DECAY_S),
            DataValue::Control(HIHAT_DIRTY_TONE_HZ),
        ]);
        let out = hh_dirty.process_buffer(warm, BLOCK_FRAMES, pool, ctx);
        pool.return_data_batch(out);
    }
    hh_dirty.reset();
    let mut hd_out = hh_dirty.process_buffer(
        DataBatch::new(vec![DataValue::Control(TRIGGER_HIGH)]),
        BLOCK_FRAMES,
        pool,
        ctx,
    );
    let mut hf_out = hh_fresh.process_buffer(
        DataBatch::new(vec![DataValue::Control(TRIGGER_HIGH)]),
        BLOCK_FRAMES,
        pool,
        ctx,
    );
    let (Some(hd_buf), Some(hf_buf)) = (hd_out.take_audio(0, pool), hf_out.take_audio(0, pool))
    else {
        panic!("HiHatSynthNode missing output buffer");
    };
    let hh_diff = max_abs_diff(hd_buf.as_raw(), hf_buf.as_raw());
    pool.return_audio_buffer(hd_buf);
    pool.return_audio_buffer(hf_buf);
    assert!(
        hh_diff <= RESET_TOLERANCE,
        "R5-F05: HiHatSynthNode diverged after dirty -> reset() at {sr} Hz (maxDiff={hh_diff})"
    );
}

#[test]
fn r5_f05_kick_synth_and_hihat_synth_reset_bit_identity_across_sample_rates() {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    for &sr in &MULTI_SAMPLE_RATES {
        let mut ctx = ProcessContext::new(sr, MONO_CHANNELS, 0);
        ctx.channels = MONO_CHANNELS;
        assert_kick_reset_at_sr(sr, &mut pool, &ctx);
        assert_hihat_reset_at_sr(sr, &mut pool, &ctx);
    }
}

#[test]
fn r5_f06_howler_unison_metadata_and_integer_port_flags() {
    let reg = ModuleRegistry::default();
    let Some(unison_def) = reg.get_parameter_definition("Howler", "unison") else {
        panic!("Missing Howler.unison ParameterDefinition");
    };
    assert_eq!(
        (
            unison_def.min,
            unison_def.max,
            unison_def.default,
            unison_def.is_integer
        ),
        (
            HOWLER_UNISON_MIN,
            HOWLER_UNISON_MAX,
            HOWLER_UNISON_DEFAULT,
            true
        ),
        "R5-F06: Howler.unison metadata mismatch: {unison_def:?}"
    );

    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(TEST_SAMPLE_RATE, STEREO_CHANNELS, 0);
    ctx.channels = STEREO_CHANNELS;
    let mut howler = HowlerNode::default();
    howler.activate(f64::from(TEST_SAMPLE_RATE), BLOCK_FRAMES);
    howler.set_parameter("unison", DataValue::Control(HOWLER_UNISON_TEST_VAL));
    let out = howler.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
    pool.return_data_batch(out);
    howler.reset();
    assert_eq!(
        howler.get_parameter("unison"),
        Some(DataValue::Control(HOWLER_UNISON_TEST_VAL)),
        "R5-F06: Howler.unison was not preserved across process() -> reset()"
    );

    let _osc = OscOutNode::default();
    let _dmx = DmxOutNode::default();
    let _shm = ShmSinkNode::default();
    for (module_name, param_name) in [
        ("OscOut", "arg_count"),
        ("DmxOut", "channel"),
        ("DmxOut", "slot_count"),
        ("ShmOut", "channels"),
    ] {
        let Some(def) = reg.get_parameter_definition(module_name, param_name) else {
            panic!("Missing {module_name}.{param_name} ParameterDefinition");
        };
        assert!(
            def.is_integer,
            "R5-F06: {module_name}.{param_name} must declare is_integer == true, got {def:?}"
        );
    }
}

#[test]
fn r5_p2_01_effect_nodes_recover_from_raw_nan_audio_injection() {
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(TEST_SAMPLE_RATE, STEREO_CHANNELS, 0);
    ctx.channels = STEREO_CHANNELS;

    assert_effect_nan_recovery("LowPass", &mut LowPassNode::default(), &mut pool, &ctx);
    assert_effect_nan_recovery("HighPass", &mut HighPassNode::default(), &mut pool, &ctx);
    assert_effect_nan_recovery("DynamicEq", &mut DynamicEqNode::default(), &mut pool, &ctx);
    assert_effect_nan_recovery("LoFiDeck", &mut LoFiDeckNode::default(), &mut pool, &ctx);
    assert_effect_nan_recovery("Overdrive", &mut OverdriveNode::default(), &mut pool, &ctx);
    assert_effect_nan_recovery(
        "Wavefolder",
        &mut WavefolderNode::default(),
        &mut pool,
        &ctx,
    );
}
