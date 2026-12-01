use alloc::vec::Vec;

use audio_engine_macros::audio_node;
use fast_rands::{Rand, StdRand};
use serde::{Deserialize, Serialize};

use crate::{
    dsp::sub_block_slicer::push_vec_clamped_preserving_releases,
    events::{MidiEvent, TimedMidiEvent},
    fast_math::FastMathExt,
    graph::{AudioBufferPool, DataValue, ProcessContext},
};

/// Playback mode for the arpeggiator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum ArpMode {
    /// Play notes upwards.
    #[default]
    Up,
    /// Play notes downwards.
    Down,
    /// Play up then down.
    UpDown,
    /// Random order.
    Random,
    /// As played (order of key press).
    AsPlayed,
    /// Play all notes simultaneously
    Chord,
}
impl ArpMode {
    const fn from_index(i: i32) -> Self {
        match i {
            0 => Self::Up,
            1 => Self::Down,
            2 => Self::UpDown,
            3 => Self::Random,
            4 => Self::AsPlayed,
            _ => Self::Chord,
        }
    }
    const fn to_index(self) -> f32 {
        match self {
            Self::Up => 0.0,
            Self::Down => 1.0,
            Self::UpDown => 2.0,
            Self::Random => 3.0,
            Self::AsPlayed => 4.0,
            Self::Chord => 5.0,
        }
    }
}
/// Serialized state for the Arpeggiator node.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[serde(default)]
pub struct ArpeggiatorState {
    /// Arpeggiation mode.
    pub mode: ArpMode,
    /// Rate in Hz (steps per second).
    pub rate: f32,
    /// Gate length (0..1 fraction of step).
    pub gate: f32,
    /// Number of octaves to span (1..4).
    pub octaves: i32,
    /// Swing factor (0..1).
    pub swing: f32,
    /// Probability of playing a note (0..1).
    pub chance: f32,
    /// Whether the arpeggiator latches played chords.
    pub hold: bool,
    /// Whether the arpeggiator is bypassed.
    pub bypass: bool,
}
impl Default for ArpeggiatorState {
    fn default() -> Self {
        Self {
            mode: ArpMode::Up,
            rate: 8.0,
            gate: 0.8,
            octaves: 1,
            swing: 0.0,
            chance: 1.0,
            hold: false,
            bypass: false,
        }
    }
}
crate::impl_node_state!(ArpeggiatorState, "Arpeggiator", {
    fn parameter_index(&self, _name: &str) -> Option<u32> {
        None
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                "mode" => {
                    let idx = v.fast_round() as i32;
                    self.mode = ArpMode::from_index(idx);
                }
                "rate" => {
                    if !v.is_nan() {
                        self.rate = v.clamp(MIN_ARP_RATE_HZ, MAX_ARP_RATE_HZ);
                    }
                }
                "gate" => self.gate = v.clamp(0.01_f32, 1.0_f32),
                "octaves" => {
                    if !v.is_nan() {
                        let val = v
                            .clamp(MIN_ARP_OCTAVES as f32, MAX_ARP_OCTAVES as f32)
                            .fast_round() as i32;
                        self.octaves = val.clamp(MIN_ARP_OCTAVES, MAX_ARP_OCTAVES);
                    }
                }
                "swing" => self.swing = v.clamp(0.0_f32, 1.0_f32),
                "chance" => self.chance = v.clamp(0.0_f32, 1.0_f32),
                "hold" => self.hold = v > 0.5,
                "bypass" => self.bypass = v > 0.5,
                _ => {}
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "mode" => Some(DataValue::Control(self.mode.to_index())),
            "rate" => Some(DataValue::Control(self.rate)),
            "gate" => Some(DataValue::Control(self.gate)),
            "octaves" => {
                let val = self.octaves as f32;
                Some(DataValue::Control(val))
            }
            "swing" => Some(DataValue::Control(self.swing)),
            "chance" => Some(DataValue::Control(self.chance)),
            "hold" => Some(DataValue::Control(if self.hold { 1.0 } else { 0.0 })),
            "bypass" => Some(DataValue::Control(if self.bypass { 1.0 } else { 0.0 })),
            _ => None,
        }
    }
});

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HeldNote {
    pub note: u8,
    pub velocity: f32,
    pub order: usize,
}

/// DSP Node for the Arpeggiator.
#[audio_node]
#[node(
    name = "Arpeggiator",
    doc = "docs/modules/arpeggiator.md",
    source,
    manual_state
)]
#[inputs(in_midi(Midi, required, doc = "MIDI Input"))]
#[outputs(
    out(Midi, required, doc = "MIDI Output"),
    freq(Audio, Control, doc = "Frequency Output (CV)")
)]
#[derive(Debug)]
pub struct ArpeggiatorNode {
    // State
    pub held_notes: Vec<HeldNote>,
    pub note_counter: usize,
    pub keys_held: usize,
    // Runtime
    pub current_step_idx: usize,
    pub direction_up: bool,
    pub total_steps_generated: usize,
    /// The audio sample rate.
    pub sample_rate: f32,

    // Parameters
    #[parameter(default = 8.0, min = 0.1, max = 32.0, label = "Rate", unit = "Hz")]
    pub rate: f32,
    #[parameter(default = 0.8, min = 0.01, max = 1.0, label = "Gate")]
    pub gate: f32,
    #[parameter(default = 0.0, min = 0.0, max = 5.0, label = "Mode")]
    pub mode: f32,
    #[parameter(default = 1.0, min = 1.0, max = 4.0, label = "Oct")]
    pub octaves: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Swing")]
    pub swing: f32,
    #[parameter(default = 1.0, min = 0.0, max = 1.0, label = "Chance")]
    pub chance: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Hold")]
    pub hold: f32,
    #[parameter(default = 0.0, min = 0.0, max = 1.0, label = "Bypass")]
    pub bypass: f32,

    pub prev_hold: f32,
    /// Tracks whether the previous `process()` call observed `transport.playing == true`.
    #[doc(hidden)]
    pub prev_transport_playing: bool,
    /// Bitmask of physically held MIDI note numbers (`0..=127`) for duplicate `NoteOn` dedup.
    #[doc(hidden)]
    pub physically_held: [u64; 2],

    // Currently playing notes
    pub playing_notes: Vec<(u8, u8)>,
    pub samples_since_trigger: f64,
    /// Integer sample counter synchronized with `samples_since_trigger` (`0` soft-float).
    #[doc(hidden)]
    pub samples_since_trigger_u64: u64,
    pub rng: StdRand,
    pub last_processed_abs_sample: Option<i64>,
    pub pending_midi: Vec<TimedMidiEvent>,

    // Pre-allocated scratch buffers for RT-safe process()
    /// Reusable buffer for bypass events, cleared each `process()` call.
    pub bypass_events_scratch: Vec<TimedMidiEvent>,
    /// Reusable note pool, cleared each `build_pool()` call.
    pub pool_scratch: NotePool,
    /// Reusable scratch for sorting `held_notes` without cloning.
    pub sort_scratch: Vec<HeldNote>,
    /// Reusable scratch for in-block sorted MIDI events (`timing < frames`).
    pub block_midi_scratch: Vec<TimedMidiEvent>,
}

/// Deterministic PRNG seed used on construction and [`ArpeggiatorNode::reset_impl`].
pub const DEFAULT_ARP_RNG_SEED: u64 = 12345;
/// Minimum arpeggiator step rate in Hz, also used as fallback when `rate` is non-finite.
const MIN_ARP_RATE_HZ: f32 = 0.1;
/// Maximum arpeggiator step rate in Hz exposed by `ArpeggiatorState`.
const MAX_ARP_RATE_HZ: f32 = 32.0;
/// Minimum octave span supported by the arpeggiator.
const MIN_ARP_OCTAVES: i32 = 1;
/// Maximum octave span supported by the arpeggiator.
const MAX_ARP_OCTAVES: i32 = 4;

impl Default for ArpeggiatorNode {
    fn default() -> Self {
        const INITIAL_NOTE_CAPACITY: usize = 128;
        Self {
            held_notes: Vec::with_capacity(INITIAL_NOTE_CAPACITY),
            note_counter: 0,
            keys_held: 0,
            current_step_idx: 0,
            direction_up: true,
            total_steps_generated: 0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            rate: 8.0,
            gate: 0.8,
            mode: 0.0,
            octaves: 1.0,
            swing: 0.0,
            chance: 1.0,
            hold: 0.0,
            bypass: 0.0,
            prev_hold: 0.0,
            prev_transport_playing: false,
            physically_held: [0; 2],
            playing_notes: Vec::with_capacity(INITIAL_NOTE_CAPACITY),
            samples_since_trigger: 0.0,
            samples_since_trigger_u64: 0,
            rng: StdRand::with_seed(DEFAULT_ARP_RNG_SEED),
            last_processed_abs_sample: None,
            pending_midi: Vec::with_capacity(INITIAL_NOTE_CAPACITY),
            bypass_events_scratch: Vec::with_capacity(INITIAL_NOTE_CAPACITY),
            pool_scratch: NotePool {
                notes: Vec::with_capacity(INITIAL_NOTE_CAPACITY * 4),
            },
            sort_scratch: Vec::with_capacity(INITIAL_NOTE_CAPACITY),
            block_midi_scratch: Vec::with_capacity(INITIAL_NOTE_CAPACITY),
        }
    }
}

impl ArpeggiatorNode {
    pub fn activate_impl(&mut self, sample_rate: f64, _max_frames: usize) {
        let sr = crate::fast_math::f64_to_f32_soft_free(sample_rate);
        if sr.is_finite() && sr > 0.0 {
            self.sample_rate = sr;
        }
    }

    pub fn reset_impl(&mut self) {
        self.held_notes.clear();
        self.playing_notes.clear();
        self.pending_midi.clear();
        self.bypass_events_scratch.clear();
        self.pool_scratch.notes.clear();
        self.sort_scratch.clear();
        self.block_midi_scratch.clear();
        self.note_counter = 0;
        self.keys_held = 0;
        self.current_step_idx = 0;
        self.direction_up = true;
        self.total_steps_generated = 0;
        self.prev_hold = 0.0;
        self.prev_transport_playing = false;
        self.physically_held = [0; 2];
        self.samples_since_trigger = 0.0;
        self.samples_since_trigger_u64 = 0;
        self.rng = StdRand::with_seed(DEFAULT_ARP_RNG_SEED);
        self.last_processed_abs_sample = None;
    }

    /// Buffers a real-time MIDI event for processing on the next audio block.
    pub fn handle_midi_event_impl(&mut self, event: TimedMidiEvent) {
        push_vec_clamped_preserving_releases(&mut self.pending_midi, event);
    }

    /// Handles graph control messages (including `HardStop` latched-note clearing).
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        use crate::buffer_pool::Poolable;
        match message {
            crate::graph::GraphMessage::MidiEvent(events) => {
                for &ev in &events {
                    self.handle_midi_event_impl(ev);
                }
                TimedMidiEvent::return_to_global(events);
            }
            crate::graph::GraphMessage::TriggerNote { note, velocity } => {
                self.handle_midi_event_impl(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOn {
                        channel: 0,
                        note,
                        velocity,
                    },
                });
            }
            crate::graph::GraphMessage::ReleaseNote { note } => {
                self.handle_midi_event_impl(TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::NoteOff {
                        channel: 0,
                        note,
                        velocity: 0.0,
                    },
                });
            }
            crate::graph::GraphMessage::HardStop
            | crate::graph::GraphMessage::KillLowestPriorityVoice => {
                self.held_notes.clear();
                self.keys_held = 0;
                self.physically_held = [0; 2];
                self.pending_midi.clear();
                self.prev_transport_playing = false;
                self.last_processed_abs_sample = None;
            }
            _ => {
                crate::logging::debug!("[ArpeggiatorNode] Ignoring unhandled message: {message:?}");
            }
        }
    }

    #[inline]
    fn set_physical_note_held(
        physically_held: &mut [u64; 2],
        keys_held: &mut usize,
        note: u8,
        held: bool,
    ) {
        let masked = note & 0x7F;
        let word = usize::from(masked >> 6);
        let bit = 1_u64 << (masked & 63);
        if held {
            let had_bit = (physically_held[word] & bit) != 0;
            physically_held[word] |= bit;
            if !had_bit {
                *keys_held =
                    (physically_held[0].count_ones() + physically_held[1].count_ones()) as usize;
            }
        } else if (physically_held[word] & bit) != 0 {
            physically_held[word] &= !bit;
            *keys_held =
                (physically_held[0].count_ones() + physically_held[1].count_ones()) as usize;
        } else if *physically_held == [0; 2] {
            *keys_held = keys_held.saturating_sub(1);
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: ArpeggiatorNodeInputs,
        outputs: &mut ArpeggiatorNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let sr_ctx = crate::fast_math::f64_to_f32_soft_free(context.sample_rate);
        if sr_ctx.is_finite() && sr_ctx > 0.0 {
            self.sample_rate = sr_ctx;
        }
        let is_hold = self.hold > 0.5;
        let is_bypass = self.bypass > 0.5;
        let p_mode = ArpMode::from_index(self.mode.fast_round() as i32);
        let p_octaves = if self.octaves.is_nan() {
            MIN_ARP_OCTAVES
        } else {
            (self
                .octaves
                .clamp(MIN_ARP_OCTAVES as f32, MAX_ARP_OCTAVES as f32)
                .fast_round() as i32)
                .clamp(MIN_ARP_OCTAVES, MAX_ARP_OCTAVES)
        };

        if is_hold && self.prev_hold <= 0.5 && self.keys_held == 0 {
            // Latch activated
        } else if !is_hold && self.prev_hold > 0.5 && self.keys_held == 0 {
            self.held_notes.clear();
        }
        self.prev_hold = self.hold;

        if let Some(midi_in) = inputs.in_midi {
            for &ev in midi_in.as_vec() {
                push_vec_clamped_preserving_releases(&mut self.pending_midi, ev);
            }
            pool.return_midi_buffer(midi_in);
        }

        let mut block_midi = core::mem::take(&mut self.block_midi_scratch);
        self.partition_pending_midi(frames, &mut block_midi);
        self.bypass_events_scratch.clear();

        let mut midi_out_buffer = pool.get_midi_buffer();
        let transport_stopped_edge = self.prev_transport_playing && !context.transport.playing;
        self.prev_transport_playing = context.transport.playing;

        if is_bypass {
            self.flush_playing_notes_at(0, midi_out_buffer.as_vec_mut());
            for &event in &block_midi {
                push_vec_clamped_preserving_releases(midi_out_buffer.as_vec_mut(), event);
            }
            if transport_stopped_edge {
                self.held_notes.clear();
                self.keys_held = 0;
                self.physically_held = [0; 2];
                self.last_processed_abs_sample = None;
            }
            let freq_out = pool.get_audio_buffer_zeroed(frames, 1);
            self.block_midi_scratch = block_midi;
            outputs.set_out(midi_out_buffer, pool);
            outputs.set_freq(freq_out, pool);
            return;
        }

        if transport_stopped_edge {
            self.flush_playing_notes_at(0, midi_out_buffer.as_vec_mut());
            self.held_notes.clear();
            self.keys_held = 0;
            self.physically_held = [0; 2];
            self.last_processed_abs_sample = None;
        }

        if block_midi.is_empty() && self.held_notes.is_empty() && self.playing_notes.is_empty() {
            let freq_out = pool.get_audio_buffer_zeroed(frames, 1);
            self.block_midi_scratch = block_midi;
            outputs.set_out(midi_out_buffer, pool);
            outputs.set_freq(freq_out, pool);
            return;
        }

        if block_midi.is_empty() && self.held_notes.is_empty() {
            self.flush_playing_notes_at(0, midi_out_buffer.as_vec_mut());
        }

        let mut freq_out = pool.get_audio_buffer(frames, 1);
        let freq_slice = freq_out.as_raw_mut();
        // `current_freq` is later re-assigned inside the per-frame loop, so it
        // must remain `mut`.
        let mut current_freq = if self.playing_notes.is_empty() {
            0.0
        } else {
            let (note, _) = self.playing_notes[0];
            crate::fast_math::midi_note_to_freq(note)
        };

        let transport_pos = context.transport.position_samples;
        let mut current_abs_sample = if context.transport.playing {
            transport_pos
        } else if let Some(last) = self.last_processed_abs_sample {
            last
        } else {
            transport_pos
        };

        let sr_clamped = self.sample_rate.max(1.0);
        let rate_clamped = if self.rate.is_finite() {
            self.rate.clamp(MIN_ARP_RATE_HZ, sr_clamped)
        } else {
            MIN_ARP_RATE_HZ
        };
        let frames_per_step_q64 =
            crate::fast_math::ratio_f32_to_q64_soft_free(1, sr_clamped, 1.0, 1, rate_clamped);
        let swing_factor_f32 =
            crate::fast_math::f64_to_f32_soft_free(crate::constants::SWING_FACTOR);
        let swing_mult_q32 =
            crate::fast_math::f32_to_i64_q32_32_soft_free(1.0 + swing_factor_f32 * self.swing);
        let step_0_len_q64 = (frames_per_step_q64 >> crate::fast_math::Q32_SHIFT)
            .saturating_mul(i128::from(swing_mult_q32));
        let pair_len_q64 = frames_per_step_q64.saturating_mul(2).max(1);
        let step_1_len_q64 = pair_len_q64.saturating_sub(step_0_len_q64);
        let gate_q32 = crate::fast_math::f32_to_i64_q32_32_soft_free(self.gate);
        let gate_0_q64 =
            (step_0_len_q64 >> crate::fast_math::Q32_SHIFT).saturating_mul(i128::from(gate_q32));
        let gate_1_q64 =
            (step_1_len_q64 >> crate::fast_math::Q32_SHIFT).saturating_mul(i128::from(gate_q32));

        let start_pos_q64 = i128::from(current_abs_sample) << crate::fast_math::Q64_SHIFT;
        let mut total_pairs = start_pos_q64.div_euclid(pair_len_q64) as i64;
        let mut rem_q64 = start_pos_q64.rem_euclid(pair_len_q64);

        let prev_pos_q64 = i128::from(current_abs_sample - 1) << crate::fast_math::Q64_SHIFT;
        let prev_pairs = prev_pos_q64.div_euclid(pair_len_q64) as i64;
        let prev_rem_q64 = prev_pos_q64.rem_euclid(pair_len_q64);
        let mut prev_abs_step = (prev_pairs * 2) + i64::from(prev_rem_q64 >= step_0_len_q64);
        let mut ev_cursor = 0usize;

        for i in 0..frames {
            while ev_cursor < block_midi.len() && (block_midi[ev_cursor].timing as usize) <= i {
                let retriggered_idle = self.apply_in_block_midi_event(
                    block_midi[ev_cursor],
                    i as u32,
                    is_hold,
                    midi_out_buffer.as_vec_mut(),
                    &mut current_freq,
                );
                if retriggered_idle && !context.transport.playing {
                    current_abs_sample = 0;
                    total_pairs = 0;
                    rem_q64 = 0;
                    prev_abs_step = -1;
                }
                ev_cursor += 1;
            }
            if i == 0 && self.held_notes.is_empty() && !self.playing_notes.is_empty() {
                self.flush_playing_notes_at(0, midi_out_buffer.as_vec_mut());
                current_freq = 0.0;
            }
            let step_in_pair = i64::from(rem_q64 >= step_0_len_q64);
            let abs_step = (total_pairs * 2) + step_in_pair;

            if abs_step > prev_abs_step {
                self.total_steps_generated = abs_step as usize;
                if !self.held_notes.is_empty() {
                    let chance_val = (self.chance * 100.0) as u64;
                    if self.rng.next() % 100 < chance_val {
                        for &(old_note, old_ch) in &self.playing_notes {
                            let timing = i as u32;
                            push_vec_clamped_preserving_releases(
                                midi_out_buffer.as_vec_mut(),
                                TimedMidiEvent {
                                    timing,
                                    event: MidiEvent::NoteOff {
                                        channel: old_ch,
                                        note: old_note,
                                        velocity: 0.0,
                                    },
                                },
                            );
                        }
                        self.playing_notes.clear();

                        if p_mode == ArpMode::Chord {
                            self.build_pool(p_mode, p_octaves);
                            if !self.pool_scratch.notes.is_empty() {
                                // Iterate by index to avoid borrow conflict with self.playing_notes
                                let pool_len = self.pool_scratch.notes.len();
                                for ni in 0..pool_len {
                                    if self.playing_notes.len() >= self.playing_notes.capacity()
                                        || midi_out_buffer.len() >= midi_out_buffer.capacity()
                                    {
                                        break;
                                    }
                                    let note_to_play = self.pool_scratch.notes[ni];
                                    self.playing_notes.push((note_to_play.note, 0));
                                    let timing = i as u32;
                                    push_vec_clamped_preserving_releases(
                                        midi_out_buffer.as_vec_mut(),
                                        TimedMidiEvent {
                                            timing,
                                            event: MidiEvent::NoteOn {
                                                channel: 0,
                                                note: note_to_play.note,
                                                velocity: note_to_play.velocity,
                                            },
                                        },
                                    );
                                }
                                if !self.playing_notes.is_empty() {
                                    let (note, _) = self.playing_notes[0];
                                    current_freq = crate::fast_math::midi_note_to_freq(note);
                                }
                            }
                        } else {
                            let note_to_play = self.get_next_note(p_mode, p_octaves);
                            current_freq = crate::fast_math::midi_note_to_freq(note_to_play.note);
                            if self.playing_notes.len() < self.playing_notes.capacity() {
                                self.playing_notes.push((note_to_play.note, 0));
                                let timing = i as u32;
                                push_vec_clamped_preserving_releases(
                                    midi_out_buffer.as_vec_mut(),
                                    TimedMidiEvent {
                                        timing,
                                        event: MidiEvent::NoteOn {
                                            channel: 0,
                                            note: note_to_play.note,
                                            velocity: note_to_play.velocity,
                                        },
                                    },
                                );
                            }
                        }
                        self.samples_since_trigger_u64 = 0;
                    }
                }
            }

            if !self.playing_notes.is_empty() {
                let (offset_in_step, gate_len) = if step_in_pair == 0 {
                    (rem_q64, gate_0_q64)
                } else {
                    (rem_q64 - step_0_len_q64, gate_1_q64)
                };
                if offset_in_step >= gate_len {
                    let timing = i as u32;
                    for &(note, ch) in &self.playing_notes {
                        push_vec_clamped_preserving_releases(
                            midi_out_buffer.as_vec_mut(),
                            TimedMidiEvent {
                                timing,
                                event: MidiEvent::NoteOff {
                                    channel: ch,
                                    note,
                                    velocity: 0.0,
                                },
                            },
                        );
                    }
                    self.playing_notes.clear();
                }
            }

            if i < freq_slice.len() {
                freq_slice[i] = current_freq;
            }
            prev_abs_step = abs_step;
            rem_q64 += crate::fast_math::Q64_ONE_I128;
            if rem_q64 >= pair_len_q64 {
                rem_q64 -= pair_len_q64;
                total_pairs += 1;
            }
            current_abs_sample += 1;
            self.samples_since_trigger_u64 = self.samples_since_trigger_u64.saturating_add(1);
        }

        self.samples_since_trigger =
            crate::fast_math::u64_to_f64_soft_free(self.samples_since_trigger_u64);
        self.last_processed_abs_sample = Some(current_abs_sample);
        self.block_midi_scratch = block_midi;
        outputs.set_out(midi_out_buffer, pool);
        outputs.set_freq(freq_out, pool);
    }

    fn partition_pending_midi(&mut self, frames: usize, out_events: &mut Vec<TimedMidiEvent>) {
        out_events.clear();
        let mut write_idx = 0usize;
        for read_idx in 0..self.pending_midi.len() {
            let mut ev = self.pending_midi[read_idx];
            if (ev.timing as usize) < frames {
                push_vec_clamped_preserving_releases(out_events, ev);
            } else {
                ev.timing = ev.timing.saturating_sub(frames as u32);
                self.pending_midi[write_idx] = ev;
                write_idx += 1;
            }
        }
        self.pending_midi.truncate(write_idx);
        crate::dsp::sub_block_slicer::sort_midi_events_in_place(out_events, frames);
    }

    fn flush_playing_notes_at(&mut self, timing: u32, midi_out: &mut Vec<TimedMidiEvent>) {
        for &(old_note, old_ch) in &self.playing_notes {
            push_vec_clamped_preserving_releases(
                midi_out,
                TimedMidiEvent {
                    timing,
                    event: MidiEvent::NoteOff {
                        channel: old_ch,
                        note: old_note,
                        velocity: 0.0,
                    },
                },
            );
        }
        self.playing_notes.clear();
    }

    fn apply_in_block_midi_event(
        &mut self,
        event: TimedMidiEvent,
        timing: u32,
        is_hold: bool,
        midi_out: &mut Vec<TimedMidiEvent>,
        current_freq: &mut f32,
    ) -> bool {
        let mut retriggered_from_idle = false;
        match event.event {
            MidiEvent::NoteOn { note, velocity, .. } if velocity > 0.0 => {
                let was_idle = self.held_notes.is_empty() && self.playing_notes.is_empty();
                if is_hold && self.keys_held == 0 {
                    self.held_notes.clear();
                }
                Self::set_physical_note_held(
                    &mut self.physically_held,
                    &mut self.keys_held,
                    note,
                    true,
                );
                if !self.held_notes.iter().any(|n| n.note == note)
                    && self.held_notes.len() < self.held_notes.capacity()
                {
                    self.held_notes.push(HeldNote {
                        note,
                        velocity,
                        order: self.note_counter,
                    });
                    self.note_counter += 1;
                    if self.held_notes.len() == 1 {
                        self.current_step_idx = 0;
                        self.direction_up = true;
                        retriggered_from_idle = was_idle;
                    }
                }
            }
            MidiEvent::NoteOn {
                note,
                velocity: 0.0,
                ..
            }
            | MidiEvent::NoteOff { note, .. } => {
                Self::set_physical_note_held(
                    &mut self.physically_held,
                    &mut self.keys_held,
                    note,
                    false,
                );
                if !is_hold {
                    self.held_notes.retain(|n| n.note != note);
                    if self.held_notes.is_empty() && !self.playing_notes.is_empty() {
                        self.flush_playing_notes_at(timing, midi_out);
                        *current_freq = 0.0;
                    }
                }
            }
            MidiEvent::ControlChange {
                controller:
                    crate::dsp::sub_block_slicer::MIDI_CC_ALL_SOUND_OFF
                    | crate::dsp::sub_block_slicer::MIDI_CC_ALL_NOTES_OFF,
                ..
            } => {
                self.flush_playing_notes_at(timing, midi_out);
                self.held_notes.clear();
                self.keys_held = 0;
                self.physically_held = [0; 2];
                *current_freq = 0.0;
                push_vec_clamped_preserving_releases(
                    midi_out,
                    TimedMidiEvent {
                        timing,
                        event: event.event,
                    },
                );
            }
            _ => {
                push_vec_clamped_preserving_releases(
                    midi_out,
                    TimedMidiEvent {
                        timing,
                        event: event.event,
                    },
                );
            }
        }
        retriggered_from_idle
    }

    /// Allocation-free, `O(1)`-stack stable in-place insertion sort for small real-time note pools.
    ///
    /// Avoids `core::slice::sort::stable::driftsort_main`'s `~4.1 KiB` stack scratch buffer on
    /// Cortex-M33 while preserving exact tie-order stability.
    #[inline]
    fn insertion_sort_by_key<T, K: Ord, F: FnMut(&T) -> K>(slice: &mut [T], mut key: F) {
        for i in 1..slice.len() {
            let mut j = i;
            while j > 0 && key(&slice[j]) < key(&slice[j - 1]) {
                slice.swap(j - 1, j);
                j -= 1;
            }
        }
    }

    fn build_pool(&mut self, mode: ArpMode, octaves: i32) {
        self.pool_scratch.notes.clear();
        let clamped_octaves = octaves.clamp(MIN_ARP_OCTAVES, MAX_ARP_OCTAVES);
        for oct in 0..clamped_octaves {
            match mode {
                ArpMode::Up | ArpMode::UpDown | ArpMode::Chord | ArpMode::Down => {
                    self.sort_scratch.clear();
                    let copy_len = self.held_notes.len().min(self.sort_scratch.capacity());
                    self.sort_scratch
                        .extend_from_slice(&self.held_notes[..copy_len]);
                    Self::insertion_sort_by_key(&mut self.sort_scratch, |n| n.note);
                    for si in 0..self.sort_scratch.len() {
                        if self.pool_scratch.notes.len() >= self.pool_scratch.notes.capacity() {
                            break;
                        }
                        let mut n = self.sort_scratch[si];
                        let note_val = i32::from(n.note) + oct * 12;
                        if note_val <= 127 {
                            n.note = note_val as u8;
                            self.pool_scratch.notes.push(n);
                        }
                    }
                }
                ArpMode::Random => {
                    for j in 0..self.held_notes.len() {
                        if self.pool_scratch.notes.len() >= self.pool_scratch.notes.capacity() {
                            break;
                        }
                        let mut n = self.held_notes[j];
                        let note_val = i32::from(n.note) + oct * 12;
                        if note_val <= 127 {
                            n.note = note_val as u8;
                            self.pool_scratch.notes.push(n);
                        }
                    }
                }
                ArpMode::AsPlayed => {
                    self.sort_scratch.clear();
                    let copy_len = self.held_notes.len().min(self.sort_scratch.capacity());
                    self.sort_scratch
                        .extend_from_slice(&self.held_notes[..copy_len]);
                    Self::insertion_sort_by_key(&mut self.sort_scratch, |n| n.order);
                    for si in 0..self.sort_scratch.len() {
                        if self.pool_scratch.notes.len() >= self.pool_scratch.notes.capacity() {
                            break;
                        }
                        let mut n = self.sort_scratch[si];
                        let note_val = i32::from(n.note) + oct * 12;
                        if note_val <= 127 {
                            n.note = note_val as u8;
                            self.pool_scratch.notes.push(n);
                        }
                    }
                }
            }
        }
        if mode == ArpMode::Down {
            Self::insertion_sort_by_key(&mut self.pool_scratch.notes, |n| {
                core::cmp::Reverse(n.note)
            });
        }
    }

    fn get_next_note(&mut self, mode: ArpMode, octaves: i32) -> HeldNote {
        self.build_pool(mode, octaves);

        if self.pool_scratch.notes.is_empty() {
            return HeldNote {
                note: 60,
                velocity: 0.0,
                order: 0,
            };
        }
        match mode {
            ArpMode::Random => {
                let Some(nz_len) = core::num::NonZeroUsize::new(self.pool_scratch.notes.len())
                else {
                    return HeldNote {
                        note: 60,
                        velocity: 0.0,
                        order: 0,
                    };
                };
                let idx = self.rng.below(nz_len);
                self.pool_scratch
                    .notes
                    .get(idx)
                    .copied()
                    .unwrap_or(HeldNote {
                        note: 60,
                        velocity: 0.0,
                        order: 0,
                    })
            }
            ArpMode::UpDown => {
                let len = self.pool_scratch.notes.len();
                if len == 1 {
                    return self.pool_scratch.notes[0];
                }
                if self.current_step_idx >= len {
                    self.current_step_idx = len - 1;
                }
                let note = self.pool_scratch.notes[self.current_step_idx];
                if self.direction_up {
                    if self.current_step_idx >= len - 1 {
                        self.direction_up = false;
                        self.current_step_idx = self.current_step_idx.saturating_sub(1);
                    } else {
                        self.current_step_idx += 1;
                    }
                } else if self.current_step_idx == 0 {
                    self.direction_up = true;
                    self.current_step_idx += 1;
                } else {
                    self.current_step_idx -= 1;
                }
                note
            }
            _ => {
                if self.current_step_idx >= self.pool_scratch.notes.len() {
                    self.current_step_idx = 0;
                }
                let note = self.pool_scratch.notes[self.current_step_idx];
                self.current_step_idx += 1;
                note
            }
        }
    }
}

#[derive(Debug)]
pub struct NotePool {
    pub notes: Vec<HeldNote>,
}

#[cfg(test)]
mod tests;
