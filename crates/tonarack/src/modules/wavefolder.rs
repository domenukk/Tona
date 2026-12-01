pub use audio_engine::modules::wavefolder::{WavefolderNode, WavefolderState};

const ICON_SVG_PATH: &str = "M3 12 L5.5 6 L8 15 L10.5 6 L13.5 18 L16 9 L18.5 18 L21 12";

crate::define_simple_module!(
    WavefolderModule,
    WavefolderNode,
    WavefolderState,
    "Wavefolder",
    "Distortion",
    WavefolderNode::NODE_DOC,
    ICON_SVG_PATH,
);
