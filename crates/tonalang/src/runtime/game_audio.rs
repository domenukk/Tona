//! Zero-allocation game-engine `.tona` voice pooling (`CompiledGraphPool`) and wait-free
//! beat/bar-quantized adaptive music orchestration (`AdaptiveMusicController`).
//!
//! Built directly on top of [`AudioRuntime::from_graph_embedded`], [`LiveParamHandle`], and
//! `tonband::game_audio::{AdaptiveStemBus, QuantizeGrid, RampCurve}` so games using `.tona` as
//! their single source of truth never parse ASTs, compile graphs, or allocate on the audio thread
//! during one-shot SFX triggers, ambience spawns, or interactive music transitions.

use alloc::{sync::Arc, vec, vec::Vec};

use audio_engine::game_audio::{
    AdaptiveCommand, AdaptiveStemBus, ParamAutomationCommand, QuantizeGrid, RampCurve,
    StemTransitionCommand, accumulate_ramped_simd, accumulate_scaled_simd,
};

use super::{AudioRuntime, LiveParamHandle, STEREO_CHANNELS};
use crate::types::CompiledGraph;

const DEFAULT_MAX_BLOCK_FRAMES: usize = 512;
const EXPIRY_MICRO_FADE_FRAMES: usize = 64;

impl AudioRuntime {
    /// Resets playhead position, scheduled event cursor, and every live `GraphNode`'s internal
    /// DSP state in place with **zero heap allocations**, zero AST parsing, and zero graph
    /// recompilation — ideal for retriggering a pooled one-shot `.tona` voice.
    pub fn reset_for_retrigger(&mut self) {
        for node in self.context.state.nodes.iter_mut().flatten() {
            node.reset();
        }
        self.current_beat = 0.0;
        self.next_event_idx = 0;
        self.metronome_sample_pos = 0;
        self.active_glides.clear();
        self.voice_syllable_cursors.clear();
        self.voice_phrase_active_until_beat.clear();
        self.pending_quantized_events = None;
        self.is_running = true;
        self.sync_engine_transport();
    }
}

/// ABA-safe handle identifying a live voice inside [`CompiledGraphPool`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PooledVoiceToken {
    /// Slot index inside the pool.
    pub slot: usize,
    /// Monotonic generation counter catching stale handles after expiry or voice steal.
    pub generation: u32,
}

struct PooledSlot {
    runtime: AudioRuntime,
    active: bool,
    generation: u32,
    gain: f32,
    elapsed_samples: u64,
    max_duration_samples: Option<u64>,
    trigger_seq: u64,
}

/// Pre-warmed, fixed-capacity pool of compact embedded [`AudioRuntime`] instances sharing one
/// pre-compiled `.tona` [`CompiledGraph`].
///
/// Triggering and rendering voices execute with zero AST parsing, zero graph compilation, and
/// zero audio-thread heap allocations (as long as render blocks stay within `max_block_frames`).
pub struct CompiledGraphPool {
    graph: Arc<CompiledGraph>,
    sample_rate_hz: f32,
    slots: Vec<PooledSlot>,
    scratch_interleaved: Vec<f32>,
    next_trigger_seq: u64,
}

impl core::fmt::Debug for CompiledGraphPool {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CompiledGraphPool")
            .field("sample_rate_hz", &self.sample_rate_hz)
            .field("capacity", &self.slots.len())
            .field("active_count", &self.active_count())
            .finish_non_exhaustive()
    }
}

impl CompiledGraphPool {
    /// Pre-instantiates `capacity` embedded [`AudioRuntime`] slots off the audio thread.
    #[must_use]
    pub fn prewarm(
        graph: Arc<CompiledGraph>,
        capacity: usize,
        sample_rate_hz: f32,
        max_block_frames: usize,
    ) -> Self {
        let cap = capacity.max(1);
        let sr = sample_rate_hz.max(8_000.0);
        let block_frames = max_block_frames.max(DEFAULT_MAX_BLOCK_FRAMES);
        let mut slots = Vec::with_capacity(cap);
        for _ in 0..cap {
            let mut rt = AudioRuntime::from_graph_embedded(sr, graph.as_ref().clone());
            rt.is_running = false;
            slots.push(PooledSlot {
                runtime: rt,
                active: false,
                generation: 1,
                gain: 1.0,
                elapsed_samples: 0,
                max_duration_samples: None,
                trigger_seq: 0,
            });
        }
        Self {
            graph,
            sample_rate_hz: sr,
            slots,
            scratch_interleaved: vec![0.0_f32; block_frames * STEREO_CHANNELS],
            next_trigger_seq: 1,
        }
    }

    /// Returns the shared pre-compiled [`CompiledGraph`] backing every slot.
    #[inline]
    #[must_use]
    pub const fn graph(&self) -> &Arc<CompiledGraph> {
        &self.graph
    }

    /// Returns total fixed pool capacity.
    #[inline]
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Returns number of currently active voices.
    #[inline]
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.slots.iter().filter(|s| s.active).count()
    }

    /// Resolves a zero-alloc [`LiveParamHandle`] for a specific pool slot off the audio thread.
    #[must_use]
    pub fn resolve_slot_param(
        &self,
        slot_index: usize,
        target_name: &str,
        param_name: &str,
    ) -> Option<LiveParamHandle> {
        self.slots
            .get(slot_index)?
            .runtime
            .resolve_live_param(target_name, param_name)
    }

    /// Acquires a free pooled slot and retriggers it in place with zero allocations.
    /// Returns `None` when every slot is active (see [`Self::trigger_or_steal_oldest`]).
    pub fn trigger_oneshot(
        &mut self,
        gain: f32,
        max_duration_secs: Option<f32>,
    ) -> Option<PooledVoiceToken> {
        let idx = self.slots.iter().position(|s| !s.active)?;
        Some(self.activate_slot(idx, gain, max_duration_secs))
    }

    /// Acquires a free slot, or steals the oldest active slot when full, with zero allocations.
    pub fn trigger_or_steal_oldest(
        &mut self,
        gain: f32,
        max_duration_secs: Option<f32>,
    ) -> (PooledVoiceToken, Option<PooledVoiceToken>) {
        if let Some(idx) = self.slots.iter().position(|s| !s.active) {
            return (self.activate_slot(idx, gain, max_duration_secs), None);
        }
        let mut oldest_idx = 0_usize;
        let mut oldest_seq = u64::MAX;
        for (i, slot) in self.slots.iter().enumerate() {
            if slot.trigger_seq < oldest_seq {
                oldest_seq = slot.trigger_seq;
                oldest_idx = i;
            }
        }
        let stolen = PooledVoiceToken {
            slot: oldest_idx,
            generation: self.slots[oldest_idx].generation,
        };
        let token = self.activate_slot(oldest_idx, gain, max_duration_secs);
        (token, Some(stolen))
    }

    /// Stops and releases an active pooled voice (no-op if token is stale).
    pub fn release(&mut self, token: PooledVoiceToken) -> bool {
        let Some(slot) = self.slots.get_mut(token.slot) else {
            return false;
        };
        if !slot.active || slot.generation != token.generation {
            return false;
        }
        slot.active = false;
        slot.runtime.is_running = false;
        true
    }

    /// Updates linear gain on an active pooled voice (e.g. from distance or HDR windowing).
    pub fn set_voice_gain(&mut self, token: PooledVoiceToken, gain: f32) -> bool {
        let Some(slot) = self.slots.get_mut(token.slot) else {
            return false;
        };
        if !slot.active || slot.generation != token.generation {
            return false;
        }
        slot.gain = if gain.is_finite() {
            gain.clamp(0.0, 4.0)
        } else {
            0.0
        };
        true
    }

    /// Returns mutable access to an active slot's [`AudioRuntime`] (e.g. for `set_live_param`).
    pub fn runtime_mut(&mut self, token: PooledVoiceToken) -> Option<&mut AudioRuntime> {
        let slot = self.slots.get_mut(token.slot)?;
        if slot.active && slot.generation == token.generation {
            Some(&mut slot.runtime)
        } else {
            None
        }
    }

    /// Returns `true` if `token` still points to an active voice.
    #[inline]
    #[must_use]
    pub fn is_active(&self, token: PooledVoiceToken) -> bool {
        self.slots
            .get(token.slot)
            .is_some_and(|s| s.active && s.generation == token.generation)
    }

    /// Renders and sums all active voices into interleaved stereo `out` (`[L0, R0, ...]`) using
    /// SIMD accumulation, auto-releasing expired one-shots, with zero allocations when
    /// `out.len() <= max_block_frames * 2`. Returns stereo frames rendered.
    pub fn render_mix_interleaved_into(&mut self, out: &mut [f32]) -> usize {
        let total_frames = out.len() / STEREO_CHANNELS;
        let total_samples = total_frames * STEREO_CHANNELS;
        out[..total_samples].fill(0.0);
        if total_frames == 0 {
            return 0;
        }
        let max_chunk_frames = (self.scratch_interleaved.len() / STEREO_CHANNELS).max(1);
        let mut frame_offset = 0_usize;

        while frame_offset < total_frames {
            let chunk_frames = (total_frames - frame_offset).min(max_chunk_frames);
            let chunk_samples = chunk_frames * STEREO_CHANNELS;
            let dst_base = frame_offset * STEREO_CHANNELS;
            let dst_slice = &mut out[dst_base..dst_base + chunk_samples];
            let scratch = &mut self.scratch_interleaved[..chunk_samples];

            for slot in &mut self.slots {
                if !slot.active {
                    continue;
                }
                let _rendered = slot.runtime.render_interleaved_into(scratch);
                let next_elapsed = slot.elapsed_samples.saturating_add(chunk_frames as u64);
                let expiring = slot
                    .max_duration_samples
                    .is_some_and(|limit| next_elapsed >= limit);
                if expiring {
                    let fade_frames = chunk_frames.min(EXPIRY_MICRO_FADE_FRAMES);
                    let steady_samples = (chunk_frames - fade_frames) * STEREO_CHANNELS;
                    if steady_samples > 0 {
                        accumulate_scaled_simd(
                            &mut dst_slice[..steady_samples],
                            &scratch[..steady_samples],
                            slot.gain,
                        );
                    }
                    let inv_fade = 1.0_f32 / (fade_frames.max(1) as f32);
                    for f in 0..fade_frames {
                        let g = slot.gain * ((fade_frames - 1 - f) as f32) * inv_fade;
                        let base = steady_samples + f * STEREO_CHANNELS;
                        dst_slice[base] += scratch[base] * g;
                        dst_slice[base + 1] += scratch[base + 1] * g;
                    }
                    slot.elapsed_samples = next_elapsed;
                    slot.active = false;
                    slot.runtime.is_running = false;
                } else {
                    accumulate_scaled_simd(dst_slice, scratch, slot.gain);
                    slot.elapsed_samples = next_elapsed;
                }
            }
            frame_offset += chunk_frames;
        }
        total_frames
    }

    fn activate_slot(
        &mut self,
        idx: usize,
        gain: f32,
        max_duration_secs: Option<f32>,
    ) -> PooledVoiceToken {
        let seq = self.next_trigger_seq;
        self.next_trigger_seq = self.next_trigger_seq.saturating_add(1);
        let sr = f64::from(self.sample_rate_hz);
        let limit = max_duration_secs.and_then(|secs| {
            if secs.is_finite() && secs > 0.0 {
                Some(libm::ceil(f64::from(secs) * sr) as u64)
            } else {
                None
            }
        });
        let slot = &mut self.slots[idx];
        slot.generation = slot.generation.wrapping_add(1).max(1);
        slot.active = true;
        slot.gain = if gain.is_finite() {
            gain.clamp(0.0, 4.0)
        } else {
            0.0
        };
        slot.elapsed_samples = 0;
        slot.max_duration_samples = limit;
        slot.trigger_seq = seq;
        slot.runtime.reset_for_retrigger();
        PooledVoiceToken {
            slot: idx,
            generation: slot.generation,
        }
    }
}

struct BoundStemParam {
    stem_index: usize,
    handle: LiveParamHandle,
}

/// Multi-stem adaptive `.tona` music controller.
///
/// Pairs pre-compiled embedded [`AudioRuntime`] stems with a wait-free beat/bar-quantized
/// [`AdaptiveStemBus`] and pre-resolved [`LiveParamHandle`] table with zero audio-thread strings
/// or heap allocations.
pub struct AdaptiveMusicController<
    const MAX_STEMS: usize,
    const MAX_PARAMS: usize,
    const MAX_PENDING: usize,
> {
    stems: Vec<AudioRuntime>,
    bus: AdaptiveStemBus<MAX_STEMS, MAX_PARAMS, MAX_PENDING>,
    param_handles: Vec<BoundStemParam>,
    scratch_l: Vec<f32>,
    scratch_r: Vec<f32>,
}

impl<const MAX_STEMS: usize, const MAX_PARAMS: usize, const MAX_PENDING: usize> core::fmt::Debug
    for AdaptiveMusicController<MAX_STEMS, MAX_PARAMS, MAX_PENDING>
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AdaptiveMusicController")
            .field("stem_count", &self.stems.len())
            .field("param_count", &self.param_handles.len())
            .field("active_state_id", &self.bus.active_state_id())
            .finish_non_exhaustive()
    }
}

impl<const MAX_STEMS: usize, const MAX_PARAMS: usize, const MAX_PENDING: usize>
    AdaptiveMusicController<MAX_STEMS, MAX_PARAMS, MAX_PENDING>
{
    /// Creates an adaptive controller from pre-compiled `.tona` stem graphs and returns its
    /// wait-free SPSC [`rtrb::Producer<AdaptiveCommand>`] for lock-free gameplay/UI state changes.
    #[must_use]
    pub fn from_graphs(
        graphs: &[Arc<CompiledGraph>],
        sample_rate_hz: f32,
        bpm: f32,
        beats_per_bar: u8,
        max_block_frames: usize,
        ring_capacity: usize,
    ) -> (Self, rtrb::Producer<AdaptiveCommand>) {
        let sr = sample_rate_hz.max(8_000.0);
        let block_frames = max_block_frames.max(DEFAULT_MAX_BLOCK_FRAMES);
        let count = graphs.len().min(MAX_STEMS);
        let mut stems = Vec::with_capacity(count);
        for g in graphs.iter().take(count) {
            let mut rt = AudioRuntime::from_graph_embedded(sr, g.as_ref().clone());
            rt.is_running = true;
            rt.sync_engine_transport();
            stems.push(rt);
        }
        let (bus, tx) = AdaptiveStemBus::with_channel(sr, bpm, beats_per_bar, ring_capacity);
        let ctrl = Self {
            stems,
            bus,
            param_handles: Vec::with_capacity(MAX_PARAMS),
            scratch_l: vec![0.0_f32; block_frames],
            scratch_r: vec![0.0_f32; block_frames],
        };
        (ctrl, tx)
    }

    /// Sets initial stem gain immediately (typically during scene setup).
    pub fn set_stem_gain_immediate(&mut self, stem_index: usize, gain: f32) {
        self.bus.set_stem_gain_immediate(stem_index, gain);
    }

    /// Pre-resolves a `.tona` node/parameter target into a compact `u32` handle ID for wait-free
    /// [`ParamAutomationCommand`] ramps (call off the audio thread).
    #[must_use]
    pub fn register_param(
        &mut self,
        stem_index: usize,
        target_name: &str,
        param_name: &str,
        initial_value: f32,
    ) -> Option<u32> {
        if self.param_handles.len() >= MAX_PARAMS {
            return None;
        }
        let handle = self
            .stems
            .get(stem_index)?
            .resolve_live_param(target_name, param_name)?;
        let id = match u32::try_from(self.param_handles.len()) {
            Ok(v) => v,
            Err(err) => {
                tracing::warn!("AdaptiveMusicController param handle index overflow: {err}");
                return None;
            }
        };
        self.param_handles
            .push(BoundStemParam { stem_index, handle });
        self.bus.seed_param(id, initial_value);
        Some(id)
    }

    /// Schedules a quantized stem crossfade directly (single-threaded / offline helper).
    pub fn schedule_stem_transition(
        &mut self,
        stem_index: u16,
        target_gain: f32,
        fade_samples: u32,
        quantize: QuantizeGrid,
        curve: RampCurve,
        state_id: u32,
    ) {
        self.bus
            .schedule_command(AdaptiveCommand::StemTransition(StemTransitionCommand {
                stem_index,
                target_gain,
                fade_samples,
                quantize,
                curve,
                state_id,
            }));
    }

    /// Schedules a quantized parameter automation ramp directly.
    pub fn schedule_param_ramp(
        &mut self,
        handle_id: u32,
        target_value: f32,
        ramp_samples: u32,
        quantize: QuantizeGrid,
        curve: RampCurve,
    ) {
        self.bus
            .schedule_command(AdaptiveCommand::ParamRamp(ParamAutomationCommand {
                handle_id,
                target_value,
                ramp_samples,
                quantize,
                curve,
            }));
    }

    /// Returns read-only access to the underlying [`AdaptiveStemBus`] clock/state.
    #[inline]
    #[must_use]
    pub const fn bus(&self) -> &AdaptiveStemBus<MAX_STEMS, MAX_PARAMS, MAX_PENDING> {
        &self.bus
    }

    /// Advances beat/bar-quantized transitions & parameter ramps, renders audible stems (skipping
    /// zero-gain stems for `0%` CPU), and mixes into planar `(out_l, out_r)` with zero allocations.
    pub fn render_planar_into(&mut self, out_l: &mut [f32], out_r: &mut [f32]) -> usize {
        let total_frames = out_l.len().min(out_r.len());
        out_l[..total_frames].fill(0.0);
        out_r[..total_frames].fill(0.0);
        if total_frames == 0 {
            return 0;
        }
        let max_chunk = self.scratch_l.len().min(self.scratch_r.len()).max(1);
        let mut offset = 0_usize;

        while offset < total_frames {
            let chunk = (total_frames - offset).min(max_chunk);
            let stems_ref = &mut self.stems;
            let handles_ref = &self.param_handles;
            self.bus.advance_block(chunk, |handle_id, value| {
                if let Some(bound) = handles_ref.get(handle_id as usize)
                    && let Some(rt) = stems_ref.get_mut(bound.stem_index)
                {
                    let _updated = rt.set_live_param(&bound.handle, value);
                }
            });

            let dst_l = &mut out_l[offset..offset + chunk];
            let dst_r = &mut out_r[offset..offset + chunk];
            let sl = &mut self.scratch_l[..chunk];
            let sr = &mut self.scratch_r[..chunk];
            for (idx, rt) in self.stems.iter_mut().enumerate() {
                let g0 = self.bus.stem_gain_prev(idx);
                let g1 = self.bus.stem_gain(idx);
                if g0 <= 1e-6 && g1 <= 1e-6 {
                    continue;
                }
                rt.process(sl, sr);
                accumulate_ramped_simd(dst_l, sl, g0, g1);
                accumulate_ramped_simd(dst_r, sr, g0, g1);
            }
            offset += chunk;
        }
        total_frames
    }
}
