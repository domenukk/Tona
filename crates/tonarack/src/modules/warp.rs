pub use audio_engine::modules::warp::{WarpNode, WarpState};

const ICON_SVG_PATH: &str =
    "M4 5 Q12 9 20 5 M4 12 Q12 16 20 12 M4 19 Q12 15 20 19 M6 4 Q10 12 6 20 M18 4 Q14 12 18 20";

crate::define_simple_module!(
    WarpModule,
    WarpNode,
    WarpState,
    "Warp",
    "Instruments",
    WarpNode::NODE_DOC,
    ICON_SVG_PATH,
);
