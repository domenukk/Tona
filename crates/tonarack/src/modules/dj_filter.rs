pub use audio_engine::modules::dj_filter::{DjFilterNode, DjFilterState};

const ICON_SVG_PATH: &str = "M3 16 L8.5 8 H15.5 L21 16 M12 4.5 V19.5";

crate::define_simple_module!(
    DjFilterModule,
    DjFilterNode,
    DjFilterState,
    "DJ Filter",
    "Filters",
    DjFilterNode::NODE_DOC,
    ICON_SVG_PATH,
);
