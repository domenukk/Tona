pub use audio_engine::modules::mid_side::{MidSideNode, MidSideState};

const ICON_SVG_PATH: &str = "M12 4 V20 M9.5 6.5 L12 4 L14.5 6.5 M4 12 H20 M6.5 9.5 L4 12 L6.5 14.5 M17.5 9.5 L20 12 L17.5 14.5";

crate::define_simple_module!(
    MidSideModule,
    MidSideNode,
    MidSideState,
    "Mid/Side",
    "Spatial",
    MidSideNode::NODE_DOC,
    ICON_SVG_PATH,
);
