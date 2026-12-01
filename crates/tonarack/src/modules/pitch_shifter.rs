pub use audio_engine::modules::pitch_shifter::{PitchShifterNode, PitchShifterState};

const ICON_SVG_PATH: &str = "M4 14 Q8 7 12 14 T20 14 M9 8 L12 4.5 L15 8 M9 17 L12 20.5 L15 17";

crate::define_simple_module!(
    PitchShifterModule,
    PitchShifterNode,
    PitchShifterState,
    "PitchShifter",
    "Effects",
    "Shifts the pitch of incoming audio without changing its length, using a dual-delay-line crossfading approach.",
    ICON_SVG_PATH,
);
