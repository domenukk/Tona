pub use audio_engine::modules::dj_timecode::{DjTimecodeNode, DjTimecodeState};

const ICON_SVG_PATH: &str = "M12 3.5 A8.5 8.5 0 1 0 12 20.5 A8.5 8.5 0 1 0 12 3.5 M12 7 A5 5 0 1 0 12 17 A5 5 0 1 0 12 7 M12 10.5 A1.5 1.5 0 1 0 12 13.5 A1.5 1.5 0 1 0 12 10.5";

crate::define_simple_module!(
    DjTimecodeModule,
    DjTimecodeNode,
    DjTimecodeState,
    "DJ Timecode Decoder",
    "Utilities",
    DjTimecodeNode::NODE_DOC,
    ICON_SVG_PATH,
);
