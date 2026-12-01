/*! ---
name: user_scene_hooks
description: "Default user-codable Tona 2D pixel shader and 3D SDF raymarching hook functions, overridden at runtime via Template::include(\"user_scene_hooks\", ...)."
--- */

fn vs_eval_user_sdf(_vs_pos_in: vec3<f32>, _vs_t_in: f32) -> vec4<f32> {
    return vec4<f32>(100.0, 0.0, 0.0, 0.0);
}

fn vs_eval_user_shader(vs_p_in: vec2<f32>, vs_t_in: f32) -> vec3<f32> {
    return vs_default_sdf_skybox(vs_p_in, vs_t_in);
}
