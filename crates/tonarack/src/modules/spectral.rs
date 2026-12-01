pub use audio_engine::modules::spectral::{SpectralNode, SpectralState};

const ICON_SVG_PATH: &str = "M4 19 V11 M7.2 19 V7 M10.4 19 V5 M13.6 19 V9 M16.8 19 V6 M20 19 V13";

crate::define_simple_module!(
    SpectralModule,
    SpectralNode,
    SpectralState,
    "Spectral",
    "Effect",
    "FFT-based effects like freeze and blur.",
    ICON_SVG_PATH,
);
