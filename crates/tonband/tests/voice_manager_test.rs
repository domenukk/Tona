//! Integration tests for the `VoiceManager` module.
//!
//! Tests voice allocation/stealing, polyphony limits, note-on/note-off handling,
//! voice reuse, max voices boundary, and MPE control dispatch.

use tonband::{
    events::MidiEvent,
    modules::voice_manager::{Voice, VoiceManager},
};

const SR: f32 = 44100.0;

/// Mock voice for testing that tracks state transitions.
#[derive(Debug, Clone)]
struct TestVoice {
    note: u8,
    channel: u8,
    velocity: f32,
    active: bool,
    idle: bool,
    pressure: f32,
    timbre: f32,
    pan: f32,
    steal_count: u32,
}

impl Default for TestVoice {
    fn default() -> Self {
        Self {
            note: 0,
            channel: 0,
            velocity: 0.0,
            active: false,
            idle: true,
            pressure: 0.0,
            timbre: 0.0,
            pan: 0.0,
            steal_count: 0,
        }
    }
}

impl Voice for TestVoice {
    fn is_idle(&self) -> bool {
        self.idle
    }
    fn steal_priority(&self) -> f32 {
        self.velocity
    }
    fn prepare_steal(&mut self, _sr: f32) {
        self.steal_count += 1;
        self.active = false;
        self.idle = true;
    }
    fn trigger_note(&mut self, note: u8, ch: u8, vel: f32, _sr: f32) {
        self.note = note;
        self.channel = ch;
        self.velocity = vel;
        self.active = true;
        self.idle = false;
    }
    fn release_note(&mut self) {
        self.active = false;
        self.idle = true;
    }
    fn note(&self) -> u8 {
        self.note
    }
    fn channel(&self) -> u8 {
        self.channel
    }
    fn is_active(&self) -> bool {
        self.active
    }
    fn set_pressure(&mut self, p: f32) {
        self.pressure = p;
    }
    fn set_timbre(&mut self, t: f32) {
        self.timbre = t;
    }
    fn set_pan(&mut self, p: f32) {
        self.pan = p;
    }
}

type VM = VoiceManager<TestVoice>;

// ─── Test 1: Basic voice allocation ─────────────────────────────────────────

#[test]
fn test_basic_allocation_assigns_correct_note_channel_velocity() {
    let mut vm = VM::new(8);
    assert!(vm.voices.iter().all(|v| v.is_idle()));

    vm.trigger(60, 1, 0.8, SR, 0.25);

    let active: Vec<_> = vm.voices.iter().filter(|v| v.is_active()).collect();
    assert_eq!(active.len(), 1, "Exactly one voice active after trigger");
    assert_eq!(active[0].note(), 60);
    assert_eq!(active[0].channel(), 1);
    assert!((active[0].velocity - 0.8).abs() < f32::EPSILON);
    assert!((active[0].pan - 0.25).abs() < f32::EPSILON);
}

// ─── Test 2: Polyphony fills all voices ─────────────────────────────────────

#[test]
fn test_polyphony_fills_all_voices() {
    let pool = 4;
    let mut vm = VM::new(pool);

    for note in 60..64 {
        vm.trigger(note, 0, 0.5, SR, 0.0);
    }

    let active = vm.voices.iter().filter(|v| v.is_active()).count();
    assert_eq!(active, pool, "All {pool} voices should be active");
}

// ─── Test 3: Voice stealing replaces lowest priority ────────────────────────

#[test]
fn test_voice_stealing_replaces_lowest_priority() {
    let pool = 3;
    let mut vm = VM::new(pool);

    vm.trigger(60, 0, 0.2, SR, 0.0); // lowest priority
    vm.trigger(62, 0, 0.5, SR, 0.0);
    vm.trigger(64, 0, 0.9, SR, 0.0); // highest priority

    // All full, trigger one more
    vm.trigger(66, 0, 0.7, SR, 0.0);

    let active = vm.voices.iter().filter(|v| v.is_active()).count();
    assert_eq!(active, pool);
    assert!(
        vm.voices.iter().any(|v| v.is_active() && v.note() == 66),
        "New note 66 should be active"
    );
    assert!(
        !vm.voices
            .iter()
            .any(|v| v.is_active() && v.note() == 60 && (v.velocity - 0.2).abs() < f32::EPSILON),
        "Lowest priority voice (note 60) should have been stolen"
    );
}

// ─── Test 4: Note-off releases matching voice ───────────────────────────────

#[test]
fn test_note_off_releases_matching_voice_only() {
    let mut vm = VM::new(4);

    vm.trigger(60, 1, 0.8, SR, 0.0);
    vm.trigger(62, 1, 0.6, SR, 0.0);
    vm.trigger(64, 2, 0.7, SR, 0.0);

    vm.release(60, 1);

    assert!(
        !vm.voices
            .iter()
            .any(|v| v.is_active() && v.note() == 60 && v.channel() == 1)
    );
    assert!(vm.voices.iter().any(|v| v.is_active() && v.note() == 62));
    assert!(vm.voices.iter().any(|v| v.is_active() && v.note() == 64));
}

// ─── Test 5: Voice reuse after release ──────────────────────────────────────

#[test]
fn test_voice_reuse_after_release() {
    let mut vm = VM::new(2);

    vm.trigger(60, 0, 0.5, SR, 0.0);
    vm.trigger(62, 0, 0.5, SR, 0.0);

    // Release note 60 — its slot becomes idle
    vm.release(60, 0);

    // Trigger a new note — should reuse the freed slot, not steal
    vm.trigger(64, 0, 0.5, SR, 0.0);

    let active = vm.voices.iter().filter(|v| v.is_active()).count();
    assert_eq!(active, 2, "Should have 2 active voices after reuse");
    assert!(vm.voices.iter().any(|v| v.is_active() && v.note() == 62));
    assert!(vm.voices.iter().any(|v| v.is_active() && v.note() == 64));
}

// ─── Test 6: MIDI NoteOn/NoteOff dispatch ───────────────────────────────────

#[test]
fn test_midi_note_on_off_dispatch() {
    let mut vm = VM::new(4);

    vm.process_midi_event(
        MidiEvent::NoteOn {
            note: 72,
            velocity: 0.9,
            channel: 0,
        },
        SR,
        0.0,
    );
    assert_eq!(vm.voices.iter().filter(|v| v.is_active()).count(), 1);

    vm.process_midi_event(
        MidiEvent::NoteOff {
            note: 72,
            velocity: 0.0,
            channel: 0,
        },
        SR,
        0.0,
    );
    assert_eq!(vm.voices.iter().filter(|v| v.is_active()).count(), 0);

    // NoteOn with velocity 0 should act as NoteOff
    vm.process_midi_event(
        MidiEvent::NoteOn {
            note: 60,
            velocity: 0.5,
            channel: 0,
        },
        SR,
        0.0,
    );
    vm.process_midi_event(
        MidiEvent::NoteOn {
            note: 60,
            velocity: 0.0,
            channel: 0,
        },
        SR,
        0.0,
    );
    assert_eq!(vm.voices.iter().filter(|v| v.is_active()).count(), 0);
}

// ─── Test 7: MPE poly pressure and channel pressure ─────────────────────────

#[test]
fn test_mpe_pressure_dispatch() {
    let mut vm = VM::new(4);
    vm.trigger(60, 0, 0.8, SR, 0.0);
    vm.trigger(64, 1, 0.7, SR, 0.0);

    // PolyPressure targets note 60 channel 0
    vm.process_midi_event(
        MidiEvent::PolyPressure {
            note: 60,
            pressure: 0.75,
            channel: 0,
        },
        SR,
        0.0,
    );
    let v60 = vm
        .voices
        .iter()
        .find(|v| v.is_active() && v.note() == 60)
        .unwrap();
    assert!((v60.pressure - 0.75).abs() < f32::EPSILON);
    let v64 = vm
        .voices
        .iter()
        .find(|v| v.is_active() && v.note() == 64)
        .unwrap();
    assert!(
        v64.pressure.abs() < f32::EPSILON,
        "PolyPressure shouldn't affect other voices"
    );

    // ChannelPressure on channel 1
    vm.process_midi_event(
        MidiEvent::ChannelPressure {
            pressure: 0.5,
            channel: 1,
        },
        SR,
        0.0,
    );
    let v64 = vm
        .voices
        .iter()
        .find(|v| v.is_active() && v.note() == 64)
        .unwrap();
    assert!((v64.pressure - 0.5).abs() < f32::EPSILON);
}

// ─── Test 8: MPE CC74 timbre dispatch ───────────────────────────────────────

#[test]
fn test_mpe_timbre_dispatch() {
    let mut vm = VM::new(4);
    vm.trigger(60, 0, 0.8, SR, 0.0);
    vm.trigger(64, 1, 0.7, SR, 0.0);

    vm.process_midi_event(
        MidiEvent::ControlChange {
            controller: 74,
            value: 0.9,
            channel: 0,
        },
        SR,
        0.0,
    );

    let v60 = vm
        .voices
        .iter()
        .find(|v| v.is_active() && v.note() == 60)
        .unwrap();
    assert!((v60.timbre - 0.9).abs() < f32::EPSILON);
    let v64 = vm
        .voices
        .iter()
        .find(|v| v.is_active() && v.note() == 64)
        .unwrap();
    assert!(
        v64.timbre.abs() < f32::EPSILON,
        "CC74 on ch0 shouldn't affect ch1"
    );
}

// ─── Test 9: kill_lowest_priority_voice ─────────────────────────────────────

#[test]
fn test_kill_lowest_priority_voice() {
    let mut vm = VM::new(4);
    vm.trigger(60, 0, 0.3, SR, 0.0); // lowest priority
    vm.trigger(64, 0, 0.8, SR, 0.0);
    vm.trigger(67, 0, 0.6, SR, 0.0);

    vm.kill_lowest_priority_voice(SR);

    let stolen = vm
        .voices
        .iter()
        .find(|v| v.note() == 60 && v.steal_count > 0);
    assert!(
        stolen.is_some(),
        "Lowest priority (note 60) should be killed"
    );
    assert!(vm.voices.iter().any(|v| v.is_active() && v.note() == 64));
    assert!(vm.voices.iter().any(|v| v.is_active() && v.note() == 67));
}

// ─── Test 10: Max voices boundary — single voice pool ───────────────────────

#[test]
fn test_single_voice_pool_steals_correctly() {
    let mut vm = VM::new(1);

    vm.trigger(60, 0, 0.5, SR, 0.0);
    assert_eq!(vm.voices.iter().filter(|v| v.is_active()).count(), 1);

    // Trigger another — must steal the only voice
    vm.trigger(72, 0, 0.9, SR, 0.0);
    assert_eq!(vm.voices.iter().filter(|v| v.is_active()).count(), 1);
    assert_eq!(vm.voices[0].note(), 72);
}

// ─── Test 11: Release on wrong channel is no-op ─────────────────────────────

#[test]
fn test_release_wrong_channel_is_noop() {
    let mut vm = VM::new(4);
    vm.trigger(60, 0, 0.5, SR, 0.0);

    // Release same note but different channel — should NOT release
    vm.release(60, 1);
    assert!(
        vm.voices
            .iter()
            .any(|v| v.is_active() && v.note() == 60 && v.channel() == 0),
        "Voice on channel 0 should still be active after release on channel 1"
    );
}
