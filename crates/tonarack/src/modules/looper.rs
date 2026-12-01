pub use audio_engine::modules::looper::{LooperNode, LooperState};

const ICON_SVG_PATH: &str =
    "M6 10 A6 6 0 0 1 18 10 M16 8 L18 10 L20 8 M18 14 A6 6 0 0 1 6 14 M4 16 L6 14 L8 16";

crate::define_simple_module!(
    LooperModule,
    LooperNode,
    LooperState,
    "Looper",
    "Effects",
    LooperNode::NODE_DOC,
    ICON_SVG_PATH,
);
