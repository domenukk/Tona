use bevy::prelude::*;
use vut::{
    Button, Interaction,
    drag_drop::AudioClipPayload,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
};

use super::{
    PIXELS_PER_BEAT, RULER_LABEL_OFFSET_PX,
    components::{
        LoopRegionBar, PlaybackCursor, RulerContent, TimelineContainer, TimelineContent,
        TrackHeadersContent,
    },
    events::{LoopRegionDragged, RulerClicked},
    handlers::{
        handle_clip_drop, handle_create_comp_zone, handle_crossfade_clips, handle_flatten_comp,
        handle_loop_region_dragged, handle_quantize_audio, handle_ruler_clicked, handle_split_clip,
    },
    types::{ArrangementTimelineState, LoopRegion, PlaybackPosition, TimelineTool},
};

#[derive(Debug)]
pub struct ArrangementTimeline {
    pub modifier: Modifier,
}

impl ArrangementTimeline {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
        }
    }
}

impl Default for ArrangementTimeline {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for ArrangementTimeline {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for ArrangementTimeline {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            BackgroundColor(ThemeTokens::default().resolve(&ThemedColor::BackgroundSurface)),
        ));

        self.modifier.apply(&mut cmd);

        let mut timeline_container_id = Entity::PLACEHOLDER;
        let mut track_headers_id = Entity::PLACEHOLDER;

        cmd.with_children(|b| {
            b.spawn((
                Node {
                    width: Val::Px(150.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
                BackgroundColor(ThemeTokens::default().surface_container), ThemedColor::BackgroundSurfaceContainer,
            ))
            .with_children(|left_col| {
                left_col.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(30.0),
                        border: UiRect::bottom(Val::Px(1.0)),
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceEvenly,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    Transform::default(),
                    GlobalTransform::default(),
                    BorderColor::all(Color::BLACK),
                )).with_children(|toolbar| {
                    let tools = [
                        ("Ptr", TimelineTool::Pointer),
                        ("Cut", TimelineTool::Scissors),
                        ("Qntz", TimelineTool::Quantize),
                        ("Fade", TimelineTool::Crossfade),
                    ];
                    for (name, tool) in tools {
                        toolbar.spawn((
                            Button,
                            Node { padding: UiRect::all(Val::Px(2.0)), ..default() },
                        )).with_children(|btn| {
                            btn.spawn((Text::new(name.to_string()), TextFont { font_size: bevy::text::FontSize::Px(10.0), ..default() }));
                        }).observe(move |_t: On<PointerClick>, mut q: Query<&mut ArrangementTimelineState>| {
                            for mut state in &mut q {
                                state.active_tool = tool;
                            }
                        });
                    }
                });

                left_col
                    .spawn((Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        overflow: Overflow::clip(),
                        flex_direction: FlexDirection::Column,
                        ..default()
                    }, Transform::default(), GlobalTransform::default()))
                    .with_children(|headers_container| {
                        let headers_content = headers_container.spawn((
                            Node {
                                flex_direction: FlexDirection::Column,
                                width: Val::Percent(100.0),
                                ..default()
                            },
                            Transform::default(),
                            GlobalTransform::default(),
                            TrackHeadersContent,
                        ));
                        track_headers_id = headers_content.id();
                    });
            });

            let mut timeline_container = b.spawn((
                Node {
                    flex_grow: 1.0,
                    min_width: Val::Px(0.0),
                    height: Val::Percent(100.0),
                    overflow: Overflow::clip(),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
                Interaction::default(),
                BackgroundColor(Color::NONE),
                ArrangementTimelineState {
                    track_headers: Some(track_headers_id),
                    ..default()
                },
                PlaybackPosition(0.0),
                LoopRegion { start: 0.0, end: 4.0 },
                TimelineContainer,
            ));

            timeline_container.observe(handle_create_comp_zone);
            timeline_container.observe(handle_ruler_clicked);
            timeline_container.observe(handle_loop_region_dragged);
            timeline_container.observe(handle_clip_drop);
            timeline_container.observe(handle_split_clip);
            timeline_container.observe(handle_quantize_audio);
            timeline_container.observe(handle_crossfade_clips);
            timeline_container.observe(handle_flatten_comp);

            vut::drag_drop::make_entity_drop_target::<AudioClipPayload>(&mut timeline_container);

            timeline_container.observe(|trigger: On<Add<vut::drag_drop::DragOver>>, mut q: Query<&mut BackgroundColor>, theme: Res<ThemeTokens>| {
                if let Ok(mut bg) = q.get_mut(trigger.entity) {
                    bg.0 = theme.primary.with_alpha(0.1);
                }
            });
            timeline_container.observe(|trigger: On<Remove<vut::drag_drop::DragOver>>, mut q: Query<&mut BackgroundColor>| {
                if let Ok(mut bg) = q.get_mut(trigger.entity) {
                    bg.0 = Color::NONE;
                }
            });

            timeline_container_id = timeline_container.id();

            timeline_container.with_children(|right_col| {
                right_col
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(30.0),
                            overflow: Overflow::clip(),
                            border: UiRect::bottom(Val::Px(1.0)),
                            ..default()
                        },
                        Transform::default(),
                        GlobalTransform::default(),
                        BorderColor::all(Color::BLACK),
                    ))
                    .with_children(|ruler_frame| {
                        ruler_frame
                            .spawn((
                                Node {
                                    position_type: PositionType::Absolute,
                                    width: Val::Px(5000.0),
                                    height: Val::Percent(100.0),
                                    justify_content: JustifyContent::FlexStart,
                                    align_items: AlignItems::Center,
                                    ..default()
                                },
                                Transform::default(),
                                GlobalTransform::default(),
                                RulerContent,
                                ThemedColor::BackgroundSurfaceContainerHigh,
                                BackgroundColor(ThemeTokens::default().surface_container_high),
                                Interaction::default(),
                            ))
                            .observe(move |trigger: On<PointerClick>, q_transform: Query<&GlobalTransform>, mut commands: Commands| {
                                if let Ok(transform) = q_transform.get(trigger.entity) {
                                    let click_pos = trigger.event().pointer.position;
                                    let local_pos = transform.affine().inverse().transform_point3(Vec3::new(click_pos.x, click_pos.y, 0.0));
                                    let beat = f64::from(local_pos.x / PIXELS_PER_BEAT);
                                    commands.entity(timeline_container_id).trigger(move |entity| RulerClicked { target: entity, beat });
                                }
                            })
                            .with_children(|ruler| {
                                ruler.spawn((
                                    Node {
                                        position_type: PositionType::Absolute,
                                        left: Val::Px(0.0),
                                        width: Val::Px(400.0),
                                        height: Val::Px(4.0),
                                        top: Val::Px(0.0),
                                        ..default()
                                    },
                                    Transform::default(),
                                    GlobalTransform::default(),
                                    BackgroundColor(ThemeTokens::default().primary), ThemedColor::BackgroundPrimary,
                                    LoopRegionBar,
                                    Interaction::default(),
                                ))
                                .observe(move |trigger: On<PointerDrag>, mut commands: Commands, q_state: Query<&ArrangementTimelineState>| {
                                    let delta = trigger.event().delta.x;
                                    let zoom_x = q_state.get(timeline_container_id).map_or(1.0, |s| s.zoom_x);
                                    let delta_beats = f64::from(delta / (PIXELS_PER_BEAT * zoom_x));
                                    commands.entity(timeline_container_id).trigger(move |entity| LoopRegionDragged { target: entity, delta_beats });
                                });

                                for i in 0_u16..50 {
                                    ruler.spawn((
                                        Node {
                                            position_type: PositionType::Absolute,
                                            left: Val::Px(f32::from(i) * PIXELS_PER_BEAT),
                                            height: Val::Percent(50.0),
                                            width: Val::Px(1.0),
                                            ..default()
                                        },
                                        Transform::default(),
                                        GlobalTransform::default(),
                                        BackgroundColor(ThemeTokens::default().on_surface),
                                    ));
                                    ruler.spawn((
                                        Node {
                                            position_type: PositionType::Absolute,
                                            left: Val::Px(f32::from(i) * PIXELS_PER_BEAT + RULER_LABEL_OFFSET_PX),
                                            ..default()
                                        },
                                        Transform::default(),
                                        GlobalTransform::default(),
                                        Text::new(format!("{i}")),
                                        TextFont {
                                            font_size: bevy::text::FontSize::Px(10.0),
                                            ..default()
                                        },
                                    ));
                                }
                            });
                    });

                right_col
                    .spawn((Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        overflow: Overflow::clip(),
                        ..default()
                    }, Transform::default(), GlobalTransform::default()))
                    .with_children(|grid_frame| {
                        grid_frame
                            .spawn((
                                Node {
                                    position_type: PositionType::Absolute,
                                    width: Val::Px(5000.0),
                                    height: Val::Px(2000.0),
                                    ..default()
                                },
                                Transform::default(),
                                GlobalTransform::default(),
                                TimelineContent,
                            ))
                            .with_children(|timeline_inner| {
                                timeline_inner.spawn((
                                    Node {
                                        position_type: PositionType::Absolute,
                                        left: Val::Px(0.0),
                                        top: Val::Px(0.0),
                                        width: Val::Px(2.0),
                                        height: Val::Percent(100.0),
                                        ..default()
                                    },
                                    Transform::default(),
                                    GlobalTransform::default(),
                                    BackgroundColor(ThemeTokens::default().error), ThemedColor::BackgroundError,
                                    PlaybackCursor,
                                ));
                            });
                    });
            });
        });

        let id_clone = timeline_container_id;
        cmd.commands().entity(timeline_container_id).observe(
            move |trigger: On<PointerDrag>, mut q: Query<&mut ArrangementTimelineState>| {
                if let Ok(mut state) = q.get_mut(id_clone) {
                    state.target_offset += trigger.delta;
                    state.offset += trigger.delta;
                }
            },
        );

        cmd.id()
    }
}
