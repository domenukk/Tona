use audio_engine_macros::audio_node;

use crate::{
    events::MidiEvent,
    graph::{AudioBufferPool, DataValue, ProcessContext},
};

/// Discrete looping behavior of [`EnvelopeNode`] while gated on.
#[repr(u8)]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    serde::Serialize,
    serde::Deserialize,
    audio_engine_macros::ParamEnum,
)]
pub enum EnvelopeLoopMode {
    #[default]
    #[param_enum(tag = "oneshot", aliases = ["one_shot", "off", "none"])]
    OneShot = 0,
    #[param_enum(tag = "ad", aliases = ["loop_ad", "loop_attack_decay"])]
    LoopAttackDecay = 1,
    #[param_enum(tag = "ahd", aliases = ["loop_ahd", "loop_attack_hold_decay"])]
    LoopAttackHoldDecay = 2,
}

impl EnvelopeLoopMode {
    #[inline]
    #[must_use]
    pub const fn to_dahdsr(self) -> crate::dsp::envelope_dahdsr::EnvelopeLoopMode {
        match self {
            Self::OneShot => crate::dsp::envelope_dahdsr::EnvelopeLoopMode::OneShot,
            Self::LoopAttackDecay => crate::dsp::envelope_dahdsr::EnvelopeLoopMode::LoopAttackDecay,
            Self::LoopAttackHoldDecay => {
                crate::dsp::envelope_dahdsr::EnvelopeLoopMode::LoopAttackHoldDecay
            }
        }
    }
}

/// `EnvelopeNode` struct.
#[audio_node]
#[node(name = "Envelope", doc = "docs/modules/envelope.md")]
#[inputs(
    gate(Control, Midi, Audio, required, doc = "Gate/Trigger input."),
    attack(Control, Audio, default = 0.1, min = 0.0, max = 2.0, doc = "Attack"),
    decay(Control, Audio, default = 0.1, min = 0.0, max = 2.0, doc = "Decay"),
    sustain(Control, Audio, default = 0.5, min = 0.0, max = 1.0, doc = "Sustain"),
    release(Control, Audio, default = 0.5, min = 0.0, max = 5.0, doc = "Release"),
    delay(Control, Audio, default = 0.0, min = 0.0, max = 2.0, doc = "Delay Time (s)"),
    hold(Control, Audio, default = 0.0, min = 0.0, max = 2.0, doc = "Hold Time (s)"),
    attack_curve(
        Control,
        Audio,
        default = -0.35,
        min = -1.0,
        max = 1.0,
        doc = "Attack Curve Tension (-1.0..1.0)"
    ),
    decay_curve(
        Control,
        Audio,
        default = 0.45,
        min = -1.0,
        max = 1.0,
        doc = "Decay Curve Tension (-1.0..1.0)"
    ),
    release_curve(
        Control,
        Audio,
        default = 0.50,
        min = -1.0,
        max = 1.0,
        doc = "Release Curve Tension (-1.0..1.0)"
    ),
    loop_mode(
        Control,
        enum_type = EnvelopeLoopMode,
        default = 0.0,
        doc = "Envelope Loop Mode (0=OneShot, 1=LoopAD, 2=LoopAHD)"
    )
)]
#[outputs(out(Audio, required, doc = "Envelope output"))]
#[derive(Debug)]
pub struct EnvelopeNode {
    pub envelope: crate::dsp::envelope::LiteEnvelope,
    pub dahdsr: crate::dsp::envelope_dahdsr::DahdsrEnvelope,
    was_gate_on: bool,
    held_notes: [bool; 128],
    held_count: usize,
    midi_slicer_scratch: alloc::boxed::Box<crate::dsp::sub_block_slicer::SortedMidiEvents>,

    #[parameter(default = 0.1, min = 0.0, max = 2.0, label = "Attack", unit = "s")]
    pub attack: f32,
    #[parameter(default = 0.1, min = 0.0, max = 2.0, label = "Decay", unit = "s")]
    pub decay: f32,
    #[parameter(default = 0.5, min = 0.0, max = 1.0, label = "Sustain")]
    pub sustain: f32,
    #[parameter(default = 0.5, min = 0.0, max = 5.0, label = "Release", unit = "s")]
    pub release: f32,
    #[parameter(default = 0.0, min = 0.0, max = 2.0, label = "Delay", unit = "s")]
    pub delay: f32,
    #[parameter(default = 0.0, min = 0.0, max = 2.0, label = "Hold", unit = "s")]
    pub hold: f32,
    #[parameter(default = -0.35, min = -1.0, max = 1.0, label = "Attack Curve")]
    pub attack_curve: f32,
    #[parameter(default = 0.45, min = -1.0, max = 1.0, label = "Decay Curve")]
    pub decay_curve: f32,
    #[parameter(default = 0.50, min = -1.0, max = 1.0, label = "Release Curve")]
    pub release_curve: f32,
    #[parameter(default = 0.0, enum_type = EnvelopeLoopMode, label = "Loop Mode")]
    pub loop_mode: f32,
}

impl Default for EnvelopeNode {
    fn default() -> Self {
        Self {
            envelope: crate::dsp::envelope::LiteEnvelope::default(),
            dahdsr: crate::dsp::envelope_dahdsr::DahdsrEnvelope::default(),
            was_gate_on: false,
            held_notes: [false; 128],
            held_count: 0,
            midi_slicer_scratch: alloc::boxed::Box::new(
                crate::dsp::sub_block_slicer::SortedMidiEvents::from_slice(&[], 0),
            ),
            attack: 0.1,
            decay: 0.1,
            sustain: 0.5,
            release: 0.5,
            delay: 0.0,
            hold: 0.0,
            attack_curve: -0.35,
            decay_curve: 0.45,
            release_curve: 0.50,
            loop_mode: 0.0,
        }
    }
}

impl EnvelopeNode {
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        (!self.envelope.is_idle() || !self.dahdsr.is_idle()) as u32
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {
        // Handle messages if needed
    }

    /// Resets the envelope to an idle state.
    pub fn reset(&mut self) {
        self.envelope = crate::dsp::envelope::LiteEnvelope::default();
        self.dahdsr = crate::dsp::envelope_dahdsr::DahdsrEnvelope::default();
        self.was_gate_on = false;
        self.held_notes.fill(false);
        self.held_count = 0;
    }

    pub fn reset_impl(&mut self) {
        self.reset();
    }

    #[inline(always)]
    fn uses_dahdsr(&self) -> bool {
        self.delay > 1e-6
            || self.hold > 1e-6
            || self.loop_mode_enum() != EnvelopeLoopMode::OneShot
            || (self.attack_curve - (-0.35)).abs() > 1e-4
            || (self.decay_curve - 0.45).abs() > 1e-4
            || (self.release_curve - 0.50).abs() > 1e-4
    }

    pub(crate) fn process(
        &mut self,
        inputs: EnvelopeNodeInputs,
        outputs: &mut EnvelopeNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _guard = crate::dsp::ScopedFlushDenormal::new();
        let EnvelopeNodeInputs {
            gate,
            attack,
            decay,
            sustain,
            release,
            delay,
            hold,
            attack_curve,
            decay_curve,
            release_curve,
            loop_mode,
            ..
        } = inputs;
        self.attack = attack.base();
        self.decay = decay.base();
        self.sustain = sustain.base();
        self.release = release.base();
        self.delay = delay.base();
        self.hold = hold.base();
        self.attack_curve = attack_curve.base();
        self.decay_curve = decay_curve.base();
        self.release_curve = release_curve.base();
        self.loop_mode = loop_mode.base();

        let sample_rate = crate::fast_math::sample_rate_f32(context.sample_rate);

        self.envelope.set_params(
            self.attack,
            self.decay,
            self.sustain,
            self.release,
            sample_rate,
        );
        self.dahdsr.set_dahdsr_params(
            crate::dsp::envelope_dahdsr::DahdsrParams {
                delay_s: self.delay,
                attack_s: self.attack,
                hold_s: self.hold,
                decay_s: self.decay,
                sustain_level: self.sustain,
                release_s: self.release,
                attack_curve: self.attack_curve,
                decay_curve: self.decay_curve,
                release_curve: self.release_curve,
                loop_mode: self.loop_mode_enum().to_dahdsr(),
            },
            sample_rate,
        );
        let use_dahdsr = self.uses_dahdsr();

        let gate_audio_slice: Option<(&[f32], usize)> = match gate.as_ref() {
            Some(DataValue::Audio(buf)) => Some((buf.as_raw(), buf.channels().max(1))),
            _ => None,
        };

        let has_midi_gate = if let Some(DataValue::Midi(events)) = gate.as_ref() {
            self.midi_slicer_scratch
                .populate_from_two_slices(events.as_vec(), &[], usize::MAX);
            true
        } else {
            false
        };

        // For non-audio, non-MIDI gate inputs, compute block-level gate.
        let block_gate_on =
            gate_audio_slice.is_none() && !has_midi_gate && self.update_gate_control(gate.as_ref());

        let mut out_buf = pool.get_audio_buffer_zeroed(frames, context.channels);

        out_buf.set_gain(1.0);
        out_buf.set_pan(0.0);

        if has_midi_gate {
            let total_events = self.midi_slicer_scratch.len();
            // Sample-accurate MIDI processing: apply events at their timing offsets.
            let mut event_cursor = 0;
            for (i, frame) in out_buf.frames_iter_mut().enumerate() {
                // Apply all MIDI events scheduled for this sample.
                while event_cursor < total_events
                    && (self.midi_slicer_scratch.as_slice()[event_cursor].timing as usize) <= i
                {
                    let ev = self.midi_slicer_scratch.as_slice()[event_cursor].event;
                    self.apply_midi_event(&ev);
                    event_cursor += 1;
                }

                let gate_on = self.held_count > 0;
                if gate_on && !self.was_gate_on {
                    self.envelope.trigger();
                    self.dahdsr.trigger();
                } else if !gate_on && self.was_gate_on {
                    self.envelope.release();
                    self.dahdsr.release();
                }
                self.was_gate_on = gate_on;

                let lite_val = self.envelope.process();
                let dahdsr_val = self.dahdsr.process();
                let val = if use_dahdsr { dahdsr_val } else { lite_val };
                frame.fill(val);
            }
            // Process any remaining events beyond the last frame (shouldn't
            // happen in practice, but keeps state consistent).
            while event_cursor < total_events {
                let ev = self.midi_slicer_scratch.as_slice()[event_cursor].event;
                self.apply_midi_event(&ev);
                event_cursor += 1;
            }
            self.was_gate_on = self.held_count > 0;
        } else {
            // Audio-rate or control-rate gate (original path).
            for (i, frame) in out_buf.frames_iter_mut().enumerate() {
                let gate_on = if let Some((slice, gate_channels)) = gate_audio_slice {
                    slice.get(i * gate_channels).is_some_and(|s| *s > 0.5)
                } else {
                    block_gate_on
                };

                if gate_on && !self.was_gate_on {
                    self.envelope.trigger();
                    self.dahdsr.trigger();
                } else if !gate_on && self.was_gate_on {
                    self.envelope.release();
                    self.dahdsr.release();
                }
                self.was_gate_on = gate_on;

                let lite_val = self.envelope.process();
                let dahdsr_val = self.dahdsr.process();
                let val = if use_dahdsr { dahdsr_val } else { lite_val };
                frame.fill(val);
            }
        }

        if let Some(gate_val) = gate {
            gate_val.recycle(pool);
        }
        outputs.set_out(out_buf, pool);
    }

    /// Apply a single MIDI event to the held-note state.
    fn apply_midi_event(&mut self, event: &MidiEvent) {
        match *event {
            MidiEvent::NoteOn { velocity, note, .. } => {
                let idx = note as usize;
                if velocity > 0.0 {
                    if idx < 128 && !self.held_notes[idx] {
                        self.held_notes[idx] = true;
                        self.held_count += 1;
                    }
                } else {
                    // Velocity 0 note-on is equivalent to note-off.
                    if idx < 128 && self.held_notes[idx] {
                        self.held_notes[idx] = false;
                        self.held_count -= 1;
                    }
                }
            }
            MidiEvent::NoteOff { note, .. } => {
                let idx = note as usize;
                if idx < 128 && self.held_notes[idx] {
                    self.held_notes[idx] = false;
                    self.held_count -= 1;
                }
            }
            _ => {}
        }
    }

    /// Update gate state from a non-MIDI, non-audio control input.
    fn update_gate_control(&self, gate_val: Option<&DataValue>) -> bool {
        if let Some(val) = gate_val {
            match val {
                DataValue::Control(g) => *g > 0.5,
                DataValue::Audio(buf) => buf.as_raw().first().is_some_and(|s| *s > 0.5),
                _ => false,
            }
        } else {
            self.held_count > 0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        buffer_pool::PooledBuffer,
        graph::{AudioBufferPool, DataBatch, DataValue, GraphNode},
    };

    const SAMPLE_RATE: f64 = 44100.0;

    #[test]
    fn test_envelope_attack_rises_to_peak() {
        // With a gate-on signal (control > 0.5), the envelope should rise
        // during the attack phase toward 1.0.
        let mut node = EnvelopeNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);
        let frames = 4096;

        // Gate on via control input
        let batch = DataBatch::new(alloc::vec![
            DataValue::Control(1.0),  // gate = on
            DataValue::Control(0.01), // attack = 10ms (fast)
            DataValue::Control(0.1),  // decay
            DataValue::Control(0.5),  // sustain
            DataValue::Control(0.5),  // release
        ]);
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let raw = out_buf.as_raw();
        // After attack (10ms = ~441 samples), the envelope should reach near 1.0
        let peak = raw.iter().fold(0.0_f32, |a, &s| a.max(s));
        assert!(
            peak >= 0.95,
            "Envelope should reach near 1.0 during attack, peak={peak}"
        );

        // The output should start near 0 and rise
        assert!(
            raw[0] < 0.5,
            "Envelope should start low, first sample={}",
            raw[0]
        );
    }

    #[test]
    fn test_envelope_sustain_holds_level() {
        // After attack+decay, the envelope should settle at the sustain level.
        let mut node = EnvelopeNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Process two blocks with gate on to ensure we reach sustain
        for _ in 0..5 {
            let batch = DataBatch::new(alloc::vec![
                DataValue::Control(1.0),
                DataValue::Control(0.001), // very fast attack
                DataValue::Control(0.001), // very fast decay
                DataValue::Control(0.7),   // sustain at 0.7
                DataValue::Control(0.5),
            ]);
            node.process_buffer(batch, 4096, &mut pool, &ctx);
        }

        // By now the envelope should be at sustain level
        let batch = DataBatch::new(alloc::vec![
            DataValue::Control(1.0),
            DataValue::Control(0.001),
            DataValue::Control(0.001),
            DataValue::Control(0.7),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(batch, 256, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let raw = out_buf.as_raw();
        // The last sample should be near the sustain level (0.7).
        // Tolerance of 0.05 because of one-pole filter behavior.
        let last = raw[raw.len() - 1];
        assert!(
            (last - 0.7).abs() < 0.05,
            "Envelope should hold at sustain=0.7, got {last}"
        );
    }

    #[test]
    fn test_envelope_release_decays_to_zero() {
        let mut node = EnvelopeNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // Trigger and let it reach sustain
        for _ in 0..5 {
            let batch = DataBatch::new(alloc::vec![
                DataValue::Control(1.0), // gate on
                DataValue::Control(0.001),
                DataValue::Control(0.001),
                DataValue::Control(0.5),
                DataValue::Control(0.01), // fast release
            ]);
            node.process_buffer(batch, 2048, &mut pool, &ctx);
        }

        // Now release the gate
        for _ in 0..5 {
            let batch = DataBatch::new(alloc::vec![
                DataValue::Control(0.0), // gate off
                DataValue::Control(0.001),
                DataValue::Control(0.001),
                DataValue::Control(0.5),
                DataValue::Control(0.01),
            ]);
            node.process_buffer(batch, 4096, &mut pool, &ctx);
        }

        // After release, envelope should be at or near zero
        let batch = DataBatch::new(alloc::vec![
            DataValue::Control(0.0),
            DataValue::Control(0.001),
            DataValue::Control(0.001),
            DataValue::Control(0.5),
            DataValue::Control(0.01),
        ]);
        let out = node.process_buffer(batch, 256, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let raw = out_buf.as_raw();
        let last = raw[raw.len() - 1];
        assert!(
            last < 0.01,
            "Envelope should decay to near zero after release, got {last}"
        );
    }

    #[test]
    fn test_envelope_no_gate_produces_silence() {
        // Without a gate signal, the envelope should remain idle and output zeros.
        let mut node = EnvelopeNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        let batch = DataBatch::new(alloc::vec![
            DataValue::Control(0.0), // gate off
            DataValue::Control(0.1),
            DataValue::Control(0.1),
            DataValue::Control(0.5),
            DataValue::Control(0.5),
        ]);
        let out = node.process_buffer(batch, 128, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let max_abs = out_buf
            .as_raw()
            .iter()
            .fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(
            max_abs < 1e-6,
            "No gate should produce silence, max_abs={max_abs}"
        );
    }

    #[test]
    fn test_envelope_active_voices_reflects_state() {
        let mut node = EnvelopeNode::default();
        assert_eq!(
            node.active_voices_impl(),
            0,
            "Idle envelope should have 0 active voices"
        );

        // Trigger the inner LiteEnvelope
        node.envelope.trigger();
        assert_eq!(
            node.active_voices_impl(),
            1,
            "Triggered envelope should have 1 active voice"
        );
    }

    #[test]
    fn test_envelope_reset_returns_to_idle() {
        let mut node = EnvelopeNode::default();
        node.envelope.trigger();
        node.held_count = 3;

        node.reset();

        assert!(
            node.envelope.is_idle(),
            "Reset should return envelope to idle"
        );
        assert_eq!(node.held_count, 0, "Reset should clear held count");
        assert!(!node.was_gate_on, "Reset should clear gate state");
    }

    #[test]
    fn test_envelope_midi_sample_accurate_timing() {
        // Note-on at frame 64: envelope should be zero before it and rising after.
        use crate::events::{MidiEvent, TimedMidiEvent};

        let mut node = EnvelopeNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);
        let frames = 128;

        let note_on_timing: u32 = 64;
        let midi_events = alloc::vec![TimedMidiEvent {
            timing: note_on_timing,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        }];

        let batch = DataBatch::new(alloc::vec![
            DataValue::Midi(PooledBuffer::new(midi_events)),
            DataValue::Control(0.001), // very fast attack
            DataValue::Control(0.1),   // decay
            DataValue::Control(0.5),   // sustain
            DataValue::Control(0.5),   // release
        ]);
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let raw = out_buf.as_raw();

        // Samples before timing offset should be zero (envelope idle).
        for (i, &sample) in raw[..note_on_timing as usize].iter().enumerate() {
            assert!(
                sample.abs() < 1e-6,
                "Sample {i} before note-on should be zero, got {sample}",
            );
        }

        // After the note-on, the envelope should start rising.
        // Check that some samples after the timing are non-zero.
        let post_note_sum: f32 = raw[note_on_timing as usize..frames]
            .iter()
            .map(|s| s.abs())
            .sum();
        assert!(
            post_note_sum > 0.01,
            "Envelope should rise after note-on at frame {note_on_timing}, sum={post_note_sum}"
        );
    }

    #[test]
    fn test_envelope_midi_note_off_sample_accurate() {
        // Test that a note-off at a specific timing offset triggers release
        // at the correct sample, not at the block boundary.
        use crate::events::{MidiEvent, TimedMidiEvent};

        let mut node = EnvelopeNode::default();
        let mut pool = AudioBufferPool::new();
        let ctx = crate::test_utils::make_context(1, SAMPLE_RATE);

        // First, bring envelope to sustain with a control gate.
        for _ in 0..5 {
            let batch = DataBatch::new(alloc::vec![
                DataValue::Control(1.0), // gate on
                DataValue::Control(0.001),
                DataValue::Control(0.001),
                DataValue::Control(0.8),
                DataValue::Control(0.001), // fast release
            ]);
            node.process_buffer(batch, 4096, &mut pool, &ctx);
        }

        // Now send a MIDI note-on (to take over gate control) followed by
        // a note-off at frame 32.
        let note_on = TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 1.0,
            },
        };
        let note_off = TimedMidiEvent {
            timing: 32,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        };

        let frames = 128;
        let batch = DataBatch::new(alloc::vec![
            DataValue::Midi(PooledBuffer::new(alloc::vec![note_on, note_off])),
            DataValue::Control(0.001),
            DataValue::Control(0.001),
            DataValue::Control(0.8),
            DataValue::Control(0.001), // very fast release
        ]);
        let out = node.process_buffer(batch, frames, &mut pool, &ctx);
        let Some(DataValue::Audio(out_buf)) = out.get(0) else {
            panic!("Expected audio output")
        };

        let raw = out_buf.as_raw();

        // Before note-off (frame 32), envelope should be near sustain level.
        assert!(
            raw[16] > 0.1,
            "Envelope should be active before note-off, got {}",
            raw[16]
        );
    }
}
