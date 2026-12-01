pub use audio_engine::modules::tape_effect::{TapeEffectNode, TapeEffectState};

const ICON_SVG_PATH: &str = "M7.5 7.5 A3.5 3.5 0 1 0 7.5 14.5 A3.5 3.5 0 1 0 7.5 7.5 M16.5 7.5 A3.5 3.5 0 1 0 16.5 14.5 A3.5 3.5 0 1 0 16.5 7.5 M7.5 14.5 H16.5 M4 17.5 H20";

crate::define_simple_module!(
    TapeEffectModule,
    TapeEffectNode,
    TapeEffectState,
    "Tape Effect",
    "Effect",
    "Compact hardware-style magnetic tape effect.\nAdds warm saturation, wow, and flutter modulation.",
    ICON_SVG_PATH,
);
