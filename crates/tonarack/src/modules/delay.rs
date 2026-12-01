pub use audio_engine::modules::delay::{DelayNode, DelayState};

const ICON_SVG_PATH: &str = "M5 19 V5 M10 19 V8.5 M15 19 V12 M20 19 V15.5 M3 19 H21";

crate::define_simple_module!(
    DelayModule,
    DelayNode,
    DelayState,
    "Delay",
    "Effect",
    DelayNode::NODE_DOC,
    ICON_SVG_PATH,
);
