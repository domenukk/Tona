pub use audio_engine::modules::live_looper::{LiveLooperNode, LiveLooperState};

const ICON_SVG_PATH: &str = "M6 12 A6 6 0 1 1 18 12 A6 6 0 0 1 9 17.2 M16 10 L18 12 L20 10 M12 10.5 A1.5 1.5 0 1 0 12 13.5 A1.5 1.5 0 1 0 12 10.5";

crate::define_simple_module!(
    LiveLooperModule,
    LiveLooperNode,
    LiveLooperState,
    "Live Looper",
    "Instruments",
    "",
    ICON_SVG_PATH,
);
