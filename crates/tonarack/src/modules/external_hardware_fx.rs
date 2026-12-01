pub use audio_engine::modules::external_hardware_fx::{
    ExternalHardwareFxNode, ExternalHardwareFxState,
};

const ICON_SVG_PATH: &str =
    "M4 8 H16 M13.5 5.5 L16 8 L13.5 10.5 M20 16 H8 M10.5 13.5 L8 16 L10.5 18.5";

crate::define_simple_module!(
    ExternalHardwareFxModule,
    ExternalHardwareFxNode,
    ExternalHardwareFxState,
    "ExternalHardwareFx",
    "Effects",
    ExternalHardwareFxNode::NODE_DOC,
    ICON_SVG_PATH,
);
