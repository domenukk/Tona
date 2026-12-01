//! Closed-form `#![no_std]` 2D signed distance field evaluators mirroring `contour_sdf.wesl`.

use core::f32::consts::{FRAC_1_SQRT_2, PI, TAU};

#[inline]
pub(super) fn fast_sqrtf(x: f32) -> f32 {
    #[cfg(feature = "std")]
    {
        x.sqrt()
    }
    #[cfg(not(feature = "std"))]
    {
        libm::sqrtf(x)
    }
}

#[inline]
pub(super) fn fast_hypotf(x: f32, y: f32) -> f32 {
    let sq = x * x + y * y;
    if sq > 1e-30 && sq.is_finite() {
        fast_sqrtf(sq)
    } else if x == 0.0 && y == 0.0 {
        0.0
    } else {
        #[cfg(feature = "std")]
        {
            x.hypot(y)
        }
        #[cfg(not(feature = "std"))]
        {
            libm::hypotf(x, y)
        }
    }
}

#[inline]
pub(super) fn fast_sinf(x: f32) -> f32 {
    #[cfg(feature = "std")]
    {
        x.sin()
    }
    #[cfg(not(feature = "std"))]
    {
        libm::sinf(x)
    }
}

#[inline]
pub(super) fn fast_sin_cosf(x: f32) -> (f32, f32) {
    #[cfg(feature = "std")]
    {
        x.sin_cos()
    }
    #[cfg(not(feature = "std"))]
    {
        (libm::sinf(x), libm::cosf(x))
    }
}

#[inline]
pub(super) fn fast_atan2f(y: f32, x: f32) -> f32 {
    #[cfg(feature = "std")]
    {
        y.atan2(x)
    }
    #[cfg(not(feature = "std"))]
    {
        libm::atan2f(y, x)
    }
}

#[inline]
pub(super) fn fast_asinf(x: f32) -> f32 {
    let c = x.clamp(-1.0, 1.0);
    #[cfg(feature = "std")]
    {
        c.asin()
    }
    #[cfg(not(feature = "std"))]
    {
        libm::asinf(c)
    }
}

#[inline]
pub(super) fn fast_floorf(x: f32) -> f32 {
    #[cfg(feature = "std")]
    {
        x.floor()
    }
    #[cfg(not(feature = "std"))]
    {
        libm::floorf(x)
    }
}

#[inline]
pub(super) fn fast_powf(base: f32, exp: f32) -> f32 {
    #[cfg(feature = "std")]
    {
        base.powf(exp)
    }
    #[cfg(not(feature = "std"))]
    {
        libm::powf(base, exp)
    }
}

#[inline]
pub(super) const fn sanitize_finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

#[inline]
pub(super) const fn sanitize_nonneg(v: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { 0.0 }
}

#[inline]
pub(super) fn sd_rounded_box(px: f32, py: f32, hx: f32, hy: f32, radius_px: f32) -> f32 {
    let r = radius_px.clamp(0.0, hx.min(hy));
    let qx = px.abs() - (hx - r);
    let qy = py.abs() - (hy - r);
    if qx > 0.0 && qy > 0.0 {
        fast_hypotf(qx, qy) - r
    } else {
        qx.max(qy) - r
    }
}

#[inline]
pub(super) fn sd_squircle(px: f32, py: f32, hx: f32, hy: f32, radius_px: f32, power: f32) -> f32 {
    let min_h = hx.min(hy);
    let r = sanitize_nonneg(radius_px).clamp(0.0, min_h);
    if r <= 1e-4 {
        return sd_rounded_box(px, py, hx, hy, 0.0);
    }
    let n = sanitize_finite(power).clamp(2.0, 8.0);
    let qx = px.abs() - (hx - r);
    let qy = py.abs() - (hy - r);
    if qx > 0.0 && qy > 0.0 {
        if (n - 4.0).abs() <= 1e-4 {
            let qx2 = qx * qx;
            let qy2 = qy * qy;
            let q4 = qx2 * qx2 + qy2 * qy2;
            if q4 > 1e-30 && q4.is_finite() {
                return fast_sqrtf(fast_sqrtf(q4)) - r;
            }
        } else if (n - 2.0).abs() <= 1e-4 {
            return fast_hypotf(qx, qy) - r;
        }
        let lp = fast_powf(fast_powf(qx, n) + fast_powf(qy, n), 1.0 / n);
        lp - r
    } else {
        qx.max(qy) - r
    }
}

#[inline]
fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = bax * bax + bay * bay;
    let dot_num = pax * bax + pay * bay;
    let h = if denom > 1e-12 && dot_num.is_finite() {
        (dot_num / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    fast_hypotf(pax - bax * h, pay - bay * h)
}

pub(super) fn sd_slanted_parallelogram(
    px: f32,
    py: f32,
    hx: f32,
    hy: f32,
    skew_tan: f32,
    radius_px: f32,
) -> f32 {
    let r = sanitize_nonneg(radius_px).min(0.45 * hx.min(hy));
    let he = (hy - r).max(0.5);
    let max_sk = (hx - r - 1.0).max(0.0);
    let sk = (sanitize_finite(skew_tan).clamp(-1.5, 1.5) * he).clamp(-max_sk, max_sk);
    let wi = (hx - r - sk.abs()).max(0.5);

    let (mut qx, mut qy) = (px, -py);
    if qy < 0.0 {
        qx = -qx;
        qy = -qy;
    }
    let mut wx = qx - sk;
    let wy = qy - he;
    wx -= wx.clamp(-wi, wi);
    let mut d_sq = wx * wx + wy * wy;
    let mut d_in = -wy;

    let s = qx * he - qy * sk;
    if s < 0.0 {
        qx = -qx;
        qy = -qy;
    }
    let mut vx = qx - wi;
    let mut vy = qy;
    let e_dot = sk * sk + he * he;
    let t = if e_dot > 1e-12 {
        ((vx * sk + vy * he) / e_dot).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    vx -= sk * t;
    vy -= he * t;

    let d2_sq = vx * vx + vy * vy;
    let d2_in = wi * he - s.abs();
    if d2_sq < d_sq {
        d_sq = d2_sq;
    }
    if d2_in < d_in {
        d_in = d2_in;
    }
    let dist = fast_sqrtf(d_sq);
    let signed = if d_in < 0.0 { dist } else { -dist };
    signed - r
}

pub(super) fn sd_stepped_ziggurat(
    px: f32,
    py: f32,
    hx: f32,
    hy: f32,
    steps: u8,
    step_inset_px: f32,
) -> f32 {
    let n = steps.clamp(1, 4);
    let n_f = f32::from(n);
    let inset = sanitize_nonneg(step_inset_px).min((hx - 1.0).max(0.0) / n_f);
    let step_h = (inset * 0.72).min((0.84 * hy) / n_f);

    let mut best = f32::INFINITY;
    for k in 0_u8..=n {
        let kf = f32::from(k);
        let tier_hx = (hx - kf * inset).max(1.0);
        let y_top = -hy + (n_f - kf) * step_h;
        let cy = f32::midpoint(y_top, hy);
        let tier_hy = (0.5 * (hy - y_top)).max(0.5);
        let d = sd_rounded_box(px, py - cy, tier_hx, tier_hy, 0.0);
        if d < best {
            best = d;
        }
    }
    best
}

pub(super) fn sd_chamfered_octagon(px: f32, py: f32, hx: f32, hy: f32, chamfer_px: f32) -> f32 {
    let c = sanitize_nonneg(chamfer_px).min((hx.min(hy) - 0.25).max(0.0));
    let qx = px.abs();
    let qy = py.abs();
    let d_diag = (qx + qy - (hx + hy - c)) * FRAC_1_SQRT_2;
    let d_in = (qx - hx).max(qy - hy).max(d_diag);
    if d_in <= 0.0 {
        d_in
    } else if qx <= hx - c {
        qy - hy
    } else if qy <= hy - c {
        qx - hx
    } else {
        sd_segment(qx, qy, hx - c, hy, hx, hy - c)
    }
}

pub(super) fn sd_sunburst_arch(
    px: f32,
    py: f32,
    hx: f32,
    hy: f32,
    arch_height_ratio: f32,
    radius_px: f32,
) -> f32 {
    let r_base = sanitize_nonneg(radius_px).min(0.45 * hx.min(hy));
    let ratio = sanitize_finite(arch_height_ratio).clamp(0.05, 0.75);
    let max_a = hx.min((2.0 * hy - r_base - 1.0).max(1.0)).max(1.0);
    let a = (ratio * 2.0 * hy).clamp(1.0, max_a);
    let cap_r = (hx * hx + a * a) / (2.0 * a);
    let cy = -hy + cap_r;
    let y_spring = -hy + a;

    let r = if py > 0.0 { r_base } else { 0.0 };
    let qx = px.abs() - (hx - r);
    let qy = py.abs() - (hy - r);
    let d_box = if qx > 0.0 && qy > 0.0 {
        fast_hypotf(qx, qy) - r
    } else {
        qx.max(qy) - r
    };
    let d_arch = fast_hypotf(px, py.min(y_spring) - cy) - cap_r;
    d_box.max(d_arch)
}

pub(super) fn sd_ticket_notch(
    px: f32,
    py: f32,
    hx: f32,
    hy: f32,
    notch_radius_px: f32,
    radius_px: f32,
) -> f32 {
    let r = sanitize_nonneg(radius_px).min(0.45 * hx.min(hy));
    let nr = sanitize_nonneg(notch_radius_px).min((0.45 * hx).min(0.65 * hy));
    let d_box = sd_rounded_box(px, py, hx, hy, r);
    if nr <= 1e-4 {
        return d_box;
    }
    let d_notch = fast_hypotf(px.abs() - hx, py) - nr;
    d_box.max(-d_notch)
}

pub(super) fn sd_annular_sector(
    pos: [f32; 2],
    half: [f32; 2],
    inner_r_ratio: f32,
    start_rad: f32,
    sweep_rad: f32,
    gap_px: f32,
) -> f32 {
    const MAX_SECTOR_CORNER_FILLET_PX: f32 = 4.5;
    let [px, py] = pos;
    let [hx, hy] = half;
    let raw_outer_r = hx.min(hy);
    let raw_inner_r = raw_outer_r * sanitize_finite(inner_r_ratio).clamp(0.0, 0.96);
    let sweep = sanitize_finite(sweep_rad).clamp(0.0, TAU);
    if sweep <= 1e-4 {
        return 1e6;
    }
    let r_dist = fast_hypotf(px, py);
    let raw_d_ring = (r_dist - raw_outer_r).max(raw_inner_r - r_dist);
    if sweep >= TAU - 1e-4 {
        return raw_d_ring;
    }

    let safe_gap = sanitize_nonneg(gap_px).min(raw_outer_r * 0.45);
    let band_w = (raw_outer_r - raw_inner_r).max(0.0);
    let corner_r = (safe_gap * 0.80)
        .min(band_w * 0.22)
        .min(MAX_SECTOR_CORNER_FILLET_PX);
    let outer_r = (raw_outer_r - corner_r).max(1.0);
    let inner_r = (raw_inner_r + corner_r).min(outer_r);
    let d_ring = (r_dist - outer_r).max(inner_r - r_dist);

    let half_sweep = 0.5 * sweep;
    let mid = sanitize_finite(start_rad) + half_sweep;
    let (sm, cm) = fast_sin_cosf(mid);
    let rx = px * cm + py * sm;
    let ry = (-px * sm + py * cm).abs();

    let (sc_y, sc_x) = fast_sin_cosf(half_sweep);
    let half_gap = 0.5 * safe_gap + corner_r;
    let u = rx * sc_x + ry * sc_y;
    let v = ry * sc_x - rx * sc_y;
    let v_eff = v + half_gap;

    if sc_x < 0.0 {
        let d_excl = if v >= 0.0 {
            -v
        } else {
            fast_hypotf(u.min(0.0), -v)
        };
        return d_ring.max(half_gap - d_excl) - corner_r;
    }

    let u_apex = if sc_y > 1e-5 {
        half_gap * sc_x / sc_y
    } else {
        outer_r
    };
    let t_in = fast_sqrtf((inner_r * inner_r - half_gap * half_gap).max(0.0)).max(u_apex);
    let t_out = fast_sqrtf((outer_r * outer_r - half_gap * half_gap).max(0.0)).max(t_in);
    let u_clamped = u.clamp(t_in, t_out);
    let d_ray_seg = fast_hypotf(u - u_clamped, v_eff);

    let raw_sd = if v_eff > 0.0 {
        d_ray_seg
    } else if d_ring <= 0.0 {
        d_ring.max(v_eff)
    } else if (r_dist > outer_r && v * t_out > -half_gap * u)
        || (r_dist < inner_r && v * t_in > -half_gap * u)
    {
        d_ray_seg
    } else {
        d_ring
    };
    raw_sd - corner_r
}

pub(super) fn sd_rounded_arc(
    pos: [f32; 2],
    half: [f32; 2],
    inner_r_ratio: f32,
    start_rad: f32,
    sweep_rad: f32,
) -> f32 {
    let [px, py] = pos;
    let [hx, hy] = half;
    let outer_r = hx.min(hy);
    let inner_r = outer_r * sanitize_finite(inner_r_ratio).clamp(0.0, 0.96);
    let sweep = sanitize_finite(sweep_rad).clamp(0.0, TAU);
    if sweep <= 1e-4 {
        return 1e6;
    }
    let ra = f32::midpoint(outer_r, inner_r);
    let rb = 0.5 * (outer_r - inner_r);
    let r_dist = fast_hypotf(px, py);
    if sweep >= TAU - 1e-4 {
        return (r_dist - ra).abs() - rb;
    }

    let half_sweep = 0.5 * sweep;
    let cap_ang = fast_asinf((rb / ra.max(1e-4)).clamp(0.0, 1.0));
    let eff_half = (half_sweep - cap_ang).max(0.0);
    let mid = sanitize_finite(start_rad) + half_sweep;
    let (sm, cm) = fast_sin_cosf(mid);
    let rx = px * cm + py * sm;
    let ry = (-px * sm + py * cm).abs();

    let (sc_y, sc_x) = fast_sin_cosf(eff_half);
    if ry * sc_x > rx * sc_y {
        fast_hypotf(rx - ra * sc_x, ry - ra * sc_y) - rb
    } else {
        (fast_hypotf(rx, ry) - ra).abs() - rb
    }
}

pub(super) fn sd_hand_drawn_ribbon(
    px: f32,
    py: f32,
    hx: f32,
    hy: f32,
    taper: f32,
    wave_amp_px: f32,
) -> f32 {
    let taper_c = sanitize_finite(taper).clamp(0.0, 0.85);
    let amp = sanitize_nonneg(wave_amp_px).min(0.35 * hy);
    let nx = (px / hx.max(1.0)).clamp(-1.0, 1.0);
    let wave_y = amp * (0.65 * fast_sinf(nx * PI + 0.45) + 0.35 * fast_sinf(nx * TAU - 0.9));
    let local_hy = ((hy - amp) * (1.0 - 0.32 * taper_c * nx * nx)).max(1.0);
    let skew = 0.24 * taper_c;
    let core_hx = (hx - local_hy * skew).max(1.0);
    let dy_wave = py - wave_y;
    let dx = ((px + dy_wave * skew).abs() - core_hx) / fast_hypotf(1.0, skew);
    let dy = dy_wave.abs() - local_hy;
    fast_hypotf(dx.max(0.0), dy.max(0.0)) + dx.max(dy).min(0.0)
}

pub(super) fn sd_regular_star(
    px: f32,
    py: f32,
    hx: f32,
    hy: f32,
    points: u8,
    inner_ratio: f32,
    radius_px: f32,
) -> f32 {
    let n = points.clamp(3, 16);
    let nf = f32::from(n);
    let min_half = hx.min(hy);
    let r_tip = sanitize_nonneg(radius_px).min(0.25 * min_half);
    let r_out = (min_half - r_tip).max(1.0);
    let rf = sanitize_finite(inner_ratio).clamp(0.18, 0.85);

    let qx = px;
    let qy = -py;
    let an = PI / nf;
    let two_an = 2.0 * an;
    let a = fast_atan2f(qx, qy);
    let shifted = a + an;
    let wrapped = shifted - two_an * fast_floorf(shifted / two_an);
    let fa = (wrapped - an).abs();
    let r = fast_hypotf(qx, qy);
    let (s_fa, c_fa) = fast_sin_cosf(fa);
    let fpx = r * s_fa;
    let fpy = r * c_fa;

    let ay = r_out;
    let (s_an, c_an) = fast_sin_cosf(an);
    let bx = r_out * rf * s_an;
    let by = r_out * rf * c_an;
    let d_seg = sd_segment(fpx, fpy, 0.0, ay, bx, by);
    let cross = bx * (fpy - ay) - (by - ay) * fpx;
    let signed = if cross > 0.0 { d_seg } else { -d_seg };
    signed - r_tip
}

pub(super) fn sd_asymmetric_cut_card(px: f32, py: f32, hx: f32, hy: f32, cuts: [f32; 4]) -> f32 {
    let max_c = (hx.min(hy) - 0.25).max(0.0);
    let c_tl = sanitize_nonneg(cuts[0]).min(max_c);
    let c_tr = sanitize_nonneg(cuts[1]).min(max_c);
    let c_br = sanitize_nonneg(cuts[2]).min(max_c);
    let c_bl = sanitize_nonneg(cuts[3]).min(max_c);

    let sum_h = hx + hy;
    let d_tl = (-px - py - (sum_h - c_tl)) * FRAC_1_SQRT_2;
    let d_tr = (px - py - (sum_h - c_tr)) * FRAC_1_SQRT_2;
    let d_br = (px + py - (sum_h - c_br)) * FRAC_1_SQRT_2;
    let d_bl = (-px + py - (sum_h - c_bl)) * FRAC_1_SQRT_2;

    let qx = px.abs();
    let qy = py.abs();
    let d_in = (qx - hx)
        .max(qy - hy)
        .max(d_tl.max(d_tr).max(d_br.max(d_bl)));
    if d_in <= 0.0 {
        return d_in;
    }

    let c_q = match (px >= 0.0, py >= 0.0) {
        (false, false) => c_tl,
        (true, false) => c_tr,
        (true, true) => c_br,
        (false, true) => c_bl,
    };
    if qx <= hx - c_q {
        qy - hy
    } else if qy <= hy - c_q {
        qx - hx
    } else {
        sd_segment(qx, qy, hx - c_q, hy, hx, hy - c_q)
    }
}

pub(super) fn sd_chevron_banner(
    px: f32,
    py: f32,
    hx: f32,
    hy: f32,
    point_px: f32,
    tail_notch_px: f32,
    radius_px: f32,
) -> f32 {
    let r = sanitize_nonneg(radius_px).min(0.40 * hx.min(hy));
    let hx_in = (hx - r).max(1.0);
    let hy_in = (hy - r).max(0.5);

    let raw_point = sanitize_finite(point_px);
    let dir = if raw_point < 0.0 { -1.0 } else { 1.0 };
    let mut tip = raw_point.abs().min(1.25 * hx_in);
    let mut notch = sanitize_nonneg(tail_notch_px).min(0.85 * hx_in);
    let max_span = (2.0 * hx_in - 1.0).max(0.0);
    let span = tip + notch;
    if span > max_span && span > 1e-5 {
        let scale = max_span / span;
        tip *= scale;
        notch *= scale;
    }

    let qx = px * dir;
    let qy = py.abs();
    let v0_x = -hx_in + notch;
    let v1_x = -hx_in;
    let v2_x = hx_in - tip;
    let v3_x = hx_in;

    let d_tail = sd_segment(qx, qy, v0_x, 0.0, v1_x, hy_in);
    let d_top = fast_hypotf(qx - qx.clamp(v1_x, v2_x), qy - hy_in);
    let d_nose = sd_segment(qx, qy, v2_x, hy_in, v3_x, 0.0);
    let dist = d_tail.min(d_top).min(d_nose);

    let y_frac = (qy / hy_in).clamp(0.0, 1.0);
    let x_left = -hx_in + notch * (1.0 - y_frac);
    let x_right = hx_in - tip * y_frac;
    let inside = qy <= hy_in && qx >= x_left && qx <= x_right;
    let signed = if inside { -dist } else { dist };
    signed - r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contour::ShapeContour;

    fn naive_rounded_box(px: f32, py: f32, hx: f32, hy: f32, r: f32) -> f32 {
        let rc = r.clamp(0.0, hx.min(hy));
        let qx = px.abs() - (hx - rc);
        let qy = py.abs() - (hy - rc);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rc
    }

    #[test]
    fn optimized_sdf_fast_paths_match_reference_and_survive_extreme_coords() {
        let half = [120.0_f32, 64.0_f32];
        for ix in -140_i32..=140 {
            if ix % 14 != 0 {
                continue;
            }
            for iy in -80_i32..=80 {
                if iy % 10 != 0 {
                    continue;
                }
                let px = ix as f32;
                let py = iy as f32;
                let fast_box = sd_rounded_box(px, py, half[0], half[1], 14.0);
                let ref_box = naive_rounded_box(px, py, half[0], half[1], 14.0);
                assert!(
                    (fast_box - ref_box).abs() < 1e-4,
                    "rounded box mismatch at ({px}, {py}): {fast_box} vs {ref_box}"
                );

                // Squircle n=4.0 fast path vs powf reference
                let fast_sq4 = sd_squircle(px, py, half[0], half[1], 18.0, 4.0);
                let qx = px.abs() - (half[0] - 18.0);
                let qy = py.abs() - (half[1] - 18.0);
                let ref_sq4 = if qx > 0.0 && qy > 0.0 {
                    (qx.powf(4.0) + qy.powf(4.0)).powf(0.25) - 18.0
                } else {
                    qx.max(qy) - 18.0
                };
                assert!(
                    (fast_sq4 - ref_sq4).abs() < 1e-3,
                    "squircle n=4 mismatch at ({px}, {py}): {fast_sq4} vs {ref_sq4}"
                );
            }
        }

        let all_15 = [
            ShapeContour::Rect,
            ShapeContour::RoundedRect { radius_px: 12.0 },
            ShapeContour::Pill,
            ShapeContour::Circle,
            ShapeContour::SlantedParallelogram {
                skew_tan: 0.25,
                radius_px: 6.0,
            },
            ShapeContour::stepped_ziggurat(3, 10.0),
            ShapeContour::ChamferedOctagon { chamfer_px: 12.0 },
            ShapeContour::SunburstArch {
                arch_height_ratio: 0.35,
                radius_px: 8.0,
            },
            ShapeContour::TicketNotch {
                notch_radius_px: 8.0,
                radius_px: 10.0,
            },
            ShapeContour::AnnularSector {
                inner_r_ratio: 0.45,
                start_rad: -1.0,
                sweep_rad: 2.2,
                gap_px: 4.0,
            },
            ShapeContour::HandDrawnRibbon {
                taper: 0.22,
                wave_amp_px: 3.0,
            },
            ShapeContour::RegularStar {
                points: 5,
                inner_ratio: 0.44,
                radius_px: 2.0,
            },
            ShapeContour::squircle(16.0),
            ShapeContour::diagonal_dossier(16.0),
            ShapeContour::chevron_banner(18.0, 10.0, 3.0),
        ];

        let extreme_pts = [
            [0.0, 0.0],
            [-0.0, 0.0],
            [1e-25, -1e-25],
            [1e15, -1e15],
            [f32::MAX, f32::MIN],
            [f32::NAN, f32::INFINITY],
        ];
        for contour in all_15 {
            for pt in extreme_pts {
                let d = contour.signed_distance(pt, [200.0, 80.0]);
                assert!(!d.is_nan(), "Contour {contour:?} returned NaN at {pt:?}");
            }
        }
    }

    #[test]
    fn all_14_lipschitz_contours_satisfy_translucent_shadow_reach_guard() {
        let contours = [
            ShapeContour::Rect,
            ShapeContour::RoundedRect { radius_px: 12.0 },
            ShapeContour::Pill,
            ShapeContour::Circle,
            ShapeContour::SlantedParallelogram {
                skew_tan: 0.25,
                radius_px: 6.0,
            },
            ShapeContour::stepped_ziggurat(3, 10.0),
            ShapeContour::ChamferedOctagon { chamfer_px: 12.0 },
            ShapeContour::SunburstArch {
                arch_height_ratio: 0.35,
                radius_px: 8.0,
            },
            ShapeContour::TicketNotch {
                notch_radius_px: 8.0,
                radius_px: 10.0,
            },
            ShapeContour::AnnularSector {
                inner_r_ratio: 0.45,
                start_rad: -1.0,
                sweep_rad: 2.2,
                gap_px: 4.0,
            },
            ShapeContour::RegularStar {
                points: 5,
                inner_ratio: 0.44,
                radius_px: 2.0,
            },
            ShapeContour::squircle(16.0),
            ShapeContour::diagonal_dossier(16.0),
            ShapeContour::chevron_banner(18.0, 10.0, 3.0),
        ];
        let size = [120.0_f32, 80.0_f32];
        let s_aa = 3.0_f32;
        for contour in contours {
            assert_ne!(contour.pack_shader_params().kind_id, 10);
            for &(ox, oy) in &[(6.0_f32, 6.0_f32), (-8.0, 5.0), (0.0, 4.0)] {
                let s_reach = ox.hypot(oy) + s_aa + 1.0;
                for ix in -60_i32..=60 {
                    if ix % 6 != 0 {
                        continue;
                    }
                    for iy in -40_i32..=40 {
                        if iy % 5 != 0 {
                            continue;
                        }
                        let p = [ix as f32, iy as f32];
                        let d = contour.signed_distance(p, size);
                        let d_sh = contour.signed_distance([p[0] - ox, p[1] - oy], size);
                        if d <= -s_reach {
                            assert!(
                                d_sh <= -s_aa,
                                "interior shadow skip violated on {contour:?} at {p:?}: d={d}, d_sh={d_sh}"
                            );
                        } else if d >= s_reach {
                            assert!(
                                d_sh >= s_aa,
                                "exterior shadow skip violated on {contour:?} at {p:?}: d={d}, d_sh={d_sh}"
                            );
                        }
                    }
                }
            }
        }
    }
}
