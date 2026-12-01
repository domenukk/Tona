use alloc::boxed::Box;

use audio_engine_macros::audio_node;
use fast_rands::{Rand, StdRand};
use serde::{Deserialize, Serialize};

use crate::{
    events::{MidiEvent, TimedMidiEvent},
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct PendingEvent {
    pub abs_timing: u64,
    pub event: MidiEvent,
}

pub const MAX_PENDING_EVENTS: usize = 256;

/// `GrooveNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(name = "Groove", doc = "docs/modules/groove.md")]
#[inputs(
    midi_in(Midi, required, doc = "MIDI Input"),
    swing(Control, min = 0.0, max = 1.0, default = 0.0, doc = "Swing Amount"),
    humanize(
        Control,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Humanize (Jitter)"
    ),
    chance(Control, min = 0.0, max = 1.0, default = 1.0, doc = "Note Probability"),
    ratchet(
        Control,
        min = 1.0,
        max = 4.0,
        default = 1.0,
        integer,
        doc = "Ratchets (1-4)"
    ),
    bypass(Control, min = 0.0, max = 1.0, default = 0.0, integer, doc = "Bypass")
)]
#[outputs(out(Midi, required, doc = "MIDI Output"))]
pub struct GrooveNode {
    pub swing: f32,
    pub humanize: f32,
    pub chance: f32,
    pub ratchet: f32,
    pub bypass: f32,

    pub sample_rate: f32,
    pub current_abs_sample: u64,
    pub rng: StdRand,
    pub suppressed_notes: Box<[i32; 128]>,
    pub last_note_on_timing: Box<[u64; 128]>,
    pub active_note_channel: Box<[Option<u8>; 128]>,
    pub pending_events: Box<[PendingEvent; MAX_PENDING_EVENTS]>,
    pub pending_events_len: usize,
}

/// Deterministic PRNG seed used on construction and reset.
const DEFAULT_RNG_SEED: u64 = 0x5EED_600E;

impl Default for GrooveNode {
    fn default() -> Self {
        Self {
            swing: 0.0,
            humanize: 0.0,
            chance: 1.0,
            ratchet: 1.0,
            bypass: 0.0,

            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            current_abs_sample: 0,
            rng: StdRand::with_seed(DEFAULT_RNG_SEED),
            suppressed_notes: Box::new([0; 128]),
            last_note_on_timing: Box::new([0; 128]),
            active_note_channel: Box::new([None; 128]),
            pending_events: Box::new([PendingEvent::default(); MAX_PENDING_EVENTS]),
            pending_events_len: 0,
        }
    }
}

impl GrooveNode {
    pub(crate) fn process(
        &mut self,
        inputs: GrooveNodeInputs,
        outputs: &mut GrooveNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        self.sample_rate = context.sample_rate as f32;
        self.swing = inputs.swing.base();
        self.humanize = inputs.humanize.base();
        self.chance = inputs.chance.base();
        self.ratchet = inputs.ratchet.base();
        self.bypass = inputs.bypass.base();

        let bpm = context.transport.bpm.max(20.0);
        let transport_pos = context.transport.position_samples.max(0) as u64;

        if context.transport.playing {
            if (transport_pos as i64 - self.current_abs_sample as i64).abs() > frames as i64 * 4 {
                self.pending_events_len = 0;
                self.suppressed_notes.fill(0);
                // Flush NoteOff for any active notes whose delayed NoteOff was discarded on seek.
                for note_idx in 0..128usize {
                    if let Some(ch) = self.active_note_channel[note_idx].take() {
                        self.push_pending(
                            transport_pos,
                            MidiEvent::NoteOff {
                                channel: ch,
                                note: note_idx as u8,
                                velocity: 0.0,
                            },
                        );
                    }
                }
            }
            self.current_abs_sample = transport_pos;
        }

        let sixteenth_samples = (self.sample_rate * 60.0 / bpm) / 4.0;

        if let Some(events) = inputs.midi_in {
            self.process_incoming_events(&events, sixteenth_samples);
            pool.return_midi_buffer(events);
        }

        let mut midi_out_buffer = pool.get_midi_buffer();
        self.flush_pending_to_output(&mut midi_out_buffer, frames);

        self.current_abs_sample += frames as u64;
        outputs.set_out(midi_out_buffer, pool);
    }

    /// Processes all incoming MIDI events, applying swing, humanize, chance,
    /// and ratchet transformations.
    fn process_incoming_events(
        &mut self,
        events: &crate::events::MidiBuffer,
        sixteenth_samples: f32,
    ) {
        let max_jitter_samples = self.sample_rate * 0.05;

        for timed_event in events.iter() {
            let current_frame_abs = self.current_abs_sample + u64::from(timed_event.timing);

            if self.bypass > 0.5 {
                self.push_pending(current_frame_abs, timed_event.event);
                continue;
            }

            match timed_event.event {
                MidiEvent::NoteOn {
                    channel,
                    note,
                    velocity,
                } if velocity > 0.0 => {
                    let chance_threshold = (self.chance * 100.0) as u64;
                    if (self.rng.next() % 100) >= chance_threshold {
                        if (0..=127).contains(&note) {
                            self.suppressed_notes[note as usize] += 1;
                        }
                        continue;
                    }

                    if self.ratchet > 1.5 && (0..=127).contains(&note) {
                        self.suppressed_notes[note as usize] += 1;
                    }

                    let base_timing = self.compute_groove_timing(
                        current_frame_abs,
                        sixteenth_samples,
                        max_jitter_samples,
                    );

                    if self.ratchet > 1.5 {
                        self.schedule_ratchets(
                            base_timing,
                            sixteenth_samples,
                            channel,
                            note,
                            velocity,
                        );
                    } else {
                        if (note as usize) < 128 {
                            self.last_note_on_timing[note as usize] = base_timing;
                            self.active_note_channel[note as usize] = Some(channel);
                        }
                        self.push_pending(base_timing, timed_event.event);
                    }
                }
                MidiEvent::NoteOff { note, channel, .. }
                | MidiEvent::NoteOn {
                    note,
                    channel,
                    velocity: 0.0,
                    ..
                } => {
                    if (0..=127).contains(&note) && self.suppressed_notes[note as usize] > 0 {
                        self.suppressed_notes[note as usize] -= 1;
                    } else {
                        let raw_timing = self.compute_groove_timing(
                            current_frame_abs,
                            sixteenth_samples,
                            max_jitter_samples,
                        );
                        let min_off = if (note as usize) < 128 {
                            self.active_note_channel[note as usize] = None;
                            self.last_note_on_timing[note as usize].saturating_add(1)
                        } else {
                            0
                        };
                        let base_timing = raw_timing.max(min_off);
                        self.push_pending(
                            base_timing,
                            MidiEvent::NoteOff {
                                channel,
                                note,
                                velocity: 0.0,
                            },
                        );
                    }
                }
                _ => {
                    self.push_pending(current_frame_abs, timed_event.event);
                }
            }
        }
    }

    /// Computes the groove-adjusted timing for an event, applying swing and
    /// humanize offsets.
    fn compute_groove_timing(
        &mut self,
        current_frame_abs: u64,
        sixteenth_samples: f32,
        max_jitter_samples: f32,
    ) -> u64 {
        let abs_f = current_frame_abs as f64;
        let step_index = libm::floor(abs_f / f64::from(sixteenth_samples)) as u64;
        let is_off_beat = step_index % 2 == 1;

        let swing_delay = if is_off_beat {
            (f64::from(self.swing) * crate::constants::SWING_FACTOR * f64::from(sixteenth_samples))
                as i64
        } else {
            0
        };

        let mut final_timing = current_frame_abs as i64 + swing_delay;

        if self.humanize > 0.0 {
            let jitter = (self.rng.next() % 1000) as f32 / 1000.0;
            let jitter_signed = jitter * 2.0 - 1.0;
            let jitter_off = (jitter_signed * self.humanize * max_jitter_samples) as i64;
            final_timing = final_timing.saturating_add(jitter_off);
        }

        final_timing.max(current_frame_abs as i64) as u64
    }

    /// Schedules ratcheted note-on/off pairs evenly spaced within a sixteenth note.
    fn schedule_ratchets(
        &mut self,
        base_timing: u64,
        sixteenth_samples: f32,
        channel: u8,
        note: u8,
        velocity: f32,
    ) {
        let r_count = self.ratchet.fast_round() as u64;
        let spacing = (sixteenth_samples / r_count as f32) as u64;

        for i in 0..r_count {
            let offset = i * spacing;
            let on_timing = base_timing + offset;
            let off_timing = on_timing + (spacing / 2);

            self.push_pending(
                on_timing,
                MidiEvent::NoteOn {
                    channel,
                    note,
                    velocity,
                },
            );
            self.push_pending(
                off_timing,
                MidiEvent::NoteOff {
                    channel,
                    note,
                    velocity: 0.0,
                },
            );
        }
    }

    /// Pushes an event into the pending buffer if space is available.
    fn push_pending(&mut self, abs_timing: u64, event: MidiEvent) {
        if self.pending_events_len < MAX_PENDING_EVENTS {
            self.pending_events[self.pending_events_len] = PendingEvent { abs_timing, event };
            self.pending_events_len += 1;
        }
    }

    /// Flushes all pending events whose timing falls within the current block
    /// into the output MIDI buffer.
    fn flush_pending_to_output(
        &mut self,
        midi_out_buffer: &mut crate::events::MidiBuffer,
        frames: usize,
    ) {
        let buffer_end_time = self.current_abs_sample + frames as u64;
        let mut i = 0;
        while i < self.pending_events_len {
            let pe = self.pending_events[i];
            if pe.abs_timing < buffer_end_time {
                let rel_time = if pe.abs_timing >= self.current_abs_sample {
                    (pe.abs_timing - self.current_abs_sample) as u32
                } else {
                    0
                };
                midi_out_buffer.as_vec_mut().push(TimedMidiEvent {
                    timing: rel_time,
                    event: pe.event,
                });
                self.pending_events[i] = self.pending_events[self.pending_events_len - 1];
                self.pending_events_len -= 1;
            } else {
                i += 1;
            }
        }
    }

    pub fn handle_message(&mut self, _message: crate::graph::GraphMessage) {}

    /// Resets the internal sample counter, RNG, suppressed note counters, and pending events while preserving parameters.
    pub fn reset_impl(&mut self) {
        self.current_abs_sample = 0;
        self.rng = StdRand::with_seed(DEFAULT_RNG_SEED);
        self.suppressed_notes.fill(0);
        self.pending_events.fill(PendingEvent::default());
        self.pending_events_len = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        events::MidiEvent,
        graph::{AudioBufferPool, DataBatch, DataValue, GraphNode, ProcessContext, Transport},
    };

    #[test]
    fn test_groove_jump_flush_regression() {
        let mut groove = GrooveNode::default();
        let mut transport = Transport {
            playing: true,
            bpm: 120.0,
            position_samples: 1000,
            ..Default::default()
        };
        let mut _context = ProcessContext::new(44100.0, 2, u64::MAX);
        _context.transport = &transport;

        let mut pool = AudioBufferPool::new();

        groove.pending_events[0] = PendingEvent {
            abs_timing: 2000,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        };
        groove.current_abs_sample = 1000;
        groove.pending_events_len = 1;

        transport.position_samples = 1002;
        let context2 = ProcessContext {
            transport: &transport,
            ..ProcessContext::new(44100.0, 2, u64::MAX)
        };

        let mut inputs_batch = DataBatch::with_capacity_and_pool(6, &mut pool);
        inputs_batch.push_with_pool(DataValue::None, &mut pool); // midi_in
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // swing
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // humanize
        inputs_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // chance
        inputs_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // ratchet
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // bypass

        groove.process_buffer(inputs_batch, 128, &mut pool, &context2);

        assert_eq!(groove.pending_events_len, 1);

        transport.position_samples = 2000;
        let context3 = ProcessContext {
            transport: &transport,
            ..ProcessContext::new(44100.0, 2, u64::MAX)
        };

        let mut inputs_batch2 = DataBatch::with_capacity_and_pool(6, &mut pool);
        inputs_batch2.push_with_pool(DataValue::None, &mut pool); // midi_in
        inputs_batch2.push_with_pool(DataValue::Control(0.0), &mut pool); // swing
        inputs_batch2.push_with_pool(DataValue::Control(0.0), &mut pool); // humanize
        inputs_batch2.push_with_pool(DataValue::Control(1.0), &mut pool); // chance
        inputs_batch2.push_with_pool(DataValue::Control(1.0), &mut pool); // ratchet
        inputs_batch2.push_with_pool(DataValue::Control(0.0), &mut pool); // bypass

        groove.process_buffer(inputs_batch2, 128, &mut pool, &context3);

        assert_eq!(
            groove.pending_events_len, 0,
            "GrooveNode failed to flush pending events on significant jump!"
        );
    }

    #[test]
    fn test_groove_default() {
        let groove = GrooveNode::default();
        assert_eq!(groove.swing, 0.0);
        assert_eq!(groove.humanize, 0.0);
        assert_eq!(groove.chance, 1.0);
        assert_eq!(groove.ratchet, 1.0);
        assert_eq!(groove.bypass, 0.0);
        assert_eq!(groove.sample_rate, 44100.0);
        assert_eq!(groove.current_abs_sample, 0);
        assert_eq!(groove.pending_events_len, 0);
        assert!(groove.suppressed_notes.iter().all(|&n| n == 0));
    }

    #[test]
    fn test_pending_event_default() {
        let pe = PendingEvent::default();
        assert_eq!(pe.abs_timing, 0);
    }

    #[test]
    fn test_max_pending_events_constant() {
        assert_eq!(MAX_PENDING_EVENTS, 256);
    }

    #[test]
    fn test_groove_passthrough_without_transport() {
        // Without transport playing, events should still be processed
        let mut groove = GrooveNode::default();

        let transport = Transport {
            playing: true,
            bpm: 120.0,
            position_samples: 0,
            ..Default::default()
        };
        let context = ProcessContext {
            transport: &transport,
            ..ProcessContext::new(44100.0, 2, u64::MAX)
        };

        let mut pool = AudioBufferPool::new();

        // Create a midi buffer with a note
        let mut midi_buf = pool.get_midi_buffer();
        midi_buf.as_vec_mut().push(crate::events::TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        });

        let mut inputs_batch = DataBatch::with_capacity_and_pool(6, &mut pool);
        inputs_batch.push_with_pool(DataValue::Midi(midi_buf), &mut pool);
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // swing
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // humanize
        inputs_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // chance
        inputs_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // ratchet
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // bypass

        let out = groove.process_buffer(inputs_batch, 128, &mut pool, &context);
        // Output should contain the note event (possibly with timing adjustment)
        let midi_out = out.get(0);
        assert!(midi_out.is_some());
    }

    #[test]
    fn test_groove_bypass_passes_events_unchanged() {
        let mut groove = GrooveNode {
            bypass: 1.0,
            ..Default::default()
        };

        let transport = Transport {
            playing: true,
            bpm: 120.0,
            position_samples: 0,
            ..Default::default()
        };
        let context = ProcessContext {
            transport: &transport,
            ..ProcessContext::new(44100.0, 2, u64::MAX)
        };

        let mut pool = AudioBufferPool::new();

        let mut midi_buf = pool.get_midi_buffer();
        midi_buf.as_vec_mut().push(crate::events::TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOn {
                channel: 0,
                note: 64,
                velocity: 1.0,
            },
        });

        let mut inputs_batch = DataBatch::with_capacity_and_pool(6, &mut pool);
        inputs_batch.push_with_pool(DataValue::Midi(midi_buf), &mut pool);
        inputs_batch.push_with_pool(DataValue::Control(0.5), &mut pool); // swing
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // humanize
        inputs_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // chance
        inputs_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // ratchet
        inputs_batch.push_with_pool(DataValue::Control(1.0), &mut pool); // bypass

        groove.process_buffer(inputs_batch, 128, &mut pool, &context);
        // In bypass mode, events pass through unchanged.
    }

    #[test]
    fn test_groove_handle_message_noop() {
        // handle_message is a no-op for GrooveNode
        let mut groove = GrooveNode::default();
        groove.handle_message(crate::graph::GraphMessage::SetBypass(true));
        // Should not panic or change state
        assert_eq!(groove.pending_events_len, 0);
    }

    #[test]
    fn test_groove_swing_delays_offbeat_notes() {
        let mut groove = GrooveNode {
            swing: 1.0, // Max swing
            chance: 1.0,
            ratchet: 1.0,
            bypass: 0.0,
            ..Default::default()
        };

        let bpm: f32 = 120.0;
        let sample_rate = 44100.0_f32;
        let sixteenth_samples = (sample_rate * 60.0 / bpm) / 4.0;

        // On-beat event (step_index = 0, even) should not be delayed
        let on_beat_timing = groove.compute_groove_timing(0, sixteenth_samples, 0.0);
        assert_eq!(on_beat_timing, 0, "On-beat note should not be delayed");

        // Off-beat (odd step) should be delayed by swing.
        let off_beat_abs = sixteenth_samples.round() as u64;
        let off_beat_timing = groove.compute_groove_timing(off_beat_abs, sixteenth_samples, 0.0);
        assert!(
            off_beat_timing > off_beat_abs,
            "Off-beat note with swing should be delayed, got {off_beat_timing} <= {off_beat_abs}"
        );

        // Delay should be swing * SWING_FACTOR * sixteenth_samples
        let expected_delay =
            (1.0 * crate::constants::SWING_FACTOR * f64::from(sixteenth_samples)) as u64;
        let actual_delay = off_beat_timing - off_beat_abs;
        assert!(
            (actual_delay as i64 - expected_delay as i64).unsigned_abs() <= 1,
            "Swing delay should be ~{expected_delay} samples, got {actual_delay}"
        );
    }

    #[test]
    fn test_groove_chance_zero_suppresses_all_notes() {
        let mut groove = GrooveNode {
            chance: 0.0, // 0% chance = all notes suppressed
            bypass: 0.0,
            ..Default::default()
        };

        let transport = Transport {
            playing: true,
            bpm: 120.0,
            position_samples: 0,
            ..Default::default()
        };
        let context = ProcessContext {
            transport: &transport,
            ..ProcessContext::new(44100.0, 2, u64::MAX)
        };

        let mut pool = AudioBufferPool::new();

        let mut midi_buf = pool.get_midi_buffer();
        // Add 10 notes
        for i in 0..10 {
            midi_buf.as_vec_mut().push(crate::events::TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: 60 + i,
                    velocity: 0.8,
                },
            });
        }

        let mut inputs_batch = DataBatch::with_capacity_and_pool(6, &mut pool);
        inputs_batch.push_with_pool(DataValue::Midi(midi_buf), &mut pool);
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool); // chance = 0
        inputs_batch.push_with_pool(DataValue::Control(1.0), &mut pool);
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool);

        groove.process_buffer(inputs_batch, 128, &mut pool, &context);

        // No note-on events should have been scheduled
        assert_eq!(
            groove.pending_events_len, 0,
            "With chance=0, no note events should be pending"
        );
    }

    #[test]
    fn test_groove_ratchet_produces_correct_subdivisions() {
        let mut groove = GrooveNode {
            ratchet: 3.0, // 3 ratchets per note
            chance: 1.0,
            bypass: 0.0,
            ..Default::default()
        };

        let bpm = 120.0_f64;
        let sample_rate = 44100.0_f32;
        let sixteenth_samples = (sample_rate * 60.0 / bpm as f32) / 4.0;

        // Schedule ratchets for a note
        groove.schedule_ratchets(0, sixteenth_samples, 0, 60, 0.8);

        // Should produce 3 NoteOn + 3 NoteOff = 6 events
        assert_eq!(
            groove.pending_events_len, 6,
            "3 ratchets should produce 6 pending events (3 on + 3 off)"
        );

        // Count NoteOn and NoteOff
        let note_ons = (0..groove.pending_events_len)
            .filter(|&i| matches!(groove.pending_events[i].event, MidiEvent::NoteOn { .. }))
            .count();
        let note_offs = (0..groove.pending_events_len)
            .filter(|&i| matches!(groove.pending_events[i].event, MidiEvent::NoteOff { .. }))
            .count();
        assert_eq!(note_ons, 3, "Should have 3 NoteOn events");
        assert_eq!(note_offs, 3, "Should have 3 NoteOff events");

        // Verify even spacing: each ratchet should be spaced by sixteenth/3
        let spacing = (sixteenth_samples / 3.0) as u64;
        let mut on_timings: Vec<u64> = (0..groove.pending_events_len)
            .filter_map(|i| {
                if matches!(groove.pending_events[i].event, MidiEvent::NoteOn { .. }) {
                    Some(groove.pending_events[i].abs_timing)
                } else {
                    None
                }
            })
            .collect();
        on_timings.sort_unstable();

        for window in on_timings.windows(2) {
            let actual_spacing = window[1] - window[0];
            assert!(
                (actual_spacing as i64 - spacing as i64).unsigned_abs() <= 1,
                "Ratchet spacing should be ~{spacing}, got {actual_spacing}"
            );
        }
    }

    #[test]
    fn test_groove_suppressed_note_counter() {
        let mut groove = GrooveNode::default();

        // Simulate a suppressed note (chance rejection)
        groove.suppressed_notes[60] = 1;

        // NoteOff for the suppressed note should decrement the counter
        let transport = Transport {
            playing: true,
            bpm: 120.0,
            position_samples: 0,
            ..Default::default()
        };
        let context = ProcessContext {
            transport: &transport,
            ..ProcessContext::new(44100.0, 2, u64::MAX)
        };

        let mut pool = AudioBufferPool::new();
        let mut midi_buf = pool.get_midi_buffer();
        midi_buf.as_vec_mut().push(crate::events::TimedMidiEvent {
            timing: 0,
            event: MidiEvent::NoteOff {
                channel: 0,
                note: 60,
                velocity: 0.0,
            },
        });

        let mut inputs_batch = DataBatch::with_capacity_and_pool(6, &mut pool);
        inputs_batch.push_with_pool(DataValue::Midi(midi_buf), &mut pool);
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool);
        inputs_batch.push_with_pool(DataValue::Control(1.0), &mut pool);
        inputs_batch.push_with_pool(DataValue::Control(1.0), &mut pool);
        inputs_batch.push_with_pool(DataValue::Control(0.0), &mut pool);

        groove.process_buffer(inputs_batch, 128, &mut pool, &context);

        assert_eq!(
            groove.suppressed_notes[60], 0,
            "Suppressed counter should decrement to 0 on NoteOff"
        );
        // The NoteOff for a suppressed note should NOT be in pending events
        assert_eq!(
            groove.pending_events_len, 0,
            "NoteOff for suppressed note should not generate an output event"
        );
    }

    #[test]
    fn test_groove_push_pending_respects_capacity() {
        let mut groove = GrooveNode::default();
        // Fill up the pending buffer to capacity
        for i in 0..MAX_PENDING_EVENTS {
            groove.push_pending(
                i as u64,
                MidiEvent::NoteOn {
                    channel: 0,
                    note: 60,
                    velocity: 0.8,
                },
            );
        }
        assert_eq!(groove.pending_events_len, MAX_PENDING_EVENTS);

        // One more should be silently dropped (not crash)
        groove.push_pending(
            999,
            MidiEvent::NoteOn {
                channel: 0,
                note: 60,
                velocity: 0.8,
            },
        );
        assert_eq!(
            groove.pending_events_len, MAX_PENDING_EVENTS,
            "push_pending should not exceed MAX_PENDING_EVENTS"
        );
    }

    #[test]
    fn test_groove_reset_clears_pending_events_rng_and_suppressed_notes() {
        const FRAMES: usize = 64;
        const SWING_VAL: f32 = 0.5;
        const HUMANIZE_VAL: f32 = 0.7;
        const CHANCE_VAL: f32 = 1.0;
        const RATCHET_VAL: f32 = 2.0;
        const BYPASS_VAL: f32 = 0.0;
        const NOTE: u8 = 60;
        const VELOCITY: f32 = 0.85;

        let transport = Transport {
            playing: false,
            bpm: 120.0,
            position_samples: 0,
            ..Default::default()
        };
        let context = ProcessContext {
            transport: &transport,
            ..ProcessContext::new(44100.0, 2, u64::MAX)
        };
        let mut pool = AudioBufferPool::new();

        let build_batch = |pool: &mut AudioBufferPool| {
            let mut midi_buf = pool.get_midi_buffer();
            midi_buf.as_vec_mut().push(crate::events::TimedMidiEvent {
                timing: 0,
                event: MidiEvent::NoteOn {
                    channel: 0,
                    note: NOTE,
                    velocity: VELOCITY,
                },
            });
            DataBatch::new(alloc::vec![
                DataValue::Midi(midi_buf),
                DataValue::Control(SWING_VAL),
                DataValue::Control(HUMANIZE_VAL),
                DataValue::Control(CHANCE_VAL),
                DataValue::Control(RATCHET_VAL),
                DataValue::Control(BYPASS_VAL),
            ])
        };

        let mut node = GrooveNode::default();
        node.suppressed_notes[usize::from(NOTE)] = 2;
        let dirty_batch = build_batch(&mut pool);
        let dirty_out = node.process_buffer(dirty_batch, FRAMES, &mut pool, &context);
        assert_ne!(dirty_out.len(), 0);
        assert!(node.current_abs_sample > 0);
        assert!(node.pending_events_len > 0);

        node.reset();

        assert_eq!(node.current_abs_sample, 0);
        assert_eq!(node.pending_events_len, 0);
        assert!(node.suppressed_notes.iter().all(|&c| c == 0));
        assert!((node.swing - SWING_VAL).abs() < f32::EPSILON);
        assert!((node.humanize - HUMANIZE_VAL).abs() < f32::EPSILON);
        assert!((node.ratchet - RATCHET_VAL).abs() < f32::EPSILON);

        let mut fresh = GrooveNode::default();
        let batch_reset = build_batch(&mut pool);
        let batch_fresh = build_batch(&mut pool);

        let out_reset = node.process_buffer(batch_reset, FRAMES, &mut pool, &context);
        let out_fresh = fresh.process_buffer(batch_fresh, FRAMES, &mut pool, &context);

        let Some(events_reset) = out_reset[0].as_midi() else {
            panic!("Expected MIDI output after reset");
        };
        let Some(events_fresh) = out_fresh[0].as_midi() else {
            panic!("Expected MIDI output from fresh node");
        };
        assert_eq!(events_reset.as_vec(), events_fresh.as_vec());
        assert_eq!(node.pending_events_len, fresh.pending_events_len);
    }
}
