/*! ---
name: ign_noise
description: Shared stationary Interleaved Gradient Noise (Jimenez 2014) anti-banding dither
--- */
fn ign_noise(pixel_xy: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel_xy, vec2<f32>(0.06711056, 0.00583715))));
}
