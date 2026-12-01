use bevy::{
    prelude::*,
    ui::{FocusPolicy, UiRect},
};
use vut::Interaction;

use crate::ui::{theme::Theme, widgets::DetailElement};

/// A toggle switch widget.
#[derive(Component, Debug)]
pub struct Toggle {
    /// The display label.
    pub label: String,
    /// The parameter ID this toggle controls.
    pub param_name: String,
    /// The current state.
    pub value: bool,
    /// The default state.
    pub default_value: bool,
}

/// Helper marker for the toggle handle (the moving part).
#[derive(Component, Debug)]
pub struct ToggleHandle;

const TOGGLE_TRACK_WIDTH: f32 = 34.0;
const TOGGLE_TRACK_HEIGHT: f32 = 18.0;
const TOGGLE_HANDLE_SIZE: f32 = 12.0;
const TOGGLE_LABEL_FONT_SIZE: f32 = 10.0;
const TOGGLE_CONTAINER_WIDTH_PX: f32 = 58.0;
const TOGGLE_CONTAINER_MARGIN_PX: f32 = 3.0;
const TOGGLE_ROW_GAP_PX: f32 = 3.0;
const TOGGLE_TRACK_PAD_PX: f32 = 2.0;
const TOGGLE_TRACK_BORDER_PX: f32 = 1.0;
const TOGGLE_TRACK_RADIUS_PX: f32 = 9.0;
const TOGGLE_HANDLE_RADIUS_PCT: f32 = 50.0;

/// Spawns a toggle widget.
pub fn spawn_toggle(
    commands: &mut Commands,
    parent: Entity,
    label: &str,
    param_name: &str,
    initial: bool,
    default_value: bool,
) {
    let (justify, bg_color, border_color, handle_color) = toggle_colors(initial);
    let display_label = crate::ui::widgets::knob::format_knob_label(label);

    commands.entity(parent).with_children(|p| {
        p.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(TOGGLE_ROW_GAP_PX),
                width: Val::Px(TOGGLE_CONTAINER_WIDTH_PX),
                margin: UiRect::all(Val::Px(TOGGLE_CONTAINER_MARGIN_PX)),
                overflow: bevy::ui::Overflow::clip(),
                ..default()
            },
            Pickable::IGNORE,
            FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
            crate::ui::widgets::expansion::ParameterItem {
                param_name: param_name.to_string(),
                expanded_height: 0.0,
            },
        ))
        .with_children(|container| {
            spawn_toggle_track(
                container,
                ToggleTrackParams {
                    label,
                    param_name,
                    initial,
                    default_value,
                    justify,
                    bg_color,
                    border_color,
                    handle_color,
                },
            );

            container.spawn((
                Text::new(display_label),
                TextFont {
                    font_size: bevy::text::FontSize::Px(TOGGLE_LABEL_FONT_SIZE),
                    ..default()
                },
                TextLayout::no_wrap(),
                TextColor(Theme::INK_PRIMARY),
                Node {
                    width: Val::Auto,
                    ..default()
                },
                Pickable::IGNORE,
                FocusPolicy::Pass,
            ));
        });
    });
}

const fn toggle_colors_with_palette(
    is_on: bool,
    palette: &crate::ui::theme::ThemePalette,
) -> (JustifyContent, Color, Color, Color) {
    if is_on {
        (
            JustifyContent::FlexEnd,
            palette.chassis_keycap_active,
            palette.chassis_keycap_active,
            Theme::ACCENT_PRIMARY,
        )
    } else {
        (
            JustifyContent::FlexStart,
            palette.chassis_keycap,
            palette.chassis_border,
            palette.ink_primary,
        )
    }
}

const fn toggle_colors(is_on: bool) -> (JustifyContent, Color, Color, Color) {
    toggle_colors_with_palette(is_on, &crate::ui::theme::ThemePalette::LIGHT)
}

/// Parameters for spawning a toggle track.
struct ToggleTrackParams<'a> {
    label: &'a str,
    param_name: &'a str,
    initial: bool,
    default_value: bool,
    justify: JustifyContent,
    bg_color: Color,
    border_color: Color,
    handle_color: Color,
}

fn spawn_toggle_track(container: &mut ChildSpawnerCommands, params: ToggleTrackParams<'_>) {
    let ToggleTrackParams {
        label,
        param_name,
        initial,
        default_value,
        justify,
        bg_color,
        border_color,
        handle_color,
    } = params;
    container
        .spawn((
            Node {
                width: Val::Px(TOGGLE_TRACK_WIDTH),
                height: Val::Px(TOGGLE_TRACK_HEIGHT),
                padding: UiRect::all(Val::Px(TOGGLE_TRACK_PAD_PX)),
                border: UiRect::all(Val::Px(TOGGLE_TRACK_BORDER_PX)),
                justify_content: justify,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(Val::Px(TOGGLE_TRACK_RADIUS_PX)),
                ..default()
            },
            BorderColor::from(border_color),
            BackgroundColor(bg_color),
            DetailElement,
            Toggle {
                label: label.to_string(),
                param_name: param_name.to_string(),
                value: initial,
                default_value,
            },
            Interaction::None,
            FocusPolicy::Block,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .with_children(|track| {
            track.spawn((
                Node {
                    width: Val::Px(TOGGLE_HANDLE_SIZE),
                    height: Val::Px(TOGGLE_HANDLE_SIZE),
                    border_radius: BorderRadius::all(Val::Percent(TOGGLE_HANDLE_RADIUS_PCT)),
                    ..default()
                },
                Pickable::IGNORE,
                FocusPolicy::Pass,
                BackgroundColor(handle_color),
                ToggleHandle,
            ));
        });
}

type ToggleQueryData = (&'static Interaction, &'static mut Toggle);
type ToggleQueryFilter = (Changed<Interaction>, With<Toggle>);
type TogglesQuery<'w, 's> = Query<'w, 's, ToggleQueryData, ToggleQueryFilter>;

/// Handles toggle interactions (click to swap).
/// Only toggles on the transition to `Pressed` (via `Changed<Interaction>` filter)
/// which fires once per click, preventing rapid on/off flipping while held.
pub fn handle_toggle_interactions(mut toggles: TogglesQuery) {
    for (interaction, mut toggle) in &mut toggles {
        if *interaction == Interaction::Pressed {
            toggle.value = !toggle.value;
        }
    }
}

/// Updates toggle visuals when value or workspace theme changes.
pub fn update_toggle_visuals_robust(
    theme_mode: Option<Res<crate::ui::theme::WorkspaceThemeMode>>,
    toggles: Query<(Entity, &Toggle, &Children), Changed<Toggle>>,
    all_toggles: Query<(Entity, &Toggle, &Children)>,
    mut node_query: Query<&mut Node>,
    mut bg_query: Query<&mut BackgroundColor>,
    mut border_query: Query<&mut BorderColor>,
    handle_query: Query<Entity, With<ToggleHandle>>,
) {
    let theme_switched = theme_mode.as_ref().is_some_and(DetectChanges::is_changed);
    if !theme_switched && toggles.is_empty() {
        return;
    }
    let palette = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref()).palette();
    let apply_one = |entity: Entity,
                     toggle: &Toggle,
                     children: &Children,
                     node_query: &mut Query<&mut Node>,
                     bg_query: &mut Query<&mut BackgroundColor>,
                     border_query: &mut Query<&mut BorderColor>| {
        let (justify, bg_color, border_color, handle_color) =
            toggle_colors_with_palette(toggle.value, &palette);
        if let Ok(mut node) = node_query.get_mut(entity) {
            node.justify_content = justify;
        }
        if let Ok(mut bg) = bg_query.get_mut(entity) {
            *bg = BackgroundColor(bg_color);
        }
        if let Ok(mut border) = border_query.get_mut(entity) {
            *border = BorderColor::from(border_color);
        }
        for child in children.iter() {
            if handle_query.contains(child)
                && let Ok(mut bg) = bg_query.get_mut(child)
            {
                *bg = BackgroundColor(handle_color);
            }
        }
    };
    if theme_switched {
        for (entity, toggle, children) in all_toggles.iter() {
            apply_one(
                entity,
                toggle,
                children,
                &mut node_query,
                &mut bg_query,
                &mut border_query,
            );
        }
    } else {
        for (entity, toggle, children) in toggles.iter() {
            apply_one(
                entity,
                toggle,
                children,
                &mut node_query,
                &mut bg_query,
                &mut border_query,
            );
        }
    }
}

use crate::audio::graph::NodeId;

/// Restores toggle values from persisted state.
pub fn restore_toggle_values(
    mut toggles: Query<(&mut Toggle, &ChildOf), Added<Toggle>>,
    parents: Query<&ChildOf>,
    node_id_query: Query<&NodeId>,
    tonarack_state: Res<crate::core::state::TonaRackState>,
) {
    for (mut toggle, parent) in &mut toggles {
        let mut current = parent.0;
        let mut target_node_id = None;

        for _ in 0..10 {
            if let Ok(node_id) = node_id_query.get(current) {
                target_node_id = Some(node_id.0);
                break;
            }
            if let Ok(next_parent) = parents.get(current) {
                current = next_parent.0;
            } else {
                break;
            }
        }

        if let Some(uuid) = target_node_id
            && let Some(node_data) = tonarack_state.nodes.get(&uuid)
            && let Some(audio_engine::graph::DataValue::Control(val)) =
                node_data.state.get_parameter(&toggle.param_name)
        {
            toggle.value = val > 0.5;
        }
    }
}

/// Syncs user-changed toggle parameters to the backend without echoing state-driven updates.
pub fn handle_toggle_parameter_updates(
    toggles: Query<(Ref<Toggle>, &ChildOf), Changed<Toggle>>,
    parent_query: Query<&ChildOf>,
    node_id_query: Query<&crate::audio::graph::NodeId>,
    tonarack_state: Option<Res<crate::core::state::TonaRackState>>,
    mut app_events: MessageWriter<crate::core::events::AppEvent>,
) {
    const TOGGLE_EPS: f32 = 0.001;
    const MAX_PARENT_HOPS: usize = 6;

    for (toggle, parent) in toggles.iter() {
        if toggle.is_added() {
            continue;
        }
        let target_val = if toggle.value { 1.0 } else { 0.0 };
        let mut current = parent.0;
        for _ in 0..MAX_PARENT_HOPS {
            if let Ok(node_id) = node_id_query.get(current) {
                let already_synced = tonarack_state
                    .as_ref()
                    .and_then(|st| st.nodes.get(&node_id.0))
                    .and_then(|nd| nd.state.get_parameter(&toggle.param_name))
                    .is_some_and(|dv| {
                        matches!(dv, audio_engine::graph::DataValue::Control(v) if (v - target_val).abs() <= TOGGLE_EPS)
                    });
                if !already_synced {
                    app_events.write(crate::core::events::AppEvent::ParameterChange {
                        node_id: node_id.0,
                        param_name: toggle.param_name.clone(),
                        value: target_val,
                    });
                }
                break;
            }
            if let Ok(parent) = parent_query.get(current) {
                current = parent.0;
            } else {
                break;
            }
        }
    }
}

/// Plugin for registering toggle systems.
#[derive(Debug)]
/// Plugin for Toggle widgets.
pub struct TogglePlugin;

impl Plugin for TogglePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                restore_toggle_values,
                handle_toggle_interactions.before(crate::ui::interaction::handle_interactions),
                update_toggle_visuals_robust,
                handle_toggle_parameter_updates,
            )
                .chain(),
        );
    }
}
