//! `ML.70c` Round-6 Gate R integration tests covering `R6-F01` through `R6-F04`:
//! - `R6-F01`: `#section` parameter ramps starting with signed `-` or `+` literals (`-24db -> 0db`,
//!   `-24db -> -6db`, `-6st -> +6st`, `+6st -> -6st`, `0st -> +6st`, and multi-stage sweeps)
//!   schedule `automate` events and audibly ramp gain and drum pitch in opposite directions.
//! - `R6-F02`: `Drum` semitone and cent pitch offsets in `#section` assignments (`cb.pitch = ...`)
//!   and per-step parameter locks (`X(pitch: ...)`) preserve neutral `0st == 0.5` and monotonic
//!   `-12st ..= +12st` pitch ordering while keeping normalized `0.0..=1.0` and `Hz` semantics.
//! - `R6-F03`: Strict diagnostics reject unknown `#tag`s on `#section` & top-level `ParamEnum`
//!   member assignments, non-index-0 / numeric positional `#tag` arguments, and unknown `.method()`
//!   calls inside unused musical `fn` definitions, with `0` false positives on valid inputs.
//! - `R6-F04`: `Exciter`, `Comb`, `ChordResonator`, `FrequencyShifter`, `DjDeck`, `ModalSynth`,
//!   `TruePeakMeter`, and `ModEffect` recover cleanly to `0` non-finite samples after `1` block of
//!   `[NaN, +Inf, -Inf, subnormal]` poison followed by `64` clean audio blocks.

use audio_engine::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataType, DataValue, GraphNode, ProcessContext},
    modules::ModuleRegistry,
};
use tonalang::{
    compile,
    runtime::AudioRuntime,
    types::constants::{SEVERITY_ERROR, SEVERITY_WARNING},
};

const TEST_SAMPLE_RATE: f32 = 48_000.0;
const BLOCK_FRAMES: usize = 128;
const STEREO_CHANNELS: usize = 2;
const RECOVERY_BLOCKS: usize = 64;
const LAST_RECOVERY_BLOCK: usize = RECOVERY_BLOCKS - 1;
const SINE_PHASE_STEP: f32 = 0.13;
const SINE_AMP: f32 = 0.5;
const SUBNORMAL_BITS: u32 = 1;
const POISON_CYCLE: usize = 4;
const MIDI_CHANNEL_ZERO: u8 = 0;
const MIDI_MIDDLE_C: u8 = 60;
const MIDI_TEST_VELOCITY: f32 = 0.85;
const MIDI_SAMPLE_ZERO: u32 = 0;

const AUDIBLE_DIFF_MIN: f32 = 0.05;
const BIT_EXACT_TOLERANCE: f32 = 1.0e-5;
const CENTROID_STEP_MARGIN_HZ: f64 = 30.0;
const CENTROID_HALF_SPAN_MARGIN_HZ: f64 = 20.0;
const CENTROID_BIN_STEP_HZ: f64 = 25.0;
const CENTROID_MAX_BINS: usize = 320;
const CENTROID_NYQUIST_RATIO: f64 = 0.45;
const HANN_HALF: f64 = 0.5;
const GOERTZEL_NORM_SCALE: f64 = 0.25;
const DENOM_FLOOR: f64 = 1.0e-18;

const ONE_BAR_RENDER_SECS: f32 = 2.0;
const TWO_BAR_RENDER_SECS: f32 = 4.0;
const SHORT_HIT_RENDER_SECS: f32 = 0.35;
const HIT_WINDOW_SECS: f32 = 0.25;
const HIT3_START_SECS: f32 = 1.50;
const HIT3_END_SECS: f32 = 1.75;
const EARLY_GAIN_START_SECS: f32 = 0.02;
const EARLY_GAIN_END_SECS: f32 = 0.22;
const LATE_GAIN_START_SECS: f32 = 1.60;
const LATE_GAIN_END_SECS: f32 = 1.85;
const CHAIN_MID_START_SECS: f32 = 1.85;
const CHAIN_MID_END_SECS: f32 = 2.10;
const CHAIN_END_START_SECS: f32 = 3.65;
const CHAIN_END_END_SECS: f32 = 3.90;
const GAIN_SWELL_RATIO_MIN: f32 = 3.0;
const CHAIN_PEAK_VS_START_MIN: f32 = 2.5;
const CHAIN_PEAK_VS_END_MIN: f32 = 1.4;

#[must_use]
fn render_pcm_and_automate_count(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>, usize) {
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
    let auto_count = graph
        .events
        .iter()
        .filter(|e| e.event_type == "automate")
        .count();
    let mut runtime = AudioRuntime::new(TEST_SAMPLE_RATE);
    runtime.load_graph(graph, false);
    let (left, right) = runtime.render_offline(duration_secs);
    (left, right, auto_count)
}

#[must_use]
fn slice_rms(samples: &[f32], start_sec: f32, end_sec: f32) -> f32 {
    let start = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let end = ((end_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    if end <= start {
        return 0.0;
    }
    let sum_sq: f64 = samples[start..end]
        .iter()
        .map(|&v| f64::from(v) * f64::from(v))
        .sum();
    (sum_sq / ((end - start) as f64)).sqrt() as f32
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

#[must_use]
fn goertzel_mag(signal: &[f32], freq_hz: f64, sample_rate: f64) -> f64 {
    let n = signal.len().max(STEREO_CHANNELS) as f64;
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (idx, &sample) in signal.iter().enumerate() {
        let win = HANN_HALF * (1.0 - (core::f64::consts::TAU * (idx as f64) / (n - 1.0)).cos());
        let ang = core::f64::consts::TAU * freq_hz * (idx as f64) / sample_rate;
        re += f64::from(sample) * win * ang.cos();
        im -= f64::from(sample) * win * ang.sin();
    }
    (re.hypot(im) / (n * GOERTZEL_NORM_SCALE)).max(DENOM_FLOOR)
}

#[must_use]
fn spectral_centroid_hz(signal: &[f32], start_sec: f32, end_sec: f32) -> f64 {
    let sr = f64::from(TEST_SAMPLE_RATE);
    let s = ((start_sec * TEST_SAMPLE_RATE) as usize).min(signal.len());
    let e = ((end_sec * TEST_SAMPLE_RATE) as usize).min(signal.len());
    let window = &signal[s..e];
    let mut weighted_sum = 0.0_f64;
    let mut power_sum = DENOM_FLOOR;
    for bin in 1..=CENTROID_MAX_BINS {
        let hz = (bin as f64) * CENTROID_BIN_STEP_HZ;
        if hz >= sr * CENTROID_NYQUIST_RATIO {
            break;
        }
        let mag = goertzel_mag(window, hz, sr);
        let power = mag * mag;
        weighted_sum += hz * power;
        power_sum += power;
    }
    weighted_sum / power_sum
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

fn build_audio_and_midi_batch(
    node: &dyn GraphNode,
    audio_samples: &[f32],
    midi_events: &[TimedMidiEvent],
    pool: &mut AudioBufferPool,
) -> DataBatch {
    let def = node.definition();
    let mut batch = DataBatch::default();
    for port in &def.inputs {
        let is_audio_stream = port.data_types.contains(&DataType::Audio)
            && (!port.data_types.contains(&DataType::Control)
                || port.name == "in"
                || port.name.starts_with("in_")
                || port.name == "sidechain"
                || port.name == "carrier"
                || port.name == "modulator");
        if is_audio_stream {
            let mut buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
            for (idx, slot) in buf.as_raw_mut().iter_mut().enumerate() {
                *slot = audio_samples[idx % audio_samples.len()];
            }
            batch.push(DataValue::Audio(buf));
        } else if port.data_types.contains(&DataType::Midi) && !midi_events.is_empty() {
            let mut mb = pool.get_midi_buffer();
            mb.as_vec_mut().extend_from_slice(midi_events);
            batch.push(DataValue::Midi(mb));
        } else {
            batch.push(DataValue::None);
        }
    }
    batch
}

#[must_use]
fn drain_audio_outputs(
    out: &mut DataBatch,
    node: &dyn GraphNode,
    pool: &mut AudioBufferPool,
) -> Vec<f32> {
    let mut collected = Vec::new();
    let def = node.definition();
    for (idx, port) in def.outputs.iter().enumerate() {
        if port.data_types.contains(&DataType::Audio)
            && let Some(buf) = out.take_audio(idx, pool)
        {
            collected.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
    }
    collected
}

#[test]
fn r6_f01_signed_section_ramps_schedule_automation_and_drum_semitones() {
    let gain_up = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw()\n#s 1bar {\n    x [C3:16]\n    x.gain -24db -> 0db over 1bar\n}\n";
    let gain_dn = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw()\n#s 1bar {\n    x [C3:16]\n    x.gain 0db -> -24db over 1bar\n}\n";
    let (gu_l, _, gu_auto) = render_pcm_and_automate_count(gain_up, ONE_BAR_RENDER_SECS);
    let (gd_l, _, gd_auto) = render_pcm_and_automate_count(gain_dn, ONE_BAR_RENDER_SECS);
    let early_rms = slice_rms(&gu_l, EARLY_GAIN_START_SECS, EARLY_GAIN_END_SECS);
    let late_rms = slice_rms(&gu_l, LATE_GAIN_START_SECS, LATE_GAIN_END_SECS);
    assert!(
        gu_auto > 0
            && gd_auto > 0
            && late_rms > early_rms * GAIN_SWELL_RATIO_MIN
            && max_abs_diff(&gu_l, &gd_l) > AUDIBLE_DIFF_MIN,
        "R6-F01: `x.gain -24db -> 0db over 1bar` failed (auto={gu_auto}, early_rms={early_rms}, late_rms={late_rms})"
    );

    let comp_ramp = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw().compress(thresh: -12db, ratio: 4)\n#s 1bar {\n    x [C3:16]\n    x.compress.thresh -24db -> -6db over 1bar\n}\n";
    let (_, _, comp_auto) = render_pcm_and_automate_count(comp_ramp, ONE_BAR_RENDER_SECS);
    assert!(
        comp_auto > 0,
        "R6-F01: `x.compress.thresh -24db -> -6db over 1bar` scheduled 0 automate events"
    );

    let chain_3pt = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw()\n#s 2bars {\n    x [C3:32]\n    x.gain -24db -> 0db -> -12db over 2bars\n}\n";
    let (ch_l, _, ch_auto) = render_pcm_and_automate_count(chain_3pt, TWO_BAR_RENDER_SECS);
    let ch_start = slice_rms(&ch_l, EARLY_GAIN_START_SECS, EARLY_GAIN_END_SECS);
    let ch_mid = slice_rms(&ch_l, CHAIN_MID_START_SECS, CHAIN_MID_END_SECS);
    let ch_end = slice_rms(&ch_l, CHAIN_END_START_SECS, CHAIN_END_END_SECS);
    assert!(
        ch_auto >= STEREO_CHANNELS
            && ch_mid > ch_start * CHAIN_PEAK_VS_START_MIN
            && ch_mid > ch_end * CHAIN_PEAK_VS_END_MIN,
        "R6-F01: 3-point ramp `-24db -> 0db -> -12db over 2bars` failed (auto={ch_auto}, start={ch_start}, mid={ch_mid}, end={ch_end})"
    );

    let pitch_up = "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#cowbell)\n#s 1bar {\n    k [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    k.pitch -6st -> +6st over 1bar\n}\n";
    let pitch_dn = "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#cowbell)\n#s 1bar {\n    k [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    k.pitch +6st -> -6st over 1bar\n}\n";
    let pitch_zero_up = "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#cowbell)\n#s 1bar {\n    k [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    k.pitch 0st -> +6st over 1bar\n}\n";
    let (pu_l, _, pu_auto) = render_pcm_and_automate_count(pitch_up, ONE_BAR_RENDER_SECS);
    let (pd_l, _, pd_auto) = render_pcm_and_automate_count(pitch_dn, ONE_BAR_RENDER_SECS);
    let (pz_l, _, pz_auto) = render_pcm_and_automate_count(pitch_zero_up, ONE_BAR_RENDER_SECS);
    let up_c0 = spectral_centroid_hz(&pu_l, 0.0, HIT_WINDOW_SECS);
    let up_c3 = spectral_centroid_hz(&pu_l, HIT3_START_SECS, HIT3_END_SECS);
    let dn_c0 = spectral_centroid_hz(&pd_l, 0.0, HIT_WINDOW_SECS);
    let dn_c3 = spectral_centroid_hz(&pd_l, HIT3_START_SECS, HIT3_END_SECS);
    let z_c0 = spectral_centroid_hz(&pz_l, 0.0, HIT_WINDOW_SECS);
    let z_c3 = spectral_centroid_hz(&pz_l, HIT3_START_SECS, HIT3_END_SECS);
    assert!(
        pu_auto > 0
            && pd_auto > 0
            && pz_auto > 0
            && max_abs_diff(&pu_l, &pd_l) > AUDIBLE_DIFF_MIN
            && up_c3 > up_c0 + CENTROID_STEP_MARGIN_HZ
            && dn_c0 > dn_c3 + CENTROID_STEP_MARGIN_HZ
            && z_c0 > up_c0 + CENTROID_HALF_SPAN_MARGIN_HZ
            && z_c3 > z_c0 + CENTROID_HALF_SPAN_MARGIN_HZ,
        "R6-F01: Drum signed pitch ramps failed: up=({up_c0:.1}->{up_c3:.1}), dn=({dn_c0:.1}->{dn_c3:.1}), 0st_up=({z_c0:.1}->{z_c3:.1})"
    );
}

#[test]
fn r6_f02_drum_semitone_and_cent_section_assignments_and_step_locks() {
    let k_def = "bpm: 120\nmastering: #raw\nautomix: false\nkick = Drum(#kick)\n#s 1bar {\n    kick [X _ _ _]\n}\n";
    let k_0st = "bpm: 120\nmastering: #raw\nautomix: false\nkick = Drum(#kick)\n#s 1bar {\n    kick [X _ _ _]\n    kick.pitch = 0st\n}\n";
    let k_m12 = "bpm: 120\nmastering: #raw\nautomix: false\nkick = Drum(#kick)\n#s 1bar {\n    kick [X _ _ _]\n    kick.pitch = -12st\n}\n";
    let (kd_l, _, _) = render_pcm_and_automate_count(k_def, SHORT_HIT_RENDER_SECS);
    let (k0_l, _, _) = render_pcm_and_automate_count(k_0st, SHORT_HIT_RENDER_SECS);
    let (km_l, _, _) = render_pcm_and_automate_count(k_m12, SHORT_HIT_RENDER_SECS);
    assert!(
        max_abs_diff(&k0_l, &kd_l) < BIT_EXACT_TOLERANCE
            && max_abs_diff(&k0_l, &km_l) > AUDIBLE_DIFF_MIN,
        "R6-F02: `#section kick.pitch = 0st` collapsed to `-12st` instead of matching default `0st`"
    );

    let tom_def = "bpm: 120\nmastering: #raw\nautomix: false\nt = Drum(#tom)\nt [X _ _ _]\n";
    let tom_0st =
        "bpm: 120\nmastering: #raw\nautomix: false\nt = Drum(#tom)\nt [X(pitch: 0st) _ _ _]\n";
    let tom_m12 =
        "bpm: 120\nmastering: #raw\nautomix: false\nt = Drum(#tom)\nt [X(pitch: -12st) _ _ _]\n";
    let (td_l, _, _) = render_pcm_and_automate_count(tom_def, SHORT_HIT_RENDER_SECS);
    let (t0_l, _, _) = render_pcm_and_automate_count(tom_0st, SHORT_HIT_RENDER_SECS);
    let (tm_l, _, _) = render_pcm_and_automate_count(tom_m12, SHORT_HIT_RENDER_SECS);
    assert!(
        max_abs_diff(&t0_l, &td_l) < BIT_EXACT_TOLERANCE
            && max_abs_diff(&t0_l, &tm_l) > AUDIBLE_DIFF_MIN,
        "R6-F02: `Drum(#tom)` `X(pitch: 0st)` must preserve pad baseline pitch"
    );

    let steps = [
        "-12st", "-2st", "0st", "+50cents", "+1st", "+2st", "+7st", "+12st",
    ];
    let mut prev_sec_centroid = 0.0_f64;
    let mut prev_lock_centroid = 0.0_f64;
    for lit in steps {
        let sec_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ncb = Drum(#cowbell)\n#s 1bar {{\n    cb [X _ _ _]\n    cb.pitch = {lit}\n}}\n"
        );
        let lock_src = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ncb = Drum(#cowbell)\ncb [X(pitch: {lit}) _ _ _]\n"
        );
        let (sec_l, _, _) = render_pcm_and_automate_count(&sec_src, SHORT_HIT_RENDER_SECS);
        let (lock_l, _, _) = render_pcm_and_automate_count(&lock_src, SHORT_HIT_RENDER_SECS);
        let sec_c = spectral_centroid_hz(&sec_l, 0.0, HIT_WINDOW_SECS);
        let lock_c = spectral_centroid_hz(&lock_l, 0.0, HIT_WINDOW_SECS);
        assert!(
            sec_c > prev_sec_centroid,
            "R6-F02: `#section cb.pitch = {lit}` non-monotonic centroid {sec_c:.2} <= {prev_sec_centroid:.2}"
        );
        assert!(
            lock_c > prev_lock_centroid,
            "R6-F02: Step lock `cb [X(pitch: {lit})]` non-monotonic centroid {lock_c:.2} <= {prev_lock_centroid:.2}"
        );
        prev_sec_centroid = sec_c;
        prev_lock_centroid = lock_c;
    }

    for (norm_lit, st_equiv) in [("0.0", "-12st"), ("0.5", "0st"), ("1.0", "+12st")] {
        let s_norm = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ncb = Drum(#cowbell)\ncb [X(pitch: {norm_lit}) _ _ _]\n"
        );
        let s_st = format!(
            "bpm: 120\nmastering: #raw\nautomix: false\ncb = Drum(#cowbell)\ncb [X(pitch: {st_equiv}) _ _ _]\n"
        );
        let (nl, _, _) = render_pcm_and_automate_count(&s_norm, SHORT_HIT_RENDER_SECS);
        let (sl, _, _) = render_pcm_and_automate_count(&s_st, SHORT_HIT_RENDER_SECS);
        assert!(
            max_abs_diff(&nl, &sl) < BIT_EXACT_TOLERANCE,
            "R6-F02: Unitless `X(pitch: {norm_lit})` diverged from `{st_equiv}`"
        );
    }

    let ctor_hz = "bpm: 120\nmastering: #raw\nautomix: false\ncb = Drum(#cowbell, pitch: 800hz)\ncb [X _ _ _]\n";
    let sec_hz = "bpm: 120\nmastering: #raw\nautomix: false\ncb = Drum(#cowbell)\n#s 1bar {\n    cb [X _ _ _]\n    cb.pitch = 800hz\n}\n";
    let lock_hz = "bpm: 120\nmastering: #raw\nautomix: false\ncb = Drum(#cowbell)\ncb [X(pitch: 800hz) _ _ _]\n";
    let (ch_l, _, _) = render_pcm_and_automate_count(ctor_hz, SHORT_HIT_RENDER_SECS);
    let (sh_l, _, _) = render_pcm_and_automate_count(sec_hz, SHORT_HIT_RENDER_SECS);
    let (lh_l, _, _) = render_pcm_and_automate_count(lock_hz, SHORT_HIT_RENDER_SECS);
    assert!(
        max_abs_diff(&ch_l, &sh_l) < BIT_EXACT_TOLERANCE
            && max_abs_diff(&ch_l, &lh_l) < BIT_EXACT_TOLERANCE,
        "R6-F02: Hz pitch (`800hz`) must match across Drum constructor, `#section` assignment, and `X(pitch: 800hz)`"
    );
}

#[test]
fn r6_f03_strict_diagnostics_section_enum_tags_positional_tags_and_fn_methods() {
    let bad_cases = [
        (
            "sec_fm_algo",
            "bpm: 120\nf = Fm()\n#s 4bars {\n    f [C3 _ _ _]\n    f.algo = #bogus_enum_xyz\n}\n",
        ),
        (
            "top_fm_algo",
            "bpm: 120\nf = Fm()\nf.algo = #bogus_enum_xyz\nf [C3 _ _ _]\n",
        ),
        (
            "sec_reverb_mode",
            "bpm: 120\nx = Saw().reverb()\n#s 4bars {\n    x [C3 _ _ _]\n    x.reverb.mode = #bogus_enum_xyz\n}\n",
        ),
        (
            "sec_poly_waveform",
            "bpm: 120\np = PolySynth()\n#s 4bars {\n    p [C3 _ _ _]\n    p.waveform = #bogus\n}\n",
        ),
        (
            "sec_poly_filter_type",
            "bpm: 120\np = PolySynth()\n#s 4bars {\n    p [C3 _ _ _]\n    p.filter_type = #bogus\n}\n",
        ),
        (
            "sec_warp_mode",
            "bpm: 120\nw = Warp()\n#s 4bars {\n    w -> out\n    w.warp_mode = #bogus\n}\n",
        ),
        (
            "pos_envelope_curve",
            "bpm: 120\ne = Envelope(10ms, 100ms, 0.7, 200ms, #bogus_curve)\ne -> out\n",
        ),
        (
            "pos_zdf_filter",
            "bpm: 120\nx = Saw().zdf_filter(800hz, 0.5, #bogus_zdf)\nx [C3 _ _ _]\n",
        ),
        (
            "pos_ladder_filter",
            "bpm: 120\nx = Saw().ladder_filter(800hz, 0.5, 1.0, #bogus_lad)\nx [C3 _ _ _]\n",
        ),
        (
            "pos_warp",
            "bpm: 120\nx = Saw().warp(1.0, 0.0, #bogus_warp)\nx [C3 _ _ _]\n",
        ),
        (
            "pos_multiband_numeric",
            "bpm: 120\nx = Saw().multiband(#bogus_mb)\nx [C3 _ _ _]\n",
        ),
        (
            "unused_fn_bogus_method",
            "bpm: 120\nfn bad(t) {\n    t.completely_bogus_fx(drive: 0.5)\n}\nk = Drum(#kick)\nk [X _ _ _]\n",
        ),
    ];
    for (label, src) in bad_cases {
        assert_strict_error(label, src);
    }

    assert_zero_diags(
        "valid_section_tags_positional_tags_and_fn_methods",
        "bpm: 120\n\
         f = Fm()\n\
         p = PolySynth()\n\
         x = Saw().reverb()\n\
         o = Osc(#saw, 220hz)\n\
         k = Drum(#kick)\n\
         l = Lfo(#sine, 2hz)\n\
         fn ok(t) {\n\
             t.lpf(cutoff: 800hz).reverb(mix: 0.2)\n\
         }\n\
         #s 4bars {\n\
             f [C3 _ _ _]\n\
             p [C3 _ _ _]\n\
             x [C3 _ _ _]\n\
             k [X _ _ _]\n\
             o -> out\n\
             l * 100hz -> x.cutoff\n\
             f.algo = #bell\n\
             x.reverb.mode = #plate\n\
             p.waveform = #saw\n\
             p.filter_type = #ladder24\n\
         }\n",
    );
}

#[test]
fn r6_f04_all_8_non_ml74_modules_recover_from_nan_and_inf_inputs() {
    set_allow_pool_expansion(true);
    let reg = ModuleRegistry::default();
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(TEST_SAMPLE_RATE, STEREO_CHANNELS, 0);
    ctx.channels = STEREO_CHANNELS;

    let mut poison = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
    for (idx, sample) in poison.iter_mut().enumerate() {
        *sample = match idx % POISON_CYCLE {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            _ => f32::from_bits(SUBNORMAL_BITS),
        };
    }
    let midi_on = [TimedMidiEvent {
        timing: MIDI_SAMPLE_ZERO,
        event: MidiEvent::NoteOn {
            channel: MIDI_CHANNEL_ZERO,
            note: MIDI_MIDDLE_C,
            velocity: MIDI_TEST_VELOCITY,
        },
    }];

    let target_modules = [
        "Exciter",
        "Comb",
        "ChordResonator",
        "FrequencyShifter",
        "DjDeck",
        "ModalSynth",
        "TruePeakMeter",
        "ModEffect",
    ];

    for mod_name in target_modules {
        let Some(mut node) = reg.create_node(mod_name) else {
            panic!("Missing registered module '{mod_name}'");
        };
        node.activate(f64::from(TEST_SAMPLE_RATE), BLOCK_FRAMES);
        node.reset();

        let pb = build_audio_and_midi_batch(node.as_ref(), &poison, &midi_on, &mut pool);
        let pout = node.process_buffer(pb, BLOCK_FRAMES, &mut pool, &ctx);
        pool.return_data_batch(pout);

        let mut block64_non_finite = 0_usize;
        for blk in 0..RECOVERY_BLOCKS {
            let mut clean = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
            for (idx, slot) in clean.iter_mut().enumerate() {
                *slot = (((blk * BLOCK_FRAMES + idx) as f32) * SINE_PHASE_STEP).sin() * SINE_AMP;
            }
            let midi = if blk == 0 { &midi_on[..] } else { &[] };
            let cb = build_audio_and_midi_batch(node.as_ref(), &clean, midi, &mut pool);
            let mut cout = node.process_buffer(cb, BLOCK_FRAMES, &mut pool, &ctx);
            let samples = drain_audio_outputs(&mut cout, node.as_ref(), &mut pool);
            pool.return_data_batch(cout);
            if blk == LAST_RECOVERY_BLOCK {
                block64_non_finite = samples.iter().filter(|x| !x.is_finite()).count();
            }
        }
        assert_eq!(
            block64_non_finite, 0,
            "R6-F04: {mod_name} emitted {block64_non_finite} non-finite output samples at clean block 64"
        );
    }
}
