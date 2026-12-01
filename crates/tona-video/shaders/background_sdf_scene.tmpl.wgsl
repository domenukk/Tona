/*! ---
name: background_sdf_scene
description: "Multi-preset audio-reactive 3D SDF raymarching, studio graticule, CRT vector bezel, hyperbolic warp tunnel, Kleinian fractal mandala, domain-warped FBM aurora + ferrofluid metaballs, polar harmonics, and Chladni cymatics compute pass (Presets 0..=7)."
params:
  - WORKGROUP_SIZE_X = u32 := 16
  - WORKGROUP_SIZE_Y = u32 := 16
test-matrix:
  - { WORKGROUP_SIZE_X: 16, WORKGROUP_SIZE_Y: 16 }
--- */

//!include "include/visual_uniforms.tmpl.wgsl"

@group(0) @binding(0) var<uniform> u: GpuVisualUniforms;
@group(0) @binding(1) var<storage, read_write> hdr_canvas: array<vec4<f32>>;

//!include "include/scene_common.tmpl.wgsl"

fn rotate_2d_cs(p: vec2<f32>, c: f32, s: f32) -> vec2<f32> {
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

fn rotate_y_cs(p: vec3<f32>, c: f32, s: f32) -> vec2<f32> {
    return vec2<f32>(c * p.x + s * p.z, -s * p.x + c * p.z);
}

fn rotate_y3_cs(p: vec3<f32>, c: f32, s: f32) -> vec3<f32> {
    return vec3<f32>(c * p.x + s * p.z, p.y, -s * p.x + c * p.z);
}

fn rotate_x3_cs(p: vec3<f32>, c: f32, s: f32) -> vec3<f32> {
    return vec3<f32>(p.x, c * p.y - s * p.z, s * p.y + c * p.z);
}

fn fbm2d(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var val = 0.5 * noise2d(p);
    p = fbm2d_step(p); val += 0.25 * noise2d(p);
    p = fbm2d_step(p); val += 0.125 * noise2d(p);
    p = fbm2d_step(p); val += 0.0625 * noise2d(p);
    return val;
}

fn sd_torus(p: vec3<f32>, t: vec2<f32>) -> f32 {
    return length(vec2<f32>(length(p.xz) - t.x, p.y)) - t.y;
}

fn sd_octahedron(p_in: vec3<f32>, s: f32) -> f32 {
    let p = abs(p_in);
    return (p.x + p.y + p.z - s) * 0.57735027;
}

struct CyberpunkPrecomp {
    cy1: f32, sy1: f32, cx1: f32, sx1: f32,
    cx2: f32, sx2: f32, cy2: f32, sy2: f32,
    cy3: f32, sy3: f32, torus_r: f32, torus_t: f32,
    oct_s: f32, outer_r: f32, morph: f32,
}

var<workgroup> wg_cyber: CyberpunkPrecomp;
var<workgroup> wg_blobs: array<vec4<f32>, 6>;

fn cyberpunk_sdf_fast(p: vec3<f32>) -> f32 {
    let q1 = rotate_x3_cs(rotate_y3_cs(p, wg_cyber.cy1, wg_cyber.sy1), wg_cyber.cx1, wg_cyber.sx1);
    let d_torus = sd_torus(q1, vec2<f32>(wg_cyber.torus_r, wg_cyber.torus_t));
    let q2 = rotate_y3_cs(rotate_x3_cs(p, wg_cyber.cx2, wg_cyber.sx2), wg_cyber.cy2, wg_cyber.sy2);
    let d_oct = sd_octahedron(q2, wg_cyber.oct_s);
    // Intra-scene 3D morph: Octahedron -> Stellated Gyroid Sphere
    let gyroid_shell = max(length(q2) - wg_cyber.oct_s * 0.88, abs(dot(sin(q2 * 5.5), cos(q2.zxy * 5.5))) * 0.11 - 0.038);
    let d_core = mix(d_oct, gyroid_shell, wg_cyber.morph);
    let q3 = rotate_x3_cs(rotate_y3_cs(p, wg_cyber.cy3, wg_cyber.sy3), 0.40848744, 0.91276394);
    let d_outer_ring = sd_torus(q3, vec2<f32>(wg_cyber.outer_r, 0.042 + 0.018 * wg_cyber.morph));
    return smin(smin(d_core, d_torus, 0.16), d_outer_ring, 0.09);
}

fn calc_cyberpunk_normal_fast(p: vec3<f32>) -> vec3<f32> {
    let e = vec2<f32>(0.0025, -0.0025);
    return normalize(
        e.xyy * cyberpunk_sdf_fast(p + e.xyy) + e.yyx * cyberpunk_sdf_fast(p + e.yyx) +
        e.yxy * cyberpunk_sdf_fast(p + e.yxy) + e.xxx * cyberpunk_sdf_fast(p + e.xxx)
    );
}

// Preset 0: Cyberpunk Spectrum & Outrun Core
fn render_cyberpunk_spectrum(uv: vec2<f32>, p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, morph: f32) -> vec3<f32> {
    let sky_top = vec3<f32>(0.015 + 0.04 * centroid_norm, 0.015 + 0.03 * bass_pulse, 0.08 + 0.12 * centroid_norm);
    let sky_bottom = vec3<f32>(0.09 + 0.14 * bass_pulse, 0.018, 0.13 + 0.08 * beat_env);
    var color = mix(sky_bottom, sky_top, clamp(uv.y * 0.5 + 0.5, 0.0, 1.0));

    let sun_center = vec2<f32>(0.0, 0.18 + 0.08 * morph);
    let sun_dist = length(p_screen - sun_center);
    let sun_radius = 0.50 + 0.04 * bass_pulse + 0.05 * morph;
    if sun_dist < sun_radius * 1.45 && uv.y > -0.05 {
        let sun_y = clamp((p_screen.y - (sun_center.y - sun_radius)) / (2.0 * sun_radius), 0.0, 1.0);
        let sun_grad = mix(vec3<f32>(1.30, 0.12, 0.65), vec3<f32>(1.40, 0.88, 0.18), sun_y);
        let slice_wave = sin((p_screen.y - sun_center.y) * 64.0 - u.time_seconds * 1.8);
        let slice_mask = select(1.0, smoothstep(-0.2, 0.15, slice_wave + sun_y * 0.65), sun_y < 0.68);
        let disc = smoothstep(sun_radius, sun_radius - 0.015, sun_dist) * slice_mask;
        let halo = exp(-max(sun_dist - sun_radius * 0.7, 0.0) * 4.5) * 0.36;
        color += sun_grad * (disc * 0.78 + halo * (0.60 + 0.30 * beat_env));
    }

    let horizon_glow = exp(-abs(uv.y + 0.04) * 58.0);
    color += vec3<f32>(0.22, 0.82, 1.32) * horizon_glow * (0.55 + 0.45 * bass_pulse);

    if uv.y < -0.04 {
        let plane_z = -0.85 / min(uv.y, -0.04);
        let plane_x = p_screen.x * plane_z;
        let scroll = u.time_seconds * 1.15 + u.beat_position * 0.28;
        let gx = abs(fract(plane_x * (1.45 + 0.45 * morph)) - 0.5);
        let gz = abs(fract(plane_z * 0.85 - scroll) - 0.5);
        let line_intensity = smoothstep(0.060, 0.0, min(gx, gz)) * exp(-0.13 * plane_z);
        let grid_col = mix(
            vec3<f32>(0.12, 0.80, 1.22),
            vec3<f32>(1.20, 0.16, 0.85),
            clamp(sin(plane_x * 0.35 + u.time_seconds * 0.45) * 0.5 + 0.5, 0.0, 1.0),
        );
        color += grid_col * line_intensity * (0.50 + 0.55 * beat_env + 0.30 * bass_pulse);
    }

    let ro = vec3<f32>(0.0, 0.08, 2.75);
    let rd = normalize(vec3<f32>(p_screen, -1.6));
    let b_sph = dot(ro, rd);
    let disc_sph = b_sph * b_sph - 5.3757;

    var hit = false;
    var min_d = 10.0;
    var t = 0.0;
    if disc_sph > 0.0 {
        let sqrt_disc = sqrt(disc_sph);
        t = max(-b_sph - sqrt_disc, 0.0);
        let t_end = min(-b_sph + sqrt_disc, 4.5);
        for (var step: u32 = 0u; step < 26u; step = step + 1u) {
            let pos = ro + rd * t;
            let d = cyberpunk_sdf_fast(pos);
            min_d = min(min_d, d);
            if d < 0.0025 { hit = true; break; }
            t += d;
            if t > t_end { break; }
        }
    } else {
        let closest_origin_r = sqrt(max(7.5661 - b_sph * b_sph, 0.0));
        min_d = max(closest_origin_r - (wg_cyber.outer_r + 0.045), 0.05);
    }

    if hit {
        let pos = ro + rd * t;
        let n = calc_cyberpunk_normal_fast(pos);
        let key_dir = vec3<f32>(0.49153915, 0.65538554, 0.57346234);
        let fill_dir = vec3<f32>(-0.73786479, -0.42163702, 0.52704628);
        let diff = max(dot(n, key_dir), 0.0);
        let fill = max(dot(n, fill_dir), 0.0);
        let half_v = normalize(key_dir - rd);
        let spec = pow(max(dot(n, half_v), 0.0), 36.0);
        let one_minus_ndotv = 1.0 - max(dot(n, -rd), 0.0);
        let rim = one_minus_ndotv * one_minus_ndotv * sqrt(one_minus_ndotv);
        let base_col = vec3<f32>(0.08 + 0.35 * bass_pulse, 0.14 + 0.32 * centroid_norm, 0.42 + 0.28 * transient_kick);
        color = base_col * (0.14 + 0.72 * diff)
            + vec3<f32>(1.05, 0.16, 0.68) * fill * 0.32
            + vec3<f32>(0.95, 1.15, 1.40) * spec * 0.55
            + vec3<f32>(0.25, 0.92, 1.42) * rim * (0.68 + 0.72 * beat_env);
    } else {
        let near_halo = exp(-max(min_d, 0.0) * 10.5) * (0.24 + 0.30 * bass_pulse);
        color += vec3<f32>(0.30, 0.72, 1.32) * near_halo;
    }
    return color;
}

// Preset 1: Mastering Studio Analyzer Backdrop & Graticule
fn render_studio_meters_bg(uv: vec2<f32>, p_screen: vec2<f32>, bass_pulse: f32, beat_env: f32, morph: f32) -> vec3<f32> {
    let u_norm = uv.x * 0.5 + 0.5;
    let v_norm = uv.y * 0.5 + 0.5;
    var col = mix(vec3<f32>(0.018, 0.032, 0.062), vec3<f32>(0.032, 0.055, 0.098), v_norm);
    let div_scale = 1.0 + 0.5 * morph;
    let gx = abs(fract(u_norm * 16.0 * div_scale) - 0.5);
    let gy = abs(fract(v_norm * 10.0 * div_scale) - 0.5);
    let major_x = abs(fract(u_norm * 4.0) - 0.5);
    let major_y = abs(fract(v_norm * 2.0) - 0.5);
    let fine_grid = smoothstep(0.014, 0.0, min(gx, gy));
    let major_grid = smoothstep(0.009, 0.0, min(major_x, major_y));
    col += vec3<f32>(0.05, 0.12, 0.20) * fine_grid;
    col += vec3<f32>(0.10, 0.24, 0.38) * major_grid * (0.8 + 0.25 * beat_env);
    let split_line = exp(-abs(v_norm - 0.53) * 180.0);
    col += vec3<f32>(0.22, 0.72, 1.15) * split_line * (0.7 + 0.35 * bass_pulse);
    let gonio_r = length(p_screen - vec2<f32>(0.0, -0.22));
    let gonio_arc = exp(-abs(gonio_r - (0.38 + 0.10 * morph)) * 90.0) * step(-0.22, p_screen.y) * 0.28;
    col += vec3<f32>(0.15, 0.55, 0.78) * gonio_arc;
    return col;
}

// Preset 2: Vector CRT Lissajous Radar Graticule
fn render_lissajous_crt_bg(p_screen: vec2<f32>, bass_pulse: f32, beat_env: f32, morph: f32) -> vec3<f32> {
    let r = length(p_screen);
    var col = vec3<f32>(0.010, 0.042, 0.030) * exp(-r * 0.42);
    let ring_fract = abs(fract(r * (4.0 + 2.0 * morph)) - 0.5);
    let ring_line = smoothstep(0.022, 0.0, ring_fract) * step(r, 1.02);
    let theta = atan2(p_screen.y, p_screen.x);
    let spoke_fract = abs(fract(theta / (PI / (6.0 + 6.0 * round(morph)))) - 0.5);
    let spoke_line = smoothstep(0.016, 0.0, spoke_fract * clamp(r, 0.15, 1.0)) * step(r, 1.00);
    let axes = smoothstep(0.005, 0.0, min(abs(p_screen.x), abs(p_screen.y)));
    let diag_axes = smoothstep(0.004, 0.0, min(abs(p_screen.x - p_screen.y), abs(p_screen.x + p_screen.y)) * 0.7071) * step(r, 0.96);
    let deg_ticks = smoothstep(0.012, 0.0, abs(r - 0.96)) * smoothstep(0.32, 0.12, abs(fract(theta / (PI / 36.0)) - 0.5));
    let graticule = max(max(ring_line * 0.55, spoke_line * 0.38), max(axes * 0.75, diag_axes * 0.32 + deg_ticks * 0.85));
    col += vec3<f32>(0.08, 0.52, 0.36) * graticule * (0.75 + 0.30 * beat_env + 0.22 * bass_pulse);
    let bezel_glow = exp(-abs(r - 0.98) * 65.0) * 0.45;
    col += vec3<f32>(0.12, 0.78, 0.52) * bezel_glow;
    return col;
}

// Preset 3: Infinite Hyperbolic Neon Cyber-Warp Tunnel
fn render_neon_tunnel(p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, morph: f32) -> vec3<f32> {
    let r_raw = length(p_screen);
    let twist = (0.22 + 0.28 * morph) * sin(u.time_seconds * 0.45) + (0.14 + 0.16 * morph) / max(r_raw + 0.18, 0.18);
    let p_twisted = rotate_2d(p_screen, twist);

    let angle = atan2(p_twisted.y, p_twisted.x);
    let sides = 8.0 + 4.0 * round(morph);
    let sector = TAU / sides;
    let sector_phase = fract((angle + PI) / sector);
    let folded_angle = abs(sector_phase - 0.5) * sector;
    let poly_r = r_raw * cos(folded_angle) * 1.0823922;
    // Intra-scene 3D morph: smooth interpolation between Octagonal, Circular, and Star-Polygon cross-section
    let star_r = poly_r * (1.0 - 0.22 * morph * cos(folded_angle * sides));
    let oct_r = max(mix(poly_r, star_r, morph), 0.04);

    let warp_speed = u.time_seconds * 1.85 + u.beat_position * 0.65;
    let z_depth = 1.35 / oct_r;
    let z_scroll = z_depth + warp_speed;

    let wall_idx = u32(clamp(floor((angle + PI) / (TAU / 8.0)), 0.0, 7.0));
    let wall_spec = 0.5 * (read_spectrum_bin(wall_idx * 7u + 3u) + read_spectrum_bin(wall_idx * 7u + 6u));

    var col = vec3<f32>(0.008, 0.012, 0.032) * clamp(oct_r * 0.75, 0.18, 1.0);
    let depth_fog = exp(-z_depth * 0.16) * smoothstep(1.85, 0.68, oct_r);

    let ring_phase = fract(z_scroll * 0.78);
    let ring_dist = abs(ring_phase - 0.5);
    let d_phase_dr = 1.053 / max(oct_r * oct_r, 0.02);
    let screen_ring_dist = ring_dist / d_phase_dr;
    let ring_core = smoothstep(0.010, 0.0016, screen_ring_dist);
    let ring_halo = exp(-screen_ring_dist * 72.0) * 0.62;

    let vertex_dist = abs(folded_angle - (sector * 0.5)) * oct_r;
    let rail_core = smoothstep(0.0085, 0.0014, vertex_dist);
    let rail_glow = (rail_core * 0.82 + exp(-vertex_dist * 65.0) * 0.58) * (0.52 + 0.68 * wall_spec);

    let cell_u = abs(sector_phase - 0.5) * 2.0;
    let cell_mask = smoothstep(0.84, 0.64, cell_u) * smoothstep(0.06, 0.16, ring_dist);
    let target_phase = clamp(wall_spec * 0.70 + 0.15, 0.15, 0.85);
    let screen_bar_dist = abs(ring_phase - target_phase) / d_phase_dr;
    let cell_bar = smoothstep(0.007, 0.0012, screen_bar_dist) + exp(-screen_bar_dist * 95.0) * 0.38;

    let pal_a = vec3<f32>(0.50, 0.45, 0.58);
    let pal_b = vec3<f32>(0.46, 0.45, 0.42);
    let pal_c = vec3<f32>(1.0, 1.0, 1.0);
    let pal_d = vec3<f32>(0.00, 0.33, 0.67);
    let ring_col = iq_palette(floor(z_scroll * 0.78) * 0.09 + centroid_norm * 0.32 - u.time_seconds * 0.10, pal_a, pal_b, pal_c, pal_d);

    col += ring_col * (ring_core * 1.25 + ring_halo) * depth_fog * (0.72 + 0.48 * beat_env + 0.38 * bass_pulse);
    col += vec3<f32>(0.18, 0.92, 1.42) * rail_glow * depth_fog * (0.68 + 0.42 * transient_kick);
    col += ring_col * cell_mask * cell_bar * depth_fog * (0.50 + 0.78 * wall_spec);

    let portal_ring = exp(-abs(oct_r - (0.16 + 0.035 * bass_pulse)) * 75.0);
    let portal_outer = exp(-abs(oct_r - (0.36 + 0.04 * beat_env)) * 85.0) * 0.65;
    let portal_core = exp(-r_raw * 18.0) * (0.65 + 0.48 * transient_kick);
    col += vec3<f32>(1.32, 0.30, 1.12) * portal_ring * 1.15
        + vec3<f32>(0.22, 1.05, 1.42) * portal_outer
        + vec3<f32>(0.48, 1.08, 1.38) * portal_core;
    return col;
}

// Preset 4: Dihedral Kaleidoscopic 3D Kleinian / Mandelbox Fractal Mandala
fn render_fractal_mandala(p_in: vec2<f32>, kaleidoscope_folds: f32, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, morph: f32) -> vec3<f32> {
    let r_screen = length(p_in);
    let folds = max(kaleidoscope_folds, 8.0 + 4.0 * round(morph));
    let p_rot = rotate_2d(p_in, u.time_seconds * 0.09 + u.beat_position * 0.03 + morph * 0.35);
    let p_kaleid = fold_kaleidoscope(p_rot, folds);

    var z = vec3<f32>(p_kaleid * (1.72 - 0.14 * bass_pulse - 0.18 * morph), 0.36 + 0.10 * sin(u.time_seconds * 0.38) + 0.12 * morph);
    let c_shift = vec3<f32>(
        0.79 + 0.10 * sin(u.time_seconds * 0.32) + 0.07 * bass_pulse + 0.12 * morph,
        0.65 + 0.10 * cos(u.time_seconds * 0.27) + 0.08 * centroid_norm - 0.08 * morph,
        0.52 + 0.06 * transient_kick + 0.10 * morph,
    );

    var trap_point = 10.0;
    var trap_ring = 10.0;
    var trap_axes = 10.0;
    var accum_col = vec3<f32>(0.008, 0.012, 0.028) * exp(-r_screen * 0.55);

    let pal_a = vec3<f32>(0.46, 0.42, 0.54);
    let pal_b = vec3<f32>(0.44, 0.42, 0.44);
    let pal_c = vec3<f32>(1.0, 1.0, 1.0);
    let pal_d = vec3<f32>(0.05, 0.35, 0.68);

    let base_ang = 0.42 + u.time_seconds * 0.065 + morph * 0.52;
    var rot_c = cos(base_ang);
    var rot_s = sin(base_ang);
    let step_c = 0.98384369;
    let step_s = 0.17902957;
    let hue_base = centroid_norm * 0.28 - u.time_seconds * 0.06 + morph * 0.22;

    for (var i: u32 = 0u; i < 7u; i = i + 1u) {
        z = abs(z) - c_shift;
        let xy_rot = rotate_2d_cs(z.xy, rot_c, rot_s);
        let next_c = rot_c * step_c - rot_s * step_s;
        let next_s = rot_s * step_c + rot_c * step_s;
        rot_c = next_c;
        rot_s = next_s;

        z = vec3<f32>(xy_rot.x, xy_rot.y, z.z);
        let r2 = clamp(dot(z, z), 0.22, 1.45);
        z = z * (1.28 / r2);

        let len_xy = length(z.xy);
        trap_point = min(trap_point, length(z));
        trap_ring = min(trap_ring, abs(len_xy - 0.65));
        trap_axes = min(trap_axes, min(abs(z.x), abs(z.y)));

        let iter_hue = f32(i) * 0.13 + len_xy * 0.22 + hue_base;
        let iter_glow = exp(-abs(len_xy - 0.56) * 16.0) * 0.085;
        accum_col += iq_palette(iter_hue, pal_a, pal_b, pal_c, pal_d) * iter_glow;
    }

    let radial_vignette = smoothstep(1.48, 0.32, r_screen);
    let ao_shadow = smoothstep(0.002, 0.055, trap_axes);
    let filigree = exp(-trap_axes * 32.0) * 0.78 + exp(-trap_ring * 24.0) * 0.68;
    let jewel_col = iq_palette(trap_point * 0.68 + centroid_norm * 0.35 + u.beat_position * 0.06, pal_a, pal_b, pal_c, vec3<f32>(0.10, 0.42, 0.77));
    let spec_ring = sample_spectrum_smooth(clamp(r_screen * 0.75, 0.0, 1.0));

    return (accum_col * ao_shadow * (0.68 + 0.32 * bass_pulse)
        + jewel_col * filigree * (0.62 + 0.42 * beat_env + 0.35 * spec_ring)) * radial_vignette;
}

// Ferrofluid metaball SDF using workgroup-cached sphere centers & radii + morphable plasma torus
fn ferrofluid_sdf_fast(p: vec3<f32>, core_r: f32, ripple_amp: f32, time_s: f32, morph: f32) -> f32 {
    let freq = 8.5 + 3.5 * morph;
    let ripple = sin(p.x * freq + time_s * 1.8) * sin(p.y * freq - time_s * 1.5) * sin(p.z * freq) * ripple_amp;
    let d_sphere = length(p) - core_r;
    let p_tilt = rotate_x3_cs(p, 0.82, 0.57);
    let d_torus = sd_torus(p_tilt, vec2<f32>(core_r * 1.15, core_r * 0.42));
    var d = mix(d_sphere, d_torus, morph * 0.75) + ripple;

    for (var i: u32 = 0u; i < 6u; i = i + 1u) {
        let blob = wg_blobs[i];
        let d_blob = length(p - blob.xyz) - blob.w;
        d = smin(d, d_blob, 0.24 - 0.06 * morph);
    }
    return d;
}

fn calc_ferrofluid_normal_fast(p: vec3<f32>, core_r: f32, ripple_amp: f32, time_s: f32, morph: f32) -> vec3<f32> {
    let e = vec2<f32>(0.003, -0.003);
    return normalize(
        e.xyy * ferrofluid_sdf_fast(p + e.xyy, core_r, ripple_amp, time_s, morph) +
        e.yyx * ferrofluid_sdf_fast(p + e.yyx, core_r, ripple_amp, time_s, morph) +
        e.yxy * ferrofluid_sdf_fast(p + e.yxy, core_r, ripple_amp, time_s, morph) +
        e.xxx * ferrofluid_sdf_fast(p + e.xxx, core_r, ripple_amp, time_s, morph)
    );
}

// Preset 5: Volumetric Domain-Warped Aurora Borealis Sky & 3D Ferrofluid Metaball Core
fn render_plasma_aurora(uv: vec2<f32>, p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, morph: f32) -> vec3<f32> {
    let ro = vec3<f32>(0.0, 0.0, 2.65);
    let rd = normalize(vec3<f32>(p_screen, -1.55));
    let b_sph = dot(ro, rd);
    let disc_sph = b_sph * b_sph - 5.1729;

    // Background nocturnal sky + perspective-draped vertical aurora borealis curtains
    let t = u.time_seconds * 0.20;
    let sky_grad = clamp(uv.y * 0.5 + 0.5, 0.0, 1.0);
    var col = mix(vec3<f32>(0.006, 0.014, 0.036), vec3<f32>(0.014, 0.028, 0.072), sky_grad);

    let p_neb = vec2<f32>(p_screen.x * 1.55, uv.y * 1.15);
    let q = vec2<f32>(fbm2d_3(p_neb + vec2<f32>(0.0, t)), fbm2d_3(p_neb + vec2<f32>(5.2, 1.3 - t * 0.8)));
    let r_warp = vec2<f32>(
        fbm2d_3(p_neb + 2.8 * q + vec2<f32>(1.7, 9.2) + 0.16 * bass_pulse),
        fbm2d_3(p_neb + 2.8 * q + vec2<f32>(8.3, 2.8) - 0.12 * transient_kick),
    );
    let f = fbm2d(vec2<f32>(p_screen.x * 2.4 + q.x * 1.8, uv.y * 0.75 - t * 0.6) + 1.8 * r_warp);

    // Vertical aurora ribbon folds draped across the upper sky and reflected dimly in the lower sea
    let is_sky = uv.y > -0.22;
    let y_fold = select(-0.22 - (uv.y + 0.22) * 0.85, uv.y, is_sky);
    let refl_atten = select(0.38, 1.0, is_sky);
    let ribbon_1 = exp(-abs(y_fold - 0.26 - 0.22 * sin(p_screen.x * 3.6 + q.x * 3.8 + t * 2.2)) * 4.6) * smoothstep(0.28, 0.84, f);
    let ribbon_2 = exp(-abs(y_fold - 0.04 - 0.18 * cos(p_screen.x * 5.1 - q.y * 3.2 - t * 1.8)) * 5.4) * smoothstep(0.32, 0.88, r_warp.x);
    let vertical_rays = 0.65 + 0.35 * sin(p_screen.x * 24.0 + q.x * 12.0 + u.time_seconds * 0.8);

    col += vec3<f32>(0.08, 1.24, 0.78) * ribbon_1 * vertical_rays * refl_atten * (0.78 + 0.45 * bass_pulse + 0.28 * beat_env);
    col += vec3<f32>(0.78, 0.18, 1.12) * ribbon_2 * vertical_rays * refl_atten * (0.65 + 0.45 * centroid_norm);
    col += vec3<f32>(0.04, 0.42, 0.52) * smoothstep(0.45, 0.90, f) * exp(-abs(uv.y - 0.12) * 1.8) * 0.42;

    let star_cell = floor(p_screen * 28.0);
    let star_rnd = hash21(star_cell);
    if star_rnd > 0.962 && uv.y > -0.20 {
        let star_pos = (star_cell + vec2<f32>(hash21(star_cell + 4.1), hash21(star_cell + 8.7)) * 0.7 + 0.15) / 28.0;
        let d_star = length(p_screen - star_pos) * 28.0;
        col += vec3<f32>(0.9, 0.95, 1.2) * exp(-d_star * d_star * 26.0) * (0.5 + 0.5 * sin(u.time_seconds * 3.5 + star_rnd * 40.0));
    }

    var min_sdf = 10.0;
    if disc_sph > 0.0 {
        let sqrt_disc = sqrt(disc_sph);
        var dist_t = max(-b_sph - sqrt_disc, 0.0);
        let t_end = min(-b_sph + sqrt_disc, 4.2);
        let core_r = 0.46 + 0.14 * bass_pulse;
        let ripple_amp = 0.024 + 0.030 * transient_kick;
        var hit = false;
        // 28-step relaxed raymarch (`0.85 * d`) eliminates grazing-angle contour ring artifacts
        for (var step: u32 = 0u; step < 28u; step = step + 1u) {
            let d = ferrofluid_sdf_fast(ro + rd * dist_t, core_r, ripple_amp, u.time_seconds, morph);
            min_sdf = min(min_sdf, d);
            if d < 0.0025 { hit = true; break; }
            dist_t += d * 0.85;
            if dist_t > t_end { break; }
        }
        if hit {
            let pos = ro + rd * dist_t;
            let n = calc_ferrofluid_normal_fast(pos, core_r, ripple_amp, u.time_seconds, morph);
            let refl = reflect(rd, n);
            let ndotv = max(dot(n, -rd), 0.0);
            let om = 1.0 - ndotv;
            let fresnel = om * om * sqrt(om);
            let env_sky = mix(vec3<f32>(0.04, 0.14, 0.26), vec3<f32>(0.12, 0.78, 0.68), clamp(refl.y * 0.5 + 0.5, 0.0, 1.0));
            let irid = iq_palette(ndotv * 0.65 + refl.x * 0.25 + centroid_norm * 0.25 - u.time_seconds * 0.06, vec3<f32>(0.32, 0.42, 0.52), vec3<f32>(0.35, 0.38, 0.42), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(0.05, 0.35, 0.68));
            let spec = pow(max(dot(n, vec3<f32>(0.4472136, 0.71554175, 0.53665631)), 0.0), 42.0);
            let spec2 = pow(max(dot(n, vec3<f32>(-0.5970223, -0.39801488, 0.69652603)), 0.0), 28.0);
            return mix(env_sky * 0.55, irid, 0.55)
                + vec3<f32>(0.22, 1.18, 0.92) * fresnel * (0.78 + 0.48 * beat_env)
                + vec3<f32>(1.28, 1.32, 1.50) * spec * 0.85 + vec3<f32>(1.05, 0.28, 0.88) * spec2 * 0.42;
        }
    }

    // Magnetic plasma corona coupling the ferrofluid silhouette to the aurora sky
    let corona = exp(-max(min_sdf, 0.0) * 14.0) * (0.28 + 0.35 * bass_pulse);
    return col + vec3<f32>(0.16, 1.05, 0.88) * corona;
}

// Preset 6: Polar 360-Degree Harmonic Equalizer & Shockwaves
fn render_radial_harmonics(p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, morph: f32) -> vec3<f32> {
    let theta = atan2(p_screen.y, p_screen.x);
    let flower_lobes = 3.0 + floor(morph * 5.0);
    let r = length(p_screen) * (1.0 - 0.14 * morph * cos(theta * flower_lobes));
    let sym_angle = abs(atan2(p_screen.y, abs(p_screen.x))) / (PI * 0.5);
    let bin_idx = u32(clamp(floor(sym_angle * 63.0 + 0.5), 0.0, 63.0));
    let mag = read_spectrum_bin(bin_idx);

    var col = mix(vec3<f32>(0.028, 0.016, 0.072), vec3<f32>(0.008, 0.022, 0.048), clamp(r, 0.0, 1.0));
    let shockwave = exp(-abs(sin(r * 16.0 - u.beat_position * PI)) * 14.0) * exp(-r * 1.35);
    col += vec3<f32>(0.16, 0.52, 1.08) * shockwave * (0.30 + 0.52 * transient_kick);

    let db_rings = exp(-abs(fract(r * 5.0) - 0.5) * 55.0) * smoothstep(0.95, 0.25, r) * 0.22;
    col += vec3<f32>(0.14, 0.38, 0.65) * db_rings;

    let core_r = 0.20 + 0.038 * bass_pulse;
    if r < core_r {
        let inner_t = r / max(core_r, 0.01);
        col = vec3<f32>(0.015, 0.022, 0.055) * (0.5 + 0.5 * inner_t)
            + vec3<f32>(0.95, 0.32, 0.72) * exp(-abs(r - core_r * 0.55) * 45.0) * (0.45 + 0.35 * beat_env);
    }
    col += vec3<f32>(0.38, 1.12, 1.42) * exp(-abs(r - core_r) * 95.0) * 1.15;

    let ray_mask = smoothstep(0.38, 0.16, abs(fract((theta + PI) / TAU * 96.0) - 0.5));
    let bar_start = core_r + 0.030;
    let bar_end = bar_start + mag * 0.56 + 0.025;
    let pal_col = iq_palette(
        sym_angle * 0.75 + centroid_norm * 0.28 - u.time_seconds * 0.08,
        vec3<f32>(0.52, 0.48, 0.55), vec3<f32>(0.45, 0.45, 0.45), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(0.00, 0.25, 0.62),
    );
    if r >= bar_start && r <= bar_end {
        let radial_t = (r - bar_start) / max(bar_end - bar_start, 0.001);
        let seg_led = smoothstep(0.42, 0.15, abs(fract((r - bar_start) * 42.0) - 0.5));
        col += pal_col * ray_mask * (0.52 + 0.62 * radial_t) * (0.65 + 0.35 * seg_led) * 1.28;
    }
    let tip_glow = exp(-abs(r - (bar_end + 0.016)) * 115.0) * ray_mask * (0.42 + 1.05 * mag);
    return col + (pal_col + vec3<f32>(0.30)) * tip_glow;
}

// Preset 7: Chladni Cymatics Standing-Wave Resonant Plate
fn render_chladni_cymatics(p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, morph: f32) -> vec3<f32> {
    let p_plate = p_screen * 1.24;
    let r = length(p_plate);
    let p = rotate_2d(p_plate, u.time_seconds * 0.05 + morph * 0.40);
    let m1 = 2.0 + floor(centroid_norm * 3.0) + morph * 3.0 + 0.22 * sin(u.time_seconds * 0.25);
    let n1 = 3.0 + floor(bass_pulse * 2.0) + morph * 2.0 + 0.22 * cos(u.time_seconds * 0.20);
    let m2 = m1 + 2.0;
    let n2 = n1 + 1.0;
    let mix_ab = 0.5 + 0.35 * sin(u.beat_position * 0.25 + centroid_norm * PI * 0.5 + morph * PI);

    let px = p.x * PI; let py = p.y * PI;
    let cn1x = cos(n1 * px); let sn1x = sin(n1 * px); let cm1x = cos(m1 * px); let sm1x = sin(m1 * px);
    let cn1y = cos(n1 * py); let sn1y = sin(n1 * py); let cm1y = cos(m1 * py); let sm1y = sin(m1 * py);
    let cn2x = cos(n2 * px); let sn2x = sin(n2 * px); let cm2x = cos(m2 * px); let sm2x = sin(m2 * px);
    let cn2y = cos(n2 * py); let sn2y = sin(n2 * py); let cm2y = cos(m2 * py); let sm2y = sin(m2 * py);

    let w = mix(cn1x * cm1y - cm1x * cn1y, cn2x * cm2y + cm2x * cn2y, mix_ab);
    let dw1 = -PI * vec2<f32>(n1 * sn1x * cm1y - m1 * sm1x * cn1y, m1 * cn1x * sm1y - n1 * cm1x * sn1y);
    let dw2 = -PI * vec2<f32>(n2 * sn2x * cm2y + m2 * sm2x * cn2y, m2 * cn2x * sm2y + n2 * cm2x * sn2y);
    let dist_est = abs(w) / max(length(mix(dw1, dw2, mix_ab)), 0.40);

    var col = vec3<f32>(0.012, 0.016, 0.036) * exp(-r * 0.35);
    let plate_mask = smoothstep(1.01, 0.96, r);
    let plate_surface = vec3<f32>(0.028, 0.032, 0.062) * (1.0 - 0.25 * r * r) * plate_mask;
    col += plate_surface;

    let nodal_core = smoothstep(0.0085, 0.0008, dist_est);
    let nodal_halo = exp(-dist_est * 52.0);
    let harmonic_rings = exp(-abs(abs(w) - 0.48) * 34.0);
    let gold_col = vec3<f32>(1.38, 0.94, 0.30);
    let cyan_col = vec3<f32>(0.18, 0.92, 1.32);
    col += (gold_col * nodal_core * 1.15 + mix(gold_col, cyan_col, centroid_norm) * nodal_halo * 0.45) * plate_mask * (0.72 + 0.40 * beat_env + 0.28 * bass_pulse);
    col += mix(cyan_col, vec3<f32>(0.85, 0.22, 1.12), clamp(r, 0.0, 1.0)) * harmonic_rings * plate_mask * (0.28 + 0.32 * transient_kick);

    let rim_bevel = exp(-abs(r - 0.99) * 85.0) * 0.95 + exp(-abs(r - 1.03) * 95.0) * 0.45;
    let theta = atan2(p_plate.y, p_plate.x);
    let rim_ticks = smoothstep(0.02, 0.0, abs(r - 1.01)) * smoothstep(0.35, 0.12, abs(fract(theta / (PI / 24.0)) - 0.5));
    return col + (vec3<f32>(0.42, 0.85, 1.32) * rim_bevel + gold_col * rim_ticks * 0.75) * (0.68 + 0.38 * bass_pulse);
}

fn CyberpunkScenePrecomp_init(time_s: f32, bass_pulse: f32, transient_kick: f32, morph: f32) -> CyberpunkPrecomp {
    return CyberpunkPrecomp(
        cos(time_s * 0.48), sin(time_s * 0.48), cos(time_s * 0.34), sin(time_s * 0.34),
        cos(-time_s * 0.62), sin(-time_s * 0.62), cos(time_s * 0.38), sin(time_s * 0.38),
        cos(-time_s * 0.32), sin(-time_s * 0.32), 0.74 + bass_pulse * 0.22,
        0.15 + transient_kick * 0.05, 0.48 + bass_pulse * 0.18 + transient_kick * 0.10, 1.12 + transient_kick * 0.10,
        morph,
    );
}

@compute @workgroup_size(WORKGROUP_SIZE_X, WORKGROUP_SIZE_Y, 1)
fn main(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
) {
    let width = u.resolution.x;
    let height = u.resolution.y;
    let lid_idx = lid.y * 16u + lid.x;

    let kaleidoscope = max(u.shader_params[0].y, 1.0);
    let reactivity = select(1.0, u.shader_params[0].z, u.shader_params[0].z > 0.05);
    let camera_shake = u.shader_params[0].w;
    let zoom = select(1.0, clamp(u.shader_params[1].x, 0.2, 6.0), u.shader_params[1].x > 0.05);
    let rotation = u.shader_params[1].y;
    let color_theme = u32(round(clamp(u.shader_params[2].x, 0.0, 16.0)));
    let mirror_mode = u32(round(clamp(u.shader_params[3].x, 0.0, 4.0)));
    let speed = select(1.0, clamp(u.shader_params[3].y, 0.1, 4.0), u.shader_params[3].y > 0.05);
    let morph = clamp(u.shader_params[4].x, 0.0, 1.0);
    let partner_scene = u32(round(max(u.shader_params[4].y, 0.0)));
    let morph_signed = clamp(u.shader_params[4].z, -1.0, 1.0);
    let raw_trans_mode = u32(round(clamp(u.shader_params[4].w, 0.0, 5.0)));
    let ts = u.time_seconds * speed;

    let master_energy = 0.5 * (u.master_rms.x + u.master_rms.y) * reactivity;
    let bass_pulse = clamp((u.stems[0].sub_energy * 2.2 + u.stems[3].envelope * 1.2 + master_energy * 1.5) * reactivity, 0.0, 1.8);
    let transient_kick = clamp((u.transient_gate + u.spectral_flux * 2.0) * reactivity, 0.0, 1.8);
    let centroid_norm = clamp(u.spectral_centroid_hz / 5500.0, 0.0, 1.0);
    let beat_env = exp(-3.5 * fract(u.beat_position * speed));

    if u.palette_id == 0u {
        if lid_idx == 0u { wg_cyber = CyberpunkScenePrecomp_init(ts, bass_pulse, transient_kick, morph); }
        workgroupBarrier();
    } else if u.palette_id == 5u {
        if lid_idx < 6u {
            let fi = f32(lid_idx);
            let stem_env = u.stems[lid_idx].envelope;
            let angle = fi * (TAU / 6.0) + ts * (0.36 + 0.06 * fi);
            let orbit_r = 0.58 + 0.20 * stem_env + 0.10 * bass_pulse + 0.08 * morph;
            wg_blobs[lid_idx] = vec4<f32>(cos(angle) * orbit_r, sin(ts * 0.65 + fi * 1.7) * (0.38 - 0.14 * morph), sin(angle) * orbit_r, 0.19 + 0.11 * stem_env + 0.04 * transient_kick);
        }
        workgroupBarrier();
    }

    if gid.x >= width || gid.y >= height { return; }

    let wf = f32(max(width, 1u));
    let hf = f32(max(height, 1u));
    let aspect = wf / hf;
    var uv = vec2<f32>((f32(gid.x) + 0.5) / wf * 2.0 - 1.0, 1.0 - (f32(gid.y) + 0.5) / hf * 2.0);

    let shake_vec = vec2<f32>(
        sin(u.time_seconds * 28.0 + u.beat_position * 7.0),
        cos(u.time_seconds * 34.0 - u.beat_position * 9.0),
    ) * (camera_shake * transient_kick * 0.016);

    let p_raw = (vec2<f32>(uv.x * aspect, uv.y) + shake_vec) / zoom;
    let preset_a = select(u.palette_id, partner_scene, morph_signed > 0.0);
    let preset_b = select(partner_scene, u.palette_id, morph_signed > 0.0);
    let eff_trans_mode = resolve_transition_mode(raw_trans_mode, preset_a, preset_b);
    var p_screen = warp_transition_domain(p_raw, morph_signed, eff_trans_mode, ts);
    if abs(rotation) > 0.0001 { p_screen = rotate_2d(p_screen, rotation); }
    switch mirror_mode {
        case 1u: { p_screen.x = abs(p_screen.x); uv.x = abs(uv.x); }
        case 2u: { p_screen.y = abs(p_screen.y); uv.y = abs(uv.y); }
        case 3u: { p_screen = abs(p_screen); uv = abs(uv); }
        case 4u: { p_screen = fold_kaleidoscope(p_screen, 8.0); }
        default: {}
    }
    if kaleidoscope > 1.5 && u.palette_id != 4u {
        p_screen = fold_kaleidoscope(p_screen, kaleidoscope);
    }

    var color = vec3<f32>(0.0);
    switch u.palette_id {
        case 1u: { color = render_studio_meters_bg(uv, p_screen, bass_pulse, beat_env, morph); }
        case 2u: { color = render_lissajous_crt_bg(p_screen, bass_pulse, beat_env, morph); }
        case 3u: { color = render_neon_tunnel(p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, morph); }
        case 4u: { color = render_fractal_mandala(p_screen, kaleidoscope, bass_pulse, transient_kick, centroid_norm, beat_env, morph); }
        case 5u: { color = render_plasma_aurora(uv, p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, morph); }
        case 6u: { color = render_radial_harmonics(p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, morph); }
        case 7u: { color = render_chladni_cymatics(p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, morph); }
        default: { color = render_cyberpunk_spectrum(uv, p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, morph); }
    }

    color = apply_color_theme(color, color_theme);
    let idx = gid.y * width + gid.x;
    if morph_signed > 0.001 {
        let prev_hdr = hdr_canvas[idx].xyz;
        color = composite_scene_transition(prev_hdr, color, p_raw, morph_signed, eff_trans_mode, bass_pulse, transient_kick, ts);
    }
    hdr_canvas[idx] = vec4<f32>(color, 1.0);
}
