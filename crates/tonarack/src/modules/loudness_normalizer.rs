pub use audio_engine::modules::loudness_normalizer::{
    LoudnessNormalizerNode, LoudnessNormalizerState,
};

const ICON_SVG_PATH: &str = "M3 10 H21 M5 19 V12 M9 19 V10 M13 19 V10 M17 19 V13 M20 19 V10";

crate::define_simple_module!(
    LoudnessNormalizerModule,
    LoudnessNormalizerNode,
    LoudnessNormalizerState,
    "Loudness Normalizer",
    "Dynamics",
    LoudnessNormalizerNode::NODE_DOC,
    ICON_SVG_PATH,
);
