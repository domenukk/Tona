pub use audio_engine::modules::multiband_compressor::{
    MultibandCompressorNode, MultibandCompressorState,
};

const ICON_SVG_PATH: &str = "M3 19 H21 M4 19 L7 12 L9 10 M10 19 L13 10 L15 8 M16 19 L19 13 L21 11";

crate::define_simple_module!(
    MultibandCompressorModule,
    MultibandCompressorNode,
    MultibandCompressorState,
    "Multiband Compressor",
    "Dynamics",
    MultibandCompressorNode::NODE_DOC,
    ICON_SVG_PATH,
);
