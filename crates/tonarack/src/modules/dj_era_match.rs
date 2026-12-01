pub use audio_engine::modules::dj_era_match::{DjEraMatchNode, DjEraMatchState};

const ICON_SVG_PATH: &str =
    "M4 12 A8 8 0 1 0 20 12 A8 8 0 1 0 4 12 M8 12 A4 4 0 0 1 16 12 M12 4 V8 M12 16 V20";

crate::define_simple_module!(
    DjEraMatchModule,
    DjEraMatchNode,
    DjEraMatchState,
    "DjEraMatch",
    "Effects",
    DjEraMatchNode::NODE_DOC,
    ICON_SVG_PATH,
);
