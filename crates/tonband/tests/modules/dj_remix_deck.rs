use tonband::{
    events::{MidiEvent, TimedMidiEvent},
    graph::{DataValue, GraphNode},
    modules::dj_remix_deck::{DjRemixDeckNode, RemixSlotParam},
};

use crate::harness::TestHarness;

#[test]
fn test_dj_remix_deck_playback() {
    let mut harness = TestHarness::new();
    let mut node = DjRemixDeckNode {
        sync_quantize: 0.0,
        ..Default::default()
    };

    // Load sample into pad 0 (note 36)
    let sample_data = vec![1.0; 44_100 * 2]; // 1 second of stereo 1.0s
    node.handle_message(tonband::graph::GraphMessage::LoadSample {
        layer: 0,
        note: 36,
        data: sample_data.into(),
        sample_rate: None,
        channels: None,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });

    // Inject MIDI directly
    node.handle_message(tonband::graph::GraphMessage::MidiEvent(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 36,
                velocity: 1.0,
            },
        },
    ]));

    let outputs = harness.process(&mut node, vec![], 4410); // 100ms
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Validate output
    let mut has_audio = false;
    for sample in data {
        if sample > 0.5 {
            has_audio = true;
            break;
        }
    }

    assert!(has_audio, "Remix Deck should output audio when triggered");
}

#[test]
fn test_dj_remix_deck_4x4_mapping() {
    let mut node = DjRemixDeckNode {
        sync_quantize: 0.0,
        ..Default::default()
    };

    let notes = [
        36, 38, 42, 46, // Row 1
        39, 49, 51, 56, // Row 2
        41, 43, 45, 47, // Row 3
        48, 50, 53, 55, // Row 4
    ];

    let sample_data = vec![0.5; 44_100];

    // Load to all slots
    for (i, &note) in notes.iter().enumerate() {
        node.handle_message(tonband::graph::GraphMessage::LoadSample {
            layer: 0,
            note,
            data: sample_data.clone().into(),
            sample_rate: None,
            channels: None,
            note_range: None,
            velocity_range: None,
            base_bpm: None,
        });
        assert_eq!(
            node.slots[i].audio_data.len(),
            44_100,
            "Slot {i} should be loaded"
        );
    }

    // Trigger all slots
    for &note in &notes {
        node.handle_message(tonband::graph::GraphMessage::MidiEvent(vec![
            TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note,
                    velocity: 1.0,
                },
            },
        ]));
    }

    // Process a bit to consume the events
    let mut harness = TestHarness::new();
    let _outputs = harness.process(&mut node, vec![], 128);

    // Verify all 16 slots are active
    for (i, slot) in node.slots.iter().enumerate().take(16) {
        assert!(slot.active, "Slot {i} should be active");
    }
}

/// MIDI note of remix deck pad 0.
const PAD0_NOTE: u8 = 36;
/// One second of stereo audio at the harness rate.
const ONE_SECOND_FRAMES: usize = 44_100;
/// Frames rendered per decay comparison (~250 ms).
const TAIL_FRAMES: usize = 11_025;

/// Plays pad 0 (a constant full-scale second) with `decay` and returns the
/// energy of the first [`TAIL_FRAMES`] rendered through `process`.
fn pad0_energy_with_decay(decay: f32) -> f32 {
    let mut node = DjRemixDeckNode {
        sync_quantize: 0.0,
        ..Default::default()
    };
    node.handle_message(tonband::graph::GraphMessage::LoadSample {
        layer: 0,
        note: PAD0_NOTE,
        data: vec![1.0; ONE_SECOND_FRAMES * 2].into(),
        sample_rate: None,
        channels: None,
        note_range: None,
        velocity_range: None,
        base_bpm: None,
    });
    node.set_parameter(&RemixSlotParam::Decay.name(0), DataValue::Control(decay));
    node.handle_message(tonband::graph::GraphMessage::MidiEvent(vec![
        TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: PAD0_NOTE,
                velocity: 1.0,
            },
        },
    ]));

    let mut harness = TestHarness::new();
    let outputs = harness.process(&mut node, vec![], TAIL_FRAMES);
    TestHarness::get_audio_data(&outputs[0])
        .iter()
        .map(|sample| sample * sample)
        .sum()
}

#[test]
fn test_dj_remix_deck_slot_decay_shortens_rendered_tail() {
    let held = pad0_energy_with_decay(RemixSlotParam::Decay.default_value());
    let short = pad0_energy_with_decay(0.0);
    assert!(held > 0.0, "held pad must sound");
    assert!(
        short < held * 0.1,
        "decay 0 must cut the tail: short {short} vs held {held}"
    );
}
