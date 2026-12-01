#[cfg(feature = "std")]
use alloc::boxed::Box;
#[cfg(feature = "std")]
use alloc::sync::Arc;
#[cfg(any(feature = "std", test))]
use alloc::vec;
#[cfg(feature = "std")]
use alloc::vec::Vec;

use audio_engine_macros::audio_node;

#[cfg(feature = "std")]
use crate::dsp::biquad::{BiquadCoeffs, Df2tBiquadState};
#[cfg(feature = "std")]
use crate::fast_math::ext::MissingFloatExt;
use crate::graph::{AudioBufferPool, ProcessContext};
#[cfg(any(feature = "std", test))]
use crate::stem_separation::Stems;
#[cfg(feature = "std")]
use crate::stem_separation::{
    BASS_LOWPASS_CUTOFF_HZ, DEFAULT_STEM_SAMPLE_RATE_HZ, ENV_BLOCK_DURATION_SECS,
    LEAD_HIGHPASS_CUTOFF_HZ, PERC_DETECTOR_HIGHPASS_HZ, PERC_MEDIAN_RADIUS_BLOCKS,
    TRANSIENT_MEDIAN_RATIO, UPPER_HIGHPASS_CUTOFF_HZ, separate_stems,
};

/// ONNX model path used for background stem separation.
#[cfg(any(feature = "std", test))]
const ONNX_MODEL_PATH: &str = "demucs.onnx";

/// Capacity of the lock-free job and result queues between the RT thread and background worker.
#[cfg(feature = "std")]
const BACKGROUND_QUEUE_CAPACITY: usize = 2;

/// Pre-allocated sample capacity per stem buffer (covers up to 4096 stereo frames).
#[cfg(feature = "std")]
const MAX_STEM_BUFFER_SAMPLES: usize = 8192;

/// Default maximum frames pre-allocated for deterministic zero-alloc DSP stem separation.
#[cfg(feature = "std")]
const DEFAULT_MAX_DSP_FRAMES: usize = 4096;

/// Minimum sample rate floor for DSP crossover filter stability.
#[cfg(feature = "std")]
const MIN_DSP_SAMPLE_RATE_HZ: f32 = 8_000.0;

/// Minimum 5 ms RMS analysis block size in frames.
#[cfg(feature = "std")]
const MIN_RMS_BLOCK_FRAMES: usize = 32;

/// Input sample clamp ceiling preventing squared-RMS overflow under extreme overload.
#[cfg(feature = "std")]
const INPUT_OVERLOAD_CLAMP: f32 = 1.0e6;

/// RMS floor below which transient mask stays zero.
#[cfg(feature = "std")]
const RMS_MASK_EPSILON: f32 = 1.0e-12;

/// Harmonic stem ducking weight during percussive transients.
#[cfg(feature = "std")]
const HARMONIC_TRANSIENT_DUCK: f32 = 0.85;

/// Sample-rate change epsilon before recomputing biquad crossover coefficients.
#[cfg(feature = "std")]
const SAMPLE_RATE_EPSILON_HZ: f32 = 1.0e-3;

/// Butterworth Q factor (`1 / sqrt(2)`) for 2nd-order crossover biquads.
#[cfg(feature = "std")]
const BUTTERWORTH_Q: f32 = core::f32::consts::FRAC_1_SQRT_2;

/// Stack window capacity for sliding median transient baseline (`2 * radius + 1`).
#[cfg(feature = "std")]
const MEDIAN_WINDOW_CAP: usize = 2 * PERC_MEDIAN_RADIUS_BLOCKS + 1;

/// A completed stem separation result from the background thread.
#[cfg(any(feature = "std", test))]
#[derive(Debug)]
struct BackgroundStemResult {
    /// Separated stem audio data.
    stems: Stems,
    /// Number of samples in the result (total, across all channels).
    len: usize,
    /// Reset generation epoch when the originating job was submitted.
    epoch: u64,
}

#[cfg(feature = "std")]
impl BackgroundStemResult {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            stems: Stems {
                vocals: vec![0.0; capacity],
                drums: vec![0.0; capacity],
                bass: vec![0.0; capacity],
                other: vec![0.0; capacity],
            },
            len: 0,
            epoch: 0,
        }
    }
}

/// A pre-allocated audio job submitted from the RT audio thread to the offline worker.
#[cfg(feature = "std")]
#[derive(Debug)]
struct BackgroundStemJob {
    /// Pre-allocated interleaved audio sample buffer.
    samples: Vec<f32>,
    /// Active sample count for this job (`<= samples.len()`).
    len: usize,
    /// Number of interleaved channels.
    channels: usize,
    /// Reset generation epoch when this job was submitted.
    epoch: u64,
}

#[cfg(feature = "std")]
impl BackgroundStemJob {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            samples: vec![0.0; capacity],
            len: 0,
            channels: 2,
            epoch: 0,
        }
    }
}

/// Persistent offline worker and lock-free buffer recycling state.
#[cfg(feature = "std")]
#[derive(Debug)]
struct BackgroundStemState {
    /// Recycled empty job buffers ready to be filled on the RT thread without allocation.
    job_free_rx: Arc<crossbeam_queue::ArrayQueue<BackgroundStemJob>>,
    /// Filled job buffers queued for the persistent offline worker thread.
    job_ready_tx: Arc<crossbeam_queue::ArrayQueue<BackgroundStemJob>>,
    /// Completed stem results sent from the background worker to the RT thread.
    result_ready_rx: Arc<crossbeam_queue::ArrayQueue<BackgroundStemResult>>,
    /// Consumed stem results returned from the RT thread to the background worker for reuse.
    result_free_tx: Arc<crossbeam_queue::ArrayQueue<BackgroundStemResult>>,
    /// Pre-allocated cached stem output buffer owned by the RT thread (never reallocated on RT path).
    cached_result: BackgroundStemResult,
    /// Current reset generation epoch; stale results from prior epochs are discarded.
    epoch: u64,
    /// Shutdown signal for the persistent worker thread.
    shutdown: Arc<core::sync::atomic::AtomicBool>,
    /// Handle to unpark and join the persistent worker thread on drop.
    worker_handle: Option<std::thread::JoinHandle<()>>,
}

#[cfg(feature = "std")]
impl Drop for BackgroundStemState {
    fn drop(&mut self) {
        self.shutdown
            .store(true, core::sync::atomic::Ordering::Release);
        if let Some(handle) = self.worker_handle.take() {
            handle.thread().unpark();
            if let Err(err) = handle.join() {
                crate::logging::warn!("dj-stems-worker thread panicked on join: {err:?}");
            }
        }
    }
}

#[cfg(feature = "std")]
fn stack_sliding_median(values: &[f32], index: usize) -> f32 {
    let lo = index.saturating_sub(PERC_MEDIAN_RADIUS_BLOCKS);
    let hi = (index + PERC_MEDIAN_RADIUS_BLOCKS + 1).min(values.len());
    let mut scratch = [0.0_f32; MEDIAN_WINDOW_CAP];
    let count = (hi - lo).min(MEDIAN_WINDOW_CAP);
    if count == 0 {
        return 0.0;
    }
    scratch[..count].copy_from_slice(&values[lo..lo + count]);
    for i in 1..count {
        let key = scratch[i];
        let mut j = i;
        while j > 0 && scratch[j - 1] > key {
            scratch[j] = scratch[j - 1];
            j -= 1;
        }
        scratch[j] = key;
    }
    scratch[count / 2]
}

#[cfg(feature = "std")]
#[inline]
fn sanitize_input_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        sample.clamp(-INPUT_OVERLOAD_CLAMP, INPUT_OVERLOAD_CLAMP)
    } else {
        0.0
    }
}

#[cfg(feature = "std")]
#[inline]
const fn sanitize_output_sample(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}

/// Deterministic, zero-allocation streaming DSP stem separator used whenever no ONNX model is loaded.
#[cfg(feature = "std")]
#[derive(Debug)]
struct StreamingDspStemState {
    sample_rate: f32,
    lp_bass: BiquadCoeffs,
    hp_upper: BiquadCoeffs,
    lp_pad: BiquadCoeffs,
    hp_lead: BiquadCoeffs,
    hp_perc: BiquadCoeffs,
    bass_state: Df2tBiquadState,
    upper_state: Df2tBiquadState,
    pad_state: Df2tBiquadState,
    lead_state: Df2tBiquadState,
    perc_state: Df2tBiquadState,
    mono_scratch: Vec<f32>,
    bass_band: Vec<f32>,
    pad_band: Vec<f32>,
    lead_band: Vec<f32>,
    perc_det_band: Vec<f32>,
    block_perc_rms: Vec<f32>,
    perc_masks: Vec<f32>,
    cached_result: BackgroundStemResult,
}

#[cfg(feature = "std")]
impl StreamingDspStemState {
    fn with_capacity(max_frames: usize, max_samples: usize) -> Self {
        let sr = DEFAULT_STEM_SAMPLE_RATE_HZ;
        let max_blocks = max_frames.div_ceil(MIN_RMS_BLOCK_FRAMES) + 2;
        Self {
            sample_rate: sr,
            lp_bass: BiquadCoeffs::lowpass(sr, BASS_LOWPASS_CUTOFF_HZ, BUTTERWORTH_Q),
            hp_upper: BiquadCoeffs::highpass(sr, UPPER_HIGHPASS_CUTOFF_HZ, BUTTERWORTH_Q),
            lp_pad: BiquadCoeffs::lowpass(sr, LEAD_HIGHPASS_CUTOFF_HZ, BUTTERWORTH_Q),
            hp_lead: BiquadCoeffs::highpass(sr, LEAD_HIGHPASS_CUTOFF_HZ, BUTTERWORTH_Q),
            hp_perc: BiquadCoeffs::highpass(sr, PERC_DETECTOR_HIGHPASS_HZ, BUTTERWORTH_Q),
            bass_state: Df2tBiquadState::new(),
            upper_state: Df2tBiquadState::new(),
            pad_state: Df2tBiquadState::new(),
            lead_state: Df2tBiquadState::new(),
            perc_state: Df2tBiquadState::new(),
            mono_scratch: vec![0.0; max_frames],
            bass_band: vec![0.0; max_frames],
            pad_band: vec![0.0; max_frames],
            lead_band: vec![0.0; max_frames],
            perc_det_band: vec![0.0; max_frames],
            block_perc_rms: vec![0.0; max_blocks],
            perc_masks: vec![0.0; max_blocks],
            cached_result: BackgroundStemResult::with_capacity(max_samples),
        }
    }

    fn set_sample_rate(&mut self, sample_rate: f32) {
        if !sample_rate.is_finite() || sample_rate <= 0.0 {
            return;
        }
        let sr = sample_rate.max(MIN_DSP_SAMPLE_RATE_HZ);
        if (sr - self.sample_rate).abs() <= SAMPLE_RATE_EPSILON_HZ {
            return;
        }
        self.sample_rate = sr;
        self.lp_bass = BiquadCoeffs::lowpass(sr, BASS_LOWPASS_CUTOFF_HZ, BUTTERWORTH_Q);
        self.hp_upper = BiquadCoeffs::highpass(sr, UPPER_HIGHPASS_CUTOFF_HZ, BUTTERWORTH_Q);
        self.lp_pad = BiquadCoeffs::lowpass(sr, LEAD_HIGHPASS_CUTOFF_HZ, BUTTERWORTH_Q);
        self.hp_lead = BiquadCoeffs::highpass(sr, LEAD_HIGHPASS_CUTOFF_HZ, BUTTERWORTH_Q);
        self.hp_perc = BiquadCoeffs::highpass(sr, PERC_DETECTOR_HIGHPASS_HZ, BUTTERWORTH_Q);
    }

    fn configure(&mut self, sample_rate: f32, max_frames: usize) {
        self.set_sample_rate(sample_rate);
        if max_frames > self.mono_scratch.len() {
            let max_blocks = max_frames.div_ceil(MIN_RMS_BLOCK_FRAMES) + 2;
            let max_samples = max_frames.saturating_mul(8).max(MAX_STEM_BUFFER_SAMPLES);
            self.mono_scratch.resize(max_frames, 0.0);
            self.bass_band.resize(max_frames, 0.0);
            self.pad_band.resize(max_frames, 0.0);
            self.lead_band.resize(max_frames, 0.0);
            self.perc_det_band.resize(max_frames, 0.0);
            self.block_perc_rms.resize(max_blocks, 0.0);
            self.perc_masks.resize(max_blocks, 0.0);
            self.cached_result.stems.vocals.resize(max_samples, 0.0);
            self.cached_result.stems.drums.resize(max_samples, 0.0);
            self.cached_result.stems.bass.resize(max_samples, 0.0);
            self.cached_result.stems.other.resize(max_samples, 0.0);
        }
    }

    fn reset(&mut self) {
        let used = self.cached_result.len;
        self.cached_result.stems.vocals[..used].fill(0.0);
        self.cached_result.stems.drums[..used].fill(0.0);
        self.cached_result.stems.bass[..used].fill(0.0);
        self.cached_result.stems.other[..used].fill(0.0);
        self.cached_result.len = 0;
        self.bass_state = Df2tBiquadState::new();
        self.upper_state = Df2tBiquadState::new();
        self.pad_state = Df2tBiquadState::new();
        self.lead_state = Df2tBiquadState::new();
        self.perc_state = Df2tBiquadState::new();
    }

    fn separate_block_into_cache(&mut self, in_raw: &[f32], channels: usize, sample_rate: f32) {
        self.set_sample_rate(sample_rate);
        let ch = channels.max(1);
        let max_frames = self
            .mono_scratch
            .len()
            .min(self.cached_result.stems.vocals.len() / ch);
        let frames = (in_raw.len() / ch).min(max_frames);
        if frames == 0 {
            self.cached_result.len = 0;
            return;
        }

        for f in 0..frames {
            let l = sanitize_input_sample(in_raw[f * ch]);
            let r = if ch >= 2 {
                sanitize_input_sample(in_raw[f * ch + 1])
            } else {
                l
            };
            let m = f32::midpoint(l, r);
            self.mono_scratch[f] = m;
            self.bass_band[f] = self.bass_state.process(m, &self.lp_bass);
            let u = self.upper_state.process(m, &self.hp_upper);
            self.pad_band[f] = self.pad_state.process(u, &self.lp_pad);
            self.lead_band[f] = self.lead_state.process(u, &self.hp_lead);
            self.perc_det_band[f] = self.perc_state.process(u, &self.hp_perc);
        }

        let block_samples = (MissingFloatExt::round(self.sample_rate * ENV_BLOCK_DURATION_SECS)
            as usize)
            .max(MIN_RMS_BLOCK_FRAMES);
        let num_blocks = frames
            .div_ceil(block_samples)
            .min(self.block_perc_rms.len());
        for b in 0..num_blocks {
            let i0 = b * block_samples;
            let i1 = (i0 + block_samples).min(frames);
            let mut sum_sq = 0.0_f64;
            for &x in &self.perc_det_band[i0..i1] {
                let xf = f64::from(x);
                sum_sq += xf * xf;
            }
            let mean_sq = sum_sq / ((i1 - i0).max(1) as f64);
            self.block_perc_rms[b] = MissingFloatExt::sqrt(mean_sq) as f32;
        }

        for b in 0..num_blocks {
            let p_curr = self.block_perc_rms[b];
            let p_med = stack_sliding_median(&self.block_perc_rms[..num_blocks], b);
            let perc_excess = (p_curr - TRANSIENT_MEDIAN_RATIO * p_med).max(0.0);
            self.perc_masks[b] = if p_curr > RMS_MASK_EPSILON {
                (perc_excess / p_curr).clamp(0.0, 1.0)
            } else {
                0.0
            };
        }

        for f in 0..frames {
            let b_idx = (f / block_samples).min(num_blocks.saturating_sub(1));
            let p_mask = if num_blocks > 0 {
                self.perc_masks[b_idx]
            } else {
                0.0
            };
            let harm_weight = 1.0 - HARMONIC_TRANSIENT_DUCK * p_mask;
            let voc = sanitize_output_sample(self.lead_band[f] * harm_weight);
            let dru = sanitize_output_sample(self.mono_scratch[f] * p_mask);
            let bas = sanitize_output_sample(self.bass_band[f] * harm_weight);
            let oth = sanitize_output_sample(self.pad_band[f] * harm_weight);
            for c in 0..ch {
                let idx = f * ch + c;
                self.cached_result.stems.vocals[idx] = voc;
                self.cached_result.stems.drums[idx] = dru;
                self.cached_result.stems.bass[idx] = bas;
                self.cached_result.stems.other[idx] = oth;
            }
        }
        self.cached_result.len = frames * ch;
    }
}

#[audio_node]
#[node(name = "DJ Stems", doc = "docs/modules/dj_stems.md")]
#[inputs(audio_in(Audio, required, doc = "Audio In"))]
#[outputs(
    vocals(Audio, required, doc = "Vocals Out"),
    drums(Audio, required, doc = "Drums Out"),
    bass(Audio, required, doc = "Bass Out"),
    melody(Audio, required, doc = "Melody/Other Out")
)]
#[derive(Debug)]
pub struct DjStemsNode {
    /// Deterministic pre-allocated DSP stem separator state (used whenever `demucs.onnx` is absent).
    #[cfg(feature = "std")]
    dsp: Box<StreamingDspStemState>,
    /// Persistent offline background ONNX worker and pre-allocated queues (spawned when `demucs.onnx` exists).
    #[cfg(feature = "std")]
    background: Option<BackgroundStemState>,
}

impl Default for DjStemsNode {
    fn default() -> Self {
        Self::new()
    }
}

impl DjStemsNode {
    /// Creates a new `DjStemsNode` with pre-allocated DSP buffers (and ONNX worker if present).
    #[cfg(feature = "std")]
    #[must_use]
    pub fn new() -> Self {
        let mut node = Self {
            dsp: Box::new(StreamingDspStemState::with_capacity(
                DEFAULT_MAX_DSP_FRAMES,
                MAX_STEM_BUFFER_SAMPLES,
            )),
            background: None,
        };
        node.ensure_background_initialized();
        node
    }

    /// Creates a minimal `no_std` `DjStemsNode`.
    #[cfg(not(feature = "std"))]
    #[must_use]
    pub const fn new() -> Self {
        Self {}
    }

    /// Pre-allocates buffers and ensures the ONNX worker thread (if present) is running before RT `process()`.
    #[cfg(feature = "std")]
    pub fn activate_impl(&mut self, sample_rate: f64, max_frames: usize) {
        self.dsp.configure(sample_rate as f32, max_frames);
        self.ensure_background_initialized();
    }

    /// No-op activation in `no_std` builds.
    #[cfg(not(feature = "std"))]
    pub const fn activate_impl(&mut self, _sample_rate: f64, _max_frames: usize) {}

    /// Alias for [`Self::ensure_background_initialized`].
    #[cfg(feature = "std")]
    pub fn ensure_worker(&mut self) {
        self.ensure_background_initialized();
    }

    /// Returns the number of active voices (always 0 for stems node).
    #[must_use]
    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    /// Polls for status updates (none for stems node).
    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    /// Handles incoming graph messages.
    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    /// Resets cached stem separation output, DSP crossover filter states, and any in-flight ONNX jobs.
    #[cfg(feature = "std")]
    pub fn reset_impl(&mut self) {
        self.dsp.reset();
        if let Some(bg) = &mut self.background {
            bg.epoch = bg.epoch.wrapping_add(1);
            let used = bg.cached_result.len;
            bg.cached_result.stems.vocals[..used].fill(0.0);
            bg.cached_result.stems.drums[..used].fill(0.0);
            bg.cached_result.stems.bass[..used].fill(0.0);
            bg.cached_result.stems.other[..used].fill(0.0);
            bg.cached_result.len = 0;
            while let Some(mut job) = bg.job_ready_tx.pop() {
                job.len = 0;
                if bg.job_free_rx.push(job).is_err() {
                    crate::logging::warn!("dj-stems: job_free_rx queue full on reset");
                }
            }
            while let Some(mut res) = bg.result_ready_rx.pop() {
                res.len = 0;
                if bg.result_free_tx.push(res).is_err() {
                    crate::logging::warn!("dj-stems: result_free_tx queue full on reset");
                }
            }
        }
    }

    /// No-op reset in `no_std` builds.
    #[cfg(not(feature = "std"))]
    pub const fn reset_impl(&mut self) {}

    /// Spawns the persistent offline ONNX background worker once when `demucs.onnx` is present on disk.
    #[cfg(feature = "std")]
    pub fn ensure_background_initialized(&mut self) {
        if self.background.is_some() || !std::path::Path::new(ONNX_MODEL_PATH).exists() {
            return;
        }

        let job_free = Arc::new(crossbeam_queue::ArrayQueue::<BackgroundStemJob>::new(
            BACKGROUND_QUEUE_CAPACITY,
        ));
        let job_ready = Arc::new(crossbeam_queue::ArrayQueue::<BackgroundStemJob>::new(
            BACKGROUND_QUEUE_CAPACITY,
        ));
        let result_ready = Arc::new(crossbeam_queue::ArrayQueue::<BackgroundStemResult>::new(
            BACKGROUND_QUEUE_CAPACITY,
        ));
        let result_free = Arc::new(crossbeam_queue::ArrayQueue::<BackgroundStemResult>::new(
            BACKGROUND_QUEUE_CAPACITY,
        ));

        for _ in 0..BACKGROUND_QUEUE_CAPACITY {
            if let Err(_dropped_job) =
                job_free.push(BackgroundStemJob::with_capacity(MAX_STEM_BUFFER_SAMPLES))
            {
                crate::logging::warn!("dj-stems: job_free queue full during init");
            }
            if let Err(_dropped_res) =
                result_free.push(BackgroundStemResult::with_capacity(MAX_STEM_BUFFER_SAMPLES))
            {
                crate::logging::warn!("dj-stems: result_free queue full during init");
            }
        }

        let shutdown = Arc::new(core::sync::atomic::AtomicBool::new(false));
        let worker_shutdown = Arc::clone(&shutdown);
        let worker_job_ready = Arc::clone(&job_ready);
        let worker_job_free = Arc::clone(&job_free);
        let worker_result_ready = Arc::clone(&result_ready);
        let worker_result_free = Arc::clone(&result_free);

        let worker_handle = match std::thread::Builder::new()
            .name("dj-stems-worker".into())
            .spawn(move || {
                while !worker_shutdown.load(core::sync::atomic::Ordering::Acquire) {
                    let Some(job) = worker_job_ready.pop() else {
                        std::thread::park();
                        continue;
                    };

                    let slice = &job.samples[..job.len];
                    let channels = job.channels;
                    let len = job.len;
                    let job_epoch = job.epoch;

                    let stem_res = separate_stems(ONNX_MODEL_PATH, slice, channels);

                    match stem_res {
                        Ok(stems) => {
                            if let Some(mut res_slot) = worker_result_free.pop() {
                                let copy_len = len
                                    .min(res_slot.stems.vocals.len())
                                    .min(stems.vocals.len())
                                    .min(stems.drums.len())
                                    .min(stems.bass.len())
                                    .min(stems.other.len());
                                res_slot.stems.vocals[..copy_len]
                                    .copy_from_slice(&stems.vocals[..copy_len]);
                                res_slot.stems.drums[..copy_len]
                                    .copy_from_slice(&stems.drums[..copy_len]);
                                res_slot.stems.bass[..copy_len]
                                    .copy_from_slice(&stems.bass[..copy_len]);
                                res_slot.stems.other[..copy_len]
                                    .copy_from_slice(&stems.other[..copy_len]);
                                res_slot.len = copy_len;
                                res_slot.epoch = job_epoch;
                                if worker_result_ready.push(res_slot).is_err() {
                                    crate::logging::warn!(
                                        "dj-stems-worker: result_ready queue full"
                                    );
                                }
                            }
                        }
                        Err(e) => {
                            crate::logging::warn!("dj-stems-worker: stem separation failed: {e}");
                        }
                    }

                    if worker_job_free.push(job).is_err() {
                        crate::logging::warn!("dj-stems-worker: job_free queue full");
                    }
                }
            }) {
            Ok(handle) => Some(handle),
            Err(spawn_err) => {
                crate::logging::error!("dj-stems: failed to spawn worker thread: {spawn_err}");
                None
            }
        };

        self.background = Some(BackgroundStemState {
            job_free_rx: job_free,
            job_ready_tx: job_ready,
            result_ready_rx: result_ready,
            result_free_tx: result_free,
            cached_result: BackgroundStemResult::with_capacity(MAX_STEM_BUFFER_SAMPLES),
            epoch: 0,
            shutdown,
            worker_handle,
        });
    }

    /// Submits audio to the persistent offline background worker using pre-allocated buffers.
    ///
    /// Zero heap allocations, zero deallocations, and zero thread spawns occur on the RT thread.
    #[cfg(feature = "std")]
    fn submit_to_background(&self, audio_data: &[f32], channels: usize) {
        if let Some(bg) = &self.background
            && let Some(mut job) = bg.job_free_rx.pop()
        {
            let copy_len = audio_data.len().min(job.samples.len());
            for (dst, &src) in job.samples[..copy_len]
                .iter_mut()
                .zip(&audio_data[..copy_len])
            {
                *dst = if src.is_finite() { src } else { 0.0 };
            }
            job.len = copy_len;
            job.channels = channels.max(1);
            job.epoch = bg.epoch;
            if bg.job_ready_tx.push(job).is_ok()
                && let Some(handle) = &bg.worker_handle
            {
                handle.thread().unpark();
            }
        }
    }

    /// Drains any completed background result into the pre-allocated RT cache and recycles the slot.
    #[cfg(feature = "std")]
    fn poll_background_result(&mut self) {
        if let Some(bg) = &mut self.background {
            while let Some(result) = bg.result_ready_rx.pop() {
                if result.epoch == bg.epoch {
                    let copy_len = result.len.min(bg.cached_result.stems.vocals.len());
                    bg.cached_result.stems.vocals[..copy_len]
                        .copy_from_slice(&result.stems.vocals[..copy_len]);
                    bg.cached_result.stems.drums[..copy_len]
                        .copy_from_slice(&result.stems.drums[..copy_len]);
                    bg.cached_result.stems.bass[..copy_len]
                        .copy_from_slice(&result.stems.bass[..copy_len]);
                    bg.cached_result.stems.other[..copy_len]
                        .copy_from_slice(&result.stems.other[..copy_len]);
                    bg.cached_result.len = copy_len;
                }
                if bg.result_free_tx.push(result).is_err() {
                    crate::logging::warn!("dj-stems: result_free_tx queue full");
                }
            }
        }
    }

    /// Processes audio via deterministic 1-block pipelined DSP separation (or ONNX worker if loaded).
    #[cfg(feature = "std")]
    pub(crate) fn process(
        &mut self,
        inputs: DjStemsNodeInputs,
        outputs: &mut DjStemsNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denorm = crate::dsp::ScopedFlushDenormal::new();
        let channels = context.channels;

        let mut voc_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let mut dru_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let mut bas_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let mut mel_buf = pool.get_audio_buffer_zeroed(frames, channels);

        if let Some(audio_in) = inputs.audio_in {
            let in_raw = audio_in.as_raw();
            let in_len = in_raw.len();

            if self.background.is_some() {
                self.submit_to_background(in_raw, channels);
                self.poll_background_result();
                if let Some(bg) = &self.background
                    && bg.cached_result.len > 0
                {
                    let copy_len = in_len.min(bg.cached_result.len).min(voc_buf.as_raw().len());
                    voc_buf.as_raw_mut()[..copy_len]
                        .copy_from_slice(&bg.cached_result.stems.vocals[..copy_len]);
                    dru_buf.as_raw_mut()[..copy_len]
                        .copy_from_slice(&bg.cached_result.stems.drums[..copy_len]);
                    bas_buf.as_raw_mut()[..copy_len]
                        .copy_from_slice(&bg.cached_result.stems.bass[..copy_len]);
                    mel_buf.as_raw_mut()[..copy_len]
                        .copy_from_slice(&bg.cached_result.stems.other[..copy_len]);
                }
            } else {
                if self.dsp.cached_result.len > 0 {
                    let copy_len = in_len
                        .min(self.dsp.cached_result.len)
                        .min(voc_buf.as_raw().len());
                    voc_buf.as_raw_mut()[..copy_len]
                        .copy_from_slice(&self.dsp.cached_result.stems.vocals[..copy_len]);
                    dru_buf.as_raw_mut()[..copy_len]
                        .copy_from_slice(&self.dsp.cached_result.stems.drums[..copy_len]);
                    bas_buf.as_raw_mut()[..copy_len]
                        .copy_from_slice(&self.dsp.cached_result.stems.bass[..copy_len]);
                    mel_buf.as_raw_mut()[..copy_len]
                        .copy_from_slice(&self.dsp.cached_result.stems.other[..copy_len]);
                }
                self.dsp
                    .separate_block_into_cache(in_raw, channels, context.sample_rate as f32);
            }

            pool.return_audio_buffer(audio_in);
        } else {
            self.dsp.cached_result.len = 0;
        }

        outputs.set_vocals(voc_buf, pool);
        outputs.set_drums(dru_buf, pool);
        outputs.set_bass(bas_buf, pool);
        outputs.set_melody(mel_buf, pool);
    }

    /// Processes audio in `no_std` builds.
    ///
    /// Background stem separation requires the std-only pipeline, so this build
    /// simply emits zeroed stem outputs and recycles the input buffer to the pool.
    #[cfg(not(feature = "std"))]
    pub(crate) fn process(
        &self,
        inputs: DjStemsNodeInputs,
        outputs: &mut DjStemsNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        debug_assert_eq!(self.active_voices_impl(), 0);
        if let Some(audio_in) = inputs.audio_in {
            pool.return_audio_buffer(audio_in);
        }
        let channels = context.channels;

        let voc_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let dru_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let bas_buf = pool.get_audio_buffer_zeroed(frames, channels);
        let mel_buf = pool.get_audio_buffer_zeroed(frames, channels);

        outputs.set_vocals(voc_buf, pool);
        outputs.set_drums(dru_buf, pool);
        outputs.set_bass(bas_buf, pool);
        outputs.set_melody(mel_buf, pool);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dj_stems_default_state() {
        let node = DjStemsNode::default();
        assert_eq!(node.active_voices_impl(), 0);
    }

    #[test]
    fn test_dj_stems_poll_status_is_none() {
        let mut node = DjStemsNode::default();
        assert!(node.poll_status_impl().is_none());
    }

    #[test]
    fn test_dj_stems_handle_message_does_not_panic() {
        let mut node = DjStemsNode::default();
        // Should handle unknown/irrelevant messages gracefully
        node.handle_message_impl(crate::graph::GraphMessage::KillLowestPriorityVoice);
    }

    #[test]
    fn test_background_stem_result_creation() {
        let result = BackgroundStemResult {
            stems: Stems {
                vocals: vec![0.0; 10],
                drums: vec![0.0; 10],
                bass: vec![0.0; 10],
                other: vec![0.0; 10],
            },
            len: 10,
            epoch: 0,
        };
        assert_eq!(result.len, 10);
        assert_eq!(result.stems.vocals.len(), 10);
    }

    #[test]
    fn test_onnx_model_path_constant() {
        assert_eq!(ONNX_MODEL_PATH, "demucs.onnx");
    }

    #[test]
    #[cfg(not(feature = "tract-onnx"))]
    fn test_fallback_stem_separation_produces_output() {
        use crate::stem_separation::separate_stems;

        // Generate a simple test signal (100 samples mono)
        let signal: alloc::vec::Vec<f32> = (0..100).map(|i| (i as f32 * 0.1).sin()).collect();

        let result = separate_stems("dummy.onnx", &signal, 1);
        assert!(result.is_ok(), "Fallback separation should succeed");
        let stems = result.unwrap();

        // All outputs should be the same length as input
        assert_eq!(stems.vocals.len(), signal.len());
        assert_eq!(stems.drums.len(), signal.len());
        assert_eq!(stems.bass.len(), signal.len());
        assert_eq!(stems.other.len(), signal.len());
    }

    #[test]
    #[cfg(not(feature = "tract-onnx"))]
    fn test_fallback_stem_separation_frequency_bands() {
        use crate::stem_separation::separate_stems;

        // Generate a low-frequency sine wave (should end up mainly in bass)
        let sample_rate = 44100.0_f32;
        let freq = 100.0_f32; // Low frequency
        let num_samples = 4410; // 0.1 seconds
        let signal: alloc::vec::Vec<f32> = (0..num_samples)
            .map(|i| {
                let t = i as f32 / sample_rate;
                (2.0 * core::f32::consts::PI * freq * t).sin()
            })
            .collect();

        let result = separate_stems("dummy.onnx", &signal, 1);
        assert!(result.is_ok());
        let stems = result.unwrap();

        // Bass stem should have the most energy for a 100Hz signal
        let bass_energy: f32 = stems.bass.iter().map(|s| s * s).sum();
        let other_energy: f32 = stems.other.iter().map(|s| s * s).sum();

        assert!(
            bass_energy > other_energy,
            "100Hz signal should have more bass energy than 'other': bass={bass_energy}, other={other_energy}"
        );

        // All stems should be finite
        assert!(stems.vocals.iter().all(|s| s.is_finite()));
        assert!(stems.drums.iter().all(|s| s.is_finite()));
        assert!(stems.bass.iter().all(|s| s.is_finite()));
        assert!(stems.other.iter().all(|s| s.is_finite()));
    }

    #[test]
    #[cfg(not(feature = "tract-onnx"))]
    fn test_fallback_stem_separation_silence() {
        use crate::stem_separation::separate_stems;

        let silence = alloc::vec![0.0_f32; 100];
        let result = separate_stems("dummy.onnx", &silence, 1);
        assert!(result.is_ok());
        let stems = result.unwrap();

        // Silence in should produce silence out (or very near silence after filters settle)
        let total_energy: f32 = stems
            .vocals
            .iter()
            .chain(stems.drums.iter())
            .chain(stems.bass.iter())
            .chain(stems.other.iter())
            .map(|s| s * s)
            .sum();

        assert!(
            total_energy < 1e-6,
            "Silence input should produce near-silence output: energy={total_energy}"
        );
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_dj_stems_persistent_worker_and_buffer_recycling() {
        use crate::graph::{DataBatch, DataValue, node::GraphNode};

        let mut node = DjStemsNode::default();
        node.ensure_background_initialized();
        let mut pool = AudioBufferPool::new();
        let ctx = ProcessContext {
            channels: 1,
            sample_rate: 44100.0,
            ..ProcessContext::default()
        };

        let frames = 128;
        let mut produced_non_zero = false;

        for iter in 0..20 {
            let mut in_buf = pool.get_audio_buffer(frames, 1);
            for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
                *s = libm::sinf((i + iter * frames) as f32 * 0.08);
            }

            let mut out = node.process_buffer(
                DataBatch::new(vec![DataValue::Audio(in_buf)]),
                frames,
                &mut pool,
                &ctx,
            );
            assert_eq!(out.len(), 4);

            for port in 0..4 {
                if let Some(buf) = out.take_audio(port, &mut pool) {
                    let energy: f32 = buf.as_raw().iter().map(|x| x * x).sum();
                    if energy > 1e-5 {
                        produced_non_zero = true;
                    }
                    pool.return_audio_buffer(buf);
                }
            }

            if produced_non_zero {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        assert!(
            produced_non_zero,
            "Persistent offline DJ stems worker should populate separated stem buffers"
        );
    }

    #[test]
    #[cfg(feature = "std")]
    fn test_dj_stems_reset_restores_bit_exact_multi_block_output() {
        use crate::graph::{DataBatch, DataValue, node::GraphNode};

        const SR: f32 = 48_000.0;
        const FRAMES: usize = 512;
        const CHANNELS: usize = 2;

        let mut pool = AudioBufferPool::new();
        let mut dirty = DjStemsNode::default();
        dirty.activate(f64::from(SR), FRAMES);
        for b in 0..8 {
            let ctx = ProcessContext::new(SR, CHANNELS, (b * FRAMES) as u64);
            let mut in_buf = pool.get_audio_buffer(FRAMES, CHANNELS);
            for (i, s) in in_buf.as_raw_mut().iter_mut().enumerate() {
                *s = 0.85 * libm::sinf((b * FRAMES * CHANNELS + i) as f32 * 0.11);
            }
            let out = dirty.process_buffer(
                DataBatch::new(vec![DataValue::Audio(in_buf)]),
                FRAMES,
                &mut pool,
                &ctx,
            );
            out.return_to_pool(&mut pool);
        }
        dirty.reset();

        let mut fresh = DjStemsNode::default();
        fresh.activate(f64::from(SR), FRAMES);

        let mut saw_energy = false;
        for b in 0..8 {
            let ctx = ProcessContext::new(SR, CHANNELS, (b * FRAMES) as u64);
            let mut ba = pool.get_audio_buffer(FRAMES, CHANNELS);
            let mut bb = pool.get_audio_buffer(FRAMES, CHANNELS);
            for f in 0..FRAMES {
                let t = ((b * FRAMES + f) as f32) / SR;
                let v = f32::midpoint(
                    libm::sinf(core::f32::consts::TAU * 110.0 * t),
                    libm::sinf(core::f32::consts::TAU * 1200.0 * t),
                );
                ba.as_raw_mut()[f * 2] = v;
                ba.as_raw_mut()[f * 2 + 1] = v;
                bb.as_raw_mut()[f * 2] = v;
                bb.as_raw_mut()[f * 2 + 1] = v;
            }
            let mut oa = dirty.process_buffer(
                DataBatch::new(vec![DataValue::Audio(ba)]),
                FRAMES,
                &mut pool,
                &ctx,
            );
            let mut ob = fresh.process_buffer(
                DataBatch::new(vec![DataValue::Audio(bb)]),
                FRAMES,
                &mut pool,
                &ctx,
            );
            for port in 0..4 {
                let bufa = oa.take_audio(port, &mut pool).expect("dirty stem port");
                let bufb = ob.take_audio(port, &mut pool).expect("fresh stem port");
                for (&sa, &sb) in bufa.as_raw().iter().zip(bufb.as_raw().iter()) {
                    assert!(
                        (sa - sb).abs() <= 1.0e-6,
                        "DjStems port {port} block {b} reset mismatch: {sa} vs {sb}"
                    );
                    if sa.abs() > 1.0e-3 {
                        saw_energy = true;
                    }
                }
                pool.return_audio_buffer(bufa);
                pool.return_audio_buffer(bufb);
            }
        }
        assert!(
            saw_energy,
            "DjStems multi-block separation must emit non-zero stems"
        );
    }
}
