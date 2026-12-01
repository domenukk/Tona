pub use audio_engine::modules::effects_processor::{EffectsNode, EffectsState};

const ICON_SVG_PATH: &str = "M4 5 H10 V11 H4 Z M14 13 H20 V19 H14 Z M10 8 H17 V13 M7 11 V16 H14";

crate::define_simple_module!(
    EffectsProcessorModule,
    EffectsNode,
    EffectsState,
    "EffectsProcessor",
    "Effects",
    EffectsNode::NODE_DOC,
    ICON_SVG_PATH,
);
