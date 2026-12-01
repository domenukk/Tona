pub use audio_engine::modules::vocoder::{VocoderNode, VocoderState};

const ICON_SVG_PATH: &str = "M4 6 H20 V18 H4 Z M8 6 V18 M12 6 V18 M16 6 V18 M4 10 H20 M4 14 H20";

crate::define_simple_module!(
    VocoderModule,
    VocoderNode,
    VocoderState,
    "Vocoder",
    "Effect",
    VocoderNode::NODE_DOC,
    ICON_SVG_PATH,
);
