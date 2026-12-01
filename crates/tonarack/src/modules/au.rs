pub use audio_engine::modules::au::{AuNode, AuState};

const ICON_SVG_PATH: &str =
    "M4 6 H20 V18 H4 Z M7 15 L9 9 L11 15 M7.8 13 H10.2 M13.5 9 V13.5 A2 2 0 0 0 17.5 13.5 V9";

crate::define_simple_module!(
    AuModule,
    AuNode,
    AuState,
    "AudioUnit",
    "Plugins",
    AuNode::NODE_DOC,
    ICON_SVG_PATH,
);
