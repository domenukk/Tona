pub use audio_engine::modules::upward_compressor::{UpwardCompressorNode, UpwardCompressorState};

const ICON_SVG_PATH: &str =
    "M4 20 V4 M4 20 H20 M4 15 L12 11 L20 5 M8 17 V13 M6.5 14.5 L8 13 L9.5 14.5";

crate::define_simple_module!(
    UpwardCompressorModule,
    UpwardCompressorNode,
    UpwardCompressorState,
    "Upward Compressor",
    "Dynamics",
    UpwardCompressorNode::NODE_DOC,
    ICON_SVG_PATH,
);
