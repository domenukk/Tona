pub use audio_engine::modules::dj_deck::{DjDeckNode, DjDeckState};

const ICON_SVG_PATH: &str = "M11 4 A7.5 7.5 0 1 0 11 19 A7.5 7.5 0 1 0 11 4 M11 9.5 A2 2 0 1 0 11 13.5 A2 2 0 1 0 11 9.5 M19.5 5 V15 L16 17";

crate::define_simple_module!(
    DjDeckModule,
    DjDeckNode,
    DjDeckState,
    "DJ Deck",
    "Generators",
    DjDeckNode::NODE_DOC,
    ICON_SVG_PATH,
);
