//! Deterministic virtual full-duplex [`HwDriver`] with loopback delay simulation (`no_std`).
//!
//! Supports scripted input injection and sample-accurate hardware loopback delay lines.

use alloc::{collections::VecDeque, sync::Arc, vec, vec::Vec};
use core::{
    fmt,
    sync::atomic::{AtomicBool, Ordering},
};

use super::{
    latency::{HwLatencyEstimate, compute_hw_latency_estimate},
    options::{HwBackendKind, HwDuplexMode, HwOptions},
    traits::{HwCallbackMeta, HwDriver, HwRenderCallback},
};

/// Virtual full-duplex hardware audio driver for deterministic testing and headless execution.
///
/// Supports both:
/// - **Scripted input injection** via [`Self::push_input_samples`]
/// - **Exact hardware loopback delay** via [`Self::set_loopback_delay_frames`] (including
///   gain attenuation and polarity inversion for end-to-end MTDM calibration tests)
pub struct HeadlessHwDriver<F: HwRenderCallback> {
    options: HwOptions,
    callback: F,
    input_scratch: Vec<f32>,
    output_scratch: Vec<f32>,
    scripted_input: VecDeque<f32>,
    loopback_ring: Vec<f32>,
    loopback_read_frame: usize,
    loopback_write_frame: usize,
    loopback_queued_frames: usize,
    loopback_delay_frames: Option<usize>,
    loopback_gain: f32,
    cycle_index: u64,
    xrun_count: u64,
    stop_requested: Arc<AtomicBool>,
}

impl<F: HwRenderCallback> fmt::Debug for HeadlessHwDriver<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeadlessHwDriver")
            .field("options", &self.options)
            .field("cycle_index", &self.cycle_index)
            .field("xrun_count", &self.xrun_count)
            .field("loopback_delay_frames", &self.loopback_delay_frames)
            .field("loopback_gain", &self.loopback_gain)
            .field("stopped", &self.stop_requested.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl<F: HwRenderCallback> HeadlessHwDriver<F> {
    /// Creates a new deterministic headless full-duplex driver for `options` and `callback`.
    #[must_use]
    pub fn new(options: &HwOptions, callback: F) -> Self {
        let mut validated = options.validated();
        validated.backend = HwBackendKind::Headless;
        let frames = validated.period_frames as usize;
        let in_ch = validated.input_channels as usize;
        let out_ch = validated.output_channels as usize;
        Self {
            options: validated,
            callback,
            input_scratch: vec![0.0_f32; frames * in_ch],
            output_scratch: vec![0.0_f32; frames * out_ch],
            scripted_input: VecDeque::new(),
            loopback_ring: Vec::new(),
            loopback_read_frame: 0,
            loopback_write_frame: 0,
            loopback_queued_frames: 0,
            loopback_delay_frames: None,
            loopback_gain: 1.0,
            cycle_index: 0,
            xrun_count: 0,
            stop_requested: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Queues interleaved hardware input samples (`input_channels` per frame) to be delivered
    /// on subsequent [`Self::process_cycle`] calls.
    pub fn push_input_samples(&mut self, samples: &[f32]) {
        self.scripted_input.extend(samples.iter().copied());
    }

    /// Configures a deterministic sample-accurate hardware loopback delay line from output back
    /// into hardware input with linear `gain` (negative values invert polarity).
    ///
    /// Causal block-at-a-time loopback requires `delay_frames >= period_frames`; smaller values
    /// are clamped up to `period_frames`.
    pub fn set_loopback_delay_frames(&mut self, delay_frames: usize, gain: f32) {
        let period = self.options.period_frames as usize;
        let effective_delay = delay_frames.max(period);
        let in_ch = usize::from(self.options.input_channels).max(1);
        let capacity_frames = effective_delay + period;
        self.loopback_ring.clear();
        self.loopback_ring.resize(capacity_frames * in_ch, 0.0_f32);
        self.loopback_read_frame = 0;
        self.loopback_write_frame = effective_delay % capacity_frames;
        self.loopback_queued_frames = effective_delay;
        self.loopback_delay_frames = Some(effective_delay);
        self.loopback_gain = gain;
    }

    /// Disables the virtual loopback cable and clears buffered loopback samples.
    pub fn clear_loopback(&mut self) {
        self.loopback_delay_frames = None;
        self.loopback_ring.clear();
        self.loopback_read_frame = 0;
        self.loopback_write_frame = 0;
        self.loopback_queued_frames = 0;
    }

    /// Returns the effective loopback delay in frames if loopback is enabled.
    #[must_use]
    pub const fn loopback_delay_frames(&self) -> Option<usize> {
        self.loopback_delay_frames
    }

    /// Increments the simulated xrun counter.
    pub const fn inject_xrun(&mut self) {
        self.xrun_count = self.xrun_count.saturating_add(1);
    }

    /// Returns the total number of completed render cycles.
    #[must_use]
    pub const fn cycles_completed(&self) -> u64 {
        self.cycle_index
    }

    /// Returns the interleaved output samples rendered during the most recent cycle.
    #[must_use]
    pub fn last_output(&self) -> &[f32] {
        &self.output_scratch
    }

    /// Executes one deterministic full-duplex hardware cycle and returns the rendered interleaved
    /// output slice (`period_frames * output_channels`).
    ///
    /// Returns an empty slice once [`Self::stop`] or [`Self::stop_signaller`] has been raised.
    pub fn process_cycle(&mut self) -> &[f32] {
        if self.stop_requested.load(Ordering::Acquire) {
            self.output_scratch.fill(0.0);
            return &[];
        }

        let frames = self.options.period_frames as usize;
        let in_ch = usize::from(self.options.input_channels);
        let out_ch = usize::from(self.options.output_channels);

        let has_input = self.options.duplex_mode == HwDuplexMode::FullDuplex && in_ch > 0;
        if has_input {
            self.fill_cycle_input(frames, in_ch);
        }

        self.output_scratch.fill(0.0);
        let meta = HwCallbackMeta {
            frames,
            sample_rate_hz: self.options.sample_rate_hz,
            input_channels: in_ch,
            output_channels: out_ch,
            cycle_index: self.cycle_index,
            xrun_count: self.xrun_count,
        };
        let input_slice = if has_input {
            Some(self.input_scratch.as_slice())
        } else {
            None
        };
        (self.callback)(&mut self.output_scratch, input_slice, meta);

        if has_input && self.loopback_delay_frames.is_some() {
            self.push_output_to_loopback(frames, in_ch, out_ch);
        }

        self.cycle_index = self.cycle_index.saturating_add(1);
        &self.output_scratch
    }

    fn fill_cycle_input(&mut self, frames: usize, in_ch: usize) {
        self.input_scratch.fill(0.0);
        if self.loopback_delay_frames.is_some() && !self.loopback_ring.is_empty() {
            let cap_frames = self.loopback_ring.len() / in_ch;
            let gain = self.loopback_gain;
            for f in 0..frames {
                if self.loopback_queued_frames == 0 {
                    break;
                }
                let src_base = self.loopback_read_frame * in_ch;
                let dst_base = f * in_ch;
                for c in 0..in_ch {
                    self.input_scratch[dst_base + c] = self.loopback_ring[src_base + c] * gain;
                }
                self.loopback_read_frame = (self.loopback_read_frame + 1) % cap_frames;
                self.loopback_queued_frames -= 1;
            }
        }
        if !self.scripted_input.is_empty() {
            for sample in &mut self.input_scratch {
                if let Some(val) = self.scripted_input.pop_front() {
                    *sample += val;
                } else {
                    break;
                }
            }
        }
    }

    fn push_output_to_loopback(&mut self, frames: usize, in_ch: usize, out_ch: usize) {
        if self.loopback_ring.is_empty() || in_ch == 0 || out_ch == 0 {
            return;
        }
        let cap_frames = self.loopback_ring.len() / in_ch;
        for f in 0..frames {
            let src_base = f * out_ch;
            let dst_base = self.loopback_write_frame * in_ch;
            for c in 0..in_ch {
                let src_ch = c.min(out_ch - 1);
                self.loopback_ring[dst_base + c] = self.output_scratch[src_base + src_ch];
            }
            self.loopback_write_frame = (self.loopback_write_frame + 1) % cap_frames;
            if self.loopback_queued_frames < cap_frames {
                self.loopback_queued_frames += 1;
            } else {
                self.loopback_read_frame = (self.loopback_read_frame + 1) % cap_frames;
            }
        }
    }
}

impl<F: HwRenderCallback> HwDriver for HeadlessHwDriver<F> {
    fn backend_kind(&self) -> HwBackendKind {
        HwBackendKind::Headless
    }

    fn sample_rate(&self) -> u32 {
        self.options.sample_rate_hz
    }

    fn period_frames(&self) -> u32 {
        self.options.period_frames
    }

    fn input_channels(&self) -> u16 {
        self.options.input_channels
    }

    fn output_channels(&self) -> u16 {
        self.options.output_channels
    }

    fn xrun_count(&self) -> u64 {
        self.xrun_count
    }

    fn latency_estimate(&self) -> HwLatencyEstimate {
        compute_hw_latency_estimate(
            self.options.period_frames,
            self.options.nperiods,
            self.options.duplex_mode,
            self.options.calibrated_input_latency_frames,
            self.options.calibrated_output_latency_frames,
        )
    }

    fn stop_signaller(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.stop_requested)
    }

    fn stop(&mut self) {
        self.stop_requested.store(true, Ordering::Release);
    }
}
