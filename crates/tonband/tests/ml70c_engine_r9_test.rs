//! `audio_engine` and `audio_engine_macros` non-finite parameter and pad isolation regression suite:
//! - `R9-F03`: `MixerNode` infinite/extreme/NaN channel delay & EQ parameters with active audio never panic or emit non-finite samples.
//! - `R9-F02`: `DrumMachineNode` per-pad `pad{N}_gain` and `pad{N}_pan` isolate pads on both master and individual pad outputs with zero cross-pad bleed.
//! - `R9-F05`: `DrumVoice` (`Clap`, `Cowbell`, `Crash`, `Ride`) shapes spectrum monotonically across `tone` while keeping `tone = 0.5` bit-identical to legacy `process`.
//! - `R9-P2-01`: `CvGate`, `Additive`, `Saturation` (including `oversample = 0.0`), `LiveLooper`, `DrumMachine`, `Punch`, and `TapeEffect` recover cleanly from `Control(NaN/±Inf)`, `Audio(NaN/±Inf)`, and `set_parameter(NaN/±Inf)`.

#![cfg(all(feature = "all_modules", feature = "std"))]

use std::panic::{AssertUnwindSafe, catch_unwind};

use tonband::{
    buffer_pool::{AudioBufferPool, set_allow_pool_expansion},
    dsp::{ClapSynth, CowbellSynth, CrashSynth, DrumModel, DrumVoice, RideSynth},
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataType, DataValue, GraphNode, ProcessContext},
    modules::{
        ModuleRegistry,
        drum_machine::{DrumMachineNode, NOTE_COWBELL, NOTE_KICK, PAD_IDX_COWBELL, PAD_IDX_KICK},
        live_looper::LiveLooperNode,
        names::{
            MODULE_ADDITIVE, MODULE_CV_GATE, MODULE_DRUM_MACHINE, MODULE_LIVE_LOOPER, MODULE_MIXER,
            MODULE_PUNCH, MODULE_SATURATION, MODULE_TAPE_EFFECT,
        },
    },
};

const SR: f32 = 48_000.0;
const BLOCK_FRAMES: usize = 128;
const DRUM_RENDER_FRAMES: usize = 4_096;
const STEREO_CHANNELS: usize = 2;
const RECOVERY_BLOCKS: usize = 64;
const LAST_RECOVERY_BLOCK: usize = RECOVERY_BLOCKS - 1;
const EXTREME_FINITE_DELAY_SECS: f32 = 1.0e15;
const SUBNORMAL_TINY: f32 = f32::from_bits(1);
const DEFAULT_TONE: f32 = 0.5;
const LOW_TONE: f32 = 0.08;
const HIGH_TONE: f32 = 0.92;
const MIN_CENTROID_RISE_HZ: f64 = 80.0;
const MIN_WAVEFORM_DIFF: f32 = 0.02;
const BIT_IDENTITY_EPS: f32 = 1.0e-6;
const GAIN_RATIO_TOL: f32 = 0.02;
const ATTEN_PAD_GAIN: f32 = 0.125;
const LEFT_PAN: f32 = -0.9;
const RIGHT_PAN: f32 = 0.9;
const NOISE_SEED: u32 = 0x1234_5678;
const MIDI_NOTE_C4: u8 = 60;
const DEFAULT_VEL: f32 = 0.85;
const GOERTZEL_BIN_STEP_HZ: f64 = 25.0;
const GOERTZEL_MIN_BIN: usize = 2;
const GOERTZEL_MAX_BIN: usize = 480;
const CENTROID_FLOOR: f64 = 1.0e-18;
const SINE_PHASE_STEP: f32 = 0.13;
const SINE_AMP: f32 = 0.45;
const MIN_ACTIVE_RMS: f32 = 0.005;
const PAN_RATIO_MIN: f32 = 1.15;

#[derive(Clone, Copy)]
enum BatchMode {
    Clean,
    ControlPoison(f32),
}

#[must_use]
fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&v| f64::from(v) * f64::from(v)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn stereo_channel_rms(interleaved: &[f32]) -> (f32, f32) {
    let mut sum_l = 0.0_f64;
    let mut sum_r = 0.0_f64;
    let frames = interleaved.len() / STEREO_CHANNELS;
    if frames == 0 {
        return (0.0, 0.0);
    }
    for pair in interleaved.as_chunks::<STEREO_CHANNELS>().0 {
        sum_l += f64::from(pair[0]) * f64::from(pair[0]);
        sum_r += f64::from(pair[1]) * f64::from(pair[1]);
    }
    let denom = frames as f64;
    ((sum_l / denom).sqrt() as f32, (sum_r / denom).sqrt() as f32)
}

#[must_use]
fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).abs())
        .fold(0.0_f32, f32::max)
}

#[must_use]
fn goertzel_mag(signal: &[f32], freq_hz: f64) -> f64 {
    let n = signal.len().max(STEREO_CHANNELS) as f64;
    let sr = f64::from(SR);
    let mut re = 0.0_f64;
    let mut im = 0.0_f64;
    for (idx, &s) in signal.iter().enumerate() {
        let w = 0.5 * (1.0 - (core::f64::consts::TAU * (idx as f64) / (n - 1.0)).cos());
        let ang = core::f64::consts::TAU * freq_hz * (idx as f64) / sr;
        re += f64::from(s) * w * ang.cos();
        im -= f64::from(s) * w * ang.sin();
    }
    (re.hypot(im) / (n * 0.25)).max(CENTROID_FLOOR)
}

#[must_use]
fn dense_centroid_hz(signal: &[f32]) -> f64 {
    let mut num = 0.0_f64;
    let mut den = CENTROID_FLOOR;
    for bin in GOERTZEL_MIN_BIN..=GOERTZEL_MAX_BIN {
        let hz = (bin as f64) * GOERTZEL_BIN_STEP_HZ;
        let mag = goertzel_mag(signal, hz);
        let power = mag * mag;
        num += hz * power;
        den += power;
    }
    num / den
}

fn build_batch_for_node(
    node: &dyn GraphNode,
    samples: &[f32],
    midi_events: &[TimedMidiEvent],
    mode: BatchMode,
    pool: &mut AudioBufferPool,
) -> DataBatch {
    let mut batch = DataBatch::default();
    for port in &node.definition().inputs {
        let is_audio_stream = port.data_types.contains(&DataType::Audio)
            && (!port.data_types.contains(&DataType::Control)
                || port.name == "in"
                || port.name.starts_with("in"));
        if is_audio_stream {
            let mut buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
            for (idx, slot) in buf.as_raw_mut().iter_mut().enumerate() {
                *slot = samples[idx % samples.len()];
            }
            batch.push(DataValue::Audio(buf));
        } else if let BatchMode::ControlPoison(bad) = mode
            && port.data_types.contains(&DataType::Control)
        {
            batch.push(DataValue::Control(bad));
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

fn drain_node_outputs(
    out: &mut DataBatch,
    node: &dyn GraphNode,
    pool: &mut AudioBufferPool,
) -> Vec<f32> {
    let mut vals = Vec::new();
    for (idx, port) in node.definition().outputs.iter().enumerate() {
        if (port.data_types.contains(&DataType::Audio)
            || port.data_types.contains(&DataType::Control))
            && let Some(buf) = out.take_audio(idx, pool)
        {
            vals.extend_from_slice(buf.as_raw());
            pool.return_audio_buffer(buf);
        } else if port.data_types.contains(&DataType::Control)
            && let Some(DataValue::Control(v)) = out.get(idx)
        {
            vals.push(*v);
        }
    }
    vals
}

fn render_drum_notes(notes: &[u8], params: &[(&str, f32)]) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let mut node = DrumMachineNode::default();
    node.activate(f64::from(SR), DRUM_RENDER_FRAMES);
    node.reset();
    for &(k, v) in params {
        node.set_parameter(k, DataValue::Control(v));
    }
    let mut pool = AudioBufferPool::new();
    let mut midi = pool.get_midi_buffer();
    for &note in notes {
        midi.as_vec_mut().push(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: DEFAULT_VEL,
            },
        });
    }
    let mut inputs = DataBatch::default();
    inputs.push(DataValue::Midi(midi));
    let mut ctx = ProcessContext::new(SR, STEREO_CHANNELS, 0);
    ctx.channels = STEREO_CHANNELS;
    let mut out = node.process_buffer(inputs, DRUM_RENDER_FRAMES, &mut pool, &ctx);

    let master = out
        .take_audio(DrumMachineNode::OUTPUT_OUT, &mut pool)
        .map_or_else(Vec::new, |b| {
            let v = b.as_raw().to_vec();
            pool.return_audio_buffer(b);
            v
        });
    let pad0 = out
        .take_audio(DrumMachineNode::OUTPUT_PAD + PAD_IDX_KICK, &mut pool)
        .map_or_else(Vec::new, |b| {
            let v = b.as_raw().to_vec();
            pool.return_audio_buffer(b);
            v
        });
    let pad7 = out
        .take_audio(DrumMachineNode::OUTPUT_PAD + PAD_IDX_COWBELL, &mut pool)
        .map_or_else(Vec::new, |b| {
            let v = b.as_raw().to_vec();
            pool.return_audio_buffer(b);
            v
        });
    pool.return_data_batch(out);
    (master, pad0, pad7)
}

#[test]
fn r9_f03_mixer_infinite_and_extreme_delay_with_audio_never_panics_or_emits_nan() {
    set_allow_pool_expansion(true);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let reg = ModuleRegistry::default();
        let Some(mut mixer) = reg.create_node(MODULE_MIXER) else {
            panic!("ModuleRegistry missing Mixer");
        };
        mixer.activate(f64::from(SR), BLOCK_FRAMES);
        mixer.reset();

        let mut pool = AudioBufferPool::new();
        let mut ctx = ProcessContext::new(SR, STEREO_CHANNELS, 0);
        ctx.channels = STEREO_CHANNELS;

        let mut clean = [0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
        for (i, slot) in clean.iter_mut().enumerate() {
            *slot = ((i as f32) * SINE_PHASE_STEP).sin() * SINE_AMP;
        }

        for bad_delay in [
            f32::INFINITY,
            EXTREME_FINITE_DELAY_SECS,
            f32::NEG_INFINITY,
            f32::NAN,
        ] {
            for param_name in ["delay0", "delay_0", "eq_low0", "eq_high0"] {
                mixer.set_parameter(param_name, DataValue::Control(bad_delay));
            }
            let batch =
                build_batch_for_node(mixer.as_ref(), &clean, &[], BatchMode::Clean, &mut pool);
            let mut out = mixer.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            let samples = drain_node_outputs(&mut out, mixer.as_ref(), &mut pool);
            pool.return_data_batch(out);
            assert!(
                samples.iter().all(|s| s.is_finite()),
                "Mixer emitted non-finite output for delay={bad_delay}"
            );
        }

        for bad_ctrl in [
            f32::INFINITY,
            EXTREME_FINITE_DELAY_SECS,
            f32::NEG_INFINITY,
            f32::NAN,
        ] {
            let batch = build_batch_for_node(
                mixer.as_ref(),
                &clean,
                &[],
                BatchMode::ControlPoison(bad_ctrl),
                &mut pool,
            );
            let mut out = mixer.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
            let samples = drain_node_outputs(&mut out, mixer.as_ref(), &mut pool);
            pool.return_data_batch(out);
            assert!(
                samples.iter().all(|s| s.is_finite()),
                "Mixer emitted non-finite output on Control({bad_ctrl})"
            );
        }
    }));
    assert!(
        outcome.is_ok(),
        "MixerNode panicked under infinite/extreme delay with active audio"
    );
}

#[test]
fn r9_f02_drum_machine_per_pad_gain_and_pan_isolate_pads_without_bleed() {
    set_allow_pool_expansion(true);
    let probe = DrumMachineNode::default();
    assert_eq!(
        probe.get_parameter("pad7_gain"),
        Some(DataValue::Control(1.0)),
        "pad7_gain must default to 1.0"
    );
    assert_eq!(
        probe.get_parameter("pad7_pan"),
        Some(DataValue::Control(0.0)),
        "pad7_pan must default to 0.0"
    );

    let (cow_ref, _, cow_pad7_ref) = render_drum_notes(&[NOTE_COWBELL], &[("pad7_gain", 1.0)]);
    let (cow_atten, _, cow_pad7_atten) =
        render_drum_notes(&[NOTE_COWBELL], &[("pad7_gain", ATTEN_PAD_GAIN)]);
    let (cow_mute, _, cow_pad7_mute) = render_drum_notes(&[NOTE_COWBELL], &[("pad7_gain", 0.0)]);

    let ref_rms = rms(&cow_ref);
    let atten_rms = rms(&cow_atten);
    let mute_rms = rms(&cow_mute);
    assert!(
        ref_rms > MIN_ACTIVE_RMS,
        "cowbell default gain must be audible"
    );
    assert!(
        mute_rms < BIT_IDENTITY_EPS,
        "pad7_gain=0.0 must mute pad 7: {mute_rms}"
    );
    assert!(
        rms(&cow_pad7_mute) < BIT_IDENTITY_EPS,
        "pad7 individual output must also reflect pad7_gain=0.0"
    );
    let master_ratio = atten_rms / ref_rms;
    let pad_ratio = rms(&cow_pad7_atten) / rms(&cow_pad7_ref);
    assert!(
        (master_ratio - ATTEN_PAD_GAIN).abs() < GAIN_RATIO_TOL
            && (pad_ratio - ATTEN_PAD_GAIN).abs() < GAIN_RATIO_TOL,
        "pad7_gain={ATTEN_PAD_GAIN} must scale master ({master_ratio}) and pad7 ({pad_ratio})"
    );

    let (cow_left, _, _) = render_drum_notes(&[NOTE_COWBELL], &[("pad7_pan", LEFT_PAN)]);
    let (cow_right, _, _) = render_drum_notes(&[NOTE_COWBELL], &[("pad7_pan", RIGHT_PAN)]);
    let (ll, lr) = stereo_channel_rms(&cow_left);
    let (rl, rr) = stereo_channel_rms(&cow_right);
    assert!(
        ll > lr * PAN_RATIO_MIN && rr > rl * PAN_RATIO_MIN,
        "pad7_pan must steer stereo balance independently: left=({ll:.4},{lr:.4}), right=({rl:.4},{rr:.4})"
    );

    let (kick_solo_base, kick_pad0_base, _) = render_drum_notes(&[NOTE_KICK], &[]);
    let (kick_solo_with_pad7_tweaks, kick_pad0_tweaked, _) = render_drum_notes(
        &[NOTE_KICK],
        &[("pad7_gain", ATTEN_PAD_GAIN), ("pad7_pan", LEFT_PAN)],
    );
    let (_, both_pad0, _) = render_drum_notes(
        &[NOTE_KICK, NOTE_COWBELL],
        &[("pad7_gain", ATTEN_PAD_GAIN), ("pad7_pan", LEFT_PAN)],
    );
    let (both_cowbell_muted, _, _) = render_drum_notes(
        &[NOTE_KICK, NOTE_COWBELL],
        &[("pad7_gain", 0.0), ("pad7_pan", LEFT_PAN)],
    );

    assert!(
        max_abs_diff(&kick_solo_base, &kick_solo_with_pad7_tweaks) < BIT_IDENTITY_EPS,
        "pad7_gain/pad7_pan must have zero bleed onto solo kick master output"
    );
    assert!(
        max_abs_diff(&kick_pad0_base, &kick_pad0_tweaked) < BIT_IDENTITY_EPS
            && max_abs_diff(&kick_pad0_base, &both_pad0) < BIT_IDENTITY_EPS,
        "pad0 individual output must stay bit-identical when pad7 is triggered/panned/attenuated"
    );
    assert!(
        max_abs_diff(&kick_solo_base, &both_cowbell_muted) < BIT_IDENTITY_EPS,
        "simultaneous kick + muted pad7 (pad7_gain=0.0) must match solo kick within 1e-6"
    );
}

#[test]
fn r9_f05_drum_voice_clap_cowbell_crash_ride_tone_shapes_spectrum_and_preserves_0_5_default() {
    let models = [
        (DrumModel::Clap, "Clap"),
        (DrumModel::Cowbell, "Cowbell"),
        (DrumModel::Crash, "Crash"),
        (DrumModel::Ride, "Ride"),
    ];

    for (model, label) in models {
        let render_at_tone = |tone: f32| -> Vec<f32> {
            let mut v = DrumVoice::new(model, SR);
            v.set_noise_seed(NOISE_SEED);
            v.trigger();
            let mut out = Vec::with_capacity(DRUM_RENDER_FRAMES);
            for _ in 0..DRUM_RENDER_FRAMES {
                out.push(v.process(0.5, 0.5, 1.0, 1.0, 0.0, tone));
            }
            out
        };

        let legacy: Vec<f32> = match model {
            DrumModel::Clap => {
                let mut s = ClapSynth::new(SR);
                s.noise.set_seed(NOISE_SEED);
                s.trigger();
                (0..DRUM_RENDER_FRAMES)
                    .map(|_| s.process(0.5, 0.5, 1.0, 1.0))
                    .collect()
            }
            DrumModel::Cowbell => {
                let mut s = CowbellSynth::new(SR);
                s.trigger();
                (0..DRUM_RENDER_FRAMES)
                    .map(|_| s.process(0.5, 0.5, 1.0, 1.0))
                    .collect()
            }
            DrumModel::Crash => {
                let mut s = CrashSynth::new(SR);
                s.noise.set_seed(NOISE_SEED);
                s.trigger();
                (0..DRUM_RENDER_FRAMES)
                    .map(|_| s.process(0.5, 0.5, 1.0, 1.0))
                    .collect()
            }
            DrumModel::Ride => {
                let mut s = RideSynth::new(SR);
                s.noise.set_seed(NOISE_SEED);
                s.trigger();
                (0..DRUM_RENDER_FRAMES)
                    .map(|_| s.process(0.5, 0.5, 1.0, 1.0))
                    .collect()
            }
            _ => unreachable!(),
        };

        let mid = render_at_tone(DEFAULT_TONE);
        let low = render_at_tone(LOW_TONE);
        let high = render_at_tone(HIGH_TONE);

        assert!(
            mid.iter().chain(&low).chain(&high).all(|x| x.is_finite())
                && rms(&mid) > MIN_ACTIVE_RMS,
            "{label} produced non-finite or silent output"
        );
        assert_eq!(
            max_abs_diff(&mid, &legacy),
            0.0,
            "{label} at default tone=0.5 must be bit-identical to legacy process()"
        );

        let cent_low = dense_centroid_hz(&low);
        let cent_mid = dense_centroid_hz(&mid);
        let cent_high = dense_centroid_hz(&high);
        let diff_lo_hi = max_abs_diff(&low, &high);

        assert!(
            cent_high > cent_mid
                && cent_mid > cent_low
                && cent_high > cent_low + MIN_CENTROID_RISE_HZ
                && diff_lo_hi > MIN_WAVEFORM_DIFF,
            "{label} tone failed spectral tilt contract: cent=({cent_low:.1} -> {cent_mid:.1} -> {cent_high:.1} Hz), diff={diff_lo_hi:.5}"
        );
    }
}

fn run_recovery_blocks(
    node: &mut dyn GraphNode,
    midi_on: &[TimedMidiEvent],
    pool: &mut AudioBufferPool,
    ctx: &ProcessContext<'_>,
) -> usize {
    let mut bad_count = 0_usize;
    for blk in 0..RECOVERY_BLOCKS {
        let mut clean = [0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
        for (i, slot) in clean.iter_mut().enumerate() {
            *slot = (((blk * BLOCK_FRAMES + i) as f32) * SINE_PHASE_STEP).sin() * SINE_AMP;
        }
        let cb = build_batch_for_node(
            node,
            &clean,
            if blk == 0 { midi_on } else { &[] },
            BatchMode::Clean,
            pool,
        );
        let mut out = node.process_buffer(cb, BLOCK_FRAMES, pool, ctx);
        if blk == LAST_RECOVERY_BLOCK {
            let vals = drain_node_outputs(&mut out, node, pool);
            bad_count = vals.iter().filter(|x| !x.is_finite()).count();
        }
        pool.return_data_batch(out);
    }
    bad_count
}

fn check_module_recovery(
    reg: &ModuleRegistry,
    mod_name: &str,
    extra_setup: &[(&str, f32)],
) -> (usize, usize) {
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(SR, STEREO_CHANNELS, 0);
    ctx.channels = STEREO_CHANNELS;
    let midi_on = [TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: MIDI_NOTE_C4,
            velocity: DEFAULT_VEL,
        },
    }];
    let mut poison = [0.0_f32; BLOCK_FRAMES * STEREO_CHANNELS];
    for (i, slot) in poison.iter_mut().enumerate() {
        *slot = match i % 4 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            _ => SUBNORMAL_TINY,
        };
    }

    let Some(mut na) = reg.create_node(mod_name) else {
        panic!("Missing module {mod_name}");
    };
    na.activate(f64::from(SR), BLOCK_FRAMES);
    na.reset();
    for &(k, v) in extra_setup {
        na.set_parameter(k, DataValue::Control(v));
    }
    for param_name in reg.get_valid_parameters(mod_name) {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, SUBNORMAL_TINY] {
            na.set_parameter(&param_name, DataValue::Control(bad));
            let b = na.process_buffer(DataBatch::default(), BLOCK_FRAMES, &mut pool, &ctx);
            pool.return_data_batch(b);
        }
        if let Some(def) = reg.get_parameter_definition(mod_name, &param_name) {
            na.set_parameter(&param_name, DataValue::Control(def.default));
        }
    }
    for &(k, v) in extra_setup {
        na.set_parameter(k, DataValue::Control(v));
    }
    let bad_set_param = run_recovery_blocks(na.as_mut(), &midi_on, &mut pool, &ctx);

    let Some(mut nb) = reg.create_node(mod_name) else {
        panic!("Missing module {mod_name}");
    };
    nb.activate(f64::from(SR), BLOCK_FRAMES);
    nb.reset();
    for &(k, v) in extra_setup {
        nb.set_parameter(k, DataValue::Control(v));
    }
    for bad_c in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let pb = build_batch_for_node(
            nb.as_ref(),
            &poison,
            &midi_on,
            BatchMode::ControlPoison(bad_c),
            &mut pool,
        );
        let po = nb.process_buffer(pb, BLOCK_FRAMES, &mut pool, &ctx);
        pool.return_data_batch(po);
    }
    let bad_ctrl = run_recovery_blocks(nb.as_mut(), &midi_on, &mut pool, &ctx);

    (bad_set_param, bad_ctrl)
}

#[test]
fn r9_p2_01_control_port_and_set_parameter_nan_recovery_across_modules() {
    set_allow_pool_expansion(true);
    let reg = ModuleRegistry::default();
    let targets: &[(&str, &[(&str, f32)])] = &[
        (MODULE_CV_GATE, &[]),
        (MODULE_ADDITIVE, &[]),
        (MODULE_SATURATION, &[]),
        (MODULE_SATURATION, &[("oversample", 0.0)]),
        (MODULE_LIVE_LOOPER, &[]),
        (MODULE_DRUM_MACHINE, &[]),
        (MODULE_PUNCH, &[]),
        (MODULE_TAPE_EFFECT, &[]),
    ];

    let mut failures = Vec::new();
    for &(mod_name, setup) in targets {
        let (bad_set_param, bad_ctrl) = check_module_recovery(&reg, mod_name, setup);
        if bad_set_param > 0 || bad_ctrl > 0 {
            failures.push(format!(
                "{mod_name}{setup:?}: set_param_bad={bad_set_param}, ctrl_audio_bad={bad_ctrl}"
            ));
        }
    }

    // Also explicitly test LiveLooper recording Audio(NaN) with record=1.0 then playing back!
    let mut looper = LiveLooperNode::new();
    looper.activate(f64::from(SR), BLOCK_FRAMES);
    let mut pool = AudioBufferPool::new();
    let mut ctx = ProcessContext::new(SR, STEREO_CHANNELS, 0);
    ctx.channels = STEREO_CHANNELS;
    let mut nan_in = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
    nan_in.as_raw_mut().fill(f32::NAN);
    let mut rec_batch = DataBatch::default();
    rec_batch.push(DataValue::Audio(nan_in));
    rec_batch.push(DataValue::Control(1.0)); // record = 1.0
    rec_batch.push(DataValue::Control(0.0)); // play = 0.0
    let rec_out = looper.process_buffer(rec_batch, BLOCK_FRAMES, &mut pool, &ctx);
    pool.return_data_batch(rec_out);

    let mut clean_in = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, STEREO_CHANNELS);
    clean_in.as_raw_mut().fill(0.25);
    let mut play_batch = DataBatch::default();
    play_batch.push(DataValue::Audio(clean_in));
    play_batch.push(DataValue::Control(0.0)); // stop recording -> starts loop playback
    play_batch.push(DataValue::Control(1.0)); // play = 1.0
    let mut play_out = looper.process_buffer(play_batch, BLOCK_FRAMES, &mut pool, &ctx);
    let looper_vals = drain_node_outputs(&mut play_out, &looper, &mut pool);
    pool.return_data_batch(play_out);
    let looper_bad = looper_vals.iter().filter(|x| !x.is_finite()).count();
    if looper_bad > 0 {
        failures.push(format!("LiveLooper explicit record->play bad={looper_bad}"));
    }

    assert!(
        failures.is_empty(),
        "R9-P2-01 non-finite recovery failures: {failures:?}"
    );
}
