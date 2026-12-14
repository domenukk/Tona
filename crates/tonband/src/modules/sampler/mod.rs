// `backend` and `constants` are the shared disk-streamer infrastructure. They
// carry no super-node-specific DSP and are reused by the `all_modules`-gated
// `frozen_track` node, so they are compiled whenever this module is (i.e. under
// `any(super-nodes, all_modules)`). The heavy `SamplerNode` and its supporting
// DSP (`lookup`/`node`/`state`/`types`) remain gated behind `super-nodes` so
// size-constrained builds without `super-nodes` do not pull them in.
pub mod backend;
pub mod constants;
#[cfg(feature = "super-nodes")]
pub mod lookup;
#[cfg(feature = "super-nodes")]
pub mod node;
#[cfg(feature = "super-nodes")]
pub mod state;
#[cfg(feature = "super-nodes")]
pub mod types;

pub use backend::{DiskStreamerBackend, StreamCommand};
pub use constants::MAX_STREAM_VOICES;
#[cfg(feature = "super-nodes")]
pub use node::{SamplerNode, SamplerState};
#[cfg(feature = "super-nodes")]
pub use types::{SampleData, SampleZone, SampleZoneArticulation, StorageWrapper};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_max_stream_voices_reexport() {
        assert_eq!(MAX_STREAM_VOICES, constants::MAX_STREAM_VOICES);
    }

    #[cfg(feature = "super-nodes")]
    #[test]
    fn test_sample_data_ram_variant() {
        let data = SampleData::Ram(alloc::sync::Arc::new(alloc::vec![1.0, 2.0]));
        assert!(matches!(data, SampleData::Ram(_)));
    }
}
