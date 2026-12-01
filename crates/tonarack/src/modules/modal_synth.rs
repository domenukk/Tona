pub use audio_engine::modules::modal_synth::{ModalSynthNode, ModalSynthState};

const ICON_SVG_PATH: &str =
    "M4 15 H20 M12 15 V20 M8 10 A5 5 0 0 1 16 10 M5.5 7 A8.5 8.5 0 0 1 18.5 7";

crate::define_simple_module!(
    ModalSynthModule,
    ModalSynthNode,
    ModalSynthState,
    "ModalSynth",
    "Synthesizers",
    ModalSynthNode::NODE_DOC,
    ICON_SVG_PATH,
);
