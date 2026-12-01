pub use audio_engine::modules::limiter::{LimiterNode, LimiterState};

const ICON_SVG_PATH: &str = "M3 7 H21 M4 19 L10 7 H20 M12 11 V18 M9.5 13.5 L12 11 L14.5 13.5";

crate::define_simple_module!(
    LimiterModule,
    LimiterNode,
    LimiterState,
    "Limiter",
    "Dynamics",
    LimiterNode::NODE_DOC,
    ICON_SVG_PATH,
);
