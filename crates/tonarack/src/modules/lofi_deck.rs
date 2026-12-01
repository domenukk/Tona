pub use audio_engine::modules::lofi_deck::{LoFiDeckNode, LoFiDeckState};

const ICON_SVG_PATH: &str = "M4 6 H20 V18 H4 Z M9 10 A2 2 0 1 0 9 14 A2 2 0 1 0 9 10 M15 10 A2 2 0 1 0 15 14 A2 2 0 1 0 15 10 M7 18 L9 15 H15 L17 18";

crate::define_simple_module!(
    LoFiDeckModule,
    LoFiDeckNode,
    LoFiDeckState,
    "Lo-Fi Deck",
    "Effect",
    LoFiDeckNode::NODE_DOC,
    ICON_SVG_PATH,
);
