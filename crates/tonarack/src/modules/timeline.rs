pub use audio_engine::modules::timeline::{TimelineNode, TimelineState};

const ICON_SVG_PATH: &str =
    "M3 6 H21 M6 4 V8 M12 4 V8 M18 4 V8 M4 11 H13 V14 H4 Z M10 16 H20 V19 H10 Z";

crate::define_simple_module!(
    TimelineModule,
    TimelineNode,
    TimelineState,
    "Timeline",
    "Arrangement",
    "",
    ICON_SVG_PATH,
);
