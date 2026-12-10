part of 'web_gpu_shader_canvas.dart';

/// Multi-scene procedural WGSL fragment shader for all 16 built-in Video Stage presets (`0..=15`) on WebGPU.
const String _kBuiltinPresetWgslFragment = r'''
const PI: f32 = 3.14159265;
const TAU: f32 = 6.28318530;

fn fmod(a: f32, b: f32) -> f32 {
  return a - b * floor(a / b);
}

fn hash11(p: f32) -> f32 {
  return fract(sin(p * 127.1 + 311.7) * 43758.5453123);
}

fn hash21(p_in: vec2<f32>) -> f32 {
  var p = fract(p_in * vec2<f32>(123.34, 456.21));
  p += vec2<f32>(dot(p, p + vec2<f32>(45.32, 45.32)));
  return fract(p.x * p.y);
}

fn hash22(p: vec2<f32>) -> vec2<f32> {
  let n = sin(dot(p, vec2<f32>(41.0, 289.0)));
  return fract(vec2<f32>(262144.0, 32768.0) * n);
}

fn noise2d(p: vec2<f32>) -> f32 {
  let i = floor(p);
  let f = fract(p);
  let uv = f * f * (vec2<f32>(3.0, 3.0) - 2.0 * f);
  let a = hash21(i);
  let b = hash21(i + vec2<f32>(1.0, 0.0));
  let c = hash21(i + vec2<f32>(0.0, 1.0));
  let d = hash21(i + vec2<f32>(1.0, 1.0));
  return mix(mix(a, b, uv.x), mix(c, d, uv.x), uv.y);
}

fn fbm(p_in: vec2<f32>) -> f32 {
  var p = p_in;
  var v: f32 = 0.0;
  var amp: f32 = 0.5;
  for (var i: i32 = 0; i < 4; i = i + 1) {
    v += amp * noise2d(p);
    p = vec2<f32>(0.8 * p.x - 0.6 * p.y, 0.6 * p.x + 0.8 * p.y) * 2.03 + vec2<f32>(1.7, 9.2);
    amp *= 0.5;
  }
  return v;
}

fn rot2d(p: vec2<f32>, a: f32) -> vec2<f32> {
  let c = cos(a);
  let s = sin(a);
  return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

fn hue_rotate(col: vec3<f32>, angle: f32) -> vec3<f32> {
  let k = vec3<f32>(0.57735, 0.57735, 0.57735);
  let cos_a = cos(angle);
  return col * cos_a + cross(k, col) * sin(angle) + k * dot(k, col) * (1.0 - cos_a);
}

fn band_energy(band_idx: f32, total_bands: f32, t: f32, react: f32) -> f32 {
  let x = clamp(band_idx / max(total_bands - 1.0, 1.0), 0.0, 1.0);
  let low_w = exp(-x * 4.2);
  let mid_d = (x - 0.42) * 3.8;
  let mid_w = exp(-(mid_d * mid_d));
  let hi_d = (1.0 - x) * 3.2;
  let high_w = exp(-(hi_d * hi_d));
  let base = (u.u_bass * low_w + u.u_mid * mid_w + u.u_high * high_w) * react;
  let ripple = 0.72 + 0.28 * sin(band_idx * 1.73 + t * (2.6 + x * 3.4) + u.u_beat * 1.57);
  let idle_floor = (0.14 + 0.10 * sin(t * 1.6 + band_idx * 0.55)) * exp(-abs(x - 0.35) * 1.6);
  return clamp(max(base * ripple * 1.25, idle_floor), 0.03, 0.96);
}

fn render_cyberpunk_scene(uv01: vec2<f32>, p: vec2<f32>, aspect: f32, t: f32, bass: f32, mid: f32, high: f32, energy: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  let horizon = 0.40;
  let sky_top = vec3<f32>(0.024, 0.030, 0.058);
  let sky_horizon = mix(vec3<f32>(0.055, 0.085, 0.145), accent * 0.32 + comp * 0.18, 0.65);
  let sky_t = clamp((uv01.y - horizon) / (1.0 - horizon), 0.0, 1.0);
  var col = mix(sky_horizon, sky_top, pow(max(sky_t, 0.0001), 0.68));

  let star_uv = uv01 * vec2<f32>(52.0 * aspect, 30.0);
  let star_cell = floor(star_uv);
  let star_seed = hash11(star_cell.x + star_cell.y * 97.0);
  if (uv01.y > horizon + 0.08 && star_seed > 0.965) {
    let f = fract(star_uv) - vec2<f32>(0.5, 0.5);
    let twinkle = 0.45 + 0.55 * sin(t * 2.4 + star_seed * 40.0);
    col += vec3<f32>(0.75, 0.86, 1.0) * smoothstep(0.18, 0.0, length(f)) * twinkle * sky_t * 0.55;
  }

  let sun_radius = 0.27 + bass * 0.045 + u.u_morph * 0.05;
  let sun_dist = length(vec2<f32>(p.x, (uv01.y - (horizon + 0.155)) * 2.0));
  if (uv01.y > horizon - 0.01) {
    let sun_mask = smoothstep(sun_radius, sun_radius - 0.012, sun_dist);
    let sun_grad = clamp((uv01.y - horizon) / (sun_radius + 0.05), 0.0, 1.0);
    let sun_col = mix(comp, mix(vec3<f32>(1.0, 0.62, 0.22), accent, 0.38), sun_grad);
    let scan = smoothstep(0.18, 0.34, fract((uv01.y - horizon) * 34.0 - t * 0.35)) + step(0.56, sun_grad);
    col = mix(col, sun_col, sun_mask * clamp(scan, 0.0, 1.0) * 0.92);
    col += mix(comp, accent, 0.5) * exp(-max(sun_dist - sun_radius * 0.7, 0.0) * 5.2) * (0.20 + u.u_bloom * 0.28);
  }

  let num_bars = 28.0;
  let bar_region_x = (uv01.x - 0.06) / 0.88;
  if (bar_region_x >= 0.0 && bar_region_x <= 1.0 && uv01.y >= horizon) {
    let b_idx = floor(bar_region_x * num_bars);
    let b_local_x = fract(bar_region_x * num_bars);
    let bar_val = band_energy(b_idx, num_bars, t, 0.5 + u.u_reactivity) * 0.26;
    let bar_top = horizon + bar_val;
    let in_bar_x = smoothstep(0.08, 0.15, b_local_x) * smoothstep(0.92, 0.85, b_local_x);
    if (uv01.y <= bar_top) {
      let h_norm = clamp((uv01.y - horizon) / max(bar_val, 0.001), 0.0, 1.0);
      let bar_col = mix(accent * 0.55, mix(accent, vec3<f32>(0.95, 0.98, 1.0), 0.38), h_norm);
      col = mix(col, bar_col, in_bar_x * 0.86);
    }
    col += mix(accent, vec3<f32>(1.0, 1.0, 1.0), 0.55) * in_bar_x * smoothstep(0.006, 0.0, abs(uv01.y - (bar_top + 0.007))) * 0.85;
  }

  if (uv01.y < horizon) {
    let dy = max(horizon - uv01.y, 0.002);
    let z = 0.26 / dy;
    let gx = p.x * z * (1.45 + u.u_morph * 0.4);
    let gz = z * 1.35 + u.u_beat * 1.0 + t * 0.65;
    let line_x = 1.0 - smoothstep(0.0, 1.0, clamp(abs(gx - round(gx)) / max(z * 0.032, 0.015), 0.0, 1.0));
    let line_z = 1.0 - smoothstep(0.0, 1.0, clamp(abs(gz - round(gz)) / max(z * 0.045, 0.018), 0.0, 1.0));
    let grid = max(line_x, line_z);
    let fog = exp(-dy * 1.1) * smoothstep(0.0, 0.055, dy);
    let depth_fade = exp(-z * 0.13);
    let floor_base = mix(vec3<f32>(0.018, 0.024, 0.045), accent * 0.10, fog);
    let grid_col = mix(accent, comp, clamp(abs(p.x) * 0.55, 0.0, 1.0));
    col = floor_base + grid_col * grid * depth_fade * (0.62 + bass * 0.45);
  }

  col += mix(accent, vec3<f32>(0.95, 0.99, 1.0), 0.45) * exp(-abs(uv01.y - horizon) * 85.0) * (0.65 + energy * 0.45);
  let amp = 0.038 + energy * 0.075 + mid * 0.045;
  let w1 = sin(p.x * 5.2 - t * 3.4) * 0.58 + sin(p.x * 11.7 + t * 5.1) * (0.28 + high * 0.35);
  let w_dist = abs(uv01.y - (0.77 + w1 * amp));
  col += mix(accent, vec3<f32>(1.0, 1.0, 1.0), 0.55) * smoothstep(0.0055, 0.0012, w_dist) + accent * exp(-w_dist * 65.0) * (0.28 + u.u_bloom * 0.25);
  return col;
}

fn scene_analyzer(uv01: vec2<f32>, t: f32, react: f32, accent: vec3<f32>) -> vec3<f32> {
  var col = vec3<f32>(0.022, 0.028, 0.044);
  let grid_x = smoothstep(0.985, 1.0, cos(uv01.x * PI * 16.0));
  let grid_y = smoothstep(0.985, 1.0, cos(uv01.y * PI * 10.0));
  col += vec3<f32>(0.045, 0.06, 0.088) * max(grid_x, grid_y);
  let num_bars = 32.0;
  let bx = (uv01.x - 0.04) / 0.92;
  if (bx >= 0.0 && bx <= 1.0 && uv01.y >= 0.09 && uv01.y <= 0.90) {
    let idx = floor(bx * num_bars);
    let lx = fract(bx * num_bars);
    let val = band_energy(idx, num_bars, t, react);
    let y_norm = (uv01.y - 0.09) / 0.81;
    let mask_x = smoothstep(0.08, 0.16, lx) * smoothstep(0.92, 0.84, lx);
    let seg = smoothstep(0.14, 0.26, fract(y_norm * 28.0));
    if (y_norm <= val) {
      let mid_c = vec3<f32>(0.25, 0.92, 0.62);
      let hi_c = vec3<f32>(1.0, 0.42, 0.18);
      var bar_c = mix(accent, mid_c, smoothstep(0.25, 0.60, y_norm));
      bar_c = mix(bar_c, hi_c, smoothstep(0.68, 0.96, y_norm));
      col = mix(col, bar_c, mask_x * seg * 0.94);
    }
    col += vec3<f32>(0.95, 0.98, 1.0) * mask_x * smoothstep(0.014, 0.0, abs(y_norm - (val + 0.018)));
  }
  return col;
}

fn scene_minimal_scope(p: vec2<f32>, t: f32, bass: f32, mid: f32, high: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  var col = vec3<f32>(0.018, 0.024, 0.036);
  let axis = smoothstep(0.004, 0.0, abs(p.y)) * 0.18 + smoothstep(0.004, 0.0, abs(p.x)) * 0.12;
  col += accent * axis;
  let w_a = sin(p.x * 3.6 - t * 2.8) * (0.20 + bass * 0.28) + sin(p.x * 9.5 + t * 4.4) * (0.06 + high * 0.16);
  let w_b = cos(p.x * 4.2 - t * 2.1 + u.u_morph * 2.0) * (0.16 + mid * 0.24) - sin(p.x * 7.1 - t * 3.2) * 0.05;
  let d_a = abs(p.y - w_a);
  let d_b = abs(p.y - w_b);
  col += mix(accent, vec3<f32>(1.0, 1.0, 1.0), 0.5) * smoothstep(0.014, 0.002, d_a) + accent * exp(-d_a * 22.0) * (0.35 + u.u_bloom * 0.35);
  col += comp * smoothstep(0.012, 0.002, d_b) * 0.85 + comp * exp(-d_b * 24.0) * 0.28;
  return col;
}

fn scene_kaleido_mandala(p: vec2<f32>, t: f32, bass: f32, mid: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  let r = max(length(p), 0.001);
  let a = atan2(p.y, p.x) + t * 0.22;
  let folds = 8.0 + floor(u.u_morph * 4.0) * 2.0;
  let sector = PI / folds;
  let ka = abs(fmod(a + TAU, 2.0 * sector) - sector);
  let kp = vec2<f32>(cos(ka), sin(ka)) * r;
  let w1 = sin(kp.x * 10.0 - t * 2.2 + bass * 3.2);
  let w2 = cos(kp.y * 12.0 + t * 1.9 - u.u_beat * 1.57);
  let filigree = abs(sin((r * 8.5 - t * 1.5) + w1 * 0.9));
  let ring = smoothstep(0.12, 0.015, filigree) * exp(-r * 0.65);
  let petals = smoothstep(0.18, 0.02, abs(r - (0.38 + 0.16 * cos(ka * folds) + bass * 0.14)));
  var col = mix(vec3<f32>(0.02, 0.022, 0.048), accent * 0.28 + comp * 0.22, clamp(0.5 + 0.5 * w1 * w2, 0.0, 1.0));
  col += mix(accent, vec3<f32>(1.0, 1.0, 1.0), 0.4) * ring * (0.85 + mid * 0.55);
  col += comp * petals * (0.95 + bass * 0.45);
  col += vec3<f32>(1.0, 0.88, 0.65) * exp(-r * 8.0) * (0.65 + bass * 0.5);
  return col;
}

fn scene_neon_tunnel(p: vec2<f32>, t: f32, bass: f32, energy: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  let r = max(length(p), 0.001);
  let a = atan2(p.y, p.x) + sin(t * 0.45) * 0.35;
  let sides = 8.0;
  let slice = TAU / sides;
  let poly = cos(PI / sides) / max(cos(fmod(a + PI + PI / sides, slice) - PI / sides), 0.2);
  let depth = 0.58 / max(r * poly, 0.035);
  let z = depth + t * 2.6 + u.u_beat * 0.9;
  let rings = smoothstep(0.84, 0.98, sin(z * 3.4));
  let beams = smoothstep(0.90, 0.995, cos(a * sides + sin(z * 0.55) * (0.5 + u.u_morph * 0.8)));
  let fog = exp(-depth * 0.20) * smoothstep(0.025, 0.15, r);
  var col = vec3<f32>(0.014, 0.018, 0.040);
  col += mix(accent, comp, sin(z * 0.45) * 0.5 + 0.5) * (rings * 0.92 + beams * 0.65) * fog * (0.80 + bass * 0.55);
  col += mix(accent, vec3<f32>(1.0, 1.0, 1.0), 0.4) * exp(-r * 6.0) * (0.45 + energy * 0.55);
  return col;
}

fn scene_liquid_plasma(p: vec2<f32>, t: f32, bass: f32, mid: f32, high: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  let q = vec2<f32>(fbm(p * 1.45 + vec2<f32>(t * 0.25, -t * 0.18)), fbm(p * 1.45 + vec2<f32>(-t * 0.20, t * 0.28) + vec2<f32>(4.2, 4.2)));
  let r = vec2<f32>(fbm(p * 1.7 + q * (1.8 + bass * 0.8) + vec2<f32>(t * 0.15, 2.3)), fbm(p * 1.7 + q * 1.6 + vec2<f32>(8.1, -t * 0.22)));
  let f = fbm(p * 1.3 + r * (1.6 + u.u_morph * 0.9));
  let c1 = vec3<f32>(0.03, 0.04, 0.12);
  let c2 = mix(accent, vec3<f32>(0.10, 0.88, 0.72), 0.45);
  let c3 = mix(comp, vec3<f32>(0.95, 0.25, 0.78), 0.55);
  var col = mix(c1, c2, smoothstep(0.22, 0.68, f));
  col = mix(col, c3, smoothstep(0.42, 0.88, length(q)));
  let ribbon = exp(-abs(r.x - r.y) * 9.0) * (0.55 + mid * 0.65 + high * 0.35);
  col += vec3<f32>(0.85, 0.96, 1.0) * ribbon * 0.65;
  return col;
}

fn scene_retro_crt(uv01: vec2<f32>, t: f32, bass: f32, mid: f32, high: f32, accent: vec3<f32>) -> vec3<f32> {
  let d = uv01 * 2.0 - vec2<f32>(1.0, 1.0);
  let curved = d * (1.0 + 0.16 * dot(d, d));
  let cuv = curved * 0.5 + vec2<f32>(0.5, 0.5);
  let in_screen = step(0.03, cuv.x) * step(cuv.x, 0.97) * step(0.04, cuv.y) * step(cuv.y, 0.96);
  let phosphor = mix(vec3<f32>(0.18, 1.0, 0.48), accent, 0.32);
  var col = vec3<f32>(0.012, 0.025, 0.018) * in_screen;
  if (in_screen > 0.5) {
    let g_x = smoothstep(0.97, 1.0, cos(curved.x * PI * 8.0));
    let g_y = smoothstep(0.97, 1.0, cos(curved.y * PI * 6.0));
    col += phosphor * max(g_x, g_y) * 0.12;
    var min_d: f32 = 9.0;
    for (var i: i32 = 0; i < 24; i = i + 1) {
      let phase = f32(i) * 0.26 + t * 2.2;
      let pt = vec2<f32>(sin(phase * 2.0 + t * 0.7) * (0.56 + bass * 0.2), sin(phase * 3.0 + mid * 2.0) * (0.48 + high * 0.2));
      min_d = min(min_d, length(curved - pt));
    }
    let trace = smoothstep(0.045, 0.008, min_d) + exp(-min_d * 14.0) * 0.55;
    let wave = exp(-abs(curved.y - sin(curved.x * 6.5 - t * 4.2) * (0.22 + bass * 0.25)) * 28.0);
    col += phosphor * (trace * 0.95 + wave * 0.65);
    col *= 0.80 + 0.20 * sin(cuv.y * 260.0);
  } else {
    let bezel = smoothstep(1.12, 0.96, max(abs(curved.x), abs(curved.y)));
    col = vec3<f32>(0.055, 0.062, 0.072) * bezel;
  }
  return col;
}

fn scene_particle_nebula(p: vec2<f32>, t: f32, bass: f32, mid: f32, energy: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  var col = vec3<f32>(0.015, 0.014, 0.038);
  let neb1 = fbm(p * 1.5 + vec2<f32>(t * 0.08, -t * 0.05));
  let neb2 = fbm(p * 2.4 - vec2<f32>(t * 0.11, t * 0.07));
  col += mix(accent, vec3<f32>(0.22, 0.45, 0.95), 0.5) * (neb1 * neb1) * (0.75 + bass * 0.55);
  col += mix(comp, vec3<f32>(0.95, 0.35, 0.72), 0.5) * pow(max(neb2, 0.0001), 2.4) * (0.65 + mid * 0.5);
  for (var layer: i32 = 0; layer < 3; layer = layer + 1) {
    let lf = f32(layer) + 1.0;
    let scale = 6.0 + lf * 5.0;
    let sp = p * scale + vec2<f32>(t * (0.35 + lf * 0.22), sin(t * 0.2 + lf) * 0.8);
    let cell = floor(sp);
    let f = fract(sp) - vec2<f32>(0.5, 0.5);
    let rnd = hash22(cell + vec2<f32>(lf * 31.7, lf * 31.7));
    let star_pos = (rnd - vec2<f32>(0.5, 0.5)) * 0.72;
    let dist = length(f - star_pos);
    let sparkle = 0.55 + 0.45 * sin(t * 3.8 + rnd.x * 40.0);
    let star = exp(-dist * (18.0 - bass * 4.0)) * sparkle * step(0.45, rnd.y);
    let star_c = mix(vec3<f32>(0.82, 0.92, 1.0), mix(accent, comp, rnd.x), 0.55);
    col += star_c * star * (0.65 + energy * 0.55);
  }
  return col;
}

fn scene_synthwave_canyon(uv01: vec2<f32>, p: vec2<f32>, t: f32, bass: f32, energy: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  let sky_t = clamp(uv01.y, 0.0, 1.0);
  var col = mix(vec3<f32>(0.22, 0.04, 0.28), vec3<f32>(0.015, 0.01, 0.06), pow(max(sky_t, 0.0001), 0.72));
  let sun_uv = p - vec2<f32>(0.0, 0.26);
  let sun_r = length(sun_uv);
  let sun_rad = 0.34 + bass * 0.03;
  if (sun_r < sun_rad) {
    let sy = clamp((sun_uv.y + sun_rad) / (2.0 * sun_rad), 0.0, 1.0);
    let stripe = smoothstep(0.18 * (1.0 - sy * 0.7), 0.24 * (1.0 - sy * 0.7), fract(sy * 10.0 - t * 0.2));
    let sun_col = mix(vec3<f32>(1.0, 0.16, 0.58), vec3<f32>(1.0, 0.82, 0.24), pow(max(sy, 0.0001), 0.8));
    col = mix(col, sun_col, stripe * smoothstep(sun_rad, sun_rad - 0.012, sun_r));
  }
  col += vec3<f32>(0.95, 0.22, 0.72) * exp(-max(sun_r - sun_rad * 0.7, 0.0) * 4.0) * 0.35;

  let ax = abs(p.x);
  let valley = smoothstep(0.24, 1.05, ax);
  let ridge = -0.06 + valley * (0.42 + 0.16 * sin(ax * 6.0 - t * 0.4) + 0.10 * cos(p.x * 11.5) + bass * 0.12);
  if (p.y < ridge && p.y > -0.14) {
    let m_uv = (ridge - p.y) / max(ridge + 0.14, 0.04);
    let wire = exp(-abs(fract(p.x * 7.5 + m_uv * 0.5) - 0.5) * 22.0) + exp(-abs(fract(m_uv * 5.0 - t * 0.2) - 0.5) * 18.0);
    let crest = exp(-abs(p.y - ridge) * 90.0);
    col = vec3<f32>(0.02, 0.01, 0.06) + accent * (wire * 0.32 + crest * 1.1) + comp * crest * 0.5;
  }
  if (p.y <= -0.08) {
    let z = 0.85 / max(-p.y - 0.06, 0.015);
    let wx = p.x * z;
    let wz = z + t * 1.4;
    let cliff = smoothstep(0.55, 1.9, abs(wx));
    let fog = exp(-z * 0.09);
    let wire_x = smoothstep(0.06, 0.008, abs(fract(wx * 1.1) - 0.5));
    let wire_z = smoothstep(0.06, 0.008, abs(fract(wz * 0.75) - 0.5));
    let ripple = sin(wz * 2.5 - t * 2.0 + sin(wx * 4.0));
    let rx = p.x * (3.6 + 0.4 * ripple);
    let sun_refl = exp(-(rx * rx)) * (0.72 + 0.28 * ripple);
    let river = (vec3<f32>(0.08, 0.24, 0.58) * 0.45 + vec3<f32>(1.0, 0.38, 0.78) * sun_refl) * fog;
    let canyon_wall = mix(accent, comp, clamp(cliff, 0.0, 1.0)) * max(wire_x, wire_z) * fog * (0.7 + energy * 0.5);
    col = mix(vec3<f32>(0.018, 0.01, 0.05), river, 1.0 - cliff) + canyon_wall;
  }
  return col;
}

fn scene_voronoi_cells(p: vec2<f32>, t: f32, bass: f32, mid: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  let vp = p * (3.0 - bass * 0.25) + vec2<f32>(t * 0.14, -t * 0.10);
  let ip = floor(vp);
  let fp = fract(vp);
  var d1: f32 = 8.0;
  var d2: f32 = 8.0;
  var cid: f32 = 0.0;
  for (var j: i32 = -1; j <= 1; j = j + 1) {
    for (var i: i32 = -1; i <= 1; i = i + 1) {
      let g = vec2<f32>(f32(i), f32(j));
      var o = hash22(ip + g);
      o = vec2<f32>(0.5, 0.5) + 0.42 * sin(vec2<f32>(t * 1.1, t * 1.1) + TAU * o);
      let r = g + o - fp;
      let d = dot(r, r);
      if (d < d1) {
        d2 = d1;
        d1 = d;
        cid = o.x;
      } else if (d < d2) {
        d2 = d;
      }
    }
  }
  let edge = sqrt(d2) - sqrt(d1);
  let caustic = exp(-edge * (11.0 - bass * 3.0));
  let nucleus = exp(-sqrt(d1) * 7.5);
  let deep_bg = vec3<f32>(0.012, 0.045, 0.082);
  let cell_col = mix(vec3<f32>(0.04, 0.72, 0.85), accent, 0.5);
  var col = deep_bg + cell_col * (caustic * (0.95 + mid * 0.55) + 0.18 * cid);
  col += mix(comp, vec3<f32>(0.85, 1.0, 0.95), 0.5) * nucleus * (0.45 + bass * 0.65);
  return col;
}

fn scene_attractor_rings(p: vec2<f32>, t: f32, bass: f32, mid: f32, high: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  var col = vec3<f32>(0.016, 0.020, 0.042);
  let r = length(p);
  col += accent * exp(-r * 3.8) * (0.28 + bass * 0.35);
  for (var i: i32 = 0; i < 5; i = i + 1) {
    let fi = f32(i);
    let tilt = 0.35 + fi * 0.16;
    let dir = select(-1.0, 1.0, (i % 2) == 0);
    let rot_a = t * (0.45 + fi * 0.18) * dir;
    let rp = rot2d(p, rot_a);
    let ep = vec2<f32>(rp.x, rp.y / max(tilt, 0.25));
    let rad = 0.28 + fi * 0.15 + bass * 0.04;
    let ring_d = abs(length(ep) - rad);
    let r_col = mix(accent, comp, fi / 4.0);
    col += r_col * (smoothstep(0.014, 0.002, ring_d) * 0.75 + exp(-ring_d * 34.0) * 0.28);
    let orb_a = t * (1.4 + fi * 0.35) + fi * 1.9;
    let orb_pos = rot2d(vec2<f32>(cos(orb_a) * rad, sin(orb_a) * rad * tilt), -rot_a);
    let orb_d = length(p - orb_pos);
    col += mix(r_col, vec3<f32>(1.0, 1.0, 1.0), 0.65) * exp(-orb_d * (22.0 - high * 6.0)) * (0.95 + mid * 0.4);
  }
  return col;
}

fn scene_event_horizon(p: vec2<f32>, t: f32, bass: f32, energy: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  let r = length(p);
  let a = atan2(p.y, p.x);
  let horizon_r = 0.30 + bass * 0.025;
  var col = vec3<f32>(0.008, 0.010, 0.022);
  let lens_p = p * (1.0 + 0.18 / max(r * r, 0.06));
  let s_cell = floor(lens_p * 18.0);
  let s_hash = hash21(s_cell);
  if (s_hash > 0.94 && r > horizon_r * 1.05) {
    col += vec3<f32>(0.75, 0.85, 1.0) * exp(-length(fract(lens_p * 18.0) - vec2<f32>(0.5, 0.5)) * 14.0) * 0.65;
  }
  let dp = rot2d(p, 0.24);
  let disk_r = length(vec2<f32>(dp.x, dp.y * 3.4));
  let disk_band = exp(-abs(disk_r - 0.62) * 7.5) * smoothstep(horizon_r * 0.92, horizon_r * 1.12, r);
  let swirl = 0.55 + 0.45 * sin(a * 6.0 - t * 3.5 + disk_r * 14.0);
  let doppler = clamp(0.65 + 0.55 * (-dp.x / max(disk_r, 0.1)), 0.25, 1.4);
  var disk_col = mix(vec3<f32>(1.0, 0.36, 0.08), vec3<f32>(1.0, 0.86, 0.55), clamp(swirl * doppler, 0.0, 1.0));
  disk_col = mix(disk_col, accent, 0.22);
  col += disk_col * disk_band * swirl * doppler * (1.1 + energy * 0.65);
  let photon_ring = exp(-abs(r - horizon_r * 1.06) * 42.0);
  col += mix(vec3<f32>(1.0, 0.78, 0.42), comp, 0.35) * photon_ring * (1.2 + bass * 0.65);
  col *= smoothstep(horizon_r * 0.94, horizon_r * 1.03, r);
  return col;
}

fn scene_cyber_city_rain(uv01: vec2<f32>, t: f32, bass: f32, high: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  let water_line = 0.32;
  let is_water = uv01.y < water_line;
  var suv = uv01;
  if (is_water) {
    let ripple = sin(uv01.y * 85.0 - t * 5.0 + uv01.x * 14.0) * 0.008;
    suv.y = water_line + (water_line - uv01.y) * 1.15;
    suv.x += ripple;
  }
  var col = mix(vec3<f32>(0.02, 0.03, 0.075), vec3<f32>(0.06, 0.03, 0.11), clamp(suv.y, 0.0, 1.0));
  let b_col_idx = floor(suv.x * 16.0);
  let b_local_x = fract(suv.x * 16.0);
  let b_height = 0.38 + hash11(b_col_idx * 19.3) * 0.46;
  if (suv.y < b_height && b_local_x > 0.08 && b_local_x < 0.92) {
    col = vec3<f32>(0.022, 0.028, 0.048);
    let win_uv = vec2<f32>(b_local_x * 5.0, suv.y * 26.0);
    let win_id = floor(win_uv);
    let win_f = fract(win_uv);
    let win_lit = step(0.58, hash21(win_id + vec2<f32>(b_col_idx * 17.0, b_col_idx * 17.0)));
    let win_mask = step(0.22, win_f.x) * step(win_f.x, 0.78) * step(0.25, win_f.y) * step(win_f.y, 0.75);
    let neon_win = mix(accent, comp, hash11(b_col_idx * 7.1 + win_id.y));
    col += neon_win * win_lit * win_mask * (0.65 + bass * 0.35);
    col += mix(comp, accent, 0.5) * smoothstep(0.015, 0.0, abs(suv.y - b_height)) * 0.9;
  }
  if (is_water) {
    col *= 0.62;
    col += mix(accent, comp, 0.5) * exp(-abs(uv01.y - water_line) * 65.0) * 0.45;
  }
  let rain_uv = vec2<f32>(uv01.x * 38.0 + uv01.y * 4.5, uv01.y * 7.5 + t * 3.8);
  let rain_cell = floor(rain_uv);
  let rain_f = fract(rain_uv);
  let drop_seed = hash21(rain_cell);
  if (drop_seed > 0.62) {
    let streak = smoothstep(0.14, 0.0, abs(rain_f.x - 0.5)) * smoothstep(0.0, 0.75, rain_f.y) * (1.0 - rain_f.y);
    col += mix(vec3<f32>(0.72, 0.92, 1.0), accent, 0.45) * streak * (0.55 + high * 0.55);
  }
  return col;
}

fn scene_crystal_cavern(p: vec2<f32>, t: f32, bass: f32, mid: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  var col = vec3<f32>(0.025, 0.014, 0.052);
  col += mix(vec3<f32>(0.45, 0.14, 0.82), accent, 0.35) * exp(-length(p) * 1.45) * 0.42;
  for (var i: i32 = 0; i < 9; i = i + 1) {
    let fi = f32(i);
    let x_pos = (fi - 4.0) * 0.36 + sin(fi * 2.1) * 0.06;
    let is_top = (i % 2) == 0;
    let h = 0.52 + hash11(fi * 11.7) * 0.42 + bass * 0.12;
    let w = 0.14 + hash11(fi * 5.3) * 0.08;
    let cy = select(p.y + 1.05, 1.05 - p.y, is_top);
    let cx = p.x - x_pos;
    let taper = clamp(1.0 - cy / h, 0.0, 1.0);
    let in_crystal = step(0.0, cy) * step(cy, h) * step(abs(cx), w * taper);
    if (in_crystal > 0.5) {
      let facet = smoothstep(-w * taper, w * taper, cx);
      let edge_glow = exp(-abs(abs(cx) - w * taper) * 45.0);
      let base_c = mix(vec3<f32>(0.32, 0.10, 0.68), mix(accent, comp, 0.5), facet * 0.65);
      let glint = pow(max(0.0, sin(cy * 12.0 - t * 2.2 + fi)), 6.0) * (0.55 + mid * 0.6);
      col = base_c * (0.55 + 0.45 * taper) + vec3<f32>(0.88, 0.78, 1.0) * (edge_glow * 0.85 + glint * 0.6);
    }
  }
  return col;
}

fn scene_solar_eclipse(p: vec2<f32>, t: f32, bass: f32, energy: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  let r = length(p);
  let a = atan2(p.y, p.x);
  let moon_r = 0.38 + bass * 0.02;
  var col = vec3<f32>(0.008, 0.009, 0.020);
  let ray_noise = fbm(vec2<f32>(cos(a) * 2.8, sin(a) * 2.8) + vec2<f32>(t * 0.22, -t * 0.16));
  let streamers = 0.55 + 0.45 * sin(a * 7.0 + t * 0.5 + ray_noise * 4.2);
  let corona = exp(-max(r - moon_r, 0.0) * (3.6 - energy * 1.1)) * (0.45 + 0.85 * streamers * ray_noise);
  var corona_col = mix(vec3<f32>(1.0, 0.48, 0.12), vec3<f32>(1.0, 0.92, 0.68), exp(-max(r - moon_r, 0.0) * 8.0));
  corona_col = mix(corona_col, accent, 0.20);
  col += corona_col * corona * (1.05 + bass * 0.5);
  let flare_pos = vec2<f32>(cos(0.75), sin(0.75)) * moon_r;
  let flare_d = length(p - flare_pos);
  let flare = exp(-flare_d * 15.0) * (1.2 + energy * 0.75);
  let spike = exp(-abs(p.y - flare_pos.y) * 55.0) * exp(-abs(p.x - flare_pos.x) * 4.0) * 0.85;
  col += vec3<f32>(1.0, 0.94, 0.80) * (flare + spike);
  col += mix(vec3<f32>(1.0, 0.72, 0.35), comp, 0.25) * exp(-abs(r - moon_r) * 58.0) * 0.95;
  col *= smoothstep(moon_r - 0.012, moon_r + 0.008, r);
  return col;
}

fn scene_lotus_zen_garden(p: vec2<f32>, t: f32, bass: f32, mid: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  let r = length(p);
  let a = atan2(p.y, p.x);
  let ripple = sin(r * 22.0 - t * 2.4 - u.u_beat * 1.57) * exp(-r * 1.2);
  var col = mix(vec3<f32>(0.018, 0.042, 0.068), vec3<f32>(0.04, 0.12, 0.18), 0.5 + 0.5 * ripple);
  col += accent * smoothstep(0.92, 1.0, ripple) * (0.28 + bass * 0.35);
  for (var tier: i32 = 0; tier < 3; tier = tier + 1) {
    let ft = f32(tier);
    let petal_count = 8.0 + ft * 4.0;
    let dir = select(-1.0, 1.0, (tier % 2) == 0);
    let pa = a + t * (0.14 - ft * 0.04) * dir;
    let wave = pow(max(abs(cos(pa * petal_count * 0.5)), 0.0001), 0.75);
    let petal_r = (0.24 + ft * 0.18 + bass * 0.08) * (0.52 + 0.48 * wave);
    let mask = smoothstep(petal_r + 0.015, petal_r - 0.015, r);
    let rim = exp(-abs(r - petal_r) * 55.0);
    let p_col = mix(vec3<f32>(0.98, 0.45, 0.72), mix(vec3<f32>(1.0, 0.86, 0.55), comp, 0.4), ft / 2.5);
    col = mix(col, p_col * (0.35 + 0.65 * (r / max(petal_r, 0.05))), mask * (0.72 - ft * 0.16));
    col += mix(p_col, vec3<f32>(1.0, 1.0, 1.0), 0.45) * rim * (0.75 + mid * 0.45);
  }
  col += vec3<f32>(1.0, 0.90, 0.52) * exp(-r * 11.0) * (0.9 + bass * 0.5);
  return col;
}

fn eval_scene(scene_id: i32, uv01: vec2<f32>, p: vec2<f32>, aspect: f32, t: f32, bass: f32, mid: f32, high: f32, energy: f32, react: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  if (scene_id <= 0) { return render_cyberpunk_scene(uv01, p, aspect, t, bass, mid, high, energy, accent, comp); }
  if (scene_id == 1) { return scene_analyzer(uv01, t, react, accent); }
  if (scene_id == 2) { return scene_minimal_scope(p, t, bass, mid, high, accent, comp); }
  if (scene_id == 3) { return scene_kaleido_mandala(p, t, bass, mid, accent, comp); }
  if (scene_id == 4) { return scene_neon_tunnel(p, t, bass, energy, accent, comp); }
  if (scene_id == 5) { return scene_liquid_plasma(p, t, bass, mid, high, accent, comp); }
  if (scene_id == 6) { return scene_retro_crt(uv01, t, bass, mid, high, accent); }
  if (scene_id == 7) { return scene_particle_nebula(p, t, bass, mid, energy, accent, comp); }
  if (scene_id == 8) { return scene_synthwave_canyon(uv01, p, t, bass, energy, accent, comp); }
  if (scene_id == 9) { return scene_voronoi_cells(p, t, bass, mid, accent, comp); }
  if (scene_id == 10) { return scene_attractor_rings(p, t, bass, mid, high, accent, comp); }
  if (scene_id == 11) { return scene_event_horizon(p, t, bass, energy, accent, comp); }
  if (scene_id == 12) { return scene_cyber_city_rain(uv01, t, bass, high, accent, comp); }
  if (scene_id == 13) { return scene_crystal_cavern(p, t, bass, mid, accent, comp); }
  if (scene_id == 14) { return scene_solar_eclipse(p, t, bass, energy, accent, comp); }
  return scene_lotus_zen_garden(p, t, bass, mid, accent, comp);
}

fn apply_overlays(col_in: vec3<f32>, uv01: vec2<f32>, p: vec2<f32>, t: f32, react: f32, accent: vec3<f32>, comp: vec3<f32>) -> vec3<f32> {
  var col = col_in;
  let spec_mode = i32(floor(u.u_spectrum_mode + 0.5));
  if (spec_mode == 2) {
    let nb = 24.0;
    let idx = floor(uv01.x * nb);
    let lx = fract(uv01.x * nb);
    let h = band_energy(idx, nb, t, react) * 0.28;
    let bar = smoothstep(0.12, 0.2, lx) * smoothstep(0.88, 0.8, lx) * step(uv01.y, h);
    col = mix(col, mix(accent, vec3<f32>(1.0, 1.0, 1.0), uv01.y / max(h, 0.01)), bar * 0.78);
  } else if (spec_mode == 3) {
    let h = band_energy(floor(uv01.x * 32.0), 32.0, t, react) * 0.22;
    let sign_y = select(-1.0, 1.0, uv01.y >= 0.5);
    col += accent * exp(-abs(uv01.y - (0.5 + h * sign_y)) * 48.0) * 0.65;
  } else if (spec_mode == 4) {
    let h = band_energy(floor(uv01.x * 16.0), 16.0, t, react) * 0.14;
    if (uv01.y > 1.0 - h) { col = mix(col, comp, 0.62); }
  } else if (spec_mode == 5) {
    let r = length(p);
    let a = atan2(p.y, p.x);
    let b = band_energy(floor(fract((a + PI) / TAU) * 32.0), 32.0, t, react);
    col += mix(accent, comp, b) * exp(-abs(r - (0.48 + b * 0.22)) * 42.0) * 0.75;
  }

  let sc_mode = i32(floor(u.u_scope_mode + 0.5));
  if (sc_mode == 2) {
    let w = sin(p.x * 6.0 - t * 4.0) * (0.12 + u.u_energy * 0.22);
    col += mix(accent, vec3<f32>(1.0, 1.0, 1.0), 0.5) * exp(-abs(p.y - w) * 42.0) * 0.75;
  } else if (sc_mode == 3) {
    let r = length(p - vec2<f32>(sin(t * 2.4) * 0.35, cos(t * 3.6) * 0.35));
    col += comp * exp(-r * 12.0) * 0.85;
  } else if (sc_mode == 4) {
    let a = atan2(p.y, p.x);
    let poly = cos(PI / 8.0) / max(cos(fmod(a + PI + PI / 8.0, PI / 4.0) - PI / 8.0), 0.2);
    col += accent * exp(-abs(length(p) * poly - (0.52 + u.u_bass * 0.12)) * 45.0) * 0.8;
  } else if (sc_mode == 5) {
    let r = length(p);
    let a = atan2(p.y, p.x);
    let ring = 0.56 + 0.08 * sin(a * 6.0 + t * 3.0) * (0.4 + u.u_energy);
    col += mix(accent, vec3<f32>(1.0, 1.0, 1.0), 0.4) * exp(-abs(r - ring) * 48.0) * 0.8;
  }
  return col;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let aspect = u.u_resolution.x / max(u.u_resolution.y, 1.0);
  let speed_scale = mix(0.20, 2.40, clamp(u.u_speed, 0.0, 1.0));
  let t = u.u_time * speed_scale;
  let react = mix(0.25, 2.0, clamp(u.u_reactivity, 0.0, 1.0));
  let bass = clamp(u.u_bass * react, 0.0, 1.5);
  let mid = clamp(u.u_mid * react, 0.0, 1.5);
  let high = clamp(u.u_high * react, 0.0, 1.5);
  let energy = clamp(u.u_energy * react, 0.0, 1.5);

  var uv01 = in.uv;
  let mirror_mode = i32(floor(u.u_mirror_mode + 0.5));
  if (mirror_mode == 1 || mirror_mode == 3) {
    uv01.x = abs(uv01.x - 0.5) * 2.0;
  }
  if (mirror_mode == 2 || mirror_mode == 3) {
    uv01.y = abs(uv01.y - 0.5) * 2.0;
  }

  var p = (uv01 - vec2<f32>(0.5, 0.5)) * vec2<f32>(aspect, 1.0) * 2.0;
  let zoom_scale = mix(1.85, 0.48, clamp(u.u_zoom, 0.0, 1.0));
  p *= zoom_scale;
  let rot_angle = (u.u_rotation - 0.5) * TAU;
  if (abs(rot_angle) > 0.005) {
    p = rot2d(p, rot_angle);
  }
  if (u.u_shake > 0.01) {
    let shake_amp = u.u_shake * 0.09 * (0.4 + bass);
    p += vec2<f32>(sin(t * 27.0), cos(t * 33.0)) * shake_amp;
  }
  if (u.u_kaleidoscope > 0.02) {
    let folds = mix(3.0, 12.0, clamp(u.u_kaleidoscope, 0.0, 1.0));
    let sector = PI / folds;
    let a = atan2(p.y, p.x);
    let r = length(p);
    let ka = abs(fmod(a + TAU, 2.0 * sector) - sector);
    p = vec2<f32>(cos(ka), sin(ka)) * r;
  }
  let tx_uv = clamp(p / (vec2<f32>(aspect, 1.0) * 2.0) + vec2<f32>(0.5, 0.5), vec2<f32>(0.0), vec2<f32>(1.0));

  let accent = u.u_theme_rgb.xyz;
  let comp = vec3<f32>(accent.z * 0.45 + 0.55, accent.x * 0.35 + 0.14, accent.y * 0.75 + 0.25);
  let scene_id = i32(floor(u.u_scene_index + 0.5));

  var col = eval_scene(scene_id, tx_uv, p, aspect, t, bass, mid, high, energy, react, accent, comp);
  if (u.u_aberration > 0.01) {
    let shift = normalize(p + vec2<f32>(0.0001, 0.0001)) * u.u_aberration * 0.035;
    let col_r = eval_scene(scene_id, clamp(tx_uv + shift * 0.5, vec2<f32>(0.0), vec2<f32>(1.0)), p + shift, aspect, t, bass, mid, high, energy, react, accent, comp);
    let col_b = eval_scene(scene_id, clamp(tx_uv - shift * 0.5, vec2<f32>(0.0), vec2<f32>(1.0)), p - shift, aspect, t, bass, mid, high, energy, react, accent, comp);
    col = vec3<f32>(col_r.x, col.y, col_b.z);
  }

  col = apply_overlays(col, tx_uv, p, t, react, accent, comp);

  if (u.u_hue_shift > 0.005) {
    col = max(hue_rotate(col, u.u_hue_shift * TAU), vec3<f32>(0.0));
  }
  col += max(col - vec3<f32>(0.45), vec3<f32>(0.0)) * (u.u_bloom * 0.42);
  let contrast_scale = mix(0.60, 1.75, clamp(u.u_contrast, 0.0, 1.0));
  col = (col - vec3<f32>(0.5)) * contrast_scale + vec3<f32>(0.5);
  let vig_amt = mix(0.0, 1.35, clamp(u.u_vignette, 0.0, 1.0));
  let dv = in.uv - vec2<f32>(0.5, 0.5);
  col *= clamp(1.0 - dot(dv, dv) * vig_amt, 0.18, 1.0);
  let flash = u.u_strobe * 0.20 * step(0.88, fract(u.u_beat));
  col = clamp(col + vec3<f32>(flash), vec3<f32>(0.0), vec3<f32>(1.0));
  return vec4<f32>(col, 1.0);
}
''';
