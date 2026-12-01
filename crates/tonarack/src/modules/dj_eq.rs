pub use audio_engine::modules::dj_eq::{DjEqNode, DjEqState};

const ICON_SVG_PATH: &str = "M5.5 4.5 V19.5 M3.5 8.5 H7.5 M12 4.5 V19.5 M10 14.5 H14 M18.5 4.5 V19.5 M16.5 10.5 H20.5 M3 19.5 H21";

crate::define_simple_module!(
    DjEqModule,
    DjEqNode,
    DjEqState,
    "DJ Isolator EQ",
    "EQ",
    DjEqNode::NODE_DOC,
    ICON_SVG_PATH,
);
