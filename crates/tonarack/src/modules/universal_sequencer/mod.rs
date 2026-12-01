//! Universal step sequencer UI and logic.
//!
//! This module provides the `UniversalSequencerModule`, a highly flexible
//! multi-track sequencer capable of controlling both internal instruments
//! and external MIDI devices.

pub mod components;
pub mod interactions;
pub mod plugin;
pub mod ports;
pub mod sync;
pub mod utils;
pub mod visuals;

pub use components::{
    BpmInputBuffer, BpmInteractionState, BpmValueLabel, GrooveInteractionState, PlayButtonLabel,
    SequencerArpModeButton, SequencerAutomationBar, SequencerAutomationLane, SequencerBpmArrow,
    SequencerBpmDisplay, SequencerClearButton, SequencerCompactOverview, SequencerCompactStepCell,
    SequencerEuclideanGenerateButton, SequencerGrid, SequencerGridSettings, SequencerGrooveKnob,
    SequencerGrooveValueLabel, SequencerLengthButton, SequencerMutateButton,
    SequencerPatternButton, SequencerPlayButton, SequencerPlaybackDirectionButton,
    SequencerPortsContainer, SequencerRoot, SequencerStepButton, SequencerStepFill,
    SequencerTrackButton, SequencerUIState, SequencerViewMode, SequencerViewModeButton,
    StepInteractionState, UniversalSequencerPortState,
};
pub use interactions::{
    handle_arpmode_interactions, handle_automation_lane_drag, handle_bpm_arrows, handle_bpm_drag,
    handle_bpm_input, handle_bpm_motion, handle_clear_interaction,
    handle_euclidean_generator_interactions, handle_mutate_generator_interactions,
    handle_pattern_interactions, handle_play_button_interaction, handle_play_interaction,
    handle_playback_direction_interactions, handle_sequencer_length_interactions,
    handle_sequencer_step_interactions, handle_step_motion, handle_track_interactions,
    handle_view_mode_interactions,
};
pub use plugin::{UniversalSequencerModule, UniversalSequencerPlugin};
pub use ports::manage_dynamic_ports;
pub use sync::sync_sequencer_state;
pub use utils::find_sequencer_node_id;
pub use visuals::{
    beat_margin_for_step, compute_track_playhead_step, handle_groove_drag, handle_groove_motion,
    resolve_sequencer_track_index, update_automation_bar_visuals, update_automation_lane,
    update_bpm_display, update_groove_knob_visuals, update_length_button_visuals,
    update_pattern_button_visuals, update_sequencer_compact_visuals, update_sequencer_grid,
    update_step_button_visuals, update_track_button_visuals, update_view_mode_button_visuals,
    wrap_step_for_direction,
};
