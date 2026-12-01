pub use audio_engine::modules::ring_modulator::{RingModulatorNode, RingModulatorState};

const ICON_SVG_PATH: &str =
    "M7.5 5 A7 7 0 1 0 7.5 19 A7 7 0 1 0 7.5 5 M16.5 5 A7 7 0 1 0 16.5 19 A7 7 0 1 0 16.5 5";

crate::define_simple_module!(
    RingModulatorModule,
    RingModulatorNode,
    RingModulatorState,
    "Ring Modulator",
    "Modulation",
    RingModulatorNode::NODE_DOC,
    ICON_SVG_PATH,
);
