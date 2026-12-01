#![cfg(not(target_arch = "wasm32"))]
pub use audio_engine::modules::vst3::{SandboxedVst3Node, SandboxedVst3State};

const ICON_SVG_PATH: &str = "M5 8 H19 V19 H5 Z M8 8 V4 M12 8 V4 M16 8 V4 M9 13.5 H15";

crate::define_simple_module!(
    SandboxedVst3Module,
    SandboxedVst3Node,
    SandboxedVst3State,
    "SandboxedVst3",
    "Plugins",
    SandboxedVst3Node::NODE_DOC,
    ICON_SVG_PATH,
);
