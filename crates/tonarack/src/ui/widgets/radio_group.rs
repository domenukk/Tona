use bevy::{
    prelude::*,
    ui::{Checked, UiRect},
};
use vut::Interaction;

use crate::ui::{theme::Theme, widgets::DetailElement};

/// A radio group widget for selecting one option from many.
#[derive(Component, Debug)]
pub struct RadioGroup {
    /// The display label.
    pub label: String,
    /// The parameter ID this group controls.
    pub param_name: String,
    /// The available options.
    pub options: Vec<String>,
    /// The currently selected index.
    pub selected_index: usize,
    /// The default selected index.
    pub default_index: usize,
}

/// Marker for an individual radio button in the group.
#[derive(Component, Clone, Copy, Debug)]
pub struct RadioButton {
    /// Index of this radio button.
    pub index: usize,
}

const RADIO_LABEL_FONT_SIZE: f32 = 10.0;
const RADIO_OPTION_FONT_SIZE: f32 = 9.5;
const RADIO_OPTION_PADDING_X: f32 = 7.5;
const RADIO_OPTION_PADDING_Y: f32 = 4.0;
const RADIO_CONTAINER_MARGIN_PX: f32 = 4.0;
const RADIO_LABEL_MARGIN_BOTTOM_PX: f32 = 3.0;
const RADIO_GROUP_GAP_PX: f32 = 3.0;
const RADIO_OPTION_BORDER_PX: f32 = 1.0;
const RADIO_OPTION_RADIUS_PX: f32 = 3.5;

/// Parameters for spawning a radio group widget.
#[derive(Debug)]
pub struct RadioGroupParams<'a> {
    /// The display label.
    pub label: &'a str,
    /// The parameter ID this group controls.
    pub param_name: &'a str,
    /// The available options.
    pub options: &'a [String],
    /// The initially selected index.
    pub initial_index: usize,
    /// The default selected index.
    pub default_index: usize,
}

const RADIO_GROUP_MAX_WIDTH: f32 = 256.0;

/// Spawns a radio group widget.
pub fn spawn_radio_group(commands: &mut Commands, parent: Entity, params: RadioGroupParams<'_>) {
    let RadioGroupParams {
        label,
        param_name,
        options,
        initial_index,
        default_index,
    } = params;
    commands.entity(parent).with_children(|p| {
        p.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                margin: UiRect::all(Val::Px(RADIO_CONTAINER_MARGIN_PX)),
                overflow: bevy::ui::Overflow::clip(),
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
            crate::ui::widgets::expansion::ParameterItem {
                param_name: param_name.to_string(),
                expanded_height: 0.0,
            },
        ))
        .with_children(|container| {
            container.spawn((
                Text::new(label),
                TextFont {
                    font_size: bevy::text::FontSize::Px(RADIO_LABEL_FONT_SIZE),
                    ..default()
                },
                TextColor(Theme::INK_SECONDARY),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                Node {
                    width: Val::Auto,
                    margin: UiRect::bottom(Val::Px(RADIO_LABEL_MARGIN_BOTTOM_PX)),
                    ..default()
                },
            ));

            container
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        flex_wrap: FlexWrap::Wrap,
                        justify_content: JustifyContent::Center,
                        max_width: Val::Px(RADIO_GROUP_MAX_WIDTH),
                        column_gap: Val::Px(RADIO_GROUP_GAP_PX),
                        row_gap: Val::Px(RADIO_GROUP_GAP_PX),
                        align_items: AlignItems::Center,
                        border: UiRect::ZERO,
                        ..default()
                    },
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    Transform::default(),
                    GlobalTransform::default(),
                    DetailElement,
                    RadioGroup {
                        label: label.to_string(),
                        param_name: param_name.to_string(),
                        options: options.to_vec(),
                        selected_index: initial_index,
                        default_index,
                    },
                ))
                .with_children(|row| {
                    for (i, option) in options.iter().enumerate() {
                        spawn_radio_option(row, i, option, i == initial_index);
                    }
                });
        });
    });
}

fn spawn_radio_option(
    row: &mut ChildSpawnerCommands,
    index: usize,
    option: &str,
    is_selected: bool,
) {
    let mut cmd = row.spawn((
        Node {
            padding: UiRect::axes(
                Val::Px(RADIO_OPTION_PADDING_X),
                Val::Px(RADIO_OPTION_PADDING_Y),
            ),
            border: UiRect::all(Val::Px(RADIO_OPTION_BORDER_PX)),
            border_radius: BorderRadius::all(Val::Px(RADIO_OPTION_RADIUS_PX)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BorderColor::from(if is_selected {
            Theme::CHASSIS_KEYCAP_ACTIVE
        } else {
            Theme::CHASSIS_BORDER
        }),
        BackgroundColor(if is_selected {
            Theme::CHASSIS_KEYCAP_ACTIVE
        } else {
            Theme::CHASSIS_KEYCAP
        }),
        RadioButton { index },
        Interaction::None,
        bevy::ui::FocusPolicy::Block,
        Transform::default(),
        GlobalTransform::default(),
    ));
    if is_selected {
        cmd.insert(Checked);
    }
    let icon_kind_opt = crate::ui::widgets::svg_icons::SvgIconKind::from_dsp_option_label(option);
    let fg = if is_selected {
        Theme::TEXT_PRIMARY
    } else {
        Theme::INK_PRIMARY
    };
    cmd.with_children(|btn| {
        if let Some(icon_kind) = icon_kind_opt {
            let icon_ent = crate::ui::widgets::svg_icons::spawn_svg_icon(btn, icon_kind, 11.0, fg);
            if is_selected {
                btn.commands()
                    .entity(icon_ent)
                    .insert(crate::ui::theme::FixedThemeSurface);
            }
            btn.spawn((
                Node {
                    width: Val::Px(3.5),
                    ..default()
                },
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
        }
        btn.spawn((
            Text::new(option),
            TextFont {
                font_size: bevy::text::FontSize::Px(RADIO_OPTION_FONT_SIZE),
                ..default()
            },
            TextLayout::no_wrap(),
            TextColor(fg),
            Node {
                width: Val::Auto,
                ..default()
            },
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
        ));
    });
}

type RadioVisualLeafQueries<'w, 's> = (
    Query<'w, 's, &'static mut TextColor>,
    Query<'w, 's, &'static mut crate::ui::widgets::svg_icons::SvgIcon>,
);

/// Updates radio group visuals when selection or workspace theme changes.
pub fn update_radio_visuals(
    theme_mode: Option<Res<crate::ui::theme::WorkspaceThemeMode>>,
    changed_groups: Query<(Entity, &RadioGroup), Changed<RadioGroup>>,
    all_groups: Query<(Entity, &RadioGroup)>,
    children_query: Query<&Children>,
    mut node_query: Query<(&mut BackgroundColor, &Children, Option<&mut BorderColor>)>,
    (mut text_query, mut icon_query): RadioVisualLeafQueries,
    mut commands: Commands,
) {
    let theme_switched = theme_mode.as_ref().is_some_and(DetectChanges::is_changed);
    if !theme_switched && changed_groups.is_empty() {
        return;
    }
    let palette = crate::ui::theme::WorkspaceThemeMode::resolve(theme_mode.as_deref()).palette();

    let apply_group =
        |group_entity: Entity,
         group: &RadioGroup,
         commands: &mut Commands,
         node_query: &mut Query<(&mut BackgroundColor, &Children, Option<&mut BorderColor>)>,
         text_query: &mut Query<&mut TextColor>,
         icon_query: &mut Query<&mut crate::ui::widgets::svg_icons::SvgIcon>| {
            if let Ok(children) = children_query.get(group_entity) {
                for (i, child) in children.iter().enumerate() {
                    if let Ok((mut bg, btn_children, border_opt)) = node_query.get_mut(child) {
                        let is_selected = i == group.selected_index;
                        if is_selected {
                            commands.entity(child).insert(Checked);
                        } else {
                            commands.entity(child).remove::<Checked>();
                        }
                        *bg = BackgroundColor(if is_selected {
                            palette.chassis_keycap_active
                        } else {
                            palette.chassis_keycap
                        });
                        if let Some(mut border) = border_opt {
                            *border = BorderColor::from(if is_selected {
                                palette.chassis_keycap_active
                            } else {
                                palette.chassis_border
                            });
                        }
                        let fg = if is_selected {
                            palette.chassis_keycap_active_text
                        } else {
                            palette.ink_primary
                        };
                        for &btn_child in btn_children {
                            if let Ok(mut text_color) = text_query.get_mut(btn_child) {
                                *text_color = TextColor(fg);
                            }
                            if let Ok(mut svg) = icon_query.get_mut(btn_child)
                                && svg.color != fg
                            {
                                svg.color = fg;
                            }
                        }
                    }
                }
            }
        };

    if theme_switched {
        for (e, g) in &all_groups {
            apply_group(
                e,
                g,
                &mut commands,
                &mut node_query,
                &mut text_query,
                &mut icon_query,
            );
        }
    } else {
        for (e, g) in &changed_groups {
            apply_group(
                e,
                g,
                &mut commands,
                &mut node_query,
                &mut text_query,
                &mut icon_query,
            );
        }
    }
}

use crate::audio::graph::NodeId;

/// Restores radio values from persisted state.
pub fn restore_radio_values(
    mut groups: Query<(&mut RadioGroup, &ChildOf), Added<RadioGroup>>,
    parents: Query<&ChildOf>,
    node_id_query: Query<&NodeId>,
    tonarack_state: Res<crate::core::state::TonaRackState>,
) {
    for (mut group, parent) in &mut groups {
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
                node_data.state.get_parameter(&group.param_name)
        {
            group.selected_index = val as usize;
            // Clamp to bounds just in case
            if group.selected_index >= group.options.len() {
                group.selected_index = group.options.len().saturating_sub(1);
            }
        }
    }
}

/// Syncs user-changed radio parameters to the backend without echoing state-driven updates.
pub fn handle_radio_parameter_updates(
    groups: Query<(Ref<RadioGroup>, &ChildOf), Changed<RadioGroup>>,
    parent_query: Query<&ChildOf>,
    node_id_query: Query<&crate::audio::graph::NodeId>,
    tonarack_state: Option<Res<crate::core::state::TonaRackState>>,
    mut app_events: MessageWriter<crate::core::events::AppEvent>,
) {
    const RADIO_EPS: f32 = 0.001;
    const MAX_PARENT_HOPS: usize = 6;

    for (group, parent) in groups.iter() {
        if group.is_added() {
            continue;
        }
        let target_val = group.selected_index as f32;
        let mut current = parent.0;
        for _ in 0..MAX_PARENT_HOPS {
            if let Ok(node_id) = node_id_query.get(current) {
                let already_synced = tonarack_state
                    .as_ref()
                    .and_then(|st| st.nodes.get(&node_id.0))
                    .and_then(|nd| nd.state.get_parameter(&group.param_name))
                    .is_some_and(|dv| {
                        matches!(dv, audio_engine::graph::DataValue::Control(v) if (v - target_val).abs() <= RADIO_EPS)
                    });
                if !already_synced {
                    app_events.write(crate::core::events::AppEvent::ParameterChange {
                        node_id: node_id.0,
                        param_name: group.param_name.clone(),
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

/// Plugin for registering radio group systems.
#[derive(Debug)]
/// Plugin for Radio Group widgets.
pub struct RadioGroupPlugin;

impl Plugin for RadioGroupPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                restore_radio_values,
                handle_radio_interactions.before(crate::ui::interaction::handle_interactions),
                update_radio_visuals,
                handle_radio_parameter_updates,
            )
                .chain(),
        );
    }
}

type RadioButtonQueryData = (&'static Interaction, &'static RadioButton, &'static ChildOf);
type RadioButtonQueryFilter = (Changed<Interaction>, With<RadioButton>);

/// Handles radio button click interactions, updating the parent `RadioGroup`.
pub fn handle_radio_interactions(
    buttons: Query<RadioButtonQueryData, RadioButtonQueryFilter>,
    mut groups: Query<&mut RadioGroup>,
) {
    for (interaction, radio_button, child_of) in &buttons {
        if *interaction == Interaction::Pressed
            && let Ok(mut group) = groups.get_mut(child_of.0)
            && group.selected_index != radio_button.index
        {
            group.selected_index = radio_button.index;
        }
    }
}
