pub use audio_engine::modules::frequency_shifter::{FrequencyShifterNode, FrequencyShifterState};

const ICON_SVG_PATH: &str =
    "M4 17 V9 M8 17 V6 M12 17 V11 M14 7 H20 M17.5 4.5 L20 7 L17.5 9.5 M18 17 V12";

crate::define_simple_module!(
    FrequencyShifterModule,
    FrequencyShifterNode,
    FrequencyShifterState,
    "Frequency Shifter",
    "Effects",
    FrequencyShifterNode::NODE_DOC,
    ICON_SVG_PATH,
);
