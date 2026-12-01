pub use audio_engine::modules::drum_circuits::clap_synth::{ClapSynthNode, ClapSynthState};

const ICON_SVG_PATH: &str =
    "M12 12 L6 6 M12 12 L18 6 M12 12 L4 12 M12 12 L20 12 M12 12 L7 18 M12 12 L17 18 M12 4 V8";

crate::define_simple_module!(
    ClapSynthModule,
    ClapSynthNode,
    ClapSynthState,
    "Clap Synth",
    "Drum",
    ClapSynthNode::NODE_DOC,
    ICON_SVG_PATH,
);
