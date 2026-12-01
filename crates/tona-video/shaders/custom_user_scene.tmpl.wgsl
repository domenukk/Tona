/*! ---
name: custom_user_scene
description: "User-codable Tona 2D pixel and 3D SDF raymarching compute shader template (Preset 16, #custom)."
params:
  - WORKGROUP_SIZE_X = u32 := 16
  - WORKGROUP_SIZE_Y = u32 := 16
  - HAS_CUSTOM_2D = bool := false
  - HAS_CUSTOM_SDF = bool := false
test-matrix:
  - { WORKGROUP_SIZE_X: 16, WORKGROUP_SIZE_Y: 16, HAS_CUSTOM_2D: false, HAS_CUSTOM_SDF: false }
  - { WORKGROUP_SIZE_X: 16, WORKGROUP_SIZE_Y: 16, HAS_CUSTOM_2D: true, HAS_CUSTOM_SDF: false }
  - { WORKGROUP_SIZE_X: 16, WORKGROUP_SIZE_Y: 16, HAS_CUSTOM_2D: false, HAS_CUSTOM_SDF: true }
  - { WORKGROUP_SIZE_X: 16, WORKGROUP_SIZE_Y: 16, HAS_CUSTOM_2D: true, HAS_CUSTOM_SDF: true }
--- */

//!include "include/visual_uniforms.tmpl.wgsl"

@group(0) @binding(0) var<uniform> u: GpuVisualUniforms;
@group(0) @binding(1) var<storage, read_write> hdr_canvas: array<vec4<f32>>;

const PI: f32 = 3.14159265;
const TAU: f32 = 6.28318530;
const PHI: f32 = 1.61803398;
const VS_HAS_CUSTOM_2D: bool = HAS_CUSTOM_2D;
const VS_HAS_CUSTOM_SDF: bool = HAS_CUSTOM_SDF;
// Distance reported by an empty `sdf:` hook (beyond the raymarch far plane).
const VS_SDF_MISS_DISTANCE: f32 = 100.0;
// Shader-space height of the viewport (`p.y` spans -1..1 at zoom 1).
const VS_VIEW_HEIGHT: f32 = 2.0;
// Sphere tracing. Domain warps (`twist3`, `bend3`) stretch distances by up to ~1.6x, so each
// step advances by `VS_SDF_STEP_SCALE * d`; a larger factor overshoots thin features.
const VS_SDF_MAX_STEPS: i32 = 96;
const VS_SDF_STEP_SCALE: f32 = 0.6;
const VS_SDF_MIN_STEP: f32 = 0.004;
const VS_SDF_HIT_EPSILON: f32 = 0.0018;
const VS_SDF_FAR_PLANE: f32 = 16.0;
// Fraction of the pixel footprint (`vs_px` per unit distance) accepted as a hit.
const VS_SDF_PIXEL_CONE: f32 = 0.5;

var<private> vs_uv: vec2<f32>;
var<private> vs_px: f32;
var<private> vs_time: f32;
var<private> vs_bass: f32;
var<private> vs_mid: f32;
var<private> vs_high: f32;
var<private> vs_rms: f32;
var<private> vs_peak: f32;
var<private> vs_flux: f32;
var<private> vs_gate: f32;
var<private> vs_centroid: f32;
var<private> vs_morph: f32;
var<private> vs_zoom: f32;
var<private> vs_rotation: f32;
var<private> vs_speed: f32;
var<private> vs_kaleido_folds: f32;
var<private> vs_reactivity: f32;

fn vs_rot2(p: vec2<f32>, a: f32) -> vec2<f32> {
    let s = sin(a);
    let c = cos(a);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

fn vs_rot_x(p: vec3<f32>, a: f32) -> vec3<f32> {
    let yz = vs_rot2(p.yz, a);
    return vec3<f32>(p.x, yz.x, yz.y);
}

fn vs_rot_y(p: vec3<f32>, a: f32) -> vec3<f32> {
    let xz = vs_rot2(p.xz, a);
    return vec3<f32>(xz.x, p.y, xz.y);
}

fn vs_rot_z(p: vec3<f32>, a: f32) -> vec3<f32> {
    let xy = vs_rot2(p.xy, a);
    return vec3<f32>(xy.x, xy.y, p.z);
}

fn vs_kaleido(p: vec2<f32>, segments: f32) -> vec2<f32> {
    let n = max(round(segments), 1.0);
    if (n <= 1.5) {
        return p;
    }
    let sector = TAU / n;
    let r = length(p);
    var a = atan2(p.y, p.x) + PI;
    a = a - sector * floor(a / sector);
    a = abs(a - 0.5 * sector);
    return vec2<f32>(cos(a), sin(a)) * r;
}

fn vs_fold_radial3(p: vec3<f32>, segments: f32) -> vec3<f32> {
    let xz = vs_kaleido(p.xz, segments);
    return vec3<f32>(xz.x, p.y, xz.y);
}

fn vs_repeat2(p: vec2<f32>, period: f32) -> vec2<f32> {
    let s = max(period, 0.001);
    return (p - s * floor((p + 0.5 * s) / s));
}

fn vs_repeat3(p: vec3<f32>, period: f32) -> vec3<f32> {
    let s = max(period, 0.001);
    return (p - s * floor((p + 0.5 * s) / s));
}

fn vs_twist3(p: vec3<f32>, k: f32) -> vec3<f32> {
    let xz = vs_rot2(p.xz, p.y * k);
    return vec3<f32>(xz.x, p.y, xz.y);
}

fn vs_bend3(p: vec3<f32>, k: f32) -> vec3<f32> {
    let xy = vs_rot2(p.xy, p.x * k);
    return vec3<f32>(xy.x, xy.y, p.z);
}

fn vs_smin(a: f32, b: f32, k: f32) -> f32 {
    let kk = max(k, 0.0001);
    let h = clamp(0.5 + 0.5 * (b - a) / kk, 0.0, 1.0);
    return mix(b, a, h) - kk * h * (1.0 - h);
}

fn vs_smax(a: f32, b: f32, k: f32) -> f32 {
    return -vs_smin(-a, -b, k);
}

fn vs_ssub(a: f32, b: f32, k: f32) -> f32 {
    return vs_smax(a, -b, k);
}

fn vs_op_onion(d: f32, thickness: f32) -> f32 {
    return abs(d) - thickness;
}

fn vs_sd_circle(p: vec2<f32>, r: f32) -> f32 {
    return length(p) - r;
}

fn vs_sd_ring(p: vec2<f32>, r: f32, w: f32) -> f32 {
    return abs(length(p) - r) - w;
}

fn vs_sd_box2(p: vec2<f32>, b: vec2<f32>) -> f32 {
    let d = abs(p) - b;
    return length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0);
}

fn vs_sd_hex(p_in: vec2<f32>, r: f32) -> f32 {
    let k = vec3<f32>(-0.8660254, 0.5, 0.57735026);
    var p = abs(p_in);
    p = p - 2.0 * min(dot(k.xy, p), 0.0) * k.xy;
    p = p - vec2<f32>(clamp(p.x, -k.z * r, k.z * r), r);
    return length(p) * sign(p.y);
}

fn vs_sd_polygon(p: vec2<f32>, r: f32, n_in: f32) -> f32 {
    let n = max(round(n_in), 3.0);
    let an = PI / n;
    let bn = (atan2(p.x, p.y) + PI) - 2.0 * an * floor((atan2(p.x, p.y) + PI) / (2.0 * an)) - an;
    let q = length(p) * vec2<f32>(cos(bn), abs(sin(bn)));
    let ecs = vec2<f32>(cos(an), sin(an));
    let d = q - r * ecs;
    return length(vec2<f32>(d.x, max(0.0, d.y - r * ecs.y))) * sign(d.x);
}

fn vs_sd_star(p_in: vec2<f32>, r: f32, n_in: f32, m_in: f32) -> f32 {
    let n = max(round(n_in), 3.0);
    let m = clamp(m_in, 2.0, n);
    let an = PI / n;
    let en = PI / m;
    let acs = vec2<f32>(cos(an), sin(an));
    let ecs = vec2<f32>(cos(en), sin(en));
    let bn = (atan2(p_in.x, p_in.y) + PI) - 2.0 * an * floor((atan2(p_in.x, p_in.y) + PI) / (2.0 * an)) - an;
    var p = length(p_in) * vec2<f32>(cos(bn), abs(sin(bn)));
    p = p - r * acs;
    p = p + ecs * clamp(-dot(p, ecs), 0.0, r * acs.y / ecs.y);
    return length(p) * sign(p.x);
}

fn vs_sd_segment2(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return length(pa - ba * h);
}

fn vs_sd_sphere(p: vec3<f32>, r: f32) -> f32 {
    return length(p) - r;
}

fn vs_sd_box(p: vec3<f32>, b: vec3<f32>) -> f32 {
    let q = abs(p) - b;
    return length(max(q, vec3<f32>(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
}

fn vs_sd_cube(p: vec3<f32>, s: f32) -> f32 {
    return vs_sd_box(p, vec3<f32>(s, s, s));
}

fn vs_sd_torus(p: vec3<f32>, r1: f32, r2: f32) -> f32 {
    let q = vec2<f32>(length(p.xz) - r1, p.y);
    return length(q) - r2;
}

fn vs_sd_octahedron(p_in: vec3<f32>, s: f32) -> f32 {
    let p = abs(p_in);
    return (p.x + p.y + p.z - s) * 0.57735027;
}

fn vs_sd_hex_prism(p_in: vec3<f32>, h: vec2<f32>) -> f32 {
    let k = vec3<f32>(-0.8660254, 0.5, 0.57735026);
    let p = abs(p_in);
    let p_xy = p.xy - 2.0 * min(dot(k.xy, p.xy), 0.0) * k.xy;
    let d = vec2<f32>(
        length(p_xy - vec2<f32>(clamp(p_xy.x, -k.z * h.x, k.z * h.x), h.x)) * sign(p_xy.y - h.x),
        p.z - h.y
    );
    return min(max(d.x, d.y), 0.0) + length(max(d, vec2<f32>(0.0)));
}

fn vs_sd_cylinder(p: vec3<f32>, r: f32, h: f32) -> f32 {
    let d = abs(vec2<f32>(length(p.xz), p.y)) - vec2<f32>(r, h);
    return min(max(d.x, d.y), 0.0) + length(max(d, vec2<f32>(0.0)));
}

fn vs_sd_capsule(p: vec3<f32>, a: vec3<f32>, b: vec3<f32>, r: f32) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0);
    return length(pa - ba * h) - r;
}

fn vs_sd_gyroid(p: vec3<f32>, scale: f32, thickness: f32) -> f32 {
    let q = p * scale;
    let g = abs(dot(sin(q), cos(q.zxy))) / max(scale, 0.01);
    return g - thickness;
}

fn vs_sd_mandelbulb(p: vec3<f32>, power_in: f32) -> f32 {
    var z = p;
    var dr = 1.0;
    var r = 0.0;
    let pwr = max(power_in, 2.0);
    for (var i: i32 = 0; i < 6; i = i + 1) {
        r = length(z);
        if (r > 2.5) {
            break;
        }
        let theta = acos(clamp(z.z / max(r, 1e-5), -1.0, 1.0)) * pwr;
        let phi = atan2(z.y, z.x) * pwr;
        let zr = pow(max(r, 1e-5), pwr);
        dr = pow(max(r, 1e-5), pwr - 1.0) * pwr * dr + 1.0;
        z = zr * vec3<f32>(sin(theta) * cos(phi), sin(phi) * sin(theta), cos(theta)) + p;
    }
    return 0.5 * log(max(r, 1e-5)) * r / max(dr, 1e-4);
}

fn vs_glow(d: f32, radius: f32, intensity: f32) -> f32 {
    let r = max(radius, 0.0005);
    return intensity * r / (abs(d) + r);
}

// Antialiased coverage of a centered line of `width_px` pixels around the contour `d = 0`
// (one-pixel box filter in screen space, resolution independent).
fn vs_stroke(d: f32, width_px: f32) -> f32 {
    return clamp(0.5 * width_px - abs(d) / vs_px + 0.5, 0.0, 1.0);
}

// Antialiased coverage of the interior `d < 0` of a signed distance field.
fn vs_fill(d: f32) -> f32 {
    return clamp(0.5 - d / vs_px, 0.0, 1.0);
}

fn vs_hsv(h: f32, s: f32, v: f32) -> vec3<f32> {
    let k = vec4<f32>(1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0);
    let p = abs(fract(vec3<f32>(h, h, h) + k.xyz) * 6.0 - k.www);
    return v * mix(k.xxx, clamp(p - k.xxx, vec3<f32>(0.0), vec3<f32>(1.0)), clamp(s, 0.0, 1.0));
}

fn vs_iq_palette(t: f32, a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>) -> vec3<f32> {
    return a + b * cos(TAU * (c * t + d));
}

// Theme IDs follow `VisualTheme` / `VisualColorTheme`: 0 auto, 1 cyberpunk, 2 emerald_crt,
// 3 solar_gold, 4 arctic_ice, 5 ultraviolet, 6 monochrome, 7 infrared.
fn vs_palette(t: f32, theme_id: f32) -> vec3<f32> {
    let id = u32(round(clamp(theme_id, 0.0, 7.0)));
    switch (id) {
        case 2u: {
            return vs_iq_palette(t, vec3<f32>(0.15, 0.55, 0.35), vec3<f32>(0.25, 0.45, 0.35), vec3<f32>(1.0, 1.0, 0.8), vec3<f32>(0.25, 0.0, 0.15));
        }
        case 3u: {
            return vs_iq_palette(t, vec3<f32>(0.58, 0.44, 0.20), vec3<f32>(0.42, 0.36, 0.22), vec3<f32>(1.0, 0.9, 0.6), vec3<f32>(0.05, 0.12, 0.28));
        }
        case 4u: {
            return vs_iq_palette(t, vec3<f32>(0.35, 0.55, 0.72), vec3<f32>(0.35, 0.38, 0.28), vec3<f32>(0.9, 1.0, 1.0), vec3<f32>(0.50, 0.58, 0.68));
        }
        case 5u: {
            return vs_iq_palette(t, vec3<f32>(0.55, 0.35, 0.55), vec3<f32>(0.45, 0.45, 0.45), vec3<f32>(1.0, 0.8, 0.7), vec3<f32>(0.0, 0.15, 0.35));
        }
        case 6u: {
            let l = 0.5 + 0.5 * cos(TAU * t);
            return vec3<f32>(l, l, l);
        }
        case 7u: {
            return vs_iq_palette(t, vec3<f32>(0.55, 0.28, 0.12), vec3<f32>(0.45, 0.35, 0.20), vec3<f32>(1.0, 0.8, 0.5), vec3<f32>(0.0, 0.15, 0.25));
        }
        default: {
            return vs_iq_palette(t, vec3<f32>(0.48, 0.38, 0.62), vec3<f32>(0.48, 0.42, 0.38), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(0.55, 0.18, 0.75));
        }
    }
}

fn vs_hash21(p_in: vec2<f32>) -> f32 {
    var p = fract(p_in * vec2<f32>(123.34, 456.21));
    p = p + dot(p, p + 45.32);
    return fract(p.x * p.y);
}

fn vs_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u_f = f * f * (3.0 - 2.0 * f);
    let a = vs_hash21(i);
    let b = vs_hash21(i + vec2<f32>(1.0, 0.0));
    let c = vs_hash21(i + vec2<f32>(0.0, 1.0));
    let d = vs_hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u_f.x), mix(c, d, u_f.x), u_f.y);
}

fn vs_fbm(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var val = 0.0;
    var amp = 0.5;
    for (var i: i32 = 0; i < 4; i = i + 1) {
        val = val + amp * vs_noise(p);
        p = vs_rot2(p * 2.03, 0.55) + vec2<f32>(1.7, 9.2);
        amp = amp * 0.5;
    }
    return val;
}

fn vs_domain_warp(p: vec2<f32>, t: f32, amt: f32) -> vec2<f32> {
    let q = vec2<f32>(
        vs_fbm(p + vec2<f32>(0.0, 0.0) + t * 0.15),
        vs_fbm(p + vec2<f32>(5.2, 1.3) - t * 0.12)
    );
    return p + amt * (q - vec2<f32>(0.5));
}

fn vs_voronoi(p: vec2<f32>, t: f32) -> vec2<f32> {
    let n = floor(p);
    let f = fract(p);
    var d1 = 8.0;
    var d2 = 8.0;
    for (var j: i32 = -1; j <= 1; j = j + 1) {
        for (var i: i32 = -1; i <= 1; i = i + 1) {
            let g = vec2<f32>(f32(i), f32(j));
            let h = vec2<f32>(vs_hash21(n + g), vs_hash21(n + g + vec2<f32>(17.0, 31.0)));
            let o = 0.5 + 0.42 * sin(t + TAU * h);
            let r = g - f + o;
            let d = dot(r, r);
            if (d < d1) {
                d2 = d1;
                d1 = d;
            } else if (d < d2) {
                d2 = d;
            }
        }
    }
    return vec2<f32>(sqrt(d1), sqrt(d2) - sqrt(d1));
}

fn vs_chladni(p: vec2<f32>, m: f32, n: f32) -> f32 {
    return cos(n * PI * p.x) * cos(m * PI * p.y) - cos(m * PI * p.x) * cos(n * PI * p.y);
}

fn vs_starfield(p: vec2<f32>, t: f32) -> vec3<f32> {
    let scale = 18.0;
    let id = floor(p * scale);
    let gv = fract(p * scale) - vec2<f32>(0.5);
    let h = vs_hash21(id);
    if (h < 0.72) {
        return vec3<f32>(0.0);
    }
    let offset = vec2<f32>(fract(h * 13.7) - 0.5, fract(h * 91.3) - 0.5) * 0.6;
    let d = length(gv - offset);
    let twinkle = 0.55 + 0.45 * sin(t * 3.0 + h * 40.0);
    let spark = smoothstep(0.14, 0.0, d) * twinkle;
    return vs_palette(h + t * 0.03, u.shader_params[2][0]) * spark;
}

fn vs_neon_grid(p: vec2<f32>, t: f32) -> f32 {
    if (p.y >= -0.02) {
        return 0.0;
    }
    let z = 0.35 / max(-p.y, 0.02);
    let gx = p.x * z * 1.6;
    let gz = z * 1.8 - t * 2.2;
    let lx = abs(fract(gx) - 0.5);
    let lz = abs(fract(gz) - 0.5);
    let line = min(lx, lz);
    let fade = exp(-0.14 * z);
    return smoothstep(0.06, 0.005, line) * fade;
}

fn vs_spectrum(f_norm: f32) -> f32 {
    let c = clamp(f_norm, 0.0, 1.0) * 63.0;
    let i0 = min(u32(floor(c)), 63u);
    let i1 = min(i0 + 1u, 63u);
    let frac_t = fract(c);
    let v0 = u.spectrum_bins[i0 / 4u][i0 % 4u];
    let v1 = u.spectrum_bins[i1 / 4u][i1 % 4u];
    return mix(v0, v1, frac_t);
}

fn vs_wave_l(x_norm: f32) -> f32 {
    let c = clamp(x_norm, 0.0, 1.0) * 123.0 + 2.0;
    let i0 = min(u32(floor(c)), 125u);
    let i1 = min(i0 + 1u, 125u);
    let frac_t = fract(c);
    let st = frac_t * frac_t * (3.0 - 2.0 * frac_t);
    let v0 = 0.0625 * (u.scope_xy_packed[i0 - 2u].x + u.scope_xy_packed[i0 + 2u].x)
        + 0.25 * (u.scope_xy_packed[i0 - 1u].x + u.scope_xy_packed[i0 + 1u].x)
        + 0.375 * u.scope_xy_packed[i0].x;
    let v1 = 0.0625 * (u.scope_xy_packed[i1 - 2u].x + u.scope_xy_packed[i1 + 2u].x)
        + 0.25 * (u.scope_xy_packed[i1 - 1u].x + u.scope_xy_packed[i1 + 1u].x)
        + 0.375 * u.scope_xy_packed[i1].x;
    return mix(v0, v1, st);
}

fn vs_wave_r(x_norm: f32) -> f32 {
    let c = clamp(x_norm, 0.0, 1.0) * 123.0 + 2.0;
    let i0 = min(u32(floor(c)), 125u);
    let i1 = min(i0 + 1u, 125u);
    let frac_t = fract(c);
    let st = frac_t * frac_t * (3.0 - 2.0 * frac_t);
    let v0 = 0.0625 * (u.scope_xy_packed[i0 - 2u].y + u.scope_xy_packed[i0 + 2u].y)
        + 0.25 * (u.scope_xy_packed[i0 - 1u].y + u.scope_xy_packed[i0 + 1u].y)
        + 0.375 * u.scope_xy_packed[i0].y;
    let v1 = 0.0625 * (u.scope_xy_packed[i1 - 2u].y + u.scope_xy_packed[i1 + 2u].y)
        + 0.25 * (u.scope_xy_packed[i1 - 1u].y + u.scope_xy_packed[i1 + 1u].y)
        + 0.375 * u.scope_xy_packed[i1].y;
    return mix(v0, v1, st);
}

fn vs_wave(x_norm: f32) -> f32 {
    return 0.5 * (vs_wave_l(x_norm) + vs_wave_r(x_norm));
}

fn vs_default_sdf_skybox(p: vec2<f32>, t: f32) -> vec3<f32> {
    let r = length(p);
    let neb = vs_fbm(p * 1.8 + vec2<f32>(t * 0.08, -t * 0.05));
    let base_col = vs_palette(neb * 0.65 + r * 0.25 + vs_morph * 0.35, u.shader_params[2][0]);
    let sky = base_col * (0.14 + 0.22 * neb) * (1.15 - 0.35 * r);
    let stars = vs_starfield(p, t);
    let grid = vs_neon_grid(p, t) * vs_palette(0.25 + vs_centroid * 0.4, u.shader_params[2][0]) * (0.35 + 0.55 * vs_bass);
    return sky + stars + grid;
}

//!include "include/user_scene_hooks.tmpl.wgsl"

//!if HAS_CUSTOM_SDF
fn vs_estimate_sdf_normal(pos: vec3<f32>, t: f32) -> vec3<f32> {
    let e = vec2<f32>(VS_SDF_HIT_EPSILON, -VS_SDF_HIT_EPSILON);
    let d1 = vs_eval_user_sdf(pos + e.xyy, t).x;
    let d2 = vs_eval_user_sdf(pos + e.yyx, t).x;
    let d3 = vs_eval_user_sdf(pos + e.yxy, t).x;
    let d4 = vs_eval_user_sdf(pos + e.xxx, t).x;
    return normalize(e.xyy * d1 + e.yyx * d2 + e.yxy * d3 + e.xxx * d4);
}

fn vs_raymarch_user_sdf(p: vec2<f32>, t: f32, bg_col: vec3<f32>) -> vec3<f32> {
    let cam_dist = 3.2 / max(vs_zoom, 0.25);
    let ro = vec3<f32>(0.0, 0.15 * sin(t * 0.4), -cam_dist);
    let rd = normalize(vec3<f32>(p.x, p.y, 1.65));

    var dist_total = 0.0;
    var hit = false;
    var hit_mat = vec3<f32>(-1.0, 0.0, 0.0);
    var glow_acc = vec3<f32>(0.0);
    let theme_id = u.shader_params[2][0];

    for (var step_i: i32 = 0; step_i < VS_SDF_MAX_STEPS; step_i = step_i + 1) {
        let pos = ro + rd * dist_total;
        let res = vs_eval_user_sdf(pos, t);
        let d = res.x;
        let step_glow = 0.012 / (0.035 + d * d * 6.0);
        let glow_tint = vs_palette(0.18 * f32(step_i) * 0.05 + pos.y * 0.25 + vs_morph * 0.4, theme_id);
        glow_acc = glow_acc + glow_tint * step_glow * (0.45 + 0.65 * vs_bass + 0.45 * vs_high);

        // Stop once the surface is within this pixel's cone footprint.
        if (d < max(VS_SDF_HIT_EPSILON, dist_total * vs_px * VS_SDF_PIXEL_CONE)) {
            hit = true;
            hit_mat = res.yzw;
            break;
        }
        dist_total = dist_total + max(d * VS_SDF_STEP_SCALE, VS_SDF_MIN_STEP);
        if (dist_total > VS_SDF_FAR_PLANE) {
            break;
        }
    }

    var col = bg_col + glow_acc * 0.38;
    if (hit) {
        let hit_pos = ro + rd * dist_total;
        let n = vs_estimate_sdf_normal(hit_pos, t);
        let v = -rd;
        let l1 = normalize(vec3<f32>(0.65, 0.80, -0.55));
        let l2 = normalize(vec3<f32>(-0.75, -0.35, -0.45));
        let diff1 = max(dot(n, l1), 0.0);
        let diff2 = max(dot(n, l2), 0.0);
        let h_vec = normalize(l1 + v);
        let spec = pow(max(dot(n, h_vec), 0.0), 36.0);
        let fresnel = pow(1.0 - max(dot(n, v), 0.0), 3.0);

        var base_albedo = vs_palette(
            0.30 * hit_pos.y + 0.18 * hit_pos.x + vs_centroid * 0.35 + vs_morph * 0.5,
            theme_id
        );
        if (hit_mat.x >= 0.0 && (hit_mat.y > 0.0 || hit_mat.z > 0.0)) {
            base_albedo = hit_mat;
        } else if (hit_mat.x >= 0.0) {
            base_albedo = vs_palette(hit_mat.x + vs_morph * 0.35, theme_id);
        }

        let rim_col = vs_palette(0.55 + vs_high * 0.35 + vs_morph * 0.25, theme_id);
        let surf_col = base_albedo * (0.22 + 0.82 * diff1 + 0.32 * diff2)
            + rim_col * fresnel * (0.85 + 0.95 * vs_rms)
            + vec3<f32>(1.0, 0.96, 0.92) * spec * (0.65 + 0.75 * vs_high);
        let fog = exp(-0.065 * dist_total * dist_total);
        col = mix(bg_col, surf_col, fog) + glow_acc * 0.42;
    }
    return col;
}
//!endif

fn resolve_transition_mode(scene_a: u32, scene_b: u32) -> u32 {
    let explicit_mode = u32(round(clamp(u.shader_params[4].w, 0.0, 5.0)));
    if (explicit_mode > 0u) {
        return explicit_mode;
    }
    let pair_hash = (scene_a * 7u + scene_b * 13u) % 4u;
    switch (pair_hash) {
        case 0u: { return 1u; }
        case 1u: { return 3u; }
        case 2u: { return 4u; }
        default: { return 5u; }
    }
}

fn warp_transition_domain(p: vec2<f32>) -> vec2<f32> {
    let raw_mix = u.shader_params[4].z;
    let abs_mix = abs(raw_mix);
    if (abs_mix <= 0.001) {
        return p;
    }
    let is_incoming = raw_mix > 0.0;
    let partner_id = u32(round(max(u.shader_params[4].y, 0.0)));
    let scene_a = select(u.palette_id, partner_id, is_incoming);
    let scene_b = select(partner_id, u.palette_id, is_incoming);
    let mode = resolve_transition_mode(scene_a, scene_b);
    let progress = select(abs_mix, 1.0 - abs_mix, is_incoming);
    let sign_dir = select(1.0, -1.0, is_incoming);
    let r = length(p);
    let master_rms_mono = 0.5 * (u.master_rms.x + u.master_rms.y);
    let bass_hit = u.stems[0].rms + master_rms_mono * 0.5;

    switch (mode) {
        case 1u: {
            let scale = mix(1.0, select(0.52, 1.65, is_incoming), progress * progress);
            let twist = sign_dir * progress * (1.25 + 0.65 * bass_hit) / (r + 0.32);
            return vs_rot2(p * scale, twist);
        }
        case 3u: {
            let swirl = sign_dir * progress * progress * (2.6 + 1.4 * exp(-r * 1.3));
            let radial_scale = 1.0 + sign_dir * 0.28 * sin(progress * PI);
            return vs_rot2(p * radial_scale, swirl);
        }
        case 4u: {
            let wave_r = abs_mix * 1.45;
            let dist = r - wave_r;
            let ring_disp = sin(dist * 18.0) * exp(-abs(dist) * 6.5) * 0.11 * sin(abs_mix * PI);
            let dir = p / max(r, 0.001);
            return p + dir * ring_disp;
        }
        case 5u: {
            let drift = vec2<f32>(
                sin(p.y * 4.5 + u.time_seconds * 1.8),
                cos(p.x * 4.5 - u.time_seconds * 1.5)
            ) * (0.09 * progress);
            return p + drift;
        }
        default: {
            return p;
        }
    }
}

fn composite_scene_transition(
    p_screen: vec2<f32>,
    col_a: vec3<f32>,
    col_b: vec3<f32>,
    mix_t: f32
) -> vec3<f32> {
    let t = smoothstep(0.0, 1.0, clamp(mix_t, 0.0, 1.0));
    let partner_id = u32(round(max(u.shader_params[4].y, 0.0)));
    let mode = resolve_transition_mode(partner_id, u.palette_id);
    let r = length(p_screen);
    let angle = atan2(p_screen.y, p_screen.x);
    let bass_pulse = u.stems[0].rms * 0.12;
    let master_rms_mono = 0.5 * (u.master_rms.x + u.master_rms.y);
    let rim_tint = vec3<f32>(0.35, 0.82, 1.0) + vec3<f32>(0.65, 0.20, 0.55) * sin(u.time_seconds * 1.7 + r * 3.0);

    switch (mode) {
        case 1u: {
            let wobble = 0.04 * sin(angle * 6.0 + u.time_seconds * 3.0)
                + 0.025 * cos(angle * 10.0 - u.time_seconds * 2.2);
            let portal_r = t * 1.55 + bass_pulse * sin(t * PI);
            let edge_dist = (r + wobble) - portal_r;
            let mask = 1.0 - smoothstep(-0.18, 0.18, edge_dist);
            let rim = exp(-abs(edge_dist) * 14.0) * sin(t * PI) * (1.35 + master_rms_mono);
            return mix(col_a, col_b, mask) + rim_tint * rim * 0.85;
        }
        case 3u: {
            let spiral_noise = 0.5 + 0.5 * sin(angle * 4.0 - r * 7.0 + u.time_seconds * 3.5);
            let mask = smoothstep(0.0, 1.0, clamp(t * 1.35 - (1.0 - spiral_noise) * 0.35, 0.0, 1.0));
            let core_glow = exp(-r * 2.8) * sin(t * PI) * 0.55;
            return mix(col_a, col_b, mask) + rim_tint * core_glow;
        }
        case 4u: {
            let front_r = t * 1.55;
            let dist = r - front_r;
            let mask = 1.0 - smoothstep(-0.14, 0.14, dist);
            let crest = exp(-abs(dist) * 18.0) * sin(t * PI) * (1.5 + u.spectral_flux * 0.8);
            return mix(col_a, col_b, mask) + rim_tint * crest * 0.90;
        }
        case 5u: {
            let luma_b = dot(col_b, vec3<f32>(0.2126, 0.7152, 0.0722));
            let luma_a = dot(col_a, vec3<f32>(0.2126, 0.7152, 0.0722));
            let plasma = vs_fbm(p_screen * 2.5 + vec2<f32>(u.time_seconds * 0.35, -u.time_seconds * 0.25));
            let field = clamp(0.55 * plasma + 0.45 * clamp(luma_b - luma_a * 0.35 + 0.35, 0.0, 1.0), 0.0, 1.0);
            let edge = field - (1.0 - t * 1.35);
            let mask = smoothstep(-0.22, 0.22, edge);
            let ember = exp(-abs(edge) * 12.0) * sin(t * PI);
            return mix(col_a, col_b, mask) + vec3<f32>(1.0, 0.55, 0.18) * ember * 0.75;
        }
        default: {
            let w_a = cos(t * 0.5 * PI);
            let w_b = sin(t * 0.5 * PI);
            let eq_power = col_a * w_a + col_b * w_b;
            let linear_mix = mix(col_a, col_b, t);
            return mix(linear_mix, eq_power, 0.45);
        }
    }
}

@compute @workgroup_size(WORKGROUP_SIZE_X, WORKGROUP_SIZE_Y, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let width = u.resolution.x;
    let height = u.resolution.y;
    if (gid.x >= width || gid.y >= height) {
        return;
    }

    let res = vec2<f32>(f32(width), f32(height));
    let uv = (vec2<f32>(f32(gid.x), f32(gid.y)) + vec2<f32>(0.5)) / res;
    let aspect = res.x / max(res.y, 1.0);
    let raw_p = vec2<f32>((uv.x * 2.0 - 1.0) * aspect, 1.0 - uv.y * 2.0);

    vs_reactivity = select(u.shader_params[0].z, 1.0, u.shader_params[0].z <= 0.001);
    vs_speed = select(u.shader_params[3].y, 1.0, u.shader_params[3].y <= 0.001);
    vs_zoom = select(u.shader_params[1].x, 1.0, u.shader_params[1].x <= 0.001);
    vs_rotation = u.shader_params[1].y;
    vs_kaleido_folds = u.shader_params[0].y;
    vs_morph = clamp(u.shader_params[4].x, 0.0, 1.0);
    vs_time = u.time_seconds * vs_speed;

    let master_rms_mono = 0.5 * (u.master_rms.x + u.master_rms.y);
    let master_peak_mono = max(u.master_peak.x, u.master_peak.y);
    vs_rms = clamp(master_rms_mono * vs_reactivity, 0.0, 2.5);
    vs_peak = clamp(master_peak_mono * vs_reactivity, 0.0, 2.5);
    vs_flux = clamp(u.spectral_flux * vs_reactivity, 0.0, 2.5);
    vs_centroid = clamp(u.spectral_centroid_hz / 8000.0, 0.0, 1.0);
    vs_bass = clamp((u.stems[0].sub_energy + u.stems[3].sub_energy + u.stems[0].rms) * 0.55 * vs_reactivity, 0.0, 2.5);
    vs_mid = clamp((u.stems[1].mid_energy + u.stems[4].mid_energy + u.stems[5].mid_energy + master_rms_mono * 0.5) * 0.5 * vs_reactivity, 0.0, 2.5);
    vs_high = clamp((u.stems[2].high_energy + u.stems[4].high_energy + u.stems[6].high_energy + u.spectral_flux * 0.35) * 0.55 * vs_reactivity, 0.0, 2.5);
    vs_gate = clamp(max(u.transient_gate, max(u.stems[0].envelope, max(u.stems[1].envelope, u.stems[2].envelope))), 0.0, 1.0);

    var p = warp_transition_domain(raw_p) / max(vs_zoom, 0.15);
    vs_px = VS_VIEW_HEIGHT / (res.y * max(vs_zoom, 0.15));
    if (abs(vs_rotation) > 0.0001) {
        p = vs_rot2(p, vs_rotation);
    }
    if (vs_kaleido_folds >= 1.5) {
        p = vs_kaleido(p, vs_kaleido_folds);
    }
    vs_uv = p;

//!if HAS_CUSTOM_2D
    let bg_col = vs_eval_user_shader(p, vs_time);
//!else
    let bg_col = vs_default_sdf_skybox(p, vs_time);
//!endif

//!if HAS_CUSTOM_SDF
    var color = vs_raymarch_user_sdf(p, vs_time, bg_col);
//!else
    var color = bg_col;
//!endif

    color = max(color, vec3<f32>(0.0));
    let idx = gid.y * width + gid.x;
    let scene_mix = u.shader_params[4].z;
    if (scene_mix > 0.001) {
        let prev_col = hdr_canvas[idx].xyz;
        color = composite_scene_transition(raw_p, prev_col, color, scene_mix);
    }
    hdr_canvas[idx] = vec4<f32>(color, 1.0);
}
