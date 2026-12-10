use bevy::prelude::*;

/// Main UI Plugin.
#[derive(Debug)]
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<crate::ui::library::LoadPresetEvent>()
            .add_message::<crate::audio::backend::ResetSyncStateEvent>()
            .add_message::<crate::ui::keybindings::ActionEvent>();

        Self::add_plugins(app);
        Self::add_systems(app);
        Self::init_resources(app);
    }
}

impl UiPlugin {
    fn add_plugins(app: &mut App) {
        // Install only the canonical VUT core UI plugins actually used by TonaRack
        // (`VutThrottlerPlugin` is mounted once at the top-level app in `lib.rs`; unused
        // `VutSizeGroupPlugin`, `VutA11yPlugin`, `VutResponsivePlugin`, `VutScrollPlugin`,
        // extended VUT widgets, and `VutAudioPlugin` DAW editors are intentionally omitted
        // to cut per-frame ECS overhead and keep `out/tonarack_bg.wasm` well below 37.5 MB).
        if !app.is_plugin_added::<vut::bounds::VutBoundsPlugin>() {
            app.add_plugins(vut::bounds::VutBoundsPlugin);
        }
        if !app.is_plugin_added::<vut::widgets::VutWidgetsPlugin>() {
            app.add_plugins(vut::widgets::VutWidgetsPlugin);
        }
        app.add_plugins((
            vut::focus::VutFocusPlugin,
            vut::animations::VutAnimationPlugin,
            vut::portal::VutPortalPlugin,
            vut::drag_drop::VutDragDropPlugin,
            vut::touch::VutTouchPlugin,
        ));
        app.add_plugins((
            crate::ui::editor::GraphEditorPlugin,
            crate::ui::theme::ThemePlugin,
            crate::ui::widgets::controls::ControlsPlugin,
            crate::ui::widgets::ports::PortPlugin,
            crate::ui::widgets::cables_3d::Cables3dPlugin,
            crate::ui::interaction::GraphInteractionPlugin,
            crate::ui::materials::MaterialsPlugin,
            crate::ui::context_menu::ContextMenuPlugin,
            crate::ui::undo::UndoPlugin,
            crate::ui::macos_menu::MacosMenuPlugin,
            crate::ui::widgets::widget_interactions::WidgetInteractionsPlugin,
            crate::ui::widgets::grain_view::GrainViewPlugin,
            crate::ui::diagnostics_overlay::DiagnosticsOverlayPlugin,
        ));

        #[cfg(feature = "std")]
        app.add_plugins(crate::ui::top_panel::TopPanelPlugin);

        #[cfg(feature = "all_nodes")]
        app.add_plugins(crate::ui::arrangement_view::ArrangementPlugin);

        app.add_plugins((
            crate::ui::widgets::blocks_lens::BlocksLensPlugin,
            crate::ui::widgets::svg_icons::SvgIconsPlugin,
            crate::ui::widgets::tona_reel::TonaReelPlugin,
            crate::ui::widgets::synth_pad::SynthPadPlugin,
            crate::ui::widgets::fm_panel::FmPanelPlugin,
            crate::ui::selection_tools::SelectionToolsPlugin,
        ));
        app.add_plugins((
            crate::ui::physics::PhysicsPlugin,
            crate::ui::view_map::ViewMapPlugin,
            crate::ui::widgets::file_selector::FileSelectorPlugin,
            crate::ui::widgets::radio_group::RadioGroupPlugin,
            crate::ui::widgets::toggle::TogglePlugin,
            crate::ui::widgets::xy_pad::XyPadPlugin,
            crate::ui::widgets::mpe_visualizer::MpeVisualizerPlugin,
            crate::ui::widgets::scroll_container::ScrollContainerPlugin,
            crate::ui::keybindings::KeybindingsPlugin,
            crate::ui::widgets::expansion::NodeExpansionPlugin,
            // Generic audio visualization widgets
            crate::ui::widgets::vu_meter::VuMeterPlugin,
            crate::ui::widgets::phase_meter::PhaseMeterPlugin,
            crate::ui::widgets::waveform::DjWaveformPlugin,
            crate::ui::widgets::spectrum::SpectrumPlugin,
            crate::ui::widgets::isolator_knob::IsolatorKnobPlugin,
        ));
    }

    fn add_systems(app: &mut App) {
        app.add_message::<crate::ui::file_browser::SpawnPluginNode>();
        Self::add_startup_systems(app);
        Self::add_update_systems(app);
        Self::add_post_update_systems(app);
    }

    fn add_startup_systems(app: &mut App) {
        app.add_systems(
            Startup,
            (
                |mut registry: ResMut<crate::core::module::ModuleRegistry>| {
                    if registry.modules.is_empty() {
                        crate::register_default_modules(&mut registry);
                    }
                },
                (
                    crate::ui::library::load_initial_preset,
                    crate::ui::widgets::minimap::spawn_minimap,
                    crate::ui::widgets::zoom_hud::spawn_zoom_hud,
                    crate::ui::widgets::keyboard::spawn_virtual_keyboard,
                    crate::ui::widgets::mpe_visualizer::spawn_mpe_visualizer,
                    crate::ui::file_browser::spawn_file_browser,
                ),
            )
                .chain(),
        );
    }

    fn add_update_systems(app: &mut App) {
        app.add_systems(
            Update,
            (
                crate::ui::library::handle_window_resized_reframe
                    .after(crate::ui::library::handle_load_preset)
                    .before(crate::ui::editor::sync_graph_scale)
                    .before(crate::ui::widgets::keyboard::sync_keyboard_hud_scale),
                crate::ui::library::reframe_settled_graph_to_viewport
                    .after(crate::ui::library::handle_load_preset)
                    .after(crate::ui::physics::apply_node_physics)
                    .before(crate::ui::editor::sync_graph_scale)
                    .before(crate::ui::widgets::keyboard::sync_keyboard_hud_scale),
                crate::ui::editor::sync_graph_scale
                    .after(crate::ui::interaction::handle_interactions)
                    .after(crate::ui::widgets::zoom_hud::handle_zoom_hud_and_shortcuts),
                crate::ui::widgets::zoom_hud::handle_zoom_hud_and_shortcuts
                    .before(crate::ui::interaction::handle_interactions),
            ),
        )
        .add_systems(
            Update,
            (
                crate::ui::sync::sync_ui_from_state.after(crate::core::handlers::handle_app_events),
                crate::ui::sync::hydrate_cached_node_ids,
                crate::ui::sync::sync_global_settings,
                crate::ui::sync::cleanup_orphan_animated_parameters,
                crate::ui::ui_actions::process_command_status_acks,
                (
                    crate::ui::widgets::node::handle_collapse_toggle,
                    ApplyDeferred,
                    crate::ui::widgets::node::update_node_collapse_visuals,
                    crate::ui::widgets::node::sync_node_collapse_button_text,
                )
                    .chain()
                    .after(crate::ui::interaction::handle_interactions),
            ),
        );
        #[cfg(feature = "all_nodes")]
        app.init_resource::<crate::modules::midi_utilities::NoteToFreqAuditionState>()
            .add_systems(
                Update,
                (
                    crate::modules::midi_utilities::handle_note_to_freq_key_audition,
                    crate::modules::midi_utilities::update_note_to_freq_display,
                    vut_audio::widgets::microtonal_scale::update_microtonal_scale_ui,
                    crate::modules::tuning_node::sync_microtonal_scale_to_tuning_node
                        .after(vut_audio::widgets::microtonal_scale::update_microtonal_scale_ui),
                ),
            );
        app.add_systems(
            Update,
            (
                crate::ui::widgets::keyboard::update_virtual_keyboard,
                crate::ui::widgets::keyboard::handle_keyboard_toggle
                    .after(crate::ui::file_browser::handle_file_browser_toggle)
                    .after(crate::ui::selection_tools::handle_selection_shortcuts),
                crate::ui::widgets::keyboard::handle_keyboard_mode_toggle,
                crate::ui::widgets::keyboard::handle_keyboard_performance_controls,
                crate::ui::widgets::keyboard::handle_keyboard_live_controls
                    .before(crate::ui::interaction::handle_interactions),
                crate::ui::widgets::keyboard::handle_keyboard_expression_pad
                    .before(crate::ui::interaction::handle_interactions),
                crate::ui::web_ime::sync_web_mobile_ime,
                #[cfg(target_os = "android")]
                crate::ui::android_ux::poll_android_safe_insets,
                #[cfg(target_os = "android")]
                crate::ui::android_ux::handle_android_back_navigation,
                #[cfg(target_os = "android")]
                crate::ui::android_ux::sync_android_soft_keyboard,
                #[cfg(target_os = "android")]
                crate::ui::android_ux::handle_android_app_lifecycle,
            ),
        )
        .add_systems(
            Update,
            (
                crate::ui::widgets::documentation_modal::handle_doc_modal_interactions,
                (
                    crate::ui::library_browser::handle_library_browser_search_input,
                    #[cfg(feature = "std")]
                    crate::ui::library_browser::handle_library_saved_presets,
                    crate::ui::library_browser::handle_library_browser_interactions,
                )
                    .chain(),
                crate::ui::widgets::handle_feedback_events,
                crate::ui::library::handle_load_preset,
                crate::ui::file_browser::handle_file_browser_toggle
                    .after(crate::ui::context_menu::handle_context_menu_input)
                    .after(crate::ui::widgets::documentation_modal::handle_doc_modal_interactions)
                    .after(crate::ui::library_browser::handle_library_browser_interactions),
                crate::ui::file_browser::handle_file_browser_resize
                    .before(crate::ui::interaction::handle_interactions),
                crate::ui::file_browser::populate_file_browser,
                crate::ui::file_browser::handle_file_browser_interactions,
                crate::ui::file_browser::sync_file_browser_search_query
                    .after(vut::widgets::text_input::handle_text_input)
                    .after(vut::widgets::text_input::handle_text_input_ime)
                    .after(crate::ui::web_ime::sync_web_mobile_ime)
                    .before(crate::ui::file_browser::populate_file_browser),
                crate::ui::file_browser::handle_tag_filter_clicks,
                #[cfg(feature = "super-nodes")]
                crate::ui::file_browser::ensure_preview_node_ready,
                #[cfg(all(
                    not(any(target_arch = "wasm32", target_os = "android")),
                    feature = "std"
                ))]
                crate::ui::file_browser::handle_spawn_plugin_events,
                #[cfg(all(
                    not(any(target_arch = "wasm32", target_os = "android")),
                    feature = "std"
                ))]
                crate::ui::file_browser::update_plugin_cpu_labels,
                #[cfg(all(
                    not(any(target_arch = "wasm32", target_os = "android")),
                    feature = "std"
                ))]
                crate::ui::file_browser::update_plugin_manager_cpu_labels,
            ),
        );

        #[cfg(debug_assertions)]
        app.add_systems(
            Update,
            (
                crate::ui::editor::debug_all_cameras,
                crate::ui::editor::debug_widget_probe,
            ),
        );
    }

    fn add_post_update_systems(app: &mut App) {
        // Every HUD inverse-UiScale sync runs in PostUpdate strictly BEFORE UiSystems::Layout
        // (and therefore strictly AFTER Update::sync_graph_scale), making 1-frame zoom flashes impossible.
        app.add_systems(
            PostUpdate,
            (
                crate::ui::widgets::minimap::sync_minimap_hud_scale,
                crate::ui::widgets::zoom_hud::sync_zoom_hud_scale_and_readout,
                crate::ui::widgets::keyboard::sync_keyboard_hud_scale,
                crate::ui::file_browser::sync_file_browser_hud_scale,
                crate::ui::widgets::documentation_modal::sync_doc_modal_hud_scale,
                crate::ui::library_browser::sync_library_browser_hud_scale,
                crate::ui::library_browser::sync_modal_hud_scale,
            )
                .before(bevy::ui::UiSystems::Layout),
        );
        app.add_systems(
            PostUpdate,
            (
                crate::ui::layout_jobs::update_node_port_locations
                    .after(bevy::ui::UiSystems::Layout),
                crate::ui::widgets::minimap::update_minimap
                    .after(bevy::ui::UiSystems::Layout)
                    .after(bevy::transform::TransformSystems::Propagate),
                crate::ui::widgets::minimap::handle_minimap_interaction
                    .after(bevy::transform::TransformSystems::Propagate),
            ),
        );
    }

    fn init_resources(app: &mut App) {
        app.init_resource::<vut::widgets::text_input::VutClipboard>();
        app.init_resource::<crate::ui::interaction::InteractionState>();
        app.init_resource::<crate::ui::sync::AnimatedParameterValues>();
        app.init_resource::<crate::ui::widgets::keyboard::KeyboardSizingState>();
        app.init_resource::<crate::ui::library_browser::LibrarySizeState>();
        app.init_resource::<crate::ui::web_ime::WebImeState>();
        app.init_resource::<crate::ui::android_ux::MobileSafeInsets>();

        #[cfg(all(
            not(any(target_arch = "wasm32", target_os = "android")),
            feature = "std"
        ))]
        app.init_non_send::<crate::modules::clap_host::ClapInstances>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_full_ui_and_module_plugins_have_zero_ecs_conflicts() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            bevy::state::app::StatesPlugin,
            bevy::diagnostic::DiagnosticsPlugin,
            bevy::asset::AssetPlugin::default(),
            bevy::input::InputPlugin,
            bevy::transform::TransformPlugin,
            bevy::window::WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                ..default()
            },
            bevy::picking::DefaultPickingPlugins,
            bevy::camera::CameraPlugin,
            bevy::input_focus::InputFocusPlugin,
            bevy::text::TextPlugin,
            bevy::ui::UiPlugin,
        ));
        app.init_asset::<Image>()
            .init_asset::<TextureAtlasLayout>()
            .init_asset::<Mesh>()
            .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
            .init_asset::<Shader>()
            .init_asset::<StandardMaterial>()
            .init_asset::<ColorMaterial>()
            .init_asset::<Font>()
            .init_state::<crate::GameState>()
            .init_resource::<crate::core::state::TonaRackState>()
            .init_resource::<crate::core::module::ModuleRegistry>()
            .init_resource::<crate::audio::midi_mapping::MpeState>()
            .init_resource::<crate::audio::persistence::ActivePatchTitle>()
            .init_resource::<crate::audio::persistence::PersistenceStatusToast>()
            .add_message::<crate::core::events::AppEvent>()
            .add_message::<crate::audio::persistence::SaveGraphEvent>()
            .add_message::<crate::audio::persistence::SaveUserPresetEvent>()
            .add_message::<crate::audio::persistence::DeleteUserPresetEvent>()
            .add_message::<crate::audio::persistence::CollectAndSaveEvent>()
            .add_message::<crate::audio::persistence::LoadGraphEvent>()
            .add_message::<crate::audio::persistence::ClearGraphEvent>()
            .add_message::<crate::audio::persistence::ExportEvent>()
            .add_message::<crate::audio::persistence::ExportStemsEvent>();
        app.add_plugins((
            crate::audio::backend::AudioCorePlugin,
            crate::audio::graph::AudioGraphPlugin,
            crate::audio::music::MusicPlugin,
            crate::modules::keyboard_input::logic::KeyboardMusicPlugin,
            crate::modules::universal_sequencer::UniversalSequencerPlugin,
            crate::modules::poly_synth::PolySynthPlugin,
            crate::modules::eq::EqPlugin,
            crate::modules::oscillator::OscillatorPlugin,
            crate::modules::lfo::LfoPlugin,
            UiPlugin,
        ));
        #[cfg(feature = "super-nodes")]
        app.add_plugins(crate::modules::sampler::SamplerPlugin);
        #[cfg(feature = "all_nodes")]
        app.add_plugins((
            crate::modules::sampling_recorder::SamplingRecorderPlugin,
            crate::modules::visualizer::VisualizerPlugin,
        ));

        // Running two full frames initializes and validates every Startup, Update, and PostUpdate
        // system across UiPlugin + all module visual plugins against B0001/B0002 query/resource conflicts.
        app.update();
        app.update();
    }
}
