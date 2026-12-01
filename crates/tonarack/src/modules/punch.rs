pub use audio_engine::modules::punch::{PunchNode, PunchState};

const ICON_SVG_PATH: &str = "M3 15 H7 L10 4.5 L13 18 L16 11 L21 15";

crate::define_simple_module!(
    PunchModule,
    PunchNode,
    PunchState,
    "Punch",
    "Effect",
    "Compact hardware-style transient punch effect.\nResonant lowpass filter with harmonic drive and saturation.",
    ICON_SVG_PATH,
);
