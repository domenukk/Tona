use alloc::{sync::Arc, vec::Vec};

use audio_engine_macros::audio_node;

#[cfg(feature = "time-stretch")]
use crate::dsp::{microfft_wrapper::Fft2048, time_stretch::ElastiqueStretch};
#[cfg(all(
    feature = "cxx",
    feature = "all_modules",
    not(any(target_arch = "wasm32", target_os = "none"))
))]
use crate::modules::ara::AraAccessible;
use crate::{
    ProcessContext,
    buffer_pool::AudioBufferPool,
    dsp::mixing::{FadeCurve, apply_fade_curve},
    spooling::SeekableStreamConsumer,
};

const MIN_BPM_CLAMP: f32 = 20.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const MIN_EDGE_FADE_SECS: f64 = 0.001;
const STREAM_PLAYING_THRESHOLD: f32 = 0.5;
const STREAM_DRIFT_SEEK_THRESHOLD_FRAMES: f64 = 64.0;
const STEREO_OUT_CHANNELS: usize = 2;

struct ClipBlockWindow {
    target_bpm: f32,
    engine_sr: f64,
    beats_per_sample: f64,
    start_beat: f64,
    n0: usize,
    active_frames: usize,
    current_pos_beats: f64,
    offset_beats: f64,
}

struct ClipEnvelopeParams {
    n0: usize,
    active_frames: usize,
    current_pos_beats: f64,
    start_beat: f64,
    engine_sr: f64,
    beats_per_sample: f64,
    force_seek: bool,
    target_source_pos: f64,
}

#[cfg(feature = "time-stretch")]
struct VocoderParams {
    in_start_frame: usize,
    in_count: usize,
    out_start_frame: usize,
    frames: usize,
    time_ratio: f32,
    pitch_ratio: f32,
    formant_preserve: bool,
    force_seek: bool,
}

/// Smooth per-frame warp ratio interpolator across warp marker boundaries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WarpGridRamp {
    pub time_ratio_start: f32,
    pub time_ratio_end: f32,
    pub pitch_ratio_start: f32,
    pub pitch_ratio_end: f32,
}

impl WarpGridRamp {
    #[must_use]
    pub const fn new(
        time_ratio_start: f32,
        time_ratio_end: f32,
        pitch_ratio_start: f32,
        pitch_ratio_end: f32,
    ) -> Self {
        Self {
            time_ratio_start: time_ratio_start.clamp(0.01, 100.0),
            time_ratio_end: time_ratio_end.clamp(0.01, 100.0),
            pitch_ratio_start: pitch_ratio_start.clamp(0.01, 100.0),
            pitch_ratio_end: pitch_ratio_end.clamp(0.01, 100.0),
        }
    }

    #[inline]
    #[must_use]
    pub fn interpolate(&self, t: f32) -> (f32, f32) {
        let t_clamped = t.clamp(0.0, 1.0);
        let time_r =
            self.time_ratio_start + t_clamped * (self.time_ratio_end - self.time_ratio_start);
        let pitch_r =
            self.pitch_ratio_start + t_clamped * (self.pitch_ratio_end - self.pitch_ratio_start);
        (time_r, pitch_r)
    }
}

/// `AudioClipNode` struct.
#[derive(Debug)]
#[audio_node]
#[node(name = "AudioClip", doc = "docs/modules/audio_clip.md")]
#[inputs(position_in(Audio, doc = "Current Position Ramp"))]
#[outputs(audio_out(Audio, required, doc = "Audio Output"))]
pub struct AudioClipNode {
    /// The `sample_data`.
    pub sample_data: Option<Arc<Vec<f32>>>,
    /// Optional lock-free disk-streaming source for O(1)-RAM unwarped clip playback.
    pub stream_source: Option<SeekableStreamConsumer>,
    /// The `channels`.
    pub channels: usize,
    /// The `sample_rate`.
    pub sample_rate: f32,
    /// The `vocoders`.
    #[cfg(feature = "time-stretch")]
    pub vocoders: Vec<ElastiqueStretch<Fft2048>>,
    /// The `is_playing`.
    pub is_playing: bool,
    /// The `source_position`.
    pub source_position: f64,

    #[parameter(label = "Source BPM", min = 20.0, max = 300.0, default = 120.0)]
    pub source_bpm: f32,
    #[parameter(label = "Target BPM", min = 20.0, max = 300.0, default = 120.0)]
    pub target_bpm: f32,
    #[parameter(label = "Playing", min = 0.0, max = 1.0, default = 0.0)]
    pub playing: f32,
    #[parameter(label = "Start Beat", min = 0.0, max = 10000.0, default = 0.0)]
    pub start_beat: f32,
    #[parameter(label = "Length Beats", min = 0.0, max = 10000.0, default = 4.0)]
    pub length_beats: f32,
    #[parameter(label = "Loop Start Beats", min = 0.0, max = 10000.0, default = 0.0)]
    pub loop_start_beats: f32,
    #[parameter(label = "Loop End Beats", min = 0.0, max = 10000.0, default = 4.0)]
    pub loop_end_beats: f32,
    pub loop_enabled: bool,
    #[parameter(label = "Pitch Offset", min = -48.0, max = 48.0, default = 0.0)]
    pub pitch_offset_semitones: f32,
    pub warp_mode: crate::data_model::arranger::WarpMode,
    #[parameter(label = "Fade In Beats", min = 0.0, max = 100.0, default = 0.0)]
    pub fade_in_beats: f32,
    #[parameter(label = "Fade Out Beats", min = 0.0, max = 100.0, default = 0.0)]
    pub fade_out_beats: f32,
    #[parameter(label = "Gain", min = 0.0, max = 6.0, default = 1.0)]
    pub gain: f32,

    /// The curve shape used for fade-in and fade-out envelopes.
    pub fade_curve: FadeCurve,

    /// Local clip automation envelopes.
    pub automation_envelopes: Vec<crate::data_model::arranger::AutomationCurve>,

    /// The `vocoder_in_buf`.
    pub vocoder_in_buf: Vec<f32>,
    /// The `vocoder_out_buf`.
    pub vocoder_out_buf: Vec<f32>,
    /// The `warp_markers`.
    pub warp_markers: Vec<crate::data_model::arranger::WarpMarker>,
    /// The `pitch_curve`.
    pub pitch_curve: Option<crate::data_model::arranger::PitchCurve>,
    /// Separated stems.
    pub stems: Option<crate::stem_separation::Stems>,

    /// Internal state for pitch shifting
    pub pitch_shift_delay: Vec<f32>,
    pub pitch_shift_write_pos: usize,
    pub pitch_shift_phase: f32,
}

impl Default for AudioClipNode {
    fn default() -> Self {
        Self {
            sample_data: None,
            stream_source: None,
            channels: 0,
            sample_rate: 0.0,
            #[cfg(feature = "time-stretch")]
            vocoders: Vec::new(),
            is_playing: false,
            source_position: 0.0,
            source_bpm: 120.0,
            target_bpm: 120.0,
            playing: 0.0,
            start_beat: 0.0,
            length_beats: 4.0,
            loop_start_beats: 0.0,
            loop_end_beats: 4.0,
            loop_enabled: true,
            pitch_offset_semitones: 0.0,
            warp_mode: crate::data_model::arranger::WarpMode::default(),
            fade_in_beats: 0.0,
            fade_out_beats: 0.0,
            gain: 1.0,
            fade_curve: FadeCurve::default(),
            automation_envelopes: Vec::new(),
            vocoder_in_buf: Vec::new(),
            vocoder_out_buf: Vec::new(),
            warp_markers: Vec::new(),
            pitch_curve: None,
            stems: None,
            pitch_shift_delay: Vec::new(),
            pitch_shift_write_pos: 0,
            pitch_shift_phase: 0.0,
        }
    }
}

impl AudioClipNode {
    pub fn activate_impl(&mut self, _sample_rate: f64, max_frames: usize) {
        let max_in_count = max_frames * 32;
        if self.vocoder_in_buf.capacity() < max_in_count {
            self.vocoder_in_buf = alloc::vec![0.0; max_in_count];
        } else {
            self.vocoder_in_buf.resize(max_in_count, 0.0);
        }
        if self.vocoder_out_buf.capacity() < max_frames {
            self.vocoder_out_buf = alloc::vec![0.0; max_frames];
        } else {
            self.vocoder_out_buf.resize(max_frames, 0.0);
        }
    }

    /// Attaches a lock-free disk-streaming source for O(1)-RAM unwarped clip playback.
    ///
    /// Configures `channels` and `sample_rate` from the stream metadata and clears any
    /// previously loaded in-RAM `sample_data`.
    pub fn set_stream_source(&mut self, consumer: SeekableStreamConsumer) {
        self.channels = usize::from(consumer.channels().max(1));
        self.sample_rate = consumer.sample_rate() as f32;
        self.sample_data = None;
        self.stream_source = Some(consumer);
        self.is_playing = false;
        self.source_position = 0.0;
    }

    /// Returns a reference to the attached lock-free stream source, if any.
    #[must_use]
    pub const fn stream_source(&self) -> Option<&SeekableStreamConsumer> {
        self.stream_source.as_ref()
    }

    /// Returns a mutable reference to the attached lock-free stream source, if any.
    #[must_use]
    pub const fn stream_source_mut(&mut self) -> Option<&mut SeekableStreamConsumer> {
        self.stream_source.as_mut()
    }

    pub fn reset_impl(&mut self) {
        self.is_playing = false;
        self.source_position = 0.0;
        self.pitch_shift_write_pos = 0;
        self.pitch_shift_phase = 0.0;
        self.pitch_shift_delay.fill(0.0);
        self.vocoder_in_buf.fill(0.0);
        self.vocoder_out_buf.fill(0.0);
        if let Some(stream) = &mut self.stream_source {
            let new_gen = stream.seek(0);
            crate::logging::debug!("AudioClipNode reset sought stream to frame 0 (gen={new_gen})");
        }
    }

    pub fn handle_message_impl(&mut self, message: crate::graph::GraphMessage) {
        match message {
            crate::graph::GraphMessage::UpdateWarpMarkers { warp_markers } => {
                self.warp_markers = warp_markers;
            }
            crate::graph::GraphMessage::UpdatePitchCurve { pitch_curve } => {
                self.pitch_curve = pitch_curve;
            }
            _ => {
                crate::logging::debug!("[AudioClipNode] Ignoring unhandled message: {message:?}");
            }
        }
    }

    pub(crate) fn process(
        &mut self,
        inputs: AudioClipNodeInputs,
        outputs: &mut AudioClipNodeOutputsWriter,
        frames: usize,
        pool: &mut AudioBufferPool,
        context: &ProcessContext<'_>,
    ) {
        let pos_first = inputs
            .position_in
            .as_ref()
            .and_then(|b| b.as_raw().first().copied());
        if let Some(pos_buf) = inputs.position_in {
            pool.return_audio_buffer(pos_buf);
        }

        let mut out_buf = pool.get_audio_buffer(frames, STEREO_OUT_CHANNELS);
        out_buf.fill(0.0);

        let Some(sample_data) = self.sample_data.take() else {
            if self.stream_source.is_some() {
                self.process_stream_source(pos_first, &mut out_buf, frames, context);
            }
            outputs.set_audio_out(out_buf, pool);
            return;
        };

        let total_frames = sample_data.len() / self.channels.max(1);
        if total_frames == 0 {
            self.sample_data = Some(sample_data);
            outputs.set_audio_out(out_buf, pool);
            return;
        }

        let Some(window) = self.compute_block_window(pos_first, frames, context) else {
            self.is_playing = false;
            self.sample_data = Some(sample_data);
            outputs.set_audio_out(out_buf, pool);
            return;
        };

        let ClipBlockWindow {
            target_bpm,
            engine_sr,
            beats_per_sample,
            start_beat,
            n0,
            active_frames,
            current_pos_beats,
            offset_beats,
        } = window;
        let target_source_pos = self.map_beat_to_sample(offset_beats);

        let mut force_seek = false;
        if self.is_playing {
            let drift = (self.source_position - target_source_pos).abs();
            let threshold = f64::from(self.sample_rate.max(1000.0)) * 0.05;
            if drift > threshold {
                force_seek = true;
            }
        } else {
            force_seek = true;
            self.is_playing = true;
        }

        if force_seek {
            self.source_position = target_source_pos;
        }

        let sample_sr = if self.sample_rate.is_finite() && self.sample_rate > 0.0 {
            f64::from(self.sample_rate)
        } else {
            engine_sr
        };
        let safe_source_bpm = Self::sanitize_source_bpm(self.source_bpm);
        let warp_speed = f64::from(target_bpm) / safe_source_bpm;
        let sr_ratio = sample_sr / engine_sr;
        let end_pos_beats = current_pos_beats + (active_frames as f64) * beats_per_sample;
        let next_source_pos = if self.warp_markers.is_empty() {
            self.source_position + (active_frames as f64) * warp_speed * sr_ratio
        } else {
            self.map_beat_to_sample((end_pos_beats - start_beat).max(0.0))
        };

        let curve_pitch = self
            .pitch_curve
            .as_ref()
            .map_or(0.0, |c| c.lane.evaluate_at(current_pos_beats));
        let total_pitch = self.pitch_offset_semitones + curve_pitch;
        let pitch_ratio = crate::fast_math::semitone_ratio(total_pitch);

        let use_direct_read = self.warp_markers.is_empty()
            && (warp_speed - 1.0).abs() <= 1e-4
            && (pitch_ratio - 1.0).abs() <= 1e-4
            && self.warp_mode == crate::data_model::arranger::WarpMode::None;

        if use_direct_read {
            let ch_in = self.channels.max(1);
            let ch_out = out_buf.channels();
            let out_raw = out_buf.as_raw_mut();
            let step = warp_speed * sr_ratio;
            let step_f32 = step as f32;
            let max_frame = (total_frames - 1) as isize;
            for i in 0..active_frames {
                let src_pos = self.source_position + (i as f64) * step;
                if src_pos < 0.0 || src_pos >= total_frames as f64 {
                    continue;
                }
                let base = libm::floor(src_pos) as isize;
                let base_idx = base.max(0) as usize;
                let frac = (src_pos - (base as f64)) as f32;
                let out_frame = n0 + i;
                if ch_in == 2 && ch_out >= 2 {
                    let (vl, vr) = if frac <= 1e-6 {
                        (sample_data[base_idx * 2], sample_data[base_idx * 2 + 1])
                    } else if step > 1.0001 {
                        crate::dsp::sinc_interp::sinc_interp_bandlimited_stereo(
                            &sample_data,
                            base_idx,
                            frac,
                            step_f32,
                        )
                    } else {
                        crate::dsp::sinc_interp::hermite_4pt_stereo(&sample_data, base_idx, frac)
                    };
                    let dst_base = out_frame * ch_out;
                    if dst_base + 1 < out_raw.len() {
                        out_raw[dst_base] = vl;
                        out_raw[dst_base + 1] = vr;
                    }
                } else {
                    for ch in 0..ch_out.min(ch_in) {
                        let val = if frac <= 1e-6 {
                            sample_data[base_idx * ch_in + ch]
                        } else if step > 1.0001 {
                            crate::dsp::sinc_interp::sinc_interp_bandlimited_strided(
                                &sample_data,
                                base_idx,
                                frac,
                                ch_in,
                                ch,
                                step_f32,
                            )
                        } else {
                            let s0 =
                                sample_data[(base - 1).clamp(0, max_frame) as usize * ch_in + ch];
                            let s1 = sample_data[base.clamp(0, max_frame) as usize * ch_in + ch];
                            let s2 =
                                sample_data[(base + 1).clamp(0, max_frame) as usize * ch_in + ch];
                            let s3 =
                                sample_data[(base + 2).clamp(0, max_frame) as usize * ch_in + ch];
                            crate::dsp::hermite_interp(s0, s1, s2, s3, frac)
                        };
                        let dst_idx = out_frame * ch_out + ch;
                        if dst_idx < out_raw.len() {
                            out_raw[dst_idx] = val;
                        }
                    }
                }
            }
        } else {
            let prev_floor = libm::floor(self.source_position).max(0.0) as usize;

            #[cfg(feature = "time-stretch")]
            {
                let next_floor = libm::floor(next_source_pos).max(prev_floor as f64) as usize;
                let in_count = (next_floor - prev_floor).max(1);
                let effective_step =
                    ((next_source_pos - self.source_position) / (active_frames as f64)).max(0.01);
                let time_ratio = (1.0 / effective_step) as f32;
                let formant_preserve =
                    self.pitch_curve.is_some() || self.pitch_offset_semitones != 0.0;
                while self.vocoders.len() < self.channels.min(2) {
                    self.vocoders.push(ElastiqueStretch::<Fft2048>::new(512));
                }
                let effective_in_count = in_count.min(self.vocoder_in_buf.len());
                let effective_frames = active_frames.min(self.vocoder_out_buf.len());
                self.process_vocoders(
                    &sample_data,
                    &mut out_buf,
                    &VocoderParams {
                        in_start_frame: prev_floor,
                        in_count: effective_in_count,
                        out_start_frame: n0,
                        frames: effective_frames,
                        time_ratio,
                        pitch_ratio,
                        formant_preserve,
                        force_seek,
                    },
                );
            }

            #[cfg(not(feature = "time-stretch"))]
            {
                let channels = self.channels.max(1);
                let out_channels = out_buf.channels();
                let out_raw = out_buf.as_raw_mut();
                for i in 0..active_frames {
                    let src_frame = prev_floor + i;
                    let out_frame = n0 + i;
                    for ch in 0..out_channels.min(channels) {
                        let src_idx = src_frame * channels + ch;
                        let dst_idx = out_frame * out_channels + ch;
                        if src_idx < sample_data.len() && dst_idx < out_raw.len() {
                            out_raw[dst_idx] = sample_data[src_idx];
                        }
                    }
                }
            }
        }

        self.source_position = next_source_pos;
        self.apply_clip_envelopes(
            &mut out_buf,
            ClipEnvelopeParams {
                n0,
                active_frames,
                current_pos_beats,
                start_beat,
                engine_sr,
                beats_per_sample,
                force_seek,
                target_source_pos,
            },
        );

        self.sample_data = Some(sample_data);
        outputs.set_audio_out(out_buf, pool);
    }

    fn compute_block_window(
        &self,
        pos_first: Option<f32>,
        frames: usize,
        context: &ProcessContext<'_>,
    ) -> Option<ClipBlockWindow> {
        let target_bpm = if self.target_bpm > 0.0 {
            self.target_bpm
        } else {
            context.transport.bpm.max(MIN_BPM_CLAMP)
        };
        let engine_sr = context.sample_rate.max(1.0);
        let beats_per_sample = f64::from(target_bpm) / (SECONDS_PER_MINUTE * engine_sr);

        let fallback_pos = if self.playing >= STREAM_PLAYING_THRESHOLD || context.transport.playing
        {
            Some(context.transport.position as f32)
        } else {
            None
        };
        let pos0 = f64::from(pos_first.or(fallback_pos)?);
        let start_beat = f64::from(self.start_beat);
        let end_beat = start_beat + f64::from(self.length_beats.max(0.0));
        let block_end_beat = pos0 + (frames as f64) * beats_per_sample;
        if end_beat <= pos0 || start_beat >= block_end_beat || self.length_beats <= 0.0 {
            return None;
        }

        let n0 = if pos0 >= start_beat {
            0
        } else {
            libm::ceil(((start_beat - pos0) / beats_per_sample) - 1e-3).clamp(0.0, frames as f64)
                as usize
        };
        let n1 = if block_end_beat <= end_beat {
            frames
        } else {
            libm::ceil(((end_beat - pos0) / beats_per_sample) - 1e-3).clamp(0.0, frames as f64)
                as usize
        };
        if n0 >= n1 {
            return None;
        }

        let active_frames = n1 - n0;
        let current_pos_beats = pos0 + (n0 as f64) * beats_per_sample;
        let offset_beats = if pos0 < start_beat {
            0.0
        } else {
            (current_pos_beats - start_beat).max(0.0)
        };
        Some(ClipBlockWindow {
            target_bpm,
            engine_sr,
            beats_per_sample,
            start_beat,
            n0,
            active_frames,
            current_pos_beats,
            offset_beats,
        })
    }

    fn process_stream_source(
        &mut self,
        pos_first: Option<f32>,
        out_buf: &mut crate::graph::AudioBuffer,
        frames: usize,
        context: &ProcessContext<'_>,
    ) {
        let Some(ClipBlockWindow {
            engine_sr,
            beats_per_sample,
            start_beat,
            n0,
            active_frames,
            current_pos_beats,
            offset_beats: raw_offset_beats,
            ..
        }) = self.compute_block_window(pos_first, frames, context)
        else {
            self.is_playing = false;
            return;
        };

        let looping = self.loop_enabled && self.loop_end_beats > self.loop_start_beats;
        let loop_start = f64::from(self.loop_start_beats);
        let loop_end = f64::from(self.loop_end_beats);
        let loop_len = loop_end - loop_start;
        let mut cur_offset_beats = if looping && raw_offset_beats >= loop_end {
            loop_start + ((raw_offset_beats - loop_start) % loop_len)
        } else {
            raw_offset_beats
        };

        let target_source_pos = self.map_beat_to_sample(cur_offset_beats).max(0.0);
        let mut force_seek = false;
        if self.is_playing {
            let drift = libm::fabs(self.source_position - target_source_pos);
            if drift > STREAM_DRIFT_SEEK_THRESHOLD_FRAMES {
                force_seek = true;
            }
        } else {
            force_seek = true;
            self.is_playing = true;
        }
        if force_seek {
            self.source_position = target_source_pos;
        }

        let out_channels = out_buf.channels();
        let out_raw = out_buf.as_raw_mut();
        let mut written = 0usize;
        let mut cur_frame = libm::round(self.source_position.max(0.0)) as u64;
        let loop_start_frame = libm::round(self.map_beat_to_sample(loop_start).max(0.0)) as u64;

        while written < active_frames {
            let remaining = active_frames - written;
            let chunk_frames = if looping && cur_offset_beats < loop_end && beats_per_sample > 0.0 {
                let until_wrap =
                    libm::floor((loop_end - cur_offset_beats) / beats_per_sample).max(1.0) as usize;
                remaining.min(until_wrap)
            } else {
                remaining
            };

            let dst_start = (n0 + written) * out_channels;
            let dst_end = dst_start + chunk_frames * out_channels;
            if dst_end <= out_raw.len()
                && let Some(stream) = &mut self.stream_source
            {
                let outcome =
                    stream.read_frames(cur_frame, &mut out_raw[dst_start..dst_end], out_channels);
                if outcome.underran {
                    crate::logging::debug!(
                        "AudioClipNode stream underrun at frame {cur_frame} ({}/{})",
                        outcome.frames_read,
                        outcome.frames_requested
                    );
                }
            }

            written += chunk_frames;
            cur_frame = cur_frame.saturating_add(chunk_frames as u64);
            cur_offset_beats += (chunk_frames as f64) * beats_per_sample;
            if looping && cur_offset_beats >= loop_end && written < active_frames {
                cur_offset_beats = loop_start + ((cur_offset_beats - loop_start) % loop_len);
                cur_frame = loop_start_frame;
            }
        }

        self.source_position = cur_frame as f64;
        self.apply_clip_envelopes(
            out_buf,
            ClipEnvelopeParams {
                n0,
                active_frames,
                current_pos_beats,
                start_beat,
                engine_sr,
                beats_per_sample,
                force_seek,
                target_source_pos,
            },
        );
    }

    fn apply_clip_envelopes(
        &self,
        out_buf: &mut crate::graph::AudioBuffer,
        params: ClipEnvelopeParams,
    ) {
        let mut pos_beats = params.current_pos_beats;
        if self.loop_enabled && self.loop_end_beats > self.loop_start_beats {
            let loop_len = f64::from(self.loop_end_beats - self.loop_start_beats);
            let loop_start = f64::from(self.loop_start_beats);
            if pos_beats >= f64::from(self.loop_end_beats) {
                pos_beats = loop_start + ((pos_beats - loop_start) % loop_len);
            }
        }

        let min_edge_fade_beats = MIN_EDGE_FADE_SECS * params.engine_sr * params.beats_per_sample;
        let seek_mid_clip = params.force_seek && params.target_source_pos > 1.0;

        for (i, frame) in out_buf
            .frames_iter_mut()
            .enumerate()
            .skip(params.n0)
            .take(params.active_frames)
        {
            let offset_b = pos_beats - params.start_beat;
            let mut vol = self.gain;

            if self.fade_in_beats > 0.0 && offset_b < f64::from(self.fade_in_beats) {
                let t = (offset_b / f64::from(self.fade_in_beats)) as f32;
                vol *= apply_fade_curve(self.fade_curve, t);
            } else if seek_mid_clip {
                let rel_beats = ((i - params.n0) as f64) * params.beats_per_sample;
                if rel_beats < min_edge_fade_beats && min_edge_fade_beats > 0.0 {
                    let t = (rel_beats / min_edge_fade_beats).clamp(0.0, 1.0) as f32;
                    vol *= 0.5 * (1.0 - crate::fast_math::cos_exact_f32(core::f32::consts::PI * t));
                }
            }
            let dist_to_end = f64::from(self.length_beats) - offset_b;
            let eff_fade_out_beats = f64::from(self.fade_out_beats).max(min_edge_fade_beats);
            if eff_fade_out_beats > 0.0 && dist_to_end < eff_fade_out_beats {
                let t = (dist_to_end / eff_fade_out_beats).clamp(0.0, 1.0) as f32;
                if self.fade_out_beats > 0.0 {
                    vol *= apply_fade_curve(self.fade_curve, t);
                } else {
                    vol *= 0.5 * (1.0 - crate::fast_math::cos_exact_f32(core::f32::consts::PI * t));
                }
            }

            for envelope in &self.automation_envelopes {
                vol *= envelope.lane.evaluate_at(pos_beats);
            }

            for s in frame {
                *s *= vol;
            }

            pos_beats += params.beats_per_sample;
        }
    }

    /// Sanitizes `source_bpm` so non-finite or non-positive BPM values fall back to `120.0 BPM`.
    #[inline]
    #[must_use]
    fn sanitize_source_bpm(raw_bpm: f32) -> f64 {
        const DEFAULT_CLIP_SOURCE_BPM: f64 = 120.0;
        const MIN_CLIP_SOURCE_BPM: f64 = 1e-3;
        let bpm = f64::from(raw_bpm);
        if bpm.is_finite() && bpm >= MIN_CLIP_SOURCE_BPM {
            bpm
        } else {
            DEFAULT_CLIP_SOURCE_BPM
        }
    }

    fn map_beat_to_sample(&self, beat_offset: f64) -> f64 {
        const WARP_BEAT_EPSILON: f64 = 1e-9;
        const SECONDS_PER_MINUTE: f64 = 60.0;

        if !beat_offset.is_finite() {
            return 0.0;
        }
        let sr = f64::from(self.sample_rate);
        let safe_sr = if sr.is_finite() && sr > 0.0 { sr } else { 0.0 };
        let beats_per_sec = Self::sanitize_source_bpm(self.source_bpm) / SECONDS_PER_MINUTE;

        if self.warp_markers.is_empty() {
            let out = (beat_offset / beats_per_sec) * safe_sr;
            return if out.is_finite() { out } else { 0.0 };
        }

        for i in 0..self.warp_markers.len() - 1 {
            let m1 = &self.warp_markers[i];
            let m2 = &self.warp_markers[i + 1];
            if !m1.beat_offset.is_finite() || !m2.beat_offset.is_finite() {
                continue;
            }
            if beat_offset >= m1.beat_offset && beat_offset <= m2.beat_offset {
                let beat_span = m2.beat_offset - m1.beat_offset;
                if beat_span.abs() <= WARP_BEAT_EPSILON {
                    return m1.sample_offset as f64;
                }
                let t = (beat_offset - m1.beat_offset) / beat_span;
                let sample_diff = (m2.sample_offset as f64) - (m1.sample_offset as f64);
                let out = (m1.sample_offset as f64) + t * sample_diff;
                return if out.is_finite() {
                    out
                } else {
                    m1.sample_offset as f64
                };
            }
        }

        if let Some(first) = self.warp_markers.first()
            && first.beat_offset.is_finite()
            && beat_offset < first.beat_offset
        {
            let beat_diff = first.beat_offset - beat_offset;
            let out = (first.sample_offset as f64) - (beat_diff / beats_per_sec) * safe_sr;
            return if out.is_finite() {
                out
            } else {
                first.sample_offset as f64
            };
        }

        if let Some(last) = self.warp_markers.last()
            && last.beat_offset.is_finite()
            && beat_offset > last.beat_offset
        {
            let beat_diff = beat_offset - last.beat_offset;
            let out = (last.sample_offset as f64) + (beat_diff / beats_per_sec) * safe_sr;
            return if out.is_finite() {
                out
            } else {
                last.sample_offset as f64
            };
        }

        if let Some(exact) = self.warp_markers.iter().find(|m| {
            m.beat_offset.is_finite() && (beat_offset - m.beat_offset).abs() <= WARP_BEAT_EPSILON
        }) {
            return exact.sample_offset as f64;
        }

        let out = (beat_offset / beats_per_sec) * safe_sr;
        if out.is_finite() { out } else { 0.0 }
    }

    #[cfg(feature = "time-stretch")]
    fn process_vocoders(
        &mut self,
        sample_data: &[f32],
        out_buf: &mut crate::graph::AudioBuffer,
        params: &VocoderParams,
    ) {
        let in_start_frame = params.in_start_frame;
        let in_count = params.in_count;
        let out_start_frame = params.out_start_frame;
        let frames = params.frames;
        let time_ratio = params.time_ratio;
        let pitch_ratio = params.pitch_ratio;
        let formant_preserve = params.formant_preserve;
        let force_seek = params.force_seek;

        // Guard: buffers must be large enough (requires activate_impl)
        if self.vocoder_in_buf.len() < in_count || self.vocoder_out_buf.len() < frames {
            return;
        }

        if force_seek {
            for v in &mut self.vocoders {
                v.reset();
            }
        }

        for ch in 0..self.channels.min(2) {
            let in_buf = &mut self.vocoder_in_buf[..in_count];
            for (p, item) in (in_start_frame..).zip(in_buf.iter_mut()) {
                let idx = p * self.channels + ch;
                if idx < sample_data.len() {
                    *item = sample_data[idx];
                } else {
                    *item = 0.0;
                }
            }

            let out_scratch = &mut self.vocoder_out_buf[..frames];
            self.vocoders[ch].process_block(
                in_buf,
                out_scratch,
                time_ratio,
                pitch_ratio,
                formant_preserve,
            );

            for (i, frame) in out_buf
                .frames_iter_mut()
                .skip(out_start_frame)
                .take(frames)
                .enumerate()
            {
                frame[ch] = out_scratch[i];
            }
        }
    }

    /// Creates an ARA controller for this audio clip.
    #[cfg(all(
        feature = "cxx",
        feature = "all_modules",
        not(any(target_arch = "wasm32", target_os = "none"))
    ))]
    #[must_use]
    pub fn create_ara_controller(&self) -> Option<crate::modules::ara::RustAraDocumentController> {
        self.sample_data.clone().map(|data| {
            let mut audio_sources = alloc::collections::BTreeMap::new();
            audio_sources.insert(1, data);
            crate::modules::ara::RustAraDocumentController { audio_sources }
        })
    }

    /// Separates stems from the audio clip's sample data.
    #[must_use]
    pub fn separate_stems(&self, model_path: &str) -> Option<crate::stem_separation::Stems> {
        let data = self.sample_data.as_ref()?;
        match crate::stem_separation::separate_stems(model_path, data, self.channels) {
            Ok(stems) => Some(stems),
            Err(e) => {
                crate::logging::warn!("AudioClipNode::separate_stems failed: {e:?}");
                None
            }
        }
    }
}

#[cfg(all(
    feature = "cxx",
    feature = "all_modules",
    not(any(target_arch = "wasm32", target_os = "none"))
))]
impl AraAccessible for AudioClipNode {
    fn read_arbitrary_samples(&self, sample_range: core::ops::Range<usize>) -> &[f32] {
        if let Some(data) = &self.sample_data {
            let start = sample_range.start.min(data.len());
            let end = sample_range.end.clamp(start, data.len());
            &data[start..end]
        } else {
            &[]
        }
    }

    fn notify_graph_modification(&mut self) {
        // Notification logic
    }
}

#[cfg(test)]
mod tests;
