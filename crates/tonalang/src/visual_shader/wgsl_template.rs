//! `wgsl-tmpl` assembly and validation for `Tona` custom visual shaders (`#custom`).
//!
//! `crates/tona-video/shaders/custom_user_scene.tmpl.wgsl` is the Single Source of Truth kernel.
//! The transpiled user functions are spliced in as the `include/user_scene_hooks.tmpl.wgsl`
//! fragment; both the fragment and the kernel are validated with [`wgsl_tmpl::validate_source`].

use alloc::{format, string::String};

use wgsl_tmpl::{KnownFragments, Template, validate_source};

use super::{CustomStages, ShaderRole};

/// Embedded Single Source of Truth `.tmpl.wgsl` kernel.
pub const CUSTOM_USER_SCENE_TMPL_SOURCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/shaders/custom_user_scene.tmpl.wgsl"
));

/// Embedded shared `GpuVisualUniforms` / `GpuStemFeatures` fragment included by `custom_user_scene`.
pub const VISUAL_UNIFORMS_TMPL_SOURCE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/shaders/include/visual_uniforms.tmpl.wgsl"
));

pub(super) const VISUAL_UNIFORMS_FRAGMENT_NAME: &str = "visual_uniforms";
const VISUAL_UNIFORMS_VALIDATE_PATH: &str = "include/visual_uniforms.tmpl.wgsl";
const USER_SCENE_HOOKS_FRAGMENT_NAME: &str = "user_scene_hooks";
const USER_SCENE_HOOKS_VALIDATE_PATH: &str = "include/user_scene_hooks.tmpl.wgsl";
const CUSTOM_USER_SCENE_VALIDATE_PATH: &str = "custom_user_scene.tmpl.wgsl";
const WORKGROUP_SIZE_X_PARAM: &str = "WORKGROUP_SIZE_X";
const WORKGROUP_SIZE_Y_PARAM: &str = "WORKGROUP_SIZE_Y";
const HAS_CUSTOM_2D_PARAM: &str = "HAS_CUSTOM_2D";
const HAS_CUSTOM_SDF_PARAM: &str = "HAS_CUSTOM_SDF";
const DEFAULT_WORKGROUP_SIZE_X: u32 = 16;
const DEFAULT_WORKGROUP_SIZE_Y: u32 = 16;

/// Stub `sdf:` hook used when only `shader:` is given (never hit: `HAS_CUSTOM_SDF = false`).
const EMPTY_SDF_HOOK: &str = "fn vs_eval_user_sdf(_vs_pos_in: vec3<f32>, _vs_t_in: f32) -> vec4<f32> {\n    return vec4<f32>(VS_SDF_MISS_DISTANCE, -1.0, 0.0, 0.0);\n}\n";
/// Default `shader:` hook used when only `sdf:` is given: the built-in nebula skybox.
const DEFAULT_PIXEL_HOOK: &str = "fn vs_eval_user_shader(vs_p_in: vec2<f32>, vs_t_in: f32) -> vec3<f32> {\n    return vs_default_sdf_skybox(vs_p_in, vs_t_in);\n}\n";

/// Default quarter-note beats per bar when no explicit `meter:` setting is active (`4/4`).
pub(super) const DEFAULT_SHADER_BEATS_PER_BAR: f64 = 4.0;
const MIN_SHADER_BEATS_PER_BAR: f64 = 0.25;

/// Transpiled WGSL pieces of the user hooks fragment.
pub(super) struct UserHookSources {
    /// User helper functions, in dependency order.
    pub(super) helpers: String,
    /// `vs_eval_user_sdf` if `sdf:` was supplied.
    pub(super) sdf_fn: Option<String>,
    /// `vs_eval_user_shader` if `shader:` was supplied.
    pub(super) shader_fn: Option<String>,
    /// Active time-signature length in quarter-note beats per bar for the `bar` binding.
    pub(super) beats_per_bar: f64,
}

impl UserHookSources {
    /// Stages implemented by these sources.
    pub(super) const fn stages(&self) -> CustomStages {
        CustomStages {
            pixel_2d: self.shader_fn.is_some(),
            sdf_3d: self.sdf_fn.is_some(),
        }
    }

    fn hook_or_default(&self, role: ShaderRole) -> &str {
        match role {
            ShaderRole::Pixel2d => self.shader_fn.as_deref().unwrap_or(DEFAULT_PIXEL_HOOK),
            ShaderRole::Sdf3d => self.sdf_fn.as_deref().unwrap_or(EMPTY_SDF_HOOK),
        }
    }
}

fn format_wgsl_f32_literal(value: f64) -> String {
    let clamped = if value.is_finite() && value >= MIN_SHADER_BEATS_PER_BAR {
        value
    } else {
        DEFAULT_SHADER_BEATS_PER_BAR
    };
    let rendered = format!("{clamped}");
    if rendered.contains('.') || rendered.contains('e') || rendered.contains('E') {
        rendered
    } else {
        format!("{rendered}.0")
    }
}

/// Builds and validates the `include/user_scene_hooks.tmpl.wgsl` fragment.
pub(super) fn build_user_scene_hooks_fragment(sources: &UserHookSources) -> Result<String, String> {
    let helpers = &sources.helpers;
    let sdf_fn = sources.hook_or_default(ShaderRole::Sdf3d);
    let shader_fn = sources.hook_or_default(ShaderRole::Pixel2d);
    let bpb_lit = format_wgsl_f32_literal(sources.beats_per_bar);
    let fragment = format!(
        r#"/*! ---
name: {USER_SCENE_HOOKS_FRAGMENT_NAME}
description: "Transpiled Tona user 2D pixel shader and 3D SDF raymarching evaluation hooks."
--- */

const VS_BEATS_PER_BAR: f32 = {bpb_lit};

{helpers}
{sdf_fn}
{shader_fn}
"#
    );
    validate_source(
        USER_SCENE_HOOKS_VALIDATE_PATH,
        &fragment,
        &KnownFragments::new(),
    )
    .map_err(|err| format!("wgsl-tmpl fragment validation failed: {err}"))?;
    Ok(fragment)
}

/// Builds the validated `custom_user_scene.tmpl.wgsl` [`Template`] with a validated user hooks
/// fragment spliced in and the stage specialization parameters set.
pub(super) fn build_custom_scene_template(
    hooks_fragment: String,
    stages: CustomStages,
) -> Result<Template, String> {
    let known = KnownFragments::parse([
        (VISUAL_UNIFORMS_VALIDATE_PATH, VISUAL_UNIFORMS_TMPL_SOURCE),
        (USER_SCENE_HOOKS_VALIDATE_PATH, hooks_fragment.as_str()),
    ])
    .map_err(|err| format!("wgsl-tmpl fragment header parse failed: {err}"))?;
    validate_source(
        CUSTOM_USER_SCENE_VALIDATE_PATH,
        CUSTOM_USER_SCENE_TMPL_SOURCE,
        &known,
    )
    .map_err(|err| format!("wgsl-tmpl kernel validation failed: {err}"))?;
    Ok(Template::new(CUSTOM_USER_SCENE_TMPL_SOURCE)
        .include(VISUAL_UNIFORMS_FRAGMENT_NAME, VISUAL_UNIFORMS_TMPL_SOURCE)
        .include(USER_SCENE_HOOKS_FRAGMENT_NAME, hooks_fragment)
        .define_u32(WORKGROUP_SIZE_X_PARAM, DEFAULT_WORKGROUP_SIZE_X)
        .define_u32(WORKGROUP_SIZE_Y_PARAM, DEFAULT_WORKGROUP_SIZE_Y)
        .define_bool(HAS_CUSTOM_2D_PARAM, stages.pixel_2d)
        .define_bool(HAS_CUSTOM_SDF_PARAM, stages.sdf_3d))
}
