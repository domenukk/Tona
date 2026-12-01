/*! ---
name: kawase
description: Fullscreen Dual-Kawase 5-tap downsample and 8-tap tent upsample backdrop blur shader
fallback: required
# Pass selector shared 1:1 with `vut::shaders::kawase::KawaseMode`:
types:
  - KawaseMode = enum(Downsample, Upsample)
consts:
  - DOWNSAMPLE_NORM = f32 := 8.0   # 4 center + 4 corner taps
  - UPSAMPLE_NORM = f32 := 12.0    # 4 cardinal + 4 * 2 diagonal taps
--- */
struct KawaseParams {
    texel_size: vec2<f32>,
    offset: f32,
    // `KawaseMode` discriminant (`KAWASE_MODE_DOWNSAMPLE` or `KAWASE_MODE_UPSAMPLE`).
    mode: u32,
}

@group(0) @binding(0)
var src_texture: texture_2d<f32>;
@group(0) @binding(1)
var src_sampler: sampler;
@group(0) @binding(2)
var<uniform> params: KawaseParams;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) vid: u32) -> VsOut {
    let x = f32(i32(vid & 1u) * 4 - 1);
    let y = f32(i32((vid >> 1u) & 1u) * 4 - 1);
    var out: VsOut;
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

@fragment
fn fragment(in: VsOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let hp = params.texel_size * params.offset;

    if params.mode == KAWASE_MODE_DOWNSAMPLE {
        var sum = textureSample(src_texture, src_sampler, uv) * 4.0;
        sum += textureSample(src_texture, src_sampler, clamp(uv - hp, vec2<f32>(0.0), vec2<f32>(1.0)));
        sum += textureSample(src_texture, src_sampler, clamp(uv + hp, vec2<f32>(0.0), vec2<f32>(1.0)));
        sum += textureSample(src_texture, src_sampler, clamp(uv + vec2<f32>(hp.x, -hp.y), vec2<f32>(0.0), vec2<f32>(1.0)));
        sum += textureSample(src_texture, src_sampler, clamp(uv + vec2<f32>(-hp.x, hp.y), vec2<f32>(0.0), vec2<f32>(1.0)));
        return vec4<f32>((sum / DOWNSAMPLE_NORM).rgb, 1.0);
    }

    var sum = textureSample(src_texture, src_sampler, clamp(uv + vec2<f32>(-hp.x * 2.0, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)));
    sum += textureSample(src_texture, src_sampler, clamp(uv + vec2<f32>(-hp.x, hp.y), vec2<f32>(0.0), vec2<f32>(1.0))) * 2.0;
    sum += textureSample(src_texture, src_sampler, clamp(uv + vec2<f32>(0.0, hp.y * 2.0), vec2<f32>(0.0), vec2<f32>(1.0)));
    sum += textureSample(src_texture, src_sampler, clamp(uv + vec2<f32>(hp.x, hp.y), vec2<f32>(0.0), vec2<f32>(1.0))) * 2.0;
    sum += textureSample(src_texture, src_sampler, clamp(uv + vec2<f32>(hp.x * 2.0, 0.0), vec2<f32>(0.0), vec2<f32>(1.0)));
    sum += textureSample(src_texture, src_sampler, clamp(uv + vec2<f32>(hp.x, -hp.y), vec2<f32>(0.0), vec2<f32>(1.0))) * 2.0;
    sum += textureSample(src_texture, src_sampler, clamp(uv + vec2<f32>(0.0, -hp.y * 2.0), vec2<f32>(0.0), vec2<f32>(1.0)));
    sum += textureSample(src_texture, src_sampler, clamp(uv + vec2<f32>(-hp.x, -hp.y), vec2<f32>(0.0), vec2<f32>(1.0))) * 2.0;
    return vec4<f32>((sum / UPSAMPLE_NORM).rgb, 1.0);
}
