pub use audio_engine::modules::pitch_lock::{PitchLockNode, PitchLockState};

const ICON_SVG_PATH: &str = "M7 11 V8 A5 5 0 0 1 17 8 V11 M5 11 H19 V20 H5 Z M12 14 V17";

crate::define_simple_module!(
    PitchLockModule,
    PitchLockNode,
    PitchLockState,
    "PitchLock",
    "Effects",
    "Real-time vocal pitch correction, MIDI melody lock, and polyphonic chord harmonizer.",
    ICON_SVG_PATH,
);
