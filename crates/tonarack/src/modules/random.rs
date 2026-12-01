pub use audio_engine::modules::random::{RandomMode, RandomNode, RandomState};

const ICON_SVG_PATH: &str = "M3 14 H6.5 V7 H10.5 V17 H14.5 V9 H18 V15 H21";

crate::define_simple_module!(
    RandomModule,
    RandomNode,
    RandomState,
    "Random",
    "Modulation",
    "A multi-mode random control voltage generator. Choose between Sample & Hold (stepped), Turing Machine (pseudo-random looping sequences), and Perlin Noise (smooth continuous randomness).",
    ICON_SVG_PATH,
);
