pub use audio_engine::modules::noise::{NoiseNode, NoiseState};

const ICON_SVG_PATH: &str = "M2.5 12 L5 6 L7.5 17 L10 5 L12.5 18 L15 7 L17.5 16 L20 9 L21.5 12";

crate::define_simple_module!(
    NoiseModule,
    NoiseNode,
    NoiseState,
    "Noise",
    "Source",
    NoiseNode::NODE_DOC,
    ICON_SVG_PATH,
);
