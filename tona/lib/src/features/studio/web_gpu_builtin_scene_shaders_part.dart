part of 'web_gpu_shader_canvas.dart';

/// Multi-scene procedural GLSL ES 3.00 fragment shader for all 16 built-in Video Stage presets (`0..=15`).
const String _kBuiltinPresetGlslBody = r'''
const float PI = 3.14159265;
const float TAU = 6.28318530;

float hash11(float p) {
  return fract(sin(p * 127.1 + 311.7) * 43758.5453123);
}

float hash21(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}

vec2 hash22(vec2 p) {
  float n = sin(dot(p, vec2(41.0, 289.0)));
  return fract(vec2(262144.0, 32768.0) * n);
}

float noise2d(vec2 p) {
  vec2 i = floor(p);
  vec2 f = fract(p);
  vec2 u = f * f * (3.0 - 2.0 * f);
  float a = hash21(i);
  float b = hash21(i + vec2(1.0, 0.0));
  float c = hash21(i + vec2(0.0, 1.0));
  float d = hash21(i + vec2(1.0, 1.0));
  return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

float fbm(vec2 p) {
  float v = 0.0;
  float amp = 0.5;
  mat2 rot = mat2(0.8, 0.6, -0.6, 0.8);
  for (int i = 0; i < 4; i++) {
    v += amp * noise2d(p);
    p = rot * p * 2.03 + vec2(1.7, 9.2);
    amp *= 0.5;
  }
  return v;
}

vec2 rot2d(vec2 p, float a) {
  float c = cos(a);
  float s = sin(a);
  return vec2(c * p.x - s * p.y, s * p.x + c * p.y);
}

vec3 hueRotate(vec3 col, float angle) {
  const vec3 k = vec3(0.57735, 0.57735, 0.57735);
  float cosA = cos(angle);
  return col * cosA + cross(k, col) * sin(angle) + k * dot(k, col) * (1.0 - cosA);
}

float bandEnergy(float bandIdx, float totalBands, float t, float react) {
  float x = clamp(bandIdx / max(totalBands - 1.0, 1.0), 0.0, 1.0);
  float lowW = exp(-x * 4.2);
  float midW = exp(-pow((x - 0.42) * 3.8, 2.0));
  float highW = exp(-pow((1.0 - x) * 3.2, 2.0));
  float base = (u_bass * lowW + u_mid * midW + u_high * highW) * react;
  float ripple = 0.72 + 0.28 * sin(bandIdx * 1.73 + t * (2.6 + x * 3.4) + u_beat * 1.57);
  float idleFloor = (0.14 + 0.10 * sin(t * 1.6 + bandIdx * 0.55)) * exp(-abs(x - 0.35) * 1.6);
  return clamp(max(base * ripple * 1.25, idleFloor), 0.03, 0.96);
}

// 0: Cyberpunk Outrun Sunset + Horizon FFT + Perspective Laser Floor
vec3 sceneCyberpunk(vec2 uv01, vec2 p, float aspect, float t, float bass, float mid, float high, float energy, vec3 accent, vec3 comp) {
  float horizon = 0.40;
  vec3 skyTop = vec3(0.024, 0.030, 0.058);
  vec3 skyHorizon = mix(vec3(0.055, 0.085, 0.145), accent * 0.32 + comp * 0.18, 0.65);
  float skyT = clamp((uv01.y - horizon) / (1.0 - horizon), 0.0, 1.0);
  vec3 col = mix(skyHorizon, skyTop, pow(skyT, 0.68));

  vec2 starCell = floor(uv01 * vec2(52.0 * aspect, 30.0));
  float starSeed = hash11(starCell.x + starCell.y * 97.0);
  if (uv01.y > horizon + 0.08 && starSeed > 0.965) {
    vec2 f = fract(uv01 * vec2(52.0 * aspect, 30.0)) - 0.5;
    float twinkle = 0.45 + 0.55 * sin(t * 2.4 + starSeed * 40.0);
    col += vec3(0.75, 0.86, 1.0) * smoothstep(0.18, 0.0, length(f)) * twinkle * skyT * 0.55;
  }

  float sunRadius = 0.27 + bass * 0.045 + u_morph * 0.05;
  float sunDist = length(vec2(p.x, (uv01.y - (horizon + 0.155)) * 2.0));
  if (uv01.y > horizon - 0.01) {
    float sunMask = smoothstep(sunRadius, sunRadius - 0.012, sunDist);
    float sunGrad = clamp((uv01.y - horizon) / (sunRadius + 0.05), 0.0, 1.0);
    vec3 sunCol = mix(comp, mix(vec3(1.0, 0.62, 0.22), accent, 0.38), sunGrad);
    float scan = smoothstep(0.18, 0.34, fract((uv01.y - horizon) * 34.0 - t * 0.35)) + step(0.56, sunGrad);
    col = mix(col, sunCol, sunMask * clamp(scan, 0.0, 1.0) * 0.92);
    col += mix(comp, accent, 0.5) * exp(-max(sunDist - sunRadius * 0.7, 0.0) * 5.2) * (0.20 + u_bloom * 0.28);
  }

  float numBars = 28.0;
  float barRegionX = (uv01.x - 0.06) / 0.88;
  if (barRegionX >= 0.0 && barRegionX <= 1.0 && uv01.y >= horizon) {
    float bIdx = floor(barRegionX * numBars);
    float bLocalX = fract(barRegionX * numBars);
    float barVal = bandEnergy(bIdx, numBars, t, 0.5 + u_reactivity) * 0.26;
    float barTop = horizon + barVal;
    float inBarX = smoothstep(0.08, 0.15, bLocalX) * smoothstep(0.92, 0.85, bLocalX);
    if (uv01.y <= barTop) {
      float hNorm = clamp((uv01.y - horizon) / max(barVal, 0.001), 0.0, 1.0);
      vec3 barCol = mix(accent * 0.55, mix(accent, vec3(0.95, 0.98, 1.0), 0.38), hNorm);
      col = mix(col, barCol, inBarX * 0.86);
    }
    col += mix(accent, vec3(1.0), 0.55) * inBarX * smoothstep(0.006, 0.0, abs(uv01.y - (barTop + 0.007))) * 0.85;
  }

  if (uv01.y < horizon) {
    float dy = max(horizon - uv01.y, 0.002);
    float z = 0.26 / dy;
    float gx = p.x * z * (1.45 + u_morph * 0.4);
    float gz = z * 1.35 + u_beat * 1.0 + t * 0.65;
    float lineX = 1.0 - smoothstep(0.0, 1.0, clamp(abs(gx - round(gx)) / max(z * 0.032, 0.015), 0.0, 1.0));
    float lineZ = 1.0 - smoothstep(0.0, 1.0, clamp(abs(gz - round(gz)) / max(z * 0.045, 0.018), 0.0, 1.0));
    float grid = max(lineX, lineZ);
    float fog = exp(-dy * 1.1) * smoothstep(0.0, 0.055, dy);
    float depthFade = exp(-z * 0.13);
    vec3 floorBase = mix(vec3(0.018, 0.024, 0.045), accent * 0.10, fog);
    vec3 gridCol = mix(accent, comp, clamp(abs(p.x) * 0.55, 0.0, 1.0));
    col = floorBase + gridCol * grid * depthFade * (0.62 + bass * 0.45);
  }

  col += mix(accent, vec3(0.95, 0.99, 1.0), 0.45) * exp(-abs(uv01.y - horizon) * 85.0) * (0.65 + energy * 0.45);
  float amp = 0.038 + energy * 0.075 + mid * 0.045;
  float w1 = sin(p.x * 5.2 - t * 3.4) * 0.58 + sin(p.x * 11.7 + t * 5.1) * (0.28 + high * 0.35);
  float wDist = abs(uv01.y - (0.77 + w1 * amp));
  col += mix(accent, vec3(1.0), 0.55) * smoothstep(0.0055, 0.0012, wDist) + accent * exp(-wDist * 65.0) * (0.28 + u_bloom * 0.25);
  return col;
}

// 1: Studio Precision 32-Band Analyzer
vec3 sceneAnalyzer(vec2 uv01, float t, float react, vec3 accent) {
  vec3 col = vec3(0.022, 0.028, 0.044);
  float gridX = smoothstep(0.985, 1.0, cos(uv01.x * PI * 16.0));
  float gridY = smoothstep(0.985, 1.0, cos(uv01.y * PI * 10.0));
  col += vec3(0.045, 0.06, 0.088) * max(gridX, gridY);
  float numBars = 32.0;
  float bx = (uv01.x - 0.04) / 0.92;
  if (bx >= 0.0 && bx <= 1.0 && uv01.y >= 0.09 && uv01.y <= 0.90) {
    float idx = floor(bx * numBars);
    float lx = fract(bx * numBars);
    float val = bandEnergy(idx, numBars, t, react);
    float yNorm = (uv01.y - 0.09) / 0.81;
    float maskX = smoothstep(0.08, 0.16, lx) * smoothstep(0.92, 0.84, lx);
    float seg = smoothstep(0.14, 0.26, fract(yNorm * 28.0));
    if (yNorm <= val) {
      vec3 midC = vec3(0.25, 0.92, 0.62);
      vec3 hiC = vec3(1.0, 0.42, 0.18);
      vec3 barC = mix(accent, midC, smoothstep(0.25, 0.60, yNorm));
      barC = mix(barC, hiC, smoothstep(0.68, 0.96, yNorm));
      col = mix(col, barC, maskX * seg * 0.94);
    }
    col += vec3(0.95, 0.98, 1.0) * maskX * smoothstep(0.014, 0.0, abs(yNorm - (val + 0.018)));
  }
  return col;
}

// 2: Minimal Dual-Harmonic Phosphor Scope
vec3 sceneMinimalScope(vec2 p, float t, float bass, float mid, float high, vec3 accent, vec3 comp) {
  vec3 col = vec3(0.018, 0.024, 0.036);
  float axis = smoothstep(0.004, 0.0, abs(p.y)) * 0.18 + smoothstep(0.004, 0.0, abs(p.x)) * 0.12;
  col += accent * axis;
  float wA = sin(p.x * 3.6 - t * 2.8) * (0.20 + bass * 0.28) + sin(p.x * 9.5 + t * 4.4) * (0.06 + high * 0.16);
  float wB = cos(p.x * 4.2 - t * 2.1 + u_morph * 2.0) * (0.16 + mid * 0.24) - sin(p.x * 7.1 - t * 3.2) * 0.05;
  float dA = abs(p.y - wA);
  float dB = abs(p.y - wB);
  col += mix(accent, vec3(1.0), 0.5) * smoothstep(0.014, 0.002, dA) + accent * exp(-dA * 22.0) * (0.35 + u_bloom * 0.35);
  col += comp * smoothstep(0.012, 0.002, dB) * 0.85 + comp * exp(-dB * 24.0) * 0.28;
  return col;
}

// 3: Sacred 8-Fold Kaleidoscope Mandala
vec3 sceneKaleidoMandala(vec2 p, float t, float bass, float mid, vec3 accent, vec3 comp) {
  float r = max(length(p), 0.001);
  float a = atan(p.y, p.x) + t * 0.22;
  float folds = 8.0 + floor(u_morph * 4.0) * 2.0;
  float sector = PI / folds;
  float ka = abs(mod(a + TAU, 2.0 * sector) - sector);
  vec2 kp = vec2(cos(ka), sin(ka)) * r;
  float w1 = sin(kp.x * 10.0 - t * 2.2 + bass * 3.2);
  float w2 = cos(kp.y * 12.0 + t * 1.9 - u_beat * 1.57);
  float filigree = abs(sin((r * 8.5 - t * 1.5) + w1 * 0.9));
  float ring = smoothstep(0.12, 0.015, filigree) * exp(-r * 0.65);
  float petals = smoothstep(0.18, 0.02, abs(r - (0.38 + 0.16 * cos(ka * folds) + bass * 0.14)));
  vec3 col = mix(vec3(0.02, 0.022, 0.048), accent * 0.28 + comp * 0.22, clamp(0.5 + 0.5 * w1 * w2, 0.0, 1.0));
  col += mix(accent, vec3(1.0), 0.4) * ring * (0.85 + mid * 0.55);
  col += comp * petals * (0.95 + bass * 0.45);
  col += vec3(1.0, 0.88, 0.65) * exp(-r * 8.0) * (0.65 + bass * 0.5);
  return col;
}

// 4: Octagonal Neon Warp Tunnel
vec3 sceneNeonTunnel(vec2 p, float t, float bass, float energy, vec3 accent, vec3 comp) {
  float r = max(length(p), 0.001);
  float a = atan(p.y, p.x) + sin(t * 0.45) * 0.35;
  float sides = 8.0;
  float slice = TAU / sides;
  float poly = cos(PI / sides) / max(cos(mod(a + PI + PI / sides, slice) - PI / sides), 0.2);
  float depth = 0.58 / max(r * poly, 0.035);
  float z = depth + t * 2.6 + u_beat * 0.9;
  float rings = smoothstep(0.84, 0.98, sin(z * 3.4));
  float beams = smoothstep(0.90, 0.995, cos(a * sides + sin(z * 0.55) * (0.5 + u_morph * 0.8)));
  float fog = exp(-depth * 0.20) * smoothstep(0.025, 0.15, r);
  vec3 col = vec3(0.014, 0.018, 0.040);
  col += mix(accent, comp, sin(z * 0.45) * 0.5 + 0.5) * (rings * 0.92 + beams * 0.65) * fog * (0.80 + bass * 0.55);
  col += mix(accent, vec3(1.0), 0.4) * exp(-r * 6.0) * (0.45 + energy * 0.55);
  return col;
}

// 5: Domain-Warped Liquid Plasma Aurora
vec3 sceneLiquidPlasma(vec2 p, float t, float bass, float mid, float high, vec3 accent, vec3 comp) {
  vec2 q = vec2(fbm(p * 1.45 + vec2(t * 0.25, -t * 0.18)), fbm(p * 1.45 + vec2(-t * 0.20, t * 0.28) + 4.2));
  vec2 r = vec2(fbm(p * 1.7 + q * (1.8 + bass * 0.8) + vec2(t * 0.15, 2.3)), fbm(p * 1.7 + q * 1.6 + vec2(8.1, -t * 0.22)));
  float f = fbm(p * 1.3 + r * (1.6 + u_morph * 0.9));
  vec3 c1 = vec3(0.03, 0.04, 0.12);
  vec3 c2 = mix(accent, vec3(0.10, 0.88, 0.72), 0.45);
  vec3 c3 = mix(comp, vec3(0.95, 0.25, 0.78), 0.55);
  vec3 col = mix(c1, c2, smoothstep(0.22, 0.68, f));
  col = mix(col, c3, smoothstep(0.42, 0.88, length(q)));
  float ribbon = exp(-abs(r.x - r.y) * 9.0) * (0.55 + mid * 0.65 + high * 0.35);
  col += vec3(0.85, 0.96, 1.0) * ribbon * 0.65;
  return col;
}

// 6: Retro CRT Vector Oscilloscope Monitor
vec3 sceneRetroCrt(vec2 uv01, vec2 p, float t, float bass, float mid, float high, vec3 accent) {
  vec2 d = uv01 * 2.0 - 1.0;
  vec2 curved = d * (1.0 + 0.16 * dot(d, d));
  vec2 cuv = curved * 0.5 + 0.5;
  float inScreen = step(0.03, cuv.x) * step(cuv.x, 0.97) * step(0.04, cuv.y) * step(cuv.y, 0.96);
  vec3 phosphor = mix(vec3(0.18, 1.0, 0.48), accent, 0.32);
  vec3 col = vec3(0.012, 0.025, 0.018) * inScreen;
  if (inScreen > 0.5) {
    float gX = smoothstep(0.97, 1.0, cos(curved.x * PI * 8.0));
    float gY = smoothstep(0.97, 1.0, cos(curved.y * PI * 6.0));
    col += phosphor * max(gX, gY) * 0.12;
    float minD = 9.0;
    for (int i = 0; i < 24; i++) {
      float phase = float(i) * 0.26 + t * 2.2;
      vec2 pt = vec2(sin(phase * 2.0 + t * 0.7) * (0.56 + bass * 0.2), sin(phase * 3.0 + mid * 2.0) * (0.48 + high * 0.2));
      minD = min(minD, length(curved - pt));
    }
    float trace = smoothstep(0.045, 0.008, minD) + exp(-minD * 14.0) * 0.55;
    float wave = exp(-abs(curved.y - sin(curved.x * 6.5 - t * 4.2) * (0.22 + bass * 0.25)) * 28.0);
    col += phosphor * (trace * 0.95 + wave * 0.65);
    float scanline = 0.80 + 0.20 * sin(cuv.y * 260.0);
    col *= scanline;
  } else {
    float bezel = smoothstep(1.12, 0.96, max(abs(curved.x), abs(curved.y)));
    col = vec3(0.055, 0.062, 0.072) * bezel;
  }
  return col;
}

// 7: Multi-Layer Parallax Particle Nebula
vec3 sceneParticleNebula(vec2 p, float t, float bass, float mid, float energy, vec3 accent, vec3 comp) {
  vec3 col = vec3(0.015, 0.014, 0.038);
  float neb1 = fbm(p * 1.5 + vec2(t * 0.08, -t * 0.05));
  float neb2 = fbm(p * 2.4 - vec2(t * 0.11, t * 0.07));
  col += mix(accent, vec3(0.22, 0.45, 0.95), 0.5) * pow(neb1, 2.0) * (0.75 + bass * 0.55);
  col += mix(comp, vec3(0.95, 0.35, 0.72), 0.5) * pow(neb2, 2.4) * (0.65 + mid * 0.5);
  for (int layer = 0; layer < 3; layer++) {
    float lf = float(layer) + 1.0;
    float scale = 6.0 + lf * 5.0;
    vec2 sp = p * scale + vec2(t * (0.35 + lf * 0.22), sin(t * 0.2 + lf) * 0.8);
    vec2 cell = floor(sp);
    vec2 f = fract(sp) - 0.5;
    vec2 rnd = hash22(cell + lf * 31.7);
    vec2 starPos = (rnd - 0.5) * 0.72;
    float dist = length(f - starPos);
    float sparkle = 0.55 + 0.45 * sin(t * 3.8 + rnd.x * 40.0);
    float star = exp(-dist * (18.0 - bass * 4.0)) * sparkle * step(0.45, rnd.y);
    vec3 starC = mix(vec3(0.82, 0.92, 1.0), mix(accent, comp, rnd.x), 0.55);
    col += starC * star * (0.65 + energy * 0.55);
  }
  return col;
}

// 8: Synthwave 3D Wireframe Mountain Canyon & Mirror Cyber-River
vec3 sceneSynthwaveCanyon(vec2 uv01, vec2 p, float t, float bass, float energy, vec3 accent, vec3 comp) {
  float skyT = clamp(uv01.y, 0.0, 1.0);
  vec3 col = mix(vec3(0.22, 0.04, 0.28), vec3(0.015, 0.01, 0.06), pow(skyT, 0.72));
  vec2 sunUv = p - vec2(0.0, 0.26);
  float sunR = length(sunUv);
  float sunRad = 0.34 + bass * 0.03;
  if (sunR < sunRad) {
    float sy = clamp((sunUv.y + sunRad) / (2.0 * sunRad), 0.0, 1.0);
    float stripe = smoothstep(0.18 * (1.0 - sy * 0.7), 0.24 * (1.0 - sy * 0.7), fract(sy * 10.0 - t * 0.2));
    vec3 sunCol = mix(vec3(1.0, 0.16, 0.58), vec3(1.0, 0.82, 0.24), pow(sy, 0.8));
    col = mix(col, sunCol, stripe * smoothstep(sunRad, sunRad - 0.012, sunR));
  }
  col += vec3(0.95, 0.22, 0.72) * exp(-max(sunR - sunRad * 0.7, 0.0) * 4.0) * 0.35;

  float ax = abs(p.x);
  float valley = smoothstep(0.24, 1.05, ax);
  float ridge = -0.06 + valley * (0.42 + 0.16 * sin(ax * 6.0 - t * 0.4) + 0.10 * cos(p.x * 11.5) + bass * 0.12);
  if (p.y < ridge && p.y > -0.14) {
    float mUv = (ridge - p.y) / max(ridge + 0.14, 0.04);
    float wire = exp(-abs(fract(p.x * 7.5 + mUv * 0.5) - 0.5) * 22.0) + exp(-abs(fract(mUv * 5.0 - t * 0.2) - 0.5) * 18.0);
    float crest = exp(-abs(p.y - ridge) * 90.0);
    col = vec3(0.02, 0.01, 0.06) + accent * (wire * 0.32 + crest * 1.1) + comp * crest * 0.5;
  }
  if (p.y <= -0.08) {
    float z = 0.85 / max(-p.y - 0.06, 0.015);
    float wx = p.x * z;
    float wz = z + t * 1.4;
    float cliff = smoothstep(0.55, 1.9, abs(wx));
    float fog = exp(-z * 0.09);
    float wireX = smoothstep(0.06, 0.008, abs(fract(wx * 1.1) - 0.5));
    float wireZ = smoothstep(0.06, 0.008, abs(fract(wz * 0.75) - 0.5));
    float ripple = sin(wz * 2.5 - t * 2.0 + sin(wx * 4.0));
    float sunRefl = exp(-pow(p.x * (3.6 + 0.4 * ripple), 2.0)) * (0.72 + 0.28 * ripple);
    vec3 river = (vec3(0.08, 0.24, 0.58) * 0.45 + vec3(1.0, 0.38, 0.78) * sunRefl) * fog;
    vec3 canyonWall = mix(accent, comp, clamp(cliff, 0.0, 1.0)) * max(wireX, wireZ) * fog * (0.7 + energy * 0.5);
    col = mix(vec3(0.018, 0.01, 0.05), river, 1.0 - cliff) + canyonWall;
  }
  return col;
}

// 9: Bioluminescent 2nd-Order Voronoi Coral Caustics
vec3 sceneVoronoiCells(vec2 p, float t, float bass, float mid, vec3 accent, vec3 comp) {
  vec2 vp = p * (3.0 - bass * 0.25) + vec2(t * 0.14, -t * 0.10);
  vec2 ip = floor(vp);
  vec2 fp = fract(vp);
  float d1 = 8.0;
  float d2 = 8.0;
  float cid = 0.0;
  for (int j = -1; j <= 1; j++) {
    for (int i = -1; i <= 1; i++) {
      vec2 g = vec2(float(i), float(j));
      vec2 o = hash22(ip + g);
      o = 0.5 + 0.42 * sin(t * 1.1 + TAU * o);
      vec2 r = g + o - fp;
      float d = dot(r, r);
      if (d < d1) {
        d2 = d1;
        d1 = d;
        cid = o.x;
      } else if (d < d2) {
        d2 = d;
      }
    }
  }
  float edge = sqrt(d2) - sqrt(d1);
  float caustic = exp(-edge * (11.0 - bass * 3.0));
  float nucleus = exp(-sqrt(d1) * 7.5);
  vec3 deepBg = vec3(0.012, 0.045, 0.082);
  vec3 cellCol = mix(vec3(0.04, 0.72, 0.85), accent, 0.5);
  vec3 col = deepBg + cellCol * (caustic * (0.95 + mid * 0.55) + 0.18 * cid);
  col += mix(comp, vec3(0.85, 1.0, 0.95), 0.5) * nucleus * (0.45 + bass * 0.65);
  return col;
}

// 10: Quantum Orbital Attractor Rings
vec3 sceneAttractorRings(vec2 p, float t, float bass, float mid, float high, vec3 accent, vec3 comp) {
  vec3 col = vec3(0.016, 0.020, 0.042);
  float r = length(p);
  col += accent * exp(-r * 3.8) * (0.28 + bass * 0.35);
  for (int i = 0; i < 5; i++) {
    float fi = float(i);
    float tilt = 0.35 + fi * 0.16;
    float rotA = t * (0.45 + fi * 0.18) * (mod(fi, 2.0) < 0.5 ? 1.0 : -1.0);
    vec2 rp = rot2d(p, rotA);
    vec2 ep = vec2(rp.x, rp.y / max(tilt, 0.25));
    float rad = 0.28 + fi * 0.15 + bass * 0.04;
    float ringD = abs(length(ep) - rad);
    vec3 rCol = mix(accent, comp, fi / 4.0);
    col += rCol * (smoothstep(0.014, 0.002, ringD) * 0.75 + exp(-ringD * 34.0) * 0.28);
    float orbA = t * (1.4 + fi * 0.35) + fi * 1.9;
    vec2 orbPos = rot2d(vec2(cos(orbA) * rad, sin(orbA) * rad * tilt), -rotA);
    float orbD = length(p - orbPos);
    col += mix(rCol, vec3(1.0), 0.65) * exp(-orbD * (22.0 - high * 6.0)) * (0.95 + mid * 0.4);
  }
  return col;
}

// 11: Relativistic Black Hole Event Horizon & Doppler Accretion Disk
vec3 sceneEventHorizon(vec2 p, float t, float bass, float energy, vec3 accent, vec3 comp) {
  float r = length(p);
  float a = atan(p.y, p.x);
  float horizonR = 0.30 + bass * 0.025;
  vec3 col = vec3(0.008, 0.010, 0.022);
  // Gravitationally lensed starfield
  vec2 lensP = p * (1.0 + 0.18 / max(r * r, 0.06));
  vec2 sCell = floor(lensP * 18.0);
  float sHash = hash21(sCell);
  if (sHash > 0.94 && r > horizonR * 1.05) {
    col += vec3(0.75, 0.85, 1.0) * exp(-length(fract(lensP * 18.0) - 0.5) * 14.0) * 0.65;
  }
  // Tilted swirling accretion disk
  vec2 dp = rot2d(p, 0.24);
  float diskR = length(vec2(dp.x, dp.y * 3.4));
  float diskBand = exp(-abs(diskR - 0.62) * 7.5) * smoothstep(horizonR * 0.92, horizonR * 1.12, r);
  float swirl = 0.55 + 0.45 * sin(a * 6.0 - t * 3.5 + diskR * 14.0);
  float doppler = clamp(0.65 + 0.55 * (-dp.x / max(diskR, 0.1)), 0.25, 1.4);
  vec3 diskCol = mix(vec3(1.0, 0.36, 0.08), vec3(1.0, 0.86, 0.55), clamp(swirl * doppler, 0.0, 1.0));
  diskCol = mix(diskCol, accent, 0.22);
  col += diskCol * diskBand * swirl * doppler * (1.1 + energy * 0.65);
  // Einstein photon ring halo
  float photonRing = exp(-abs(r - horizonR * 1.06) * 42.0);
  col += mix(vec3(1.0, 0.78, 0.42), comp, 0.35) * photonRing * (1.2 + bass * 0.65);
  // Pitch-black shadow core
  col *= smoothstep(horizonR * 0.94, horizonR * 1.03, r);
  return col;
}

// 12: Cyber-Noir Rain Skyline & Wet Street Reflections
vec3 sceneCyberCityRain(vec2 uv01, vec2 p, float t, float bass, float high, vec3 accent, vec3 comp) {
  float waterLine = 0.32;
  bool isWater = uv01.y < waterLine;
  vec2 suv = uv01;
  if (isWater) {
    float ripple = sin(uv01.y * 85.0 - t * 5.0 + uv01.x * 14.0) * 0.008;
    suv.y = waterLine + (waterLine - uv01.y) * 1.15;
    suv.x += ripple;
  }
  vec3 col = mix(vec3(0.02, 0.03, 0.075), vec3(0.06, 0.03, 0.11), clamp(suv.y, 0.0, 1.0));
  float bColIdx = floor(suv.x * 16.0);
  float bLocalX = fract(suv.x * 16.0);
  float bHeight = 0.38 + hash11(bColIdx * 19.3) * 0.46;
  if (suv.y < bHeight && bLocalX > 0.08 && bLocalX < 0.92) {
    col = vec3(0.022, 0.028, 0.048);
    vec2 winUv = vec2(bLocalX * 5.0, suv.y * 26.0);
    vec2 winId = floor(winUv);
    vec2 winF = fract(winUv);
    float winLit = step(0.58, hash21(winId + bColIdx * 17.0));
    float winMask = step(0.22, winF.x) * step(winF.x, 0.78) * step(0.25, winF.y) * step(winF.y, 0.75);
    vec3 neonWin = mix(accent, comp, hash11(bColIdx * 7.1 + winId.y));
    col += neonWin * winLit * winMask * (0.65 + bass * 0.35);
    // Neon rooftop sign edge
    col += mix(comp, accent, 0.5) * smoothstep(0.015, 0.0, abs(suv.y - bHeight)) * 0.9;
  }
  if (isWater) {
    col *= 0.62;
    col += mix(accent, comp, 0.5) * exp(-abs(uv01.y - waterLine) * 65.0) * 0.45;
  }
  // Diagonal falling neon rain streaks
  vec2 rainUv = vec2(uv01.x * 38.0 + uv01.y * 4.5, uv01.y * 7.5 + t * 3.8);
  vec2 rainCell = floor(rainUv);
  vec2 rainF = fract(rainUv);
  float dropSeed = hash21(rainCell);
  if (dropSeed > 0.62) {
    float streak = smoothstep(0.14, 0.0, abs(rainF.x - 0.5)) * smoothstep(0.0, 0.75, rainF.y) * (1.0 - rainF.y);
    col += mix(vec3(0.72, 0.92, 1.0), accent, 0.45) * streak * (0.55 + high * 0.55);
  }
  return col;
}

// 13: Amethyst Crystal Cavern Prism Spires
vec3 sceneCrystalCavern(vec2 p, float t, float bass, float mid, vec3 accent, vec3 comp) {
  vec3 col = vec3(0.025, 0.014, 0.052);
  float r = length(p);
  col += mix(vec3(0.45, 0.14, 0.82), accent, 0.35) * exp(-r * 1.45) * 0.42;
  for (int i = 0; i < 9; i++) {
    float fi = float(i);
    float xPos = (fi - 4.0) * 0.36 + sin(fi * 2.1) * 0.06;
    float isTop = mod(fi, 2.0) < 0.5 ? 1.0 : -1.0;
    float h = 0.52 + hash11(fi * 11.7) * 0.42 + bass * 0.12;
    float w = 0.14 + hash11(fi * 5.3) * 0.08;
    vec2 cp = vec2(p.x - xPos, isTop > 0.0 ? (1.05 - p.y) : (p.y + 1.05));
    float taper = clamp(1.0 - cp.y / h, 0.0, 1.0);
    float inCrystal = step(0.0, cp.y) * step(cp.y, h) * step(abs(cp.x), w * taper);
    if (inCrystal > 0.5) {
      float facet = smoothstep(-w * taper, w * taper, cp.x);
      float edgeGlow = exp(-abs(abs(cp.x) - w * taper) * 45.0);
      vec3 baseC = mix(vec3(0.32, 0.10, 0.68), mix(accent, comp, 0.5), facet * 0.65);
      float glint = pow(max(0.0, sin(cp.y * 12.0 - t * 2.2 + fi)), 6.0) * (0.55 + mid * 0.6);
      col = baseC * (0.55 + 0.45 * taper) + vec3(0.88, 0.78, 1.0) * (edgeGlow * 0.85 + glint * 0.6);
    }
  }
  return col;
}

// 14: Total Solar Eclipse & Corona Streamers
vec3 sceneSolarEclipse(vec2 p, float t, float bass, float energy, vec3 accent, vec3 comp) {
  float r = length(p);
  float a = atan(p.y, p.x);
  float moonR = 0.38 + bass * 0.02;
  vec3 col = vec3(0.008, 0.009, 0.020);
  // Swirling radial solar corona plumes
  float rayNoise = fbm(vec2(cos(a) * 2.8, sin(a) * 2.8) + vec2(t * 0.22, -t * 0.16));
  float streamers = 0.55 + 0.45 * sin(a * 7.0 + t * 0.5 + rayNoise * 4.2);
  float corona = exp(-max(r - moonR, 0.0) * (3.6 - energy * 1.1)) * (0.45 + 0.85 * streamers * rayNoise);
  vec3 coronaCol = mix(vec3(1.0, 0.48, 0.12), vec3(1.0, 0.92, 0.68), exp(-max(r - moonR, 0.0) * 8.0));
  coronaCol = mix(coronaCol, accent, 0.20);
  col += coronaCol * corona * (1.05 + bass * 0.5);
  // Blinding diamond-ring flare on upper-right rim
  vec2 flarePos = vec2(cos(0.75), sin(0.75)) * moonR;
  float flareD = length(p - flarePos);
  float flare = exp(-flareD * 15.0) * (1.2 + energy * 0.75);
  float spike = exp(-abs(p.y - flarePos.y) * 55.0) * exp(-abs(p.x - flarePos.x) * 4.0) * 0.85;
  col += vec3(1.0, 0.94, 0.80) * (flare + spike);
  // Crisp incandescent rim + black lunar disc
  col += mix(vec3(1.0, 0.72, 0.35), comp, 0.25) * exp(-abs(r - moonR) * 58.0) * 0.95;
  col *= smoothstep(moonR - 0.012, moonR + 0.008, r);
  return col;
}

// 15: Sacred Lotus Zen Garden & Pond Ripples
vec3 sceneLotusZenGarden(vec2 p, float t, float bass, float mid, vec3 accent, vec3 comp) {
  float r = length(p);
  float a = atan(p.y, p.x);
  // Tranquil indigo pond with concentric audio ripples
  float ripple = sin(r * 22.0 - t * 2.4 - u_beat * 1.57) * exp(-r * 1.2);
  vec3 col = mix(vec3(0.018, 0.042, 0.068), vec3(0.04, 0.12, 0.18), 0.5 + 0.5 * ripple);
  col += accent * smoothstep(0.92, 1.0, ripple) * (0.28 + bass * 0.35);
  // Multi-tier blooming sacred lotus petals
  for (int tier = 0; tier < 3; tier++) {
    float ft = float(tier);
    float petalCount = 8.0 + ft * 4.0;
    float spin = t * (0.14 - ft * 0.04) * (mod(ft, 2.0) < 0.5 ? 1.0 : -1.0);
    float pa = a + spin;
    float wave = pow(abs(cos(pa * petalCount * 0.5)), 0.75);
    float petalR = (0.24 + ft * 0.18 + bass * 0.08) * (0.52 + 0.48 * wave);
    float mask = smoothstep(petalR + 0.015, petalR - 0.015, r);
    float rim = exp(-abs(r - petalR) * 55.0);
    vec3 pCol = mix(vec3(0.98, 0.45, 0.72), mix(vec3(1.0, 0.86, 0.55), comp, 0.4), ft / 2.5);
    col = mix(col, pCol * (0.35 + 0.65 * (r / max(petalR, 0.05))), mask * (0.72 - ft * 0.16));
    col += mix(pCol, vec3(1.0), 0.45) * rim * (0.75 + mid * 0.45);
  }
  col += vec3(1.0, 0.90, 0.52) * exp(-r * 11.0) * (0.9 + bass * 0.5);
  return col;
}

vec3 evalScene(int sceneId, vec2 uv01, vec2 p, float aspect, float t, float bass, float mid, float high, float energy, float react, vec3 accent, vec3 comp) {
  if (sceneId <= 0) return sceneCyberpunk(uv01, p, aspect, t, bass, mid, high, energy, accent, comp);
  if (sceneId == 1) return sceneAnalyzer(uv01, t, react, accent);
  if (sceneId == 2) return sceneMinimalScope(p, t, bass, mid, high, accent, comp);
  if (sceneId == 3) return sceneKaleidoMandala(p, t, bass, mid, accent, comp);
  if (sceneId == 4) return sceneNeonTunnel(p, t, bass, energy, accent, comp);
  if (sceneId == 5) return sceneLiquidPlasma(p, t, bass, mid, high, accent, comp);
  if (sceneId == 6) return sceneRetroCrt(uv01, p, t, bass, mid, high, accent);
  if (sceneId == 7) return sceneParticleNebula(p, t, bass, mid, energy, accent, comp);
  if (sceneId == 8) return sceneSynthwaveCanyon(uv01, p, t, bass, energy, accent, comp);
  if (sceneId == 9) return sceneVoronoiCells(p, t, bass, mid, accent, comp);
  if (sceneId == 10) return sceneAttractorRings(p, t, bass, mid, high, accent, comp);
  if (sceneId == 11) return sceneEventHorizon(p, t, bass, energy, accent, comp);
  if (sceneId == 12) return sceneCyberCityRain(uv01, p, t, bass, high, accent, comp);
  if (sceneId == 13) return sceneCrystalCavern(p, t, bass, mid, accent, comp);
  if (sceneId == 14) return sceneSolarEclipse(p, t, bass, energy, accent, comp);
  return sceneLotusZenGarden(p, t, bass, mid, accent, comp);
}

vec3 applyOverlays(vec3 col, vec2 uv01, vec2 p, float t, float react, vec3 accent, vec3 comp) {
  int specMode = int(floor(u_spectrum_mode + 0.5));
  if (specMode == 2) {
    float nb = 24.0;
    float idx = floor(uv01.x * nb);
    float lx = fract(uv01.x * nb);
    float h = bandEnergy(idx, nb, t, react) * 0.28;
    float bar = smoothstep(0.12, 0.2, lx) * smoothstep(0.88, 0.8, lx) * step(uv01.y, h);
    col = mix(col, mix(accent, vec3(1.0), uv01.y / max(h, 0.01)), bar * 0.78);
  } else if (specMode == 3) {
    float nb = 32.0;
    float h = bandEnergy(floor(uv01.x * nb), nb, t, react) * 0.22;
    float d = abs(uv01.y - (0.5 + h * (uv01.y >= 0.5 ? 1.0 : -1.0)));
    col += accent * exp(-d * 48.0) * 0.65;
  } else if (specMode == 4) {
    float nb = 16.0;
    float h = bandEnergy(floor(uv01.x * nb), nb, t, react) * 0.14;
    if (uv01.y > 1.0 - h) col = mix(col, comp, 0.62);
  } else if (specMode == 5) {
    float r = length(p);
    float a = atan(p.y, p.x);
    float b = bandEnergy(floor(fract((a + PI) / TAU) * 32.0), 32.0, t, react);
    col += mix(accent, comp, b) * exp(-abs(r - (0.48 + b * 0.22)) * 42.0) * 0.75;
  }

  int scMode = int(floor(u_scope_mode + 0.5));
  if (scMode == 2) {
    float w = sin(p.x * 6.0 - t * 4.0) * (0.12 + u_energy * 0.22);
    col += mix(accent, vec3(1.0), 0.5) * exp(-abs(p.y - w) * 42.0) * 0.75;
  } else if (scMode == 3) {
    float r = length(p - vec2(sin(t * 2.4) * 0.35, cos(t * 3.6) * 0.35));
    col += comp * exp(-r * 12.0) * 0.85;
  } else if (scMode == 4) {
    float a = atan(p.y, p.x);
    float poly = cos(PI / 8.0) / max(cos(mod(a + PI + PI / 8.0, PI / 4.0) - PI / 8.0), 0.2);
    col += accent * exp(-abs(length(p) * poly - (0.52 + u_bass * 0.12)) * 45.0) * 0.8;
  } else if (scMode == 5) {
    float r = length(p);
    float a = atan(p.y, p.x);
    float ring = 0.56 + 0.08 * sin(a * 6.0 + t * 3.0) * (0.4 + u_energy);
    col += mix(accent, vec3(1.0), 0.4) * exp(-abs(r - ring) * 48.0) * 0.8;
  }
  return col;
}

void main() {
  float aspect = u_resolution.x / max(u_resolution.y, 1.0);
  float speedScale = mix(0.20, 2.40, clamp(u_speed, 0.0, 1.0));
  float t = u_time * speedScale;
  float react = mix(0.25, 2.0, clamp(u_reactivity, 0.0, 1.0));
  float bass = clamp(u_bass * react, 0.0, 1.5);
  float mid = clamp(u_mid * react, 0.0, 1.5);
  float high = clamp(u_high * react, 0.0, 1.5);
  float energy = clamp(u_energy * react, 0.0, 1.5);

  vec2 uv01 = v_uv;
  int mirrorMode = int(floor(u_mirror_mode + 0.5));
  if (mirrorMode == 1 || mirrorMode == 3) {
    uv01.x = abs(uv01.x - 0.5) * 2.0;
  }
  if (mirrorMode == 2 || mirrorMode == 3) {
    uv01.y = abs(uv01.y - 0.5) * 2.0;
  }

  vec2 p = (uv01 - 0.5) * vec2(aspect, 1.0) * 2.0;
  float zoomScale = mix(1.85, 0.48, clamp(u_zoom, 0.0, 1.0));
  p *= zoomScale;
  float rotAngle = (u_rotation - 0.5) * TAU;
  if (abs(rotAngle) > 0.005) {
    p = rot2d(p, rotAngle);
  }
  if (u_shake > 0.01) {
    float shakeAmp = u_shake * 0.09 * (0.4 + bass);
    p += vec2(sin(t * 27.0), cos(t * 33.0)) * shakeAmp;
  }
  if (u_kaleidoscope > 0.02) {
    float folds = mix(3.0, 12.0, clamp(u_kaleidoscope, 0.0, 1.0));
    float sector = PI / folds;
    float a = atan(p.y, p.x);
    float r = length(p);
    float ka = abs(mod(a + TAU, 2.0 * sector) - sector);
    p = vec2(cos(ka), sin(ka)) * r;
  }
  vec2 txUv = clamp(p / (vec2(aspect, 1.0) * 2.0) + 0.5, 0.0, 1.0);

  vec3 accent = u_theme_rgb;
  vec3 comp = vec3(accent.z * 0.45 + 0.55, accent.x * 0.35 + 0.14, accent.y * 0.75 + 0.25);
  int sceneId = int(floor(u_scene_index + 0.5));

  vec3 col = evalScene(sceneId, txUv, p, aspect, t, bass, mid, high, energy, react, accent, comp);
  if (u_aberration > 0.01) {
    vec2 shift = normalize(p + vec2(0.0001)) * u_aberration * 0.035;
    vec3 colR = evalScene(sceneId, clamp(txUv + shift * 0.5, 0.0, 1.0), p + shift, aspect, t, bass, mid, high, energy, react, accent, comp);
    vec3 colB = evalScene(sceneId, clamp(txUv - shift * 0.5, 0.0, 1.0), p - shift, aspect, t, bass, mid, high, energy, react, accent, comp);
    col = vec3(colR.r, col.g, colB.b);
  }

  col = applyOverlays(col, txUv, p, t, react, accent, comp);

  if (u_hue_shift > 0.005) {
    col = max(hueRotate(col, u_hue_shift * TAU), vec3(0.0));
  }
  float bloomLift = u_bloom * 0.42;
  col += max(col - vec3(0.45), vec3(0.0)) * bloomLift;
  float contrastScale = mix(0.60, 1.75, clamp(u_contrast, 0.0, 1.0));
  col = (col - 0.5) * contrastScale + 0.5;
  float vigAmt = mix(0.0, 1.35, clamp(u_vignette, 0.0, 1.0));
  float vig = 1.0 - dot(v_uv - 0.5, v_uv - 0.5) * vigAmt;
  col *= clamp(vig, 0.18, 1.0);
  col += vec3(u_strobe * 0.20 * step(0.88, fract(u_beat)));
  fragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}
''';
