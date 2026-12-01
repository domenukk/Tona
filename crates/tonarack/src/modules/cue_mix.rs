pub use audio_engine::modules::cue_mix::{CueMixNode, CueMixState};

const ICON_SVG_PATH: &str = "M5 14 A7 7 0 0 1 19 14 M4 13 H7 V19 H4 Z M17 13 H20 V19 H17 Z";

crate::define_simple_module!(
    CueMixModule,
    CueMixNode,
    CueMixState,
    "Cue Mix",
    "Utility",
    CueMixNode::NODE_DOC,
    ICON_SVG_PATH,
);
