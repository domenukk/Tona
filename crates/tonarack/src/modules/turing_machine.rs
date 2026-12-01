pub use audio_engine::modules::turing_machine::{TuringMachineNode, TuringMachineState};

const ICON_SVG_PATH: &str = "M12 4 A8 8 0 1 0 12 20 A8 8 0 1 0 12 4 M12 4 V8 M20 12 H16 M12 20 V16 M4 12 H8 M12 10 A2 2 0 1 0 12 14 A2 2 0 1 0 12 10";

crate::define_simple_module!(
    TuringMachineModule,
    TuringMachineNode,
    TuringMachineState,
    "Turing Machine",
    "Sequencers",
    TuringMachineNode::NODE_DOC,
    ICON_SVG_PATH,
);
