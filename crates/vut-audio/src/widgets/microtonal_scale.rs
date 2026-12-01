use audio_engine::tuning::Tuning;
use bevy::{
    ecs::{
        hierarchy::{ChildOf, ChildSpawnerCommands},
        relationship::Relationship,
    },
    prelude::*,
};
#[cfg(all(
    feature = "desktop",
    not(any(target_arch = "wasm32", target_os = "android", target_os = "ios"))
))]
use rfd::FileDialog;
use vut::{
    Button, environment::VutEnvironment, style::HasModifier, widget::Widget,
    widgets::machined_button::MachinedButton,
};

const DEFAULT_12_TET_SCL: &str = "12-TET\n12\n100.0\n200.0\n300.0\n400.0\n500.0\n600.0\n700.0\n800.0\n900.0\n1000.0\n1100.0\n2/1\n";

/// State component for the `MicrotonalScale` widget.
#[derive(Component, Debug)]
pub struct MicrotonalScaleState {
    pub tuning: Tuning,
    pub selected_note: Option<usize>,
}

impl MicrotonalScaleState {
    /// Parses the built-in 12-TET Scala tuning definition into a fresh widget state.
    ///
    /// # Errors
    ///
    /// Returns a static error string if the built-in Scala definition fails to parse.
    pub fn try_default_12_tet() -> Result<Self, &'static str> {
        let tuning = Tuning::from_scl(DEFAULT_12_TET_SCL, None)?;
        Ok(Self {
            tuning,
            selected_note: None,
        })
    }
}

impl Default for MicrotonalScaleState {
    fn default() -> Self {
        match Self::try_default_12_tet() {
            Ok(state) => state,
            Err(err) => unreachable!("built-in 12-TET Scala definition must parse: {err}"),
        }
    }
}

#[derive(Component, Debug)]
pub struct MicrotonalScaleContentContainer;

/// A microtonal scale editor widget (Tuning Fork).
#[derive(Debug, Default)]
pub struct MicrotonalScale {
    pub tuning: Option<Tuning>,
}

impl MicrotonalScale {
    #[must_use]
    pub const fn new(tuning: Option<Tuning>) -> Self {
        Self { tuning }
    }
}

fn despawn_recursive(entity: Entity, commands: &mut Commands, children_query: &Query<&Children>) {
    if let Ok(children) = children_query.get(entity) {
        for child in children {
            despawn_recursive(*child, commands, children_query);
        }
    }
    commands.entity(entity).try_despawn();
}

fn despawn_descendants_recursive(
    entity: Entity,
    commands: &mut Commands,
    children_query: &Query<&Children>,
) {
    if let Ok(children) = children_query.get(entity) {
        for child in children {
            despawn_recursive(*child, commands, children_query);
        }
    }
}

pub fn update_microtonal_scale_ui(
    mut commands: Commands,
    query: Query<(Entity, &MicrotonalScaleState), Changed<MicrotonalScaleState>>,
    container_query: Query<(Entity, &ChildOf), With<MicrotonalScaleContentContainer>>,
    children_query: Query<&Children>,
) {
    for (entity, state) in query.iter() {
        for (container_entity, parent) in container_query.iter() {
            if parent.get() == entity {
                despawn_descendants_recursive(container_entity, &mut commands, &children_query);
                commands.entity(container_entity).with_children(|p| {
                    let tuning = &state.tuning;
                    let selected_note = state.selected_note;
                    let widget_entity = entity;

                    // Visual "Pizza Slice" Graphic
                    p.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(45.0),
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::End,
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.08, 0.08, 0.1)),
                    ))
                    .with_children(|pizza| {
                        let mut widths = Vec::new();
                        let mut last_cents = 0.0;
                        for note in &tuning.notes {
                            let cents = note.to_cents();
                            widths.push(cents - last_cents);
                            last_cents = cents;
                        }
                        let total_cents = last_cents;

                        for (i, &w) in widths.iter().enumerate() {
                            let width_percent = if total_cents > 0.0 {
                                w / total_cents * 100.0
                            } else {
                                100.0 / widths.len() as f32
                            };

                            let is_selected = selected_note == Some(i);

                            pizza.spawn((
                                Node {
                                    width: Val::Percent(width_percent),
                                    height: Val::Percent(60.0 + (i as f32 % 3.0) * 10.0),
                                    border: UiRect::all(Val::Px(1.0)),
                                    ..default()
                                },
                                BorderColor::all(if is_selected {
                                    Color::srgb(1.0, 1.0, 0.0)
                                } else {
                                    Color::srgb(0.3, 0.3, 0.4)
                                }),
                                BackgroundColor(if is_selected {
                                    Color::srgb(0.4, 0.7, 1.0)
                                } else {
                                    Color::srgb(0.2, 0.5, 0.8)
                                }),
                            ));
                        }
                    });

                    // Scale Mapping Editor
                    p.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(45.0),
                            flex_direction: FlexDirection::Row,
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.15, 0.15, 0.15)),
                    ))
                    .with_children(|kbd| {
                        let num_notes = tuning.notes.len();
                        for (i, note) in tuning.notes.iter().enumerate().take(num_notes) {
                            let is_black_key = if num_notes == 12 {
                                [1, 3, 6, 8, 10].contains(&i)
                            } else {
                                i % 2 == 1
                            };

                            let is_selected = selected_note == Some(i);

                            let key_color = if is_selected {
                                Color::srgb(0.5, 0.5, 0.2)
                            } else if is_black_key {
                                Color::srgb(0.1, 0.1, 0.1)
                            } else {
                                Color::srgb(0.9, 0.9, 0.9)
                            };

                            let note_cents = note.to_cents();
                            let key_entity = kbd
                                .spawn((
                                    Node {
                                        width: Val::Percent(100.0 / num_notes as f32),
                                        height: if is_black_key {
                                            Val::Percent(60.0)
                                        } else {
                                            Val::Percent(100.0)
                                        },
                                        border: UiRect::all(Val::Px(1.0)),
                                        ..default()
                                    },
                                    BorderColor::all(if is_selected {
                                        Color::srgb(1.0, 1.0, 0.0)
                                    } else {
                                        Color::srgb(0.0, 0.0, 0.0)
                                    }),
                                    BackgroundColor(key_color),
                                    Button,
                                ))
                                .with_children(|key| {
                                    let cents = note_cents;
                                    key.spawn((
                                        Text::new(format!("{cents:.0}¢")),
                                        TextFont {
                                            font_size: bevy::text::FontSize::Px(10.0),
                                            ..default()
                                        },
                                        TextColor(if is_black_key && !is_selected {
                                            Color::WHITE
                                        } else {
                                            Color::BLACK
                                        }),
                                        Node {
                                            position_type: PositionType::Absolute,
                                            bottom: Val::Px(5.0),
                                            left: Val::Px(2.0),
                                            ..default()
                                        },
                                    ));
                                })
                                .id();

                            kbd.commands().entity(key_entity).observe(
                                move |_trigger: On<PointerClick>,
                                      mut query: Query<&mut MicrotonalScaleState>| {
                                    if let Ok(mut state) = query.get_mut(widget_entity) {
                                        state.selected_note = Some(i);
                                    }
                                },
                            );
                        }
                    });
                });
                break;
            }
        }
    }
}

impl Widget for MicrotonalScale {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let initial_tuning = self
            .tuning
            .unwrap_or_else(|| MicrotonalScaleState::default().tuning);

        let mut cmd = parent.spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(300.0),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BorderColor::all(Color::srgb(0.2, 0.2, 0.2)),
            BackgroundColor(Color::srgb(0.1, 0.1, 0.1)),
            MicrotonalScaleState {
                tuning: initial_tuning.clone(),
                selected_note: None,
            },
        ));

        let entity = cmd.id();

        cmd.with_children(|p| {
            // Add Load SCL Button
            let mut load_btn = MachinedButton::new("Load SCL");
            let mod_val = load_btn.modifier_mut().clone();
            *load_btn.modifier_mut() = mod_val.size(Val::Px(80.0), Val::Px(25.0));
            let load_btn_entity = load_btn.spawn(p, env);

            p.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                MicrotonalScaleContentContainer,
            ))
            .with_children(|p| {
                let tuning = &initial_tuning;
                let selected_note = None;
                let widget_entity = entity;

                // Visual "Pizza Slice" Graphic
                p.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(45.0),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::End,
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.08, 0.08, 0.1)),
                ))
                .with_children(|pizza| {
                    let mut widths = Vec::new();
                    let mut last_cents = 0.0;
                    for note in &tuning.notes {
                        let cents = note.to_cents();
                        widths.push(cents - last_cents);
                        last_cents = cents;
                    }
                    let total_cents = last_cents;

                    for (i, &w) in widths.iter().enumerate() {
                        let width_percent = if total_cents > 0.0 {
                            w / total_cents * 100.0
                        } else {
                            100.0 / widths.len() as f32
                        };

                        let is_selected = selected_note == Some(i);

                        pizza.spawn((
                            Node {
                                width: Val::Percent(width_percent),
                                height: Val::Percent(60.0 + (i as f32 % 3.0) * 10.0),
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BorderColor::all(if is_selected {
                                Color::srgb(1.0, 1.0, 0.0)
                            } else {
                                Color::srgb(0.3, 0.3, 0.4)
                            }),
                            BackgroundColor(if is_selected {
                                Color::srgb(0.4, 0.7, 1.0)
                            } else {
                                Color::srgb(0.2, 0.5, 0.8)
                            }),
                        ));
                    }
                });

                // Scale Mapping Editor
                p.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(45.0),
                        flex_direction: FlexDirection::Row,
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.15, 0.15, 0.15)),
                ))
                .with_children(|kbd| {
                    let num_notes = tuning.notes.len();
                    for (i, note) in tuning.notes.iter().enumerate().take(num_notes) {
                        let is_black_key = if num_notes == 12 {
                            [1, 3, 6, 8, 10].contains(&i)
                        } else {
                            i % 2 == 1
                        };

                        let is_selected = selected_note == Some(i);

                        let key_color = if is_selected {
                            Color::srgb(0.5, 0.5, 0.2)
                        } else if is_black_key {
                            Color::srgb(0.1, 0.1, 0.1)
                        } else {
                            Color::srgb(0.9, 0.9, 0.9)
                        };

                        let note_cents = note.to_cents();
                        let key_entity = kbd
                            .spawn((
                                Node {
                                    width: Val::Percent(100.0 / num_notes as f32),
                                    height: if is_black_key {
                                        Val::Percent(60.0)
                                    } else {
                                        Val::Percent(100.0)
                                    },
                                    border: UiRect::all(Val::Px(1.0)),
                                    ..default()
                                },
                                BorderColor::all(if is_selected {
                                    Color::srgb(1.0, 1.0, 0.0)
                                } else {
                                    Color::srgb(0.0, 0.0, 0.0)
                                }),
                                BackgroundColor(key_color),
                                Button,
                            ))
                            .with_children(|key| {
                                let cents = note_cents;
                                key.spawn((
                                    Text::new(format!("{cents:.0}¢")),
                                    TextFont {
                                        font_size: bevy::text::FontSize::Px(10.0),
                                        ..default()
                                    },
                                    TextColor(if is_black_key && !is_selected {
                                        Color::WHITE
                                    } else {
                                        Color::BLACK
                                    }),
                                    Node {
                                        position_type: PositionType::Absolute,
                                        bottom: Val::Px(5.0),
                                        left: Val::Px(2.0),
                                        ..default()
                                    },
                                ));
                            })
                            .id();

                        kbd.commands().entity(key_entity).observe(
                            move |_trigger: On<PointerClick>,
                                  mut query: Query<&mut MicrotonalScaleState>| {
                                if let Ok(mut state) = query.get_mut(widget_entity) {
                                    state.selected_note = Some(i);
                                }
                            },
                        );
                    }
                });
            });

            #[cfg(all(
                feature = "desktop",
                not(any(target_arch = "wasm32", target_os = "android", target_os = "ios"))
            ))]
            p.commands().entity(load_btn_entity).observe(
                move |_trigger: On<PointerClick>, mut query: Query<&mut MicrotonalScaleState>| {
                    let Some(path) = FileDialog::new()
                        .add_filter("Scala Scale", &["scl"])
                        .pick_file()
                    else {
                        return;
                    };
                    let content = match std::fs::read_to_string(&path) {
                        Ok(text) => text,
                        Err(err) => {
                            tracing::warn!(error = %err, path = %path.display(), "Failed to read Scala tuning file");
                            return;
                        }
                    };
                    let tuning = match Tuning::from_scl(&content, None) {
                        Ok(parsed) => parsed,
                        Err(err) => {
                            tracing::warn!(error = %err, path = %path.display(), "Failed to parse Scala tuning file");
                            return;
                        }
                    };
                    if let Ok(mut state) = query.get_mut(entity) {
                        state.tuning = tuning;
                        state.selected_note = None;
                    }
                },
            );
            #[cfg(not(all(
                feature = "desktop",
                not(any(target_arch = "wasm32", target_os = "android", target_os = "ios"))
            )))]
            p.commands()
                .entity(load_btn_entity)
                .observe(move |_trigger: On<PointerClick>| {
                    tracing::warn!("Native Scala file dialog requires the `desktop` feature");
                });
        });

        entity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microtonal_scale_state_try_default_12_tet_parses_twelve_degrees() {
        let state = MicrotonalScaleState::try_default_12_tet().expect("12-TET parses");
        assert_eq!(state.tuning.notes.len(), 12);
        assert_eq!(state.selected_note, None);
    }
}
