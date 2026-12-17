use super::{
    super::{
        DEFAULT_CUTOFF_HZ, DEFAULT_RESONANCE, LFO_DEST_PWM, SynthNode, SynthVoice, UNIT_RATIO,
        ZERO_F32,
    },
    BLOCK_FRAMES_64, BLOCK_FRAMES_256, BLOCK_FRAMES_512, BLOCK_FRAMES_1024, ENV_MED_DECAY_SEC,
    ENV_ULTRA_FAST_ATTACK_SEC, FLOAT_ASSERT_EPSILON, PARAM_WAVEFORM_ALIAS, SAMPLE_RATE_44100,
    SAMPLE_RATE_48000_F32, SAMPLE_RATE_48000_F64, STEREO_CH, TEST_MAX_VOICES_2, TEST_MAX_VOICES_4,
    TEST_MIDI_CHANNEL_0, TEST_NOTE_A3, TEST_NOTE_C4, TEST_NOTE_D4, TEST_NOTE_E4, TEST_SPREAD_HALF,
    VELOCITY_LOUD, WAVE_SQUARE_VAL, WAVE_TRIANGLE_VAL, render_note_on_block,
};
use crate::modules::voice_manager::Voice;

const INITIAL_CUTOFF_TEST_HZ: f32 = 750.0;
const INITIAL_CUTOFF_TOLERANCE_HZ: f32 = 1.0;

const RESET_TOLERANCE: f32 = 1e-6;

const STACCATO_DECAY_SEC: f32 = 0.015;
const STACCATO_RELEASE_SEC: f32 = 0.010;
const STACCATO_FILTER_ATTACK_SEC: f32 = 0.025;
const STACCATO_FILTER_DECAY_SEC: f32 = 0.400;
const STACCATO_FILTER_SUSTAIN: f32 = 0.85;
const STACCATO_FILTER_RELEASE_SEC: f32 = 0.400;
const STACCATO_DECAY_STEPS: usize = 2000;
const SVF_DUMMY_INPUT: f32 = 0.5;
const SVF_DUMMY_A1: f32 = 0.2;
const SVF_DUMMY_A2: f32 = 0.1;
const SVF_DUMMY_A3: f32 = 0.05;
const MAX_FIRST_FILTER_ENV_SAMPLE: f32 = 0.05;
const SVF_RESET_EPSILON: f32 = 1e-6;

const RETRIGGER_ATTACK_SEC: f32 = 0.010;
const RETRIGGER_SUSTAIN: f32 = 0.7;
const RETRIGGER_STEPS: usize = 600;
const MIN_LEVEL_BEFORE_RETRIGGER: f32 = 0.3;
const RETRIGGER_CONTINUITY_TOLERANCE: f32 = 0.05;

const RES_BELOW_ONE: f32 = 0.999;
const RES_AT_ONE: f32 = 1.0;
const RES_ABOVE_ONE: f32 = 1.01;
const MAX_Q_CLIFF_DELTA: f32 = 0.02;
const CUSTOM_VEL_TO_CUTOFF_ST: f32 = 36.0;
const MIN_EXPECTED_CUTOFF_OFFSET_ST: f32 = 10.0;

const TIMBRE_TEST_CUTOFF_HZ: f32 = 1800.0;
const TIMBRE_TEST_ENV_MOD_HZ: f32 = 600.0;
const TIMBRE_TEST_HIGH: f32 = 0.90;
const MIN_TIMBRE_DIFF_RMS: f32 = 0.01;

const PWM_TEST_LFO_RATE_HZ: f32 = 6.0;
const PWM_TEST_LFO_DEPTH: f32 = 0.8;
const MIN_PWM_LFO_MAX_DIFF: f32 = 0.02;

#[test]
fn test_synth_initial_cutoff_does_not_slew_from_20khz() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, NodeId, ProcessContext, Transport, node::GraphNode},
    };

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut synth = SynthNode::new(TEST_MAX_VOICES_4);
    synth.set_parameter(
        SynthNode::PARAM_CUTOFF,
        DataValue::Control(INITIAL_CUTOFF_TEST_HZ),
    );
    synth.set_parameter(PARAM_WAVEFORM_ALIAS, DataValue::Control(WAVE_TRIANGLE_VAL));
    assert_eq!(
        synth
            .get_parameter_impl(PARAM_WAVEFORM_ALIAS)
            .and_then(|v| v.as_control()),
        Some(WAVE_TRIANGLE_VAL)
    );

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
        DataValue::Control(INITIAL_CUTOFF_TEST_HZ),
    ]);

    let transport = Transport::default();
    let ctx = ProcessContext {
        sample_rate: SAMPLE_RATE_48000_F64,
        transport: &transport,
        delta_time: BLOCK_FRAMES_64 as f32 / SAMPLE_RATE_48000_F32,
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

    let out_batch = synth.process_buffer(inputs, BLOCK_FRAMES_64, &mut pool, &ctx);
    assert!(
        (synth.cutoff_smoother.current - INITIAL_CUTOFF_TEST_HZ).abs()
            < INITIAL_CUTOFF_TOLERANCE_HZ,
        "Expected cutoff_smoother to initialize directly at {INITIAL_CUTOFF_TEST_HZ} Hz, got {}",
        synth.cutoff_smoother.current
    );
    out_batch.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_synth_reset_restores_fresh_voice_state() {
    use crate::graph::{AudioBufferPool, node::GraphNode};

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut used = SynthNode::new(TEST_MAX_VOICES_4);
    render_note_on_block(&mut used, &mut pool, TEST_NOTE_A3, BLOCK_FRAMES_256);
    render_note_on_block(&mut used, &mut pool, TEST_NOTE_A3, BLOCK_FRAMES_256);
    assert!(
        used.active_voices_impl() > 0,
        "NoteOn must leave active voices before reset"
    );
    used.reset();
    assert_eq!(
        used.active_voices_impl(),
        0,
        "Reset must silence all voices"
    );
    let after_reset = render_note_on_block(&mut used, &mut pool, TEST_NOTE_A3, BLOCK_FRAMES_256);

    let mut fresh = SynthNode::new(TEST_MAX_VOICES_4);
    let expected = render_note_on_block(&mut fresh, &mut pool, TEST_NOTE_A3, BLOCK_FRAMES_256);

    for (i, (got, want)) in after_reset.iter().zip(&expected).enumerate() {
        assert!(
            (got - want).abs() <= RESET_TOLERANCE,
            "Sample {i} after reset ({got}) must match a fresh synth ({want})"
        );
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_synth_staccato_idle_voice_resets_filter_env_and_filter_state() {
    let mut voice = SynthVoice::default();
    voice.env.set_params(
        ENV_ULTRA_FAST_ATTACK_SEC,
        STACCATO_DECAY_SEC,
        ZERO_F32,
        STACCATO_RELEASE_SEC,
        SAMPLE_RATE_44100,
    );
    voice.filter_env.set_params(
        STACCATO_FILTER_ATTACK_SEC,
        STACCATO_FILTER_DECAY_SEC,
        STACCATO_FILTER_SUSTAIN,
        STACCATO_FILTER_RELEASE_SEC,
        SAMPLE_RATE_44100,
    );

    voice.trigger_note(
        TEST_NOTE_C4,
        TEST_MIDI_CHANNEL_0,
        VELOCITY_LOUD,
        SAMPLE_RATE_44100,
    );
    for _ in 0..STACCATO_DECAY_STEPS {
        assert!(voice.env.process().is_finite());
        assert!(voice.filter_env.process().is_finite());
        assert!(
            voice
                .filter
                .process_sample(SVF_DUMMY_INPUT, SVF_DUMMY_A1, SVF_DUMMY_A2, SVF_DUMMY_A3)
                .is_finite()
        );
        assert!(
            voice
                .filter2
                .process_sample(SVF_DUMMY_INPUT, SVF_DUMMY_A1, SVF_DUMMY_A2, SVF_DUMMY_A3)
                .is_finite()
        );
    }
    assert!(
        voice.is_idle(),
        "Amp envelope with sustain=0 must reach Idle after decay"
    );
    assert!(
        voice.filter_env.current_level > TEST_SPREAD_HALF,
        "Filter envelope with longer decay/sustain is still elevated when amp env reaches Idle"
    );

    voice.trigger_note(
        TEST_NOTE_E4,
        TEST_MIDI_CHANNEL_0,
        VELOCITY_LOUD,
        SAMPLE_RATE_44100,
    );
    let first_filter_sample = voice.filter_env.process();
    assert!(
        first_filter_sample < MAX_FIRST_FILTER_ENV_SAMPLE,
        "Retriggered idle voice must restart filter_env from 0.0 for full staccato snap, got {first_filter_sample}"
    );
    assert!(
        voice.filter.ic1eq.abs() < SVF_RESET_EPSILON
            && voice.filter2.ic1eq.abs() < SVF_RESET_EPSILON,
        "Retriggered idle voice must clear residual SVF integrator state"
    );
}

#[test]
fn test_synth_retrigger_active_voice_preserves_envelope_continuity() {
    let mut voice = SynthVoice::default();
    voice.env.set_params(
        RETRIGGER_ATTACK_SEC,
        ENV_MED_DECAY_SEC,
        RETRIGGER_SUSTAIN,
        ENV_MED_DECAY_SEC,
        SAMPLE_RATE_44100,
    );
    voice.filter_env.set_params(
        RETRIGGER_ATTACK_SEC,
        ENV_MED_DECAY_SEC,
        TEST_SPREAD_HALF,
        ENV_MED_DECAY_SEC,
        SAMPLE_RATE_44100,
    );

    voice.trigger_note(
        TEST_NOTE_C4,
        TEST_MIDI_CHANNEL_0,
        VELOCITY_LOUD,
        SAMPLE_RATE_44100,
    );
    for _ in 0..RETRIGGER_STEPS {
        assert!(voice.env.process().is_finite());
        assert!(voice.filter_env.process().is_finite());
    }
    let level_before = voice.env.current_level;
    assert!(
        level_before > MIN_LEVEL_BEFORE_RETRIGGER,
        "Voice must have significant envelope level before retrigger, got {level_before}"
    );

    voice.trigger_note(
        TEST_NOTE_D4,
        TEST_MIDI_CHANNEL_0,
        VELOCITY_LOUD,
        SAMPLE_RATE_44100,
    );
    let level_after = voice.env.current_level;
    assert!(
        (level_after - level_before).abs() < RETRIGGER_CONTINUITY_TOLERANCE,
        "Retriggering an audible voice must preserve envelope level continuity (before={level_before}, after={level_after})"
    );
}

#[test]
fn test_synth_resonance_q_is_continuous_and_monotonic_across_one() {
    let q_below = UNIT_RATIO / SynthNode::compute_resonance_damping(RES_BELOW_ONE);
    let q_at = UNIT_RATIO / SynthNode::compute_resonance_damping(RES_AT_ONE);
    let q_above = UNIT_RATIO / SynthNode::compute_resonance_damping(RES_ABOVE_ONE);
    assert!(
        (q_at - q_below).abs() < MAX_Q_CLIFF_DELTA,
        "Q cliff near 1.0: {q_below} -> {q_at}"
    );
    assert!(
        q_above > q_at,
        "Q above 1.0 must continue increasing monotonically: {q_at} -> {q_above}"
    );

    let mut synth = SynthNode::new(TEST_MAX_VOICES_2);
    synth.velocity_matrix.vel_to_cutoff_st = CUSTOM_VEL_TO_CUTOFF_ST;
    synth.trigger(TEST_NOTE_C4, TEST_MIDI_CHANNEL_0);
    assert!(
        synth
            .voice_mgr
            .voices
            .iter()
            .any(|v| v.active && v.vel_mod.cutoff_offset_st > MIN_EXPECTED_CUTOFF_OFFSET_ST),
        "SynthVoice trigger_note must evaluate SynthNode's custom velocity_matrix"
    );
}

#[test]
fn test_synth_timbre_parameter_enriches_harmonics_and_filter_on_standard_notes() {
    use crate::graph::AudioBufferPool;

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let render_with_timbre =
        |timbre_val: f32, pool: &mut AudioBufferPool| -> alloc::vec::Vec<f32> {
            let mut synth = SynthNode::new(TEST_MAX_VOICES_4);
            synth.cutoff = TIMBRE_TEST_CUTOFF_HZ;
            synth.env_mod = TIMBRE_TEST_ENV_MOD_HZ;
            synth.timbre = timbre_val;
            render_note_on_block(&mut synth, pool, TEST_NOTE_C4, BLOCK_FRAMES_512)
        };

    let out_dark = render_with_timbre(ZERO_F32, &mut pool);
    let out_bright = render_with_timbre(TIMBRE_TEST_HIGH, &mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);

    let mut diff_sq_sum = ZERO_F32;
    let mut hf_dark_sq = ZERO_F32;
    let mut hf_bright_sq = ZERO_F32;
    for f in 1..BLOCK_FRAMES_512 {
        let s_dark = out_dark[f * STEREO_CH];
        let s_bright = out_bright[f * STEREO_CH];
        let diff = s_bright - s_dark;
        diff_sq_sum += diff * diff;

        let d_dark = s_dark - out_dark[(f - 1) * STEREO_CH];
        let d_bright = s_bright - out_bright[(f - 1) * STEREO_CH];
        hf_dark_sq += d_dark * d_dark;
        hf_bright_sq += d_bright * d_bright;
    }
    let diff_rms = libm::sqrtf(diff_sq_sum / BLOCK_FRAMES_512 as f32);
    assert!(
        diff_rms > MIN_TIMBRE_DIFF_RMS,
        "Non-MPE SynthNode timbre=0.90 must significantly alter rendered audio vs timbre=0.0 (diff_rms={diff_rms})"
    );
    assert!(
        hf_bright_sq > hf_dark_sq,
        "Higher timbre must increase high-frequency harmonic energy (bright={hf_bright_sq}, dark={hf_dark_sq})"
    );
}

#[test]
fn test_synth_lfo_pwm_destination_modulates_pulse_timbre() {
    use crate::graph::AudioBufferPool;

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let render_square_lfo = |lfo_depth: f32, pool: &mut AudioBufferPool| -> alloc::vec::Vec<f32> {
        let mut synth = SynthNode::new(TEST_MAX_VOICES_4);
        synth.osc1_waveform = WAVE_SQUARE_VAL;
        synth.osc2_waveform = WAVE_SQUARE_VAL;
        synth.osc3_waveform = WAVE_SQUARE_VAL;
        synth.lfo_dest = LFO_DEST_PWM as f32;
        synth.lfo_rate = PWM_TEST_LFO_RATE_HZ;
        synth.lfo_depth = lfo_depth;
        render_note_on_block(&mut synth, pool, TEST_NOTE_C4, BLOCK_FRAMES_1024)
    };

    let out_static = render_square_lfo(ZERO_F32, &mut pool);
    let out_pwm = render_square_lfo(PWM_TEST_LFO_DEPTH, &mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);

    let max_diff = out_static
        .iter()
        .zip(&out_pwm)
        .map(|(a, b)| (a - b).abs())
        .fold(ZERO_F32, f32::max);
    assert!(
        max_diff > MIN_PWM_LFO_MAX_DIFF,
        "LFO destination 3 (PWM) must modulate pulse width on square oscillators (max_diff={max_diff})"
    );
}

#[test]
fn test_cc71_resonance_parameter_lock_in_synth_poly_synth_and_voice_manager() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, ProcessContext, node::GraphNode},
        modules::poly_synth::PolySynthNode,
    };

    const CC_RESONANCE: u8 = 71;
    const CC_CUTOFF: u8 = 74;
    const TARGET_RES: f32 = 0.82;
    const TARGET_CUTOFF_NORM: f32 = 0.5;
    const EXPECTED_CUTOFF_HZ: f32 = 632.4555;
    const CUTOFF_HZ_TOLERANCE: f32 = 0.5;
    const MPE_CH: u8 = 3;

    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext {
        sample_rate: SAMPLE_RATE_48000_F64,
        channels: STEREO_CH,
        ..Default::default()
    };

    // 1. SynthNode + VoiceManager: NoteOn followed by CC 71 and CC 74 at timing 0
    let mut synth = SynthNode::new(TEST_MAX_VOICES_4);
    let mut synth_inputs = synth.create_input_batch(&mut pool);
    synth_inputs.0 = PooledBuffer::new(alloc::vec![
        DataValue::Midi(PooledBuffer::new(alloc::vec![
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: MPE_CH,
                    note: TEST_NOTE_C4,
                    velocity: VELOCITY_LOUD,
                },
            },
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: MPE_CH,
                    controller: CC_RESONANCE,
                    value: TARGET_RES,
                },
            },
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: MPE_CH,
                    controller: CC_CUTOFF,
                    value: TARGET_CUTOFF_NORM,
                },
            },
        ])),
        DataValue::Control(DEFAULT_CUTOFF_HZ),
        DataValue::Control(DEFAULT_RESONANCE),
    ]);
    let synth_out = synth.process_buffer(synth_inputs, BLOCK_FRAMES_64, &mut pool, &ctx);
    synth_out.return_to_pool(&mut pool);
    assert!(
        (synth.resonance - TARGET_RES).abs() < FLOAT_ASSERT_EPSILON,
        "SynthNode must update resonance from CC 71, got {}",
        synth.resonance
    );
    assert!(
        (synth.cutoff - EXPECTED_CUTOFF_HZ).abs() < CUTOFF_HZ_TOLERANCE,
        "SynthNode must update cutoff from CC 74, got {}",
        synth.cutoff
    );
    // Block 2 with unchanged constant control inputs must preserve CC 71 / CC 74 locks
    let mut synth_inputs2 = synth.create_input_batch(&mut pool);
    synth_inputs2.0 = PooledBuffer::new(alloc::vec![
        DataValue::None,
        DataValue::Control(DEFAULT_CUTOFF_HZ),
        DataValue::Control(DEFAULT_RESONANCE),
    ]);
    let synth_out2 = synth.process_buffer(synth_inputs2, BLOCK_FRAMES_64, &mut pool, &ctx);
    synth_out2.return_to_pool(&mut pool);
    assert!(
        (synth.resonance - TARGET_RES).abs() < FLOAT_ASSERT_EPSILON
            && (synth.cutoff - EXPECTED_CUTOFF_HZ).abs() < CUTOFF_HZ_TOLERANCE,
        "Unchanged constant inputs must not clobber CC 71/74 locks on subsequent blocks"
    );
    let active_voice = synth
        .voice_mgr
        .voices
        .iter()
        .find(|v| v.is_active() && v.channel() == MPE_CH)
        .expect("MPE channel 3 voice must be active");
    assert!(
        (active_voice.resonance - TARGET_RES).abs() < FLOAT_ASSERT_EPSILON,
        "VoiceManager must dispatch CC 71 resonance to active voice on matching channel"
    );

    // 2. PolySynthNode: NoteOn followed by CC 71 at timing 0
    let mut poly = PolySynthNode::new(TEST_MAX_VOICES_4);
    poly.activate_impl(SAMPLE_RATE_48000_F64, BLOCK_FRAMES_64);
    let mut poly_inputs = poly.create_input_batch(&mut pool);
    poly_inputs.0 = PooledBuffer::new(alloc::vec![DataValue::Midi(PooledBuffer::new(
        alloc::vec![
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: MPE_CH,
                    note: TEST_NOTE_C4,
                    velocity: VELOCITY_LOUD,
                },
            },
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::ControlChange {
                    channel: MPE_CH,
                    controller: CC_RESONANCE,
                    value: TARGET_RES,
                },
            },
        ]
    ))]);
    let poly_out = poly.process_buffer(poly_inputs, BLOCK_FRAMES_64, &mut pool, &ctx);
    poly_out.return_to_pool(&mut pool);
    assert!(
        (poly.resonance - TARGET_RES).abs() < FLOAT_ASSERT_EPSILON
            && (poly.state.resonance - TARGET_RES).abs() < FLOAT_ASSERT_EPSILON,
        "PolySynthNode must update resonance from CC 71, got {}",
        poly.resonance
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_synth_default_filter_envelope_curves_are_rc_exponential() {
    use crate::graph::{DataValue, node::GraphNode};

    const MAX_RC_EXPONENTIAL_CURVE: f32 = -0.70;

    let synth = SynthNode::new(TEST_MAX_VOICES_2);
    for param_name in [
        "decay_curve",
        "release_curve",
        "filter_decay_curve",
        "filter_release_curve",
    ] {
        let Some(DataValue::Control(curve_val)) = GraphNode::get_parameter(&synth, param_name)
        else {
            panic!("SynthNode must return Control value for '{param_name}'");
        };
        assert!(
            curve_val <= MAX_RC_EXPONENTIAL_CURVE,
            "SynthNode default '{param_name}' must be RC-exponential (<= {MAX_RC_EXPONENTIAL_CURVE}), got {curve_val}"
        );
    }
}

#[test]
fn test_synth_pitch_envelope_sweeps_tom_attack_frequency() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, ProcessContext, node::GraphNode},
    };

    const NOTE_C3: u8 = 48;
    const NOTE_D3: u8 = 50;
    const NOTE_E3: u8 = 52;
    const PITCH_ENV_SEMITONES: f32 = 12.0;
    const PITCH_ENV_DECAY_SEC: f32 = 0.120;
    const TOM_ATTACK_SEC: f32 = 0.002;
    const TOM_DECAY_SEC: f32 = 0.172;
    const TOM_RELEASE_SEC: f32 = 0.045;
    const TOM_CUTOFF_HZ: f32 = 4_000.0;
    const NOTE_SPACING_FRAMES: usize = 8_192;
    const ONSET_START: usize = 96; // +2 ms
    const ONSET_END: usize = 576; // +12 ms
    const BODY_START: usize = 3_840; // +80 ms
    const BODY_END: usize = 6_720; // +140 ms
    const MIN_ONSET_TO_BODY_PITCH_RATIO: f32 = 1.50;

    let _mutex = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SAMPLE_RATE_48000_F32, STEREO_CH, 0);

    let mut synth = SynthNode::new(TEST_MAX_VOICES_2);
    let params = GraphNode::parameters(&synth);
    assert!(
        params.iter().any(|p| p.name == "pitch_env_amount")
            && params.iter().any(|p| p.name == "pitch_decay"),
        "SynthNode::parameters must expose 'pitch_env_amount' and 'pitch_decay'"
    );

    GraphNode::set_parameter(
        &mut synth,
        PARAM_WAVEFORM_ALIAS,
        DataValue::Control(WAVE_TRIANGLE_VAL),
    );
    GraphNode::set_parameter(&mut synth, "osc2_waveform", DataValue::Control(3.0));
    GraphNode::set_parameter(&mut synth, "osc2_level", DataValue::Control(0.5));
    GraphNode::set_parameter(&mut synth, "osc3_level", DataValue::Control(0.0));
    GraphNode::set_parameter(&mut synth, "sub_level", DataValue::Control(0.0));
    GraphNode::set_parameter(&mut synth, "attack", DataValue::Control(TOM_ATTACK_SEC));
    GraphNode::set_parameter(&mut synth, "decay", DataValue::Control(TOM_DECAY_SEC));
    GraphNode::set_parameter(&mut synth, "sustain", DataValue::Control(0.0));
    GraphNode::set_parameter(&mut synth, "release", DataValue::Control(TOM_RELEASE_SEC));
    GraphNode::set_parameter(
        &mut synth,
        "pitch_env_amount",
        DataValue::Control(PITCH_ENV_SEMITONES),
    );
    GraphNode::set_parameter(
        &mut synth,
        "pitch_decay",
        DataValue::Control(PITCH_ENV_DECAY_SEC),
    );
    assert_eq!(
        GraphNode::get_parameter(&synth, "pitch_env_amount"),
        Some(DataValue::Control(PITCH_ENV_SEMITONES))
    );

    let estimate_zc_hz = |samples: &[f32]| -> f32 {
        let mut zc = alloc::vec::Vec::new();
        for i in 1..samples.len() {
            if samples[i - 1] <= 0.0 && samples[i] > 0.0 {
                let d = samples[i] - samples[i - 1];
                let frac = if d.abs() > 1e-12 {
                    (-samples[i - 1] / d).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                zc.push((i - 1) as f32 + frac);
            }
        }
        if zc.len() < 2 {
            return 0.0;
        }
        SAMPLE_RATE_48000_F32 * ((zc.len() - 1) as f32) / (zc[zc.len() - 1] - zc[0]).max(1e-6)
    };

    // Trigger 3 consecutive tom hits (3rd hit steals one of the 2 voices)
    for note in [NOTE_C3, NOTE_D3, NOTE_E3] {
        let mut mono = alloc::vec::Vec::with_capacity(NOTE_SPACING_FRAMES);
        let mut rendered = 0usize;
        while rendered < NOTE_SPACING_FRAMES {
            let mut inputs = synth.create_input_batch(&mut pool);
            let midi_val = if rendered == 0 {
                DataValue::Midi(PooledBuffer::new(alloc::vec![TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: TEST_MIDI_CHANNEL_0,
                        note,
                        velocity: VELOCITY_LOUD,
                    },
                }]))
            } else {
                DataValue::None
            };
            inputs.0 = PooledBuffer::new(alloc::vec![
                midi_val,
                DataValue::Control(TOM_CUTOFF_HZ),
                DataValue::Control(DEFAULT_RESONANCE),
            ]);
            let out = synth.process_buffer(inputs, BLOCK_FRAMES_256, &mut pool, &ctx);
            let Some(DataValue::Audio(buf)) = out.get(0) else {
                panic!("Expected SynthNode audio buffer");
            };
            mono.extend(buf.as_raw().iter().step_by(STEREO_CH).copied());
            out.return_to_pool(&mut pool);
            rendered += BLOCK_FRAMES_256;
        }
        let onset_hz = estimate_zc_hz(&mono[ONSET_START..ONSET_END]);
        let body_hz = estimate_zc_hz(&mono[BODY_START..BODY_END]).max(1.0);
        assert!(
            onset_hz / body_hz >= MIN_ONSET_TO_BODY_PITCH_RATIO,
            "Tom hit note {note} must sweep downward with pitch_env_amount=12st: onset={onset_hz:.1} Hz, body={body_hz:.1} Hz"
        );
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_synth_resonant_saw_voice_saturation_has_no_knee_cusp_clicks() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
        graph::{AudioBufferPool, DataValue, ProcessContext, Transport, node::GraphNode},
    };

    const KNEE_X: f32 = 0.9;
    const FINITE_DIFF_H: f32 = 0.05;
    const MAX_CURVATURE_STEP: f32 = 0.5;
    const SR_44K1: f64 = 44_100.0;
    const BLOCK_FRAMES: usize = 512;
    const TOTAL_BLOCKS: usize = 16;
    const NOTE_G3: u8 = 55;
    const RESONANT_CUTOFF_HZ: f32 = 1_000.0;
    const RESONANT_ENV_MOD_HZ: f32 = 4_000.0;
    const RESONANT_Q_NORM: f32 = 0.707;
    const MAX_ALLOWED_ABS_D2: f32 = 0.055;
    const MIN_AUDIBLE_PEAK: f32 = 0.08;

    let d2_at = |x: f32| -> f32 {
        let ym = SynthNode::saturate_voice_scalar(x - FINITE_DIFF_H);
        let y0 = SynthNode::saturate_voice_scalar(x);
        let yp = SynthNode::saturate_voice_scalar(x + FINITE_DIFF_H);
        (yp - 2.0 * y0 + ym) / (FINITE_DIFF_H * FINITE_DIFF_H)
    };
    let knee_d2_jump = (d2_at(KNEE_X + FINITE_DIFF_H) - d2_at(KNEE_X - FINITE_DIFF_H)).abs();
    assert!(
        knee_d2_jump < MAX_CURVATURE_STEP,
        "Per-voice saturator must be C^2 smooth across ±0.9 (no soft_clip knee cusp): jump={knee_d2_jump}"
    );

    #[cfg(feature = "simd")]
    {
        const MAX_SCALAR_SIMD_DIFF: f32 = 2.0e-4;
        let probe = [-3.0_f32, -1.5, -0.9, -0.3, 0.3, 0.9, 1.5, 3.0];
        let vec_out: [f32; 8] =
            SynthNode::saturate_voice_vec(wide::f32x8::from_array(probe)).into();
        for (x, v) in probe.into_iter().zip(vec_out) {
            let s = SynthNode::saturate_voice_scalar(x);
            assert!(
                (s - v).abs() < MAX_SCALAR_SIMD_DIFF,
                "saturate_voice scalar/SIMD mismatch at x={x}: scalar={s}, simd={v}"
            );
        }
    }

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut synth = SynthNode::new(4);
    synth.activate(SR_44K1, BLOCK_FRAMES);
    synth.set_parameter(
        SynthNode::PARAM_CUTOFF,
        DataValue::Control(RESONANT_CUTOFF_HZ),
    );
    synth.set_parameter(
        SynthNode::PARAM_RESONANCE,
        DataValue::Control(RESONANT_Q_NORM),
    );
    synth.set_parameter(
        SynthNode::PARAM_ENV_MOD,
        DataValue::Control(RESONANT_ENV_MOD_HZ),
    );
    synth.set_parameter(SynthNode::PARAM_OSC1_WAVEFORM, DataValue::Control(0.0));
    synth.set_parameter(SynthNode::PARAM_OSC2_WAVEFORM, DataValue::Control(0.0));
    synth.set_parameter(SynthNode::PARAM_OSC3_WAVEFORM, DataValue::Control(1.0));
    synth.set_parameter(SynthNode::PARAM_ATTACK, DataValue::Control(0.01));
    synth.set_parameter(SynthNode::PARAM_DECAY, DataValue::Control(0.2));
    synth.set_parameter(SynthNode::PARAM_SUSTAIN, DataValue::Control(0.5));

    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let ctx = ProcessContext {
        sample_rate: SR_44K1,
        transport: &transport,
        delta_time: BLOCK_FRAMES as f32 / SR_44K1 as f32,
        channels: STEREO_CH,
        ..ProcessContext::default()
    };

    let mut mono = alloc::vec::Vec::with_capacity(TOTAL_BLOCKS * BLOCK_FRAMES);
    for blk in 0..TOTAL_BLOCKS {
        let mut inputs = synth.create_input_batch(&mut pool);
        let midi_val = if blk == 0 {
            DataValue::Midi(PooledBuffer::new(alloc::vec![TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: TEST_MIDI_CHANNEL_0,
                    note: NOTE_G3,
                    velocity: 0.8,
                },
            }]))
        } else {
            DataValue::None
        };
        inputs.0 = PooledBuffer::new(alloc::vec![
            midi_val,
            DataValue::Control(RESONANT_CUTOFF_HZ),
            DataValue::Control(RESONANT_Q_NORM),
            DataValue::Control(super::super::DEFAULT_DETUNE),
            DataValue::Control(RESONANT_ENV_MOD_HZ),
        ]);
        let out = synth.process_buffer(inputs, BLOCK_FRAMES, &mut pool, &ctx);
        let Some(DataValue::Audio(buf)) = out.get(0) else {
            panic!("Expected SynthNode audio buffer");
        };
        let raw = buf.as_raw();
        for frame in 0..BLOCK_FRAMES {
            mono.push(f32::midpoint(
                raw[frame * STEREO_CH],
                raw[frame * STEREO_CH + 1],
            ));
        }
        out.return_to_pool(&mut pool);
    }

    let peak = mono.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    let max_d2 = mono
        .windows(3)
        .map(|w| (w[2] - 2.0 * w[1] + w[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(
        peak >= MIN_AUDIBLE_PEAK,
        "Resonant G3 saw+saw+square should remain audible: peak={peak}"
    );
    assert!(
        max_d2 < MAX_ALLOWED_ABS_D2,
        "Resonant G3 saw+saw+square must stay free of sharp knee-cusp clicks: max_d2={max_d2}"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}
