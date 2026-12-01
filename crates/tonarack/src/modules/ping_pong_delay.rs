pub use audio_engine::modules::ping_pong_delay::{PingPongDelayNode, PingPongDelayState};

const ICON_SVG_PATH: &str = "M4 6 H9 V10 H4 Z M15 14 H20 V18 H15 Z M9 8 L15 16 M15 8 L9 16";

crate::define_simple_module!(
    PingPongDelayModule,
    PingPongDelayNode,
    PingPongDelayState,
    "Ping Pong Delay",
    "Effect",
    PingPongDelayNode::NODE_DOC,
    ICON_SVG_PATH,
);
