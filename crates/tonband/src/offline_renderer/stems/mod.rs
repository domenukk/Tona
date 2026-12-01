//! Single-pass streaming multi-stem offline bounce and pre-fader freeze (`Wave 4B` / `ML.106b`).
//!
//! Evaluates the union dependency graph once per block, simultaneously tapping every requested
//! stem's node output buffer (or multi-tap stem group) into bounded O(1)-RAM per-stem resamplers,
//! equal-power pan extractors, peak limiters, and streaming writers or callback sinks.

mod extract;

use alloc::{string::String, vec, vec::Vec};
use core::sync::atomic::{AtomicBool, Ordering};

use self::extract::{
    StemPassRestoreState, StemTapGroup, apply_limiter_and_measure, extract_stem_taps_interleaved,
};
use crate::{
    engine::AudioThreadState, graph::NodeId, offline_renderer::OfflineRenderContext,
    resample::StreamingLinearResampler,
};

/// Minimum allowed block size (frames) for streaming offline export.
pub const MIN_STREAMING_BLOCK_FRAMES: usize = 128;

/// Default block size (frames) for streaming offline export.
pub const DEFAULT_STREAMING_BLOCK_FRAMES: usize = 512;

/// Maximum allowed block size (frames) for streaming offline export.
pub const MAX_STREAMING_BLOCK_FRAMES: usize = 1024;

/// Minimum sub-block step size (frames) when scheduler-driven control slicing splits a block.
const MIN_DRIVEN_STEP_FRAMES: usize = 1;

/// Output frame chunk capacity per resampler step.
const RESAMPLER_OUT_CHUNK_FRAMES: usize = 128;

/// Maximum channels supported by [`StreamingLinearResampler`].
const MAX_RESAMPLER_CHANNELS: usize = 16;

/// Minimum sample-rate delta (Hz) before activating sample-rate conversion.
const RESAMPLE_RATE_DIFF_THRESHOLD_HZ: f64 = 1.0;

/// Maximum zero-padding tail frames appended at EOF to satisfy fractional rounding.
const MAX_EOF_PAD_FRAMES: usize = 64;

/// Minimum channel count used when extracting stem audio blocks.
const MIN_STEM_CHANNELS: usize = 1;

/// Minimum positive sample rate (Hz) used when reporting output sample rates.
const MIN_SAMPLE_RATE_HZ: f64 = 1.0;

/// Specification of a single stem tapped during a single-pass multi-stem offline bounce.
#[derive(Debug, Clone, PartialEq)]
pub struct StemTapSpec {
    /// Logical stem identifier (for example `"drums"`, `"bass"`, `"master"`).
    pub stem_id: String,
    /// Primary graph node whose output is tapped for this stem.
    pub tap_node_id: NodeId,
    /// Output port index on the tapped node (`0` for primary audio output).
    pub output_port: usize,
    /// Whether to include the track fader in the rendered stem (`false` enables pre-fader freeze).
    pub apply_fader: bool,
    /// Optional explicit pre-fader node tapped when `apply_fader == false` so the post-fader node
    /// continues feeding downstream buses (such as master) with live gain and pan intact.
    pub pre_fader_node_id: Option<NodeId>,
    /// Optional per-stem output sample rate override (Hz); `None` preserves the engine rate.
    pub target_sample_rate: Option<f32>,
    /// Optional peak limiter ceiling in linear amplitude (e.g. `0.891` for `-1 dBFS`).
    pub limiter_ceiling: Option<f32>,
}

impl StemTapSpec {
    /// Returns the graph node that will be tapped for this stem.
    #[must_use]
    pub const fn effective_tap_node_id(&self) -> NodeId {
        if !self.apply_fader
            && let Some(pre_id) = self.pre_fader_node_id
        {
            pre_id
        } else {
            self.tap_node_id
        }
    }
}

/// Multi-node logical stem specification summing one primary [`StemTapSpec`] with zero or more
/// additional `(node_id, output_port)` tail nodes feeding the same mixer channel (`ML.106b`).
#[derive(Debug, Clone, PartialEq)]
pub struct MultiTapStemSpec {
    /// Primary stem configuration (resampling, limiter, fader behavior, and first tap node).
    pub primary: StemTapSpec,
    /// Additional `(tap_node_id, output_port)` pairs summed linearly into this stem each block
    /// before optional sample-rate conversion and peak limiting.
    pub additional_taps: Vec<(NodeId, usize)>,
}

impl MultiTapStemSpec {
    /// Creates a [`MultiTapStemSpec`] tapping a single [`StemTapSpec`].
    #[must_use]
    pub const fn single(primary: StemTapSpec) -> Self {
        Self {
            primary,
            additional_taps: Vec::new(),
        }
    }

    /// Creates a [`MultiTapStemSpec`] summing `primary` with `additional_taps`.
    #[must_use]
    pub const fn with_additional_taps(
        primary: StemTapSpec,
        additional_taps: Vec<(NodeId, usize)>,
    ) -> Self {
        Self {
            primary,
            additional_taps,
        }
    }
}

/// Per-block scheduler callbacks driving [`OfflineRenderContext::render_multi_tap_stems_single_pass_driven`].
#[derive(Debug)]
pub struct StemPassCallbacks<P, A> {
    /// Invoked before each block with `(state, rendered_frames, max_block_frames)`, returning the
    /// exact frame count (`1..=max_block_frames`) to step on this pass (for control-rate slicing).
    pub prepare_block: P,
    /// Invoked after each block finishes with `(state, rendered_frames_before_block, master_interleaved)`.
    pub after_block: A,
}

/// Summary metrics for one stem exported by a single-pass multi-stem bounce.
#[derive(Debug, Clone, PartialEq)]
pub struct StemBounceResult {
    /// Logical stem identifier copied from [`StemTapSpec::stem_id`].
    pub stem_id: String,
    /// Effective primary node tapped during rendering.
    pub tapped_node_id: NodeId,
    /// Output sample rate written for this stem (Hz).
    pub sample_rate: u32,
    /// Interleaved audio channel count written for this stem.
    pub channels: u16,
    /// Total output-rate frames written for this stem.
    pub frames_written: u64,
    /// Peak absolute linear amplitude observed in the emitted stem audio.
    pub peak_linear: f32,
    /// Root-mean-square linear amplitude across all emitted samples.
    pub rms_linear: f32,
    /// Whether rendering stopped early due to cancellation.
    pub canceled: bool,
}

/// In-memory output for a single stem from [`OfflineRenderContext::render_stems_single_pass_in_memory`].
#[derive(Debug, Clone, PartialEq)]
pub struct InMemoryStemBounce {
    /// Summary metrics for this stem.
    pub result: StemBounceResult,
    /// Interleaved floating-point PCM samples at `result.sample_rate` and `result.channels`.
    pub samples: Vec<f32>,
}

/// Bounded O(1)-RAM streaming resampler stage supporting leading group-delay discard and EOF flush.
#[derive(Debug)]
pub(super) struct StreamingResamplePipe {
    channels: usize,
    engine_rate: f64,
    target_rate: f64,
    resampler: Option<StreamingLinearResampler>,
    discard_remaining_frames: usize,
    source_frames_fed: u64,
    written_output_frames: u64,
    out_scratch: Vec<f32>,
    flush_scratch: Vec<f32>,
}

impl StreamingResamplePipe {
    /// Creates a new streaming resample pipeline for `engine_rate -> target_rate`.
    #[must_use]
    pub(super) fn new(engine_rate: f64, target_rate: f64, channels: usize) -> Self {
        let clamped_ch = channels.clamp(MIN_STEM_CHANNELS, MAX_RESAMPLER_CHANNELS);
        let valid_rates = engine_rate.is_finite()
            && target_rate.is_finite()
            && engine_rate > 0.0
            && target_rate > 0.0;
        let needs_resample =
            valid_rates && libm::fabs(engine_rate - target_rate) >= RESAMPLE_RATE_DIFF_THRESHOLD_HZ;

        if needs_resample {
            let resampler = StreamingLinearResampler::new(engine_rate, target_rate, clamped_ch);
            let discard = resampler.latency_samples();
            Self {
                channels: clamped_ch,
                engine_rate,
                target_rate,
                resampler: Some(resampler),
                discard_remaining_frames: discard,
                source_frames_fed: 0,
                written_output_frames: 0,
                out_scratch: vec![0.0_f32; RESAMPLER_OUT_CHUNK_FRAMES * clamped_ch],
                flush_scratch: Vec::new(),
            }
        } else {
            Self {
                channels: clamped_ch,
                engine_rate,
                target_rate: engine_rate,
                resampler: None,
                discard_remaining_frames: 0,
                source_frames_fed: 0,
                written_output_frames: 0,
                out_scratch: Vec::new(),
                flush_scratch: Vec::new(),
            }
        }
    }

    /// Total output-rate frames emitted so far.
    #[must_use]
    pub(super) const fn written_output_frames(&self) -> u64 {
        self.written_output_frames
    }

    /// Feeds one interleaved block at `engine_rate`, calling `emit` with each output-rate chunk.
    pub(super) fn push_block<E>(
        &mut self,
        input: &[f32],
        mut emit: impl FnMut(&[f32]) -> Result<(), E>,
    ) -> Result<(), E> {
        let ch = self.channels;
        let in_frames = input.len() / ch;
        if in_frames == 0 {
            return Ok(());
        }
        self.source_frames_fed = self.source_frames_fed.saturating_add(in_frames as u64);

        let Some(resampler) = &mut self.resampler else {
            emit(&input[..in_frames * ch])?;
            self.written_output_frames =
                self.written_output_frames.saturating_add(in_frames as u64);
            return Ok(());
        };

        let mut in_offset_frames = 0_usize;
        while in_offset_frames < in_frames {
            let (consumed, produced) = resampler.process(
                &input[in_offset_frames * ch..in_frames * ch],
                &mut self.out_scratch,
            );
            if produced > 0 {
                let discard = self.discard_remaining_frames.min(produced);
                self.discard_remaining_frames -= discard;
                let keep = produced - discard;
                if keep > 0 {
                    emit(&self.out_scratch[discard * ch..(discard + keep) * ch])?;
                    self.written_output_frames =
                        self.written_output_frames.saturating_add(keep as u64);
                }
            }
            if consumed == 0 && produced == 0 {
                break;
            }
            in_offset_frames += consumed;
        }
        Ok(())
    }

    /// Flushes the resampler's EOF filter tail and emits exact phase-aligned remaining frames.
    pub(super) fn finish<E>(
        &mut self,
        mut emit: impl FnMut(&[f32]) -> Result<(), E>,
    ) -> Result<(), E> {
        let Some(resampler) = &mut self.resampler else {
            return Ok(());
        };
        let ch = self.channels;
        let expected_frames =
            libm::round((self.source_frames_fed as f64) * self.target_rate / self.engine_rate)
                .max(0.0) as u64;

        self.flush_scratch.clear();
        let flushed_frames = resampler.flush(&mut self.flush_scratch);
        let mut produced_in_tail = flushed_frames;
        let needed_with_discard = expected_frames.saturating_sub(self.written_output_frames)
            as usize
            + self.discard_remaining_frames;

        let zero_frame = [0.0_f32; MAX_RESAMPLER_CHANNELS];
        let mut pad_steps = 0_usize;
        while produced_in_tail < needed_with_discard && pad_steps < MAX_EOF_PAD_FRAMES {
            let (consumed, produced) = resampler.process(&zero_frame[..ch], &mut self.out_scratch);
            if produced > 0 {
                self.flush_scratch
                    .extend_from_slice(&self.out_scratch[..produced * ch]);
                produced_in_tail += produced;
            }
            if consumed == 0 && produced == 0 {
                break;
            }
            pad_steps += 1;
        }

        let avail_frames = self.flush_scratch.len() / ch;
        let discard = self.discard_remaining_frames.min(avail_frames);
        self.discard_remaining_frames -= discard;
        let after_discard = avail_frames - discard;
        let remaining_needed = expected_frames.saturating_sub(self.written_output_frames) as usize;
        let keep = after_discard.min(remaining_needed);
        if keep > 0 {
            emit(&self.flush_scratch[discard * ch..(discard + keep) * ch])?;
            self.written_output_frames = self.written_output_frames.saturating_add(keep as u64);
        }
        Ok(())
    }
}

/// Per-stem streaming state maintained during a single-pass multi-stem render.
struct StemRuntimeState<'a> {
    stem_id: String,
    tapped_node_id: NodeId,
    output_port: usize,
    additional_taps: &'a [(NodeId, usize)],
    output_sample_rate: u32,
    limiter_ceiling: Option<f32>,
    resample_pipe: StreamingResamplePipe,
    peak_linear: f32,
    sum_sq: f64,
    emitted_samples: u64,
}

impl<'a> StemRuntimeState<'a> {
    fn new(group: StemTapGroup<'a>, engine_sample_rate: f64, channels: usize) -> Self {
        let spec = group.primary;
        let target_sr_f64 = spec
            .target_sample_rate
            .filter(|sr| sr.is_finite() && *sr > 0.0)
            .map_or(engine_sample_rate, f64::from);
        let output_sample_rate = libm::round(target_sr_f64).max(MIN_SAMPLE_RATE_HZ) as u32;
        let limiter_ceiling = spec.limiter_ceiling.filter(|c| c.is_finite() && *c > 0.0);

        Self {
            stem_id: spec.stem_id.clone(),
            tapped_node_id: spec.effective_tap_node_id(),
            output_port: spec.output_port,
            additional_taps: group.additional_taps,
            output_sample_rate,
            limiter_ceiling,
            resample_pipe: StreamingResamplePipe::new(engine_sample_rate, target_sr_f64, channels),
            peak_linear: 0.0,
            sum_sq: 0.0,
            emitted_samples: 0,
        }
    }

    #[must_use]
    fn into_result(self, channels: u16, canceled: bool) -> StemBounceResult {
        let rms_linear = if self.emitted_samples > 0 {
            libm::sqrt(self.sum_sq / (self.emitted_samples as f64)) as f32
        } else {
            0.0
        };
        StemBounceResult {
            stem_id: self.stem_id,
            tapped_node_id: self.tapped_node_id,
            sample_rate: self.output_sample_rate,
            channels,
            frames_written: self.resample_pipe.written_output_frames(),
            peak_linear: self.peak_linear,
            rms_linear,
            canceled,
        }
    }
}

/// Parameters controlling block sizing and cancellation for [`OfflineRenderContext::run_stems_group_pass`].
struct StemPassSchedule<'a> {
    total_frames: u64,
    block_size: usize,
    cancel: Option<&'a AtomicBool>,
}

impl OfflineRenderContext {
    /// Unified single-pass multi-stem render core shared across scheduler-driven, multi-tap,
    /// streaming WAV, and `no_std` in-memory exports.
    fn run_stems_group_pass<E, P, A>(
        &mut self,
        groups: &[StemTapGroup<'_>],
        schedule: StemPassSchedule<'_>,
        mut callbacks: StemPassCallbacks<P, A>,
        mut emit_stem_samples: impl FnMut(usize, &[f32]) -> Result<(), E>,
    ) -> Result<Vec<StemBounceResult>, E>
    where
        P: FnMut(&mut AudioThreadState, u64, usize) -> usize,
        A: FnMut(&mut AudioThreadState, u64, &[f32]) -> Result<(), E>,
    {
        if groups.is_empty() {
            return Ok(Vec::new());
        }

        let clamped_block = schedule
            .block_size
            .clamp(MIN_STREAMING_BLOCK_FRAMES, MAX_STREAMING_BLOCK_FRAMES);
        let engine_sr = self.state.sample_rate;
        let channels = self.state.hardware_channels.max(MIN_STEM_CHANNELS);
        let channels_u16 = channels.min(usize::from(u16::MAX)) as u16;

        let receiver = self.command_receiver();
        self.state.process_incoming_commands(&receiver);

        let restore_guard = StemPassRestoreState::prepare(&mut self.state, groups);
        let mut stem_states: Vec<StemRuntimeState<'_>> = groups
            .iter()
            .copied()
            .map(|group| StemRuntimeState::new(group, engine_sr, channels))
            .collect();

        let max_scratch_len = clamped_block * channels;
        let mut master_block_scratch = vec![0.0_f32; max_scratch_len];
        let mut tap_block_scratch = vec![0.0_f32; max_scratch_len];
        let mut limited_scratch: Vec<f32> = Vec::with_capacity(max_scratch_len);
        let mut rendered_frames = 0_u64;
        let mut canceled = false;
        let mut first_error: Option<E> = None;

        while rendered_frames < schedule.total_frames {
            if schedule
                .cancel
                .is_some_and(|flag| flag.load(Ordering::Relaxed))
            {
                canceled = true;
                break;
            }

            let remaining = schedule.total_frames - rendered_frames;
            let max_frames = (clamped_block as u64).min(remaining) as usize;
            let requested = (callbacks.prepare_block)(&mut self.state, rendered_frames, max_frames);
            let current_frames = requested.clamp(MIN_DRIVEN_STEP_FRAMES, max_frames);
            let current_len = current_frames * channels;

            #[cfg(feature = "std")]
            self.drain_midi_input();

            let master_slice = &mut master_block_scratch[..current_len];
            let tap_slice = &mut tap_block_scratch[..current_len];
            master_slice.fill(0.0);
            self.state
                .process_without_finish(master_slice, None, &receiver);

            for (stem_idx, stem) in stem_states.iter_mut().enumerate() {
                extract_stem_taps_interleaved(
                    &self.state,
                    (stem.tapped_node_id, stem.output_port),
                    stem.additional_taps,
                    current_frames,
                    channels,
                    tap_slice,
                );
                let ceiling = stem.limiter_ceiling;
                let peak_ref = &mut stem.peak_linear;
                let sum_sq_ref = &mut stem.sum_sq;
                let count_ref = &mut stem.emitted_samples;
                let res = stem.resample_pipe.push_block(tap_slice, |chunk| {
                    let (peak, sum_sq, count) =
                        apply_limiter_and_measure(chunk, ceiling, &mut limited_scratch);
                    if peak > *peak_ref {
                        *peak_ref = peak;
                    }
                    *sum_sq_ref += sum_sq;
                    *count_ref = count_ref.saturating_add(count);
                    emit_stem_samples(stem_idx, &limited_scratch)
                });
                if let Err(err) = res {
                    first_error = Some(err);
                    break;
                }
            }

            self.state.process_finish_only(master_slice);

            if first_error.is_some() {
                break;
            }

            let block_origin = rendered_frames;
            rendered_frames = rendered_frames.saturating_add(current_frames as u64);
            if let Err(err) = (callbacks.after_block)(&mut self.state, block_origin, master_slice) {
                first_error = Some(err);
                break;
            }
        }

        if first_error.is_none() && !canceled {
            for (stem_idx, stem) in stem_states.iter_mut().enumerate() {
                let ceiling = stem.limiter_ceiling;
                let peak_ref = &mut stem.peak_linear;
                let sum_sq_ref = &mut stem.sum_sq;
                let count_ref = &mut stem.emitted_samples;
                let res = stem.resample_pipe.finish(|chunk| {
                    let (peak, sum_sq, count) =
                        apply_limiter_and_measure(chunk, ceiling, &mut limited_scratch);
                    if peak > *peak_ref {
                        *peak_ref = peak;
                    }
                    *sum_sq_ref += sum_sq;
                    *count_ref = count_ref.saturating_add(count);
                    emit_stem_samples(stem_idx, &limited_scratch)
                });
                if let Err(err) = res {
                    first_error = Some(err);
                    break;
                }
            }
        }

        restore_guard.restore(&mut self.state);

        if let Some(err) = first_error {
            return Err(err);
        }

        Ok(stem_states
            .into_iter()
            .map(|stem| stem.into_result(channels_u16, canceled))
            .collect())
    }

    /// Core duration-based single-pass multi-stem render helper shared by streaming WAV and
    /// `no_std` in-memory multi-stem exports.
    fn run_stems_single_pass_core<E>(
        &mut self,
        specs: &[StemTapSpec],
        duration_seconds: f64,
        block_size: usize,
        cancel: Option<&AtomicBool>,
        mut on_progress: Option<&mut dyn FnMut(u64, u64)>,
        emit_stem_samples: impl FnMut(usize, &[f32]) -> Result<(), E>,
    ) -> Result<Vec<StemBounceResult>, E> {
        let total_frames =
            libm::ceil(duration_seconds.max(0.0) * self.state.sample_rate).max(0.0) as u64;
        let groups: Vec<StemTapGroup<'_>> = specs.iter().map(StemTapGroup::single).collect();
        let channels = self.state.hardware_channels.max(MIN_STEM_CHANNELS);
        self.run_stems_group_pass(
            &groups,
            StemPassSchedule {
                total_frames,
                block_size,
                cancel,
            },
            StemPassCallbacks {
                prepare_block: |_state: &mut AudioThreadState, _offset: u64, max_frames: usize| {
                    max_frames
                },
                after_block: |_state: &mut AudioThreadState,
                              block_origin: u64,
                              master_slice: &[f32]| {
                    if let Some(callback) = on_progress.as_deref_mut() {
                        let done =
                            block_origin.saturating_add((master_slice.len() / channels) as u64);
                        callback(done, total_frames);
                    }
                    Ok(())
                },
            },
            emit_stem_samples,
        )
    }

    /// Renders `total_frames` of all requested `specs` simultaneously in a **single graph pass**,
    /// invoking `before_block(state, rendered_frames, block_frames)` prior to each block so an
    /// external sequencer, automation evaluator, or tempo map can inject sample-accurate updates.
    ///
    /// Fully `no_std` + `alloc` compatible across embedded ARM Cortex-M, WebAssembly, and desktop.
    ///
    /// # Errors
    /// Returns the first error returned by `emit_stem_samples` after cleanly restoring engine state.
    pub fn render_stems_single_pass_driven<E>(
        &mut self,
        specs: &[StemTapSpec],
        total_frames: u64,
        block_size: usize,
        cancel: Option<&AtomicBool>,
        mut before_block: impl FnMut(&mut AudioThreadState, u64, usize),
        emit_stem_samples: impl FnMut(usize, &[f32]) -> Result<(), E>,
    ) -> Result<Vec<StemBounceResult>, E> {
        let groups: Vec<StemTapGroup<'_>> = specs.iter().map(StemTapGroup::single).collect();
        self.run_stems_group_pass(
            &groups,
            StemPassSchedule {
                total_frames,
                block_size,
                cancel,
            },
            StemPassCallbacks {
                prepare_block: |state: &mut AudioThreadState, offset: u64, max_frames: usize| {
                    before_block(state, offset, max_frames);
                    max_frames
                },
                after_block: |_state: &mut AudioThreadState, _offset: u64, _master: &[f32]| Ok(()),
            },
            emit_stem_samples,
        )
    }

    /// Renders `total_frames` of multi-tap logical stems simultaneously in a **single graph pass**,
    /// summing every stem's `primary` and `additional_taps` buffers with exact lazy gain and
    /// constant-power pan, supporting dynamic sub-block control slicing and simultaneous master
    /// output streaming via [`StemPassCallbacks`].
    ///
    /// Fully `no_std` + `alloc` compatible across embedded ARM Cortex-M, WebAssembly, and desktop.
    ///
    /// # Errors
    /// Returns the first error returned by `emit_stem_samples` or `callbacks.after_block` after
    /// cleanly restoring engine state.
    pub fn render_multi_tap_stems_single_pass_driven<E, P, A>(
        &mut self,
        specs: &[MultiTapStemSpec],
        total_frames: u64,
        block_size: usize,
        cancel: Option<&AtomicBool>,
        callbacks: StemPassCallbacks<P, A>,
        emit_stem_samples: impl FnMut(usize, &[f32]) -> Result<(), E>,
    ) -> Result<Vec<StemBounceResult>, E>
    where
        P: FnMut(&mut AudioThreadState, u64, usize) -> usize,
        A: FnMut(&mut AudioThreadState, u64, &[f32]) -> Result<(), E>,
    {
        let groups: Vec<StemTapGroup<'_>> = specs.iter().map(StemTapGroup::from_multi).collect();
        self.run_stems_group_pass(
            &groups,
            StemPassSchedule {
                total_frames,
                block_size,
                cancel,
            },
            callbacks,
            emit_stem_samples,
        )
    }

    /// Exports multiple stems simultaneously in a **single graph pass** directly into streaming
    /// [`crate::io::WavWriter`] sinks.
    ///
    /// Evaluates the union graph once per block, taps every requested stem (including pre-fader
    /// freeze mode when `apply_fader == false`), applies optional per-stem resampling (with EOF
    /// flush) and peak limiting, writes blocks directly into each paired `WavWriter`, and
    /// finalizes every writer before returning.
    ///
    /// # Errors
    /// Returns [`crate::io::AudioIoError`] if writing samples or finalizing any WAV writer fails.
    #[cfg(feature = "std")]
    pub fn render_stems_single_pass<W: crate::io::AudioWrite + crate::io::AudioSeek>(
        &mut self,
        stems: &mut [(StemTapSpec, crate::io::WavWriter<W>)],
        duration_seconds: f64,
        block_size: usize,
        cancel: Option<&AtomicBool>,
        on_progress: Option<&mut dyn FnMut(u64, u64)>,
    ) -> Result<Vec<StemBounceResult>, crate::io::AudioIoError> {
        let specs: Vec<StemTapSpec> = stems.iter().map(|(spec, _)| spec.clone()).collect();
        let results = self.run_stems_single_pass_core(
            &specs,
            duration_seconds,
            block_size,
            cancel,
            on_progress,
            |stem_idx, samples| stems[stem_idx].1.write_samples(samples),
        )?;

        for (_, writer) in stems.iter_mut() {
            writer.finalize()?;
        }

        Ok(results)
    }

    /// Exports multiple stems simultaneously in a single graph pass into WAV files at the given
    /// paths using `options` for bit depth and dithering.
    ///
    /// # Errors
    /// Returns [`crate::io::AudioIoError`] if creating, writing, or finalizing any output WAV fails.
    #[cfg(feature = "std")]
    pub fn render_stems_single_pass_to_files(
        &mut self,
        targets: &[(StemTapSpec, &std::path::Path)],
        duration_seconds: f64,
        options: crate::io::ExportOptions,
        block_size: usize,
        cancel: Option<&AtomicBool>,
        on_progress: Option<&mut dyn FnMut(u64, u64)>,
    ) -> Result<Vec<StemBounceResult>, crate::io::AudioIoError> {
        let engine_sr = self.state.sample_rate;
        let channels = self.state.hardware_channels.max(MIN_STEM_CHANNELS);
        let channels_u16 = u16::try_from(channels).map_err(|err| {
            crate::logging::error!("render_stems_single_pass_to_files channels overflow: {err}");
            crate::io::AudioIoError::Custom("Channel count exceeds u16::MAX")
        })?;

        let mut paired: Vec<(StemTapSpec, crate::io::WavWriter<std::fs::File>)> =
            Vec::with_capacity(targets.len());
        for (spec, path) in targets {
            let file = std::fs::File::create(path)?;
            let stem_sr_f64 = spec
                .target_sample_rate
                .filter(|sr| sr.is_finite() && *sr > 0.0)
                .map_or(engine_sr, f64::from);
            let stem_sr_u32 = libm::round(stem_sr_f64).max(MIN_SAMPLE_RATE_HZ) as u32;
            let writer = crate::io::WavWriter::new(
                file,
                stem_sr_u32,
                channels_u16,
                options.dither_type,
                options.bit_depth,
            )?;
            paired.push((spec.clone(), writer));
        }

        self.render_stems_single_pass(
            &mut paired,
            duration_seconds,
            block_size,
            cancel,
            on_progress,
        )
    }

    /// Exports multiple stems simultaneously in a **single graph pass** into in-memory PCM buffers.
    ///
    /// Fully `no_std` + `alloc` compatible for embedded and WebAssembly targets.
    #[must_use]
    pub fn render_stems_single_pass_in_memory(
        &mut self,
        specs: &[StemTapSpec],
        duration_seconds: f64,
        block_size: usize,
        cancel: Option<&AtomicBool>,
        on_progress: Option<&mut dyn FnMut(u64, u64)>,
    ) -> Vec<InMemoryStemBounce> {
        let mut buffers: Vec<Vec<f32>> = vec![Vec::new(); specs.len()];
        let Ok(results) = self.run_stems_single_pass_core::<core::convert::Infallible>(
            specs,
            duration_seconds,
            block_size,
            cancel,
            on_progress,
            |stem_idx, samples| {
                buffers[stem_idx].extend_from_slice(samples);
                Ok(())
            },
        );

        results
            .into_iter()
            .zip(buffers)
            .map(|(result, samples)| InMemoryStemBounce { result, samples })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{extract::extract_audio_buffer_interleaved, *};
    use crate::{buffer_pool::AudioBufferPool, graph::AudioBuffer};

    const PAN_MATCH_TOL: f32 = 1.0e-5;

    fn assert_extract_matches_mix_from(src: &AudioBuffer, frames: usize) {
        let mut pool = AudioBufferPool::new();
        let mut mixed = pool.get_audio_buffer_zeroed(frames, 2);
        mixed.mix_from(src, 1.0).expect("mix_from succeeds");

        let mut extracted = vec![0.0_f32; frames * 2];
        extract_audio_buffer_interleaved(Some(src), frames, 2, &mut extracted);

        for (idx, (&got, &expected)) in extracted.iter().zip(mixed.as_raw()).enumerate() {
            assert!(
                (got - expected).abs() <= PAN_MATCH_TOL,
                "frame/ch idx {idx}: extracted {got} != mix_from {expected} (src_ch={}, pan={}, gain={})",
                src.channels(),
                src.pan,
                src.gain
            );
        }
    }

    #[test]
    fn test_extract_audio_buffer_equal_power_pan_matches_mix_from_mono_and_stereo() {
        const FRAMES: usize = 32;
        let mut pool = AudioBufferPool::new();

        for pan in [-1.0_f32, -0.5, 0.0, 0.35, 1.0] {
            let mut mono = pool.get_audio_buffer(FRAMES, 1);
            for (i, sample) in mono.as_raw_mut().iter_mut().enumerate() {
                *sample = 0.6 * libm::sinf((i as f32) * 0.25);
            }
            mono.set_gain(0.75);
            mono.set_pan(pan);
            assert_extract_matches_mix_from(&mono, FRAMES);

            let mut stereo = pool.get_audio_buffer(FRAMES, 2);
            for (i, frame) in stereo
                .as_raw_mut()
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .enumerate()
            {
                frame[0] = 0.5 * libm::cosf((i as f32) * 0.2);
                frame[1] = 0.4 * libm::sinf((i as f32) * 0.3);
            }
            stereo.set_gain(0.8);
            stereo.set_pan(pan);
            assert_extract_matches_mix_from(&stereo, FRAMES);
        }

        // Verify explicit hard-pan isolation and center laws on mono -> stereo.
        let mut unit_mono = pool.get_audio_buffer(4, 1);
        unit_mono.as_raw_mut().fill(1.0);
        let mut out = [0.0_f32; 8];

        unit_mono.set_pan(-1.0);
        extract_audio_buffer_interleaved(Some(&unit_mono), 4, 2, &mut out);
        assert!((out[0] - 1.0).abs() <= 1.0e-4 && out[1].abs() <= 1.0e-4);

        unit_mono.set_pan(1.0);
        extract_audio_buffer_interleaved(Some(&unit_mono), 4, 2, &mut out);
        assert!(out[0].abs() <= 1.0e-4 && (out[1] - 1.0).abs() <= 1.0e-4);

        unit_mono.set_pan(0.0);
        extract_audio_buffer_interleaved(Some(&unit_mono), 4, 2, &mut out);
        let eq_pow = core::f32::consts::FRAC_1_SQRT_2;
        assert!((out[0] - eq_pow).abs() <= 1.0e-3 && (out[1] - eq_pow).abs() <= 1.0e-3);

        // Verify exact bit-level unity on stereo pan == 0.0.
        let mut unit_stereo = pool.get_audio_buffer(4, 2);
        for frame in unit_stereo.as_raw_mut().as_chunks_mut::<2>().0 {
            frame[0] = 0.42;
            frame[1] = -0.37;
        }
        unit_stereo.set_pan(0.0);
        extract_audio_buffer_interleaved(Some(&unit_stereo), 4, 2, &mut out);
        assert_eq!(out[0].to_bits(), 0.42_f32.to_bits());
        assert_eq!(out[1].to_bits(), (-0.37_f32).to_bits());
    }

    #[test]
    fn test_streaming_resample_pipe_exact_output_length_and_phase() {
        let src_rate = 48_000.0;
        let dst_rate = 44_100.0;
        let channels = 2;
        let total_src_frames = 4_800;

        let mut pipe = StreamingResamplePipe::new(src_rate, dst_rate, channels);
        let mut out = Vec::new();
        let mut block = vec![0.0_f32; 256 * channels];

        let mut frame_cursor = 0_usize;
        while frame_cursor < total_src_frames {
            let step = 256.min(total_src_frames - frame_cursor);
            block.resize(step * channels, 0.0);
            for i in 0..step {
                let sample_idx = (frame_cursor + i) as f32;
                let s = libm::sinf(core::f32::consts::TAU * 440.0 * sample_idx / (src_rate as f32));
                block[i * channels] = s;
                block[i * channels + 1] = s;
            }
            let Ok(()) = pipe.push_block::<core::convert::Infallible>(&block, |chunk| {
                out.extend_from_slice(chunk);
                Ok(())
            });
            frame_cursor += step;
        }
        let Ok(()) = pipe.finish::<core::convert::Infallible>(|chunk| {
            out.extend_from_slice(chunk);
            Ok(())
        });

        assert_eq!(pipe.written_output_frames(), 4_410);
        assert_eq!(out.len(), 4_410 * channels);
        let peak = out.iter().copied().fold(0.0_f32, |a, b| a.max(b.abs()));
        assert!(
            (peak - 1.0).abs() < 0.05,
            "Resampled 440 Hz sine peak should remain near 1.0, got {peak}"
        );
    }

    #[test]
    fn test_stem_tap_spec_effective_tap_node_pre_fader_vs_post_fader() {
        let post_id = NodeId::new();
        let pre_id = NodeId::new();
        let pre_spec = StemTapSpec {
            stem_id: String::from("lead_pre"),
            tap_node_id: post_id,
            output_port: 0,
            apply_fader: false,
            pre_fader_node_id: Some(pre_id),
            target_sample_rate: None,
            limiter_ceiling: None,
        };
        assert_eq!(pre_spec.effective_tap_node_id(), pre_id);

        let post_spec = StemTapSpec {
            apply_fader: true,
            ..pre_spec
        };
        assert_eq!(post_spec.effective_tap_node_id(), post_id);
    }
}
