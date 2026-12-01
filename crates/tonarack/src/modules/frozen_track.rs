pub use audio_engine::modules::frozen_track::{FrozenTrackNode, FrozenTrackState};

const ICON_SVG_PATH: &str = "M3 6 H21 M3 18 H21 M12 6 V18 M7.5 9 L16.5 15 M16.5 9 L7.5 15";

crate::define_simple_module!(
    FrozenTrackModule,
    FrozenTrackNode,
    FrozenTrackState,
    "Frozen Track",
    "Utility",
    FrozenTrackNode::NODE_DOC,
    ICON_SVG_PATH,
);
