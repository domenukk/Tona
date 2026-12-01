pub use audio_engine::modules::resonator::{ResonatorNode, ResonatorState};

const ICON_SVG_PATH: &str = "M4 5 V19 M20 5 V19 M4 12 C8 5 16 19 20 12 M4 12 C8 19 16 5 20 12";

crate::define_simple_module!(
    ResonatorModule,
    ResonatorNode,
    ResonatorState,
    "Resonator",
    "Source",
    "Resonator node for modal synthesis. Use an excitation source like noise or a strike.",
    ICON_SVG_PATH,
);
