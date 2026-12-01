pub use audio_engine::modules::de_esser::{DeEsserNode, DeEsserState};

const ICON_SVG_PATH: &str =
    "M3 10 H12 Q15 10 16.5 17 Q18 10 21 10 M6 6.5 C8.5 6.5 8.5 9 6 9 C3.5 9 3.5 11.5 6 11.5";

crate::define_simple_module!(
    DeEsserModule,
    DeEsserNode,
    DeEsserState,
    "De-esser",
    "Dynamics",
    DeEsserNode::NODE_DOC,
    ICON_SVG_PATH,
);
