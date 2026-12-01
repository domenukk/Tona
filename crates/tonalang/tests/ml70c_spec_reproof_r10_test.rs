//! `ML.70c` Round-10 Gate R regression tests covering `R10-F01`..`R10-F04` and `R10-P2-01`:
//! - `R10-F01`: Performance `macro` (`eval_macro_def`, `eval_macro_set`, `eval_macro_sweep`) and
//!   `song` automation lanes targeting `drums.<voice>.<param>` preserve `<voice>.` without
//!   bleeding onto sibling drum pads.
//! - `R10-F02`: Multi-pad `Drum()` per-step locks (`gain`, `pan`, `pitch`, `tone`) survive
//!   simultaneous and interleaved sibling-pad hits, `gain` step locks enforce sample-exact pass
//!   boundaries, and `#section` `=` snaps update `locked_param_baselines`.
//! - `R10-F03`: `Fm(algo: #additive)` constructor `#tag` strings resolve `found_algo = 6` when
//!   `#section` updates `f.index`, matching `Fm(algo: #additive, index: 3.5)`.
//! - `R10-F04`: Default-constructed acoustic `PolySynth` patches (`TinePiano()`, `Piano()`,
//!   `PolySynth(waveform: #strings)`) and `Synth()` resolve their exact build-time spawned
//!   acoustic defaults in target-only ramps (`->`).
//! - `R10-P2-01`: `Mixer` clamps extreme `Control(f32::MAX)` gains without overflow to `±Inf`/`NaN`
//!   and sanitizes `Audio(NaN)` on `vol_cv`, `aux1_in`, and `aux2_in` on the immediate block.

use audio_engine::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    graph::{DataBatch, DataType, DataValue, GraphNode, ProcessContext},
    modules::{ModuleRegistry, names::MODULE_MIXER},
};
use tonalang::{
    compile, compile_to_serialized_graph,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const STEREO_CHANNELS: usize = 2;
const MIXER_BLOCK_FRAMES: usize = 64;

const HALF_SEC: f32 = 0.5;
const ONE_BAR_SECS: f32 = 2.0;
const TWO_BAR_SECS: f32 = 4.0;

const BEAT_ZERO: f64 = 0.0;
const BEAT_EPSILON: f64 = 1.0e-5;

const SIB_BEAT1_START_SECS: f32 = 0.0;
const SIB_BEAT1_END_SECS: f32 = 0.42;
const COWBELL_MID_START_SECS: f32 = 0.50;
const COWBELL_MID_END_SECS: f32 = 1.42;

const STEP1_WIN_START_SECS: f32 = 0.0;
const STEP1_WIN_END_SECS: f32 = 0.45;
const STEP3_WIN_START_SECS: f32 = 1.0;
const STEP3_WIN_END_SECS: f32 = 1.45;
const BAR2_STEP3_START_SECS: f32 = 3.0;
const BAR2_STEP3_END_SECS: f32 = 3.45;
const MID_BLOCK_PRE_END_SECS: f32 = 0.499;

const FM_BAR2_START_SECS: f32 = 2.0;
const FM_CMP_WIN_SECS: f32 = 0.38;

const EARLY_CENT_START_SECS: f32 = 0.04;
const EARLY_CENT_END_SECS: f32 = 0.28;
const LATE_CENT_START_SECS: f32 = 1.68;
const LATE_CENT_END_SECS: f32 = 1.92;

const SIB_BLEED_MAX: f32 = 1.0e-4;
const STEP_LOCK_DIFF_MAX: f32 = 1.0e-4;
const FM_EXACT_PARITY_MAX: f32 = 1.0e-3;
const COWBELL_MOD_MIN_DIFF: f32 = 0.15;

const RHODES_DEFAULT_CUTOFF_HZ: f64 = 2_400.0;
const STRINGS_DEFAULT_CUTOFF_HZ: f64 = 2_400.0;
const PIANO_DEFAULT_CUTOFF_HZ: f64 = 3_200.0;
const SYNTH_DEFAULT_CUTOFF_HZ: f64 = 10_000.0;
const CUTOFF_TOLERANCE_HZ: f64 = 1.0;
const RHODES_CENTROID_RISE_MIN_HZ: f64 = 15.0;

const HANN_HALF: f64 = 0.5;
const GOERTZEL_NORM_SCALE: f64 = 0.25;
const DENOM_FLOOR: f64 = 1.0e-18;
const CENTROID_BIN_STEP_HZ: f64 = 12.5;
const CENTROID_MIN_BIN: usize = 2;
const CENTROID_MAX_BIN: usize = 640;

const SINE_PHASE_STEP: f32 = 0.13;
const SINE_TEST_AMP: f32 = 0.45;

const EVENT_AUTOMATE: &str = "automate";
const KEY_PARAMETER: &str = "parameter";
const KEY_FROM: &str = "from";
const PARAM_CUTOFF: &str = "cutoff";
const PORT_IN_PREFIX: &str = "in";

#[must_use]
fn compile_clean_and_render_stereo(
    script: &str,
    duration_secs: f32,
) -> (Vec<f32>, Vec<f32>, CompiledGraph) {
    let res = compile(script);
    let bad: Vec<_> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR || d.severity == SEVERITY_WARNING)
        .collect();
    assert!(
        bad.is_empty(),
        "Expected 0 errors/warnings, got: {bad:?}\nScript:\n{script}"
    );
    let Some(graph) = res.graph else {
        panic!("Expected compiled graph for script:\n{script}");
    };
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph.clone(), false);
    let (left, right) = runtime.render_offline(duration_secs);
    (left, right, graph)
}

#[must_use]
fn window_slice(samples: &[f32], start_secs: f32, end_secs: f32) -> &[f32] {
    let start_idx = ((start_secs * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let end_idx = ((end_secs * TEST_SAMPLE_RATE) as usize).min(samples.len());
    &samples[start_idx..end_idx]
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

#[must_use]
fn stereo_window_max_diff(
    al: &[f32],
    ar: &[f32],
    bl: &[f32],
    br: &[f32],
    start_secs: f32,
    end_secs: f32,
) -> f32 {
    let dl = max_abs_diff(
        window_slice(al, start_secs, end_secs),
        window_slice(bl, start_secs, end_secs),
    );
    let dr = max_abs_diff(
        window_slice(ar, start_secs, end_secs),
        window_slice(br, start_secs, end_secs),
    );
    dl.max(dr)
}

#[must_use]
fn subtract_samples(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b.iter()).map(|(&x, &y)| x - y).collect()
}

#[must_use]
fn goertzel_mag(signal: &[f32], freq_hz: f64) -> f64 {
    let n = signal.len().max(STEREO_CHANNELS) as f64;
    let sr = f64::from(TEST_SAMPLE_RATE);
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (idx, &sample) in signal.iter().enumerate() {
        let w = HANN_HALF * (1.0 - (core::f64::consts::TAU * (idx as f64) / (n - 1.0)).cos());
        let ang = core::f64::consts::TAU * freq_hz * (idx as f64) / sr;
        re += f64::from(sample) * w * ang.cos();
        im -= f64::from(sample) * w * ang.sin();
    }
    (re.hypot(im) / (n * GOERTZEL_NORM_SCALE)).max(DENOM_FLOOR)
}

#[must_use]
fn dense_centroid_hz(signal: &[f32], start_secs: f32, end_secs: f32) -> f64 {
    let win = window_slice(signal, start_secs, end_secs);
    let mut num = 0.0_f64;
    let mut den = DENOM_FLOOR;
    for bin in CENTROID_MIN_BIN..=CENTROID_MAX_BIN {
        let hz = (bin as f64) * CENTROID_BIN_STEP_HZ;
        let mag = goertzel_mag(win, hz);
        let power = mag * mag;
        num += hz * power;
        den += power;
    }
    num / den
}

#[must_use]
fn auto_from_at(graph: &CompiledGraph, target_prefix: &str, param: &str, beat: f64) -> Option<f64> {
    graph
        .events
        .iter()
        .find(|ev| {
            ev.event_type == EVENT_AUTOMATE
                && ev.target_id.starts_with(target_prefix)
                && ev
                    .params
                    .get(KEY_PARAMETER)
                    .and_then(serde_json::Value::as_str)
                    == Some(param)
                && (ev.time_in_beats - beat).abs() < BEAT_EPSILON
        })
        .and_then(|ev| ev.params.get(KEY_FROM))
        .and_then(serde_json::Value::as_f64)
}

#[must_use]
fn drain_node_outputs(
    out: &mut DataBatch,
    node: &dyn GraphNode,
    pool: &mut AudioBufferPool,
) -> Vec<f32> {
    let mut values = Vec::new();
    for (idx, port) in node.definition().outputs.iter().enumerate() {
        if (port.data_types.contains(&DataType::Audio)
            || port.data_types.contains(&DataType::Control))
            && let Some(buf) = out.take_audio(idx, pool)
        {
            values.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        } else if port.data_types.contains(&DataType::Control)
            && let Some(DataValue::Control(val)) = out.get(idx)
        {
            values.push(*val);
        }
    }
    values
}

#[test]
fn r10_f01_macro_and_song_lane_drum_subpad_targets_preserve_voice_without_bleed() {
    let base = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s1 1bar {\n\
            drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.cowbell [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
        }\n";
    let mac_lo = "bpm: 120\nmastering: #raw\nautomix: false\n\
        macro cb_mac = 0.5 {\n\
            drums.cowbell.gain: -18db..0db\n\
            drums.cowbell.tone: 0.08..0.92\n\
        }\n\
        drums = Drum()\n\
        #s1 1bar {\n\
            drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.cowbell [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
            cb_mac = 0.0\n\
        }\n";
    let mac_hi = "bpm: 120\nmastering: #raw\nautomix: false\n\
        macro cb_mac = 0.5 {\n\
            drums.cowbell.gain: -18db..0db\n\
            drums.cowbell.tone: 0.08..0.92\n\
        }\n\
        drums = Drum()\n\
        #s1 1bar {\n\
            drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.cowbell [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
            cb_mac = 1.0\n\
        }\n";
    let (bl, br, _) = compile_clean_and_render_stereo(base, ONE_BAR_SECS);
    let (ll, lr, _) = compile_clean_and_render_stereo(mac_lo, ONE_BAR_SECS);
    let (hl, hr, _) = compile_clean_and_render_stereo(mac_hi, ONE_BAR_SECS);
    let set_bleed =
        stereo_window_max_diff(&ll, &lr, &bl, &br, SIB_BEAT1_START_SECS, SIB_BEAT1_END_SECS).max(
            stereo_window_max_diff(&hl, &hr, &bl, &br, SIB_BEAT1_START_SECS, SIB_BEAT1_END_SECS),
        );
    let cb_diff = stereo_window_max_diff(
        &hl,
        &hr,
        &ll,
        &lr,
        COWBELL_MID_START_SECS,
        COWBELL_MID_END_SECS,
    );
    assert!(
        set_bleed < SIB_BLEED_MAX && cb_diff > COWBELL_MOD_MIN_DIFF,
        "Macro set on drums.cowbell.gain/tone failed: sib_bleed={set_bleed}, cb_diff={cb_diff}"
    );

    assert_drum_subpad_macro_sweep_and_song_lane_isolation();
}

fn assert_drum_subpad_macro_sweep_and_song_lane_isolation() {
    let solo_kh = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s2 1bar {\n\
            drums.kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
        }\n\
        song {\n    #s2\n}\n";
    let sweep_kh = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        macro full_m = 0.0 {\n\
            drums.cowbell.gain: -24db..0db\n\
            drums.cowbell.tone: 0.1..0.9\n\
        }\n\
        #s1 1bar {\n\
            drums.kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            full_m = 1.0\n\
        }\n\
        #s2 1bar {\n\
            drums.kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            full_m -> 0.9 over 1bar\n\
        }\n\
        song {\n    #s2\n}\n";
    let (kl, kr, _) = compile_clean_and_render_stereo(solo_kh, ONE_BAR_SECS);
    let (ml, mr, _) = compile_clean_and_render_stereo(sweep_kh, ONE_BAR_SECS);
    let sweep_bleed = stereo_window_max_diff(&ml, &mr, &kl, &kr, 0.0, ONE_BAR_SECS);
    assert!(
        sweep_bleed < SIB_BLEED_MAX,
        "Macro sweep full_m -> 0.9 on drums.cowbell bled onto kick+hat: {sweep_bleed}"
    );

    let lane_ref = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s1 2bars {\n\
            drums.kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
        }\n\
        song {\n    #s1\n}\n";
    let lane_cb = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s1 2bars {\n\
            drums.kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
        }\n\
        song {\n\
            #s1\n\
            drums.cowbell.gain  1: -24db  2: 0db\n\
        }\n";
    let (rl, rr, _) = compile_clean_and_render_stereo(lane_ref, TWO_BAR_SECS);
    let (ll, lr, _) = compile_clean_and_render_stereo(lane_cb, TWO_BAR_SECS);
    let lane_bleed = stereo_window_max_diff(&ll, &lr, &rl, &rr, 0.0, TWO_BAR_SECS);
    assert!(
        lane_bleed < SIB_BLEED_MAX,
        "Song lane drums.cowbell.gain bled onto kick+hat: {lane_bleed}"
    );
}

#[test]
fn r10_f02_multipad_drum_step_locks_survive_sibling_hits_and_section_snaps_update_baselines() {
    let solo_cb = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s1 1bar {\n\
            drums.cowbell [X(gain: -12db, pan: -0.8, pitch: +5st, tone: 0.9) _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
        }\n";
    let sib_only = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s1 1bar {\n\
            drums.kick [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
            drums.tom_1 [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
            drums.hat [X X X X  X X X X  X X X X  X X X X]\n\
        }\n";
    let sim_cb_first = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s1 1bar {\n\
            drums.cowbell [X(gain: -12db, pan: -0.8, pitch: +5st, tone: 0.9) _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
            drums.kick [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
            drums.tom_1 [X _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
            drums.hat [X X X X  X X X X  X X X X  X X X X]\n\
        }\n";
    let (ref_l, ref_r, _) = compile_clean_and_render_stereo(solo_cb, ONE_BAR_SECS);
    let (sib_l, sib_r, _) = compile_clean_and_render_stereo(sib_only, ONE_BAR_SECS);
    let (sim_l, sim_r, _) = compile_clean_and_render_stereo(sim_cb_first, ONE_BAR_SECS);

    let iso_l = subtract_samples(&sim_l, &sib_l);
    let iso_r = subtract_samples(&sim_r, &sib_r);
    let s1_err = stereo_window_max_diff(
        &iso_l,
        &iso_r,
        &ref_l,
        &ref_r,
        STEP1_WIN_START_SECS,
        STEP1_WIN_END_SECS,
    );
    let s3_err = stereo_window_max_diff(
        &iso_l,
        &iso_r,
        &ref_l,
        &ref_r,
        STEP3_WIN_START_SECS,
        STEP3_WIN_END_SECS,
    );
    assert!(
        s1_err < STEP_LOCK_DIFF_MAX && s3_err < STEP_LOCK_DIFF_MAX,
        "Sibling kick/tom_1/16th-hat hits prematurely released cowbell step locks: s1_err={s1_err}, s3_err={s3_err}"
    );

    assert_midblock_gain_lock_and_section_snap_baseline_restore();
}

fn assert_midblock_gain_lock_and_section_snap_baseline_restore() {
    let plain_kick = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum(#kick, decay: 900ms)\n\
        #s1 1bar {\n    drums [X _ _ _  X _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let locked_kick = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum(#kick, decay: 900ms)\n\
        #s1 1bar {\n    drums [X _ _ _  X(gain: -24db) _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let (pl, pr, _) = compile_clean_and_render_stereo(plain_kick, ONE_BAR_SECS);
    let (gl, gr, _) = compile_clean_and_render_stereo(locked_kick, ONE_BAR_SECS);
    let pre_hit_bleed = stereo_window_max_diff(&pl, &pr, &gl, &gr, 0.0, MID_BLOCK_PRE_END_SECS);
    assert!(
        pre_hit_bleed < STEP_LOCK_DIFF_MAX,
        "Mid-block gain lock fired early before sample 24000: pre_hit_bleed={pre_hit_bleed}"
    );

    let s2_ref = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s1 1bar {\n    drums.kick [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n}\n\
        #s2 1bar {\n\
            drums.cowbell.gain = -9db\n\
            drums.cowbell.pan = 0.75\n\
            drums.cowbell [_ _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
            drums.kick [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
        }\n\
        song {\n    #s1\n    #s2\n}\n";
    let s2_locked = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s1 1bar {\n\
            drums.cowbell [X(gain: -12db, pan: -0.8) _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
            drums.kick [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
        }\n\
        #s2 1bar {\n\
            drums.cowbell.gain = -9db\n\
            drums.cowbell.pan = 0.75\n\
            drums.cowbell [X(gain: -18db, pan: -0.8) _ _ _  _ _ _ _  X _ _ _  _ _ _ _]\n\
            drums.kick [_ _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
        }\n\
        song {\n    #s1\n    #s2\n}\n";
    let (rl, rr, _) = compile_clean_and_render_stereo(s2_ref, TWO_BAR_SECS);
    let (ll, lr, _) = compile_clean_and_render_stereo(s2_locked, TWO_BAR_SECS);
    let s3_diff = stereo_window_max_diff(
        &ll,
        &lr,
        &rl,
        &rr,
        BAR2_STEP3_START_SECS,
        BAR2_STEP3_END_SECS,
    );
    assert!(
        s3_diff < STEP_LOCK_DIFF_MAX,
        "Unlocked beat 3 in #s2 failed to restore #s2 (-9dB, pan=0.75) baseline: s3_diff={s3_diff}"
    );
}

#[test]
fn r10_f03_fm_constructor_tag_algo_additive_with_section_index_updates_drawbars() {
    let ref_src = "bpm: 120\nmastering: #raw\nautomix: false\n\
        f = Fm(algo: #additive, index: 3.5)\n\
        #s 1bar {\n    f [C3 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n";
    let sec_src = "bpm: 120\nmastering: #raw\nautomix: false\n\
        f = Fm(algo: #additive)\n\
        #s1 1bar {\n    f [C3 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n}\n\
        #s2 1bar {\n\
            f [C3 _ _ _  _ _ _ _  _ _ _ _  _ _ _ _]\n\
            f.index = 3.5\n\
        }\n\
        song {\n    #s1\n    #s2\n}\n";
    let (rl, rr, _) = compile_clean_and_render_stereo(ref_src, HALF_SEC);
    let (sl, sr, _) = compile_clean_and_render_stereo(sec_src, TWO_BAR_SECS);
    let diff_l = max_abs_diff(
        window_slice(
            &sl,
            FM_BAR2_START_SECS,
            FM_BAR2_START_SECS + FM_CMP_WIN_SECS,
        ),
        window_slice(&rl, 0.0, FM_CMP_WIN_SECS),
    );
    let diff_r = max_abs_diff(
        window_slice(
            &sr,
            FM_BAR2_START_SECS,
            FM_BAR2_START_SECS + FM_CMP_WIN_SECS,
        ),
        window_slice(&rr, 0.0, FM_CMP_WIN_SECS),
    );
    let max_diff = diff_l.max(diff_r);
    assert!(
        max_diff < FM_EXACT_PARITY_MAX,
        "Fm(algo: #additive) + #s2 {{ f.index = 3.5 }} diverged from Fm(algo: #additive, index: 3.5): max_diff={max_diff}"
    );
}

#[test]
fn r10_f04_acoustic_polysynth_patch_defaults_rhodes_piano_strings_target_only_ramps() {
    let pat16_c3 = "C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3";
    let pat16_c5 = "C5 C5 C5 C5  C5 C5 C5 C5  C5 C5 C5 C5  C5 C5 C5 C5";
    for note_pat in [pat16_c3, pat16_c5] {
        let rhodes_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\nr = TinePiano()\n\
             #s 1bar {{\n    r [{note_pat}]\n    r.cutoff -> 5000hz over 1bar\n}}\n\
             song {{\n    #s\n}}\n"
        );
        let (rl, _, rg) = compile_clean_and_render_stereo(&rhodes_src, ONE_BAR_SECS);
        let rhodes_from = auto_from_at(&rg, "r", PARAM_CUTOFF, BEAT_ZERO).unwrap_or(BEAT_ZERO);
        assert!(
            (rhodes_from - RHODES_DEFAULT_CUTOFF_HZ).abs() < CUTOFF_TOLERANCE_HZ,
            "Expected TinePiano() default cutoff from=2200.0, got {rhodes_from}"
        );
        let early_cent = dense_centroid_hz(&rl, EARLY_CENT_START_SECS, EARLY_CENT_END_SECS);
        let late_cent = dense_centroid_hz(&rl, LATE_CENT_START_SECS, LATE_CENT_END_SECS);
        assert!(
            late_cent > early_cent + RHODES_CENTROID_RISE_MIN_HZ,
            "Expected TinePiano() ({note_pat}) cutoff -> 5000hz to sweep UP from 2200 Hz: early={early_cent:.1} Hz, late={late_cent:.1} Hz"
        );
    }

    for (ctor, expected_hz) in [
        ("Piano()", PIANO_DEFAULT_CUTOFF_HZ),
        ("PolySynth(waveform: #strings)", STRINGS_DEFAULT_CUTOFF_HZ),
        ("Synth()", SYNTH_DEFAULT_CUTOFF_HZ),
    ] {
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\nx = {ctor}\n\
             #s 1bar {{\n    x [{pat16_c5}]\n    x.cutoff -> 5000hz over 1bar\n}}\n\
             song {{\n    #s\n}}\n"
        );
        let (_, _, graph) = compile_clean_and_render_stereo(&src, HALF_SEC);
        let resolved_from = auto_from_at(&graph, "x", PARAM_CUTOFF, BEAT_ZERO).unwrap_or(BEAT_ZERO);
        let (serialized, id_map) = compile_to_serialized_graph(&graph);
        let spawned_cutoff = id_map
            .get("x")
            .and_then(|nid| serialized.nodes.get(nid))
            .and_then(|sn| sn.parameters.get(PARAM_CUTOFF))
            .copied()
            .map_or(BEAT_ZERO, f64::from);
        assert!(
            (resolved_from - expected_hz).abs() < CUTOFF_TOLERANCE_HZ
                && (spawned_cutoff - expected_hz).abs() < CUTOFF_TOLERANCE_HZ,
            "Mismatch for `{ctor}`: resolved_from={resolved_from}, spawned_cutoff={spawned_cutoff}, expected={expected_hz}"
        );
    }
}

#[test]
fn r10_p2_01_mixer_immediate_block_f32_max_gain_and_audio_nan_vol_cv_aux_sanitization() {
    set_allow_pool_expansion(true);
    let reg = ModuleRegistry::default();
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(TEST_SAMPLE_RATE, STEREO_CHANNELS, 0);
    ctx.channels = STEREO_CHANNELS;

    let mut clean = [0.0_f32; MIXER_BLOCK_FRAMES * STEREO_CHANNELS];
    for (idx, slot) in clean.iter_mut().enumerate() {
        *slot = ((idx as f32) * SINE_PHASE_STEP).sin() * SINE_TEST_AMP;
    }

    let Some(mut mixer_max) = reg.create_node(MODULE_MIXER) else {
        panic!("Expected Mixer module in registry");
    };
    mixer_max.activate(f64::from(TEST_SAMPLE_RATE), MIXER_BLOCK_FRAMES);
    mixer_max.reset();
    let mut batch_max = DataBatch::default();
    for port in &mixer_max.definition().inputs {
        let is_stream = port.data_types.contains(&DataType::Audio)
            && (!port.data_types.contains(&DataType::Control)
                || port.name.starts_with(PORT_IN_PREFIX));
        if is_stream {
            let mut buf = pool.get_audio_buffer_zeroed(MIXER_BLOCK_FRAMES, STEREO_CHANNELS);
            buf.as_raw_mut().copy_from_slice(&clean);
            batch_max.push(DataValue::Audio(buf));
        } else if port.data_types.contains(&DataType::Control) {
            batch_max.push(DataValue::Control(f32::MAX));
        } else {
            batch_max.push(DataValue::None);
        }
    }
    let mut out_max = mixer_max.process_buffer(batch_max, MIXER_BLOCK_FRAMES, &mut pool, &ctx);
    let vals_max = drain_node_outputs(&mut out_max, mixer_max.as_ref(), &mut pool);
    pool.return_data_batch(out_max);
    let non_finite_max = vals_max.iter().filter(|x| !x.is_finite()).count();
    assert_eq!(
        non_finite_max, 0,
        "Control(f32::MAX) on Mixer master_vol + channel vol overflowed immediate block ({non_finite_max} non-finite samples)"
    );

    let Some(mut mixer_nan) = reg.create_node(MODULE_MIXER) else {
        panic!("Expected Mixer module in registry");
    };
    mixer_nan.activate(f64::from(TEST_SAMPLE_RATE), MIXER_BLOCK_FRAMES);
    mixer_nan.reset();
    let poison = [f32::NAN; MIXER_BLOCK_FRAMES * STEREO_CHANNELS];
    let mut batch_nan = DataBatch::default();
    for port in &mixer_nan.definition().inputs {
        if port.name.starts_with(PORT_IN_PREFIX) {
            let mut buf = pool.get_audio_buffer_zeroed(MIXER_BLOCK_FRAMES, STEREO_CHANNELS);
            buf.as_raw_mut().copy_from_slice(&clean);
            batch_nan.push(DataValue::Audio(buf));
        } else if port.data_types.contains(&DataType::Audio) {
            let mut buf = pool.get_audio_buffer_zeroed(MIXER_BLOCK_FRAMES, STEREO_CHANNELS);
            buf.as_raw_mut().copy_from_slice(&poison);
            batch_nan.push(DataValue::Audio(buf));
        } else {
            batch_nan.push(DataValue::None);
        }
    }
    let mut out_nan = mixer_nan.process_buffer(batch_nan, MIXER_BLOCK_FRAMES, &mut pool, &ctx);
    let vals_nan = drain_node_outputs(&mut out_nan, mixer_nan.as_ref(), &mut pool);
    pool.return_data_batch(out_nan);
    let non_finite_nan = vals_nan.iter().filter(|x| !x.is_finite()).count();
    assert_eq!(
        non_finite_nan, 0,
        "Audio(NaN) on Mixer vol_cv/aux1_in/aux2_in leaked {non_finite_nan} non-finite samples on immediate block"
    );
}
