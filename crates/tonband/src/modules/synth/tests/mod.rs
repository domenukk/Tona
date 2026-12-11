mod extended;

use super::{
    DEFAULT_CUTOFF_HZ, DEFAULT_LFO_DEST, DEFAULT_LFO_SHAPE, DEFAULT_LFO_SYNC,
    DEFAULT_OSC1_WAVEFORM, DEFAULT_RESONANCE, DEFAULT_SUB_LEVEL, FilterEnvMod, LFO_DEST_FILTER,
    SynthNode, SynthState, SynthVoice, SynthVoiceParams, UNIT_RATIO, ZERO_F32,
};
use crate::{data_model::Waveform, modules::voice_manager::Voice};

const TEST_MAX_VOICES_12: usize = 12;
const TEST_MAX_VOICES_8: usize = 8;
pub(super) const TEST_MAX_VOICES_4: usize = 4;
pub(super) const TEST_MAX_VOICES_2: usize = 2;
const TEST_VOICE_POOL_16: usize = 16;

pub(super) const TEST_MIDI_CHANNEL_0: u8 = 0;
pub(super) const TEST_NOTE_A3: u8 = 57;
pub(super) const TEST_NOTE_C4: u8 = 60;
pub(super) const TEST_NOTE_D4: u8 = 62;
pub(super) const TEST_NOTE_E4: u8 = 64;
const TEST_NOTE_G5: u8 = 80;

pub(super) const TEST_SPREAD_HALF: f32 = 0.5;
const TEST_SPREAD_FULL: f32 = 1.0;

const WAVE_SAW_VAL: f32 = 0.0;
pub(super) const WAVE_SQUARE_VAL: f32 = 1.0;
pub(super) const WAVE_TRIANGLE_VAL: f32 = 2.0;
const WAVE_SINE_VAL: f32 = 3.0;
const WAVE_UNKNOWN_VAL: f32 = 5.0;
const WAVE_OUT_OF_RANGE_POS: f32 = 99.0;
const WAVE_OUT_OF_RANGE_NEG: f32 = -1.0;

const LABEL_SAW: &str = "Saw";
const LABEL_SQUARE: &str = "Square";
const LABEL_TRIANGLE: &str = "Triangle";
const LABEL_SINE: &str = "Sine";
const PARAM_NONEXISTENT: &str = "nonexistent_param";
const PARAM_SUB_LEVEL_NAME: &str = "sub_level";
const PARAM_GLIDE_NAME: &str = "glide";
const PARAM_OSC2_TYPE_NAME: &str = "osc2_type";
const PARAM_OSC3_TYPE_NAME: &str = "osc3_type";
pub(super) const PARAM_WAVEFORM_ALIAS: &str = "waveform";

const EXPECTED_DRIVE_GAIN_AT_ONE: f32 = 6.0;
const TEST_DETUNE_VAL: f32 = 0.1;
const TEST_NOISE_VAL: f32 = 0.75;
const TEST_SUB_LEVEL_VAL: f32 = 0.45;
const TEST_GLIDE_VAL: f32 = 0.045;
pub(super) const FLOAT_ASSERT_EPSILON: f32 = 1e-5;

pub(super) const SAMPLE_RATE_44100: f32 = 44_100.0;
pub(super) const SAMPLE_RATE_48000_F64: f64 = 48_000.0;
pub(super) const SAMPLE_RATE_48000_F32: f32 = 48_000.0;

const VELOCITY_QUIET: f32 = 0.2;
pub(super) const VELOCITY_LOUD: f32 = 1.0;
const ENV_FAST_ATTACK_SEC: f32 = 0.005;
pub(super) const ENV_ULTRA_FAST_ATTACK_SEC: f32 = 0.001;
const ENV_SHORT_DECAY_SEC: f32 = 0.1;
pub(super) const ENV_MED_DECAY_SEC: f32 = 0.2;
const ENV_HIGH_SUSTAIN: f32 = 0.8;
const ENV_SHORT_RELEASE_SEC: f32 = 0.1;
const ENV_FAST_RELEASE_SEC: f32 = 0.05;
const TEST_INC_BASE: f32 = 0.01;
const VELOCITY_TEST_STEPS: usize = 100;
const MIN_QUIET_PEAK: f32 = 0.05;
const LOUD_TO_QUIET_RATIO: f32 = 2.0;

const SUBBLOCK_NOTE_ON_FRAME: u32 = 37;
const SUBBLOCK_NOTE_ON_IDX: usize = 37;
pub(super) const BLOCK_FRAMES_64: usize = 64;
const BLOCK_FRAMES_128: usize = 128;
pub(super) const BLOCK_FRAMES_256: usize = 256;
pub(super) const BLOCK_FRAMES_512: usize = 512;
pub(super) const BLOCK_FRAMES_1024: usize = 1024;
pub(super) const STEREO_CH: usize = 2;
const MIN_ENERGY_AFTER_NOTE_ON: f32 = 0.05;

const VCF_TEST_CUTOFF_HZ: f32 = 300.0;
const VCF_TEST_SMOOTHER_SEC: f32 = 0.001;
const VCF_TEST_ENV_MOD_OPEN_HZ: f32 = 4000.0;
const VCF_TEST_DEFAULT_DETUNE: f32 = 0.005;
const VCF_HF_START_FRAME: usize = 16;
const MIN_SUM_SQ_DENOM: f32 = 1e-12;
const MIN_HF_OPEN_BOOST_RATIO: f32 = 1.2;

/// Renders one block that starts with a `NoteOn` so voice state builds up.
pub(super) fn render_note_on_block(
    synth: &mut SynthNode,
    pool: &mut crate::graph::AudioBufferPool,
    note: u8,
    frames: usize,
) -> alloc::vec::Vec<f32> {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{DataValue, ProcessContext, node::GraphNode},
    };

    let mut inputs = synth.create_input_batch(pool);
    inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(PooledBuffer::new(
        alloc::vec![TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: TEST_MIDI_CHANNEL_0,
                note,
                velocity: VELOCITY_LOUD,
            },
        }]
    ))]);
    let ctx = ProcessContext {
        sample_rate: SAMPLE_RATE_48000_F64,
        channels: STEREO_CH,
        ..Default::default()
    };
    let out_batch = synth.process_buffer(inputs, frames, pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
        panic!("Expected audio output from SynthNode");
    };
    let raw = out_buf.as_raw().to_vec();
    out_batch.return_to_pool(pool);
    raw
}

#[test]
fn test_synth_trigger_assigns_panning() {
    let mut synth = SynthNode::new(TEST_MAX_VOICES_12);
    synth.spread = TEST_SPREAD_HALF;

    synth.trigger(TEST_NOTE_C4, TEST_MIDI_CHANNEL_0);
    assert_eq!(synth.active_voices_impl(), 1);
    assert!(synth.voice_mgr.voices[0].active);

    let initial_pan = synth.voice_mgr.voices[0].pan;
    assert!(
        (-TEST_SPREAD_HALF..=TEST_SPREAD_HALF).contains(&initial_pan),
        "Pan {initial_pan} is out of bounds"
    );

    synth.trigger(TEST_NOTE_E4, TEST_MIDI_CHANNEL_0);
    assert_eq!(synth.active_voices_impl(), 2);
    let second_pan = synth.voice_mgr.voices[1].pan;

    assert_ne!(
        initial_pan, second_pan,
        "Subsequent triggers should generate new pan values"
    );
}

#[test]
fn test_synth_voice_stealing_updates_pan() {
    let mut synth = SynthNode::new(TEST_MAX_VOICES_12);
    synth.spread = TEST_SPREAD_FULL;

    for i in 0..TEST_VOICE_POOL_16 {
        synth.trigger(TEST_NOTE_C4 + i as u8, TEST_MIDI_CHANNEL_0);
    }
    assert_eq!(synth.active_voices_impl(), TEST_MAX_VOICES_12 as u32);

    let old_pan = synth.voice_mgr.voices[0].pan;

    synth.trigger(TEST_NOTE_G5, TEST_MIDI_CHANNEL_0);

    let active_non_dying = synth
        .voice_mgr
        .voices
        .iter()
        .filter(|v| v.active && !v.dying)
        .count();
    assert_eq!(active_non_dying, TEST_MAX_VOICES_12);

    let stolen_voice = synth
        .voice_mgr
        .voices
        .iter()
        .find(|v| v.note == TEST_NOTE_G5)
        .unwrap();

    assert_ne!(
        stolen_voice.pan, old_pan,
        "Voice stealing should assign a fresh pan value"
    );
}

#[test]
fn test_synth_parameter_mapping() {
    use crate::data_model::NodeState;
    let mut state = SynthState::default();

    for (wave_val, expected_val) in [
        (WAVE_SQUARE_VAL, WAVE_SQUARE_VAL),
        (WAVE_TRIANGLE_VAL, WAVE_TRIANGLE_VAL),
        (WAVE_SINE_VAL, WAVE_SINE_VAL),
        (WAVE_SAW_VAL, WAVE_SAW_VAL),
        (WAVE_UNKNOWN_VAL, WAVE_SINE_VAL),
    ] {
        state.set_parameter(
            SynthNode::PARAM_OSC1_WAVEFORM,
            crate::graph::DataValue::Control(wave_val),
        );
        assert!(
            (state.osc1_waveform - expected_val).abs() < f32::EPSILON,
            "Expected osc1_waveform {expected_val} for input {wave_val}, got {}",
            state.osc1_waveform
        );
        let read_back = state
            .get_parameter(SynthNode::PARAM_OSC1_WAVEFORM)
            .unwrap()
            .as_control()
            .unwrap();
        assert!(
            (read_back - expected_val).abs() < f32::EPSILON,
            "Expected read_back {expected_val} for input {wave_val}, got {read_back}"
        );
    }
}

#[test]
fn test_synth_note_off_releases_voice() {
    let mut synth = SynthNode::new(TEST_MAX_VOICES_12);
    synth.trigger(TEST_NOTE_C4, TEST_MIDI_CHANNEL_0);
    assert_eq!(synth.active_voices_impl(), 1);

    synth.release(TEST_NOTE_C4, TEST_MIDI_CHANNEL_0);
    let releasing_count = synth
        .voice_mgr
        .voices
        .iter()
        .filter(|v| v.env.state == crate::dsp::EnvelopeState::Release)
        .count();
    assert_eq!(
        releasing_count, 1,
        "Released voice should have envelope in Release state"
    );
}

#[test]
fn test_synth_default_state_values() {
    use crate::data_model::NodeState;
    let state = SynthState::default();

    assert!((state.osc1_waveform - DEFAULT_OSC1_WAVEFORM).abs() < f32::EPSILON);
    assert!((state.cutoff - DEFAULT_CUTOFF_HZ).abs() < f32::EPSILON);
    assert!((state.resonance - DEFAULT_RESONANCE).abs() < f32::EPSILON);
    assert!(state.get_parameter(SynthNode::PARAM_CUTOFF).is_some());
    assert!(state.get_parameter(PARAM_NONEXISTENT).is_none());
}

#[test]
fn test_lfo_shape_parameter_accepted_by_state() {
    use crate::data_model::NodeState;
    let mut state = SynthState::default();

    assert!(
        (state.lfo_shape - DEFAULT_LFO_SHAPE).abs() < f32::EPSILON,
        "lfo_shape default should be {DEFAULT_LFO_SHAPE} (Sine), got {}",
        state.lfo_shape
    );

    for (value, label) in [
        (WAVE_SAW_VAL, LABEL_SAW),
        (WAVE_SQUARE_VAL, LABEL_SQUARE),
        (WAVE_TRIANGLE_VAL, LABEL_TRIANGLE),
        (WAVE_SINE_VAL, LABEL_SINE),
    ] {
        state.set_parameter(
            SynthNode::PARAM_LFO_SHAPE,
            crate::graph::DataValue::Control(value),
        );
        let got = state
            .get_parameter(SynthNode::PARAM_LFO_SHAPE)
            .expect("lfo_shape should be a recognised parameter")
            .as_control()
            .expect("should be Control");
        assert!(
            (got - value).abs() < f32::EPSILON,
            "lfo_shape should be {value} ({label}), got {got}"
        );
    }
}

#[test]
fn test_lfo_dest_and_sync_parameters_accepted_by_state() {
    use crate::data_model::NodeState;
    let mut state = SynthState::default();

    assert!(
        (state.lfo_dest - DEFAULT_LFO_DEST).abs() < f32::EPSILON,
        "lfo_dest default should be {DEFAULT_LFO_DEST}, got {}",
        state.lfo_dest
    );
    assert!(
        (state.lfo_sync - DEFAULT_LFO_SYNC).abs() < f32::EPSILON,
        "lfo_sync default should be {DEFAULT_LFO_SYNC}, got {}",
        state.lfo_sync
    );

    let filter_dest = LFO_DEST_FILTER as f32;
    state.set_parameter(
        SynthNode::PARAM_LFO_DEST,
        crate::graph::DataValue::Control(filter_dest),
    );
    assert!(
        (state
            .get_parameter(SynthNode::PARAM_LFO_DEST)
            .unwrap()
            .as_control()
            .unwrap()
            - filter_dest)
            .abs()
            < f32::EPSILON
    );

    state.set_parameter(
        SynthNode::PARAM_LFO_SYNC,
        crate::graph::DataValue::Control(UNIT_RATIO),
    );
    assert!(
        (state
            .get_parameter(SynthNode::PARAM_LFO_SYNC)
            .unwrap()
            .as_control()
            .unwrap()
            - UNIT_RATIO)
            .abs()
            < f32::EPSILON
    );
}

#[test]
fn test_build_voice_params_uses_dynamic_lfo_waveform() {
    let mut synth = SynthNode::new(TEST_MAX_VOICES_4);

    let params = synth.build_voice_params();
    assert_eq!(params.lfo_waveform, Waveform::Sine);

    synth.lfo_shape = WAVE_SAW_VAL;
    let params = synth.build_voice_params();
    assert_eq!(params.lfo_waveform, Waveform::Saw);

    synth.lfo_shape = WAVE_SQUARE_VAL;
    let params = synth.build_voice_params();
    assert_eq!(params.lfo_waveform, Waveform::Square);

    synth.lfo_shape = WAVE_TRIANGLE_VAL;
    let params = synth.build_voice_params();
    assert_eq!(params.lfo_waveform, Waveform::Triangle);
}

#[test]
fn test_drive_gain_scales_correctly() {
    let mut synth = SynthNode::new(TEST_MAX_VOICES_4);

    synth.drive = ZERO_F32;
    let params = synth.build_voice_params();
    assert!(
        (params.drive_gain - UNIT_RATIO).abs() < f32::EPSILON,
        "drive=0 should produce gain=1.0, got {}",
        params.drive_gain
    );

    synth.drive = UNIT_RATIO;
    let params = synth.build_voice_params();
    assert!(
        (params.drive_gain - EXPECTED_DRIVE_GAIN_AT_ONE).abs() < f32::EPSILON,
        "drive=1.0 should produce gain={EXPECTED_DRIVE_GAIN_AT_ONE}, got {}",
        params.drive_gain
    );
}

#[test]
fn test_detune_propagated_to_voice_params() {
    let mut synth = SynthNode::new(TEST_MAX_VOICES_4);

    synth.detune = TEST_DETUNE_VAL;
    let params = synth.build_voice_params();
    assert!(
        params.osc2_detune_ratio < UNIT_RATIO && params.osc3_detune_ratio > UNIT_RATIO,
        "detune should propagate to osc2_detune_ratio ({}) and osc3_detune_ratio ({})",
        params.osc2_detune_ratio,
        params.osc3_detune_ratio
    );
}

#[test]
fn test_waveform_resolution_out_of_range_defaults_to_saw() {
    let mut synth = SynthNode::new(TEST_MAX_VOICES_4);

    synth.osc1_waveform = WAVE_OUT_OF_RANGE_POS;
    let params = synth.build_voice_params();
    assert_eq!(
        params.osc1_waveform,
        Waveform::Saw,
        "Out-of-range selector should default to Saw"
    );

    synth.osc1_waveform = WAVE_OUT_OF_RANGE_NEG;
    let params = synth.build_voice_params();
    assert_eq!(
        params.osc1_waveform,
        Waveform::Saw,
        "Negative selector should default to Saw"
    );
}

#[test]
fn test_voice_params_noise_propagated() {
    let mut synth = SynthNode::new(TEST_MAX_VOICES_4);

    synth.noise = TEST_NOISE_VAL;
    let params = synth.build_voice_params();
    assert!(
        (params.noise - TEST_NOISE_VAL).abs() < f32::EPSILON,
        "noise should propagate: expected {TEST_NOISE_VAL}, got {}",
        params.noise
    );
}

#[test]
fn test_synth_node_velocity_scaling() {
    let mut voice_quiet = SynthVoice::default();
    let mut voice_loud = SynthVoice::default();

    voice_quiet.env.set_params(
        ENV_FAST_ATTACK_SEC,
        ENV_SHORT_DECAY_SEC,
        ENV_HIGH_SUSTAIN,
        ENV_SHORT_RELEASE_SEC,
        SAMPLE_RATE_44100,
    );
    voice_loud.env.set_params(
        ENV_FAST_ATTACK_SEC,
        ENV_SHORT_DECAY_SEC,
        ENV_HIGH_SUSTAIN,
        ENV_SHORT_RELEASE_SEC,
        SAMPLE_RATE_44100,
    );

    voice_quiet.trigger_note(
        TEST_NOTE_C4,
        TEST_MIDI_CHANNEL_0,
        VELOCITY_QUIET,
        SAMPLE_RATE_44100,
    );
    voice_loud.trigger_note(
        TEST_NOTE_C4,
        TEST_MIDI_CHANNEL_0,
        VELOCITY_LOUD,
        SAMPLE_RATE_44100,
    );

    assert!((voice_quiet.velocity - VELOCITY_QUIET).abs() < f32::EPSILON);
    assert!((voice_loud.velocity - VELOCITY_LOUD).abs() < f32::EPSILON);

    let params = SynthVoiceParams {
        osc2_detune_ratio: UNIT_RATIO,
        osc3_detune_ratio: UNIT_RATIO,
        lfo_depth: ZERO_F32,
        lfo_dest_idx: super::LFO_DEST_PITCH,
        lfo_waveform: Waveform::Sine,
        vibrato_rate: ZERO_F32,
        vibrato_depth: ZERO_F32,
        vibrato_delay: ZERO_F32,
        pitch_env_amount: ZERO_F32,
        inv_sr: UNIT_RATIO / SAMPLE_RATE_44100,
        env_mod: FilterEnvMod::Hz(ZERO_F32),
        env_mod_explicit: false,
        filter_keytrack: ZERO_F32,
        noise: ZERO_F32,
        pwm: TEST_SPREAD_HALF,
        osc1_waveform: Waveform::Saw,
        osc2_waveform: Waveform::Saw,
        osc3_waveform: Waveform::Saw,
        sub_level: DEFAULT_SUB_LEVEL,
        glide_coeff: UNIT_RATIO,
        drive_gain: UNIT_RATIO,
        gain: UNIT_RATIO,
        pressure: ZERO_F32,
        timbre: ZERO_F32,
    };

    let mut quiet_max = ZERO_F32;
    let mut loud_max = ZERO_F32;
    for _ in 0..VELOCITY_TEST_STEPS {
        let (q_drv, q_amp, _, _) = SynthNode::generate_mixed_oscillator_signal_scalar(
            &mut voice_quiet,
            ZERO_F32,
            TEST_INC_BASE,
            &params,
        );
        let (l_drv, l_amp, _, _) = SynthNode::generate_mixed_oscillator_signal_scalar(
            &mut voice_loud,
            ZERO_F32,
            TEST_INC_BASE,
            &params,
        );
        quiet_max = quiet_max.max((q_drv * q_amp).abs());
        loud_max = loud_max.max((l_drv * l_amp).abs());
    }

    assert!(
        quiet_max > MIN_QUIET_PEAK,
        "Quiet note must produce sound, got {quiet_max}"
    );
    assert!(
        loud_max > quiet_max * LOUD_TO_QUIET_RATIO,
        "Loud velocity must produce significantly higher output (loud={loud_max}, quiet={quiet_max})"
    );
}

#[test]
fn test_synth_subblock_note_timing_accuracy() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, NodeId, ProcessContext, Transport, node::GraphNode},
    };

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut synth = SynthNode::new(TEST_MAX_VOICES_8);
    synth.attack = ENV_ULTRA_FAST_ATTACK_SEC;
    synth.decay = ENV_MED_DECAY_SEC;
    synth.sustain = UNIT_RATIO;
    synth.release = ENV_FAST_RELEASE_SEC;

    let mut pool = AudioBufferPool::new();
    let mut inputs = synth.create_input_batch(&mut pool);
    inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(PooledBuffer::new(
        alloc::vec![TimedMidiEvent {
            timing: SUBBLOCK_NOTE_ON_FRAME,
            event: MidiEvent::NoteOn {
                channel: TEST_MIDI_CHANNEL_0,
                note: TEST_NOTE_C4,
                velocity: VELOCITY_LOUD,
            },
        }]
    ))]);

    let transport = Transport::default();
    let ctx = ProcessContext {
        sample_rate: SAMPLE_RATE_48000_F64,
        transport: &transport,
        delta_time: BLOCK_FRAMES_128 as f32 / SAMPLE_RATE_48000_F32,
        channels: STEREO_CH,
        node_id: NodeId::default(),
        precision: crate::graph::context::ProcessingPrecision::F32,
        status_queue: None,
        ipc_status_queue: None,
        auto_bypass_active: false,
        visualizer_config: crate::graph::context::VisualizerConfig::default(),
        subsystem_mask: crate::graph::RenderSubsystemMask::LIVE_ALL,
        budget_start_time: None,
        budget_micros: u64::MAX,
        hardware_input: None,
        realtime_safety_checks: false,
        param_slices: &crate::graph::context::EMPTY_PARAM_SLICES,
        parameters: &[],
        parameter_registry: &[],
        active_take: None,
    };

    let out_batch = synth.process_buffer(inputs, BLOCK_FRAMES_128, &mut pool, &ctx);
    let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
        panic!("Expected audio output from SynthNode");
    };
    let raw = out_buf.as_raw();
    for f in 0..SUBBLOCK_NOTE_ON_IDX {
        assert!(
            raw[f * STEREO_CH].abs() <= f32::EPSILON,
            "SynthNode frame {f} before NoteOn@{SUBBLOCK_NOTE_ON_IDX} must be 0.0"
        );
    }
    let energy_after: f32 = (SUBBLOCK_NOTE_ON_IDX..BLOCK_FRAMES_128)
        .map(|f| raw[f * STEREO_CH].abs())
        .sum();
    assert!(
        energy_after > MIN_ENERGY_AFTER_NOTE_ON,
        "SynthNode must produce signal starting at frame {SUBBLOCK_NOTE_ON_IDX}, got {energy_after}"
    );
    out_batch.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_synth_vcf_before_vca_and_filter_envelope() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, NodeId, ProcessContext, Transport, node::GraphNode},
    };

    crate::buffer_pool::set_allow_pool_expansion(true);
    let render_with_filter_env = |filter_env_amt: f32| -> f32 {
        let mut synth = SynthNode::new(TEST_MAX_VOICES_8);
        synth.cutoff = VCF_TEST_CUTOFF_HZ;
        synth.cutoff_smoother = crate::dsp::ParameterSmoother::new_with_time_constant(
            VCF_TEST_CUTOFF_HZ,
            VCF_TEST_SMOOTHER_SEC,
            SAMPLE_RATE_48000_F64,
        );
        synth.resonance = ZERO_F32;
        synth.resonance_smoother = crate::dsp::ParameterSmoother::new_with_time_constant(
            ZERO_F32,
            VCF_TEST_SMOOTHER_SEC,
            SAMPLE_RATE_48000_F64,
        );
        synth.filter_attack = ENV_ULTRA_FAST_ATTACK_SEC;
        synth.filter_decay = ENV_SHORT_DECAY_SEC;
        synth.filter_sustain = UNIT_RATIO;
        synth.filter_env_amount = filter_env_amt;

        let mut pool = AudioBufferPool::new();
        let mut inputs = synth.create_input_batch(&mut pool);
        inputs.0 = PooledBuffer::new(alloc::vec![
            DataValue::Midi(PooledBuffer::new(alloc::vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: TEST_MIDI_CHANNEL_0,
                    note: TEST_NOTE_C4,
                    velocity: VELOCITY_LOUD,
                },
            }])),
            DataValue::Control(VCF_TEST_DEFAULT_DETUNE),
            DataValue::Control(VCF_TEST_CUTOFF_HZ),
            DataValue::Control(ZERO_F32),
            DataValue::Control(filter_env_amt),
        ]);

        let transport = Transport::default();
        let ctx = ProcessContext {
            sample_rate: SAMPLE_RATE_48000_F64,
            transport: &transport,
            delta_time: BLOCK_FRAMES_128 as f32 / SAMPLE_RATE_48000_F32,
            channels: STEREO_CH,
            node_id: NodeId::default(),
            precision: crate::graph::context::ProcessingPrecision::F32,
            status_queue: None,
            ipc_status_queue: None,
            auto_bypass_active: false,
            visualizer_config: crate::graph::context::VisualizerConfig::default(),
            subsystem_mask: crate::graph::RenderSubsystemMask::LIVE_ALL,
            budget_start_time: None,
            budget_micros: u64::MAX,
            hardware_input: None,
            realtime_safety_checks: false,
            param_slices: &crate::graph::context::EMPTY_PARAM_SLICES,
            parameters: &[],
            parameter_registry: &[],
            active_take: None,
        };

        let out_batch = synth.process_buffer(inputs, BLOCK_FRAMES_128, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out_batch.get(0) else {
            panic!("Expected audio output from SynthNode");
        };
        let raw = out_buf.as_raw();
        let mut diff_sq = ZERO_F32;
        let mut sum_sq = ZERO_F32;
        for f in VCF_HF_START_FRAME..BLOCK_FRAMES_128 {
            let s = raw[f * STEREO_CH];
            let d = s - raw[(f - 1) * STEREO_CH];
            sum_sq += s * s;
            diff_sq += d * d;
        }
        let hf_ratio = libm::sqrtf(diff_sq / sum_sq.max(MIN_SUM_SQ_DENOM));
        out_batch.return_to_pool(&mut pool);
        hf_ratio
    };

    let hf_closed = render_with_filter_env(ZERO_F32);
    let hf_opened = render_with_filter_env(VCF_TEST_ENV_MOD_OPEN_HZ);
    crate::buffer_pool::set_allow_pool_expansion(false);
    assert!(
        hf_opened > hf_closed * MIN_HF_OPEN_BOOST_RATIO,
        "Dedicated filter envelope must open VCF cutoff and boost HF content ({hf_opened} vs {hf_closed})"
    );
}

#[test]
fn test_synth_sub_level_glide_and_osc_type_aliases() {
    use crate::graph::DataValue;
    let mut synth = SynthNode::new(TEST_MAX_VOICES_4);
    synth.set_parameter_impl(PARAM_SUB_LEVEL_NAME, DataValue::Control(TEST_SUB_LEVEL_VAL));
    synth.set_parameter_impl(PARAM_GLIDE_NAME, DataValue::Control(TEST_GLIDE_VAL));
    synth.set_parameter_impl(PARAM_OSC2_TYPE_NAME, DataValue::Control(WAVE_SQUARE_VAL));
    synth.set_parameter_impl(PARAM_OSC3_TYPE_NAME, DataValue::Control(WAVE_TRIANGLE_VAL));
    assert_eq!(
        synth
            .get_parameter_impl(PARAM_SUB_LEVEL_NAME)
            .and_then(|v| v.as_control()),
        Some(TEST_SUB_LEVEL_VAL)
    );
    assert_eq!(
        synth
            .get_parameter_impl(PARAM_GLIDE_NAME)
            .and_then(|v| v.as_control()),
        Some(TEST_GLIDE_VAL)
    );
    let params = synth.build_voice_params();
    assert!((params.sub_level - TEST_SUB_LEVEL_VAL).abs() < FLOAT_ASSERT_EPSILON);
    assert!(params.glide_coeff > ZERO_F32 && params.glide_coeff < UNIT_RATIO);
    assert_eq!(params.osc2_waveform, Waveform::Square);
    assert_eq!(params.osc3_waveform, Waveform::Triangle);
}
