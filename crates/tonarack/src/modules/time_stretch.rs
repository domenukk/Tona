pub use audio_engine::modules::time_stretch::{TimeStretchNode, TimeStretchState};

const ICON_SVG_PATH: &str =
    "M3 12 Q6 6 9 12 T15 12 T21 12 M3 6 H7 M5 4 L3 6 L5 8 M21 6 H17 M19 4 L21 6 L19 8";

crate::define_simple_module!(
    TimeStretchModule,
    TimeStretchNode,
    TimeStretchState,
    "TimeStretch",
    "Effects",
    TimeStretchNode::NODE_DOC,
    ICON_SVG_PATH,
);
