pub use audio_engine::modules::markov_sequencer::{MarkovSequencerNode, MarkovSequencerState};

const ICON_SVG_PATH: &str = "M4 16 A2.2 2.2 0 1 0 8.4 16 A2.2 2.2 0 1 0 4 16 M15.6 16 A2.2 2.2 0 1 0 20 16 A2.2 2.2 0 1 0 15.6 16 M9.8 6 A2.2 2.2 0 1 0 14.2 6 A2.2 2.2 0 1 0 9.8 6 M7.5 14 L10.5 8 M16.5 14 L13.5 8 M8.5 16 H15.5";

crate::define_simple_module!(
    MarkovSequencerModule,
    MarkovSequencerNode,
    MarkovSequencerState,
    "Markov Sequencer",
    "Sequencers",
    MarkovSequencerNode::NODE_DOC,
    ICON_SVG_PATH,
);
