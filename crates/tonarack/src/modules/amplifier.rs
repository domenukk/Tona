pub use audio_engine::modules::amplifier::{AmplifierNode, AmplifierState};

const ICON_SVG_PATH: &str = "M5 5 L20 12 L5 19 Z M8 12 H12 M10 10 V14";

crate::define_simple_module!(
    AmplifierModule,
    AmplifierNode,
    AmplifierState,
    "Amplifier",
    "Utility",
    "Amplifier Utility Node.\nCombines Gain and Pan.",
    ICON_SVG_PATH,
);
