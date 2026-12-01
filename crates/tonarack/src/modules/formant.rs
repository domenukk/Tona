pub use audio_engine::modules::formant::{FormantNode, FormantState};

const ICON_SVG_PATH: &str = "M2.5 18 Q5.5 6.5 8.5 16 Q12 4.5 15.5 16 Q18.5 8.5 21.5 18";

crate::define_simple_module!(
    FormantModule,
    FormantNode,
    FormantState,
    "Formant",
    "Filters",
    FormantNode::NODE_DOC,
    ICON_SVG_PATH,
);
