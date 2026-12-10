//! Archetype mini-lenses, real DSP node bypass, and `[Seed]` / `[Snap]` micro-actions.

mod archetypes;
#[cfg(test)]
mod tests;

use std::f32::consts::TAU;

pub use archetypes::*;
use bevy::{
    prelude::*,
    ui::{
        AlignItems, BorderRadius, FlexDirection, FocusPolicy, JustifyContent, Overflow, UiRect, Val,
    },
};
use vut::Interaction;

use crate::{
    audio::{
        backend::{AudioBackend, AudioCommand},
        graph::NodeId,
        music::Transport,
    },
    core::{events::AppEvent, metadata::IsBypassed, state::TonaRackState},
    ui::{
        theme::{Theme, ThemePalette, WorkspaceThemeMode},
        widgets::{
            Selected,
            knob::Knob,
            node::{NodeCollapsed, NodeHeader, NodeHeaderTitle, NodeStatusLed, NodeViewport},
            svg_icons::SvgIcon,
        },
    },
};

/// Height of the compact `BlocksLensStrip` in pixels.
const LENS_STRIP_HEIGHT_PX: f32 = 20.0;
/// Width of the compact `BlocksLensStrip` in pixels.
const LENS_STRIP_WIDTH_PX: f32 = 128.0;
/// Border radius of the recessed OLED lens strip and tactile action chiclets.
const LENS_CORNER_RADIUS_PX: f32 = 4.5;
/// Machined bezel border thickness around `BlocksLensStrip`.
const LENS_BORDER_PX: f32 = 1.0;
/// Corner radius of tactile micro-action buttons (`Bypass`, `Seed`, `Snap`).
const MICRO_BTN_RADIUS_PX: f32 = 4.0;
/// Width percentage of a single lens bar column.
const LENS_BAR_WIDTH_PCT: f32 = 7.2;
/// Corner radius of a single lens bar column.
const LENS_BAR_RADIUS_PX: f32 = 1.5;
/// Percentage factor mapping `[0.0, 1.0]` bar heights to `[0.0, 100.0]`.
const PERCENT_SCALE: f32 = 100.0;
/// Minimum bar height percentage so bars remain visible at rest.
const MIN_BAR_HEIGHT_PCT: f32 = 12.0;
/// Maximum bar height percentage.
const MAX_BAR_HEIGHT_PCT: f32 = 96.0;
/// Minimum bar height percentage change required to trigger a layout write.
const BAR_HEIGHT_UPDATE_EPS_PCT: f32 = 0.25;
/// Golden-ratio step used for deterministic `[Seed]` parameter mutation.
const GOLDEN_RATIO_SEED_STEP: f32 = 0.618_034;
/// Index stride mixed into `[Seed]` golden-ratio progression.
const SEED_INDEX_STRIDE: f32 = 1.37;
/// Weight retaining current parameter position during `[Seed]`.
const SEED_CURRENT_WEIGHT: f32 = 0.35;
/// Weight introducing new variation during `[Seed]`.
const SEED_OFFSET_WEIGHT: f32 = 0.65;
/// Safe lower normalized bound produced by `[Seed]`.
const SEED_NORM_MIN: f32 = 0.08;
/// Safe upper normalized bound produced by `[Seed]`.
const SEED_NORM_MAX: f32 = 0.92;
/// Quantization grid divisions used by `[Snap]` on linear normalized parameters.
const SNAP_GRID_DIVISIONS: f32 = 8.0;
/// Minimum frequency (Hz) snapped to 12-TET pitch classes.
const MIN_PITCH_SNAP_HZ: f32 = 15.0;
/// Maximum discrete enum-like knob span treated as an integer selector.
const MAX_DISCRETE_ENUM_SPAN: f32 = 16.0;
/// Reference A4 frequency in Hz for 12-TET semitone snapping.
const A4_FREQ_HZ: f32 = 440.0;
/// Semitones per octave.
const SEMITONES_PER_OCTAVE: f32 = 12.0;
/// Phase speed multiplier in radians per second.
const PHASE_RAD_PER_SEC: f32 = 3.6;
/// Phase comparison epsilon.
const PHASE_UPDATE_EPS: f32 = 1e-4;
/// Minimum parameter range avoiding division by zero.
const MIN_PARAM_SPAN: f32 = 1e-6;
/// Maximum parent walk depth when locating a node's `NodeViewport`.
const MAX_VIEWPORT_ANCESTOR_DEPTH: usize = 8;
/// Default normalized parameter value when a node has fewer than two knobs.
const DEFAULT_KNOB_NORM: f32 = 0.5;
/// Light-mode dimmed anodized aluminum node background when `NodeBypassed` is active.
/// Prefer [`ThemePalette::bypassed_surface`] via [`WorkspaceThemeMode::palette`] at runtime.
pub const BYPASSED_NODE_BG: Color = ThemePalette::LIGHT.bypassed_surface;
/// Light-mode dimmed brushed-aluminum header background when `NodeBypassed` is active.
/// Prefer [`ThemePalette::bypassed_header`] via [`WorkspaceThemeMode::palette`] at runtime.
pub const BYPASSED_HEADER_BG: Color = ThemePalette::LIGHT.bypassed_header;
/// Light-mode muted anodized border color when `NodeBypassed` is active.
/// Prefer [`ThemePalette::bypassed_border`] via [`WorkspaceThemeMode::palette`] at runtime.
pub const BYPASSED_BORDER_COLOR: Color = ThemePalette::LIGHT.bypassed_border;
/// Light-mode frozen bar color inside the OLED strip when `NodeBypassed` is active.
/// Prefer [`ThemePalette::bypassed_bar`] via [`WorkspaceThemeMode::palette`] at runtime.
pub const FROZEN_BAR_COLOR: Color = ThemePalette::LIGHT.bypassed_bar;
/// Recessed jet-black OLED background of `BlocksLensStrip`.
const LENS_STRIP_BG: Color = Theme::OLED_BG;
/// Active bypass keycap background.
const BYPASS_BTN_ACTIVE_BG: Color = Theme::ACCENT_PRIMARY;
/// Active bypass keycap icon color for crisp contrast on signal orange.
const BYPASS_BTN_ACTIVE_ICON: Color = Color::WHITE;
/// Resting tactile keycap micro-action button background (remapped to dark palette on spawn).
const MICRO_BTN_IDLE_BG: Color = Theme::CHASSIS_KEYCAP;
/// Micro-button font size in pixels.
const ACTION_BTN_FONT_SIZE_PX: f32 = 9.0;
/// Micro-button width in pixels.
const ACTION_BTN_WIDTH_PX: f32 = 28.0;
/// Micro-button height in pixels.
const ACTION_BTN_HEIGHT_PX: f32 = 24.0;
/// Extra vertical padding for the micro-button row.
const ACTION_ROW_EXTRA_HEIGHT_PX: f32 = 2.0;
/// Horizontal gap between micro-buttons.
const ACTION_ROW_GAP_PX: f32 = 6.0;
/// Micro-button icon size in pixels.
const ACTION_BTN_ICON_SIZE_PX: f32 = 14.0;
/// Micro-button horizontal padding in pixels.
const ACTION_BTN_PAD_X_PX: f32 = 5.0;
/// Inner gap between icon and optional label inside a micro-button.
const ACTION_BTN_INNER_GAP_PX: f32 = 3.0;
/// Vertical gap and padding inside lens wrappers.
const LENS_INNER_GAP_PX: f32 = 2.5;
/// Bottom margin below lens wrapper.
const LENS_BOTTOM_MARGIN_PX: f32 = 5.0;

/// Marker component placed on a `NodeViewport` when the node is bypassed in the DSP graph.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct NodeBypassed;

/// Marker component for the archetype visualizer strip inside a node.
///
/// Caches its ancestor `NodeViewport` and first two `Knob` entities to avoid per-frame DFS.
#[derive(Component, Debug, Clone, Copy)]
pub struct BlocksLensStrip {
    /// Archetype governing the bar animation math.
    pub archetype: BlocksLensArchetype,
    /// Last applied phase in radians (`0.0` when frozen, wrapped modulo `TAU`).
    pub current_phase_rad: f32,
    /// Whether the strip is currently frozen due to `NodeBypassed`.
    pub is_frozen: bool,
    /// Cached ancestor `NodeViewport` entity.
    pub cached_viewport: Option<Entity>,
    /// Cached first two `Knob` entities belonging to this node.
    pub cached_knobs: [Option<Entity>; 2],
    /// Whether `cached_knobs` have already been resolved against the spawned node subtree.
    pub knobs_resolved: bool,
}

/// Marker component for an individual bar inside a `BlocksLensStrip`.
#[derive(Component, Debug, Clone, Copy)]
pub struct BlocksLensBar {
    /// Column index in `0..BLOCKS_LENS_BAR_COUNT`.
    pub index: usize,
    /// Archetype governing this bar.
    pub archetype: BlocksLensArchetype,
}

/// Interactive button inside a node that toggles real DSP bypass and card desaturation.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct NodeBypassButton;

/// Interactive micro-action button that deterministically mutates a node's parameters (`[Seed]`).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct NodeSeedButton {
    /// Monotonic seed counter incremented on each click.
    pub seed_step: u32,
}

/// Interactive micro-action button that quantizes a node's parameters to musical steps (`[Snap]`).
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct NodeSnapButton;

type ViewportBypassQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Has<NodeBypassed>,
        Has<NodeCollapsed>,
        Option<&'static NodeId>,
    ),
    With<NodeViewport>,
>;
type BypassButtonQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static Interaction), (With<NodeBypassButton>, Changed<Interaction>)>;
type SnapButtonQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static Interaction), (With<NodeSnapButton>, Changed<Interaction>)>;
type SeedButtonQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Interaction, &'static mut NodeSeedButton),
    Changed<Interaction>,
>;
type ViewportVisualQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Has<NodeBypassed>,
        Has<Selected>,
        &'static mut BackgroundColor,
        &'static mut BorderColor,
    ),
    With<NodeViewport>,
>;
type HeaderVisualQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static ChildOf,
        &'static mut BackgroundColor,
        &'static mut BorderColor,
        Option<&'static crate::ui::widgets::node::NodeHeaderAccent>,
    ),
    (With<NodeHeader>, Without<NodeViewport>),
>;
type MicroBtnFilter = Or<(
    With<NodeBypassButton>,
    With<NodeSeedButton>,
    With<NodeSnapButton>,
)>;
type BypassBtnVisualQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Has<NodeBypassButton>,
        &'static mut BackgroundColor,
        Option<&'static Children>,
    ),
    (MicroBtnFilter, Without<NodeViewport>, Without<NodeHeader>),
>;
type HeaderTitleInkQuery<'w, 's> =
    Query<'w, 's, (Entity, &'static mut TextColor), With<NodeHeaderTitle>>;
type HeaderLedQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static NodeStatusLed, &'static mut BackgroundColor),
    (
        With<NodeStatusLed>,
        Without<NodeViewport>,
        Without<NodeHeader>,
        Without<NodeBypassButton>,
        Without<NodeSeedButton>,
        Without<NodeSnapButton>,
    ),
>;
type BypassDetailQueries<'w, 's> = (
    HeaderTitleInkQuery<'w, 's>,
    HeaderLedQuery<'w, 's>,
    Query<'w, 's, &'static mut SvgIcon>,
);

/// Spawns the micro-action bar (`Bypass`, `Seed`, `Snap`) and optional `BlocksLensStrip`.
pub fn spawn_blocks_lens_and_actions(commands: &mut Commands, parent: Entity, module_name: &str) {
    let archetype_opt = BlocksLensArchetype::from_module_name(module_name);
    let accent = archetype_opt.map_or(Theme::ACCENT_PRIMARY, BlocksLensArchetype::accent_color);

    commands.entity(parent).with_children(|content| {
        if let Some(archetype) = archetype_opt {
            content
                .spawn((
                    Node {
                        width: Val::Px(LENS_STRIP_WIDTH_PX),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: Val::Px(LENS_INNER_GAP_PX),
                        margin: UiRect::bottom(Val::Px(LENS_BOTTOM_MARGIN_PX)),
                        ..default()
                    },
                    Pickable::IGNORE,
                    FocusPolicy::Pass,
                    Transform::default(),
                    GlobalTransform::default(),
                ))
                .with_children(|wrapper| {
                    wrapper
                        .spawn((
                            Node {
                                width: Val::Px(LENS_STRIP_WIDTH_PX),
                                height: Val::Px(LENS_STRIP_HEIGHT_PX),
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::FlexEnd,
                                justify_content: JustifyContent::SpaceBetween,
                                padding: UiRect::all(Val::Px(LENS_INNER_GAP_PX)),
                                border: UiRect::all(Val::Px(LENS_BORDER_PX)),
                                border_radius: BorderRadius::all(Val::Px(LENS_CORNER_RADIUS_PX)),
                                overflow: Overflow::clip(),
                                ..default()
                            },
                            BackgroundColor(LENS_STRIP_BG),
                            BorderColor::from(Theme::OLED_BORDER),
                            BlocksLensStrip {
                                archetype,
                                current_phase_rad: 0.0,
                                is_frozen: false,
                                cached_viewport: None,
                                cached_knobs: [None, None],
                                knobs_resolved: false,
                            },
                            Pickable::IGNORE,
                            FocusPolicy::Pass,
                            Transform::default(),
                            GlobalTransform::default(),
                        ))
                        .with_children(|strip| {
                            for i in 0..BLOCKS_LENS_BAR_COUNT {
                                let h_norm = archetype.compute_bar_height_norm(
                                    i,
                                    DEFAULT_KNOB_NORM,
                                    DEFAULT_KNOB_NORM,
                                    0.0,
                                    false,
                                );
                                let h_pct = (h_norm * PERCENT_SCALE)
                                    .clamp(MIN_BAR_HEIGHT_PCT, MAX_BAR_HEIGHT_PCT);
                                strip.spawn((
                                    Node {
                                        width: Val::Percent(LENS_BAR_WIDTH_PCT),
                                        height: Val::Percent(h_pct),
                                        border_radius: BorderRadius::all(Val::Px(
                                            LENS_BAR_RADIUS_PX,
                                        )),
                                        ..default()
                                    },
                                    BackgroundColor(accent),
                                    BlocksLensBar {
                                        index: i,
                                        archetype,
                                    },
                                    Pickable::IGNORE,
                                    FocusPolicy::Pass,
                                ));
                            }
                        });
                    spawn_micro_actions_row(wrapper);
                });
        } else {
            spawn_micro_actions_row(content);
        }
    });
}

fn spawn_micro_actions_row(parent: &mut ChildSpawnerCommands) {
    parent
        .spawn((
            Node {
                width: Val::Auto,
                height: Val::Px(ACTION_BTN_HEIGHT_PX + ACTION_ROW_EXTRA_HEIGHT_PX),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(ACTION_ROW_GAP_PX),
                margin: UiRect::bottom(Val::Px(LENS_BOTTOM_MARGIN_PX)),
                ..default()
            },
            crate::ui::widgets::expansion::ParameterItem {
                param_name: "node_micro_actions".to_string(),
                expanded_height: 0.0,
            },
            Pickable::IGNORE,
            FocusPolicy::Pass,
            Transform::default(),
            GlobalTransform::default(),
        ))
        .with_children(|row| {
            spawn_micro_pill(
                row,
                crate::ui::widgets::svg_icons::SvgIconKind::PowerBypass,
                None,
                Theme::INK_SECONDARY,
                NodeBypassButton,
            );
            spawn_micro_pill(
                row,
                crate::ui::widgets::svg_icons::SvgIconKind::DiceSeed,
                None,
                Theme::INK_SECONDARY,
                NodeSeedButton { seed_step: 0 },
            );
            spawn_micro_pill(
                row,
                crate::ui::widgets::svg_icons::SvgIconKind::MagnetSnap,
                None,
                Theme::INK_SECONDARY,
                NodeSnapButton,
            );
        });
}

fn spawn_micro_pill<C: Component>(
    row: &mut ChildSpawnerCommands,
    icon_kind: crate::ui::widgets::svg_icons::SvgIconKind,
    label: Option<&str>,
    accent: Color,
    marker: C,
) {
    row.spawn((
        Node {
            width: Val::Px(ACTION_BTN_WIDTH_PX),
            height: Val::Px(ACTION_BTN_HEIGHT_PX),
            padding: UiRect::horizontal(Val::Px(ACTION_BTN_PAD_X_PX)),
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(ACTION_BTN_INNER_GAP_PX),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            border_radius: BorderRadius::all(Val::Px(MICRO_BTN_RADIUS_PX)),
            ..default()
        },
        BackgroundColor(MICRO_BTN_IDLE_BG),
        vut::Button,
        Interaction::default(),
        FocusPolicy::Block,
        marker,
        Transform::default(),
        GlobalTransform::default(),
    ))
    .with_children(|btn| {
        crate::ui::widgets::svg_icons::spawn_svg_icon(
            btn,
            icon_kind,
            ACTION_BTN_ICON_SIZE_PX,
            accent,
        );
        if let Some(lbl) = label {
            btn.spawn((
                Text::new(lbl),
                TextFont {
                    font_size: bevy::text::FontSize::Px(ACTION_BTN_FONT_SIZE_PX),
                    ..default()
                },
                TextColor(accent),
                Pickable::IGNORE,
                FocusPolicy::Pass,
                Node::default(),
                Transform::default(),
                GlobalTransform::default(),
            ));
        }
    });
}

fn find_ancestor_viewport(
    start: Entity,
    q_parents: &Query<&ChildOf>,
    q_viewports: &ViewportBypassQuery,
) -> Option<(Entity, bool, bool, Option<NodeId>)> {
    let mut current = start;
    for _ in 0..MAX_VIEWPORT_ANCESTOR_DEPTH {
        if let Ok((ent, bypassed, collapsed, node_id)) = q_viewports.get(current) {
            return Some((ent, bypassed, collapsed, node_id.copied()));
        }
        if let Ok(parent) = q_parents.get(current) {
            current = parent.0;
        } else {
            break;
        }
    }
    None
}

/// Toggles real DSP bypass and `IsBypassed` metadata when `NodeBypassButton` is pressed.
pub fn handle_node_bypass_toggle(
    mut commands: Commands,
    q_buttons: BypassButtonQuery,
    q_parents: Query<&ChildOf>,
    q_viewports: ViewportBypassQuery,
    mut state: ResMut<TonaRackState>,
    backend: Option<Res<AudioBackend>>,
    undo_stack: Option<Res<crate::ui::undo::UndoStack>>,
) {
    let has_undo = undo_stack.is_some();
    for (btn_entity, interaction) in &q_buttons {
        if *interaction != Interaction::Pressed {
            continue;
        }
        if let Some((root_entity, is_bypassed, _, node_id_opt)) =
            find_ancestor_viewport(btn_entity, &q_parents, &q_viewports)
        {
            let next_bypassed = !is_bypassed;
            if has_undo && let Some(node_id) = node_id_opt {
                let cmd = crate::ui::selection_tools::ToggleNodeBypassCommand::new(
                    node_id,
                    is_bypassed,
                    next_bypassed,
                );
                commands.queue(move |world: &mut World| {
                    world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                        stack.push(cmd, world);
                    });
                });
                continue;
            }
            if next_bypassed {
                commands.entity(root_entity).insert(NodeBypassed);
            } else {
                commands.entity(root_entity).remove::<NodeBypassed>();
            }
            if let Some(node_id) = node_id_opt {
                if let Some(node_data) = state.nodes.get_mut(&node_id.0) {
                    node_data.metadata.insert(IsBypassed(next_bypassed));
                }
                if let Some(ref audio_backend) = backend {
                    audio_backend.send_cmd_with_ack(
                        AudioCommand::SetNodeBypass(node_id.into(), next_bypassed),
                        "SetNodeBypass",
                        Some(node_id),
                    );
                }
            }
        }
    }
}

type BypassVisualDirtyFilter = Or<(
    Added<NodeViewport>,
    Added<NodeBypassed>,
    Added<Selected>,
    Added<NodeHeader>,
    Added<NodeBypassButton>,
)>;

/// Desaturates and darkens `NodeViewport`, `NodeHeader`, status LED, title ink, and
/// `NodeBypassButton` surfaces according to the active [`WorkspaceThemeMode`] when
/// `NodeBypassed` is active.
///
/// Preserves the theme's selected border on selected non-bypassed nodes and restores it on un-bypass.
pub fn update_node_bypass_visuals(
    theme_mode: Option<Res<WorkspaceThemeMode>>,
    mut q_viewports: ViewportVisualQuery,
    mut q_headers: HeaderVisualQuery,
    mut q_bypass_btns: BypassBtnVisualQuery,
    (mut q_titles, mut q_leds, mut q_icons): BypassDetailQueries,
    (q_parents, q_dirty): (Query<&ChildOf>, Query<(), BypassVisualDirtyFilter>),
    mut removed: (RemovedComponents<NodeBypassed>, RemovedComponents<Selected>),
) {
    let had_removal = removed.0.read().count() > 0 || removed.1.read().count() > 0;
    let theme_changed = theme_mode.as_ref().is_some_and(DetectChanges::is_changed);
    if !had_removal && !theme_changed && q_dirty.is_empty() {
        return;
    }
    let palette = WorkspaceThemeMode::resolve(theme_mode.as_deref()).palette();

    for (_, is_bypassed, is_selected, mut bg, mut border) in &mut q_viewports {
        let target_bg = if is_bypassed {
            palette.bypassed_surface
        } else {
            palette.chassis_surface
        };
        if bg.0 != target_bg {
            bg.0 = target_bg;
        }
        let target_border = if is_bypassed {
            palette.bypassed_border
        } else if is_selected {
            palette.selected_border
        } else {
            palette.chassis_border
        };
        let expected_border = BorderColor::from(target_border);
        if *border != expected_border {
            *border = expected_border;
        }
    }

    for (parent, mut header_bg, mut header_border, header_accent) in &mut q_headers {
        if let Ok((_, is_bypassed, _, _, _)) = q_viewports.get(parent.0) {
            let target_hdr = if is_bypassed {
                palette.bypassed_header
            } else {
                palette.chassis_header
            };
            if header_bg.0 != target_hdr {
                header_bg.0 = target_hdr;
            }
            let active_accent = header_accent.map_or(Theme::ACCENT_PRIMARY, |a| a.0);
            let target_hdr_border = if is_bypassed {
                BorderColor {
                    top: palette.bypassed_border,
                    right: Color::NONE,
                    bottom: palette.bypassed_border,
                    left: Color::NONE,
                }
            } else {
                BorderColor {
                    top: active_accent,
                    right: Color::NONE,
                    bottom: palette.chassis_seam,
                    left: Color::NONE,
                }
            };
            if *header_border != target_hdr_border {
                *header_border = target_hdr_border;
            }
        }
    }

    for (title_ent, mut title_color) in &mut q_titles {
        let mut current = title_ent;
        let mut bypassed = false;
        for _ in 0..MAX_VIEWPORT_ANCESTOR_DEPTH {
            if let Ok((_, is_byp, _, _, _)) = q_viewports.get(current) {
                bypassed = is_byp;
                break;
            }
            if let Ok(p) = q_parents.get(current) {
                current = p.0;
            } else {
                break;
            }
        }
        let target_ink = if bypassed {
            palette.bypassed_ink
        } else {
            palette.ink_primary
        };
        if title_color.0 != target_ink {
            title_color.0 = target_ink;
        }
    }

    for (led_ent, led, mut led_bg) in &mut q_leds {
        let mut current = led_ent;
        let mut bypassed = false;
        for _ in 0..MAX_VIEWPORT_ANCESTOR_DEPTH {
            if let Ok((_, is_byp, _, _, _)) = q_viewports.get(current) {
                bypassed = is_byp;
                break;
            }
            if let Ok(p) = q_parents.get(current) {
                current = p.0;
            } else {
                break;
            }
        }
        let target_led = if bypassed {
            palette.bypassed_border
        } else {
            led.0
        };
        if led_bg.0 != target_led {
            led_bg.0 = target_led;
        }
    }

    for (btn_ent, is_bypass_btn, mut btn_bg, children_opt) in &mut q_bypass_btns {
        let mut current = btn_ent;
        let mut bypassed = false;
        for _ in 0..MAX_VIEWPORT_ANCESTOR_DEPTH {
            if let Ok((_, is_byp, _, _, _)) = q_viewports.get(current) {
                bypassed = is_byp;
                break;
            }
            if let Ok(p) = q_parents.get(current) {
                current = p.0;
            } else {
                break;
            }
        }
        let (target_btn_bg, target_icon_color) = if bypassed && is_bypass_btn {
            (BYPASS_BTN_ACTIVE_BG, BYPASS_BTN_ACTIVE_ICON)
        } else if bypassed {
            (palette.bypassed_header, palette.bypassed_ink)
        } else {
            (palette.chassis_keycap, palette.ink_secondary)
        };
        if btn_bg.0 != target_btn_bg {
            btn_bg.0 = target_btn_bg;
        }
        if let Some(children) = children_opt {
            for &child in children {
                if let Ok(mut icon) = q_icons.get_mut(child)
                    && icon.color != target_icon_color
                {
                    icon.color = target_icon_color;
                }
            }
        }
    }
}

/// Resolves and caches the first two `Knob` entities belonging to `root_entity`.
fn resolve_strip_knobs(
    root_entity: Entity,
    q_children: &Query<&Children>,
    q_knobs: &Query<Ref<Knob>>,
    stack: &mut Vec<Entity>,
) -> [Option<Entity>; 2] {
    let mut out = [None, None];
    let mut found = 0usize;
    stack.clear();
    stack.push(root_entity);
    while let Some(curr) = stack.pop() {
        if q_knobs.contains(curr) {
            out[found] = Some(curr);
            found += 1;
            if found == 2 {
                break;
            }
        }
        if let Ok(children) = q_children.get(curr) {
            stack.extend_from_slice(children);
        }
    }
    out
}

fn normalized_knob_value(knob: &Knob) -> f32 {
    let span = (knob.max - knob.min).abs().max(MIN_PARAM_SPAN);
    ((knob.value - knob.min) / span).clamp(0.0, 1.0)
}

type LensPausedWakeFilter = Or<(Changed<Knob>, Added<NodeBypassed>, Changed<NodeCollapsed>)>;

type LensStripWakeParams<'w, 's> = (
    Query<'w, 's, (Entity, &'static mut BlocksLensStrip)>,
    Query<'w, 's, (), LensPausedWakeFilter>,
    RemovedComponents<'w, 's, NodeBypassed>,
);

/// Animates `BlocksLensStrip` bars from cached knob entities while transport is playing.
///
/// Skips collapsed nodes and idle paused frames unless knobs or bypass state change.
pub fn update_blocks_lenses(
    (time, transport, theme_mode): (
        Res<Time>,
        Option<Res<Transport>>,
        Option<Res<WorkspaceThemeMode>>,
    ),
    (q_parents, q_children): (Query<&ChildOf>, Query<&Children>),
    q_viewports: ViewportBypassQuery,
    q_knobs: Query<Ref<Knob>>,
    (mut q_strips, q_wake, mut removed_bypass): LensStripWakeParams,
    mut q_bars: Query<(&BlocksLensBar, &mut Node, &mut BackgroundColor)>,
    mut stack: Local<Vec<Entity>>,
) {
    let had_unbypass = removed_bypass.read().count() > 0;
    let theme_changed = theme_mode.as_ref().is_some_and(DetectChanges::is_changed);
    let is_playing = transport.as_ref().is_none_or(|t| t.is_playing);
    let paused_clean = !is_playing && !had_unbypass && !theme_changed && q_wake.is_empty();
    let palette = WorkspaceThemeMode::resolve(theme_mode.as_deref()).palette();

    let phase_now = (time.elapsed_secs() * PHASE_RAD_PER_SEC).rem_euclid(TAU);

    for (strip_entity, mut strip) in &mut q_strips {
        let strip_added = strip.is_added();
        if paused_clean && !strip_added {
            continue;
        }
        let vp_state = if let Some(vp) = strip.cached_viewport
            && let Ok((ent, byp, col, _)) = q_viewports.get(vp)
        {
            Some((ent, byp, col))
        } else {
            find_ancestor_viewport(strip_entity, &q_parents, &q_viewports)
                .map(|(ent, byp, col, _)| (ent, byp, col))
        };

        let (root_opt, is_bypassed, is_collapsed) = match vp_state {
            Some((ent, byp, col)) => (Some(ent), byp, col),
            None => (None, false, false),
        };

        if is_collapsed {
            continue;
        }

        if strip.cached_viewport != root_opt {
            strip.cached_viewport = root_opt;
            strip.knobs_resolved = false;
        }

        if let Some(root_entity) = root_opt {
            let cache_stale = strip
                .cached_knobs
                .iter()
                .flatten()
                .any(|&e| !q_knobs.contains(e));
            if !strip.knobs_resolved || cache_stale {
                strip.cached_knobs =
                    resolve_strip_knobs(root_entity, &q_children, &q_knobs, &mut stack);
                strip.knobs_resolved = true;
            }
        }

        let knobs_changed = strip
            .cached_knobs
            .iter()
            .flatten()
            .any(|&e| q_knobs.get(e).is_ok_and(|k| k.is_changed()));
        let freeze_changed = strip.is_frozen != is_bypassed;

        if !strip_added
            && !knobs_changed
            && !freeze_changed
            && !theme_changed
            && (!is_playing || is_bypassed)
        {
            continue;
        }

        let primary_norm = if let Some(e) = strip.cached_knobs[0]
            && let Ok(k) = q_knobs.get(e)
        {
            normalized_knob_value(&k)
        } else {
            DEFAULT_KNOB_NORM
        };
        let secondary_norm = if let Some(e) = strip.cached_knobs[1]
            && let Ok(k) = q_knobs.get(e)
        {
            normalized_knob_value(&k)
        } else {
            DEFAULT_KNOB_NORM
        };

        let target_phase = if is_bypassed {
            0.0
        } else if is_playing {
            phase_now
        } else {
            strip.current_phase_rad
        };

        if freeze_changed || (strip.current_phase_rad - target_phase).abs() > PHASE_UPDATE_EPS {
            strip.is_frozen = is_bypassed;
            strip.current_phase_rad = target_phase;
        }

        let bar_color = if is_bypassed {
            palette.bypassed_bar
        } else {
            strip.archetype.accent_color()
        };

        if let Ok(children) = q_children.get(strip_entity) {
            for &child in children {
                if let Ok((bar, mut bar_node, mut bg)) = q_bars.get_mut(child) {
                    let h_norm = bar.archetype.compute_bar_height_norm(
                        bar.index,
                        primary_norm,
                        secondary_norm,
                        target_phase,
                        is_bypassed,
                    );
                    let h_pct = if h_norm.is_finite() {
                        (h_norm * PERCENT_SCALE).clamp(MIN_BAR_HEIGHT_PCT, MAX_BAR_HEIGHT_PCT)
                    } else {
                        MIN_BAR_HEIGHT_PCT
                    };
                    let height_changed = match bar_node.height {
                        Val::Percent(cur) => (cur - h_pct).abs() > BAR_HEIGHT_UPDATE_EPS_PCT,
                        _ => true,
                    };
                    if height_changed {
                        bar_node.height = Val::Percent(h_pct);
                    }
                    if bg.0 != bar_color {
                        bg.0 = bar_color;
                    }
                }
            }
        }
    }
}

type KnobWithEncoderQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Knob,
        Option<&'static mut vut::widgets::encoder::EncoderState>,
        Option<&'static mut vut::widgets::encoder::EncoderMomentum>,
    ),
>;

/// Handles deterministic `[Seed]` parameter variation and musical `[Snap]` quantization.
pub fn handle_node_seed_and_snap_actions(
    mut commands: Commands,
    (mut q_seed, q_snap): (SeedButtonQuery, SnapButtonQuery),
    (q_parents, q_children): (Query<&ChildOf>, Query<&Children>),
    q_viewports: ViewportBypassQuery,
    mut q_knobs: KnobWithEncoderQuery,
    mut app_events: MessageWriter<AppEvent>,
    undo_stack: Option<Res<crate::ui::undo::UndoStack>>,
) {
    let has_undo = undo_stack.is_some();
    for (btn_entity, interaction, mut seed_btn) in &mut q_seed {
        if *interaction != Interaction::Pressed {
            continue;
        }
        seed_btn.seed_step = seed_btn.seed_step.wrapping_add(1);
        let step_num = seed_btn.seed_step;
        if let Some((root_entity, _, _, node_id_opt)) =
            find_ancestor_viewport(btn_entity, &q_parents, &q_viewports)
        {
            let deltas = apply_knob_transform_on_node(
                root_entity,
                node_id_opt,
                &q_children,
                &mut q_knobs,
                &mut app_events,
                |idx, knob| {
                    let span = (knob.max - knob.min).max(0.0);
                    if span <= MIN_PARAM_SPAN {
                        return knob.value;
                    }
                    let cur_norm = ((knob.value - knob.min) / span).clamp(0.0, 1.0);
                    let offset = ((step_num as f32 + (idx as f32 + 1.0) * SEED_INDEX_STRIDE)
                        * GOLDEN_RATIO_SEED_STEP)
                        .fract();
                    let next_norm = (cur_norm * SEED_CURRENT_WEIGHT + offset * SEED_OFFSET_WEIGHT)
                        .clamp(SEED_NORM_MIN, SEED_NORM_MAX);
                    let raw = (knob.min + next_norm * span).clamp(knob.min, knob.max);
                    normalize_discrete_knob_value(knob, raw)
                },
            );
            if has_undo
                && let Some(node_id) = node_id_opt
                && !deltas.is_empty()
            {
                let cmd = crate::ui::selection_tools::BatchUpdateParamsCommand::new(
                    "Seed Node",
                    node_id,
                    deltas,
                );
                commands.queue(move |world: &mut World| {
                    world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                        stack.push(cmd, world);
                    });
                });
            }
        }
    }

    for (btn_entity, interaction) in &q_snap {
        if *interaction != Interaction::Pressed {
            continue;
        }
        if let Some((root_entity, _, _, node_id_opt)) =
            find_ancestor_viewport(btn_entity, &q_parents, &q_viewports)
        {
            let deltas = apply_knob_transform_on_node(
                root_entity,
                node_id_opt,
                &q_children,
                &mut q_knobs,
                &mut app_events,
                |_, knob| quantize_knob_value(knob),
            );
            if has_undo
                && let Some(node_id) = node_id_opt
                && !deltas.is_empty()
            {
                let cmd = crate::ui::selection_tools::BatchUpdateParamsCommand::new(
                    "Snap Node",
                    node_id,
                    deltas,
                );
                commands.queue(move |world: &mut World| {
                    world.resource_scope(|world, mut stack: Mut<crate::ui::undo::UndoStack>| {
                        stack.push(cmd, world);
                    });
                });
            }
        }
    }
}

fn is_power_of_two_knob(lower_param_name: &str) -> bool {
    lower_param_name.contains("table_size") || lower_param_name.contains("fft")
}

fn is_integer_knob(knob: &Knob, lower_param_name: &str) -> bool {
    if matches!(
        lower_param_name,
        "unison"
            | "voices"
            | "window"
            | "oversample"
            | "midi_controlled"
            | "octaves"
            | "stages"
            | "steps"
            | "bars"
    ) {
        return true;
    }
    let span = knob.max - knob.min;
    span <= MAX_DISCRETE_ENUM_SPAN
        && knob.min.fract() == 0.0
        && knob.max.fract() == 0.0
        && knob.default_value.fract() == 0.0
        && (lower_param_name.contains("mode")
            || lower_param_name.contains("type")
            || lower_param_name.contains("shape"))
}

fn normalize_discrete_knob_value(knob: &Knob, candidate: f32) -> f32 {
    let lower = knob.param_name.to_ascii_lowercase();
    if is_power_of_two_knob(&lower) {
        let exp = candidate.max(1.0).log2().round();
        return exp.exp2().clamp(knob.min, knob.max);
    }
    if is_integer_knob(knob, &lower) {
        return candidate.round().clamp(knob.min, knob.max);
    }
    candidate.clamp(knob.min, knob.max)
}

fn quantize_knob_value(knob: &Knob) -> f32 {
    let lower = knob.param_name.to_ascii_lowercase();
    if is_power_of_two_knob(&lower) || is_integer_knob(knob, &lower) {
        return normalize_discrete_knob_value(knob, knob.value);
    }
    if (lower.contains("freq") || lower.contains("cutoff")) && knob.value > MIN_PITCH_SNAP_HZ {
        let semitone = (SEMITONES_PER_OCTAVE * (knob.value / A4_FREQ_HZ).log2()).round();
        let snapped_hz = A4_FREQ_HZ * (semitone / SEMITONES_PER_OCTAVE).exp2();
        return snapped_hz.clamp(knob.min, knob.max);
    }
    let span = (knob.max - knob.min).max(0.0);
    if span <= MIN_PARAM_SPAN {
        return knob.value;
    }
    let norm = ((knob.value - knob.min) / span).clamp(0.0, 1.0);
    let snapped_norm = (norm * SNAP_GRID_DIVISIONS).round() / SNAP_GRID_DIVISIONS;
    (knob.min + snapped_norm * span).clamp(knob.min, knob.max)
}

fn apply_knob_transform_on_node<F: FnMut(usize, &Knob) -> f32>(
    root_entity: Entity,
    node_id_opt: Option<NodeId>,
    q_children: &Query<&Children>,
    q_knobs: &mut KnobWithEncoderQuery,
    app_events: &mut MessageWriter<AppEvent>,
    mut transform_fn: F,
) -> Vec<crate::ui::selection_tools::ParamDeltaEntry> {
    let mut knob_entities = Vec::new();
    let mut stack = vec![root_entity];
    while let Some(curr) = stack.pop() {
        if q_knobs.contains(curr) {
            knob_entities.push(curr);
        }
        if let Ok(children) = q_children.get(curr) {
            stack.extend_from_slice(children);
        }
    }

    let mut deltas = Vec::new();
    for (idx, k_ent) in knob_entities.into_iter().enumerate() {
        if let Ok((mut knob, opt_enc_state, opt_mom)) = q_knobs.get_mut(k_ent) {
            let old_val = knob.value;
            let next_val = transform_fn(idx, &knob);
            if (next_val - old_val).abs() > MIN_PARAM_SPAN {
                deltas.push(crate::ui::selection_tools::ParamDeltaEntry {
                    param_name: knob.param_name.clone(),
                    old_val,
                    new_val: next_val,
                });
            }
            knob.value = next_val;
            knob.effective_value = next_val;
            if let Some(mut enc_state) = opt_enc_state {
                enc_state.current = next_val;
            }
            if let Some(mut mom) = opt_mom {
                mom.velocity = 0.0;
            }
            if let Some(node_id) = node_id_opt {
                app_events.write(AppEvent::ParameterChange {
                    node_id: node_id.0,
                    param_name: knob.param_name.clone(),
                    value: next_val,
                });
            }
        }
    }
    deltas
}

/// Plugin registering archetype lenses, real DSP node bypass, and `[Seed]`/`[Snap]` actions.
#[derive(Debug)]
pub struct BlocksLensPlugin;

impl Plugin for BlocksLensPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                handle_node_bypass_toggle,
                ApplyDeferred,
                update_node_bypass_visuals,
                update_blocks_lenses,
                handle_node_seed_and_snap_actions,
            )
                .chain(),
        )
        .add_systems(
            PostUpdate,
            update_node_bypass_visuals
                .after(crate::ui::theme::apply_workspace_theme_system)
                .run_if(|mode: Option<Res<WorkspaceThemeMode>>| {
                    mode.is_some_and(|m| m.is_changed())
                }),
        );
    }
}
