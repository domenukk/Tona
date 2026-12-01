/*! ---
name: visual_uniforms
description: "Shared GpuStemFeatures and GpuVisualUniforms uniform buffer layout matching tona_video::GpuVisualUniforms."
--- */

struct GpuStemFeatures {
    rms: f32,
    peak: f32,
    envelope: f32,
    spectral_flux: f32,
    spectral_centroid_norm: f32,
    sub_energy: f32,
    mid_energy: f32,
    high_energy: f32,
}

struct GpuVisualUniforms {
    time_seconds: f32,
    beat_position: f32,
    bpm: f32,
    frame_index: u32,
    resolution: vec2<u32>,
    fps: f32,
    palette_id: u32,
    master_rms: vec2<f32>,
    master_peak: vec2<f32>,
    stereo_correlation: f32,
    spectral_centroid_hz: f32,
    spectral_flux: f32,
    transient_gate: f32,
    shader_params: array<vec4<f32>, 5>,
    stems: array<GpuStemFeatures, 8>,
    spectrum_bins: array<vec4<f32>, 16>,
    scope_xy_packed: array<vec4<f32>, 128>,
}
