//! Pure `#![no_std]` + `alloc` scalable vector graphics (SVG) and animated vector scene graph.
//!
//! Built on Linebender's [`kurbo`], [`svgtypes`], and [`roxmltree`] crates with zero OS or GPU
//! dependencies, providing:
//! - [`VectorDocument`]: W3C SVG parsing (`<path>`, `<rect>`, `<circle>`, `<ellipse>`, `<line>`,
//!   `<polyline>`, `<polygon>`, `<g>`, `<defs>`, `<use>`, `<clipPath>`, `<style>`,
//!   `<linearGradient>`, `<radialGradient>`, `currentColor`, dash patterns, and `<title>`/`<desc>`
//!   accessibility metadata) plus programmatic builder and W3C SVG serialization.
//! - [`AnimatedVector`]: keyframed vector animations parsed from W3C SMIL (`<animate>`,
//!   `<animateTransform>`), Bodymovin/Lottie JSON (`from_lottie_json` with `feature = "json"`), or
//!   declarative Rust builders — with exact [`kurbo`] arc-length [`StrokeTrim`], cubic-normalized
//!   Bezier [`VectorPath::lerp_morph`], perceptual `OKLab` color interpolation, and native
//!   [`MotionPolicy`](crate::MotionPolicy) compliance.
//! - [`icons`] and [`animations`]: clean, brand-free UI/HUD SVG icons and restrained vector motion presets.

pub mod animate;
pub mod builder;
#[cfg(feature = "json")]
pub mod lottie;
pub mod parse;
pub mod path;
pub mod presets;

use alloc::{boxed::Box, string::String, vec, vec::Vec};
use core::fmt;

pub use animate::{
    AnimatedVector, GpuVectorLayerSample, TrackRepeat, VectorKeyframe, VectorPlayback, VectorTrack,
    VectorTrackChannel,
};
pub use builder::AnimatedVectorBuilder;
use kurbo::{Affine, Point, Vec2 as KVec2};
pub use path::{StrokeTrim, VectorPath, VectorPathEl};
pub use presets::{animations, icons};
use serde::{Deserialize, Serialize};

use crate::color::RgbaColor;

/// Minimum non-degenerate viewBox dimension.
const MIN_VIEWBOX_DIM: f32 = 1.0e-4;
/// Default SVG miter limit per W3C SVG 1.1 section 11.4.
pub const DEFAULT_MITER_LIMIT: f32 = 4.0;
/// Maximum raw SVG or Lottie input byte size accepted by parsers (`4 MiB`).
pub const MAX_SVG_INPUT_BYTES: usize = 4 * 1024 * 1024;
/// FNV-1a 64-bit offset basis for deterministic cross-platform content hashing.
const FNV64_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
/// FNV-1a 64-bit prime multiplier.
const FNV64_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Strongly-typed error returned by SVG and animated-vector parsers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SvgError {
    /// Input document was empty or whitespace-only.
    EmptyInput,
    /// Input exceeded [`MAX_SVG_INPUT_BYTES`].
    InputTooLarge {
        /// Actual byte count supplied.
        len: usize,
        /// Configured hard byte limit.
        max: usize,
    },
    /// Malformed XML in an SVG document.
    InvalidXml(String),
    /// Root element was not `<svg>`.
    MissingSvgRoot,
    /// Invalid or non-positive `viewBox` / viewport dimensions.
    InvalidViewBox,
    /// Invalid SVG `<path d="...">` command stream.
    InvalidPath(String),
    /// Element or `<use>` recursion exceeded the nesting cap.
    NestingTooDeep,
    /// Malformed or unsupported Lottie JSON document.
    InvalidLottie(String),
}

impl fmt::Display for SvgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyInput => f.write_str("empty vector input"),
            Self::InputTooLarge { len, max } => {
                write!(f, "vector input of {len} bytes exceeds {max} byte limit")
            }
            Self::InvalidXml(msg) => write!(f, "invalid SVG XML: {msg}"),
            Self::MissingSvgRoot => f.write_str("document root is not <svg>"),
            Self::InvalidViewBox => f.write_str("SVG viewBox must have finite positive size"),
            Self::InvalidPath(msg) => write!(f, "invalid SVG path data: {msg}"),
            Self::NestingTooDeep => f.write_str("SVG element nesting limit exceeded"),
            Self::InvalidLottie(msg) => write!(f, "invalid Lottie animation JSON: {msg}"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for SvgError {}

/// Aspect-ratio fitting mode mapping a [`ViewBox`] into a destination UI rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SvgFitMode {
    /// Uniformly scales to fit completely inside the target box, centered (`xMidYMid meet`).
    #[default]
    Contain,
    /// Uniformly scales to cover the entire target box, centered (`xMidYMid slice`).
    Cover,
    /// Non-uniformly stretches X and Y to match the target box exactly (`preserveAspectRatio="none"`).
    Fill,
    /// Behaves like [`Self::Contain`] when larger than the target box, never upscaling past `1:1`.
    ScaleDown,
}

/// 2D SVG coordinate viewport (`min_x`, `min_y`, `width`, `height`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewBox {
    /// Minimum X coordinate in user units.
    pub min_x: f32,
    /// Minimum Y coordinate in user units.
    pub min_y: f32,
    /// Positive viewport width in user units.
    pub width: f32,
    /// Positive viewport height in user units.
    pub height: f32,
}

impl Default for ViewBox {
    fn default() -> Self {
        Self::from_size(24.0, 24.0)
    }
}

impl ViewBox {
    /// Creates a new `ViewBox` validating finite positive dimensions.
    #[must_use]
    pub const fn new(min_x: f32, min_y: f32, width: f32, height: f32) -> Option<Self> {
        if min_x.is_finite()
            && min_y.is_finite()
            && width.is_finite()
            && height.is_finite()
            && width > MIN_VIEWBOX_DIM
            && height > MIN_VIEWBOX_DIM
        {
            Some(Self {
                min_x,
                min_y,
                width,
                height,
            })
        } else {
            None
        }
    }

    /// Creates a `(0, 0, width, height)` viewBox, clamping non-positive sizes safely.
    #[must_use]
    pub const fn from_size(width: f32, height: f32) -> Self {
        let w = if width.is_finite() && width > MIN_VIEWBOX_DIM {
            width
        } else {
            24.0
        };
        let h = if height.is_finite() && height > MIN_VIEWBOX_DIM {
            height
        } else {
            24.0
        };
        Self {
            min_x: 0.0,
            min_y: 0.0,
            width: w,
            height: h,
        }
    }

    /// Aspect ratio `width / height`.
    #[must_use]
    pub fn aspect_ratio(self) -> f32 {
        self.width / self.height.max(MIN_VIEWBOX_DIM)
    }

    /// Computes the 2D affine transform mapping `self` into `(0, 0, target_w, target_h)`.
    #[must_use]
    pub fn fit_transform(self, target_w: f32, target_h: f32, mode: SvgFitMode) -> Affine2d {
        if !target_w.is_finite() || !target_h.is_finite() || target_w <= 0.0 || target_h <= 0.0 {
            return Affine2d::IDENTITY;
        }
        let vw = f64::from(self.width.max(MIN_VIEWBOX_DIM));
        let vh = f64::from(self.height.max(MIN_VIEWBOX_DIM));
        let tw = f64::from(target_w);
        let th = f64::from(target_h);
        let (sx, sy) = match mode {
            SvgFitMode::Contain => {
                let s = (tw / vw).min(th / vh);
                (s, s)
            }
            SvgFitMode::Cover => {
                let s = (tw / vw).max(th / vh);
                (s, s)
            }
            SvgFitMode::Fill => (tw / vw, th / vh),
            SvgFitMode::ScaleDown => {
                let s = (tw / vw).min(th / vh).min(1.0);
                (s, s)
            }
        };
        let tx = (tw - vw * sx) * 0.5 - f64::from(self.min_x) * sx;
        let ty = (th - vh * sy) * 0.5 - f64::from(self.min_y) * sy;
        Affine2d([sx, 0.0, 0.0, sy, tx, ty])
    }
}

/// Serializable 2D affine matrix `[a, b, c, d, e, f]` matching SVG `matrix(a b c d e f)`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Affine2d(pub [f64; 6]);

impl Default for Affine2d {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine2d {
    /// Identity 2D affine transform.
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// Returns `true` when equal to [`Self::IDENTITY`] within floating-point epsilon.
    #[must_use]
    pub fn is_identity(self) -> bool {
        let [a, b, c, d, e, f] = self.0;
        (a - 1.0).abs() <= 1.0e-6
            && b.abs() <= 1.0e-6
            && c.abs() <= 1.0e-6
            && (d - 1.0).abs() <= 1.0e-6
            && e.abs() <= 1.0e-6
            && f.abs() <= 1.0e-6
    }

    /// Converts to [`kurbo::Affine`].
    #[must_use]
    pub const fn to_kurbo(self) -> Affine {
        Affine::new(self.0)
    }

    /// Wraps a [`kurbo::Affine`], sanitizing non-finite matrices to [`Self::IDENTITY`].
    #[must_use]
    pub fn from_kurbo(a: Affine) -> Self {
        let c = a.as_coeffs();
        if c.iter().all(|v| v.is_finite()) {
            Self(c)
        } else {
            Self::IDENTITY
        }
    }

    /// Pure translation `(tx, ty)`.
    #[must_use]
    pub fn translate(tx: f32, ty: f32) -> Self {
        Self::from_kurbo(Affine::translate(KVec2::new(f64::from(tx), f64::from(ty))))
    }

    /// Non-uniform scale `(sx, sy)` around the origin.
    #[must_use]
    pub fn scale(sx: f32, sy: f32) -> Self {
        Self::from_kurbo(Affine::scale_non_uniform(f64::from(sx), f64::from(sy)))
    }

    /// Non-uniform scale `(sx, sy)` around pivot `(cx, cy)`.
    #[must_use]
    pub fn scale_around(sx: f32, sy: f32, cx: f32, cy: f32) -> Self {
        let p = KVec2::new(f64::from(cx), f64::from(cy));
        Self::from_kurbo(
            Affine::translate(p)
                * Affine::scale_non_uniform(f64::from(sx), f64::from(sy))
                * Affine::translate(-p),
        )
    }

    /// Clockwise SVG rotation by `deg` degrees around `(cx, cy)`.
    #[must_use]
    pub fn rotate_around_deg(deg: f32, cx: f32, cy: f32) -> Self {
        let rad = f64::from(deg).to_radians();
        Self::from_kurbo(Affine::rotate_about(
            rad,
            Point::new(f64::from(cx), f64::from(cy)),
        ))
    }

    /// Horizontal skew by `deg` degrees.
    #[must_use]
    pub fn skew_x_deg(deg: f32) -> Self {
        let tan = libm::tan(f64::from(deg).to_radians());
        Self::from_kurbo(Affine::skew(tan, 0.0))
    }

    /// Vertical skew by `deg` degrees.
    #[must_use]
    pub fn skew_y_deg(deg: f32) -> Self {
        let tan = libm::tan(f64::from(deg).to_radians());
        Self::from_kurbo(Affine::skew(0.0, tan))
    }

    /// Returns `self * rhs` (applies `rhs` in local space, then `self` in parent space).
    #[must_use]
    pub fn pre_concat(self, rhs: Self) -> Self {
        Self::from_kurbo(self.to_kurbo() * rhs.to_kurbo())
    }
}

/// Polygon interior winding rule (`fill-rule` / `clip-rule`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum VectorFillRule {
    /// Non-zero winding rule (SVG default).
    #[default]
    NonZero,
    /// Even-odd alternating rule.
    EvenOdd,
}

/// Stroke endpoint cap style (`stroke-linecap`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum VectorLineCap {
    /// Flat cap flush at path endpoint (SVG default).
    #[default]
    Butt,
    /// Semicircular cap extending by half the stroke width.
    Round,
    /// Square cap extending by half the stroke width.
    Square,
}

/// Stroke vertex join style (`stroke-linejoin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum VectorLineJoin {
    /// Sharp miter join clamped by `miter_limit` (SVG default).
    #[default]
    Miter,
    /// Circular arc join.
    Round,
    /// Beveled flat corner join.
    Bevel,
}

/// Gradient out-of-range spread method (`spreadMethod`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum GradientSpread {
    /// Clamps terminal stop colors (`pad`).
    #[default]
    Pad,
    /// Mirrors gradient alternately (`reflect`).
    Reflect,
    /// Tiles gradient periodically (`repeat`).
    Repeat,
}

/// Gradient coordinate space (`gradientUnits`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum GradientUnits {
    /// Normalized `0.0..=1.0` shape bounding box (`objectBoundingBox`, SVG default).
    #[default]
    ObjectBoundingBox,
    /// Document user-space coordinates (`userSpaceOnUse`).
    UserSpaceOnUse,
}

/// Theme-reactive vector color supporting CSS `currentColor`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum VectorColor {
    /// Explicit sRGBA color.
    Rgba(RgbaColor),
    /// Inherits the active theme ink / widget `currentColor` multiplied by `alpha` (`0.0..=1.0`).
    CurrentColor {
        /// Opacity multiplier applied to the resolved `currentColor`.
        alpha: f32,
    },
}

impl VectorColor {
    /// Resolves this color against the caller's live theme `current_color`.
    #[must_use]
    pub fn resolve(self, current_color: RgbaColor) -> RgbaColor {
        match self {
            Self::Rgba(c) => c,
            Self::CurrentColor { alpha } => RgbaColor::new(
                current_color.r,
                current_color.g,
                current_color.b,
                (current_color.a * alpha).clamp(0.0, 1.0),
            ),
        }
    }
}

/// Single color stop in a linear or radial gradient.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    /// Normalized stop position (`0.0..=1.0`).
    pub offset: f32,
    /// Stop color (supports `currentColor` and `stop-opacity`).
    pub color: VectorColor,
}

/// Two-point linear gradient paint (`<linearGradient>`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinearGradientPaint {
    /// Start X coordinate.
    pub x1: f32,
    /// Start Y coordinate.
    pub y1: f32,
    /// End X coordinate.
    pub x2: f32,
    /// End Y coordinate.
    pub y2: f32,
    /// Coordinate space (`objectBoundingBox` vs `userSpaceOnUse`).
    pub units: GradientUnits,
    /// Out-of-bounds spread method.
    pub spread: GradientSpread,
    /// Optional `gradientTransform`.
    pub transform: Affine2d,
    /// Ordered color stops (`0.0..=1.0`).
    pub stops: Vec<GradientStop>,
}

/// Radial gradient paint (`<radialGradient>`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RadialGradientPaint {
    /// Outer circle center X.
    pub cx: f32,
    /// Outer circle center Y.
    pub cy: f32,
    /// Outer circle radius.
    pub r: f32,
    /// Focal point X.
    pub fx: f32,
    /// Focal point Y.
    pub fy: f32,
    /// Coordinate space (`objectBoundingBox` vs `userSpaceOnUse`).
    pub units: GradientUnits,
    /// Out-of-bounds spread method.
    pub spread: GradientSpread,
    /// Optional `gradientTransform`.
    pub transform: Affine2d,
    /// Ordered color stops (`0.0..=1.0`).
    pub stops: Vec<GradientStop>,
}

/// Fill or stroke paint server.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum VectorPaint {
    /// Unpainted (`fill="none"` / `stroke="none"`).
    #[default]
    None,
    /// Solid sRGBA or theme-bound `currentColor`.
    Color(VectorColor),
    /// Multi-stop linear gradient (boxed to keep `VectorPaint` a lean 20 bytes).
    LinearGradient(Box<LinearGradientPaint>),
    /// Multi-stop radial gradient (boxed to keep `VectorPaint` a lean 20 bytes).
    RadialGradient(Box<RadialGradientPaint>),
}

impl VectorPaint {
    /// Convenience constructor for a solid [`RgbaColor`].
    #[must_use]
    pub const fn solid(color: RgbaColor) -> Self {
        Self::Color(VectorColor::Rgba(color))
    }

    /// Convenience constructor for CSS `currentColor` with full opacity.
    #[must_use]
    pub const fn current_color() -> Self {
        Self::Color(VectorColor::CurrentColor { alpha: 1.0 })
    }

    /// Returns `true` when this paint contains [`VectorColor::CurrentColor`].
    #[must_use]
    pub fn uses_current_color(&self) -> bool {
        match self {
            Self::None => false,
            Self::Color(c) => matches!(c, VectorColor::CurrentColor { .. }),
            Self::LinearGradient(g) => g
                .stops
                .iter()
                .any(|s| matches!(s.color, VectorColor::CurrentColor { .. })),
            Self::RadialGradient(g) => g
                .stops
                .iter()
                .any(|s| matches!(s.color, VectorColor::CurrentColor { .. })),
        }
    }
}

/// Complete stroke styling specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VectorStroke {
    /// Stroke paint (`currentColor`, solid, or gradient).
    pub paint: VectorPaint,
    /// Stroke width in user-space units.
    pub width: f32,
    /// Endpoint cap style.
    pub cap: VectorLineCap,
    /// Corner join style.
    pub join: VectorLineJoin,
    /// Miter limit ratio (`>= 1.0`).
    pub miter_limit: f32,
    /// Optional alternating dash/gap array (`stroke-dasharray`).
    pub dash_array: Vec<f32>,
    /// Phase shift along `dash_array` (`stroke-dashoffset`).
    pub dash_offset: f32,
    /// Stroke opacity (`0.0..=1.0`).
    pub opacity: f32,
}

impl Default for VectorStroke {
    fn default() -> Self {
        Self {
            paint: VectorPaint::current_color(),
            width: 1.75,
            cap: VectorLineCap::Round,
            join: VectorLineJoin::Round,
            miter_limit: DEFAULT_MITER_LIMIT,
            dash_array: Vec::new(),
            dash_offset: 0.0,
            opacity: 1.0,
        }
    }
}

/// Drawable leaf vector shape with optional fill, stroke, stroke-trim, and local transform.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VectorShape {
    /// Optional layer/element identifier targeted by [`VectorTrack`].
    pub id: Option<String>,
    /// Geometric Bezier path in local coordinates.
    pub path: VectorPath,
    /// Fill paint (`VectorPaint::None` for stroke-only icons).
    pub fill: VectorPaint,
    /// Winding rule for interior fill testing.
    pub fill_rule: VectorFillRule,
    /// Fill opacity multiplier (`0.0..=1.0`).
    pub fill_opacity: f32,
    /// Optional stroke style.
    pub stroke: Option<VectorStroke>,
    /// Optional parametric stroke/path trim (`0.0..=1.0`).
    pub trim: StrokeTrim,
    /// Local 2D affine transform.
    pub transform: Affine2d,
    /// Element opacity (`0.0..=1.0`).
    pub opacity: f32,
}

impl VectorShape {
    /// Creates a new filled shape with default opacity and identity transform.
    #[must_use]
    pub const fn filled(path: VectorPath, fill: VectorPaint) -> Self {
        Self {
            id: None,
            path,
            fill,
            fill_rule: VectorFillRule::NonZero,
            fill_opacity: 1.0,
            stroke: None,
            trim: StrokeTrim::FULL,
            transform: Affine2d::IDENTITY,
            opacity: 1.0,
        }
    }

    /// Creates a new stroke-only shape with default opacity and identity transform.
    #[must_use]
    pub const fn stroked(path: VectorPath, stroke: VectorStroke) -> Self {
        Self {
            id: None,
            path,
            fill: VectorPaint::None,
            fill_rule: VectorFillRule::NonZero,
            fill_opacity: 1.0,
            stroke: Some(stroke),
            trim: StrokeTrim::FULL,
            transform: Affine2d::IDENTITY,
            opacity: 1.0,
        }
    }

    /// Assigns an `id` so animation tracks can address this shape.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Attaches a stroke specification alongside the existing fill.
    #[must_use]
    pub fn with_stroke(mut self, stroke: VectorStroke) -> Self {
        self.stroke = Some(stroke);
        self
    }

    /// Sets parametric stroke trimming.
    #[must_use]
    pub const fn with_trim(mut self, trim: StrokeTrim) -> Self {
        self.trim = trim;
        self
    }

    /// Sets local transform.
    #[must_use]
    pub const fn with_transform(mut self, transform: Affine2d) -> Self {
        self.transform = transform;
        self
    }

    /// Sets element opacity (`0.0..=1.0`).
    #[must_use]
    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }
}

/// Hierarchical vector layer group (`<g>`) with shared transform, opacity, and optional clip path.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct VectorGroup {
    /// Optional layer/group identifier targeted by [`VectorTrack`].
    pub id: Option<String>,
    /// Group affine transform inherited by all descendants.
    pub transform: Affine2d,
    /// Group opacity multiplier (`0.0..=1.0`).
    pub opacity: f32,
    /// Optional clip path in local group coordinates (`clip-path="url(#...)"`).
    pub clip_path: Option<VectorPath>,
    /// Clip-path winding rule.
    pub clip_rule: VectorFillRule,
    /// Ordered child nodes rendered back-to-front.
    pub children: Vec<VectorNode>,
}

impl VectorGroup {
    /// Creates an empty group with opacity `1.0` and identity transform.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            id: None,
            transform: Affine2d::IDENTITY,
            opacity: 1.0,
            clip_path: None,
            clip_rule: VectorFillRule::NonZero,
            children: Vec::new(),
        }
    }

    /// Assigns a targetable layer `id`.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Sets group transform.
    #[must_use]
    pub const fn with_transform(mut self, transform: Affine2d) -> Self {
        self.transform = transform;
        self
    }

    /// Sets group opacity (`0.0..=1.0`).
    #[must_use]
    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    /// Appends a child shape.
    #[must_use]
    pub fn push_shape(mut self, shape: VectorShape) -> Self {
        self.children.push(VectorNode::Shape(Box::new(shape)));
        self
    }

    /// Appends a nested child group.
    #[must_use]
    pub fn push_group(mut self, group: Self) -> Self {
        self.children.push(VectorNode::Group(group));
        self
    }
}

/// Node in a [`VectorDocument`] scene tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VectorNode {
    /// Container layer (`<g>`).
    Group(VectorGroup),
    /// Drawable vector geometry (`<path>`, `<rect>`, `<circle>`, etc.).
    Shape(Box<VectorShape>),
}

impl VectorNode {
    fn uses_current_color(&self) -> bool {
        match self {
            Self::Group(g) => g.children.iter().any(Self::uses_current_color),
            Self::Shape(s) => {
                s.fill.uses_current_color()
                    || s.stroke
                        .as_ref()
                        .is_some_and(|st| st.paint.uses_current_color())
            }
        }
    }

    fn uses_only_current_color(&self) -> bool {
        const fn is_tint_only(paint: &VectorPaint) -> bool {
            matches!(
                paint,
                VectorPaint::None | VectorPaint::Color(VectorColor::CurrentColor { .. })
            )
        }
        match self {
            Self::Group(g) => g.children.iter().all(Self::uses_only_current_color),
            Self::Shape(s) => {
                is_tint_only(&s.fill) && s.stroke.as_ref().is_none_or(|st| is_tint_only(&st.paint))
            }
        }
    }

    fn count_shapes(&self) -> usize {
        match self {
            Self::Group(g) => g.children.iter().map(Self::count_shapes).sum(),
            Self::Shape(_) => 1,
        }
    }
}

/// Complete resolution-independent 2D vector document (`#![no_std]`-safe).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct VectorDocument {
    /// Coordinate system viewport.
    pub view_box: ViewBox,
    /// Explicit intrinsic width (`px`) when specified on `<svg width="...">`.
    pub width: Option<f32>,
    /// Explicit intrinsic height (`px`) when specified on `<svg height="...">`.
    pub height: Option<f32>,
    /// Accessible title extracted from `<title>` (used automatically for `AccessKit` labels).
    pub title: Option<String>,
    /// Accessible description extracted from `<desc>`.
    pub description: Option<String>,
    /// Top-level scene nodes painted back-to-front.
    pub nodes: Vec<VectorNode>,
}

impl VectorDocument {
    /// Creates an empty vector document with a `(0, 0, width, height)` viewBox.
    #[must_use]
    pub const fn new(width: f32, height: f32) -> Self {
        Self {
            view_box: ViewBox::from_size(width, height),
            width: Some(width),
            height: Some(height),
            title: None,
            description: None,
            nodes: vec![],
        }
    }

    /// Parses a W3C SVG document string into a [`VectorDocument`].
    ///
    /// # Errors
    /// Returns [`SvgError`] when the input is empty, oversized, or invalid SVG XML.
    pub fn from_svg_str(svg: &str) -> Result<Self, SvgError> {
        parse::parse_svg_document(svg).map(|(doc, _)| doc)
    }

    /// Sets the accessible `<title>` metadata.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Returns `true` when every fill and stroke uses `currentColor` (or `none`).
    ///
    /// Monochrome documents can be rasterized once in pure opaque white and tinted at zero CPU cost
    /// on the GPU across arbitrary theme switches, blends, and color animations.
    #[must_use]
    pub fn uses_only_current_color(&self) -> bool {
        !self.nodes.is_empty() && self.nodes.iter().all(VectorNode::uses_only_current_color)
    }

    /// Appends a top-level [`VectorShape`].
    #[must_use]
    pub fn push_shape(mut self, shape: VectorShape) -> Self {
        self.nodes.push(VectorNode::Shape(Box::new(shape)));
        self
    }

    /// Appends a top-level [`VectorGroup`].
    #[must_use]
    pub fn push_group(mut self, group: VectorGroup) -> Self {
        self.nodes.push(VectorNode::Group(group));
        self
    }

    /// Intrinsic logical size `(width, height)`, falling back cleanly to `view_box`.
    #[must_use]
    pub fn intrinsic_size(&self) -> [f32; 2] {
        [
            self.width
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(self.view_box.width),
            self.height
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(self.view_box.height),
        ]
    }

    /// Total number of drawable leaf [`VectorShape`] nodes across the document tree.
    #[must_use]
    pub fn shape_count(&self) -> usize {
        self.nodes.iter().map(VectorNode::count_shapes).sum()
    }

    /// Returns `true` when any fill, stroke, or gradient stop uses CSS `currentColor`.
    #[must_use]
    pub fn uses_current_color(&self) -> bool {
        self.nodes.iter().any(VectorNode::uses_current_color)
    }

    /// Deterministic 64-bit FNV-1a hash of a raw SVG byte stream for raster cache deduplication.
    #[must_use]
    pub fn hash_bytes(bytes: &[u8]) -> u64 {
        let mut h = FNV64_OFFSET;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(FNV64_PRIME);
        }
        h
    }

    /// Deterministic 64-bit FNV-1a content hash of the parsed vector scene graph.
    #[must_use]
    pub fn content_hash(&self) -> u64 {
        let mut h = FNV64_OFFSET;
        hash_f32(&mut h, self.view_box.min_x);
        hash_f32(&mut h, self.view_box.min_y);
        hash_f32(&mut h, self.view_box.width);
        hash_f32(&mut h, self.view_box.height);
        for node in &self.nodes {
            hash_node(&mut h, node);
        }
        h
    }

    /// Exports this [`VectorDocument`] as a self-contained standards-compliant W3C SVG 1.1 string.
    #[must_use]
    pub fn to_svg_string(&self) -> String {
        parse::serialize::serialize_svg_document(self)
    }
}

#[inline]
fn hash_u8(h: &mut u64, v: u8) {
    *h ^= u64::from(v);
    *h = h.wrapping_mul(FNV64_PRIME);
}

#[inline]
fn hash_f32(h: &mut u64, v: f32) {
    let norm = if v == 0.0 { 0.0_f32 } else { v };
    for b in norm.to_le_bytes() {
        hash_u8(h, b);
    }
}

#[inline]
fn hash_affine(h: &mut u64, a: Affine2d) {
    for c in a.0 {
        let norm = if c == 0.0 { 0.0_f64 } else { c };
        for b in norm.to_le_bytes() {
            hash_u8(h, b);
        }
    }
}

fn hash_paint(h: &mut u64, paint: &VectorPaint) {
    match paint {
        VectorPaint::None => hash_u8(h, 0),
        VectorPaint::Color(VectorColor::Rgba(c)) => {
            hash_u8(h, 1);
            hash_f32(h, c.r);
            hash_f32(h, c.g);
            hash_f32(h, c.b);
            hash_f32(h, c.a);
        }
        VectorPaint::Color(VectorColor::CurrentColor { alpha }) => {
            hash_u8(h, 2);
            hash_f32(h, *alpha);
        }
        VectorPaint::LinearGradient(g) => {
            hash_u8(h, 3);
            for v in [g.x1, g.y1, g.x2, g.y2] {
                hash_f32(h, v);
            }
            hash_affine(h, g.transform);
            for s in &g.stops {
                hash_f32(h, s.offset);
                hash_paint(h, &VectorPaint::Color(s.color));
            }
        }
        VectorPaint::RadialGradient(g) => {
            hash_u8(h, 4);
            for v in [g.cx, g.cy, g.r, g.fx, g.fy] {
                hash_f32(h, v);
            }
            hash_affine(h, g.transform);
            for s in &g.stops {
                hash_f32(h, s.offset);
                hash_paint(h, &VectorPaint::Color(s.color));
            }
        }
    }
}

fn hash_node(h: &mut u64, node: &VectorNode) {
    match node {
        VectorNode::Group(g) => {
            hash_u8(h, 10);
            hash_affine(h, g.transform);
            hash_f32(h, g.opacity);
            for child in &g.children {
                hash_node(h, child);
            }
        }
        VectorNode::Shape(s) => {
            hash_u8(h, 20);
            hash_affine(h, s.transform);
            hash_f32(h, s.opacity);
            hash_f32(h, s.fill_opacity);
            hash_f32(h, s.trim.start);
            hash_f32(h, s.trim.end);
            hash_f32(h, s.trim.offset);
            hash_paint(h, &s.fill);
            if let Some(ref st) = s.stroke {
                hash_u8(h, 21);
                hash_paint(h, &st.paint);
                hash_f32(h, st.width);
                hash_f32(h, st.dash_offset);
                hash_f32(h, st.opacity);
                for &d in &st.dash_array {
                    hash_f32(h, d);
                }
            }
            for &el in &s.path.0 {
                match el {
                    VectorPathEl::MoveTo([x, y]) => {
                        hash_u8(h, 1);
                        hash_f32(h, x);
                        hash_f32(h, y);
                    }
                    VectorPathEl::LineTo([x, y]) => {
                        hash_u8(h, 2);
                        hash_f32(h, x);
                        hash_f32(h, y);
                    }
                    VectorPathEl::QuadTo([cx, cy], [x, y]) => {
                        hash_u8(h, 3);
                        for v in [cx, cy, x, y] {
                            hash_f32(h, v);
                        }
                    }
                    VectorPathEl::CurveTo([x1, y1], [x2, y2], [x, y]) => {
                        hash_u8(h, 4);
                        for v in [x1, y1, x2, y2, x, y] {
                            hash_f32(h, v);
                        }
                    }
                    VectorPathEl::ClosePath => hash_u8(h, 5),
                }
            }
        }
    }
}
