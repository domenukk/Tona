pub use audio_engine::modules::mod_map::{ModMapNode, ModMapState};

const ICON_SVG_PATH: &str = "M4 19 V5 M4 19 H20 M5 18 C9 18 9 7 14 11 C17 13 18 7 20 5";

crate::define_simple_module!(
    ModMapModule,
    ModMapNode,
    ModMapState,
    "Mod Map",
    "Modulators",
    ModMapNode::NODE_DOC,
    ICON_SVG_PATH,
);
