pub use audio_engine::modules::phaser::{PhaserNode, PhaserState};

const ICON_SVG_PATH: &str =
    "M4 12 A5.5 5.5 0 1 0 15 12 A5.5 5.5 0 1 0 4 12 M9 12 A5.5 5.5 0 1 0 20 12 A5.5 5.5 0 1 0 9 12";

crate::define_simple_module!(
    PhaserModule,
    PhaserNode,
    PhaserState,
    "Phaser",
    "Effect",
    PhaserNode::NODE_DOC,
    ICON_SVG_PATH,
);
