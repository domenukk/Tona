pub use audio_engine::modules::codec_loss::{CodecLossNode, CodecLossState};

const ICON_SVG_PATH: &str =
    "M3 8 H8 V16 H3 Z M10 6 H14 V10 H10 Z M10 14 H14 V18 H10 Z M16 10 H21 V14 H16 Z";

crate::define_simple_module!(
    CodecLossModule,
    CodecLossNode,
    CodecLossState,
    "Codec Loss",
    "Effect",
    CodecLossNode::NODE_DOC,
    ICON_SVG_PATH,
);
