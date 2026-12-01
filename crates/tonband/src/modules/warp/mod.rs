//! Warp processing node for time-warping clips, marker grid-locking, and dynamic beat mapping.

pub mod beats_granular;
pub mod complex_pro;
pub mod complex_pv;
pub mod warp_map;

#[cfg(test)]
mod tests;

use alloc::{sync::Arc, vec, vec::Vec};

use audio_engine_macros::audio_node;
pub use beats_granular::{
    BeatSyncGranularWarpKernel, DEFAULT_GRAIN_SIZE, NUM_WARP_GRAINS, TransientLoopMode, WarpGrain,
};
pub use complex_pro::{
    FormantTextureWarpKernel, apply_formant_preservation_to_spectrum,
    extract_cepstral_spectral_envelope_with_fft, extract_spectral_envelope,
};
pub use complex_pv::{
    ComplexPolyphonicPhaseVocoderKernel, PV_FFT_SIZE, PV_HOP_SIZE, PV_NUM_BINS, wrap_phase_pi,
};
pub use warp_map::{
    PiecewiseWarpMap, PiecewiseWarpMarker, TransientOnset, detect_transients_spectral_flux,
};

use crate::{
    data_model::arranger::{PitchCurve, WarpMarker},
    dsp::{ScopedFlushDenormal, analysis::generate_warp_markers},
    fast_math::FastMathExt,
    graph::{AudioBufferPool, ProcessContext},
};

const DEFAULT_SAMPLE_RATE: f32 = 44100.0;
const DEFAULT_BPM: f32 = 120.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const MAX_WARP_CHANNELS: usize = 16;
const MAX_SCRATCH_FRAMES: usize = 8192;
const MIN_PITCH_SEMITONES: f32 = -24.0;
const MAX_PITCH_SEMITONES: f32 = 24.0;
const MIN_GRAIN_MS: f32 = 10.0;
const MAX_GRAIN_MS: f32 = 100.0;
const DEFAULT_GRAIN_MS: f32 = 50.0;

/// Strongly-typed warp algorithm mode selector across all 6 canonical modes.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WarpAlgorithmMode {
    /// Transient-locked granular time/pitch warping (`Beats`).
    #[default]
    Beats = 0,
    /// Pitch-synchronous overlap-add monophonic pitch-period-locked warping (`Tones`).
    Tones = 1,
    /// 4-grain decorrelated Hann grain cloud with stochastic flux jitter (`Texture`).
    Texture = 2,
    /// Varispeed resampling coupling pitch ratio to `1.0 / time_ratio` (`RePitch`).
    RePitch = 3,
    /// 2048-point Identity-Phase-Locked STFT phase vocoder (`Complex`).
    Complex = 4,
    /// Formant-preserving cepstral spectral-envelope STFT phase vocoder (`Complex Pro`).
    ComplexPro = 5,
}

impl WarpAlgorithmMode {
    /// Converts a numeric control parameter (`0.0..=5.0`) into `WarpAlgorithmMode`.
    #[must_use]
    pub fn from_control(value: f32) -> Self {
        match value.fast_round() as i32 {
            0 => Self::Beats,
            1 => Self::Tones,
            2 => Self::Texture,
            3 => Self::RePitch,
            4 => Self::Complex,
            5 => Self::ComplexPro,
            other => {
                crate::logging::debug!("Out-of-range WarpAlgorithmMode {other}, clamping");
                if other < 0 {
                    Self::Beats
                } else {
                    Self::ComplexPro
                }
            }
        }
    }
}

/// Trait defining the common lock-free zero-allocation interface for audio warp engines.
pub trait WarpKernel: Send + Sync {
    /// Resets internal state, phase accumulators, and ring buffers.
    fn reset(&mut self);

    /// Processes a block of audio samples with interpolated time and pitch ratios across the block.
    fn process_block(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        time_ratios: (f32, f32),
        pitch_ratios: (f32, f32),
        formant_preserve: bool,
    );
}

/// Enum container for non-allocating dynamic dispatch over concrete warp kernels.
#[derive(Debug)]
pub enum ConcreteWarpKernel {
    /// Beat-sync granular kernel for drums and percussive clips.
    BeatSyncGranular(BeatSyncGranularWarpKernel),
    /// Complex polyphonic STFT phase vocoder kernel.
    ComplexPhaseVocoder(ComplexPolyphonicPhaseVocoderKernel),
    /// Formant-preserving texture kernel (`Complex Pro`).
    FormantTexture(FormantTextureWarpKernel),
}

impl WarpKernel for ConcreteWarpKernel {
    fn reset(&mut self) {
        match self {
            Self::BeatSyncGranular(k) => k.reset(),
            Self::ComplexPhaseVocoder(k) => k.reset(),
            Self::FormantTexture(k) => k.reset(),
        }
    }

    fn process_block(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        time_ratios: (f32, f32),
        pitch_ratios: (f32, f32),
        formant_preserve: bool,
    ) {
        match self {
            Self::BeatSyncGranular(k) => {
                k.process_block(input, output, time_ratios, pitch_ratios, formant_preserve);
            }
            Self::ComplexPhaseVocoder(k) => {
                k.process_block(input, output, time_ratios, pitch_ratios, formant_preserve);
            }
            Self::FormantTexture(k) => {
                k.process_block(input, output, time_ratios, pitch_ratios, formant_preserve);
            }
        }
    }
}

/// Pre-allocated per-channel warp kernels for zero-allocation real-time mode switching.
#[derive(Debug)]
pub struct ChannelWarpKernels {
    /// Granular and time-domain kernel for `Beats`, `Tones`, `Texture`, and `RePitch`.
    pub granular: BeatSyncGranularWarpKernel,
    /// Complex polyphonic phase vocoder kernel for `Complex` and `ComplexPro`.
    pub phase_vocoder: ComplexPolyphonicPhaseVocoderKernel,
    /// Currently active warp algorithm mode for state transition resets.
    pub active_mode: WarpAlgorithmMode,
}

impl ChannelWarpKernels {
    /// Creates a pre-allocated channel kernel set for all warp algorithm modes.
    #[must_use]
    pub fn new(grain_samples: usize) -> Self {
        Self {
            granular: BeatSyncGranularWarpKernel::new(grain_samples),
            phase_vocoder: ComplexPolyphonicPhaseVocoderKernel::new(),
            active_mode: WarpAlgorithmMode::Beats,
        }
    }

    /// Resets both pre-allocated kernels.
    pub fn reset(&mut self) {
        self.granular.reset();
        self.phase_vocoder.reset();
    }

    fn process_mode(
        &mut self,
        (mode, grain_samples, loop_mode): (WarpAlgorithmMode, usize, TransientLoopMode),
        input: &[f32],
        output: &mut [f32],
        (tr0, tr1): (f32, f32),
        (pr0, pr1): (f32, f32),
    ) {
        if self.active_mode != mode {
            self.active_mode = mode;
            match mode {
                WarpAlgorithmMode::Beats
                | WarpAlgorithmMode::Tones
                | WarpAlgorithmMode::Texture
                | WarpAlgorithmMode::RePitch => self.granular.reset(),
                WarpAlgorithmMode::Complex | WarpAlgorithmMode::ComplexPro => {
                    self.phase_vocoder.reset();
                }
            }
        }
        match mode {
            WarpAlgorithmMode::Beats => {
                self.granular.set_grain_size(grain_samples);
                self.granular.set_loop_mode(loop_mode);
                self.granular
                    .process_block(input, output, (tr0, tr1), (pr0, pr1), false);
            }
            WarpAlgorithmMode::Tones => {
                self.granular
                    .process_tones_psola(input, output, tr0, tr1, pr0, pr1);
            }
            WarpAlgorithmMode::Texture => {
                self.phase_vocoder.formant_preserve_amount = 1.0;
                self.phase_vocoder.enable_texture_floor = true;
                self.granular.set_grain_size(grain_samples);
                self.granular
                    .process_texture_cloud(input, output, tr0, tr1, pr0, pr1);
            }
            WarpAlgorithmMode::RePitch => {
                self.granular.process_repitch(input, output, tr0, tr1);
            }
            WarpAlgorithmMode::Complex => {
                self.phase_vocoder.tones_mode = false;
                self.phase_vocoder.formant_preserve_amount = 0.0;
                self.phase_vocoder.enable_texture_floor = false;
                self.phase_vocoder
                    .process_block(input, output, (tr0, tr1), (pr0, pr1), false);
            }
            WarpAlgorithmMode::ComplexPro => {
                self.phase_vocoder.tones_mode = false;
                self.phase_vocoder.formant_preserve_amount = 1.0;
                self.phase_vocoder.enable_texture_floor = true;
                self.phase_vocoder
                    .process_block(input, output, (tr0, tr1), (pr0, pr1), true);
            }
        }
    }
}

/// High-performance audio warping node with marker-based beat locking and transient snapping.
#[audio_node]
#[node(name = "Warp", doc = "docs/modules/warp.md", bypassable)]
#[inputs(
    position_in(Audio, doc = "Transport position ramp in beats"),
    pitch(Control, Audio, default = 0.0, min = -24.0, max = 24.0, label = "Pitch", unit = "st", doc = "Clip pitch shift in semitones"),
    warp_mode(
        Control,
        default = 0.0,
        min = 0.0,
        max = 5.0,
        label = "Warp Mode",
        labels = ["beats", "tones", "texture", "repitch", "complex", "complex_pro"],
        doc = "0: Beats, 1: Tones, 2: Texture, 3: Complex"
    ),
    grain_size(Control, default = 50.0, min = 10.0, max = 100.0, label = "Grain Size", unit = "ms", doc = "Grain size for Beats/Texture mode"),
    transient_loop_mode(
        Control,
        default = 0.0,
        min = 0.0,
        max = 2.0,
        label = "Transient Loop",
        labels = ["off", "forward", "alternate"],
        doc = "0: Off, 1: Forward, 2: Alternate"
    )
)]
#[outputs(audio_out(Audio, required, doc = "Warped Audio Output"))]
#[derive(Debug)]
pub struct WarpNode {
    pub pitch: f32,
    pub warp_mode: f32,
    pub grain_size: f32,
    pub transient_loop_mode: f32,
    pub sample_data: Option<Arc<Vec<f32>>>,
    pub channels: usize,
    pub sample_rate: f32,
    pub source_bpm: f32,
    pub target_bpm: f32,
    pub start_beat: f64,
    pub length_beats: f64,
    pub warp_markers: Vec<WarpMarker>,
    pub piecewise_warp_map: Option<PiecewiseWarpMap>,
    pub pitch_curve: Option<PitchCurve>,
    kernels: Vec<ChannelWarpKernels>,
    source_position: f64,
    rendered_frames: u64,
    in_scratch: Vec<f32>,
    out_scratch: Vec<f32>,
}

impl Default for WarpNode {
    fn default() -> Self {
        Self::new()
    }
}

impl WarpNode {
    /// Creates a new `WarpNode` with pre-allocated granular and STFT phase vocoder kernels per channel.
    #[must_use]
    pub fn new() -> Self {
        let kernels = (0..MAX_WARP_CHANNELS)
            .map(|_| ChannelWarpKernels::new(512))
            .collect();
        Self {
            pitch: 0.0,
            warp_mode: 0.0,
            grain_size: DEFAULT_GRAIN_MS,
            transient_loop_mode: 0.0,
            sample_data: None,
            channels: 2,
            sample_rate: DEFAULT_SAMPLE_RATE,
            source_bpm: DEFAULT_BPM,
            target_bpm: DEFAULT_BPM,
            start_beat: 0.0,
            length_beats: 4.0,
            warp_markers: Vec::new(),
            piecewise_warp_map: None,
            pitch_curve: None,
            kernels,
            source_position: 0.0,
            rendered_frames: 0,
            in_scratch: vec![0.0; MAX_SCRATCH_FRAMES],
            out_scratch: vec![0.0; MAX_SCRATCH_FRAMES],
        }
    }

    /// Resets DSP stretcher state and position cursor.
    pub fn reset_impl(&mut self) {
        for k in &mut self.kernels {
            k.reset();
        }
        self.source_position = 0.0;
        self.rendered_frames = 0;
        self.in_scratch.fill(0.0);
        self.out_scratch.fill(0.0);
    }

    /// Handles incoming graph configuration messages (warp markers and pitch curve updates).
    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::UpdateWarpMarkers { warp_markers } => {
                self.warp_markers = warp_markers;
            }
            crate::graph::GraphMessage::UpdatePitchCurve { pitch_curve } => {
                self.pitch_curve = pitch_curve;
            }
            other => {
                crate::logging::debug!("Ignored unhandled GraphMessage in WarpNode: {other:?}");
            }
        }
    }

    /// Maps a clip-relative beat offset to a target sample index using piecewise linear warp markers.
    #[must_use]
    pub fn map_beat_to_sample(&self, beat_offset: f64) -> f64 {
        if let Some(ref wm) = self.piecewise_warp_map {
            return wm
                .beat_to_source_frame(beat_offset, self.source_bpm, self.sample_rate)
                .0;
        }
        map_beat_to_sample(
            &self.warp_markers,
            beat_offset,
            self.source_bpm,
            self.sample_rate,
        )
    }

    /// Returns the current source sample frame cursor position.
    #[must_use]
    pub const fn source_position(&self) -> f64 {
        self.source_position
    }

    /// Seeks to `beat_offset` within the clip and primes the 2048-sample STFT phase vocoder.
    ///
    /// Pre-warms `PV_FFT_SIZE` frames from preceding source audio so mid-clip playback starts
    /// with full spectral amplitude and phase coherence.
    pub fn seek_and_prime(&mut self, beat_offset: f64) -> f64 {
        let target_frame = self.map_beat_to_sample(beat_offset).max(0.0);
        self.reset_impl();
        self.source_position = target_frame;

        let Some(sample_data) = self.sample_data.as_deref() else {
            return target_frame;
        };
        if sample_data.is_empty() {
            return target_frame;
        }

        let channels = self.channels.max(1).min(self.kernels.len());
        let prime_len = PV_FFT_SIZE.min(self.in_scratch.len());
        let target_idx = target_frame as usize;
        let start_idx = target_idx.saturating_sub(prime_len);
        let actual_len = target_idx.saturating_sub(start_idx);
        if actual_len == 0 {
            return target_frame;
        }

        let mode = WarpAlgorithmMode::from_control(self.warp_mode);
        let loop_mode = TransientLoopMode::from_control(self.transient_loop_mode);
        let grain_samples =
            ((self.grain_size * 0.001 * self.sample_rate).fast_round() as usize).clamp(64, 8192);
        let pitch_ratio = crate::fast_math::semitone_ratio(
            self.pitch.clamp(MIN_PITCH_SEMITONES, MAX_PITCH_SEMITONES),
        );

        for (ch, ch_kernel) in self.kernels.iter_mut().enumerate().take(channels) {
            for (i, slot) in self.in_scratch.iter_mut().enumerate().take(actual_len) {
                let frame_idx = (start_idx + i).saturating_mul(channels).saturating_add(ch);
                *slot = sample_data.get(frame_idx).copied().unwrap_or(0.0);
            }
            ch_kernel.process_mode(
                (mode, grain_samples, loop_mode),
                &self.in_scratch[..actual_len],
                &mut self.out_scratch[..actual_len],
                (1.0, 1.0),
                (pitch_ratio, pitch_ratio),
            );
        }

        target_frame
    }

    /// Generates warp markers by analyzing transients in `sample_data` and snapping to `grid_division`.
    pub fn generate_and_apply_warp_markers(&mut self, grid_division: f64) {
        if let Some(samples) = &self.sample_data {
            let sr = if self.sample_rate > 0.0 {
                self.sample_rate as u32
            } else {
                DEFAULT_SAMPLE_RATE as u32
            };
            let ch = self.channels.max(1) as u32;
            let (detected_bpm, markers) =
                generate_warp_markers(samples, sr, ch, Some(self.source_bpm), grid_division);
            if self.source_bpm == 0.0 || (self.source_bpm - DEFAULT_BPM).abs() < f32::EPSILON {
                self.source_bpm = detected_bpm;
            }
            self.warp_markers = markers;
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: WarpNodeInputs,
        outputs: &mut WarpNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let _denormal_guard = ScopedFlushDenormal::new();
        if self.sample_rate <= 0.0 && context.sample_rate > 0.0 {
            self.sample_rate = context.sample_rate as f32;
        }
        let mut out_buf = pool.get_audio_buffer_zeroed(frames, context.channels);
        if frames == 0 || self.sample_data.as_deref().is_none_or(Vec::is_empty) {
            if let Some(b) = inputs.position_in {
                pool.return_audio_buffer(b);
            }
            outputs.set_audio_out(out_buf, pool);
            return;
        }

        if inputs.pitch.base().is_finite() {
            self.pitch = inputs
                .pitch
                .base()
                .clamp(MIN_PITCH_SEMITONES, MAX_PITCH_SEMITONES);
        }
        if inputs.warp_mode.base().is_finite() {
            self.warp_mode = inputs.warp_mode.base().clamp(0.0, 5.0);
        }
        if inputs.grain_size.base().is_finite() {
            self.grain_size = inputs.grain_size.base().clamp(MIN_GRAIN_MS, MAX_GRAIN_MS);
        }
        if inputs.transient_loop_mode.base().is_finite() {
            self.transient_loop_mode = inputs.transient_loop_mode.base().clamp(0.0, 2.0);
        }

        let target_bpm = if self.target_bpm > 0.0 {
            self.target_bpm
        } else if context.transport.bpm > 0.0 {
            context.transport.bpm
        } else {
            DEFAULT_BPM
        };
        let beats_per_frame =
            f64::from(target_bpm) / (SECONDS_PER_MINUTE * context.sample_rate.max(1.0));
        let current_pos_beats = inputs
            .position_in
            .as_ref()
            .map_or((self.rendered_frames as f64) * beats_per_frame, |pos_in| {
                pos_in.as_raw().first().map_or(0.0, |&v| f64::from(v))
            });
        if let Some(b) = inputs.position_in {
            pool.return_audio_buffer(b);
        } else {
            self.rendered_frames = self.rendered_frames.saturating_add(frames as u64);
        }

        let sr_ratio = if context.sample_rate > 0.0 {
            self.sample_rate / context.sample_rate as f32
        } else {
            1.0
        };
        let mode = WarpAlgorithmMode::from_control(self.warp_mode);
        let loop_mode = TransientLoopMode::from_control(self.transient_loop_mode);
        let grain_samples =
            ((self.grain_size * 0.001 * self.sample_rate).fast_round() as usize).clamp(64, 8192);
        let channels = self.channels.max(1).min(self.kernels.len());
        let out_channels = context.channels.max(1);
        let out_raw = out_buf.as_raw_mut();

        let mut offset = 0usize;
        let max_chunk = self.out_scratch.len().min(2048);
        while offset < frames {
            let mut chunk_frames = (frames - offset).min(max_chunk);
            let sub_beat_start = current_pos_beats + (offset as f64) * beats_per_frame;
            let clip_offset_start = sub_beat_start - self.start_beat;
            let mut clip_offset_end = clip_offset_start + (chunk_frames as f64) * beats_per_frame;
            let mut crossed_marker = false;

            if let Some(ref wm) = self.piecewise_warp_map {
                for m in wm.markers() {
                    if (m.timeline_beat - clip_offset_start).abs() <= beats_per_frame * 0.5 {
                        crossed_marker = true;
                    } else if m.timeline_beat > clip_offset_start + beats_per_frame * 0.5
                        && m.timeline_beat < clip_offset_end
                    {
                        let frames_to_marker =
                            libm::round((m.timeline_beat - clip_offset_start) / beats_per_frame)
                                as usize;
                        if frames_to_marker > 0 && frames_to_marker < chunk_frames {
                            chunk_frames = frames_to_marker;
                            clip_offset_end =
                                clip_offset_start + (chunk_frames as f64) * beats_per_frame;
                        }
                        break;
                    }
                }
            }

            let sample_pos_start = self.map_beat_to_sample(clip_offset_start);
            let sample_pos_end = self.map_beat_to_sample(clip_offset_end);
            let sample_count = (sample_pos_end - sample_pos_start).abs().max(1.0);
            let warp_speed = (sample_count / (chunk_frames as f64)) as f32;
            let time_ratio = 1.0 / (warp_speed * sr_ratio).max(0.01);

            let pitch_curve_start = self
                .pitch_curve
                .as_ref()
                .map_or(0.0, |c| c.lane.evaluate_at(sub_beat_start));
            let pitch_curve_end = self.pitch_curve.as_ref().map_or(0.0, |c| {
                c.lane
                    .evaluate_at(sub_beat_start + (chunk_frames as f64) * beats_per_frame)
            });
            let pitch_ratio_start = crate::fast_math::semitone_ratio(
                (self.pitch + pitch_curve_start).clamp(MIN_PITCH_SEMITONES, MAX_PITCH_SEMITONES),
            );
            let pitch_ratio_end = crate::fast_math::semitone_ratio(
                (self.pitch + pitch_curve_end).clamp(MIN_PITCH_SEMITONES, MAX_PITCH_SEMITONES),
            );

            let in_frames = (((sample_count as f32) / sr_ratio.max(0.01)).fast_round() as usize)
                .clamp(1, self.in_scratch.len());
            let Some(sample_data) = self.sample_data.as_deref() else {
                break;
            };

            for (ch, ch_kernel) in self
                .kernels
                .iter_mut()
                .enumerate()
                .take(channels.min(out_channels))
            {
                if crossed_marker && mode == WarpAlgorithmMode::Beats {
                    ch_kernel.granular.anchor_to_current_write();
                }
                let mut read_pos = sample_pos_start;
                let step = f64::from(sr_ratio);
                for slot in self.in_scratch.iter_mut().take(in_frames) {
                    *slot = if read_pos >= 0.0 && read_pos.is_finite() {
                        let idx = (read_pos as usize)
                            .saturating_mul(channels)
                            .saturating_add(ch);
                        sample_data.get(idx).map_or(0.0, |&v| v)
                    } else {
                        0.0
                    };
                    read_pos += step;
                }

                ch_kernel.process_mode(
                    (mode, grain_samples, loop_mode),
                    &self.in_scratch[..in_frames],
                    &mut self.out_scratch[..chunk_frames],
                    (time_ratio, time_ratio),
                    (pitch_ratio_start, pitch_ratio_end),
                );

                for (i, &sample) in self.out_scratch.iter().enumerate().take(chunk_frames) {
                    let dst_idx = (offset + i) * out_channels + ch;
                    if dst_idx < out_raw.len() {
                        out_raw[dst_idx] = sample;
                    }
                }
            }

            self.source_position = sample_pos_end;
            offset += chunk_frames;
        }

        outputs.set_audio_out(out_buf, pool);
    }
}

/// Computes the piecewise linear sample offset for a given beat offset across warp markers.
#[must_use]
pub fn map_beat_to_sample(
    markers: &[WarpMarker],
    beat_offset: f64,
    source_bpm: f32,
    sample_rate: f32,
) -> f64 {
    let bpm = if source_bpm > 0.0 {
        source_bpm
    } else {
        DEFAULT_BPM
    };
    let sr = if sample_rate > 0.0 {
        sample_rate
    } else {
        DEFAULT_SAMPLE_RATE
    };
    let default_samples_per_beat = SECONDS_PER_MINUTE * f64::from(sr) / f64::from(bpm);
    if markers.is_empty() {
        return beat_offset * default_samples_per_beat;
    }

    for w in markers.windows(2) {
        let (m1, m2) = (&w[0], &w[1]);
        if beat_offset >= m1.beat_offset && beat_offset <= m2.beat_offset {
            let beat_span = m2.beat_offset - m1.beat_offset;
            if beat_span <= 1e-9 {
                return m1.sample_offset as f64;
            }
            let t = (beat_offset - m1.beat_offset) / beat_span;
            return (m1.sample_offset as f64)
                + t * ((m2.sample_offset as f64) - (m1.sample_offset as f64));
        }
    }

    if let Some(first) = markers.first()
        && beat_offset < first.beat_offset
    {
        if let [m1, m2, ..] = markers
            && (m2.beat_offset - m1.beat_offset) > 1e-9
        {
            let rate = ((m2.sample_offset as f64) - (m1.sample_offset as f64))
                / (m2.beat_offset - m1.beat_offset);
            return (m1.sample_offset as f64) + (beat_offset - m1.beat_offset) * rate;
        }
        return (first.sample_offset as f64)
            - (first.beat_offset - beat_offset) * default_samples_per_beat;
    }

    if let Some(last) = markers.last()
        && beat_offset > last.beat_offset
    {
        if let [.., m1, m2] = markers
            && (m2.beat_offset - m1.beat_offset) > 1e-9
        {
            let rate = ((m2.sample_offset as f64) - (m1.sample_offset as f64))
                / (m2.beat_offset - m1.beat_offset);
            return (last.sample_offset as f64) + (beat_offset - last.beat_offset) * rate;
        }
        return (last.sample_offset as f64)
            + (beat_offset - last.beat_offset) * default_samples_per_beat;
    }

    beat_offset * default_samples_per_beat
}
