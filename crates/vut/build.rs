//! Build-time validation, layout reflection, and precompilation for all VUT `.tmpl.wesl` shaders.

use wgsl_tmpl::build_support::{EmbedConfig, PrecompiledPointsMode, embed_shader_dir_with_config};

fn main() {
    let config = EmbedConfig::with_precompiled_points(PrecompiledPointsMode::Always);
    if let Err(err) = embed_shader_dir_with_config("shaders", "vut_shaders", config) {
        panic!("failed to validate and embed vut `.tmpl.wesl` shaders: {err}");
    }
}
