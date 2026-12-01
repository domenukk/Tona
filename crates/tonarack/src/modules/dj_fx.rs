pub use audio_engine::modules::dj_fx::{DjFxNode, DjFxState};

const ICON_SVG_PATH: &str = "M12 3.5 L14 9.5 L20.5 12 L14 14.5 L12 20.5 L10 14.5 L3.5 12 L10 9.5 Z";

crate::define_simple_module!(
    DjFxModule,
    DjFxNode,
    DjFxState,
    "DjFx",
    "Effects",
    DjFxNode::NODE_DOC,
    ICON_SVG_PATH,
);
