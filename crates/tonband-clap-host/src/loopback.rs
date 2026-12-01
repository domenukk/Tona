//! Deterministic cross-process loopback DSP engine for binary SHM v2 E2E testing,
//! crash injection (`--test-crash-after`), and hang injection (`--test-hang-after`).

use std::{collections::BTreeMap, sync::atomic::Ordering, thread, time::Duration};

use audio_engine::modules::plugin_host_common::{
    DEFAULT_AUDIO_RATE_MOD_STRIDE, MAX_MOD_SLOTS, MAX_PLANAR_CHANNELS, PluginControlStatus,
    PluginFormat, PluginParamDescriptor, PluginScanEnvelope, PluginShmDaemonView, ScannedParamInfo,
    ScannedPluginMetadata, ShmMidiEvent, ShmParamEcho, ShmParamEvent,
};

/// Canonical test plugin spec recognized by `--scan` and `--test-loopback`.
pub const LOOPBACK_PLUGIN_SPEC: &str = "tona-loopback-test";
const LOOPBACK_PLUGIN_SPEC_SUFFIX: &str = ".loopback";

/// Loopback parameter IDs.
pub const LOOPBACK_PARAM_GAIN: u32 = 0;
pub const LOOPBACK_PARAM_LATENCY: u32 = 1;
pub const LOOPBACK_PARAM_CUTOFF: u32 = 2;
pub const LOOPBACK_PARAM_AUX_GAIN: u32 = 3;

const DEFAULT_GAIN: f64 = 1.0;
const DEFAULT_LATENCY: f64 = 0.0;
const DEFAULT_CUTOFF: f64 = 1_000.0;
const DEFAULT_AUX_GAIN: f64 = 0.5;
const MAX_LOOPBACK_LATENCY: f64 = 8_192.0;
const MIDI_TRANSPOSE_SEMITONES: u8 = 12;
const MIDI_NOTE_MAX: u8 = 127;
const MIDI_STATUS_NOTE_OFF: u8 = 0x80;
const MIDI_STATUS_NOTE_ON: u8 = 0x90;
const LOOPBACK_STATE_MAGIC: [u8; 4] = *b"VBLP";
const LOOPBACK_CRASH_EXIT_CODE: i32 = 139;
const LOOPBACK_HANG_SLEEP: Duration = Duration::from_millis(25);
const DEFAULT_GUI_WIDTH: u32 = 640;
const DEFAULT_GUI_HEIGHT: u32 = 480;

/// Returns `true` when `spec` refers to the deterministic loopback self-test plugin.
#[must_use]
pub fn is_loopback_spec(spec: &str) -> bool {
    let trimmed = spec.trim();
    if trimmed == LOOPBACK_PLUGIN_SPEC || trimmed.ends_with(LOOPBACK_PLUGIN_SPEC_SUFFIX) {
        return true;
    }
    std::path::Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            name == LOOPBACK_PLUGIN_SPEC || name.ends_with(LOOPBACK_PLUGIN_SPEC_SUFFIX)
        })
}

/// Fault-injection mode for deterministic cross-process crash/hang E2E tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LoopbackFaultConfig {
    /// Exit abruptly with signal-style code 139 right after completing `N` audio blocks.
    pub crash_after_blocks: Option<u64>,
    /// Stop responding on audio block `N + 1` forever (until SIGKILL by async reaper).
    pub hang_after_blocks: Option<u64>,
}

/// Action returned after running one audio block on [`LoopbackEngine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopbackBlockAction {
    /// Publish response counter and wake DAW normally.
    Respond,
    /// Publish response counter, wake DAW, then abruptly terminate to simulate post-block crash.
    RespondThenCrash,
    /// Wedged plugin simulation: never publish response counter, sleep indefinitely.
    HangForever,
}

/// Pre-allocated deterministic DSP engine speaking full binary SHM v2 protocol.
#[derive(Debug)]
pub struct LoopbackEngine {
    params: BTreeMap<u32, f64>,
    saved_blob: Vec<u8>,
    params_dirty_since_load: bool,
    latency_samples: u32,
    tail_samples: u32,
    blocks_processed: u64,
    faults: LoopbackFaultConfig,
    param_scratch: Vec<ShmParamEvent>,
    midi_scratch: Vec<ShmMidiEvent>,
}

impl LoopbackEngine {
    /// Creates a pre-allocated loopback engine with default parameters and fault config.
    #[must_use]
    pub fn new(faults: LoopbackFaultConfig) -> Self {
        let mut params = BTreeMap::new();
        params.insert(LOOPBACK_PARAM_GAIN, DEFAULT_GAIN);
        params.insert(LOOPBACK_PARAM_LATENCY, DEFAULT_LATENCY);
        params.insert(LOOPBACK_PARAM_CUTOFF, DEFAULT_CUTOFF);
        params.insert(LOOPBACK_PARAM_AUX_GAIN, DEFAULT_AUX_GAIN);
        Self {
            params,
            saved_blob: Vec::new(),
            params_dirty_since_load: true,
            latency_samples: 0,
            tail_samples: 0,
            blocks_processed: 0,
            faults,
            param_scratch: Vec::with_capacity(
                audio_engine::modules::plugin_host_common::PARAM_IN_RING_CAPACITY,
            ),
            midi_scratch: Vec::with_capacity(
                audio_engine::modules::plugin_host_common::MIDI_IN_RING_CAPACITY,
            ),
        }
    }

    /// Standard parameter catalog exposed by the loopback engine.
    #[must_use]
    pub fn parameter_descriptors() -> Vec<PluginParamDescriptor> {
        vec![
            PluginParamDescriptor::new(LOOPBACK_PARAM_GAIN, "gain", 0.0, 2.0, DEFAULT_GAIN),
            PluginParamDescriptor::new(
                LOOPBACK_PARAM_LATENCY,
                "latency_samples",
                0.0,
                MAX_LOOPBACK_LATENCY,
                DEFAULT_LATENCY,
            ),
            PluginParamDescriptor::new(
                LOOPBACK_PARAM_CUTOFF,
                "cutoff",
                20.0,
                20_000.0,
                DEFAULT_CUTOFF,
            ),
            PluginParamDescriptor::new(
                LOOPBACK_PARAM_AUX_GAIN,
                "aux_gain",
                0.0,
                2.0,
                DEFAULT_AUX_GAIN,
            ),
        ]
    }

    #[must_use]
    pub const fn latency_samples(&self) -> u32 {
        self.latency_samples
    }

    #[must_use]
    pub const fn tail_samples(&self) -> u32 {
        self.tail_samples
    }

    /// Processes one planar SHM audio block with zero heap allocations.
    #[must_use]
    pub fn process_shm_block(&mut self, view: &mut PluginShmDaemonView<'_>) -> LoopbackBlockAction {
        let next_block = self.blocks_processed.saturating_add(1);
        if self
            .faults
            .hang_after_blocks
            .is_some_and(|limit| next_block > limit)
        {
            return LoopbackBlockAction::HangForever;
        }
        self.blocks_processed = next_block;

        let header = view.header();
        let frames =
            (header.block_size.load(Ordering::Acquire) as usize).min(view.layout().max_frames);
        let num_in =
            (header.num_in_channels.load(Ordering::Acquire) as usize).min(MAX_PLANAR_CHANNELS);
        let num_out =
            (header.num_out_channels.load(Ordering::Acquire) as usize).min(MAX_PLANAR_CHANNELS);
        let aux_buses = header.aux_out_buses.load(Ordering::Acquire) as usize;
        let mod_slot_count =
            (header.mod_slot_count.load(Ordering::Acquire) as usize).min(MAX_MOD_SLOTS);
        let mod_stride = (header.mod_stride.load(Ordering::Acquire) as usize)
            .max(1)
            .min(DEFAULT_AUDIO_RATE_MOD_STRIDE as usize * 64);

        self.drain_and_echo_params(view);
        self.forward_midi_events(view);

        let base_gain = self
            .params
            .get(&LOOPBACK_PARAM_GAIN)
            .copied()
            .unwrap_or(DEFAULT_GAIN) as f32;
        let aux_gain = self
            .params
            .get(&LOOPBACK_PARAM_AUX_GAIN)
            .copied()
            .unwrap_or(DEFAULT_AUX_GAIN) as f32;

        let gain_mod_slot = (0..mod_slot_count).find(|&slot| {
            view.header().mod_slot_param_ids[slot].load(Ordering::Acquire) == LOOPBACK_PARAM_GAIN
        });

        let main_out_ch = if aux_buses > 0 {
            num_out / (1 + aux_buses)
        } else {
            num_out
        }
        .max(1)
        .min(num_out);

        for ch in 0..main_out_ch {
            for f in 0..frames {
                let in_sample = if ch < num_in {
                    view.audio_in_channel(ch, frames)
                        .and_then(|s| s.get(f))
                        .copied()
                        .unwrap_or(0.0)
                } else {
                    0.0
                };
                let effective_gain = if let Some(slot) = gain_mod_slot {
                    let mod_idx = (f / mod_stride) * mod_stride;
                    view.mod_slot(slot, frames)
                        .and_then(|m| m.get(mod_idx))
                        .copied()
                        .unwrap_or(base_gain)
                } else {
                    base_gain
                };
                if let Some(dst) = view.audio_out_channel_mut(ch, frames)
                    && let Some(out_slot) = dst.get_mut(f)
                {
                    *out_slot = in_sample * effective_gain;
                }
            }
        }

        for bus_idx in 0..aux_buses {
            let bus_scale = aux_gain / ((bus_idx + 1) as f32);
            for ch in 0..main_out_ch {
                let out_ch = main_out_ch + bus_idx * main_out_ch + ch;
                if out_ch >= num_out {
                    break;
                }
                for f in 0..frames {
                    let in_sample = if ch < num_in {
                        view.audio_in_channel(ch, frames)
                            .and_then(|s| s.get(f))
                            .copied()
                            .unwrap_or(0.0)
                    } else {
                        0.0
                    };
                    if let Some(dst) = view.audio_out_channel_mut(out_ch, frames)
                        && let Some(out_slot) = dst.get_mut(f)
                    {
                        *out_slot = in_sample * bus_scale;
                    }
                }
            }
        }

        let header = view.header();
        header
            .latency_samples
            .store(self.latency_samples, Ordering::Release);
        header
            .tail_samples
            .store(self.tail_samples, Ordering::Release);

        if self
            .faults
            .crash_after_blocks
            .is_some_and(|limit| self.blocks_processed >= limit)
        {
            LoopbackBlockAction::RespondThenCrash
        } else {
            LoopbackBlockAction::Respond
        }
    }

    fn drain_and_echo_params(&mut self, view: &PluginShmDaemonView<'_>) {
        self.param_scratch.clear();
        let mut param_rx = view.param_in_consumer();
        while let Some(ev) = param_rx.try_pop() {
            if self.param_scratch.len() < self.param_scratch.capacity() {
                self.param_scratch.push(ev);
            }
        }

        if self.param_scratch.is_empty() {
            return;
        }
        let mut echo_tx = view.param_echo_producer();
        for &ev in &self.param_scratch {
            self.params.insert(ev.param_id, ev.value);
            self.params_dirty_since_load = true;
            if ev.param_id == LOOPBACK_PARAM_LATENCY {
                let clamped = ev.value.clamp(0.0, MAX_LOOPBACK_LATENCY);
                self.latency_samples = clamped as u32;
            }
            let echo = ShmParamEcho {
                param_id: ev.param_id,
                flags: 0,
                value: ev.value,
            };
            if echo_tx.try_push(echo).is_err() {
                break;
            }
        }
        view.header().state_dirty.store(1, Ordering::Release);
    }

    fn forward_midi_events(&mut self, view: &PluginShmDaemonView<'_>) {
        self.midi_scratch.clear();
        let mut midi_rx = view.midi_in_consumer();
        while let Some(ev) = midi_rx.try_pop() {
            if self.midi_scratch.len() < self.midi_scratch.capacity() {
                self.midi_scratch.push(ev);
            }
        }
        if self.midi_scratch.is_empty() {
            return;
        }
        let mut midi_tx = view.midi_out_producer();
        for &(mut ev) in &self.midi_scratch {
            let cmd = ev.status & 0xF0;
            if cmd == MIDI_STATUS_NOTE_ON || cmd == MIDI_STATUS_NOTE_OFF {
                ev.data1 = ev
                    .data1
                    .saturating_add(MIDI_TRANSPOSE_SEMITONES)
                    .min(MIDI_NOTE_MAX);
            }
            if midi_tx.try_push(ev).is_err() {
                break;
            }
        }
    }

    /// Serializes current loopback state into raw bytes for `PluginControlRequest::SaveState`.
    #[must_use]
    pub fn save_state(&self) -> Vec<u8> {
        if !self.params_dirty_since_load && !self.saved_blob.is_empty() {
            return self.saved_blob.clone();
        }
        let mut out = Vec::with_capacity(8 + self.params.len() * 12);
        out.extend_from_slice(&LOOPBACK_STATE_MAGIC);
        out.extend_from_slice(&(self.params.len() as u32).to_le_bytes());
        for (&id, &val) in &self.params {
            out.extend_from_slice(&id.to_le_bytes());
            out.extend_from_slice(&val.to_le_bytes());
        }
        out
    }

    /// Restores either structured loopback parameter state or an opaque preset blob.
    #[must_use]
    pub fn load_state(&mut self, data: &[u8]) -> PluginControlStatus {
        self.saved_blob.clear();
        self.saved_blob.extend_from_slice(data);
        self.params_dirty_since_load = false;

        if data.len() >= 8 && data[..4] == LOOPBACK_STATE_MAGIC {
            let count = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
            let expected_len = 8 + count.saturating_mul(12);
            if data.len() == expected_len {
                let mut cursor = 8;
                for _ in 0..count {
                    let id = u32::from_le_bytes([
                        data[cursor],
                        data[cursor + 1],
                        data[cursor + 2],
                        data[cursor + 3],
                    ]);
                    let val = f64::from_le_bytes([
                        data[cursor + 4],
                        data[cursor + 5],
                        data[cursor + 6],
                        data[cursor + 7],
                        data[cursor + 8],
                        data[cursor + 9],
                        data[cursor + 10],
                        data[cursor + 11],
                    ]);
                    cursor += 12;
                    self.params.insert(id, val);
                    if id == LOOPBACK_PARAM_LATENCY {
                        self.latency_samples = val.clamp(0.0, MAX_LOOPBACK_LATENCY) as u32;
                    }
                }
            }
        }
        PluginControlStatus::Ok
    }

    /// Updates GUI dimensions in SHM header for `PluginControlRequest::ShowGui`.
    pub fn handle_show_gui(view: &PluginShmDaemonView<'_>) -> PluginControlStatus {
        let h = view.header();
        let w = h.gui_width.load(Ordering::Acquire);
        let ht = h.gui_height.load(Ordering::Acquire);
        if w == 0 {
            h.gui_width.store(DEFAULT_GUI_WIDTH, Ordering::Release);
        }
        if ht == 0 {
            h.gui_height.store(DEFAULT_GUI_HEIGHT, Ordering::Release);
        }
        PluginControlStatus::Ok
    }

    /// Terminates the process abruptly to simulate an OS plugin crash.
    pub fn trigger_simulated_crash() -> ! {
        std::process::exit(LOOPBACK_CRASH_EXIT_CODE);
    }

    /// Sleeps indefinitely to simulate a wedged third-party plugin audio thread.
    pub fn hang_until_killed() -> ! {
        loop {
            thread::sleep(LOOPBACK_HANG_SLEEP);
        }
    }
}

/// Builds a deterministic [`PluginScanEnvelope`] for `--scan` on `tona-loopback-test`.
#[must_use]
pub fn build_loopback_scan_envelope(format: PluginFormat, path: &str) -> PluginScanEnvelope {
    let params = LoopbackEngine::parameter_descriptors()
        .into_iter()
        .map(|d| ScannedParamInfo {
            id: d.id,
            name: d.name,
            module: "Loopback".to_string(),
            min: d.min,
            max: d.max,
            default_value: d.default_value,
            step_count: 0,
            automatable: true,
        })
        .collect();
    PluginScanEnvelope {
        data: ScannedPluginMetadata {
            format,
            id: format!("dev.tona.tonband.loopback.{}", format.as_cli_str()),
            name: format!("Tona {} Loopback", format.as_cli_str().to_uppercase()),
            vendor: "Tona".to_string(),
            version: "0.1.0".to_string(),
            category: "Instrument|Fx".to_string(),
            path: path.to_string(),
            audio_inputs: 2,
            audio_outputs: 2,
            aux_out_buses: 4,
            sidechain_inputs: 2,
            has_midi_input: true,
            has_midi_output: true,
            has_gui: true,
            latency_samples: 0,
            parameters: params,
            errors: Vec::new(),
            warnings: Vec::new(),
        },
        errors: Vec::new(),
        warnings: Vec::new(),
    }
}
