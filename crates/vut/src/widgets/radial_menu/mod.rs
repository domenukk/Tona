//! Multi-page polar [`RadialMenu`] widget for game and studio quick-selection wheels.
//!
//! Supports open 3D/typography center hubs, deadzone + angular hysteresis, pointer/touch/gamepad
//! right-stick/`1..=9` hotkey selection, `Q`/`E` & `LB`/`RB` page flips, and mobile auto-fit.

mod systems;
#[cfg(test)]
mod tests;
mod wedges;

use alloc::borrow::Cow;
use core::f32::consts::TAU;

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    prelude::*,
    ui::{FocusPolicy, RelativeCursorPosition},
};
pub use systems::{handle_radial_menu_input, sync_radial_menu_visuals};
pub use wedges::{RadialSliceGlyph, RadialWedgeOverlay, sync_radial_wedges_and_glyphs};

use crate::{
    environment::VutEnvironment,
    signals::SignalCommandsExt,
    style::{HasModifier, Modifier},
    theme::ThemeTokens,
    widget::Widget,
};

/// Maximum pooled slice cards per [`RadialMenu`] instance (zero runtime entity spawns on page flip).
pub const RADIAL_MAX_SLICES_PER_PAGE: usize = 12;

/// Default desktop radial ring outer diameter in logical pixels.
pub const RADIAL_DEFAULT_DIAMETER_PX: f32 = 384.0;
const RADIAL_DEFAULT_ORBIT_PX: f32 = 136.0;
const RADIAL_DEFAULT_SLICE_W_PX: f32 = 124.0;
const RADIAL_DEFAULT_SLICE_H_PX: f32 = 70.0;
const RADIAL_DEFAULT_HUB_PX: f32 = 148.0;
const RADIAL_DESKTOP_SPAN_PX: f32 = 2.0 * RADIAL_DEFAULT_ORBIT_PX + RADIAL_DEFAULT_SLICE_W_PX;
const RADIAL_MOBILE_EDGE_PAD_PX: f32 = 16.0;
const RADIAL_MIN_SPAN_PX: f32 = 236.0;
const RADIAL_MAX_MOBILE_SPAN_PX: f32 = 356.0;
const RADIAL_COMPACT_THRESHOLD_PX: f32 = 430.0;
const RADIAL_SLICE_PAD_X_PX: f32 = 8.0;
const RADIAL_SLICE_PAD_Y_PX: f32 = 6.0;
const RADIAL_ACCENT_BAR_H_PX: f32 = 2.5;
const RADIAL_ICON_SIZE_PX: f32 = 22.0;
const RADIAL_PAGE_PILL_PAD_X_PX: f32 = 16.0;
const RADIAL_PAGE_PILL_PAD_Y_PX: f32 = 7.0;
const RADIAL_PAGE_BAR_TOP_PX: f32 = 24.0;

/// Default normalized radial deadzone (`[0.05, 0.45]`) suppressing jitter near wheel center.
pub const RADIAL_DEFAULT_DEADZONE: f32 = 0.14;

/// Angular hysteresis cushion (radians) preventing boundary flicker between adjacent slices.
pub const RADIAL_HYSTERESIS_RAD: f32 = 0.085;

/// Single selectable item on a [`RadialPage`].
#[derive(Debug, Clone, PartialEq)]
pub struct RadialItem {
    /// Stable application identifier emitted in [`RadialMenuSelect`] (borrows static literals).
    pub id: Cow<'static, str>,
    /// Primary display label (e.g., `"Camera"`, `"Audio"`).
    pub label: Cow<'static, str>,
    /// Secondary tabular metadata line (e.g., `"30 / 180"`, `"98.5 MHz"`, `"+20% DRIFT"`).
    pub meta: Cow<'static, str>,
    /// Optional center-hub detail string shown when highlighted (`"630 RPM · DRIVE-BY READY"`).
    pub detail: Cow<'static, str>,
    /// Optional icon texture rendered inside the slice card.
    pub icon: Option<Handle<Image>>,
    /// Optional resolution-independent analytical SDF vector glyph (`VutIcon`) rendered inside the slice.
    pub glyph: Option<vut_core::IconGlyph>,
    /// Optional inline W3C SVG markup rendered inside the slice (`currentColor` bound to slice ink).
    pub svg: Option<Cow<'static, str>>,
    /// Optional bottom category accent color (e.g., mint for firearms, amber for gear, coral for melee).
    pub accent: Option<Color>,
    /// `true` when this slice represents the currently equipped/active item.
    pub is_active: bool,
    /// `true` when selection is currently blocked (cooldown, empty slot).
    pub is_disabled: bool,
    /// `true` when highlighting an alert condition (e.g., dry firearm magazine `00/120`).
    pub is_alert: bool,
}

impl RadialItem {
    /// Creates a new enabled radial item with the given `id` and `label`.
    #[must_use]
    pub fn new(id: impl Into<Cow<'static, str>>, label: impl Into<Cow<'static, str>>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            meta: Cow::Borrowed(""),
            detail: Cow::Borrowed(""),
            icon: None,
            glyph: None,
            svg: None,
            accent: None,
            is_active: false,
            is_disabled: false,
            is_alert: false,
        }
    }

    /// Sets the compact secondary metadata readout (rendered with tabular figures).
    #[must_use]
    pub fn meta(mut self, meta: impl Into<Cow<'static, str>>) -> Self {
        self.meta = meta.into();
        self
    }

    /// Sets the center-hub detail line displayed while this item is highlighted.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<Cow<'static, str>>) -> Self {
        self.detail = detail.into();
        self
    }

    /// Attaches a sprite/texture icon handle to this slice.
    #[must_use]
    pub fn icon(mut self, handle: Handle<Image>) -> Self {
        self.icon = Some(handle);
        self
    }

    /// Attaches a resolution-independent SDF vector [`IconGlyph`](vut_core::IconGlyph) to this slice.
    #[must_use]
    pub const fn glyph(mut self, glyph: vut_core::IconGlyph) -> Self {
        self.glyph = Some(glyph);
        self
    }

    /// Attaches crisp `HiDPI`-cached W3C SVG icon markup to this slice (`currentColor` theme-reactive).
    #[must_use]
    pub fn svg(mut self, svg: impl Into<Cow<'static, str>>) -> Self {
        self.svg = Some(svg.into());
        self
    }

    /// Sets the bottom category accent bar color for this slice.
    #[must_use]
    pub const fn accent(mut self, color: Color) -> Self {
        self.accent = Some(color);
        self
    }

    /// Marks whether this item is currently active/equipped.
    #[must_use]
    pub const fn active(mut self, active: bool) -> Self {
        self.is_active = active;
        self
    }

    /// Marks whether this item is temporarily disabled.
    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.is_disabled = disabled;
        self
    }

    /// Marks whether this item displays an alert tint (such as a dry magazine).
    #[must_use]
    pub const fn alert(mut self, alert: bool) -> Self {
        self.is_alert = alert;
        self
    }
}

/// Named page of slices inside a [`RadialMenu`] (for example `"WEAPONS"` and `"ITEMS"`).
#[derive(Debug, Clone, PartialEq)]
pub struct RadialPage {
    /// Page header title shown in the top switcher strip and idle center hub.
    pub title: Cow<'static, str>,
    /// Ordered slices arranged clockwise starting at 12 o'clock (capped at [`RADIAL_MAX_SLICES_PER_PAGE`]).
    pub items: Vec<RadialItem>,
}

impl RadialPage {
    /// Creates a named radial page with up to [`RADIAL_MAX_SLICES_PER_PAGE`] items.
    #[must_use]
    pub fn new(title: impl Into<Cow<'static, str>>, mut items: Vec<RadialItem>) -> Self {
        items.truncate(RADIAL_MAX_SLICES_PER_PAGE);
        Self {
            title: title.into(),
            items,
        }
    }
}

/// Responsive radial layout geometry adapting smoothly to `390×844` / `844×390` mobile viewports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RadialGeometry {
    /// Outer ring diameter in logical pixels.
    pub diameter_px: f32,
    /// Center-to-slice-center orbit radius in logical pixels.
    pub orbit_px: f32,
    /// Slice card width in logical pixels.
    pub slice_width_px: f32,
    /// Slice card height in logical pixels.
    pub slice_height_px: f32,
    /// Transparent center hub diameter in logical pixels (usable as a live 3D preview cutout).
    pub hub_diameter_px: f32,
}

impl Default for RadialGeometry {
    fn default() -> Self {
        Self {
            diameter_px: RADIAL_DEFAULT_DIAMETER_PX,
            orbit_px: RADIAL_DEFAULT_ORBIT_PX,
            slice_width_px: RADIAL_DEFAULT_SLICE_W_PX,
            slice_height_px: RADIAL_DEFAULT_SLICE_H_PX,
            hub_diameter_px: RADIAL_DEFAULT_HUB_PX,
        }
    }
}

impl RadialGeometry {
    /// Computes viewport-safe radial geometry that never overflows compact mobile viewports.
    #[must_use]
    pub fn for_viewport(width: f32, height: f32) -> Self {
        let w = if width.is_finite() && width > 0.0 {
            width
        } else {
            1280.0
        };
        let h = if height.is_finite() && height > 0.0 {
            height
        } else {
            720.0
        };
        let min_dim = w.min(h);
        if min_dim >= RADIAL_COMPACT_THRESHOLD_PX && w >= 900.0 {
            return Self::default();
        }
        let fit_span = (min_dim - 2.0 * RADIAL_MOBILE_EDGE_PAD_PX)
            .clamp(RADIAL_MIN_SPAN_PX, RADIAL_MAX_MOBILE_SPAN_PX);
        let scale = fit_span / RADIAL_DESKTOP_SPAN_PX;
        Self {
            diameter_px: (RADIAL_DEFAULT_DIAMETER_PX * scale).floor(),
            orbit_px: (RADIAL_DEFAULT_ORBIT_PX * scale).floor(),
            slice_width_px: (RADIAL_DEFAULT_SLICE_W_PX * scale).floor(),
            slice_height_px: (RADIAL_DEFAULT_SLICE_H_PX * scale).floor(),
            hub_diameter_px: (RADIAL_DEFAULT_HUB_PX * scale).floor(),
        }
    }

    /// Returns total outer horizontal span in logical pixels.
    #[must_use]
    pub const fn outer_span_px(self) -> f32 {
        let cards_span = 2.0 * self.orbit_px + self.slice_width_px;
        if self.diameter_px > cards_span {
            self.diameter_px
        } else {
            cards_span
        }
    }
}

/// Message emitted when a user confirms a slice on an open [`RadialMenu`].
#[derive(Message, Debug, Clone, PartialEq, Eq)]
pub struct RadialMenuSelect {
    /// [`RadialMenu`] root entity.
    pub menu: Entity,
    /// Confirmed page index.
    pub page_index: usize,
    /// Confirmed slice index within the page.
    pub slice_index: usize,
    /// Stable [`RadialItem::id`] of the confirmed item.
    pub item_id: String,
}

/// Message emitted when the active page of an open [`RadialMenu`] changes (`Q`/`E` or `LB`/`RB`).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadialMenuPageChanged {
    /// [`RadialMenu`] root entity.
    pub menu: Entity,
    /// Newly active page index.
    pub page_index: usize,
}

/// Message emitted when an open [`RadialMenu`] is cancelled without equipping (`Esc` / gamepad `East`).
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct RadialMenuCancel {
    /// [`RadialMenu`] root entity.
    pub menu: Entity,
}

/// Authoritative state component for a multi-page polar [`RadialMenu`].
#[derive(Component, Debug, Clone, PartialEq)]
pub struct RadialMenuState {
    /// Whether the radial wheel is currently open and accepting input.
    pub open: bool,
    /// Pages of selectable items (e.g., `[Weapons, Items]`).
    pub pages: Vec<RadialPage>,
    /// Active page index into [`Self::pages`].
    pub active_page: usize,
    /// Highlighted slice index on [`Self::active_page`], if any.
    pub highlighted_index: Option<usize>,
    /// Normalized radial deadzone in `[0.05, 0.45]`.
    pub deadzone: f32,
    /// Requested gameplay simulation time scale while open (e.g., `0.20` slow-mo; `1.0` when closed).
    pub open_time_scale: f32,
    /// When `true`, leaves the center hub background transparent (`Color::NONE`) so a blurred
    /// live 3D scene or dedicated 3D weapon turntable camera shows cleanly behind center labels.
    pub open_center_hub: bool,
    /// Active viewport dimensions used for responsive mobile scaling.
    pub viewport_size: Vec2,
    /// When `true`, renders true [`ShapeContour::AnnularSector`](vut_core::ShapeContour::AnnularSector) pie wedges.
    pub pie_wedges: bool,
    /// Inner hub cutout fraction (`0.15..=0.85`) when [`Self::pie_wedges`] is enabled.
    pub wedge_inner_ratio: f32,
    /// Linear gap clearance in logical pixels between adjacent pie wedges.
    pub wedge_gap_px: f32,
}

impl Default for RadialMenuState {
    fn default() -> Self {
        Self {
            open: false,
            pages: Vec::new(),
            active_page: 0,
            highlighted_index: None,
            deadzone: RADIAL_DEFAULT_DEADZONE,
            open_time_scale: 0.20,
            open_center_hub: true,
            viewport_size: Vec2::new(1280.0, 720.0),
            pie_wedges: false,
            wedge_inner_ratio: 0.42,
            wedge_gap_px: 4.0,
        }
    }
}

impl RadialMenuState {
    /// Returns the effective simulation time scale (`open_time_scale` while open, `1.0` closed).
    #[must_use]
    pub const fn requested_time_scale(&self) -> f32 {
        if self.open && self.open_time_scale.is_finite() {
            self.open_time_scale.clamp(0.01, 1.0)
        } else {
            1.0
        }
    }

    /// Returns the currently active [`RadialPage`], if present.
    #[must_use]
    pub fn current_page(&self) -> Option<&RadialPage> {
        self.pages.get(self.active_page)
    }

    /// Returns the currently highlighted [`RadialItem`], if any.
    #[must_use]
    pub fn highlighted_item(&self) -> Option<&RadialItem> {
        let idx = self.highlighted_index?;
        self.current_page()?.items.get(idx)
    }

    /// Opens the radial menu on `page_index`, clearing transient highlight.
    pub fn open_page(&mut self, page_index: usize) {
        if self.pages.is_empty() {
            return;
        }
        self.active_page = page_index.min(self.pages.len() - 1);
        self.highlighted_index = None;
        self.open = true;
    }

    /// Closes the radial menu and clears any transient highlight.
    pub const fn close(&mut self) {
        self.open = false;
        self.highlighted_index = None;
    }

    /// Cycles [`Self::active_page`] by signed `delta` (`-1` or `+1`), returning the new index if changed.
    pub const fn cycle_page(&mut self, delta: i32) -> Option<usize> {
        let len = self.pages.len();
        if !self.open || len <= 1 || delta == 0 {
            return None;
        }
        let mag = (delta.unsigned_abs() as usize) % len;
        let step = if delta > 0 { mag } else { (len - mag) % len };
        let next = (self.active_page + step) % len;
        if next == self.active_page {
            return None;
        }
        self.active_page = next;
        self.highlighted_index = None;
        Some(next)
    }

    /// Pure zero-allocation calculation of the highlighted slice index for `offset` (`+X` right,
    /// `+Y` up) applying deadzone filtering and angular hysteresis.
    #[must_use]
    pub fn compute_highlighted_index(&self, offset: Vec2) -> Option<usize> {
        if !self.open || !offset.x.is_finite() || !offset.y.is_finite() {
            return None;
        }
        let page = self.pages.get(self.active_page)?;
        let count = page.items.len();
        if count == 0 {
            return None;
        }
        let dz = if self.deadzone.is_finite() {
            self.deadzone.clamp(0.05, 0.45)
        } else {
            RADIAL_DEFAULT_DEADZONE
        };
        if offset.length_squared() < dz * dz {
            return self.highlighted_index;
        }

        // Clockwise angle from 12 o'clock (+Y up, +X right) in [0, TAU).
        let angle = offset.x.atan2(offset.y).rem_euclid(TAU);
        let [clo, chi, ..] = count.min(usize::from(u16::MAX)).to_le_bytes();
        let count_f32 = f32::from(u16::from_le_bytes([clo, chi]));
        let sector = TAU / count_f32;

        // Apply angular hysteresis around the currently highlighted slice so resting near a
        // sector boundary never flickers between neighboring slots.
        if let Some(cur) = self.highlighted_index
            && cur < count
        {
            let [ilo, ihi, ..] = cur.min(usize::from(u16::MAX)).to_le_bytes();
            let cur_f32 = f32::from(u16::from_le_bytes([ilo, ihi]));
            let cur_center = cur_f32 * sector;
            let diff = shortest_angular_diff(angle, cur_center).abs();
            let hysteresis = RADIAL_HYSTERESIS_RAD.min(sector * 0.22);
            if diff <= sector * 0.5 + hysteresis {
                return Some(cur);
            }
        }

        let sector_index = ((angle + sector * 0.5) / sector).floor().max(0.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "sector_index is floored and clamped >= 0 within the radial slice count"
        )]
        let candidate = (sector_index as usize) % count;
        Some(candidate)
    }

    /// Updates [`Self::highlighted_index`] from a center-relative vector `offset` (`+X` right,
    /// `+Y` up, unit-normalized to ring radius) with deadzone filtering and angular hysteresis.
    pub fn update_vector(&mut self, offset: Vec2) -> Option<usize> {
        if !self.open || !offset.x.is_finite() || !offset.y.is_finite() {
            return None;
        }
        if self
            .pages
            .get(self.active_page)
            .is_some_and(|p| p.items.is_empty())
        {
            self.highlighted_index = None;
            return None;
        }
        let next = self.compute_highlighted_index(offset)?;
        self.highlighted_index = Some(next);
        Some(next)
    }

    /// Confirms the currently highlighted item (if enabled), closes the menu, and returns
    /// `(page_index, slice_index, item_id)`.
    pub fn confirm(&mut self) -> Option<(usize, usize, String)> {
        if !self.open {
            return None;
        }
        let idx = self.highlighted_index?;
        let page = self.pages.get(self.active_page)?;
        let item = page.items.get(idx)?;
        if item.is_disabled {
            return None;
        }
        let result = (self.active_page, idx, item.id.clone().into_owned());
        self.close();
        Some(result)
    }
}

#[inline]
fn shortest_angular_diff(a: f32, b: f32) -> f32 {
    let d = (a - b + core::f32::consts::PI).rem_euclid(TAU) - core::f32::consts::PI;
    if d.is_finite() { d } else { 0.0 }
}

/// Optional `Signal<String>` bound to receive the confirmed [`RadialItem::id`].
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialMenuBindSignal(pub Entity);

/// Marker for the interactive radial ring surface carrying [`RelativeCursorPosition`].
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialRingNode {
    /// Owning [`RadialMenu`] root entity.
    pub menu: Entity,
}

/// Marker for the open center hub container (can host a `Viewport` 3D weapon turntable).
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialHubNode {
    /// Owning [`RadialMenu`] root entity.
    pub menu: Entity,
}

/// Marker for the center-hub primary title text node.
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialHubTitleText(pub Entity);

/// Marker for the center-hub secondary detail text node.
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialHubDetailText(pub Entity);

/// Marker for the top multi-page switcher pill container (hidden automatically for single-page wheels).
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialPageStripNode(pub Entity);

/// Marker for the top multi-page switcher strip text node.
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialPageStripText(pub Entity);

/// Marker for a pooled polar slice card node.
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialSliceCard {
    /// Owning [`RadialMenu`] entity.
    pub menu: Entity,
    /// Zero-based slot index on the page.
    pub slot: usize,
}

/// Marker for a pooled slice primary label text node.
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialSliceLabelText {
    /// Owning [`RadialMenu`] entity.
    pub menu: Entity,
    /// Zero-based slot index on the page.
    pub slot: usize,
}

/// Marker for a pooled slice tabular metadata text node.
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialSliceMetaText {
    /// Owning [`RadialMenu`] entity.
    pub menu: Entity,
    /// Zero-based slot index on the page.
    pub slot: usize,
}

/// Marker for a pooled slice sprite/image icon node.
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialSliceIcon {
    /// Owning [`RadialMenu`] entity.
    pub menu: Entity,
    /// Zero-based slot index on the page.
    pub slot: usize,
}

/// Marker for a pooled slice bottom category accent strip node.
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialSliceAccentBar {
    /// Owning [`RadialMenu`] entity.
    pub menu: Entity,
    /// Zero-based slot index on the page.
    pub slot: usize,
}

/// Marker for the rotating directional pointer container linking the center hub to the active slice.
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialPointerNode {
    /// Owning [`RadialMenu`] entity.
    pub menu: Entity,
}

/// Marker for the glowing radial stem inside [`RadialPointerNode`].
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialPointerStem {
    /// Owning [`RadialMenu`] entity.
    pub menu: Entity,
}

/// Marker for the pure-`bevy_ui` geometric chevron arrowhead inside [`RadialPointerNode`].
#[derive(Component, Debug, Clone, Copy)]
pub struct RadialPointerHead {
    /// Owning [`RadialMenu`] entity.
    pub menu: Entity,
}

/// Declarative builder for a multi-page, borderless-first [`RadialMenu`].
#[derive(Debug)]
pub struct RadialMenu {
    /// Pages of selectable items.
    pub pages: Vec<RadialPage>,
    /// Whether the wheel starts open.
    pub start_open: bool,
    /// Optional initially highlighted slice slot (activates the hub-to-slice directional arrow).
    pub initial_highlighted: Option<usize>,
    /// Normalized inner deadzone.
    pub deadzone: f32,
    /// Requested slow-motion scale while open.
    pub open_time_scale: f32,
    /// Keep center hub transparent (`true` default — matches AAA blur-backed / 3D-preview wheels).
    pub open_center_hub: bool,
    /// When `true`, renders a full-viewport modal dimming scrim behind the wheel (`false` default
    /// so sibling HUD cards and live 3D scenes stay crisp and unobstructed).
    pub backdrop_scrim: bool,
    /// Optional `Signal<String>` receiving confirmed item IDs.
    pub bind: Option<Entity>,
    /// When `true`, renders analytical [`ShapeContour::AnnularSector`](vut_core::ShapeContour::AnnularSector) pie-wedge slices.
    pub pie_wedges: bool,
    /// Inner cutout radius fraction for pie wedges (`0.42` default).
    pub wedge_inner_ratio: f32,
    /// Linear gap between adjacent pie wedges in logical pixels (`4.0` default).
    pub wedge_gap_px: f32,
    /// Style modifier for the root overlay container.
    pub modifier: Modifier,
}

impl RadialMenu {
    /// Creates a new radial menu with one or more [`RadialPage`]s.
    #[must_use]
    pub const fn new(pages: Vec<RadialPage>) -> Self {
        Self {
            pages,
            start_open: false,
            initial_highlighted: None,
            deadzone: RADIAL_DEFAULT_DEADZONE,
            open_time_scale: 0.20,
            open_center_hub: true,
            backdrop_scrim: false,
            bind: None,
            pie_wedges: false,
            wedge_inner_ratio: 0.42,
            wedge_gap_px: 4.0,
            modifier: Modifier::new(),
        }
    }

    /// Enables analytical [`ShapeContour::AnnularSector`](vut_core::ShapeContour::AnnularSector) pie-wedge rendering.
    #[must_use]
    pub const fn pie_wedges(mut self, enabled: bool) -> Self {
        self.pie_wedges = enabled;
        self
    }

    /// Configures the inner cutout ratio (`0.15..=0.85`) when [`Self::pie_wedges`] is enabled.
    #[must_use]
    pub const fn wedge_inner_ratio(mut self, ratio: f32) -> Self {
        self.wedge_inner_ratio = ratio.clamp(0.15, 0.85);
        self
    }

    /// Configures the linear pixel gap between adjacent pie wedges.
    #[must_use]
    pub const fn wedge_gap_px(mut self, gap_px: f32) -> Self {
        self.wedge_gap_px = gap_px.max(0.0);
        self
    }

    /// Sets whether the radial menu starts visible/open.
    #[must_use]
    pub const fn start_open(mut self, open: bool) -> Self {
        self.start_open = open;
        self
    }

    /// Pre-highlights `slot` on startup (also orienting the hub-to-slice directional arrow).
    #[must_use]
    pub const fn highlighted(mut self, slot: usize) -> Self {
        self.initial_highlighted = Some(slot);
        self
    }

    /// Configures the center deadzone radius in `[0.05, 0.45]`.
    #[must_use]
    pub const fn deadzone(mut self, deadzone: f32) -> Self {
        self.deadzone = deadzone;
        self
    }

    /// Sets the requested gameplay time scale while open (e.g., `0.20`).
    #[must_use]
    pub const fn open_time_scale(mut self, scale: f32) -> Self {
        self.open_time_scale = scale;
        self
    }

    /// Controls whether the center hub remains open/transparent (`true`) or surface-filled (`false`).
    #[must_use]
    pub const fn open_center_hub(mut self, transparent: bool) -> Self {
        self.open_center_hub = transparent;
        self
    }

    /// Enables or disables the full-viewport dimming scrim behind the radial menu (`false` default).
    #[must_use]
    pub const fn scrim(mut self, enabled: bool) -> Self {
        self.backdrop_scrim = enabled;
        self
    }

    /// Binds a `Signal<String>` that updates to [`RadialItem::id`] whenever a slice is confirmed.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }
}

impl HasModifier for RadialMenu {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

fn spawn_radial_page_pill(root: &mut ChildSpawnerCommands<'_>, menu: Entity, multi_page: bool) {
    let mut page_pill = root.spawn((
        crate::Button,
        RadialPageStripNode(menu),
        Node {
            position_type: PositionType::Absolute,
            top: Val::Px(RADIAL_PAGE_BAR_TOP_PX),
            display: if multi_page {
                Display::Flex
            } else {
                Display::None
            },
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            padding: UiRect::axes(
                Val::Px(RADIAL_PAGE_PILL_PAD_X_PX),
                Val::Px(RADIAL_PAGE_PILL_PAD_Y_PX),
            ),
            border_radius: BorderRadius::MAX,
            ..default()
        },
        crate::touch::TouchTargetMinimum {
            pointer_min: Vec2::new(96.0, 32.0),
            touch_min: Vec2::new(96.0, vut_core::MIN_TOUCH_TARGET_PX),
        },
        if multi_page {
            Visibility::Visible
        } else {
            Visibility::Hidden
        },
        crate::theme::ThemedStyle {
            radius: Some(crate::theme::RadiusRole::Full),
            ..crate::theme::ThemedStyle::glass(3)
        },
        crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::TabList)
            .label("Radial Menu Pages"),
    ));
    #[cfg(feature = "glass")]
    page_pill.insert(crate::surfaces::GlassSurface::frosted(3));
    page_pill.with_children(|bar| {
        bar.spawn((
            RadialPageStripText(menu),
            Text::new(""),
            crate::theme::ThemedStyle::text(
                vut_core::TextRole::Caption,
                crate::theme::InkRole::OnSurface,
            ),
            Pickable::IGNORE,
        ));
    });
    let pill_id = page_pill.id();
    root.commands().entity(pill_id).observe(
        move |trigger: On<'_, '_, bevy_picking::prelude::PointerClick>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut menus: Query<'_, '_, &mut RadialMenuState>,
              mut page_out: MessageWriter<'_, RadialMenuPageChanged>| {
            if crate::touch::should_suppress_touch_click(
                trigger.pointer.id,
                trigger.entity,
                arena.as_deref(),
            ) {
                return;
            }
            if let Ok(mut state) = menus.get_mut(menu)
                && state.open
                && state.pages.len() > 1
            {
                let next_page = (state.active_page + 1) % state.pages.len();
                state.active_page = next_page;
                state.highlighted_index = None;
                page_out.write(RadialMenuPageChanged {
                    menu,
                    page_index: next_page,
                });
            }
        },
    );
}

pub(super) fn attach_radial_slice_click_observer(
    ring: &mut ChildSpawnerCommands<'_>,
    slice_id: Entity,
    menu: Entity,
    slot: usize,
    bind_signal: Option<Entity>,
) {
    ring.commands().entity(slice_id).observe(
        move |trigger: On<'_, '_, PointerClick>,
              arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
              mut menus: Query<'_, '_, &mut RadialMenuState>,
              mut select_out: MessageWriter<'_, RadialMenuSelect>,
              mut commands: Commands<'_, '_>| {
            if trigger.button != PointerButton::Primary
                || crate::touch::should_suppress_touch_click(
                    trigger.pointer.id,
                    trigger.entity,
                    arena.as_deref(),
                )
            {
                return;
            }
            let Ok(mut st) = menus.get_mut(menu) else {
                return;
            };
            st.highlighted_index = Some(slot);
            if let Some((page_index, slice_index, item_id)) = st.confirm() {
                if let Some(sig) = bind_signal {
                    commands.set_signal(sig, item_id.clone());
                }
                select_out.write(RadialMenuSelect {
                    menu,
                    page_index,
                    slice_index,
                    item_id,
                });
            }
        },
    );
}

fn spawn_radial_slice_card(
    ring: &mut ChildSpawnerCommands<'_>,
    menu: Entity,
    slot: usize,
    geom: RadialGeometry,
    theme: &ThemeTokens,
    bind_signal: Option<Entity>,
    pie_wedges: bool,
) {
    let slice_radius = theme.radius_md.max(6.0);
    let slice_h = if pie_wedges {
        geom.slice_height_px.max(72.0)
    } else {
        geom.slice_height_px
    };
    let mut slice_cmd = ring.spawn((
        RadialSliceCard { menu, slot },
        Node {
            position_type: PositionType::Absolute,
            display: Display::None,
            width: Val::Px(geom.slice_width_px),
            height: Val::Px(slice_h),
            padding: if pie_wedges {
                UiRect::axes(Val::Px(4.0), Val::Px(2.0))
            } else {
                UiRect {
                    left: Val::Px(RADIAL_SLICE_PAD_X_PX),
                    right: Val::Px(RADIAL_SLICE_PAD_X_PX),
                    top: Val::Px(RADIAL_SLICE_PAD_Y_PX),
                    bottom: Val::Px(10.0),
                }
            },
            border_radius: BorderRadius::all(Val::Px(slice_radius)),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            row_gap: Val::Px(if pie_wedges { 3.0 } else { 2.0 }),
            overflow: if pie_wedges {
                Overflow::visible()
            } else {
                Overflow::clip()
            },
            ..default()
        },
        BackgroundColor(if pie_wedges {
            Color::NONE
        } else {
            theme.surface
        }),
        crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::MenuItem)
            .label(format!("Radial slot {}", slot + 1)),
        crate::touch::TouchTargetMinimum {
            pointer_min: Vec2::new(geom.slice_width_px, geom.slice_height_px),
            touch_min: Vec2::new(
                geom.slice_width_px.max(vut_core::MIN_TOUCH_TARGET_PX),
                geom.slice_height_px.max(vut_core::MIN_TOUCH_TARGET_PX),
            ),
        },
        if pie_wedges {
            FocusPolicy::Pass
        } else {
            FocusPolicy::Block
        },
        Visibility::Hidden,
    ));
    if pie_wedges {
        slice_cmd.insert(Pickable::IGNORE);
    } else {
        slice_cmd.insert(crate::theme::ThemedStyle::glass(3));
        #[cfg(feature = "glass")]
        slice_cmd.insert(crate::surfaces::GlassSurface::frosted(3));
    }
    let slice_id = slice_cmd
        .with_children(|card| {
            card.spawn((
                RadialSliceIcon { menu, slot },
                Node {
                    display: Display::None,
                    width: Val::Px(RADIAL_ICON_SIZE_PX),
                    height: Val::Px(RADIAL_ICON_SIZE_PX),
                    ..default()
                },
                ImageNode::default(),
                Pickable::IGNORE,
            ));
            wedges::spawn_radial_slice_glyph(card, menu, slot);
            wedges::spawn_radial_slice_svg(card, menu, slot);
            card.spawn((
                RadialSliceLabelText { menu, slot },
                Text::new(""),
                TextColor(theme.on_surface),
                crate::theme::ThemedStyle {
                    text_role: Some(vut_core::TextRole::Label),
                    ..default()
                },
                Pickable::IGNORE,
            ));
            card.spawn((
                RadialSliceMetaText { menu, slot },
                Text::new(""),
                TextColor(theme.on_surface_variant),
                crate::theme::ThemedStyle {
                    text_role: Some(vut_core::TextRole::Caption),
                    ..default()
                },
                Pickable::IGNORE,
            ));
            // Centered rounded capsule accent indicator inset inside the card's rounded corners.
            card.spawn((
                RadialSliceAccentBar { menu, slot },
                Node {
                    position_type: PositionType::Absolute,
                    display: if pie_wedges {
                        Display::None
                    } else {
                        Display::Flex
                    },
                    left: Val::Percent(24.0),
                    bottom: Val::Px(4.0),
                    width: Val::Percent(52.0),
                    height: Val::Px(RADIAL_ACCENT_BAR_H_PX),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(Color::NONE),
                Pickable::IGNORE,
            ));
        })
        .id();

    attach_radial_slice_click_observer(ring, slice_id, menu, slot, bind_signal);
}

fn spawn_radial_center_hub(
    ring: &mut ChildSpawnerCommands<'_>,
    menu: Entity,
    geom: RadialGeometry,
    hub_bg: Color,
) {
    ring.spawn((
        RadialHubNode { menu },
        Node {
            width: Val::Px(geom.hub_diameter_px),
            height: Val::Px(geom.hub_diameter_px),
            border_radius: BorderRadius::MAX,
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            row_gap: Val::Px(3.0),
            ..default()
        },
        BackgroundColor(hub_bg),
        Pickable::IGNORE,
        FocusPolicy::Pass,
    ))
    .with_children(|hub| {
        let mut pill = hub.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                padding: UiRect::axes(Val::Px(14.0), Val::Px(6.0)),
                row_gap: Val::Px(2.0),
                ..default()
            },
            crate::theme::ThemedStyle::glass(2),
            Pickable::IGNORE,
        ));
        #[cfg(feature = "glass")]
        pill.insert(crate::surfaces::GlassSurface::frosted(2));
        pill.with_children(|inner| {
            inner.spawn((
                RadialHubTitleText(menu),
                Text::new(""),
                crate::theme::ThemedStyle::text(
                    vut_core::TextRole::Title,
                    crate::theme::InkRole::OnSurface,
                ),
                Pickable::IGNORE,
            ));
            inner.spawn((
                RadialHubDetailText(menu),
                Text::new(""),
                crate::theme::ThemedStyle::text(
                    vut_core::TextRole::Caption,
                    crate::theme::InkRole::OnSurfaceMuted,
                ),
                Pickable::IGNORE,
            ));
        });
    });
}

pub(super) const RADIAL_POINTER_BOX_W_PX: f32 = 22.0;

use wedges::spawn_radial_pointer_arrow;

impl Widget for RadialMenu {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let theme = env
            .get::<ThemeTokens>()
            .cloned()
            .unwrap_or_else(ThemeTokens::default);
        let geom = RadialGeometry::default();
        let initial_vis = if self.start_open {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        let initial_disp = if self.start_open {
            Display::Flex
        } else {
            Display::None
        };
        let multi_page = self.pages.len() > 1;
        let state = RadialMenuState {
            open: self.start_open,
            pages: self.pages,
            active_page: 0,
            highlighted_index: self.initial_highlighted,
            deadzone: self.deadzone,
            open_time_scale: self.open_time_scale,
            open_center_hub: self.open_center_hub,
            viewport_size: Vec2::new(1280.0, 720.0),
            pie_wedges: self.pie_wedges,
            wedge_inner_ratio: self.wedge_inner_ratio,
            wedge_gap_px: self.wedge_gap_px,
        };

        let mut cmd = parent.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: initial_disp,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(if self.backdrop_scrim {
                theme.scrim
            } else {
                Color::NONE
            }),
            FocusPolicy::Pass,
            initial_vis,
            state,
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Menu)
                .label("Radial Menu"),
            Name::new("RadialMenu"),
        ));
        if !self.backdrop_scrim {
            cmd.insert(Pickable::IGNORE);
        }
        if let Some(sig) = self.bind {
            cmd.insert(RadialMenuBindSignal(sig));
        }
        self.modifier.apply(&mut cmd);

        let menu = cmd.id();
        let bind_signal = self.bind;
        let hub_bg = if self.open_center_hub {
            Color::NONE
        } else {
            theme.surface_container_high
        };
        cmd.with_children(|root| {
            spawn_radial_page_pill(root, menu, multi_page);

            root.spawn((
                RadialRingNode { menu },
                Node {
                    width: Val::Px(geom.diameter_px),
                    height: Val::Px(geom.diameter_px),
                    border_radius: BorderRadius::MAX,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(Color::NONE),
                RelativeCursorPosition::default(),
                FocusPolicy::Block,
            ))
            .with_children(|ring| {
                if self.pie_wedges {
                    for slot in 0..RADIAL_MAX_SLICES_PER_PAGE {
                        wedges::spawn_radial_wedge_overlay(ring, menu, slot, bind_signal);
                    }
                }
                for slot in 0..RADIAL_MAX_SLICES_PER_PAGE {
                    spawn_radial_slice_card(
                        ring,
                        menu,
                        slot,
                        geom,
                        &theme,
                        bind_signal,
                        self.pie_wedges,
                    );
                }
                spawn_radial_pointer_arrow(ring, menu, geom, &theme);
                if self.pie_wedges {
                    wedges::spawn_radial_pie_center_hub(ring, menu, geom, self.wedge_inner_ratio);
                } else {
                    spawn_radial_center_hub(ring, menu, geom, hub_bg);
                }
            });
        });

        menu
    }
}
