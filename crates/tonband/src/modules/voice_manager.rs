//! Generic voice manager for polyphonic synthesizer nodes.
//!
//! Consolidates voice allocation, stealing, MIDI dispatch, and polyphony
//! management shared between [`crate::modules::synth::SynthNode`] and
//! [`crate::modules::fm::FmSynthNode`].

use alloc::vec::Vec;

use crate::{
    events::{MidiEvent, TimedMidiEvent},
    graph::AudioBufferPool,
};

/// Trait implemented by each synth's voice type.
///
/// Provides the voice-level hooks that [`VoiceManager`] needs for allocation,
/// stealing, triggering, releasing, and MPE control.
pub trait Voice: Default {
    /// Is this voice completely idle and available for allocation?
    fn is_idle(&self) -> bool;

    /// Steal priority — lower values are stolen first.
    fn steal_priority(&self) -> f32;

    /// Prepare a voice for stealing (e.g. fast envelope release).
    /// No-op for synths that hard-steal.
    fn prepare_steal(&mut self, sample_rate: f32);

    /// Trigger (note-on) the voice with the given note, channel, and velocity.
    fn trigger_note(&mut self, note: u8, channel: u8, velocity: f32, sample_rate: f32);

    /// Release (note-off) the voice.
    fn release_note(&mut self);

    /// Immediately silence the voice (MIDI CC 120 All Sound Off).
    ///
    /// Defaults to [`Self::release_note`] for voice implementations without an
    /// explicit hard-silence path.
    fn kill_sound(&mut self) {
        self.release_note();
    }

    /// The MIDI note number currently assigned.
    fn note(&self) -> u8;

    /// The MIDI channel currently assigned.
    fn channel(&self) -> u8;

    /// Whether the voice is logically active (playing or releasing).
    fn is_active(&self) -> bool;

    /// Set per-voice MPE aftertouch pressure.
    fn set_pressure(&mut self, pressure: f32);

    /// Set per-voice MPE timbre (CC 74).
    fn set_timbre(&mut self, timbre: f32);

    /// Set per-voice filter resonance (CC 71).
    fn set_resonance(&mut self, _resonance: f32) {}

    /// Set the stereo pan position for this voice.
    fn set_pan(&mut self, pan: f32);

    /// Set the pitch bend value for this voice (typically -1.0 to 1.0).
    fn set_pitch_bend(&mut self, _value: f32) {}

    /// Trigger the voice in legato mode (retune pitch without resetting oscillator phase
    /// or retriggering envelopes from zero). Defaults to standard `trigger_note`.
    fn trigger_note_legato(&mut self, note: u8, channel: u8, velocity: f32, sample_rate: f32) {
        self.trigger_note(note, channel, velocity, sample_rate);
    }
}

/// Generic voice manager handling allocation, stealing, and MIDI dispatch.
///
/// `V` is the concrete voice type (e.g. `SynthVoice`, `FmSynthVoice`).
pub struct VoiceManager<V: Voice> {
    /// The voice pool. Public so node-level DSP loops can iterate directly.
    pub voices: Vec<V>,
    /// Maximum active non-dying voices allowed before stealing (`<= voices.len()`).
    pub max_voices: usize,
    /// MIDI events buffered between `handle_midi_event_impl` calls and the
    /// next `process()` invocation.
    pub pending_midi: Vec<TimedMidiEvent>,
    /// Scratch buffer used during a single `process()` call to collect all
    /// MIDI events (pending + input) before dispatching.
    pub midi_scratch: Vec<TimedMidiEvent>,
    /// Pre-allocated heap-boxed sub-block MIDI slicer scratch (`0` RT allocs, `0` stack bytes).
    pub sorted_midi_scratch: alloc::boxed::Box<crate::dsp::sub_block_slicer::SortedMidiEvents>,
    /// Whether overlapping notes retune an active voice in legato mode without
    /// resetting oscillator phase or retriggering envelopes from zero.
    pub legato: bool,
}

impl<V: Voice + core::fmt::Debug> core::fmt::Debug for VoiceManager<V> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VoiceManager")
            .field("voice_count", &self.voices.len())
            .field("max_voices", &self.max_voices)
            .field("pending_midi", &self.pending_midi.len())
            .field("legato", &self.legato)
            .finish_non_exhaustive()
    }
}

impl<V: Voice> VoiceManager<V> {
    /// Create a new voice manager with `pool_size` pre-allocated voices.
    #[must_use]
    pub fn new(pool_size: usize) -> Self {
        Self::with_max_voices(pool_size, pool_size)
    }

    /// Create a new voice manager with `pool_size` pre-allocated slots and a logical
    /// `max_voices` polyphony cap (extra slots serve as graceful steal-fadeout headroom).
    #[must_use]
    pub fn with_max_voices(pool_size: usize, max_voices: usize) -> Self {
        let mut voices = Vec::with_capacity(pool_size);
        for _ in 0..pool_size {
            voices.push(V::default());
        }
        Self {
            voices,
            max_voices: max_voices.max(1),
            pending_midi: Vec::with_capacity(32),
            midi_scratch: Vec::with_capacity(32),
            sorted_midi_scratch: alloc::boxed::Box::new(
                crate::dsp::sub_block_slicer::SortedMidiEvents::from_slice(&[], 0),
            ),
            legato: false,
        }
    }

    /// Find an idle voice, or steal the lowest-priority voice when `max_voices` is reached,
    /// then trigger the new note.
    pub fn trigger(&mut self, note: u8, channel: u8, velocity: f32, sample_rate: f32, pan: f32) {
        if self.legato
            && let Some(voice) = self
                .voices
                .iter_mut()
                .find(|v| v.is_active() && !v.is_idle() && v.steal_priority() >= 0.0)
        {
            voice.trigger_note_legato(note, channel, velocity, sample_rate);
            return;
        }

        let cap = self.max_voices.max(1);
        let active_non_dying = self
            .voices
            .iter()
            .filter(|v| v.is_active() && !v.is_idle() && v.steal_priority() >= 0.0)
            .count();

        // Phase 1: under the polyphony cap, use any truly idle slot directly.
        if active_non_dying < cap
            && let Some(voice) = self.voices.iter_mut().find(|v| v.is_idle())
        {
            voice.trigger_note(note, channel, velocity, sample_rate);
            voice.set_pan(pan);
            return;
        }

        // Phase 2: at/above `max_voices` (or pool full) — fade out excess non-dying voices so
        // after triggering the new note, active non-dying voices stay `<= cap`.
        let steals_needed = (active_non_dying + 1).saturating_sub(cap).max(1);
        let mut last_stolen_idx = 0;
        let mut last_priority_dropped = false;
        for _ in 0..steals_needed {
            let best_idx = self
                .voices
                .iter()
                .enumerate()
                .filter(|(_, v)| v.is_active() && !v.is_idle() && v.steal_priority() >= 0.0)
                .min_by(|(_, a), (_, b)| {
                    a.steal_priority()
                        .partial_cmp(&b.steal_priority())
                        .unwrap_or(core::cmp::Ordering::Equal)
                })
                .or_else(|| {
                    self.voices.iter().enumerate().min_by(|(_, a), (_, b)| {
                        a.steal_priority()
                            .partial_cmp(&b.steal_priority())
                            .unwrap_or(core::cmp::Ordering::Equal)
                    })
                })
                .map_or(0, |(i, _)| i);
            let p_before = self.voices[best_idx].steal_priority();
            self.voices[best_idx].prepare_steal(sample_rate);
            let p_after = self.voices[best_idx].steal_priority();
            last_stolen_idx = best_idx;
            last_priority_dropped = p_after < p_before && self.voices.len() > 1;
        }

        // Allocate the new note into an idle headroom slot if available, else the lowest-priority slot.
        if let Some(voice) = self.voices.iter_mut().find(|v| v.is_idle()) {
            voice.trigger_note(note, channel, velocity, sample_rate);
            voice.set_pan(pan);
        } else {
            let victim_idx = self
                .voices
                .iter()
                .enumerate()
                .filter(|(i, _)| !last_priority_dropped || *i != last_stolen_idx)
                .min_by(|(_, a), (_, b)| {
                    a.steal_priority()
                        .partial_cmp(&b.steal_priority())
                        .unwrap_or(core::cmp::Ordering::Equal)
                })
                .map_or(last_stolen_idx, |(i, _)| i);
            let voice = &mut self.voices[victim_idx];
            voice.trigger_note(note, channel, velocity, sample_rate);
            voice.set_pan(pan);
        }
    }

    /// Release all voices matching the given note and channel.
    pub fn release(&mut self, note: u8, channel: u8) {
        for voice in &mut self.voices {
            if voice.is_active() && voice.note() == note && voice.channel() == channel {
                voice.release_note();
            }
        }
    }

    /// Immediately silence all voices on `channel` (or every voice when `channel == 0`).
    pub fn all_sound_off(&mut self, channel: u8) {
        for voice in &mut self.voices {
            if (channel == 0 || voice.channel() == channel)
                && (voice.is_active() || !voice.is_idle())
            {
                voice.kill_sound();
            }
        }
    }

    /// Release all active voices on `channel` (or every voice when `channel == 0`).
    pub fn all_notes_off(&mut self, channel: u8) {
        for voice in &mut self.voices {
            if (channel == 0 || voice.channel() == channel) && voice.is_active() {
                voice.release_note();
            }
        }
    }

    /// Process a single MIDI event: NoteOn/Off, `PitchBend`, `PolyPressure`,
    /// `ChannelPressure`, CC 71 (resonance), CC 74 (MPE timbre),
    /// CC 120 (All Sound Off), and CC 123 (All Notes Off).
    pub fn process_midi_event(&mut self, event: MidiEvent, sample_rate: f32, pan: f32) {
        match event {
            MidiEvent::NoteOn {
                note,
                velocity,
                channel,
            } => {
                if velocity > 0.0 {
                    self.trigger(note, channel, velocity, sample_rate, pan);
                } else {
                    self.release(note, channel);
                }
            }
            MidiEvent::NoteOff { note, channel, .. } => {
                self.release(note, channel);
            }
            MidiEvent::PolyPressure {
                note,
                pressure,
                channel,
            } => {
                if let Some(voice) = self
                    .voices
                    .iter_mut()
                    .find(|v| v.is_active() && v.note() == note && v.channel() == channel)
                {
                    voice.set_pressure(pressure);
                }
            }
            MidiEvent::ChannelPressure { pressure, channel } => {
                for voice in &mut self.voices {
                    if voice.is_active() && voice.channel() == channel {
                        voice.set_pressure(pressure);
                    }
                }
            }
            MidiEvent::ControlChange {
                controller: 74,
                value,
                channel,
            } => {
                for voice in &mut self.voices {
                    if voice.is_active() && voice.channel() == channel {
                        voice.set_timbre(value);
                    }
                }
            }
            MidiEvent::ControlChange {
                controller: 71,
                value,
                channel,
            } => {
                for voice in &mut self.voices {
                    if voice.is_active() && voice.channel() == channel {
                        voice.set_resonance(value);
                    }
                }
            }
            MidiEvent::ControlChange {
                controller: crate::dsp::sub_block_slicer::MIDI_CC_ALL_SOUND_OFF,
                channel,
                ..
            } => {
                self.all_sound_off(channel);
            }
            MidiEvent::ControlChange {
                controller: crate::dsp::sub_block_slicer::MIDI_CC_ALL_NOTES_OFF,
                channel,
                ..
            } => {
                self.all_notes_off(channel);
            }
            MidiEvent::PitchBend { channel, value } => {
                for voice in &mut self.voices {
                    if voice.is_active() && voice.channel() == channel {
                        voice.set_pitch_bend(value);
                    }
                }
            }
            _ => {}
        }
    }

    /// Move pending MIDI into the scratch buffer and append input-buffer MIDI.
    ///
    /// Call this at the start of `process()`, then iterate `midi_scratch` to
    /// dispatch events.
    pub fn ingest_midi(
        &mut self,
        input_midi: Option<crate::buffer_pool::PooledBuffer<TimedMidiEvent>>,
        pool: &mut AudioBufferPool,
    ) {
        self.midi_scratch.append(&mut self.pending_midi);
        if let Some(midi_events) = input_midi {
            self.midi_scratch.extend_from_slice(midi_events.as_vec());
            pool.return_midi_buffer(midi_events);
        }
    }

    /// Drain `midi_scratch` into a stack-allocated, sorted [`crate::dsp::sub_block_slicer::SortedMidiEvents`]
    /// so the caller can iterate `sorted.slicer(frames)` while freely mutating `self`.
    #[must_use]
    pub fn take_sorted_midi(
        &mut self,
        frames: usize,
    ) -> crate::dsp::sub_block_slicer::SortedMidiEvents {
        let sorted =
            crate::dsp::sub_block_slicer::SortedMidiEvents::from_slice(&self.midi_scratch, frames);
        self.midi_scratch.clear();
        sorted
    }

    /// Drains `midi_scratch` into `self.sorted_midi_scratch` in place (`0` stack bytes, `0` RT allocs).
    pub fn populate_sorted_midi(&mut self, frames: usize) {
        self.sorted_midi_scratch
            .populate_from_two_slices(&self.midi_scratch, &[], frames);
        self.midi_scratch.clear();
    }

    /// Dispatch all events in `midi_scratch`, then clear it.
    ///
    /// `pan_fn` is called for each `NoteOn` to provide the pan value (e.g.
    /// random spread for Synth, 0.0 for FM).
    pub fn dispatch_midi(&mut self, sample_rate: f32, mut pan_fn: impl FnMut() -> f32) {
        for i in 0..self.midi_scratch.len() {
            let event = self.midi_scratch[i].event;
            let pan = pan_fn();
            self.process_midi_event(event, sample_rate, pan);
        }
        self.midi_scratch.clear();
    }

    /// Kill the active voice with the lowest steal priority.
    pub fn kill_lowest_priority_voice(&mut self, sample_rate: f32) {
        let mut lowest_priority = f32::MAX;
        let mut best_idx = None;
        for (i, voice) in self.voices.iter().enumerate() {
            if voice.is_active() {
                let p = voice.steal_priority();
                if p < lowest_priority {
                    lowest_priority = p;
                    best_idx = Some(i);
                }
            }
        }
        if let Some(idx) = best_idx {
            self.voices[idx].prepare_steal(sample_rate);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mock voice that tracks state transitions for testing.
    #[derive(Debug, Clone)]
    struct MockVoice {
        current_note: u8,
        current_channel: u8,
        velocity: f32,
        active: bool,
        idle: bool,
        pressure: f32,
        timbre: f32,
        pan: f32,
        pitch_bend: f32,
        steal_prepared: bool,
    }

    impl Default for MockVoice {
        fn default() -> Self {
            Self {
                current_note: 0,
                current_channel: 0,
                velocity: 0.0,
                active: false,
                idle: true,
                pressure: 0.0,
                timbre: 0.0,
                pan: 0.0,
                pitch_bend: 0.0,
                steal_prepared: false,
            }
        }
    }

    impl Voice for MockVoice {
        fn is_idle(&self) -> bool {
            self.idle
        }

        fn steal_priority(&self) -> f32 {
            // Lower velocity = lower priority = stolen first.
            self.velocity
        }

        fn prepare_steal(&mut self, _sample_rate: f32) {
            self.steal_prepared = true;
            // Simulate instant steal: voice becomes idle after prepare.
            self.active = false;
            self.idle = true;
        }

        fn trigger_note(&mut self, note: u8, channel: u8, velocity: f32, _sample_rate: f32) {
            self.current_note = note;
            self.current_channel = channel;
            self.velocity = velocity;
            self.active = true;
            self.idle = false;
            self.steal_prepared = false;
        }

        fn release_note(&mut self) {
            self.active = false;
            // Voice is still not idle until envelope finishes; for mock, mark idle.
            self.idle = true;
        }

        fn note(&self) -> u8 {
            self.current_note
        }

        fn channel(&self) -> u8 {
            self.current_channel
        }

        fn is_active(&self) -> bool {
            self.active
        }

        fn set_pressure(&mut self, pressure: f32) {
            self.pressure = pressure;
        }

        fn set_timbre(&mut self, timbre: f32) {
            self.timbre = timbre;
        }

        fn set_pan(&mut self, pan: f32) {
            self.pan = pan;
        }

        fn set_pitch_bend(&mut self, value: f32) {
            self.pitch_bend = value;
        }
    }

    const SAMPLE_RATE: f32 = 44100.0;

    #[test]
    fn test_basic_allocation_triggers_voice_with_correct_note_and_channel() {
        let mut vm = VoiceManager::<MockVoice>::new(4);

        assert!(
            vm.voices.iter().all(|v| v.is_idle()),
            "All voices should start idle"
        );

        vm.trigger(60, 1, 0.8, SAMPLE_RATE, 0.0);

        let active_voices: Vec<_> = vm.voices.iter().filter(|v| v.is_active()).collect();
        assert!(
            active_voices.len() == 1,
            "Exactly one voice should be active after a single trigger, got {}",
            active_voices.len()
        );

        let voice = active_voices[0];
        assert!(
            voice.note() == 60,
            "Triggered voice should have note 60, got {}",
            voice.note()
        );
        assert!(
            voice.channel() == 1,
            "Triggered voice should have channel 1, got {}",
            voice.channel()
        );
        assert!(
            (voice.velocity - 0.8).abs() < f32::EPSILON,
            "Triggered voice should have velocity 0.8, got {}",
            voice.velocity
        );
    }

    #[test]
    fn test_voice_stealing_replaces_lowest_priority_when_pool_full() {
        let pool_size = 3;
        let mut vm = VoiceManager::<MockVoice>::new(pool_size);

        // Fill all voices with increasing velocity (= increasing steal priority).
        vm.trigger(60, 0, 0.2, SAMPLE_RATE, 0.0); // lowest priority
        vm.trigger(62, 0, 0.5, SAMPLE_RATE, 0.0);
        vm.trigger(64, 0, 0.9, SAMPLE_RATE, 0.0); // highest priority

        let active_count = vm.voices.iter().filter(|v| v.is_active()).count();
        assert!(
            active_count == pool_size,
            "All {pool_size} voices should be active before stealing, got {active_count}"
        );

        // Trigger one more — should steal the voice with velocity 0.2 (lowest priority).
        vm.trigger(66, 0, 0.7, SAMPLE_RATE, 0.0);

        let active_count = vm.voices.iter().filter(|v| v.is_active()).count();
        assert!(
            active_count == pool_size,
            "Pool should remain at {pool_size} active voices after stealing, got {active_count}"
        );

        // The note 66 should now be active.
        let has_new_note = vm.voices.iter().any(|v| v.is_active() && v.note() == 66);
        assert!(
            has_new_note,
            "Newly triggered note 66 should be active after stealing"
        );

        // The stolen voice (note 60, velocity 0.2) should have been replaced.
        let has_old_lowest = vm
            .voices
            .iter()
            .any(|v| v.is_active() && v.note() == 60 && (v.velocity - 0.2).abs() < f32::EPSILON);
        assert!(
            !has_old_lowest,
            "Voice with note 60 / velocity 0.2 should have been stolen"
        );
    }

    #[test]
    fn test_release_makes_matching_voice_idle() {
        let mut vm = VoiceManager::<MockVoice>::new(4);

        vm.trigger(60, 1, 0.8, SAMPLE_RATE, 0.0);
        vm.trigger(62, 1, 0.6, SAMPLE_RATE, 0.0);
        vm.trigger(64, 2, 0.7, SAMPLE_RATE, 0.0);

        // Release note 60 on channel 1.
        vm.release(60, 1);

        let note60_active = vm
            .voices
            .iter()
            .any(|v| v.is_active() && v.note() == 60 && v.channel() == 1);
        assert!(
            !note60_active,
            "Note 60 / channel 1 should be inactive after release"
        );

        // Other voices should remain active.
        let note62_active = vm
            .voices
            .iter()
            .any(|v| v.is_active() && v.note() == 62 && v.channel() == 1);
        assert!(note62_active, "Note 62 / channel 1 should still be active");

        let note64_active = vm
            .voices
            .iter()
            .any(|v| v.is_active() && v.note() == 64 && v.channel() == 2);
        assert!(note64_active, "Note 64 / channel 2 should still be active");
    }

    #[test]
    fn test_midi_dispatch_note_on_and_off() {
        let mut vm = VoiceManager::<MockVoice>::new(4);

        // NoteOn via MIDI dispatch.
        vm.process_midi_event(
            MidiEvent::NoteOn {
                note: 72,
                velocity: 0.9,
                channel: 0,
            },
            SAMPLE_RATE,
            0.0,
        );

        let active = vm.voices.iter().filter(|v| v.is_active()).count();
        assert!(
            active == 1,
            "One voice should be active after NoteOn MIDI event, got {active}"
        );

        let voice = vm.voices.iter().find(|v| v.is_active()).unwrap();
        assert!(
            voice.note() == 72,
            "Active voice should have note 72 from MIDI dispatch"
        );

        // NoteOff via MIDI dispatch.
        vm.process_midi_event(
            MidiEvent::NoteOff {
                note: 72,
                velocity: 0.0,
                channel: 0,
            },
            SAMPLE_RATE,
            0.0,
        );

        let active = vm.voices.iter().filter(|v| v.is_active()).count();
        assert!(
            active == 0,
            "No voices should be active after NoteOff, got {active}"
        );

        // NoteOn with velocity 0 should act as NoteOff.
        vm.process_midi_event(
            MidiEvent::NoteOn {
                note: 60,
                velocity: 0.5,
                channel: 0,
            },
            SAMPLE_RATE,
            0.0,
        );
        vm.process_midi_event(
            MidiEvent::NoteOn {
                note: 60,
                velocity: 0.0,
                channel: 0,
            },
            SAMPLE_RATE,
            0.0,
        );

        let active = vm.voices.iter().filter(|v| v.is_active()).count();
        assert!(
            active == 0,
            "NoteOn with velocity 0 should release the voice, got {active} active"
        );
    }

    #[test]
    fn test_midi_dispatch_pressure_and_timbre() {
        let mut vm = VoiceManager::<MockVoice>::new(4);

        // Trigger two voices on different channels.
        vm.trigger(60, 0, 0.8, SAMPLE_RATE, 0.0);
        vm.trigger(64, 1, 0.7, SAMPLE_RATE, 0.0);

        // PolyPressure targets note 60 on channel 0.
        vm.process_midi_event(
            MidiEvent::PolyPressure {
                note: 60,
                pressure: 0.75,
                channel: 0,
            },
            SAMPLE_RATE,
            0.0,
        );

        let v60 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.note() == 60)
            .expect("Voice with note 60 should still be active");
        assert!(
            (v60.pressure - 0.75).abs() < f32::EPSILON,
            "PolyPressure should set pressure to 0.75, got {}",
            v60.pressure
        );

        // Verify note 64 was NOT affected by the poly pressure.
        let v64 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.note() == 64)
            .expect("Voice with note 64 should still be active");
        assert!(
            v64.pressure.abs() < f32::EPSILON,
            "PolyPressure on note 60 should not affect note 64, got pressure {}",
            v64.pressure
        );

        // ChannelPressure on channel 1 should affect only note 64.
        vm.process_midi_event(
            MidiEvent::ChannelPressure {
                pressure: 0.5,
                channel: 1,
            },
            SAMPLE_RATE,
            0.0,
        );

        let v64 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.note() == 64)
            .expect("Voice with note 64 should still be active");
        assert!(
            (v64.pressure - 0.5).abs() < f32::EPSILON,
            "ChannelPressure should set pressure to 0.5 for channel 1 voice, got {}",
            v64.pressure
        );

        // CC 74 (timbre) on channel 0 should affect note 60 only.
        vm.process_midi_event(
            MidiEvent::ControlChange {
                controller: 74,
                value: 0.9,
                channel: 0,
            },
            SAMPLE_RATE,
            0.0,
        );

        let v60 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.note() == 60)
            .expect("Voice with note 60 should still be active");
        assert!(
            (v60.timbre - 0.9).abs() < f32::EPSILON,
            "CC74 should set timbre to 0.9 for channel 0 voice, got {}",
            v60.timbre
        );

        let v64 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.note() == 64)
            .expect("Voice with note 64 should still be active");
        assert!(
            v64.timbre.abs() < f32::EPSILON,
            "CC74 on channel 0 should not affect channel 1 voice timbre, got {}",
            v64.timbre
        );
    }

    #[test]
    fn test_kill_lowest_priority_voice_prepares_steal_on_correct_voice() {
        let mut vm = VoiceManager::<MockVoice>::new(4);

        // Trigger 3 voices with different priorities (velocity).
        vm.trigger(60, 0, 0.3, SAMPLE_RATE, 0.0); // lowest priority
        vm.trigger(64, 0, 0.8, SAMPLE_RATE, 0.0);
        vm.trigger(67, 0, 0.6, SAMPLE_RATE, 0.0);

        // Kill the lowest priority.
        vm.kill_lowest_priority_voice(SAMPLE_RATE);

        // The voice with velocity 0.3 (note 60) should have been prepared for steal.
        // In our mock, prepare_steal sets idle=true, active=false, steal_prepared=true.
        let stolen = vm
            .voices
            .iter()
            .find(|v| v.note() == 60 && v.steal_prepared);
        assert!(
            stolen.is_some(),
            "Voice with lowest priority (note 60, velocity 0.3) should be prepared for steal"
        );

        // The other two voices should remain active and not prepared for steal.
        let v64 = vm
            .voices
            .iter()
            .find(|v| v.note() == 64 && v.is_active())
            .expect("Voice with note 64 should still be active");
        assert!(
            !v64.steal_prepared,
            "Voice with note 64 should not be prepared for steal"
        );

        let v67 = vm
            .voices
            .iter()
            .find(|v| v.note() == 67 && v.is_active())
            .expect("Voice with note 67 should still be active");
        assert!(
            !v67.steal_prepared,
            "Voice with note 67 should not be prepared for steal"
        );
    }

    // ── Acceptance Tests ──────────────────────────────────────────────

    #[test]
    fn test_pitch_bend_dispatched_to_matching_channel_only() {
        let mut vm = VoiceManager::<MockVoice>::new(4);

        // Trigger voices on two different channels.
        vm.trigger(60, 1, 0.8, SAMPLE_RATE, 0.0);
        vm.trigger(64, 2, 0.7, SAMPLE_RATE, 0.0);

        // Send PitchBend on channel 1.
        vm.process_midi_event(
            MidiEvent::PitchBend {
                channel: 1,
                value: 0.5,
            },
            SAMPLE_RATE,
            0.0,
        );

        // Channel 1 voice should have pitch_bend set.
        let v60 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.note() == 60 && v.channel() == 1)
            .expect("Voice on channel 1 should be active");
        assert!(
            (v60.pitch_bend - 0.5).abs() < f32::EPSILON,
            "PitchBend should set value to 0.5 for channel 1 voice, got {}",
            v60.pitch_bend
        );

        // Channel 2 voice should NOT be affected.
        let v64 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.note() == 64 && v.channel() == 2)
            .expect("Voice on channel 2 should be active");
        assert!(
            v64.pitch_bend.abs() < f32::EPSILON,
            "PitchBend on channel 1 should not affect channel 2 voice, got {}",
            v64.pitch_bend
        );
    }

    #[test]
    fn test_midi_note_on_off_routes_correctly_to_voices() {
        let mut vm = VoiceManager::<MockVoice>::new(4);

        // NoteOn should activate a voice with correct note and channel.
        vm.process_midi_event(
            MidiEvent::NoteOn {
                note: 60,
                velocity: 0.9,
                channel: 0,
            },
            SAMPLE_RATE,
            0.0,
        );
        let active: Vec<_> = vm.voices.iter().filter(|v| v.is_active()).collect();
        assert_eq!(active.len(), 1, "One voice should be active after NoteOn");
        assert_eq!(active[0].note(), 60, "Active voice should have note 60");
        assert_eq!(
            active[0].channel(),
            0,
            "Active voice should be on channel 0"
        );

        // NoteOff should deactivate the matching voice.
        vm.process_midi_event(
            MidiEvent::NoteOff {
                note: 60,
                velocity: 0.0,
                channel: 0,
            },
            SAMPLE_RATE,
            0.0,
        );
        let active_count = vm.voices.iter().filter(|v| v.is_active()).count();
        assert_eq!(active_count, 0, "No voices should be active after NoteOff");

        // NoteOff for wrong channel should NOT deactivate.
        vm.process_midi_event(
            MidiEvent::NoteOn {
                note: 64,
                velocity: 0.8,
                channel: 1,
            },
            SAMPLE_RATE,
            0.0,
        );
        vm.process_midi_event(
            MidiEvent::NoteOff {
                note: 64,
                velocity: 0.0,
                channel: 2, // wrong channel
            },
            SAMPLE_RATE,
            0.0,
        );
        let still_active = vm
            .voices
            .iter()
            .any(|v| v.is_active() && v.note() == 64 && v.channel() == 1);
        assert!(
            still_active,
            "NoteOff on wrong channel should not deactivate the voice"
        );
    }

    #[test]
    fn test_mpe_pressure_slide_bend_reach_correct_voice() {
        let mut vm = VoiceManager::<MockVoice>::new(4);

        // Activate voices on different channels.
        vm.trigger(60, 1, 0.8, SAMPLE_RATE, 0.0);
        vm.trigger(64, 2, 0.7, SAMPLE_RATE, 0.0);

        // PitchBend on channel 1 → only channel 1 affected.
        vm.process_midi_event(
            MidiEvent::PitchBend {
                channel: 1,
                value: -0.3,
            },
            SAMPLE_RATE,
            0.0,
        );
        let v_ch1 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.channel() == 1)
            .unwrap();
        assert!(
            (v_ch1.pitch_bend - (-0.3)).abs() < f32::EPSILON,
            "Channel 1 voice should have pitch_bend -0.3, got {}",
            v_ch1.pitch_bend
        );
        let v_ch2 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.channel() == 2)
            .unwrap();
        assert!(
            v_ch2.pitch_bend.abs() < f32::EPSILON,
            "Channel 2 voice pitch_bend should be 0.0, got {}",
            v_ch2.pitch_bend
        );

        // PolyPressure for note 60 on channel 1 → only that voice gets pressure.
        vm.process_midi_event(
            MidiEvent::PolyPressure {
                note: 60,
                pressure: 0.6,
                channel: 1,
            },
            SAMPLE_RATE,
            0.0,
        );
        let v_ch1 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.channel() == 1)
            .unwrap();
        assert!(
            (v_ch1.pressure - 0.6).abs() < f32::EPSILON,
            "Channel 1 voice should have pressure 0.6, got {}",
            v_ch1.pressure
        );
        let v_ch2 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.channel() == 2)
            .unwrap();
        assert!(
            v_ch2.pressure.abs() < f32::EPSILON,
            "Channel 2 voice pressure should be 0.0, got {}",
            v_ch2.pressure
        );

        // CC 74 (timbre) on channel 2 → only channel 2 voice affected.
        vm.process_midi_event(
            MidiEvent::ControlChange {
                controller: 74,
                value: 0.8,
                channel: 2,
            },
            SAMPLE_RATE,
            0.0,
        );
        let v_ch1 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.channel() == 1)
            .unwrap();
        assert!(
            v_ch1.timbre.abs() < f32::EPSILON,
            "Channel 1 voice timbre should be 0.0, got {}",
            v_ch1.timbre
        );
        let v_ch2 = vm
            .voices
            .iter()
            .find(|v| v.is_active() && v.channel() == 2)
            .unwrap();
        assert!(
            (v_ch2.timbre - 0.8).abs() < f32::EPSILON,
            "Channel 2 voice timbre should be 0.8, got {}",
            v_ch2.timbre
        );
    }

    #[test]
    fn test_rapid_note_on_off_no_stuck_notes() {
        let mut vm = VoiceManager::<MockVoice>::new(8);

        // Send many rapid NoteOn/NoteOff pairs for the same note.
        for _ in 0..100 {
            vm.process_midi_event(
                MidiEvent::NoteOn {
                    note: 60,
                    velocity: 0.8,
                    channel: 0,
                },
                SAMPLE_RATE,
                0.0,
            );
            vm.process_midi_event(
                MidiEvent::NoteOff {
                    note: 60,
                    velocity: 0.0,
                    channel: 0,
                },
                SAMPLE_RATE,
                0.0,
            );
        }

        // No voices should remain active after all NoteOff events.
        let active_count = vm.voices.iter().filter(|v| v.is_active()).count();
        assert_eq!(
            active_count, 0,
            "No voices should be active after rapid NoteOn/NoteOff pairs, got {active_count}"
        );
    }

    #[derive(Debug, Clone)]
    struct FadeStealVoice {
        current_note: u8,
        current_channel: u8,
        velocity: f32,
        active: bool,
        dying: bool,
        env_level: f32,
        steal_prepared: bool,
    }

    impl Default for FadeStealVoice {
        fn default() -> Self {
            Self {
                current_note: 0,
                current_channel: 0,
                velocity: 0.0,
                active: false,
                dying: false,
                env_level: 0.0,
                steal_prepared: false,
            }
        }
    }

    impl Voice for FadeStealVoice {
        fn is_idle(&self) -> bool {
            !self.active && self.env_level <= 0.001
        }

        fn steal_priority(&self) -> f32 {
            let base = 100.0 + self.velocity * 100.0 + self.env_level;
            if self.dying { base - 5000.0 } else { base }
        }

        fn prepare_steal(&mut self, _sample_rate: f32) {
            self.dying = true;
            self.steal_prepared = true;
            // Remains non-idle while fading out.
        }

        fn trigger_note(&mut self, note: u8, channel: u8, velocity: f32, _sample_rate: f32) {
            self.current_note = note;
            self.current_channel = channel;
            self.velocity = velocity;
            self.active = true;
            self.dying = false;
            self.env_level = velocity;
            self.steal_prepared = false;
        }

        fn release_note(&mut self) {
            self.active = false;
        }

        fn note(&self) -> u8 {
            self.current_note
        }

        fn channel(&self) -> u8 {
            self.current_channel
        }

        fn is_active(&self) -> bool {
            self.active
        }

        fn set_pressure(&mut self, _pressure: f32) {}

        fn set_timbre(&mut self, _timbre: f32) {}

        fn set_pan(&mut self, _pan: f32) {}
    }

    #[test]
    fn test_prepare_steal_fadeout_is_not_overwritten_on_same_slot() {
        let mut vm = VoiceManager::<FadeStealVoice>::new(4);
        vm.trigger(60, 0, 0.2, SAMPLE_RATE, 0.0); // slot 0: lowest priority
        vm.trigger(62, 0, 0.4, SAMPLE_RATE, 0.0); // slot 1: next lowest
        vm.trigger(64, 0, 0.7, SAMPLE_RATE, 0.0); // slot 2
        vm.trigger(67, 0, 0.9, SAMPLE_RATE, 0.0); // slot 3

        // Trigger note 72 when all 4 slots are active and non-idle.
        // Slot 0 (note 60) should be marked prepare_steal (dying = true) and NOT overwritten;
        // slot 1 (note 62) should take the new note 72.
        vm.trigger(72, 0, 0.8, SAMPLE_RATE, 0.0);

        assert!(
            vm.voices[0].dying && vm.voices[0].steal_prepared && vm.voices[0].note() == 60,
            "Slot 0 (lowest priority note 60) must remain in its steal fade-out, got {:?}",
            vm.voices[0]
        );
        assert_eq!(
            vm.voices[1].note(),
            72,
            "New note 72 must be allocated to a different slot (slot 1), not overwrite slot 0"
        );
        assert!(!vm.voices[1].dying);

        // Trigger another note 76 while slot 0 is already dying:
        // Slot 2 (note 64, now lowest non-dying) starts fading out, while already-dying slot 0 is reused for note 76.
        vm.trigger(76, 0, 0.85, SAMPLE_RATE, 0.0);
        assert!(
            vm.voices[2].dying && vm.voices[2].steal_prepared && vm.voices[2].note() == 64,
            "Slot 2 (note 64) should now be fading out, got {:?}",
            vm.voices[2]
        );
        assert_eq!(
            vm.voices[0].note(),
            76,
            "Already-dying slot 0 should be reused for note 76"
        );
        assert!(!vm.voices[0].dying);
    }
}
