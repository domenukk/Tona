pub use audio_engine::modules::ladder_filter::{LadderFilterNode, LadderFilterState};

const ICON_SVG_PATH: &str =
    "M3 8.5 H11 Q13.5 8.5 14 5.5 Q14.5 8.5 16 13 L19.5 19 M4 13.5 H10 M4 17 H10";

crate::define_simple_module!(
    LadderFilterModule,
    LadderFilterNode,
    LadderFilterState,
    "Ladder Filter",
    "Filter",
    LadderFilterNode::NODE_DOC,
    ICON_SVG_PATH,
);
