pub use audio_engine::modules::shimmer::{ShimmerNode, ShimmerState};

const ICON_SVG_PATH: &str = "M4 18 A5 5 0 0 1 9 13 M4 18 A9 9 0 0 1 13 9 M17 4 V10 M14 7 H20";

crate::define_simple_module!(
    ShimmerModule,
    ShimmerNode,
    ShimmerState,
    "Shimmer",
    "Effect",
    ShimmerNode::NODE_DOC,
    ICON_SVG_PATH,
);
