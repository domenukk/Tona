use bevy::prelude::*;

#[derive(Debug)]
/// Plugin for registering and initializing app resources.
pub struct ResourcesPlugin;

impl Plugin for ResourcesPlugin {
    fn build(&self, app: &mut App) {
        // Register shared resources
        app.add_message::<crate::core::events::AppEvent>()
            .add_systems(
                Update,
                (
                    crate::core::handlers::handle_app_events
                        .after(crate::ui::widgets::knob::handle_knob_parameter_updates)
                        .after(crate::ui::widgets::toggle::handle_toggle_parameter_updates)
                        .after(crate::ui::widgets::radio_group::handle_radio_parameter_updates)
                        .after(crate::ui::widgets::xy_pad::handle_xy_pad_parameter_updates)
                        .after(crate::ui::widgets::synth_pad::handle_synth_patch_buttons)
                        .after(crate::ui::widgets::synth_pad::handle_synth_morph_pad_updates)
                        .after(crate::ui::widgets::fm_panel::handle_fm_preset_interactions)
                        .after(crate::ui::widgets::fm_panel::handle_fm_algo_buttons)
                        .after(crate::ui::widgets::blocks_lens::handle_node_seed_and_snap_actions),
                    crate::core::handlers::handle_parameter_interaction_events,
                ),
            );
    }
}
