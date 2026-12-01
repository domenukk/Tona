pub use audio_engine::modules::envelope_follower::{EnvelopeFollowerNode, EnvelopeFollowerState};

const ICON_SVG_PATH: &str =
    "M3 17 Q7 6 12 11 T21 16 M6 17 V12.5 M10 17 V10 M14 17 V12.5 M18 17 V15";

crate::define_simple_module!(
    EnvelopeFollowerModule,
    EnvelopeFollowerNode,
    EnvelopeFollowerState,
    "Envelope Follower",
    "Modulation",
    EnvelopeFollowerNode::NODE_DOC,
    ICON_SVG_PATH,
);
