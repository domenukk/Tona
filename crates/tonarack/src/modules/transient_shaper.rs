pub use audio_engine::modules::transient_shaper::{TransientShaperNode, TransientShaperState};

const ICON_SVG_PATH: &str = "M3 17 L7 5 L11 14 Q15 14 21 17 M7 5 H12";

crate::define_simple_module!(
    TransientShaperModule,
    TransientShaperNode,
    TransientShaperState,
    "Transient Shaper",
    "Dynamics",
    TransientShaperNode::NODE_DOC,
    ICON_SVG_PATH,
);
