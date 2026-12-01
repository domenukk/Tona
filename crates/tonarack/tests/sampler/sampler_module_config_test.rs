//! Unit tests for the `tona` `Sampler` module wrapper: module metadata, the
//! audio node it spawns, and the string-parameter (sample path) contract of its
//! persistent state.
//!
//! These complement `sampler_persistence_test.rs` (set/clone/serde of the path)
//! and `modules/sampler.rs` (engine playback) by covering the module-definition
//! surface and the state read-path / unknown-key handling.

use audio_engine::modules::sampler::SamplerNode;
use tonarack::{
    core::{module::TonaRackModule, state::NodeState},
    modules::sampler::{SamplerModule, SamplerModuleState},
};

/// The module's stable identity strings (the `TonaRackModule` contract).
const SAMPLER_MODULE_NAME: &str = "Sampler";
const SAMPLER_CATEGORY: &str = "Instruments";
/// The only string parameter the sampler state understands.
const SAMPLE_PATH_PARAM: &str = "sample_path";
/// Default polyphony of a freshly constructed `SamplerModule`.
const DEFAULT_MAX_VOICES: usize = 8;

#[test]
fn sampler_module_metadata_is_stable() {
    let module = SamplerModule::default();
    assert_eq!(module.name(), SAMPLER_MODULE_NAME);
    assert_eq!(module.category(), SAMPLER_CATEGORY);
    assert_eq!(module.max_voices, DEFAULT_MAX_VOICES);
    assert!(
        !module.documentation().is_empty(),
        "module documentation must not be empty"
    );
}

#[test]
fn default_state_is_an_empty_sampler_state() {
    let module = SamplerModule::default();
    let state = module.default_state();
    assert_eq!(state.module_name(), SAMPLER_MODULE_NAME);
    let concrete = state
        .as_any()
        .downcast_ref::<SamplerModuleState>()
        .expect("default_state must be a SamplerModuleState");
    assert!(
        concrete.sample_path.is_none(),
        "a fresh sampler state must have no sample loaded"
    );
}

#[test]
fn spawn_audio_node_creates_a_sampler_node() {
    let module = SamplerModule { max_voices: 4 };
    let node = module.spawn_audio_node();
    assert!(
        node.as_any().downcast_ref::<SamplerNode>().is_some(),
        "the sampler module must spawn a SamplerNode"
    );
}

#[test]
fn get_string_parameter_returns_the_set_sample_path() {
    let mut state = SamplerModuleState::default();
    assert_eq!(
        state.get_string_parameter(SAMPLE_PATH_PARAM),
        None,
        "no path should be set initially"
    );
    state.set_string_parameter(SAMPLE_PATH_PARAM, "kicks/deep.wav");
    assert_eq!(
        state.get_string_parameter(SAMPLE_PATH_PARAM),
        Some("kicks/deep.wav".to_string())
    );
}

#[test]
fn get_string_parameter_rejects_unknown_keys() {
    let mut state = SamplerModuleState::default();
    state.set_string_parameter(SAMPLE_PATH_PARAM, "loop.wav");
    assert_eq!(
        state.get_string_parameter("not_a_real_param"),
        None,
        "unknown string parameters must return None"
    );
}

#[test]
fn set_string_parameter_ignores_unknown_keys() {
    let mut state = SamplerModuleState::default();
    state.set_string_parameter("bogus_key", "value");
    assert!(
        state.sample_path.is_none(),
        "an unknown string parameter must not mutate the sample path"
    );
}
