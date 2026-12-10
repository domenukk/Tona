//! Hardware-clock-stitched `AudioBufferSourceNode` lookahead fallback for `wasm32`.
//!
//! Used on non-COOP HTTP origins or browsers where `AudioWorklet` + `SharedArrayBuffer`
//! are unavailable. Keeps audio continuous across main-thread stalls (menu opens, software
//! WebGL2 frames, DevTools attach, and viewport resizes) by pre-scheduling stereo
//! `AudioBufferSourceNode` slices onto the OS WebAudio mixer clock and synchronously
//! topping up the lookahead window inside a capture-phase `window` `resize` listener before
//! Bevy's resize frame executes.

use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, atomic::Ordering},
};

use audio_engine::engine::{AudioDiagnostics, AudioThreadState};
use instant::Instant;
use wasm_bindgen::{JsCast, prelude::*};

use super::{
    capture::SessionAudioCapture,
    dc_blocker::OutputDcBlocker,
    ring_policy::{
        SCHEDULED_POOL_SLOTS, SCHEDULED_SLICE_FRAMES, max_safe_scheduled_lookahead_secs,
    },
    wasm_worklet::{
        CTRL_PROACTIVE_BOOST_FRAMES, CTRL_SHUTDOWN, CTRL_UNDERRUNS, CTRL_WORKLET_ACTIVE,
        FALLBACK_PUMP_INTERVAL_MS, RING_CHANNELS, WasmAudioRing, query_context_hw_latency_frames,
        run_isolated_dsp_warmup,
    },
};

/// Maximum slices scheduled in one callback (`80 × 1024` ≈ `1,707 ms` burst headroom at 48 kHz).
const MAX_SCHEDULED_SLICES_PER_TICK: usize = 80;
/// Baseline desktop hardware-clock lookahead cushion (`360 ms`).
const SCHEDULED_LOOKAHEAD_DESKTOP_SECS: f64 = 0.360;
/// Baseline mobile hardware-clock lookahead cushion (`420 ms`).
const SCHEDULED_LOOKAHEAD_MOBILE_SECS: f64 = 0.420;
/// Proactive lookahead bump added on live topology rebuilds so newly spawned modules warm smoothly.
const SCHEDULED_TOPOLOGY_BOOST_SECS: f64 = 0.120;
const HIGH_LOAD_BUDGET_NUM: u64 = 4;
const HIGH_LOAD_BUDGET_DEN: u64 = 5;
/// Adaptive lookahead step-up added on each detected scheduled underrun (`150 ms`).
const SCHEDULED_LOOKAHEAD_STEP_UP_SECS: f64 = 0.150;
/// Gentle adaptive lookahead step-down after sustained clean playback (`12 ms`).
const SCHEDULED_LOOKAHEAD_STEP_DOWN_SECS: f64 = 0.012;
/// Underrun-free audio duration (`8 s`) required before stepping scheduled lookahead down.
const SCHEDULED_RELAX_HOLD_SECS: f64 = 8.0;
/// Minimum safety lead (`15 ms`) before re-anchoring `next_hw_time`.
const SCHEDULED_UNDERRUN_GUARD_SECS: f64 = 0.015;
/// Initial safety lead (seconds) added when anchoring or re-anchoring `next_hw_time` after resume.
const SCHEDULED_REANCHOR_OFFSET_SECS: f64 = 0.032;
/// Cosine fade-in sample count applied on initial stream start or post-underrun re-anchor.
const SCHEDULED_FADE_IN_SAMPLES: usize = 64;
/// Minimum silent warmup blocks executed once the initial graph spawns.
const SCHEDULED_JIT_MIN_BLOCKS: usize = 8;
/// Maximum silent warmup blocks executed once the initial graph spawns.
const SCHEDULED_JIT_MAX_BLOCKS: usize = 20;
/// Consecutive fast blocks needed to end JIT warmup early.
const SCHEDULED_JIT_FAST_STREAK: usize = 3;

struct ScheduledPumpState {
    ctx: web_sys::AudioContext,
    ring: Arc<WasmAudioRing>,
    state: AudioThreadState,
    rx: audio_engine::queues::CommandQueue,
    diag: AudioDiagnostics,
    capture: Option<SessionAudioCapture>,
    pool: Vec<web_sys::AudioBuffer>,
    interleaved: Vec<f32>,
    left_ch: Vec<f32>,
    right_ch: Vec<f32>,
    js_left: js_sys::Float32Array,
    js_right: js_sys::Float32Array,
    copy_to_ch_fn: js_sys::Function,
    ch_zero: JsValue,
    ch_one: JsValue,
    sr: f32,
    hw_ctx_lat: u32,
    base_lookahead_secs: f64,
    max_lookahead_secs: f64,
    lookahead_secs: f64,
    clean_audio_secs: f64,
    slice_dur_secs: f64,
    next_hw_time: f64,
    pool_idx: usize,
    dc_blocker: OutputDcBlocker,
    embedded_muted: bool,
    need_fade_in: bool,
    jit_warmed: bool,
}

impl ScheduledPumpState {
    fn maybe_warm_active_graph(&mut self) {
        if self.jit_warmed {
            return;
        }
        self.state
            .drain_commands_and_allocate(SCHEDULED_SLICE_FRAMES, &self.rx);
        if self.state.active_node_count() == 0 {
            return;
        }
        let budget_us = (SCHEDULED_SLICE_FRAMES as f64 / f64::from(self.sr) * 1_000_000.0) as u64;
        let fast_threshold_us = (budget_us * 7) / 10;
        let mut last_tick = Instant::now();
        let mut fast_streak = 0usize;
        let warmed = self.state.warmup_topology_for_jit(
            &mut self.interleaved,
            SCHEDULED_JIT_MIN_BLOCKS,
            SCHEDULED_JIT_MAX_BLOCKS,
            |_| {
                let dt_us = last_tick.elapsed().as_micros() as u64;
                last_tick = Instant::now();
                if dt_us <= fast_threshold_us {
                    fast_streak += 1;
                } else {
                    fast_streak = 0;
                }
                fast_streak >= SCHEDULED_JIT_FAST_STREAK
            },
        );
        self.jit_warmed = true;
        bevy::log::debug!(
            "Scheduled WebAudio JIT warmup completed ({warmed} blocks for {} active nodes)",
            self.state.active_node_count()
        );
    }

    fn pump(&mut self, force_boost: bool) {
        if self.ring.ctrl[CTRL_SHUTDOWN].load(Ordering::Acquire) != 0 {
            return;
        }
        if self.ctx.state() != web_sys::AudioContextState::Running {
            self.maybe_warm_active_graph();
            return;
        }
        if self.next_hw_time == 0.0 {
            self.maybe_warm_active_graph();
        }
        let proactive = self.ring.ctrl[CTRL_PROACTIVE_BOOST_FRAMES].swap(0, Ordering::AcqRel) > 0;
        if force_boost || proactive {
            self.lookahead_secs = self.max_lookahead_secs;
            self.clean_audio_secs = 0.0;
        }
        let now = self.ctx.current_time();
        if self.next_hw_time < now + SCHEDULED_UNDERRUN_GUARD_SECS {
            if self.next_hw_time > 0.0 {
                self.ring.ctrl[CTRL_UNDERRUNS].fetch_add(1, Ordering::Relaxed);
                self.lookahead_secs = (self.lookahead_secs + SCHEDULED_LOOKAHEAD_STEP_UP_SECS)
                    .min(self.max_lookahead_secs);
                self.clean_audio_secs = 0.0;
            }
            self.next_hw_time = now + SCHEDULED_REANCHOR_OFFSET_SECS;
            self.need_fade_in = true;
        }

        let slice_budget_us = (self.slice_dur_secs * 1_000_000.0) as u64;
        let mut scheduled_this_tick = 0usize;
        while self.next_hw_time < now + self.lookahead_secs
            && scheduled_this_tick < MAX_SCHEDULED_SLICES_PER_TICK
        {
            let lead_frames = (((self.next_hw_time - now).max(0.0) * f64::from(self.sr)) as u32)
                .saturating_add(self.hw_ctx_lat);
            self.diag
                .output_latency_frames
                .store(lead_frames, Ordering::Relaxed);
            self.state.set_output_latency_frames(u64::from(lead_frames));

            let prev_topo_gen = self.state.topology_rebuild_count;
            let t0 = Instant::now();
            self.interleaved.fill(0.0);
            self.state.process(&mut self.interleaved, None, &self.rx);
            if self.state.topology_rebuild_count > prev_topo_gen {
                self.lookahead_secs = (self.lookahead_secs + SCHEDULED_TOPOLOGY_BOOST_SECS)
                    .min(self.max_lookahead_secs);
                self.clean_audio_secs = 0.0;
            }
            self.diag
                .record_graph_telemetry(self.state.last_graph_telemetry);
            self.dc_blocker.process_interleaved(&mut self.interleaved);
            if let Some(ref cap) = self.capture {
                cap.record(&self.interleaved);
            }

            let fade_n = if self.need_fade_in {
                SCHEDULED_FADE_IN_SAMPLES.min(SCHEDULED_SLICE_FRAMES)
            } else {
                0
            };
            for i in 0..SCHEDULED_SLICE_FRAMES {
                let raw_l = self.interleaved[i * 2];
                let raw_r = self.interleaved[i * 2 + 1];
                let mut l = if raw_l.is_finite() {
                    raw_l.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                let mut r = if raw_r.is_finite() {
                    raw_r.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                if i < fade_n {
                    let g = 0.5
                        - 0.5 * (std::f32::consts::PI * ((i + 1) as f32) / (fade_n as f32)).cos();
                    l *= g;
                    r *= g;
                }
                self.left_ch[i] = l;
                self.right_ch[i] = r;
            }
            self.need_fade_in = false;

            if !self.embedded_muted {
                let audio_buf = &self.pool[self.pool_idx];
                self.pool_idx = (self.pool_idx + 1) % SCHEDULED_POOL_SLOTS;
                self.js_left.copy_from(&self.left_ch);
                self.js_right.copy_from(&self.right_ch);
                if let Err(err) = self
                    .copy_to_ch_fn
                    .call2(audio_buf, &self.js_left, &self.ch_zero)
                {
                    bevy::log::warn!("copyToChannel L failed: {err:?}");
                    break;
                }
                if let Err(err) = self
                    .copy_to_ch_fn
                    .call2(audio_buf, &self.js_right, &self.ch_one)
                {
                    bevy::log::warn!("copyToChannel R failed: {err:?}");
                    break;
                }
                let src = match self.ctx.create_buffer_source() {
                    Ok(node) => node,
                    Err(err) => {
                        bevy::log::warn!("AudioContext.createBufferSource failed: {err:?}");
                        break;
                    }
                };
                src.set_buffer(Some(audio_buf));
                if let Err(err) = src.connect_with_audio_node(&self.ctx.destination()) {
                    bevy::log::warn!("AudioBufferSourceNode.connect failed: {err:?}");
                    break;
                }
                if let Err(err) = src.start_with_when(self.next_hw_time) {
                    bevy::log::warn!("AudioBufferSourceNode.start failed: {err:?}");
                    break;
                }
            }

            self.next_hw_time += self.slice_dur_secs;
            self.clean_audio_secs += self.slice_dur_secs;
            if self.lookahead_secs > self.base_lookahead_secs
                && self.clean_audio_secs >= SCHEDULED_RELAX_HOLD_SECS
            {
                self.clean_audio_secs = 0.0;
                self.lookahead_secs = (self.lookahead_secs - SCHEDULED_LOOKAHEAD_STEP_DOWN_SECS)
                    .max(self.base_lookahead_secs);
            }
            scheduled_this_tick += 1;
            let elapsed_us = t0.elapsed().as_micros() as u32;
            self.diag
                .last_dsp_micros
                .store(elapsed_us, Ordering::Relaxed);
            if u64::from(elapsed_us) > slice_budget_us * HIGH_LOAD_BUDGET_NUM / HIGH_LOAD_BUDGET_DEN
            {
                self.diag.high_load_count.fetch_add(1, Ordering::Relaxed);
            }
        }
        let post_lead = (((self.next_hw_time - now).max(0.0) * f64::from(self.sr)) as u32)
            .saturating_add(self.hw_ctx_lat);
        self.diag
            .output_latency_frames
            .store(post_lead, Ordering::Relaxed);
    }
}

/// Starts a hardware-clock-stitched `AudioBufferSourceNode` lookahead ring for non-COOP HTTP
/// origins or browsers without `AudioWorklet` + `SharedArrayBuffer`.
pub(super) fn start_scheduled_webaudio_ring(
    ctx: web_sys::AudioContext,
    ring: Arc<WasmAudioRing>,
    mut state: AudioThreadState,
    rx: audio_engine::queues::CommandQueue,
    diag: AudioDiagnostics,
    capture: Option<SessionAudioCapture>,
    is_mobile: bool,
) -> Result<(), (AudioThreadState, audio_engine::queues::CommandQueue, String)> {
    let Some(win) = web_sys::window() else {
        return Err((state, rx, "Browser Window unavailable".to_string()));
    };
    let sr = ctx.sample_rate().max(8_000.0);
    let mut pool: Vec<web_sys::AudioBuffer> = Vec::with_capacity(SCHEDULED_POOL_SLOTS);
    for _ in 0..SCHEDULED_POOL_SLOTS {
        match ctx.create_buffer(RING_CHANNELS as u32, SCHEDULED_SLICE_FRAMES as u32, sr) {
            Ok(buf) => pool.push(buf),
            Err(e) => {
                return Err((
                    state,
                    rx,
                    format!("AudioContext.createBuffer failed: {e:?}"),
                ));
            }
        }
    }

    let mut interleaved = vec![0.0f32; SCHEDULED_SLICE_FRAMES * RING_CHANNELS];
    let left_ch = vec![0.0f32; SCHEDULED_SLICE_FRAMES];
    let right_ch = vec![0.0f32; SCHEDULED_SLICE_FRAMES];
    let js_left = js_sys::Float32Array::new_with_length(SCHEDULED_SLICE_FRAMES as u32);
    let js_right = js_sys::Float32Array::new_with_length(SCHEDULED_SLICE_FRAMES as u32);
    let copy_to_ch_fn = match js_sys::Reflect::get(&pool[0], &JsValue::from_str("copyToChannel"))
        .and_then(JsCast::dyn_into::<js_sys::Function>)
    {
        Ok(f) => f,
        Err(e) => {
            return Err((
                state,
                rx,
                format!("AudioBuffer.copyToChannel lookup failed: {e:?}"),
            ));
        }
    };
    let hw_ctx_lat = query_context_hw_latency_frames(&ctx, sr);
    run_isolated_dsp_warmup(&mut state, &mut interleaved);

    let max_lookahead_secs = max_safe_scheduled_lookahead_secs(sr);
    let base_lookahead_secs = if is_mobile {
        SCHEDULED_LOOKAHEAD_MOBILE_SECS
    } else {
        SCHEDULED_LOOKAHEAD_DESKTOP_SECS
    }
    .min(max_lookahead_secs);
    let embedded_muted = crate::audio::embed_bridge::is_embedded_plugin_mode();
    let dc_blocker = OutputDcBlocker::new(RING_CHANNELS, sr);
    ring.ctrl[CTRL_WORKLET_ACTIVE].store(1, Ordering::Relaxed);

    match ctx.resume() {
        Ok(p) => wasm_bindgen_futures::spawn_local(async move {
            if let Err(err) = wasm_bindgen_futures::JsFuture::from(p).await {
                bevy::log::debug!("Scheduled AudioContext initial resume deferred: {err:?}");
            }
        }),
        Err(err) => bevy::log::debug!("Scheduled AudioContext resume call deferred: {err:?}"),
    }

    let pump_state = Rc::new(RefCell::new(ScheduledPumpState {
        ctx,
        ring: ring.clone(),
        state,
        rx,
        diag,
        capture,
        pool,
        interleaved,
        left_ch,
        right_ch,
        js_left,
        js_right,
        copy_to_ch_fn,
        ch_zero: JsValue::from_f64(0.0),
        ch_one: JsValue::from_f64(1.0),
        sr,
        hw_ctx_lat,
        base_lookahead_secs,
        max_lookahead_secs,
        lookahead_secs: base_lookahead_secs,
        clean_audio_secs: 0.0,
        slice_dur_secs: (SCHEDULED_SLICE_FRAMES as f64) / f64::from(sr),
        next_hw_time: 0.0,
        pool_idx: 0,
        dc_blocker,
        embedded_muted,
        need_fade_in: true,
        jit_warmed: false,
    }));

    // Capture-phase resize listener synchronously fills `SCHEDULED_MAX_LOOKAHEAD_SECS` onto the
    // hardware audio mixer clock BEFORE Bevy's synchronous WebGL2 resize frame stalls the main thread.
    let resize_state = Rc::clone(&pump_state);
    let resize_ring = ring;
    let resize_cb = Closure::<dyn FnMut()>::new(move || match resize_state.try_borrow_mut() {
        Ok(mut guard) => guard.pump(true),
        Err(err) => {
            bevy::log::trace!("Scheduled WebAudio resize deferred while pump active: {err}");
            resize_ring.ctrl[CTRL_PROACTIVE_BOOST_FRAMES].store(1, Ordering::Release);
        }
    });
    if let Err(err) = win.add_event_listener_with_callback_and_bool(
        "resize",
        resize_cb.as_ref().unchecked_ref(),
        true,
    ) {
        bevy::log::debug!("Scheduled WebAudio capture resize listener skipped: {err:?}");
    }
    resize_cb.forget();

    let timer_state = Rc::clone(&pump_state);
    let pump_cb = Closure::<dyn FnMut()>::new(move || match timer_state.try_borrow_mut() {
        Ok(mut guard) => guard.pump(false),
        Err(err) => {
            bevy::log::trace!("Scheduled WebAudio timer tick skipped while re-entrant: {err}");
        }
    });
    if let Err(e) = win.set_interval_with_callback_and_timeout_and_arguments_0(
        pump_cb.as_ref().unchecked_ref(),
        FALLBACK_PUMP_INTERVAL_MS,
    ) {
        bevy::log::warn!("Failed registering 4ms WebAudio lookahead timer: {e:?}");
    }
    pump_cb.forget();
    bevy::log::info!(
        "Started adaptive scheduled WebAudio engine at {:.0} Hz (base_lookahead={:.0} ms, max_lookahead={:.0} ms, slice={} frames, embedded_muted={})",
        sr,
        base_lookahead_secs * 1000.0,
        max_lookahead_secs * 1000.0,
        SCHEDULED_SLICE_FRAMES,
        embedded_muted
    );
    Ok(())
}
