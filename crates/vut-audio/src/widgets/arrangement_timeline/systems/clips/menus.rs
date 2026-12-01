use bevy::prelude::*;
use vut::{
    Button, Widget,
    environment::VutEnvironment,
    portal::{PortalAnchor, PortalAnchorMarker, PortalContent},
    theme::{ThemeTokens, ThemedColor},
};

use super::TimelineClipOverlay;
use crate::widgets::{
    arrangement_timeline::{
        events::{
            BounceSelection, CrossfadeClips, FlattenComp, NormalizeClip, QuantizeAudio,
            SeparateStemsEvent, SplitClip,
        },
        types::{ArrangementTimelineState, PlaybackPosition, TimeStretchAlgorithm},
    },
    pitch_editor::PitchEditor,
};

const MODAL_PADDING_PX: f32 = 16.0;
const MENU_PADDING_PX: f32 = 4.0;
const ITEM_PAD_X_PX: f32 = 8.0;
const ITEM_PAD_Y_PX: f32 = 4.0;
const DIALOG_ROW_MARGIN_TOP_PX: f32 = 10.0;
const DIALOG_FONT_PX: f32 = 14.0;
const ITEM_FONT_PX: f32 = 12.0;
const PITCH_MODAL_SIZE_PCT: f32 = 90.0;
const BACKDROP_ALPHA: f32 = 0.5;
const PITCH_BACKDROP_ALPHA: f32 = 0.8;
const QUANTIZE_GRID_BEATS: f64 = 0.25;

fn menu_button_node() -> Node {
    Node {
        padding: UiRect::axes(Val::Px(ITEM_PAD_X_PX), Val::Px(ITEM_PAD_Y_PX)),
        ..default()
    }
}

fn spawn_menu_label(btn: &mut bevy::ecs::hierarchy::ChildSpawnerCommands, label: &str) {
    btn.spawn((
        Text::new(label),
        TextFont {
            font_size: bevy::text::FontSize::Px(ITEM_FONT_PX),
            ..default()
        },
    ));
}

pub(super) fn spawn_flatten_confirm_modal(
    parent: &mut bevy::ecs::hierarchy::ChildSpawnerCommands,
    theme: &ThemeTokens,
    timeline_entity: Entity,
    clip_index: usize,
) -> Entity {
    let dialog_anchor = parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            TimelineClipOverlay,
        ))
        .id();

    let mut commands = parent.commands();
    let dialog_portal = commands
        .spawn((
            PortalContent {
                anchor_entity: dialog_anchor,
            },
            Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(MODAL_PADDING_PX)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, BACKDROP_ALPHA)),
            ZIndex(vut::portal::Z_MODAL),
            Name::new("FlattenConfirmModal"),
            TimelineClipOverlay,
        ))
        .id();

    commands.entity(dialog_anchor).insert(PortalAnchorMarker {
        portal_entity: dialog_portal,
        anchor: PortalAnchor::Centered,
    });

    let surface_container = theme.surface_container;
    let outline = theme.outline;
    commands.entity(dialog_portal).with_children(|backdrop| {
        backdrop
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(MODAL_PADDING_PX)),
                    ..default()
                },
                BackgroundColor(surface_container),
                BorderColor::all(outline),
            ))
            .with_children(|content| {
                content.spawn((
                    Text::new("Are you sure you want to flatten?"),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(DIALOG_FONT_PX),
                        ..default()
                    },
                ));

                content
                    .spawn(Node {
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        margin: UiRect::top(Val::Px(DIALOG_ROW_MARGIN_TOP_PX)),
                        ..default()
                    })
                    .with_children(|btn_row| {
                        btn_row
                            .spawn((Button, menu_button_node()))
                            .observe(
                                move |_trigger: On<PointerClick>,
                                      q_state: Query<&ArrangementTimelineState>,
                                      mut cmd: Commands,
                                      mut q_node: Query<&mut Node>| {
                                    if let Ok(state) = q_state.get(timeline_entity)
                                        && let Some(clip) = state.clips.get(clip_index)
                                    {
                                        cmd.trigger(FlattenComp {
                                            target: timeline_entity,
                                            track_index: clip.track_index,
                                        });
                                    }
                                    if let Ok(mut node) = q_node.get_mut(dialog_portal)
                                        && node.as_ref().display != Display::None
                                    {
                                        node.display = Display::None;
                                    }
                                },
                            )
                            .with_children(|btn| spawn_menu_label(btn, "Yes"));

                        btn_row
                            .spawn((Button, menu_button_node()))
                            .observe(
                                move |_trigger: On<PointerClick>, mut q_node: Query<&mut Node>| {
                                    if let Ok(mut node) = q_node.get_mut(dialog_portal)
                                        && node.as_ref().display != Display::None
                                    {
                                        node.display = Display::None;
                                    }
                                },
                            )
                            .with_children(|btn| spawn_menu_label(btn, "No"));
                    });
            });
    });

    dialog_portal
}

pub(super) fn spawn_pitch_editor_modal(
    parent: &mut bevy::ecs::hierarchy::ChildSpawnerCommands,
    theme: &ThemeTokens,
    clip_index: usize,
) -> Entity {
    let anchor = parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            TimelineClipOverlay,
        ))
        .id();

    let mut commands = parent.commands();
    let portal = commands
        .spawn((
            PortalContent {
                anchor_entity: anchor,
            },
            Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                flex_direction: FlexDirection::Column,
                width: Val::Percent(PITCH_MODAL_SIZE_PCT),
                height: Val::Percent(PITCH_MODAL_SIZE_PCT),
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, PITCH_BACKDROP_ALPHA)),
            ZIndex(vut::portal::Z_MODAL),
            Name::new("PitchEditorModal"),
            TimelineClipOverlay,
        ))
        .id();

    commands.entity(anchor).insert(PortalAnchorMarker {
        portal_entity: portal,
        anchor: PortalAnchor::Centered,
    });

    let surface_container = theme.surface_container;
    let outline = theme.outline;
    commands.entity(portal).with_children(|backdrop| {
        backdrop
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(MODAL_PADDING_PX)),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                BackgroundColor(surface_container),
                BorderColor::all(outline),
            ))
            .with_children(|content| {
                content
                    .spawn((
                        Button,
                        Node {
                            padding: UiRect::axes(Val::Px(ITEM_PAD_X_PX), Val::Px(ITEM_PAD_Y_PX)),
                            align_self: AlignSelf::FlexEnd,
                            ..default()
                        },
                    ))
                    .observe(
                        move |_trigger: On<PointerClick>, mut q_node: Query<&mut Node>| {
                            if let Ok(mut node) = q_node.get_mut(portal)
                                && node.as_ref().display != Display::None
                            {
                                node.display = Display::None;
                            }
                        },
                    )
                    .with_children(|btn| spawn_menu_label(btn, "Close"));

                PitchEditor::new()
                    .clip_index(Some(clip_index))
                    .spawn(content, &VutEnvironment::default());
            });
    });

    portal
}

pub(super) fn spawn_clip_context_menu(
    commands: &mut Commands,
    theme: &ThemeTokens,
    clip_entity_id: Entity,
    timeline_entity: Entity,
    clip_index: usize,
    dialog_portal: Entity,
    pitch_editor_portal: Entity,
) -> Entity {
    let portal_content = commands
        .spawn((
            PortalContent {
                anchor_entity: clip_entity_id,
            },
            Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(MENU_PADDING_PX)),
                ..default()
            },
            BackgroundColor(theme.surface_container),
            ThemedColor::BackgroundSurfaceContainer,
            BorderColor::all(theme.outline),
            ZIndex(vut::portal::Z_CONTEXT_MENU),
            Name::new("ClipContextMenu"),
            TimelineClipOverlay,
        ))
        .id();

    commands.entity(portal_content).with_children(|menu| {
        menu.spawn((Button, menu_button_node()))
            .observe(
                move |_trigger: On<PointerClick>,
                      mut cmd: Commands,
                      q_state: Query<&PlaybackPosition>| {
                    if let Ok(playback_pos) = q_state.get(timeline_entity) {
                        cmd.entity(timeline_entity)
                            .trigger(move |entity| SplitClip {
                                target: entity,
                                clip_index,
                                beat: playback_pos.0,
                            });
                    }
                },
            )
            .with_children(|btn| spawn_menu_label(btn, "Split"));

        menu.spawn((Button, menu_button_node()))
            .observe(move |_trigger: On<PointerClick>, mut cmd: Commands| {
                cmd.entity(timeline_entity)
                    .trigger(move |entity| CrossfadeClips {
                        target: entity,
                        clip_index,
                    });
            })
            .with_children(|btn| spawn_menu_label(btn, "Crossfade"));

        menu.spawn((Button, menu_button_node()))
            .observe(move |_trigger: On<PointerClick>, mut cmd: Commands| {
                cmd.entity(timeline_entity)
                    .trigger(move |entity| QuantizeAudio {
                        target: entity,
                        clip_index,
                    });
            })
            .with_children(|btn| spawn_menu_label(btn, "Quantize"));

        menu.spawn((Button, menu_button_node()))
            .observe(
                move |_trigger: On<PointerClick>,
                      mut q_state: Query<&mut ArrangementTimelineState>| {
                    if let Ok(mut state) = q_state.get_mut(timeline_entity)
                        && clip_index < state.clips.len()
                    {
                        state.clips.remove(clip_index);
                    }
                },
            )
            .with_children(|btn| spawn_menu_label(btn, "Delete"));

        menu.spawn((Button, menu_button_node()))
            .observe(
                move |_trigger: On<PointerClick>,
                      mut q_state: Query<&mut ArrangementTimelineState>| {
                    if let Ok(mut state) = q_state.get_mut(timeline_entity)
                        && clip_index < state.clips.len()
                    {
                        let mut new_clip = state.clips[clip_index].clone();
                        new_clip.start_beat += new_clip.duration_beats;
                        state.clips.push(new_clip);
                    }
                },
            )
            .with_children(|btn| spawn_menu_label(btn, "Duplicate"));

        menu.spawn((Button, menu_button_node()))
            .observe(
                move |_trigger: On<PointerClick>,
                      mut q_state: Query<&mut ArrangementTimelineState>| {
                    if let Ok(mut state) = q_state.get_mut(timeline_entity)
                        && clip_index < state.clips.len()
                    {
                        state.clips[clip_index].is_reversed = !state.clips[clip_index].is_reversed;
                    }
                },
            )
            .with_children(|btn| spawn_menu_label(btn, "Reverse"));

        menu.spawn((Button, menu_button_node()))
            .observe(move |_trigger: On<PointerClick>, mut cmd: Commands| {
                cmd.entity(timeline_entity)
                    .trigger(move |entity| NormalizeClip {
                        target: entity,
                        clip_index,
                    });
            })
            .with_children(|btn| spawn_menu_label(btn, "Normalize"));

        menu.spawn((Button, menu_button_node()))
            .observe(move |_trigger: On<PointerClick>, mut cmd: Commands| {
                cmd.entity(timeline_entity)
                    .trigger(move |entity| SeparateStemsEvent {
                        target: entity,
                        clip_index,
                    });
            })
            .with_children(|btn| spawn_menu_label(btn, "Separate Stems"));

        menu.spawn((Button, menu_button_node()))
            .observe(move |_trigger: On<PointerClick>, mut cmd: Commands| {
                cmd.entity(timeline_entity)
                    .trigger(move |entity| BounceSelection {
                        target: entity,
                        clip_index,
                    });
            })
            .with_children(|btn| spawn_menu_label(btn, "Bounce Selection"));

        menu.spawn((Button, menu_button_node()))
            .observe(
                move |_trigger: On<PointerClick>, mut q_node: Query<&mut Node>| {
                    if let Ok(mut node) = q_node.get_mut(pitch_editor_portal)
                        && node.as_ref().display != Display::Flex
                    {
                        node.display = Display::Flex;
                    }
                    if let Ok(mut node) = q_node.get_mut(portal_content)
                        && node.as_ref().display != Display::None
                    {
                        node.display = Display::None;
                    }
                },
            )
            .with_children(|btn| spawn_menu_label(btn, "Edit Pitch"));

        menu.spawn((Button, menu_button_node()))
            .observe(
                move |_trigger: On<PointerClick>, mut q_node: Query<&mut Node>| {
                    if let Ok(mut node) = q_node.get_mut(dialog_portal)
                        && node.as_ref().display != Display::Flex
                    {
                        node.display = Display::Flex;
                    }
                    if let Ok(mut node) = q_node.get_mut(portal_content)
                        && node.as_ref().display != Display::None
                    {
                        node.display = Display::None;
                    }
                },
            )
            .with_children(|btn| spawn_menu_label(btn, "Flatten Comp"));

        for (label, algorithm) in [
            ("Alg: Beats", TimeStretchAlgorithm::Beats),
            ("Alg: Tones", TimeStretchAlgorithm::Tones),
            ("Alg: Re-Pitch", TimeStretchAlgorithm::RePitch),
        ] {
            menu.spawn((Button, menu_button_node()))
                .observe(
                    move |_trigger: On<PointerClick>,
                          mut q_state: Query<&mut ArrangementTimelineState>| {
                        if let Ok(mut state) = q_state.get_mut(timeline_entity)
                            && clip_index < state.clips.len()
                            && state.as_ref().clips[clip_index].stretch_algorithm != algorithm
                        {
                            state.clips[clip_index].stretch_algorithm = algorithm;
                        }
                    },
                )
                .with_children(|btn| spawn_menu_label(btn, label));
        }

        menu.spawn((Button, menu_button_node()))
            .observe(
                move |_trigger: On<PointerClick>,
                      mut q_state: Query<&mut ArrangementTimelineState>| {
                    if let Ok(mut state) = q_state.get_mut(timeline_entity)
                        && clip_index < state.clips.len()
                    {
                        for marker in &mut state.clips[clip_index].warp_markers {
                            marker.beat =
                                (marker.beat / QUANTIZE_GRID_BEATS).round() * QUANTIZE_GRID_BEATS;
                        }
                    }
                },
            )
            .with_children(|btn| spawn_menu_label(btn, "Audio Quantize"));
    });

    portal_content
}
