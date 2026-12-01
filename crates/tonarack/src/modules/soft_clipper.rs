pub use audio_engine::modules::soft_clipper::{SoftClipperNode, SoftClipperState};

const ICON_SVG_PATH: &str = "M3 17 C6 17 7.5 7 12 7 C16.5 7 18 17 21 17 M3 7 H21";

crate::define_simple_module!(
    SoftClipperModule,
    SoftClipperNode,
    SoftClipperState,
    "Soft Clipper",
    "Dynamics",
    SoftClipperNode::NODE_DOC,
    ICON_SVG_PATH,
);
