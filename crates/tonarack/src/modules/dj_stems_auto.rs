pub use audio_engine::modules::dj_stems_auto::{DjStemsAutoNode, DjStemsAutoState};

const ICON_SVG_PATH: &str = "M3 8 H10 Q13 8 15 16 Q17 8 21 8 M4 17 H20 M12 12 V17";

crate::define_simple_module!(
    DjStemsAutoModule,
    DjStemsAutoNode,
    DjStemsAutoState,
    "DJ Stems Auto Duck",
    "Dynamics",
    DjStemsAutoNode::NODE_DOC,
    ICON_SVG_PATH,
);
