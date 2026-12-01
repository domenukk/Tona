pub use audio_engine::modules::spectral_demask::{SpectralDemaskNode, SpectralDemaskState};

const ICON_SVG_PATH: &str = "M3 16 Q8 5 13 16 M11 16 Q16 5 21 16 M3 16 H21";

crate::define_simple_module!(
    SpectralDemaskModule,
    SpectralDemaskNode,
    SpectralDemaskState,
    "Spectral Demask",
    "Dynamics",
    SpectralDemaskNode::NODE_DOC,
    ICON_SVG_PATH,
);
