pub use audio_engine::modules::dj_remix_deck::{DjRemixDeckNode, DjRemixDeckState};

const ICON_SVG_PATH: &str = "M4 4 H9 V9 H4 Z M15 4 H20 V9 H15 Z M10.5 10.5 H13.5 V13.5 H10.5 Z M4 15 H9 V20 H4 Z M15 15 H20 V20 H15 Z";

crate::define_simple_module!(
    DjRemixDeckModule,
    DjRemixDeckNode,
    DjRemixDeckState,
    "DJ Remix Deck",
    "Generators",
    DjRemixDeckNode::NODE_DOC,
    ICON_SVG_PATH,
);
