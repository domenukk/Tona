pub use audio_engine::modules::multitap_delay::{MultiTapDelayNode, MultiTapDelayState};

const ICON_SVG_PATH: &str =
    "M3 18 H21 M5 18 V6 M9.5 18 V10 M12.5 18 V7.5 M16.5 18 V12 M20 18 V14.5";

crate::define_simple_module!(
    MultiTapDelayModule,
    MultiTapDelayNode,
    MultiTapDelayState,
    "Multi-Tap Delay",
    "Effect",
    MultiTapDelayNode::NODE_DOC,
    ICON_SVG_PATH,
);
