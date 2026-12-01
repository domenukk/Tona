pub use audio_engine::modules::arpeggiator::{ArpMode, ArpeggiatorNode, ArpeggiatorState};

const ICON_SVG_PATH: &str = "M3.5 18 H7.5 V14 H11.5 V10 H15.5 V6 H20.5";

crate::define_simple_module!(
    ArpeggiatorModule,
    ArpeggiatorNode,
    ArpeggiatorState,
    "Arpeggiator",
    "Logic",
    ArpeggiatorNode::NODE_DOC,
    ICON_SVG_PATH,
);
