pub use audio_engine::modules::tape_loop::{TapeLoopNode, TapeLoopState};

const ICON_SVG_PATH: &str =
    "M7 8 A4 4 0 1 0 7 16 C11 16 13 8 17 8 A4 4 0 1 1 17 16 C13 16 11 8 7 8";

crate::define_simple_module!(
    TapeLoopModule,
    TapeLoopNode,
    TapeLoopState,
    "Tape Loop",
    "Effect",
    "Continuous tape loop delay with variable speed, pitch modulation, and tape saturation.",
    ICON_SVG_PATH,
);
