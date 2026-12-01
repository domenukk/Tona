pub use audio_engine::modules::auto_pan::{AutoPanNode, AutoPanState};

const ICON_SVG_PATH: &str =
    "M3.5 12 H20.5 M6.5 9 L3.5 12 L6.5 15 M17.5 9 L20.5 12 L17.5 15 M12 7 A5 5 0 0 1 12 17";

crate::define_simple_module!(
    AutoPanModule,
    AutoPanNode,
    AutoPanState,
    "Auto-Pan",
    "Effects",
    AutoPanNode::NODE_DOC,
    ICON_SVG_PATH,
);
