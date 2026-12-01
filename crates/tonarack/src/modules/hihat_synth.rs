pub use audio_engine::modules::drum_circuits::hihat_synth::{
    HIHAT_SCHMITT_FREQS, HiHatSynthNode, HiHatSynthState,
};

const ICON_SVG_PATH: &str = "M4 9.5 L12 6.5 L20 9.5 M4 13 L12 16 L20 13 M12 4 V20";

crate::define_simple_module!(
    HiHatSynthModule,
    HiHatSynthNode,
    HiHatSynthState,
    "Hi-Hat Synth",
    "Drum",
    HiHatSynthNode::NODE_DOC,
    ICON_SVG_PATH,
);
