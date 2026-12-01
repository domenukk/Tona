pub use audio_engine::modules::bitcrusher::{BitcrusherNode, BitcrusherState};

const ICON_SVG_PATH: &str = "M3 16 H6 V12 H9 V7 H12 V12 H15 V17 H18 V12 H21";

crate::define_simple_module!(
    BitcrusherModule,
    BitcrusherNode,
    BitcrusherState,
    "Bitcrusher",
    "Distortion",
    BitcrusherNode::NODE_DOC,
    ICON_SVG_PATH,
);
