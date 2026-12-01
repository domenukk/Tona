use bevy::prelude::*;
use vut::{
    Button, Interaction,
    theme::{ThemeTokens, ThemedColor},
};

use crate::widgets::arrangement_timeline::{
    PIXELS_PER_BEAT,
    components::{AutomationCanvasMarker, CompZoneMarker},
    events::GhostCablePayload,
    types::{ArrangementTimelineState, AutomationRecordMode, TimelineTrackMetadata},
};

pub fn spawn_automation_drawer(
    parent: &mut ChildSpawnerCommands,
    current_top: f32,
    track_idx: usize,
    timeline_entity: Entity,
    track_meta: &TimelineTrackMetadata,
) {
    let canvas_top = current_top + 30.0;
    let mut canvas_cmd = parent.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(canvas_top),
            width: Val::Percent(100.0),
            height: Val::Px(80.0),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BorderColor::all(ThemeTokens::default().outline),
        BackgroundColor(ThemeTokens::default().surface_dim),
        ThemedColor::BackgroundSurfaceDim,
        AutomationCanvasMarker {
            track_index: track_idx,
        },
        bevy::ui::RelativeCursorPosition::default(),
    ));

    canvas_cmd.with_children(|parent| {
        use vut::Widget;
        crate::widgets::automation_curve::AutomationCurve::new()
            .spawn(parent, &vut::environment::VutEnvironment::default());
    });

    canvas_cmd.with_children(|canvas| {
        canvas.spawn((
            Text::new("Automation Drawer"),
            TextFont {
                font_size: bevy::text::FontSize::Px(10.0),
                ..default()
            },
            TextColor(ThemeTokens::default().on_surface_variant),
            ThemedColor::TextOnSurfaceVariant,
            Node {
                margin: UiRect::all(Val::Px(5.0)),
                ..default()
            },
        ));

        canvas
            .spawn(Node {
                position_type: PositionType::Absolute,
                left: Val::Px(5.0),
                bottom: Val::Px(5.0),
                flex_direction: FlexDirection::Row,
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    Button,
                    Node {
                        width: Val::Px(30.0),
                        height: Val::Px(15.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        margin: UiRect::horizontal(Val::Px(2.0)),
                        ..default()
                    },
                    BackgroundColor(if track_meta.is_automation_armed {
                        ThemeTokens::default().error
                    } else {
                        ThemeTokens::default().surface_dim
                    }),
                ))
                .observe(
                    move |_trigger: On<PointerClick>,
                          mut q_state: Query<&mut ArrangementTimelineState>| {
                        if let Ok(mut state) = q_state.get_mut(timeline_entity)
                            && let Some(t) = state.tracks.get_mut(track_idx)
                        {
                            t.is_automation_armed = !t.is_automation_armed;
                        }
                    },
                )
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("REC"),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(8.0),
                            ..default()
                        },
                        TextColor(Color::WHITE),
                    ));
                });

                for mode in &[
                    AutomationRecordMode::Read,
                    AutomationRecordMode::Touch,
                    AutomationRecordMode::Latch,
                    AutomationRecordMode::Write,
                ] {
                    let mode_str = match *mode {
                        AutomationRecordMode::Read => "Read",
                        AutomationRecordMode::Touch => "Touch",
                        AutomationRecordMode::Latch => "Latch",
                        AutomationRecordMode::Write => "Write",
                    };
                    row.spawn((
                        Button,
                        Node {
                            width: Val::Px(35.0),
                            height: Val::Px(15.0),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            margin: UiRect::horizontal(Val::Px(2.0)),
                            ..default()
                        },
                        BackgroundColor(if track_meta.automation_mode == *mode {
                            ThemeTokens::default().primary
                        } else {
                            ThemeTokens::default().surface_bright
                        }),
                    ))
                    .observe(
                        move |_trigger: On<PointerClick>,
                              mut q_state: Query<&mut ArrangementTimelineState>| {
                            if let Ok(mut state) = q_state.get_mut(timeline_entity)
                                && let Some(t) = state.tracks.get_mut(track_idx)
                            {
                                t.automation_mode = *mode;
                            }
                        },
                    )
                    .with_children(|btn| {
                        btn.spawn((
                            Text::new(mode_str),
                            TextFont {
                                font_size: bevy::text::FontSize::Px(8.0),
                                ..default()
                            },
                            TextColor(Color::WHITE),
                        ));
                    });
                }
            });

        let mut handle_cmd = canvas.spawn((
            Node {
                width: Val::Px(15.0),
                height: Val::Px(15.0),
                border_radius: BorderRadius::all(Val::Px(7.5)),
                position_type: PositionType::Absolute,
                right: Val::Px(5.0),
                top: Val::Px(5.0),
                ..default()
            },
            BackgroundColor(ThemeTokens::default().tertiary),
            ThemedColor::BackgroundTertiary,
            Interaction::default(),
        ));

        let payload = GhostCablePayload {
            track_index: track_idx,
            param_name: None,
        };
        vut::drag_drop::make_entity_draggable::<GhostCablePayload>(&mut handle_cmd, payload);
    });
}

pub fn spawn_active_zones(
    parent: &mut ChildSpawnerCommands,
    current_top: f32,
    active_zones: &[audio_engine::data_model::sequencer::CompZone],
) {
    for zone in active_zones {
        let left_px = zone.start_beat as f32 * PIXELS_PER_BEAT;
        let width_px = zone.length_beats as f32 * PIXELS_PER_BEAT;

        parent
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(left_px),
                    top: Val::Px(current_top),
                    width: Val::Px(width_px),
                    height: Val::Px(20.0),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(ThemeTokens::default().secondary.with_alpha(0.5)),
                Interaction::default(),
                CompZoneMarker,
            ))
            .with_children(|node| {
                node.spawn((
                    Text::new(format!("Zone: {}", zone.take_id)),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(10.0),
                        ..default()
                    },
                ));
            });
    }
}
