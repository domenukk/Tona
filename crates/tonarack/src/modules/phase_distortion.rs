pub use audio_engine::modules::phase_distortion::{
    CZ_WAVE_DOUBLE_SINE, CZ_WAVE_PULSE, CZ_WAVE_RESO_SAW, CZ_WAVE_RESO_TRAPEZOID,
    CZ_WAVE_RESO_TRIANGLE, CZ_WAVE_SAW, CZ_WAVE_SAW_PULSE, CZ_WAVE_SQUARE, PhaseDistortionNode,
    PhaseDistortionState,
};

const ICON_SVG_PATH: &str = "M3 12 L6.5 5.5 L12 12 L17.5 18.5 L21 12 M3 12 H21";

crate::define_simple_module!(
    PhaseDistortionModule,
    PhaseDistortionNode,
    PhaseDistortionState,
    "Phase Distortion",
    "Synth",
    PhaseDistortionNode::NODE_DOC,
    ICON_SVG_PATH,
);
