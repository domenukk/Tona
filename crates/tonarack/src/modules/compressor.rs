pub use audio_engine::modules::compressor::{CompressorNode, CompressorState};

const ICON_SVG_PATH: &str = "M4 20 V4 M4 20 H20 M4 20 L11 11 L20 7.5";

crate::define_simple_module!(
    CompressorModule,
    CompressorNode,
    CompressorState,
    "Compressor",
    "Dynamics",
    CompressorNode::NODE_DOC,
    ICON_SVG_PATH,
);
