pub use audio_engine::modules::spring_reverb::{SpringReverbNode, SpringReverbState};

const ICON_SVG_PATH: &str = "M4 12 C5.5 6 7.5 6 8.5 12 C9.5 18 11.5 18 12.5 12 C13.5 6 15.5 6 16.5 12 C17.5 18 19.5 18 20.5 12 M2.5 12 H4 M20.5 12 H22";

crate::define_simple_module!(
    SpringReverbModule,
    SpringReverbNode,
    SpringReverbState,
    "SpringReverb",
    "Effect",
    SpringReverbNode::NODE_DOC,
    ICON_SVG_PATH,
);
