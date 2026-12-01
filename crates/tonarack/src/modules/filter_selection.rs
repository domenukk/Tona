pub use audio_engine::modules::filter_selection::{
    FilterSelectionNode, FilterSelectionState, SelectedFilterType,
};

const ICON_SVG_PATH: &str = "M3 8 H10 L17 18 M21 8 H14 L7 18";

crate::define_simple_module!(
    FilterSelectionModule,
    FilterSelectionNode,
    FilterSelectionState,
    "Filter",
    "Filter",
    FilterSelectionNode::NODE_DOC,
    ICON_SVG_PATH,
);
