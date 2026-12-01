pub use audio_engine::modules::subharmonic::{
    SUB_WAVE_SAW, SUB_WAVE_SINE, SUB_WAVE_SQUARE, SUB_WAVE_TRIANGLE, SubharmonicNode,
    SubharmonicState,
};

const ICON_SVG_PATH: &str = "M3 10 C6 5 9 5 12 10 C15 15 18 15 21 10 M3 18 H12 V14 H21 V18";

crate::define_simple_module!(
    SubharmonicModule,
    SubharmonicNode,
    SubharmonicState,
    "Subharmonic",
    "Synth",
    SubharmonicNode::NODE_DOC,
    ICON_SVG_PATH,
);
