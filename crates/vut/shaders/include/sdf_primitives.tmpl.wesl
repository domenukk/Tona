/*! ---
name: sdf_primitives
description: Shared analytical 2D rounded-box and zero-length-safe line segment SDF primitives
--- */
// Evaluates a per-corner rounded rectangle SDF in Bevy corner order `(x=TL, y=TR, z=BR, w=BL)`.
fn sd_rounded_box_4(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    let r_right = select(radii.y, radii.z, p.y > 0.0);
    let r_left = select(radii.x, radii.w, p.y > 0.0);
    let r = select(r_left, r_right, p.x > 0.0);
    let clamped_r = min(r, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2<f32>(clamped_r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - clamped_r;
}

// Evaluates exact Euclidean distance from `p` to line segment `[a, b]` (safe when `a == b`).
fn sd_segment_2d(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let pa = p - a;
    let ba = b - a;
    let denom = dot(ba, ba);
    let h = select(0.0, clamp(dot(pa, ba) / max(denom, 1e-12), 0.0, 1.0), denom > 1e-12);
    return length(pa - ba * h);
}
