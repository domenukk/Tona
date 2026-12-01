//! Zero-allocation audio-to-GPU visual feature tap and lock-free frame uniform bridge.
//!
//! [`VideoOutNode`] extracts multi-stem envelopes, 3-band energy splits, 64-bin
//! log-spaced [`microfft`] spectra, 256-sample stereo Lissajous/oscilloscope slices,
//! and audio-rate shader parameter modulations on the real-time audio thread with
//! **zero heap allocations**. At exact video frame boundaries ($\Delta N = f_s / \text{fps}$),
//! it pushes a 16-byte-aligned [`VisualFrameUniforms`] packet (`bytemuck::Pod`) into
//! a lock-free [`rtrb::Producer<VisualFrameUniforms>`] consumed by `tona_video`.

use alloc::boxed::Box;

use audio_engine_macros::audio_node;
use bytemuck::{Pod, Zeroable};
use rtrb::Producer;

use crate::{
    fast_math::ext::MissingFloatExt,
    graph::{AudioBuffer, AudioBufferPool, NodeSubsystemRole, ProcessContext, SendProducer},
};

/// Maximum number of discrete stem feature taps supported by [`VideoOutNode`].
pub const MAX_VISUAL_STEMS: usize = 8;

/// Number of log-spaced FFT magnitude bins packed into [`VisualFrameUniforms`].
pub const VISUAL_SPECTRUM_BINS: usize = 64;

/// Number of stereo `[L, R]` waveform samples packed into [`VisualFrameUniforms`].
pub const VISUAL_SCOPE_SAMPLES: usize = 256;

/// Number of user/shader modulation parameters packed into [`VisualFrameUniforms`].
pub const VISUAL_SHADER_PARAMS: usize = 20;

/// FFT window size used for real-time spectrum and spectral flux extraction.
const FFT_WINDOW_SIZE: usize = 512;

/// Per-stem audio-reactive feature vector (`32` bytes, 16-byte aligned compatible).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct StemVisualFeatures {
    /// Short-window RMS amplitude (`0.0..=1.0+`).
    pub rms: f32,
    /// Instantaneous sample peak (`0.0..=1.0+`).
    pub peak: f32,
    /// Attack/release smoothed amplitude envelope (`0.0..=1.0+`).
    pub envelope: f32,
    /// Positive frame-to-frame onset energy delta (`0.0..=1.0+`).
    pub spectral_flux: f32,
    /// Normalized zero-crossing / high-band brightness (`0.0..=1.0`).
    pub spectral_centroid_norm: f32,
    /// Sub-bass band energy (`20..120 Hz`).
    pub sub_energy: f32,
    /// Midrange band energy (`120..2500 Hz`).
    pub mid_energy: f32,
    /// High-frequency air/transient band energy (`2500..20000 Hz`).
    pub high_energy: f32,
}

/// Complete per-frame GPU uniform + storage buffer payload (`2704` bytes, 16-byte aligned).
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct VisualFrameUniforms {
    /// Song transport time in seconds.
    pub time_seconds: f32,
    /// Song beat position (quarter-note beats from start).
    pub beat_position: f32,
    /// Current transport tempo in BPM.
    pub bpm: f32,
    /// Monotonically increasing 0-based video frame index.
    pub frame_index: u32,
    /// Target video resolution `[width, height]` in pixels.
    pub resolution: [u32; 2],
    /// Target video frame rate in frames per second.
    pub fps: f32,
    /// Color palette preset selector (`0..16`).
    pub palette_id: u32,
    /// Master stereo RMS `[left, right]`.
    pub master_rms: [f32; 2],
    /// Master stereo instantaneous peak `[left, right]`.
    pub master_peak: [f32; 2],
    /// Stereo phase correlation in `[-1.0, 1.0]`.
    pub stereo_correlation: f32,
    /// Master spectral centroid in Hz.
    pub spectral_centroid_hz: f32,
    /// Master half-wave rectified spectral flux (`0.0..=1.0+`).
    pub spectral_flux: f32,
    /// Beat/transient gate signal (`0.0..=1.0`).
    pub transient_gate: f32,
    /// Modulatable shader uniforms:
    /// `[0]=bloom, [1]=kaleidoscope, [2]=reactivity, [3]=camera_shake, [4]=zoom, [5]=rotation, [6]=spectrum_mode, [7]=scope_mode, [8]=color_theme, [9]=hue_shift, [10]=aberration, [11]=vignette, [12]=mirror_mode, [13]=speed, [14]=contrast, [15]=strobe, [16]=morph, [17]=target_scene, [18]=scene_mix, [19]=transition_mode`.
    pub shader_params: [f32; VISUAL_SHADER_PARAMS],
    /// Per-stem extracted visual features (`kick, snare, hat, bass, lead, pad, vocal, fx`).
    pub stems: [StemVisualFeatures; MAX_VISUAL_STEMS],
    /// 64 logarithmically spaced spectrum magnitude bins in `[0.0, 1.0]`.
    pub spectrum_bins: [f32; VISUAL_SPECTRUM_BINS],
    /// 256-sample stereo `[L, R]` waveform snapshot for oscilloscope and Lissajous vectorscope.
    pub scope_xy: [[f32; 2]; VISUAL_SCOPE_SAMPLES],
}

const _: () = assert!(core::mem::size_of::<StemVisualFeatures>() == 32);
const _: () = assert!(core::mem::size_of::<VisualFrameUniforms>() == 2704);
const _: () = assert!(core::mem::align_of::<VisualFrameUniforms>() == 16);

impl Default for VisualFrameUniforms {
    fn default() -> Self {
        Self::zeroed()
    }
}

mod follower;

use follower::{StemFollowerCoeffs, StemFollowerState};

/// Real-time audio-to-GPU feature extractor and frame packet emitter.
#[derive(Debug)]
#[audio_node]
#[node(
    name = "VideoOut",
    doc = "docs/modules/video_out.md",
    leading = "source",
    manual_state,
    cannot_cluster
)]
#[inputs(
    r#in(Audio, doc = "Master stereo audio input for visualization and passthrough."),
    stem_kick(Audio, doc = "Kick drum stem feature tap."),
    stem_snare(Audio, doc = "Snare/clap stem feature tap."),
    stem_hat(Audio, doc = "Hi-hat/cymbal stem feature tap."),
    stem_bass(Audio, doc = "Sub/mid bass stem feature tap."),
    stem_lead(Audio, doc = "Lead synth stem feature tap."),
    stem_pad(Audio, doc = "Pad/chord bed stem feature tap."),
    stem_vocal(Audio, doc = "Vocal/formant stem feature tap."),
    stem_fx(Audio, doc = "Riser/impact FX stem feature tap."),
    fps(
        Control,
        Audio,
        min = 1.0,
        max = 240.0,
        default = 60.0,
        unit = "fps",
        doc = "Target video frame rate."
    ),
    width(
        Control,
        min = 16.0,
        max = 7680.0,
        default = 1920.0,
        unit = "px",
        doc = "Target video width in pixels."
    ),
    height(
        Control,
        min = 16.0,
        max = 4320.0,
        default = 1080.0,
        unit = "px",
        doc = "Target video height in pixels."
    ),
    bloom(
        Control,
        Audio,
        min = 0.0,
        max = 2.0,
        default = 0.85,
        doc = "HDR Kawase bloom intensity."
    ),
    kaleidoscope(
        Control,
        Audio,
        min = 1.0,
        max = 24.0,
        default = 1.0,
        doc = "Kaleidoscope mirror symmetry fold count."
    ),
    reactivity(
        Control,
        Audio,
        min = 0.0,
        max = 4.0,
        default = 1.0,
        doc = "Global audio-reactivity modulation depth."
    ),
    palette(
        Control,
        Audio,
        min = 0.0,
        max = 32.0,
        default = 0.0,
        doc = "Color palette and scene preset index."
    ),
    camera_shake(
        Control,
        Audio,
        min = 0.0,
        max = 2.0,
        default = 0.25,
        doc = "Kick/sub-driven camera impulse shake."
    ),
    zoom(
        Control,
        Audio,
        min = 0.1,
        max = 10.0,
        default = 1.0,
        doc = "Scene camera zoom factor."
    ),
    rotation(
        Control,
        Audio,
        min = -6.2831855,
        max = 6.2831855,
        default = 0.0,
        unit = "rad",
        doc = "Scene camera roll rotation in radians."
    ),
    spectrum_mode(
        Control,
        Audio,
        min = 0.0,
        max = 16.0,
        default = 0.0,
        doc = "Modular spectrum analyzer overlay mode."
    ),
    scope_mode(
        Control,
        Audio,
        min = 0.0,
        max = 16.0,
        default = 0.0,
        doc = "Modular oscilloscope and Lissajous overlay mode."
    ),
    color_theme(
        Control,
        Audio,
        min = 0.0,
        max = 16.0,
        default = 0.0,
        doc = "Modular color grading theme override."
    ),
    hue_shift(
        Control,
        Audio,
        min = -1.0,
        max = 1.0,
        default = 0.0,
        doc = "Continuous perceptual hue rotation offset."
    ),
    aberration(
        Control,
        Audio,
        min = 0.0,
        max = 2.0,
        default = 0.35,
        doc = "Radial lens chromatic aberration intensity."
    ),
    vignette(
        Control,
        Audio,
        min = 0.0,
        max = 2.0,
        default = 0.50,
        doc = "Cinema anamorphic vignette and scanline depth."
    ),
    mirror_mode(
        Control,
        Audio,
        min = 0.0,
        max = 4.0,
        default = 0.0,
        doc = "Domain symmetry folding mode."
    ),
    speed(
        Control,
        Audio,
        min = 0.0,
        max = 4.0,
        default = 1.0,
        doc = "Scene time-warp animation speed multiplier."
    ),
    contrast(
        Control,
        Audio,
        min = 0.5,
        max = 2.5,
        default = 1.0,
        doc = "Filmic S-curve contrast and saturation boost."
    ),
    strobe(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Beat-locked transient flash intensity."
    ),
    morph(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Intra-scene 3D geometry and topology morph factor."
    ),
    target_scene(
        Control,
        Audio,
        min = -1.0,
        max = 32.0,
        default = -1.0,
        doc = "Target scene preset index for seamless morph transitions."
    ),
    scene_mix(
        Control,
        Audio,
        min = 0.0,
        max = 1.0,
        default = 0.0,
        doc = "Inter-scene morph and blend progress between palette and target_scene."
    ),
    transition_mode(
        Control,
        Audio,
        min = 0.0,
        max = 5.0,
        default = 0.0,
        doc = "Spatial and HDR scene transition morph style."
    )
)]
#[outputs(out(Audio, required, doc = "Zero-latency stereo audio passthrough."))]
pub struct VideoOutNode {
    /// Lock-free SPSC ring buffer producer to the GPU video worker.
    pub producer: Option<SendProducer<VisualFrameUniforms>>,
    /// Target video frame rate.
    pub fps: f32,
    /// Target frame width in pixels.
    pub width: f32,
    /// Target frame height in pixels.
    pub height: f32,
    /// HDR bloom intensity.
    pub bloom: f32,
    /// Kaleidoscope fold count.
    pub kaleidoscope: f32,
    /// Audio-reactivity scale.
    pub reactivity: f32,
    /// Palette / scene index.
    pub palette: f32,
    /// Kick-driven camera shake.
    pub camera_shake: f32,
    /// Camera zoom factor.
    pub zoom: f32,
    /// Camera rotation in radians.
    pub rotation: f32,
    /// Modular spectrum overlay mode (`0..=6`).
    pub spectrum_mode: f32,
    /// Modular scope overlay mode (`0..=6`).
    pub scope_mode: f32,
    /// Modular color grading theme (`0..=7`).
    pub color_theme: f32,
    /// Perceptual hue rotation offset (`-1.0..=1.0`).
    pub hue_shift: f32,
    /// Radial lens chromatic aberration (`0.0..=2.0`).
    pub aberration: f32,
    /// Cinema anamorphic vignette and scanlines (`0.0..=2.0`).
    pub vignette: f32,
    /// Domain symmetry folding mode (`0..=4`).
    pub mirror_mode: f32,
    /// Time-warp speed multiplier (`0.0..=4.0`).
    pub speed: f32,
    /// Filmic contrast boost (`0.5..=2.5`).
    pub contrast: f32,
    /// Beat-locked strobe intensity (`0.0..=1.0`).
    pub strobe: f32,
    /// Intra-scene 3D geometry morph (`0.0..=1.0`).
    pub morph: f32,
    /// Target scene preset index for morph transitions (`-1.0..=32.0`).
    pub target_scene: f32,
    /// Inter-scene morph progress (`0.0..=1.0`).
    pub scene_mix: f32,
    /// Spatial and HDR scene transition morph style (`0.0..=5.0`).
    pub transition_mode: f32,
    /// Active scene ID for automatic step-transition morph slewing.
    active_scene_id: u32,
    /// Outgoing scene ID during automatic step-transition morph slewing.
    prev_scene_id: u32,
    /// Automatic scene-transition morph progress (`0.0..=1.0`).
    auto_morph_progress: f32,
    /// Previous emitted frame beat position for transition slewing.
    last_beat_position: f32,
    /// Drift-free integer Bresenham sample accumulator (`fps_scaled` vs `sr_scaled`).
    sample_accum: u64,
    /// Monotonic emitted video frame counter.
    frame_index: u32,
    /// Total samples processed since reset.
    samples_processed: u64,
    /// Consecutive silent samples observed on master + stems.
    silent_samples: usize,
    /// Pre-allocated circular buffer for 512-point real FFT.
    fft_ring: Box<[f32; FFT_WINDOW_SIZE]>,
    /// Current write cursor in `fft_ring`.
    fft_write_pos: usize,
    /// Precomputed Hann window for 512-point FFT.
    hann_window: Box<[f32; FFT_WINDOW_SIZE]>,
    /// Precomputed `[k_start, k_end]` FFT bin bounds for the 64 log-spaced visual bars.
    bin_ranges: Box<[(usize, usize); VISUAL_SPECTRUM_BINS]>,
    /// Previous frame's 64 log-spaced spectrum bins for spectral flux & smoothing.
    prev_spectrum_bins: Box<[f32; VISUAL_SPECTRUM_BINS]>,
    /// Smoothed 64 log-spaced spectrum bins.
    smoothed_bins: Box<[f32; VISUAL_SPECTRUM_BINS]>,
    /// Pre-allocated 256-sample stereo `[L, R]` waveform ring for XY / oscilloscope display.
    scope_ring: Box<[[f32; 2]; VISUAL_SCOPE_SAMPLES]>,
    /// Current write cursor in `scope_ring`.
    scope_write_pos: usize,
    /// Master stereo accumulators since last emitted video frame.
    master_sum_sq: [f32; 2],
    master_peak: [f32; 2],
    master_lr_prod: f32,
    master_sample_count: u32,
    /// Per-stem zero-allocation feature followers.
    stem_states: Box<[StemFollowerState; MAX_VISUAL_STEMS]>,
    /// Most recent emitted frame uniforms (for deterministic inspection in tests/UI).
    last_frame: Box<VisualFrameUniforms>,
    /// Total number of frames dropped due to a full live-preview ringbuffer.
    dropped_frames: u64,
    /// Whether video feature extraction is manually bypassed.
    pub is_bypassed: bool,
}

/// Fixed-point scale factor (`10^3`, milli-Hz / milli-fps) converting `fps` and `sample_rate`
/// to exact integer cadence steps without `f32` mantissa rounding noise (e.g. `59.94_f32 -> 59_940`).
const BRESENHAM_SCALE: f64 = 1_000.0;

// SAFETY: `producer` is only accessed through `&mut self` on the audio thread.
unsafe impl Sync for VideoOutNode {}

impl Default for VideoOutNode {
    fn default() -> Self {
        Self::new(None)
    }
}

impl VideoOutNode {
    /// Creates a new `VideoOutNode` connected to an optional lock-free `rtrb::Producer`.
    #[must_use]
    pub fn new(producer: Option<Producer<VisualFrameUniforms>>) -> Self {
        let mut hann_window = Box::new([0.0_f32; FFT_WINDOW_SIZE]);
        let denom = (FFT_WINDOW_SIZE - 1) as f32;
        let mut i = 0;
        while i < FFT_WINDOW_SIZE {
            let phase = 2.0 * core::f32::consts::PI * (i as f32) / denom;
            hann_window[i] = 0.5 * (1.0 - libm::cosf(phase));
            i += 1;
        }

        let mut bin_ranges = Box::new([(1usize, 2usize); VISUAL_SPECTRUM_BINS]);
        let mut bin_idx = 0;
        while bin_idx < VISUAL_SPECTRUM_BINS {
            let t0 = (bin_idx as f32) / (VISUAL_SPECTRUM_BINS as f32);
            let t1 = ((bin_idx + 1) as f32) / (VISUAL_SPECTRUM_BINS as f32);
            let k_start = (libm::powf(255.0, t0) as usize).clamp(1, 254);
            let k_end = (libm::powf(255.0, t1) as usize).max(k_start + 1).min(255);
            bin_ranges[bin_idx] = (k_start, k_end);
            bin_idx += 1;
        }

        Self {
            producer: producer.map(SendProducer),
            fps: 60.0,
            width: 1920.0,
            height: 1080.0,
            bloom: 0.85,
            kaleidoscope: 1.0,
            reactivity: 1.0,
            palette: 0.0,
            camera_shake: 0.25,
            zoom: 1.0,
            rotation: 0.0,
            spectrum_mode: 0.0,
            scope_mode: 0.0,
            color_theme: 0.0,
            hue_shift: 0.0,
            aberration: 0.35,
            vignette: 0.50,
            mirror_mode: 0.0,
            speed: 1.0,
            contrast: 1.0,
            strobe: 0.0,
            morph: 0.0,
            target_scene: -1.0,
            scene_mix: 0.0,
            transition_mode: 0.0,
            active_scene_id: 0,
            prev_scene_id: 0,
            auto_morph_progress: 1.0,
            last_beat_position: 0.0,
            sample_accum: 0,
            frame_index: 0,
            samples_processed: 0,
            silent_samples: FFT_WINDOW_SIZE,
            fft_ring: Box::new([0.0; FFT_WINDOW_SIZE]),
            fft_write_pos: 0,
            hann_window,
            bin_ranges,
            prev_spectrum_bins: Box::new([0.0; VISUAL_SPECTRUM_BINS]),
            smoothed_bins: Box::new([0.0; VISUAL_SPECTRUM_BINS]),
            scope_ring: Box::new([[0.0; 2]; VISUAL_SCOPE_SAMPLES]),
            scope_write_pos: 0,
            master_sum_sq: [0.0; 2],
            master_peak: [0.0; 2],
            master_lr_prod: 0.0,
            master_sample_count: 0,
            stem_states: Box::new([StemFollowerState::default(); MAX_VISUAL_STEMS]),
            last_frame: Box::new(VisualFrameUniforms::zeroed()),
            dropped_frames: 0,
            is_bypassed: false,
        }
    }

    /// Attaches or replaces the lock-free `rtrb::Producer<VisualFrameUniforms>`.
    pub fn set_producer(&mut self, producer: Option<Producer<VisualFrameUniforms>>) {
        self.producer = producer.map(SendProducer);
    }

    /// Returns the total number of video frames emitted since construction or `reset()`.
    #[must_use]
    pub const fn emitted_frames(&self) -> u32 {
        self.frame_index
    }

    /// Returns the total number of video frames dropped due to a full live-preview ringbuffer.
    #[must_use]
    pub const fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    /// Returns the most recently constructed [`VisualFrameUniforms`] packet.
    #[must_use]
    pub fn last_frame(&self) -> &VisualFrameUniforms {
        &self.last_frame
    }

    #[must_use]
    pub const fn subsystem_role_impl(&self) -> NodeSubsystemRole {
        NodeSubsystemRole::VideoSink
    }

    #[must_use]
    pub const fn is_bypassed_impl(&self) -> bool {
        self.is_bypassed
    }

    pub const fn set_bypass_impl(&mut self, bypass: bool) {
        self.is_bypassed = bypass;
    }

    pub const fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    pub const fn active_voices_impl(&self) -> u32 {
        0
    }

    pub const fn get_midi_output_impl(
        &mut self,
    ) -> Option<alloc::vec::Vec<crate::events::TimedMidiEvent>> {
        None
    }

    pub fn handle_message_impl(&mut self, _message: crate::graph::GraphMessage) {}

    pub const fn latency_samples_impl(&self) -> u32 {
        0
    }

    pub fn reset_impl(&mut self) {
        self.sample_accum = 0;
        self.frame_index = 0;
        self.dropped_frames = 0;
        self.samples_processed = 0;
        self.silent_samples = FFT_WINDOW_SIZE;
        self.active_scene_id = 0;
        self.prev_scene_id = 0;
        self.auto_morph_progress = 1.0;
        self.last_beat_position = 0.0;
        self.fft_ring.fill(0.0);
        self.fft_write_pos = 0;
        self.prev_spectrum_bins.fill(0.0);
        self.smoothed_bins.fill(0.0);
        self.scope_ring.fill([0.0; 2]);
        self.scope_write_pos = 0;
        self.master_sum_sq = [0.0; 2];
        self.master_peak = [0.0; 2];
        self.master_lr_prod = 0.0;
        self.master_sample_count = 0;
        self.stem_states.fill(StemFollowerState::default());
    }

    #[inline]
    fn sample_from_audio_buf(buf: Option<&AudioBuffer>, frame: usize) -> (f32, f32) {
        let Some(b) = buf else {
            return (0.0, 0.0);
        };
        if b.is_silent() {
            return (0.0, 0.0);
        }
        let ch = b.channels().max(1);
        let raw = b.as_raw();
        let base = frame * ch;
        if base >= raw.len() {
            return (0.0, 0.0);
        }
        let gain = b.gain;
        let l = raw[base] * gain;
        let r = if ch > 1 && base + 1 < raw.len() {
            raw[base + 1] * gain
        } else {
            l
        };
        (l, r)
    }

    fn compute_fft_features(&mut self, sample_rate: f32) -> (f32, f32) {
        if self.silent_samples >= FFT_WINDOW_SIZE {
            self.prev_spectrum_bins.fill(0.0);
            for b in &mut *self.smoothed_bins {
                *b *= 0.78;
                if *b < 1e-5 {
                    *b = 0.0;
                }
            }
            return (0.0, 0.0);
        }

        let mut fft_buf = [0.0_f32; FFT_WINDOW_SIZE];
        let mask = FFT_WINDOW_SIZE - 1;
        for (i, out_slot) in fft_buf.iter_mut().enumerate() {
            let ring_idx = (self.fft_write_pos + i) & mask;
            *out_slot = self.fft_ring[ring_idx] * self.hann_window[i];
        }

        let spectrum = microfft::real::rfft_512(&mut fft_buf);
        // Pack 256 complex bins into 64 log-spaced visual bars and compute spectral centroid + flux.
        let inv_n = 2.0 / (FFT_WINDOW_SIZE as f32);
        let bin_hz = sample_rate / (FFT_WINDOW_SIZE as f32);
        let mut weighted_freq_sum = 0.0_f32;
        let mut mag_sum = 0.0_f32;
        let mut raw_mags = [0.0_f32; 256];

        for (k, c) in spectrum.iter().enumerate() {
            let mag = libm::sqrtf(c.re * c.re + c.im * c.im) * inv_n;
            raw_mags[k] = mag;
            let freq = (k as f32) * bin_hz;
            weighted_freq_sum += freq * mag;
            mag_sum += mag;
        }

        let centroid_hz = if mag_sum > 1e-6 {
            weighted_freq_sum / mag_sum
        } else {
            0.0
        };

        let mut raw_norm_bins = [0.0_f32; VISUAL_SPECTRUM_BINS];
        for (bin_idx, out_norm) in raw_norm_bins.iter_mut().enumerate() {
            let t0 = (bin_idx as f32) / ((VISUAL_SPECTRUM_BINS - 1) as f32);
            let t1 = ((bin_idx + 1) as f32) / (VISUAL_SPECTRUM_BINS as f32);
            let k_f0 = 0.75 + 252.0 * libm::powf(t0, 2.05);
            let k_f1 = 0.75 + 252.0 * libm::powf(t1, 2.05);

            // Catmull-Rom cubic interpolation at fractional bin index `k_f0`
            let k_base = (k_f0 as usize).clamp(1, 253);
            let frac = k_f0 - (k_base as f32);
            let m0 = raw_mags[k_base.saturating_sub(1).max(1)];
            let m1 = raw_mags[k_base];
            let m2 = raw_mags[(k_base + 1).min(255)];
            let m3 = raw_mags[(k_base + 2).min(255)];
            let c0 = m1;
            let c1 = 0.5 * (m2 - m0);
            let c2 = m0 - 2.5 * m1 + 2.0 * m2 - 0.5 * m3;
            let c3 = 0.5 * (m3 - m0) + 1.5 * (m1 - m2);
            let interp_mag = (((c3 * frac + c2) * frac + c1) * frac + c0).max(0.0);

            // For wider upper-frequency bins, blend interpolated center with local window peak
            let (k_start, k_end) = self.bin_ranges[bin_idx];
            let mut window_peak = interp_mag;
            if k_f1 - k_f0 > 1.25 {
                for &m in &raw_mags[k_start..=k_end] {
                    if m > window_peak {
                        window_peak = m;
                    }
                }
            }
            let combined_mag = 0.45 * interp_mag + 0.55 * window_peak;

            // Convert linear magnitude to perceptual dB with +3.5 dB/octave pink-noise tilt
            // so musical highs (hats, leads, air) sit balanced with bass on the analyzer.
            let tilt_db = 15.0 * libm::powf(t0, 0.85) - 2.5;
            let db = 20.0 * libm::log10f(combined_mag.max(1e-4)) + tilt_db;
            *out_norm = ((db + 58.0) * (1.0 / 58.0)).clamp(0.0, 1.0);
        }

        let mut spectral_flux = 0.0_f32;
        for bin_idx in 0..VISUAL_SPECTRUM_BINS {
            let left = raw_norm_bins[bin_idx.saturating_sub(1)];
            let center = raw_norm_bins[bin_idx];
            let right = raw_norm_bins[(bin_idx + 1).min(VISUAL_SPECTRUM_BINS - 1)];
            let norm = (0.18 * left + 0.64 * center + 0.18 * right).clamp(0.0, 1.0);

            let prev = self.prev_spectrum_bins[bin_idx];
            if norm > prev {
                spectral_flux += norm - prev;
            }
            self.prev_spectrum_bins[bin_idx] = norm;

            // Smooth liquid attack/decay for fluid audio-reactive 3D geometry and spectrum bars
            let prev_smooth = self.smoothed_bins[bin_idx];
            let alpha = if norm > prev_smooth { 0.42 } else { 0.14 };
            self.smoothed_bins[bin_idx] = prev_smooth + alpha * (norm - prev_smooth);
        }

        (centroid_hz, (spectral_flux * (1.0 / 16.0)).clamp(0.0, 4.0))
    }

    fn emit_frame_packet(
        &mut self,
        sample_rate: f64,
        bpm: f32,
        mut shader_params: [f32; VISUAL_SHADER_PARAMS],
    ) {
        let inv_n = if self.master_sample_count > 0 {
            1.0 / (self.master_sample_count as f32)
        } else {
            0.0
        };
        let rms_l = libm::sqrtf(self.master_sum_sq[0] * inv_n);
        let rms_r = libm::sqrtf(self.master_sum_sq[1] * inv_n);
        let denom = libm::sqrtf(self.master_sum_sq[0] * self.master_sum_sq[1]);
        let correlation = if denom > 1e-9 {
            (self.master_lr_prod / denom).clamp(-1.0, 1.0)
        } else {
            1.0
        };

        let (centroid_hz, flux) = self.compute_fft_features(sample_rate as f32);

        let mut stems = [StemVisualFeatures::default(); MAX_VISUAL_STEMS];
        for (i, st) in self.stem_states.iter_mut().enumerate() {
            stems[i] = st.snapshot_and_reset();
        }

        let mut scope_xy = [[0.0_f32; 2]; VISUAL_SCOPE_SAMPLES];
        if self.silent_samples < VISUAL_SCOPE_SAMPLES {
            let scope_mask = VISUAL_SCOPE_SAMPLES - 1;
            for (i, slot) in scope_xy.iter_mut().enumerate() {
                let idx = (self.scope_write_pos + i) & scope_mask;
                *slot = self.scope_ring[idx];
            }
        }

        let time_seconds = (self.samples_processed as f64 / sample_rate) as f32;
        let beat_position = time_seconds * (bpm.max(1.0) / 60.0);
        let transient_gate = (stems[0].envelope * 1.4 + flux * 0.6).clamp(0.0, 1.0);

        let requested_scene_id = libm::roundf(self.palette.max(0.0)) as u32;
        if self.frame_index == 0 {
            self.active_scene_id = requested_scene_id;
            self.prev_scene_id = requested_scene_id;
            self.auto_morph_progress = 1.0;
            self.last_beat_position = beat_position;
        } else {
            let delta_beats = (beat_position - self.last_beat_position)
                .max((bpm.max(1.0) / 60.0) / self.fps.max(1.0));
            self.last_beat_position = beat_position;
            if requested_scene_id != self.active_scene_id {
                if self.auto_morph_progress >= 0.5 {
                    self.prev_scene_id = self.active_scene_id;
                }
                self.active_scene_id = requested_scene_id;
                self.auto_morph_progress = (delta_beats * (1.0 / 1.5)).clamp(0.0, 1.0);
            } else if self.auto_morph_progress < 1.0 {
                // Smooth 1.5-beat automatic scene morph when `palette` steps to a new scene
                self.auto_morph_progress =
                    (self.auto_morph_progress + delta_beats * (1.0 / 1.5)).clamp(0.0, 1.0);
            }
        }

        let mut resolved_palette_id = requested_scene_id;
        let explicit_target = shader_params[17];
        let explicit_mix = shader_params[18];
        if explicit_target >= 0.0 && explicit_mix > 0.001 {
            let target_id = libm::roundf(explicit_target) as u32;
            if explicit_mix >= 0.95 {
                self.active_scene_id = target_id;
                self.prev_scene_id = target_id;
            } else {
                self.active_scene_id = requested_scene_id;
                self.prev_scene_id = requested_scene_id;
            }
            self.auto_morph_progress = 1.0;
        } else if self.auto_morph_progress < 0.999 && self.prev_scene_id != self.active_scene_id {
            let t = self.auto_morph_progress;
            let smooth_t = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
            resolved_palette_id = self.prev_scene_id;
            shader_params[17] = self.active_scene_id as f32;
            shader_params[18] = smooth_t;
        }

        let packet = VisualFrameUniforms {
            time_seconds,
            beat_position,
            bpm,
            frame_index: self.frame_index,
            resolution: [
                (self.width.max(16.0) as u32),
                (self.height.max(16.0) as u32),
            ],
            fps: self.fps.max(1.0),
            palette_id: resolved_palette_id,
            master_rms: [rms_l, rms_r],
            master_peak: self.master_peak,
            stereo_correlation: correlation,
            spectral_centroid_hz: centroid_hz,
            spectral_flux: flux,
            transient_gate,
            shader_params,
            stems,
            spectrum_bins: *self.smoothed_bins,
            scope_xy,
        };

        *self.last_frame = packet;
        self.frame_index = self.frame_index.wrapping_add(1);
        self.master_sum_sq = [0.0; 2];
        self.master_peak = [0.0; 2];
        self.master_lr_prod = 0.0;
        self.master_sample_count = 0;

        if let Some(prod) = self.producer.as_mut()
            && let Err(_push_err) = prod.0.push(packet)
        {
            self.dropped_frames = self.dropped_frames.saturating_add(1);
        }
    }

    #[inline]
    fn sample_shader_params(
        inputs: &VideoOutNodeInputs<'_>,
        sample_idx: usize,
    ) -> [f32; VISUAL_SHADER_PARAMS] {
        let mut shader_params = [0.0_f32; VISUAL_SHADER_PARAMS];
        shader_params[0] = inputs.bloom.at(sample_idx).clamp(0.0, 2.0);
        shader_params[1] = inputs.kaleidoscope.at(sample_idx).clamp(1.0, 24.0);
        shader_params[2] = inputs.reactivity.at(sample_idx).clamp(0.0, 4.0);
        shader_params[3] = inputs.camera_shake.at(sample_idx).clamp(0.0, 2.0);
        shader_params[4] = inputs.zoom.at(sample_idx).clamp(0.1, 10.0);
        shader_params[5] = inputs.rotation.at(sample_idx);
        shader_params[6] = inputs.spectrum_mode.at(sample_idx).clamp(0.0, 16.0);
        shader_params[7] = inputs.scope_mode.at(sample_idx).clamp(0.0, 16.0);
        shader_params[8] = inputs.color_theme.at(sample_idx).clamp(0.0, 16.0);
        shader_params[9] = inputs.hue_shift.at(sample_idx).clamp(-1.0, 1.0);
        shader_params[10] = inputs.aberration.at(sample_idx).clamp(0.0, 2.0);
        shader_params[11] = inputs.vignette.at(sample_idx).clamp(0.0, 2.0);
        shader_params[12] = inputs.mirror_mode.at(sample_idx).clamp(0.0, 4.0);
        shader_params[13] = inputs.speed.at(sample_idx).clamp(0.0, 4.0);
        shader_params[14] = inputs.contrast.at(sample_idx).clamp(0.5, 2.5);
        shader_params[15] = inputs.strobe.at(sample_idx).clamp(0.0, 1.0);
        shader_params[16] = inputs.morph.at(sample_idx).clamp(0.0, 1.0);
        shader_params[17] = inputs.target_scene.at(sample_idx).clamp(-1.0, 32.0);
        shader_params[18] = inputs.scene_mix.at(sample_idx).clamp(0.0, 1.0);
        shader_params[19] = inputs.transition_mode.at(sample_idx).clamp(0.0, 5.0);
        shader_params
    }

    pub(crate) fn process(
        &mut self,
        inputs: VideoOutNodeInputs,
        outputs: &mut VideoOutNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let sr = context.sample_rate.max(1.0);
        let sr_f32 = sr as f32;
        let fps = inputs.fps.base().clamp(1.0, 240.0);
        self.fps = fps;
        self.width = inputs.width.base().clamp(16.0, 7680.0);
        self.height = inputs.height.base().clamp(16.0, 4320.0);
        self.bloom = inputs.bloom.base().clamp(0.0, 2.0);
        self.kaleidoscope = inputs.kaleidoscope.base().clamp(1.0, 24.0);
        self.reactivity = inputs.reactivity.base().clamp(0.0, 4.0);
        self.palette = inputs.palette.base().clamp(0.0, 32.0);
        self.camera_shake = inputs.camera_shake.base().clamp(0.0, 2.0);
        self.zoom = inputs.zoom.base().clamp(0.1, 10.0);
        self.rotation = inputs.rotation.base();
        self.spectrum_mode = inputs.spectrum_mode.base().clamp(0.0, 16.0);
        self.scope_mode = inputs.scope_mode.base().clamp(0.0, 16.0);
        self.color_theme = inputs.color_theme.base().clamp(0.0, 16.0);
        self.hue_shift = inputs.hue_shift.base().clamp(-1.0, 1.0);
        self.aberration = inputs.aberration.base().clamp(0.0, 2.0);
        self.vignette = inputs.vignette.base().clamp(0.0, 2.0);
        self.mirror_mode = inputs.mirror_mode.base().clamp(0.0, 4.0);
        self.speed = inputs.speed.base().clamp(0.0, 4.0);
        self.contrast = inputs.contrast.base().clamp(0.5, 2.5);
        self.strobe = inputs.strobe.base().clamp(0.0, 1.0);
        self.morph = inputs.morph.base().clamp(0.0, 1.0);
        self.target_scene = inputs.target_scene.base().clamp(-1.0, 32.0);
        self.scene_mix = inputs.scene_mix.base().clamp(0.0, 1.0);
        self.transition_mode = inputs.transition_mode.base().clamp(0.0, 5.0);

        let follower_coeffs = StemFollowerCoeffs::for_sample_rate(sr_f32);

        let stem_bufs: [Option<&AudioBuffer>; MAX_VISUAL_STEMS] = [
            inputs.stem_kick.as_ref(),
            inputs.stem_snare.as_ref(),
            inputs.stem_hat.as_ref(),
            inputs.stem_bass.as_ref(),
            inputs.stem_lead.as_ref(),
            inputs.stem_pad.as_ref(),
            inputs.stem_vocal.as_ref(),
            inputs.stem_fx.as_ref(),
        ];
        let main_buf_ref = inputs.r#in.as_ref();
        let main_is_silent = main_buf_ref.is_none_or(AudioBuffer::is_silent);
        let mut active_stems_count = 0usize;
        let mut active_stem_indices = [0usize; MAX_VISUAL_STEMS];
        for (idx, sb) in stem_bufs.iter().enumerate() {
            if let Some(b) = *sb
                && (!b.is_silent() || self.stem_states[idx].has_residual_envelope())
            {
                active_stem_indices[active_stems_count] = idx;
                active_stems_count += 1;
            }
        }
        let any_residual_stem_env = self
            .stem_states
            .iter()
            .any(StemFollowerState::has_residual_envelope);

        let fft_mask = FFT_WINDOW_SIZE - 1;
        let scope_mask = VISUAL_SCOPE_SAMPLES - 1;
        let fps_scaled = (MissingFloatExt::round(f64::from(fps) * BRESENHAM_SCALE) as u64).max(1);
        let sr_scaled = (MissingFloatExt::round(sr * BRESENHAM_SCALE) as u64).max(1);
        let bpm = context.transport.bpm.max(1.0);

        // Fast-forward path when the entire block is silent and internal FFT/scope/envelope states are already flushed.
        if main_is_silent
            && active_stems_count == 0
            && !any_residual_stem_env
            && self.silent_samples >= FFT_WINDOW_SIZE
        {
            let mut f = 0usize;
            while f < frames {
                let needed_accum = sr_scaled.saturating_sub(self.sample_accum);
                let samples_to_trigger = needed_accum.div_ceil(fps_scaled).max(1) as usize;
                let rem = frames - f;
                if samples_to_trigger <= rem {
                    f += samples_to_trigger;
                    self.samples_processed += samples_to_trigger as u64;
                    self.silent_samples = self.silent_samples.saturating_add(samples_to_trigger);
                    self.sample_accum += (samples_to_trigger as u64) * fps_scaled;
                    let sample_idx = f - 1;
                    while self.sample_accum >= sr_scaled {
                        self.sample_accum -= sr_scaled;
                        self.palette = inputs.palette.at(sample_idx).clamp(0.0, 32.0);
                        let shader_params = Self::sample_shader_params(&inputs, sample_idx);
                        self.emit_frame_packet(sr, bpm, shader_params);
                    }
                } else {
                    self.samples_processed += rem as u64;
                    self.silent_samples = self.silent_samples.saturating_add(rem);
                    self.sample_accum += (rem as u64) * fps_scaled;
                    break;
                }
            }
        } else {
            for f in 0..frames {
                let (mut l, mut r) = Self::sample_from_audio_buf(main_buf_ref, f);

                let mut stem_sum_l = 0.0_f32;
                let mut stem_sum_r = 0.0_f32;
                for &stem_idx in &active_stem_indices[..active_stems_count] {
                    let (sl, sr_ch) = Self::sample_from_audio_buf(stem_bufs[stem_idx], f);
                    let mono_stem = f32::midpoint(sl, sr_ch);
                    self.stem_states[stem_idx].push_sample(mono_stem, follower_coeffs);
                    stem_sum_l += sl;
                    stem_sum_r += sr_ch;
                }
                if main_buf_ref.is_none() {
                    l = stem_sum_l;
                    r = stem_sum_r;
                } else if stem_bufs[0].is_none() {
                    self.stem_states[0].push_sample(f32::midpoint(l, r), follower_coeffs);
                }
                for (stem_idx, sb) in stem_bufs.iter().enumerate() {
                    if sb.is_none()
                        && !(stem_idx == 0 && main_buf_ref.is_some())
                        && self.stem_states[stem_idx].has_residual_envelope()
                    {
                        self.stem_states[stem_idx].advance_silence(1, follower_coeffs);
                    }
                }

                let abs_l = l.abs();
                let abs_r = r.abs();
                if abs_l == 0.0 && abs_r == 0.0 && stem_sum_l == 0.0 && stem_sum_r == 0.0 {
                    self.silent_samples = self.silent_samples.saturating_add(1);
                } else {
                    self.silent_samples = 0;
                }

                if abs_l > self.master_peak[0] {
                    self.master_peak[0] = abs_l;
                }
                if abs_r > self.master_peak[1] {
                    self.master_peak[1] = abs_r;
                }
                self.master_sum_sq[0] += l * l;
                self.master_sum_sq[1] += r * r;
                self.master_lr_prod += l * r;
                self.master_sample_count += 1;

                let mono = f32::midpoint(l, r);
                self.fft_ring[self.fft_write_pos] = mono;
                self.fft_write_pos = (self.fft_write_pos + 1) & fft_mask;

                self.scope_ring[self.scope_write_pos] = [l, r];
                self.scope_write_pos = (self.scope_write_pos + 1) & scope_mask;

                self.samples_processed += 1;
                self.sample_accum += fps_scaled;

                while self.sample_accum >= sr_scaled {
                    self.sample_accum -= sr_scaled;
                    self.palette = inputs.palette.at(f).clamp(0.0, 32.0);
                    let shader_params = Self::sample_shader_params(&inputs, f);
                    self.emit_frame_packet(sr, bpm, shader_params);
                }
            }
        }

        // Recycle stem audio buffers back to the pool
        for stem_buf in [
            inputs.stem_kick,
            inputs.stem_snare,
            inputs.stem_hat,
            inputs.stem_bass,
            inputs.stem_lead,
            inputs.stem_pad,
            inputs.stem_vocal,
            inputs.stem_fx,
        ]
        .into_iter()
        .flatten()
        {
            stem_buf.recycle(pool);
        }

        if let Some(main_buf) = inputs.r#in {
            outputs.set_out(main_buf, pool);
        } else {
            outputs.set_out(
                pool.get_audio_buffer_zeroed(frames, context.channels.max(1)),
                pool,
            );
        }
    }
}

#[cfg(test)]
mod tests;
