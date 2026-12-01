pub use audio_engine::modules::multiband_transient::{
    MultibandTransientNode, MultibandTransientState,
};

const ICON_SVG_PATH: &str = "M5 18 L6.5 6 L9 18 M11 18 L12.5 5 L15 18 M17 18 L18.5 8 L21 18";

crate::define_simple_module!(
    MultibandTransientModule,
    MultibandTransientNode,
    MultibandTransientState,
    "Multiband Transient",
    "Dynamics",
    MultibandTransientNode::NODE_DOC,
    ICON_SVG_PATH,
);
