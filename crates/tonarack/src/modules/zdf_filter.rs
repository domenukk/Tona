pub use audio_engine::modules::zdf_filter::{ZdfFilterNode, ZdfFilterState};

const ICON_SVG_PATH: &str = "M3 9.5 H10 Q13 9.5 14 6 Q15 9.5 18 17.5 M5.5 16.5 A3 3 0 1 1 11 16.5";

crate::define_simple_module!(
    ZdfFilterModule,
    ZdfFilterNode,
    ZdfFilterState,
    "Zdf Filter",
    "Filter",
    ZdfFilterNode::NODE_DOC,
    ICON_SVG_PATH,
);
