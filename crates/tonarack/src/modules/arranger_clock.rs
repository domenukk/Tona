pub use audio_engine::modules::arranger_clock::{ArrangerClockNode, ArrangerClockState};

const ICON_SVG_PATH: &str = "M12 4 A8 8 0 1 0 12 20 A8 8 0 1 0 12 4 M12 7.5 V12 L15.5 14";

crate::define_simple_module!(
    ArrangerClockModule,
    ArrangerClockNode,
    ArrangerClockState,
    "Arranger Clock",
    "Sequencers",
    ArrangerClockNode::NODE_DOC,
    ICON_SVG_PATH,
);
