pub use audio_engine::modules::euclidean::{EuclideanSequencerNode, EuclideanSequencerState};

const ICON_SVG_PATH: &str =
    "M12 3.5 A8.5 8.5 0 1 0 12 20.5 A8.5 8.5 0 1 0 12 3.5 M12 3.5 L19.5 16 L4.5 16 Z";

crate::define_simple_module!(
    EuclideanSequencerModule,
    EuclideanSequencerNode,
    EuclideanSequencerState,
    "Euclidean Sequencer",
    "Logic",
    "",
    ICON_SVG_PATH,
);
