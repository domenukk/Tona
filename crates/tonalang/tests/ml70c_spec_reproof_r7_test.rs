//! `ML.70c` Round-7 Gate R regression tests covering `R7-F01` through `R7-F05`
//! plus `R7-P2-01` and `R7-P2-02`:
//! - `R7-F01` & `R7-P2-01`: Over-less `#section` ramps starting with signed `-` or `+` values
//!   (`x.gain -24db -> 0db`, `k.pitch -6st -> +6st`, `x.pan -0.8 -> +0.8`,
//!   `x.eq.low -12db -> +12db`, `x.compress.thresh -30db -> -3db`, and 4-point chains) schedule
//!   `automate` events, `#lin` / `#exp` / `#step` shape dB ramps distinctly, and modulation cables
//!   (`kick.env(release: 90ms) * -400hz -> lead.cutoff`) remain `PipeStatement`s.
//! - `R7-F02`: `PolySynth` (`Saw`) semitone & cent `pitch` offsets in constructors, `#section`
//!   assignments, `#section` ramps, and step locks (`C4(pitch: 0st / -2st / +50cents / +2st / +7st)`)
//!   scale frequency via `2^(st / 12)`.
//! - `R7-F03`: First-section (`offset == 0.0`) parameter & `#tag` assignments emit `automate` snap
//!   events so `song { #s1; #s2; #s1 }` restores `#s1` at bar 3 and `song { #s2 }` is unpolluted.
//! - `R7-F04` & `R7-P2-02`: `ModMap`, `MacroRack`, `Subharmonic`, `VoiceCombiner`, and hybrid
//!   control-port smoothers survive `NaN`/`±Inf` without panicking, hanging, or poisoning output.
//! - `R7-F05`: Strict diagnostics reject unknown `#tag`s in `#section` arrow sweeps and unknown
//!   `.method()` chains in unused musical `fn` `return` / local-binding bodies.

use std::{sync::mpsc, thread, time::Duration};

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
const MONO_CHANNELS: usize = 1;
const RECOVERY_BLOCKS: usize = 64;
const LAST_RECOVERY_BLOCK: usize = RECOVERY_BLOCKS - 1;
const WARMUP_BLOCKS: usize = 2;
const NODE_TIMEOUT_MS: u64 = 250;
const MAX_NODE_ELAPSED_MS: u128 = 50;
const SINE_PHASE_STEP: f32 = 0.13;
const SINE_AMP: f32 = 0.45;
const SUBNORMAL_BITS: u32 = 1;
const POISON_CYCLE: usize = 4;
const EXTREME_FINITE_FREQ: f32 = 1.0e16;
const MIDI_CHANNEL_ZERO: u8 = 0;
const MIDI_MIDDLE_C: u8 = 60;
const MIDI_TEST_VELOCITY: f32 = 0.85;
const MIDI_SAMPLE_ZERO: u32 = 0;

const ONE_BAR_SECS: f32 = 2.0;
const THREE_BAR_SECS: f32 = 6.0;
const SHORT_NOTE_SECS: f32 = 0.40;
const NOTE_ANALYSIS_START_SECS: f32 = 0.03;
const NOTE_ANALYSIS_END_SECS: f32 = 0.33;
const EARLY_WIN_START_SECS: f32 = 0.03;
const EARLY_WIN_END_SECS: f32 = 0.25;
const MID_BAR_START_SECS: f32 = 0.90;
const MID_BAR_END_SECS: f32 = 1.10;
const LATE_WIN_START_SECS: f32 = 1.62;
const LATE_WIN_END_SECS: f32 = 1.88;
const HIT0_END_SECS: f32 = 0.25;
const HIT3_START_SECS: f32 = 1.50;
const HIT3_END_SECS: f32 = 1.75;
const BAR2_PEAK_START_SECS: f32 = 3.90;
const BAR2_PEAK_END_SECS: f32 = 4.10;
const BAR3_TAIL_START_SECS: f32 = 5.75;
const BAR3_TAIL_END_SECS: f32 = 5.95;
const SONG_BAR1_START_SECS: f32 = 0.0;
const SONG_BAR2_START_SECS: f32 = 2.0;
const SONG_BAR3_START_SECS: f32 = 4.0;
const SONG_CMP_WIN_SECS: f32 = 0.35;

const EXACT_PARITY_TOLERANCE: f32 = 1.0e-4;
const REVISIT_MATCH_MAX_DIFF: f32 = 0.05;
const REVISIT_CONTRAST_MIN_DIFF: f32 = 0.15;
const AUDIBLE_DIFF_MIN: f32 = 0.05;
const GAIN_SWELL_RATIO_MIN: f32 = 3.0;
const PAN_ASYMMETRY_MIN: f32 = 1.3;
const DEVICE_RAMP_RATIO_MIN: f32 = 1.15;
const CURVE_LIN_EXP_RATIO_MIN: f32 = 1.3;
const CURVE_EXP_STEP_RATIO_MIN: f32 = 1.1;
const MIN_FOUR_POINT_SEGMENTS: usize = 3;

const HANN_HALF: f64 = 0.5;
const GOERTZEL_NORM_SCALE: f64 = 0.25;
const DENOM_FLOOR: f64 = 1.0e-18;
const CENTROID_BIN_STEP_HZ: f64 = 12.5;
const CENTROID_MIN_BIN: usize = 2;
const CENTROID_MAX_BIN: usize = 640;
const CENTROID_MIN_RISE_HZ: f64 = 30.0;
const PEAK_SCAN_MIN_HZ: usize = 180;
const PEAK_SCAN_MAX_HZ: usize = 460;
const PEAK_FREQ_TOLERANCE_HZ: f64 = 2.5;
const CENTS_50_RATIO: f64 = 1.029_302_2;
const HALF_SEMITONE_MIN_GAP_HZ: f64 = 4.0;
const RAMP_MIN_PITCH_RISE_HZ: f64 = 25.0;

#[must_use]
fn render_and_count_automations(script: &str, duration_secs: f32) -> (Vec<f32>, Vec<f32>, usize) {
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
fn window_slice(samples: &[f32], start_sec: f32, len_sec: f32) -> &[f32] {
    let s = ((start_sec * TEST_SAMPLE_RATE) as usize).min(samples.len());
    let len = (len_sec * TEST_SAMPLE_RATE) as usize;
    let e = (s + len).min(samples.len());
    &samples[s..e]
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
fn dense_centroid_hz(signal: &[f32], start_sec: f32, end_sec: f32) -> f64 {
    let sr = f64::from(TEST_SAMPLE_RATE);
    let s = ((start_sec * TEST_SAMPLE_RATE) as usize).min(signal.len());
    let e = ((end_sec * TEST_SAMPLE_RATE) as usize).min(signal.len());
    let window = &signal[s..e];
    let mut num = 0.0_f64;
    let mut den = DENOM_FLOOR;
    for bin in CENTROID_MIN_BIN..=CENTROID_MAX_BIN {
        let hz = (bin as f64) * CENTROID_BIN_STEP_HZ;
        let mag = goertzel_mag(window, hz, sr);
        let power = mag * mag;
        num += hz * power;
        den += power;
    }
    num / den
}

#[must_use]
fn fundamental_peak_hz(signal: &[f32], start_sec: f32, end_sec: f32) -> f64 {
    let sr = f64::from(TEST_SAMPLE_RATE);
    let s = ((start_sec * TEST_SAMPLE_RATE) as usize).min(signal.len());
    let e = ((end_sec * TEST_SAMPLE_RATE) as usize).min(signal.len());
    let window = &signal[s..e];
    let mut best_hz = PEAK_SCAN_MIN_HZ as f64;
    let mut best_mag = 0.0_f64;
    for hz_int in PEAK_SCAN_MIN_HZ..=PEAK_SCAN_MAX_HZ {
        let hz = hz_int as f64;
        let mag = goertzel_mag(window, hz, sr);
        if mag > best_mag {
            best_mag = mag;
            best_hz = hz;
        }
    }
    best_hz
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

fn build_all_ports_batch(
    node: &dyn GraphNode,
    audio_samples: &[f32],
    midi_events: &[TimedMidiEvent],
    poison_control_buffers: bool,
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
        } else if poison_control_buffers && port.data_types.contains(&DataType::Audio) {
            let mut buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CHANNELS);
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
fn drain_all_outputs(
    out: &mut DataBatch,
    node: &dyn GraphNode,
    pool: &mut AudioBufferPool,
) -> Vec<f32> {
    let mut collected = Vec::new();
    let def = node.definition();
    for (idx, port) in def.outputs.iter().enumerate() {
        if (port.data_types.contains(&DataType::Audio)
            || port.data_types.contains(&DataType::Control))
            && let Some(buf) = out.take_audio(idx, pool)
        {
            collected.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        }
    }
    collected
}

fn exercise_module_nan_inf_safety(mod_name: &'static str) -> (usize, u128) {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let start = std::time::Instant::now();
        let local_reg = ModuleRegistry::default();
        let mut pool = AudioBufferPool::new();
        let mut ctx = ProcessContext::new(TEST_SAMPLE_RATE, STEREO_CHANNELS, 0);
        ctx.channels = STEREO_CHANNELS;
        let Some(mut node) = local_reg.create_node(mod_name) else {
            panic!("Missing registered module '{mod_name}'");
        };
        node.activate(f64::from(TEST_SAMPLE_RATE), BLOCK_FRAMES);
        node.reset();

        for _ in 0..WARMUP_BLOCKS {
            let warm = node.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            pool.return_data_batch(warm);
        }

        for param_name in local_reg.get_valid_parameters(mod_name) {
            for bad in [
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                EXTREME_FINITE_FREQ,
            ] {
                node.set_parameter(&param_name, DataValue::Control(bad));
                let ob = node.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
                pool.return_data_batch(ob);
            }
            if let Some(def) = local_reg.get_parameter_definition(mod_name, &param_name) {
                node.set_parameter(&param_name, DataValue::Control(def.default));
            }
        }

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
        let pb = build_all_ports_batch(node.as_ref(), &poison, &midi_on, true, &mut pool);
        let pout = node.process_buffer(pb, BLOCK_FRAMES, &mut pool, &ctx);
        pool.return_data_batch(pout);

        let mut last_non_finite = 0_usize;
        for blk in 0..RECOVERY_BLOCKS {
            let mut clean = vec![0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
            for (idx, slot) in clean.iter_mut().enumerate() {
                *slot = (((blk * BLOCK_FRAMES + idx) as f32) * SINE_PHASE_STEP).sin() * SINE_AMP;
            }
            let midi = if blk == 0 { &midi_on[..] } else { &[] };
            let cb = build_all_ports_batch(node.as_ref(), &clean, midi, false, &mut pool);
            let mut cout = node.process_buffer(cb, BLOCK_FRAMES, &mut pool, &ctx);
            let outs = drain_all_outputs(&mut cout, node.as_ref(), &mut pool);
            pool.return_data_batch(cout);
            if blk == LAST_RECOVERY_BLOCK {
                last_non_finite = outs.iter().filter(|x| !x.is_finite()).count();
            }
        }
        assert!(
            tx.send((last_non_finite, start.elapsed().as_millis()))
                .is_ok()
        );
    });
    rx.recv_timeout(Duration::from_millis(NODE_TIMEOUT_MS))
        .unwrap_or_else(|err| {
            panic!("R7-F04: {mod_name} hung (> {NODE_TIMEOUT_MS} ms) or panicked: {err}")
        })
}

#[test]
fn r7_f01_overless_signed_section_ramps_schedule_automation() {
    let gain_up = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw()\n#s 1bar {\n    x [C3:16]\n    x.gain -24db -> 0db\n}\n";
    let gain_dn = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw()\n#s 1bar {\n    x [C3:16]\n    x.gain 0db -> -24db\n}\n";
    let (gu_l, _, gu_auto) = render_and_count_automations(gain_up, ONE_BAR_SECS);
    let (gd_l, _, gd_auto) = render_and_count_automations(gain_dn, ONE_BAR_SECS);
    let gu_early = slice_rms(&gu_l, EARLY_WIN_START_SECS, EARLY_WIN_END_SECS);
    let gu_late = slice_rms(&gu_l, LATE_WIN_START_SECS, LATE_WIN_END_SECS);
    assert!(
        gu_auto > 0
            && gd_auto > 0
            && gu_late > gu_early * GAIN_SWELL_RATIO_MIN
            && max_abs_diff(&gu_l, &gd_l) > AUDIBLE_DIFF_MIN,
        "R7-F01: over-less `x.gain -24db -> 0db` failed (auto={gu_auto}, early={gu_early}, late={gu_late})"
    );

    let pitch_up = "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#cowbell)\n#s 1bar {\n    k [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    k.pitch -6st -> +6st\n}\n";
    let pitch_dn = "bpm: 120\nmastering: #raw\nautomix: false\nk = Drum(#cowbell)\n#s 1bar {\n    k [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    k.pitch +6st -> -6st\n}\n";
    let (pu_l, _, pu_auto) = render_and_count_automations(pitch_up, ONE_BAR_SECS);
    let (pd_l, _, pd_auto) = render_and_count_automations(pitch_dn, ONE_BAR_SECS);
    let c0 = dense_centroid_hz(&pu_l, 0.0, HIT0_END_SECS);
    let c3 = dense_centroid_hz(&pu_l, HIT3_START_SECS, HIT3_END_SECS);
    assert!(
        pu_auto > 0
            && pd_auto > 0
            && c3 > c0 + CENTROID_MIN_RISE_HZ
            && max_abs_diff(&pu_l, &pd_l) > AUDIBLE_DIFF_MIN,
        "R7-F01: over-less `k.pitch -6st -> +6st` failed (auto={pu_auto}/{pd_auto}, {c0:.1}->{c3:.1})"
    );

    let pan_ramp = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(spread: 0.0)\n#s 1bar {\n    x [C3:16]\n    x.pan -0.8 -> +0.8\n}\n";
    let (pl, pr, pan_auto) = render_and_count_automations(pan_ramp, ONE_BAR_SECS);
    let l_early = slice_rms(&pl, EARLY_WIN_START_SECS, EARLY_WIN_END_SECS);
    let r_early = slice_rms(&pr, EARLY_WIN_START_SECS, EARLY_WIN_END_SECS);
    let l_late = slice_rms(&pl, LATE_WIN_START_SECS, LATE_WIN_END_SECS);
    let r_late = slice_rms(&pr, LATE_WIN_START_SECS, LATE_WIN_END_SECS);
    assert!(
        pan_auto > 0
            && l_early > r_early * PAN_ASYMMETRY_MIN
            && r_late > l_late * PAN_ASYMMETRY_MIN,
        "R7-F01: over-less `x.pan -0.8 -> +0.8` failed (auto={pan_auto}, early={l_early}/{r_early}, late={l_late}/{r_late})"
    );

    for dev_src in [
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw().eq(low: 0db)\n#s 1bar {\n    x [C2:16]\n    x.eq.low -12db -> +12db\n}\n",
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw().compress(thresh: -18db, ratio: 8)\n#s 1bar {\n    x [C3:16]\n    x.compress.thresh -30db -> -3db\n}\n",
    ] {
        let (dl, _, d_auto) = render_and_count_automations(dev_src, ONE_BAR_SECS);
        let d_early = slice_rms(&dl, EARLY_WIN_START_SECS, EARLY_WIN_END_SECS);
        let d_late = slice_rms(&dl, LATE_WIN_START_SECS, LATE_WIN_END_SECS);
        assert!(
            d_auto > 0 && d_late > d_early * DEVICE_RAMP_RATIO_MIN,
            "R7-F01: over-less device ramp failed (auto={d_auto}, early={d_early}, late={d_late})"
        );
    }

    let chain_4pt = "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw()\n#s 3bars {\n    x [C3:48]\n    x.gain -24db -> -6db -> +3db -> -18db\n}\n";
    let (cl, _, c_auto) = render_and_count_automations(chain_4pt, THREE_BAR_SECS);
    let r_t0 = slice_rms(&cl, EARLY_WIN_START_SECS, EARLY_WIN_END_SECS);
    let r_t4 = slice_rms(&cl, BAR2_PEAK_START_SECS, BAR2_PEAK_END_SECS);
    let r_t6 = slice_rms(&cl, BAR3_TAIL_START_SECS, BAR3_TAIL_END_SECS);
    assert!(
        c_auto >= MIN_FOUR_POINT_SEGMENTS
            && r_t4 > r_t0 * GAIN_SWELL_RATIO_MIN
            && r_t4 > r_t6 * GAIN_SWELL_RATIO_MIN,
        "R7-F01: over-less 4-point ramp failed (auto={c_auto}, t0={r_t0}, t4={r_t4}, t6={r_t6})"
    );

    let (ll, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw()\n#s 1bar {\n    x [C3:16]\n    x.gain -24db -> 0db over 1bar #lin\n}\n",
        ONE_BAR_SECS,
    );
    let (el, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw()\n#s 1bar {\n    x [C3:16]\n    x.gain -24db -> 0db over 1bar #exp\n}\n",
        ONE_BAR_SECS,
    );
    let (sl, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw()\n#s 1bar {\n    x [C3:16]\n    x.gain -24db -> 0db over 1bar #step\n}\n",
        ONE_BAR_SECS,
    );
    let mid_lin = slice_rms(&ll, MID_BAR_START_SECS, MID_BAR_END_SECS);
    let mid_exp = slice_rms(&el, MID_BAR_START_SECS, MID_BAR_END_SECS);
    let mid_step = slice_rms(&sl, MID_BAR_START_SECS, MID_BAR_END_SECS);
    assert!(
        mid_lin > mid_exp * CURVE_LIN_EXP_RATIO_MIN
            && mid_exp > mid_step * CURVE_EXP_STEP_RATIO_MIN,
        "R7-P2-01: `#lin` vs `#exp` vs `#step` midpoint RMS failed ({mid_lin}, {mid_exp}, {mid_step})"
    );

    assert_zero_diags(
        "neg_mod_cable_pipe",
        "bpm: 120\nkick = Drum(#kick)\nlead = Saw()\nkick.env(release: 90ms) * -400hz -> lead.cutoff\n#s 1bar {\n    kick [X _ _ _]\n    lead [C3 _ E3 _]\n}\n",
    );
}

#[test]
fn r7_f02_polysynth_semitone_and_cent_pitch_offsets_in_ctor_section_and_locks() {
    let (ref_c4, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\nx [C4 _ _ _]\n",
        SHORT_NOTE_SECS,
    );
    let (ref_as3, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\nx [A#3 _ _ _]\n",
        SHORT_NOTE_SECS,
    );
    let (ref_cs4, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\nx [C#4 _ _ _]\n",
        SHORT_NOTE_SECS,
    );
    let (ref_d4, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\nx [D4 _ _ _]\n",
        SHORT_NOTE_SECS,
    );
    let (ref_g4, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\nx [G4 _ _ _]\n",
        SHORT_NOTE_SECS,
    );

    for zero_src in [
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0, pitch: 0st)\nx [C4 _ _ _]\n",
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\n#s 1bar {\n    x [C4 _ _ _]\n    x.pitch = 0st\n}\n",
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\nx [C4(pitch: 0st) _ _ _]\n",
    ] {
        let (p0, _, _) = render_and_count_automations(zero_src, SHORT_NOTE_SECS);
        assert!(
            max_abs_diff(&p0, &ref_c4) < EXACT_PARITY_TOLERANCE,
            "R7-F02: `0st` diverged from unshifted `C4`: maxDiff={}\n{zero_src}",
            max_abs_diff(&p0, &ref_c4)
        );
    }

    let (ctor_p2, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0, pitch: +2st)\nx [C4 _ _ _]\n",
        SHORT_NOTE_SECS,
    );
    let (sec_p2, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\n#s 1bar {\n    x [C4 _ _ _]\n    x.pitch = +2st\n}\n",
        SHORT_NOTE_SECS,
    );
    let (lock_p2, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\nx [C4(pitch: +2st) _ _ _]\n",
        SHORT_NOTE_SECS,
    );
    assert!(
        max_abs_diff(&ctor_p2, &sec_p2) < EXACT_PARITY_TOLERANCE
            && max_abs_diff(&ctor_p2, &lock_p2) < EXACT_PARITY_TOLERANCE,
        "R7-F02: `+2st` diverged across constructor, `#section`, and `C4(pitch: +2st)`"
    );

    let (lock_m2, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\nx [C4(pitch: -2st) _ _ _]\n",
        SHORT_NOTE_SECS,
    );
    let (lock_50c, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\nx [C4(pitch: +50cents) _ _ _]\n",
        SHORT_NOTE_SECS,
    );
    let (lock_p7, _, _) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Saw(pitch_drift: 0.0)\nx [C4(pitch: +7st) _ _ _]\n",
        SHORT_NOTE_SECS,
    );

    let hz_c4 = fundamental_peak_hz(&ref_c4, NOTE_ANALYSIS_START_SECS, NOTE_ANALYSIS_END_SECS);
    let hz_as3 = fundamental_peak_hz(&ref_as3, NOTE_ANALYSIS_START_SECS, NOTE_ANALYSIS_END_SECS);
    let hz_cs4 = fundamental_peak_hz(&ref_cs4, NOTE_ANALYSIS_START_SECS, NOTE_ANALYSIS_END_SECS);
    let hz_d4 = fundamental_peak_hz(&ref_d4, NOTE_ANALYSIS_START_SECS, NOTE_ANALYSIS_END_SECS);
    let hz_g4 = fundamental_peak_hz(&ref_g4, NOTE_ANALYSIS_START_SECS, NOTE_ANALYSIS_END_SECS);
    let hz_m2 = fundamental_peak_hz(&lock_m2, NOTE_ANALYSIS_START_SECS, NOTE_ANALYSIS_END_SECS);
    let hz_50c = fundamental_peak_hz(&lock_50c, NOTE_ANALYSIS_START_SECS, NOTE_ANALYSIS_END_SECS);
    let hz_p2 = fundamental_peak_hz(&lock_p2, NOTE_ANALYSIS_START_SECS, NOTE_ANALYSIS_END_SECS);
    let hz_p7 = fundamental_peak_hz(&lock_p7, NOTE_ANALYSIS_START_SECS, NOTE_ANALYSIS_END_SECS);

    assert!(
        (hz_m2 - hz_as3).abs() <= PEAK_FREQ_TOLERANCE_HZ
            && (hz_p2 - hz_d4).abs() <= PEAK_FREQ_TOLERANCE_HZ
            && (hz_p7 - hz_g4).abs() <= PEAK_FREQ_TOLERANCE_HZ
            && (hz_50c - hz_c4 * CENTS_50_RATIO).abs() <= PEAK_FREQ_TOLERANCE_HZ
            && hz_50c > hz_c4 + HALF_SEMITONE_MIN_GAP_HZ
            && hz_50c + HALF_SEMITONE_MIN_GAP_HZ < hz_cs4,
        "R7-F02: PolySynth pitch frequencies mismatched: -2st={hz_m2} (A#3={hz_as3}), +50c={hz_50c} (C4={hz_c4}, C#4={hz_cs4}), +2st={hz_p2} (D4={hz_d4}), +7st={hz_p7} (G4={hz_g4})"
    );

    let (ramp_l, _, ramp_auto) = render_and_count_automations(
        "bpm: 120\nmastering: #raw\nautomix: false\nx = Sine()\n#s 1bar {\n    x [C4:16]\n    x.pitch -2st -> +2st over 1bar #lin\n}\n",
        ONE_BAR_SECS,
    );
    let r_early_hz = fundamental_peak_hz(&ramp_l, EARLY_WIN_START_SECS, EARLY_WIN_END_SECS);
    let r_mid_hz = fundamental_peak_hz(&ramp_l, MID_BAR_START_SECS, MID_BAR_END_SECS);
    let r_late_hz = fundamental_peak_hz(&ramp_l, LATE_WIN_START_SECS, LATE_WIN_END_SECS);
    assert!(
        ramp_auto > 0
            && r_mid_hz > r_early_hz + RAMP_MIN_PITCH_RISE_HZ * 0.4
            && r_late_hz > r_mid_hz + RAMP_MIN_PITCH_RISE_HZ * 0.4,
        "R7-F02: `x.pitch -2st -> +2st over 1bar` failed (auto={ramp_auto}, {r_early_hz} -> {r_mid_hz} -> {r_late_hz})"
    );
}

#[test]
fn r7_f03_first_section_assignments_and_tags_restore_on_song_revisit() {
    let revisit_script = "bpm: 120\n\
        mastering: #raw\n\
        automix: false\n\
        f = Fm(algo: #cascade, index: 3.0)\n\
        cb = Drum(#cowbell)\n\
        #s1 1bar {\n\
            f [C3 _ _ _]\n\
            cb [X _ _ _]\n\
            f.algo = #additive\n\
            cb.pitch = +6st\n\
        }\n\
        #s2 1bar {\n\
            f [C3 _ _ _]\n\
            cb [X _ _ _]\n\
            f.algo = #cascade\n\
            cb.pitch = -6st\n\
        }\n\
        song {\n\
            #s1\n\
            #s2\n\
            #s1\n\
        }\n";
    let (pcm, _, auto_count) = render_and_count_automations(revisit_script, THREE_BAR_SECS);
    let bar1 = window_slice(&pcm, SONG_BAR1_START_SECS, SONG_CMP_WIN_SECS);
    let bar2 = window_slice(&pcm, SONG_BAR2_START_SECS, SONG_CMP_WIN_SECS);
    let bar3 = window_slice(&pcm, SONG_BAR3_START_SECS, SONG_CMP_WIN_SECS);
    let d_1_2 = max_abs_diff(bar1, bar2);
    let d_1_3 = max_abs_diff(bar1, bar3);
    let d_2_3 = max_abs_diff(bar2, bar3);
    assert!(
        auto_count >= 4
            && d_1_2 > REVISIT_CONTRAST_MIN_DIFF
            && d_2_3 > REVISIT_CONTRAST_MIN_DIFF
            && d_1_3 < REVISIT_MATCH_MAX_DIFF,
        "R7-F03: `song {{ #s1; #s2; #s1 }}` failed to snap back at bar 3 (auto={auto_count}, d12={d_1_2}, d13={d_1_3}, d23={d_2_3})"
    );

    let fm_only = "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: #cascade, index: 3.0)\n#s1 1bar {\n    f [C3 _ _ _]\n    f.algo = #additive\n}\n#s2 1bar {\n    f [C3 _ _ _]\n    f.algo = #cascade\n}\nsong {\n    #s1\n    #s2\n    #s1\n}\n";
    let (fm_pcm, _, _) = render_and_count_automations(fm_only, THREE_BAR_SECS);
    let fb1 = window_slice(&fm_pcm, SONG_BAR1_START_SECS, SONG_CMP_WIN_SECS);
    let fb2 = window_slice(&fm_pcm, SONG_BAR2_START_SECS, SONG_CMP_WIN_SECS);
    let fb3 = window_slice(&fm_pcm, SONG_BAR3_START_SECS, SONG_CMP_WIN_SECS);
    assert!(
        max_abs_diff(fb1, fb3) < REVISIT_MATCH_MAX_DIFF
            && max_abs_diff(fb2, fb3) > REVISIT_CONTRAST_MIN_DIFF,
        "R7-F03: `f.algo` `#tag` snap in `#s1` failed on revisit: d13={}, d23={}",
        max_abs_diff(fb1, fb3),
        max_abs_diff(fb2, fb3)
    );

    let skip_s1 = "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: #cascade, index: 3.0)\ncb = Drum(#cowbell, pitch: 0st)\n#s1 1bar {\n    f [C3 _ _ _]\n    cb [X _ _ _]\n    f.algo = #additive\n    cb.pitch = +12st\n}\n#s2 1bar {\n    f [C3 _ _ _]\n    cb [X _ _ _]\n}\nsong {\n    #s2\n}\n";
    let clean_s2 = "bpm: 120\nmastering: #raw\nautomix: false\nf = Fm(algo: #cascade, index: 3.0)\ncb = Drum(#cowbell, pitch: 0st)\n#s2 1bar {\n    f [C3 _ _ _]\n    cb [X _ _ _]\n}\nsong {\n    #s2\n}\n";
    let (skip_l, _, _) = render_and_count_automations(skip_s1, ONE_BAR_SECS);
    let (clean_l, _, _) = render_and_count_automations(clean_s2, ONE_BAR_SECS);
    assert!(
        max_abs_diff(&skip_l, &clean_l) < EXACT_PARITY_TOLERANCE,
        "R7-F03: unplayed `#s1` polluted `song {{ #s2 }}` (maxDiff={})",
        max_abs_diff(&skip_l, &clean_l)
    );
}

#[test]
fn r7_f03b_opening_section_dual_static_and_snap_invariant() {
    const EXPECTED_DECAY_S1: f64 = 0.12;
    const EXPECTED_DECAY_S2: f64 = 0.34;
    const MIN_REVISIT_SNAP_EVENTS: usize = 3;
    const SNAP_RECOVERY_RATIO_MIN: f32 = 2.0;
    const OPEN_RMS_REL_TOL: f32 = 0.25;
    const BAR1_END_SECS: f32 = 2.0;
    const BAR3_END_SECS: f32 = 6.0;

    let song_s1_first = "bpm: 120\nkick = Drum(#kick, decay: 220ms)\n#s1 1bar {\n    kick.decay = 120ms\n    kick [X _ _ _]\n}\n#s2 1bar {\n    kick.decay = 340ms\n    kick [X _ _ _]\n}\nsong {\n    #s1\n    #s2\n    #s1\n}\n";
    let Some(g_s1) = compile(song_s1_first).graph else {
        panic!("Expected graph for song_s1_first");
    };
    assert_eq!(
        g_s1.nodes["kick"]
            .params
            .get("decay")
            .and_then(serde_json::Value::as_f64),
        Some(EXPECTED_DECAY_S1),
        "Opening section `#s1` in `song {{ #s1; #s2; #s1 }}` must write static `kick.decay`"
    );
    assert!(
        g_s1.events
            .iter()
            .filter(|e| e.target_id == "kick" && e.event_type == "automate")
            .count()
            >= MIN_REVISIT_SNAP_EVENTS,
        "Expected `automate` snap events at bars 1, 2, and 3 for `song {{ #s1; #s2; #s1 }}`"
    );

    let song_s2_first = "bpm: 120\nkick = Drum(#kick, decay: 220ms)\n#s1 1bar {\n    kick.decay = 120ms\n    kick [X _ _ _]\n}\n#s2 1bar {\n    kick.decay = 340ms\n    kick [X _ _ _]\n}\nsong {\n    #s2\n}\n";
    let Some(g_s2) = compile(song_s2_first).graph else {
        panic!("Expected graph for song_s2_first");
    };
    assert_eq!(
        g_s2.nodes["kick"]
            .params
            .get("decay")
            .and_then(serde_json::Value::as_f64),
        Some(EXPECTED_DECAY_S2),
        "Opening section `#s2` in `song {{ #s2 }}` must write static `kick.decay` without `#s1` pollution"
    );

    let snapped_hpf = "bpm: 120\nmastering: #raw\nautomix: false\nkick = Drum(#kick, pitch: 0.3, decay: 0.3, gain: 0.9).hpf(cutoff: 20hz, q: 0.707)\n#a 1bar {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n}\n#b 1bar {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    kick.hpf.cutoff 20hz -> 520hz over 1bar #exp\n}\n#c 1bar {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    kick.hpf.cutoff = 20hz\n}\n";
    let unsnapped_hpf = "bpm: 120\nmastering: #raw\nautomix: false\nkick = Drum(#kick, pitch: 0.3, decay: 0.3, gain: 0.9).hpf(cutoff: 20hz, q: 0.707)\n#a 1bar {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n}\n#b 1bar {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n    kick.hpf.cutoff 20hz -> 520hz over 1bar #exp\n}\n#c 1bar {\n    kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n}\n";
    let (snap_l, _, _) = render_and_count_automations(snapped_hpf, THREE_BAR_SECS);
    let (unsnap_l, _, _) = render_and_count_automations(unsnapped_hpf, THREE_BAR_SECS);
    let open_rms = slice_rms(&snap_l, SONG_BAR1_START_SECS, BAR1_END_SECS);
    let snap_bar3_rms = slice_rms(&snap_l, SONG_BAR3_START_SECS, BAR3_END_SECS);
    let unsnap_bar3_rms = slice_rms(&unsnap_l, SONG_BAR3_START_SECS, BAR3_END_SECS);
    assert!(
        snap_bar3_rms > unsnap_bar3_rms * SNAP_RECOVERY_RATIO_MIN
            && (snap_bar3_rms - open_rms).abs() < open_rms * OPEN_RMS_REL_TOL,
        "Post-ramp section snap failed to reopen HPF: open={open_rms}, snapped={snap_bar3_rms}, unsnapped={unsnap_bar3_rms}"
    );
}

#[test]
fn r7_f04_modmap_macrorack_subharmonic_voicecombiner_and_control_nan_safety() {
    set_allow_pool_expansion(true);
    for mod_name in [
        "ModMap",
        "MacroRack",
        "Subharmonic",
        "VoiceCombiner",
        "DeEsser",
        "Formant",
        "Delay",
        "Lfo",
        "Shimmer",
    ] {
        let (non_finite, elapsed_ms) = exercise_module_nan_inf_safety(mod_name);
        assert_eq!(
            non_finite, 0,
            "R7-F04/P2-02: {mod_name} emitted {non_finite} non-finite samples after NaN/±Inf parameter & control-port injection"
        );
        assert!(
            elapsed_ms <= MAX_NODE_ELAPSED_MS * 4,
            "R7-F04: {mod_name} took {elapsed_ms} ms (expected fast bounded execution)"
        );
    }
}

#[test]
fn r7_f05_strict_diagnostics_section_enum_sweeps_and_fn_return_local_chains() {
    let bad_cases = [
        (
            "sweep_2val_to_bogus",
            "bpm: 120\nf = Fm()\n#s 4bars {\n    f [C3 _ _ _]\n    f.algo #cascade -> #bogus\n}\n",
        ),
        (
            "sweep_2val_from_bogus",
            "bpm: 120\nf = Fm()\n#s 4bars {\n    f [C3 _ _ _]\n    f.algo #bogus -> #cascade over 2bars\n}\n",
        ),
        (
            "sweep_1val_to_bogus_overless",
            "bpm: 120\nf = Fm()\n#s 4bars {\n    f [C3 _ _ _]\n    f.algo -> #bogus\n}\n",
        ),
        (
            "sweep_1val_to_bogus_over",
            "bpm: 120\nf = Fm()\n#s 4bars {\n    f [C3 _ _ _]\n    f.algo -> #bogus over 2bars\n}\n",
        ),
        (
            "sweep_fx_reverb_mode_bogus",
            "bpm: 120\nx = Saw().reverb()\n#s 4bars {\n    x [C3 _ _ _]\n    x.reverb.mode #hall -> #bogus\n}\n",
        ),
        (
            "unused_fn_return_bogus_fx",
            "bpm: 120\nfn bad_ret(t) {\n    return t.lpf(800hz).completely_bogus_fx(drive: 0.5)\n}\nk = Drum(#kick)\nk [X _ _ _]\n",
        ),
        (
            "unused_fn_let_local_bogus_fx",
            "bpm: 120\nfn bad_let(t) {\n    y = t.lpf(800hz)\n    y.completely_bogus_fx(drive: 0.5)\n}\nk = Drum(#kick)\nk [X _ _ _]\n",
        ),
    ];
    for (label, src) in bad_cases {
        assert_strict_error(label, src);
    }

    assert_zero_diags(
        "valid_enum_sweeps_and_fn_return_local_chains",
        "bpm: 120\n\
         fn good_ret(t) {\n\
             return t.lpf(cutoff: 800hz).reverb(mode: #plate, mix: 0.2)\n\
         }\n\
         fn good_let(t) {\n\
             y = t.lpf(cutoff: 800hz)\n\
             return y.chorus(mix: 0.25)\n\
         }\n\
         f = Fm(algo: #cascade)\n\
         x = good_ret(Saw())\n\
         #s 4bars {\n\
             f [C3 _ G3 _]\n\
             x [C3 _ E3 _]\n\
             f.algo #cascade -> #bell\n\
             x.reverb.mode #hall -> #plate\n\
         }\n",
    );
}
