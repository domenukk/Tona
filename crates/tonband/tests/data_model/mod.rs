//! Tests for audio engine data model serialization and state management.

pub mod automation_interp_test;
pub mod expression_map_test;
pub mod mpe_sequencer_test;
pub mod mseg_test;
pub mod sequencer_advanced_features_test;
pub mod sequencer_features;
pub mod sequencer_features_test;
pub mod sequencer_gamification_test;
pub mod sequencer_parameters_test;
pub mod sequencer_recording_test;
pub mod sequencer_stop_repro;
pub mod sequencer_stress;
pub mod sequencer_test;
#[cfg(feature = "super-nodes")]
pub mod sequencer_triggers_sampler_test;
pub mod sequencer_unit_tests;
