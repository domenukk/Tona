//! Input handling and zero-churn visual synchronization for [`RadialMenu`].

use core::f32::consts::TAU;

use bevy::{ecs::system::SystemParam, prelude::*, ui::RelativeCursorPosition};

use super::{
    RadialGeometry, RadialHubDetailText, RadialHubNode, RadialHubTitleText, RadialMenuBindSignal,
    RadialMenuCancel, RadialMenuPageChanged, RadialMenuSelect, RadialMenuState,
    RadialPageStripNode, RadialPageStripText, RadialPointerHead, RadialPointerNode,
    RadialPointerStem, RadialRingNode, RadialSliceAccentBar, RadialSliceCard, RadialSliceIcon,
    RadialSliceLabelText, RadialSliceMetaText,
};
use crate::{
    focus::{FocusBumperStep, FocusCancel},
    signals::SignalCommandsExt,
    theme::ThemeTokens,
};

const DIGIT_KEYS: [KeyCode; 9] = [
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
    KeyCode::Digit9,
];

/// Bundled input/output message channels for [`handle_radial_menu_input`].
#[derive(SystemParam)]
pub struct RadialMenuChannels<'w, 's> {
    bumper_events: MessageReader<'w, 's, FocusBumperStep>,
    cancel_events: MessageReader<'w, 's, FocusCancel>,
    select: MessageWriter<'w, RadialMenuSelect>,
    page: MessageWriter<'w, RadialMenuPageChanged>,
    cancel: MessageWriter<'w, RadialMenuCancel>,
}

impl core::fmt::Debug for RadialMenuChannels<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RadialMenuChannels").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy)]
struct RadialInputActions {
    page_delta: i32,
    cancel_requested: bool,
    confirm_requested: bool,
    digit_pick: Option<usize>,
}

fn collect_radial_input_actions(
    keyboard: Option<&ButtonInput<KeyCode>>,
    channels: &mut RadialMenuChannels<'_, '_>,
) -> RadialInputActions {
    let mut page_delta: i32 = 0;
    for ev in channels.bumper_events.read() {
        page_delta = page_delta.saturating_add(ev.delta);
    }
    let mut cancel_requested = channels.cancel_events.read().count() > 0;
    let mut confirm_requested = false;
    let mut digit_pick: Option<usize> = None;

    if let Some(kb) = keyboard {
        if kb.just_pressed(KeyCode::KeyQ) {
            page_delta = page_delta.saturating_sub(1);
        }
        if kb.just_pressed(KeyCode::KeyE) {
            page_delta = page_delta.saturating_add(1);
        }
        if kb.just_pressed(KeyCode::Escape) {
            cancel_requested = true;
        }
        if kb.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]) {
            confirm_requested = true;
        }
        for (idx, code) in DIGIT_KEYS.iter().copied().enumerate() {
            if kb.just_pressed(code) {
                digit_pick = Some(idx);
                break;
            }
        }
    }

    RadialInputActions {
        page_delta,
        cancel_requested,
        confirm_requested,
        digit_pick,
    }
}

fn update_radial_highlight(state: &mut Mut<'_, RadialMenuState>, vec: Vec2) {
    let prev = state.as_ref().highlighted_index;
    let next = if state
        .as_ref()
        .current_page()
        .is_some_and(|p| p.items.is_empty())
    {
        None
    } else {
        state.as_ref().compute_highlighted_index(vec)
    };
    if next != prev {
        state.highlighted_index = next;
    }
}

/// Processes pointer vectors, `1..=9` hotkeys, `Q`/`E`/`LB`/`RB` page flips, and right-stick input.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_radial_menu_input(
    keyboard: Option<Res<'_, ButtonInput<KeyCode>>>,
    mut channels: RadialMenuChannels<'_, '_>,
    #[cfg(feature = "gamepad")] gamepads: Query<'_, '_, &Gamepad>,
    rings: Query<'_, '_, (&RadialRingNode, &RelativeCursorPosition)>,
    mut menus: Query<'_, '_, (Entity, &mut RadialMenuState, Option<&RadialMenuBindSignal>)>,
    mut commands: Commands<'_, '_>,
) {
    let actions = collect_radial_input_actions(keyboard.as_deref(), &mut channels);

    #[cfg(feature = "gamepad")]
    let right_stick: Option<Vec2> = gamepads.iter().find_map(|gp| {
        let rs = gp.right_stick();
        (rs.is_finite() && rs.length_squared() > 0.01).then_some(rs)
    });
    #[cfg(not(feature = "gamepad"))]
    let right_stick: Option<Vec2> = None;

    // Pointer hover vectors (center-origin [-0.5, +0.5] -> normalized [-1, +1] with +Y up).
    for (ring, rcp) in &rings {
        if !rcp.cursor_over() {
            continue;
        }
        let Some(norm) = rcp.normalized.filter(|v| v.is_finite()) else {
            continue;
        };
        if let Ok((_, mut state, _)) = menus.get_mut(ring.menu)
            && state.as_ref().open
        {
            update_radial_highlight(&mut state, Vec2::new(norm.x * 2.0, -norm.y * 2.0));
        }
    }

    let mut confirm_requested = actions.confirm_requested;
    for (menu_entity, mut state, bind) in &mut menus {
        if !state.as_ref().open {
            continue;
        }
        if actions.cancel_requested {
            state.close();
            channels
                .cancel
                .write(RadialMenuCancel { menu: menu_entity });
            continue;
        }
        if actions.page_delta != 0
            && let Some(new_page) = state.cycle_page(actions.page_delta.signum())
        {
            channels.page.write(RadialMenuPageChanged {
                menu: menu_entity,
                page_index: new_page,
            });
        }
        if let Some(rs) = right_stick {
            update_radial_highlight(&mut state, rs);
        }
        if let Some(slot) = actions.digit_pick {
            let valid = state
                .as_ref()
                .current_page()
                .is_some_and(|p| slot < p.items.len());
            if valid {
                state.highlighted_index = Some(slot);
                confirm_requested = true;
            }
        }
        if confirm_requested && let Some((page_index, slice_index, item_id)) = state.confirm() {
            if let Some(sig) = bind {
                commands.set_signal(sig.0, item_id.clone());
            }
            channels.select.write(RadialMenuSelect {
                menu: menu_entity,
                page_index,
                slice_index,
                item_id,
            });
        }
    }
}

type RootChangedQuery = Query<
    'static,
    'static,
    (
        Entity,
        &'static RadialMenuState,
        &'static mut Node,
        &'static mut Visibility,
    ),
    Changed<RadialMenuState>,
>;
type RingHubStripNodeQuery = Query<
    'static,
    'static,
    (
        &'static mut Node,
        Option<&'static mut Visibility>,
        Option<&'static RadialRingNode>,
        Option<&'static RadialHubNode>,
        Option<&'static RadialPageStripNode>,
    ),
    Or<(
        With<RadialRingNode>,
        With<RadialHubNode>,
        With<RadialPageStripNode>,
    )>,
>;
type SliceCardQuery = Query<
    'static,
    'static,
    (
        &'static RadialSliceCard,
        &'static mut Node,
        &'static mut Visibility,
        &'static mut BackgroundColor,
    ),
>;
type SliceIconQuery = Query<
    'static,
    'static,
    (
        &'static RadialSliceIcon,
        &'static mut Node,
        &'static mut ImageNode,
    ),
>;
type SliceAccentQuery = Query<
    'static,
    'static,
    (
        &'static RadialSliceAccentBar,
        &'static mut Node,
        &'static mut BackgroundColor,
    ),
>;
type PointerNodeQuery = Query<
    'static,
    'static,
    (
        &'static RadialPointerNode,
        &'static mut Node,
        &'static mut UiTransform,
        &'static mut Visibility,
    ),
>;
#[cfg(feature = "svg")]
type PointerStemQuery = Query<
    'static,
    'static,
    (
        &'static RadialPointerStem,
        &'static mut Node,
        &'static mut crate::vector::SvgSurface,
    ),
>;
#[cfg(not(feature = "svg"))]
type PointerStemQuery = Query<
    'static,
    'static,
    (
        &'static RadialPointerStem,
        &'static mut Node,
        &'static mut BackgroundColor,
    ),
>;
type PointerHeadQuery<'w, 's> =
    Query<'w, 's, (&'static RadialPointerHead, &'static mut BorderColor)>;

type RadialNodeParamTuple<'w, 's> = ParamSet<
    'w,
    's,
    (
        RootChangedQuery,
        RingHubStripNodeQuery,
        SliceCardQuery,
        SliceIconQuery,
        SliceAccentQuery,
        PointerNodeQuery,
        PointerStemQuery,
    ),
>;

/// Bundled node layout queries synchronized by [`sync_radial_menu_visuals`].
#[derive(SystemParam)]
pub struct RadialNodeParams<'w, 's> {
    inner: RadialNodeParamTuple<'w, 's>,
}

impl core::fmt::Debug for RadialNodeParams<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RadialNodeParams").finish_non_exhaustive()
    }
}

type StripTextQuery = Query<'static, 'static, (&'static RadialPageStripText, &'static mut Text)>;
type HubTitleQuery = Query<'static, 'static, (&'static RadialHubTitleText, &'static mut Text)>;
type HubDetailQuery = Query<'static, 'static, (&'static RadialHubDetailText, &'static mut Text)>;
type SliceLabelQuery = Query<
    'static,
    'static,
    (
        &'static RadialSliceLabelText,
        &'static mut Text,
        &'static mut TextColor,
    ),
>;
type SliceMetaQuery = Query<
    'static,
    'static,
    (
        &'static RadialSliceMetaText,
        &'static mut Text,
        &'static mut TextColor,
    ),
>;

type RadialTextParamTuple<'w, 's> = ParamSet<
    'w,
    's,
    (
        StripTextQuery,
        HubTitleQuery,
        HubDetailQuery,
        SliceLabelQuery,
        SliceMetaQuery,
    ),
>;

/// Bundled text queries synchronized by [`sync_radial_menu_visuals`].
#[derive(SystemParam)]
pub struct RadialTextParams<'w, 's> {
    inner: RadialTextParamTuple<'w, 's>,
}

impl core::fmt::Debug for RadialTextParams<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RadialTextParams").finish_non_exhaustive()
    }
}

fn sync_radial_root_and_geometry(
    all_menus: &Query<'_, '_, &RadialMenuState>,
    changed_check: &Query<'_, '_, Entity, Changed<RadialMenuState>>,
    nodes: &mut RadialNodeParams<'_, '_>,
) {
    // 1. Root display & visibility
    for (_, state, mut node, mut vis) in &mut nodes.inner.p0() {
        let disp = if state.open {
            Display::Flex
        } else {
            Display::None
        };
        let target_vis = if state.open {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if node.as_ref().display != disp {
            node.display = disp;
        }
        if *vis.as_ref() != target_vis {
            *vis = target_vis;
        }
    }

    // 2. Ring, Hub & multi-page Strip responsive geometry/visibility
    for (mut node, vis_opt, ring_opt, hub_opt, strip_opt) in &mut nodes.inner.p1() {
        if let Some(ring) = ring_opt {
            if !changed_check.contains(ring.menu) {
                continue;
            }
            if let Ok(state) = all_menus.get(ring.menu) {
                let g = RadialGeometry::for_viewport(state.viewport_size.x, state.viewport_size.y);
                let d = Val::Px(g.diameter_px);
                if node.as_ref().width != d || node.as_ref().height != d {
                    node.width = d;
                    node.height = d;
                }
            }
        } else if let Some(hub) = hub_opt {
            if !changed_check.contains(hub.menu) {
                continue;
            }
            if let Ok(state) = all_menus.get(hub.menu) {
                let g = RadialGeometry::for_viewport(state.viewport_size.x, state.viewport_size.y);
                let d = Val::Px(g.hub_diameter_px);
                if node.as_ref().width != d || node.as_ref().height != d {
                    node.width = d;
                    node.height = d;
                }
            }
        } else if let Some(strip) = strip_opt {
            if !changed_check.contains(strip.0) {
                continue;
            }
            if let Ok(state) = all_menus.get(strip.0) {
                let show_strip = state.open && state.pages.len() > 1;
                let disp = if show_strip {
                    Display::Flex
                } else {
                    Display::None
                };
                let target_vis = if show_strip {
                    Visibility::Visible
                } else {
                    Visibility::Hidden
                };
                if node.as_ref().display != disp {
                    node.display = disp;
                }
                if let Some(mut vis) = vis_opt
                    && *vis.as_ref() != target_vis
                {
                    *vis = target_vis;
                }
            }
        }
    }
}

fn sync_radial_slice_cards(
    tok: &ThemeTokens,
    all_menus: &Query<'_, '_, &RadialMenuState>,
    changed_check: &Query<'_, '_, Entity, Changed<RadialMenuState>>,
    nodes: &mut RadialNodeParams<'_, '_>,
) {
    for (slice, mut node, mut vis, mut bg) in &mut nodes.inner.p2() {
        if !changed_check.contains(slice.menu) {
            continue;
        }
        let Ok(state) = all_menus.get(slice.menu) else {
            continue;
        };
        let Some(page) = state.current_page().filter(|_| state.open) else {
            if node.as_ref().display != Display::None {
                node.display = Display::None;
            }
            if *vis.as_ref() != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        };
        let count = page.items.len();
        let Some(item) = page.items.get(slice.slot) else {
            if node.as_ref().display != Display::None {
                node.display = Display::None;
            }
            if *vis.as_ref() != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        };

        let g = RadialGeometry::for_viewport(state.viewport_size.x, state.viewport_size.y);
        let [slo, shi, ..] = slice.slot.min(usize::from(u16::MAX)).to_le_bytes();
        let [clo, chi, ..] = count.min(usize::from(u16::MAX)).to_le_bytes();
        let slot_f32 = f32::from(u16::from_le_bytes([slo, shi]));
        let count_f32 = f32::from(u16::from_le_bytes([clo, chi]));
        let angle = slot_f32 * (TAU / count_f32);
        let center = g.diameter_px * 0.5;
        let is_hi = state.highlighted_index == Some(slice.slot);
        let (orbit, slice_h, desired_overflow) = if state.pie_wedges {
            let inner_r = center * state.wedge_inner_ratio.clamp(0.15, 0.85);
            let outer_r = center + if is_hi { 8.0 } else { 0.0 };
            (
                inner_r + (outer_r - inner_r) * 0.53,
                g.slice_height_px.max(76.0),
                Overflow::visible(),
            )
        } else {
            (g.orbit_px, g.slice_height_px, Overflow::clip())
        };
        let left = Val::Px(center + angle.sin() * orbit - g.slice_width_px * 0.5);
        let top = Val::Px(center - angle.cos() * orbit - slice_h * 0.5);
        let w = Val::Px(g.slice_width_px);
        let h = Val::Px(slice_h);
        if node.as_ref().display != Display::Flex
            || node.as_ref().left != left
            || node.as_ref().top != top
            || node.as_ref().width != w
            || node.as_ref().height != h
            || node.as_ref().overflow != desired_overflow
        {
            node.display = Display::Flex;
            node.left = left;
            node.top = top;
            node.width = w;
            node.height = h;
            node.overflow = desired_overflow;
        }
        if *vis.as_ref() != Visibility::Visible {
            *vis = Visibility::Visible;
        }

        let target_bg = if state.pie_wedges {
            Color::NONE
        } else if is_hi {
            tok.primary_container
        } else if item.is_active {
            tok.surface_container_high
        } else {
            Color::NONE
        };
        if bg.as_ref().0 != target_bg {
            bg.0 = target_bg;
        }
    }
}

fn sync_radial_slice_icons_and_bars(
    tok: &ThemeTokens,
    all_menus: &Query<'_, '_, &RadialMenuState>,
    changed_check: &Query<'_, '_, Entity, Changed<RadialMenuState>>,
    nodes: &mut RadialNodeParams<'_, '_>,
) {
    for (icon, mut node, mut img) in &mut nodes.inner.p3() {
        if !changed_check.contains(icon.menu) {
            continue;
        }
        let handle_opt = match all_menus.get(icon.menu) {
            Ok(menu_state) => menu_state
                .current_page()
                .and_then(|p| p.items.get(icon.slot))
                .and_then(|it| it.icon.clone()),
            Err(err) => {
                tracing::trace!("Radial icon menu {:?} not yet available: {err}", icon.menu);
                None
            }
        };
        match handle_opt {
            Some(handle) => {
                if node.as_ref().display != Display::Flex {
                    node.display = Display::Flex;
                }
                if img.as_ref().image != handle {
                    img.image = handle;
                }
            }
            None => {
                if node.as_ref().display != Display::None {
                    node.display = Display::None;
                }
            }
        }
    }

    for (bar, mut node, mut bg) in &mut nodes.inner.p4() {
        if !changed_check.contains(bar.menu) {
            continue;
        }
        let (disp, color) = match all_menus.get(bar.menu) {
            Ok(s) if s.pie_wedges => (Display::None, Color::NONE),
            Ok(s) => {
                let col = s.current_page().and_then(|p| p.items.get(bar.slot)).map_or(
                    Color::NONE,
                    |item| {
                        if item.is_alert {
                            tok.error
                        } else if s.highlighted_index == Some(bar.slot) {
                            item.accent.unwrap_or(tok.primary)
                        } else {
                            item.accent.unwrap_or(Color::NONE)
                        }
                    },
                );
                (Display::Flex, col)
            }
            Err(err) => {
                tracing::trace!("Radial bar menu {:?} not yet available: {err}", bar.menu);
                (Display::None, Color::NONE)
            }
        };
        if node.as_ref().display != disp {
            node.display = disp;
        }
        if bg.as_ref().0 != color {
            bg.0 = color;
        }
    }
}

fn active_highlight_angle(state: &RadialMenuState) -> Option<f32> {
    if state.pie_wedges {
        // Pie wedges illuminate their entire AnnularSector slice + neon rim directly,
        // so the floating card-mode pointer stem is omitted to keep the open hub clean.
        return None;
    }
    state
        .current_page()
        .filter(|_| state.open)
        .and_then(|page| {
            let slot = state.highlighted_index?;
            let count = page.items.len();
            if slot >= count || count == 0 {
                return None;
            }
            let [slo, shi, ..] = slot.min(usize::from(u16::MAX)).to_le_bytes();
            let [clo, chi, ..] = count.min(usize::from(u16::MAX)).to_le_bytes();
            let slot_f32 = f32::from(u16::from_le_bytes([slo, shi]));
            let count_f32 = f32::from(u16::from_le_bytes([clo, chi]));
            Some(slot_f32 * (TAU / count_f32))
        })
}

fn sync_radial_pointer_arrow(
    tok: &ThemeTokens,
    theme_changed: bool,
    all_menus: &Query<'_, '_, &RadialMenuState>,
    changed_check: &Query<'_, '_, Entity, Changed<RadialMenuState>>,
    nodes: &mut RadialNodeParams<'_, '_>,
    pointer_heads: &mut PointerHeadQuery<'_, '_>,
) {
    for (ptr, mut node, mut tf, mut vis) in &mut nodes.inner.p5() {
        if !changed_check.contains(ptr.menu) {
            continue;
        }
        let Ok(state) = all_menus.get(ptr.menu) else {
            continue;
        };
        let Some(angle) = active_highlight_angle(state) else {
            if node.as_ref().display != Display::None {
                node.display = Display::None;
            }
            if *vis.as_ref() != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        };
        let g = RadialGeometry::for_viewport(state.viewport_size.x, state.viewport_size.y);
        let (_, outer_r) = super::wedges::radial_pointer_radii(g, angle);
        let center = g.diameter_px * 0.5;
        let left = Val::Px(center - super::RADIAL_POINTER_BOX_W_PX * 0.5);
        let top = Val::Px(center - outer_r);
        let height = Val::Px(outer_r * 2.0);
        if node.as_ref().display != Display::Flex
            || node.as_ref().left != left
            || node.as_ref().top != top
            || node.as_ref().height != height
        {
            node.display = Display::Flex;
            node.left = left;
            node.top = top;
            node.height = height;
        }
        if *vis.as_ref() != Visibility::Visible {
            *vis = Visibility::Visible;
        }
        let next_tf = UiTransform {
            rotation: Rot2::radians(angle),
            ..UiTransform::IDENTITY
        };
        if *tf.as_ref() != next_tf {
            *tf = next_tf;
        }
    }

    for (stem, mut node, mut paint) in &mut nodes.inner.p6() {
        if !theme_changed && !changed_check.contains(stem.menu) {
            continue;
        }
        if let Ok(state) = all_menus.get(stem.menu) {
            let g = RadialGeometry::for_viewport(state.viewport_size.x, state.viewport_size.y);
            let angle = active_highlight_angle(state).unwrap_or(0.0);
            let (inner_r, outer_r) = super::wedges::radial_pointer_radii(g, angle);
            let accent = state
                .highlighted_item()
                .and_then(|it| it.accent)
                .unwrap_or(tok.primary);
            #[cfg(feature = "svg")]
            {
                let stem_h = Val::Px((outer_r - inner_r).max(16.0));
                if node.as_ref().height != stem_h {
                    node.height = stem_h;
                }
                if paint.as_ref().color_override != Some(accent) {
                    paint.color_override = Some(accent);
                }
            }
            #[cfg(not(feature = "svg"))]
            {
                let stem_h = Val::Px((outer_r - inner_r - 4.0).max(10.0));
                if node.as_ref().height != stem_h {
                    node.height = stem_h;
                }
                if paint.as_ref().0 != accent {
                    paint.0 = accent;
                }
            }
        }
    }

    for (head, mut border) in pointer_heads {
        if !theme_changed && !changed_check.contains(head.menu) {
            continue;
        }
        if let Ok(state) = all_menus.get(head.menu) {
            let accent = state
                .highlighted_item()
                .and_then(|it| it.accent)
                .unwrap_or(tok.primary);
            let target = BorderColor::all(accent);
            if *border.as_ref() != target {
                *border = target;
            }
        }
    }
}

fn sync_radial_header_texts(
    theme_changed: bool,
    all_menus: &Query<'_, '_, &RadialMenuState>,
    changed_check: &Query<'_, '_, Entity, Changed<RadialMenuState>>,
    texts: &mut RadialTextParams<'_, '_>,
) {
    for (strip, mut text) in &mut texts.inner.p0() {
        if !theme_changed && !changed_check.contains(strip.0) {
            continue;
        }
        let Ok(state) = all_menus.get(strip.0) else {
            continue;
        };
        let rendered = if state.pages.len() <= 1 {
            state
                .current_page()
                .map_or_else(String::new, |p| p.title.clone().into_owned())
        } else {
            state
                .pages
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    if i == state.active_page {
                        p.title.to_uppercase()
                    } else {
                        p.title.clone().into_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join("   ·   ")
        };
        if text.as_ref().0 != rendered {
            text.0 = rendered;
        }
    }

    for (hub_title, mut text) in &mut texts.inner.p1() {
        if !theme_changed && !changed_check.contains(hub_title.0) {
            continue;
        }
        if let Ok(state) = all_menus.get(hub_title.0) {
            let next = state
                .highlighted_item()
                .filter(|it| state.pie_wedges || !it.detail.is_empty())
                .map_or_else(
                    || state.current_page().map_or("", |p| p.title.as_ref()),
                    |it| it.label.as_ref(),
                );
            if text.as_ref().0 != next {
                next.clone_into(&mut text.0);
            }
        }
    }

    for (hub_detail, mut text) in &mut texts.inner.p2() {
        if !theme_changed && !changed_check.contains(hub_detail.0) {
            continue;
        }
        if let Ok(state) = all_menus.get(hub_detail.0) {
            let next = state.highlighted_item().map_or("", |it| {
                if !it.detail.is_empty() {
                    it.detail.as_ref()
                } else if state.pie_wedges {
                    it.meta.as_ref()
                } else {
                    it.label.as_ref()
                }
            });
            if text.as_ref().0 != next {
                next.clone_into(&mut text.0);
            }
        }
    }
}

fn sync_radial_slice_texts(
    tok: &ThemeTokens,
    theme_changed: bool,
    all_menus: &Query<'_, '_, &RadialMenuState>,
    changed_check: &Query<'_, '_, Entity, Changed<RadialMenuState>>,
    texts: &mut RadialTextParams<'_, '_>,
) {
    for (lbl, mut text, mut color) in &mut texts.inner.p3() {
        if !theme_changed && !changed_check.contains(lbl.menu) {
            continue;
        }
        if let Ok(state) = all_menus.get(lbl.menu)
            && let Some(item) = state.current_page().and_then(|p| p.items.get(lbl.slot))
        {
            if text.as_ref().0 != item.label.as_ref() {
                item.label.as_ref().clone_into(&mut text.0);
            }
            let target_col = if item.is_disabled {
                tok.on_surface_variant
            } else {
                tok.on_surface
            };
            if color.as_ref().0 != target_col {
                color.0 = target_col;
            }
        }
    }

    for (meta, mut text, mut color) in &mut texts.inner.p4() {
        if !theme_changed && !changed_check.contains(meta.menu) {
            continue;
        }
        if let Ok(state) = all_menus.get(meta.menu)
            && let Some(item) = state.current_page().and_then(|p| p.items.get(meta.slot))
        {
            if text.as_ref().0 != item.meta.as_ref() {
                item.meta.as_ref().clone_into(&mut text.0);
            }
            let target_col = if item.is_alert {
                tok.error
            } else if state.pie_wedges {
                tok.on_surface.with_alpha(0.88)
            } else {
                tok.on_surface_variant
            };
            if color.as_ref().0 != target_col {
                color.0 = target_col;
            }
        }
    }
}

/// Synchronizes changed [`RadialMenuState`] trees with zero ECS change-tick bumps on idle frames.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn sync_radial_menu_visuals(
    theme: Option<Res<'_, ThemeTokens>>,
    all_menus: Query<'_, '_, &RadialMenuState>,
    changed_check: Query<'_, '_, Entity, Changed<RadialMenuState>>,
    mut nodes: RadialNodeParams<'_, '_>,
    mut pointer_heads: PointerHeadQuery<'_, '_>,
    mut texts: RadialTextParams<'_, '_>,
) {
    let theme_changed = theme.as_ref().is_some_and(DetectChanges::is_changed);
    if changed_check.is_empty() && !theme_changed {
        return;
    }
    let fallback = ThemeTokens::coastal_golden_hour();
    let tok = theme.as_deref().unwrap_or(&fallback);

    sync_radial_root_and_geometry(&all_menus, &changed_check, &mut nodes);
    sync_radial_slice_cards(tok, &all_menus, &changed_check, &mut nodes);
    sync_radial_slice_icons_and_bars(tok, &all_menus, &changed_check, &mut nodes);
    sync_radial_pointer_arrow(
        tok,
        theme_changed,
        &all_menus,
        &changed_check,
        &mut nodes,
        &mut pointer_heads,
    );
    sync_radial_header_texts(theme_changed, &all_menus, &changed_check, &mut texts);
    sync_radial_slice_texts(tok, theme_changed, &all_menus, &changed_check, &mut texts);
}
