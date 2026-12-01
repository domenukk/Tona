pub use audio_engine::modules::noise_gate::{NoiseGateNode, NoiseGateState};

const ICON_SVG_PATH: &str = "M3 17 H9 V7 H21 M3 13 H21";

crate::define_simple_module!(
    NoiseGateModule,
    NoiseGateNode,
    NoiseGateState,
    "Noise Gate",
    "Dynamics",
    NoiseGateNode::NODE_DOC,
    ICON_SVG_PATH,
);
