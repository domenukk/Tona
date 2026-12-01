pub use audio_engine::modules::distortion::{DistortionNode, DistortionState};

const ICON_SVG_PATH: &str = "M3 12 L6 6 H10 L14 18 H18 L21 12";

crate::define_simple_module!(
    DistortionModule,
    DistortionNode,
    DistortionState,
    "Distortion",
    "Effect",
    DistortionNode::NODE_DOC,
    ICON_SVG_PATH,
);
