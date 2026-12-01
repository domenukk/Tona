//! GPU-accelerated audio-reactive video rendering and container export (`tona_video`).
//!
//! Consumes [`audio_engine::modules::VisualFrameUniforms`] snapshots from [`audio_engine::modules::VideoOutNode`],
//! executes a 4-stage `wgsl-tmpl` compute shader pipeline via [`gpu_compute`], and encodes
//! output frames into `.y4m` (`YUV420p`), `.gif`, `.png` image sequences, and `.mp4` containers.

#![recursion_limit = "256"]

pub mod export;
pub mod gif_encoder;
pub mod pipeline;
pub mod presets;

/// Embedded `wgsl-tmpl` compute shader modules compiled at build time by `build.rs`.
pub mod shader_embedded {
    include!(concat!(env!("OUT_DIR"), "/shader.rs"));
}

pub use export::{
    GifVideoWriter, Mp4VideoWriter, PngSequenceWriter, VideoExportFormat, VideoFileExporter,
    Y4mVideoWriter,
};
pub use gif_encoder::{Gif89aTimingSummary, inspect_gif89a_bytes, next_bresenham_gif_delay_cs};
pub use gpu_compute::BackendKind;
pub use pipeline::{
    GpuStemFeatures, GpuVideoRenderer, GpuVisualUniforms, RenderedVideoFrame, VideoError,
};
pub use presets::{
    VideoPreset, VideoRenderConfig, VisualColorTheme, VisualMirrorMode, VisualScopeMode,
    VisualSpectrumMode, VisualTransitionMode,
};
pub use shader_embedded::shader;
pub use wgsl_tmpl::TargetDialect;
