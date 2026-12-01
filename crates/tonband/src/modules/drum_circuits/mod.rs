//! Dedicated discrete analog drum circuit synthesizers.

pub mod clap_synth;
pub mod hihat_synth;
pub mod kick_synth;
pub mod snare_synth;

pub use clap_synth::ClapSynthNode;
pub use hihat_synth::{HIHAT_SCHMITT_FREQS, HiHatSynthNode};
pub use kick_synth::KickSynthNode;
pub use snare_synth::SnareSynthNode;
