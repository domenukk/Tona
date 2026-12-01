//! Audio engine execution pipeline.
//!
//! Manages the render chain: buffer allocation, node scheduling,
//! delay compensation, MIDI routing, and real-time audio output.

/// Audio rendering pipeline.
pub mod audio;
/// Buffer allocation and management for the render graph.
pub mod buffers;
/// Execution chain (ordered node processing).
pub mod chain;
/// Delay compensation and latency management.
pub mod delays;
/// MIDI routing and event dispatch.
pub mod midi;
/// Per-node processing wrapper.
pub mod node;
/// Parameter smoothing and automation application.
pub mod params;
/// Polyphonic voice management.
pub mod polyphony;
/// Execution module tests.
#[cfg(test)]
mod tests;
/// Execution module extended tests (latency, topology, tracking taps, drop).
#[cfg(test)]
mod tests_extended;
/// Topology hot-swap crossfade planning, cycle-safety guards, and equal-power port blending.
pub mod topology_crossfade;

use crate::engine::{state::AudioThreadState, types::CommandReceiver};

/// Percentage divisor used to scale `AUTO_BYPASS_*_PERCENT` thresholds.
const AUTO_BYPASS_PERCENT_DIVISOR: u32 = 100;

struct EmptyCommandReceiver;

impl CommandReceiver for EmptyCommandReceiver {
    fn try_receive(&self) -> Option<crate::commands::AudioCommand> {
        None
    }
}

impl AudioThreadState {
    /// Returns the number of currently populated DSP nodes in the active graph.
    #[must_use]
    pub fn active_node_count(&self) -> usize {
        self.nodes.iter().filter(|n| n.is_some()).count()
    }

    /// Drains pending commands from `cmd_receiver` (and IPC if attached) and applies any
    /// required topology/buffer allocations without advancing transport or producing audio.
    ///
    /// Returns `true` if a topology rebuild was triggered.
    pub fn drain_commands_and_allocate(
        &mut self,
        frames: usize,
        cmd_receiver: &dyn CommandReceiver,
    ) -> bool {
        let mut rebuild = self.process_incoming_commands(cmd_receiver) || self.pending_rebuild;
        rebuild |= self.process_incoming_ipc_commands();
        self.pending_rebuild = false;
        self.ensure_allocations(frames, rebuild);
        rebuild
    }

    /// Executes silent warmup blocks across the currently spawned topology with active transport
    /// so JIT runtimes (e.g. V8 Liftoff -> `TurboFan` on WASM/ARM64) compile every active node's
    /// inner DSP hot loop before real-time playback starts, then resets all transient DSP/delay
    /// state and restores exact pre-warmup transport and telemetry state.
    ///
    /// Returns the number of warmup blocks executed (`0` if `max_blocks == 0` or `scratch` is empty).
    pub fn warmup_topology_for_jit(
        &mut self,
        scratch: &mut [f32],
        min_blocks: usize,
        max_blocks: usize,
        mut block_is_fast: impl FnMut(usize) -> bool,
    ) -> usize {
        if max_blocks == 0 || scratch.is_empty() {
            return 0;
        }
        let saved_transport = self.transport.clone();
        let saved_beat_error = self.transport_beat_error;
        let saved_beat_q64 = self.transport_beat_q64;
        let saved_synced_pos_bits = self.last_synced_transport_pos_bits;
        let saved_clock_beats = self.last_clock_beats;
        let saved_clock_beats_q64 = self.last_clock_beats_q64;
        let saved_synced_clock_bits = self.last_synced_clock_bits;
        let saved_mtc_frames = self.last_mtc_frames;
        let saved_mtc_frames_q64 = self.last_mtc_frames_q64;
        let saved_synced_mtc_bits = self.last_synced_mtc_bits;
        let saved_midi_clock_cursor = self.midi_clock_sample_cursor;
        let saved_has_rendered_audio = self.has_rendered_audio;
        let saved_rt = self.realtime_safety_checks;
        let saved_status_queue = self.status_queue.take();
        let saved_ipc_status_queue = self.ipc_status_queue.take();
        let saved_ipc_command_queue = self.ipc_command_queue.take();
        let saved_undo_queue = self.undo_queue.take();
        #[cfg(feature = "std")]
        let saved_monitor_sender = self.monitor_sender.take();
        #[cfg(feature = "std")]
        let saved_midi_monitor = self.midi_monitor.take();
        let telemetry_guard = self.telemetry_hub.suspend_for_warmup();

        self.realtime_safety_checks = false;
        self.transport.playing = true;
        self.transport.position = 0.0;
        self.transport.position_samples = 0;
        self.transport.bar_beat = 0.0;
        self.transport_beat_error = 0.0;
        self.transport_beat_q64 = 0;
        self.last_synced_transport_pos_bits = 0.0_f64.to_bits();

        let empty_rx = EmptyCommandReceiver;
        let mut executed = 0usize;
        for block_idx in 0..max_blocks {
            scratch.fill(0.0);
            self.process(scratch, None, &empty_rx);
            executed += 1;
            if executed >= min_blocks && block_is_fast(block_idx) {
                break;
            }
        }

        for node in self.nodes.iter_mut().flatten() {
            node.reset();
        }
        for delay_map in self.input_delays.iter_mut().flatten() {
            for delay in delay_map.values_mut().flatten() {
                delay.reset();
            }
        }
        for (_, val) in self.feedback_storage.drain() {
            val.recycle(&mut self.pool);
        }
        for (_, val) in self.track_feedback_buffers.drain() {
            val.recycle(&mut self.pool);
        }
        self.last_output_samples.fill(0.0);
        self.master_disconnect_fade_remaining = 0;
        self.unified_event_queue.clear();
        self.all_midi_scratch.clear();
        self.recorded_scratch.clear();
        self.deferred_midi_events.clear();
        self.active_port_crossfades.clear();
        self.pending_port_fade_ins.clear();
        self.active_master_crossfade_old_buf = None;
        self.topology_crossfade_pos = 0;
        self.topology_crossfade_subblock_pos = 0;
        self.topology_crossfade_total_samples = 0;
        self.node_silent_samples.fill(0);
        for entry in &mut self.node_bypass_entries {
            entry.rendered_once = false;
        }
        self.node_bypass_fades.fill(0.0);

        self.transport = saved_transport;
        self.transport_beat_error = saved_beat_error;
        self.transport_beat_q64 = saved_beat_q64;
        self.last_synced_transport_pos_bits = saved_synced_pos_bits;
        self.last_clock_beats = saved_clock_beats;
        self.last_clock_beats_q64 = saved_clock_beats_q64;
        self.last_synced_clock_bits = saved_synced_clock_bits;
        self.last_mtc_frames = saved_mtc_frames;
        self.last_mtc_frames_q64 = saved_mtc_frames_q64;
        self.last_synced_mtc_bits = saved_synced_mtc_bits;
        self.midi_clock_sample_cursor = saved_midi_clock_cursor;
        self.has_rendered_audio = saved_has_rendered_audio;
        self.last_process_duration_us = 0;
        self.last_process_frames = 0;
        self.auto_bypass_active = false;
        self.realtime_safety_checks = saved_rt;
        self.status_queue = saved_status_queue;
        self.ipc_status_queue = saved_ipc_status_queue;
        self.ipc_command_queue = saved_ipc_command_queue;
        self.undo_queue = saved_undo_queue;
        #[cfg(feature = "std")]
        {
            self.monitor_sender = saved_monitor_sender;
            self.midi_monitor = saved_midi_monitor;
        }
        self.telemetry_hub.restore_after_warmup(telemetry_guard);
        executed
    }
    /// Runs the complete audio processing cycle: command handling, DSP render, and buffer cleanup.
    pub fn process(
        &mut self,
        output: &mut [f32],
        input: Option<&[f32]>,
        cmd_receiver: &dyn CommandReceiver,
    ) {
        self.process_without_finish(output, input, cmd_receiver);
        self.process_finish(output);
    }

    /// Runs the full audio pipeline but defers the final buffer cleanup.
    ///
    /// After calling this, the caller can read intermediate node output
    /// buffers (e.g. for bounce-in-place). The caller **must** call
    /// [`Self::process_finish_only`] afterwards to recycle buffers.
    pub fn process_without_finish(
        &mut self,
        output: &mut [f32],
        input: Option<&[f32]>,
        cmd_receiver: &dyn CommandReceiver,
    ) {
        let _trace_seq = crate::cycle_trace::begin_cycle();
        crate::cycle_trace::mark(crate::cycle_trace::TracePoint::CallbackStart);
        #[cfg(any(feature = "std", target_arch = "wasm32"))]
        self.telemetry_hub.mark_block_start();

        self.all_midi_scratch.clear();
        output.fill(0.0);

        let mut rebuild = self.process_incoming_commands(cmd_receiver) || self.pending_rebuild;
        rebuild |= self.process_incoming_ipc_commands();
        self.pending_rebuild = false;
        crate::cycle_trace::mark(crate::cycle_trace::TracePoint::CmdDrainEnd);

        let frames = output.len() / self.hardware_channels.max(1);
        let sr_f32 = crate::fast_math::sample_rate_f32(self.sample_rate);
        let buffer_duration_us = ((frames as f32 * 1_000_000.0) / sr_f32).max(1.0) as u32;

        let effective_last_duration =
            if self.last_process_frames > 0 && self.last_process_frames != frames && frames > 0 {
                let scaled = (u64::from(self.last_process_duration_us) * frames as u64)
                    / self.last_process_frames as u64;
                scaled.min(u64::from(u32::MAX)) as u32
            } else {
                self.last_process_duration_us
            };

        let high_threshold_us = buffer_duration_us
            .saturating_mul(crate::constants::AUTO_BYPASS_THRESHOLD_PERCENT)
            / AUTO_BYPASS_PERCENT_DIVISOR;
        let low_threshold_us = buffer_duration_us
            .saturating_mul(crate::constants::AUTO_BYPASS_HYSTERESIS_PERCENT)
            / AUTO_BYPASS_PERCENT_DIVISOR;

        if !self.realtime_safety_checks {
            self.auto_bypass_active = false;
        } else if effective_last_duration > high_threshold_us {
            self.auto_bypass_active = true;
        } else if effective_last_duration < low_threshold_us {
            self.auto_bypass_active = false;
        }

        self.last_process_duration_us = effective_last_duration;
        self.last_process_frames = frames;

        self.ensure_allocations(frames, rebuild);
        crate::cycle_trace::mark(crate::cycle_trace::TracePoint::TopologySwapEnd);

        #[cfg(feature = "std")]
        let _guard = if self.realtime_safety_checks {
            Some(crate::safety::RealTimeGuard::new())
        } else {
            None
        };

        self.process_prepare_buffers(input);
        self.restore_deferred_midi_events();
        self.process_recorded_midi();
        self.process_midi_mappings();
        self.restore_ref_counts();
        self.unified_event_queue.sort();
        self.step_modulation_matrix_and_apply(frames, self.transport.bpm);
        crate::cycle_trace::mark(crate::cycle_trace::TracePoint::ModulationEnd);

        self.process_audio_blocks(output);
        crate::cycle_trace::mark(crate::cycle_trace::TracePoint::DspGraphEnd);
        crate::cycle_trace::mark(crate::cycle_trace::TracePoint::ParallelWaitEnd);
    }

    /// Completes the processing cycle started by [`Self::process_without_finish`].
    ///
    /// This performs voice management, feedback buffer copies, transport sync,
    /// output limiting, and buffer cleanup.
    pub fn process_finish_only(&mut self, output: &mut [f32]) {
        self.process_finish(output);
    }
}
