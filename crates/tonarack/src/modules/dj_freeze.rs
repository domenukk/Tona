pub use audio_engine::modules::dj_freeze::{DjFreezeNode, DjFreezeState};

const ICON_SVG_PATH: &str = "M12 3.5 V20.5 M4.6 7.8 L19.4 16.2 M19.4 7.8 L4.6 16.2 M10 5.5 L12 7.5 L14 5.5 M10 18.5 L12 16.5 L14 18.5";

crate::define_simple_module!(
    DjFreezeModule,
    DjFreezeNode,
    DjFreezeState,
    "DJ Freeze",
    "Effects",
    DjFreezeNode::NODE_DOC,
    ICON_SVG_PATH,
);
