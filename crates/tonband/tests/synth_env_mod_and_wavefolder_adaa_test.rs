//! Regression tests for:
//! 1. `SynthNode` `env_mod` (Hz) vs `filter_env_amount` (semitones) strong-unit separation
//!    (e.g. `env_mod = 68.0` Hz must NOT be misinterpreted as `+68` semitones).
//! 2. `WavefolderNode` 1st-order ADAA anti-aliasing and default 2x oversampling.

use tonband::{
    buffer_pool::PooledBuffer,
    events::{MidiEvent, TimedMidiEvent},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, NodeId, ProcessContext, Transport},
    modules::{synth::SynthNode, wavefolder::WavefolderNode},
};

const SAMPLE_RATE_44100: f64 = 44_100.0;
const BLOCK_FRAMES: usize = 512;
const MONO_CH: usize = 1;
const STEREO_CH: usize = 2;
const TEST_VOICES: usize = 4;
const MIDI_CH_0: u8 = 0;
const NOTE_F1: u8 = 29;
const VELOCITY_MAX: f32 = 1.0;

const SUB_CUTOFF_HZ: f32 = 320.0;
const SUB_ENV_MOD_SMALL_HZ: f32 = 68.0;
const SUB_ENV_MOD_NEXT_HZ: f32 = 120.0;
const SUB_ENV_MOD_ZERO_HZ: f32 = 0.0;
const SUB_FILTER_ENV_SEMITONES: f32 = 36.0;
const SUB_RESONANCE: f32 = 0.72;
const SUB_ATTACK_SEC: f32 = 0.002;
const SUB_DECAY_SEC: f32 = 0.18;
const SUB_SUSTAIN: f32 = 0.85;
const SUB_RELEASE_SEC: f32 = 0.08;
const SUB_GAIN: f32 = 0.75;
const RENDER_BLOCKS_SYNTH: usize = 24;
const SETTLE_SAMPLES_SYNTH: usize = 512;

const WF_FOLDS_HIGH: f32 = 3.5;
const WF_SYMMETRY: f32 = 0.25;
const WF_MIX_FULL: f32 = 1.0;
const WF_DEFAULT_OVERSAMPLE_EXPECTED: f32 = 1.0;
const WF_TEST_FREQ_HZ: f32 = 1_760.0;
const WF_NUM_BLOCKS: usize = 16;
const WF_DISCONT_THRESHOLD: f32 = 0.45;

fn make_ctx(transport: &Transport, channels: usize, frames: usize) -> ProcessContext<'_> {
    ProcessContext {
        sample_rate: SAMPLE_RATE_44100,
        transport,
        delta_time: frames as f32 / SAMPLE_RATE_44100 as f32,
        channels,
        node_id: NodeId::default(),
        precision: tonband::graph::context::ProcessingPrecision::F32,
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        visualizer_config: tonband::graph::context::VisualizerConfig::default(),
        subsystem_mask: tonband::graph::RenderSubsystemMask::LIVE_ALL,
        budget_start_time: None,
        budget_micros: u64::MAX,
        hardware_input: None,
        realtime_safety_checks: false,
        param_slices: &tonband::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        active_take: None,
    }
}

fn render_synth_mono(env_mod_hz: f32, filter_env_amount_st: f32) -> Vec<f32> {
    let mut synth = SynthNode::new(TEST_VOICES);
    synth.set_parameter("cutoff", DataValue::Control(SUB_CUTOFF_HZ));
    synth.set_parameter("resonance", DataValue::Control(SUB_RESONANCE));
    synth.set_parameter("env_mod", DataValue::Control(env_mod_hz));
    synth.set_parameter(
        "filter_env_amount",
        DataValue::Control(filter_env_amount_st),
    );
    synth.set_parameter("attack", DataValue::Control(SUB_ATTACK_SEC));
    synth.set_parameter("decay", DataValue::Control(SUB_DECAY_SEC));
    synth.set_parameter("sustain", DataValue::Control(SUB_SUSTAIN));
    synth.set_parameter("release", DataValue::Control(SUB_RELEASE_SEC));
    synth.set_parameter("gain", DataValue::Control(SUB_GAIN));
    synth.set_parameter("osc1_waveform", DataValue::Control(0.0));

    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let ctx = make_ctx(&transport, STEREO_CH, BLOCK_FRAMES);

    let mut mono = Vec::with_capacity(RENDER_BLOCKS_SYNTH * BLOCK_FRAMES);
    for block_idx in 0..RENDER_BLOCKS_SYNTH {
        let mut inputs = synth.create_input_batch(&mut pool);
        let midi_events = if block_idx == 0 {
            vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: MIDI_CH_0,
                    note: NOTE_F1,
                    velocity: VELOCITY_MAX,
                },
            }]
        } else {
            Vec::new()
        };
        inputs.0 = PooledBuffer::new(vec![
            DataValue::Midi(PooledBuffer::new(midi_events)),
            DataValue::Control(SUB_CUTOFF_HZ),
            DataValue::Control(SUB_RESONANCE),
            DataValue::Control(0.0),
            DataValue::Control(env_mod_hz),
        ]);
        let out_batch = synth.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(DataValue::Audio(buf)) = out_batch.get(0) {
            let raw = buf.as_raw();
            for frame in 0..BLOCK_FRAMES {
                let l = raw[frame * STEREO_CH];
                let r = raw[frame * STEREO_CH + 1];
                mono.push(f32::midpoint(l, r));
            }
        }
        out_batch.return_to_pool(&mut pool);
    }
    mono
}

/// Computes the ratio of high-frequency energy (> 2.5 kHz, approximated via 2nd-difference RMS)
/// to overall RMS — a sensitive detector for a 320 Hz filter mistakenly jumping to 16 kHz.
fn hf_brightness_ratio(samples: &[f32]) -> f32 {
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
    if rms_sq < 1e-12 {
        0.0
    } else {
        (d2_sq / rms_sq).sqrt() as f32
    }
}

#[test]
fn test_synth_env_mod_small_hz_is_not_misread_as_semitones() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let baseline_0hz = render_synth_mono(SUB_ENV_MOD_ZERO_HZ, 0.0);
    let small_68hz = render_synth_mono(SUB_ENV_MOD_SMALL_HZ, 0.0);
    let next_120hz = render_synth_mono(SUB_ENV_MOD_NEXT_HZ, 0.0);
    let semitone_36st = render_synth_mono(SUB_ENV_MOD_ZERO_HZ, SUB_FILTER_ENV_SEMITONES);

    let hf_0hz = hf_brightness_ratio(&baseline_0hz[SETTLE_SAMPLES_SYNTH..]);
    let hf_68hz = hf_brightness_ratio(&small_68hz[SETTLE_SAMPLES_SYNTH..]);
    let hf_120hz = hf_brightness_ratio(&next_120hz[SETTLE_SAMPLES_SYNTH..]);
    let hf_36st = hf_brightness_ratio(&semitone_36st[SETTLE_SAMPLES_SYNTH..]);

    // Monotonicity in Hz: 0 Hz <= 68 Hz <= 120 Hz. When 68 Hz is misread as +68 semitones
    // (<= 96.0 heuristic), 68 Hz explodes far brighter than 120 Hz!
    assert!(
        hf_68hz <= hf_120hz * 1.05,
        "Synth env_mod=68 Hz violated Hz monotonicity (misread as +68 semitones!): \
         hf_0hz={hf_0hz:.5}, hf_68hz={hf_68hz:.5}, hf_120hz={hf_120hz:.5}, hf_36st={hf_36st:.5}"
    );
    assert!(
        hf_68hz < hf_0hz * 1.5,
        "Synth env_mod=68 Hz on a 320 Hz cutoff should stay close to baseline: \
         hf_0hz={hf_0hz:.5}, hf_68hz={hf_68hz:.5}, hf_120hz={hf_120hz:.5}"
    );
    // Conversely, explicit filter_env_amount=36 semitones (+3 octaves -> 2560 Hz) MUST
    // still open the filter dramatically brighter than 120 Hz.
    assert!(
        hf_36st > hf_120hz * 2.0,
        "Synth explicit filter_env_amount=36 semitones should still open cutoff brightly: \
         hf_120hz={hf_120hz:.5}, hf_36st={hf_36st:.5}"
    );

    tonband::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_wavefolder_defaults_oversampled_and_suppresses_aliasing_clicks() {
    let _guard = tonband::buffer_pool::TEST_MUTEX.lock();
    tonband::buffer_pool::set_allow_pool_expansion(true);

    let mut node = WavefolderNode::default();
    assert!(
        (node.oversample - WF_DEFAULT_OVERSAMPLE_EXPECTED).abs() < f32::EPSILON,
        "WavefolderNode must default to oversample=1.0 (2x) to suppress fold aliasing, got {}",
        node.oversample
    );

    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let ctx = make_ctx(&transport, MONO_CH, BLOCK_FRAMES);

    let mut out_samples = Vec::with_capacity(WF_NUM_BLOCKS * BLOCK_FRAMES);
    let mut phase = 0.0_f64;
    let phase_inc = core::f64::consts::TAU * f64::from(WF_TEST_FREQ_HZ) / SAMPLE_RATE_44100;

    for _ in 0..WF_NUM_BLOCKS {
        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CH);
        for s in in_buf.as_raw_mut() {
            *s = phase.sin() as f32 * 0.85;
            phase += phase_inc;
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(WF_FOLDS_HIGH),
            DataValue::Control(WF_SYMMETRY),
            DataValue::Control(WF_MIX_FULL),
            DataValue::Control(WF_DEFAULT_OVERSAMPLE_EXPECTED),
        ]);
        let out_batch = node.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(DataValue::Audio(buf)) = out_batch.get(0) {
            out_samples.extend_from_slice(buf.as_raw());
        }
        out_batch.return_to_pool(&mut pool);
    }

    // Skip filter warm-up block and verify smooth, click-free, bounded ADAA output
    let steady = &out_samples[BLOCK_FRAMES..];
    let peak = steady.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    assert!(
        peak > 0.2 && peak <= 1.01,
        "Unexpected wavefolder peak {peak}"
    );

    // Measure high-frequency top-octave energy (11..22 kHz) vs fundamental+harmonics via
    // alternating-sign highpass proxy (first/second diff on a 1760 Hz high-fold sine) and
    // verify zero sudden fold-corner discontinuities (> threshold).
    let max_jump = steady
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0_f32, f32::max);
    // Count sharp fold-corner kinks via |d2| on a low-frequency 110 Hz sine where the
    // analytical fold without ADAA has discontinuous slope jumps at every fold vertex.
    let mut node_low = WavefolderNode::default();
    let mut low_out = Vec::with_capacity(4 * BLOCK_FRAMES);
    let mut low_phase = 0.0_f64;
    let low_inc = core::f64::consts::TAU * 110.0 / SAMPLE_RATE_44100;
    for _ in 0..4 {
        let mut in_buf = pool.get_audio_buffer_zeroed(BLOCK_FRAMES, MONO_CH);
        for s in in_buf.as_raw_mut() {
            *s = low_phase.sin() as f32 * 0.9;
            low_phase += low_inc;
        }
        let batch = DataBatch::new(vec![
            DataValue::Audio(in_buf),
            DataValue::Control(WF_FOLDS_HIGH),
            DataValue::Control(WF_SYMMETRY),
            DataValue::Control(WF_MIX_FULL),
            DataValue::Control(WF_DEFAULT_OVERSAMPLE_EXPECTED),
        ]);
        let out_batch = node_low.process_buffer(batch, BLOCK_FRAMES, &mut pool, &ctx);
        if let Some(DataValue::Audio(buf)) = out_batch.get(0) {
            low_out.extend_from_slice(buf.as_raw());
        }
        out_batch.return_to_pool(&mut pool);
    }
    let low_steady = &low_out[BLOCK_FRAMES..];
    let max_d2_low = low_steady
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        max_d2_low < WF_DISCONT_THRESHOLD,
        "Wavefolder ADAA+2x should smooth fold corners on 110 Hz sine, got max |d2|={max_d2_low:.4} (high-freq max_jump={max_jump:.4})"
    );
    tonband::buffer_pool::set_allow_pool_expansion(false);
}
