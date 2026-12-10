//! Shared `no_std` + `alloc` modular DSP graph embedding SDK (`EmbeddedModularGraph`).
//!
//! Backs both `WasmAudioEngine` on `wasm32` and
//! `tonband_wasm::WasmModularGraph` across native and WebAssembly targets with zero code
//! duplication and zero steady-state audio-thread allocations.

pub mod catalog;
pub mod constants;
pub mod error;
mod topology;

use alloc::{collections::BTreeMap, string::String, sync::Arc, vec, vec::Vec};

pub use catalog::{
    EmbeddedModuleDescriptor, EmbeddedModuleSummary, EmbeddedParameterDescriptor,
    EmbeddedPortDescriptor, find_module_descriptor, global_embedded_registry,
    list_available_modules, list_available_modules_json, module_descriptor, module_descriptor_json,
};
pub use constants::{
    ACTIVATE_MAX_FRAMES, DEFAULT_EMBEDDED_SAMPLE_RATE_HZ, DEFAULT_TEMPO_BPM, INVALID_PARAM_INDEX,
    MAX_EMBEDDED_SAMPLE_RATE_HZ, MAX_HARDWARE_CHANNELS, MAX_MIDI_CC, MAX_MIDI_NOTE, MAX_TEMPO_BPM,
    MAX_WORKLET_PLANAR_FRAMES, MIN_EMBEDDED_SAMPLE_RATE_HZ, MIN_HARDWARE_CHANNELS, MIN_TEMPO_BPM,
    NODE_UUID_NAMESPACE_HI, STEREO_CHANNELS,
};
pub use error::EmbeddedGraphError;
use topology::EmbeddedNodeEntry;

use self::{
    catalog::{common_shorthand_param_fallback, sanitize_sample_rate_hz, static_param_cow},
    constants::{
        EMBEDDED_COMMAND_QUEUE_CAPACITY, EMBEDDED_GC_QUEUE_CAPACITY, EMBEDDED_TELEMETRY_LEN,
        MIDI_CC_ALL_NOTES_OFF, MIDI_CC_ALL_SOUND_OFF, MIDI_CC_SUSTAIN_PEDAL, MIDI_CHANNEL_MASK,
        PARAM_BYPASS, TELEMETRY_PEAK_L_IDX, TELEMETRY_PEAK_R_IDX, TELEMETRY_RMS_IDX,
        WARM_POOL_BUFFERS,
    },
};
use crate::{
    commands::AudioCommand,
    engine::{AudioThreadState, CommandReceiver},
    events::{MidiEvent, TimedMidiEvent},
    fast_math::ext::MissingFloatExt,
    graph::{DataValue, GraphNode, NodeId, RenderSubsystemMask, patch::ModulationBinding},
    modules::registry::eq_ident_normalized,
    persistence::SerializedWire,
    queues::CommandQueue,
};

#[derive(Debug)]
struct EmptyCommandReceiver;

impl CommandReceiver for EmptyCommandReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        None
    }
}

#[inline]
fn decrement_queued_saturating(queued: &core::sync::atomic::AtomicUsize) {
    use core::sync::atomic::Ordering;
    let mut cur = queued.load(Ordering::Acquire);
    while cur > 0 {
        match queued.compare_exchange_weak(cur, cur - 1, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => break,
            Err(actual) => cur = actual,
        }
    }
}

#[derive(Debug)]
struct BorrowedCommandReceiver<'a> {
    queue: &'a CommandQueue,
    queued: &'a core::sync::atomic::AtomicUsize,
}

impl CommandReceiver for BorrowedCommandReceiver<'_> {
    fn try_receive(&self) -> Option<AudioCommand> {
        let cmd = self.queue.pop()?;
        decrement_queued_saturating(self.queued);
        Some(cmd)
    }
}

/// Bounded lock-free [`CommandReceiver`] paired with a detached [`EmbeddedModularGraph`].
///
/// Tracks the exact in-flight occupancy of the pre-allocated command ring buffer across all
/// parameter, MIDI, and control enqueuers so [`EmbeddedModularGraph::set_node_parameter_fast`] and
/// detached MIDI injection enforce backpressure (`false`) with zero heap allocations across both
/// `std` and `no_std` builds.
#[derive(Debug, Clone)]
pub struct EmbeddedCommandReceiver {
    queue: CommandQueue,
    queued: Arc<core::sync::atomic::AtomicUsize>,
}

impl CommandReceiver for EmbeddedCommandReceiver {
    fn try_receive(&self) -> Option<AudioCommand> {
        let cmd = self.queue.pop()?;
        decrement_queued_saturating(&self.queued);
        Some(cmd)
    }
}

/// Real-time `no_std` + `alloc` modular DSP graph engine with pre-allocated planar buffers,
/// O(1) indexed parameter updates, and zero-allocation MIDI injection.
#[derive(Debug)]
pub struct EmbeddedModularGraph {
    pub(crate) state: Option<AudioThreadState>,
    pub(crate) command_queue: CommandQueue,
    pub(crate) queued_commands: Arc<core::sync::atomic::AtomicUsize>,
    pub(crate) sample_rate: f32,
    pub(crate) hardware_channels: usize,
    pub(crate) nodes: BTreeMap<u32, EmbeddedNodeEntry>,
    pub(crate) wires: Vec<SerializedWire>,
    pub(crate) modulations: Vec<ModulationBinding>,
    pub(crate) master_node_id: Option<u32>,
    pub(crate) interleaved_scratch: Vec<f32>,
    pub(crate) planar_left_buf: Vec<f32>,
    pub(crate) planar_right_buf: Vec<f32>,
    pub(crate) telemetry: Vec<f32>,
}

impl EmbeddedModularGraph {
    /// Creates a new stereo `EmbeddedModularGraph` at `sample_rate` Hz (`8000.0..=192000.0`).
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let clamped_sr = sanitize_sample_rate_hz(sample_rate);
        Self::build_with_channels(STEREO_CHANNELS, f64::from(clamped_sr), clamped_sr)
    }

    /// Creates a new `EmbeddedModularGraph` with an explicit channel count (`1..=8`) and `f64` sample rate.
    #[must_use]
    pub fn with_channels(hardware_channels: usize, sample_rate: f64) -> Self {
        let channels = hardware_channels.clamp(MIN_HARDWARE_CHANNELS, MAX_HARDWARE_CHANNELS);
        let sr_f32 = if sample_rate.is_finite() {
            sample_rate.clamp(
                f64::from(MIN_EMBEDDED_SAMPLE_RATE_HZ),
                f64::from(MAX_EMBEDDED_SAMPLE_RATE_HZ),
            ) as f32
        } else {
            DEFAULT_EMBEDDED_SAMPLE_RATE_HZ
        };
        Self::build_with_channels(channels, f64::from(sr_f32), sr_f32)
    }

    /// Returns the active sanitized audio sample rate in Hz (`8000.0..=192000.0`).
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Returns the configured hardware output channel count (`1..=8`).
    #[must_use]
    pub fn hardware_channels(&self) -> usize {
        self.state
            .as_ref()
            .map_or(self.hardware_channels, |s| s.hardware_channels)
    }

    fn build_with_channels(
        hardware_channels: usize,
        sample_rate_f64: f64,
        sample_rate_f32: f32,
    ) -> Self {
        let command_queue = CommandQueue::with_capacity(EMBEDDED_COMMAND_QUEUE_CAPACITY);
        let mut state = AudioThreadState::new(hardware_channels, sample_rate_f64);
        state.realtime_safety_checks = false;
        state.parallel_enabled = false;
        state.subsystem_mask = RenderSubsystemMask::HEADLESS_AUDIO_ONLY;
        state.transport.playing = true;
        state.transport.bpm = DEFAULT_TEMPO_BPM;
        state.pool.ensure_warm(WARM_POOL_BUFFERS);
        // Leave `status_queue = None` and `undo_queue = None` so live parameter sweeps never
        // overflow an undrained queue.
        state.status_queue = None;
        state.undo_queue = None;
        state.custom_msg_gc_queue = Some(Arc::new(crossbeam_queue::ArrayQueue::new(
            EMBEDDED_GC_QUEUE_CAPACITY,
        )));
        state.arranger_gc_queue = Some(Arc::new(crossbeam_queue::ArrayQueue::new(
            EMBEDDED_GC_QUEUE_CAPACITY,
        )));
        state.node_gc_queue = Some(Arc::new(crossbeam_queue::ArrayQueue::new(
            EMBEDDED_GC_QUEUE_CAPACITY,
        )));

        let max_interleaved = MAX_WORKLET_PLANAR_FRAMES * hardware_channels.max(STEREO_CHANNELS);
        Self {
            state: Some(state),
            command_queue,
            queued_commands: Arc::new(core::sync::atomic::AtomicUsize::new(0)),
            sample_rate: sample_rate_f32,
            hardware_channels,
            nodes: BTreeMap::new(),
            wires: Vec::new(),
            modulations: Vec::new(),
            master_node_id: None,
            interleaved_scratch: vec![0.0_f32; max_interleaved],
            planar_left_buf: vec![0.0_f32; MAX_WORKLET_PLANAR_FRAMES],
            planar_right_buf: vec![0.0_f32; MAX_WORKLET_PLANAR_FRAMES],
            telemetry: vec![0.0_f32; EMBEDDED_TELEMETRY_LEN],
        }
    }

    /// Resolves `param_name` (or any registered parameter alias) on `node_id` to a dense `u32`
    /// index for [`Self::set_node_parameter_fast`], returning `-1` if `node_id` or `param_name`
    /// is not found.
    #[must_use]
    pub fn resolve_param_index(&self, node_id: u32, param_name: &str) -> i32 {
        let clean = param_name.trim();
        if clean.is_empty() {
            return INVALID_PARAM_INDEX;
        }
        let Some(entry) = self.nodes.get(&node_id) else {
            return INVALID_PARAM_INDEX;
        };
        if clean.eq_ignore_ascii_case(PARAM_BYPASS)
            && let Some(idx) = entry
                .fast_param_names
                .iter()
                .position(|n| n.as_ref() == PARAM_BYPASS)
        {
            return idx as i32;
        }
        let mut reg_alias = "";
        for &(alias, target) in
            global_embedded_registry().get_parameter_aliases(&entry.canonical_module)
        {
            if alias.eq_ignore_ascii_case(clean) || eq_ident_normalized(alias, clean) {
                reg_alias = target;
                break;
            }
        }
        let shorthand = common_shorthand_param_fallback(clean);
        for candidate in [clean, reg_alias, shorthand] {
            if candidate.is_empty() {
                continue;
            }
            if let Some(idx) = entry.fast_param_names.iter().position(|n| {
                n.as_ref().eq_ignore_ascii_case(candidate)
                    || eq_ident_normalized(n.as_ref(), candidate)
            }) {
                return idx as i32;
            }
        }
        INVALID_PARAM_INDEX
    }

    /// Idiomatic Rust lookup resolving `param_name` (or any registered alias) on `node_id` to a
    /// dense `u32` parameter index for [`Self::set_node_parameter_fast`].
    #[must_use]
    pub fn param_index(&self, node_id: u32, param_name: &str) -> Option<u32> {
        let resolved = self.resolve_param_index(node_id, param_name);
        if resolved >= 0 {
            Some(resolved as u32)
        } else {
            None
        }
    }

    /// Updates parameter `param_index` (obtained from [`Self::param_index`] or
    /// [`Self::resolve_param_index`]) on `node_id` in O(1) with zero string allocations and zero
    /// heap allocations. Returns `false` if `value` is non-finite, `node_id` or `param_index` is
    /// invalid, or the detached real-time command queue is full.
    pub fn set_node_parameter_fast(&mut self, node_id: u32, param_index: u32, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        let idx = param_index as usize;
        let Some(entry) = self.nodes.get_mut(&node_id) else {
            return false;
        };
        if idx >= entry.fast_param_names.len() {
            return false;
        }
        let uuid = entry.uuid;
        if let Some(ref mut state) = self.state {
            entry.fast_param_values[idx] = value;
            entry.fast_param_set[idx] = true;
            let param_name = entry.fast_param_names[idx].as_ref();
            let is_bypass = param_name == PARAM_BYPASS;
            if let Some(&dense_id) = state.node_id_to_dense.get(&uuid) {
                let mut internal_bypass = false;
                if let Some(Some(node)) = state.nodes.get_mut(dense_id) {
                    node.set_parameter(param_name, DataValue::Control(value));
                    if is_bypass {
                        let bypassed = value >= 0.5;
                        internal_bypass =
                            AudioThreadState::node_uses_internal_smoothed_bypass(node.as_ref());
                        node.set_bypass(bypassed);
                        node.handle_message(crate::graph::GraphMessage::SetBypass(bypassed));
                    }
                }
                if is_bypass {
                    let bypassed = value >= 0.5;
                    state.record_engine_node_bypass(dense_id, uuid, bypassed && !internal_bypass);
                    state.recompute_active_nodes_preserving_master_fx_bypass();
                }
                if state.node_latency_differs(dense_id) {
                    state.recalculate_latency_compensation();
                }
            }
        } else {
            let cow = entry.fast_param_names[idx].clone();
            if !Self::try_send_bounded_command(
                &self.command_queue,
                &self.queued_commands,
                AudioCommand::UpdateParam(uuid, cow, value),
            ) {
                return false;
            }
            entry.fast_param_values[idx] = value;
            entry.fast_param_set[idx] = true;
        }
        true
    }

    /// Updates `param_name` on `node_id` in real time, rejecting `NaN` and infinite values.
    pub fn set_node_parameter(&mut self, node_id: u32, param_name: &str, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        let idx = self.resolve_param_index(node_id, param_name);
        if idx >= 0 {
            return self.set_node_parameter_fast(node_id, idx as u32, value);
        }
        let clean = param_name.trim();
        if clean.is_empty() {
            return false;
        }
        let dynamic_supported = match (&self.state, self.nodes.get(&node_id)) {
            (Some(state), Some(entry)) => state
                .node_id_to_dense
                .get(&entry.uuid)
                .and_then(|&d| state.nodes.get(d))
                .and_then(Option::as_deref)
                .is_some_and(|node| node.get_parameter(clean).is_some()),
            (None, Some(_)) => true,
            (_, None) => false,
        };
        if !dynamic_supported {
            return false;
        }
        let Some(entry) = self.nodes.get_mut(&node_id) else {
            return false;
        };
        let new_idx = entry.fast_param_names.len() as u32;
        entry.fast_param_names.push(static_param_cow(clean));
        entry.fast_param_values.push(value);
        entry.fast_param_set.push(true);
        self.set_node_parameter_fast(node_id, new_idx, value)
    }

    /// Reads the current value of `param_name` on `node_id`, or `None` if unknown.
    #[must_use]
    pub fn get_node_parameter(&self, node_id: u32, param_name: &str) -> Option<f32> {
        let idx = self.resolve_param_index(node_id, param_name);
        if idx >= 0 {
            let entry = self.nodes.get(&node_id)?;
            let name = entry.fast_param_names.get(idx as usize)?.as_ref();
            if let Some(ref state) = self.state
                && let Some(&dense_id) = state.node_id_to_dense.get(&entry.uuid)
                && let Some(Some(node)) = state.nodes.get(dense_id)
                && let Some(val) = node.get_parameter(name).and_then(|dv| dv.as_control())
            {
                return Some(val);
            }
            return entry.fast_param_values.get(idx as usize).copied();
        }
        let clean = param_name.trim();
        let entry = self.nodes.get(&node_id)?;
        let state = self.state.as_ref()?;
        let &dense_id = state.node_id_to_dense.get(&entry.uuid)?;
        let node = state.nodes.get(dense_id)?.as_deref()?;
        node.get_parameter(clean).and_then(|dv| dv.as_control())
    }

    /// Injects a sample-accurate MIDI `NoteOn` event into `node_id` with zero heap allocations.
    pub fn note_on(
        &mut self,
        node_id: u32,
        channel: u8,
        note: u8,
        velocity: f32,
        frame_offset: u32,
    ) -> bool {
        if !velocity.is_finite() || note > MAX_MIDI_NOTE {
            return false;
        }
        let ch = channel & MIDI_CHANNEL_MASK;
        let clamped_vel = velocity.clamp(0.0, 1.0);
        let Some(uuid) = self.nodes.get(&node_id).map(|entry| entry.uuid) else {
            return false;
        };
        if !self.inject_midi_event(
            uuid,
            TimedMidiEvent {
                timing: frame_offset,
                event: MidiEvent::NoteOn {
                    channel: ch,
                    note,
                    velocity: clamped_vel,
                },
            },
        ) {
            return false;
        }
        if let Some(entry) = self.nodes.get_mut(&node_id) {
            let mask = 1_u128 << note;
            if clamped_vel > 0.0 {
                entry.active_midi_notes[ch as usize] |= mask;
            } else {
                entry.active_midi_notes[ch as usize] &= !mask;
            }
        }
        true
    }

    /// Injects a sample-accurate MIDI `NoteOff` event into `node_id` with zero heap allocations.
    pub fn note_off(&mut self, node_id: u32, channel: u8, note: u8, frame_offset: u32) -> bool {
        if note > MAX_MIDI_NOTE {
            return false;
        }
        let ch = channel & MIDI_CHANNEL_MASK;
        let Some(uuid) = self.nodes.get(&node_id).map(|entry| entry.uuid) else {
            return false;
        };
        if !self.inject_midi_event(
            uuid,
            TimedMidiEvent {
                timing: frame_offset,
                event: MidiEvent::NoteOff {
                    channel: ch,
                    note,
                    velocity: 0.0,
                },
            },
        ) {
            return false;
        }
        if let Some(entry) = self.nodes.get_mut(&node_id) {
            entry.active_midi_notes[ch as usize] &= !(1_u128 << note);
        }
        true
    }

    /// Injects a sample-accurate MIDI `ControlChange` event (`0.0..=1.0` normalized value) into
    /// `node_id` with zero heap allocations.
    pub fn control_change(
        &mut self,
        node_id: u32,
        channel: u8,
        controller: u8,
        value: f32,
        frame_offset: u32,
    ) -> bool {
        if !value.is_finite() || controller > MAX_MIDI_CC {
            return false;
        }
        let Some(entry) = self.nodes.get(&node_id) else {
            return false;
        };
        let uuid = entry.uuid;
        self.inject_midi_event(
            uuid,
            TimedMidiEvent {
                timing: frame_offset,
                event: MidiEvent::ControlChange {
                    channel: channel & MIDI_CHANNEL_MASK,
                    controller,
                    value: value.clamp(0.0, 1.0),
                },
            },
        )
    }

    /// Injects a sample-accurate MIDI `PitchBend` event (`-1.0..=1.0`) into `node_id` with zero
    /// heap allocations.
    pub fn pitch_bend(&mut self, node_id: u32, channel: u8, value: f32, frame_offset: u32) -> bool {
        if !value.is_finite() {
            return false;
        }
        let Some(entry) = self.nodes.get(&node_id) else {
            return false;
        };
        let uuid = entry.uuid;
        self.inject_midi_event(
            uuid,
            TimedMidiEvent {
                timing: frame_offset,
                event: MidiEvent::PitchBend {
                    channel: channel & MIDI_CHANNEL_MASK,
                    value: value.clamp(-1.0, 1.0),
                },
            },
        )
    }

    /// Releases sustain pedal (`CC 64`), dispatches `CC 123` / `CC 120`, and injects `NoteOff`
    /// for all held notes on `node_id` with zero heap allocations.
    pub fn all_notes_off(&mut self, node_id: u32) -> bool {
        let Some(entry) = self.nodes.get(&node_id) else {
            return false;
        };
        let uuid = entry.uuid;
        let tracked = entry.active_midi_notes;
        let mut all_sent = true;

        for controller in [
            MIDI_CC_SUSTAIN_PEDAL,
            MIDI_CC_ALL_NOTES_OFF,
            MIDI_CC_ALL_SOUND_OFF,
        ] {
            all_sent &= self.inject_midi_event(
                uuid,
                TimedMidiEvent {
                    timing: 0,
                    event: MidiEvent::ControlChange {
                        channel: 0,
                        controller,
                        value: 0.0,
                    },
                },
            );
        }
        let mut released_any = false;
        let mut remaining_notes = [0_u128; constants::MIDI_CHANNEL_COUNT];
        for (ch_idx, &bits) in tracked.iter().enumerate() {
            let mut mask = bits;
            while mask != 0 {
                let note = mask.trailing_zeros() as u8;
                let bit = 1_u128 << note;
                mask &= !bit;
                if note <= MAX_MIDI_NOTE {
                    if self.inject_midi_event(
                        uuid,
                        TimedMidiEvent {
                            timing: 0,
                            event: MidiEvent::NoteOff {
                                channel: ch_idx as u8,
                                note,
                                velocity: 0.0,
                            },
                        },
                    ) {
                        released_any = true;
                    } else {
                        remaining_notes[ch_idx] |= bit;
                        all_sent = false;
                    }
                }
            }
        }
        if !released_any && all_sent {
            for note in 0..=MAX_MIDI_NOTE {
                all_sent &= self.inject_midi_event(
                    uuid,
                    TimedMidiEvent {
                        timing: 0,
                        event: MidiEvent::NoteOff {
                            channel: 0,
                            note,
                            velocity: 0.0,
                        },
                    },
                );
            }
        }
        if let Some(entry_mut) = self.nodes.get_mut(&node_id) {
            entry_mut.active_midi_notes = remaining_notes;
        }
        all_sent
    }

    /// Starts or pauses transport playback.
    pub fn set_playing(&mut self, playing: bool) {
        self.dispatch_command(AudioCommand::SetTransportPlaying(playing));
    }

    /// Updates transport tempo in beats per minute (`20.0..=300.0`).
    pub fn set_tempo(&mut self, bpm: f32) {
        if !bpm.is_finite() {
            return;
        }
        self.dispatch_command(AudioCommand::SetTransportTempo(
            bpm.clamp(MIN_TEMPO_BPM, MAX_TEMPO_BPM),
        ));
    }

    /// Renders `left_out.len().min(right_out.len())` stereo samples directly into caller-supplied
    /// planar buffers with zero steady-state heap allocations.
    pub fn render_planar_block(&mut self, left_out: &mut [f32], right_out: &mut [f32]) -> usize {
        let frames = left_out.len().min(right_out.len());
        self.render_planar_slices(&mut left_out[..frames], &mut right_out[..frames])
    }

    /// Renders `frames.min(MAX_WORKLET_PLANAR_FRAMES)` stereo samples into pre-allocated internal
    /// planar buffers (`planar_left_ptr` / `planar_right_ptr`) with zero heap allocations and zero
    /// JS<->WASM typed-array copies.
    pub fn render_planar_in_place(&mut self, frames: usize) -> usize {
        let count = frames.min(MAX_WORKLET_PLANAR_FRAMES);
        let mut left_buf = core::mem::take(&mut self.planar_left_buf);
        let mut right_buf = core::mem::take(&mut self.planar_right_buf);
        let rendered = self.render_planar_slices(&mut left_buf[..count], &mut right_buf[..count]);
        self.planar_left_buf = left_buf;
        self.planar_right_buf = right_buf;
        rendered
    }

    /// Returns a raw pointer to the pre-allocated left planar output buffer in linear memory.
    #[must_use]
    pub fn planar_left_ptr(&self) -> *const f32 {
        <[f32]>::as_ptr(&self.planar_left_buf)
    }

    /// Returns a raw pointer to the pre-allocated right planar output buffer in linear memory.
    #[must_use]
    pub fn planar_right_ptr(&self) -> *const f32 {
        <[f32]>::as_ptr(&self.planar_right_buf)
    }

    /// Returns a borrowed slice over the first `frames.min(MAX_WORKLET_PLANAR_FRAMES)` left samples.
    #[must_use]
    pub fn planar_left_slice(&self, frames: usize) -> &[f32] {
        let count = frames.min(self.planar_left_buf.len());
        &self.planar_left_buf[..count]
    }

    /// Returns a borrowed slice over the first `frames.min(MAX_WORKLET_PLANAR_FRAMES)` right samples.
    #[must_use]
    pub fn planar_right_slice(&self, frames: usize) -> &[f32] {
        let count = frames.min(self.planar_right_buf.len());
        &self.planar_right_buf[..count]
    }

    /// Returns the maximum frame count (`4096`) supported by [`Self::render_planar_in_place`].
    #[must_use]
    pub fn max_planar_frames(&self) -> usize {
        <[f32]>::len(&self.planar_left_buf)
    }

    /// Renders stereo interleaved `[L0, R0, L1, R1, ...]` samples directly into `interleaved_out`
    /// with **zero heap allocations** across any callback buffer size (including buffers larger
    /// than [`MAX_WORKLET_PLANAR_FRAMES`]).
    ///
    /// Returns the number of stereo frames rendered (`interleaved_out.len() / 2`). If
    /// `interleaved_out.len()` is odd, the trailing sample is zeroed. Updates [`Self::peak_left`],
    /// [`Self::peak_right`], and [`Self::rms_level`] to match [`Self::render_planar_block`].
    ///
    /// # Examples
    ///
    /// ```
    /// use tonband::prelude::*;
    ///
    /// let mut graph = EmbeddedModularGraph::new(48_000.0);
    /// graph.chain(&[(1, "PolySynth"), (2, "ZdfFilter")])?;
    /// assert!(graph.note_on(1, 0, 60, 0.85, 0));
    ///
    /// let mut callback_buf = [0.0_f32; 512]; // 256 interleaved stereo frames
    /// let frames = graph.render_interleaved_into(&mut callback_buf);
    /// assert_eq!(frames, 256);
    /// assert!(graph.peak_left() > 0.0);
    /// # Ok::<(), EmbeddedGraphError>(())
    /// ```
    pub fn render_interleaved_into(&mut self, interleaved_out: &mut [f32]) -> usize {
        let total_frames = interleaved_out.len() / STEREO_CHANNELS;
        let aligned_samples = total_frames * STEREO_CHANNELS;
        if aligned_samples < interleaved_out.len() {
            interleaved_out[aligned_samples..].fill(0.0);
        }
        if total_frames == 0 {
            self.update_telemetry(0.0, 0.0, 0.0);
            return 0;
        }
        let mut left_buf = core::mem::take(&mut self.planar_left_buf);
        let mut right_buf = core::mem::take(&mut self.planar_right_buf);
        let max_chunk = left_buf
            .len()
            .min(right_buf.len())
            .min(MAX_WORKLET_PLANAR_FRAMES);
        if max_chunk == 0 {
            self.planar_left_buf = left_buf;
            self.planar_right_buf = right_buf;
            interleaved_out[..aligned_samples].fill(0.0);
            self.update_telemetry(0.0, 0.0, 0.0);
            return 0;
        }

        let mut peak_l = 0.0_f32;
        let mut peak_r = 0.0_f32;
        let mut energy_sum = 0.0_f64;
        let mut frame_offset = 0usize;

        while frame_offset < total_frames {
            let chunk_frames = (total_frames - frame_offset).min(max_chunk);
            let rendered = self.render_planar_slices(
                &mut left_buf[..chunk_frames],
                &mut right_buf[..chunk_frames],
            );
            if rendered == 0 {
                break;
            }
            let out_base = frame_offset * STEREO_CHANNELS;
            for i in 0..rendered {
                let s_l = left_buf[i];
                let s_r = right_buf[i];
                let dst = out_base + i * STEREO_CHANNELS;
                interleaved_out[dst] = s_l;
                interleaved_out[dst + 1] = s_r;
                let abs_l = s_l.abs();
                let abs_r = s_r.abs();
                if abs_l > peak_l {
                    peak_l = abs_l;
                }
                if abs_r > peak_r {
                    peak_r = abs_r;
                }
                energy_sum += f64::from(s_l) * f64::from(s_l) + f64::from(s_r) * f64::from(s_r);
            }
            frame_offset += rendered;
        }

        self.planar_left_buf = left_buf;
        self.planar_right_buf = right_buf;
        let rms = if frame_offset > 0 {
            MissingFloatExt::sqrt(energy_sum / ((frame_offset * STEREO_CHANNELS) as f64)) as f32
        } else {
            0.0
        };
        self.update_telemetry(peak_l, peak_r, rms);
        frame_offset
    }

    /// Renders `frames` stereo samples and returns an interleaved `[L0, R0, L1, R1, ...]` buffer.
    #[must_use]
    pub fn render_interleaved_block(&mut self, frames: usize) -> Vec<f32> {
        if frames == 0 {
            self.update_telemetry(0.0, 0.0, 0.0);
            return Vec::new();
        }
        let mut interleaved = vec![0.0_f32; frames * STEREO_CHANNELS];
        let rendered = self.render_interleaved_into(&mut interleaved);
        interleaved.truncate(rendered * STEREO_CHANNELS);
        interleaved
    }

    /// Processes interleaved samples directly into `output` in bounded `ACTIVATE_MAX_FRAMES` chunks,
    /// zeroing any trailing samples when `output.len()` is not a multiple of `hardware_channels`.
    pub fn process(&mut self, output: &mut [f32]) {
        let Some(ref mut state) = self.state else {
            output.fill(0.0);
            return;
        };
        let channels = state.hardware_channels.max(1);
        let total_frames = output.len() / channels;
        let aligned_samples = total_frames * channels;
        if aligned_samples < output.len() {
            output[aligned_samples..].fill(0.0);
        }
        let receiver = BorrowedCommandReceiver {
            queue: &self.command_queue,
            queued: &self.queued_commands,
        };
        let mut offset_frames = 0usize;
        while offset_frames < total_frames {
            let chunk_frames = (total_frames - offset_frames).min(ACTIVATE_MAX_FRAMES);
            let sample_start = offset_frames * channels;
            let sample_end = sample_start + chunk_frames * channels;
            state.process(&mut output[sample_start..sample_end], None, &receiver);
            offset_frames += chunk_frames;
        }
    }

    /// Processes up to `MAX_WORKLET_PLANAR_FRAMES` interleaved frames into pre-allocated linear
    /// memory without resizing on the audio thread and returns a pointer to the buffer.
    #[must_use]
    pub fn process_wasm(&mut self, frames: usize) -> *const f32 {
        let Some(ref mut state) = self.state else {
            return core::ptr::null();
        };
        let clamped_frames = frames.min(MAX_WORKLET_PLANAR_FRAMES);
        let channels = state.hardware_channels.max(1);
        let receiver = BorrowedCommandReceiver {
            queue: &self.command_queue,
            queued: &self.queued_commands,
        };
        let mut offset_frames = 0usize;
        while offset_frames < clamped_frames {
            let chunk_frames = (clamped_frames - offset_frames).min(ACTIVATE_MAX_FRAMES);
            let start = offset_frames * channels;
            let end = start + chunk_frames * channels;
            state.process(&mut self.interleaved_scratch[start..end], None, &receiver);
            offset_frames += chunk_frames;
        }
        self.interleaved_scratch.as_ptr()
    }

    /// Returns `true` if `node_id` is currently spawned in this graph.
    #[must_use]
    pub fn has_node(&self, node_id: u32) -> bool {
        self.nodes.contains_key(&node_id)
    }

    /// Returns the currently designated master output `node_id`, or `None` if unset.
    #[must_use]
    pub const fn master_output_node(&self) -> Option<u32> {
        self.master_node_id
    }

    /// Returns the number of spawned nodes currently in the graph.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.keys().len()
    }

    /// Sums active polyphonic voices across all spawned nodes in the graph.
    #[must_use]
    pub fn active_voice_count(&self) -> u32 {
        let Some(ref state) = self.state else {
            return 0;
        };
        let mut total = 0_u32;
        for entry in self.nodes.values() {
            if let Some(&dense_id) = state.node_id_to_dense.get(&entry.uuid)
                && let Some(Some(node)) = state.nodes.get(dense_id)
            {
                total = total.saturating_add(GraphNode::active_voices(node.as_ref()));
            }
        }
        total
    }

    /// Returns the active polyphonic voice count on `node_id` (`0` if unspawned).
    #[must_use]
    pub fn node_active_voices(&self, node_id: u32) -> u32 {
        let Some(ref state) = self.state else {
            return 0;
        };
        let Some(entry) = self.nodes.get(&node_id) else {
            return 0;
        };
        state
            .node_id_to_dense
            .get(&entry.uuid)
            .and_then(|&d| state.nodes.get(d))
            .and_then(Option::as_deref)
            .map_or(0, GraphNode::active_voices)
    }

    /// Returns the compensated plugin delay latency in samples at the master output.
    #[must_use]
    pub fn total_latency_samples(&self) -> u32 {
        if let Some(ref state) = self.state
            && let Some(master_dense) = state.master_output_node
            && let Some(Some(lat)) = state.path_latency_scratch.get(master_dense)
        {
            return *lat;
        }
        self.compute_dag_latency_fallback()
    }

    /// Returns the peak linear amplitude of the left channel from the latest rendered block.
    #[must_use]
    pub fn peak_left(&self) -> f32 {
        self.telemetry[TELEMETRY_PEAK_L_IDX]
    }

    /// Returns the peak linear amplitude of the right channel from the latest rendered block.
    #[must_use]
    pub fn peak_right(&self) -> f32 {
        self.telemetry[TELEMETRY_PEAK_R_IDX]
    }

    /// Returns the stereo RMS level from the latest rendered block.
    #[must_use]
    pub fn rms_level(&self) -> f32 {
        self.telemetry[TELEMETRY_RMS_IDX]
    }

    /// Returns strongly-typed summary metadata for every module registered in
    /// [`crate::modules::registry::ModuleRegistry`] without constructing a graph instance.
    ///
    /// # Examples
    ///
    /// ```
    /// use tonband::EmbeddedModularGraph;
    ///
    /// let modules = EmbeddedModularGraph::available_modules();
    /// assert!(modules.iter().any(|m| m.name == "PolySynth"));
    /// ```
    #[must_use]
    pub fn available_modules() -> Vec<EmbeddedModuleSummary> {
        catalog::list_available_modules()
    }

    /// Looks up the strongly-typed port and parameter descriptor for `module_type` (or any
    /// registered alias) without constructing a graph instance.
    ///
    /// # Examples
    ///
    /// ```
    /// use tonband::EmbeddedModularGraph;
    ///
    /// let poly = EmbeddedModularGraph::find_module_descriptor("PolySynth")
    ///     .expect("PolySynth must be registered");
    /// assert!(poly.is_generator);
    /// assert!(!poly.outputs.is_empty());
    /// ```
    #[must_use]
    pub fn find_module_descriptor(module_type: &str) -> Option<EmbeddedModuleDescriptor> {
        catalog::find_module_descriptor(module_type)
    }

    /// Returns strongly-typed summary metadata for every module registered in
    /// [`crate::modules::registry::ModuleRegistry`].
    #[must_use]
    pub fn module_summaries(&self) -> Vec<EmbeddedModuleSummary> {
        debug_assert!(self.sample_rate > 0.0);
        Self::available_modules()
    }

    /// Returns the strongly-typed port and parameter descriptor for `module_type` (or any alias).
    #[must_use]
    pub fn module_descriptor(&self, module_type: &str) -> Option<EmbeddedModuleDescriptor> {
        debug_assert!(self.sample_rate > 0.0);
        Self::find_module_descriptor(module_type)
    }

    /// Serializes summaries of all available `ModuleRegistry` modules as JSON.
    ///
    /// # Errors
    ///
    /// Returns an error string if JSON serialization fails.
    pub fn list_available_modules_json() -> Result<String, String> {
        catalog::list_available_modules_json()
    }

    /// Serializes the full port and parameter descriptor for `module_type` as JSON.
    ///
    /// # Errors
    ///
    /// Returns an error string if `module_type` is unknown or if JSON serialization fails.
    pub fn module_descriptor_json(module_type: &str) -> Result<String, String> {
        catalog::module_descriptor_json(module_type)
    }

    /// Detaches `(AudioThreadState, EmbeddedCommandReceiver)` when transferring real-time callback
    /// ownership to a dedicated hardware audio thread while retaining bounded, zero-allocation
    /// lock-free parameter control on `self`. Returns `None` if already detached.
    #[must_use]
    pub fn detach_audio_thread(&mut self) -> Option<(AudioThreadState, EmbeddedCommandReceiver)> {
        let state = self.state.take()?;
        Some((
            state,
            EmbeddedCommandReceiver {
                queue: self.command_queue.clone(),
                queued: Arc::clone(&self.queued_commands),
            },
        ))
    }

    /// Extracts `(AudioThreadState, CommandQueue)` when handing ownership to an external hardware
    /// output stream (such as `WasmAudioEngine::start_cpal`).
    #[cfg(all(target_arch = "wasm32", feature = "wasm", feature = "realtime-cpal"))]
    pub(crate) fn take_state_for_external_driver(
        &mut self,
    ) -> Option<(AudioThreadState, CommandQueue)> {
        let state = self.state.take()?;
        Some((state, self.command_queue.clone()))
    }

    /// Enqueues a real-time command without overflowing [`EMBEDDED_COMMAND_QUEUE_CAPACITY`],
    /// returning `false` with zero heap allocations when the queue is full.
    fn try_send_bounded_command(
        command_queue: &CommandQueue,
        queued_commands: &core::sync::atomic::AtomicUsize,
        cmd: AudioCommand,
    ) -> bool {
        use core::sync::atomic::Ordering;
        let mut cur = queued_commands.load(Ordering::Acquire);
        loop {
            if cur >= EMBEDDED_COMMAND_QUEUE_CAPACITY {
                crate::logging::warn!(
                    "EmbeddedModularGraph command queue full ({EMBEDDED_COMMAND_QUEUE_CAPACITY} slots)"
                );
                return false;
            }
            match queued_commands.compare_exchange_weak(
                cur,
                cur + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(actual) => cur = actual,
            }
        }
        if let Err(err) = command_queue.send(cmd) {
            decrement_queued_saturating(queued_commands);
            crate::logging::warn!("EmbeddedModularGraph command queue full: {err}");
            return false;
        }
        true
    }

    pub(crate) fn update_telemetry(&mut self, peak_l: f32, peak_r: f32, rms: f32) {
        self.telemetry[TELEMETRY_PEAK_L_IDX] = peak_l;
        self.telemetry[TELEMETRY_PEAK_R_IDX] = peak_r;
        self.telemetry[TELEMETRY_RMS_IDX] = rms;
    }

    pub(crate) fn dispatch_command(&mut self, cmd: AudioCommand) {
        if let Some(ref mut state) = self.state {
            if state.handle_command(cmd) {
                state.pending_rebuild = true;
                state.compute_active_nodes_for_subsystems();
            }
        } else {
            self.queued_commands
                .fetch_add(1, core::sync::atomic::Ordering::AcqRel);
            if let Err(err) = self.command_queue.send(cmd) {
                decrement_queued_saturating(&self.queued_commands);
                crate::logging::warn!("EmbeddedModularGraph command queue full: {err}");
            }
        }
    }

    fn inject_midi_event(&mut self, uuid: NodeId, event: TimedMidiEvent) -> bool {
        if let Some(ref mut state) = self.state {
            state.inject_midi_event_in_place(uuid, event);
            true
        } else {
            Self::try_send_bounded_command(
                &self.command_queue,
                &self.queued_commands,
                AudioCommand::InjectMidiEvent(uuid, event),
            )
        }
    }

    fn render_planar_slices(&mut self, left_out: &mut [f32], right_out: &mut [f32]) -> usize {
        let frames = left_out.len().min(right_out.len());
        if frames == 0 {
            self.update_telemetry(0.0, 0.0, 0.0);
            return 0;
        }
        let Some(ref mut state) = self.state else {
            left_out[..frames].fill(0.0);
            right_out[..frames].fill(0.0);
            self.update_telemetry(0.0, 0.0, 0.0);
            return frames;
        };
        if !state.transport.playing {
            left_out[..frames].fill(0.0);
            right_out[..frames].fill(0.0);
            self.update_telemetry(0.0, 0.0, 0.0);
            return frames;
        }
        let channels = state.hardware_channels.max(1);
        let mut peak_l = 0.0_f32;
        let mut peak_r = 0.0_f32;
        let mut energy_sum = 0.0_f64;
        let mut offset = 0usize;
        while offset < frames {
            let chunk = (frames - offset).min(ACTIVATE_MAX_FRAMES);
            let needed = chunk * channels;
            state.process(
                &mut self.interleaved_scratch[..needed],
                None,
                &EmptyCommandReceiver,
            );
            for i in 0..chunk {
                let base = i * channels;
                let s_l = self.interleaved_scratch[base];
                let s_r = if channels >= 2 {
                    self.interleaved_scratch[base + 1]
                } else {
                    s_l
                };
                left_out[offset + i] = s_l;
                right_out[offset + i] = s_r;
                let abs_l = s_l.abs();
                let abs_r = s_r.abs();
                if abs_l > peak_l {
                    peak_l = abs_l;
                }
                if abs_r > peak_r {
                    peak_r = abs_r;
                }
                energy_sum += f64::from(s_l) * f64::from(s_l) + f64::from(s_r) * f64::from(s_r);
            }
            offset += chunk;
        }
        let rms = MissingFloatExt::sqrt(energy_sum / ((frames * STEREO_CHANNELS) as f64)) as f32;
        self.update_telemetry(peak_l, peak_r, rms);
        frames
    }
}
