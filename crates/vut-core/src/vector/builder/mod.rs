//! Concise fluent [`AnimatedVectorBuilder`] for authoring crisp SVG + animated vectors in code.

use super::{
    AnimatedVector, StrokeTrim, SvgError, TrackRepeat, VectorColor, VectorDocument, VectorGroup,
    VectorLineCap, VectorLineJoin, VectorPaint, VectorPath, VectorPlayback, VectorShape,
    VectorStroke, VectorTrack,
};
use crate::{color::RgbaColor, motion::EaseCurve};

/// Fluent, zero-ceremony builder constructing a [`VectorDocument`] and its [`VectorTrack`]s.
///
/// # Example
/// ```
/// use vut_core::{AnimatedVector, EaseCurve};
///
/// let icon = AnimatedVector::builder(24.0, 24.0)
///     .title("Confirm")
///     .once(0.32)
///     .circle_stroke("ring", [12.0, 12.0], 9.0, 2.0)
///     .svg_stroke("tick", "M7.5 12.2L10.6 15.3L16.5 9.1", 2.2)
///     .draw("ring", 0.0, 0.22, EaseCurve::CubicOut)
///     .draw("tick", 0.14, 0.18, EaseCurve::CubicOut)
///     .build();
/// assert_eq!(icon.tracks.len(), 2);
/// ```
#[derive(Debug, Clone)]
pub struct AnimatedVectorBuilder {
    anim: AnimatedVector,
}

impl AnimatedVectorBuilder {
    /// Starts a builder with `viewBox = 0 0 width height` and default `Once(0.3 s)` playback.
    #[must_use]
    pub const fn new(width: f32, height: f32) -> Self {
        Self {
            anim: AnimatedVector::new(VectorDocument::new(width, height), 0.3),
        }
    }

    /// Sets accessible `<title>` metadata.
    #[must_use]
    pub fn title(mut self, title: impl Into<alloc::string::String>) -> Self {
        self.anim.document.title = Some(title.into());
        self
    }

    /// Configures one-shot playback of `duration_secs`.
    #[must_use]
    pub const fn once(mut self, duration_secs: f32) -> Self {
        self.anim.playback = VectorPlayback::Once;
        self.anim.duration_secs = duration_secs.max(0.001);
        self
    }

    /// Configures seamless looping playback of `duration_secs`.
    #[must_use]
    pub const fn looping(mut self, duration_secs: f32) -> Self {
        self.anim.playback = VectorPlayback::Loop;
        self.anim.duration_secs = duration_secs.max(0.001);
        self
    }

    /// Configures ping-pong alternating playback of `duration_secs` per leg.
    #[must_use]
    pub const fn ping_pong(mut self, duration_secs: f32) -> Self {
        self.anim.playback = VectorPlayback::PingPong;
        self.anim.duration_secs = duration_secs.max(0.001);
        self
    }

    /// Configures externally scrubbed playback (`bind_toggle`, `bind_progress`, or `play_on_hover`).
    #[must_use]
    pub const fn controlled(mut self, scrub_duration_secs: f32) -> Self {
        self.anim.playback = VectorPlayback::Controlled;
        self.anim.duration_secs = scrub_duration_secs.max(0.001);
        self
    }

    /// Appends a prebuilt [`VectorShape`].
    #[must_use]
    pub fn shape(mut self, shape: VectorShape) -> Self {
        self.anim.document = self.anim.document.push_shape(shape);
        self
    }

    /// Appends a prebuilt [`VectorGroup`].
    #[must_use]
    pub fn group(mut self, group: VectorGroup) -> Self {
        self.anim.document = self.anim.document.push_group(group);
        self
    }

    /// Appends a rounded `currentColor` stroked circle with `id`.
    #[must_use]
    pub fn circle_stroke(self, id: &str, center: [f32; 2], radius: f32, stroke_width: f32) -> Self {
        let shape = VectorShape::stroked(
            VectorPath::circle(center[0], center[1], radius),
            default_round_stroke(stroke_width, 1.0),
        )
        .with_id(id);
        self.shape(shape)
    }

    /// Fallibly appends a rounded `currentColor` stroked SVG `d` path with `id`.
    ///
    /// # Errors
    /// Returns [`SvgError`] if `d` is not valid SVG path syntax.
    pub fn try_svg_stroke(self, id: &str, d: &str, stroke_width: f32) -> Result<Self, SvgError> {
        let path = VectorPath::from_svg_d(d)?;
        Ok(self
            .shape(VectorShape::stroked(path, default_round_stroke(stroke_width, 1.0)).with_id(id)))
    }

    /// Appends a rounded `currentColor` stroked SVG `d` path with `id`.
    #[must_use]
    pub fn svg_stroke(mut self, id: &str, d: &str, stroke_width: f32) -> Self {
        match VectorPath::from_svg_d(d) {
            Ok(path) => {
                self = self.shape(
                    VectorShape::stroked(path, default_round_stroke(stroke_width, 1.0)).with_id(id),
                );
            }
            Err(err) => {
                debug_assert!(false, "invalid SVG path in svg_stroke({id:?}): {err}");
            }
        }
        self
    }

    /// Fallibly appends a `currentColor` filled SVG `d` path with `id`.
    ///
    /// # Errors
    /// Returns [`SvgError`] if `d` is not valid SVG path syntax.
    pub fn try_svg_fill(self, id: &str, d: &str) -> Result<Self, SvgError> {
        let path = VectorPath::from_svg_d(d)?;
        Ok(self.shape(VectorShape::filled(path, VectorPaint::current_color()).with_id(id)))
    }

    /// Appends a `currentColor` filled SVG `d` path with `id`.
    #[must_use]
    pub fn svg_fill(mut self, id: &str, d: &str) -> Self {
        match VectorPath::from_svg_d(d) {
            Ok(path) => {
                self =
                    self.shape(VectorShape::filled(path, VectorPaint::current_color()).with_id(id));
            }
            Err(err) => {
                debug_assert!(false, "invalid SVG path in svg_fill({id:?}): {err}");
            }
        }
        self
    }

    /// Animates `target_id`'s stroke drawing from `0.0` to `1.0` over `[delay_secs .. delay + dur]`.
    #[must_use]
    pub fn draw(
        mut self,
        target_id: &str,
        delay_secs: f32,
        dur_secs: f32,
        ease: EaseCurve,
    ) -> Self {
        set_initial_empty_trim(&mut self.anim.document.nodes, target_id);
        self.anim = self
            .anim
            .with_track(VectorTrack::draw_stroke(target_id, dur_secs, ease).with_delay(delay_secs));
        self
    }

    /// Rotates `target_id` around viewBox center from `from_deg` to `to_deg`.
    #[must_use]
    pub fn spin(mut self, target_id: &str, from_deg: f32, to_deg: f32, ease: EaseCurve) -> Self {
        let vb = self.anim.document.view_box;
        let pivot = [vb.min_x + vb.width * 0.5, vb.min_y + vb.height * 0.5];
        let repeat = if matches!(self.anim.playback, VectorPlayback::Loop) {
            TrackRepeat::Indefinite
        } else {
            TrackRepeat::Once
        };
        let dur = self.anim.duration_secs;
        self.anim = self.anim.with_track(
            VectorTrack::rotate_around(target_id, pivot, from_deg, to_deg, dur, ease)
                .with_repeat(repeat),
        );
        self
    }

    /// Translates `target_id` from `from` to `to` in viewBox units.
    #[must_use]
    pub fn slide(mut self, target_id: &str, from: [f32; 2], to: [f32; 2], ease: EaseCurve) -> Self {
        let dur = self.anim.duration_secs;
        self.anim = self
            .anim
            .with_track(VectorTrack::translate(target_id, from, to, dur, ease));
        self
    }

    /// Scales `target_id` around `pivot` from `from` to `to`.
    #[must_use]
    pub fn scale(
        mut self,
        target_id: &str,
        pivot: [f32; 2],
        from: [f32; 2],
        to: [f32; 2],
        ease: EaseCurve,
    ) -> Self {
        let dur = self.anim.duration_secs;
        self.anim = self.anim.with_track(VectorTrack::scale_around(
            target_id, pivot, from, to, dur, ease,
        ));
        self
    }

    /// Fades `target_id` opacity from `from` to `to`.
    #[must_use]
    pub fn fade(mut self, target_id: &str, from: f32, to: f32, ease: EaseCurve) -> Self {
        let dur = self.anim.duration_secs;
        self.anim = self
            .anim
            .with_track(VectorTrack::fade(target_id, from, to, dur, ease));
        self
    }

    /// Fallibly morphs `target_id` smoothly between SVG path `from_d` and `to_d`.
    ///
    /// # Errors
    /// Returns [`SvgError`] if either `from_d` or `to_d` is not valid SVG path syntax.
    pub fn try_morph(
        mut self,
        target_id: &str,
        from_d: &str,
        to_d: &str,
        ease: EaseCurve,
    ) -> Result<Self, SvgError> {
        let a = VectorPath::from_svg_d(from_d)?;
        let b = VectorPath::from_svg_d(to_d)?;
        let dur = self.anim.duration_secs;
        self.anim = self
            .anim
            .with_track(VectorTrack::morph_path(target_id, a, b, dur, ease));
        Ok(self)
    }

    /// Morphs `target_id` smoothly between SVG path `from_d` and `to_d`.
    #[must_use]
    pub fn morph(mut self, target_id: &str, from_d: &str, to_d: &str, ease: EaseCurve) -> Self {
        match (VectorPath::from_svg_d(from_d), VectorPath::from_svg_d(to_d)) {
            (Ok(a), Ok(b)) => {
                let dur = self.anim.duration_secs;
                self.anim = self
                    .anim
                    .with_track(VectorTrack::morph_path(target_id, a, b, dur, ease));
            }
            (Err(err), _) | (_, Err(err)) => {
                debug_assert!(false, "invalid SVG path in morph({target_id:?}): {err}");
            }
        }
        self
    }

    /// Transitions `target_id`'s fill color in perceptual `OKLab` space.
    #[must_use]
    pub fn fill_color(
        mut self,
        target_id: &str,
        from: RgbaColor,
        to: RgbaColor,
        ease: EaseCurve,
    ) -> Self {
        let dur = self.anim.duration_secs;
        self.anim = self
            .anim
            .with_track(VectorTrack::fill_color(target_id, from, to, dur, ease));
        self
    }

    /// Appends a custom [`VectorTrack`].
    #[must_use]
    pub fn track(mut self, track: VectorTrack) -> Self {
        self.anim = self.anim.with_track(track);
        self
    }

    /// Finalizes the [`AnimatedVector`].
    #[must_use]
    pub fn build(self) -> AnimatedVector {
        self.anim
    }
}

fn default_round_stroke(width: f32, alpha: f32) -> VectorStroke {
    VectorStroke {
        paint: VectorPaint::Color(VectorColor::CurrentColor { alpha }),
        width,
        cap: VectorLineCap::Round,
        join: VectorLineJoin::Round,
        ..VectorStroke::default()
    }
}

fn set_initial_empty_trim(nodes: &mut [super::VectorNode], target_id: &str) {
    for n in nodes {
        match n {
            super::VectorNode::Group(g) => set_initial_empty_trim(&mut g.children, target_id),
            super::VectorNode::Shape(s) => {
                if s.id.as_deref() == Some(target_id) {
                    s.trim = StrokeTrim {
                        start: 0.0,
                        end: 0.0,
                        offset: 0.0,
                    };
                }
            }
        }
    }
}
