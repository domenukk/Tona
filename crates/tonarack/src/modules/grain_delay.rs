pub use audio_engine::modules::grain_delay::{GrainDelayNode, GrainDelayState};

const ICON_SVG_PATH: &str =
    "M4 17 V8 M9 17 V11 M14 17 V13.5 M18.5 17 V15.5 M9 6.5 h0.01 M13.5 8.5 h0.01 M17.5 10.5 h0.01";

crate::define_simple_module!(
    GrainDelayModule,
    GrainDelayNode,
    GrainDelayState,
    "Grain Delay",
    "Effect",
    GrainDelayNode::NODE_DOC,
    ICON_SVG_PATH,
);
