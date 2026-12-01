pub use audio_engine::modules::dynamic_eq::{DynamicEqNode, DynamicEqState};

const ICON_SVG_PATH: &str = "M3 14 Q12 4.5 21 14 M12 7.5 V19.5 M9.5 17 L12 19.5 L14.5 17";

crate::define_simple_module!(
    DynamicEqModule,
    DynamicEqNode,
    DynamicEqState,
    "DynamicEq",
    "EQ",
    DynamicEqNode::NODE_DOC,
    ICON_SVG_PATH,
);
