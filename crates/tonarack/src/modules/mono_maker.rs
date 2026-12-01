pub use audio_engine::modules::mono_maker::{MonoMakerNode, MonoMakerState};

const ICON_SVG_PATH: &str = "M4 5 L12 12 L4 19 M20 5 L12 12 L20 19 M12 4 V20";

crate::define_simple_module!(
    MonoMakerModule,
    MonoMakerNode,
    MonoMakerState,
    "Mono Maker",
    "Spatial",
    MonoMakerNode::NODE_DOC,
    ICON_SVG_PATH,
);
