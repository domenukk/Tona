//! Wait-free, zero-allocation beat/bar-quantized adaptive music stem transitions and parameter
//! automation ramps for real-time game audio engines.

use core::f32::consts::FRAC_PI_2;

use wide::f32x4;

const MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;
const MIN_BPM: f32 = 20.0;
const MAX_BPM: f32 = 400.0;

/// Portable SIMD (`wide::f32x4`) multiply-accumulate: `dst[i] += src[i] * gain`.
///
/// Compiles cleanly to SSE/AVX, NEON, and `wasm32+simd128` with zero `unsafe`.
#[inline]
pub fn accumulate_scaled_simd(dst: &mut [f32], src: &[f32], gain: f32) {
    if !gain.is_finite() || gain.abs() <= 1e-6 {
        return;
    }
    let n = dst.len().min(src.len());
    let g_vec = f32x4::splat(gain);
    let chunks = n / 4;
    for c in 0..chunks {
        let b = c * 4;
        let d = f32x4::from([dst[b], dst[b + 1], dst[b + 2], dst[b + 3]]);
        let s = f32x4::from([src[b], src[b + 1], src[b + 2], src[b + 3]]);
        let sum: [f32; 4] = (d + s * g_vec).into();
        dst[b..b + 4].copy_from_slice(&sum);
    }
    for i in (chunks * 4)..n {
        dst[i] += src[i] * gain;
    }
}

/// Portable SIMD (`wide::f32x4`) linear-ramp multiply-accumulate:
/// `dst[i] += src[i] * lerp(start_gain, end_gain, (i + 1) / n)`.
///
/// Prevents block-boundary zipper noise during active stem crossfades and voice fade-outs while
/// delegating steady-state blocks directly to [`accumulate_scaled_simd`].
#[inline]
pub fn accumulate_ramped_simd(dst: &mut [f32], src: &[f32], start_gain: f32, end_gain: f32) {
    let g0 = if start_gain.is_finite() {
        start_gain
    } else {
        0.0
    };
    let g1 = if end_gain.is_finite() { end_gain } else { 0.0 };
    if (g1 - g0).abs() <= 1e-6 {
        accumulate_scaled_simd(dst, src, g1);
        return;
    }
    let n = dst.len().min(src.len());
    if n == 0 {
        return;
    }
    let step = (g1 - g0) / (n as f32);
    let step4 = f32x4::splat(step * 4.0);
    let mut g_vec =
        f32x4::from_array([g0 + step, g0 + step * 2.0, g0 + step * 3.0, g0 + step * 4.0]);
    let chunks = n / 4;
    for c in 0..chunks {
        let b = c * 4;
        let d = f32x4::from([dst[b], dst[b + 1], dst[b + 2], dst[b + 3]]);
        let s = f32x4::from([src[b], src[b + 1], src[b + 2], src[b + 3]]);
        let sum: [f32; 4] = (d + s * g_vec).into();
        dst[b..b + 4].copy_from_slice(&sum);
        g_vec += step4;
    }
    for i in (chunks * 4)..n {
        let g = g0 + step * ((i + 1) as f32);
        dst[i] += src[i] * g;
    }
}

/// Musical quantization boundary for adaptive stem transitions and parameter automation ramps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuantizeGrid {
    /// Apply immediately on the current audio sample.
    Immediate,
    /// Snap to the next 16th-note boundary (`0.25` beats).
    Sixteenth,
    /// Snap to the next 8th-note boundary (`0.5` beats).
    Eighth,
    /// Snap to the next quarter-note beat boundary (`1.0` beat).
    #[default]
    Beat,
    /// Snap to the next half-bar boundary (`beats_per_bar / 2`).
    HalfBar,
    /// Snap to the next bar downbeat (`beats_per_bar`).
    Bar,
    /// Snap to the next multiple of `n` bars (`n >= 1`).
    Bars(u32),
}

impl QuantizeGrid {
    /// Returns the quantization interval in quarter-note beats (`0.0` for [`Self::Immediate`]).
    #[inline]
    #[must_use]
    pub fn interval_beats(self, beats_per_bar: u8) -> f64 {
        let bar = f64::from(beats_per_bar.max(1));
        match self {
            Self::Immediate => 0.0,
            Self::Sixteenth => 0.25,
            Self::Eighth => 0.5,
            Self::Beat => 1.0,
            Self::HalfBar => (bar * 0.5).max(0.5),
            Self::Bar => bar,
            Self::Bars(n) => bar * f64::from(n.max(1)),
        }
    }

    /// Computes the next sample-accurate musical boundary at or after `current_sample`.
    #[inline]
    #[must_use]
    pub fn next_boundary_sample(
        self,
        current_sample: u64,
        sample_rate_hz: f32,
        bpm: f32,
        beats_per_bar: u8,
    ) -> u64 {
        let step_beats = self.interval_beats(beats_per_bar);
        if step_beats <= 0.0 {
            return current_sample;
        }
        let sr = f64::from(sample_rate_hz.max(MIN_SAMPLE_RATE_HZ));
        let safe_bpm = f64::from(bpm.clamp(MIN_BPM, MAX_BPM));
        let samples_per_beat = (sr * 60.0) / safe_bpm;
        let step_samples = (samples_per_beat * step_beats).max(1.0);
        let cur = current_sample as f64;
        let grid_index = libm::ceil(cur / step_samples);
        (grid_index * step_samples) as u64
    }
}

/// Interpolation curve shape for stem fades and parameter automation ramps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RampCurve {
    /// Straight linear interpolation.
    Linear,
    /// Constant-power quarter-sine curve (`sin(t * pi/2)` fade-in / `cos` complement).
    #[default]
    EqualPower,
    /// `C1` Hermite smoothstep (`3t^2 - 2t^3`).
    Smoothstep,
    /// Exponential pitch/cutoff perceptual ramp (falls back to linear if endpoints cross zero).
    Exponential,
}

impl RampCurve {
    /// Evaluates normalized progress `t` in `[0.0, 1.0]` between `start` and `end`.
    #[inline]
    #[must_use]
    pub fn eval(self, start: f32, end: f32, t: f32) -> f32 {
        let u = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => start + (end - start) * u,
            Self::EqualPower => {
                if end >= start {
                    start + (end - start) * libm::sinf(u * FRAC_PI_2)
                } else {
                    end + (start - end) * libm::cosf(u * FRAC_PI_2)
                }
            }
            Self::Smoothstep => {
                let w = u * u * (3.0 - 2.0 * u);
                start + (end - start) * w
            }
            Self::Exponential => {
                if start > 1e-6 && end > 1e-6 {
                    start * libm::powf(end / start, u)
                } else {
                    start + (end - start) * u
                }
            }
        }
    }
}

/// Fixed-size wait-free stem gain/state transition command (`Copy`, zero allocations).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StemTransitionCommand {
    /// Zero-based stem slot index in `AdaptiveStemBus`.
    pub stem_index: u16,
    /// Target linear stem gain (typically `0.0..=2.0`).
    pub target_gain: f32,
    /// Crossfade duration in samples (`0` applies immediately at the boundary).
    pub fade_samples: u32,
    /// Musical quantization grid for firing this transition.
    pub quantize: QuantizeGrid,
    /// Interpolation curve used during the fade.
    pub curve: RampCurve,
    /// Optional opaque game music state tag recorded once fired.
    pub state_id: u32,
}

/// Fixed-size wait-free parameter automation ramp command (`Copy`, zero strings on RT thread).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParamAutomationCommand {
    /// Pre-resolved numeric parameter handle index.
    pub handle_id: u32,
    /// Target parameter value in engine/user units.
    pub target_value: f32,
    /// Ramp duration in samples (`0` snaps immediately at the boundary).
    pub ramp_samples: u32,
    /// Musical quantization grid for starting the ramp.
    pub quantize: QuantizeGrid,
    /// Interpolation curve used during the ramp.
    pub curve: RampCurve,
}

/// Wait-free message sent from gameplay/UI threads into [`AdaptiveStemBus`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AdaptiveCommand {
    /// Schedules a beat/bar-quantized stem crossfade.
    StemTransition(StemTransitionCommand),
    /// Schedules a beat/bar-quantized parameter automation ramp.
    ParamRamp(ParamAutomationCommand),
    /// Updates tempo and time-signature numerator without allocating.
    SetTempo { bpm: f32, beats_per_bar: u8 },
}

#[derive(Debug, Clone, Copy)]
struct RampSlot {
    prev_current: f32,
    current: f32,
    start: f32,
    target: f32,
    elapsed: u32,
    duration: u32,
    curve: RampCurve,
    active: bool,
    initialized: bool,
    handle_id: u32,
}

impl RampSlot {
    const fn new(initial: f32) -> Self {
        Self {
            prev_current: initial,
            current: initial,
            start: initial,
            target: initial,
            elapsed: 0,
            duration: 0,
            curve: RampCurve::EqualPower,
            active: false,
            initialized: false,
            handle_id: 0,
        }
    }

    #[inline]
    const fn begin(&mut self, target: f32, duration: u32, curve: RampCurve) {
        let safe_target = if target.is_finite() {
            target
        } else {
            self.current
        };
        if duration == 0 || !self.initialized {
            self.prev_current = safe_target;
            self.current = safe_target;
            self.start = safe_target;
            self.target = safe_target;
            self.elapsed = 0;
            self.duration = 0;
            self.active = false;
            self.initialized = true;
            return;
        }
        self.start = self.current;
        self.target = safe_target;
        self.elapsed = 0;
        self.duration = duration;
        self.curve = curve;
        self.active = true;
    }

    #[inline]
    fn advance(&mut self, samples: u32) -> bool {
        if !self.active {
            return false;
        }
        self.elapsed = self.elapsed.saturating_add(samples);
        if self.elapsed >= self.duration {
            self.current = self.target;
            self.active = false;
        } else {
            let t = (self.elapsed as f32) / (self.duration.max(1) as f32);
            self.current = self.curve.eval(self.start, self.target, t);
        }
        true
    }
}

#[derive(Debug, Clone, Copy)]
enum PendingKind {
    Empty,
    Stem(StemTransitionCommand),
    Param(ParamAutomationCommand),
}

#[derive(Debug, Clone, Copy)]
struct PendingEvent {
    fire_sample: u64,
    kind: PendingKind,
}

impl PendingEvent {
    const EMPTY: Self = Self {
        fire_sample: u64::MAX,
        kind: PendingKind::Empty,
    };
}

/// Wait-free, zero-allocation adaptive stem mixer and quantized parameter ramp scheduler.
#[derive(Debug)]
pub struct AdaptiveStemBus<
    const MAX_STEMS: usize,
    const MAX_PARAMS: usize,
    const MAX_PENDING: usize,
> {
    sample_rate_hz: f32,
    bpm: f32,
    beats_per_bar: u8,
    current_sample: u64,
    active_state_id: u32,
    stems: [RampSlot; MAX_STEMS],
    params: [RampSlot; MAX_PARAMS],
    param_count: usize,
    pending: [PendingEvent; MAX_PENDING],
    cmd_rx: Option<rtrb::Consumer<AdaptiveCommand>>,
    dropped_pending_count: u64,
}

impl<const MAX_STEMS: usize, const MAX_PARAMS: usize, const MAX_PENDING: usize>
    AdaptiveStemBus<MAX_STEMS, MAX_PARAMS, MAX_PENDING>
{
    /// Creates a new bus with all stem gains initialized to `0.0` (call [`Self::set_stem_gain_immediate`]
    /// for initial active stems).
    #[must_use]
    pub fn new(sample_rate_hz: f32, bpm: f32, beats_per_bar: u8) -> Self {
        let mut stems = [RampSlot::new(0.0); MAX_STEMS];
        for s in &mut stems {
            s.initialized = true;
        }
        Self {
            sample_rate_hz: sample_rate_hz.max(MIN_SAMPLE_RATE_HZ),
            bpm: bpm.clamp(MIN_BPM, MAX_BPM),
            beats_per_bar: beats_per_bar.max(1),
            current_sample: 0,
            active_state_id: 0,
            stems,
            params: [RampSlot::new(0.0); MAX_PARAMS],
            param_count: 0,
            pending: [PendingEvent::EMPTY; MAX_PENDING],
            cmd_rx: None,
            dropped_pending_count: 0,
        }
    }

    /// Creates a bus paired with a wait-free SPSC [`rtrb::Producer<AdaptiveCommand>`] for RT-safe control.
    #[must_use]
    pub fn with_channel(
        sample_rate_hz: f32,
        bpm: f32,
        beats_per_bar: u8,
        ring_capacity: usize,
    ) -> (Self, rtrb::Producer<AdaptiveCommand>) {
        let (tx, rx) = rtrb::RingBuffer::new(ring_capacity.max(8));
        let mut bus = Self::new(sample_rate_hz, bpm, beats_per_bar);
        bus.cmd_rx = Some(rx);
        (bus, tx)
    }

    /// Sets a stem's linear gain immediately (useful during initialization).
    pub fn set_stem_gain_immediate(&mut self, stem_index: usize, gain: f32) {
        if let Some(slot) = self.stems.get_mut(stem_index) {
            let g = if gain.is_finite() {
                gain.clamp(0.0, 4.0)
            } else {
                0.0
            };
            slot.initialized = true;
            slot.begin(g, 0, RampCurve::Linear);
        }
    }

    /// Seeds the initial value of a parameter handle so its first quantized ramp glides smoothly.
    pub fn seed_param(&mut self, handle_id: u32, initial_value: f32) -> bool {
        if let Some(slot) = self.find_or_alloc_param_slot(handle_id) {
            slot.initialized = true;
            slot.begin(initial_value, 0, RampCurve::Linear);
            true
        } else {
            false
        }
    }

    /// Enqueues a command directly (for single-threaded / deterministic offline rendering).
    pub fn schedule_command(&mut self, cmd: AdaptiveCommand) {
        match cmd {
            AdaptiveCommand::SetTempo { bpm, beats_per_bar } => {
                if bpm.is_finite() {
                    self.bpm = bpm.clamp(MIN_BPM, MAX_BPM);
                }
                self.beats_per_bar = beats_per_bar.max(1);
            }
            AdaptiveCommand::StemTransition(tr) => {
                let fire = tr.quantize.next_boundary_sample(
                    self.current_sample,
                    self.sample_rate_hz,
                    self.bpm,
                    self.beats_per_bar,
                );
                self.insert_pending(fire, PendingKind::Stem(tr));
            }
            AdaptiveCommand::ParamRamp(pr) => {
                let fire = pr.quantize.next_boundary_sample(
                    self.current_sample,
                    self.sample_rate_hz,
                    self.bpm,
                    self.beats_per_bar,
                );
                self.insert_pending(fire, PendingKind::Param(pr));
            }
        }
    }

    /// Drains the wait-free command ring, fires events whose beat/bar boundary lies within
    /// `[current_sample, current_sample + frames]`, advances active fades/ramps, and invokes
    /// `on_param(handle_id, value)` for each updated parameter with zero heap allocations.
    pub fn advance_block(&mut self, frames: usize, mut on_param: impl FnMut(u32, f32)) {
        if let Some(mut rx) = self.cmd_rx.take() {
            while let Ok(cmd) = rx.pop() {
                self.schedule_command(cmd);
            }
            self.cmd_rx = Some(rx);
        }

        for stem in &mut self.stems {
            stem.prev_current = stem.current;
        }

        let block_end = self.current_sample.saturating_add(frames as u64);
        for idx in 0..MAX_PENDING {
            let ev = self.pending[idx];
            if matches!(ev.kind, PendingKind::Empty) || ev.fire_sample > block_end {
                continue;
            }
            self.pending[idx] = PendingEvent::EMPTY;
            match ev.kind {
                PendingKind::Empty => {}
                PendingKind::Stem(tr) => {
                    if let Some(slot) = self.stems.get_mut(usize::from(tr.stem_index)) {
                        let safe_gain = if tr.target_gain.is_finite() {
                            tr.target_gain.clamp(0.0, 4.0)
                        } else {
                            0.0
                        };
                        slot.begin(safe_gain, tr.fade_samples, tr.curve);
                        if tr.state_id != 0 {
                            self.active_state_id = tr.state_id;
                        }
                    }
                }
                PendingKind::Param(pr) => {
                    if let Some(slot) = self.find_or_alloc_param_slot(pr.handle_id) {
                        slot.begin(pr.target_value, pr.ramp_samples, pr.curve);
                        if !slot.active {
                            on_param(slot.handle_id, slot.current);
                        }
                    }
                }
            }
        }

        let step = match u32::try_from(frames) {
            Ok(v) => v,
            Err(err) => {
                crate::logging::warn!("AdaptiveStemBus frame count overflowed u32: {err}");
                u32::MAX
            }
        };
        for stem in &mut self.stems {
            stem.advance(step);
        }
        for i in 0..self.param_count {
            if self.params[i].advance(step) {
                on_param(self.params[i].handle_id, self.params[i].current);
            }
        }
        self.current_sample = block_end;
    }

    /// Sums stereo stem slices into `(out_l, out_r)` using portable SIMD (`wide::f32x4`) scaling
    /// and per-sample gain ramping during active fades, skipping silent stems for zero wasted CPU.
    pub fn mix_stereo_stems_simd(
        &self,
        stem_inputs: &[(&[f32], &[f32])],
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        let frames = out_l.len().min(out_r.len());
        out_l[..frames].fill(0.0);
        out_r[..frames].fill(0.0);
        let count = stem_inputs.len().min(MAX_STEMS);
        for (idx, &(in_l, in_r)) in stem_inputs.iter().enumerate().take(count) {
            let g0 = self.stems[idx].prev_current;
            let g1 = self.stems[idx].current;
            if g0 <= 1e-6 && g1 <= 1e-6 {
                continue;
            }
            let n = frames.min(in_l.len()).min(in_r.len());
            accumulate_ramped_simd(&mut out_l[..n], &in_l[..n], g0, g1);
            accumulate_ramped_simd(&mut out_r[..n], &in_r[..n], g0, g1);
        }
    }

    /// Returns linear gain for `stem_index` at the start of the most recent `advance_block`
    /// (equals [`Self::stem_gain`] except during an active smooth crossfade).
    #[inline]
    #[must_use]
    pub fn stem_gain_prev(&self, stem_index: usize) -> f32 {
        self.stems.get(stem_index).map_or(0.0, |s| s.prev_current)
    }

    /// Returns current linear gain for `stem_index` (`0.0` if out of bounds).
    #[inline]
    #[must_use]
    pub fn stem_gain(&self, stem_index: usize) -> f32 {
        self.stems.get(stem_index).map_or(0.0, |s| s.current)
    }

    /// Returns the most recently committed music state ID.
    #[inline]
    #[must_use]
    pub const fn active_state_id(&self) -> u32 {
        self.active_state_id
    }

    /// Returns current musical position in beats since bus start.
    #[inline]
    #[must_use]
    pub fn current_beat(&self) -> f64 {
        let sr = f64::from(self.sample_rate_hz.max(MIN_SAMPLE_RATE_HZ));
        let bpm = f64::from(self.bpm.clamp(MIN_BPM, MAX_BPM));
        ((self.current_sample as f64) / sr) * (bpm / 60.0)
    }

    /// Returns total elapsed audio samples.
    #[inline]
    #[must_use]
    pub const fn current_sample(&self) -> u64 {
        self.current_sample
    }

    /// Returns number of pending events dropped due to `MAX_PENDING` saturation.
    #[inline]
    #[must_use]
    pub const fn dropped_pending_count(&self) -> u64 {
        self.dropped_pending_count
    }

    fn insert_pending(&mut self, fire_sample: u64, kind: PendingKind) {
        // Coalesce identical stem/param targets already queued to prevent queue buildup.
        for slot in &mut self.pending {
            let same_target = match (slot.kind, kind) {
                (PendingKind::Stem(a), PendingKind::Stem(b)) => a.stem_index == b.stem_index,
                (PendingKind::Param(a), PendingKind::Param(b)) => a.handle_id == b.handle_id,
                _ => false,
            };
            if same_target {
                *slot = PendingEvent { fire_sample, kind };
                return;
            }
        }
        for slot in &mut self.pending {
            if matches!(slot.kind, PendingKind::Empty) {
                *slot = PendingEvent { fire_sample, kind };
                return;
            }
        }
        self.dropped_pending_count = self.dropped_pending_count.saturating_add(1);
    }

    fn find_or_alloc_param_slot(&mut self, handle_id: u32) -> Option<&mut RampSlot> {
        for i in 0..self.param_count {
            if self.params[i].handle_id == handle_id {
                return Some(&mut self.params[i]);
            }
        }
        if self.param_count < MAX_PARAMS {
            let idx = self.param_count;
            self.param_count += 1;
            self.params[idx] = RampSlot::new(0.0);
            self.params[idx].handle_id = handle_id;
            return Some(&mut self.params[idx]);
        }
        None
    }
}
