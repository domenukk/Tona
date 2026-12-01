pub use audio_engine::modules::linear_phase_eq::{LinearPhaseEqNode, LinearPhaseEqState};

const ICON_SVG_PATH: &str =
    "M2.5 14 Q5 11.5 7 14 Q9.5 16.5 11 10 L12 5 L13 10 Q14.5 16.5 17 14 Q19 11.5 21.5 14";

crate::define_simple_module!(
    LinearPhaseEqModule,
    LinearPhaseEqNode,
    LinearPhaseEqState,
    "LinearPhaseEq",
    "EQ",
    LinearPhaseEqNode::NODE_DOC,
    ICON_SVG_PATH,
);
