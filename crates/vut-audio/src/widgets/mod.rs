//! Audio-production and DAW UI widgets built on top of [`vut`].

pub mod advanced_meter;
pub mod arcade_record_button;
pub mod arrangement_timeline;
pub mod automation_curve;
pub mod cc_lanes;
pub mod channel_strip;
pub mod correlation_meter;
pub mod custom_envelope;
pub mod export_dialog;
pub mod expression_map_editor;
pub mod file_browser;
pub mod follow_actions;
pub mod granular_waveform;
pub mod groove_box;
pub mod microtonal_scale;
pub mod mixer_panel;
pub mod modular_grid;
pub mod piano_roll;
pub mod pitch_editor;
pub mod plugin_manager;
pub mod score_editor;
pub mod send_routing_ui;
pub mod session_launcher;
pub mod spectrum_analyzer;
pub mod spectrum_split;
pub mod stem_export;
pub mod track_grouping;
pub mod transport_bar;
#[cfg(not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")))]
pub mod video_player;
