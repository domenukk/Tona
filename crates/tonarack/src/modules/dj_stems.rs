pub use audio_engine::modules::dj_stems::{DjStemsNode, DjStemsState};

const ICON_SVG_PATH: &str =
    "M3 12 H8 M8 12 L15 5 H21 M8 12 L15 9.5 H21 M8 12 L15 14.5 H21 M8 12 L15 19 H21";

crate::define_simple_module!(
    DjStemsModule,
    DjStemsNode,
    DjStemsState,
    "DJ Stems",
    "Effects",
    DjStemsNode::NODE_DOC,
    ICON_SVG_PATH,
);
