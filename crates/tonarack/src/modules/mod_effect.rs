pub use audio_engine::modules::mod_effect::{ModEffectNode, ModEffectState};

const ICON_SVG_PATH: &str =
    "M4 12 A8 4.5 0 1 0 20 12 A8 4.5 0 1 0 4 12 M12 4 A4.5 8 0 1 0 12 20 A4.5 8 0 1 0 12 4";

crate::define_simple_module!(
    ModEffectModule,
    ModEffectNode,
    ModEffectState,
    "Mod Effect",
    "Modulation",
    ModEffectNode::NODE_DOC,
    ICON_SVG_PATH,
);
