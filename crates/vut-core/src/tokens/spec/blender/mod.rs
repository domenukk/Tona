//! Cached-`OKLab` generalized N-anchor [`ThemeBlender`].
//!
//! Precomputes and caches each anchor's perceptual `OKLab` palette (validated by exact source-color
//! equality so direct mutations to `ThemeBlender::anchors` stay 100% coherent), then blends all
//! active anchors in a single linear `OKLab` pass with one `OKLab -> sRGB` conversion and at most
//! one polarity-contrast enforcement pass.

use alloc::vec::Vec;

use super::{ThemeSpec, enforce_blended_polarity_contrast};
use crate::{
    color::{OklabColor, RgbaColor},
    tokens::{GlassSpec, SemanticColors, StatusColorPair},
};

const PALETTE_COLOR_COUNT: usize = 58;

#[inline]
const fn status_to_array(s: StatusColorPair) -> [RgbaColor; 5] {
    [s.solid, s.on_solid, s.soft, s.on_soft, s.border]
}

#[inline]
const fn status_from_slice(a: [RgbaColor; 5]) -> StatusColorPair {
    StatusColorPair {
        solid: a[0],
        on_solid: a[1],
        soft: a[2],
        on_soft: a[3],
        border: a[4],
    }
}

const fn spec_palette_rgba(spec: &ThemeSpec) -> [RgbaColor; PALETTE_COLOR_COUNT] {
    let c = &spec.colors;
    let primary = status_to_array(c.primary);
    let secondary = status_to_array(c.secondary);
    let tertiary = status_to_array(c.tertiary);
    let info = status_to_array(c.info);
    let success = status_to_array(c.success);
    let warning = status_to_array(c.warning);
    let danger = status_to_array(c.danger);
    [
        c.canvas,
        c.surface,
        c.surface_dim,
        c.surface_bright,
        c.surface_container_low,
        c.surface_container,
        c.surface_container_high,
        c.surface_glass,
        c.surface_sunken,
        c.surface_inverse,
        c.scrim,
        c.on_surface,
        c.on_surface_muted,
        c.on_surface_subtle,
        c.on_surface_disabled,
        c.on_inverse,
        c.link,
        primary[0],
        primary[1],
        primary[2],
        primary[3],
        primary[4],
        secondary[0],
        secondary[1],
        secondary[2],
        secondary[3],
        secondary[4],
        tertiary[0],
        tertiary[1],
        tertiary[2],
        tertiary[3],
        tertiary[4],
        info[0],
        info[1],
        info[2],
        info[3],
        info[4],
        success[0],
        success[1],
        success[2],
        success[3],
        success[4],
        warning[0],
        warning[1],
        warning[2],
        warning[3],
        warning[4],
        danger[0],
        danger[1],
        danger[2],
        danger[3],
        danger[4],
        c.outline,
        c.outline_subtle,
        c.rim_highlight,
        c.rim_shadow,
        spec.focus_ring.color,
        spec.focus_ring.contrast_color,
    ]
}

const fn apply_palette_rgba(spec: &mut ThemeSpec, cols: &[RgbaColor; PALETTE_COLOR_COUNT]) {
    let c = &mut spec.colors;
    c.canvas = cols[0];
    c.surface = cols[1];
    c.surface_dim = cols[2];
    c.surface_bright = cols[3];
    c.surface_container_low = cols[4];
    c.surface_container = cols[5];
    c.surface_container_high = cols[6];
    c.surface_glass = cols[7];
    c.surface_sunken = cols[8];
    c.surface_inverse = cols[9];
    c.scrim = cols[10];
    c.on_surface = cols[11];
    c.on_surface_muted = cols[12];
    c.on_surface_subtle = cols[13];
    c.on_surface_disabled = cols[14];
    c.on_inverse = cols[15];
    c.link = cols[16];
    c.primary = status_from_slice([cols[17], cols[18], cols[19], cols[20], cols[21]]);
    c.secondary = status_from_slice([cols[22], cols[23], cols[24], cols[25], cols[26]]);
    c.tertiary = status_from_slice([cols[27], cols[28], cols[29], cols[30], cols[31]]);
    c.info = status_from_slice([cols[32], cols[33], cols[34], cols[35], cols[36]]);
    c.success = status_from_slice([cols[37], cols[38], cols[39], cols[40], cols[41]]);
    c.warning = status_from_slice([cols[42], cols[43], cols[44], cols[45], cols[46]]);
    c.danger = status_from_slice([cols[47], cols[48], cols[49], cols[50], cols[51]]);
    c.outline = cols[52];
    c.outline_subtle = cols[53];
    c.rim_highlight = cols[54];
    c.rim_shadow = cols[55];
    spec.focus_ring.color = cols[56];
    spec.focus_ring.contrast_color = cols[57];
}

#[derive(Debug, Clone)]
struct CachedOklabAnchor {
    src_colors: SemanticColors,
    src_ring: (RgbaColor, RgbaColor),
    src_glass_tints: [Option<RgbaColor>; 6],
    rgba: [RgbaColor; PALETTE_COLOR_COUNT],
    oklab: [OklabColor; PALETTE_COLOR_COUNT],
    glass_tints_lab: [Option<OklabColor>; 6],
}

impl CachedOklabAnchor {
    fn from_spec(spec: &ThemeSpec) -> Self {
        let rgba = spec_palette_rgba(spec);
        let mut oklab = [OklabColor {
            l: 0.0,
            a: 0.0,
            b: 0.0,
            alpha: 1.0,
        }; PALETTE_COLOR_COUNT];
        for (dst, &src) in oklab.iter_mut().zip(rgba.iter()) {
            *dst = src.to_oklab();
        }
        let mut src_glass_tints = [None; 6];
        let mut glass_tints_lab = [None; 6];
        for ((dst_src, dst_lab), elev) in src_glass_tints
            .iter_mut()
            .zip(glass_tints_lab.iter_mut())
            .zip(spec.elevations.iter())
        {
            if let Some(g) = elev.glass {
                *dst_src = Some(g.tint);
                *dst_lab = Some(g.tint.to_oklab());
            }
        }
        Self {
            src_colors: spec.colors,
            src_ring: (spec.focus_ring.color, spec.focus_ring.contrast_color),
            src_glass_tints,
            rgba,
            oklab,
            glass_tints_lab,
        }
    }

    fn matches(&self, spec: &ThemeSpec) -> bool {
        if self.src_colors != spec.colors
            || self.src_ring != (spec.focus_ring.color, spec.focus_ring.contrast_color)
        {
            return false;
        }
        for (cached_tint, elev) in self.src_glass_tints.iter().zip(spec.elevations.iter()) {
            if *cached_tint != elev.glass.map(|g| g.tint) {
                return false;
            }
        }
        true
    }
}

const MIN_ACTIVE_GLASS_WEIGHT: f32 = 1.0e-3;

fn blend_glass_level(
    anchors: &[(ThemeSpec, f32)],
    cached: Option<&[CachedOklabAnchor]>,
    active: &[(usize, f32)],
    level: usize,
    _dom_glass: Option<GlassSpec>,
) -> Option<GlassSpec> {
    let mut glass_weight = 0.0_f32;
    for &(idx, w) in active {
        if anchors
            .get(idx)
            .and_then(|(s, _)| s.elevations.get(level))
            .is_some_and(|e| e.glass.is_some())
        {
            glass_weight += w;
        }
    }
    if glass_weight <= MIN_ACTIVE_GLASS_WEIGHT {
        return None;
    }

    // Dissolve continuously between glass and flat/opaque anchors (zero discrete pop at t = 0.5):
    // flat anchors contribute a 0-blur, 1.0-vibrancy opaque `surface_container` endpoint.
    let mut cur: Option<(GlassSpec, OklabColor, f32)> = None;
    for &(idx, w) in active {
        let Some((spec, _)) = anchors.get(idx) else {
            continue;
        };
        let Some(elev) = spec.elevations.get(level) else {
            continue;
        };
        let (g, tint_lab, is_real_glass) = if let Some(g) = elev.glass {
            let lab = cached
                .and_then(|c| c.get(idx))
                .and_then(|ca| ca.glass_tints_lab.get(level).copied().flatten())
                .unwrap_or_else(|| g.tint.to_oklab());
            (g, lab, true)
        } else {
            let solid = spec.colors.surface_container.with_alpha(1.0);
            let lab = cached.and_then(|c| c.get(idx)).map_or_else(
                || solid.to_oklab(),
                |ca| OklabColor {
                    alpha: 1.0,
                    ..ca.oklab[5]
                },
            );
            let flat_equiv = GlassSpec {
                blur_px: 0.0,
                vibrancy: 1.0,
                frost_noise: 0.0,
                refraction: 0.0,
                bevel_px: 0.0,
                dispersion: 0.0,
                tint: solid,
                backdrop: crate::tokens::BackdropLayer::Scene,
            };
            (flat_equiv, lab, false)
        };
        cur = match cur {
            None => Some((g, tint_lab, w)),
            Some((mut acc_g, acc_lab, acc_w)) => {
                let next_w = acc_w + w;
                let t = w / next_w;
                acc_g.blur_px += (g.blur_px - acc_g.blur_px) * t;
                acc_g.vibrancy += (g.vibrancy - acc_g.vibrancy) * t;
                acc_g.frost_noise += (g.frost_noise - acc_g.frost_noise) * t;
                acc_g.refraction += (g.refraction - acc_g.refraction) * t;
                acc_g.bevel_px += (g.bevel_px - acc_g.bevel_px) * t;
                acc_g.dispersion += (g.dispersion - acc_g.dispersion) * t;
                if is_real_glass && t >= 0.5 {
                    acc_g.backdrop = g.backdrop;
                }
                let next_lab = acc_lab.lerp(tint_lab, t);
                Some((acc_g, next_lab, next_w))
            }
        };
    }
    cur.map(|(mut g, lab, _)| {
        g.tint = lab.to_rgba();
        g
    })
}

const POLARITY_OVERWRITTEN_MASK: u64 =
    (1_u64 << 11) | (1_u64 << 12) | (1_u64 << 13) | (1_u64 << 18) | (1_u64 << 48);

#[inline]
const fn skip_polarity_slot(slot_idx: usize, polarity_differs: bool) -> bool {
    polarity_differs && ((POLARITY_OVERWRITTEN_MASK >> slot_idx) & 1) != 0
}

fn blend_palette_2(
    c0: &CachedOklabAnchor,
    w0: f32,
    c1: &CachedOklabAnchor,
    w1: f32,
    polarity_differs: bool,
) -> [RgbaColor; PALETTE_COLOR_COUNT] {
    let mut out = c0.rgba;
    for (slot_idx, (((dst, &r0), &r1), (&l0, &l1))) in out
        .iter_mut()
        .zip(c0.rgba.iter())
        .zip(c1.rgba.iter())
        .zip(c0.oklab.iter().zip(c1.oklab.iter()))
        .enumerate()
    {
        if r0 == r1 || skip_polarity_slot(slot_idx, polarity_differs) {
            continue;
        }
        *dst = OklabColor {
            l: l0.l * w0 + l1.l * w1,
            a: l0.a * w0 + l1.a * w1,
            b: l0.b * w0 + l1.b * w1,
            alpha: l0.alpha * w0 + l1.alpha * w1,
        }
        .to_rgba();
    }
    out
}

fn blend_palette_3(
    c0: &CachedOklabAnchor,
    w0: f32,
    c1: &CachedOklabAnchor,
    w1: f32,
    c2: &CachedOklabAnchor,
    w2: f32,
    polarity_differs: bool,
) -> [RgbaColor; PALETTE_COLOR_COUNT] {
    let mut out = c0.rgba;
    for (slot_idx, ((((dst, &r0), (&r1, &r2)), &l0), (&l1, &l2))) in out
        .iter_mut()
        .zip(c0.rgba.iter())
        .zip(c1.rgba.iter().zip(c2.rgba.iter()))
        .zip(c0.oklab.iter())
        .zip(c1.oklab.iter().zip(c2.oklab.iter()))
        .enumerate()
    {
        if (r0 == r1 && r0 == r2) || skip_polarity_slot(slot_idx, polarity_differs) {
            continue;
        }
        *dst = OklabColor {
            l: l0.l * w0 + l1.l * w1 + l2.l * w2,
            a: l0.a * w0 + l1.a * w1 + l2.a * w2,
            b: l0.b * w0 + l1.b * w1 + l2.b * w2,
            alpha: l0.alpha * w0 + l1.alpha * w1 + l2.alpha * w2,
        }
        .to_rgba();
    }
    out
}

fn blend_palette_generic(
    first_cached: &CachedOklabAnchor,
    cached: &[CachedOklabAnchor],
    active: &[(usize, f32)],
    inv_total: f32,
    polarity_differs: bool,
) -> [RgbaColor; PALETTE_COLOR_COUNT] {
    let mut out = first_cached.rgba;
    for (slot_idx, dst) in out.iter_mut().enumerate() {
        if skip_polarity_slot(slot_idx, polarity_differs) {
            continue;
        }
        let first_col = first_cached
            .rgba
            .get(slot_idx)
            .copied()
            .unwrap_or(RgbaColor::TRANSPARENT);
        let all_same = active.iter().skip(1).all(|&(idx, _)| {
            cached
                .get(idx)
                .and_then(|c| c.rgba.get(slot_idx))
                .is_some_and(|col| *col == first_col)
        });
        if all_same {
            *dst = first_col;
            continue;
        }
        let mut l = 0.0_f32;
        let mut a = 0.0_f32;
        let mut b = 0.0_f32;
        let mut alpha = 0.0_f32;
        for &(idx, w) in active {
            if let Some(lab) = cached.get(idx).and_then(|c| c.oklab.get(slot_idx)) {
                let nw = w * inv_total;
                l += lab.l * nw;
                a += lab.a * nw;
                b += lab.b * nw;
                alpha += lab.alpha * nw;
            }
        }
        *dst = OklabColor { l, a, b, alpha }.to_rgba();
    }
    out
}

fn evaluate_cached_anchors(
    anchors: &[(ThemeSpec, f32)],
    cached: &[CachedOklabAnchor],
    active: &[(usize, f32)],
    total_w: f32,
) -> Option<ThemeSpec> {
    let &(first_idx, first_w) = active.first()?;
    let (first_spec, _) = anchors.get(first_idx)?;
    if active.len() == 1 {
        let mut out = first_spec.clone();
        out.motion.duration_normal = 0.0;
        return Some(out);
    }

    let mut dom_idx = first_idx;
    let mut running = first_w;
    let mut polarity_differs = false;
    for &(idx, w) in active.iter().skip(1) {
        running += w;
        if w / running >= 0.5 {
            dom_idx = idx;
        }
        if let Some((s, _)) = anchors.get(idx)
            && s.scheme != first_spec.scheme
        {
            polarity_differs = true;
        }
    }

    let inv_total = 1.0 / total_w;
    let first_cached = cached.get(first_idx)?;
    let blended_rgba = match *active {
        [(i0, w0), (i1, w1)] => blend_palette_2(
            cached.get(i0)?,
            w0 * inv_total,
            cached.get(i1)?,
            w1 * inv_total,
            polarity_differs,
        ),
        [(i0, w0), (i1, w1), (i2, w2)] => blend_palette_3(
            cached.get(i0)?,
            w0 * inv_total,
            cached.get(i1)?,
            w1 * inv_total,
            cached.get(i2)?,
            w2 * inv_total,
            polarity_differs,
        ),
        _ => blend_palette_generic(first_cached, cached, active, inv_total, polarity_differs),
    };

    let mut out = anchors.get(dom_idx)?.0.clone();
    apply_palette_rgba(&mut out, &blended_rgba);
    if polarity_differs {
        enforce_blended_polarity_contrast(&mut out);
    }

    let mut outline = 0.0_f32;
    for &(idx, w) in active {
        if let Some((spec, _)) = anchors.get(idx) {
            outline += spec.outline_width * (w * inv_total);
        }
    }
    out.outline_width = outline;

    for (level, dst_elev) in out.elevations.iter_mut().enumerate() {
        dst_elev.glass = blend_glass_level(anchors, Some(cached), active, level, dst_elev.glass);
    }
    out.motion.duration_normal = 0.0;
    Some(out)
}

/// Generalized N-anchor perceptual theme blender (drives diurnal cycles, weather, audio energy,
/// or interactive sliders with quantized dirty detection and cached `OKLab` anchor palettes).
#[derive(Debug, Clone)]
pub struct ThemeBlender {
    /// Whether live blending is active.
    pub enabled: bool,
    /// Weighted anchor themes `(theme, weight)`.
    pub anchors: Vec<(ThemeSpec, f32)>,
    last_key: u64,
    cached_anchors: Vec<CachedOklabAnchor>,
}

impl Default for ThemeBlender {
    fn default() -> Self {
        Self {
            enabled: false,
            anchors: Vec::new(),
            last_key: u64::MAX,
            cached_anchors: Vec::new(),
        }
    }
}

impl ThemeBlender {
    /// Creates a 2-anchor linear blender.
    #[must_use]
    pub fn two_way(a: ThemeSpec, b: ThemeSpec, t: f32) -> Self {
        let w = t.clamp(0.0, 1.0);
        let cached_anchors = alloc::vec![
            CachedOklabAnchor::from_spec(&a),
            CachedOklabAnchor::from_spec(&b),
        ];
        Self {
            enabled: true,
            anchors: alloc::vec![(a, 1.0 - w), (b, w)],
            last_key: u64::MAX,
            cached_anchors,
        }
    }

    /// Creates a 3-anchor diurnal blender (`daylight`, `sunset`, `night`).
    #[must_use]
    pub fn diurnal(daylight: ThemeSpec, sunset: ThemeSpec, night: ThemeSpec) -> Self {
        let cached_anchors = alloc::vec![
            CachedOklabAnchor::from_spec(&daylight),
            CachedOklabAnchor::from_spec(&sunset),
            CachedOklabAnchor::from_spec(&night),
        ];
        Self {
            enabled: false,
            anchors: alloc::vec![(daylight, 1.0), (sunset, 0.0), (night, 0.0)],
            last_key: u64::MAX,
            cached_anchors,
        }
    }

    fn ensure_cache(&mut self) {
        if self.cached_anchors.len() != self.anchors.len() {
            self.cached_anchors.clear();
            self.cached_anchors.reserve(self.anchors.len());
            for (spec, _) in &self.anchors {
                self.cached_anchors.push(CachedOklabAnchor::from_spec(spec));
            }
            return;
        }
        for (cached, (spec, _)) in self.cached_anchors.iter_mut().zip(self.anchors.iter()) {
            if !cached.matches(spec) {
                *cached = CachedOklabAnchor::from_spec(spec);
            }
        }
    }

    fn cache_is_valid(&self) -> bool {
        self.cached_anchors.len() == self.anchors.len()
            && self
                .cached_anchors
                .iter()
                .zip(self.anchors.iter())
                .all(|(c, (spec, _))| c.matches(spec))
    }

    /// Sets diurnal/storm weights on a 3-anchor blender (`0.0..24.0` hours, `0.0..=1.0` storm).
    pub fn set_diurnal_clock(&mut self, clock_hours: f32, storm_factor: f32) {
        if self.anchors.len() < 3 {
            return;
        }
        let hour: f32 = if clock_hours.is_finite() {
            let m = libm::fmodf(clock_hours, 24.0);
            if m < 0.0 { m + 24.0 } else { m }
        } else {
            14.0
        };
        let storm = if storm_factor.is_finite() {
            storm_factor.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (golden, night) = if !(5.5..20.5).contains(&hour) {
            (0.0, 1.0)
        } else if hour < 7.5 {
            let t = (hour - 5.5) * 0.5;
            (t, 1.0 - t)
        } else if hour < 9.5 {
            let t = (hour - 7.5) * 0.5;
            (1.0 - t, 0.0)
        } else if hour < 15.5 {
            (0.0, 0.0)
        } else if hour < 17.5 {
            let t = (hour - 15.5) * 0.5;
            (t, 0.0)
        } else {
            let t = (hour - 17.5) / 3.0;
            (1.0 - t, t)
        };
        let eff_golden = (golden * (1.0 - storm * 0.6)).clamp(0.0, 1.0);
        let eff_night = (night + (1.0 - night) * storm * 0.65).clamp(0.0, 1.0);
        let eff_day = (1.0_f32 - eff_golden - eff_night).max(0.0);
        if let [day_slot, golden_slot, night_slot, ..] = self.anchors.as_mut_slice() {
            day_slot.1 = eff_day;
            golden_slot.1 = eff_golden;
            night_slot.1 = eff_night;
        }
    }

    /// Quantized hash of current weights; returns `Some(blended)` strictly when changed.
    pub fn evaluate_if_changed(&mut self) -> Option<ThemeSpec> {
        if !self.enabled || self.anchors.is_empty() {
            return None;
        }
        let mut key: u64 = 0xcbf2_9ce4_8422_2325;
        for (_, w) in &self.anchors {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "Weight is clamped to [0.0, 1.0], so quantized value is in 0..=256"
            )]
            let q = if w.is_finite() {
                (w.clamp(0.0, 1.0) * 256.0) as u64
            } else {
                0
            };
            key ^= q;
            key = key.wrapping_mul(0x0100_0000_01b3);
        }
        if key == self.last_key {
            return None;
        }
        self.last_key = key;
        self.ensure_cache();
        self.evaluate_with_validated_cache()
    }

    fn evaluate_with_validated_cache(&self) -> Option<ThemeSpec> {
        let mut stack_active = [(0_usize, 0.0_f32); 8];
        let mut stack_len = 0_usize;
        let mut overflow_active: Vec<(usize, f32)> = Vec::new();
        let mut total_w = 0.0_f32;
        for (idx, (_, raw_w)) in self.anchors.iter().enumerate() {
            if raw_w.is_finite() && *raw_w > 0.0 {
                total_w += *raw_w;
                if let Some(slot) = stack_active.get_mut(stack_len) {
                    *slot = (idx, *raw_w);
                    stack_len += 1;
                } else {
                    if overflow_active.is_empty() {
                        overflow_active.reserve(self.anchors.len());
                        overflow_active.extend_from_slice(&stack_active);
                    }
                    overflow_active.push((idx, *raw_w));
                }
            }
        }
        if total_w <= 0.0 || (stack_len == 0 && overflow_active.is_empty()) {
            return None;
        }
        let active_slice: &[(usize, f32)] = if overflow_active.is_empty() {
            stack_active.get(..stack_len)?
        } else {
            &overflow_active
        };
        evaluate_cached_anchors(&self.anchors, &self.cached_anchors, active_slice, total_w)
    }

    /// Evaluates the normalized `OKLab`-interpolated [`ThemeSpec`].
    #[must_use]
    pub fn evaluate(&self) -> Option<ThemeSpec> {
        if self.cache_is_valid() {
            return self.evaluate_with_validated_cache();
        }
        let mut active: Vec<(usize, f32)> = Vec::with_capacity(self.anchors.len());
        let mut total_w = 0.0_f32;
        for (idx, (_, raw_w)) in self.anchors.iter().enumerate() {
            if raw_w.is_finite() && *raw_w > 0.0 {
                active.push((idx, *raw_w));
                total_w += *raw_w;
            }
        }
        if active.is_empty() || total_w <= 0.0 {
            return None;
        }
        let temp_cache: Vec<CachedOklabAnchor> = self
            .anchors
            .iter()
            .map(|(spec, _)| CachedOklabAnchor::from_spec(spec))
            .collect();
        evaluate_cached_anchors(&self.anchors, &temp_cache, &active, total_w)
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::String;

    use super::*;
    use crate::{
        a11y::{A11yLivePriority, A11yNodeData, A11yNodeFlags, A11yNodeRef, A11yRole, A11yToggled},
        hud::CooldownState,
        tokens::presets,
    };

    fn assert_rgba_near(actual: RgbaColor, expected: RgbaColor, tol: f32) {
        assert!(
            (actual.r - expected.r).abs() <= tol
                && (actual.g - expected.g).abs() <= tol
                && (actual.b - expected.b).abs() <= tol
                && (actual.a - expected.a).abs() <= tol,
            "color mismatch: actual={actual:?} expected={expected:?} tol={tol}"
        );
    }

    #[test]
    fn two_way_cached_oklab_matches_lerp_oklab_across_grid() {
        let day = presets::warm_daylight();
        let night = presets::midnight_glass();
        for step in 0_u8..=10 {
            let t = f32::from(step) * 0.1;
            let expected = ThemeSpec::lerp_oklab(&day, &night, t);
            let actual = ThemeBlender::two_way(day.clone(), night.clone(), t).evaluate();
            assert!(actual.is_some());
            if let Some(actual_spec) = actual {
                assert_rgba_near(actual_spec.colors.canvas, expected.colors.canvas, 1e-4);
                assert_rgba_near(actual_spec.colors.surface, expected.colors.surface, 1e-4);
                assert_rgba_near(
                    actual_spec.colors.on_surface,
                    expected.colors.on_surface,
                    1e-4,
                );
                assert_rgba_near(
                    actual_spec.colors.primary.solid,
                    expected.colors.primary.solid,
                    1e-4,
                );
                assert_rgba_near(
                    actual_spec.colors.danger.soft,
                    expected.colors.danger.soft,
                    1e-4,
                );
                assert_rgba_near(
                    actual_spec.focus_ring.color,
                    expected.focus_ring.color,
                    1e-4,
                );
                assert!(
                    (actual_spec.outline_width - expected.outline_width).abs() <= 1e-5,
                    "outline width diverged at t={t}"
                );
            }
        }
    }

    #[test]
    fn direct_anchor_mutation_invalidates_oklab_cache() {
        let mut blender =
            ThemeBlender::two_way(presets::warm_daylight(), presets::midnight_glass(), 0.25);
        let first = blender.evaluate_if_changed();
        assert!(first.is_some());

        let bright_red = RgbaColor::new(1.0, 0.0, 0.0, 1.0);
        if let Some((anchor_spec, _)) = blender.anchors.first_mut() {
            anchor_spec.colors.surface = bright_red;
        }
        let after = blender.evaluate();
        assert!(after.is_some());
        if let (Some(before_spec), Some(after_spec)) = (first, after) {
            let delta = (after_spec.colors.surface.r - before_spec.colors.surface.r).abs()
                + (after_spec.colors.surface.g - before_spec.colors.surface.g).abs()
                + (after_spec.colors.surface.b - before_spec.colors.surface.b).abs();
            assert!(
                delta > 0.3,
                "mutating blender.anchors directly must bypass stale cached OKLab palette (delta={delta})"
            );
        }
    }

    #[test]
    fn diurnal_clock_handles_non_finite_and_zero_weight_safely() {
        let mut blender = ThemeBlender::diurnal(
            presets::warm_daylight(),
            presets::warm_sunset(),
            presets::midnight_glass(),
        );
        blender.enabled = true;
        blender.set_diurnal_clock(f32::NAN, f32::INFINITY);
        let nan_eval = blender.evaluate_if_changed();
        assert!(nan_eval.is_some());

        blender.set_diurnal_clock(-3.5, -1.0);
        assert!(blender.evaluate().is_some());

        for (_, weight) in &mut blender.anchors {
            *weight = 0.0;
        }
        assert!(blender.evaluate().is_none());
    }

    #[test]
    fn cooldown_write_countdown_matches_format_countdown() {
        let mut buf = String::new();
        for rem in [0.0_f32, 0.04, 0.5, 9.94, 10.0, 42.7, f32::NAN] {
            let mut st = CooldownState::new(60.0, 1);
            st.remaining_secs = rem;
            let expected = st.format_countdown();
            buf.clear();
            assert!(st.write_countdown(&mut buf).is_ok());
            assert_eq!(buf, expected, "countdown mismatch at rem={rem}");
        }
    }

    #[test]
    fn a11y_node_ref_matches_owned_accesskit_projection() {
        let owned = A11yNodeData {
            role: A11yRole::Slider,
            label: Some(String::from("Master Gain")),
            value: Some(String::from("-3.0 dB")),
            hint: Some(String::from("Output level")),
            flags: A11yNodeFlags::SELECTED,
            toggled: Some(A11yToggled::True),
            is_expanded: Some(false),
            value_min: Some(-60.0),
            value_max: Some(12.0),
            value_now: Some(-3.0),
            value_step: Some(0.5),
            position_in_set: Some(2),
            size_of_set: Some(8),
            live: A11yLivePriority::Polite,
        };
        let borrowed = A11yNodeRef {
            role: owned.role,
            label: owned.label.as_deref(),
            value: owned.value.as_deref(),
            hint: owned.hint.as_deref(),
            flags: owned.flags,
            toggled: owned.toggled,
            is_expanded: owned.is_expanded,
            value_min: owned.value_min,
            value_max: owned.value_max,
            value_now: owned.value_now,
            value_step: owned.value_step,
            position_in_set: owned.position_in_set,
            size_of_set: owned.size_of_set,
            live: owned.live,
        };
        assert_eq!(borrowed.to_accesskit_node(), owned.to_accesskit_node());
    }
}
