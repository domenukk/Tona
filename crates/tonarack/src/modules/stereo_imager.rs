pub use audio_engine::modules::stereo_imager::{StereoImagerNode, StereoImagerState};

const ICON_SVG_PATH: &str = "M12 18 L4 8 A10.5 10.5 0 0 1 20 8 Z M12 18 V7";

crate::define_simple_module!(
    StereoImagerModule,
    StereoImagerNode,
    StereoImagerState,
    "Stereo Imager",
    "Effect",
    StereoImagerNode::NODE_DOC,
    ICON_SVG_PATH,
);
