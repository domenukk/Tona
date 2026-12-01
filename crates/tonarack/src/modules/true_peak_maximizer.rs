pub use audio_engine::modules::true_peak_maximizer::{
    TruePeakMaximizerNode, TruePeakMaximizerState,
};

const ICON_SVG_PATH: &str = "M3 6 H21 M4 19 L12 8 L20 19 M12 4 L14 6 L12 8 L10 6 Z";

crate::define_simple_module!(
    TruePeakMaximizerModule,
    TruePeakMaximizerNode,
    TruePeakMaximizerState,
    "True Peak Maximizer",
    "Dynamics",
    TruePeakMaximizerNode::NODE_DOC,
    ICON_SVG_PATH,
);
