pub use audio_engine::modules::vector_synth::{
    ORBIT_SHAPE_CIRCLE, ORBIT_SHAPE_FIGURE8, ORBIT_SHAPE_LISSAJOUS, ORBIT_SHAPE_MANUAL,
    ORBIT_SHAPE_RANDOM_WALK, ORBIT_SHAPE_SPIRAL, VectorSynthNode, VectorSynthState,
    compute_vector_gains,
};

const ICON_SVG_PATH: &str = "M12 3.5 L20.5 12 L12 20.5 L3.5 12 Z M12 3.5 V20.5 M3.5 12 H20.5";

crate::define_simple_module!(
    VectorSynthModule,
    VectorSynthNode,
    VectorSynthState,
    "Vector Synth",
    "Synth",
    VectorSynthNode::NODE_DOC,
    ICON_SVG_PATH,
);
