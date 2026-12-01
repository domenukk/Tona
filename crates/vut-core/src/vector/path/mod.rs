//! 2D Bezier path representation, geometric primitives, cubic morphing, and exact arc-length trim.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use kurbo::{
    Affine, BezPath, Circle, CubicBez, Ellipse, Line, ParamCurve as _, ParamCurveArclen as _,
    PathEl, PathSeg, Point, QuadBez, Rect, RoundedRect, RoundedRectRadii, Shape as _,
};
use serde::{Deserialize, Serialize};

#[inline]
fn wrap_unit_f64(x: f64) -> f64 {
    x - libm::floor(x)
}

use super::{SvgError, parse::serialize::push_fmt};

/// Default arc-length integration tolerance in user-space units.
const ARCLEN_ACCURACY: f64 = 0.05;

/// Parametric arc-length path trim (`0.0..=1.0`) for self-drawing strokes, spinners, and rings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StrokeTrim {
    /// Normalized start fraction (`0.0..=1.0`).
    pub start: f32,
    /// Normalized end fraction (`0.0..=1.0`).
    pub end: f32,
    /// Normalized phase offset added to both `start` and `end` (wraps cleanly modulo `1.0`).
    pub offset: f32,
}

impl Default for StrokeTrim {
    fn default() -> Self {
        Self::FULL
    }
}

impl StrokeTrim {
    /// Untrimmed full path (`start = 0.0`, `end = 1.0`, `offset = 0.0`).
    pub const FULL: Self = Self {
        start: 0.0,
        end: 1.0,
        offset: 0.0,
    };

    /// Returns `true` when the entire path is visible with no trimming needed.
    #[must_use]
    pub fn is_full(self) -> bool {
        let span = (self.end - self.start).abs();
        span >= 1.0 - 1.0e-4
    }

    /// Returns `true` when the visible trim interval has zero length.
    #[must_use]
    pub fn is_empty(self) -> bool {
        !self.start.is_finite() || !self.end.is_finite() || (self.end - self.start).abs() <= 1.0e-4
    }

    /// Extracts the exact arc-length sub-path of `path` matching `(start, end, offset)`.
    #[must_use]
    pub fn apply_to_bez_path(self, path: &BezPath) -> BezPath {
        if self.is_full() {
            return path.clone();
        }
        if self.is_empty() {
            return BezPath::new();
        }
        let s0 = f64::from(self.start.clamp(0.0, 1.0));
        let e0 = f64::from(self.end.clamp(0.0, 1.0));
        let (lo, hi) = if s0 <= e0 { (s0, e0) } else { (e0, s0) };
        let span = (hi - lo).clamp(0.0, 1.0);
        if span <= 1.0e-5 {
            return BezPath::new();
        }
        let off = if self.offset.is_finite() {
            wrap_unit_f64(f64::from(self.offset))
        } else {
            0.0
        };
        let a = wrap_unit_f64(lo + off);
        let b = a + span;

        let segs: Vec<(PathSeg, f64)> = path
            .segments()
            .map(|seg| (seg, seg.arclen(ARCLEN_ACCURACY).max(0.0)))
            .collect();
        let total_len: f64 = segs.iter().map(|(_, l)| *l).sum();
        if total_len <= 1.0e-6 {
            return BezPath::new();
        }

        let mut out = BezPath::new();
        if b <= 1.0 + 1.0e-6 {
            append_arclen_range(&segs, a * total_len, b.min(1.0) * total_len, &mut out);
        } else {
            append_arclen_range(&segs, a * total_len, total_len, &mut out);
            append_arclen_range(&segs, 0.0, (b - 1.0) * total_len, &mut out);
        }
        out
    }
}

fn append_arclen_range(segs: &[(PathSeg, f64)], from_len: f64, to_len: f64, out: &mut BezPath) {
    if to_len <= from_len + 1.0e-6 {
        return;
    }
    let mut accum = 0.0_f64;
    let mut pen: Option<Point> = None;
    for &(seg, len) in segs {
        let seg_start = accum;
        let seg_end = accum + len;
        accum = seg_end;
        if len <= 1.0e-7 || seg_end <= from_len || seg_start >= to_len {
            continue;
        }
        let local_a = ((from_len - seg_start).max(0.0) / len).clamp(0.0, 1.0);
        let local_b = ((to_len - seg_start).min(len) / len).clamp(0.0, 1.0);
        if local_b <= local_a + 1.0e-6 {
            continue;
        }
        let t0 = arclen_fraction_to_t(seg, len, local_a);
        let t1 = arclen_fraction_to_t(seg, len, local_b);
        if t1 <= t0 + 1.0e-6 {
            continue;
        }
        let sub = seg.subsegment(t0..t1);
        let p0 = sub.start();
        if pen.is_none_or(|prev| prev.distance(p0) > 1.0e-3) {
            out.move_to(p0);
        }
        match sub {
            PathSeg::Line(l) => out.line_to(l.p1),
            PathSeg::Quad(q) => out.quad_to(q.p1, q.p2),
            PathSeg::Cubic(c) => out.curve_to(c.p1, c.p2, c.p3),
        }
        pen = Some(sub.end());
    }
}

fn arclen_fraction_to_t(seg: PathSeg, seg_len: f64, frac: f64) -> f64 {
    if frac <= 0.0 {
        return 0.0;
    }
    if frac >= 1.0 {
        return 1.0;
    }
    if matches!(seg, PathSeg::Line(_)) {
        return frac;
    }
    let target = frac * seg_len;
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..12 {
        let mid = f64::midpoint(lo, hi);
        let cur = seg.subsegment(0.0..mid).arclen(ARCLEN_ACCURACY);
        if cur < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    f64::midpoint(lo, hi)
}

/// Serializable 2D path command mirroring [`kurbo::PathEl`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum VectorPathEl {
    /// Starts a new subpath at `(x, y)`.
    MoveTo([f32; 2]),
    /// Straight segment to `(x, y)`.
    LineTo([f32; 2]),
    /// Quadratic Bezier segment via control `c` to endpoint `p`.
    QuadTo([f32; 2], [f32; 2]),
    /// Cubic Bezier segment via controls `c1`, `c2` to endpoint `p`.
    CurveTo([f32; 2], [f32; 2], [f32; 2]),
    /// Closes the active subpath back to its initial `MoveTo`.
    ClosePath,
}

/// 2D Bezier vector path supporting SVG `d` parsing, geometric primitives, and cubic morphing.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct VectorPath(pub Vec<VectorPathEl>);

impl VectorPath {
    /// Parses a W3C SVG `<path d="...">` string (including relative commands, smooth curves, and
    /// elliptical arcs `A`/`a` converted accurately to cubic Beziers).
    ///
    /// # Errors
    /// Returns [`SvgError::InvalidPath`] when `d` contains malformed path tokens.
    pub fn from_svg_d(d: &str) -> Result<Self, SvgError> {
        if d.trim().is_empty() {
            return Ok(Self::default());
        }
        let bez = BezPath::from_svg(d).map_err(|e| SvgError::InvalidPath(e.to_string()))?;
        Ok(Self::from_bez_path(&bez))
    }

    /// Converts from a [`kurbo::BezPath`].
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "SVG UI path coordinates fit well within f32 precision"
    )]
    pub fn from_bez_path(bez: &BezPath) -> Self {
        let mut out = Vec::with_capacity(bez.elements().len());
        for &el in bez.elements() {
            match el {
                PathEl::MoveTo(p) if p.x.is_finite() && p.y.is_finite() => {
                    out.push(VectorPathEl::MoveTo([p.x as f32, p.y as f32]));
                }
                PathEl::LineTo(p) if p.x.is_finite() && p.y.is_finite() => {
                    out.push(VectorPathEl::LineTo([p.x as f32, p.y as f32]));
                }
                PathEl::QuadTo(c, p)
                    if c.x.is_finite() && c.y.is_finite() && p.x.is_finite() && p.y.is_finite() =>
                {
                    out.push(VectorPathEl::QuadTo(
                        [c.x as f32, c.y as f32],
                        [p.x as f32, p.y as f32],
                    ));
                }
                PathEl::CurveTo(c1, c2, p)
                    if c1.x.is_finite()
                        && c1.y.is_finite()
                        && c2.x.is_finite()
                        && c2.y.is_finite()
                        && p.x.is_finite()
                        && p.y.is_finite() =>
                {
                    out.push(VectorPathEl::CurveTo(
                        [c1.x as f32, c1.y as f32],
                        [c2.x as f32, c2.y as f32],
                        [p.x as f32, p.y as f32],
                    ));
                }
                PathEl::ClosePath => out.push(VectorPathEl::ClosePath),
                _ => {}
            }
        }
        Self(out)
    }

    /// Converts to a [`kurbo::BezPath`].
    #[must_use]
    pub fn to_bez_path(&self) -> BezPath {
        let mut bez = BezPath::with_capacity(self.0.len());
        for &el in &self.0 {
            match el {
                VectorPathEl::MoveTo([x, y]) => bez.move_to((f64::from(x), f64::from(y))),
                VectorPathEl::LineTo([x, y]) => bez.line_to((f64::from(x), f64::from(y))),
                VectorPathEl::QuadTo([cx, cy], [x, y]) => {
                    bez.quad_to((f64::from(cx), f64::from(cy)), (f64::from(x), f64::from(y)));
                }
                VectorPathEl::CurveTo([x1, y1], [x2, y2], [x, y]) => bez.curve_to(
                    (f64::from(x1), f64::from(y1)),
                    (f64::from(x2), f64::from(y2)),
                    (f64::from(x), f64::from(y)),
                ),
                VectorPathEl::ClosePath => bez.close_path(),
            }
        }
        bez
    }

    /// Returns `true` when the path has no commands.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Builds an axis-aligned or rounded rectangle path.
    #[must_use]
    pub fn rect(x: f32, y: f32, w: f32, h: f32, rx: f32, ry: f32) -> Self {
        const KAPPA: f64 = 0.552_284_749_830_793_6;
        if w <= 0.0 || h <= 0.0 {
            return Self::default();
        }
        let r = Rect::new(
            f64::from(x),
            f64::from(y),
            f64::from(x + w),
            f64::from(y + h),
        );
        if rx <= 0.0 && ry <= 0.0 {
            return Self::from_bez_path(&r.to_path(0.1));
        }
        let cx = f64::from(rx.min(w * 0.5).max(0.0));
        let cy = f64::from(ry.min(h * 0.5).max(0.0));
        if (cx - cy).abs() <= 1.0e-4 {
            let rr = RoundedRect::from_rect(r, RoundedRectRadii::from_single_radius(cx));
            return Self::from_bez_path(&rr.to_path(0.1));
        }
        let (x0, y0, x1, y1) = (r.x0, r.y0, r.x1, r.y1);
        let (kx, ky) = (cx * KAPPA, cy * KAPPA);
        let mut b = BezPath::with_capacity(10);
        b.move_to((x0 + cx, y0));
        b.line_to((x1 - cx, y0));
        b.curve_to((x1 - cx + kx, y0), (x1, y0 + cy - ky), (x1, y0 + cy));
        b.line_to((x1, y1 - cy));
        b.curve_to((x1, y1 - cy + ky), (x1 - cx + kx, y1), (x1 - cx, y1));
        b.line_to((x0 + cx, y1));
        b.curve_to((x0 + cx - kx, y1), (x0, y1 - cy + ky), (x0, y1 - cy));
        b.line_to((x0, y0 + cy));
        b.curve_to((x0, y0 + cy - ky), (x0 + cx - kx, y0), (x0 + cx, y0));
        b.close_path();
        Self::from_bez_path(&b)
    }

    /// Builds a circle centered at `(cx, cy)` starting at the 12 o'clock top apex (natural for rings).
    #[must_use]
    pub fn circle(cx: f32, cy: f32, r: f32) -> Self {
        if r <= 0.0 || !r.is_finite() {
            return Self::default();
        }
        let rot = Affine::rotate_about(
            -core::f64::consts::FRAC_PI_2,
            Point::new(f64::from(cx), f64::from(cy)),
        );
        let mut bez = Circle::new((f64::from(cx), f64::from(cy)), f64::from(r)).to_path(0.05);
        bez.apply_affine(rot);
        Self::from_bez_path(&bez)
    }

    /// Builds an ellipse centered at `(cx, cy)` with radii `(rx, ry)`.
    #[must_use]
    pub fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Self {
        if rx <= 0.0 || ry <= 0.0 || !rx.is_finite() || !ry.is_finite() {
            return Self::default();
        }
        let e = Ellipse::new(
            (f64::from(cx), f64::from(cy)),
            (f64::from(rx), f64::from(ry)),
            0.0,
        );
        Self::from_bez_path(&e.to_path(0.05))
    }

    /// Builds a single line segment from `(x1, y1)` to `(x2, y2)`.
    #[must_use]
    pub fn line(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        let l = Line::new(
            (f64::from(x1), f64::from(y1)),
            (f64::from(x2), f64::from(y2)),
        );
        Self::from_bez_path(&l.to_path(0.1))
    }

    /// Builds an open polyline (`closed = false`) or closed polygon (`closed = true`).
    #[must_use]
    pub fn polyline(points: &[[f32; 2]], closed: bool) -> Self {
        let Some(&first) = points.first() else {
            return Self::default();
        };
        let mut out = Vec::with_capacity(points.len() + usize::from(closed));
        out.push(VectorPathEl::MoveTo(first));
        for &pt in &points[1..] {
            out.push(VectorPathEl::LineTo(pt));
        }
        if closed && points.len() >= 2 {
            out.push(VectorPathEl::ClosePath);
        }
        Self(out)
    }

    /// Degree-elevates all `LineTo` and `QuadTo` segments to exact `CurveTo` cubics so two paths
    /// with identical command topology morph smoothly without kinks.
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "Elevated cubic control points preserve f32 path coordinate range"
    )]
    pub fn to_cubic_normalized(&self) -> Self {
        let mut out = Vec::with_capacity(self.0.len());
        let mut cur = Point::ZERO;
        let mut sub_start = Point::ZERO;
        for &el in &self.0 {
            match el {
                VectorPathEl::MoveTo([x, y]) => {
                    cur = Point::new(f64::from(x), f64::from(y));
                    sub_start = cur;
                    out.push(VectorPathEl::MoveTo([x, y]));
                }
                VectorPathEl::LineTo([x, y]) => {
                    let end = Point::new(f64::from(x), f64::from(y));
                    let c1 = cur.lerp(end, 1.0 / 3.0);
                    let c2 = cur.lerp(end, 2.0 / 3.0);
                    out.push(VectorPathEl::CurveTo(
                        [c1.x as f32, c1.y as f32],
                        [c2.x as f32, c2.y as f32],
                        [x, y],
                    ));
                    cur = end;
                }
                VectorPathEl::QuadTo([cx, cy], [x, y]) => {
                    let q = QuadBez::new(
                        cur,
                        Point::new(f64::from(cx), f64::from(cy)),
                        Point::new(f64::from(x), f64::from(y)),
                    );
                    let CubicBez { p1, p2, p3, .. } = q.raise();
                    out.push(VectorPathEl::CurveTo(
                        [p1.x as f32, p1.y as f32],
                        [p2.x as f32, p2.y as f32],
                        [p3.x as f32, p3.y as f32],
                    ));
                    cur = p3;
                }
                VectorPathEl::CurveTo(c1, c2, [x, y]) => {
                    cur = Point::new(f64::from(x), f64::from(y));
                    out.push(VectorPathEl::CurveTo(c1, c2, [x, y]));
                }
                VectorPathEl::ClosePath => {
                    cur = sub_start;
                    out.push(VectorPathEl::ClosePath);
                }
            }
        }
        Self(out)
    }

    /// Interpolates smoothly between `self` and `other` at `t` (`0.0..=1.0`) using 4-lane hardware
    /// SIMD (`glam::Vec4`) for Bezier control-point pairs, promoting linear and quadratic segments
    /// to cubics automatically when segment counts match.
    #[must_use]
    pub fn lerp_morph(&self, other: &Self, t: f32) -> Self {
        let mut out = Self::default();
        self.lerp_morph_into(other, t, &mut out);
        out
    }

    /// Zero-allocation in-place morph writing into `out` (reusing `out.0`'s heap capacity).
    ///
    /// Uses 128-bit SIMD (`glam::Vec4`) to interpolate cubic control-point pairs `(c1, c2)` in a
    /// single vector FMA per segment, bypassing degree elevation when both paths are already cubic.
    pub fn lerp_morph_into(&self, other: &Self, t: f32, out: &mut Self) {
        let tc = t.clamp(0.0, 1.0);
        if tc <= 0.0 {
            out.0.clear();
            out.0.extend_from_slice(&self.0);
            return;
        }
        if tc >= 1.0 {
            out.0.clear();
            out.0.extend_from_slice(&other.0);
            return;
        }
        if self.0.len() == other.0.len() && try_simd_lerp_slice(&self.0, &other.0, tc, &mut out.0) {
            return;
        }
        let a = self.to_cubic_normalized();
        let b = other.to_cubic_normalized();
        if a.0.len() == b.0.len() && try_simd_lerp_slice(&a.0, &b.0, tc, &mut out.0) {
            return;
        }
        out.0.clear();
        out.0
            .extend_from_slice(if tc < 0.5 { &self.0 } else { &other.0 });
    }

    /// Serializes the path back into a compact W3C SVG `d` attribute string.
    #[must_use]
    pub fn to_svg_d(&self) -> String {
        let mut s = String::with_capacity(self.0.len() * 14);
        for (i, &el) in self.0.iter().enumerate() {
            if i > 0 {
                s.push(' ');
            }
            match el {
                VectorPathEl::MoveTo([x, y]) => {
                    push_fmt(&mut s, format_args!("M{x:.3} {y:.3}"));
                }
                VectorPathEl::LineTo([x, y]) => {
                    push_fmt(&mut s, format_args!("L{x:.3} {y:.3}"));
                }
                VectorPathEl::QuadTo([cx, cy], [x, y]) => {
                    push_fmt(&mut s, format_args!("Q{cx:.3} {cy:.3} {x:.3} {y:.3}"));
                }
                VectorPathEl::CurveTo([x1, y1], [x2, y2], [x, y]) => {
                    push_fmt(
                        &mut s,
                        format_args!("C{x1:.3} {y1:.3} {x2:.3} {y2:.3} {x:.3} {y:.3}"),
                    );
                }
                VectorPathEl::ClosePath => s.push('Z'),
            }
        }
        s
    }
}

#[inline]
fn lerp_pt(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

#[inline]
fn lerp_pt_pair_simd(
    a0: [f32; 2],
    a1: [f32; 2],
    b0: [f32; 2],
    b1: [f32; 2],
    t: f32,
) -> ([f32; 2], [f32; 2]) {
    let va = glam::Vec4::new(a0[0], a0[1], a1[0], a1[1]);
    let vb = glam::Vec4::new(b0[0], b0[1], b1[0], b1[1]);
    let m = va + (vb - va) * t;
    ([m.x, m.y], [m.z, m.w])
}

fn try_simd_lerp_slice(
    a: &[VectorPathEl],
    b: &[VectorPathEl],
    t: f32,
    out: &mut Vec<VectorPathEl>,
) -> bool {
    out.clear();
    out.reserve(a.len());
    for (&ea, &eb) in a.iter().zip(b.iter()) {
        match (ea, eb) {
            (VectorPathEl::MoveTo(pa), VectorPathEl::MoveTo(pb)) => {
                out.push(VectorPathEl::MoveTo(lerp_pt(pa, pb, t)));
            }
            (VectorPathEl::LineTo(pa), VectorPathEl::LineTo(pb)) => {
                out.push(VectorPathEl::LineTo(lerp_pt(pa, pb, t)));
            }
            (VectorPathEl::QuadTo(ac, ap), VectorPathEl::QuadTo(bc, bp)) => {
                let (c, p) = lerp_pt_pair_simd(ac, ap, bc, bp, t);
                out.push(VectorPathEl::QuadTo(c, p));
            }
            (VectorPathEl::CurveTo(a1, a2, ap), VectorPathEl::CurveTo(b1, b2, bp)) => {
                let (c1, c2) = lerp_pt_pair_simd(a1, a2, b1, b2, t);
                out.push(VectorPathEl::CurveTo(c1, c2, lerp_pt(ap, bp, t)));
            }
            (VectorPathEl::ClosePath, VectorPathEl::ClosePath) => {
                out.push(VectorPathEl::ClosePath);
            }
            _ => return false,
        }
    }
    true
}
