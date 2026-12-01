pub use audio_engine::modules::hardware_ping::{HardwarePingNode, HardwarePingState};

const ICON_SVG_PATH: &str = "M12 12 A1.5 1.5 0 1 0 12 12.01 M8.5 8.5 A5 5 0 0 1 15.5 8.5 M5.5 5.5 A9 9 0 0 1 18.5 5.5 M12 14 V20";

crate::define_simple_module!(
    HardwarePingModule,
    HardwarePingNode,
    HardwarePingState,
    "Hardware Ping",
    "Utility",
    "External Hardware Latency Ping.\nSends an audio ping to measure round-trip hardware latency and reports it to the PDC graph.",
    ICON_SVG_PATH,
);
