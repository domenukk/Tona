//! Dedicated off-main-thread `AudioWorklet` + lock-free `SharedArrayBuffer` ring buffer for `wasm32`.
//!
//! Isolates `AudioThreadState::process` onto a dedicated Web Worker thread (via `rayon::spawn`
//! sharing linear WASM memory) feeding Chrome/Safari/Firefox's real-time `AudioWorklet` thread at
//! the device's native hardware sample rate (`48 kHz` on Android/mobile) so WebGL2 rendering,
//! shader compilation, font rasterization, and pinch-zoom never glitch or slow down audio.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

use audio_engine::engine::{AudioDiagnostics, AudioThreadState};
use instant::Instant;
use wasm_bindgen::{JsCast, prelude::*};

use super::{
    capture::SessionAudioCapture,
    ring_policy::{
        AdaptiveRingLead, AdaptiveRingProfile, RingLeadUpdate,
        TOPOLOGY_REBUILD_PROACTIVE_LEAD_FRAMES, WASM_AUDIO_RING_FRAMES,
    },
    wasm_scheduled::start_scheduled_webaudio_ring,
};

/// Lock-free ring buffer capacity in stereo frames (`32768` frames ≈ 682.7 ms at 48 kHz; power of 2).
const RING_FRAMES: usize = WASM_AUDIO_RING_FRAMES;
const RING_MASK: usize = RING_FRAMES - 1;
pub(super) const RING_CHANNELS: usize = 2;
/// Number of silent empty-graph warmup blocks run when no active nodes exist yet.
const EMPTY_WARMUP_BLOCKS: usize = 8;
/// Desktop JIT warmup block window (minimum, maximum) executed across the active spawned graph.
const DESKTOP_JIT_MIN_BLOCKS: usize = 16;
const DESKTOP_JIT_MAX_BLOCKS: usize = 48;
/// Mobile JIT warmup block window (minimum, maximum) heating ARM64 V8 `TurboFan` before playback.
const MOBILE_JIT_MIN_BLOCKS: usize = 48;
const MOBILE_JIT_MAX_BLOCKS: usize = 320;
/// Maximum wall-clock time (ms) spent in a single pre-play JIT warmup burst.
const DESKTOP_JIT_MAX_WALL_MS: u64 = 400;
const MOBILE_JIT_MAX_WALL_MS: u64 = 2_200;
/// Consecutive under-budget blocks required after `min_blocks` to finish JIT warmup early.
const JIT_FAST_STREAK_TARGET: usize = 6;
/// Idle ticks (`4 ms` each) after a topology rebuild before pre-play JIT warmup fires so all
/// same-frame `UpdateParam` / `UpdateSequencer` commands settle first.
const PRE_PLAY_SETTLE_TICKS: u32 = 4;
/// Maximum `Atomics.wait` sleep duration (milliseconds) before polling shutdown/commands.
const WORKER_WAIT_TIMEOUT_MS: f64 = 4.0;
/// High-frequency JS timer cadence (ms) keeping non-worker rings topped up across UI frames.
pub(super) const FALLBACK_PUMP_INTERVAL_MS: i32 = 4;
/// Proactive ring cushion (`8192` frames ≈ `170.7 ms`) engaged immediately on browser window resize / `DevTools` dock.
const RESIZE_PROACTIVE_LEAD_FRAMES: u32 = 8192;
const MICROS_PER_SECOND: f32 = 1_000_000.0;
const HIGH_LOAD_THRESHOLD_RATIO: u64 = 4;
const HIGH_LOAD_DIVISOR: u64 = 5;
const JIT_FAST_BUDGET_NUM: u64 = 65;
const JIT_FAST_BUDGET_DEN: u64 = 100;

const CTRL_WRITE_FRAMES: usize = 0;
const CTRL_READ_FRAMES: usize = 1;
const CTRL_TARGET_LEAD: usize = 2;
pub(super) const CTRL_UNDERRUNS: usize = 3;
pub(super) const CTRL_SHUTDOWN: usize = 4;
pub(super) const CTRL_WORKLET_ACTIVE: usize = 5;
const CTRL_READY_TO_UNMUTE: usize = 6;
pub(super) const CTRL_PROACTIVE_BOOST_FRAMES: usize = 7;

static WASM_WORKER_POOL_READY: AtomicBool = AtomicBool::new(false);
static LIVE_HARDWARE_SAMPLE_RATE_HZ: AtomicU32 = AtomicU32::new(0);

/// Marks the `wasm-bindgen-rayon` worker pool ready so audio spawns off the browser main thread.
pub fn mark_worker_pool_ready() {
    WASM_WORKER_POOL_READY.store(true, Ordering::Release);
}

/// Returns the active `WebAudio` hardware sample rate (`Hz`) once initialized, if known.
#[must_use]
pub fn live_hardware_sample_rate_hz() -> Option<f32> {
    let sr = LIVE_HARDWARE_SAMPLE_RATE_HZ.load(Ordering::Acquire);
    (sr > 0).then_some(sr as f32)
}

/// Cache-line-aligned lock-free SPSC ring buffer inside shared WASM linear memory.
///
/// The producer (dedicated Rust audio worker) writes IEEE-754 `f32::to_bits()` into `pcm` with
/// `Relaxed` ordering followed by a `Release` store to `ctrl[CTRL_WRITE_FRAMES]`. The consumer
/// (`AudioWorkletProcessor` JS on the OS real-time audio thread) reads `ctrl[CTRL_WRITE_FRAMES]`
/// with `Atomics.load`, copies stereo `f32` samples straight out of `SharedArrayBuffer`, and
/// publishes `ctrl[CTRL_READ_FRAMES]` with `Atomics.store` + `Atomics.notify`.
#[repr(C, align(64))]
pub(super) struct WasmAudioRing {
    pub(super) ctrl: [AtomicU32; 8],
    pcm: Box<[AtomicU32]>,
}

impl WasmAudioRing {
    fn new(target_lead: u32) -> Box<Self> {
        let mut pcm_vec = Vec::with_capacity(RING_FRAMES * RING_CHANNELS);
        pcm_vec.resize_with(RING_FRAMES * RING_CHANNELS, || AtomicU32::new(0));
        let ring = Box::new(Self {
            ctrl: std::array::from_fn(|_| AtomicU32::new(0)),
            pcm: pcm_vec.into_boxed_slice(),
        });
        ring.ctrl[CTRL_TARGET_LEAD].store(target_lead, Ordering::Relaxed);
        ring
    }

    #[inline]
    fn write_interleaved_stereo(&self, write_cursor: u32, interleaved: &[f32]) -> u32 {
        let frames = interleaved.len() / RING_CHANNELS;
        for f in 0..frames {
            let slot = ((write_cursor as usize).wrapping_add(f) & RING_MASK) * RING_CHANNELS;
            let src = f * RING_CHANNELS;
            self.pcm[slot].store(interleaved[src].to_bits(), Ordering::Relaxed);
            self.pcm[slot + 1].store(interleaved[src + 1].to_bits(), Ordering::Relaxed);
        }
        let next = write_cursor.wrapping_add(frames as u32);
        self.ctrl[CTRL_WRITE_FRAMES].store(next, Ordering::Release);
        next
    }
}

/// Real-time `AudioWorkletProcessor` reading directly from shared WASM linear memory (`0` allocs).
const WORKLET_PROCESSOR_JS: &str = r#"
class TonaRtRingProcessor extends AudioWorkletProcessor {
  constructor(options) {
    super();
    const p = (options && options.processorOptions) || {};
    this.ringFrames = p.ringFrames || 32768;
    this.primeFrames = p.primeFrames || 1024;
    this.reprimeFrames = p.reprimeFrames || Math.min(this.primeFrames, 512);
    this.ringMask = this.ringFrames - 1;
    this.ctrl = new Int32Array(p.sab, p.ctrlByteOffset, 8);
    this.pcm = new Float32Array(p.sab, p.pcmByteOffset, this.ringFrames * 2);
    this.primed = false;
    this.repriming = false;
    this.needFadeIn = true;
    this.fadeLen = 64;
    this.lastL = 0.0;
    this.lastR = 0.0;
    this.markedActive = false;
  }

  process(inputs, outputs) {
    if (Atomics.load(this.ctrl, 4) !== 0) {
      return false;
    }
    if (!this.markedActive) {
      this.markedActive = true;
      Atomics.store(this.ctrl, 5, 1);
      Atomics.notify(this.ctrl, 1, 1);
    }
    const out = outputs[0];
    if (!out || out.length === 0) {
      return true;
    }
    const outL = out[0];
    const outR = out.length > 1 ? out[1] : null;
    const n = outL.length;

    const w = Atomics.load(this.ctrl, 0) >>> 0;
    const r = Atomics.load(this.ctrl, 1) >>> 0;
    const avail = (w - r) >>> 0;

    if (!this.primed) {
      if (Atomics.load(this.ctrl, 6) === 0 || avail < this.primeFrames) {
        outL.fill(0);
        if (outR) outR.fill(0);
        return true;
      }
      this.primed = true;
      this.needFadeIn = true;
    }

    if (this.repriming) {
      if (avail < Math.max(this.reprimeFrames, n)) {
        outL.fill(0);
        if (outR) outR.fill(0);
        Atomics.notify(this.ctrl, 1, 1);
        return true;
      }
      this.repriming = false;
      this.needFadeIn = true;
    }

    if (avail >= n) {
      const pcm = this.pcm;
      const mask = this.ringMask;
      const fadeIn = this.needFadeIn ? Math.min(this.fadeLen, n) : 0;
      for (let i = 0; i < n; i++) {
        const idx = ((r + i) & mask) << 1;
        let l = pcm[idx];
        let rv = pcm[idx + 1];
        if (!Number.isFinite(l)) l = 0.0;
        else if (l > 1.0) l = 1.0;
        else if (l < -1.0) l = -1.0;
        if (!Number.isFinite(rv)) rv = 0.0;
        else if (rv > 1.0) rv = 1.0;
        else if (rv < -1.0) rv = -1.0;
        if (i < fadeIn) {
          // Half-cosine ramp 0 -> 1 prevents clicks at stream start and underrun recovery.
          const g = 0.5 - 0.5 * Math.cos((Math.PI * (i + 1)) / fadeIn);
          l *= g;
          rv *= g;
        }
        outL[i] = l;
        if (outR) outR[i] = rv;
      }
      this.needFadeIn = false;
      this.lastL = outL[n - 1];
      this.lastR = outR ? outR[n - 1] : this.lastL;
      Atomics.store(this.ctrl, 1, (r + n) | 0);
      Atomics.notify(this.ctrl, 1, 1);
    } else {
      // Smooth raised-cosine fade-out on transient underrun so speakers never pop, then hold
      // silence until `reprimeFrames` refills to prevent rapid fade-in/fade-out chatter.
      const fade = Math.min(this.fadeLen, n);
      for (let i = 0; i < fade; i++) {
        const g = 0.5 + 0.5 * Math.cos((Math.PI * (i + 1)) / fade);
        outL[i] = this.lastL * g;
        if (outR) outR[i] = this.lastR * g;
      }
      for (let i = fade; i < n; i++) {
        outL[i] = 0.0;
        if (outR) outR[i] = 0.0;
      }
      this.lastL = 0.0;
      this.lastR = 0.0;
      this.repriming = true;
      this.needFadeIn = true;
      Atomics.add(this.ctrl, 3, 1);
      Atomics.notify(this.ctrl, 1, 1);
    }
    return true;
  }
}
registerProcessor('tona-rt-ring-processor', TonaRtRingProcessor);
"#;

/// Active `AudioWorklet` + worker handle held by `AudioContextWrapper` on `wasm32`.
pub struct WasmWorkletAudioHandle {
    ring: Arc<WasmAudioRing>,
}

impl std::fmt::Debug for WasmWorkletAudioHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WasmWorkletAudioHandle")
            .field(
                "worklet_active",
                &(self.ring.ctrl[CTRL_WORKLET_ACTIVE].load(Ordering::Relaxed) != 0),
            )
            .field(
                "underruns",
                &self.ring.ctrl[CTRL_UNDERRUNS].load(Ordering::Relaxed),
            )
            .finish()
    }
}

impl Drop for WasmWorkletAudioHandle {
    fn drop(&mut self) {
        self.ring.ctrl[CTRL_SHUTDOWN].store(1, Ordering::Release);
    }
}

fn is_mobile_touch_browser() -> bool {
    let Some(win) = web_sys::window() else {
        return false;
    };
    win.navigator().max_touch_points() > 0
}

fn is_cross_origin_isolated() -> bool {
    let Some(win) = web_sys::window() else {
        return false;
    };
    match js_sys::Reflect::get(&win, &JsValue::from_str("crossOriginIsolated")) {
        Ok(val) => matches!(val.as_bool(), Some(true)),
        Err(err) => {
            bevy::log::trace!("window.crossOriginIsolated lookup skipped: {err:?}");
            false
        }
    }
}

fn force_scheduled_audio_mode() -> bool {
    let Some(win) = web_sys::window() else {
        return false;
    };
    let loc = match js_sys::Reflect::get(&win, &JsValue::from_str("location")) {
        Ok(val) => val,
        Err(err) => {
            bevy::log::trace!("window.location lookup skipped: {err:?}");
            return false;
        }
    };
    match js_sys::Reflect::get(&loc, &JsValue::from_str("search")) {
        Ok(val) => val
            .as_string()
            .is_some_and(|s| s.contains("audio=scheduled")),
        Err(err) => {
            bevy::log::trace!("location.search lookup skipped: {err:?}");
            false
        }
    }
}

/// Runs empty-graph DSP warmup on an isolated empty queue with `playing = false`.
pub(super) fn run_isolated_dsp_warmup(state: &mut AudioThreadState, scratch: &mut [f32]) {
    let empty_rx = audio_engine::queues::CommandQueue::with_capacity(1);
    let saved_playing = state.transport.playing;
    state.transport.playing = false;
    for _ in 0..EMPTY_WARMUP_BLOCKS {
        scratch.fill(0.0);
        state.process(scratch, None, &empty_rx);
    }
    state.transport.playing = saved_playing;
}

/// Warms every spawned node's active DSP path (including polyphonic voices, filters, drums,
/// reverb, and limiter) so V8 Liftoff tiers up to `TurboFan` before real-time unmute, then resets
/// all transient DSP state back to sample 0. Returns `true` if DSP blocks achieved steady
/// under-budget `TurboFan` throughput.
fn warm_active_topology_for_jit(
    state: &mut AudioThreadState,
    chunk: &mut [f32],
    profile: AdaptiveRingProfile,
) -> bool {
    if state.active_node_count() == 0 {
        run_isolated_dsp_warmup(state, chunk);
        return false;
    }
    let (min_blocks, max_blocks, max_wall_ms) = match profile {
        AdaptiveRingProfile::MobileWorker => (
            MOBILE_JIT_MIN_BLOCKS,
            MOBILE_JIT_MAX_BLOCKS,
            MOBILE_JIT_MAX_WALL_MS,
        ),
        AdaptiveRingProfile::DesktopWorker | AdaptiveRingProfile::MainThreadFallback => (
            DESKTOP_JIT_MIN_BLOCKS,
            DESKTOP_JIT_MAX_BLOCKS,
            DESKTOP_JIT_MAX_WALL_MS,
        ),
    };
    let chunk_frames = chunk.len() / RING_CHANNELS;
    let budget_us =
        (chunk_frames as f32 / (state.sample_rate as f32).max(1.0) * MICROS_PER_SECOND) as u64;
    let fast_threshold_us = budget_us * JIT_FAST_BUDGET_NUM / JIT_FAST_BUDGET_DEN;
    let wall_start = Instant::now();
    let mut last_tick = wall_start;
    let mut first_us = 0u64;
    let mut last_us = 0u64;
    let mut fast_streak = 0usize;
    let warmed = state.warmup_topology_for_jit(chunk, min_blocks, max_blocks, |idx| {
        let dt_us = last_tick.elapsed().as_micros() as u64;
        last_tick = Instant::now();
        if idx == 0 {
            first_us = dt_us;
        }
        last_us = dt_us;
        if dt_us <= fast_threshold_us {
            fast_streak += 1;
        } else {
            fast_streak = 0;
        }
        fast_streak >= JIT_FAST_STREAK_TARGET
            || wall_start.elapsed().as_millis() as u64 >= max_wall_ms
    });
    let elapsed_ms = wall_start.elapsed().as_millis();
    let converged = fast_streak >= JIT_FAST_STREAK_TARGET;
    bevy::log::info!(
        "WASM audio JIT warmup: {warmed} blocks in {elapsed_ms} ms (first={first_us}us, last={last_us}us, budget={budget_us}us, converged={converged}, nodes={}, profile={profile:?})",
        state.active_node_count()
    );
    converged
}

pub(super) fn query_context_hw_latency_frames(
    ctx: &web_sys::AudioContext,
    sample_rate: f32,
) -> u32 {
    let mut secs = 0.0_f64;
    for prop in ["baseLatency", "outputLatency"] {
        match js_sys::Reflect::get(ctx, &JsValue::from_str(prop)) {
            Ok(val) => {
                if let Some(n) = val.as_f64()
                    && n.is_finite()
                    && n > 0.0
                {
                    secs += n;
                }
            }
            Err(err) => {
                bevy::log::trace!("AudioContext.{prop} lookup skipped: {err:?}");
            }
        }
    }
    (secs.min(0.250) * f64::from(sample_rate)).round() as u32
}

struct RingPumpCtx<'a> {
    ring: &'a WasmAudioRing,
    write_cursor: &'a mut u32,
    target_lead: u32,
    chunk_frames: usize,
    hw_ctx_latency: u32,
    chunk: &'a mut [f32],
    dc_blocker: &'a mut super::dc_blocker::OutputDcBlocker,
    state: &'a mut AudioThreadState,
    rx: &'a audio_engine::queues::CommandQueue,
    diag: &'a AudioDiagnostics,
    capture: Option<&'a SessionAudioCapture>,
}

fn fill_ring_up_to_target(p: RingPumpCtx<'_>) {
    let read_cursor = p.ring.ctrl[CTRL_READ_FRAMES].load(Ordering::Acquire);
    let mut buffered = p.write_cursor.wrapping_sub(read_cursor);
    let mut rendered_chunks = 0usize;
    let chunk_u32 = p.chunk_frames as u32;
    let max_burst = (RING_FRAMES / p.chunk_frames).saturating_sub(2);
    while buffered + chunk_u32 <= p.target_lead && rendered_chunks < max_burst {
        let total_lat = buffered.saturating_add(p.hw_ctx_latency);
        p.diag
            .output_latency_frames
            .store(total_lat, Ordering::Relaxed);
        p.state.set_output_latency_frames(u64::from(total_lat));
        let prev_topo_gen = p.state.topology_rebuild_count;
        let start = Instant::now();
        p.chunk.fill(0.0);
        p.state.process(p.chunk, None, p.rx);
        if p.state.topology_rebuild_count > prev_topo_gen {
            p.ring.ctrl[CTRL_PROACTIVE_BOOST_FRAMES]
                .fetch_max(TOPOLOGY_REBUILD_PROACTIVE_LEAD_FRAMES, Ordering::AcqRel);
        }
        p.diag.record_graph_telemetry(p.state.last_graph_telemetry);
        p.dc_blocker.process_interleaved(p.chunk);
        if let Some(cap) = p.capture {
            cap.record(p.chunk);
        }
        *p.write_cursor = p.ring.write_interleaved_stereo(*p.write_cursor, p.chunk);
        let micros = start.elapsed().as_micros() as u32;
        p.diag.last_dsp_micros.store(micros, Ordering::Relaxed);
        let budget_micros = (p.chunk_frames as f32 / (p.state.sample_rate as f32).max(1.0)
            * MICROS_PER_SECOND) as u64;
        if u64::from(micros) > budget_micros * HIGH_LOAD_THRESHOLD_RATIO / HIGH_LOAD_DIVISOR {
            p.diag.high_load_count.fetch_add(1, Ordering::Relaxed);
        }
        buffered += chunk_u32;
        rendered_chunks += 1;
    }
    let final_lat = buffered.saturating_add(p.hw_ctx_latency);
    p.diag
        .output_latency_frames
        .store(final_lat, Ordering::Relaxed);
}

fn sync_adaptive_lead(ring: &WasmAudioRing, adaptive: &mut AdaptiveRingLead) -> u32 {
    let proactive = ring.ctrl[CTRL_PROACTIVE_BOOST_FRAMES].swap(0, Ordering::AcqRel);
    if proactive > 0 && adaptive.apply_proactive_floor(proactive) {
        ring.ctrl[CTRL_TARGET_LEAD].store(adaptive.target_lead_frames(), Ordering::Release);
    }
    let read_cursor = ring.ctrl[CTRL_READ_FRAMES].load(Ordering::Acquire);
    let underruns = ring.ctrl[CTRL_UNDERRUNS].load(Ordering::Relaxed);
    match adaptive.observe(read_cursor, underruns) {
        RingLeadUpdate::Unchanged => {}
        RingLeadUpdate::Expanded {
            previous,
            current,
            underrun_delta,
        } => {
            ring.ctrl[CTRL_TARGET_LEAD].store(current, Ordering::Release);
            bevy::log::debug!(
                "WASM audio ring lead expanded {previous} -> {current} frames after {underrun_delta} underrun(s)"
            );
        }
        RingLeadUpdate::Relaxed { previous, current } => {
            ring.ctrl[CTRL_TARGET_LEAD].store(current, Ordering::Release);
            bevy::log::debug!(
                "WASM audio ring lead relaxed {previous} -> {current} frames after clean playback"
            );
        }
    }
    adaptive.target_lead_frames()
}

fn reflect_string_prop(obj: &JsValue, prop: &str) -> Option<String> {
    match js_sys::Reflect::get(obj, &JsValue::from_str(prop)) {
        Ok(val) => val.as_string(),
        Err(err) => {
            bevy::log::trace!("Reflect::get({prop}) skipped: {err:?}");
            None
        }
    }
}

fn reflect_bool_prop(obj: &JsValue, prop: &str) -> bool {
    match js_sys::Reflect::get(obj, &JsValue::from_str(prop)) {
        Ok(val) => val.as_bool() == Some(true),
        Err(err) => {
            bevy::log::trace!("Reflect::get({prop}) skipped: {err:?}");
            false
        }
    }
}

fn register_resize_proactive_boost(ring: Arc<WasmAudioRing>) {
    let Some(win) = web_sys::window() else {
        return;
    };
    for event_name in ["resize", "blur"] {
        let r = ring.clone();
        let cb = Closure::<dyn FnMut()>::new(move || {
            r.ctrl[CTRL_PROACTIVE_BOOST_FRAMES]
                .store(RESIZE_PROACTIVE_LEAD_FRAMES, Ordering::Release);
        });
        if let Err(err) =
            win.add_event_listener_with_callback(event_name, cb.as_ref().unchecked_ref())
        {
            bevy::log::debug!("Proactive audio cushion listener ({event_name}) skipped: {err:?}");
        }
        cb.forget();
    }
    let r_key = ring;
    let key_cb = Closure::<dyn FnMut(JsValue)>::new(move |ev: JsValue| {
        let Some(key) = reflect_string_prop(&ev, "key") else {
            return;
        };
        let ctrl = reflect_bool_prop(&ev, "ctrlKey");
        let meta = reflect_bool_prop(&ev, "metaKey");
        let shift = reflect_bool_prop(&ev, "shiftKey");
        let devtools_chord = key == "F12"
            || ((ctrl || meta)
                && shift
                && matches!(key.as_str(), "I" | "i" | "J" | "j" | "C" | "c"));
        if devtools_chord {
            r_key.ctrl[CTRL_PROACTIVE_BOOST_FRAMES]
                .store(RESIZE_PROACTIVE_LEAD_FRAMES, Ordering::Release);
        }
    });
    if let Err(err) = win.add_event_listener_with_callback_and_bool(
        "keydown",
        key_cb.as_ref().unchecked_ref(),
        true,
    ) {
        bevy::log::debug!("DevTools shortcut proactive audio listener skipped: {err:?}");
    }
    key_cb.forget();
}

fn wait_worker_tick(ctrl_view_opt: Option<&js_sys::Int32Array>, expected_read: u32) {
    if let Some(ctrl_view) = ctrl_view_opt {
        if let Err(err) = js_sys::Atomics::wait_with_timeout(
            ctrl_view,
            CTRL_READ_FRAMES as u32,
            expected_read as i32,
            WORKER_WAIT_TIMEOUT_MS,
        ) {
            bevy::log::trace!("WASM audio worker Atomics.wait note: {err:?}");
        }
    } else {
        std::hint::spin_loop();
    }
}

fn run_dedicated_audio_worker(
    ring: Arc<WasmAudioRing>,
    mut state: AudioThreadState,
    rx: audio_engine::queues::CommandQueue,
    diag: AudioDiagnostics,
    capture: Option<SessionAudioCapture>,
    profile: AdaptiveRingProfile,
    hw_ctx_latency: u32,
) {
    let chunk_frames = profile.chunk_frames();
    let startup_lead = profile.startup_lead_frames();
    let mut adaptive = AdaptiveRingLead::new(profile);
    let mut chunk = vec![0.0f32; chunk_frames * RING_CHANNELS];
    let mut write_cursor = 0u32;

    let ctrl_view_opt: Option<js_sys::Int32Array> =
        match wasm_bindgen::memory().dyn_into::<js_sys::WebAssembly::Memory>() {
            Ok(mem) => {
                let ctrl_offset = std::ptr::addr_of!(ring.ctrl) as u32;
                Some(js_sys::Int32Array::new_with_byte_offset_and_length(
                    &mem.buffer(),
                    ctrl_offset,
                    8,
                ))
            }
            Err(err) => {
                bevy::log::warn!("WASM audio worker could not map Atomics.wait view: {err:?}");
                None
            }
        };

    // Phase 1: While the browser AudioContext is suspended (before the user's first gesture),
    // drain boot-time SpawnNode / UpdateTopology / UpdateSequencer commands on this background
    // worker core and warm V8 TurboFan across the real active DSP graph without writing stale
    // silence into the ring.
    let mut warmed_topology_gen = 0u64;
    let mut settle_ticks = 0u32;
    let mut has_warmed_active_graph = false;
    let mut warmup_converged = false;
    while ring.ctrl[CTRL_SHUTDOWN].load(Ordering::Acquire) == 0
        && ring.ctrl[CTRL_WORKLET_ACTIVE].load(Ordering::Acquire) == 0
    {
        let rebuilt = state.drain_commands_and_allocate(chunk_frames, &rx);
        if rebuilt {
            settle_ticks = 0;
            warmup_converged = false;
        } else if state.active_node_count() > 0
            && (state.topology_rebuild_count > warmed_topology_gen || !warmup_converged)
        {
            settle_ticks = settle_ticks.saturating_add(1);
            if settle_ticks >= PRE_PLAY_SETTLE_TICKS {
                warmup_converged = warm_active_topology_for_jit(&mut state, &mut chunk, profile);
                warmed_topology_gen = state.topology_rebuild_count;
                has_warmed_active_graph = true;
                settle_ticks = 0;
            }
        }
        wait_worker_tick(ctrl_view_opt.as_ref(), 0);
    }

    if ring.ctrl[CTRL_SHUTDOWN].load(Ordering::Acquire) != 0 {
        return;
    }

    // Phase 2: AudioWorklet is now running (still muted while CTRL_READY_TO_UNMUTE == 0).
    // Finish any pending graph warmup, pre-fill `startup_lead` frames of live post-gesture audio
    // on hot TurboFan code, and atomically unmute the worklet with zero underruns.
    state.drain_commands_and_allocate(chunk_frames, &rx);
    if !has_warmed_active_graph || state.topology_rebuild_count > warmed_topology_gen {
        let converged = warm_active_topology_for_jit(&mut state, &mut chunk, profile);
        if !converged {
            bevy::log::debug!(
                "WASM audio worker unmuting with partial JIT warmup (profile={profile:?})"
            );
        }
    }
    if adaptive.apply_proactive_floor(startup_lead) {
        ring.ctrl[CTRL_TARGET_LEAD].store(adaptive.target_lead_frames(), Ordering::Release);
    }
    let mut dc_blocker =
        super::dc_blocker::OutputDcBlocker::new(RING_CHANNELS, state.sample_rate as f32);
    fill_ring_up_to_target(RingPumpCtx {
        ring: &ring,
        write_cursor: &mut write_cursor,
        target_lead: adaptive.target_lead_frames(),
        chunk_frames,
        hw_ctx_latency,
        chunk: &mut chunk,
        dc_blocker: &mut dc_blocker,
        state: &mut state,
        rx: &rx,
        diag: &diag,
        capture: capture.as_ref(),
    });
    ring.ctrl[CTRL_READY_TO_UNMUTE].store(1, Ordering::Release);

    // Phase 3: Steady-state real-time producer loop driven by AudioWorklet `Atomics.notify`.
    while ring.ctrl[CTRL_SHUTDOWN].load(Ordering::Acquire) == 0 {
        let last_read = ring.ctrl[CTRL_READ_FRAMES].load(Ordering::Acquire);
        let target_lead = sync_adaptive_lead(&ring, &mut adaptive);
        fill_ring_up_to_target(RingPumpCtx {
            ring: &ring,
            write_cursor: &mut write_cursor,
            target_lead,
            chunk_frames,
            hw_ctx_latency,
            chunk: &mut chunk,
            dc_blocker: &mut dc_blocker,
            state: &mut state,
            rx: &rx,
            diag: &diag,
            capture: capture.as_ref(),
        });
        let cur_read = ring.ctrl[CTRL_READ_FRAMES].load(Ordering::Acquire);
        if cur_read == last_read {
            wait_worker_tick(ctrl_view_opt.as_ref(), cur_read);
        }
    }
}

fn build_worklet_blob_url() -> Result<String, String> {
    let parts = js_sys::Array::new();
    parts.push(&JsValue::from_str(WORKLET_PROCESSOR_JS));
    let bag = web_sys::BlobPropertyBag::new();
    bag.set_type("application/javascript");
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &bag)
        .map_err(|e| format!("Failed creating AudioWorklet Blob: {e:?}"))?;
    web_sys::Url::create_object_url_with_blob(&blob)
        .map_err(|e| format!("Failed creating AudioWorklet Blob URL: {e:?}"))
}

fn build_worklet_processor_options(
    ring: &WasmAudioRing,
    prime_frames: u32,
    reprime_frames: u32,
) -> Result<js_sys::Object, String> {
    let mem: js_sys::WebAssembly::Memory = wasm_bindgen::memory()
        .dyn_into()
        .map_err(|e| format!("WASM memory handle unavailable: {e:?}"))?;
    let sab = mem.buffer();
    let ctrl_ptr = std::ptr::addr_of!(ring.ctrl) as u32;
    let pcm_ptr = ring.pcm.as_ptr() as u32;

    let proc_opts = js_sys::Object::new();
    js_sys::Reflect::set(&proc_opts, &JsValue::from_str("sab"), &sab)
        .map_err(|e| format!("Reflect::set sab failed: {e:?}"))?;
    js_sys::Reflect::set(
        &proc_opts,
        &JsValue::from_str("ctrlByteOffset"),
        &JsValue::from_f64(f64::from(ctrl_ptr)),
    )
    .map_err(|e| format!("Reflect::set ctrlByteOffset failed: {e:?}"))?;
    js_sys::Reflect::set(
        &proc_opts,
        &JsValue::from_str("pcmByteOffset"),
        &JsValue::from_f64(f64::from(pcm_ptr)),
    )
    .map_err(|e| format!("Reflect::set pcmByteOffset failed: {e:?}"))?;
    js_sys::Reflect::set(
        &proc_opts,
        &JsValue::from_str("ringFrames"),
        &JsValue::from_f64(RING_FRAMES as f64),
    )
    .map_err(|e| format!("Reflect::set ringFrames failed: {e:?}"))?;
    js_sys::Reflect::set(
        &proc_opts,
        &JsValue::from_str("primeFrames"),
        &JsValue::from_f64(f64::from(prime_frames)),
    )
    .map_err(|e| format!("Reflect::set primeFrames failed: {e:?}"))?;
    js_sys::Reflect::set(
        &proc_opts,
        &JsValue::from_str("reprimeFrames"),
        &JsValue::from_f64(f64::from(reprime_frames)),
    )
    .map_err(|e| format!("Reflect::set reprimeFrames failed: {e:?}"))?;
    Ok(proc_opts)
}

/// Attempts to start the real-time `AudioWorklet` + dedicated audio worker backend on `wasm32`.
///
/// Returns `Ok((handle, hw_sample_rate))` on success, or `Err((state, rx, reason))` so callers
/// can seamlessly fall back to CPAL if `AudioWorklet` is unavailable.
pub fn try_start_wasm_worklet_audio(
    mut state: AudioThreadState,
    rx: audio_engine::queues::CommandQueue,
    diag: AudioDiagnostics,
    capture: Option<SessionAudioCapture>,
) -> Result<
    (WasmWorkletAudioHandle, f32),
    (AudioThreadState, audio_engine::queues::CommandQueue, String),
> {
    let is_mobile = is_mobile_touch_browser();
    let can_use_sab_worklet = is_cross_origin_isolated() && !force_scheduled_audio_mode();
    let use_worker = can_use_sab_worklet && WASM_WORKER_POOL_READY.load(Ordering::Acquire);
    let profile = AdaptiveRingProfile::select(use_worker, is_mobile);

    let opts = web_sys::AudioContextOptions::new();
    opts.set_latency_hint(&JsValue::from_str(profile.latency_hint()));
    let ctx = match web_sys::AudioContext::new_with_context_options(&opts) {
        Ok(c) => c,
        Err(e) => return Err((state, rx, format!("AudioContext creation failed: {e:?}"))),
    };
    if ctx.state() == web_sys::AudioContextState::Suspended
        && let Err(err) = ctx.resume()
    {
        bevy::log::debug!("Initial synchronous AudioContext.resume() deferred: {err:?}");
    }

    let hw_sample_rate = ctx.sample_rate().max(8_000.0);
    let hw_sr_u32 = hw_sample_rate.round() as u32;
    LIVE_HARDWARE_SAMPLE_RATE_HZ.store(hw_sr_u32, Ordering::Release);
    diag.sample_rate_hz.store(hw_sr_u32, Ordering::Release);
    state.hot_swap_sample_rate_and_channels(hw_sample_rate, RING_CHANNELS);
    // Prevent V8 Liftoff cold-start jitter from tripping auto-bypass on mobile browsers.
    state.realtime_safety_checks = false;

    let hw_ctx_latency = query_context_hw_latency_frames(&ctx, hw_sample_rate);
    let initial_lead = profile.base_lead_frames();
    let ring: Arc<WasmAudioRing> = Arc::from(WasmAudioRing::new(initial_lead));
    register_resize_proactive_boost(ring.clone());

    let worklet_opt = if can_use_sab_worklet {
        match ctx.audio_worklet() {
            Ok(w) if !w.is_undefined() && !w.is_null() => Some(w),
            Ok(_) => None,
            Err(err) => {
                bevy::log::debug!("ctx.audio_worklet() unavailable: {err:?}");
                None
            }
        }
    } else {
        None
    };

    let Some(worklet) = worklet_opt else {
        return match start_scheduled_webaudio_ring(
            ctx,
            ring.clone(),
            state,
            rx,
            diag,
            capture,
            is_mobile,
        ) {
            Ok(()) => Ok((WasmWorkletAudioHandle { ring }, hw_sample_rate)),
            Err((ret_state, ret_rx, reason)) => {
                bevy::log::warn!("Scheduled WebAudio lookahead unavailable: {reason}");
                Err((ret_state, ret_rx, reason))
            }
        };
    };

    let blob_url = match build_worklet_blob_url() {
        Ok(u) => u,
        Err(reason) => return Err((state, rx, reason)),
    };
    let proc_opts = match build_worklet_processor_options(
        &ring,
        profile.prime_frames(),
        profile.reprime_frames(),
    ) {
        Ok(o) => o,
        Err(reason) => return Err((state, rx, reason)),
    };

    if use_worker {
        let worker_ring = ring.clone();
        let worker_diag = diag.clone();
        rayon::spawn(move || {
            run_dedicated_audio_worker(
                worker_ring,
                state,
                rx,
                worker_diag,
                capture,
                profile,
                hw_ctx_latency,
            );
        });
        bevy::log::info!(
            "Started off-main-thread AudioWorklet + Web Worker audio engine at {:.0} Hz (profile={:?}, lead={} frames, chunk={} frames, ring={} frames, hint={})",
            hw_sample_rate,
            profile,
            initial_lead,
            profile.chunk_frames(),
            RING_FRAMES,
            profile.latency_hint()
        );
    } else {
        // Worker pool unavailable: feed the same lock-free AudioWorklet ring via lightweight timer.
        let timer_ring = ring.clone();
        let chunk_frames = profile.chunk_frames();
        let startup_lead = profile.startup_lead_frames();
        let mut adaptive = AdaptiveRingLead::new(profile);
        let mut write_cursor = 0u32;
        let mut chunk = vec![0.0f32; chunk_frames * RING_CHANNELS];
        let mut unmuted = false;
        let mut jit_warmed = false;
        let mut dc_blocker =
            super::dc_blocker::OutputDcBlocker::new(RING_CHANNELS, state.sample_rate as f32);
        let pump_cb = Closure::<dyn FnMut()>::new(move || {
            if timer_ring.ctrl[CTRL_SHUTDOWN].load(Ordering::Acquire) != 0 {
                return;
            }
            let worklet_active = timer_ring.ctrl[CTRL_WORKLET_ACTIVE].load(Ordering::Acquire) != 0;
            if !worklet_active {
                state.drain_commands_and_allocate(chunk_frames, &rx);
                if !jit_warmed && state.active_node_count() > 0 {
                    jit_warmed = warm_active_topology_for_jit(&mut state, &mut chunk, profile);
                }
                return;
            }
            if !unmuted {
                state.drain_commands_and_allocate(chunk_frames, &rx);
                if !jit_warmed {
                    let converged = warm_active_topology_for_jit(&mut state, &mut chunk, profile);
                    if !converged {
                        bevy::log::debug!(
                            "Main-thread AudioWorklet unmuting with partial JIT warmup"
                        );
                    }
                    jit_warmed = true;
                }
                if adaptive.apply_proactive_floor(startup_lead) {
                    timer_ring.ctrl[CTRL_TARGET_LEAD]
                        .store(adaptive.target_lead_frames(), Ordering::Release);
                }
            }
            let target_lead = sync_adaptive_lead(&timer_ring, &mut adaptive);
            fill_ring_up_to_target(RingPumpCtx {
                ring: &timer_ring,
                write_cursor: &mut write_cursor,
                target_lead,
                chunk_frames,
                hw_ctx_latency,
                chunk: &mut chunk,
                dc_blocker: &mut dc_blocker,
                state: &mut state,
                rx: &rx,
                diag: &diag,
                capture: capture.as_ref(),
            });
            if !unmuted {
                timer_ring.ctrl[CTRL_READY_TO_UNMUTE].store(1, Ordering::Release);
                unmuted = true;
            }
        });
        if let Some(win) = web_sys::window()
            && let Err(e) = win.set_interval_with_callback_and_timeout_and_arguments_0(
                pump_cb.as_ref().unchecked_ref(),
                FALLBACK_PUMP_INTERVAL_MS,
            )
        {
            bevy::log::warn!("AudioWorklet fallback timer registration failed: {e:?}");
        }
        pump_cb.forget();
        bevy::log::info!(
            "Started main-thread-fed AudioWorklet engine at {:.0} Hz (lead={} frames, chunk={} frames, ring={} frames, hint={})",
            hw_sample_rate,
            initial_lead,
            chunk_frames,
            RING_FRAMES,
            profile.latency_hint()
        );
    }

    let setup_ring = ring.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let add_res = match worklet.add_module(&blob_url) {
            Ok(promise) => wasm_bindgen_futures::JsFuture::from(promise).await,
            Err(e) => Err(e),
        };
        if let Err(err) = web_sys::Url::revoke_object_url(&blob_url) {
            bevy::log::debug!("AudioWorklet Blob URL revoke note: {err:?}");
        }
        if let Err(err) = add_res {
            bevy::log::error!("AudioWorklet addModule failed: {err:?}");
            setup_ring.ctrl[CTRL_SHUTDOWN].store(1, Ordering::Release);
            return;
        }
        let node_opts = web_sys::AudioWorkletNodeOptions::new();
        let out_chs = js_sys::Array::new();
        out_chs.push(&JsValue::from_f64(RING_CHANNELS as f64));
        node_opts.set_number_of_inputs(0);
        node_opts.set_number_of_outputs(1);
        node_opts.set_output_channel_count(&out_chs);
        node_opts.set_processor_options(Some(&proc_opts));

        let worklet_node = match web_sys::AudioWorkletNode::new_with_options(
            &ctx,
            "tona-rt-ring-processor",
            &node_opts,
        ) {
            Ok(n) => n,
            Err(err) => {
                bevy::log::error!("AudioWorkletNode creation failed: {err:?}");
                setup_ring.ctrl[CTRL_SHUTDOWN].store(1, Ordering::Release);
                return;
            }
        };
        if crate::audio::embed_bridge::is_embedded_plugin_mode() {
            bevy::log::info!(
                "Embedded plugin mode (?embed=1): muting standalone speaker output (routed through Tondaw AudioWorklet)"
            );
        } else if let Err(err) = worklet_node.connect_with_audio_node(&ctx.destination()) {
            bevy::log::error!("AudioWorkletNode connect failed: {err:?}");
            return;
        }
        match ctx.resume() {
            Ok(resume_promise) => {
                if let Err(err) = wasm_bindgen_futures::JsFuture::from(resume_promise).await {
                    bevy::log::debug!(
                        "AudioContext resume deferred until next user gesture: {err:?}"
                    );
                }
            }
            Err(err) => {
                bevy::log::debug!("AudioContext resume call deferred: {err:?}");
            }
        }
        // Keep AudioContext & AudioWorkletNode alive for the session lifetime.
        std::mem::forget(worklet_node);
        std::mem::forget(ctx);
    });

    Ok((WasmWorkletAudioHandle { ring }, hw_sample_rate))
}
