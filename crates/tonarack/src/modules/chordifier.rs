pub use audio_engine::modules::chordifier::{ChordifierNode, ChordifierState};

const ICON_SVG_PATH: &str = "M6 17 A2.2 1.8 0 1 0 10.4 17 A2.2 1.8 0 1 0 6 17 M6 12 A2.2 1.8 0 1 0 10.4 12 A2.2 1.8 0 1 0 6 12 M6 7 A2.2 1.8 0 1 0 10.4 7 A2.2 1.8 0 1 0 6 7 M10.4 7 V17 M15.5 5 V19 M18.5 7 V17";

crate::define_simple_module!(
    ChordifierModule,
    ChordifierNode,
    ChordifierState,
    "Chordifier",
    "Logic",
    ChordifierNode::NODE_DOC,
    ICON_SVG_PATH,
);
