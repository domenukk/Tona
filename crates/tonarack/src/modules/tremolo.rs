pub use audio_engine::modules::tremolo::{TremoloNode, TremoloState};

const ICON_SVG_PATH: &str = "M2.5 12 L4.5 10 L6.5 14 L9 6 L12 18 L15 6 L17.5 14 L19.5 10 L21.5 12";

crate::define_simple_module!(
    TremoloModule,
    TremoloNode,
    TremoloState,
    "Tremolo",
    "Effects",
    TremoloNode::NODE_DOC,
    ICON_SVG_PATH,
);
