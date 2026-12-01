pub use audio_engine::modules::drum_circuits::snare_synth::{SnareSynthNode, SnareSynthState};

const ICON_SVG_PATH: &str =
    "M4 8 A8 2.5 0 1 0 20 8 A8 2.5 0 1 0 4 8 M4 8 V16 A8 2.5 0 0 0 20 16 V8 M8 14 L16 11";

crate::define_simple_module!(
    SnareSynthModule,
    SnareSynthNode,
    SnareSynthState,
    "Snare Synth",
    "Drum",
    SnareSynthNode::NODE_DOC,
    ICON_SVG_PATH,
);
