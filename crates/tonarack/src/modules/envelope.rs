pub use audio_engine::modules::envelope::{EnvelopeNode, EnvelopeState};

const ICON_SVG_PATH: &str = "M3 18 L7.5 6 L11.5 12 H16.5 L21 18";

crate::define_simple_module!(
    EnvelopeModule,
    EnvelopeNode,
    EnvelopeState,
    "Envelope",
    "Modulation",
    EnvelopeNode::NODE_DOC,
    ICON_SVG_PATH,
);
