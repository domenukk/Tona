pub use audio_engine::modules::chorus::{ChorusNode, ChorusState};

const ICON_SVG_PATH: &str =
    "M3 10 C6 5 9 5 12 10 C15 15 18 15 21 10 M3 15 C6 10 9 10 12 15 C15 20 18 20 21 15";

crate::define_simple_module!(
    ChorusModule,
    ChorusNode,
    ChorusState,
    "Chorus",
    "Modulation",
    ChorusNode::NODE_DOC,
    ICON_SVG_PATH,
);
