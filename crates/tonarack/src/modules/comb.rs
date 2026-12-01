pub use audio_engine::modules::comb::{CombNode, CombState};

const ICON_SVG_PATH: &str = "M3 18 V6 H6.5 V18 H10 V6 H13.5 V18 H17 V6 H20.5 V18";

crate::define_simple_module!(
    CombModule,
    CombNode,
    CombState,
    "Comb",
    "Filters",
    CombNode::NODE_DOC,
    ICON_SVG_PATH,
);
