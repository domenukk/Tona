/*! ---
name: contour_sdf
description: Shared analytical 2D SDF silhouette library mirroring all 16 ShapeContour variants
fallback: required
params:
  - MAX_ZIGGURAT_STEPS = f32(1.0..=8.0) := 4.0
  - MAX_STAR_POINTS = f32(3.0..=32.0) := 16.0
test-matrix:
  - { MAX_ZIGGURAT_STEPS: 4.0, MAX_STAR_POINTS: 16.0 }
--- */
//!include "math_consts"
//!include "sdf_primitives"

fn sd_rounded_box_r(p: vec2<f32>, half_size: vec2<f32>, radius_px: f32) -> f32 {
    let r = clamp(radius_px, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2<f32>(r);
    return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn sd_squircle(p: vec2<f32>, half_size: vec2<f32>, radius_px: f32, power: f32) -> f32 {
    let min_h = min(half_size.x, half_size.y);
    let r = clamp(max(radius_px, 0.0), 0.0, min_h);
    if r <= 1e-4 {
        return sd_rounded_box_r(p, half_size, 0.0);
    }
    let n = clamp(power, 2.0, 8.0);
    let q = abs(p) - (half_size - vec2<f32>(r));
    if q.x > 0.0 && q.y > 0.0 {
        if abs(n - 4.0) <= 1e-4 {
            let q2 = q * q;
            return sqrt(sqrt(dot(q2, q2))) - r;
        }
        if abs(n - 2.0) <= 1e-4 {
            return length(q) - r;
        }
        let lp = pow(pow(q.x, n) + pow(q.y, n), 1.0 / n);
        return lp - r;
    }
    return max(q.x, q.y) - r;
}

fn sd_slanted_parallelogram(
    p: vec2<f32>,
    half_size: vec2<f32>,
    skew_tan: f32,
    radius_px: f32,
) -> f32 {
    let hx = half_size.x;
    let hy = half_size.y;
    let r = min(max(radius_px, 0.0), 0.45 * min(hx, hy));
    let he = max(hy - r, 0.5);
    let max_sk = max(hx - r - 1.0, 0.0);
    let sk = clamp(clamp(skew_tan, -1.5, 1.5) * he, -max_sk, max_sk);
    let wi = max(hx - r - abs(sk), 0.5);

    var q = vec2<f32>(p.x, -p.y);
    if q.y < 0.0 {
        q = -q;
    }
    var w = q - vec2<f32>(sk, he);
    w.x -= clamp(w.x, -wi, wi);
    var d_sq = dot(w, w);
    var d_in = -w.y;

    let s = q.x * he - q.y * sk;
    if s < 0.0 {
        q = -q;
    }
    var v = q - vec2<f32>(wi, 0.0);
    let e = vec2<f32>(sk, he);
    let e_dot = dot(e, e);
    let t = select(0.0, clamp(dot(v, e) / max(e_dot, 1e-12), -1.0, 1.0), e_dot > 1e-12);
    v -= e * t;

    let d2_sq = dot(v, v);
    let d2_in = wi * he - abs(s);
    d_sq = min(d_sq, d2_sq);
    d_in = min(d_in, d2_in);
    let dist = sqrt(max(d_sq, 0.0));
    let signed = select(-dist, dist, d_in < 0.0);
    return signed - r;
}

fn sd_stepped_ziggurat(
    p: vec2<f32>,
    half_size: vec2<f32>,
    steps_f: f32,
    step_inset_px: f32,
) -> f32 {
    let hx = half_size.x;
    let hy = half_size.y;
    let n = clamp(round(steps_f), 1.0, MAX_ZIGGURAT_STEPS);
    let inset = min(max(step_inset_px, 0.0), max(hx - 1.0, 0.0) / n);
    let step_h = min(inset * 0.72, (0.84 * hy) / n);

    let n_i = i32(n);
    var best = 1e9;
    for (var k: i32 = 0; k <= n_i; k = k + 1) {
        let kf = f32(k);
        let tier_hx = max(hx - kf * inset, 1.0);
        let y_top = -hy + (n - kf) * step_h;
        let cy = 0.5 * (y_top + hy);
        let tier_hy = max(0.5 * (hy - y_top), 0.5);
        let d = sd_rounded_box_r(vec2<f32>(p.x, p.y - cy), vec2<f32>(tier_hx, tier_hy), 0.0);
        best = min(best, d);
    }
    return best;
}

fn sd_chamfered_octagon(p: vec2<f32>, half_size: vec2<f32>, chamfer_px: f32) -> f32 {
    let hx = half_size.x;
    let hy = half_size.y;
    let c = min(max(chamfer_px, 0.0), max(min(hx, hy) - 0.25, 0.0));
    let q = abs(p);
    let d_diag = (q.x + q.y - (hx + hy - c)) * FRAC_1_SQRT_2;
    let d_in = max(max(q.x - hx, q.y - hy), d_diag);
    if d_in <= 0.0 {
        return d_in;
    }
    if q.x <= hx - c {
        return q.y - hy;
    }
    if q.y <= hy - c {
        return q.x - hx;
    }
    return sd_segment_2d(q, vec2<f32>(hx - c, hy), vec2<f32>(hx, hy - c));
}

fn sd_sunburst_arch(
    p: vec2<f32>,
    half_size: vec2<f32>,
    arch_height_ratio: f32,
    radius_px: f32,
) -> f32 {
    let hx = half_size.x;
    let hy = half_size.y;
    let r_base = min(max(radius_px, 0.0), 0.45 * min(hx, hy));
    let ratio = clamp(arch_height_ratio, 0.05, 0.75);
    let max_a = max(min(hx, max(2.0 * hy - r_base - 1.0, 1.0)), 1.0);
    let a = clamp(ratio * 2.0 * hy, 1.0, max_a);
    let cap_r = (hx * hx + a * a) / (2.0 * a);
    let cy = -hy + cap_r;
    let y_spring = -hy + a;

    let r = select(0.0, r_base, p.y > 0.0);
    let q = abs(p) - (half_size - vec2<f32>(r));
    let d_box = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r;
    let d_arch = length(vec2<f32>(p.x, min(p.y, y_spring) - cy)) - cap_r;
    return max(d_box, d_arch);
}

fn sd_ticket_notch(
    p: vec2<f32>,
    half_size: vec2<f32>,
    notch_radius_px: f32,
    radius_px: f32,
) -> f32 {
    let hx = half_size.x;
    let hy = half_size.y;
    let r = min(max(radius_px, 0.0), 0.45 * min(hx, hy));
    let nr = min(max(notch_radius_px, 0.0), min(0.45 * hx, 0.65 * hy));
    let d_box = sd_rounded_box_r(p, half_size, r);
    if nr <= 1e-4 {
        return d_box;
    }
    let d_notch = length(vec2<f32>(abs(p.x) - hx, p.y)) - nr;
    return max(d_box, -d_notch);
}

fn sd_annular_sector(
    p: vec2<f32>,
    half_size: vec2<f32>,
    inner_r_ratio: f32,
    start_rad: f32,
    sweep_rad: f32,
    gap_px: f32,
) -> f32 {
    let raw_outer_r = min(half_size.x, half_size.y);
    let raw_inner_r = raw_outer_r * clamp(inner_r_ratio, 0.0, 0.96);
    let sweep = clamp(sweep_rad, 0.0, TAU);
    if sweep <= 1e-4 {
        return 1e6;
    }
    let r_dist = length(p);
    let raw_d_ring = max(r_dist - raw_outer_r, raw_inner_r - r_dist);
    if sweep >= TAU - 1e-4 {
        return raw_d_ring;
    }

    let safe_gap = min(max(gap_px, 0.0), raw_outer_r * 0.45);
    let band_w = max(raw_outer_r - raw_inner_r, 0.0);
    let corner_r = min(min(safe_gap * 0.80, band_w * 0.22), 4.5);
    let outer_r = max(raw_outer_r - corner_r, 1.0);
    let inner_r = min(raw_inner_r + corner_r, outer_r);
    let d_ring = max(r_dist - outer_r, inner_r - r_dist);

    let half_sweep = 0.5 * sweep;
    let mid = start_rad + half_sweep;
    let cm = cos(mid);
    let sm = sin(mid);
    let rx = p.x * cm + p.y * sm;
    let ry = abs(-p.x * sm + p.y * cm);

    let sc_x = cos(half_sweep);
    let sc_y = sin(half_sweep);
    let half_gap = 0.5 * safe_gap + corner_r;
    let u = rx * sc_x + ry * sc_y;
    let v = ry * sc_x - rx * sc_y;
    let v_eff = v + half_gap;

    if sc_x < 0.0 {
        let d_excl = select(length(vec2<f32>(min(u, 0.0), -v)), -v, v >= 0.0);
        return max(d_ring, half_gap - d_excl) - corner_r;
    }

    let u_apex = select(outer_r, half_gap * sc_x / max(sc_y, 1e-5), sc_y > 1e-5);
    let t_in = max(sqrt(max(inner_r * inner_r - half_gap * half_gap, 0.0)), u_apex);
    let t_out = max(sqrt(max(outer_r * outer_r - half_gap * half_gap, 0.0)), t_in);
    let u_clamped = clamp(u, t_in, t_out);
    let d_ray_seg = length(vec2<f32>(u - u_clamped, v_eff));

    if v_eff > 0.0 {
        return d_ray_seg - corner_r;
    }
    if d_ring <= 0.0 {
        return max(d_ring, v_eff) - corner_r;
    }
    if (r_dist > outer_r && v * t_out > -half_gap * u)
        || (r_dist < inner_r && v * t_in > -half_gap * u)
    {
        return d_ray_seg - corner_r;
    }
    return d_ring - corner_r;
}

fn sd_rounded_arc(
    p: vec2<f32>,
    half_size: vec2<f32>,
    inner_r_ratio: f32,
    start_rad: f32,
    sweep_rad: f32,
) -> f32 {
    let outer_r = min(half_size.x, half_size.y);
    let inner_r = outer_r * clamp(inner_r_ratio, 0.0, 0.96);
    let sweep = clamp(sweep_rad, 0.0, TAU);
    if sweep <= 1e-4 {
        return 1e6;
    }
    let ra = 0.5 * (outer_r + inner_r);
    let rb = 0.5 * (outer_r - inner_r);
    let r_dist = length(p);
    if sweep >= TAU - 1e-4 {
        return abs(r_dist - ra) - rb;
    }

    let half_sweep = 0.5 * sweep;
    let cap_ang = asin(clamp(rb / max(ra, 1e-4), 0.0, 1.0));
    let eff_half = max(half_sweep - cap_ang, 0.0);
    let mid = start_rad + half_sweep;
    let cm = cos(mid);
    let sm = sin(mid);
    let rx = p.x * cm + p.y * sm;
    let ry = abs(-p.x * sm + p.y * cm);

    let sc = vec2<f32>(cos(eff_half), sin(eff_half));
    if ry * sc.x > rx * sc.y {
        return length(vec2<f32>(rx, ry) - ra * sc) - rb;
    }
    return abs(length(vec2<f32>(rx, ry)) - ra) - rb;
}

fn sd_hand_drawn_ribbon(
    p: vec2<f32>,
    half_size: vec2<f32>,
    taper: f32,
    wave_amp_px: f32,
) -> f32 {
    let hx = half_size.x;
    let hy = half_size.y;
    let taper_c = clamp(taper, 0.0, 0.85);
    let amp = min(max(wave_amp_px, 0.0), 0.35 * hy);
    let nx = clamp(p.x / max(hx, 1.0), -1.0, 1.0);
    let wave_y = amp * (0.65 * sin(nx * PI + 0.45) + 0.35 * sin(nx * TAU - 0.9));
    let local_hy = max((hy - amp) * (1.0 - 0.32 * taper_c * nx * nx), 1.0);
    let skew = 0.24 * taper_c;
    let core_hx = max(hx - local_hy * skew, 1.0);
    let dy_wave = p.y - wave_y;
    let dx = (abs(p.x + dy_wave * skew) - core_hx) / length(vec2<f32>(1.0, skew));
    let dy = abs(dy_wave) - local_hy;
    return length(max(vec2<f32>(dx, dy), vec2<f32>(0.0))) + min(max(dx, dy), 0.0);
}

fn sd_regular_star(
    p: vec2<f32>,
    half_size: vec2<f32>,
    points_f: f32,
    inner_ratio: f32,
    radius_px: f32,
) -> f32 {
    let nf = clamp(round(points_f), 3.0, MAX_STAR_POINTS);
    let min_half = min(half_size.x, half_size.y);
    let r_tip = min(max(radius_px, 0.0), 0.25 * min_half);
    let r_out = max(min_half - r_tip, 1.0);
    let rf = clamp(inner_ratio, 0.18, 0.85);

    let qx = p.x;
    let qy = -p.y;
    let an = PI / nf;
    let two_an = 2.0 * an;
    let a = atan2(qx, qy);
    let shifted = a + an;
    let wrapped = shifted - two_an * floor(shifted / two_an);
    let fa = abs(wrapped - an);
    let r = length(vec2<f32>(qx, qy));
    let fp = vec2<f32>(r * sin(fa), r * cos(fa));

    let a_pt = vec2<f32>(0.0, r_out);
    let b_pt = vec2<f32>(r_out * rf * sin(an), r_out * rf * cos(an));
    let d_seg = sd_segment_2d(fp, a_pt, b_pt);
    let cross = b_pt.x * (fp.y - a_pt.y) - (b_pt.y - a_pt.y) * fp.x;
    let signed = select(-d_seg, d_seg, cross > 0.0);
    return signed - r_tip;
}

fn sd_asymmetric_cut_card(p: vec2<f32>, half_size: vec2<f32>, cuts: vec4<f32>) -> f32 {
    let hx = half_size.x;
    let hy = half_size.y;
    let max_c = max(min(hx, hy) - 0.25, 0.0);
    let c = clamp(max(cuts, vec4<f32>(0.0)), vec4<f32>(0.0), vec4<f32>(max_c));
    let sum_h = hx + hy;
    let d_tl = (-p.x - p.y - (sum_h - c.x)) * FRAC_1_SQRT_2;
    let d_tr = (p.x - p.y - (sum_h - c.y)) * FRAC_1_SQRT_2;
    let d_br = (p.x + p.y - (sum_h - c.z)) * FRAC_1_SQRT_2;
    let d_bl = (-p.x + p.y - (sum_h - c.w)) * FRAC_1_SQRT_2;

    let q = abs(p);
    let d_diag = max(max(d_tl, d_tr), max(d_br, d_bl));
    let d_in = max(max(q.x - hx, q.y - hy), d_diag);
    if d_in <= 0.0 {
        return d_in;
    }

    let c_top = select(c.x, c.y, p.x >= 0.0);
    let c_bot = select(c.w, c.z, p.x >= 0.0);
    let c_q = select(c_top, c_bot, p.y >= 0.0);
    if q.x <= hx - c_q {
        return q.y - hy;
    }
    if q.y <= hy - c_q {
        return q.x - hx;
    }
    return sd_segment_2d(q, vec2<f32>(hx - c_q, hy), vec2<f32>(hx, hy - c_q));
}

fn sd_chevron_banner(
    p: vec2<f32>,
    half_size: vec2<f32>,
    point_px: f32,
    tail_notch_px: f32,
    radius_px: f32,
) -> f32 {
    let hx = half_size.x;
    let hy = half_size.y;
    let r = min(max(radius_px, 0.0), 0.40 * min(hx, hy));
    let hx_in = max(hx - r, 1.0);
    let hy_in = max(hy - r, 0.5);

    let dir = select(1.0, -1.0, point_px < 0.0);
    var tip = min(abs(point_px), 1.25 * hx_in);
    var notch = min(max(tail_notch_px, 0.0), 0.85 * hx_in);
    let max_span = max(2.0 * hx_in - 1.0, 0.0);
    let span = tip + notch;
    if span > max_span && span > 1e-5 {
        let scale = max_span / span;
        tip *= scale;
        notch *= scale;
    }

    let q = vec2<f32>(p.x * dir, abs(p.y));
    let v0 = vec2<f32>(-hx_in + notch, 0.0);
    let v1 = vec2<f32>(-hx_in, hy_in);
    let v2 = vec2<f32>(hx_in - tip, hy_in);
    let v3 = vec2<f32>(hx_in, 0.0);

    let d_tail = sd_segment_2d(q, v0, v1);
    let d_top = length(vec2<f32>(q.x - clamp(q.x, v1.x, v2.x), q.y - hy_in));
    let d_nose = sd_segment_2d(q, v2, v3);
    let dist = min(min(d_tail, d_top), d_nose);

    let y_frac = clamp(q.y / hy_in, 0.0, 1.0);
    let x_left = -hx_in + notch * (1.0 - y_frac);
    let x_right = hx_in - tip * y_frac;
    let inside = q.y <= hy_in && q.x >= x_left && q.x <= x_right;
    let signed = select(dist, -dist, inside);
    return signed - r;
}

fn eval_contour_sdf(p: vec2<f32>, half_size: vec2<f32>, kind_id: i32, params: vec4<f32>) -> f32 {
    switch kind_id {
        case 0: { return sd_rounded_box_r(p, half_size, 0.0); }
        case 1: { return sd_rounded_box_r(p, half_size, params.x); }
        case 2: { return sd_rounded_box_r(p, half_size, min(half_size.x, half_size.y)); }
        case 3: { return length(p) - min(half_size.x, half_size.y); }
        case 4: { return sd_slanted_parallelogram(p, half_size, params.x, params.y); }
        case 5: { return sd_stepped_ziggurat(p, half_size, params.x, params.y); }
        case 6: { return sd_chamfered_octagon(p, half_size, params.x); }
        case 7: { return sd_sunburst_arch(p, half_size, params.x, params.y); }
        case 8: { return sd_ticket_notch(p, half_size, params.x, params.y); }
        case 9: { return sd_annular_sector(p, half_size, params.x, params.y, params.z, params.w); }
        case 10: { return sd_hand_drawn_ribbon(p, half_size, params.x, params.y); }
        case 11: { return sd_regular_star(p, half_size, params.x, params.y, params.z); }
        case 12: { return sd_squircle(p, half_size, params.x, params.y); }
        case 13: { return sd_asymmetric_cut_card(p, half_size, params); }
        case 14: { return sd_chevron_banner(p, half_size, params.x, params.y, params.z); }
        case 15: { return sd_rounded_arc(p, half_size, params.x, params.y, params.z); }
        default: { return sd_rounded_box_r(p, half_size, params.x); }
    }
}
