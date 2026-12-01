use bevy::prelude::*;
use vut::{
    Button, Interaction,
    portal::{PortalAnchor, PortalAnchorMarker, PortalContent},
    theme::{ThemeTokens, ThemedColor},
};

use crate::widgets::arrangement_timeline::{
    components::{RecordingTrackHeader, TrackHeader, TrackHeadersContent, TrackRecordButton},
    events::{BounceTrack, FreezeTrack, GhostCablePayload, ToggleTrackRecording, TrackSelected},
    types::ArrangementTimelineState,
};

// Helper function used in render_track_headers
fn despawn_recursive(entity: Entity, commands: &mut Commands, children_q: &Query<&Children>) {
    if let Ok(children) = children_q.get(entity) {
        for child in children.iter() {
            despawn_recursive(child, commands, children_q);
        }
    }
    commands.entity(entity).try_despawn();
}

pub fn render_track_headers(
    mut commands: Commands,
    timeline_q: Query<(Entity, &ArrangementTimelineState), Changed<ArrangementTimelineState>>,
    headers_q: Query<Entity, With<TrackHeadersContent>>,
    children_q: Query<&Children>,
) {
    let Some(headers_container_id) = headers_q.iter().next() else {
        return;
    };

    for (timeline_entity, state) in &timeline_q {
        if let Ok(children) = children_q.get(headers_container_id) {
            for child in children.iter() {
                despawn_recursive(child, &mut commands, &children_q);
            }
        }

        commands.entity(headers_container_id).with_children(|parent| {
            for (i, track) in state.tracks.iter().enumerate() {
                let track_header_id = parent.spawn((
                    Node {
                        height: Val::Px(track.height),
                        width: Val::Percent(100.0),
                        border: if track.is_recording { UiRect::all(Val::Px(2.0)) } else { UiRect::bottom(Val::Px(1.0)) },
                        flex_direction: FlexDirection::Column,
                        ..default()
                    },
                    BorderColor::all(if track.is_recording { ThemeTokens::default().error } else { ThemeTokens::default().outline }),
                    BackgroundColor(track.color),
                    Interaction::default(),
                    TrackHeader(i),
                )).id();

                if track.is_recording {
                    parent.commands().entity(track_header_id).insert(RecordingTrackHeader);
                }

                let portal_content = parent
                    .commands()
                    .spawn((
                        PortalContent {
                            anchor_entity: track_header_id,
                        },
                        Node {
                            position_type: PositionType::Absolute,
                            display: Display::None,
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(4.0)),
                            ..default()
                        },
                    ))
                    .insert((BackgroundColor(ThemeTokens::default().surface_container), ThemedColor::BackgroundSurfaceContainer))
                    .insert(BorderColor::all(ThemeTokens::default().outline))
                    .insert(ZIndex(vut::portal::Z_CONTEXT_MENU))
                    .insert(Name::new("TrackHeaderContextMenu"))
                    .with_children(|menu| {
                        menu.spawn((
                            Button,
                            Node {
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                                ..default()
                            },
                        ))
                        .observe(move |_trigger: On<PointerClick>, mut q_state: Query<&mut ArrangementTimelineState>| {
                            if let Ok(mut state) = q_state.get_mut(timeline_entity)
                                && i < state.tracks.len()
                            {
                                state.tracks[i].name = format!("{} (Renamed)", state.tracks[i].name);
                            }
                        })
                        .with_children(|btn| {
                            btn.spawn((Text::new("Rename"), TextFont { font_size: bevy::text::FontSize::Px(12.0), ..default() }));
                        });

                        menu.spawn((
                            Button,
                            Node {
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                                ..default()
                            },
                        ))
                        .observe(move |_trigger: On<PointerClick>, mut q_state: Query<&mut ArrangementTimelineState>| {
                            if let Ok(mut state) = q_state.get_mut(timeline_entity)
                                && i < state.tracks.len()
                            {
                                state.tracks.remove(i);

                                let mut j = 0;
                                while j < state.clips.len() {
                                    if state.clips[j].track_index == i {
                                        state.clips.remove(j);
                                    } else {
                                        if state.clips[j].track_index > i {
                                            state.clips[j].track_index -= 1;
                                        }
                                        j += 1;
                                    }
                                }

                                if i < state.track_comping.len() {
                                    state.track_comping.remove(i);
                                }
                            }
                        })
                        .with_children(|btn| {
                            btn.spawn((Text::new("Delete"), TextFont { font_size: bevy::text::FontSize::Px(12.0), ..default() }));
                        });

                        menu.spawn((
                            Button,
                            Node {
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                                ..default()
                            },
                        ))
                        .observe(move |_trigger: On<PointerClick>, mut q_state: Query<&mut ArrangementTimelineState>| {
                            if let Ok(mut state) = q_state.get_mut(timeline_entity)
                                && i < state.tracks.len()
                            {
                                let mut new_track = state.tracks[i].clone();
                                new_track.name = format!("{} (Copy)", new_track.name);
                                state.tracks.insert(i + 1, new_track);

                                let mut clips_to_add = Vec::new();
                                for clip in &mut state.clips {
                                    if clip.track_index == i {
                                        let mut new_clip = clip.clone();
                                        new_clip.track_index = i + 1;
                                        clips_to_add.push(new_clip);
                                    } else if clip.track_index > i {
                                        clip.track_index += 1;
                                    }
                                }
                                state.clips.extend(clips_to_add);
                            }
                        })
                        .with_children(|btn| {
                            btn.spawn((Text::new("Duplicate"), TextFont { font_size: bevy::text::FontSize::Px(12.0), ..default() }));
                        });

                        menu.spawn((
                            Button,
                            Node {
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                                ..default()
                            },
                        ))
                        .observe(move |_trigger: On<PointerClick>, mut q_state: Query<&mut ArrangementTimelineState>| {
                            if let Ok(mut state) = q_state.get_mut(timeline_entity)
                                && i < state.tracks.len()
                            {
                                let colors = [
                                    ThemeTokens::default().surface_bright,
                                    ThemeTokens::default().error,
                                    ThemeTokens::default().success,
                                    ThemeTokens::default().primary,
                                    ThemeTokens::default().tertiary,
                                ];
                                let current_color = state.tracks[i].color;
                                let next_index = colors.iter().position(|&c| c == current_color)
                                    .map_or(0, |idx| (idx + 1) % colors.len());
                                state.tracks[i].color = colors[next_index];
                            }
                        })
                        .with_children(|btn| {
                            btn.spawn((Text::new("Change Color"), TextFont { font_size: bevy::text::FontSize::Px(12.0), ..default() }));
                        });

                        menu.spawn((
                            Button,
                            Node {
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                                ..default()
                            },
                        ))
                        .observe(move |_trigger: On<PointerClick>, mut commands: Commands| {
                            commands.entity(timeline_entity).trigger(move |entity| FreezeTrack {
                                target: entity,
                                track_index: i,
                            });
                        })
                        .with_children(|btn| {
                            let text = if track.is_frozen { "Unfreeze Track" } else { "Freeze Track" };
                            btn.spawn((Text::new(text), TextFont { font_size: bevy::text::FontSize::Px(12.0), ..default() }));
                        });

                        menu.spawn((
                            Button,
                            Node {
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                                ..default()
                            },
                        ))
                        .observe(move |_trigger: On<PointerClick>, mut commands: Commands| {
                            commands.entity(timeline_entity).trigger(move |entity| BounceTrack {
                                target: entity,
                                track_index: i,
                            });
                        })
                        .with_children(|btn| {
                            btn.spawn((Text::new("Bounce Track"), TextFont { font_size: bevy::text::FontSize::Px(12.0), ..default() }));
                        });
                    })
                    .id();

                parent.commands().entity(track_header_id).insert(PortalAnchorMarker {
                    portal_entity: portal_content,
                    anchor: PortalAnchor::FollowParent { offset: Vec2::new(150.0, 0.0) },
                });

                parent.commands().entity(track_header_id).observe(move |trigger: On<PointerClick>, mut commands: Commands, mut visibility: Query<&mut Node>| {
                    if trigger.event().button == PointerButton::Secondary {
                        if let Ok(mut node) = visibility.get_mut(portal_content) {
                            node.display = if node.display == Display::None {
                                Display::Flex
                            } else {
                                Display::None
                            };
                        }
                    } else if trigger.event().button == PointerButton::Primary {
                        commands.trigger(TrackSelected { track_index: i });
                    }
                });

                parent.commands().entity(track_header_id)
                .with_children(|header| {
                        header.spawn(Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(60.0),
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            padding: UiRect::horizontal(Val::Px(10.0)),
                            ..default()
                        })
                        .with_children(|row| {
                            row.spawn((
                                Text::new(track.name.clone()),
                                TextFont {
                                    font_size: bevy::text::FontSize::Px(12.0),
                                    ..default()
                                },
                            ));

                            row.spawn((
                                Button,
                                Node {
                                    width: Val::Px(20.0),
                                    height: Val::Px(20.0),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    ..default()
                                },
                                BackgroundColor(if track.is_expanded { ThemeTokens::default().primary } else { ThemeTokens::default().surface_dim }),
                            ))
                            .with_children(|btn| {
                                btn.spawn((
                                    Text::new(if track.is_expanded { "-" } else { "+" }),
                                    TextFont { font_size: bevy::text::FontSize::Px(10.0), ..default() },
                                    TextColor(Color::WHITE),
                                ));
                            })
                            .observe(move |_trigger: On<PointerClick>, mut q_state: Query<&mut ArrangementTimelineState>| {
                                if let Ok(mut state) = q_state.get_mut(timeline_entity)
                                {
                                    let comp_lanes = state.track_comping.get(i).map_or(0, |c| c.lanes.len());
                                    if let Some(t) = state.tracks.get_mut(i) {
                                        t.is_expanded = !t.is_expanded;
                                        if t.is_expanded {
                                            t.is_automation_expanded = false;
                                        }
                                        let lanes_height = (comp_lanes as f32 * 25.0).max(60.0);
                                        t.target_height = if t.is_expanded { 30.0 + lanes_height } else if t.is_automation_expanded { 120.0 } else { 60.0 };
                                    }
                                }
                            });

                            row.spawn((
                                Button,
                                Node {
                                    width: Val::Px(20.0),
                                    height: Val::Px(20.0),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    margin: UiRect::horizontal(Val::Px(2.0)),
                                    ..default()
                                },
                                BackgroundColor(if track.is_automation_expanded { ThemeTokens::default().primary } else { ThemeTokens::default().surface_dim }),
                            ))
                            .with_children(|btn| {
                                btn.spawn((
                                    Text::new("A"),
                                    TextFont { font_size: bevy::text::FontSize::Px(10.0), ..default() },
                                    TextColor(Color::WHITE),
                                ));
                            })
                            .observe(move |_trigger: On<PointerClick>, mut q_state: Query<&mut ArrangementTimelineState>| {
                                if let Ok(mut state) = q_state.get_mut(timeline_entity)
                                {
                                    let comp_lanes = state.track_comping.get(i).map_or(0, |c| c.lanes.len());
                                    if let Some(t) = state.tracks.get_mut(i) {
                                        t.is_automation_expanded = !t.is_automation_expanded;
                                        if t.is_automation_expanded {
                                            t.is_expanded = false;
                                        }
                                        let lanes_height = (comp_lanes as f32 * 25.0).max(60.0);
                                        t.target_height = if t.is_expanded { 30.0 + lanes_height } else if t.is_automation_expanded { 120.0 } else { 60.0 };
                                    }
                                }
                            });

                            row.spawn((
                                Button,
                                Node {
                                    width: Val::Px(20.0),
                                    height: Val::Px(20.0),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    margin: UiRect::horizontal(Val::Px(5.0)),
                                    ..default()
                                },
                                BackgroundColor(if track.is_recording { ThemeTokens::default().error } else { ThemeTokens::default().surface_bright }),
                                TrackRecordButton(i),
                            ))
                            .with_children(|btn| {
                                btn.spawn((
                                    Text::new("R"),
                                    TextFont { font_size: bevy::text::FontSize::Px(10.0), ..default() },
                                    TextColor(Color::WHITE),
                                ));
                            })
                            .observe(move |_trigger: On<PointerClick>, mut commands: Commands, mut q_state: Query<&mut ArrangementTimelineState>| {
                                if let Ok(mut state) = q_state.get_mut(timeline_entity)
                                    && let Some(t) = state.tracks.get_mut(i)
                                {
                                    t.is_recording = !t.is_recording;
                                    commands.trigger(ToggleTrackRecording { track_index: i });
                                }
                            });
                        });

                        if track.is_expanded {
                            header.spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    flex_grow: 1.0,
                                    padding: UiRect::all(Val::Px(5.0)),
                                    ..default()
                                },
                                BackgroundColor(ThemeTokens::default().surface_container), ThemedColor::BackgroundSurfaceContainer,
                            ))
                            .with_children(|drawer| {
                                drawer.spawn((
                                    Text::new("Automation Lane"),
                                    TextFont { font_size: bevy::text::FontSize::Px(10.0), ..default() },
                                    TextColor(ThemeTokens::default().on_surface_variant), ThemedColor::TextOnSurfaceVariant,
                                ));

                                let mut cable_source = drawer.spawn((
                                    Node {
                                        width: Val::Px(12.0),
                                        height: Val::Px(12.0),
                                        border: UiRect::all(Val::Px(1.0)),
                                        margin: UiRect::left(Val::Px(10.0)),
                                        ..default()
                                    },
                                    BorderColor::all(Color::WHITE),
                                    BackgroundColor(ThemeTokens::default().primary.with_alpha(0.8)),
                                    Interaction::default(),
                                ));

                                vut::drag_drop::make_entity_draggable(
                                    &mut cable_source,
                                    GhostCablePayload {
                                        track_index: i,
                                        param_name: None,
                                    },
                                );
                            });
                        }
                    });
            }
        });
    }
}

pub fn pulse_recording_headers(
    time: Res<Time>,
    mut query: Query<&mut BorderColor, With<RecordingTrackHeader>>,
) {
    if query.is_empty() {
        return;
    }
    let elapsed = time.elapsed_secs();
    let safe_t = if elapsed.is_finite() { elapsed } else { 0.0 };
    let alpha = (safe_t * 5.0).sin() * 0.5 + 0.5;
    let next = BorderColor::all(ThemeTokens::default().error.with_alpha(alpha));
    for mut border_color in &mut query {
        if *border_color.as_ref() != next {
            *border_color = next;
        }
    }
}
