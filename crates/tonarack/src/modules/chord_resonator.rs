pub use audio_engine::modules::chord_resonator::{ChordResonatorNode, ChordResonatorState};

const ICON_SVG_PATH: &str =
    "M4 4.5 V19.5 M20 4.5 V19.5 M4 8 Q12 5 20 8 M4 12 Q12 9 20 12 M4 16 Q12 13 20 16";

crate::define_simple_module!(
    ChordResonatorModule,
    ChordResonatorNode,
    ChordResonatorState,
    "Chord Resonator",
    "Effect",
    ChordResonatorNode::NODE_DOC,
    ICON_SVG_PATH,
);
