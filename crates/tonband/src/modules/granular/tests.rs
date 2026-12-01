use super::*;
use crate::graph::{DataBatch, DataValue, GraphNode};

/// Block size used by the reset regression test.
const RESET_TEST_FRAMES: usize = 512;
/// Blocks rendered before reset so grains, scheduling and RNG state build up.
const RESET_WARMUP_BLOCKS: usize = 5;
/// Sample rate shared by the loaded sample and the process context.
const RESET_TEST_SAMPLE_RATE: f32 = 44100.0;
/// Length of the deterministic test sample, in mono frames.
const RESET_TEST_SAMPLE_LEN: usize = 8192;
/// Angular step of the sine used as the test sample.
const RESET_TEST_SAMPLE_STEP: f32 = 0.05;
/// Grain position spray, exercising the xorshift randomizer.
const RESET_TEST_SPRAY: f32 = 0.5;
/// Grain pitch spray in semitones, exercising the randomizer further.
const RESET_TEST_PITCH_SPRAY: f32 = 3.0;
/// Gate fully open so grains spawn continuously.
const RESET_TEST_GATE: f32 = 1.0;

fn load_reset_test_sample(node: &mut GranularNode) {
    let data: Vec<f32> = (0..RESET_TEST_SAMPLE_LEN)
        .map(|i| (i as f32 * RESET_TEST_SAMPLE_STEP).sin())
        .collect();
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::new(data),
        sample_rate: Some(RESET_TEST_SAMPLE_RATE),
        channels: Some(1),
        note: DEFAULT_CURRENT_NOTE,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
}

/// Renders one gated block; smoothed parameters stay at their defaults so
/// a fresh instance starts from the same smoother targets.
fn render_granular_block(node: &mut GranularNode, pool: &mut AudioBufferPool) -> Vec<f32> {
    let context = ProcessContext::new(RESET_TEST_SAMPLE_RATE, 2, 0);
    let defaults = GranularNode::default();
    let batch = DataBatch::new(vec![
        DataValue::Control(defaults.position),
        DataValue::Control(RESET_TEST_SPRAY),
        DataValue::Control(defaults.size),
        DataValue::Control(defaults.density),
        DataValue::Control(defaults.pitch),
        DataValue::Control(RESET_TEST_PITCH_SPRAY),
        DataValue::Control(defaults.pan_spray),
        DataValue::Control(RESET_TEST_GATE),
        DataValue::Control(defaults.x),
        DataValue::Control(defaults.y),
        DataValue::Control(defaults.z),
        DataValue::Control(defaults.spatial_mode),
        DataValue::None,
        DataValue::Control(defaults.envelope),
        DataValue::Control(defaults.reverse_prob),
    ]);
    let outputs = node.process_buffer(batch, RESET_TEST_FRAMES, pool, &context);
    let Some(audio) = outputs[0].as_audio() else {
        panic!("Granular output was not audio: {:?}", outputs[0]);
    };
    audio.as_raw().to_vec()
}

#[test]
fn test_granular_reset_matches_fresh_instance() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();

    let mut used = GranularNode::default();
    load_reset_test_sample(&mut used);
    for _ in 0..RESET_WARMUP_BLOCKS {
        render_granular_block(&mut used, &mut pool);
    }
    assert!(
        used.grains.iter().any(|g| g.active),
        "warm-up must leave active grains"
    );

    used.reset();

    let mut fresh = GranularNode::default();
    load_reset_test_sample(&mut fresh);
    let after_reset = render_granular_block(&mut used, &mut pool);
    let expected = render_granular_block(&mut fresh, &mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);

    assert!(
        expected.iter().any(|s| *s != 0.0),
        "fresh render must be non-silent"
    );
    assert_eq!(
        after_reset, expected,
        "reset granular must match a fresh one"
    );
}

#[test]
fn test_granular_default_state() {
    let node = GranularNode::default();
    assert_eq!(node.position, 0.0);
    assert_eq!(node.spray, DEFAULT_SPRAY);
    assert_eq!(node.size, DEFAULT_GRAIN_SIZE_MS);
    assert_eq!(node.density, DEFAULT_DENSITY);
    assert_eq!(node.pitch, 0.0);
    assert_eq!(node.sample_rate, 44100.0);
    assert_eq!(node.channels, 1);
    assert_eq!(node.current_note, 60);
    assert_eq!(node.samples.len(), 0);
    assert_eq!(node.grain_envelope, GrainEnvelope::Hann);
    assert_eq!(node.max_grains, 16);
    assert_eq!(node.grains.len(), MAX_GRAINS);
    assert_eq!(node.pending_midi.len(), 0);
    assert_eq!(node.midi_gate_count, 0);
}

#[test]
fn test_grain_envelope_variants() {
    assert_eq!(GrainEnvelope::default(), GrainEnvelope::Hann);

    // Verify each variant is distinct
    assert_ne!(GrainEnvelope::Hann, GrainEnvelope::Triangular);
    assert_ne!(GrainEnvelope::Triangular, GrainEnvelope::Gaussian);
    assert_ne!(GrainEnvelope::Hann, GrainEnvelope::Gaussian);
}

#[test]
fn test_grain_window_values_at_boundaries() {
    let mut grain = Grain {
        active: true,
        ..Grain::default()
    };

    // At phase 0.0, Hann window should be 0
    grain.envelope = GrainEnvelope::Hann;
    grain.phase = 0.0;
    let w0 = grain.window();
    assert!(
        w0.abs() < 0.01,
        "Hann window at phase=0 should be ~0, got {w0}"
    );

    // At phase 0.5, Hann window should be ~1.0
    grain.phase = 0.5;
    let w_mid = grain.window();
    assert!(
        (w_mid - 1.0).abs() < 0.01,
        "Hann window at phase=0.5 should be ~1.0, got {w_mid}"
    );

    // Triangular at phase 0.5 should be 1.0
    grain.envelope = GrainEnvelope::Triangular;
    grain.phase = 0.5;
    let w_tri = grain.window();
    assert_eq!(w_tri, 1.0, "Triangular window at phase=0.5 should be 1.0");
}

#[test]
fn test_granular_handle_load_sample() {
    let mut node = GranularNode::default();
    assert_eq!(node.samples.len(), 0);

    let sample_data = Arc::new(vec![0.5_f32; 1000]);
    node.handle_message_impl(GraphMessage::LoadSample {
        data: sample_data,
        sample_rate: Some(48000.0),
        channels: Some(2),
        note: 60,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });

    assert!(node.samples.contains_key(&60));
    assert_eq!(node.sample_rate, 48000.0);
    assert_eq!(node.channels, 2);
}

#[test]
fn test_granular_hard_stop_deactivates_grains() {
    let mut node = GranularNode::default();
    // Activate some grains manually
    node.grains[0].active = true;
    node.grains[1].active = true;

    node.handle_message_impl(GraphMessage::HardStop);

    assert!(!node.grains[0].active);
    assert!(!node.grains[1].active);
}

#[test]
fn test_granular_constants() {
    const { assert!(DEFAULT_MAX_GRAINS_LIMIT > 0) };
    assert_eq!(
        DEFAULT_MAX_GRAINS_LIMIT_U32,
        DEFAULT_MAX_GRAINS_LIMIT as u32
    );
    assert_eq!(
        DEFAULT_MAX_GRAINS_LIMIT_F32,
        DEFAULT_MAX_GRAINS_LIMIT as f32
    );
}

#[test]
fn test_all_envelope_types_bounded_zero_to_one() {
    // All grain envelope types should produce values in [0, 1]
    // across the full phase range [0, 1].
    for env_type in [
        GrainEnvelope::Hann,
        GrainEnvelope::Triangular,
        GrainEnvelope::Gaussian,
    ] {
        let mut grain = Grain {
            active: true,
            envelope: env_type,
            ..Grain::default()
        };

        let steps = 100;
        for step in 0..=steps {
            grain.phase = step as f32 / steps as f32;
            let w = grain.window();
            assert!(
                (-0.01..=1.01).contains(&w),
                "{env_type:?} window at phase={} should be in [0,1], got {w}",
                grain.phase
            );
        }
    }
}

#[test]
fn test_hann_envelope_is_symmetric() {
    let mut grain = Grain {
        active: true,
        envelope: GrainEnvelope::Hann,
        ..Grain::default()
    };

    // Hann window should be symmetric around phase=0.5
    let steps = 50;
    for step in 0..steps {
        let phase_a = step as f32 / (2 * steps) as f32;
        let phase_b = 1.0 - phase_a;

        grain.phase = phase_a;
        let w_a = grain.window();
        grain.phase = phase_b;
        let w_b = grain.window();

        assert!(
            (w_a - w_b).abs() < 0.02,
            "Hann should be symmetric: window({phase_a})={w_a} vs window({phase_b})={w_b}"
        );
    }
}

#[test]
fn test_gaussian_narrower_than_hann_at_extremes() {
    // Gaussian envelope should drop off faster at the edges than Hann
    let mut grain = Grain {
        active: true,
        ..Grain::default()
    };

    grain.phase = 0.1; // Near the start
    grain.envelope = GrainEnvelope::Gaussian;
    let gauss_at_edge = grain.window();
    grain.envelope = GrainEnvelope::Hann;
    let hann_at_edge = grain.window();

    assert!(
        gauss_at_edge < hann_at_edge + 0.01,
        "Gaussian ({gauss_at_edge}) should be ≤ Hann ({hann_at_edge}) near the edges"
    );
}

#[test]
fn test_envelope_peak_at_center() {
    // All envelope types should have their maximum near phase=0.5
    for env_type in [
        GrainEnvelope::Hann,
        GrainEnvelope::Triangular,
        GrainEnvelope::Gaussian,
    ] {
        let mut grain = Grain {
            active: true,
            envelope: env_type,
            ..Grain::default()
        };

        grain.phase = 0.5;
        let peak = grain.window();

        assert!(
            peak > 0.95,
            "{env_type:?} window should peak near 1.0 at phase=0.5, got {peak}"
        );
    }
}

#[test]
fn test_granular_reverse_prob_direction() {
    let mut node = GranularNode {
        reverse_prob: 1.0, // 100% reverse
        ..GranularNode::default()
    };
    node.spawn_grain(0.5, 0.0, 100.0, 0.0, 0.0, 1000.0);
    let active_grain = node.grains.iter().find(|g| g.active).expect("active grain");
    assert!(
        active_grain.speed_f32() < 0.0,
        "With reverse_prob=1.0, grain speed should be negative, got {}",
        active_grain.speed_f32()
    );
}

#[test]
fn test_granular_midi_transpose_persists_across_blocks_and_reverse_at_zero_plays() {
    use crate::{
        buffer_pool::PooledBuffer,
        events::{MidiEvent, TimedMidiEvent},
    };

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(RESET_TEST_SAMPLE_RATE, 2, 0);

    // 1. Multi-block MIDI transpose persistence (+12 semitones on note 72)
    // and future pending_midi timing decrement across blocks.
    let mut node = GranularNode::default();
    load_reset_test_sample(&mut node);
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 72,
            velocity: 1.0,
        },
    });
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: (RESET_TEST_FRAMES * 2) as u32,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: 48,
            velocity: 1.0,
        },
    });

    for block in 0..2 {
        let defaults = GranularNode::default();
        let batch = DataBatch::new(vec![
            DataValue::Control(defaults.position),
            DataValue::Control(0.0),
            DataValue::Control(defaults.size),
            DataValue::Control(defaults.density),
            DataValue::Control(0.0), // base pitch = 0.0
            DataValue::Control(0.0),
            DataValue::Control(defaults.pan_spray),
            DataValue::Control(0.0), // gate driven by MIDI
            DataValue::Control(defaults.x),
            DataValue::Control(defaults.y),
            DataValue::Control(defaults.z),
            DataValue::Control(defaults.spatial_mode),
            DataValue::None,
            DataValue::Control(defaults.envelope),
            DataValue::Control(0.0),
        ]);
        let outputs = node.process_buffer(batch, RESET_TEST_FRAMES, &mut pool, &context);
        outputs.return_to_pool(&mut pool);
        assert_eq!(node.current_note, 72);
        assert!(
            (node.pitch_smoother.target - 12.0).abs() < 1e-4,
            "Block {block}: MIDI transpose target (+12 st) must persist, got {}",
            node.pitch_smoother.target
        );
    }
    assert_eq!(
        node.pending_midi.len(),
        1,
        "Future MIDI event should still be pending before block 2"
    );
    assert_eq!(
        node.pending_midi[0].timing, 0,
        "Future MIDI timing should have decremented to 0 after 2 blocks"
    );

    // Block 2: future NoteOn(48) fires at timing == 0, transposing to -12 st.
    let defaults = GranularNode::default();
    let batch = DataBatch::new(vec![
        DataValue::Control(defaults.position),
        DataValue::Control(0.0),
        DataValue::Control(defaults.size),
        DataValue::Control(defaults.density),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
        DataValue::Control(defaults.pan_spray),
        DataValue::Control(0.0),
        DataValue::Control(defaults.x),
        DataValue::Control(defaults.y),
        DataValue::Control(defaults.z),
        DataValue::Control(defaults.spatial_mode),
        DataValue::Midi(PooledBuffer::new(Vec::new())),
        DataValue::Control(defaults.envelope),
        DataValue::Control(0.0),
    ]);
    let outputs = node.process_buffer(batch, RESET_TEST_FRAMES, &mut pool, &context);
    outputs.return_to_pool(&mut pool);
    assert_eq!(node.current_note, 48);
    assert!(
        (node.pitch_smoother.target - (-12.0)).abs() < 1e-4,
        "Block 2: future NoteOn(48) must transpose target to -12 st, got {}",
        node.pitch_smoother.target
    );

    // 2. Reversed grain playback at default position = 0.0 must produce non-silent audio.
    let mut rev_node = GranularNode::default();
    load_reset_test_sample(&mut rev_node);
    let rev_batch = DataBatch::new(vec![
        DataValue::Control(0.0), // position = 0.0
        DataValue::Control(0.0), // spray = 0.0
        DataValue::Control(defaults.size),
        DataValue::Control(defaults.density),
        DataValue::Control(defaults.pitch),
        DataValue::Control(0.0),
        DataValue::Control(defaults.pan_spray),
        DataValue::Control(1.0), // gate open
        DataValue::Control(defaults.x),
        DataValue::Control(defaults.y),
        DataValue::Control(defaults.z),
        DataValue::Control(defaults.spatial_mode),
        DataValue::None,
        DataValue::Control(defaults.envelope),
        DataValue::Control(1.0), // reverse_prob = 1.0
    ]);
    let rev_outputs = rev_node.process_buffer(rev_batch, RESET_TEST_FRAMES, &mut pool, &context);
    let Some(audio) = rev_outputs[0].as_audio() else {
        panic!("Expected audio output");
    };
    let energy: f32 = audio.as_raw().iter().map(|s| s.abs()).sum();
    assert!(
        energy > 0.1,
        "Reversed grains at position=0.0 must play from end of sample, got energy {energy}"
    );
    rev_outputs.return_to_pool(&mut pool);

    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_granular_idle_zero_grain_fast_path_and_immediate_note_on_wake() {
    use crate::events::{MidiEvent, TimedMidiEvent};

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(RESET_TEST_SAMPLE_RATE, 2, 0);

    let mut node = GranularNode::default();
    let sample_arc = Arc::new(
        (0..RESET_TEST_SAMPLE_LEN)
            .map(|i| (i as f32 * RESET_TEST_SAMPLE_STEP).sin())
            .collect::<Vec<f32>>(),
    );
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::clone(&sample_arc),
        sample_rate: Some(RESET_TEST_SAMPLE_RATE),
        channels: Some(1),
        note: DEFAULT_CURRENT_NOTE,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    assert_eq!(node.active_voices(), 0);
    assert_eq!(Arc::strong_count(&sample_arc), 2);

    let defaults = GranularNode::default();
    let idle_batch = DataBatch::new(vec![
        DataValue::Control(defaults.position),
        DataValue::Control(defaults.spray),
        DataValue::Control(defaults.size),
        DataValue::Control(defaults.density),
        DataValue::Control(defaults.pitch),
        DataValue::Control(0.0),
        DataValue::Control(defaults.pan_spray),
        DataValue::Control(0.0),
        DataValue::Control(defaults.x),
        DataValue::Control(defaults.y),
        DataValue::Control(defaults.z),
        DataValue::Control(defaults.spatial_mode),
        DataValue::None,
        DataValue::Control(defaults.envelope),
        DataValue::Control(0.0),
    ]);
    let idle_out = node.process_buffer(idle_batch, 256, &mut pool, &context);
    let Some(idle_audio) = idle_out[0].as_audio() else {
        panic!("Expected audio output on idle granular block");
    };
    assert!(
        idle_audio.is_silent(),
        "Idle GranularNode (0 active grains, gate=0, no MIDI) must emit silent fast-path buffer"
    );
    idle_out.return_to_pool(&mut pool);
    assert_eq!(Arc::strong_count(&sample_arc), 2);

    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: DEFAULT_CURRENT_NOTE,
            velocity: 1.0,
        },
    });
    assert!(node.active_voices() >= 1);
    let midi_batch = DataBatch::new(vec![
        DataValue::Control(defaults.position),
        DataValue::Control(defaults.spray),
        DataValue::Control(defaults.size),
        DataValue::Control(defaults.density),
        DataValue::Control(defaults.pitch),
        DataValue::Control(0.0),
        DataValue::Control(defaults.pan_spray),
        DataValue::Control(0.0),
        DataValue::Control(defaults.x),
        DataValue::Control(defaults.y),
        DataValue::Control(defaults.z),
        DataValue::Control(defaults.spatial_mode),
        DataValue::None,
        DataValue::Control(defaults.envelope),
        DataValue::Control(0.0),
    ]);
    let active_out = node.process_buffer(midi_batch, 256, &mut pool, &context);
    let Some(active_audio) = active_out[0].as_audio() else {
        panic!("Expected audio output on active granular block");
    };
    let peak = active_audio
        .as_raw()
        .iter()
        .fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(peak > 1e-3, "NoteOn must immediately wake GranularNode");
    active_out.return_to_pool(&mut pool);
    assert_eq!(Arc::strong_count(&sample_arc), 2);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

const PAD_0_STEREO_NOTE: u8 = 36;
const PAD_1_MONO_NOTE: u8 = 38;
const STREAMING_SENTINEL_NOTE: u8 = 56;
const SENTINEL_TEST_RATE_48K: f32 = 48_000.0;
const SENTINEL_TEST_FRAMES: usize = 256;
const MIXED_BANK_FRAMES: usize = 4_096;
const MIXED_BANK_STEREO_CH: usize = 2;
const MIXED_BANK_MONO_CH: usize = 1;
const MIXED_BANK_LEFT_DC: f32 = 0.6;
const MIXED_BANK_RIGHT_DC: f32 = -0.3;
const MIXED_BANK_MONO_DC: f32 = 0.5;
const GRANULAR_AUDIBLE_PEAK_MIN: f32 = 1e-2;

fn make_granular_batch(gate: f32, y_pan: f32, reverse_prob: f32) -> DataBatch {
    let defaults = GranularNode::default();
    DataBatch::new(vec![
        DataValue::Control(0.1),
        DataValue::Control(0.0),
        DataValue::Control(defaults.size),
        DataValue::Control(defaults.density),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
        DataValue::Control(gate),
        DataValue::Control(0.0),
        DataValue::Control(y_pan),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
        DataValue::None,
        DataValue::Control(1.0), // Triangular envelope (peaks 1.0 at midpoint)
        DataValue::Control(reverse_prob),
    ])
}

#[test]
fn test_granular_empty_sentinel_preserves_stereo_rate_and_audio() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(SENTINEL_TEST_RATE_48K, 2, 0);

    let mut stereo_data = Vec::with_capacity(MIXED_BANK_FRAMES * MIXED_BANK_STEREO_CH);
    for i in 0..MIXED_BANK_FRAMES {
        let phase = (i as f32) * RESET_TEST_SAMPLE_STEP;
        stereo_data.push(phase.sin() * 0.8);
        stereo_data.push(-(phase.sin() * 0.4));
    }

    let mut node = GranularNode::default();
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::new(stereo_data),
        sample_rate: Some(SENTINEL_TEST_RATE_48K),
        channels: Some(MIXED_BANK_STEREO_CH),
        note: PAD_0_STEREO_NOTE,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });

    // Clear sentinel emitted by `App::load_samples` for streaming-from-SD pads (`>= 220_500` frames).
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::new(Vec::new()),
        sample_rate: None,
        channels: None,
        note: STREAMING_SENTINEL_NOTE,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });

    assert_eq!(
        node.channels, MIXED_BANK_STEREO_CH as u32,
        "empty LoadSample sentinel must leave node.channels at 2 (stereo)"
    );
    assert_eq!(
        node.sample_rate, SENTINEL_TEST_RATE_48K,
        "empty LoadSample sentinel must leave node.sample_rate at 48_000.0"
    );
    assert!(
        !node.samples.contains_key(&STREAMING_SENTINEL_NOTE),
        "empty LoadSample sentinel must remove note {STREAMING_SENTINEL_NOTE} instead of inserting empty buffer"
    );
    assert!(node.samples.contains_key(&PAD_0_STEREO_NOTE));

    // Triggering C4 (`60`, closer to removed sentinel `56` than loaded `36`) must still resolve
    // to pad 0 (`36`) and produce audible non-silent stereo output.
    let mut peak = 0.0_f32;
    for _ in 0..4 {
        let out = node.process_buffer(
            make_granular_batch(1.0, 0.0, 0.0),
            SENTINEL_TEST_FRAMES,
            &mut pool,
            &context,
        );
        let Some(audio) = out[0].as_audio() else {
            panic!("Expected audio output");
        };
        for &s in audio.as_raw() {
            peak = peak.max(s.abs());
        }
        out.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);

    assert!(
        peak > GRANULAR_AUDIBLE_PEAK_MIN,
        "GranularNode must stay audible on C4 after streaming-sentinel LoadSample, got peak={peak}"
    );
}

#[test]
fn test_granular_mixed_stereo_and_mono_notes_keep_per_note_metadata() {
    use crate::events::{MidiEvent, TimedMidiEvent};

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(RESET_TEST_SAMPLE_RATE, 2, 0);

    // Note 36: stereo sample with distinct L (+0.6) and R (-0.3) polarity so stereo vs mono is unmistakable.
    let mut stereo_buf = Vec::with_capacity(MIXED_BANK_FRAMES * MIXED_BANK_STEREO_CH);
    for _ in 0..MIXED_BANK_FRAMES {
        stereo_buf.push(MIXED_BANK_LEFT_DC);
        stereo_buf.push(MIXED_BANK_RIGHT_DC);
    }
    // Note 38: mono sample loaded AFTER note 36 with +0.5 DC on both output channels when centered.
    let mono_buf = vec![MIXED_BANK_MONO_DC; MIXED_BANK_FRAMES];

    let mut node = GranularNode::default();
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::new(stereo_buf),
        sample_rate: Some(SENTINEL_TEST_RATE_48K),
        channels: Some(MIXED_BANK_STEREO_CH),
        note: PAD_0_STEREO_NOTE,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::new(mono_buf),
        sample_rate: Some(RESET_TEST_SAMPLE_RATE),
        channels: Some(MIXED_BANK_MONO_CH),
        note: PAD_1_MONO_NOTE,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });

    // Play stereo note 36 AFTER mono note 38 was loaded: L must be positive, R must be negative!
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: PAD_0_STEREO_NOTE,
            velocity: 1.0,
        },
    });
    let mut stereo_l_sum = 0.0_f32;
    let mut stereo_r_sum = 0.0_f32;
    for _ in 0..4 {
        let out = node.process_buffer(
            make_granular_batch(0.0, 0.0, 0.0),
            SENTINEL_TEST_FRAMES,
            &mut pool,
            &context,
        );
        let raw = out[0].as_audio().expect("audio").as_raw();
        for frame in raw.as_chunks::<2>().0 {
            stereo_l_sum += frame[0];
            stereo_r_sum += frame[1];
        }
        out.return_to_pool(&mut pool);
    }
    assert!(
        stereo_l_sum > 1.0 && stereo_r_sum < -0.5,
        "Stereo note {PAD_0_STEREO_NOTE} must keep stereo L(+)/R(-) channels after loading mono note {PAD_1_MONO_NOTE} (L={stereo_l_sum}, R={stereo_r_sum})"
    );

    // Clear active grains and play mono note 38: both L and R must be positive and equal.
    node.handle_message_impl(GraphMessage::HardStop);
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 0,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: PAD_1_MONO_NOTE,
            velocity: 1.0,
        },
    });
    let mut mono_l_sum = 0.0_f32;
    let mut mono_r_sum = 0.0_f32;
    for _ in 0..4 {
        let out = node.process_buffer(
            make_granular_batch(0.0, 0.0, 0.0),
            SENTINEL_TEST_FRAMES,
            &mut pool,
            &context,
        );
        let raw = out[0].as_audio().expect("audio").as_raw();
        for frame in raw.as_chunks::<2>().0 {
            mono_l_sum += frame[0];
            mono_r_sum += frame[1];
        }
        out.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
    assert!(
        mono_l_sum > 1.0 && mono_r_sum > 1.0,
        "Mono note {PAD_1_MONO_NOTE} must drive both centered L/R channels positive (L={mono_l_sum}, R={mono_r_sum})"
    );
}

#[test]
fn test_granular_closest_note_ignores_empty_buffer_and_rejects_zero_channels() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let context = ProcessContext::new(RESET_TEST_SAMPLE_RATE, 2, 0);

    let mut node = GranularNode::default();
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::new(vec![0.4_f32; 1024]),
        sample_rate: Some(SENTINEL_TEST_RATE_48K),
        channels: Some(MIXED_BANK_STEREO_CH),
        note: PAD_0_STEREO_NOTE,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    // Direct insert of an empty buffer closer to C4 (60) than note 36: must be ignored.
    node.samples
        .insert(STREAMING_SENTINEL_NOTE, Arc::new(Vec::new()));
    assert_eq!(
        GranularNode::closest_sample_note_in(&node.samples, DEFAULT_CURRENT_NOTE),
        PAD_0_STEREO_NOTE,
        "closest_sample_note_in must skip directly inserted empty buffers"
    );

    // Invalid channels=Some(0) LoadSample must be rejected without mutating valid stereo state or panicking.
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::new(vec![0.25_f32; 512]),
        sample_rate: Some(RESET_TEST_SAMPLE_RATE),
        channels: Some(0),
        note: DEFAULT_CURRENT_NOTE,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    assert_eq!(node.channels, MIXED_BANK_STEREO_CH as u32);
    assert_eq!(node.sample_rate, SENTINEL_TEST_RATE_48K);
    assert!(!node.samples.contains_key(&DEFAULT_CURRENT_NOTE));

    let out = node.process_buffer(
        make_granular_batch(1.0, 0.0, 0.0),
        SENTINEL_TEST_FRAMES,
        &mut pool,
        &context,
    );
    let peak = out[0]
        .as_audio()
        .expect("audio")
        .as_raw()
        .iter()
        .fold(0.0_f32, |m, &s| m.max(s.abs()));
    assert!(peak.is_finite() && peak > GRANULAR_AUDIBLE_PEAK_MIN);
    out.return_to_pool(&mut pool);

    // Also prove direct mutation `node.channels = 0` on a note without per-note metadata never panics.
    let mut direct_zero = GranularNode::default();
    direct_zero
        .samples
        .insert(DEFAULT_CURRENT_NOTE, Arc::new(vec![0.5_f32; 512]));
    direct_zero.channels = 0;
    let zero_out = direct_zero.process_buffer(
        make_granular_batch(1.0, 0.0, 0.0),
        SENTINEL_TEST_FRAMES,
        &mut pool,
        &context,
    );
    let zero_audio = zero_out[0].as_audio().expect("audio");
    assert!(
        zero_audio.as_raw().iter().all(|&s| s == 0.0),
        "GranularNode with channels=0 must output silence without panicking"
    );
    zero_out.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_granular_non_finite_context_sample_rate_preserves_finite_rate_and_output() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut node = GranularNode::default();
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::new(vec![0.5_f32; 2048]),
        sample_rate: Some(SENTINEL_TEST_RATE_48K),
        channels: Some(1),
        note: DEFAULT_CURRENT_NOTE,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });

    // Establish 48 kHz finite baseline.
    let ok_ctx = ProcessContext::new(SENTINEL_TEST_RATE_48K, 2, 0);
    let ok_out = node.process_buffer(
        make_granular_batch(1.0, 0.0, 0.0),
        SENTINEL_TEST_FRAMES,
        &mut pool,
        &ok_ctx,
    );
    ok_out.return_to_pool(&mut pool);
    assert_eq!(node.graph_sample_rate, SENTINEL_TEST_RATE_48K);

    // Inject non-finite / non-positive `sample_rate` values including `f64::INFINITY`.
    for bad_sr in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 0.0, -48_000.0] {
        let mut bad_ctx = ProcessContext::new(SENTINEL_TEST_RATE_48K, 2, 0);
        bad_ctx.sample_rate = bad_sr;
        let out = node.process_buffer(
            make_granular_batch(1.0, 0.0, 0.0),
            SENTINEL_TEST_FRAMES,
            &mut pool,
            &bad_ctx,
        );
        assert!(
            node.graph_sample_rate.is_finite() && node.graph_sample_rate > 0.0,
            "graph_sample_rate must remain finite/positive for context.sample_rate={bad_sr:?}, got {}",
            node.graph_sample_rate
        );
        assert_eq!(
            node.graph_sample_rate, SENTINEL_TEST_RATE_48K,
            "non-finite context.sample_rate={bad_sr:?} must keep prior finite rate"
        );
        for grain in node.grains.iter().filter(|g| g.active) {
            assert!(
                grain.phase_inc.is_finite() && grain.phase_inc > 0.0,
                "active grain phase_inc must stay finite and positive, got {}",
                grain.phase_inc
            );
            assert!(grain.speed_f32().is_finite() && grain.step_q32 != 0);
        }
        assert!(
            out[0]
                .as_audio()
                .expect("audio")
                .as_raw()
                .iter()
                .all(|s| s.is_finite()),
            "output must stay finite for context.sample_rate={bad_sr:?}"
        );
        out.return_to_pool(&mut pool);
    }
    crate::buffer_pool::set_allow_pool_expansion(false);
}

const EXTREME_POS_TEST_SR: f32 = 44_100.0;
const EXTREME_POS_TEST_FRAMES: usize = 64;
const EXTREME_POS_LARGE: f32 = 1.0e12;
const EXTREME_POS_NEG: f32 = -1.0;

fn make_extreme_grain(position: f32) -> Grain {
    Grain {
        active: true,
        pos_q32: f32_to_q32_i64(position),
        step_q32: crate::fast_math::Q32_ONE_I64,
        phase: 0.5,
        phase_inc: 0.01,
        spatial_coeffs: [1.0, 1.0, 0.5, 0.5],
        envelope: GrainEnvelope::Hann,
        channel: 0,
    }
}

#[test]
fn test_process_single_grain_extreme_positions_are_finite_and_safe() {
    let mono_sample = [0.25_f32, 0.5, -0.5, -0.25];
    let stereo_sample = [0.25_f32, -0.25, 0.5, -0.5, -0.5, 0.5, -0.25, 0.25];
    let extreme_positions = [
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
        f32::MAX,
        EXTREME_POS_LARGE,
        EXTREME_POS_NEG,
    ];

    for pos in extreme_positions {
        for (channels, sample) in [(1u32, &mono_sample[..]), (2u32, &stereo_sample[..])] {
            let mut grain = make_extreme_grain(pos);
            let mut out = [0.0_f32; 4];
            let ch_nz =
                core::num::NonZeroU32::new(channels).expect("test channel count must be non-zero");
            GranularNode::process_single_grain(&mut grain, sample, ch_nz, &mut out, true);
            for (ch_idx, &v) in out.iter().enumerate() {
                assert!(
                    v.is_finite(),
                    "non-finite output on ch={ch_idx} for channels={channels}, pos={pos:?}: {v}"
                );
                assert_eq!(
                    v, 0.0,
                    "out-of-bounds grain pos={pos:?} must contribute 0.0 on ch={ch_idx}, got {v}"
                );
            }
        }
    }
}

#[test]
fn test_granular_process_with_extreme_active_grain_positions_is_finite() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut node = GranularNode::default();
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::new(vec![0.25_f32, -0.25, 0.5, -0.5, 0.75, -0.75, 0.1, -0.1]),
        sample_rate: Some(EXTREME_POS_TEST_SR),
        channels: Some(2),
        note: DEFAULT_CURRENT_NOTE,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    node.grains[0] = make_extreme_grain(f32::INFINITY);
    node.grains[1] = make_extreme_grain(EXTREME_POS_LARGE);
    node.grains[2] = make_extreme_grain(EXTREME_POS_NEG);

    let context = ProcessContext::new(EXTREME_POS_TEST_SR, 2, 0);
    let defaults = GranularNode::default();
    let batch = DataBatch::new(vec![
        DataValue::Control(defaults.position),
        DataValue::Control(defaults.spray),
        DataValue::Control(defaults.size),
        DataValue::Control(defaults.density),
        DataValue::Control(defaults.pitch),
        DataValue::Control(defaults.pitch_spray),
        DataValue::Control(defaults.pan_spray),
        DataValue::Control(0.0),
        DataValue::Control(defaults.x),
        DataValue::Control(defaults.y),
        DataValue::Control(defaults.z),
        DataValue::Control(defaults.spatial_mode),
        DataValue::None,
        DataValue::Control(defaults.envelope),
        DataValue::Control(defaults.reverse_prob),
    ]);
    let outputs = node.process_buffer(batch, EXTREME_POS_TEST_FRAMES, &mut pool, &context);
    let Some(audio) = outputs[0].as_audio() else {
        panic!("Granular output was not audio: {:?}", outputs[0]);
    };
    let samples = audio.as_raw().to_vec();
    crate::buffer_pool::set_allow_pool_expansion(false);

    assert_eq!(samples.len(), EXTREME_POS_TEST_FRAMES * 2);
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "GranularNode::process produced non-finite samples with extreme grain positions"
    );
}

#[test]
fn test_granular_load_scl_and_kbm_scales_grain_speed() {
    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut node = GranularNode::default();
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::new(vec![0.5_f32; 4096]),
        sample_rate: Some(EXTREME_POS_TEST_SR),
        channels: Some(1),
        note: 69,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    let kbm_a432 =
        "! A4=432\n12\n0\n127\n60\n69\n432.0\n12\n0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n";
    node.handle_message_impl(GraphMessage::LoadScl {
        data: crate::modules::tuning_helpers::DEFAULT_12TET_SCL
            .as_bytes()
            .to_vec(),
    });
    node.handle_message_impl(GraphMessage::LoadKbm {
        data: kbm_a432.as_bytes().to_vec(),
    });
    assert!(node.tuning_table.is_some());

    node.handle_message_impl(GraphMessage::TriggerNote {
        note: 69,
        velocity: 1.0,
    });
    let ctx = ProcessContext::new(EXTREME_POS_TEST_SR, 2, 0);
    let batch = make_granular_batch(0.0, 0.0, 0.0);
    let out = node.process_buffer(batch, 64, &mut pool, &ctx);
    out.return_to_pool(&mut pool);
    let active_speed = node
        .grains
        .iter()
        .find(|g| g.active)
        .map(Grain::speed_f32)
        .expect("GranularNode must spawn at least one grain on TriggerNote");
    let expected = 432.0_f32 / 440.0_f32;
    assert!(
        (active_speed - expected).abs() < 1e-4,
        "A4=432 Hz .kbm must scale granular speed to {expected:.6}, got {active_speed:.6}"
    );
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_granular_non_12tet_scl_root_note_unity_and_midblock_grain_major_render() {
    use crate::events::{MidiEvent, TimedMidiEvent};

    let _guard = crate::buffer_pool::TEST_MUTEX.lock();
    crate::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let mut node = GranularNode::default();
    let ramp: Vec<f32> = (0..2048).map(|i| ((i as f32) * 0.031).sin()).collect();
    node.handle_message_impl(GraphMessage::LoadSample {
        data: Arc::new(ramp),
        sample_rate: Some(EXTREME_POS_TEST_SR),
        channels: Some(1),
        note: DEFAULT_CURRENT_NOTE,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
        layer: 0,
    });
    let stretched_scl = "! stretched.scl\n5\n260.0\n520.0\n780.0\n1040.0\n1300.0\n";
    node.handle_message_impl(GraphMessage::LoadScl {
        data: stretched_scl.as_bytes().to_vec(),
    });
    // At root note (60), custom stretched .scl must still play at unity ratio 1.0!
    node.handle_midi_event_impl(TimedMidiEvent {
        timing: 37,
        event: MidiEvent::NoteOn {
            channel: 0,
            note: DEFAULT_CURRENT_NOTE,
            velocity: 1.0,
        },
    });
    let ctx = ProcessContext::new(EXTREME_POS_TEST_SR, 2, 0);
    let defaults = GranularNode::default();
    let batch = DataBatch::new(vec![
        DataValue::Control(0.25),
        DataValue::Control(0.0),
        DataValue::Control(defaults.size),
        DataValue::Control(defaults.density),
        DataValue::Control(0.0),
        DataValue::Control(0.0),
        DataValue::Control(defaults.pan_spray),
        DataValue::Control(0.0), // gate = 0.0 so only MIDI NoteOn(timing=37) opens gate!
        DataValue::Control(defaults.x),
        DataValue::Control(defaults.y),
        DataValue::Control(defaults.z),
        DataValue::Control(defaults.spatial_mode),
        DataValue::None,
        DataValue::Control(defaults.envelope),
        DataValue::Control(0.0),
    ]);
    let out = node.process_buffer(batch, 128, &mut pool, &ctx);
    let raw = out[0].as_audio().expect("audio").as_raw();
    assert!(
        raw[..37 * 2].iter().all(|&s| s == 0.0),
        "frames prior to mid-block NoteOn(timing=37) must remain silent"
    );
    assert!(
        raw[37 * 2..].iter().any(|&s| s.abs() > 1e-4),
        "grain-major span render after timing=37 must synthesize active grain audio"
    );
    let root_speed = node
        .grains
        .iter()
        .find(|g| g.active)
        .map(Grain::speed_f32)
        .expect("active grain at root note");
    assert!(
        (root_speed - 1.0).abs() < 1e-5,
        "non-12-TET .scl root note (60) must yield unity speed 1.0, got {root_speed}"
    );
    out.return_to_pool(&mut pool);
    crate::buffer_pool::set_allow_pool_expansion(false);
}

#[test]
fn test_granular_channel_isolation_chord_release_retarget_and_cc_scoping() {
    use crate::data_model::MidiEvent;
    let mut node = GranularNode::default();
    load_reset_test_sample(&mut node);
    let s = node.samples.clone();
    let on = |channel, note, velocity| MidiEvent::NoteOn {
        channel,
        note,
        velocity,
    };
    let off = |channel, note| MidiEvent::NoteOff {
        channel,
        note,
        velocity: 0.0,
    };
    let cc = |channel, controller| MidiEvent::ControlChange {
        channel,
        controller,
        value: 0.0,
    };
    for e in [on(0, 60, 0.4), on(0, 60, 0.45), off(1, 60), off(0, 64)] {
        node.handle_midi_event_internal(e, &s);
    }
    assert_eq!(node.midi_gate_count, 1);
    assert_eq!(node.active_held_note_count(), 1);
    node.handle_midi_event_internal(on(0, 67, 0.95), &s);
    assert_eq!((node.midi_gate_count, node.current_note), (2, 67));
    node.handle_midi_event_internal(off(0, 67), &s);
    assert_eq!((node.midi_gate_count, node.current_note), (1, 60));
    assert!((node.last_midi_velocity - 0.45).abs() < 1e-4);
    assert!(node.pitch_smoother.current.abs() < 1e-4 && node.pitch_smoother.target.abs() < 1e-4);
    node.handle_midi_event_internal(on(2, 72, 0.9), &s);
    node.handle_midi_event_internal(cc(2, 123), &s);
    assert_eq!((node.midi_gate_count, node.current_note), (1, 60));
    assert_eq!(node.current_channel, 0);
    for n in 61..=70 {
        node.handle_midi_event_internal(on(1, n, 0.8), &s);
    }
    assert_eq!(node.midi_gate_count, MAX_HELD_GRAIN_NOTES);
    node.handle_midi_event_internal(cc(1, 120), &s);
    assert_eq!(node.midi_gate_count, 0);
    assert_eq!(node.active_held_note_count(), 0);
}
