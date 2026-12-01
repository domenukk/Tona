pub use audio_engine::modules::reverb::{ReverbNode, ReverbState};

const ICON_SVG_PATH: &str =
    "M5 17 A4 4 0 0 1 9 13 M5 17 A8 8 0 0 1 13 9 M5 17 A12 12 0 0 1 17 5 M5 17 h0.01";

crate::define_simple_module!(
    ReverbModule,
    ReverbNode,
    ReverbState,
    "Reverb",
    "Effect",
    ReverbNode::NODE_DOC,
    ICON_SVG_PATH,
);
