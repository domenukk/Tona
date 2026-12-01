pub use audio_engine::modules::nitro::{NitroNode, NitroState};

const ICON_SVG_PATH: &str = "M3 16 Q7 6 11 13 Q15 6 21 16 M12 3.5 L10 8.5 H14 L12 13.5";

crate::define_simple_module!(
    NitroModule,
    NitroNode,
    NitroState,
    "Nitro",
    "Filter",
    "Compact hardware-style dual resonant filter.\nSweepable cutoff filters routed in series or parallel.",
    ICON_SVG_PATH,
);
