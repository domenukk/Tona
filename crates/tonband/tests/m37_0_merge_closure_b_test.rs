//! Unified `SynthNode` and `DrumMachineNode` synthesis invariants.

use tonband::{
    buffer_pool::{AudioBufferPool, PooledBuffer, TEST_MUTEX, set_allow_pool_expansion},
    dsp::DrumModel,
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataBatch, DataValue, GraphNode, ProcessContext},
    modules::{drum_machine::DrumMachineNode, synth::SynthNode},
};

const MAX_INLINE_NODE_BYTES: usize = 1_024;
const SAMPLE_RATE_44100_F64: f64 = 44_100.0;
const SAMPLE_RATE_44100_F32: f32 = 44_100.0;
const STEREO_CH: usize = 2;
const BLOCK_FRAMES_512: usize = 512;
const BLOCK_FRAMES_64: usize = 64;
const SCALAR_SUBBLOCK_FRAMES_4: usize = 4;
const MIDI_CH_0: u8 = 0;

const NOTE_F1: u8 = 29;
const NOTE_KICK_36: u8 = 36;
const NOTE_C3: u8 = 48;
const NOTE_A4: u8 = 69;
const CHORD_8_NOTES: [u8; 8] = [48, 52, 55, 59, 60, 64, 67, 71];

const VEL_FULL: f32 = 1.0;
const VEL_MEZZO_FORTE: f32 = 0.85;

const CUTOFF_LOW_HZ: f32 = 320.0;
const CUTOFF_OPEN_HZ: f32 = 20_000.0;
const ENV_MOD_ZERO_HZ: f32 = 0.0;
const ENV_MOD_EXPLICIT_68_HZ: f32 = 68.0;
const ENV_MOD_EXPLICIT_120_HZ: f32 = 120.0;
const FILTER_ENV_48_ST: f32 = 48.0;
const FILTER_ATTACK_FAST_SEC: f32 = 0.001;
const FILTER_DECAY_PLUCK_SEC: f32 = 0.06;

const WAVE_SAW: f32 = 0.0;
const WAVE_SINE: f32 = 3.0;
const DETUNE_SLIGHT: f32 = 0.005;
const SUB_LEVEL_EXPLICIT: f32 = 0.6;

const FREQ_A3_SUB_HZ: f32 = 220.0;
const FREQ_A4_FUND_HZ: f32 = 440.0;
const FREQ_A4_H2_HZ: f32 = 880.0;
const FREQ_A4_H3_HZ: f32 = 1_320.0;
const FREQ_PLUCK_PROBE_HZ: f32 = 3_532.0;

const SINE_PURE_FUND_TO_HARM_RATIO: f32 = 250.0;
const HEADROOM_HF_DECAY_MIN_RATIO: f32 = 6.0;
const HZ_MONOTONIC_TOLERANCE: f32 = 1.05;
const HZ_68_MAX_BOOST_VS_ZERO: f32 = 1.5;
const SCALAR_SIMD_MAX_DIFF_RMS: f32 = 0.03;
const MIN_DRUM_MODEL_RMS: f32 = 0.005;
const MIN_PERCUSSION_PAIR_DIFF_RMS: f32 = 0.01;

fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

fn goertzel_power(samples: &[f32], target_hz: f32, sample_rate: f32) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let n = samples.len() as f64;
    let k = (n * f64::from(target_hz) / f64::from(sample_rate)).round();
    let omega = core::f64::consts::TAU * k / n;
    let coeff = 2.0 * omega.cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &x in samples {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - coeff * s1 * s2;
    (power.max(0.0) / (n * n)) as f32
}

fn hf_d2_ratio(samples: &[f32]) -> f32 {
    if samples.len() < 4 {
        return 0.0;
    }
    let rms_sq: f64 = samples
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum::<f64>()
        / samples.len() as f64;
    let d2_sq: f64 = samples
        .windows(3)
        .map(|w| {
            let d2 = f64::from(w[2]) - 2.0 * f64::from(w[1]) + f64::from(w[0]);
            d2 * d2
        })
        .sum::<f64>()
        / (samples.len() - 2) as f64;
    if rms_sq < 1.0e-12 {
        0.0
    } else {
        (d2_sq / rms_sq).sqrt() as f32
    }
}

fn render_synth_mono_blocks(
    synth: &mut SynthNode,
    pool: &mut AudioBufferPool,
    ctx: &ProcessContext<'_>,
    blocks: usize,
    frames: usize,
) -> Vec<f32> {
    let mut mono = Vec::with_capacity(blocks * frames);
    for _ in 0..blocks {
        let out = synth.process_buffer(DataBatch::default(), frames, pool, ctx);
        let raw = out[0]
            .as_audio()
            .expect("SynthNode must produce stereo audio output")
            .as_raw();
        for frame in raw.as_chunks::<STEREO_CH>().0 {
            mono.push(frame[0]);
        }
        out.return_to_pool(pool);
    }
    mono
}

#[test]
fn m37_0_inline_node_struct_sizes_stay_within_embedded_1024b_budget() {
    let synth_bytes = core::mem::size_of::<SynthNode>();
    let drum_bytes = core::mem::size_of::<DrumMachineNode>();
    assert!(
        synth_bytes <= MAX_INLINE_NODE_BYTES,
        "size_of::<SynthNode>() = {synth_bytes} B exceeds {MAX_INLINE_NODE_BYTES} B budget"
    );
    assert!(
        drum_bytes <= MAX_INLINE_NODE_BYTES,
        "size_of::<DrumMachineNode>() = {drum_bytes} B exceeds {MAX_INLINE_NODE_BYTES} B budget"
    );
}

#[test]
fn m37_0_synth_explicit_hz_env_mod_and_semitone_20khz_headroom_coexist() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_44100_F32, STEREO_CH, u64::MAX);

    let mut render_hz = |hz: f32| -> f32 {
        let mut s = SynthNode::new(4);
        s.activate_impl(SAMPLE_RATE_44100_F64, BLOCK_FRAMES_512);
        s.set_parameter("osc1_waveform", DataValue::Control(WAVE_SAW));
        s.set_parameter("cutoff", DataValue::Control(CUTOFF_LOW_HZ));
        s.set_parameter("resonance", DataValue::Control(0.65));
        s.set_parameter("env_mod", DataValue::Control(hz));
        s.set_parameter("filter_env_amount", DataValue::Control(0.0));
        s.set_parameter("sustain", DataValue::Control(0.85));
        s.handle_midi_event_impl(TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note: NOTE_F1,
                velocity: VEL_FULL,
            },
        });
        let mono = render_synth_mono_blocks(&mut s, &mut pool, &ctx, 16, BLOCK_FRAMES_512);
        hf_d2_ratio(&mono[BLOCK_FRAMES_512..])
    };

    let hf_0 = render_hz(ENV_MOD_ZERO_HZ);
    let hf_68 = render_hz(ENV_MOD_EXPLICIT_68_HZ);
    let hf_120 = render_hz(ENV_MOD_EXPLICIT_120_HZ);
    assert!(
        hf_68 > hf_0
            && hf_68 <= hf_120 * HZ_MONOTONIC_TOLERANCE
            && hf_68 < hf_0 * HZ_68_MAX_BOOST_VS_ZERO,
        "Explicit env_mod=68 Hz must sweep +68 Hz monotonically (not +68 semitones): hf_0={hf_0}, hf_68={hf_68}, hf_120={hf_120}"
    );

    let mut pluck = SynthNode::new(1);
    pluck.activate_impl(SAMPLE_RATE_44100_F64, BLOCK_FRAMES_512);
    pluck.set_parameter("osc1_waveform", DataValue::Control(WAVE_SAW));
    pluck.set_parameter("sustain", DataValue::Control(1.0));
    pluck.set_parameter("cutoff", DataValue::Control(CUTOFF_OPEN_HZ));
    pluck.set_parameter("filter_attack", DataValue::Control(FILTER_ATTACK_FAST_SEC));
    pluck.set_parameter("filter_decay", DataValue::Control(FILTER_DECAY_PLUCK_SEC));
    pluck.set_parameter("filter_sustain", DataValue::Control(0.0));
    pluck.set_parameter("filter_env_amount", DataValue::Control(FILTER_ENV_48_ST));
    pluck.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: MIDI_CH_0,
            note: NOTE_C3,
            velocity: VEL_FULL,
        },
    });
    let pluck_mono = render_synth_mono_blocks(&mut pluck, &mut pool, &ctx, 20, BLOCK_FRAMES_512);
    let early_hf = goertzel_power(
        &pluck_mono[64..1_088],
        FREQ_PLUCK_PROBE_HZ,
        SAMPLE_RATE_44100_F32,
    );
    let late_hf = goertzel_power(
        &pluck_mono[6_000..7_024],
        FREQ_PLUCK_PROBE_HZ,
        SAMPLE_RATE_44100_F32,
    );
    assert!(
        early_hf > late_hf * HEADROOM_HF_DECAY_MIN_RATIO,
        "Semitone filter_env_amount=+48 st at cutoff=20 kHz must decay HF via headroom_base (early_hf={early_hf}, late_hf={late_hf})"
    );
    set_allow_pool_expansion(false);
}

#[test]
fn m37_0_synth_pure_single_sine_suppresses_bleed_unless_explicitly_enabled() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_44100_F32, STEREO_CH, u64::MAX);

    let mut pure = SynthNode::new(1);
    pure.activate_impl(SAMPLE_RATE_44100_F64, BLOCK_FRAMES_512);
    pure.set_parameter("osc1_waveform", DataValue::Control(WAVE_SAW));
    pure.set_parameter("osc2_waveform", DataValue::Control(WAVE_SAW));
    pure.set_parameter("detune", DataValue::Control(DETUNE_SLIGHT));
    pure.set_parameter("cutoff", DataValue::Control(CUTOFF_OPEN_HZ));
    pure.set_parameter("osc1_waveform", DataValue::Control(WAVE_SINE));
    pure.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: MIDI_CH_0,
            note: NOTE_A4,
            velocity: VEL_MEZZO_FORTE,
        },
    });
    let pure_mono = render_synth_mono_blocks(&mut pure, &mut pool, &ctx, 16, BLOCK_FRAMES_512);
    let p_fund = goertzel_power(&pure_mono[1_024..], FREQ_A4_FUND_HZ, SAMPLE_RATE_44100_F32);
    let p_harm = goertzel_power(&pure_mono[1_024..], FREQ_A4_H2_HZ, SAMPLE_RATE_44100_F32)
        + goertzel_power(&pure_mono[1_024..], FREQ_A4_H3_HZ, SAMPLE_RATE_44100_F32)
        + goertzel_power(&pure_mono[1_024..], FREQ_A3_SUB_HZ, SAMPLE_RATE_44100_F32);
    assert!(
        p_fund > p_harm * SINE_PURE_FUND_TO_HARM_RATIO,
        "Pure Sine must suppress osc2/osc3 Saw/Square and default sub bleed (fund={p_fund}, harm={p_harm})"
    );

    // Reset must preserve osc1_waveform=Sine + explicit flags with 0.0-ULP replay determinism
    pure.reset();
    pure.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: MIDI_CH_0,
            note: NOTE_A4,
            velocity: VEL_MEZZO_FORTE,
        },
    });
    let pure_after_reset =
        render_synth_mono_blocks(&mut pure, &mut pool, &ctx, 4, BLOCK_FRAMES_512);
    for (idx, (&a, &b)) in pure_mono[..pure_after_reset.len()]
        .iter()
        .zip(&pure_after_reset)
        .enumerate()
    {
        assert_eq!(
            a.to_bits(),
            b.to_bits(),
            "SynthNode::reset() 0-ULP determinism violated at sample {idx}: {a} vs {b}"
        );
    }

    // Explicit sub_level on Sine patch must render audible sub-octave 220 Hz energy
    let mut with_sub = SynthNode::new(1);
    with_sub.activate_impl(SAMPLE_RATE_44100_F64, BLOCK_FRAMES_512);
    with_sub.set_parameter("osc1_waveform", DataValue::Control(WAVE_SINE));
    with_sub.set_parameter("sub_level", DataValue::Control(SUB_LEVEL_EXPLICIT));
    with_sub.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: MIDI_CH_0,
            note: NOTE_A4,
            velocity: VEL_MEZZO_FORTE,
        },
    });
    let sub_mono = render_synth_mono_blocks(&mut with_sub, &mut pool, &ctx, 16, BLOCK_FRAMES_512);
    let p_sub_explicit = goertzel_power(&sub_mono[1_024..], FREQ_A3_SUB_HZ, SAMPLE_RATE_44100_F32);
    assert!(
        p_sub_explicit > p_harm * 50.0,
        "Explicit sub_level on Sine patch must preserve 220 Hz sub oscillator (p_sub={p_sub_explicit})"
    );
    set_allow_pool_expansion(false);
}

#[test]
fn m37_0_synth_scalar_and_8_voice_lockstep_simd_parity() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_44100_F32, STEREO_CH, u64::MAX);

    let configure_chord_synth = || -> SynthNode {
        let mut s = SynthNode::new(12);
        s.activate_impl(SAMPLE_RATE_44100_F64, BLOCK_FRAMES_64);
        s.set_parameter("osc1_waveform", DataValue::Control(WAVE_SAW));
        s.set_parameter("spread", DataValue::Control(0.0));
        s.set_parameter("cutoff", DataValue::Control(CUTOFF_OPEN_HZ));
        s.set_parameter("resonance", DataValue::Control(0.35));
        s.set_parameter("filter_attack", DataValue::Control(FILTER_ATTACK_FAST_SEC));
        s.set_parameter("filter_decay", DataValue::Control(FILTER_DECAY_PLUCK_SEC));
        s.set_parameter("filter_sustain", DataValue::Control(0.15));
        s.set_parameter("filter_env_amount", DataValue::Control(FILTER_ENV_48_ST));
        for note in CHORD_8_NOTES {
            s.handle_midi_event_impl(TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: MIDI_CH_0,
                    note,
                    velocity: VEL_MEZZO_FORTE,
                },
            });
        }
        s
    };

    // frames=4 (< SIMD_LANES=8) forces the pure scalar voice path; frames=64 runs 8-voice lockstep SIMD
    let mut scalar_synth = configure_chord_synth();
    let mut simd_synth = configure_chord_synth();
    let scalar_out = render_synth_mono_blocks(
        &mut scalar_synth,
        &mut pool,
        &ctx,
        (BLOCK_FRAMES_64 / SCALAR_SUBBLOCK_FRAMES_4) * 8,
        SCALAR_SUBBLOCK_FRAMES_4,
    );
    let simd_out = render_synth_mono_blocks(&mut simd_synth, &mut pool, &ctx, 8, BLOCK_FRAMES_64);

    assert_eq!(scalar_out.len(), simd_out.len());
    assert!(compute_rms(&simd_out) > 0.05);
    let diff: Vec<f32> = scalar_out
        .iter()
        .zip(&simd_out)
        .map(|(a, b)| a - b)
        .collect();
    let diff_rms = compute_rms(&diff);
    assert!(
        diff_rms < SCALAR_SIMD_MAX_DIFF_RMS,
        "Scalar vs 8-voice lockstep SIMD diverged under +48st headroom_base filter env: diff_rms={diff_rms}"
    );
    set_allow_pool_expansion(false);
}

#[test]
fn m37_0_drum_machine_all_eleven_models_and_enum_metadata_parity() {
    let _guard = TEST_MUTEX.lock();
    set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_44100_F32, STEREO_CH, u64::MAX);

    let dm_meta = DrumMachineNode::new();
    let params = dm_meta.parameters();
    let type_def = params
        .iter()
        .find(|p| p.name == "type")
        .expect("DrumMachineNode::parameters() must expose `type` enum");
    let expected_tags: Vec<String> = DrumModel::ALL
        .into_iter()
        .map(|m| m.tag().to_owned())
        .collect();
    assert_eq!(
        type_def.enum_labels.as_ref(),
        Some(&expected_tags),
        "DrumMachine `type` enum must dynamically match all 11 DrumModel::ALL tags"
    );
    assert!(
        (type_def.max - (DrumModel::COUNT - 1) as f32).abs() < 1.0e-6,
        "DrumMachine `type` enum max must equal DrumModel::COUNT - 1"
    );

    let mut renders: Vec<Vec<f32>> = Vec::with_capacity(DrumModel::COUNT);
    for model_idx in 0..DrumModel::COUNT {
        let mut dm = DrumMachineNode::new();
        dm.activate_impl(SAMPLE_RATE_44100_F64, BLOCK_FRAMES_512);
        dm.set_parameter("pad0_model", DataValue::Control(model_idx as f32));
        let midi = PooledBuffer::new(vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: MIDI_CH_0,
                note: NOTE_KICK_36,
                velocity: 0.9,
            },
        }]);
        let mut samples = Vec::with_capacity(8 * BLOCK_FRAMES_512 * STEREO_CH);
        for blk in 0..8 {
            let batch = if blk == 0 {
                DataBatch::new(vec![DataValue::Midi(midi.clone())])
            } else {
                DataBatch::default()
            };
            let out = dm.process_buffer(batch, BLOCK_FRAMES_512, &mut pool, &ctx);
            samples.extend_from_slice(out[0].as_audio().expect("DrumMachine master out").as_raw());
            out.return_to_pool(&mut pool);
        }
        assert!(samples.iter().all(|s| s.is_finite()));
        let rms = compute_rms(&samples);
        assert!(
            rms > MIN_DRUM_MODEL_RMS,
            "DrumModel {model_idx} ({}) must produce audible output, got rms={rms}",
            DrumModel::ALL[model_idx].tag()
        );
        renders.push(samples);
    }

    let diff_tom_conga = compute_rms(
        &renders[8]
            .iter()
            .zip(&renders[9])
            .map(|(a, b)| a - b)
            .collect::<Vec<_>>(),
    );
    let diff_conga_bongo = compute_rms(
        &renders[9]
            .iter()
            .zip(&renders[10])
            .map(|(a, b)| a - b)
            .collect::<Vec<_>>(),
    );
    assert!(
        diff_tom_conga > MIN_PERCUSSION_PAIR_DIFF_RMS
            && diff_conga_bongo > MIN_PERCUSSION_PAIR_DIFF_RMS,
        "Tom (8), Conga (9), and Bongo (10) must synthesize distinct voices: tom_conga={diff_tom_conga}, conga_bongo={diff_conga_bongo}"
    );
    set_allow_pool_expansion(false);
}
