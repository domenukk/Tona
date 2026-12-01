pub use audio_engine::modules::flanger::{FlangerNode, FlangerState};

const ICON_SVG_PATH: &str = "M3 15 Q7 6 12 12 T21 9 M3 18 Q7 9 12 15 T21 12";

crate::define_simple_module!(
    FlangerModule,
    FlangerNode,
    FlangerState,
    "Flanger",
    "Modulation",
    FlangerNode::NODE_DOC,
    ICON_SVG_PATH,
);
