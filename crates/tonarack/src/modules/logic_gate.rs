pub use audio_engine::modules::logic_gate::{LogicGateNode, LogicGateState};

const ICON_SVG_PATH: &str = "M3 8 H7 M3 16 H7 M7 5 H12 A7 7 0 0 1 12 19 H7 Z M19 12 H21.5";

crate::define_simple_module!(
    LogicGateModule,
    LogicGateNode,
    LogicGateState,
    "Logic Gate",
    "Utility",
    LogicGateNode::NODE_DOC,
    ICON_SVG_PATH,
);
