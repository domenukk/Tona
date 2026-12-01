//! UI hierarchy builder and pointer observers for the Synth Performance Pad.

use bevy::{
    prelude::*,
    ui::{
        AlignItems, BorderRadius, FlexDirection, FlexWrap, FocusPolicy, JustifyContent, Overflow,
        PositionType, RelativeCursorPosition, UiRect, Val,
    },
};
use vut::{Button, Interaction};

use super::{
    MORPH_BAR_REST_COLOR, MORPH_MAX_RESONANCE, MORPH_RESPONSE_BAR_COUNT, PERCENT_SCALE,
    PILL_IDLE_BG, PILL_IDLE_TEXT, PUCK_MAX_X_NORM, PUCK_MIN_X_NORM, PUCK_TOP_OFFSET_NORM,
    PUCK_VERTICAL_SPAN_NORM, SynthAuditionButton, SynthAuditionLabel, SynthCharacterPreset,
    SynthMorphCursor, SynthMorphFilterIcon, SynthMorphPad, SynthMorphReadoutText,
    SynthMorphResponseBar, SynthPatchButton, compute_morph_response_bar_height,
    cutoff_hz_from_norm_x, filter_topology_icon_kind, filter_topology_short_label,
    format_morph_readout_with_topology, normalized_cursor_to_pad_uv,
};
use crate::ui::{
    theme::Theme,
    widgets::{
        expansion::ParameterItem,
        svg_icons::{SvgIconKind, spawn_svg_icon},
    },
};

const MORPH_PAD_WIDTH_PX: f32 = 264.0;
const MORPH_PAD_HEIGHT_PX: f32 = 72.0;
const PILL_ROW_MAX_WIDTH_PX: f32 = 308.0;
const READOUT_FIXED_WIDTH_PX: f32 = 196.0;
const MORPH_PUCK_SIZE_PX: f32 = 15.0;
const PAD_UI_FONT_SIZE_PX: f32 = 9.5;
const PRESET_ICON_SIZE_PX: f32 = 9.5;
const AUDITION_ICON_SIZE_PX: f32 = 11.5;
const FILTER_CURVE_ICON_SIZE_PX: f32 = 12.5;
const PILL_BORDER_PX: f32 = 1.0;
const PILL_RADIUS_PX: f32 = 4.0;
const MORPH_PAD_BORDER_PX: f32 = 1.5;
const MORPH_PAD_RADIUS_PX: f32 = 5.5;

const MORPH_PAD_INSET_BG: Color = Theme::OLED_BG;
const MORPH_CROSSHAIR_COLOR: Color = Color::srgba(0.75, 0.82, 0.92, 0.11);
const MORPH_READOUT_COLOR: Color = Color::srgb(0.94, 0.97, 1.0);
const MORPH_FILTER_ICON_COLOR: Color = Color::srgb(0.95, 0.74, 0.34);
const MORPH_PUCK_BG: Color = Color::srgb(0.92, 0.62, 0.20);

/// Spawns the clean borderless Synth Performance Surface inside a synth module's `parent`.
pub fn spawn_synth_performance_pad(commands: &mut Commands, parent: Entity) -> Entity {
    let mut pad_entity = Entity::PLACEHOLDER;

    commands.entity(parent).with_children(|content| {
        content
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(5.0),
                    margin: UiRect::vertical(Val::Px(4.0)),
                    ..default()
                },
                ParameterItem {
                    param_name: "synth_performance_pad".to_string(),
                    expanded_height: 0.0,
                },
                Pickable::IGNORE,
                FocusPolicy::Pass,
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
            ))
            .with_children(|root| {
                spawn_preset_and_audition_row(root);
                pad_entity = spawn_morph_pad_surface(root);
            });
    });

    pad_entity
}

fn spawn_preset_and_audition_row(root: &mut ChildSpawnerCommands) {
    root.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::NoWrap,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            column_gap: Val::Px(2.5),
            max_width: Val::Px(PILL_ROW_MAX_WIDTH_PX),
            ..default()
        },
        Pickable::IGNORE,
        FocusPolicy::Pass,
        Transform::default(),
        GlobalTransform::default(),
    ))
    .with_children(|pill_row| {
        for preset in SynthCharacterPreset::ALL {
            pill_row
                .spawn((
                    Button,
                    Node {
                        padding: UiRect::axes(Val::Px(4.5), Val::Px(4.0)),
                        column_gap: Val::Px(2.0),
                        border: UiRect::all(Val::Px(PILL_BORDER_PX)),
                        border_radius: BorderRadius::all(Val::Px(PILL_RADIUS_PX)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(PILL_IDLE_BG),
                    BorderColor::from(Theme::CHASSIS_BORDER),
                    SynthPatchButton { preset },
                    Interaction::None,
                    FocusPolicy::Block,
                    Transform::default(),
                    GlobalTransform::default(),
                ))
                .with_children(|btn| {
                    spawn_svg_icon(btn, preset.icon_kind(), PRESET_ICON_SIZE_PX, PILL_IDLE_TEXT);
                    btn.spawn((
                        Text::new(preset.label()),
                        TextLayout::no_wrap(),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(PAD_UI_FONT_SIZE_PX),
                            ..default()
                        },
                        TextColor(PILL_IDLE_TEXT),
                        Pickable::IGNORE,
                        FocusPolicy::Pass,
                    ));
                });
        }

        // Tactile vector-icon audition button (PlayTriangle at rest, PauseBars while held).
        pill_row
            .spawn((
                Button,
                Node {
                    width: Val::Px(24.0),
                    height: Val::Px(21.0),
                    border: UiRect::all(Val::Px(PILL_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(PILL_RADIUS_PX)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(PILL_IDLE_BG),
                BorderColor::from(Theme::CHASSIS_BORDER),
                SynthAuditionButton::default(),
                Interaction::None,
                FocusPolicy::Block,
                Transform::default(),
                GlobalTransform::default(),
            ))
            .with_children(|btn| {
                let icon_ent = spawn_svg_icon(
                    btn,
                    SvgIconKind::PlayTriangle,
                    AUDITION_ICON_SIZE_PX,
                    PILL_IDLE_TEXT,
                );
                btn.commands().entity(icon_ent).insert(SynthAuditionLabel);
            });
    });
}

fn spawn_morph_pad_surface(root: &mut ChildSpawnerCommands) -> Entity {
    let initial_pad = SynthMorphPad::default();
    let initial_cutoff = cutoff_hz_from_norm_x(initial_pad.norm_x);
    let initial_res = initial_pad.norm_y * MORPH_MAX_RESONANCE;
    let initial_topo = filter_topology_short_label(initial_pad.filter_type);
    let mut pad_cmd = root.spawn((
        Button,
        Node {
            width: Val::Px(MORPH_PAD_WIDTH_PX),
            height: Val::Px(MORPH_PAD_HEIGHT_PX),
            position_type: PositionType::Relative,
            border: UiRect::all(Val::Px(MORPH_PAD_BORDER_PX)),
            border_radius: BorderRadius::all(Val::Px(MORPH_PAD_RADIUS_PX)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(MORPH_PAD_INSET_BG),
        BorderColor::from(Theme::OLED_BORDER),
        initial_pad,
        Interaction::None,
        RelativeCursorPosition::default(),
        FocusPolicy::Block,
        Transform::default(),
        GlobalTransform::default(),
    ));
    let pad_entity = pad_cmd.id();

    pad_cmd.with_children(|pad| {
        let bar_step_pct = PERCENT_SCALE / MORPH_RESPONSE_BAR_COUNT as f32;
        for bar_idx in 0..MORPH_RESPONSE_BAR_COUNT {
            let h = compute_morph_response_bar_height(
                bar_idx,
                initial_pad.norm_x,
                initial_pad.norm_y,
                initial_pad.filter_type,
            );
            pad.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Percent(bar_idx as f32 * bar_step_pct + 0.6),
                    bottom: Val::Px(0.0),
                    width: Val::Percent(bar_step_pct - 1.2),
                    height: Val::Percent(h * PERCENT_SCALE),
                    border_radius: BorderRadius::top(Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(MORPH_BAR_REST_COLOR),
                SynthMorphResponseBar { index: bar_idx },
                Pickable::IGNORE,
                FocusPolicy::Pass,
            ));
        }

        // Subtle center reference hairlines
        pad.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Px(0.0),
                width: Val::Px(1.0),
                height: Val::Percent(PERCENT_SCALE),
                ..default()
            },
            BackgroundColor(MORPH_CROSSHAIR_COLOR),
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ));
        pad.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Percent(50.0),
                width: Val::Percent(PERCENT_SCALE),
                height: Val::Px(1.0),
                ..default()
            },
            BackgroundColor(MORPH_CROSSHAIR_COLOR),
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ));

        // Live vector filter-curve icon + fixed-width monospace topology / frequency / Q readout
        let filter_icon = spawn_svg_icon(
            pad,
            filter_topology_icon_kind(initial_pad.filter_type),
            FILTER_CURVE_ICON_SIZE_PX,
            MORPH_FILTER_ICON_COLOR,
        );
        pad.commands().entity(filter_icon).insert((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(6.0),
                top: Val::Px(3.5),
                width: Val::Px(FILTER_CURVE_ICON_SIZE_PX),
                height: Val::Px(FILTER_CURVE_ICON_SIZE_PX),
                ..default()
            },
            crate::ui::theme::FixedThemeSurface,
            SynthMorphFilterIcon,
        ));
        pad.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(22.0),
                top: Val::Px(3.0),
                width: Val::Px(READOUT_FIXED_WIDTH_PX),
                ..default()
            },
            Text::new(format_morph_readout_with_topology(
                initial_topo,
                initial_cutoff,
                initial_res,
            )),
            TextLayout::no_wrap(),
            TextFont {
                font_size: bevy::text::FontSize::Px(PAD_UI_FONT_SIZE_PX),
                ..default()
            },
            TextColor(MORPH_READOUT_COLOR),
            crate::ui::theme::FixedThemeSurface,
            SynthMorphReadoutText,
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ));

        // Warm tactile touch puck
        pad.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(
                    initial_pad.norm_x.clamp(PUCK_MIN_X_NORM, PUCK_MAX_X_NORM) * PERCENT_SCALE,
                ),
                top: Val::Percent(
                    (PUCK_TOP_OFFSET_NORM
                        + (1.0 - initial_pad.norm_y).clamp(0.0, 1.0) * PUCK_VERTICAL_SPAN_NORM)
                        * PERCENT_SCALE,
                ),
                width: Val::Px(MORPH_PUCK_SIZE_PX),
                height: Val::Px(MORPH_PUCK_SIZE_PX),
                margin: UiRect {
                    left: Val::Px(-MORPH_PUCK_SIZE_PX * 0.5),
                    top: Val::Px(-MORPH_PUCK_SIZE_PX * 0.5),
                    ..default()
                },
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Percent(50.0)),
                ..default()
            },
            BackgroundColor(MORPH_PUCK_BG),
            BorderColor::from(Color::WHITE),
            SynthMorphCursor,
            Pickable::IGNORE,
            FocusPolicy::Pass,
        ));
    });

    attach_morph_pad_observers(&mut pad_cmd, pad_entity);
    pad_entity
}

/// Attaches `Theme::font_mono()` once onto newly spawned `SynthMorphReadoutText` entities when `AssetServer` exists.
pub(super) fn hydrate_synth_readout_mono_font(
    asset_server: Option<Res<AssetServer>>,
    mut added_q: Query<&mut TextFont, Added<SynthMorphReadoutText>>,
) {
    if added_q.is_empty() {
        return;
    }
    let Some(asset_server) = asset_server else {
        return;
    };
    let mono = asset_server.load(Theme::font_mono());
    for mut tf in &mut added_q {
        tf.font = bevy::text::FontSource::Handle(mono.clone());
    }
}

fn attach_morph_pad_observers(pad_cmd: &mut EntityCommands, pad_entity: Entity) {
    pad_cmd.observe(
        move |_: On<PointerPress>,
              q_rel: Query<&RelativeCursorPosition>,
              mut q_pad: Query<&mut SynthMorphPad>,
              mut commands: Commands| {
            if let Ok(rel) = q_rel.get(pad_entity)
                && let Some(pos) = rel.normalized
                && let Ok(mut pad) = q_pad.get_mut(pad_entity)
            {
                let (nx, ny) = normalized_cursor_to_pad_uv(pos);
                pad.norm_x = nx;
                pad.norm_y = ny;
                pad.is_dragging = true;
                commands
                    .entity(pad_entity)
                    .insert(vut::widgets::UserManipulating);
            }
        },
    );

    pad_cmd.observe(
        move |_: On<PointerDragStart>,
              q_rel: Query<&RelativeCursorPosition>,
              mut q_pad: Query<&mut SynthMorphPad>,
              mut commands: Commands| {
            if let Ok(mut pad) = q_pad.get_mut(pad_entity) {
                if let Ok(rel) = q_rel.get(pad_entity)
                    && let Some(pos) = rel.normalized
                {
                    let (nx, ny) = normalized_cursor_to_pad_uv(pos);
                    pad.norm_x = nx;
                    pad.norm_y = ny;
                }
                pad.is_dragging = true;
                commands
                    .entity(pad_entity)
                    .insert(vut::widgets::UserManipulating);
            }
        },
    );

    pad_cmd.observe(
        move |_: On<PointerDrag>,
              q_rel: Query<&RelativeCursorPosition>,
              mut q_pad: Query<&mut SynthMorphPad>| {
            if let Ok(rel) = q_rel.get(pad_entity)
                && let Some(pos) = rel.normalized
                && let Ok(mut pad) = q_pad.get_mut(pad_entity)
                && pad.is_dragging
            {
                let (nx, ny) = normalized_cursor_to_pad_uv(pos);
                pad.norm_x = nx;
                pad.norm_y = ny;
            }
        },
    );

    pad_cmd.observe(
        move |_: On<PointerDragEnd>,
              mut q_pad: Query<&mut SynthMorphPad>,
              mut commands: Commands| {
            if let Ok(mut pad) = q_pad.get_mut(pad_entity) {
                pad.is_dragging = false;
            }
            commands
                .entity(pad_entity)
                .remove::<vut::widgets::UserManipulating>();
        },
    );

    pad_cmd.observe(
        move |_: On<PointerRelease>,
              mut q_pad: Query<&mut SynthMorphPad>,
              mut commands: Commands| {
            if let Ok(mut pad) = q_pad.get_mut(pad_entity) {
                pad.is_dragging = false;
            }
            commands
                .entity(pad_entity)
                .remove::<vut::widgets::UserManipulating>();
        },
    );
}
