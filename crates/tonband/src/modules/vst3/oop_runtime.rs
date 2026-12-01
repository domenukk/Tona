//! Shared zero-allocation real-time audio/MIDI/parameter/status runtime helpers for
//! out-of-process plugin nodes (`ClapNode`, `SandboxedVst3Node`, and `AuNode`).

use std::collections::VecDeque;

use crate::{
    data_model::arranger::{ParameterId, StandardParameter},
    events::{MidiBuffer, TimedMidiEvent},
    graph::{AudioBuffer, NodeId},
    modules::plugin_host_common as phc,
    status::StatusUpdate,
};

const INITIAL_CLAP_MIDI_CAP: usize = 64;
const INITIAL_CLAP_PARAM_CAP: usize = 32;
const INITIAL_ECHO_CAP: usize = 64;
const MAX_STACK_PARAM_NAME_LEN: usize = 64;
const MIDI_PORT_DEFAULT: u8 = 0;

/// Error returned by [`OopHostPresence::try_recv`] when no legacy RPC messages are queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OopHostPresenceEmpty;

/// Lightweight zero-sized marker indicating that an out-of-process plugin host is active.
///
/// Preserves source compatibility for callers checking `node.rpc_tx.is_some()` or draining
/// `node.rpc_rx` while all actual transport runs lock-free through [`phc::OutOfProcessPluginHost`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OopHostPresence;

impl OopHostPresence {
    /// Always reports empty because binary IPC v2 delivers replies directly via SHM + `KernelEventPair`.
    ///
    /// # Errors
    ///
    /// Always returns [`OopHostPresenceEmpty`].
    pub const fn try_recv(&self) -> Result<(), OopHostPresenceEmpty> {
        Err(OopHostPresenceEmpty)
    }
}

/// Pre-allocated real-time scratch storage shared across `ClapNode`, `SandboxedVst3Node`, and `AuNode`.
#[derive(Debug)]
pub struct OopAudioScratch {
    pub planar_in: Vec<Vec<f32>>,
    pub planar_out: Vec<Vec<f32>>,
    pub mod_mono_buf: Vec<f32>,
    pub param_events_buf: Vec<phc::ShmParamEvent>,
    pub midi_in_buf: Vec<phc::ShmMidiEvent>,
    pub param_echo_buf: Vec<phc::ShmParamEcho>,
    pub midi_out_buf: Vec<phc::ShmMidiEvent>,
    pub pending_midi_out: Vec<TimedMidiEvent>,
    pub pending_param_echoes: VecDeque<phc::ShmParamEcho>,
}

impl OopAudioScratch {
    #[must_use]
    pub const fn new_headless() -> Self {
        Self {
            planar_in: Vec::new(),
            planar_out: Vec::new(),
            mod_mono_buf: Vec::new(),
            param_events_buf: Vec::new(),
            midi_in_buf: Vec::new(),
            param_echo_buf: Vec::new(),
            midi_out_buf: Vec::new(),
            pending_midi_out: Vec::new(),
            pending_param_echoes: VecDeque::new(),
        }
    }

    #[must_use]
    pub fn new_for_host(in_channels: usize, out_channels: usize, max_frames: usize) -> Self {
        let mut scratch = Self::new_headless();
        scratch.ensure_capacity(in_channels, out_channels, max_frames);
        scratch
    }

    pub fn ensure_capacity(&mut self, in_channels: usize, out_channels: usize, max_frames: usize) {
        let frames = max_frames.clamp(1, phc::MAX_PLANAR_FRAMES);
        let in_ch = in_channels.clamp(1, phc::MAX_PLANAR_CHANNELS);
        let out_ch = out_channels.clamp(1, phc::MAX_PLANAR_CHANNELS);

        if self.planar_in.len() < in_ch {
            self.planar_in.resize_with(in_ch, || vec![0.0_f32; frames]);
        }
        for buf in &mut self.planar_in {
            if buf.len() < frames {
                buf.resize(frames, 0.0_f32);
            }
        }

        if self.planar_out.len() < out_ch {
            self.planar_out
                .resize_with(out_ch, || vec![0.0_f32; frames]);
        }
        for buf in &mut self.planar_out {
            if buf.len() < frames {
                buf.resize(frames, 0.0_f32);
            }
        }

        if self.mod_mono_buf.len() < frames {
            self.mod_mono_buf.resize(frames, 0.0_f32);
        }
        if self.param_events_buf.capacity() < phc::PARAM_IN_RING_CAPACITY {
            self.param_events_buf
                .reserve(phc::PARAM_IN_RING_CAPACITY - self.param_events_buf.len());
        }
        if self.midi_in_buf.capacity() < phc::MIDI_IN_RING_CAPACITY {
            self.midi_in_buf
                .reserve(phc::MIDI_IN_RING_CAPACITY - self.midi_in_buf.len());
        }
        if self.param_echo_buf.len() < INITIAL_ECHO_CAP {
            self.param_echo_buf
                .resize(INITIAL_ECHO_CAP, phc::ShmParamEcho::default());
        }
        if self.midi_out_buf.len() < INITIAL_CLAP_MIDI_CAP {
            self.midi_out_buf
                .resize(INITIAL_CLAP_MIDI_CAP, phc::ShmMidiEvent::default());
        }
        if self.pending_midi_out.capacity() < INITIAL_CLAP_MIDI_CAP {
            self.pending_midi_out
                .reserve(INITIAL_CLAP_MIDI_CAP - self.pending_midi_out.len());
        }
        if self.pending_param_echoes.capacity() < INITIAL_ECHO_CAP {
            self.pending_param_echoes
                .reserve(INITIAL_ECHO_CAP - self.pending_param_echoes.len());
        }
    }

    pub fn deinterleave_audio_in(
        &mut self,
        audio_in: Option<&AudioBuffer>,
        frames: usize,
        channels: usize,
    ) {
        let ch_count = channels.min(self.planar_in.len());
        match audio_in {
            Some(buf) if !buf.is_silent() => {
                let raw = buf.as_raw();
                let src_ch = buf.channels().max(1);
                let gain = buf.gain();
                let apply_gain = (gain - 1.0).abs() >= f32::EPSILON;
                for (ch, planar_buf) in self.planar_in.iter_mut().enumerate().take(ch_count) {
                    let dst = &mut planar_buf[..frames];
                    if ch < src_ch {
                        for (f, sample) in dst.iter_mut().enumerate() {
                            let idx = f * src_ch + ch;
                            let val = raw.get(idx).copied().unwrap_or(0.0);
                            *sample = if apply_gain { val * gain } else { val };
                        }
                    } else {
                        dst.fill(0.0);
                    }
                }
            }
            _ => {
                for buf in self.planar_in.iter_mut().take(ch_count) {
                    buf[..frames].fill(0.0);
                }
            }
        }
    }

    pub fn extract_mod_mono(&mut self, mod_in: &AudioBuffer, frames: usize) {
        let dst = &mut self.mod_mono_buf[..frames];
        if mod_in.is_silent() {
            dst.fill(0.0);
            return;
        }
        let raw = mod_in.as_raw();
        let src_ch = mod_in.channels().max(1);
        let gain = mod_in.gain();
        let apply_gain = (gain - 1.0).abs() >= f32::EPSILON;
        for (f, sample) in dst.iter_mut().enumerate() {
            let val = raw.get(f * src_ch).copied().unwrap_or(0.0);
            *sample = if apply_gain { val * gain } else { val };
        }
    }

    pub fn interleave_planar_out_into(
        &self,
        start_channel: usize,
        channels: usize,
        frames: usize,
        dest: &mut AudioBuffer,
    ) {
        let dst_ch = dest.channels().max(1);
        let raw = dest.as_raw_mut();
        let copy_ch = channels.min(dst_ch);
        for f in 0..frames {
            for ch in 0..copy_ch {
                let src_idx = start_channel + ch;
                let sample = self
                    .planar_out
                    .get(src_idx)
                    .and_then(|plane| plane.get(f))
                    .copied()
                    .unwrap_or(0.0);
                let out_idx = f * dst_ch + ch;
                if let Some(slot) = raw.get_mut(out_idx) {
                    *slot = if sample.is_finite() { sample } else { 0.0 };
                }
            }
        }
    }

    pub fn push_param_echo(&mut self, echo: phc::ShmParamEcho) {
        if self.pending_param_echoes.capacity() == 0 {
            return;
        }
        if self.pending_param_echoes.len() >= self.pending_param_echoes.capacity() {
            let popped = self.pending_param_echoes.pop_front();
            if popped.is_none() {
                return;
            }
        }
        self.pending_param_echoes.push_back(echo);
    }

    pub fn push_midi_out(&mut self, event: TimedMidiEvent) {
        if self.pending_midi_out.len() < self.pending_midi_out.capacity() {
            self.pending_midi_out.push(event);
        }
    }

    #[must_use]
    pub fn take_midi_output(&mut self) -> Option<Vec<TimedMidiEvent>> {
        if self.pending_midi_out.is_empty() {
            return None;
        }
        let mut out = Vec::with_capacity(self.pending_midi_out.len());
        out.extend_from_slice(&self.pending_midi_out);
        self.pending_midi_out.clear();
        Some(out)
    }
}

/// Opens a secondary shared-memory mapping so `poll_status_impl` can drain GUI parameter
/// echoes directly from `param_echo_ring` even while audio processing is stopped.
#[must_use]
pub fn open_host_echo_shm(host: &phc::OutOfProcessPluginHost) -> Option<crate::shm::ShmRingBuffer> {
    match crate::shm::ShmRingBuffer::open(host.shm_name(), host.layout().total_size) {
        Ok(shm) => Some(shm),
        Err(err) => {
            crate::logging::warn!(
                "Failed to open secondary SHM view '{}' for stopped param echo polling: {err}",
                host.shm_name()
            );
            None
        }
    }
}

/// Queries initial plugin parameter descriptors via binary control RPC, falling back to
/// standard descriptors if the plugin reports none or fails to answer.
#[must_use]
pub fn query_initial_param_descriptors(
    host: &phc::OutOfProcessPluginHost,
    label: &str,
) -> Vec<phc::PluginParamDescriptor> {
    match host.query_params(phc::DEFAULT_CONTROL_RPC_TIMEOUT) {
        Ok(descs) if !descs.is_empty() => descs,
        Ok(_) => {
            crate::logging::debug!("{label}: plugin reported 0 parameters; using default fallback");
            phc::default_mock_plugin_descriptors()
        }
        Err(err) => {
            crate::logging::warn!(
                "{label}: failed to query daemon parameters ({err}); using fallback descriptors"
            );
            phc::default_mock_plugin_descriptors()
        }
    }
}

/// Converts a plugin parameter ID to an engine [`ParameterId`] using discovered descriptors.
#[must_use]
pub fn param_id_to_engine_parameter_id(
    descriptors: &[phc::PluginParamDescriptor],
    param_id: u32,
) -> ParameterId {
    if let Some(desc) = descriptors.iter().find(|d| d.id == param_id) {
        let lower = desc.normalized_name();
        match lower.as_str() {
            "gain" => return ParameterId::Standard(StandardParameter::Gain),
            "pan" => return ParameterId::Standard(StandardParameter::Pan),
            "pitch" => return ParameterId::Standard(StandardParameter::Pitch),
            "cutoff" => return ParameterId::Standard(StandardParameter::Cutoff),
            "resonance" => return ParameterId::Standard(StandardParameter::Resonance),
            "bpm" => return ParameterId::Standard(StandardParameter::Bpm),
            _ if !lower.is_empty() => {
                return ParameterId::Custom(alloc::borrow::Cow::Owned(lower));
            }
            _ => {}
        }
    }
    ParameterId::Custom(alloc::borrow::Cow::Owned(format!("p{param_id}")))
}

/// Drains `param_echo_ring` from SHM while audio is stopped, updating `current_param_values`
/// and queuing echoes for [`poll_oop_status`].
pub fn drain_stopped_param_echoes(
    host: &phc::OutOfProcessPluginHost,
    mmap: Option<&crate::shm::ShmRingBuffer>,
    scratch: &mut OopAudioScratch,
    current_param_values: &mut hashbrown::HashMap<u32, f32>,
) {
    if host.is_bypassed() {
        return;
    }
    let Some(shm) = mmap else {
        return;
    };
    let view = match phc::PluginShmHostView::attach(shm, host.layout()) {
        Ok(v) => v,
        Err(err) => {
            crate::logging::debug!("poll_status: SHM view attach failed: {err}");
            return;
        }
    };
    let mut rx = view.param_echo_consumer();
    while let Some(echo) = rx.try_pop() {
        current_param_values.insert(echo.param_id, echo.value as f32);
        scratch.push_param_echo(echo);
    }
}

/// Polls crash/hang failure diagnostics and bi-directional `param_echo_ring` updates.
///
/// Returns `(status_update, host_failed)` where `host_failed == true` signals the caller
/// to clear cached latency/tail and presence markers.
#[must_use]
pub fn poll_oop_status(
    host: Option<&phc::OutOfProcessPluginHost>,
    mmap: Option<&crate::shm::ShmRingBuffer>,
    scratch: &mut OopAudioScratch,
    current_param_values: &mut hashbrown::HashMap<u32, f32>,
    descriptors: &[phc::PluginParamDescriptor],
    plugin_path: &str,
    last_node_id: NodeId,
) -> (Option<StatusUpdate>, bool) {
    if let Some(active_host) = host {
        if let Some(reason) = active_host.take_crash_or_hang_event() {
            let msg = format!(
                "{} plugin host failure ({}): {reason}",
                active_host.format(),
                plugin_path
            );
            return (Some(StatusUpdate::RuntimeError(msg)), true);
        }
        drain_stopped_param_echoes(active_host, mmap, scratch, current_param_values);
    }
    if let Some(echo) = scratch.pending_param_echoes.pop_front() {
        let param_id = param_id_to_engine_parameter_id(descriptors, echo.param_id);
        return (
            Some(StatusUpdate::ParameterUpdate {
                node_id: last_node_id,
                param_id,
                value: echo.value as f32,
            }),
            false,
        );
    }
    (None, false)
}

/// Converts pending parameter values and MIDI events into pre-allocated SHM event buffers
/// without losing vector capacity (`clear()`, never `std::mem::take`).
pub fn stage_oop_events(
    scratch: &mut OopAudioScratch,
    pending_param_values: &mut Vec<(u32, f64)>,
    pending_midi: &mut Vec<TimedMidiEvent>,
    port_midi: Option<&MidiBuffer>,
    has_audio_in: bool,
    fallback: &mut phc::HeadlessPluginFallback,
) {
    scratch.param_events_buf.clear();
    let param_cap = scratch.param_events_buf.capacity();
    for &(param_id, value) in pending_param_values.iter().take(param_cap) {
        scratch.param_events_buf.push(phc::ShmParamEvent {
            param_id,
            sample_offset: 0,
            value,
        });
    }
    pending_param_values.clear();

    if !has_audio_in {
        fallback.update_midi(pending_midi);
        if let Some(m) = port_midi {
            fallback.update_midi(m.as_vec());
        }
    }

    scratch.midi_in_buf.clear();
    let midi_cap = scratch.midi_in_buf.capacity();
    for ev in pending_midi.iter().take(midi_cap) {
        scratch
            .midi_in_buf
            .push(phc::ShmMidiEvent::from_timed_midi_event(
                ev,
                MIDI_PORT_DEFAULT,
            ));
    }
    pending_midi.clear();

    if let Some(m) = port_midi {
        let rem = midi_cap.saturating_sub(scratch.midi_in_buf.len());
        for ev in m.as_vec().iter().take(rem) {
            scratch
                .midi_in_buf
                .push(phc::ShmMidiEvent::from_timed_midi_event(
                    ev,
                    MIDI_PORT_DEFAULT,
                ));
        }
    }
}

/// Parameters for one zero-allocation planar SHM audio block execution.
#[derive(Debug, Clone, Copy)]
pub struct OopBlockExecParams<'a> {
    pub frames: usize,
    pub sample_rate: f32,
    pub num_in: usize,
    pub num_out: usize,
    pub mod_param_ids: &'a [u32],
    pub transport: phc::ShmTransport,
}

/// Runs one zero-allocation binary SHM audio block via [`phc::OutOfProcessPluginHost`] using
/// stack-allocated slice pointer arrays.
#[must_use]
pub fn run_oop_audio_block(
    host: &phc::OutOfProcessPluginHost,
    scratch: &mut OopAudioScratch,
    params: OopBlockExecParams<'_>,
    current_param_values: &mut hashbrown::HashMap<u32, f32>,
) -> phc::AudioBlockResult {
    let safe_in = params
        .num_in
        .min(scratch.planar_in.len())
        .min(phc::MAX_PLANAR_CHANNELS);
    let safe_out = params
        .num_out
        .min(scratch.planar_out.len())
        .min(phc::MAX_PLANAR_CHANNELS);
    let safe_frames = params.frames.min(host.layout().max_frames);

    let mut in_refs: [&[f32]; phc::MAX_PLANAR_CHANNELS] = [&[]; phc::MAX_PLANAR_CHANNELS];
    for (ch, slot) in in_refs.iter_mut().take(safe_in).enumerate() {
        *slot = &scratch.planar_in[ch][..safe_frames];
    }

    let mut out_refs: [&mut [f32]; phc::MAX_PLANAR_CHANNELS] =
        core::array::from_fn(|_| &mut [][..]);
    for (slot, plane) in out_refs
        .iter_mut()
        .zip(scratch.planar_out.iter_mut().take(safe_out))
    {
        *slot = &mut plane[..safe_frames];
    }

    let mod_count = params.mod_param_ids.len().min(phc::MAX_MOD_SLOTS);
    let mut mod_slots_arr: [(u32, &[f32]); phc::MAX_MOD_SLOTS] = [(0, &[]); phc::MAX_MOD_SLOTS];
    if mod_count > 0 && scratch.mod_mono_buf.len() >= safe_frames {
        let mod_slice = &scratch.mod_mono_buf[..safe_frames];
        for (idx, &pid) in params.mod_param_ids.iter().take(mod_count).enumerate() {
            mod_slots_arr[idx] = (pid, mod_slice);
        }
    }

    let input = phc::AudioBlockInput {
        frames: safe_frames,
        sample_rate: params.sample_rate,
        inputs: &in_refs[..safe_in],
        param_events: &scratch.param_events_buf,
        midi_events: &scratch.midi_in_buf,
        mod_slots: if scratch.mod_mono_buf.len() >= safe_frames {
            &mod_slots_arr[..mod_count]
        } else {
            &[]
        },
        mod_stride: phc::DEFAULT_AUDIO_RATE_MOD_STRIDE,
        transport: params.transport,
    };
    let mut output = phc::AudioBlockOutput {
        outputs: &mut out_refs[..safe_out],
        param_echoes: &mut scratch.param_echo_buf,
        midi_out: &mut scratch.midi_out_buf,
    };

    let res = host.process_audio_block(&input, &mut output);

    for idx in 0..res.param_echo_count {
        let echo = scratch.param_echo_buf[idx];
        current_param_values.insert(echo.param_id, echo.value as f32);
        scratch.push_param_echo(echo);
    }
    for idx in 0..res.midi_out_count {
        if let Some(timed) = scratch.midi_out_buf[idx].to_timed_midi_event() {
            scratch.push_midi_out(timed);
        }
    }

    res
}

/// Resolves a numeric parameter ID without heap allocation against a node's parameter map.
#[must_use]
pub fn resolve_plugin_param_id_zero_alloc(
    name_to_id: &hashbrown::HashMap<String, u32>,
    id: u32,
) -> u32 {
    if name_to_id.is_empty() || name_to_id.values().any(|&v| v == id) {
        return id;
    }
    if let Some(canon) = phc::canonical_plugin_param_name_for_id(id)
        && let Some(&mapped) = name_to_id.get(canon)
    {
        return mapped;
    }
    id
}

/// Resolves a parameter name string without heap allocation on the RT thread when ASCII `<= 64` B.
#[must_use]
pub fn resolve_plugin_param_name_zero_alloc(
    name_to_id: &hashbrown::HashMap<String, u32>,
    name: &str,
) -> Option<u32> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let digits = trimmed
        .strip_prefix("param_")
        .or_else(|| trimmed.strip_prefix('p'))
        .unwrap_or(trimmed);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        let mut parsed: Option<u32> = Some(0);
        for b in digits.bytes() {
            parsed = parsed
                .and_then(|acc| acc.checked_mul(10))
                .and_then(|acc| acc.checked_add(u32::from(b - b'0')));
        }
        if let Some(id) = parsed {
            if name_to_id.is_empty() || name_to_id.values().any(|&v| v == id) {
                return Some(id);
            }
            if let Some(canon) = phc::canonical_plugin_param_name_for_id(id)
                && let Some(&mapped) = name_to_id.get(canon)
            {
                return Some(mapped);
            }
            return Some(id);
        }
    }
    if let Some(&id) = name_to_id.get(trimmed) {
        return Some(id);
    }
    if trimmed.len() <= MAX_STACK_PARAM_NAME_LEN && trimmed.is_ascii() {
        let mut lower_buf = [0u8; MAX_STACK_PARAM_NAME_LEN];
        for (dst, src) in lower_buf.iter_mut().zip(trimmed.bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        match core::str::from_utf8(&lower_buf[..trimmed.len()]) {
            Ok(lower_str) => {
                if let Some(&id) = name_to_id.get(lower_str) {
                    return Some(id);
                }
                let canon = match lower_str {
                    "gain" | "vol" | "volume" | "level" => Some("gain"),
                    "cutoff" | "cut" | "frequency" | "freq" => Some("cutoff"),
                    "resonance" | "res" | "q" => Some("resonance"),
                    "pan" => Some("pan"),
                    "attack" | "att" => Some("attack"),
                    "decay" | "dec" => Some("decay"),
                    "sustain" | "sus" => Some("sustain"),
                    "release" | "rel" => Some("release"),
                    "detune" | "spread" => Some("detune"),
                    "drive" | "saturation" | "distortion" => Some("drive"),
                    "mix" => Some("mix"),
                    _ => None,
                };
                if let Some(key) = canon {
                    return name_to_id.get(key).copied();
                }
            }
            Err(utf8_err) => {
                crate::logging::debug!("Invalid ASCII lowercase plugin param slice: {utf8_err}");
            }
        }
        let mut snake_buf = [0u8; MAX_STACK_PARAM_NAME_LEN * 2];
        let mut len = 0usize;
        let mut prev_sep = true;
        for b in trimmed.bytes() {
            if b.is_ascii_alphanumeric() {
                if b.is_ascii_uppercase() {
                    if !prev_sep && len > 0 && snake_buf[len - 1] != b'_' {
                        snake_buf[len] = b'_';
                        len += 1;
                    }
                    snake_buf[len] = b.to_ascii_lowercase();
                } else {
                    snake_buf[len] = b;
                }
                len += 1;
                prev_sep = false;
            } else if !prev_sep && len > 0 && snake_buf[len - 1] != b'_' {
                snake_buf[len] = b'_';
                len += 1;
                prev_sep = true;
            }
        }
        while len > 0 && snake_buf[len - 1] == b'_' {
            len -= 1;
        }
        match core::str::from_utf8(&snake_buf[..len]) {
            Ok(snake_str) => return name_to_id.get(snake_str).copied(),
            Err(utf8_err) => {
                crate::logging::debug!("Invalid ASCII snake_case plugin param slice: {utf8_err}");
            }
        }
        return None;
    }
    phc::resolve_plugin_param_name(name_to_id, name)
}

/// Pre-seeds a parameter value map from discovered parameter descriptors.
#[must_use]
pub fn preseeded_param_value_map(
    descriptors: &[phc::PluginParamDescriptor],
) -> hashbrown::HashMap<u32, f32> {
    let mut map = hashbrown::HashMap::with_capacity(descriptors.len().max(INITIAL_CLAP_PARAM_CAP));
    for desc in descriptors {
        map.insert(desc.id, desc.default_value as f32);
    }
    map
}

/// Collects resolved audio-rate modulation parameter IDs into a stack array without allocation.
pub fn collect_mod_param_ids(
    raw_mod_id: i32,
    automation_map: &[(i32, usize)],
    name_to_id: &hashbrown::HashMap<String, u32>,
    dest: &mut [u32; phc::MAX_MOD_SLOTS],
) -> usize {
    let mut count = 0usize;
    if raw_mod_id >= 0 {
        dest[count] = resolve_plugin_param_id_zero_alloc(name_to_id, raw_mod_id as u32);
        count += 1;
    }
    for &(pid, _src) in automation_map {
        if count >= phc::MAX_MOD_SLOTS {
            break;
        }
        if pid >= 0 {
            let resolved = resolve_plugin_param_id_zero_alloc(name_to_id, pid as u32);
            if !dest[..count].contains(&resolved) {
                dest[count] = resolved;
                count += 1;
            }
        }
    }
    count
}
