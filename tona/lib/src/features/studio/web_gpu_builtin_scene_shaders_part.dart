part of 'web_gpu_shader_canvas.dart';

/// Multi-scene procedural GLSL ES 3.00 fragment shader for built-in Video Stage presets.
const String _kBuiltinPresetGlslBody = r'''
float hash11(float p) {
  return fract(sin(p * 127.1 + 311.7) * 43758.5453123);
}

float bandEnergy(float bandIdx, float totalBands) {
  float x = clamp(bandIdx / max(totalBands - 1.0, 1.0), 0.0, 1.0);
  float lowW = exp(-x * 4.2);
  float midW = exp(-pow((x - 0.42) * 3.8, 2.0));
  float highW = exp(-pow((1.0 - x) * 3.2, 2.0));
  float base = u_bass * lowW + u_mid * midW + u_high * highW;
  float ripple = 0.72 + 0.28 * sin(bandIdx * 1.73 + u_time * (2.6 + x * 3.4) + u_beat * 1.57);
  float idleFloor = (0.14 + 0.10 * sin(u_time * 1.6 + bandIdx * 0.55)) * exp(-abs(x - 0.35) * 1.6);
  return clamp(max(base * ripple * 1.25, idleFloor), 0.03, 0.96);
}

vec3 renderCyberpunkScene(vec2 uv01, vec2 p, float aspect) {
  vec3 accent = u_theme_rgb;
  vec3 comp = vec3(accent.z * 0.45 + 0.55, accent.x * 0.35 + 0.12, accent.y * 0.75 + 0.25);
  float horizon = 0.40;

  // Deep midnight-indigo studio sky + horizon atmospheric bloom
  vec3 skyTop = vec3(0.024, 0.030, 0.058);
  vec3 skyHorizon = mix(vec3(0.055, 0.085, 0.145), accent * 0.32 + comp * 0.18, 0.65);
  float skyT = clamp((uv01.y - horizon) / (1.0 - horizon), 0.0, 1.0);
  vec3 col = mix(skyHorizon, skyTop, pow(skyT, 0.68));

  // Subtle starfield in upper sky
  vec2 starCell = floor(uv01 * vec2(52.0 * aspect, 30.0));
  float starSeed = hash11(starCell.x + starCell.y * 97.0);
  if (uv01.y > horizon + 0.08 && starSeed > 0.965) {
    vec2 f = fract(uv01 * vec2(52.0 * aspect, 30.0)) - 0.5;
    float twinkle = 0.45 + 0.55 * sin(u_time * 2.4 + starSeed * 40.0);
    col += vec3(0.75, 0.86, 1.0) * smoothstep(0.18, 0.0, length(f)) * twinkle * skyT * 0.55;
  }

  // Segmented retro-futuristic horizon sun pulsing gently with bass
  vec2 sunCenter = vec2(0.0, (horizon + 0.155 - 0.5) * 2.0);
  float sunRadius = 0.27 + u_bass * 0.035;
  float sunDist = length(vec2(p.x, (uv01.y - (horizon + 0.155)) * 2.0));
  if (uv01.y > horizon - 0.01) {
    float sunMask = smoothstep(sunRadius, sunRadius - 0.012, sunDist);
    float sunGrad = clamp((uv01.y - horizon) / (sunRadius + 0.05), 0.0, 1.0);
    vec3 sunCol = mix(comp, mix(vec3(1.0, 0.62, 0.22), accent, 0.38), sunGrad);
    float scan = smoothstep(0.18, 0.34, fract((uv01.y - horizon) * 34.0 - u_time * 0.35)) + step(0.56, sunGrad);
    col = mix(col, sunCol, sunMask * clamp(scan, 0.0, 1.0) * 0.92);
    col += mix(comp, accent, 0.5) * exp(-max(sunDist - sunRadius * 0.7, 0.0) * 5.2) * (0.20 + u_bloom * 0.22);
  }

  // 28-band audio-reactive FFT skyline silhouette + neon bar tops along horizon
  float numBars = 28.0;
  float barRegionX = (uv01.x - 0.06) / 0.88;
  if (barRegionX >= 0.0 && barRegionX <= 1.0 && uv01.y >= horizon) {
    float bIdx = floor(barRegionX * numBars);
    float bLocalX = fract(barRegionX * numBars);
    float barVal = bandEnergy(bIdx, numBars) * 0.26;
    float barTop = horizon + barVal;
    float inBarX = smoothstep(0.08, 0.15, bLocalX) * smoothstep(0.92, 0.85, bLocalX);
    if (uv01.y <= barTop) {
      float hNorm = clamp((uv01.y - horizon) / max(barVal, 0.001), 0.0, 1.0);
      vec3 barCol = mix(accent * 0.55, mix(accent, vec3(0.95, 0.98, 1.0), 0.38), hNorm);
      col = mix(col, barCol, inBarX * 0.86);
    }
    float capDist = abs(uv01.y - (barTop + 0.007));
    col += mix(accent, vec3(1.0), 0.55) * inBarX * smoothstep(0.006, 0.0, capDist) * 0.85;
  }

  // 3D perspective neon laser floor grid below horizon
  if (uv01.y < horizon) {
    float dy = max(horizon - uv01.y, 0.002);
    float z = 0.26 / dy;
    float gx = p.x * z * 1.45;
    float gz = z * 1.35 + u_beat * 1.0 + u_time * 0.65;
    float fwX = clamp(abs(gx - round(gx)) / max(z * 0.032, 0.015), 0.0, 1.0);
    float fwZ = clamp(abs(gz - round(gz)) / max(z * 0.045, 0.018), 0.0, 1.0);
    float lineX = 1.0 - smoothstep(0.0, 1.0, fwX);
    float lineZ = 1.0 - smoothstep(0.0, 1.0, fwZ);
    float grid = max(lineX, lineZ);
    float fog = exp(-dy * 1.1) * smoothstep(0.0, 0.055, dy);
    float depthFade = exp(-z * 0.13);
    vec3 floorBase = mix(vec3(0.018, 0.024, 0.045), accent * 0.10, fog);
    vec3 gridCol = mix(accent, comp, clamp(abs(p.x) * 0.55, 0.0, 1.0));
    col = floorBase + gridCol * grid * depthFade * (0.62 + u_bass * 0.45);
  }

  // Horizon laser glow line
  float hGlow = exp(-abs(uv01.y - horizon) * 85.0);
  col += mix(accent, vec3(0.95, 0.99, 1.0), 0.45) * hGlow * (0.65 + u_energy * 0.45);

  // Crisp glowing stereo oscilloscope trace across upper stage
  float waveCenterY = 0.77;
  float amp = 0.038 + u_energy * 0.075 + u_mid * 0.045;
  float w1 = sin(p.x * 5.2 - u_time * 3.4) * 0.58 + sin(p.x * 11.7 + u_time * 5.1) * (0.28 + u_high * 0.35);
  float wDist = abs(uv01.y - (waveCenterY + w1 * amp));
  float trace = smoothstep(0.0055, 0.0012, wDist);
  float traceHalo = exp(-wDist * 65.0) * (0.28 + u_bloom * 0.25);
  col += mix(accent, vec3(1.0), 0.55) * trace + accent * traceHalo;

  return col;
}

vec3 renderStudioAnalyzerScene(vec2 uv01, vec2 p) {
  vec3 col = vec3(0.025, 0.032, 0.048);
  // Subtle dB reference grid
  float gridX = smoothstep(0.985, 1.0, cos(uv01.x * 3.14159 * 16.0));
  float gridY = smoothstep(0.985, 1.0, cos(uv01.y * 3.14159 * 10.0));
  col += vec3(0.045, 0.06, 0.085) * max(gridX, gridY);

  float numBars = 32.0;
  float bx = (uv01.x - 0.05) / 0.90;
  if (bx >= 0.0 && bx <= 1.0 && uv01.y >= 0.10 && uv01.y <= 0.88) {
    float idx = floor(bx * numBars);
    float lx = fract(bx * numBars);
    float val = bandEnergy(idx, numBars);
    float yNorm = (uv01.y - 0.10) / 0.78;
    float maskX = smoothstep(0.08, 0.16, lx) * smoothstep(0.92, 0.84, lx);
    float seg = smoothstep(0.15, 0.28, fract(yNorm * 28.0));
    if (yNorm <= val) {
      vec3 lowC = u_theme_rgb;
      vec3 hiC = vec3(1.0, 0.48, 0.22);
      vec3 barC = mix(lowC, hiC, smoothstep(0.55, 0.95, yNorm));
      col = mix(col, barC, maskX * seg * 0.92);
    }
    col += vec3(0.92, 0.97, 1.0) * maskX * smoothstep(0.012, 0.0, abs(yNorm - (val + 0.018)));
  }
  return col;
}

vec3 renderTunnelOrMandalaScene(vec2 p, int sceneId) {
  float r = max(length(p), 0.001);
  float a = atan(p.y, p.x);
  vec3 accent = u_theme_rgb;
  vec3 comp = vec3(accent.z * 0.4 + 0.55, accent.x * 0.3 + 0.15, accent.y * 0.7 + 0.3);
  if (sceneId == 2) {
    // Minimal Dual-Harmonic Oscilloscope Spline
    vec3 col = vec3(0.022, 0.028, 0.042);
    float wA = sin(p.x * 3.8 - u_time * 2.8) * (0.18 + u_bass * 0.26) + sin(p.x * 9.2 + u_time * 4.1) * (0.06 + u_high * 0.14);
    float wB = cos(p.x * 4.4 - u_time * 2.2) * (0.14 + u_mid * 0.22);
    float dA = abs(p.y - wA);
    float dB = abs(p.y - wB);
    col += mix(accent, vec3(1.0), 0.45) * smoothstep(0.014, 0.002, dA) + accent * exp(-dA * 22.0) * 0.35;
    col += comp * smoothstep(0.012, 0.002, dB) * 0.75 + comp * exp(-dB * 24.0) * 0.22;
    return col;
  }
  if (sceneId == 3) {
    // Raymarched Octagonal Neon Warp Tunnel
    float poly = cos(3.14159265 / 8.0) / max(cos(mod(a + 3.14159265 / 8.0, 3.14159265 / 4.0) - 3.14159265 / 8.0), 0.2);
    float depth = 0.55 / max(r * poly, 0.04);
    float z = depth + u_time * 2.4 + u_beat * 0.85;
    float rings = smoothstep(0.86, 0.98, sin(z * 3.2));
    float beams = smoothstep(0.92, 0.995, cos(a * 8.0 + sin(z * 0.5) * 0.6));
    float fog = exp(-depth * 0.22) * smoothstep(0.03, 0.16, r);
    vec3 col = vec3(0.018, 0.024, 0.045);
    col += mix(accent, comp, sin(z * 0.4) * 0.5 + 0.5) * (rings * 0.85 + beams * 0.55) * fog * (0.75 + u_bass * 0.5);
    col += accent * exp(-r * 6.5) * (0.35 + u_energy * 0.4);
    return col;
  }
  // Kaleidoscope / Plasma / Synthwave / Event Horizon
  float folds = (sceneId == 4) ? 8.0 : 6.0;
  float sector = 3.14159265 / folds;
  float ka = abs(mod(a, 2.0 * sector) - sector);
  vec2 kp = vec2(cos(ka), sin(ka)) * r;
  float wave1 = sin(kp.x * 9.0 - u_time * 2.2 + u_bass * 3.0);
  float wave2 = cos(kp.y * 11.0 + u_time * 1.8 - u_beat * 1.57);
  float lattice = abs(sin((r * 7.5 - u_time * 1.4) + wave1 * 0.85));
  float line = smoothstep(0.14, 0.02, lattice) * exp(-r * 0.75);
  vec3 col = mix(vec3(0.02, 0.028, 0.05), accent * 0.24 + comp * 0.14, clamp(0.5 + 0.5 * wave1 * wave2, 0.0, 1.0));
  col += mix(accent, vec3(1.0), 0.35) * line * (0.75 + u_mid * 0.55);
  col += comp * smoothstep(0.02, 0.0, abs(r - (0.36 + u_bass * 0.12))) * 0.85;
  return col;
}

void main() {
  float aspect = u_resolution.x / max(u_resolution.y, 1.0);
  vec2 uv01 = v_uv;
  vec2 p = (v_uv - 0.5) * vec2(aspect, 1.0) * 2.0;
  int sceneId = int(floor(u_scene_index + 0.5));
  vec3 col;
  if (sceneId <= 0 || sceneId == 8 || sceneId == 12) {
    col = renderCyberpunkScene(uv01, p, aspect);
  } else if (sceneId == 1) {
    col = renderStudioAnalyzerScene(uv01, p);
  } else {
    col = renderTunnelOrMandalaScene(p, sceneId);
  }
  float vig = 1.0 - dot(v_uv - 0.5, v_uv - 0.5) * 0.55;
  col *= clamp(vig, 0.55, 1.0);
  col += vec3(u_strobe * 0.14 * step(0.88, fract(u_beat)));
  fragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}
''';

/// Multi-scene procedural WGSL fragment shader for built-in Video Stage presets on WebGPU.
const String _kBuiltinPresetWgslFragment = r'''
fn hash11(p: f32) -> f32 {
  return fract(sin(p * 127.1 + 311.7) * 43758.5453123);
}

fn band_energy(band_idx: f32, total_bands: f32) -> f32 {
  let x = clamp(band_idx / max(total_bands - 1.0, 1.0), 0.0, 1.0);
  let low_w = exp(-x * 4.2);
  let mid_d = (x - 0.42) * 3.8;
  let mid_w = exp(-(mid_d * mid_d));
  let hi_d = (1.0 - x) * 3.2;
  let high_w = exp(-(hi_d * hi_d));
  let base = u.u_bass * low_w + u.u_mid * mid_w + u.u_high * high_w;
  let ripple = 0.72 + 0.28 * sin(band_idx * 1.73 + u.u_time * (2.6 + x * 3.4) + u.u_beat * 1.57);
  let idle_floor = (0.14 + 0.10 * sin(u.u_time * 1.6 + band_idx * 0.55)) * exp(-abs(x - 0.35) * 1.6);
  return clamp(max(base * ripple * 1.25, idle_floor), 0.03, 0.96);
}

fn render_cyberpunk_scene(uv01: vec2<f32>, p: vec2<f32>, aspect: f32) -> vec3<f32> {
  let accent = u.u_theme_rgb.xyz;
  let comp = vec3<f32>(accent.z * 0.45 + 0.55, accent.x * 0.35 + 0.12, accent.y * 0.75 + 0.25);
  let horizon = 0.40;

  let sky_top = vec3<f32>(0.024, 0.030, 0.058);
  let sky_horizon = mix(vec3<f32>(0.055, 0.085, 0.145), accent * 0.32 + comp * 0.18, 0.65);
  let sky_t = clamp((uv01.y - horizon) / (1.0 - horizon), 0.0, 1.0);
  var col = mix(sky_horizon, sky_top, pow(sky_t, 0.68));

  let star_uv = uv01 * vec2<f32>(52.0 * aspect, 30.0);
  let star_cell = floor(star_uv);
  let star_seed = hash11(star_cell.x + star_cell.y * 97.0);
  if (uv01.y > horizon + 0.08 && star_seed > 0.965) {
    let f = fract(star_uv) - vec2<f32>(0.5, 0.5);
    let twinkle = 0.45 + 0.55 * sin(u.u_time * 2.4 + star_seed * 40.0);
    col += vec3<f32>(0.75, 0.86, 1.0) * smoothstep(0.18, 0.0, length(f)) * twinkle * sky_t * 0.55;
  }

  let sun_radius = 0.27 + u.u_bass * 0.035;
  let sun_dist = length(vec2<f32>(p.x, (uv01.y - (horizon + 0.155)) * 2.0));
  if (uv01.y > horizon - 0.01) {
    let sun_mask = smoothstep(sun_radius, sun_radius - 0.012, sun_dist);
    let sun_grad = clamp((uv01.y - horizon) / (sun_radius + 0.05), 0.0, 1.0);
    let sun_col = mix(comp, mix(vec3<f32>(1.0, 0.62, 0.22), accent, 0.38), sun_grad);
    let scan = smoothstep(0.18, 0.34, fract((uv01.y - horizon) * 34.0 - u.u_time * 0.35)) + step(0.56, sun_grad);
    col = mix(col, sun_col, sun_mask * clamp(scan, 0.0, 1.0) * 0.92);
    col += mix(comp, accent, 0.5) * exp(-max(sun_dist - sun_radius * 0.7, 0.0) * 5.2) * (0.20 + u.u_bloom * 0.22);
  }

  let num_bars = 28.0;
  let bar_region_x = (uv01.x - 0.06) / 0.88;
  if (bar_region_x >= 0.0 && bar_region_x <= 1.0 && uv01.y >= horizon) {
    let b_idx = floor(bar_region_x * num_bars);
    let b_local_x = fract(bar_region_x * num_bars);
    let bar_val = band_energy(b_idx, num_bars) * 0.26;
    let bar_top = horizon + bar_val;
    let in_bar_x = smoothstep(0.08, 0.15, b_local_x) * smoothstep(0.92, 0.85, b_local_x);
    if (uv01.y <= bar_top) {
      let h_norm = clamp((uv01.y - horizon) / max(bar_val, 0.001), 0.0, 1.0);
      let bar_col = mix(accent * 0.55, mix(accent, vec3<f32>(0.95, 0.98, 1.0), 0.38), h_norm);
      col = mix(col, bar_col, in_bar_x * 0.86);
    }
    let cap_dist = abs(uv01.y - (bar_top + 0.007));
    col += mix(accent, vec3<f32>(1.0, 1.0, 1.0), 0.55) * in_bar_x * smoothstep(0.006, 0.0, cap_dist) * 0.85;
  }

  if (uv01.y < horizon) {
    let dy = max(horizon - uv01.y, 0.002);
    let z = 0.26 / dy;
    let gx = p.x * z * 1.45;
    let gz = z * 1.35 + u.u_beat * 1.0 + u.u_time * 0.65;
    let fw_x = clamp(abs(gx - round(gx)) / max(z * 0.032, 0.015), 0.0, 1.0);
    let fw_z = clamp(abs(gz - round(gz)) / max(z * 0.045, 0.018), 0.0, 1.0);
    let line_x = 1.0 - smoothstep(0.0, 1.0, fw_x);
    let line_z = 1.0 - smoothstep(0.0, 1.0, fw_z);
    let grid = max(line_x, line_z);
    let fog = exp(-dy * 1.1) * smoothstep(0.0, 0.055, dy);
    let depth_fade = exp(-z * 0.13);
    let floor_base = mix(vec3<f32>(0.018, 0.024, 0.045), accent * 0.10, fog);
    let grid_col = mix(accent, comp, clamp(abs(p.x) * 0.55, 0.0, 1.0));
    col = floor_base + grid_col * grid * depth_fade * (0.62 + u.u_bass * 0.45);
  }

  let h_glow = exp(-abs(uv01.y - horizon) * 85.0);
  col += mix(accent, vec3<f32>(0.95, 0.99, 1.0), 0.45) * h_glow * (0.65 + u.u_energy * 0.45);

  let wave_center_y = 0.77;
  let amp = 0.038 + u.u_energy * 0.075 + u.u_mid * 0.045;
  let w1 = sin(p.x * 5.2 - u.u_time * 3.4) * 0.58 + sin(p.x * 11.7 + u.u_time * 5.1) * (0.28 + u.u_high * 0.35);
  let w_dist = abs(uv01.y - (wave_center_y + w1 * amp));
  let trace = smoothstep(0.0055, 0.0012, w_dist);
  let trace_halo = exp(-w_dist * 65.0) * (0.28 + u.u_bloom * 0.25);
  col += mix(accent, vec3<f32>(1.0, 1.0, 1.0), 0.55) * trace + accent * trace_halo;

  return col;
}

fn render_studio_analyzer_scene(uv01: vec2<f32>) -> vec3<f32> {
  var col = vec3<f32>(0.025, 0.032, 0.048);
  let grid_x = smoothstep(0.985, 1.0, cos(uv01.x * 3.14159 * 16.0));
  let grid_y = smoothstep(0.985, 1.0, cos(uv01.y * 3.14159 * 10.0));
  col += vec3<f32>(0.045, 0.06, 0.085) * max(grid_x, grid_y);

  let num_bars = 32.0;
  let bx = (uv01.x - 0.05) / 0.90;
  if (bx >= 0.0 && bx <= 1.0 && uv01.y >= 0.10 && uv01.y <= 0.88) {
    let idx = floor(bx * num_bars);
    let lx = fract(bx * num_bars);
    let val = band_energy(idx, num_bars);
    let y_norm = (uv01.y - 0.10) / 0.78;
    let mask_x = smoothstep(0.08, 0.16, lx) * smoothstep(0.92, 0.84, lx);
    let seg = smoothstep(0.15, 0.28, fract(y_norm * 28.0));
    if (y_norm <= val) {
      let bar_c = mix(u.u_theme_rgb.xyz, vec3<f32>(1.0, 0.48, 0.22), smoothstep(0.55, 0.95, y_norm));
      col = mix(col, bar_c, mask_x * seg * 0.92);
    }
    col += vec3<f32>(0.92, 0.97, 1.0) * mask_x * smoothstep(0.012, 0.0, abs(y_norm - (val + 0.018)));
  }
  return col;
}

fn render_tunnel_or_mandala_scene(p: vec2<f32>, scene_id: i32) -> vec3<f32> {
  let r = max(length(p), 0.001);
  let a = atan2(p.y, p.x);
  let accent = u.u_theme_rgb.xyz;
  let comp = vec3<f32>(accent.z * 0.4 + 0.55, accent.x * 0.3 + 0.15, accent.y * 0.7 + 0.3);
  if (scene_id == 2) {
    var col = vec3<f32>(0.022, 0.028, 0.042);
    let w_a = sin(p.x * 3.8 - u.u_time * 2.8) * (0.18 + u.u_bass * 0.26) + sin(p.x * 9.2 + u.u_time * 4.1) * (0.06 + u.u_high * 0.14);
    let w_b = cos(p.x * 4.4 - u.u_time * 2.2) * (0.14 + u.u_mid * 0.22);
    let d_a = abs(p.y - w_a);
    let d_b = abs(p.y - w_b);
    col += mix(accent, vec3<f32>(1.0, 1.0, 1.0), 0.45) * smoothstep(0.014, 0.002, d_a) + accent * exp(-d_a * 22.0) * 0.35;
    col += comp * smoothstep(0.012, 0.002, d_b) * 0.75 + comp * exp(-d_b * 24.0) * 0.22;
    return col;
  }
  if (scene_id == 3) {
    let ang_mod = (a + 3.14159265 + 3.14159265 / 8.0) - floor((a + 3.14159265 + 3.14159265 / 8.0) / (3.14159265 / 4.0)) * (3.14159265 / 4.0);
    let poly = cos(3.14159265 / 8.0) / max(cos(ang_mod - 3.14159265 / 8.0), 0.2);
    let depth = 0.55 / max(r * poly, 0.04);
    let z = depth + u.u_time * 2.4 + u.u_beat * 0.85;
    let rings = smoothstep(0.86, 0.98, sin(z * 3.2));
    let beams = smoothstep(0.92, 0.995, cos(a * 8.0 + sin(z * 0.5) * 0.6));
    let fog = exp(-depth * 0.22) * smoothstep(0.03, 0.16, r);
    var col = vec3<f32>(0.018, 0.024, 0.045);
    col += mix(accent, comp, sin(z * 0.4) * 0.5 + 0.5) * (rings * 0.85 + beams * 0.55) * fog * (0.75 + u.u_bass * 0.5);
    col += accent * exp(-r * 6.5) * (0.35 + u.u_energy * 0.4);
    return col;
  }
  let folds = select(6.0, 8.0, scene_id == 4);
  let sector = 3.14159265 / folds;
  let a_pos = a + 3.14159265 * 2.0;
  let ka = abs((a_pos - floor(a_pos / (2.0 * sector)) * (2.0 * sector)) - sector);
  let kp = vec2<f32>(cos(ka), sin(ka)) * r;
  let wave1 = sin(kp.x * 9.0 - u.u_time * 2.2 + u.u_bass * 3.0);
  let wave2 = cos(kp.y * 11.0 + u.u_time * 1.8 - u.u_beat * 1.57);
  let lattice = abs(sin((r * 7.5 - u.u_time * 1.4) + wave1 * 0.85));
  let line = smoothstep(0.14, 0.02, lattice) * exp(-r * 0.75);
  var col = mix(vec3<f32>(0.02, 0.028, 0.05), accent * 0.24 + comp * 0.14, clamp(0.5 + 0.5 * wave1 * wave2, 0.0, 1.0));
  col += mix(accent, vec3<f32>(1.0, 1.0, 1.0), 0.35) * line * (0.75 + u.u_mid * 0.55);
  col += comp * smoothstep(0.02, 0.0, abs(r - (0.36 + u.u_bass * 0.12))) * 0.85;
  return col;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
  let aspect = u.u_resolution.x / max(u.u_resolution.y, 1.0);
  let uv01 = in.uv;
  let p = (in.uv - vec2<f32>(0.5, 0.5)) * vec2<f32>(aspect, 1.0) * 2.0;
  let scene_id = i32(floor(u.u_scene_index + 0.5));
  var col: vec3<f32>;
  if (scene_id <= 0 || scene_id == 8 || scene_id == 12) {
    col = render_cyberpunk_scene(uv01, p, aspect);
  } else if (scene_id == 1) {
    col = render_studio_analyzer_scene(uv01);
  } else {
    col = render_tunnel_or_mandala_scene(p, scene_id);
  }
  let dv = uv01 - vec2<f32>(0.5, 0.5);
  let vig = 1.0 - dot(dv, dv) * 0.55;
  col *= clamp(vig, 0.55, 1.0);
  let flash = u.u_strobe * 0.14 * step(0.88, fract(u.u_beat));
  col = clamp(col + vec3<f32>(flash), vec3<f32>(0.0), vec3<f32>(1.0));
  return vec4<f32>(col, 1.0);
}
''';
