pub use audio_engine::modules::wfs::{WavefieldSynthesisNode, WavefieldSynthesisState};

const ICON_SVG_PATH: &str =
    "M4 6 V18 M8 7 A9 9 0 0 1 8 17 M12.5 5 A11 11 0 0 1 12.5 19 M17.5 3.5 A13 13 0 0 1 17.5 20.5";

crate::define_simple_module!(
    WavefieldSynthesisModule,
    WavefieldSynthesisNode,
    WavefieldSynthesisState,
    "Wavefield Synthesis",
    "Spatial",
    WavefieldSynthesisNode::NODE_DOC,
    ICON_SVG_PATH,
);
