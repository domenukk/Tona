/*! ---
name: background_scenic_odyssey
description: "Audio-reactive 3D scenic & nature-inspired GPU compute pass: Synthwave Canyon, Bioluminescent Voronoi Reef, Quantum Attractor Astrolabe, Relativistic Black Hole, Cyber-Noir Rain Skyline, Amethyst Crystal Cavern, Total Solar Eclipse, and Sacred Lotus Zen Garden (Presets 8..=15)."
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

fn rotate_y_cs(p: vec3<f32>, c: f32, s: f32) -> vec3<f32> {
    return vec3<f32>(c * p.x + s * p.z, p.y, -s * p.x + c * p.z);
}

fn rotate_x_cs(p: vec3<f32>, c: f32, s: f32) -> vec3<f32> {
    return vec3<f32>(p.x, c * p.y - s * p.z, s * p.y + c * p.z);
}

fn segment_dist_2d(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    return length(pa - ba * clamp(dot(pa, ba) / max(dot(ba, ba), 1e-6), 0.0, 1.0));
}

var<workgroup> wg_attractor_pos: array<vec4<f32>, 16>;
var<workgroup> wg_attractor_col: array<vec4<f32>, 16>;

// Preset 8: Chill Audio-Sculpted 3D Neon Wireframe Mountain Canyon, Scanline Sunset & Mirror Cyber-River
fn render_synthwave_canyon(uv: vec2<f32>, p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, ts: f32, morph: f32) -> vec3<f32> {
    let sky_t = clamp(uv.y * 0.5 + 0.5, 0.0, 1.0);
    let breath = 0.5 + 0.5 * sin(ts * 0.16 + centroid_norm * 1.0);
    var col = mix(vec3<f32>(0.18, 0.03, 0.24 + 0.05 * breath), vec3<f32>(0.012, 0.006, 0.048), pow(sky_t, 0.75));

    if p_screen.y > -0.08 {
        let star_cell = floor(p_screen * 34.0);
        let sh = hash21(star_cell);
        if sh > 0.94 {
            let sp = (star_cell + 0.5 + 0.28 * vec2<f32>(fract(sh * 13.7) - 0.5, fract(sh * 29.3) - 0.5)) / 34.0;
            let tw = 0.55 + 0.45 * sin(ts * 1.4 + sh * 40.0);
            col += vec3<f32>(0.85, 0.92, 1.25) * exp(-length(p_screen - sp) * 255.0) * tw * smoothstep(-0.02, 0.35, p_screen.y);
        }
        let sun_uv = p_screen - vec2<f32>(0.0, 0.26 + 0.04 * morph);
        let sun_r = length(sun_uv);
        let sun_rad = 0.42 + 0.020 * bass_pulse;
        if sun_r < sun_rad {
            let sy = clamp((sun_uv.y + sun_rad) / (2.0 * sun_rad), 0.0, 1.0);
            let gap = 0.20 * (1.0 - sy * 0.78);
            let stripe = smoothstep(gap, gap + 0.035, fract(sy * 11.0 - ts * 0.14));
            let sun_col = mix(vec3<f32>(1.42, 0.14, 0.64), vec3<f32>(1.56, 0.94, 0.30), pow(sy, 0.85));
            col = mix(col, sun_col, stripe * smoothstep(sun_rad, sun_rad - 0.010, sun_r));
        }
        let halo = exp(-max(sun_r - sun_rad * 0.65, 0.0) * 3.6) * (0.45 + 0.15 * bass_pulse);
        let rim_ring = exp(-abs(sun_r - (sun_rad + 0.035)) * 55.0) * (0.55 + 0.24 * beat_env);
        col += vec3<f32>(1.24, 0.22, 0.76) * halo + vec3<f32>(0.22, 0.94, 1.42) * rim_ring;
    }

    let ax = abs(p_screen.x);
    let valley_w = 0.24 + 0.14 * morph;
    let flank = smoothstep(valley_w * 0.65, 1.05, ax);
    let m_bin = sample_spectrum_smooth(clamp((ax - 0.10) / 1.25, 0.0, 1.0));
    let ridge_noise = 0.11 * sin(ax * 5.8 - ts * 0.12) + 0.07 * cos(p_screen.x * 11.2) + 0.04 * sin(ax * 19.0);
    let far_h = -0.06 + flank * ((0.38 + 0.18 * m_bin + ridge_noise) * (1.0 + 0.25 * morph));
    let near_h = -0.10 + smoothstep(valley_w, 1.12, ax) * (0.34 + 0.18 * m_bin + 0.10 * cos(ax * 8.2 + ts * 0.10));
    if p_screen.y < far_h && p_screen.y > -0.11 {
        let m_uv = (far_h - p_screen.y) / max(far_h + 0.11, 0.04);
        let wire_m = exp(-abs(fract(p_screen.x * 8.5 + m_uv * 0.6) - 0.5) * 26.0) + exp(-abs(fract(m_uv * 5.0 - ts * 0.10) - 0.5) * 22.0);
        let crest_far = exp(-abs(p_screen.y - far_h) * 110.0);
        let crest_near = exp(-abs(p_screen.y - near_h) * 90.0) * step(p_screen.y, near_h + 0.02);
        col = vec3<f32>(0.018, 0.008, 0.058)
            + vec3<f32>(0.18, 0.90, 1.40) * (wire_m * 0.34 + crest_far * (1.02 + 0.32 * beat_env))
            + vec3<f32>(1.38, 0.22, 0.88) * crest_near * 0.95;
    }

    // 3D Displaced Canyon Cliff Walls & Central Mirror Cyber-River
    let valley_flank = smoothstep(valley_w, 0.92, ax);
    let cliff_lift = valley_flank * (0.24 + 0.12 * m_bin + 0.06 * sin(ax * 7.2 + ts * 0.22));
    let fy = (-p_screen.y - 0.08) + cliff_lift;
    if fy > 0.015 && p_screen.y <= far_h {
        let z_depth = 1.55 / fy;
        let world_x = p_screen.x * z_depth;
        let world_z = z_depth + ts * 0.92;
        let canyon_wall = smoothstep(0.62, 2.15, abs(world_x));
        let fft_h = sample_spectrum_smooth(clamp((abs(world_x) - 0.45) / 4.0, 0.0, 1.0));
        let topo = sin(world_z * 0.42 + abs(world_x) * 1.25) * cos(world_z * 0.26 - abs(world_x) * 0.75);
        let elev = canyon_wall * (0.78 + 1.25 * fft_h + 0.52 * topo + 0.24 * bass_pulse);

        let gx = abs(fract(world_x * 1.12 + elev * 0.38) - 0.5);
        let gz = abs(fract(world_z * 0.68 + elev * 0.26) - 0.5);
        let fog = exp(-z_depth * 0.060);
        let wire = (smoothstep(0.054, 0.006, gx) + smoothstep(0.054, 0.006, gz)) * fog;
        let wall_col = mix(vec3<f32>(0.14, 0.90, 1.40), vec3<f32>(1.38, 0.22, 0.88), clamp(elev * 0.42 + 0.18 * breath + 0.14 * centroid_norm, 0.0, 1.0));
        let ripple = sin(world_z * 2.2 - ts * 1.3 + sin(world_x * 4.5 + ts * 0.7));
        let sun_refl = exp(-pow(p_screen.x * (3.2 + 0.45 * ripple), 2.0)) * (0.72 + 0.28 * ripple);
        let river_col = (vec3<f32>(0.10, 0.28, 0.62) * 0.52 + vec3<f32>(1.46, 0.48, 0.86) * sun_refl) * fog;
        let bank_glow = exp(-abs(abs(world_x) - 0.65) * 7.2) * fog * (0.75 + 0.35 * bass_pulse);
        col = mix(col, vec3<f32>(0.016, 0.008, 0.048), canyon_wall * fog * 0.78);
        col += wall_col * wire * (0.72 + 0.38 * fft_h + 0.22 * beat_env) * (0.34 + 0.66 * canyon_wall)
            + river_col * (1.0 - canyon_wall) * 0.88 + vec3<f32>(0.22, 0.98, 1.45) * bank_glow * 0.68;
    }
    return col + vec3<f32>(0.04, 0.01, 0.06) * transient_kick * 0.12;
}

// Preset 9: Bioluminescent 2nd-Order Voronoi Cellular Coral Reef & Deep Abyssal Caustics
fn render_voronoi_caustics(p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, ts: f32, morph: f32) -> vec3<f32> {
    let p = p_screen * (2.85 - 0.18 * bass_pulse - 0.35 * morph) + vec2<f32>(ts * 0.08, -ts * 0.06);
    let ip = floor(p);
    let fp = fract(p);

    var d1 = 8.0; var d2 = 8.0; var cell_id = 0.0;
    var min_vec = vec2<f32>(0.0);
    let orbit_amp = 0.36 - 0.14 * morph;
    for (var j: i32 = -1; j <= 1; j = j + 1) {
        for (var i: i32 = -1; i <= 1; i = i + 1) {
            let g = vec2<f32>(f32(i), f32(j));
            let cell = ip + g;
            let h1 = hash21(cell);
            let h2 = hash21(cell + vec2<f32>(17.3, 31.7));
            let stem_mod = u.stems[u32(h1 * 7.99) & 7u].envelope;
            let orbit = 0.5 + orbit_amp * sin(ts * (0.36 + 0.25 * h2) + vec2<f32>(h1, h2) * TAU + stem_mod * 0.85);
            let rel = g + orbit - fp;
            let dist = length(rel);
            if dist < d1 { d2 = d1; d1 = dist; cell_id = h1; min_vec = rel; } else if dist < d2 { d2 = dist; }
        }
    }

    let edge = d2 - d1;
    let membrane = exp(-edge * 20.0) + smoothstep(0.045, 0.005, edge) * 0.88;
    let spec_v = sample_spectrum_smooth(cell_id);
    let polyp_ang = atan2(min_vec.y, min_vec.x);
    let tent_n = 14.0 + floor(morph * 6.0);
    let tentacles = (0.5 + 0.5 * sin(polyp_ang * tent_n + d1 * 16.0 - ts * 1.4)) * smoothstep(0.48, 0.08, d1) * smoothstep(0.02, 0.14, d1);
    let nucleus = exp(-d1 * 8.5) * (0.62 + 0.65 * spec_v) + exp(-abs(d1 - (0.20 + 0.06 * morph)) * 32.0) * 0.45 * (0.5 + spec_v) + tentacles * 0.38;
    let sub_caustic = fbm2d_3(p_screen * 2.2 - vec2<f32>(ts * 0.07, ts * 0.05));
    let pal = iq_palette(cell_id * 0.75 + centroid_norm * 0.28 + ts * 0.02, vec3<f32>(0.42, 0.52, 0.65), vec3<f32>(0.45, 0.42, 0.42), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(0.02, 0.35, 0.68));
    var col = vec3<f32>(0.006, 0.024, 0.058) + vec3<f32>(0.04, 0.20, 0.36) * smoothstep(0.35, 0.82, sub_caustic);
    col += pal * nucleus * (0.78 + 0.38 * bass_pulse);
    let mem_col = mix(vec3<f32>(0.14, 1.25, 0.96), vec3<f32>(1.15, 0.32, 0.92), fract(cell_id * 3.7 + centroid_norm * 0.4));
    return col + mem_col * membrane * (0.68 + 0.32 * beat_env + 0.22 * transient_kick);
}

// Preset 10: 3D Strange Attractor Ribbon Trajectory, Gyroscope Harmonics & Probability Orbitals
fn render_quantum_attractor(p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, ts: f32, morph: f32) -> vec3<f32> {
    let r = length(p_screen);
    let theta = atan2(p_screen.y, p_screen.x);
    var col = vec3<f32>(0.008, 0.012, 0.034) * exp(-r * 0.42);

    // Precision astrolabe degree bezel & concentric harmonic shells
    let astro_ring = exp(-abs(r - 0.86) * 85.0) * 0.55 + exp(-abs(r - (0.54 + 0.12 * morph)) * 90.0) * 0.32;
    let deg_ticks = smoothstep(0.018, 0.0, abs(r - 0.86)) * smoothstep(0.34, 0.12, abs(fract(theta / (PI / 36.0)) - 0.5));
    col += vec3<f32>(0.16, 0.48, 0.78) * astro_ring + vec3<f32>(0.85, 0.68, 0.28) * deg_ticks * 0.65;

    // Smooth analytical 3D gyroscope / Lissajous harmonic orbital ribbons
    for (var k: u32 = 0u; k < 3u; k = k + 1u) {
        let fk = f32(k);
        let p_tilted = rotate_2d(p_screen, ts * (0.14 - 0.05 * fk) + fk * 1.0471976 + morph * 0.52);
        let orb_rx = 0.68 - 0.08 * fk + 0.05 * bass_pulse + 0.06 * morph;
        let orb_ry = (0.24 + 0.06 * fk + 0.10 * morph) * (0.75 + 0.25 * sin(ts * 0.35 + fk * 2.1));
        let d_ellipse = abs(length(vec2<f32>(p_tilted.x / orb_rx, p_tilted.y / orb_ry)) - 1.0) * min(orb_rx, orb_ry);
        let spec_k = sample_spectrum_smooth(clamp(fk * 0.35 + abs(theta) / TAU, 0.0, 1.0));
        let wave_mod = 0.012 * sin(theta * (6.0 + fk * 2.0) - ts * 1.5) * (0.4 + spec_k);
        let d_ribbon = abs(d_ellipse + wave_mod);
        let rib_glow = exp(-d_ribbon * 75.0) * 0.68 + smoothstep(0.008, 0.001, d_ribbon) * 0.85;
        let rib_col = iq_palette(fk * 0.28 + centroid_norm * 0.3 + ts * 0.03, vec3<f32>(0.52, 0.48, 0.58), vec3<f32>(0.45, 0.45, 0.45), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(0.0, 0.33, 0.67));
        col += rib_col * rib_glow * (0.65 + 0.45 * spec_k);
    }

    let energy_gain = 0.65 + 0.30 * beat_env + 0.20 * transient_kick;
    for (var i: u32 = 0u; i < 16u; i = i + 1u) {
        let pos_r = wg_attractor_pos[i];
        let next_pos = wg_attractor_pos[(i + 1u) & 15u];
        let col_w = wg_attractor_col[i];
        let proj = pos_r.xy;
        let d_node_sq = dot(p_screen - proj, p_screen - proj);
        let d_seg = segment_dist_2d(p_screen, proj, next_pos.xy);
        let seg_glow = exp(-d_seg * 68.0) * 0.38 + smoothstep(0.008, 0.0012, d_seg) * 0.48;
        let node_glow = pos_r.w / (1.0 + d_node_sq * 1100.0);
        col += col_w.xyz * ((node_glow + seg_glow * 0.55) * energy_gain);
    }

    let core_cloud = exp(-r * 9.5) * (0.75 + 0.45 * bass_pulse);
    return col + vec3<f32>(0.45, 0.95, 1.45) * core_cloud;
}

// Preset 11: Relativistic Black Hole, Einstein Lensing & Keplerian Accretion Disk
fn render_blackhole_gravitational(p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, ts: f32, morph: f32) -> vec3<f32> {
    let r = max(length(p_screen), 0.001);
    let rs = 0.21 + 0.020 * bass_pulse;
    let einstein_r = rs * (1.48 + 0.22 * morph);
    let lensed_p = p_screen * (1.0 - (einstein_r * einstein_r) / max(r * r, 0.018));
    let neb = fbm2d_3(lensed_p * 1.8 + vec2<f32>(ts * 0.025, -ts * 0.018));
    var col = vec3<f32>(0.005, 0.008, 0.020) + vec3<f32>(0.04, 0.08, 0.20) * smoothstep(0.38, 0.85, neb) * step(rs, r);

    let star_grid = lensed_p * 24.0;
    let star_hash = hash21(floor(star_grid));
    if star_hash > 0.82 && r > rs {
        let star_uv = fract(star_grid) - 0.5 - 0.62 * vec2<f32>(fract(star_hash * 17.3) - 0.5, fract(star_hash * 31.7) - 0.5);
        col += mix(vec3<f32>(0.68, 0.88, 1.38), vec3<f32>(1.38, 0.96, 0.68), fract(star_hash * 9.1)) * exp(-dot(star_uv, star_uv) * 85.0) * (star_hash - 0.82) * 6.5;
    }

    let tilt_p = rotate_2d(p_screen, -0.22 + 0.36 * morph);
    let disk_squash = 4.2 - 1.2 * morph;
    // Primary inclined Keplerian disk + smooth circular Einstein-lensed upper/lower arch
    let disk_r_primary = length(vec2<f32>(tilt_p.x, tilt_p.y * disk_squash));
    let disk_r_lensed = length(vec2<f32>(tilt_p.x * 0.95, (abs(tilt_p.y) - rs * 0.45) * 1.35)) + rs * 0.32;
    let primary_mask = select(step(rs * 0.98, r), 1.0, tilt_p.y < 0.0);

    for (var pass_idx: u32 = 0u; pass_idx < 2u; pass_idx = pass_idx + 1u) {
        let disk_r = select(disk_r_primary, disk_r_lensed, pass_idx == 1u);
        let weight = select(primary_mask, step(rs * 0.98, r) * 0.76 * smoothstep(0.02, 0.22, abs(tilt_p.y)), pass_idx == 1u);
        if disk_r > rs * 1.08 && disk_r < 1.38 && weight > 0.01 {
            let radial_u = clamp((disk_r - rs * 1.08) / 0.98, 0.0, 1.0);
            let fft_mag = sample_spectrum_smooth(radial_u);
            let swirl_ang = atan2(tilt_p.y * select(disk_squash, 1.35, pass_idx == 1u), tilt_p.x);
            // Multi-ring Keplerian spiral dust filaments & turbulent shear lanes
            let kepler_omega = 1.65 / pow(max(radial_u + 0.18, 0.18), 0.75);
            let spiral_arms = 0.5 + 0.5 * sin(radial_u * 38.0 - ts * kepler_omega + swirl_ang * 2.0 + sin(radial_u * 18.0 - ts * 0.85));
            let fine_rings = 0.65 + 0.35 * cos(radial_u * 82.0 + swirl_ang - ts * 2.2);
            let dust_lane = smoothstep(0.18, 0.42, spiral_arms * fine_rings);
            // Relativistic Doppler beaming: approaching side (-x) strongly blue/white boosted, receding side (+x) redshifted & dimmed
            let beta_proj = clamp(-tilt_p.x / max(disk_r, 0.10), -1.0, 1.0);
            let doppler = clamp(0.68 + 0.64 * beta_proj, 0.20, 1.48);
            let disk_profile = exp(-pow((disk_r - 0.50) / 0.33, 2.0)) * (0.42 + 0.58 * spiral_arms * fine_rings + 0.68 * fft_mag) * (0.55 + 0.45 * dust_lane);
            let base_temp = mix(
                mix(vec3<f32>(0.92, 1.16, 1.78), vec3<f32>(1.62, 0.92, 0.34), smoothstep(0.0, 0.44, radial_u)),
                vec3<f32>(1.38, 0.22, 0.10),
                smoothstep(0.42, 0.95, radial_u),
            );
            let temp_col = mix(base_temp, vec3<f32>(0.95, 1.25, 1.85), max(beta_proj, 0.0) * 0.28 * (1.0 - radial_u));
            col += temp_col * disk_profile * doppler * weight * (0.85 + 0.30 * beat_env + 0.15 * centroid_norm);
        }
    }

    // Razor-sharp inner relativistic photon ring at 1.04 * rs + secondary sub-ring
    let photon_ring = exp(-abs(r - rs * 1.04) * 145.0) * 1.35 + exp(-abs(r - rs * 1.10) * 65.0) * 0.42;
    let shadow_mask = select(smoothstep(rs * 0.97, rs * 1.02, r), 1.0, disk_r_primary > rs * 1.08 && disk_r_primary < 0.96 && tilt_p.y < -0.01);
    col = col * shadow_mask + vec3<f32>(1.72, 1.28, 0.68) * photon_ring * (1.08 + 0.42 * bass_pulse + 0.28 * transient_kick);
    return col;
}

// Preset 12: Cyber-Noir Neo-Tokyo Skyline, Illuminated Window Equalizer & Rain-Slicked Street Reflections
fn render_cyber_city_rain(uv: vec2<f32>, p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, ts: f32, morph: f32) -> vec3<f32> {
    let horizon_y = -0.16;
    var sample_p = p_screen;
    var refl_atten = 1.0;
    var puddle_ring = 0.0;

    if p_screen.y < horizon_y {
        let depth_y = max(horizon_y - p_screen.y, 0.008);
        let z_street = 0.85 / depth_y;
        let wx = p_screen.x * z_street;
        let wz = z_street + ts * 0.45;
        let ripple = sin(wz * 8.5 - ts * 2.6 + sin(wx * 5.0)) * 0.015 * smoothstep(0.0, 0.45, depth_y);
        sample_p = vec2<f32>(p_screen.x + ripple, 2.0 * horizon_y - p_screen.y + ripple * 0.6);
        refl_atten = (0.55 + 0.25 * exp(-depth_y * 3.5)) * smoothstep(0.95, 0.02, depth_y);
        let p_cell = floor(vec2<f32>(wx * 1.8, wz * 1.8));
        let ph = hash21(p_cell);
        if ph > 0.55 {
            let p_uv = fract(vec2<f32>(wx * 1.8, wz * 1.8)) - 0.5;
            let ring_r = fract(ts * 0.55 + ph * 3.7) * 0.45;
            puddle_ring = exp(-abs(length(p_uv) - ring_r) * 48.0) * (1.0 - ring_r * 2.1) * exp(-z_street * 0.14);
        }
    }

    let sky_h = clamp((sample_p.y - horizon_y) / 1.16, 0.0, 1.0);
    var col = mix(vec3<f32>(0.13, 0.045, 0.22) + vec3<f32>(0.03, 0.07, 0.12) * bass_pulse, vec3<f32>(0.010, 0.016, 0.044), pow(sky_h, 0.7));
    let b1 = sample_p.x - (-0.45 + (sample_p.y - horizon_y) * sin(ts * 0.18 + morph * 1.2) * 0.52);
    let b2 = sample_p.x - (0.48 + (sample_p.y - horizon_y) * cos(ts * 0.15 - morph * 1.2) * 0.52);
    col += (vec3<f32>(0.12, 0.75, 1.25) * exp(-abs(b1) * 7.5) * 0.22 + vec3<f32>(1.25, 0.18, 0.78) * exp(-abs(b2) * 7.5) * 0.20) * (1.0 - sky_h * 0.6);

    for (var layer: u32 = 0u; layer < 2u; layer = layer + 1u) {
        let lf = f32(layer);
        let scale_x = select(5.2, 3.6, layer == 1u);
        let bx = sample_p.x * scale_x + select(ts * 0.03, -ts * 0.018, layer == 1u) + lf * 7.3;
        let b_id = floor(bx);
        let b_uv = fract(bx);
        let bh = hash21(vec2<f32>(b_id, lf * 13.0 + 3.0));
        let fft_bin = sample_spectrum_smooth(clamp(abs(sample_p.x) * 0.65 + bh * 0.25, 0.0, 1.0));
        let top_y = horizon_y + (select(0.34, 0.24, layer == 1u) + bh * select(0.48, 0.38, layer == 1u) + 0.10 * fft_bin) * (1.0 + 0.25 * morph);
        let half_w = select(0.44, 0.40, layer == 1u);

        let spire_mask = step(abs(b_uv - 0.5), 0.016) * step(sample_p.y, top_y + 0.09) * step(top_y, sample_p.y);
        let beacon = exp(-length(vec2<f32>((b_uv - 0.5) * scale_x, sample_p.y - (top_y + 0.09))) * 58.0);
        col += vec3<f32>(1.42, 0.22, 0.45) * (spire_mask * 0.42 + beacon * (0.62 + 0.48 * beat_env));

        if abs(b_uv - 0.5) < half_w && sample_p.y < top_y && sample_p.y >= horizon_y {
            var b_col = vec3<f32>(0.012, 0.016, 0.032) * (1.0 - 0.35 * lf);
            let gx_s = select(12.0, 8.0, layer == 1u);
            let gy_s = select(32.0, 22.0, layer == 1u);
            let wx_grid = fract(b_uv * gx_s);
            let wy_grid = fract((sample_p.y - horizon_y) * gy_s);
            let floor_id = floor((sample_p.y - horizon_y) * gy_s);
            let suite_id = floor(b_uv * (gx_s * 0.5));
            let wh = hash21(vec2<f32>(suite_id + b_id * 11.0, floor_id + lf * 29.0));
            let win_mask = step(0.18, wx_grid) * step(wx_grid, 0.82) * step(0.24, wy_grid) * step(wy_grid, 0.78);
            let eq_level = horizon_y + (top_y - horizon_y) * clamp(0.25 + 0.75 * fft_bin, 0.0, 1.0);
            let is_lit = step(0.46, wh) * (0.42 + 0.82 * smoothstep(eq_level + 0.08, eq_level - 0.06, sample_p.y));
            let win_col = mix(mix(vec3<f32>(0.18, 0.92, 1.42), vec3<f32>(1.42, 0.22, 0.82), fract(wh * 7.3)), vec3<f32>(1.50, 0.92, 0.36), step(0.74, fract(wh * 13.1)));
            b_col += win_col * win_mask * is_lit * (0.62 + 0.50 * fft_bin + 0.22 * beat_env);
            b_col += mix(vec3<f32>(0.20, 0.92, 1.42), vec3<f32>(1.42, 0.24, 0.85), bh) * exp(-abs(sample_p.y - top_y) * 95.0) * 0.88;
            col = b_col;
        }
    }

    let pier_mod = 0.45 + 0.55 * smoothstep(-0.2, 0.6, sin(p_screen.x * 18.0));
    let boulevard_glow = exp(-abs(p_screen.y - horizon_y) * 85.0) * pier_mod * (0.48 + 0.32 * bass_pulse);
    col = col * refl_atten + vec3<f32>(0.22, 0.88, 1.38) * (boulevard_glow + puddle_ring * 0.82);

    let rain_uv = vec2<f32>(p_screen.x * 20.0 + p_screen.y * 4.0, p_screen.y * 4.5 + ts * 3.6);
    if hash21(floor(rain_uv)) > 0.91 {
        let r_frac = fract(rain_uv);
        let streak = exp(-abs(r_frac.x - 0.5) * 32.0) * smoothstep(0.0, 0.45, r_frac.y) * smoothstep(1.0, 0.45, r_frac.y);
        col += vec3<f32>(0.42, 0.85, 1.32) * streak * (0.32 + 0.30 * transient_kick + 0.22 * centroid_norm);
    }
    return col;
}

fn sd_hex_prism(p_in: vec3<f32>, h: vec2<f32>) -> f32 {
    let k = vec3<f32>(-0.8660254, 0.5, 0.57735027);
    let p = abs(p_in);
    let d_xy = p.xy - 2.0 * min(dot(k.xy, p.xy), 0.0) * k.xy;
    let d1 = length(d_xy - vec2<f32>(clamp(d_xy.x, -k.z * h.x, k.z * h.x), h.x)) * sign(d_xy.y - h.x);
    let d2 = p.z - h.y;
    return min(max(d1, d2), 0.0) + length(max(vec2<f32>(d1, d2), vec2<f32>(0.0)));
}

fn crystal_cavern_sdf(p: vec3<f32>, bass_pulse: f32) -> f32 {
    // Organic geode basal rock mound anchoring the radiating amethyst crystal cluster
    let p_mound = (p - vec3<f32>(0.0, -0.44, -0.26)) * vec3<f32>(0.72, 1.45, 0.85);
    var d = (length(p_mound) - 0.48) + 0.03 * sin(p.x * 9.0) * cos(p.z * 9.0);
    for (var i: u32 = 0u; i < 7u; i = i + 1u) {
        let c = wg_attractor_pos[i];
        let rot_q = rotate_x_cs(rotate_y_cs(p - c.xyz, wg_attractor_col[i].x, wg_attractor_col[i].y), wg_attractor_col[i].z, wg_attractor_col[i].w);
        let h_len = 0.54 + 0.06 * f32(i == 0u) + 0.04 * f32((i & 1u) == 0u);
        let taper = clamp(1.0 - (rot_q.z + 0.42) * 0.56, 0.08, 1.25);
        let d_cryst = sd_hex_prism(vec3<f32>(rot_q.xy / taper, rot_q.z), vec2<f32>(c.w * (0.94 + 0.14 * bass_pulse), h_len)) * taper * 0.85;
        d = smin(d, d_cryst, 0.055);
    }
    return d;
}

fn calc_crystal_normal(p: vec3<f32>, bass_pulse: f32) -> vec3<f32> {
    let e = vec2<f32>(0.0025, -0.0025);
    return normalize(
        e.xyy * crystal_cavern_sdf(p + e.xyy, bass_pulse) + e.yyx * crystal_cavern_sdf(p + e.yyx, bass_pulse) +
        e.yxy * crystal_cavern_sdf(p + e.yxy, bass_pulse) + e.xxx * crystal_cavern_sdf(p + e.xxx, bass_pulse)
    );
}

// Preset 13: 3D SDF Raymarched Amethyst & Quartz Crystal Geode Cavern & Subterranean Mirror Lake
fn render_crystal_cavern(uv: vec2<f32>, p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, ts: f32, morph: f32) -> vec3<f32> {
    let water_y = -0.22;
    var ray_p = p_screen;
    var water_tint = 1.0;
    if p_screen.y < water_y {
        let dy = max(water_y - p_screen.y, 0.006);
        let ripple = sin(dy * 38.0 - ts * 1.8 + sin(p_screen.x * 8.5 + ts * 0.8)) * 0.014 * smoothstep(0.0, 0.35, dy);
        ray_p = vec2<f32>(p_screen.x + ripple, 2.0 * water_y - p_screen.y + ripple * 0.5);
        water_tint = 0.68 * smoothstep(0.88, 0.0, dy);
    }

    // Analytical bounding-sphere intersection culling around the 7-crystal geode cluster
    let ro = vec3<f32>(0.0, 0.08, 2.55);
    let rd = normalize(vec3<f32>(ray_p, -1.55));
    let ro_rel = vec3<f32>(0.0, -0.06, 2.86);
    let b_sph = dot(ro_rel, rd);
    let disc_sph = b_sph * b_sph - 6.15;

    var t = 0.2;
    var hit = false;
    var min_d = 10.0;
    if disc_sph > 0.0 {
        let sqrt_disc = sqrt(disc_sph);
        t = max(-b_sph - sqrt_disc, 0.2);
        let t_end = min(-b_sph + sqrt_disc, 4.1);
        for (var step: u32 = 0u; step < 20u; step = step + 1u) {
            let d = crystal_cavern_sdf(ro + rd * t, bass_pulse);
            min_d = min(min_d, d);
            if d < 0.0028 { hit = true; break; }
            t += d * 0.90;
            if t > t_end { break; }
        }
    }

    var col = vec3<f32>(0.0);
    if hit {
        let pos = ro + rd * t;
        let n_base = calc_crystal_normal(pos, bass_pulse);
        let is_base_rock = smoothstep(-0.18, -0.34, pos.y);
        let facet_n = normalize(n_base + 0.14 * (1.0 - is_base_rock) * vec3<f32>(sin(pos.x * 22.0 + pos.z * 14.0), cos(pos.y * 22.0 - pos.x * 12.0), sin(pos.z * 18.0)));
        let key_dir = vec3<f32>(0.45355736, 0.72569178, 0.51715539);
        let diff = max(dot(facet_n, key_dir), 0.0);
        let spec = pow(max(dot(facet_n, normalize(key_dir - rd)), 0.0), 48.0) * (1.0 - 0.65 * is_base_rock);
        let fresnel = pow(1.0 - max(dot(n_base, -rd), 0.0), 2.5);
        let subsurf = sample_spectrum_smooth(clamp(abs(pos.x) * 0.55 + abs(pos.y) * 0.4, 0.0, 1.0));
        let cryst_col = mix(vec3<f32>(0.68, 0.18, 1.38), vec3<f32>(0.18, 0.98, 1.46), clamp(pos.y * 0.7 + 0.45 + centroid_norm * 0.3, 0.0, 1.0));
        let rock_col = vec3<f32>(0.05, 0.03, 0.11);
        let body_col = mix(cryst_col, rock_col, is_base_rock);
        col = body_col * (0.28 + 0.70 * diff + 0.82 * subsurf * (1.0 - 0.7 * is_base_rock) * (0.7 + 0.45 * bass_pulse))
            + vec3<f32>(0.48, 1.28, 1.58) * fresnel * (0.88 + 0.42 * beat_env) + vec3<f32>(1.62, 1.42, 1.72) * spec;
    } else {
        let cav_wall = fbm2d_3(ray_p * 2.2 + vec2<f32>(0.0, ts * 0.03));
        col = mix(vec3<f32>(0.09, 0.022, 0.18), vec3<f32>(0.012, 0.025, 0.068), clamp(length(ray_p) * 0.65, 0.0, 1.0)) * (0.68 + 0.55 * cav_wall);
        let spec_glow = sample_spectrum_smooth(clamp(abs(ray_p.x) * 0.65, 0.0, 1.0));
        // Natural FBM-sculpted cavern arch & stalactites
        let fbm_arch = fbm2d_3(vec2<f32>(ray_p.x * 3.8, 1.7)) * 0.24 + 0.08 * abs(sin(ray_p.x * 7.2 + cav_wall * 2.5));
        let stalactite_h = 0.90 - 0.30 * smoothstep(0.12, 1.15, abs(ray_p.x)) - fbm_arch * (0.65 + 0.55 * spec_glow + 0.25 * morph);
        if ray_p.y > stalactite_h {
            let st_edge = exp(-abs(ray_p.y - stalactite_h) * 48.0);
            col = vec3<f32>(0.035, 0.014, 0.082) * (0.6 + 0.4 * cav_wall) + vec3<f32>(0.58, 0.24, 1.28) * st_edge * (0.78 + 0.45 * beat_env);
        }
        let aura = exp(-length(ray_p * vec2<f32>(0.72, 1.10) - vec2<f32>(0.0, 0.06)) * 2.2) * (0.45 + 0.48 * spec_glow + 0.25 * bass_pulse);
        let halo = exp(-max(min_d, 0.0) * 14.0) * (0.30 + 0.28 * bass_pulse);
        col += mix(vec3<f32>(0.75, 0.22, 1.35), vec3<f32>(0.18, 1.05, 1.45), centroid_norm) * (aura + halo);
    }

    let spore_grid = ray_p * 11.0 - vec2<f32>(sin(ts * 0.22), ts * 0.32);
    let sh = hash21(floor(spore_grid));
    if sh > 0.85 {
        let jitter = 0.34 * vec2<f32>(sin(ts * 0.9 + sh * 19.0), cos(ts * 0.7 + sh * 31.0));
        let suv = fract(spore_grid) - 0.5 - jitter;
        col += vec3<f32>(0.32, 1.32, 1.15) * exp(-dot(suv, suv) * 48.0) * (0.5 + 0.5 * sin(ts * 2.0 + sh * 30.0)) * (0.62 + 0.38 * transient_kick);
    }
    let shore_mod = 0.55 + 0.45 * sin(p_screen.x * 12.0 + ts * 0.5);
    let shore = exp(-abs(p_screen.y - water_y) * 95.0) * shore_mod * (0.42 + 0.32 * bass_pulse);
    return col * water_tint + vec3<f32>(0.26, 0.92, 1.38) * shore * 0.48;
}

// Preset 14: Total Solar Eclipse, Diamond-Ring Flare, H-Alpha Prominences & Magnetic Coronal Streamers
fn render_solar_eclipse(p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, ts: f32, morph: f32) -> vec3<f32> {
    let moon_offset = vec2<f32>(sin(morph * PI) * 0.045, 0.0);
    let p_moon = p_screen - moon_offset;
    let r = length(p_screen);
    let r_moon = length(p_moon);
    let theta = atan2(p_screen.y, p_screen.x);
    let moon_r = 0.29 + 0.010 * bass_pulse;
    let fft_mag = sample_spectrum_smooth(abs(theta) / PI);

    var col = vec3<f32>(0.004, 0.007, 0.018) * exp(-r * 0.35);
    let star_grid = p_screen * 22.0;
    let sh = hash21(floor(star_grid));
    if sh > 0.86 && r_moon > moon_r * 1.15 {
        let star_uv = fract(star_grid) - 0.5 - 0.64 * vec2<f32>(fract(sh * 17.3) - 0.5, fract(sh * 31.7) - 0.5);
        col += vec3<f32>(0.85, 0.92, 1.25) * exp(-dot(star_uv, star_uv) * 88.0) * smoothstep(moon_r * 1.15, moon_r * 1.75, r_moon);
    }

    if r_moon > moon_r * 0.98 {
        let dr = max(r_moon - moon_r, 0.0);
        let dipole_curve = theta + 0.24 * sin(theta * 2.0) * dr * 2.2;
        let fine_rays = 0.5 + 0.5 * sin(dipole_curve * 26.0 + sin(dipole_curve * 11.0 - ts * 0.25));
        let streamer_len = 0.22 + 0.38 * fft_mag + 0.18 * pow(abs(cos(theta)), 1.8);
        let corona_env = exp(-dr / max(streamer_len, 0.08)) * exp(-dr * 1.85) * (0.58 + 0.42 * fine_rays);
        let corona_col = mix(vec3<f32>(1.58, 1.15, 0.58), vec3<f32>(0.48, 0.85, 1.45), clamp(dr * 1.65 + centroid_norm * 0.22, 0.0, 1.0));
        col += corona_col * corona_env * (0.85 + 0.32 * beat_env);

        let prom_wave = sin(theta * 8.0 + ts * 0.32) * cos(theta * 14.0 - ts * 0.24);
        let prom_h = 0.016 + 0.042 * max(prom_wave, 0.0) * (0.55 + 0.75 * fft_mag);
        let prom_arc = exp(-abs(dr - prom_h) * 85.0) * step(0.08, prom_wave);
        col += vec3<f32>(1.85, 0.18, 0.46) * prom_arc * (0.95 + 0.55 * bass_pulse);

        let flare_ang = ts * 0.12 + 0.45 + morph * PI;
        let ang_diff = length(vec2<f32>(cos(theta) - cos(flare_ang), sin(theta) - sin(flare_ang)));
        let diamond_pos = moon_offset + vec2<f32>(cos(flare_ang), sin(flare_ang)) * moon_r;
        let d_flare = p_screen - diamond_pos;
        let diamond = exp(-length(d_flare) * 15.0) * (0.78 + 0.52 * beat_env + 0.48 * transient_kick);
        let limb_rim = exp(-dr * 88.0) * (0.68 + 0.65 * exp(-ang_diff * 3.5));
        let anamorphic = exp(-abs(d_flare.y) * 58.0) * exp(-abs(d_flare.x) * 2.6) * 0.48;
        col += vec3<f32>(1.68, 1.40, 0.94) * (diamond * 1.18 + limb_rim * 0.95 + anamorphic);
    }

    if r_moon < moon_r {
        let sphere_z = sqrt(max(moon_r * moon_r - dot(p_moon, p_moon), 0.0)) / moon_r;
        let crater = fbm2d_3(p_moon * 7.5 + vec2<f32>(1.4, 2.8));
        col = vec3<f32>(0.015, 0.024, 0.046) * (0.55 + 0.45 * crater) * (0.4 + 0.6 * sphere_z)
            + exp(-(moon_r - r_moon) * 90.0) * vec3<f32>(0.68, 0.42, 0.25) * 0.25;
    }
    return col;
}

// Preset 15: Sacred Golden-Ratio Translucent Lotus & Moonlit Acoustic Ripple Zen Garden
fn render_lotus_zen_garden(p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, ts: f32, morph: f32) -> vec3<f32> {
    let p = p_screen * vec2<f32>(1.0, 1.18 - 0.14 * morph);
    let r = length(p);
    let theta = atan2(p.y, p.x);

    let wave_phase = r * 20.0 - ts * 1.45 + bass_pulse * 1.5;
    let pond_ripple = sin(wave_phase) * exp(-r * 1.10);
    let ripple_crest = exp(-abs(sin(wave_phase) - 0.85) * 14.0) * exp(-r * 0.95) * step(0.42, r);
    var col = mix(vec3<f32>(0.012, 0.042, 0.065), vec3<f32>(0.005, 0.016, 0.032), clamp(r * 0.72, 0.0, 1.0))
        + vec3<f32>(0.12, 0.68, 0.85) * (smoothstep(0.35, 0.92, pond_ripple) * 0.38 + ripple_crest * (0.55 + 0.45 * bass_pulse));

    // Floating emerald lily pads in the outer pond
    for (var pad_i: u32 = 0u; pad_i < 3u; pad_i = pad_i + 1u) {
        let pf = f32(pad_i);
        let pad_ang = pf * 2.0943951 + 0.65 + ts * 0.03;
        let pad_center = vec2<f32>(cos(pad_ang) * 1.02, sin(pad_ang) * 0.68);
        let dp = p_screen - pad_center;
        let pad_r = length(dp);
        let notch = atan2(dp.y, dp.x) - pad_ang;
        if pad_r < 0.16 && abs(sin(notch * 0.5)) > 0.18 {
            let pad_rim = exp(-abs(pad_r - 0.15) * 120.0);
            col = mix(col, vec3<f32>(0.04, 0.24, 0.18) + vec3<f32>(0.18, 0.78, 0.55) * pad_rim, smoothstep(0.16, 0.145, pad_r));
        }
    }

    var lotus_accum = vec3<f32>(0.0);
    var lotus_mask = 0.0;
    let bloom_open = 1.0 + 0.22 * morph;
    for (var tier: u32 = 0u; tier < 4u; tier = tier + 1u) {
        let tf = f32(tier);
        let num_petals = 8.0 + tf * 4.0;
        let tier_rot = ts * (0.06 - tf * 0.022) + tf * 0.3926991 + morph * (0.18 - tf * 0.08);
        let a_rel = (theta + tier_rot + PI) / TAU * num_petals;
        let p_idx = floor(a_rel);
        let p_u = (fract(a_rel) - 0.5) * 2.0;

        let bin_val = sample_spectrum_smooth(clamp((tf * 0.22 + fract(p_idx * 0.17)), 0.0, 1.0));
        let inner_r = (0.05 + tf * 0.13) * bloom_open;
        let tip_r = inner_r + (0.24 + 0.06 * tf + 0.08 * bin_val + 0.035 * bass_pulse) * bloom_open;
        let r_norm = (r - inner_r) / max(tip_r - inner_r, 0.01);

        if r_norm > 0.0 && r_norm < 1.08 {
            let petal_width = sin(clamp(r_norm, 0.0, 1.0) * PI) * (1.0 - 0.25 * r_norm * r_norm);
            let edge_d = abs(p_u) - petal_width;
            if edge_d < 0.08 {
                let p_body = smoothstep(0.03, -0.04, edge_d);
                let gold_rim = exp(-abs(edge_d) * 42.0) * smoothstep(1.06, 0.05, r_norm);
                let center_vein = exp(-abs(p_u) * 24.0) * p_body * 0.55;
                let petal_col = mix(vec3<f32>(0.95, 0.28, 0.68), vec3<f32>(0.22, 0.92, 0.88), clamp(tf * 0.28 + r_norm * 0.35 + centroid_norm * 0.25, 0.0, 1.0));
                let gold_col = vec3<f32>(1.52, 1.08, 0.38);
                let layer_col = petal_col * p_body * (0.38 + 0.52 * r_norm + 0.45 * bin_val) + gold_col * (gold_rim * (0.85 + 0.42 * beat_env) + center_vein);
                lotus_accum = mix(lotus_accum, layer_col, clamp(p_body * 0.78, 0.0, 1.0)) + gold_col * gold_rim * 0.35;
                lotus_mask = max(lotus_mask, p_body);
            }
        }
    }

    let seed_dots = (0.5 + 0.5 * sin(r * 95.0) * cos(theta * 13.0 - r * 35.0)) * smoothstep(0.11, 0.02, r);
    let heart_glow = exp(-r * 14.0) * (0.92 + 0.40 * bass_pulse) + seed_dots * 0.55;
    let stamen_ring = exp(-abs(r - (0.088 + 0.014 * beat_env)) * 85.0) * (0.7 + 0.3 * sin(theta * 24.0 + ts * 1.2));
    col = mix(col, lotus_accum, clamp(lotus_mask * 0.92, 0.0, 1.0)) + lotus_accum * 0.32 + vec3<f32>(1.58, 1.12, 0.35) * (heart_glow + stamen_ring * 1.12);

    let ff_grid = p_screen * 7.5 - vec2<f32>(sin(ts * 0.18) * 0.5, ts * 0.16);
    let fh = hash21(floor(ff_grid));
    if fh > 0.83 {
        let f_uv = fract(ff_grid) - 0.5 - 0.32 * vec2<f32>(sin(ts * 0.75 + fh * 19.0), cos(ts * 0.62 + fh * 27.0));
        col += vec3<f32>(1.48, 0.95, 0.35) * exp(-dot(f_uv, f_uv) * 38.0) * (0.55 + 0.45 * sin(ts * 1.8 + fh * 45.0)) * (0.62 + 0.38 * transient_kick);
    }
    return col;
}

// Preset 16: Apple iTunes / Flight404 Magnetosphere-Inspired Celestial Cosmos with Beat-Synced 3D Silk Ribbons & Bokeh Orbs
fn render_celestial_magnetosphere(p_screen: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, ts: f32, morph: f32) -> vec3<f32> {
    let beat_phase = u.beat_position * TAU;
    let breath_zoom = max(1.0 - 0.058 * bass_pulse - 0.042 * beat_env, 0.74);
    let sway_ang = 0.052 * sin(beat_phase * 0.25 + ts * 0.28) * (0.45 + 0.55 * bass_pulse);
    let core_drift = vec2<f32>(
        sin(ts * 0.26 + beat_phase * 0.125) * 0.045,
        cos(ts * 0.20 - beat_phase * 0.125) * 0.032,
    ) * (1.0 + 0.35 * bass_pulse);
    let p = rotate_2d((p_screen - core_drift) * breath_zoom, sway_ang);
    let r = length(p);
    let theta = atan2(p.y, p.x);

    // 1. Deep velvety midnight-obsidian space & gossamer domain-warped FBM silk nebula
    let q_neb = vec2<f32>(
        fbm2d_3(p * 1.30 + vec2<f32>(ts * 0.06, -ts * 0.05)),
        fbm2d_3(p * 1.30 + vec2<f32>(4.2, 1.9) + vec2<f32>(-ts * 0.05, ts * 0.07)),
    );
    let neb_raw = fbm2d_3(p * 1.55 + q_neb * (0.85 + 0.35 * morph) + vec2<f32>(ts * 0.04, 0.0));
    let neb_silk = pow(clamp(neb_raw, 0.0, 1.0), 2.55) * smoothstep(1.90, 0.18, r);
    let neb_col_a = iq_palette(
        neb_raw * 0.55 + centroid_norm * 0.25 + morph * 0.20,
        vec3<f32>(0.38, 0.34, 0.56),
        vec3<f32>(0.36, 0.34, 0.44),
        vec3<f32>(1.0, 1.0, 1.0),
        vec3<f32>(0.08, 0.28, 0.65),
    );
    let neb_col_b = vec3<f32>(0.08, 0.44, 0.76);
    var col = mix(vec3<f32>(0.009, 0.014, 0.034), vec3<f32>(0.003, 0.005, 0.014), clamp(r * 0.68, 0.0, 1.0))
        + mix(neb_col_a, neb_col_b, 0.38 + 0.32 * sin(theta * 2.0 + ts * 0.2)) * neb_silk * (0.24 + 0.16 * bass_pulse);

    // 2. Three spacious parallax starfield layers that gently breathe and dance to the beat
    let hat_sparkle = clamp(u.stems[2].high_energy * 1.8 + centroid_norm * 0.6, 0.0, 1.6);
    for (var layer: u32 = 0u; layer < 3u; layer = layer + 1u) {
        let lf = f32(layer);
        let layer_scale = (7.5 + lf * 5.2) * (1.0 - (0.028 + 0.012 * lf) * (bass_pulse + 0.75 * beat_env));
        let layer_drift = vec2<f32>(
            ts * (0.07 + 0.035 * lf) + sin(beat_phase * 0.25 + lf) * 0.055,
            sin(ts * 0.11 + lf * 1.7) * 0.12 + cos(beat_phase * 0.25 + lf) * 0.045,
        );
        let st_uv = p * layer_scale + layer_drift;
        let st_id = floor(st_uv);
        let h = hash21(st_id + vec2<f32>(lf * 19.3, lf * 31.7));
        if h > (0.88 - 0.02 * lf) {
            let beat_orbit = vec2<f32>(
                sin(beat_phase * 0.5 + h * 37.0),
                cos(beat_phase * 0.5 + h * 37.0),
            ) * (0.042 * (0.45 + 0.55 * bass_pulse));
            let cell_offset = 0.22 * vec2<f32>(fract(h * 13.7) - 0.5, fract(h * 29.3) - 0.5) + beat_orbit;
            let st_pos = fract(st_uv) - 0.5 - cell_offset;
            let edge_guard = smoothstep(0.47, 0.28, max(abs(st_pos.x), abs(st_pos.y)));
            let d2 = dot(st_pos, st_pos);
            let twinkle = 0.52 + 0.48 * sin(ts * (2.0 + lf) + h * 53.0 + beat_phase * 0.5);
            let star_core = exp(-d2 * (115.0 + lf * 30.0));
            let star_halo = exp(-d2 * 22.0) * 0.28;
            let cross_flare = select(0.0, exp(-abs(st_pos.x) * 42.0 - abs(st_pos.y) * 9.0) + exp(-abs(st_pos.y) * 42.0 - abs(st_pos.x) * 9.0), h > 0.94) * 0.35;
            let star_tint = mix(vec3<f32>(0.65, 0.88, 1.22), vec3<f32>(1.22, 0.86, 0.58), fract(h * 7.3));
            col += star_tint * (star_core + star_halo + cross_flare) * edge_guard * twinkle * (0.58 + 0.38 * hat_sparkle + 0.28 * beat_env) / (1.0 + lf * 0.30);
        }
    }

    // 3. Beat-expanding concentric harmonic pulse rings radiating through space
    for (var ring_i: u32 = 0u; ring_i < 3u; ring_i = ring_i + 1u) {
        let rf = f32(ring_i);
        let phase_r = fract(u.beat_position * 0.25 + rf * 0.3333333);
        let ring_rad = 0.15 + phase_r * 1.42;
        let ring_fade = (1.0 - phase_r) * (1.0 - phase_r) * smoothstep(0.0, 0.14, phase_r);
        let wave_wobble = 0.020 * sin(theta * (4.0 + rf * 2.0) + ts * 1.4) * (0.45 + 0.55 * bass_pulse);
        let d_ring = abs(r - (ring_rad + wave_wobble));
        let ring_glow = exp(-d_ring * 42.0) * ring_fade * (0.38 + 0.45 * bass_pulse + 0.32 * transient_kick);
        let ring_col = mix(vec3<f32>(0.22, 0.85, 1.28), vec3<f32>(1.18, 0.44, 0.92), phase_r);
        col += ring_col * ring_glow * 0.42;
    }

    // 4. Five inclined 3D flowing silk light ribbons (seamless 360-degree iTunes Lathe / Magnetosphere filaments)
    let core_r = 0.108 + 0.030 * bass_pulse + 0.018 * beat_env + 0.012 * morph;
    for (var rib: u32 = 0u; rib < 5u; rib = rib + 1u) {
        let rf = f32(rib);
        let plane_ang = rf * 0.6283185 + ts * (0.17 + 0.026 * rf) + morph * 0.55 + 0.10 * sin(beat_phase * 0.25 + rf * 1.1);
        let pr = rotate_2d(p, plane_ang);
        let tilt = 1.42 + 0.42 * sin(ts * 0.22 + rf * 1.35 + morph * 1.2) + 0.20 * bass_pulse;
        let p_orb = vec2<f32>(pr.x, pr.y * tilt);
        let orb_r = length(p_orb);
        let orb_ang = atan2(p_orb.y, p_orb.x);

        // Smooth C^inf 2*PI-periodic coordinate in [0.04, 0.78] (zero branch-cut or fract() wrap discontinuity)
        let sym_u = 0.41 - 0.37 * cos(orb_ang + rf * 1.256637);
        let spec_mag = sample_spectrum_smooth(sym_u);
        let stem_energy = u.stems[rib & 3u].envelope;

        let harmonic_n = 2.0 + rf + floor(morph * 2.0);
        let undulation = 0.068 * sin(orb_ang * harmonic_n - ts * (1.35 + 0.18 * rf) + beat_phase * 0.5) * (0.55 + 0.65 * bass_pulse)
            + 0.036 * cos(orb_ang * (harmonic_n + 1.0) + ts * 1.1 + rf * 1.7) * (0.45 + 0.65 * stem_energy + 0.45 * transient_kick)
            + 0.040 * spec_mag * cos(orb_ang * 2.0 + rf * 0.9);
        let target_r = (0.28 + 0.145 * rf) * (1.0 + 0.11 * bass_pulse + 0.07 * beat_env) + undulation;
        let d_rib = abs(orb_r - target_r) / max(tilt * 0.62, 1.0);

        let z_3d = sin(orb_ang + rf * 0.85);
        let behind_core = smoothstep(core_r * 0.70, core_r * 1.18, r);
        let depth_vis = mix(0.45 + 0.55 * behind_core, 1.12, smoothstep(-0.45, 0.45, z_3d));

        let spine = exp(-d_rib * 78.0);
        let silk_veil = 0.0022 / (d_rib + 0.0068) * smoothstep(0.22, 0.0, d_rib);
        let rib_hue = fract(rf * 0.19 + sym_u * 0.38 + centroid_norm * 0.24 + ts * 0.04);
        let rib_col = iq_palette(
            rib_hue,
            vec3<f32>(0.54, 0.46, 0.64),
            vec3<f32>(0.44, 0.44, 0.48),
            vec3<f32>(1.0, 1.0, 1.0),
            vec3<f32>(0.02, 0.30, 0.66),
        );
        let spine_col = mix(rib_col * 1.35, vec3<f32>(1.25, 1.22, 1.32), 0.36);
        col += (rib_col * silk_veil * (0.62 + 0.42 * spec_mag + 0.32 * bass_pulse) + spine_col * spine * (0.68 + 0.42 * beat_env)) * depth_vis;
    }

    // 5. Central 3D Celestial Magnetosphere Core & Solar-Wind Corona
    let corona_rays = 0.65 + 0.35 * sin(theta * 8.0 + ts * 0.8) * cos(theta * 5.0 - ts * 0.6);
    let corona_flare = (0.015 * corona_rays) / (abs(r - core_r) + 0.022) * smoothstep(0.55, 0.0, abs(r - core_r));
    let anamorphic_streak = exp(-abs(p.y) * 62.0) * exp(-abs(p.x) * 2.4) * (0.26 + 0.32 * bass_pulse + 0.26 * beat_env);
    let corona_col = mix(vec3<f32>(0.32, 0.86, 1.38), vec3<f32>(1.18, 0.52, 0.96), clamp(0.5 + 0.5 * sin(theta * 2.0 + ts * 0.4 + morph), 0.0, 1.0));
    col += corona_col * corona_flare * (0.55 + 0.40 * bass_pulse + 0.28 * beat_env)
        + vec3<f32>(0.68, 0.88, 1.30) * anamorphic_streak;

    if r < core_r {
        let zn = sqrt(max(1.0 - (r * r) / (core_r * core_r), 0.0));
        let n3 = vec3<f32>(p.x / core_r, p.y / core_r, zn);
        let fresnel = pow(1.0 - zn, 2.35);
        let atmo_swirl = fbm2d_3(n3.xy * 2.2 + vec2<f32>(ts * 0.22, -ts * 0.16));
        let core_body = mix(vec3<f32>(0.025, 0.055, 0.16), vec3<f32>(0.14, 0.32, 0.68), atmo_swirl * 0.65 + (1.0 - zn) * 0.35);
        let spec_glint = pow(max(dot(n3, normalize(vec3<f32>(-0.38, 0.45, 0.81))), 0.0), 18.0) * vec3<f32>(0.95, 1.12, 1.35) * (0.65 + 0.45 * beat_env);
        let rim_irid = mix(vec3<f32>(0.28, 0.95, 1.45), vec3<f32>(1.25, 0.45, 0.98), 0.5 + 0.5 * n3.y) * fresnel * (1.10 + 0.55 * bass_pulse);
        col = mix(col, core_body + spec_glint + rim_irid, smoothstep(core_r, core_r * 0.86, r));
    }

    // 6. 16 Workgroup-Precomputed 3D Orbiting Bokeh Starlight Orbs (moving to the beat)
    for (var i: u32 = 0u; i < 16u; i = i + 1u) {
        let orb_pos = wg_attractor_pos[i];
        let orb_col_w = wg_attractor_col[i];
        let dp = p - orb_pos.xy;
        let d_orb = length(dp);
        let orb_r = max(orb_pos.z, 0.016);
        if d_orb < orb_r * 3.4 {
            let bokeh_ring = smoothstep(orb_r, orb_r * 0.72, d_orb) * (0.38 + 0.62 * smoothstep(orb_r * 0.25, orb_r * 0.88, d_orb));
            let pin_core = exp(-d_orb / max(orb_r * 0.26, 0.0035));
            let soft_halo = (orb_r * orb_r * 0.22) / (d_orb * d_orb + orb_r * orb_r * 0.20);
            let orb_spine_col = mix(orb_col_w.xyz * 1.35, vec3<f32>(1.32, 1.28, 1.24), 0.45);
            col += (orb_col_w.xyz * (bokeh_ring * 0.95 + soft_halo * 0.62) + orb_spine_col * pin_core * 0.82) * orb_col_w.w;
        }
    }

    return col;
}

fn sample_scope_smooth(u_x: f32) -> f32 {
    let c = clamp(u_x, 0.0, 1.0) * 123.0 + 2.0;
    let i0 = min(u32(floor(c)), 125u);
    let i1 = min(i0 + 1u, 125u);
    let ft = fract(c);
    let st = ft * ft * (3.0 - 2.0 * ft);
    let s0 = 0.0625 * (u.scope_xy_packed[i0 - 2u].x + u.scope_xy_packed[i0 + 2u].x)
        + 0.25 * (u.scope_xy_packed[i0 - 1u].x + u.scope_xy_packed[i0 + 1u].x)
        + 0.375 * u.scope_xy_packed[i0].x;
    let s1 = 0.0625 * (u.scope_xy_packed[i1 - 2u].x + u.scope_xy_packed[i1 + 2u].x)
        + 0.25 * (u.scope_xy_packed[i1 - 1u].x + u.scope_xy_packed[i1 + 1u].x)
        + 0.375 * u.scope_xy_packed[i1].x;
    return mix(s0, s1, st);
}

// Preset 17: Minimalist Precision Spline Curve & Harmonic Ridgelines on Pure Pitch-Black Canvas
fn eval_minimal_spline_y(x: f32, lf: f32, bass_pulse: f32, transient_kick: f32, beat_env: f32, ts: f32, morph: f32) -> f32 {
    let u_x = clamp((x + 1.42) / 2.84, 0.0, 1.0);
    let win = pow(sin(u_x * PI), 1.75);
    let beat_ph = u.beat_position * TAU;
    let stem_mod = u.stems[u32(lf) & 3u].envelope;
    let spec_a = sample_spectrum_smooth(clamp(0.05 + u_x * 0.72 + 0.04 * lf, 0.02, 0.86));
    let wf_smooth = sample_scope_smooth(u_x);
    let w1 = sin(x * (2.45 + 0.35 * lf) - ts * 1.45 + lf * 1.35 + beat_ph * 0.25);
    let w2 = cos(x * (4.85 - 0.40 * lf) + ts * 1.05 - lf * 1.05) * (0.45 + 0.55 * stem_mod);
    let w3 = sin(x * 7.80 - ts * 2.10 + lf * 2.15) * (0.16 + 0.42 * transient_kick);
    let spec_arch = (spec_a - 0.18) * 0.52 * cos(x * 2.20 - lf * 0.90 + ts * 0.55);
    let morph_spread = (lf - 1.0) * 0.16 * smoothstep(0.10, 0.90, morph) * sin(u_x * PI * 2.0 + ts * 0.45);
    let amp = 0.26 + 0.20 * bass_pulse + 0.14 * beat_env + 0.09 * stem_mod;
    return ((w1 * 0.52 + w2 * 0.30 + w3 * 0.14 + spec_arch + wf_smooth * 0.15) * amp + morph_spread) * win;
}

fn render_minimal_spline(p: vec2<f32>, bass_pulse: f32, transient_kick: f32, centroid_norm: f32, beat_env: f32, ts: f32, morph: f32) -> vec3<f32> {
    var col = vec3<f32>(0.0);
    let in_span = smoothstep(1.46, 1.36, abs(p.x));

    // 1. Whisper-thin studio zero-baseline & harmonic division micro-ticks on pure black
    let zero_line = smoothstep(0.0038, 0.0008, abs(p.y)) * in_span;
    let tick_dx = abs(fract((p.x + 1.44) / 0.24 + 0.5) - 0.5) * 0.24;
    let tick_mark = smoothstep(0.0034, 0.0007, tick_dx) * smoothstep(0.016, 0.002, abs(p.y)) * in_span;
    col += vec3<f32>(0.046, 0.050, 0.062) * (zero_line * 0.72 + tick_mark * 1.20);

    // Subtle Dieter Rams / Teenage Engineering corner framing marks
    let cx = abs(p.x) - 1.52;
    let cy = abs(p.y) - 0.82;
    let corner_h = smoothstep(0.0038, 0.0008, abs(cy)) * smoothstep(0.045, 0.0, abs(cx + 0.022));
    let corner_v = smoothstep(0.0038, 0.0008, abs(cx)) * smoothstep(0.045, 0.0, abs(cy + 0.022));
    col += vec3<f32>(0.065, 0.070, 0.085) * max(corner_h, corner_v);

    // 2. Three gradient-corrected constant-width anti-aliased spline curves (back-to-front)
    for (var k: u32 = 0u; k < 3u; k = k + 1u) {
        let rev_k = 2u - k;
        let lf = f32(rev_k);
        let y_c = eval_minimal_spline_y(p.x, lf, bass_pulse, transient_kick, beat_env, ts, morph);
        let y_r = eval_minimal_spline_y(p.x + 0.008, lf, bass_pulse, transient_kick, beat_env, ts, morph);
        let dy_dx = (y_r - y_c) / 0.008;
        let d_perp = abs(p.y - y_c) / sqrt(1.0 + dy_dx * dy_dx);

        if rev_k == 0u {
            // Primary Hero Curve: subtle vertical silk fill to baseline + razor-sharp porcelain stroke
            let between_zero = select(0.0, 1.0, (p.y >= min(0.0, y_c)) && (p.y <= max(0.0, y_c)));
            let fill_grad = exp(-abs(p.y - y_c) * 14.0) * (0.065 + 0.035 * bass_pulse) * between_zero * in_span;
            col = mix(col, col * 0.25 + vec3<f32>(0.78, 0.86, 0.98) * fill_grad, between_zero * 0.85);
            let stroke = smoothstep(0.0062, 0.0012, d_perp) * in_span;
            let micro_glow = exp(-d_perp * 95.0) * (0.20 + 0.16 * beat_env) * in_span;
            col += vec3<f32>(0.96, 0.98, 1.02) * stroke + vec3<f32>(0.75, 0.84, 0.98) * micro_glow;
        } else if rev_k == 1u {
            let stroke = smoothstep(0.0046, 0.0009, d_perp) * in_span;
            let weight = 0.34 + 0.48 * smoothstep(0.10, 0.80, morph) + 0.15 * centroid_norm;
            col += vec3<f32>(0.38, 0.56, 0.76) * stroke * weight;
        } else {
            let stroke = smoothstep(0.0044, 0.0009, d_perp) * in_span;
            let weight = 0.24 + 0.56 * smoothstep(0.20, 0.90, morph) + 0.18 * transient_kick;
            col += vec3<f32>(0.92, 0.38, 0.16) * stroke * weight;
        }
    }

    // 3. Five minimalist hollow CAD / EQ precision control nodes + vertical stem hairlines
    for (var ni: u32 = 0u; ni < 5u; ni = ni + 1u) {
        let nf = f32(ni) - 2.0;
        let nx = nf * 0.48;
        let ny = eval_minimal_spline_y(nx, 0.0, bass_pulse, transient_kick, beat_env, ts, morph);
        let d_n = length(p - vec2<f32>(nx, ny));
        let r_n = 0.0145 + select(0.0, 0.0025 * beat_env, ni == 2u);
        let in_stem = select(0.0, 1.0, (p.y >= min(0.0, ny)) && (p.y <= max(0.0, ny)) && (d_n > r_n));
        let stem_line = smoothstep(0.0030, 0.0006, abs(p.x - nx)) * in_stem;
        col += vec3<f32>(0.12, 0.14, 0.18) * stem_line;
        if d_n < r_n {
            col *= smoothstep(r_n * 0.68, r_n, d_n);
        }
        let ring_n = smoothstep(0.0038, 0.0008, abs(d_n - r_n));
        let dot_n = smoothstep(0.0036, 0.0008, d_n);
        let node_col = select(vec3<f32>(0.94, 0.96, 1.0), vec3<f32>(1.05, 0.36, 0.12), ni == 2u);
        col += node_col * (ring_n + dot_n * 0.85);
    }

    return col;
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

    if u.palette_id == 10u {
        if lid_idx < 16u {
            let fi = f32(lid_idx);
            let t = fi * 0.3926991 + ts * 0.26;
            let mag = read_spectrum_bin(lid_idx * 4u);
            let lorenz = vec3<f32>(sin(t * 1.7 + fi * 0.35) * (0.68 + 0.32 * cos(t * 0.9)), cos(t * 1.3 - fi * 0.45) * (0.62 + 0.35 * sin(t * 1.1)), sin(t * 2.1 + fi * 0.65) * 0.55) * (0.78 + 0.20 * bass_pulse + 0.24 * mag + 0.14 * morph);
            let xz = rotate_2d(vec2<f32>(lorenz.x, lorenz.z), ts * 0.20 + morph * 0.8);
            let yz = rotate_2d(vec2<f32>(lorenz.y, xz.y), ts * 0.14);
            let proj = vec2<f32>(xz.x, yz.x) * (1.85 / max(2.2 - yz.y, 0.45));
            let orb_col = iq_palette(fi / 16.0 + centroid_norm * 0.32 + ts * 0.02, vec3<f32>(0.55, 0.48, 0.58), vec3<f32>(0.45, 0.45, 0.45), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(0.0, 0.25, 0.62));
            wg_attractor_pos[lid_idx] = vec4<f32>(proj.x, proj.y, 0.18 + 0.045 * fi, 0.72 + 1.15 * mag);
            wg_attractor_col[lid_idx] = vec4<f32>(orb_col, 0.16 + 0.28 * mag);
        }
        workgroupBarrier();
    } else if u.palette_id == 13u {
        if lid_idx < 7u {
            let fi = f32(lid_idx);
            let mag = read_spectrum_bin(lid_idx * 8u + 2u);
            if lid_idx == 0u {
                // Hero central vertical amethyst spire
                let yaw = 0.08 * sin(ts * 0.15);
                let pitch = 1.52 + 0.06 * cos(ts * 0.12);
                wg_attractor_pos[0] = vec4<f32>(0.0, 0.16 + 0.08 * mag, -0.22, 0.20 + 0.04 * mag);
                wg_attractor_col[0] = vec4<f32>(cos(yaw), sin(yaw), cos(pitch), sin(pitch));
            } else {
                // Radiating geode cluster flanking the central spire with varied splay & elevation
                let idx_m = lid_idx - 1u;
                let side = select(-1.0, 1.0, (idx_m & 1u) == 0u);
                let tier = f32(idx_m >> 1u);
                let splay = 0.24 + 0.18 * tier + 0.18 * morph;
                let cx = side * (0.24 + tier * 0.25) + 0.03 * sin(ts * 0.18 + fi);
                let cy = 0.08 + 0.09 * (2.0 - tier) + 0.06 * mag;
                let cz = -0.20 - tier * 0.16;
                let yaw = side * splay + 0.04 * cos(ts * 0.14 + fi);
                let pitch = 1.36 - side * (0.22 + 0.09 * tier + 0.10 * morph);
                wg_attractor_pos[lid_idx] = vec4<f32>(cx, cy, cz, 0.14 + 0.025 * (2.0 - tier) + 0.035 * mag);
                wg_attractor_col[lid_idx] = vec4<f32>(cos(yaw), sin(yaw), cos(pitch), sin(pitch));
            }
        }
        workgroupBarrier();
    } else if u.palette_id == 16u {
        if lid_idx < 16u {
            let fi = f32(lid_idx);
            let mag = read_spectrum_bin(lid_idx * 4u + 1u);
            let orbit_speed = 0.34 + 0.035 * (fi % 5.0);
            let phi = fi * 0.3926991 + ts * orbit_speed + 0.18 * sin(u.beat_position * PI + fi * 0.5);
            let incl = (fract(fi * 0.618034) - 0.5) * (1.35 + 0.45 * morph);
            let r_orbit = (0.34 + 0.056 * fi) * (1.0 + 0.16 * bass_pulse + 0.11 * beat_env + 0.15 * mag);
            let beat_bob = 0.072 * sin(u.beat_position * PI + fi * 0.785398) * (0.45 + 0.55 * bass_pulse);
            let pos3 = vec3<f32>(
                cos(phi) * r_orbit,
                sin(phi) * sin(incl) * r_orbit + beat_bob,
                sin(phi) * cos(incl) * r_orbit,
            );
            let rot_xz = rotate_2d(vec2<f32>(pos3.x, pos3.z), ts * 0.16 + morph * 0.60);
            let rot_yz = rotate_2d(vec2<f32>(pos3.y, rot_xz.y), 0.22 * sin(ts * 0.18) + 0.08 * bass_pulse);
            let persp = 1.95 / max(2.35 - rot_yz.y, 0.55);
            let screen_xy = vec2<f32>(rot_xz.x, rot_yz.x) * persp;
            let depth_scale = clamp((rot_yz.y + 1.25) * 0.52, 0.35, 1.40);
            let orb_r = (0.028 + 0.010 * (fi % 3.0) + 0.028 * mag + 0.014 * beat_env) * depth_scale;
            let hue_t = fract(fi * 0.11 + centroid_norm * 0.28 + ts * 0.03 + morph * 0.25);
            let orb_col = iq_palette(
                hue_t,
                vec3<f32>(0.56, 0.50, 0.64),
                vec3<f32>(0.44, 0.44, 0.48),
                vec3<f32>(1.0, 1.0, 1.0),
                vec3<f32>(0.04, 0.30, 0.66),
            );
            wg_attractor_pos[lid_idx] = vec4<f32>(screen_xy.x, screen_xy.y, orb_r, persp);
            wg_attractor_col[lid_idx] = vec4<f32>(orb_col, 0.52 + 0.85 * mag + 0.38 * beat_env);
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
    if kaleidoscope > 1.5 {
        p_screen = fold_kaleidoscope(p_screen, kaleidoscope);
    }

    var color = vec3<f32>(0.0);
    switch u.palette_id {
        case 9u: { color = render_voronoi_caustics(p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, ts, morph); }
        case 10u: { color = render_quantum_attractor(p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, ts, morph); }
        case 11u: { color = render_blackhole_gravitational(p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, ts, morph); }
        case 12u: { color = render_cyber_city_rain(uv, p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, ts, morph); }
        case 13u: { color = render_crystal_cavern(uv, p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, ts, morph); }
        case 14u: { color = render_solar_eclipse(p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, ts, morph); }
        case 15u: { color = render_lotus_zen_garden(p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, ts, morph); }
        case 16u: { color = render_celestial_magnetosphere(p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, ts, morph); }
        case 17u: { color = render_minimal_spline(p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, ts, morph); }
        default: { color = render_synthwave_canyon(uv, p_screen, bass_pulse, transient_kick, centroid_norm, beat_env, ts, morph); }
    }

    color = apply_color_theme(color, color_theme);
    let idx = gid.y * width + gid.x;
    if morph_signed > 0.001 {
        let prev_hdr = hdr_canvas[idx].xyz;
        color = composite_scene_transition(prev_hdr, color, p_raw, morph_signed, eff_trans_mode, bass_pulse, transient_kick, ts);
    }
    hdr_canvas[idx] = vec4<f32>(color, 1.0);
}
