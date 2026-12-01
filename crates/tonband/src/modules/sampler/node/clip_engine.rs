//! Zero-allocation per-voice audio clip crossfade envelopes and piecewise warp marker mapping (`M40.2`).
//!
//! All state uses fixed-size `Copy` `f32`/`u32` primitives with zero heap allocations and zero
//! double-precision soft-float calls so bare-metal ARM Cortex-M targets pay zero RT overhead.

use crate::graph::LoopMode;

/// Maximum number of piecewise warp markers carried inline per sampler voice (`0` heap allocs).
pub const MAX_VOICE_WARP_MARKERS: usize = 16;

/// Number of standard MIDI / MPE channels for collision-free per-voice clip staging.
pub const NUM_MIDI_CHANNELS: usize = 16;

const QUARTER_TURN_NORM: f32 = 0.25;
const MIN_WARP_SEGMENT_RATE: f32 = 0.05;
const MAX_WARP_SEGMENT_RATE: f32 = 16.0;

/// Fade/crossfade curve shape applied per sample on a sampler voice.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClipFadeCurve {
    /// Linear amplitude ramp: $g_{\text{in}}(u) = u$, $g_{\text{out}}(u) = 1 - u$.
    Linear = 0,
    /// Constant-power crossfade: $g_{\text{in}}(u) = \sin(\frac{\pi}{2} u)$, $g_{\text{out}}(u) = \cos(\frac{\pi}{2} u)$.
    #[default]
    EqualPower = 1,
    /// Smooth cubic Hermite S-curve: $s(u) = u^2(3 - 2u)$.
    Smooth = 2,
    /// Quadratic exponential curve: $g_{\text{in}}(u) = u^2$, $g_{\text{out}}(u) = (1 - u)^2$.
    Exp = 3,
    /// Concave logarithmic curve: $g_{\text{in}}(u) = 1 - (1 - u)^2$, $g_{\text{out}}(u) = 1 - u^2$.
    Log = 4,
}

impl ClipFadeCurve {
    /// Decodes a curve ID from a numeric control parameter (`0..=4`).
    #[inline]
    #[must_use]
    pub fn from_control(val: f32) -> Self {
        let code = libm::roundf(val.clamp(0.0, 4.0)) as u8;
        match code {
            0 => Self::Linear,
            2 => Self::Smooth,
            3 => Self::Exp,
            4 => Self::Log,
            _ => Self::EqualPower,
        }
    }

    /// Evaluates the incoming fade gain $g_{\text{in}}(u) \in [0, 1]$ for $u \in [0, 1]$.
    #[inline]
    #[must_use]
    pub fn eval_in(self, raw_u: f32) -> f32 {
        let u = raw_u.clamp(0.0, 1.0);
        match self {
            Self::Linear => u,
            Self::EqualPower => {
                let (sin_u, _) = crate::fast_math::fast_sin_cos_norm(u * QUARTER_TURN_NORM);
                sin_u.clamp(0.0, 1.0)
            }
            Self::Smooth => u * u * (3.0 - 2.0 * u),
            Self::Exp => u * u,
            Self::Log => {
                let inv = 1.0 - u;
                1.0 - inv * inv
            }
        }
    }

    /// Evaluates the outgoing fade gain $g_{\text{out}}(u) \in [0, 1]$ for $u \in [0, 1]$.
    #[inline]
    #[must_use]
    pub fn eval_out(self, raw_u: f32) -> f32 {
        let u = raw_u.clamp(0.0, 1.0);
        match self {
            Self::Linear => 1.0 - u,
            Self::EqualPower => {
                let (_, cos_u) = crate::fast_math::fast_sin_cos_norm(u * QUARTER_TURN_NORM);
                cos_u.clamp(0.0, 1.0)
            }
            Self::Smooth => {
                let s = u * u * (3.0 - 2.0 * u);
                1.0 - s
            }
            Self::Exp => {
                let inv = 1.0 - u;
                inv * inv
            }
            Self::Log => 1.0 - u * u,
        }
    }
}

/// Per-voice time-stretch override so simultaneous crossfaded clips keep independent warp modes.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipStretchOverride {
    /// Raw un-stretched/repitched playback (`#off`).
    Off = 0,
    /// Transient-preserving WSOLA granular warping (`#beats`).
    Beats = 1,
    /// Identity-phase-locked STFT phase vocoder (`#complex`).
    Complex = 2,
    /// Cepstral formant-preserving STFT phase vocoder (`#complex_pro`).
    ComplexPro = 3,
}

impl ClipStretchOverride {
    #[inline]
    #[must_use]
    pub fn from_control(val: f32) -> Option<Self> {
        if val < -0.5 {
            return None;
        }
        match libm::roundf(val) as u8 {
            0 => Some(Self::Off),
            1 => Some(Self::Beats),
            2 => Some(Self::Complex),
            _ => Some(Self::ComplexPro),
        }
    }

    #[inline]
    #[must_use]
    pub const fn uses_vocoder(self) -> bool {
        matches!(self, Self::Complex | Self::ComplexPro)
    }

    #[inline]
    #[must_use]
    pub const fn preserves_formants(self) -> bool {
        matches!(self, Self::ComplexPro)
    }
}

/// Single anchor mapping an engine output `timeline_frame` within a clip to a `source_frame`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct InlineWarpMarker {
    /// Clip-relative output sample frame (`0.0` = clip start beat).
    pub timeline_frame: f32,
    /// Source audio buffer sample frame (`0.0` = first sample frame of the zone).
    pub source_frame: f32,
}

/// Inline zero-allocation piecewise-linear beat/frame warp map for a single playing voice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceClipWarpMap {
    markers: [InlineWarpMarker; MAX_VOICE_WARP_MARKERS],
    count: u8,
}

impl Default for VoiceClipWarpMap {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceClipWarpMap {
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            markers: [InlineWarpMarker {
                timeline_frame: 0.0,
                source_frame: 0.0,
            }; MAX_VOICE_WARP_MARKERS],
            count: 0,
        }
    }

    #[inline]
    pub const fn clear(&mut self) {
        self.count = 0;
    }

    #[inline]
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.count >= 2
    }

    /// Inserts or updates a `(timeline_frame, source_frame)` anchor while keeping sorted order.
    pub fn push_marker(&mut self, timeline_frame: f32, source_frame: f32) {
        if !timeline_frame.is_finite() || !source_frame.is_finite() {
            return;
        }
        let tf = timeline_frame;
        let sf = source_frame.max(0.0);
        let len = usize::from(self.count);
        for existing in &mut self.markers[..len] {
            if (existing.timeline_frame - tf).abs() < 0.5 {
                existing.source_frame = sf;
                return;
            }
        }
        if len >= MAX_VOICE_WARP_MARKERS {
            return;
        }
        let mut insert_idx = len;
        while insert_idx > 0 && self.markers[insert_idx - 1].timeline_frame > tf {
            self.markers[insert_idx] = self.markers[insert_idx - 1];
            insert_idx -= 1;
        }
        self.markers[insert_idx] = InlineWarpMarker {
            timeline_frame: tf,
            source_frame: sf,
        };
        self.count = (len + 1) as u8;
    }

    /// Evaluates `(source_frame, local_speed_ratio)` at clip-relative `timeline_frame`.
    #[inline]
    #[must_use]
    pub fn map_frame(&self, timeline_frame: f32) -> (f32, f32) {
        let len = usize::from(self.count);
        if len < 2 {
            return (timeline_frame.max(0.0), 1.0);
        }
        let slice = &self.markers[..len];
        let seg_idx = if timeline_frame <= slice[0].timeline_frame {
            0
        } else if timeline_frame >= slice[len - 1].timeline_frame {
            len - 2
        } else {
            let mut found = 0usize;
            for idx in 0..(len - 1) {
                if timeline_frame >= slice[idx].timeline_frame
                    && timeline_frame <= slice[idx + 1].timeline_frame
                {
                    found = idx;
                    break;
                }
            }
            found
        };
        let m0 = slice[seg_idx];
        let m1 = slice[seg_idx + 1];
        let dt = (m1.timeline_frame - m0.timeline_frame).max(1.0);
        let ds = m1.source_frame - m0.source_frame;
        let raw_rate = ds / dt;
        let rate = if raw_rate >= 0.0 {
            raw_rate.clamp(MIN_WARP_SEGMENT_RATE, MAX_WARP_SEGMENT_RATE)
        } else {
            -((-raw_rate).clamp(MIN_WARP_SEGMENT_RATE, MAX_WARP_SEGMENT_RATE))
        };
        let src = (m0.source_frame + (timeline_frame - m0.timeline_frame) * rate).max(0.0);
        (src, rate.abs().max(MIN_WARP_SEGMENT_RATE))
    }
}

/// Per-voice clip amplitude envelope, crossfade curves, loop/pitch/warp isolation, and warp markers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceClipEnvelope {
    pub active: bool,
    pub gain: f32,
    pub elapsed_frames: u32,
    pub total_frames: u32,
    pub fade_in_frames: u32,
    pub fade_out_frames: u32,
    pub fade_in_curve: ClipFadeCurve,
    pub fade_out_curve: ClipFadeCurve,
    pub start_offset_norm: Option<f32>,
    pub speed_override: Option<f32>,
    pub pitch_st_override: Option<f32>,
    pub stretch_override: Option<ClipStretchOverride>,
    pub loop_mode_override: Option<LoopMode>,
    pub reverse_one_shot: Option<bool>,
    pub warp_map: VoiceClipWarpMap,
    pub staged_marker_timeline_frame: f32,
}

impl Default for VoiceClipEnvelope {
    fn default() -> Self {
        Self::inactive()
    }
}

impl VoiceClipEnvelope {
    #[inline]
    #[must_use]
    pub const fn inactive() -> Self {
        Self {
            active: false,
            gain: 1.0,
            elapsed_frames: 0,
            total_frames: 0,
            fade_in_frames: 0,
            fade_out_frames: 0,
            fade_in_curve: ClipFadeCurve::EqualPower,
            fade_out_curve: ClipFadeCurve::EqualPower,
            start_offset_norm: None,
            speed_override: None,
            pitch_st_override: None,
            stretch_override: None,
            loop_mode_override: None,
            reverse_one_shot: None,
            warp_map: VoiceClipWarpMap::new(),
            staged_marker_timeline_frame: 0.0,
        }
    }

    /// Evaluates the instantaneous per-voice clip gain at `elapsed_frames + rel_frame`.
    #[inline]
    #[must_use]
    pub fn gain_at_offset(&self, rel_frame: u32) -> f32 {
        if !self.active {
            return 1.0;
        }
        let frame = self.elapsed_frames.saturating_add(rel_frame);
        if self.total_frames > 0 && self.fade_out_frames > 0 && frame >= self.total_frames {
            return 0.0;
        }
        let mut g = self.gain;
        if self.fade_in_frames > 0 && frame < self.fade_in_frames {
            let denom = (self.fade_in_frames.saturating_sub(1)).max(1) as f32;
            let u = (frame as f32) / denom;
            g *= self.fade_in_curve.eval_in(u);
        }
        if self.total_frames > 0 && self.fade_out_frames > 0 {
            let fo_start = self.total_frames.saturating_sub(self.fade_out_frames);
            if frame >= fo_start {
                let into = frame - fo_start;
                let denom = (self.fade_out_frames.saturating_sub(1)).max(1) as f32;
                let u = (into as f32) / denom;
                g *= self.fade_out_curve.eval_out(u);
            }
        }
        g
    }

    /// Evaluates current frame gain, increments `elapsed_frames`, and reports fade-out completion.
    #[inline]
    pub fn step_frame(&mut self) -> (f32, bool) {
        if !self.active {
            return (1.0, false);
        }
        let g = self.gain_at_offset(0);
        self.elapsed_frames = self.elapsed_frames.saturating_add(1);
        let finished = self.total_frames > 0
            && self.fade_out_frames > 0
            && self.elapsed_frames >= self.total_frames;
        (g, finished)
    }

    /// Handles a `clip_*` control parameter update on a staged channel spec.
    pub fn apply_staged_param(&mut self, suffix: &str, val: f32) -> bool {
        self.active = true;
        match suffix {
            "gain" => self.gain = val.clamp(0.0, 16.0),
            "total_frames" => self.total_frames = libm::roundf(val.max(0.0)) as u32,
            "elapsed_frames" => self.elapsed_frames = libm::roundf(val.max(0.0)) as u32,
            "fade_in_frames" => self.fade_in_frames = libm::roundf(val.max(0.0)) as u32,
            "fade_out_frames" => self.fade_out_frames = libm::roundf(val.max(0.0)) as u32,
            "fade_in_curve" => self.fade_in_curve = ClipFadeCurve::from_control(val),
            "fade_out_curve" => self.fade_out_curve = ClipFadeCurve::from_control(val),
            "offset_norm" => {
                self.start_offset_norm = (val >= 0.0).then(|| val.clamp(0.0, 1.0));
            }
            "speed" => {
                self.speed_override = (val > 0.0).then(|| val.clamp(0.05, 16.0));
            }
            "pitch_st" => {
                self.pitch_st_override = Some(val.clamp(-48.0, 48.0));
            }
            "stretch_mode" => {
                self.stretch_override = ClipStretchOverride::from_control(val);
            }
            "loop_mode" => match libm::roundf(val) as i32 {
                0 => {
                    self.loop_mode_override = Some(LoopMode::Off);
                    self.reverse_one_shot = Some(false);
                }
                1 => {
                    self.loop_mode_override = Some(LoopMode::Forward);
                    self.reverse_one_shot = Some(false);
                }
                2 => {
                    self.loop_mode_override = Some(LoopMode::Reverse);
                    self.reverse_one_shot = Some(true);
                }
                3 => {
                    self.loop_mode_override = Some(LoopMode::Reverse);
                    self.reverse_one_shot = Some(false);
                }
                _ => {
                    self.loop_mode_override = None;
                    self.reverse_one_shot = None;
                }
            },
            "wm_clear" => self.warp_map.clear(),
            "wm_tl_frame" => self.staged_marker_timeline_frame = val,
            "wm_src_frame" => {
                self.warp_map
                    .push_marker(self.staged_marker_timeline_frame, val);
            }
            _ => return false,
        }
        true
    }
}

impl super::SamplerScratchBuffers {
    /// Dispatches a `clip_*` control parameter onto the staged channel envelope (`M40.2`).
    pub(crate) fn apply_clip_control_param(&mut self, name: &str, v: f32) -> bool {
        if name == "clip_ch" {
            let ch = (libm::roundf(v.clamp(0.0, 15.0)) as usize).min(NUM_MIDI_CHANNELS - 1);
            self.clip_staging_channel = ch as u8;
            self.pending_clip_envs[ch] = VoiceClipEnvelope::inactive();
            return true;
        }
        if let Some(suffix) = name.strip_prefix("clip_") {
            let ch = usize::from(self.clip_staging_channel).min(NUM_MIDI_CHANNELS - 1);
            return self.pending_clip_envs[ch].apply_staged_param(suffix, v);
        }
        false
    }
}

impl super::SamplerNode {
    /// Sheds oldest non-dying voices down to an emergency floor when CPU budget is exceeded.
    pub(super) fn shed_excess_voices_for_budget(&mut self, sample_rate: f32) {
        let floor = (self.max_voices / 4).clamp(1, 4);
        let mut active = self
            .voices
            .iter()
            .filter(|v| v.playing && !v.dying && !v.env.is_fade_out)
            .count();
        while active > floor {
            let mut pick: Option<(usize, i64, bool)> = None;
            for (idx, v) in self.voices.iter().enumerate() {
                if !v.playing || v.dying || v.env.is_fade_out {
                    continue;
                }
                let rel = v.env.state == crate::dsp::EnvelopeState::Release;
                let better = match pick {
                    None => true,
                    Some((_, st, p_rel)) => (rel && !p_rel) || (rel == p_rel && v.start_time < st),
                };
                if better {
                    pick = Some((idx, v.start_time, rel));
                }
            }
            let Some((idx, _, _)) = pick else { break };
            self.voices[idx].dying = true;
            self.voices[idx].env.force_release_fast(sample_rate);
            self.voices[idx].filter_env.force_release_fast(sample_rate);
            active -= 1;
        }
    }
}
