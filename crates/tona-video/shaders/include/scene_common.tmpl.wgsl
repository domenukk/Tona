/*! ---
name: scene_common
description: "Shared math, noise, spectrum sampling, color theme grading, and coupled 3D domain-warp transition helpers for Pass-1 background shaders."
--- */

const PI: f32 = 3.14159265;
const TAU: f32 = 6.28318530;

fn iq_palette(t: f32, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    return a + b * cos(TAU * (c * t + d));
}

fn read_spectrum_bin(bin_idx: u32) -> f32 {
    let clamped = min(bin_idx, 63u);
    return u.spectrum_bins[clamped >> 2u][clamped & 3u];
}

fn sample_spectrum_smooth(norm_freq: f32) -> f32 {
    let f = clamp(norm_freq, 0.0, 1.0) * 63.0;
    let i0 = u32(floor(f));
    return mix(read_spectrum_bin(i0), read_spectrum_bin(min(i0 + 1u, 63u)), fract(f));
}

fn rotate_2d(p: vec2<f32>, angle: f32) -> vec2<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

fn fold_kaleidoscope(p: vec2<f32>, segments: f32) -> vec2<f32> {
    if segments <= 1.5 { return p; }
    let r = length(p);
    let sector = TAU / max(segments, 2.0);
    let a = abs(fract(atan2(p.y, p.x) / sector + 0.5) - 0.5) * sector;
    return vec2<f32>(cos(a), sin(a)) * r;
}

fn hash21(p_in: vec2<f32>) -> f32 {
    var p = fract(p_in * vec2<f32>(234.34, 435.345));
    p += dot(p, p + 34.23);
    return fract(p.x * p.y);
}

fn noise2d(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u_f = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(hash21(i), hash21(i + vec2<f32>(1.0, 0.0)), u_f.x),
        mix(hash21(i + vec2<f32>(0.0, 1.0)), hash21(i + vec2<f32>(1.0, 1.0)), u_f.x),
        u_f.y,
    );
}

fn fbm2d_step(p: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(1.7411484 * p.x - 1.0436959 * p.y + 1.7, 1.0436959 * p.x + 1.7411484 * p.y + 9.2);
}

fn fbm2d_3(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var val = 0.5 * noise2d(p);
    p = fbm2d_step(p); val += 0.25 * noise2d(p);
    p = fbm2d_step(p); val += 0.125 * noise2d(p);
    return val;
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = clamp(0.5 + 0.5 * (b - a) / max(k, 0.001), 0.0, 1.0);
    return mix(b, a, h) - k * h * (1.0 - h);
}

fn apply_color_theme(col: vec3<f32>, theme_id: u32) -> vec3<f32> {
    if theme_id == 0u { return col; }
    let luma = dot(col, vec3<f32>(0.2126, 0.7152, 0.0722));
    switch theme_id {
        case 1u: { return mix(vec3<f32>(luma * 1.15, luma * 0.25, luma * 1.35), col * vec3<f32>(1.15, 0.92, 1.25), 0.65); }
        case 2u: { return vec3<f32>(luma * 0.18 + col.x * 0.12, luma * 1.28 + col.y * 0.25, luma * 0.58 + col.z * 0.18); }
        case 3u: { return vec3<f32>(luma * 1.42 + col.x * 0.25, luma * 0.88 + col.y * 0.15, luma * 0.24); }
        case 4u: { return vec3<f32>(luma * 0.35 + col.z * 0.15, luma * 0.98 + col.y * 0.22, luma * 1.48 + col.x * 0.25); }
        case 5u: { return vec3<f32>(luma * 0.88 + col.x * 0.32, luma * 0.22 + col.y * 0.10, luma * 1.45 + col.z * 0.30); }
        case 6u: { return vec3<f32>(luma * 1.05, luma * 1.08, luma * 1.14); }
        case 7u: { return vec3<f32>(luma * 1.52 + col.x * 0.28, luma * 0.38 + col.y * 0.12, luma * 0.16 + col.z * 0.08); }
        default: { return col; }
    }
}

fn resolve_transition_mode(raw_mode: u32, preset_a: u32, preset_b: u32) -> u32 {
    if raw_mode >= 1u && raw_mode <= 5u { return raw_mode; }
    return 1u + ((preset_a * 3u + preset_b * 5u) % 5u);
}

fn warp_transition_domain(p_in: vec2<f32>, morph_signed: f32, eff_mode: u32, ts: f32) -> vec2<f32> {
    if abs(morph_signed) < 0.001 { return p_in; }
    let is_outgoing = morph_signed < 0.0;
    let t = clamp(abs(morph_signed), 0.0, 1.0);
    let w = select(1.0 - t, t, is_outgoing);
    let s_dir = select(-1.0, 1.0, is_outgoing);
    let r = length(p_in);
    var p = p_in;
    switch eff_mode {
        case 1u: {
            let scale = select(1.0 + 0.85 * w * w, 1.0 / (1.0 + 0.78 * w * w), is_outgoing);
            let twist = s_dir * 0.55 * w * w / (1.0 + r * r * 1.4);
            p = rotate_2d(p * scale, twist);
        }
        case 2u: {
            let scale = select(1.0 + 0.18 * w * w, 1.0 / (1.0 + 0.18 * w * w), is_outgoing);
            p = p * scale;
        }
        case 3u: {
            let swirl = s_dir * 2.35 * w * w * exp(-r * 0.65);
            let zoom_mod = 1.0 + s_dir * 0.22 * w * sin(r * 2.5 - ts * 1.5);
            p = rotate_2d(p * zoom_mod, swirl);
        }
        case 4u: {
            let wave_r = t * 1.85;
            let dr = r - wave_r;
            let refr = 0.14 * sin(dr * 16.0) * exp(-dr * dr * 14.0) * (1.0 - abs(2.0 * t - 1.0));
            let dir = p / max(r, 0.001);
            p += dir * refr * s_dir;
        }
        default: {
            let envelope = 4.0 * t * (1.0 - t);
            p += vec2<f32>(sin(p.y * 4.5 + ts * 1.4), cos(p.x * 4.5 - ts * 1.2)) * (0.11 * envelope * s_dir);
        }
    }
    return p;
}

fn composite_scene_transition(
    col_a: vec3<f32>,
    col_b: vec3<f32>,
    p_raw: vec2<f32>,
    morph_t: f32,
    eff_mode: u32,
    bass_pulse: f32,
    transient_kick: f32,
    ts: f32,
) -> vec3<f32> {
    let t = clamp(morph_t, 0.0, 1.0);
    let s_t = smoothstep(0.0, 1.0, t);
    let r = length(p_raw);
    let angle = atan2(p_raw.y, p_raw.x);
    let env_bell = 4.0 * t * (1.0 - t);
    var alpha = s_t;
    var rim_glow = vec3<f32>(0.0);

    switch eff_mode {
        case 1u: {
            let fil = 0.08 * sin(angle * 6.0 + ts * 2.2) + 0.05 * cos(angle * 11.0 - ts * 1.7);
            let portal_r = s_t * 1.95 - 0.18 + fil * env_bell;
            let edge_d = r - portal_r;
            let spatial_a = smoothstep(0.32, -0.32, edge_d);
            alpha = clamp(mix(s_t, spatial_a, 0.72), 0.0, 1.0);
            let ring = exp(-abs(edge_d) * 14.0) * env_bell;
            rim_glow = mix(vec3<f32>(0.22, 0.95, 1.45), vec3<f32>(1.35, 0.42, 1.15), 0.5 + 0.5 * sin(angle * 3.0 + ts)) * ring * (0.65 + 0.45 * bass_pulse);
        }
        case 2u: {
            let luma_a = dot(col_a, vec3<f32>(0.2126, 0.7152, 0.0722));
            let luma_b = dot(col_b, vec3<f32>(0.2126, 0.7152, 0.0722));
            let luma_bias = clamp((luma_b - luma_a) * 0.22 * env_bell, -0.20, 0.20);
            alpha = smoothstep(0.0, 1.0, clamp(s_t + luma_bias, 0.0, 1.0));
        }
        case 3u: {
            let spiral_wave = sin(angle * 3.0 - r * 4.2 + ts * 2.8) * 0.5 + 0.5;
            let v_mask = smoothstep(0.0, 1.0, s_t * 1.35 - (1.0 - s_t) * 0.35 + (spiral_wave - 0.5) * 0.38 * env_bell);
            alpha = clamp(mix(s_t, v_mask, 0.70), 0.0, 1.0);
            let crest = exp(-abs(alpha - 0.5) * 9.0) * env_bell * 0.45;
            rim_glow = vec3<f32>(0.38, 0.88, 1.38) * crest * (0.6 + 0.4 * transient_kick);
        }
        case 4u: {
            let wave_r = s_t * 2.05 - 0.12;
            let edge_d = r - wave_r;
            let wave_a = smoothstep(0.26, -0.26, edge_d);
            alpha = clamp(mix(s_t, wave_a, 0.76), 0.0, 1.0);
            let shock_ring = exp(-abs(edge_d) * 18.0) * env_bell;
            rim_glow = vec3<f32>(0.45, 1.15, 1.48) * shock_ring * (0.75 + 0.55 * transient_kick);
        }
        default: {
            let n_val = fbm2d_3(p_raw * 2.2 + vec2<f32>(ts * 0.25, -ts * 0.18));
            let luma_b = dot(col_b, vec3<f32>(0.2126, 0.7152, 0.0722));
            let field = clamp(0.65 * n_val + 0.35 * clamp(luma_b, 0.0, 1.0), 0.0, 1.0);
            let melt_a = smoothstep(field - 0.28, field + 0.28, s_t * 1.36 - 0.18);
            alpha = clamp(mix(s_t, melt_a, 0.72), 0.0, 1.0);
            let ember = exp(-abs(alpha - 0.5) * 11.0) * env_bell;
            rim_glow = vec3<f32>(1.38, 0.62, 0.24) * ember * (0.55 + 0.45 * bass_pulse);
        }
    }
    return mix(col_a, col_b, alpha) + rim_glow;
}
