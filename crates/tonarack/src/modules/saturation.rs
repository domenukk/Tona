pub use audio_engine::modules::saturation::{SaturationNode, SaturationState};

const ICON_SVG_PATH: &str = "M3 18 C8 18 9 6 15 6 H21 M3 12 H21";

crate::define_simple_module!(
    SaturationModule,
    SaturationNode,
    SaturationState,
    "Saturation",
    "Distortion",
    SaturationNode::NODE_DOC,
    ICON_SVG_PATH,
);
