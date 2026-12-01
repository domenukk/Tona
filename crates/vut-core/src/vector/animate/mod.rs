//! Keyframed animated vector graphics engine (`#![no_std]`-safe).
//!
//! Evaluates declarative timelines over a base [`VectorDocument`] with perceptual `OKLab` color
//! blending, cubic-normalized Bezier path morphing, exact arc-length stroke trimming, transform
//! composition, and first-class [`MotionPolicy`] support.

use alloc::{string::String, vec, vec::Vec};

use serde::{Deserialize, Serialize};

#[inline]
fn wrap_pos_f32(x: f32, modulus: f32) -> f32 {
    x - libm::floorf(x / modulus) * modulus
}

use super::{
    Affine2d, StrokeTrim, SvgError, VectorColor, VectorDocument, VectorGroup, VectorNode,
    VectorPaint, VectorPath, VectorShape, parse,
};
use crate::{
    color::RgbaColor,
    motion::{EaseCurve, MotionPolicy},
};

/// Minimum positive duration for a track or timeline (`1 ms`).
const MIN_DURATION_SECS: f32 = 0.001;

/// High-level playback behavior for an [`AnimatedVector`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum VectorPlayback {
    /// Plays once from `0.0` to `duration_secs`, settling cleanly at the final pose (`0 Hz` idle).
    #[default]
    Once,
    /// Loops seamlessly from `0.0` to `duration_secs` (respects [`MotionPolicy::Reduced`]).
    Loop,
    /// Alternates smoothly forward (`0 -> 1`) and reverse (`1 -> 0`).
    PingPong,
    /// Externally driven by normalized progress (`0.0..=1.0`), toggle signals, or hover state.
    Controlled,
}

/// Per-track repetition policy (matches SMIL `repeatCount`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum TrackRepeat {
    /// Runs once and freezes at its final keyframe value.
    #[default]
    Once,
    /// Runs `count` cycles (supports fractional counts like `2.5`) and freezes.
    Count(f32),
    /// Repeats indefinitely across timeline playback (`repeatCount="indefinite"`).
    Indefinite,
}

/// Single keyframe in a [`VectorTrackChannel`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VectorKeyframe<T> {
    /// Normalized keyframe timestamp in `0.0..=1.0` relative to the owning track's duration.
    pub offset: f32,
    /// Value reached at `offset`.
    pub value: T,
    /// Easing curve used across the segment starting at this keyframe until the next keyframe.
    pub ease: EaseCurve,
}

impl<T> VectorKeyframe<T> {
    /// Creates a keyframe at normalized `offset` (`0.0..=1.0`) with `ease` to the next stop.
    #[must_use]
    pub const fn new(offset: f32, value: T, ease: EaseCurve) -> Self {
        Self {
            offset: offset.clamp(0.0, 1.0),
            value,
            ease,
        }
    }

    /// Creates a linear keyframe at `offset`.
    #[must_use]
    pub const fn linear(offset: f32, value: T) -> Self {
        Self::new(offset, value, EaseCurve::Linear)
    }
}

/// Strongly-typed animatable property channel on a [`VectorNode`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VectorTrackChannel {
    /// Node or group opacity (`0.0..=1.0`).
    Opacity(Vec<VectorKeyframe<f32>>),
    /// Shape `fill-opacity` (`0.0..=1.0`).
    FillOpacity(Vec<VectorKeyframe<f32>>),
    /// Shape `stroke-opacity` (`0.0..=1.0`).
    StrokeOpacity(Vec<VectorKeyframe<f32>>),
    /// Additive 2D translation `[tx, ty]` in local user units.
    Translate(Vec<VectorKeyframe<[f32; 2]>>),
    /// Non-uniform 2D scale `[sx, sy]` around `pivot`.
    Scale {
        /// Scale pivot in local user units.
        pivot: [f32; 2],
        /// Scale keyframes (`[1.0, 1.0]` = identity).
        keys: Vec<VectorKeyframe<[f32; 2]>>,
    },
    /// Clockwise 2D rotation in degrees around `pivot`.
    Rotate {
        /// Rotation center in local user units.
        pivot: [f32; 2],
        /// Angle keyframes in degrees.
        keys: Vec<VectorKeyframe<f32>>,
    },
    /// Shape `stroke-width` in user units.
    StrokeWidth(Vec<VectorKeyframe<f32>>),
    /// Shape `stroke-dashoffset` in user units.
    DashOffset(Vec<VectorKeyframe<f32>>),
    /// Parametric stroke trim start (`0.0..=1.0`).
    TrimStart(Vec<VectorKeyframe<f32>>),
    /// Parametric stroke trim end (`0.0..=1.0`).
    TrimEnd(Vec<VectorKeyframe<f32>>),
    /// Parametric stroke trim phase offset (`0.0..=1.0` per full revolution).
    TrimOffset(Vec<VectorKeyframe<f32>>),
    /// Solid fill color interpolated smoothly in perceptual `OKLab` space.
    FillColor(Vec<VectorKeyframe<RgbaColor>>),
    /// Solid stroke color interpolated smoothly in perceptual `OKLab` space.
    StrokeColor(Vec<VectorKeyframe<RgbaColor>>),
    /// Bezier path geometry morphing (auto-elevates lines/quads to cubics).
    MorphPath(Vec<VectorKeyframe<VectorPath>>),
}

/// Keyframed animation track targeting a named [`VectorShape`] or [`VectorGroup`] by `id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VectorTrack {
    /// Target element `id` inside [`AnimatedVector::document`].
    pub target_id: String,
    /// Delay in seconds before the track starts (`begin`).
    pub delay_secs: f32,
    /// Duration of one cycle of this track in seconds (`dur`).
    pub duration_secs: f32,
    /// Cycle repeat policy.
    pub repeat: TrackRepeat,
    /// Animated property channel and keyframes.
    pub channel: VectorTrackChannel,
}

impl VectorTrack {
    /// Creates a new animation track targeting `target_id`.
    #[must_use]
    pub fn new(
        target_id: impl Into<String>,
        duration_secs: f32,
        channel: VectorTrackChannel,
    ) -> Self {
        let safe_dur = if duration_secs.is_finite() && duration_secs >= MIN_DURATION_SECS {
            duration_secs
        } else {
            MIN_DURATION_SECS
        };
        Self {
            target_id: target_id.into(),
            delay_secs: 0.0,
            duration_secs: safe_dur,
            repeat: TrackRepeat::Once,
            channel,
        }
    }

    /// Sets start delay in seconds.
    #[must_use]
    pub const fn with_delay(mut self, delay_secs: f32) -> Self {
        self.delay_secs = if delay_secs.is_finite() && delay_secs > 0.0 {
            delay_secs
        } else {
            0.0
        };
        self
    }

    /// Sets cycle repeat behavior.
    #[must_use]
    pub const fn with_repeat(mut self, repeat: TrackRepeat) -> Self {
        self.repeat = repeat;
        self
    }

    /// Convenience track drawing a stroke smoothly from `0.0` to `1.0` (`TrimEnd`).
    #[must_use]
    pub fn draw_stroke(target_id: impl Into<String>, duration_secs: f32, ease: EaseCurve) -> Self {
        Self::new(
            target_id,
            duration_secs,
            VectorTrackChannel::TrimEnd(vec![
                VectorKeyframe::new(0.0, 0.0, ease),
                VectorKeyframe::linear(1.0, 1.0),
            ]),
        )
    }

    /// Convenience track animating opacity from `from` to `to`.
    #[must_use]
    pub fn fade(
        target_id: impl Into<String>,
        from: f32,
        to: f32,
        duration_secs: f32,
        ease: EaseCurve,
    ) -> Self {
        Self::new(
            target_id,
            duration_secs,
            VectorTrackChannel::Opacity(vec![
                VectorKeyframe::new(0.0, from, ease),
                VectorKeyframe::linear(1.0, to),
            ]),
        )
    }

    /// Convenience track rotating `target_id` from `from_deg` to `to_deg` around `pivot`.
    #[must_use]
    pub fn rotate_around(
        target_id: impl Into<String>,
        pivot: [f32; 2],
        from_deg: f32,
        to_deg: f32,
        duration_secs: f32,
        ease: EaseCurve,
    ) -> Self {
        Self::new(
            target_id,
            duration_secs,
            VectorTrackChannel::Rotate {
                pivot,
                keys: vec![
                    VectorKeyframe::new(0.0, from_deg, ease),
                    VectorKeyframe::linear(1.0, to_deg),
                ],
            },
        )
    }

    /// Convenience track translating `target_id` from `from` to `to`.
    #[must_use]
    pub fn translate(
        target_id: impl Into<String>,
        from: [f32; 2],
        to: [f32; 2],
        duration_secs: f32,
        ease: EaseCurve,
    ) -> Self {
        Self::new(
            target_id,
            duration_secs,
            VectorTrackChannel::Translate(vec![
                VectorKeyframe::new(0.0, from, ease),
                VectorKeyframe::linear(1.0, to),
            ]),
        )
    }

    /// Convenience track scaling `target_id` around `pivot` from `from` to `to`.
    #[must_use]
    pub fn scale_around(
        target_id: impl Into<String>,
        pivot: [f32; 2],
        from: [f32; 2],
        to: [f32; 2],
        duration_secs: f32,
        ease: EaseCurve,
    ) -> Self {
        Self::new(
            target_id,
            duration_secs,
            VectorTrackChannel::Scale {
                pivot,
                keys: vec![
                    VectorKeyframe::new(0.0, from, ease),
                    VectorKeyframe::linear(1.0, to),
                ],
            },
        )
    }

    /// Convenience track morphing a shape between two compatible [`VectorPath`]s.
    #[must_use]
    pub fn morph_path(
        target_id: impl Into<String>,
        from: VectorPath,
        to: VectorPath,
        duration_secs: f32,
        ease: EaseCurve,
    ) -> Self {
        Self::new(
            target_id,
            duration_secs,
            VectorTrackChannel::MorphPath(vec![
                VectorKeyframe::new(0.0, from, ease),
                VectorKeyframe::linear(1.0, to),
            ]),
        )
    }

    /// Convenience track interpolating a shape's fill color in perceptual `OKLab` space.
    #[must_use]
    pub fn fill_color(
        target_id: impl Into<String>,
        from: RgbaColor,
        to: RgbaColor,
        duration_secs: f32,
        ease: EaseCurve,
    ) -> Self {
        Self::new(
            target_id,
            duration_secs,
            VectorTrackChannel::FillColor(vec![
                VectorKeyframe::new(0.0, from, ease),
                VectorKeyframe::linear(1.0, to),
            ]),
        )
    }

    /// Convenience track interpolating a shape's stroke color in perceptual `OKLab` space.
    #[must_use]
    pub fn stroke_color(
        target_id: impl Into<String>,
        from: RgbaColor,
        to: RgbaColor,
        duration_secs: f32,
        ease: EaseCurve,
    ) -> Self {
        Self::new(
            target_id,
            duration_secs,
            VectorTrackChannel::StrokeColor(vec![
                VectorKeyframe::new(0.0, from, ease),
                VectorKeyframe::linear(1.0, to),
            ]),
        )
    }

    fn local_progress(&self, timeline_secs: f32) -> Option<f32> {
        let t = timeline_secs - self.delay_secs;
        if t < 0.0 {
            return None;
        }
        let dur = self.duration_secs.max(MIN_DURATION_SECS);
        let raw = t / dur;
        let p = match self.repeat {
            TrackRepeat::Once => raw.clamp(0.0, 1.0),
            TrackRepeat::Count(c) => {
                let cap = if c.is_finite() && c > 0.0 { c } else { 1.0 };
                if raw >= cap {
                    let frac = wrap_pos_f32(cap, 1.0);
                    if frac <= 1.0e-5 { 1.0 } else { frac }
                } else {
                    wrap_pos_f32(raw, 1.0)
                }
            }
            TrackRepeat::Indefinite => {
                if raw <= 0.0 {
                    0.0
                } else {
                    let frac = wrap_pos_f32(raw, 1.0);
                    if frac <= 1.0e-6 && raw >= 1.0 {
                        1.0
                    } else {
                        frac
                    }
                }
            }
        };
        Some(p.clamp(0.0, 1.0))
    }
}

/// Complete animated vector graphic pairing a [`VectorDocument`] with keyframed [`VectorTrack`]s.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnimatedVector {
    /// Base rest-pose vector scene graph.
    pub document: VectorDocument,
    /// Ordered animation tracks targeting named layers/shapes in `document`.
    pub tracks: Vec<VectorTrack>,
    /// Nominal timeline cycle duration in seconds.
    pub duration_secs: f32,
    /// Default playback mode (`Once`, `Loop`, `PingPong`, or `Controlled`).
    pub playback: VectorPlayback,
    /// Static canonical progress (`0.0..=1.0`) displayed when reduced/disabled motion suppresses loops.
    pub reduced_motion_progress: f32,
}

impl AnimatedVector {
    /// Creates an animated vector graphic around `document`.
    #[must_use]
    pub const fn new(document: VectorDocument, duration_secs: f32) -> Self {
        let safe_dur = if duration_secs.is_finite() && duration_secs >= MIN_DURATION_SECS {
            duration_secs
        } else {
            0.3
        };
        Self {
            document,
            tracks: vec![],
            duration_secs: safe_dur,
            playback: VectorPlayback::Once,
            reduced_motion_progress: 1.0,
        }
    }

    /// Parses a W3C SVG document including any embedded SMIL `<animate>` / `<animateTransform>` tracks.
    ///
    /// # Errors
    /// Returns [`SvgError`] if the SVG XML is empty, oversized, or invalid.
    pub fn from_svg_str(svg: &str) -> Result<Self, SvgError> {
        let (doc, smil) = parse::parse_svg_document(svg)?;
        Ok(Self {
            document: doc,
            tracks: smil.tracks,
            duration_secs: smil.duration_secs.max(MIN_DURATION_SECS),
            playback: smil.playback,
            reduced_motion_progress: if matches!(
                smil.playback,
                VectorPlayback::Loop | VectorPlayback::PingPong
            ) {
                0.35
            } else {
                1.0
            },
        })
    }

    /// Parses a Bodymovin / Lottie animation JSON string into an [`AnimatedVector`].
    ///
    /// Supports shape layers, nested groups, Bezier paths (including path-morph keyframes),
    /// rectangles, ellipses, fills, strokes, trim paths (`s`/`e`/`o`), and group/layer transform
    /// keyframes with cubic-Bezier and hold easing.
    ///
    /// # Errors
    /// Returns [`SvgError::InvalidLottie`] or [`SvgError::InputTooLarge`] on malformed input.
    #[cfg(feature = "json")]
    pub fn from_lottie_json(json: &str) -> Result<Self, SvgError> {
        super::lottie::parse_lottie_json(json)
    }

    /// Sets the default [`VectorPlayback`] mode.
    #[must_use]
    pub const fn with_playback(mut self, playback: VectorPlayback) -> Self {
        self.playback = playback;
        self
    }

    /// Sets the canonical rest progress (`0.0..=1.0`) shown under reduced/no motion for loops.
    #[must_use]
    pub const fn with_reduced_motion_progress(mut self, progress: f32) -> Self {
        self.reduced_motion_progress = progress.clamp(0.0, 1.0);
        self
    }

    /// Appends a [`VectorTrack`], automatically extending `duration_secs` if needed.
    #[must_use]
    pub fn with_track(mut self, track: VectorTrack) -> Self {
        let end = track.delay_secs + track.duration_secs;
        if end.is_finite() && end > self.duration_secs {
            self.duration_secs = end;
        }
        self.tracks.push(track);
        self
    }

    /// Returns `true` when at least one animation track is defined.
    #[must_use]
    pub const fn is_animated(&self) -> bool {
        !self.tracks.is_empty()
    }

    /// Returns `true` when `elapsed_secs` is still advancing under `(playback, policy)`.
    #[must_use]
    pub fn is_playing_at(&self, elapsed_secs: f32, policy: MotionPolicy) -> bool {
        if self.tracks.is_empty() {
            return false;
        }
        match policy {
            MotionPolicy::None => false,
            MotionPolicy::Reduced => match self.playback {
                VectorPlayback::Loop | VectorPlayback::PingPong | VectorPlayback::Controlled => {
                    false
                }
                VectorPlayback::Once => elapsed_secs < self.duration_secs,
            },
            MotionPolicy::Full => match self.playback {
                VectorPlayback::Loop | VectorPlayback::PingPong => true,
                VectorPlayback::Once => elapsed_secs < self.duration_secs,
                VectorPlayback::Controlled => false,
            },
        }
    }

    /// Returns a fluent [`AnimatedVectorBuilder`](super::AnimatedVectorBuilder) for declarative
    /// construction of shapes + animations in code (`viewBox = 0 0 width height`).
    #[must_use]
    pub const fn builder(width: f32, height: f32) -> super::AnimatedVectorBuilder {
        super::AnimatedVectorBuilder::new(width, height)
    }

    /// Evaluates the vector scene at direct normalized progress `progress` (`0.0..=1.0`).
    #[must_use]
    pub fn evaluate_progress(&self, progress: f32) -> VectorDocument {
        let mut out = VectorDocument::default();
        self.evaluate_progress_into(progress, &mut out);
        out
    }

    /// Zero-clone progress evaluation reusing `out`'s allocations across frames.
    pub fn evaluate_progress_into(&self, progress: f32, out: &mut VectorDocument) {
        let p = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.evaluate_timeline_secs_into(p * self.duration_secs.max(MIN_DURATION_SECS), out);
    }

    /// Evaluates the vector scene at `elapsed_secs`, honoring `self.playback` and `policy`.
    #[must_use]
    pub fn evaluate_at(&self, elapsed_secs: f32, policy: MotionPolicy) -> VectorDocument {
        let mut out = VectorDocument::default();
        self.evaluate_with_playback_into(elapsed_secs, self.playback, policy, &mut out);
        out
    }

    /// Evaluates at `elapsed_secs` with an explicit `playback` override (without cloning `self`),
    /// reusing `out`'s heap storage across frames.
    pub fn evaluate_with_playback_into(
        &self,
        elapsed_secs: f32,
        playback: VectorPlayback,
        policy: MotionPolicy,
        out: &mut VectorDocument,
    ) {
        if self.tracks.is_empty() {
            out.clone_from(&self.document);
            return;
        }
        if let Some(mapped_t) = self.map_timeline_secs(elapsed_secs, playback, policy) {
            self.evaluate_timeline_secs_into(mapped_t, out);
        } else {
            self.evaluate_progress_into(self.reduced_motion_progress, out);
        }
    }

    /// Returns `true` when every track drives whole-layer `Translate`, centered `Rotate`/`Scale`,
    /// or `Opacity` on a single root group/shape — allowing the renderer to rasterize `document`
    /// once into the shared GPU cache and animate purely via GPU vertex/tint uniforms (`0` per-frame
    /// CPU rasterizations and `0` texture uploads).
    #[must_use]
    pub fn can_use_gpu_compositor(&self) -> bool {
        if self.tracks.is_empty() || self.document.nodes.len() != 1 {
            return false;
        }
        let vb = self.document.view_box;
        if vb.width <= 1.0e-3 || vb.height <= 1.0e-3 {
            return false;
        }
        let center = [vb.min_x + vb.width * 0.5, vb.min_y + vb.height * 0.5];
        let root_id = match &self.document.nodes[0] {
            VectorNode::Group(g) => {
                if g.clip_path.is_some() || g.transform != Affine2d::IDENTITY {
                    return false;
                }
                g.id.as_deref()
            }
            VectorNode::Shape(s) => {
                if s.transform != Affine2d::IDENTITY {
                    return false;
                }
                s.id.as_deref()
            }
        };
        let Some(target) = root_id else {
            return false;
        };
        self.tracks.iter().all(|tr| {
            if tr.target_id != target {
                return false;
            }
            match &tr.channel {
                VectorTrackChannel::Opacity(_) | VectorTrackChannel::Translate(_) => true,
                VectorTrackChannel::Rotate { pivot, .. }
                | VectorTrackChannel::Scale { pivot, .. } => {
                    (pivot[0] - center[0]).abs() <= 0.05 && (pivot[1] - center[1]).abs() <= 0.05
                }
                _ => false,
            }
        })
    }

    /// Samples pure-GPU layer transform + opacity in ~15 ns when [`Self::can_use_gpu_compositor`] holds.
    #[must_use]
    pub fn sample_gpu_compositor(
        &self,
        elapsed_secs: f32,
        playback: VectorPlayback,
        controlled_progress: f32,
        policy: MotionPolicy,
    ) -> Option<GpuVectorLayerSample> {
        if !self.can_use_gpu_compositor() {
            return None;
        }
        let vb = self.document.view_box;
        let dur = self.duration_secs.max(MIN_DURATION_SECS);
        let timeline_secs = if matches!(playback, VectorPlayback::Controlled) {
            controlled_progress.clamp(0.0, 1.0) * dur
        } else if let Some(t) = self.map_timeline_secs(elapsed_secs, playback, policy) {
            t
        } else {
            self.reduced_motion_progress.clamp(0.0, 1.0) * dur
        };
        let base_opacity = match &self.document.nodes[0] {
            VectorNode::Group(g) => g.opacity,
            VectorNode::Shape(s) => s.opacity,
        };
        let mut tx = [0.0_f32; 2];
        let mut rot: Option<([f32; 2], f32)> = None;
        let mut scale: Option<([f32; 2], [f32; 2])> = None;
        let mut opacity = base_opacity;
        for tr in &self.tracks {
            let Some(p) = tr.local_progress(timeline_secs) else {
                continue;
            };
            if accumulate_anim_transform(&mut tx, &mut rot, &mut scale, &tr.channel, p) {
                continue;
            }
            if let VectorTrackChannel::Opacity(keys) = &tr.channel
                && let Some(v) = sample_keys(keys, p)
            {
                opacity = v.clamp(0.0, 1.0);
            }
        }
        let deg = rot.map_or(0.0, |(_, d)| d);
        let sc = scale.map_or([1.0, 1.0], |(_, s)| s);
        Some(GpuVectorLayerSample {
            translate_pct: [(tx[0] / vb.width) * 100.0, (tx[1] / vb.height) * 100.0],
            scale: sc,
            rotation_rad: deg.to_radians(),
            opacity: opacity.clamp(0.0, 1.0),
        })
    }

    fn map_timeline_secs(
        &self,
        elapsed_secs: f32,
        playback: VectorPlayback,
        policy: MotionPolicy,
    ) -> Option<f32> {
        let dur = self.duration_secs.max(MIN_DURATION_SECS);
        let safe_t = if elapsed_secs.is_finite() && elapsed_secs >= 0.0 {
            elapsed_secs
        } else {
            0.0
        };
        match policy {
            MotionPolicy::None => return None,
            MotionPolicy::Reduced => match playback {
                VectorPlayback::Loop | VectorPlayback::PingPong => return None,
                VectorPlayback::Once | VectorPlayback::Controlled => {}
            },
            MotionPolicy::Full => {}
        }
        Some(match playback {
            VectorPlayback::Once | VectorPlayback::Controlled => safe_t.clamp(0.0, dur),
            VectorPlayback::Loop => wrap_pos_f32(safe_t, dur),
            VectorPlayback::PingPong => {
                let cycle = wrap_pos_f32(safe_t / dur, 2.0);
                let u = if cycle <= 1.0 { cycle } else { 2.0 - cycle };
                u * dur
            }
        })
    }

    fn evaluate_timeline_secs_into(&self, timeline_secs: f32, posed: &mut VectorDocument) {
        posed.clone_from(&self.document);
        if self.tracks.is_empty() {
            return;
        }
        for node in &mut posed.nodes {
            apply_tracks_to_node(node, &self.tracks, timeline_secs);
        }
    }
}

/// Pure-GPU transform + opacity state evaluated in O(tracks) without touching any CPU rasterizer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuVectorLayerSample {
    /// Percentage translation `[tx_pct, ty_pct]` relative to widget size (`UiTransform::translation`).
    pub translate_pct: [f32; 2],
    /// Non-uniform 2D scale `[sx, sy]` around widget center (`UiTransform::scale`).
    pub scale: [f32; 2],
    /// Clockwise rotation in radians around widget center (`UiTransform::rotation`).
    pub rotation_rad: f32,
    /// Multiplicative layer opacity (`0.0..=1.0`, applied via `ImageNode::color`).
    pub opacity: f32,
}

fn apply_tracks_to_node(node: &mut VectorNode, tracks: &[VectorTrack], timeline_secs: f32) {
    match node {
        VectorNode::Group(g) => {
            apply_tracks_to_group(g, tracks, timeline_secs);
            for child in &mut g.children {
                apply_tracks_to_node(child, tracks, timeline_secs);
            }
        }
        VectorNode::Shape(s) => {
            apply_tracks_to_shape(s, tracks, timeline_secs);
        }
    }
}

fn accumulate_anim_transform(
    tx: &mut [f32; 2],
    rot: &mut Option<([f32; 2], f32)>,
    scale: &mut Option<([f32; 2], [f32; 2])>,
    channel: &VectorTrackChannel,
    p: f32,
) -> bool {
    match channel {
        VectorTrackChannel::Translate(keys) => {
            if let Some(v) = sample_keys(keys, p) {
                tx[0] += v[0];
                tx[1] += v[1];
            }
            true
        }
        VectorTrackChannel::Rotate { pivot, keys } => {
            if let Some(deg) = sample_keys(keys, p) {
                let prev = rot.map_or(0.0, |(_, d)| d);
                *rot = Some((*pivot, prev + deg));
            }
            true
        }
        VectorTrackChannel::Scale { pivot, keys } => {
            if let Some(sv) = sample_keys(keys, p) {
                let prev = scale.map_or([1.0, 1.0], |(_, s)| s);
                *scale = Some((*pivot, [prev[0] * sv[0], prev[1] * sv[1]]));
            }
            true
        }
        _ => false,
    }
}

fn compose_anim_transform(
    base: Affine2d,
    tx: [f32; 2],
    rot: Option<([f32; 2], f32)>,
    scale: Option<([f32; 2], [f32; 2])>,
) -> Affine2d {
    let mut out = base;
    if tx[0].abs() > 1.0e-6 || tx[1].abs() > 1.0e-6 {
        out = out.pre_concat(Affine2d::translate(tx[0], tx[1]));
    }
    if let Some((pivot, deg)) = rot
        && deg.abs() > 1.0e-5
    {
        out = out.pre_concat(Affine2d::rotate_around_deg(deg, pivot[0], pivot[1]));
    }
    if let Some((pivot, sv)) = scale
        && ((sv[0] - 1.0).abs() > 1.0e-5 || (sv[1] - 1.0).abs() > 1.0e-5)
    {
        out = out.pre_concat(Affine2d::scale_around(sv[0], sv[1], pivot[0], pivot[1]));
    }
    out
}

fn apply_tracks_to_group(g: &mut VectorGroup, tracks: &[VectorTrack], timeline_secs: f32) {
    let Some(id) = g.id.as_deref() else {
        return;
    };
    let mut tx = [0.0_f32; 2];
    let mut rot = None;
    let mut scale = None;
    for track in tracks {
        if track.target_id != id {
            continue;
        }
        let Some(p) = track.local_progress(timeline_secs) else {
            continue;
        };
        if accumulate_anim_transform(&mut tx, &mut rot, &mut scale, &track.channel, p) {
            continue;
        }
        if let VectorTrackChannel::Opacity(keys) = &track.channel
            && let Some(op) = sample_keys(keys, p)
        {
            g.opacity = op.clamp(0.0, 1.0);
        }
    }
    g.transform = compose_anim_transform(g.transform, tx, rot, scale);
}

fn apply_tracks_to_shape(s: &mut VectorShape, tracks: &[VectorTrack], timeline_secs: f32) {
    let Some(id) = s.id.as_deref() else {
        return;
    };
    let mut tx = [0.0_f32; 2];
    let mut rot = None;
    let mut scale = None;
    let mut trim: StrokeTrim = s.trim;
    for track in tracks {
        if track.target_id != id {
            continue;
        }
        let Some(p) = track.local_progress(timeline_secs) else {
            continue;
        };
        if accumulate_anim_transform(&mut tx, &mut rot, &mut scale, &track.channel, p) {
            continue;
        }
        match &track.channel {
            VectorTrackChannel::Opacity(keys) => {
                if let Some(v) = sample_keys(keys, p) {
                    s.opacity = v.clamp(0.0, 1.0);
                }
            }
            VectorTrackChannel::FillOpacity(keys) => {
                if let Some(v) = sample_keys(keys, p) {
                    s.fill_opacity = v.clamp(0.0, 1.0);
                }
            }
            VectorTrackChannel::StrokeOpacity(keys) => {
                if let (Some(st), Some(v)) = (&mut s.stroke, sample_keys(keys, p)) {
                    st.opacity = v.clamp(0.0, 1.0);
                }
            }
            VectorTrackChannel::StrokeWidth(keys) => {
                if let (Some(st), Some(v)) = (&mut s.stroke, sample_keys(keys, p)) {
                    st.width = v.max(0.0);
                }
            }
            VectorTrackChannel::DashOffset(keys) => {
                if let (Some(st), Some(v)) = (&mut s.stroke, sample_keys(keys, p)) {
                    st.dash_offset = v;
                }
            }
            VectorTrackChannel::TrimStart(keys) => {
                if let Some(v) = sample_keys(keys, p) {
                    trim.start = v.clamp(0.0, 1.0);
                }
            }
            VectorTrackChannel::TrimEnd(keys) => {
                if let Some(v) = sample_keys(keys, p) {
                    trim.end = v.clamp(0.0, 1.0);
                }
            }
            VectorTrackChannel::TrimOffset(keys) => {
                if let Some(v) = sample_keys(keys, p) {
                    trim.offset = v;
                }
            }
            VectorTrackChannel::FillColor(keys) => {
                if let Some(c) = sample_keys(keys, p) {
                    s.fill = VectorPaint::Color(VectorColor::Rgba(c));
                }
            }
            VectorTrackChannel::StrokeColor(keys) => {
                if let (Some(st), Some(c)) = (&mut s.stroke, sample_keys(keys, p)) {
                    st.paint = VectorPaint::Color(VectorColor::Rgba(c));
                }
            }
            VectorTrackChannel::MorphPath(keys) => {
                sample_morph_into(keys, p, &mut s.path);
            }
            VectorTrackChannel::Translate(_)
            | VectorTrackChannel::Scale { .. }
            | VectorTrackChannel::Rotate { .. } => {}
        }
    }
    s.trim = trim;
    s.transform = compose_anim_transform(s.transform, tx, rot, scale);
}

fn sample_morph_into(keys: &[VectorKeyframe<VectorPath>], p: f32, out: &mut VectorPath) {
    let Some(first) = keys.first() else {
        return;
    };
    if keys.len() == 1 || p <= first.offset {
        out.0.clear();
        out.0.extend_from_slice(&first.value.0);
        return;
    }
    for pair in keys.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        if p <= b.offset {
            let span = b.offset - a.offset;
            if span <= 1.0e-6 {
                out.0.clear();
                out.0.extend_from_slice(&b.value.0);
                return;
            }
            let local_t = ((p - a.offset) / span).clamp(0.0, 1.0);
            let eased = a.ease.eval(local_t).clamp(0.0, 1.0);
            a.value.lerp_morph_into(&b.value, eased, out);
            return;
        }
    }
    if let Some(last) = keys.last() {
        out.0.clear();
        out.0.extend_from_slice(&last.value.0);
    }
}

trait KeyframeInterpolate: Clone {
    fn interp(&self, other: &Self, t: f32) -> Self;
}

impl KeyframeInterpolate for f32 {
    #[inline]
    fn interp(&self, other: &Self, t: f32) -> Self {
        *self + (*other - *self) * t
    }
}

impl KeyframeInterpolate for [f32; 2] {
    #[inline]
    fn interp(&self, other: &Self, t: f32) -> Self {
        [
            self[0] + (other[0] - self[0]) * t,
            self[1] + (other[1] - self[1]) * t,
        ]
    }
}

impl KeyframeInterpolate for RgbaColor {
    #[inline]
    fn interp(&self, other: &Self, t: f32) -> Self {
        self.to_oklab()
            .lerp(other.to_oklab(), t.clamp(0.0, 1.0))
            .to_rgba()
    }
}

impl KeyframeInterpolate for VectorPath {
    #[inline]
    fn interp(&self, other: &Self, t: f32) -> Self {
        self.lerp_morph(other, t)
    }
}

fn sample_keys<T: KeyframeInterpolate>(keys: &[VectorKeyframe<T>], p: f32) -> Option<T> {
    let first = keys.first()?;
    if keys.len() == 1 || p <= first.offset {
        return Some(first.value.clone());
    }
    for pair in keys.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        if p <= b.offset {
            let span = b.offset - a.offset;
            if span <= 1.0e-6 {
                return Some(b.value.clone());
            }
            let local_t = ((p - a.offset) / span).clamp(0.0, 1.0);
            let eased = a.ease.eval(local_t).clamp(-0.5, 1.5);
            return Some(a.value.interp(&b.value, eased));
        }
    }
    keys.last().map(|k| k.value.clone())
}
