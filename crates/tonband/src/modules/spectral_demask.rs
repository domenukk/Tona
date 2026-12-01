//! Realtime multi-band spectral de-masking node.
//!
//! Applies dynamic frequency carving to the main signal using a sidechain trigger
//! to eliminate masking in the low, mid, and high bands transparently.

use alloc::{vec, vec::Vec};

use audio_engine_macros::audio_node;

use crate::{
    buffer_pool::AudioBufferPool,
    dsp::spectral_demask::SpectralDemask,
    graph::{
        ProcessContext, buffers::audio_buffer::AudioBufferExt, parameter::GraphParameterSmoother,
    },
};

/// Multi-band dynamic spectral de-masking node.
#[audio_node]
#[node(name = "SpectralDemask", doc = "docs/modules/spectral_demask.md")]
#[inputs(
    in_signal(Audio, required, doc = "Main Audio Input"),
    sidechain(Audio, doc = "Sidechain Trigger Audio"),
    amount(
        Control,
        default = 0.75,
        min = 0.0,
        max = 1.0,
        label = "Amount",
        doc = "Demasking strength (0.0 = bypass, 1.0 = full)"
    ),
    bypass(Control, default = 0.0, min = 0.0, max = 1.0, doc = "Bypass demasking")
)]
#[outputs(out(Audio, required, doc = "Audio Out"))]
#[derive(Debug, Clone)]
pub struct SpectralDemaskNode {
    /// Demasking strength (0.0 = bypass, 1.0 = full).
    pub amount: f32,
    /// Bypass toggle (0.0 = active, 1.0 = bypassed).
    pub bypass: f32,
    sample_rate: f32,
    channels: Vec<SpectralDemask>,
    /// Smoothed effective amount (`amount`, or 0 while bypassed), two-stage for C1 continuity.
    amount_smoother: GraphParameterSmoother,
    amount_post_smoother: GraphParameterSmoother,
    smoother_initialized: bool,
    /// True while processing is skipped; filter and envelope state are reset on re-entry.
    dormant: bool,
}

/// Effective amounts at or below this apply no cut, so processing can stop.
const MIN_ACTIVE_AMOUNT: f32 = 1e-5;
/// Smoothing time constant in milliseconds per stage for `amount` / `bypass` transitions.
const AMOUNT_SMOOTHING_TIME_MS: f32 = 12.0;
/// Control values above this switch `bypass` on.
const BYPASS_THRESHOLD: f32 = 0.5;

impl Default for SpectralDemaskNode {
    fn default() -> Self {
        Self {
            amount: 0.75,
            bypass: 0.0,
            sample_rate: crate::constants::DEFAULT_SAMPLE_RATE,
            channels: vec![SpectralDemask::new(), SpectralDemask::new()],
            amount_smoother: GraphParameterSmoother::with_time_ms(0.75, AMOUNT_SMOOTHING_TIME_MS),
            amount_post_smoother: GraphParameterSmoother::with_time_ms(
                0.75,
                AMOUNT_SMOOTHING_TIME_MS,
            ),
            smoother_initialized: false,
            dormant: false,
        }
    }
}

impl SpectralDemaskNode {
    /// Resets filter and envelope follower state across all channels.
    pub fn reset_impl(&mut self) {
        for ch in &mut self.channels {
            ch.reset();
        }
        self.amount_smoother.reset(self.amount);
        self.amount_post_smoother.reset(self.amount);
        self.smoother_initialized = false;
        self.dormant = false;
    }

    /// Amount the cut should fade to: `amount`, or 0 while bypassed.
    fn effective_amount(&self) -> f32 {
        if self.bypass > BYPASS_THRESHOLD {
            0.0
        } else {
            self.amount
        }
    }

    /// True when the output equals the input: the smoothed amount has settled at
    /// (near) zero, or no sidechain is connected and every band envelope has decayed.
    fn is_transparent(&self, has_sidechain: bool) -> bool {
        let faded_out = self.amount_smoother.is_settled()
            && self.amount_post_smoother.is_settled()
            && self.amount_post_smoother.current() <= MIN_ACTIVE_AMOUNT;
        let released = !has_sidechain && self.channels.iter().all(SpectralDemask::is_idle);
        faded_out || released
    }

    pub(crate) fn process(
        &mut self,
        inputs: SpectralDemaskNodeInputs,
        outputs: &mut SpectralDemaskNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let mut audio_buf = inputs
            .in_signal
            .unwrap_or_zeroed(frames, context.channels, pool);

        if frames == 0 {
            if let Some(sc) = inputs.sidechain {
                pool.return_audio_buffer(sc);
            }
            outputs.set_out(audio_buf, pool);
            return;
        }

        let channels = context.channels;
        let new_sr = context.sample_rate as f32;
        if (new_sr - self.sample_rate).abs() > 1.0 {
            self.sample_rate = new_sr;
            self.amount_smoother.set_sample_rate(self.sample_rate);
            self.amount_post_smoother.set_sample_rate(self.sample_rate);
            for ch in &mut self.channels {
                ch.set_sample_rate(self.sample_rate);
            }
        }

        while self.channels.len() < channels {
            let mut d = SpectralDemask::new();
            d.set_sample_rate(self.sample_rate);
            self.channels.push(d);
        }

        self.amount = inputs.amount.base();
        self.bypass = inputs.bypass.base();
        let target = self.effective_amount();
        let snap_inactive_while_idle = target <= MIN_ACTIVE_AMOUNT
            && (self.dormant || self.channels.iter().all(SpectralDemask::is_idle));
        if !self.smoother_initialized || snap_inactive_while_idle {
            self.amount_smoother.reset(target);
            self.amount_post_smoother.reset(target);
            self.smoother_initialized = true;
        }
        self.amount_smoother.set_target(target);

        let mut sidechain = inputs.sidechain;
        if self.is_transparent(sidechain.is_some()) {
            self.dormant = true;
            if let Some(sc) = sidechain {
                pool.return_audio_buffer(sc);
            }
            outputs.set_out(audio_buf, pool);
            return;
        }
        if self.dormant {
            for ch in &mut self.channels {
                ch.reset();
            }
            self.dormant = false;
        }

        if let Some(sc) = sidechain.as_mut() {
            sc.bake_gain();
        }
        // A missing sidechain reads as silence, so the envelopes release smoothly.
        let sc_view = sidechain
            .as_ref()
            .map(|sc| (sc.as_raw(), sc.channels().max(1)));
        let sidechain_sample = |frame: usize, ch: usize| {
            sc_view.map_or(0.0, |(raw, sc_channels)| {
                raw.get(frame * sc_channels + ch.min(sc_channels - 1))
                    .copied()
                    .unwrap_or(0.0)
            })
        };
        let out_raw = audio_buf.as_raw_mut();
        for frame_idx in 0..frames {
            let stage1 = self.amount_smoother.next_value();
            self.amount_post_smoother.set_target(stage1);
            let cur_amount = self.amount_post_smoother.next_value();
            for (ch_idx, processor) in self.channels.iter_mut().enumerate().take(channels) {
                let idx = frame_idx * channels + ch_idx;
                if let Some(sample) = out_raw.get_mut(idx) {
                    *sample =
                        processor.process(*sample, sidechain_sample(frame_idx, ch_idx), cur_amount);
                }
            }
        }

        if let Some(sc) = sidechain {
            pool.return_audio_buffer(sc);
        }
        outputs.set_out(audio_buf, pool);
    }
}
