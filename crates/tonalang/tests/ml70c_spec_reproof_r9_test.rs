//! `ML.70c` Round-9 Gate R regression tests covering `R9-F01`, `R9-F02`, `R9-F04`, `R9-F05`,
//! and `R9-P2-02`:
//! - `R9-F01`: Performance `macro` `#section` assignments (`m = 1.0`) and target-only ramps
//!   (`m -> 0.8`) follow the authoritative `song { }` timeline across unplayed sections,
//!   revisits, `xN` repeats, and opening-section snaps.
//! - `R9-F02`: Multi-pad `Drum()` sub-pad `<voice>.gain` (`dB` & linear) and `<voice>.pan`
//!   (`=` & `->`) convert `dB` literals properly (`0db -> 1.0`) and isolate the addressed pad
//!   with zero bleed onto sibling pads.
//! - `R9-F04`: Target-only `#section` ramps on default-constructed nodes (`Saw()`, `LowPass()`)
//!   resolve `ModuleRegistry` SI defaults (`20,000 Hz`, `1,000 Hz`) instead of `0.0`.
//! - `R9-F05`: Multi-pad `drums.tom.<pitch|decay>` isolates `pad10` without bleeding onto
//!   `drums.tom_1` (`pad8`), and `drums.<clap|rim|cowbell>.tone` (`=` & `->`) audibly shapes
//!   timbre.
//! - `R9-P2-02`: `Sample("...", pitch: +2st)` restores `+2st` (`~293.7 Hz`) after a step-locked
//!   note releases, and section-scoped `f.index = 3.0; f.algo = #additive` on `Fm(algo: #cascade)`
//!   matches `Fm(algo: #additive, index: 3.0)`.

use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const STEREO_CHANNELS: usize = 2;

const HALF_SEC: f32 = 0.5;
const ONE_BAR_SECS: f32 = 2.0;
const TWO_BAR_SECS: f32 = 4.0;
const THREE_BAR_SECS: f32 = 6.0;
const FOUR_BAR_SECS: f32 = 8.0;
const LOCK_RENDER_SECS: f32 = 1.2;
const SINE_WAV_DUR_SECS: f32 = 1.0;

const BEAT_ZERO: f64 = 0.0;
const BAR2_START_BEAT: f64 = 4.0;
const BAR3_START_BEAT: f64 = 8.0;
const BAR4_START_BEAT: f64 = 12.0;
const BEAT_EPSILON: f64 = 1.0e-5;

const CUTOFF_MIN_HZ: f64 = 200.0;
const SAW_DEFAULT_CUTOFF_HZ: f64 = 20_000.0;
const LOWPASS_DEFAULT_CUTOFF_HZ: f64 = 2_000.0;
const MACRO_REPEAT_MIN_CUTOFF_HZ: f64 = 2_500.0;
const CUTOFF_COMPARE_TOLERANCE_HZ: f64 = 1.0;

const EARLY_WIN_START_SECS: f32 = 0.03;
const EARLY_WIN_END_SECS: f32 = 0.25;
const LATE_WIN_START_SECS: f32 = 1.70;
const LATE_WIN_END_SECS: f32 = 1.92;
const BAR4_EARLY_START_SECS: f32 = 6.03;
const BAR4_EARLY_END_SECS: f32 = 6.25;
const BAR4_LATE_START_SECS: f32 = 7.70;
const BAR4_LATE_END_SECS: f32 = 7.92;
const BAR1_BODY_START_SECS: f32 = 0.20;
const BAR1_BODY_END_SECS: f32 = 1.80;
const BAR2_BODY_START_SECS: f32 = 2.20;
const BAR2_BODY_END_SECS: f32 = 3.80;
const BAR3_BODY_START_SECS: f32 = 4.20;
const BAR3_BODY_END_SECS: f32 = 5.80;

const SIB_BEAT1_START_SECS: f32 = 0.0;
const SIB_BEAT1_END_SECS: f32 = 0.42;
const VOICE_ASSIGN_START_SECS: f32 = 0.50;
const VOICE_ASSIGN_END_SECS: f32 = 1.42;
const KICK_BODY_START_SECS: f32 = 0.50;
const KICK_BODY_END_SECS: f32 = 0.70;
const TOM_CENTROID_END_SECS: f32 = 0.85;
const VOICE_RAMP_START_SECS: f32 = 0.12;
const VOICE_RAMP_END_SECS: f32 = 1.48;
const FM_CMP_WIN_SECS: f32 = 0.35;

const STEP1_PEAK_START_SECS: f32 = 0.03;
const STEP1_PEAK_END_SECS: f32 = 0.11;
const STEP2_PEAK_START_SECS: f32 = 0.53;
const STEP2_PEAK_END_SECS: f32 = 0.61;

const EXACT_WAV_TOLERANCE: f32 = 1.0e-4;
const SIB_BLEED_MAX: f32 = 1.0e-4;
const KICK_UNITY_MIN_RMS: f32 = 0.05;
const AUDIBLE_GAIN_PAN_MIN_DIFF: f32 = 0.05;
const TONE_SWEEP_MIN_DIFF: f32 = 0.02;
const FM_PARITY_TOLERANCE: f32 = 0.02;

const HANN_HALF: f64 = 0.5;
const GOERTZEL_NORM_SCALE: f64 = 0.25;
const DENOM_FLOOR: f64 = 1.0e-18;
const CENTROID_BIN_STEP_HZ: f64 = 12.5;
const CENTROID_MIN_BIN: usize = 2;
const CENTROID_MAX_BIN: usize = 640;
const CENTROID_RISE_MIN_HZ: f64 = 90.0;
const SAW_FALL_MIN_HZ: f64 = 100.0;
const LOWPASS_FALL_MIN_HZ: f64 = 40.0;
const MACRO_SNAP_GAP_MIN_HZ: f64 = 55.0;
const MACRO_SNAP_MATCH_TOL_HZ: f64 = 40.0;
const TOM_PITCH_SHIFT_MIN_HZ: f64 = 15.0;

const PEAK_SCAN_MIN_HZ: usize = 240;
const PEAK_SCAN_MAX_HZ: usize = 500;
const C4_FREQ_HZ: f64 = 261.6256;
const D4_PLUS_2ST_HZ: f64 = 293.66;
const CONCERT_A4_HZ: f64 = 440.0;
const PITCH_PEAK_TOLERANCE_HZ: f64 = 5.0;

const WAV_SINE_AMP: f64 = 0.6;
const PCM16_SCALE: f64 = 32_767.0;
const WAV_HEADER_EXTRA_BYTES: u32 = 36;
const WAV_FMT_CHUNK_SIZE: u32 = 16;
const WAV_PCM_FORMAT: u16 = 1;
const WAV_MONO_CHANNELS: u16 = 1;
const WAV_BYTES_PER_SAMPLE: u32 = 2;
const WAV_BLOCK_ALIGN: u16 = 2;
const WAV_BITS_PER_SAMPLE: u16 = 16;
const WAV_HEADER_LEN: usize = 44;

const EVENT_AUTOMATE: &str = "automate";
const KEY_PARAMETER: &str = "parameter";
const KEY_FROM: &str = "from";
const PARAM_CUTOFF: &str = "cutoff";
const SCRATCH_SAMPLER_WAV_FILE: &str = "tona_ml70c_r9_test_c4_sine.wav";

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
fn slice_rms(samples: &[f32], start_secs: f32, end_secs: f32) -> f32 {
    let win = window_slice(samples, start_secs, end_secs);
    if win.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = win.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
    (sum_sq / (win.len() as f64)).sqrt() as f32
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
fn fundamental_peak_hz(
    signal: &[f32],
    start_secs: f32,
    end_secs: f32,
    min_hz: usize,
    max_hz: usize,
) -> f64 {
    let win = window_slice(signal, start_secs, end_secs);
    let mut best_hz = min_hz as f64;
    let mut best_mag = 0.0_f64;
    for hz_int in min_hz..=max_hz {
        let hz = hz_int as f64;
        let mag = goertzel_mag(win, hz);
        if mag > best_mag {
            best_mag = mag;
            best_hz = hz;
        }
    }
    best_hz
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

fn write_test_sine_wav(path: &str, freq_hz: f64, dur_secs: f32) {
    let num_samples = (dur_secs * TEST_SAMPLE_RATE) as usize;
    let mut pcm16 = Vec::with_capacity(num_samples);
    for idx in 0..num_samples {
        let sample =
            (core::f64::consts::TAU * freq_hz * (idx as f64) / f64::from(TEST_SAMPLE_RATE)).sin()
                * WAV_SINE_AMP;
        pcm16.push((sample * PCM16_SCALE) as i16);
    }
    let data_bytes = (pcm16.len() as u32) * WAV_BYTES_PER_SAMPLE;
    let sr_u32 = TEST_SAMPLE_RATE as u32;
    let mut wav = Vec::with_capacity(WAV_HEADER_LEN + (data_bytes as usize));
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(WAV_HEADER_EXTRA_BYTES + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&WAV_FMT_CHUNK_SIZE.to_le_bytes());
    wav.extend_from_slice(&WAV_PCM_FORMAT.to_le_bytes());
    wav.extend_from_slice(&WAV_MONO_CHANNELS.to_le_bytes());
    wav.extend_from_slice(&sr_u32.to_le_bytes());
    wav.extend_from_slice(&(sr_u32 * WAV_BYTES_PER_SAMPLE).to_le_bytes());
    wav.extend_from_slice(&WAV_BLOCK_ALIGN.to_le_bytes());
    wav.extend_from_slice(&WAV_BITS_PER_SAMPLE.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for val in pcm16 {
        wav.extend_from_slice(&val.to_le_bytes());
    }
    std::fs::write(path, wav)
        .unwrap_or_else(|err| panic!("Failed to write test WAV `{path}`: {err}"));
}

#[test]
fn r9_f01_performance_macro_section_sets_and_target_only_ramps_follow_song_timeline() {
    let pat16 = "C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3";

    let unplayed = format!(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0, cutoff: 200hz)\n\
         macro m = 0.0 {{\n    x.cutoff: 200hz..8000hz\n}}\n\
         #s1 1bar {{\n    x [{pat16}]\n    m = 1.0\n}}\n\
         #s2 1bar {{\n    x [{pat16}]\n    m -> 0.8 over 1bar\n}}\n\
         song {{\n    #s2\n}}\n"
    );
    let clean = format!(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0, cutoff: 200hz)\n\
         macro m = 0.0 {{\n    x.cutoff: 200hz..8000hz\n}}\n\
         #s2 1bar {{\n    x [{pat16}]\n    m -> 0.8 over 1bar\n}}\n\
         song {{\n    #s2\n}}\n"
    );
    let (pol_l, _, pol_g) = compile_clean_and_render_stereo(&unplayed, ONE_BAR_SECS);
    let (cln_l, _, cln_g) = compile_clean_and_render_stereo(&clean, ONE_BAR_SECS);
    assert_eq!(
        auto_from_at(&pol_g, "x", PARAM_CUTOFF, BEAT_ZERO),
        Some(CUTOFF_MIN_HZ)
    );
    assert_eq!(
        auto_from_at(&cln_g, "x", PARAM_CUTOFF, BEAT_ZERO),
        Some(CUTOFF_MIN_HZ)
    );
    assert!(
        max_abs_diff(&pol_l, &cln_l) < EXACT_WAV_TOLERANCE,
        "Unplayed #s1 {{ m = 1.0 }} polluted song {{ #s2 }} macro ramp"
    );

    assert_macro_revisit_repeats_and_opening_snap(pat16);
}

fn assert_macro_revisit_repeats_and_opening_snap(pat16: &str) {
    let revisit = format!(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0, cutoff: 200hz)\n\
         macro m = 0.0 {{\n    x.cutoff: 200hz..8000hz\n}}\n\
         #s1 1bar {{\n    x [{pat16}]\n    m = 1.0\n}}\n\
         #s2 1bar {{\n    x [{pat16}]\n    m -> 0.8 over 1bar\n}}\n\
         #s3 1bar {{\n    x [{pat16}]\n    m = 0.0\n}}\n\
         song {{\n    #s1\n    #s2\n    #s3\n    #s2\n}}\n"
    );
    let (rev_l, _, rev_g) = compile_clean_and_render_stereo(&revisit, FOUR_BAR_SECS);
    assert_eq!(
        auto_from_at(&rev_g, "x", PARAM_CUTOFF, BAR4_START_BEAT),
        Some(CUTOFF_MIN_HZ)
    );
    let b4_ec = dense_centroid_hz(&rev_l, BAR4_EARLY_START_SECS, BAR4_EARLY_END_SECS);
    let b4_lc = dense_centroid_hz(&rev_l, BAR4_LATE_START_SECS, BAR4_LATE_END_SECS);
    assert!(
        b4_lc > b4_ec + CENTROID_RISE_MIN_HZ,
        "Expected bar-4 #s2 revisit to sweep UP from 200 Hz: {b4_ec:.1} -> {b4_lc:.1} Hz"
    );

    let rep = format!(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0, cutoff: 200hz)\n\
         macro m = 0.0 {{\n    x.cutoff: 200hz..8000hz\n}}\n\
         #s2 1bar {{\n    x [{pat16}]\n    m -> 0.8 over 1bar\n}}\n\
         song {{\n    #s2 x3\n}}\n"
    );
    let (_, _, rep_g) = compile_clean_and_render_stereo(&rep, THREE_BAR_SECS);
    let f0 = auto_from_at(&rep_g, "x", PARAM_CUTOFF, BEAT_ZERO).unwrap_or(BEAT_ZERO);
    let f4 = auto_from_at(&rep_g, "x", PARAM_CUTOFF, BAR2_START_BEAT).unwrap_or(BEAT_ZERO);
    let f8 = auto_from_at(&rep_g, "x", PARAM_CUTOFF, BAR3_START_BEAT).unwrap_or(BEAT_ZERO);
    assert!(
        (f0 - CUTOFF_MIN_HZ).abs() < CUTOFF_COMPARE_TOLERANCE_HZ
            && f4 > MACRO_REPEAT_MIN_CUTOFF_HZ
            && (f4 - f8).abs() < CUTOFF_COMPARE_TOLERANCE_HZ,
        "Expected `song {{ #s2 x3 }}` to hold m = 0.8 across bars 2 & 3, got froms=({f0:.1}, {f4:.1}, {f8:.1})"
    );

    let open_snap = format!(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0, cutoff: 200hz)\n\
         macro m = 0.0 {{\n    x.cutoff: 200hz..8000hz\n}}\n\
         #s1 1bar {{\n    x [{pat16}]\n    m = 1.0\n}}\n\
         #s2 1bar {{\n    x [{pat16}]\n    m = 0.0\n}}\n\
         song {{\n    #s1\n    #s2\n    #s1\n}}\n"
    );
    let (snap_l, _, _) = compile_clean_and_render_stereo(&open_snap, THREE_BAR_SECS);
    let b1_c = dense_centroid_hz(&snap_l, BAR1_BODY_START_SECS, BAR1_BODY_END_SECS);
    let b2_c = dense_centroid_hz(&snap_l, BAR2_BODY_START_SECS, BAR2_BODY_END_SECS);
    let b3_c = dense_centroid_hz(&snap_l, BAR3_BODY_START_SECS, BAR3_BODY_END_SECS);
    assert!(
        b1_c > b2_c + MACRO_SNAP_GAP_MIN_HZ && (b3_c - b1_c).abs() < MACRO_SNAP_MATCH_TOL_HZ,
        "Opening #s1 {{ m = 1.0 }} failed to snap back at bar 3: ({b1_c:.1}, {b2_c:.1}, {b3_c:.1}) Hz"
    );
}

#[test]
fn r9_f02_multipad_drum_subpad_gain_db_linear_and_pan_isolate_single_pad() {
    let kick_base = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n\
            drums.cowbell [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.kick [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
        }\n";
    let kick_0db = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n\
            drums.cowbell [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.kick [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
            drums.kick.gain = 0db\n\
        }\n";
    let kick_m18db = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n\
            drums.cowbell [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.kick [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
            drums.kick.gain = -18db\n\
        }\n";
    let (kbl, kbr, _) = compile_clean_and_render_stereo(kick_base, ONE_BAR_SECS);
    let (khl, khr, _) = compile_clean_and_render_stereo(kick_0db, ONE_BAR_SECS);
    let (kll, klr, _) = compile_clean_and_render_stereo(kick_m18db, ONE_BAR_SECS);
    let hi_rms = slice_rms(&khl, KICK_BODY_START_SECS, KICK_BODY_END_SECS).max(slice_rms(
        &khr,
        KICK_BODY_START_SECS,
        KICK_BODY_END_SECS,
    ));
    assert!(
        hi_rms > KICK_UNITY_MIN_RMS,
        "drums.kick.gain = 0db muted or attenuated kick: hi_rms={hi_rms}"
    );
    let kick_diff = stereo_window_max_diff(
        &khl,
        &khr,
        &kll,
        &klr,
        VOICE_ASSIGN_START_SECS,
        VOICE_ASSIGN_END_SECS,
    );
    assert!(kick_diff > AUDIBLE_GAIN_PAN_MIN_DIFF);
    let kick_sib_bleed = stereo_window_max_diff(
        &khl,
        &khr,
        &kbl,
        &kbr,
        SIB_BEAT1_START_SECS,
        SIB_BEAT1_END_SECS,
    )
    .max(stereo_window_max_diff(
        &kll,
        &klr,
        &kbl,
        &kbr,
        SIB_BEAT1_START_SECS,
        SIB_BEAT1_END_SECS,
    ));
    assert!(
        kick_sib_bleed < SIB_BLEED_MAX,
        "drums.kick.gain bled onto cowbell+hat: {kick_sib_bleed}"
    );

    assert_cowbell_gain_and_pan_isolation();
}

fn assert_cowbell_gain_and_pan_isolation() {
    let cb_base = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n\
            drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.cowbell [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
        }\n";
    let (cbl, cbr, _) = compile_clean_and_render_stereo(cb_base, ONE_BAR_SECS);

    for assign_stmt in ["drums.cowbell.gain = 0.12", "drums.cowbell.pan = -0.9"] {
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n#s 1bar {{\n\
                drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
                drums.hat [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
                drums.cowbell [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
                {assign_stmt}\n}}\n"
        );
        let (al, ar, _) = compile_clean_and_render_stereo(&src, ONE_BAR_SECS);
        let vdiff = stereo_window_max_diff(
            &al,
            &ar,
            &cbl,
            &cbr,
            VOICE_ASSIGN_START_SECS,
            VOICE_ASSIGN_END_SECS,
        );
        let bleed = stereo_window_max_diff(
            &al,
            &ar,
            &cbl,
            &cbr,
            SIB_BEAT1_START_SECS,
            SIB_BEAT1_END_SECS,
        );
        assert!(
            vdiff > AUDIBLE_GAIN_PAN_MIN_DIFF && bleed < SIB_BLEED_MAX,
            "`{assign_stmt}` failed: vdiff={vdiff}, sib_bleed={bleed}"
        );
    }

    let solo_kh = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n\
            drums.kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
        }\n";
    let (khl, khr, _) = compile_clean_and_render_stereo(solo_kh, ONE_BAR_SECS);
    let cb_flat = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n\
            drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.hat [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.cowbell [_ X _ _  _ _ _ _  _ _ X _  _ _ _ _]\n\
        }\n";
    let (fl, fr, _) = compile_clean_and_render_stereo(cb_flat, ONE_BAR_SECS);

    for ramp_stmt in [
        "drums.cowbell.gain -24db -> 0db",
        "drums.cowbell.pan -0.9 -> 0.9",
    ] {
        let solo_r = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n#s 1bar {{\n\
                drums.kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
                drums.hat [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
                {ramp_stmt}\n}}\n"
        );
        let with_cb = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n#s 1bar {{\n\
                drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
                drums.hat [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
                drums.cowbell [_ X _ _  _ _ _ _  _ _ X _  _ _ _ _]\n\
                {ramp_stmt}\n}}\n"
        );
        let (sl, sr, _) = compile_clean_and_render_stereo(&solo_r, ONE_BAR_SECS);
        let (vl, vr, _) = compile_clean_and_render_stereo(&with_cb, ONE_BAR_SECS);
        let bleed = stereo_window_max_diff(&sl, &sr, &khl, &khr, 0.0, ONE_BAR_SECS);
        let vchange = stereo_window_max_diff(
            &vl,
            &vr,
            &fl,
            &fr,
            VOICE_RAMP_START_SECS,
            VOICE_RAMP_END_SECS,
        );
        assert!(
            bleed < SIB_BLEED_MAX && vchange > AUDIBLE_GAIN_PAN_MIN_DIFF,
            "`{ramp_stmt}` failed: sib_bleed={bleed}, voice_change={vchange}"
        );
    }
}

#[test]
fn r9_f04_target_only_ramps_on_default_constructed_nodes_resolve_registry_defaults() {
    let pat16 = "C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3  C3 C3 C3 C3";

    let saw_default = format!(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\n\
         #s2 1bar {{\n    x [{pat16}]\n    x.cutoff -> 600hz over 1bar\n}}\n\
         song {{\n    #s2\n}}\n"
    );
    let (saw_l, _, saw_g) = compile_clean_and_render_stereo(&saw_default, ONE_BAR_SECS);
    let saw_from = auto_from_at(&saw_g, "x", PARAM_CUTOFF, BEAT_ZERO).unwrap_or(BEAT_ZERO);
    assert!(
        (saw_from - SAW_DEFAULT_CUTOFF_HZ).abs() < CUTOFF_COMPARE_TOLERANCE_HZ,
        "Expected Saw() default cutoff from=20000.0, got {saw_from}"
    );
    let saw_ec = dense_centroid_hz(&saw_l, EARLY_WIN_START_SECS, EARLY_WIN_END_SECS);
    let saw_lc = dense_centroid_hz(&saw_l, LATE_WIN_START_SECS, LATE_WIN_END_SECS);
    assert!(
        saw_ec > saw_lc + SAW_FALL_MIN_HZ,
        "Expected Saw() cutoff -> 600hz to sweep DOWN: early={saw_ec:.1} Hz, late={saw_lc:.1} Hz"
    );

    let lp_default = format!(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\nlp = LowPass()\nx -> lp -> out\n\
         #s2 1bar {{\n    x [{pat16}]\n    lp.cutoff -> 250hz over 1bar\n}}\n\
         song {{\n    #s2\n}}\n"
    );
    let (lp_l, _, lp_g) = compile_clean_and_render_stereo(&lp_default, ONE_BAR_SECS);
    let lp_from = auto_from_at(&lp_g, "lp", PARAM_CUTOFF, BEAT_ZERO).unwrap_or(BEAT_ZERO);
    assert!(
        (lp_from - LOWPASS_DEFAULT_CUTOFF_HZ).abs() < CUTOFF_COMPARE_TOLERANCE_HZ,
        "Expected LowPass() default cutoff from=1000.0, got {lp_from}"
    );
    let lp_ec = dense_centroid_hz(&lp_l, EARLY_WIN_START_SECS, EARLY_WIN_END_SECS);
    let lp_lc = dense_centroid_hz(&lp_l, LATE_WIN_START_SECS, LATE_WIN_END_SECS);
    assert!(
        lp_ec > lp_lc + LOWPASS_FALL_MIN_HZ,
        "Expected LowPass() cutoff -> 250hz to sweep DOWN: early={lp_ec:.1} Hz, late={lp_lc:.1} Hz"
    );
}

#[test]
fn r9_f05_multipad_drum_tom_isolation_and_clap_cowbell_rim_tone_sweeps() {
    let tom_base = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n\
            drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.tom_1 [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.tom [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
        }\n";
    let tom_p6 = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n\
            drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.tom_1 [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.tom [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
            drums.tom.pitch = +6st\n\
        }\n";
    let tom_m6 = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n\
            drums.kick [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.tom_1 [X _ _ _  _ _ _ _  _ _ _ _  X _ _ _]\n\
            drums.tom [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
            drums.tom.pitch = -6st\n\
        }\n";
    let (tbl, tbr, _) = compile_clean_and_render_stereo(tom_base, ONE_BAR_SECS);
    let (thl, thr, _) = compile_clean_and_render_stereo(tom_p6, ONE_BAR_SECS);
    let (tll, tlr, _) = compile_clean_and_render_stereo(tom_m6, ONE_BAR_SECS);
    let tom_bleed = stereo_window_max_diff(
        &thl,
        &thr,
        &tbl,
        &tbr,
        SIB_BEAT1_START_SECS,
        SIB_BEAT1_END_SECS,
    )
    .max(stereo_window_max_diff(
        &tll,
        &tlr,
        &tbl,
        &tbr,
        SIB_BEAT1_START_SECS,
        SIB_BEAT1_END_SECS,
    ));
    assert!(
        tom_bleed < SIB_BLEED_MAX,
        "drums.tom.pitch = +/-6st bled onto drums.tom_1: {tom_bleed}"
    );
    let cp = dense_centroid_hz(&thl, VOICE_ASSIGN_START_SECS, TOM_CENTROID_END_SECS);
    let cm = dense_centroid_hz(&tll, VOICE_ASSIGN_START_SECS, TOM_CENTROID_END_SECS);
    assert!(cp > cm + TOM_PITCH_SHIFT_MIN_HZ);

    assert_tom_ramps_and_tone_sweeps();
}

fn assert_tom_ramps_and_tone_sweeps() {
    let solo_kt1 = "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n\
        #s 1bar {\n\
            drums.kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            drums.tom_1 [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
        }\n";
    let (ktl, ktr, _) = compile_clean_and_render_stereo(solo_kt1, ONE_BAR_SECS);
    for ramp_stmt in [
        "drums.tom.pitch -8st -> +8st",
        "drums.tom.decay 40ms -> 950ms",
    ] {
        let solo_r = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n#s 1bar {{\n\
                drums.kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
                drums.tom_1 [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
                {ramp_stmt}\n}}\n"
        );
        let (sl, sr, _) = compile_clean_and_render_stereo(&solo_r, ONE_BAR_SECS);
        let bleed = stereo_window_max_diff(&sl, &sr, &ktl, &ktr, 0.0, ONE_BAR_SECS);
        assert!(
            bleed < SIB_BLEED_MAX,
            "`{ramp_stmt}` bled onto drums.tom_1: {bleed}"
        );
    }

    for voice in ["clap", "rim", "cowbell"] {
        let hi_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n#s 1bar {{\n\
                drums.{voice} [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
                drums.{voice}.tone = 0.92\n}}\n"
        );
        let lo_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n#s 1bar {{\n\
                drums.{voice} [_ _ _ _  X _ _ _  X _ _ _  _ _ _ _]\n\
                drums.{voice}.tone = 0.08\n}}\n"
        );
        let flat_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n#s 1bar {{\n\
                drums.{voice} [_ X _ _  _ _ _ _  _ _ X _  _ _ _ _]\n}}\n"
        );
        let ramp_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ndrums = Drum()\n#s 1bar {{\n\
                drums.{voice} [_ X _ _  _ _ _ _  _ _ X _  _ _ _ _]\n\
                drums.{voice}.tone 0.05 -> 0.95\n}}\n"
        );
        let (hl, hr, _) = compile_clean_and_render_stereo(&hi_src, ONE_BAR_SECS);
        let (ll, lr, _) = compile_clean_and_render_stereo(&lo_src, ONE_BAR_SECS);
        let (fl, fr, _) = compile_clean_and_render_stereo(&flat_src, ONE_BAR_SECS);
        let (rl, rr, _) = compile_clean_and_render_stereo(&ramp_src, ONE_BAR_SECS);
        let eq_diff = stereo_window_max_diff(
            &hl,
            &hr,
            &ll,
            &lr,
            VOICE_ASSIGN_START_SECS,
            VOICE_ASSIGN_END_SECS,
        );
        let ramp_diff = stereo_window_max_diff(
            &rl,
            &rr,
            &fl,
            &fr,
            VOICE_RAMP_START_SECS,
            VOICE_RAMP_END_SECS,
        );
        assert!(
            eq_diff > TONE_SWEEP_MIN_DIFF && ramp_diff > TONE_SWEEP_MIN_DIFF,
            "`drums.{voice}.tone` failed to audibly shape output: eq_diff={eq_diff}, ramp_diff={ramp_diff}"
        );
    }
}

#[test]
fn r9_p2_02_sampler_step_lock_pitch_baseline_restore_and_section_fm_index_additive() {
    let scratch_dir = tempfile::tempdir().expect("create scratch wav tempdir");
    let scratch_path = scratch_dir.path().join(SCRATCH_SAMPLER_WAV_FILE);
    let scratch_path_str = scratch_path.to_str().expect("UTF-8 scratch WAV path");
    write_test_sine_wav(scratch_path_str, C4_FREQ_HZ, SINE_WAV_DUR_SECS);
    let script_path = scratch_path_str.replace('\\', "/");
    let smp_script = format!(
        "bpm: 120\nmastering: #raw\nautomix: false\n\
         s = Sample(\"{script_path}\", pitch: +2st, release: 20ms)\n\
         s [C4(pitch: +7st) _ _ _  C4 _ _ _  _ _ _ _  _ _ _ _]\n"
    );
    let (smp_l, _, _) = compile_clean_and_render_stereo(&smp_script, LOCK_RENDER_SECS);
    scratch_dir
        .close()
        .unwrap_or_else(|err| panic!("Failed to clean up scratch WAV tempdir: {err}"));

    let pk1 = fundamental_peak_hz(
        &smp_l,
        STEP1_PEAK_START_SECS,
        STEP1_PEAK_END_SECS,
        PEAK_SCAN_MIN_HZ,
        PEAK_SCAN_MAX_HZ,
    );
    let pk2 = fundamental_peak_hz(
        &smp_l,
        STEP2_PEAK_START_SECS,
        STEP2_PEAK_END_SECS,
        PEAK_SCAN_MIN_HZ,
        PEAK_SCAN_MAX_HZ,
    );
    assert!(
        (pk1 - CONCERT_A4_HZ).abs() <= PITCH_PEAK_TOLERANCE_HZ
            && (pk2 - D4_PLUS_2ST_HZ).abs() <= PITCH_PEAK_TOLERANCE_HZ,
        "Expected Sample(pitch: +2st) step1~440Hz and step2~293.7Hz, got ({pk1:.1} Hz, {pk2:.1} Hz)"
    );

    let fm_ref_src = "bpm: 120\nmastering: #raw\nautomix: false\n\
        f = Fm(algo: #additive, index: 3.0)\n\
        #s 1bar {\n    f [C3 _ _ _]\n}\n";
    let fm_sec_src = "bpm: 120\nmastering: #raw\nautomix: false\n\
        f = Fm(algo: #cascade)\n\
        #s1 1bar {\n    f [C3 _ _ _]\n}\n\
        #s2 1bar {\n    f [C3 _ _ _]\n    f.index = 3.0\n    f.algo = #additive\n}\n\
        song {\n    #s1\n    #s2\n}\n";
    let (fm_ref_l, _, _) = compile_clean_and_render_stereo(fm_ref_src, HALF_SEC);
    let (fm_sec_l, _, _) = compile_clean_and_render_stereo(fm_sec_src, TWO_BAR_SECS);
    let fm_diff = max_abs_diff(
        window_slice(&fm_sec_l, ONE_BAR_SECS, ONE_BAR_SECS + FM_CMP_WIN_SECS),
        window_slice(&fm_ref_l, 0.0, FM_CMP_WIN_SECS),
    );
    assert!(
        fm_diff < FM_PARITY_TOLERANCE,
        "Fm(algo: #cascade) + #s2 {{ f.index = 3.0; f.algo = #additive }} diverged from Fm(algo: #additive, index: 3.0): maxDiff={fm_diff}"
    );
}
