pub use audio_engine::modules::drum_circuits::kick_synth::{KickSynthNode, KickSynthState};

const ICON_SVG_PATH: &str =
    "M5 12 A7 7 0 1 0 19 12 A7 7 0 1 0 5 12 M12 12 L16.5 7 M8.5 18.5 L6.5 21 M15.5 18.5 L17.5 21";

crate::define_simple_module!(
    KickSynthModule,
    KickSynthNode,
    KickSynthState,
    "Kick Synth",
    "Drum",
    KickSynthNode::NODE_DOC,
    ICON_SVG_PATH,
);
