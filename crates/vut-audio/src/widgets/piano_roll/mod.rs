//! Piano roll widget for MIDI note editing.
//!
//! Provides a grid-based note editor with keyboard display,
//! note placement, and playback position tracking.

pub mod layout;
pub mod systems;
pub mod tests;
pub mod types;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
pub use layout::*;
pub use systems::*;
pub use types::*;
use vut::{
    builder::Row,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
    widgets::{encoder::Encoder, machined_button::MachinedButton},
};

#[derive(Debug)]
pub struct PianoRoll {
    pub modifier: Modifier,
}

impl PianoRoll {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
        }
    }
}

impl Default for PianoRoll {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for PianoRoll {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for PianoRoll {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let cc_num_signal = parent.spawn(vut::signals::Signal::new(1.0)).id();
        let cc_num_encoder = Encoder::new("CC Num")
            .min(1.0)
            .max(127.0)
            .bind(cc_num_signal);

        let add_cc_signal = parent.spawn(vut::signals::Signal::new(false)).id();
        let add_cc_btn = MachinedButton::new("Add CC").bind(add_cc_signal);

        let grid_res_encoder = Encoder::new("Resolution").min(0.0).max(6.0); // 1/4, 1/8, 1/16, etc.

        let pencil_signal = parent.spawn(vut::signals::Signal::new(true)).id();
        let line_signal = parent.spawn(vut::signals::Signal::new(false)).id();
        let pencil_btn = MachinedButton::new("Pencil")
            .bind(pencil_signal)
            .start_on(true);
        let line_btn = MachinedButton::new("Line").bind(line_signal);

        let zoom_in_signal = parent.spawn(vut::signals::Signal::new(false)).id();
        let zoom_out_signal = parent.spawn(vut::signals::Signal::new(false)).id();
        let zoom_in_btn = MachinedButton::new("Zoom In").bind(zoom_in_signal);
        let zoom_out_btn = MachinedButton::new("Zoom Out").bind(zoom_out_signal);

        let top_bar = Row::new().children((
            grid_res_encoder,
            cc_num_encoder,
            add_cc_btn,
            pencil_btn,
            line_btn,
            zoom_in_btn,
            zoom_out_btn,
        ));

        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            BackgroundColor(ThemeTokens::default().resolve(&ThemedColor::BackgroundSurface)),
        ));

        self.modifier.apply(&mut cmd);

        let mut piano_roll_container_id = Entity::PLACEHOLDER;

        cmd.with_children(|b| {
            top_bar.spawn(b, env);
            b.spawn((Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                flex_grow: 1.0,
                ..default()
            },))
                .with_children(|row_b| {
                    spawn_left_column(row_b);
                    piano_roll_container_id = spawn_right_column(row_b);
                });
        });

        // Add observer for panning via drag on the piano roll container
        let id_clone = piano_roll_container_id;
        cmd.commands().entity(piano_roll_container_id).observe(
            move |trigger: On<PointerDrag>, mut q: Query<&mut PianoRollState>| {
                if let Ok(mut state) = q.get_mut(id_clone) {
                    state.offset += trigger.delta;
                }
            },
        );

        // Observe signal to add CC lane
        let cc_num_sig_clone = cc_num_signal;
        vut::signals::SignalCommandsExt::observe_signal_scoped(
            &mut cmd.commands(),
            add_cc_signal,
            piano_roll_container_id,
            move |_trigger: On<vut::signals::OnChange<bool>>,
                  mut q_state: Query<&mut PianoRollState>,
                  q_signal: Query<&vut::signals::Signal<f32>>| {
                if let Ok(mut state) = q_state.get_mut(id_clone)
                    && let Ok(sig) = q_signal.get(cc_num_sig_clone)
                {
                    let cc_num = sig.value as u8;
                    state.cc_lanes.entry(cc_num).or_insert_with(
                        audio_engine::data_model::automation::AutomationLane::default,
                    );
                }
            },
        );

        // Observe signals for tool selection
        let p_sig = pencil_signal;
        let l_sig = line_signal;

        vut::signals::SignalCommandsExt::observe_signal_scoped(
            &mut cmd.commands(),
            pencil_signal,
            piano_roll_container_id,
            move |trigger: On<vut::signals::OnChange<bool>>,
                  mut q_state: Query<&mut PianoRollState>,
                  mut commands: Commands| {
                if trigger.new_value {
                    if let Ok(mut state) = q_state.get_mut(id_clone) {
                        state.active_cc_tool = CcTool::Pencil;
                    }
                    vut::signals::SignalCommandsExt::set_signal(&mut commands, l_sig, false);
                } else if let Ok(state) = q_state.get(id_clone)
                    && state.active_cc_tool == CcTool::Pencil
                {
                    vut::signals::SignalCommandsExt::set_signal(&mut commands, p_sig, true);
                }
            },
        );

        vut::signals::SignalCommandsExt::observe_signal_scoped(
            &mut cmd.commands(),
            line_signal,
            piano_roll_container_id,
            move |trigger: On<vut::signals::OnChange<bool>>,
                  mut q_state: Query<&mut PianoRollState>,
                  mut commands: Commands| {
                if trigger.new_value {
                    if let Ok(mut state) = q_state.get_mut(id_clone) {
                        state.active_cc_tool = CcTool::Line;
                    }
                    vut::signals::SignalCommandsExt::set_signal(&mut commands, p_sig, false);
                } else if let Ok(state) = q_state.get(id_clone)
                    && state.active_cc_tool == CcTool::Line
                {
                    vut::signals::SignalCommandsExt::set_signal(&mut commands, l_sig, true);
                }
            },
        );

        vut::signals::SignalCommandsExt::observe_signal_scoped(
            &mut cmd.commands(),
            zoom_in_signal,
            piano_roll_container_id,
            move |_trigger: On<vut::signals::OnChange<bool>>,
                  mut q_state: Query<&mut PianoRollState>| {
                if let Ok(mut state) = q_state.get_mut(id_clone) {
                    state.zoom_x = (state.zoom_x * 1.2).clamp(state.min_zoom_x, state.max_zoom_x);
                    state.zoom_y = (state.zoom_y * 1.2).clamp(state.min_zoom_y, state.max_zoom_y);
                }
            },
        );

        vut::signals::SignalCommandsExt::observe_signal_scoped(
            &mut cmd.commands(),
            zoom_out_signal,
            piano_roll_container_id,
            move |_trigger: On<vut::signals::OnChange<bool>>,
                  mut q_state: Query<&mut PianoRollState>| {
                if let Ok(mut state) = q_state.get_mut(id_clone) {
                    state.zoom_x = (state.zoom_x / 1.2).clamp(state.min_zoom_x, state.max_zoom_x);
                    state.zoom_y = (state.zoom_y / 1.2).clamp(state.min_zoom_y, state.max_zoom_y);
                }
            },
        );

        cmd.id()
    }
}
