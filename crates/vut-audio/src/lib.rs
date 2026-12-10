//! Audio and DAW UI widget extension crate built on top of the generic [`vut`] toolkit.

#![forbid(unsafe_code)]

extern crate alloc;

pub mod encoder_automation;
pub mod touch;
pub mod widgets;

use bevy::{ecs::schedule::common_conditions::any_with_component, prelude::*};
pub use encoder_automation::{
    handle_arcade_record_keyboard, handle_create_automation_binding, record_automation,
    update_automation_ring, update_motorized_encoders,
};
#[cfg(not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")))]
pub use widgets::video_player::{VideoPlayer, VideoPlayerState};
pub use widgets::{
    advanced_meter::{AdvancedMeter, AdvancedMeterState},
    arcade_record_button::{ArcadeRecordButton, ArcadeRecordState},
    arrangement_timeline::{ArrangementTimeline, ArrangementTimelineState},
    automation_curve::{AutomationCurve, AutomationCurveState},
    cc_lanes::CCLane,
    channel_strip::{ChannelStrip, ChannelStripState},
    correlation_meter::{CorrelationMeter, CorrelationMeterState},
    custom_envelope::{CustomEnvelope, CustomEnvelopeState},
    export_dialog::{ExportDialogState, ExportDialogWidget},
    expression_map_editor::{ExpressionMapEditor, ExpressionMapEditorState},
    file_browser::{FileBrowser, FileBrowserState},
    follow_actions::{FollowActionsState, FollowActionsWidget},
    granular_waveform::{GranularWaveform, GranularWaveformState},
    groove_box::{GrooveBox, GrooveBoxState},
    microtonal_scale::{MicrotonalScale, MicrotonalScaleState},
    mixer_panel::MixerPanel,
    modular_grid::ModularGrid,
    piano_roll::{PianoRoll, PianoRollState},
    pitch_editor::{PitchEditor, PitchEditorState},
    plugin_manager::{PluginManagerState, PluginManagerWidget},
    score_editor::{ScoreEditor, ScoreEditorState},
    send_routing_ui::SendRoutingUi,
    session_launcher::{SessionLauncher, SessionLauncherState},
    spectrum_analyzer::{SpectrumAnalyzer, SpectrumAnalyzerState},
    spectrum_split::SpectrumSplitState,
    stem_export::{StemExportState, StemExportWidget},
    track_grouping::TrackGrouping,
    transport_bar::{TransportBar, TransportBarState},
};
/// Creates a [`vut::testing::VutTestHarness`] pre-loaded with both [`vut::VutPlugin`] and [`VutAudioPlugin`].
#[cfg(any(test, feature = "test-harness"))]
#[must_use]
pub fn new_audio_test_harness() -> vut::testing::VutTestHarness {
    let mut harness = vut::testing::VutTestHarness::new_full();
    harness.app.add_plugins(VutAudioPlugin);
    harness
}

/// Bevy plugin registering all audio-DAW widget messages, observers, and update systems.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutAudioPlugin;

impl Plugin for VutAudioPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<widgets::arrangement_timeline::components::JustSplitClips>();
        app.add_message::<widgets::session_launcher::SessionLauncherAction>();
        app.add_message::<widgets::plugin_manager::InstantiatePluginEvent>();
        app.add_message::<widgets::arrangement_timeline::TrackSelected>();
        app.add_message::<widgets::arrangement_timeline::CreateCompZone>();
        app.add_message::<widgets::pitch_editor::UpdatePitchAutomationEvent>();
        app.add_message::<widgets::file_browser::FileBrowserFileClicked>();
        app.add_observer(encoder_automation::attach_encoder_cable_drop_target);
        app.add_observer(encoder_automation::handle_create_automation_binding);
        app.add_observer(encoder_automation::handle_encoder_touch_automation_revert);
        app.add_observer(encoder_automation::handle_encoder_double_click_curve_modal);
        app.add_systems(
            Update,
            widgets::file_browser::update_file_browser
                .run_if(any_with_component::<FileBrowserState>),
        );
        app.add_systems(
            Update,
            (
                widgets::plugin_manager::update_plugin_manager,
                widgets::plugin_manager::update_plugin_cpu_stats,
            )
                .run_if(any_with_component::<PluginManagerState>),
        );
        app.add_systems(
            Update,
            (
                widgets::arcade_record_button::update_arcade_button_animations,
                encoder_automation::handle_arcade_record_keyboard,
            )
                .run_if(any_with_component::<ArcadeRecordState>),
        );
        app.add_systems(
            Update,
            (
                widgets::arrangement_timeline::interpolate_track_heights,
                widgets::arrangement_timeline::update_timeline_view,
                widgets::arrangement_timeline::render_timeline_clips,
                widgets::arrangement_timeline::update_timeline_clip_animations,
                widgets::arrangement_timeline::render_timeline_comp_lanes,
                widgets::arrangement_timeline::render_track_headers,
                widgets::arrangement_timeline::pulse_recording_headers,
                widgets::arrangement_timeline::update_live_recording_clips,
                widgets::arrangement_timeline::update_live_waveform_bars,
            )
                .run_if(any_with_component::<ArrangementTimelineState>),
        );
        app.add_systems(Update, widgets::arrangement_timeline::handle_timeline_input);
        app.add_systems(Update, encoder_automation::update_automation_ring);
        app.add_systems(Update, encoder_automation::update_motorized_encoders);
        app.add_systems(Update, encoder_automation::record_automation);
        app.add_systems(
            Update,
            (
                widgets::piano_roll::update_piano_roll_view,
                widgets::piano_roll::update_piano_roll_elements,
                widgets::piano_roll::update_piano_roll_animations,
                widgets::piano_roll::render_cc_lanes,
            )
                .run_if(any_with_component::<PianoRollState>),
        );
        app.add_systems(Update, widgets::piano_roll::handle_piano_roll_input);
        app.add_systems(
            Update,
            (
                widgets::pitch_editor::sync_pitch_editor_with_clip,
                widgets::pitch_editor::rebuild_pitch_editor_blobs,
                widgets::pitch_editor::update_pitch_editor_view,
                widgets::pitch_editor::update_pitch_editor_elements,
                widgets::pitch_editor::trigger_pitch_automation_update,
            )
                .run_if(any_with_component::<PitchEditorState>),
        );
        app.add_systems(Update, widgets::pitch_editor::handle_pitch_editor_input);
        app.add_systems(
            Update,
            (
                widgets::score_editor::update_score_editor_view,
                widgets::score_editor::update_score_editor_elements,
                (
                    widgets::score_editor::sync_sequencer_to_score_editor,
                    widgets::score_editor::sync_score_editor_to_sequencer,
                )
                    .chain(),
            )
                .run_if(any_with_component::<ScoreEditorState>),
        );
        app.add_systems(Update, widgets::score_editor::handle_score_editor_input);
        app.add_systems(
            Update,
            widgets::automation_curve::render_automation_curve
                .run_if(any_with_component::<AutomationCurveState>),
        );
        app.add_systems(
            Update,
            widgets::custom_envelope::render_custom_envelope
                .run_if(any_with_component::<CustomEnvelopeState>),
        );
        app.add_systems(
            Update,
            widgets::session_launcher::handle_session_launcher_interactions
                .run_if(any_with_component::<SessionLauncherState>),
        );
        #[cfg(not(any(target_arch = "wasm32", target_os = "android", target_os = "ios")))]
        {
            app.add_systems(
                Update,
                (
                    widgets::video_player::update_video_player,
                    widgets::video_player::sync_video_markers,
                )
                    .run_if(any_with_component::<VideoPlayerState>),
            );
        }
        app.add_systems(
            Update,
            widgets::microtonal_scale::update_microtonal_scale_ui
                .run_if(any_with_component::<MicrotonalScaleState>),
        );
        app.add_systems(
            Update,
            touch::handle_daw_editor_touch_gestures
                .after(vut::touch::SwipeDismissSet)
                .before(vut::scroll::ScrollTouchSet),
        );
        #[cfg(feature = "throttler")]
        app.add_systems(
            Update,
            touch::sync_timeline_keep_awake.run_if(any_with_component::<ArrangementTimelineState>),
        );
    }
}

/// Headless test harness helpers pre-configured with both [`vut::VutPlugin`] and [`VutAudioPlugin`].
#[cfg(any(test, feature = "test-harness"))]
pub mod testing {
    use core::ops::{Deref, DerefMut};

    use vut::testing::VutTestHarness as CoreHarness;

    /// Headless Bevy test harness for [`crate::VutAudioPlugin`] widgets, observers, and systems.
    #[derive(Debug, Default)]
    pub struct VutTestHarness(pub CoreHarness);

    impl VutTestHarness {
        /// Creates a minimal headless test app with persistence, input, and [`crate::VutAudioPlugin`].
        #[must_use]
        pub fn new() -> Self {
            let mut inner = CoreHarness::new();
            inner
                .app
                .add_plugins((bevy::input::InputPlugin, crate::VutAudioPlugin));
            Self(inner)
        }

        /// Creates a full headless test app with [`vut::VutPlugin`] and [`crate::VutAudioPlugin`].
        #[must_use]
        pub fn new_full() -> Self {
            let mut inner = CoreHarness::new_full();
            inner.app.add_plugins(crate::VutAudioPlugin);
            Self(inner)
        }
    }

    impl Deref for VutTestHarness {
        type Target = CoreHarness;

        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }

    impl DerefMut for VutTestHarness {
        fn deref_mut(&mut self) -> &mut Self::Target {
            &mut self.0
        }
    }
}
