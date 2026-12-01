pub use audio_engine::modules::howler::{HowlerNode, HowlerState};

const ICON_SVG_PATH: &str = "M3 16 Q7 6 11 14 Q14 19 16.5 9 Q18.5 4.5 21 11";

crate::define_simple_module!(
    HowlerModule,
    HowlerNode,
    HowlerState,
    "Howler",
    "Source",
    HowlerNode::NODE_DOC,
    ICON_SVG_PATH,
);
