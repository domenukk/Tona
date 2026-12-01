pub use audio_engine::modules::dj_mixer::{DjMixerNode, DjMixerState};

const ICON_SVG_PATH: &str = "M7 4 V13 M5 8 H9 M17 4 V13 M15 10 H19 M4 18 H20 M12 15.5 V20.5";

crate::define_simple_module!(
    DjMixerModule,
    DjMixerNode,
    DjMixerState,
    "DJ Mixer",
    "Routing",
    DjMixerNode::NODE_DOC,
    ICON_SVG_PATH,
);
