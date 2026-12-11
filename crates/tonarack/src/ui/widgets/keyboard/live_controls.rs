//! Manual resize handle, full-stage Live Expand, sliding octave range ribbon, and MIDI target
//! steering for [`super::VirtualKeyboardRoot`].

use bevy::{prelude::*, ui::UiGlobalTransform, window::PrimaryWindow};
use vut::{Button, Interaction};

use super::{
    HEADER_PILL_BG, HEADER_PILL_BORDER, HEADER_PILL_HOVER_BG, KeyboardBaseFont, KeyboardBaseNode,
    KeyboardExpandButton, KeyboardExpandIcon, KeyboardOctaveText, KeyboardRangeStrip,
    KeyboardRangeThumb, KeyboardRangeThumbText, KeyboardResizeHandle, KeyboardTargetButton,
    KeyboardTargetIcon, KeyboardTargetText, PadGridContainer, PianoKeybedContainer, VirtualKey,
    VirtualKeyboardMode, VirtualKeyboardRoot, kb_font, kb_node, overlay_ui_bundle,
    systems::melodic_key_label,
};
use crate::{
    modules::keyboard_input::logic::{
        KeyboardMidiMap, KeyboardMidiTarget, MAX_KEYBOARD_OCTAVE, MIN_KEYBOARD_OCTAVE,
        format_keyboard_target_label, is_midi_targetable_module, list_midi_targetable_nodes,
    },
    ui::{
        theme::{FixedThemeSurface, Theme},
        widgets::{
            Selected,
            svg_icons::{SvgIcon, SvgIconKind, spawn_svg_icon},
        },
    },
};

/// Minimum manual scale factor when dragging the keyboard top edge downward.
pub const MIN_KEYBOARD_USER_SCALE: f32 = 0.80;
/// Maximum manual scale factor when dragging the keyboard top edge upward.
pub const MAX_KEYBOARD_USER_SCALE: f32 = 1.95;
/// Viewport width below which the deck switches to single-focus full-thumb portrait geometry.
pub const KEYBOARD_PORTRAIT_MAX_W_PX: f32 = 640.0;
/// Viewport height at or below which wide screens engage full-width mobile landscape live geometry.
pub const KEYBOARD_LANDSCAPE_LIVE_MAX_H_PX: f32 = 540.0;
/// Double-click window (seconds) resetting manual keyboard scale back to `1.0`.
const RESIZE_RESET_DOUBLE_TAP_SECS: f32 = 0.34;
/// Pixels of upward vertical drag corresponding to `+1.0` keyboard scale factor.
const RESIZE_DRAG_PX_PER_UNIT_SCALE: f32 = 210.0;
/// Number of white keys visible in 1-octave portrait thumb mode (`C..C'`).
pub const PORTRAIT_VISIBLE_WHITE_KEYS: usize = 8;
/// Number of black keys visible in 1-octave portrait thumb mode (`C#, D#, F#, G#, A#`).
pub const PORTRAIT_VISIBLE_BLACK_KEYS: usize = 5;

const RANGE_STRIP_BG: Color = Color::srgb(0.062, 0.072, 0.094);
const RANGE_STRIP_BORDER: Color = Color::srgb(0.18, 0.21, 0.27);
const RANGE_THUMB_BG: Color = Color::srgb(0.24, 0.28, 0.36);
const RANGE_THUMB_BORDER: Color = Color::srgb(0.90, 0.66, 0.24);
/// Vertical touch margin (`8.0 px`) keeping the resize grab zone flush inside `VirtualKeyboardRoot`'s
/// minimum `8.0 px` portrait top padding so background canvas hits are never exposed above the deck.
const RESIZE_HANDLE_TOUCH_PAD_Y_PX: f32 = 8.0;
const RANGE_STRIP_TOUCH_PAD_Y_PX: f32 = 4.0;
const PORTRAIT_HEADER_AND_RIBBON_H_PX: f32 = 58.0;
const WIDE_HEADER_AND_RIBBON_H_PX: f32 = 52.0;
const RESIZE_PILL_IDLE: Color = Color::srgba(0.55, 0.60, 0.70, 0.50);
const RESIZE_PILL_ACTIVE: Color = Theme::ACCENT_PRIMARY;
const TARGET_ACTIVE_BG: Color = Color::srgba(0.12, 0.44, 0.98, 0.30);
const TARGET_ACTIVE_TEXT: Color = Color::srgb(0.62, 0.82, 1.0);

/// Persistent user sizing & live-performance expansion state for the virtual keyboard deck.
#[derive(Resource, Debug, Clone, Copy)]
pub struct KeyboardSizingState {
    /// Continuous manual size multiplier (`0.80..=1.95`, adjusted by top-edge drag).
    pub user_scale: f32,
    /// When `true`, expands the deck across the viewport for two-handed live play.
    pub live_expanded: bool,
    /// True while the user is actively dragging `KeyboardResizeHandle`.
    pub is_resizing: bool,
    /// Approximated current rendered height in logical screen pixels (read by `Minimap` clearance).
    pub current_height_px: f32,
}

impl Default for KeyboardSizingState {
    fn default() -> Self {
        Self {
            user_scale: 1.0,
            live_expanded: false,
            is_resizing: false,
            current_height_px: 196.0,
        }
    }
}

/// Marker for the inner visual pill inside [`KeyboardResizeHandle`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct KeyboardResizePill;

/// Spawns the centered top-edge touch/mouse drag handle for manual keyboard resizing.
pub(super) fn spawn_keyboard_resize_handle(parent: &mut ChildSpawnerCommands) {
    parent
        .spawn((
            Button,
            KeyboardResizeHandle,
            kb_node(Node {
                width: Val::Percent(100.0),
                height: Val::Px(8.0),
                margin: UiRect::bottom(Val::Px(2.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            }),
            BackgroundColor(Color::NONE),
            FixedThemeSurface,
            Interaction::None,
            overlay_ui_bundle(),
        ))
        .with_children(|bar| {
            bar.spawn((
                KeyboardResizePill,
                kb_node(Node {
                    width: Val::Px(42.0),
                    height: Val::Px(3.5),
                    border_radius: BorderRadius::all(Val::Px(2.0)),
                    ..default()
                }),
                BackgroundColor(RESIZE_PILL_IDLE),
                FixedThemeSurface,
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                overlay_ui_bundle(),
            ));
        });
}

/// Spawns the `[CableRoute] Auto` MIDI target routing button and `[Expand]` SVG toggle inside the header.
pub(super) fn spawn_target_and_expand_buttons(
    row: &mut ChildSpawnerCommands,
    font_mono: Option<&Handle<Font>>,
) {
    let pill_text = Color::srgb(0.88, 0.91, 0.96);
    row.spawn((
        Button,
        KeyboardTargetButton,
        kb_node(Node {
            min_width: Val::Px(50.0),
            height: Val::Px(22.0),
            padding: UiRect::horizontal(Val::Px(5.0)),
            column_gap: Val::Px(3.5),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(4.0)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            flex_shrink: 0.0,
            ..default()
        }),
        BackgroundColor(HEADER_PILL_BG),
        BorderColor::from(HEADER_PILL_BORDER),
        FixedThemeSurface,
        Interaction::None,
        overlay_ui_bundle(),
    ))
    .with_children(|btn| {
        let icon = spawn_svg_icon(btn, SvgIconKind::CableRoute, 10.0, pill_text);
        btn.commands().entity(icon).insert((
            KeyboardTargetIcon,
            FixedThemeSurface,
            KeyboardBaseNode(Node {
                width: Val::Px(10.0),
                height: Val::Px(10.0),
                flex_shrink: 0.0,
                ..default()
            }),
            overlay_ui_bundle(),
        ));
        btn.spawn((
            Text::new("Auto"),
            TextLayout::new(Justify::Center, LineBreak::NoWrap).with_no_wrap(),
            kb_font(font_mono.cloned(), 8.5),
            TextColor(pill_text),
            FixedThemeSurface,
            KeyboardTargetText,
            Pickable::IGNORE,
            bevy::ui::FocusPolicy::Pass,
            overlay_ui_bundle(),
        ));
    });

    row.spawn((
        Button,
        KeyboardExpandButton,
        super::KeyboardHeaderPill,
        kb_node(Node {
            width: Val::Px(22.0),
            height: Val::Px(22.0),
            border: UiRect::all(Val::Px(1.0)),
            border_radius: BorderRadius::all(Val::Px(4.0)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            flex_shrink: 0.0,
            ..default()
        }),
        BackgroundColor(HEADER_PILL_BG),
        BorderColor::from(HEADER_PILL_BORDER),
        FixedThemeSurface,
        Interaction::None,
        overlay_ui_bundle(),
    ))
    .with_children(|btn| {
        let icon = spawn_svg_icon(btn, SvgIconKind::ExpandCorners, 11.0, pill_text);
        btn.commands().entity(icon).insert((
            KeyboardExpandIcon,
            FixedThemeSurface,
            KeyboardBaseNode(Node {
                width: Val::Px(11.0),
                height: Val::Px(11.0),
                flex_shrink: 0.0,
                ..default()
            }),
            overlay_ui_bundle(),
        ));
    });
}

/// Marker identifying background octave tick labels (`C1..C6`) inside [`KeyboardRangeStrip`].
#[derive(Component, Debug, Clone, Copy)]
pub struct KeyboardRangeTick(pub i32);

/// Maps a normalized `[0.0, 1.0]` horizontal position on [`KeyboardRangeStrip`] to an octave (`C1..=C6`).
#[must_use]
pub fn octave_from_range_strip_u(u: f32) -> i32 {
    let clamped = if u.is_finite() {
        u.clamp(0.0, 0.999)
    } else {
        0.5
    };
    let span = (MAX_KEYBOARD_OCTAVE - MIN_KEYBOARD_OCTAVE + 1) as f32;
    (MIN_KEYBOARD_OCTAVE + (clamped * span).floor() as i32)
        .clamp(MIN_KEYBOARD_OCTAVE, MAX_KEYBOARD_OCTAVE)
}

#[must_use]
fn pointer_hits_ui_box_asym(
    ptr: Vec2,
    ugt: &UiGlobalTransform,
    comp: &ComputedNode,
    scale_factor: f32,
    pad_top_px: f32,
    pad_bottom_px: f32,
) -> bool {
    let size = comp.size() / scale_factor;
    if size.x <= 1.0 || size.y <= 1.0 {
        return false;
    }
    let center = ugt.translation / scale_factor;
    let half_x = size.x * 0.5;
    let top = center.y - size.y * 0.5 - pad_top_px;
    let bottom = center.y + size.y * 0.5 + pad_bottom_px;
    (ptr.x - center.x).abs() <= half_x && ptr.y >= top && ptr.y <= bottom
}

/// Spawns the interactive `C1..C6` keyboard position slider ribbon so users can slide up/down
/// the full 6-octave range with one finger or mouse drag.
pub(super) fn spawn_keyboard_range_ribbon(
    parent: &mut ChildSpawnerCommands,
    font_mono: Option<&Handle<Font>>,
) {
    let total_steps = (MAX_KEYBOARD_OCTAVE - MIN_KEYBOARD_OCTAVE).max(1) as f32;
    let init_norm = ((4 - MIN_KEYBOARD_OCTAVE) as f32 / total_steps).clamp(0.0, 1.0);
    let thumb_w_pct = 30.0;

    parent
        .spawn((
            Button,
            KeyboardRangeStrip,
            kb_node(Node {
                width: Val::Percent(100.0),
                height: Val::Px(16.0),
                position_type: PositionType::Relative,
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(10.0)),
                margin: UiRect::bottom(Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                overflow: Overflow::clip(),
                ..default()
            }),
            BackgroundColor(RANGE_STRIP_BG),
            BorderColor::from(RANGE_STRIP_BORDER),
            FixedThemeSurface,
            Interaction::None,
            overlay_ui_bundle(),
        ))
        .with_children(|strip| {
            for oct in MIN_KEYBOARD_OCTAVE..=MAX_KEYBOARD_OCTAVE {
                strip.spawn((
                    KeyboardRangeTick(oct),
                    Text::new(format!("C{oct}")),
                    TextLayout::no_wrap(),
                    kb_font(font_mono.cloned(), 8.0),
                    TextColor(Color::srgb(0.50, 0.56, 0.66)),
                    FixedThemeSurface,
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    overlay_ui_bundle(),
                ));
            }
            strip
                .spawn((
                    KeyboardRangeThumb,
                    kb_node(Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(init_norm * (100.0 - thumb_w_pct)),
                        top: Val::Px(1.0),
                        bottom: Val::Px(1.0),
                        width: Val::Percent(thumb_w_pct),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(3.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    }),
                    BackgroundColor(RANGE_THUMB_BG),
                    BorderColor::from(RANGE_THUMB_BORDER),
                    FixedThemeSurface,
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                    ZIndex(2),
                    overlay_ui_bundle(),
                ))
                .with_children(|thumb| {
                    thumb.spawn((
                        KeyboardRangeThumbText,
                        Text::new("‹ C4–C6 ›"),
                        TextLayout::no_wrap(),
                        kb_font(font_mono.cloned(), 8.0),
                        TextColor(Color::srgb(1.0, 0.92, 0.78)),
                        FixedThemeSurface,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                        overlay_ui_bundle(),
                    ));
                });
        });
}

#[derive(Default, Debug)]
pub struct KeyboardDragTracker {
    start_y: f32,
    start_scale: f32,
    last_tap_secs: Option<f32>,
    sliding_range: bool,
    last_synced_oct: i32,
    last_one_oct: bool,
    last_target: Option<KeyboardMidiTarget>,
}

type ResizeHandleQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        Option<&'static UiGlobalTransform>,
        Option<&'static ComputedNode>,
    ),
    With<KeyboardResizeHandle>,
>;

type ResizeAndExpandQueries<'w, 's> = (
    ResizeHandleQuery<'w, 's>,
    Query<'w, 's, &'static mut BackgroundColor, With<KeyboardResizePill>>,
    Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<KeyboardExpandButton>)>,
    Query<'w, 's, &'static mut SvgIcon, (With<KeyboardExpandIcon>, Without<KeyboardTargetIcon>)>,
);

type RangeTickQuery<'w, 's> = Query<
    'w,
    's,
    (&'static KeyboardRangeTick, &'static mut Visibility),
    Without<VirtualKeyboardRoot>,
>;

type RangeSliderQueries<'w, 's> = (
    Query<
        'w,
        's,
        (
            &'static Interaction,
            Option<&'static UiGlobalTransform>,
            Option<&'static ComputedNode>,
        ),
        With<KeyboardRangeStrip>,
    >,
    Query<'w, 's, &'static mut Node, With<KeyboardRangeThumb>>,
    RangeTickQuery<'w, 's>,
    Query<
        'w,
        's,
        &'static mut Text,
        (
            With<KeyboardRangeThumbText>,
            Without<KeyboardOctaveText>,
            Without<KeyboardTargetText>,
        ),
    >,
    Query<
        'w,
        's,
        &'static mut Text,
        (
            With<KeyboardOctaveText>,
            Without<KeyboardRangeThumbText>,
            Without<KeyboardTargetText>,
        ),
    >,
);

type TargetControlQueries<'w, 's> = (
    Query<
        'w,
        's,
        (Ref<'static, Interaction>, &'static mut BackgroundColor),
        (With<KeyboardTargetButton>, Without<KeyboardResizePill>),
    >,
    Query<
        'w,
        's,
        (&'static mut Text, &'static mut TextColor),
        (
            With<KeyboardTargetText>,
            Without<KeyboardOctaveText>,
            Without<KeyboardRangeThumbText>,
        ),
    >,
    Query<'w, 's, &'static mut SvgIcon, (With<KeyboardTargetIcon>, Without<KeyboardExpandIcon>)>,
    Query<'w, 's, &'static crate::audio::graph::NodeId, With<Selected>>,
);

type KeyRelabelQueries<'w, 's> = (
    Query<'w, 's, (&'static VirtualKey, &'static Children)>,
    Query<
        'w,
        's,
        &'static mut Text,
        (
            Without<KeyboardOctaveText>,
            Without<KeyboardRangeThumbText>,
            Without<KeyboardTargetText>,
        ),
    >,
);

type LivePointerInputs<'w, 's> = (
    Option<Res<'w, ButtonInput<MouseButton>>>,
    Option<Res<'w, Touches>>,
    Option<Res<'w, Time>>,
    Query<'w, 's, &'static Window, With<PrimaryWindow>>,
);

fn current_pointer_logical(
    win: &Window,
    mouse: Option<&ButtonInput<MouseButton>>,
    touches: Option<&Touches>,
) -> (Option<Vec2>, bool, bool) {
    if let Some(t) = touches
        && let Some(first) = t.iter().next()
    {
        return (Some(first.position()), true, t.any_just_pressed());
    }
    let held = mouse.is_some_and(|m| m.pressed(MouseButton::Left));
    let just = mouse.is_some_and(|m| m.just_pressed(MouseButton::Left));
    (win.cursor_position(), held, just)
}

#[cfg(feature = "std")]
pub(super) type KeyboardModalBlockFilter = Or<(
    With<crate::ui::context_menu::ContextMenuDialog>,
    With<crate::ui::library_browser::LibraryBrowserModal>,
    With<crate::ui::widgets::documentation_modal::DocumentationModal>,
    With<crate::ui::widgets::file_selector::FileSelectorModal>,
    With<crate::ui::top_panel::ExportSettingsModal>,
)>;

#[cfg(not(feature = "std"))]
pub(super) type KeyboardModalBlockFilter = Or<(
    With<crate::ui::context_menu::ContextMenuDialog>,
    With<crate::ui::library_browser::LibraryBrowserModal>,
    With<crate::ui::widgets::documentation_modal::DocumentationModal>,
    With<crate::ui::widgets::file_selector::FileSelectorModal>,
)>;

pub(super) type KeyboardDropdownQuery<'w, 's> = Query<
    'w,
    's,
    &'static Node,
    (
        Or<(
            With<crate::ui::top_panel::FileMenu>,
            With<crate::ui::top_panel::EditMenu>,
        )>,
        Without<KeyboardRangeThumb>,
        Without<super::expression_pad::KeyboardExpressionPad>,
        Without<super::expression_pad::KeyboardExpressionPuck>,
    ),
>;

type KeyboardOverlayGuard<'w, 's> = (
    Query<'w, 's, &'static Visibility, With<VirtualKeyboardRoot>>,
    ResMut<'w, KeyboardSizingState>,
    Option<Res<'w, crate::ui::context_menu::ContextMenuState>>,
    Query<'w, 's, (), KeyboardModalBlockFilter>,
    KeyboardDropdownQuery<'w, 's>,
);

/// Handles top-edge manual resize drag, 1-tap `Expand` live stage toggle, horizontal `Range`
/// octave sliding (`C1..C6`), and `To:` MIDI target steering.
pub fn handle_keyboard_live_controls(
    (root_q, mut sizing, ctx_menu_state, modal_q, dropdown_q): KeyboardOverlayGuard,
    (mouse_opt, touches_opt, time_opt, windows): LivePointerInputs,
    (handle_q, mut pill_q, expand_q, mut expand_icon_q): ResizeAndExpandQueries,
    (strip_q, mut thumb_q, mut tick_q, mut thumb_txt_q, mut oct_txt_q): RangeSliderQueries,
    (mut target_btn_q, mut target_txt_q, mut target_icon_q, selected_q): TargetControlQueries,
    ((key_q, mut key_txt_q), mut midi_map, state): (
        KeyRelabelQueries,
        Option<ResMut<KeyboardMidiMap>>,
        Option<Res<crate::core::state::TonaRackState>>,
    ),
    mut tracker: Local<KeyboardDragTracker>,
) {
    let is_visible = root_q.iter().any(|v| *v != Visibility::Hidden);
    let overlay_blocking = ctx_menu_state.as_deref().is_some_and(|s| s.is_open)
        || !modal_q.is_empty()
        || dropdown_q.iter().any(|n| n.display != Display::None);
    if !is_visible || overlay_blocking {
        if sizing.is_resizing {
            sizing.is_resizing = false;
        }
        tracker.sliding_range = false;
        if !is_visible {
            tracker.last_target = None;
        }
        return;
    }

    // 1. Live Expand (`⤢` / `⤡`) toggle button
    if expand_q.iter().any(|i| *i == Interaction::Pressed) {
        sizing.live_expanded = !sizing.live_expanded;
        let next_kind = if sizing.live_expanded {
            SvgIconKind::ShrinkCorners
        } else {
            SvgIconKind::ExpandCorners
        };
        for mut icon in &mut expand_icon_q {
            if icon.kind != next_kind {
                icon.kind = next_kind;
            }
        }
    }

    // 2. Top-edge manual resize drag & range slider drag
    let mut viewport_w = super::DEFAULT_VIEWPORT_WIDTH;
    if let Some(win) = windows.iter().next() {
        viewport_w = win.width();
        let scale_factor = win.scale_factor().max(0.01);
        let (ptr_opt, held, just_pressed) =
            current_pointer_logical(win, mouse_opt.as_deref(), touches_opt.as_deref());
        let handle_active = handle_q.iter().any(|(i, ugt_opt, comp_opt)| {
            matches!(*i, Interaction::Hovered | Interaction::Pressed)
                || (just_pressed
                    && ptr_opt
                        .zip(ugt_opt)
                        .zip(comp_opt)
                        .is_some_and(|((p, ugt), comp)| {
                            pointer_hits_ui_box_asym(
                                p,
                                ugt,
                                comp,
                                scale_factor,
                                RESIZE_HANDLE_TOUCH_PAD_Y_PX,
                                0.0,
                            )
                        }))
        });

        if just_pressed && handle_active {
            if let Some(time) = time_opt.as_deref() {
                let now = time.elapsed_secs();
                if tracker
                    .last_tap_secs
                    .is_some_and(|prev| (now - prev) <= RESIZE_RESET_DOUBLE_TAP_SECS)
                {
                    sizing.user_scale = 1.0;
                    sizing.live_expanded = false;
                    sizing.is_resizing = false;
                    tracker.last_tap_secs = None;
                    for mut icon in &mut expand_icon_q {
                        icon.kind = SvgIconKind::ExpandCorners;
                    }
                } else {
                    tracker.last_tap_secs = Some(now);
                    if let Some(p) = ptr_opt {
                        tracker.start_y = p.y;
                        tracker.start_scale = sizing.user_scale;
                        sizing.is_resizing = true;
                    }
                }
            }
        } else if sizing.is_resizing {
            if held {
                if let Some(p) = ptr_opt {
                    // Pulling the top edge upward (`start_y - p.y > 0`) grows the deck smoothly.
                    let dy = tracker.start_y - p.y;
                    let next = (tracker.start_scale + dy / RESIZE_DRAG_PX_PER_UNIT_SCALE)
                        .clamp(MIN_KEYBOARD_USER_SCALE, MAX_KEYBOARD_USER_SCALE);
                    if (sizing.user_scale - next).abs() > 0.005 {
                        sizing.user_scale = next;
                    }
                }
            } else {
                sizing.is_resizing = false;
            }
        }

        let pill_col = if sizing.is_resizing || handle_active {
            RESIZE_PILL_ACTIVE
        } else {
            RESIZE_PILL_IDLE
        };
        for mut bg in &mut pill_q {
            if bg.0 != pill_col {
                bg.0 = pill_col;
            }
        }

        // Interactive horizontal octave range strip drag / tap (`C1..C6`) — works on mouse & touch
        for (inter, ugt_opt, comp_opt) in &strip_q {
            let direct_hit = just_pressed
                && ptr_opt
                    .zip(ugt_opt)
                    .zip(comp_opt)
                    .is_some_and(|((p, ugt), comp)| {
                        pointer_hits_ui_box_asym(
                            p,
                            ugt,
                            comp,
                            scale_factor,
                            RANGE_STRIP_TOUCH_PAD_Y_PX,
                            RANGE_STRIP_TOUCH_PAD_Y_PX,
                        )
                    });
            if (*inter == Interaction::Pressed || direct_hit) && !sizing.is_resizing {
                tracker.sliding_range = true;
            }
            if tracker.sliding_range {
                if held {
                    if let (Some(ptr), Some(ugt), Some(comp), Some(map)) =
                        (ptr_opt, ugt_opt, comp_opt, midi_map.as_mut())
                    {
                        let strip_w = (comp.size().x / scale_factor).max(40.0);
                        let left_x = (ugt.translation.x - comp.size().x * 0.5) / scale_factor;
                        let target_oct = octave_from_range_strip_u((ptr.x - left_x) / strip_w);
                        if map.base_octave != target_oct {
                            map.base_octave = target_oct;
                        }
                    }
                } else {
                    tracker.sliding_range = false;
                }
            }
        }
    }

    // 3. MIDI target cycling & label sync + range ribbon thumb position sync
    let Some(ref mut map) = midi_map else {
        return;
    };
    let mut target_clicked = false;
    for (inter, mut bg) in &mut target_btn_q {
        if inter.is_changed() && *inter == Interaction::Pressed && state.is_some() {
            target_clicked = true;
        }
        let non_auto = map.target_mode != KeyboardMidiTarget::Auto;
        let next_bg = if non_auto {
            TARGET_ACTIVE_BG
        } else if matches!(*inter, Interaction::Hovered | Interaction::Pressed) {
            HEADER_PILL_HOVER_BG
        } else {
            HEADER_PILL_BG
        };
        if bg.0 != next_bg {
            bg.0 = next_bg;
        }
    }

    if target_clicked && let Some(st) = state.as_deref() {
        let has_selected_midi = selected_q.iter().any(|nid| {
            st.nodes
                .get(&nid.0)
                .is_some_and(|d| is_midi_targetable_module(d.state.module_name()))
        });
        let nodes = list_midi_targetable_nodes(st);
        let mut choices = Vec::with_capacity(nodes.len() + 2);
        choices.push(KeyboardMidiTarget::Auto);
        if has_selected_midi {
            choices.push(KeyboardMidiTarget::Selected);
        }
        for (nid, _) in nodes {
            choices.push(KeyboardMidiTarget::Node(nid));
        }
        let next_idx = match choices.iter().position(|&c| c == map.target_mode) {
            Some(idx) => (idx + 1) % choices.len(),
            None => 0,
        };
        map.target_mode = choices[next_idx];
    }

    let state_changed = state.as_ref().is_some_and(DetectChanges::is_changed);
    if target_clicked || state_changed || tracker.last_target != Some(map.target_mode) {
        tracker.last_target = Some(map.target_mode);
        let lbl = format_keyboard_target_label(map.target_mode, state.as_deref());
        let txt_col = if map.target_mode == KeyboardMidiTarget::Auto {
            Color::srgb(0.88, 0.91, 0.96)
        } else {
            TARGET_ACTIVE_TEXT
        };
        for (mut txt, mut col) in &mut target_txt_q {
            if txt.0 != lbl {
                txt.0.clone_from(&lbl);
            }
            if col.0 != txt_col {
                col.0 = txt_col;
            }
        }
        for mut icon in &mut target_icon_q {
            if icon.color != txt_col {
                icon.color = txt_col;
            }
        }
    }

    let one_oct = viewport_w > 0.0 && viewport_w < KEYBOARD_PORTRAIT_MAX_W_PX;
    if map.base_octave != tracker.last_synced_oct || one_oct != tracker.last_one_oct {
        tracker.last_synced_oct = map.base_octave;
        tracker.last_one_oct = one_oct;
        let oct = map.base_octave;
        let oct_str = format!("C{oct}");
        for mut txt in &mut oct_txt_q {
            if txt.0 != oct_str {
                txt.0.clone_from(&oct_str);
            }
        }
        for (vkey, children) in &key_q {
            if let Some(expected) = melodic_key_label(vkey.note_index, oct) {
                for &child in children {
                    if let Ok(mut txt) = key_txt_q.get_mut(child)
                        && txt.0 != expected
                    {
                        txt.0.clone_from(&expected);
                    }
                }
            }
        }
        let total_steps = (MAX_KEYBOARD_OCTAVE - MIN_KEYBOARD_OCTAVE).max(1) as f32;
        let step_norm = ((oct - MIN_KEYBOARD_OCTAVE) as f32 / total_steps).clamp(0.0, 1.0);
        let thumb_w = if one_oct { 24.0 } else { 30.0 };
        let left_pct = step_norm * (100.0 - thumb_w);
        let right_pct = left_pct + thumb_w;
        for mut node in &mut thumb_q {
            node.width = Val::Percent(thumb_w);
            node.left = Val::Percent(left_pct);
        }
        // Hide background tick labels covered by the active range thumb so text never collides.
        for (tick, mut vis) in &mut tick_q {
            let tick_pct = ((tick.0 - MIN_KEYBOARD_OCTAVE) as f32 / total_steps) * 100.0;
            let covered = tick_pct >= (left_pct - 4.0) && tick_pct <= (right_pct + 4.0);
            let target_vis = if covered {
                Visibility::Hidden
            } else {
                Visibility::Inherited
            };
            if *vis != target_vis {
                *vis = target_vis;
            }
        }
        let end_oct = oct + if one_oct { 1 } else { 2 };
        let range_lbl = format!("C{oct}–C{end_oct}");
        for mut txt in &mut thumb_txt_q {
            if txt.0 != range_lbl {
                txt.0.clone_from(&range_lbl);
            }
        }
    }
}

pub(super) type PadContainerNodeQuery<'w, 's> =
    Query<'w, 's, &'static mut Node, (With<PadGridContainer>, Without<VirtualKeyboardRoot>)>;
pub(super) type PianoContainerNodeQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<PianoKeybedContainer>,
        Without<PadGridContainer>,
        Without<VirtualKeyboardRoot>,
    ),
>;
pub(super) type VirtualKeyGeomQuery<'w, 's> = Query<
    'w,
    's,
    (&'static VirtualKey, &'static mut Node),
    (
        Without<VirtualKeyboardRoot>,
        Without<PadGridContainer>,
        Without<PianoKeybedContainer>,
    ),
>;

/// Applies responsive, thumb-friendly key and pad dimensions across desktop and mobile modes.
pub(super) fn apply_responsive_keybed_geometry(
    (mode, viewport_w, viewport_h, inv_scale): (VirtualKeyboardMode, f32, f32, f32),
    sizing: &mut KeyboardSizingState,
    pad_grid_q: &mut PadContainerNodeQuery,
    piano_q: &mut PianoContainerNodeQuery,
    vkey_q: &mut VirtualKeyGeomQuery,
    vkey_font_q: &mut Query<(&mut TextFont, &KeyboardBaseFont)>,
) -> (f32, f32) {
    let is_portrait = viewport_w > 0.0 && viewport_w < KEYBOARD_PORTRAIT_MAX_W_PX;
    let is_landscape_mobile = viewport_w >= KEYBOARD_PORTRAIT_MAX_W_PX
        && viewport_h > 0.0
        && viewport_h <= KEYBOARD_LANDSCAPE_LIVE_MAX_H_PX;

    // Determine target logical deck width (`px`)
    let user_s = sizing
        .user_scale
        .clamp(MIN_KEYBOARD_USER_SCALE, MAX_KEYBOARD_USER_SCALE);
    let deck_w = if is_portrait {
        (viewport_w - 12.0).max(260.0)
    } else if is_landscape_mobile || sizing.live_expanded {
        (viewport_w - 20.0).clamp(620.0, 1240.0)
    } else {
        (super::KEYBOARD_WIDTH * user_s).min((viewport_w - 16.0).max(320.0))
    };

    let pad_px = if is_portrait {
        8.0
    } else {
        super::KEYBOARD_PADDING
    };
    let expr_reserve_px = if is_portrait { 54.0 } else { 80.0 };
    let inner_w = (deck_w - pad_px * 2.0 - expr_reserve_px - 4.0).max(180.0);

    // In portrait, `Piano` focuses on wide playable 1-octave keys so every key is thumb-sized;
    // tapping `Mode` switches cleanly to giant full-width `Pads` or `Grid`.
    let (show_pads, show_piano, one_octave) = match mode {
        VirtualKeyboardMode::Piano => {
            if is_portrait {
                (false, true, true)
            } else {
                (true, true, false)
            }
        }
        VirtualKeyboardMode::KeysOnly => (false, true, is_portrait),
        VirtualKeyboardMode::PadsOnly => (true, false, false),
        VirtualKeyboardMode::Grid => (false, false, false),
    };

    for mut n in pad_grid_q.iter_mut() {
        let d = if show_pads {
            Display::Flex
        } else {
            Display::None
        };
        if n.display != d {
            n.display = d;
        }
    }
    for mut n in piano_q.iter_mut() {
        let d = if show_piano {
            Display::Flex
        } else {
            Display::None
        };
        if n.display != d {
            n.display = d;
        }
    }

    // Compute playable keybed height (`px`) honoring user drag-scale & Live Expand!
    let base_key_h = if is_portrait {
        let raw = if sizing.live_expanded { 268.0 } else { 192.0 };
        (raw * user_s).clamp(124.0, (viewport_h * 0.58).max(168.0))
    } else if is_landscape_mobile {
        let raw = if sizing.live_expanded {
            viewport_h * 0.58
        } else {
            viewport_h * 0.45
        };
        (raw * user_s).clamp(112.0, (viewport_h - 108.0).max(120.0))
    } else {
        let raw = if sizing.live_expanded {
            210.0
        } else {
            super::PIANO_WHITE_KEY_H
        };
        (raw * user_s).clamp(104.0, (viewport_h * 0.54).max(180.0))
    };

    // Pad geometry
    let (pad_w, pad_h, pad_block_w) = if show_pads && !show_piano {
        let gap = 6.0;
        let pw = ((inner_w - gap * 3.0) / 4.0).floor().max(36.0);
        let ph = ((base_key_h - gap * 3.0) / 4.0).floor().max(32.0);
        (pw, ph, inner_w)
    } else if show_pads {
        let gap = super::COL_GAP;
        let ph = ((base_key_h - gap * 3.0) / 4.0)
            .floor()
            .max(super::PAD_SIZE);
        let pw = if is_landscape_mobile || sizing.live_expanded {
            (ph * 1.12).clamp(36.0, 68.0)
        } else {
            super::PAD_SIZE * user_s
        };
        (pw, ph, pw * 4.0 + gap * 3.0)
    } else {
        (super::PAD_SIZE, super::PAD_SIZE, 0.0)
    };

    // Piano geometry
    let visible_whites = if one_octave {
        PORTRAIT_VISIBLE_WHITE_KEYS
    } else {
        super::PIANO_WHITE_KEYS.len()
    };
    let piano_avail_w = if show_pads && show_piano {
        (inner_w - pad_block_w - super::SECTION_GAP).max(200.0)
    } else {
        inner_w
    };
    let wgap = super::PIANO_WHITE_KEY_GAP;
    let white_w = ((piano_avail_w - wgap * (visible_whites.saturating_sub(1) as f32))
        / visible_whites as f32)
        .max(22.0);
    let white_step = white_w + wgap;
    let total_piano_w = visible_whites as f32 * white_step - wgap;
    let black_w = (white_w * 0.67).clamp(18.0, 46.0);
    let black_h = (base_key_h * 0.61).max(60.0);

    for mut n in piano_q.iter_mut() {
        n.width = Val::Px(total_piano_w * inv_scale);
        n.height = Val::Px(base_key_h * inv_scale);
        n.column_gap = Val::Px(wgap * inv_scale);
    }

    // Grid-mode key geometry
    let grid_w = ((inner_w - super::COL_GAP * 7.0) / 8.0).max(34.0);
    let grid_h = ((base_key_h - super::ROW_GAP) * 0.5).max(44.0);

    for (vk, mut node) in vkey_q.iter_mut() {
        if vk.note_index < 16 {
            node.width = Val::Px(pad_w * inv_scale);
            node.height = Val::Px(pad_h * inv_scale);
        } else if let Some(b_idx) = vk.note_index.checked_sub(super::PIANO_BLACK_NOTE_BASE) {
            if let Some(&(_, _, preceding_white)) = super::PIANO_BLACK_KEYS.get(b_idx) {
                let vis = !one_octave || b_idx < PORTRAIT_VISIBLE_BLACK_KEYS;
                node.display = if vis { Display::Flex } else { Display::None };
                let left_px =
                    (preceding_white as f32 + 1.0) * white_step - wgap * 0.5 - black_w * 0.5;
                node.left = Val::Px(left_px * inv_scale);
                node.width = Val::Px(black_w * inv_scale);
                node.height = Val::Px(black_h * inv_scale);
            }
        } else if let Some(w_idx) = vk.note_index.checked_sub(super::PIANO_WHITE_NOTE_BASE) {
            if w_idx < super::PIANO_WHITE_KEYS.len() {
                node.display = if w_idx < visible_whites {
                    Display::Flex
                } else {
                    Display::None
                };
                node.width = Val::Px(white_w * inv_scale);
                node.height = Val::Px(base_key_h * inv_scale);
            }
        } else {
            node.width = Val::Px(grid_w * inv_scale);
            node.height = Val::Px(grid_h * inv_scale);
        }
    }

    // Readable touch-scaled typography across header pills, pads, and keys
    let font_boost = if is_portrait || is_landscape_mobile || sizing.live_expanded {
        1.14
    } else {
        user_s.clamp(0.95, 1.25)
    };
    for (mut tf, base) in vkey_font_q.iter_mut() {
        let target = bevy::text::FontSize::Px(base.0 * font_boost * inv_scale);
        if tf.font_size != target {
            tf.font_size = target;
        }
    }

    let header_and_ribbon_h = if is_portrait {
        PORTRAIT_HEADER_AND_RIBBON_H_PX
    } else {
        WIDE_HEADER_AND_RIBBON_H_PX
    };
    sizing.current_height_px = base_key_h + header_and_ribbon_h + pad_px * 2.0;
    (deck_w, pad_px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_strip_maps_full_c1_to_c6_span_cleanly() {
        assert_eq!(octave_from_range_strip_u(0.0), MIN_KEYBOARD_OCTAVE);
        assert_eq!(octave_from_range_strip_u(-0.5), MIN_KEYBOARD_OCTAVE);
        assert_eq!(octave_from_range_strip_u(0.51), 4);
        assert_eq!(octave_from_range_strip_u(1.0), MAX_KEYBOARD_OCTAVE);
        assert_eq!(octave_from_range_strip_u(2.0), MAX_KEYBOARD_OCTAVE);
        assert!(
            (MIN_KEYBOARD_OCTAVE..=MAX_KEYBOARD_OCTAVE)
                .contains(&octave_from_range_strip_u(f32::NAN))
        );
    }

    #[test]
    fn keyboard_sizing_defaults_are_in_valid_bounds() {
        let s = KeyboardSizingState::default();
        assert!((s.user_scale - 1.0).abs() < f32::EPSILON);
        assert!(!s.live_expanded);
        assert!(!s.is_resizing);
        assert!(
            (MIN_KEYBOARD_USER_SCALE..=MAX_KEYBOARD_USER_SCALE).contains(&s.user_scale),
            "default scale must lie inside manual drag clamp range"
        );
    }

    #[test]
    fn live_controls_and_minimap_systems_initialize_with_zero_b0001_conflicts() {
        let mut app = App::new();
        app.insert_resource(UiScale(1.0))
            .init_resource::<KeyboardSizingState>()
            .add_systems(
                Update,
                (
                    handle_keyboard_live_controls,
                    crate::ui::widgets::minimap::update_minimap,
                    crate::ui::top_panel::sync_top_panel_tooltip,
                    crate::ui::top_panel::sync_top_panel_hud_scale,
                    crate::ui::file_browser::sync_file_browser_hud_scale,
                    crate::ui::library_browser::sync_library_browser_hud_scale,
                ),
            );
        app.update();
    }

    #[test]
    fn modal_overlay_blocks_keyboard_resize_and_range_strip_direct_hit() {
        use std::time::Duration;

        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Touches>()
            .init_resource::<KeyboardSizingState>()
            .init_resource::<KeyboardMidiMap>()
            .init_resource::<crate::ui::context_menu::ContextMenuState>()
            .add_systems(Update, handle_keyboard_live_controls);

        let mut win = Window {
            resolution: (800u32, 600u32).into(),
            ..default()
        };
        win.set_cursor_position(Some(Vec2::new(150.0, 500.0)));
        app.world_mut().spawn((win, PrimaryWindow));
        app.world_mut()
            .spawn((VirtualKeyboardRoot, Visibility::Visible));

        let mut strip_comp = ComputedNode::default();
        strip_comp.size = Vec2::new(600.0, 18.0);
        app.world_mut().spawn((
            KeyboardRangeStrip,
            Interaction::None,
            UiGlobalTransform::from(bevy::math::Affine2::from_translation(Vec2::new(
                400.0, 500.0,
            ))),
            strip_comp,
        ));

        // Open a modal directly above the keyboard and press inside the range strip at x=150 (C1).
        let modal = app
            .world_mut()
            .spawn(crate::ui::widgets::documentation_modal::DocumentationModal)
            .id();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();

        assert_eq!(
            app.world().resource::<KeyboardMidiMap>().base_octave,
            4,
            "Open modal must prevent raw range-strip hit-testing from changing base_octave"
        );
        assert!(!app.world().resource::<KeyboardSizingState>().is_resizing);

        // Close modal and repeat press -> range strip slides cleanly down to C1!
        app.world_mut().entity_mut(modal).despawn();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .reset_all();
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();

        assert_eq!(
            app.world().resource::<KeyboardMidiMap>().base_octave,
            MIN_KEYBOARD_OCTAVE,
            "Once modal closes, tapping left end of range strip must slide to C1"
        );
    }
}
