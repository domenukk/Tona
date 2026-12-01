pub use audio_engine::modules::groove::{GrooveNode, GrooveState};

const ICON_SVG_PATH: &str = "M4 6 V18 M11 8 V16 M15.5 6 V18 M20 8 V16 M4 12 H20";

crate::define_simple_module!(
    GrooveModule,
    GrooveNode,
    GrooveState,
    "Groove",
    "Logic",
    "MIDI Groove Processor.\nAdds swing, humanization (timing jitter), probability (chance), and ratchets.",
    ICON_SVG_PATH,
);
