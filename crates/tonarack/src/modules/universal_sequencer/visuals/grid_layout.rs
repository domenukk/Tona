//! Dynamic row and column layout synchronization for the expanded `Universal Sequencer` grid.

use bevy::prelude::*;
use vut::Button;

use super::{
    STEPS_PER_BEAT, beat_margin_for_step, compact_track_accent,
    step_grid::{LABEL_AREA_WIDTH, PERCENT_SCALE, STEP_BUTTON_WIDTH, try_despawn_entity},
};
use crate::{
    modules::universal_sequencer::{
        SequencerArpModeButton, SequencerEuclideanGenerateButton, SequencerGrid,
        SequencerGridSettings, SequencerMutateButton, SequencerPlaybackDirectionButton,
        SequencerRoot, SequencerStepButton, SequencerStepFill, SequencerTrackButton,
        UniversalSequencerPortState,
    },
    ui::theme::Theme,
};

const STEP_BUTTON_HEIGHT: f32 = 24.0;
const GRID_ROW_HEIGHT: f32 = 26.0;
const TRACK_NAME_WIDTH: f32 = 36.0;
const TRACK_BADGE_LEFT_BORDER: f32 = 2.5;
const TRACK_BADGE_FONT_SIZE: f32 = 9.0;
const TRACK_LABEL_COL_GAP: f32 = 3.0;
const STEP_BORDER_PX: f32 = 1.0;
const STEP_RADIUS_PX: f32 = 3.0;
const SMALL_BUTTON_WIDTH: f32 = 24.0;
const EUCL_BUTTON_WIDTH: f32 = 30.0;
const QUICK_BUTTON_HEIGHT: f32 = 18.0;
const QUICK_BUTTON_FONT_SIZE: f32 = 8.5;
const STEP_TEXT_FONT_SIZE: f32 = 10.0;
const COLUMN_GAP: f32 = 2.0;

type SequencerGridQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static UniversalSequencerPortState,
        &'static SequencerGridSettings,
        &'static Children,
    ),
    (
        With<SequencerRoot>,
        Or<(
            Changed<UniversalSequencerPortState>,
            Changed<SequencerGridSettings>,
            Added<SequencerRoot>,
        )>,
    ),
>;

type GridQuery<'w, 's> = Query<'w, 's, (Entity, Option<&'static Children>), With<SequencerGrid>>;

fn spawn_quick_setting_button<C: Component>(
    parent: &mut ChildSpawnerCommands,
    label: &str,
    width: f32,
    component: C,
) {
    parent
        .spawn((
            Button,
            Node {
                width: Val::Px(width),
                height: Val::Px(QUICK_BUTTON_HEIGHT),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(STEP_BORDER_PX)),
                ..default()
            },
            BackgroundColor(Theme::BACKGROUND_DARK),
            BorderColor::from(Theme::BORDER_NODE),
            component,
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(label),
                TextFont {
                    font_size: bevy::text::FontSize::Px(QUICK_BUTTON_FONT_SIZE),
                    ..default()
                },
                TextColor(Theme::TEXT_PRIMARY),
            ));
        });
}

fn spawn_track_label_area(row: &mut ChildSpawnerCommands, track_idx: usize, name: String) {
    let accent = compact_track_accent(track_idx);
    row.spawn((
        Node {
            width: Val::Px(LABEL_AREA_WIDTH),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(TRACK_LABEL_COL_GAP),
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ))
    .with_children(|lbl| {
        lbl.spawn((
            Button,
            Node {
                width: Val::Px(TRACK_NAME_WIDTH),
                height: Val::Px(QUICK_BUTTON_HEIGHT),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect {
                    left: Val::Px(TRACK_BADGE_LEFT_BORDER),
                    top: Val::Px(STEP_BORDER_PX),
                    right: Val::Px(STEP_BORDER_PX),
                    bottom: Val::Px(STEP_BORDER_PX),
                },
                border_radius: BorderRadius::all(Val::Px(STEP_RADIUS_PX)),
                ..default()
            },
            BackgroundColor(Theme::OLED_SURFACE),
            BorderColor::from(accent),
            SequencerTrackButton { index: track_idx },
            vut::Interaction::default(),
        ))
        .with_children(|badge| {
            badge.spawn((
                Text::new(name),
                TextFont {
                    font_size: bevy::text::FontSize::Px(TRACK_BADGE_FONT_SIZE),
                    ..default()
                },
                TextColor(accent),
            ));
        });
        spawn_quick_setting_button(
            lbl,
            "ARP",
            SMALL_BUTTON_WIDTH,
            SequencerArpModeButton { track: track_idx },
        );
        spawn_quick_setting_button(
            lbl,
            "EUCL",
            EUCL_BUTTON_WIDTH,
            SequencerEuclideanGenerateButton { track: track_idx },
        );
        spawn_quick_setting_button(
            lbl,
            "MUT",
            SMALL_BUTTON_WIDTH,
            SequencerMutateButton { track: track_idx },
        );
        spawn_quick_setting_button(
            lbl,
            "DIR",
            SMALL_BUTTON_WIDTH,
            SequencerPlaybackDirectionButton { track: track_idx },
        );
    });
}

fn spawn_step_button(
    parent: &mut ChildSpawnerCommands,
    track: usize,
    step: usize,
    step_count: usize,
) {
    let is_beat = step.is_multiple_of(STEPS_PER_BEAT);
    parent
        .spawn((
            Button,
            Node {
                width: Val::Px(STEP_BUTTON_WIDTH),
                height: Val::Px(STEP_BUTTON_HEIGHT),
                align_items: AlignItems::FlexEnd,
                justify_content: JustifyContent::Center,
                margin: UiRect::right(beat_margin_for_step(step, step_count)),
                border: UiRect::all(Val::Px(STEP_BORDER_PX)),
                border_radius: BorderRadius::all(Val::Px(STEP_RADIUS_PX)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Theme::BACKGROUND_DARK),
            BorderColor::from(if is_beat {
                Theme::BORDER_HIGHLIGHT
            } else {
                Theme::BORDER_NODE
            }),
            SequencerStepButton { track, step },
        ))
        .with_children(|btn| {
            btn.spawn((
                Node {
                    width: Val::Percent(PERCENT_SCALE),
                    height: Val::Percent(0.0),
                    ..default()
                },
                BackgroundColor(compact_track_accent(track)),
                SequencerStepFill,
            ));
            btn.spawn((
                Text::new(""),
                TextFont {
                    font_size: bevy::text::FontSize::Px(STEP_TEXT_FONT_SIZE),
                    ..default()
                },
                TextColor(Theme::TEXT_PRIMARY),
            ));
        });
}

fn spawn_grid_row(p: &mut ChildSpawnerCommands, track_idx: usize, step_count: usize) {
    let name = match track_idx {
        0 => "DRM".to_string(),
        1..=7 => format!("SY{track_idx}"),
        _ => format!("T{}", track_idx + 1),
    };
    p.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(COLUMN_GAP),
            height: Val::Px(GRID_ROW_HEIGHT),
            ..default()
        },
        Transform::default(),
        GlobalTransform::default(),
        Visibility::default(),
        InheritedVisibility::default(),
        ViewVisibility::default(),
    ))
    .with_children(|row| {
        spawn_track_label_area(row, track_idx, name);
        for step in 0..step_count {
            spawn_step_button(row, track_idx, step, step_count);
        }
    });
}

fn reconcile_row_steps(
    commands: &mut Commands,
    track_idx: usize,
    row_entity: Entity,
    row_children: &Children,
    step_count: usize,
    q_step_nodes: &mut Query<(&mut Node, &SequencerStepButton)>,
) {
    let current_steps = row_children.len().saturating_sub(1);
    let keep_steps = current_steps.min(step_count);
    for step_entity in row_children.iter().skip(1).take(keep_steps) {
        if let Ok((mut node, step_btn)) = q_step_nodes.get_mut(step_entity) {
            let want_margin = beat_margin_for_step(step_btn.step, step_count);
            if node.margin.right != want_margin {
                node.margin.right = want_margin;
            }
        }
    }
    if current_steps < step_count {
        match commands.get_entity(row_entity) {
            Ok(mut row_cmds) => {
                row_cmds.with_children(|row| {
                    for step in current_steps..step_count {
                        spawn_step_button(row, track_idx, step, step_count);
                    }
                });
            }
            Err(err) => debug!("Skipping step column spawn for {row_entity:?}: {err}"),
        }
    } else if current_steps > step_count {
        for child in &row_children[(1 + step_count)..] {
            try_despawn_entity(commands, *child);
        }
    }
}

/// Synchronizes expanded sequencer grid rows and step columns when port count or length changes.
pub fn update_sequencer_grid(
    mut commands: Commands,
    q_sequencer: SequencerGridQuery,
    q_grid: GridQuery,
    q_row_children: Query<&Children, Without<SequencerGrid>>,
    mut q_step_nodes: Query<(&mut Node, &SequencerStepButton)>,
) {
    for (port_state, settings, children) in &q_sequencer {
        let Some(grid_entity) = children.iter().find(|&c| q_grid.contains(c)) else {
            continue;
        };
        let Ok((entity, maybe_grid_children)) = q_grid.get(grid_entity) else {
            continue;
        };

        let current_rows = maybe_grid_children.map_or(0, |c| c.len());
        let target_rows = port_state.output_count.max(1);
        let step_count = settings.step_count;

        if current_rows < target_rows {
            match commands.get_entity(entity) {
                Ok(mut entity_cmds) => {
                    entity_cmds.with_children(|p| {
                        for track_idx in current_rows..target_rows {
                            spawn_grid_row(p, track_idx, step_count);
                        }
                    });
                }
                Err(err) => debug!("Skipping grid row spawn for {entity:?}: {err}"),
            }
        } else if current_rows > target_rows
            && let Some(grid_children) = maybe_grid_children
        {
            for child in &grid_children[target_rows..] {
                try_despawn_entity(&mut commands, *child);
            }
        }

        let Some(grid_children) = maybe_grid_children else {
            continue;
        };
        for (idx, row_entity) in grid_children
            .iter()
            .enumerate()
            .take(current_rows.min(target_rows))
        {
            if let Ok(row_children) = q_row_children.get(row_entity) {
                reconcile_row_steps(
                    &mut commands,
                    idx,
                    row_entity,
                    row_children,
                    step_count,
                    &mut q_step_nodes,
                );
            }
        }
    }
}
