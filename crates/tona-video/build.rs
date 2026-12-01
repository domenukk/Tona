//! Build script for embedding and validating `.tmpl.wgsl` compute shaders.

fn main() {
    if let Err(err) = wgsl_tmpl::build_support::embed_shader_dir("shaders", "shader") {
        panic!("failed to embed tona_video shaders: {err}");
    }
}
