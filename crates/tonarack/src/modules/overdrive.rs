pub use audio_engine::modules::overdrive::{OverdriveNode, OverdriveState};

const ICON_SVG_PATH: &str = "M3 17 Q7 17 10 12 Q13 7 21 7 M3 12 H21";

crate::define_simple_module!(
    OverdriveModule,
    OverdriveNode,
    OverdriveState,
    "Overdrive",
    "Distortion",
    OverdriveNode::NODE_DOC,
    ICON_SVG_PATH,
);
