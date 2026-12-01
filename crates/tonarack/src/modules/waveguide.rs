pub use audio_engine::modules::waveguide::{WaveguideNode, WaveguideState};

const ICON_SVG_PATH: &str = "M4 5.5 V18.5 M20 5.5 V18.5 M4 12 Q12 5 20 12 M4 12 Q12 19 20 12";

crate::define_simple_module!(
    WaveguideModule,
    WaveguideNode,
    WaveguideState,
    "Waveguide",
    "Source",
    "Waveguide node for string and tube modeling. Use an excitation source like noise or a pulse.",
    ICON_SVG_PATH,
);
