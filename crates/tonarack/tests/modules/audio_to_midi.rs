use core::f32::consts::PI;

use audio_engine::{
    events::MidiEvent,
    graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    modules::audio_to_midi::AudioToMidiNode,
};

#[test]
fn test_audio_to_midi_parameters() {
    let mut node = AudioToMidiNode::default();

    node.set_parameter("threshold", DataValue::Control(-40.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("threshold") {
        assert_eq!(v, -40.0);
    } else {
        panic!("Failed to get threshold parameter");
    }

    node.set_parameter("min_freq", DataValue::Control(60.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("min_freq") {
        assert_eq!(v, 60.0);
    } else {
        panic!("Failed to get min_freq parameter");
    }

    node.set_parameter("max_freq", DataValue::Control(3000.0));
    if let Some(DataValue::Control(v)) = node.get_parameter("max_freq") {
        assert_eq!(v, 3000.0);
    } else {
        panic!("Failed to get max_freq parameter");
    }
}

/// Helper: creates a new `AudioToMidiNode` primed with silence, ready for onset detection.
fn create_primed_node(pool: &mut AudioBufferPool, context: &ProcessContext<'_>) -> AudioToMidiNode {
    let mut node = AudioToMidiNode::default();
    node.set_parameter("threshold", DataValue::Control(-40.0));
    node.set_parameter("min_freq", DataValue::Control(50.0));
    node.set_parameter("max_freq", DataValue::Control(2000.0));

    // Prime with silence so the slow envelope settles at the noise floor,
    // giving the transient detector a clean baseline.
    let warmup_frames = 8192;
    let silence_buf = pool.get_audio_buffer(warmup_frames, 1);
    let warmup_inputs = vec![
        DataValue::Audio(silence_buf),
        DataValue::Control(-40.0),
        DataValue::Control(50.0),
        DataValue::Control(2000.0),
    ];
    drop(node.process_buffer(DataBatch::new(warmup_inputs), warmup_frames, pool, context));
    node
}

/// Helper: generates a mono sine wave buffer.
fn make_sine_buffer(
    pool: &mut AudioBufferPool,
    freq: f32,
    sample_rate: f32,
    num_frames: usize,
) -> audio_engine::graph::AudioBuffer {
    let mut buf = pool.get_audio_buffer(num_frames, 1);
    for frame in 0..num_frames {
        let t = frame as f32 / sample_rate;
        buf.as_raw_mut()[frame] = (2.0 * PI * freq * t).sin();
    }
    buf
}

/// Helper: extracts `NoteOn` events from the MIDI output of a process call.
fn extract_note_on_events(outputs: &[DataValue]) -> Vec<(u8, f32)> {
    let mut notes = Vec::new();
    for output in outputs {
        if let DataValue::Midi(midi) = output {
            for event in midi.as_vec() {
                if let MidiEvent::NoteOn { note, velocity, .. } = event.event {
                    notes.push((note, velocity));
                }
            }
        }
    }
    notes
}

/// Core test: feed a 440Hz sine (A4) and verify the detector produces MIDI note 69.
/// The deferred analysis mechanism delays spectral analysis by ~1024 samples after
/// onset, allowing the FFT window to fill with steady-state signal instead of the
/// broadband transient impulse.
#[test]
fn test_audio_to_midi_detects_a4_440hz() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 1, 0);
    context.transport = &transport;

    let mut node = create_primed_node(&mut pool, &context);

    let signal_frames = 8192;
    let audio_in = make_sine_buffer(&mut pool, 440.0, 44100.0, signal_frames);

    let inputs = vec![
        DataValue::Audio(audio_in),
        DataValue::Control(-40.0),
        DataValue::Control(50.0),
        DataValue::Control(2000.0),
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), signal_frames, &mut pool, &context)
        .into_inner();

    let note_ons = extract_note_on_events(&outputs);
    assert!(
        !note_ons.is_empty(),
        "No NoteOn events detected for 440Hz sine"
    );

    // A4 = MIDI note 69. Allow ±1 semitone for FFT bin quantization.
    let detected_note = note_ons[0].0;
    assert!(
        (68..=70).contains(&detected_note),
        "Expected MIDI note 69 (A4, 440Hz) ±1, got note {} (≈{:.1} Hz)",
        detected_note,
        440.0 * 2.0_f32.powf((f32::from(detected_note) - 69.0) / 12.0)
    );
}

/// Test detection of C4 (261.63 Hz, MIDI note 60).
#[test]
fn test_audio_to_midi_detects_c4_262hz() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 1, 0);
    context.transport = &transport;

    let mut node = create_primed_node(&mut pool, &context);

    let signal_frames = 8192;
    let audio_in = make_sine_buffer(&mut pool, 261.63, 44100.0, signal_frames);

    let inputs = vec![
        DataValue::Audio(audio_in),
        DataValue::Control(-40.0),
        DataValue::Control(50.0),
        DataValue::Control(2000.0),
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), signal_frames, &mut pool, &context)
        .into_inner();

    let note_ons = extract_note_on_events(&outputs);
    assert!(
        !note_ons.is_empty(),
        "No NoteOn events detected for 261.63Hz sine (C4)"
    );

    // C4 = MIDI note 60. Allow ±1 semitone for FFT bin quantization.
    let detected_note = note_ons[0].0;
    assert!(
        (59..=61).contains(&detected_note),
        "Expected MIDI note 60 (C4, 261.63Hz) ±1, got note {} (≈{:.1} Hz)",
        detected_note,
        440.0 * 2.0_f32.powf((f32::from(detected_note) - 69.0) / 12.0)
    );
}

/// Test detection of A5 (880 Hz, MIDI note 81).
#[test]
fn test_audio_to_midi_detects_a5_880hz() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 1, 0);
    context.transport = &transport;

    let mut node = create_primed_node(&mut pool, &context);

    let signal_frames = 8192;
    let audio_in = make_sine_buffer(&mut pool, 880.0, 44100.0, signal_frames);

    let inputs = vec![
        DataValue::Audio(audio_in),
        DataValue::Control(-40.0),
        DataValue::Control(50.0),
        DataValue::Control(2000.0),
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), signal_frames, &mut pool, &context)
        .into_inner();

    let note_ons = extract_note_on_events(&outputs);
    assert!(
        !note_ons.is_empty(),
        "No NoteOn events detected for 880Hz sine (A5)"
    );

    // A5 = MIDI note 81. Allow ±1 semitone for FFT bin quantization.
    let detected_note = note_ons[0].0;
    assert!(
        (80..=82).contains(&detected_note),
        "Expected MIDI note 81 (A5, 880Hz) ±1, got note {} (≈{:.1} Hz)",
        detected_note,
        440.0 * 2.0_f32.powf((f32::from(detected_note) - 69.0) / 12.0)
    );
}

/// Test that silence produces no MIDI events.
#[test]
fn test_audio_to_midi_silence_no_notes() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 1, 0);
    context.transport = &transport;

    let mut node = create_primed_node(&mut pool, &context);

    let signal_frames = 8192;
    let silence = pool.get_audio_buffer(signal_frames, 1);

    let inputs = vec![
        DataValue::Audio(silence),
        DataValue::Control(-40.0),
        DataValue::Control(50.0),
        DataValue::Control(2000.0),
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), signal_frames, &mut pool, &context)
        .into_inner();

    let note_ons = extract_note_on_events(&outputs);
    assert!(
        note_ons.is_empty(),
        "Silence should produce no NoteOn events, got: {note_ons:?}"
    );
}

/// Test that sub-threshold signals produce no MIDI events.
#[test]
fn test_audio_to_midi_sub_threshold_no_notes() {
    audio_engine::buffer_pool::set_allow_pool_expansion(true);
    let mut pool = AudioBufferPool::new();
    let transport = Transport::default();
    let mut context = ProcessContext::new(44100.0, 1, 0);
    context.transport = &transport;

    let mut node = create_primed_node(&mut pool, &context);

    // Amplitude of 0.001 (-60 dB) is well below the -40 dB threshold
    let signal_frames = 8192;
    let mut audio_in = pool.get_audio_buffer(signal_frames, 1);
    for frame in 0..signal_frames {
        let t = frame as f32 / 44100.0;
        audio_in.as_raw_mut()[frame] = 0.001 * (2.0 * PI * 440.0 * t).sin();
    }

    let inputs = vec![
        DataValue::Audio(audio_in),
        DataValue::Control(-40.0),
        DataValue::Control(50.0),
        DataValue::Control(2000.0),
    ];

    let outputs = node
        .process_buffer(DataBatch::new(inputs), signal_frames, &mut pool, &context)
        .into_inner();

    let note_ons = extract_note_on_events(&outputs);
    assert!(
        note_ons.is_empty(),
        "Sub-threshold signal should produce no NoteOn events, got: {note_ons:?}"
    );
}

#[test]
fn test_audio_to_midi_mocks() {
    let mut node = AudioToMidiNode::default();

    let latency = node.latency_samples();
    assert_eq!(latency, 0);

    let voices = node.active_voices();
    assert_eq!(voices, 0);

    let status = node.poll_status();
    assert!(status.is_none());
}
