//! Focus management, overlay focus scoping, 2D spatial traversal, borderless focus highlights,
//! and optional gamepad UI navigation (`feature = "gamepad"`).

#[cfg(feature = "gamepad")]
pub mod gamepad;
pub mod spatial;
#[cfg(test)]
mod tests;

use core::sync::atomic::{AtomicUsize, Ordering};

use bevy::prelude::*;
#[cfg(feature = "gamepad")]
pub use gamepad::{GamepadNavConfig, GamepadNavRepeatState, handle_gamepad_ui_navigation};
pub use spatial::{FocusCandidate, FocusDirection, find_best_spatial_target};

use crate::theme::ThemeTokens;

const FOCUS_RING_BORDER_PX: f32 = 2.0;
const FOCUS_RING_TONAL_RADIUS_PX: f32 = 8.0;
const FOCUS_RING_LERP_RATE: f32 = 15.0;
const FOCUS_RING_SNAP_PX: f32 = 0.05;
const AUTO_TAB_INDEX_START: usize = 1_000;

static NEXT_AUTO_TAB_INDEX: AtomicUsize = AtomicUsize::new(AUTO_TAB_INDEX_START);

/// Resource tracking the next automatically assigned [`TabIndex`] for focusable widgets.
#[derive(Resource, Debug, Clone, Copy)]
pub struct AutoTabIndexCounter {
    next_index: usize,
}

impl Default for AutoTabIndexCounter {
    fn default() -> Self {
        Self {
            next_index: AUTO_TAB_INDEX_START,
        }
    }
}

impl AutoTabIndexCounter {
    /// Allocates and returns the next monotonically increasing [`TabIndex`].
    #[must_use]
    pub const fn next(&mut self) -> TabIndex {
        let idx = self.next_index;
        self.next_index = self.next_index.saturating_add(1);
        TabIndex(idx)
    }
}

/// Returns a monotonically increasing [`TabIndex`] in spawn order for focusable widgets.
#[must_use]
pub fn next_auto_tab_index() -> TabIndex {
    TabIndex(NEXT_AUTO_TAB_INDEX.fetch_add(1, Ordering::Relaxed))
}

fn set_focus_with_visibility(
    focus_manager: &mut FocusManager,
    commands: &mut Commands<'_, '_>,
    target: Entity,
    visible: bool,
) {
    if focus_manager.focused_entity == Some(target) {
        if focus_manager.focus_visible != visible {
            focus_manager.focus_visible = visible;
        }
        return;
    }
    if let Some(prev) = focus_manager.focused_entity {
        match commands.get_entity(prev) {
            Ok(mut prev_cmd) => {
                prev_cmd.trigger(|e| OnBlur { target: e });
            }
            Err(err) => {
                tracing::debug!("Skipping OnBlur for despawned focused entity {prev:?}: {err}");
            }
        }
    }
    focus_manager.focused_entity = Some(target);
    focus_manager.focus_visible = visible;
    match commands.get_entity(target) {
        Ok(mut target_cmd) => {
            target_cmd.trigger(|e| OnFocus { target: e });
        }
        Err(err) => {
            tracing::debug!("Skipping OnFocus for despawned focus target {target:?}: {err}");
        }
    }
}

/// Moves keyboard/gamepad focus to `target` with a visible `:focus-visible` indicator, emitting
/// [`OnBlur`] on any previously focused entity and [`OnFocus`] on `target` when focus changes.
pub fn set_focus(
    focus_manager: &mut FocusManager,
    commands: &mut Commands<'_, '_>,
    target: Entity,
) {
    set_focus_with_visibility(focus_manager, commands, target, true);
}

/// Moves logical focus to `target` from a mouse click or touch tap without painting a `:focus-visible`
/// ring until the user subsequently interacts via keyboard or gamepad.
pub fn set_focus_from_pointer(
    focus_manager: &mut FocusManager,
    commands: &mut Commands<'_, '_>,
    target: Entity,
) {
    set_focus_with_visibility(focus_manager, commands, target, false);
}

/// Reveals the `:focus-visible` ring for the currently focused entity when keyboard/gamepad input
/// drives it (no-op without change ticks when already visible).
pub const fn reveal_focus_visible(focus_manager: &mut FocusManager) {
    if focus_manager.focused_entity.is_some() && !focus_manager.focus_visible {
        focus_manager.focus_visible = true;
    }
}

/// Clears active widget focus (e.g., when closing a game modal back to live canvas control),
/// emitting [`OnBlur`] on the previously focused entity if still alive.
pub fn clear_focus(focus_manager: &mut FocusManager, commands: &mut Commands<'_, '_>) {
    if let Some(prev) = focus_manager.focused_entity.take() {
        match commands.get_entity(prev) {
            Ok(mut prev_cmd) => {
                prev_cmd.trigger(|e| OnBlur { target: e });
            }
            Err(err) => {
                tracing::debug!("Skipping OnBlur for despawned cleared entity {prev:?}: {err}");
            }
        }
    }
}

/// Visual rendering style of [`FocusRingVisual`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Reflect)]
pub enum FocusRingStyle {
    /// Adapts automatically to [`ThemeTokens`]: crisp outline for bordered studio themes,
    /// strictly borderless tonal glow (`border == UiRect::ZERO`) when `ThemeTokens::is_borderless()`.
    #[default]
    Auto,
    /// Classic 2px border outline.
    Outline,
    /// Strictly borderless soft translucent tonal highlight (`border == UiRect::ZERO`).
    TonalGlow,
    /// Suppresses the global focus overlay completely (widgets handle focus visuals internally).
    Hidden,
}

/// Global focus controller resource tracking the currently focused entity and focus indicator.
#[derive(Resource, Debug)]
pub struct FocusManager {
    /// Currently focused widget entity, if any.
    pub focused_entity: Option<Entity>,
    /// Overlay entity rendering the animated focus indicator.
    pub focus_ring_entity: Option<Entity>,
    /// Visual style policy for the focus indicator.
    pub ring_style: FocusRingStyle,
    /// Mirrors CSS `:focus-visible`: `true` for keyboard/gamepad/programmatic focus, `false` when
    /// focus was acquired purely via mouse click or touch tap.
    pub focus_visible: bool,
}

impl Default for FocusManager {
    fn default() -> Self {
        Self {
            focused_entity: None,
            focus_ring_entity: None,
            ring_style: FocusRingStyle::default(),
            focus_visible: true,
        }
    }
}

impl FocusManager {
    /// Returns `true` when an entity is focused and the `:focus-visible` ring should be shown.
    #[must_use]
    pub const fn is_focus_ring_visible(&self) -> bool {
        self.focused_entity.is_some()
            && self.focus_visible
            && !matches!(self.ring_style, FocusRingStyle::Hidden)
    }
}

/// Component tagging a focusable widget as belonging to a logical modal or overlay scope.
///
/// When [`ActiveFocusScope`] holds `Some(id)`, keyboard `Tab` and gamepad navigation strictly
/// ignore entities outside `id` so background HUDs and hidden modals never capture focus.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Component)]
pub struct FocusScope(pub u32);

/// Resource specifying the currently active modal/overlay [`FocusScope`].
///
/// `None` permits focus traversal across all visible focusable entities.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ActiveFocusScope(pub Option<u32>);

impl ActiveFocusScope {
    /// Returns `true` when an entity's optional [`FocusScope`] belongs to the active scope.
    #[must_use]
    pub const fn matches(self, entity_scope: Option<&FocusScope>) -> bool {
        match (self.0, entity_scope) {
            (None, _) => true,
            (Some(active), Some(scope)) => active == scope.0,
            (Some(_), None) => false,
        }
    }
}

/// Declares which cardinal input axis a focused control consumes to step its own value
/// (allowing perpendicular inputs to move focus smoothly to neighboring rows/columns).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Component)]
pub enum FocusAxisCapture {
    /// Captures `Left` (`-1.0`) and `Right` (`+1.0`); lets `Up`/`Down` navigate spatially.
    Horizontal,
    /// Captures `Down` (`-1.0`) and `Up` (`+1.0`); lets `Left`/`Right` navigate spatially.
    Vertical,
}

impl FocusAxisCapture {
    /// Returns the signed step direction if `dir` is captured by this control, else `None`.
    #[must_use]
    pub const fn step_sign(self, dir: FocusDirection) -> Option<f32> {
        match (self, dir) {
            (Self::Horizontal, FocusDirection::Left) | (Self::Vertical, FocusDirection::Down) => {
                Some(-1.0)
            }
            (Self::Horizontal, FocusDirection::Right) | (Self::Vertical, FocusDirection::Up) => {
                Some(1.0)
            }
            _ => None,
        }
    }
}

/// Entity event triggered on the focused widget when activated via gamepad `South` or programmatic confirm.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct FocusActivate {
    /// Focused entity receiving the activation trigger.
    #[event_target]
    pub target: Entity,
}

/// Message emitted when the user requests modal cancel/back (e.g., gamepad `East`).
#[derive(Message, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FocusCancel;

/// Message emitted when shoulder bumpers (`LB`/`RB`) request tab, filter, or radial-page stepping.
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusBumperStep {
    /// Signed tab/page step (`-1` for previous, `+1` for next).
    pub delta: i32,
}

/// Message emitted when directional gamepad input steps a focused value control (`Slider`, `Fader`, `Encoder`, `RadioGroup`).
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct FocusStepValue {
    /// Focused control entity to adjust.
    pub target: Entity,
    /// Signed step direction (`-1.0` decrement, `+1.0` increment).
    pub delta: f32,
    /// `true` when fine-precision modifier is held.
    pub fine: bool,
}

/// Marker component for the animated focus ring overlay node.
#[derive(Component, Debug)]
pub struct FocusRingVisual;

/// Sequential tab-traversal index attached to focusable widgets.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TabIndex(pub usize);

/// Entity event emitted when an entity gains focus.
#[derive(EntityEvent, Debug, Clone)]
pub struct OnFocus {
    /// Entity that gained focus.
    #[event_target]
    pub target: Entity,
}

/// Entity event emitted when an entity loses focus.
#[derive(EntityEvent, Debug, Clone)]
pub struct OnBlur {
    /// Entity that lost focus.
    #[event_target]
    pub target: Entity,
}

/// Resource managing nested modal focus traps and deterministic opener return-focus restoration.
#[derive(Resource, Debug, Clone, Default)]
pub struct FocusScopeStackRes(pub vut_core::FocusScopeStack);

/// Pushes a focus trap scope (`scope_id`), recording the currently focused entity for restoration,
/// and activates [`ActiveFocusScope`].
pub fn push_focus_trap(
    scope_id: u32,
    trap: bool,
    stack: &mut FocusScopeStackRes,
    active_scope: &mut ActiveFocusScope,
    focus_mgr: &FocusManager,
) {
    let return_bits = focus_mgr.focused_entity.map(Entity::to_bits);
    stack.0.push(scope_id, return_bits, trap);
    active_scope.0 = stack.0.active_scope();
}

/// Pops the top focus scope, updates [`ActiveFocusScope`], and restores focus to the opener entity.
pub fn pop_focus_trap(
    stack: &mut FocusScopeStackRes,
    active_scope: &mut ActiveFocusScope,
    focus_mgr: &mut FocusManager,
    commands: &mut Commands<'_, '_>,
) -> Option<Entity> {
    let popped = stack.0.pop()?;
    active_scope.0 = stack.0.active_scope();
    if let Some(bits) = popped.return_focus_id {
        if let Some(opener) = Entity::try_from_bits(bits) {
            set_focus(focus_mgr, commands, opener);
            return Some(opener);
        }
        tracing::debug!(
            bits,
            "Skipping return-focus restore for invalid entity bits in FocusScopeStack"
        );
    }
    None
}

/// Plugin registering sequential `Tab`, scoped focus, modal trap stack, focus-ring smoothing,
/// and optional gamepad navigation.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutFocusPlugin;

impl Plugin for VutFocusPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FocusManager>();
        app.init_resource::<ActiveFocusScope>();
        app.init_resource::<FocusScopeStackRes>();
        app.init_resource::<AutoTabIndexCounter>();
        app.add_message::<bevy::input::keyboard::KeyboardInput>();
        app.add_message::<FocusCancel>();
        app.add_message::<FocusBumperStep>();
        app.add_message::<FocusStepValue>();
        app.add_systems(Startup, setup_focus_ring);
        app.add_systems(
            Update,
            (
                // Keep `handle_tab_focus` un-gated so its `MessageCursor<KeyboardInput>`
                // always advances every frame and cannot replay stale 2-frame Tab events
                // when `TabIndex` widgets spawn later; idle ticks return in O(1).
                handle_tab_focus,
                handle_escape_focus_cancel.run_if(is_focus_scope_trapped),
            ),
        );
        #[cfg(feature = "gamepad")]
        {
            app.init_resource::<GamepadNavConfig>();
            app.init_resource::<GamepadNavRepeatState>();
            app.add_systems(
                Update,
                handle_gamepad_ui_navigation.run_if(
                    bevy::ecs::schedule::common_conditions::any_with_component::<
                        bevy::input::gamepad::Gamepad,
                    >,
                ),
            );
        }
        app.add_systems(
            PostUpdate,
            sync_focus_ring
                .run_if(should_sync_focus_ring)
                .after(bevy::ui::ui_layout_system),
        );
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemCondition requires pass-by-value"
)]
fn is_focus_scope_trapped(stack: Res<'_, FocusScopeStackRes>) -> bool {
    stack.0.is_trapped()
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemCondition requires pass-by-value"
)]
fn should_sync_focus_ring(
    focus_manager: Res<'_, FocusManager>,
    rings: Query<'_, '_, (), With<FocusRingVisual>>,
    added_roots: Query<'_, '_, (), Added<crate::portal::OverlayRoot>>,
) -> bool {
    !rings.is_empty()
        && (focus_manager.is_changed()
            || focus_manager.focused_entity.is_some()
            || !added_roots.is_empty())
}

/// Emits [`FocusCancel`] when `Escape` is pressed while a trapping modal/overlay scope is active.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_escape_focus_cancel(
    keyboard: Option<Res<'_, ButtonInput<KeyCode>>>,
    stack: Res<'_, FocusScopeStackRes>,
    mut cancel_writer: MessageWriter<'_, FocusCancel>,
) {
    if stack.0.is_trapped()
        && keyboard
            .as_deref()
            .is_some_and(|kb| kb.just_pressed(KeyCode::Escape))
    {
        cancel_writer.write(FocusCancel);
    }
}

/// Returns `true` when an entity is not hidden via `Display::None`, `Visibility::Hidden`, or
/// `InheritedVisibility::HIDDEN`.
#[inline]
#[must_use]
pub(crate) fn is_focusable_visible(
    node: Option<&Node>,
    vis: Option<&Visibility>,
    inherited: Option<&InheritedVisibility>,
) -> bool {
    if node.is_some_and(|n| n.display == Display::None) {
        return false;
    }
    if vis.is_some_and(|v| *v == Visibility::Hidden) {
        return false;
    }
    if inherited.is_some_and(|iv| !iv.get()) {
        // Note: standalone unit-test entities without visibility propagation keep default
        // InheritedVisibility::HIDDEN only when Visibility was explicitly attached without render app.
        // Guard against explicitly hidden ancestors when Visibility is Inherited.
        if vis.is_some_and(|v| *v == Visibility::Inherited) {
            return false;
        }
    }
    true
}

/// Spawns the global [`FocusRingVisual`] overlay node and initializes [`FocusManager`].
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn setup_focus_ring(mut commands: Commands<'_, '_>, existing: Option<Res<'_, FocusManager>>) {
    let style = existing
        .as_deref()
        .map_or_else(Default::default, |fm| fm.ring_style);
    let ring = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                border: UiRect::ZERO,
                ..default()
            },
            UiTransform::IDENTITY,
            BackgroundColor(Color::NONE),
            BorderColor::all(Color::NONE),
            Visibility::Hidden,
            Pickable::IGNORE,
            FocusRingVisual,
            Name::new("FocusRing"),
        ))
        .id();

    commands.insert_resource(FocusManager {
        focused_entity: None,
        focus_ring_entity: Some(ring),
        ring_style: style,
        focus_visible: true,
    });
}

type TabNodeQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static TabIndex,
        Option<&'static FocusScope>,
        Option<&'static Node>,
        Option<&'static Visibility>,
        Option<&'static crate::theme::UiDisabled>,
    ),
>;

fn has_hidden_ancestor(
    entity: Entity,
    parents: &Query<'_, '_, &ChildOf>,
    ancestors: &Query<'_, '_, (Option<&Node>, Option<&Visibility>)>,
) -> bool {
    let mut cur = parents.get(entity).map_or(None, |p| Some(p.0));
    let mut hops = 0_u8;
    while let Some(a) = cur {
        if let Ok((n, v)) = ancestors.get(a)
            && !is_focusable_visible(n, v, None)
        {
            return true;
        }
        hops = hops.saturating_add(1);
        if hops > 32 {
            break;
        }
        cur = parents.get(a).map_or(None, |p| Some(p.0));
    }
    false
}

/// Resolves the effective [`FocusScope`] of `entity`, inheriting from `ChildOf` ancestors when
/// not directly attached (bounded to 32 hops).
pub(crate) fn resolve_effective_scope(
    entity: Entity,
    direct: Option<&FocusScope>,
    parents: &Query<'_, '_, &ChildOf>,
    scopes: &Query<'_, '_, &FocusScope>,
) -> Option<FocusScope> {
    if let Some(s) = direct {
        return Some(*s);
    }
    let mut cur = parents.get(entity).map_or(None, |p| Some(p.0));
    let mut hops: u8 = 0;
    while let Some(a) = cur {
        if let Ok(s) = scopes.get(a) {
            return Some(*s);
        }
        hops = hops.saturating_add(1);
        if hops > 32 {
            break;
        }
        cur = parents.get(a).map_or(None, |p| Some(p.0));
    }
    None
}

/// Bundled keyboard and hierarchy inputs for [`handle_tab_focus`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct TabFocusInputs<'w, 's> {
    keyboard: Option<Res<'w, ButtonInput<KeyCode>>>,
    kb_messages: Option<Res<'w, Messages<bevy::input::keyboard::KeyboardInput>>>,
    kb_cursor: Local<'s, bevy::ecs::message::MessageCursor<bevy::input::keyboard::KeyboardInput>>,
    parents: Query<'w, 's, &'static ChildOf>,
    ancestors: Query<'w, 's, (Option<&'static Node>, Option<&'static Visibility>)>,
    ancestor_scopes: Query<'w, 's, &'static FocusScope>,
}

impl core::fmt::Debug for TabFocusInputs<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TabFocusInputs").finish_non_exhaustive()
    }
}

/// Advances or reverses focus on `Tab` / `Shift+Tab` across visible enabled widgets in [`ActiveFocusScope`].
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_tab_focus(
    mut inputs: TabFocusInputs<'_, '_>,
    tab_nodes: TabNodeQuery<'_, '_>,
    active_scope: Option<Res<'_, ActiveFocusScope>>,
    mut focus_manager: ResMut<'_, FocusManager>,
    mut commands: Commands<'_, '_>,
) {
    let mut kb_msg_tab = false;
    if let Some(msgs) = inputs.kb_messages.as_deref() {
        for ev in inputs.kb_cursor.read(msgs) {
            if ev.state == bevy::input::ButtonState::Pressed && ev.key_code == KeyCode::Tab {
                kb_msg_tab = true;
            }
        }
    }
    let pressed = inputs
        .keyboard
        .as_deref()
        .is_some_and(|kb| kb.just_pressed(KeyCode::Tab))
        || kb_msg_tab;
    if !pressed || tab_nodes.is_empty() {
        return;
    }
    let shift_held = inputs
        .keyboard
        .as_deref()
        .is_some_and(|kb| kb.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]));
    let scope_filter = active_scope
        .as_deref()
        .copied()
        .unwrap_or_else(ActiveFocusScope::default);

    let mut nodes: Vec<(Entity, usize)> = tab_nodes
        .iter()
        .filter(|&(e, _, scope, node, vis, disabled)| {
            let eff_scope =
                resolve_effective_scope(e, scope, &inputs.parents, &inputs.ancestor_scopes);
            scope_filter.matches(eff_scope.as_ref())
                && is_focusable_visible(node, vis, None)
                && !disabled.is_some_and(|d| d.0)
                && !has_hidden_ancestor(e, &inputs.parents, &inputs.ancestors)
        })
        .map(|(e, i, _, _, _, _)| (e, i.0))
        .collect();
    if nodes.is_empty() {
        return;
    }

    nodes.sort_by_key(|&(_, index)| index);

    let current_idx = focus_manager
        .focused_entity
        .and_then(|focused| nodes.iter().position(|&(e, _)| e == focused));

    let target_idx = match current_idx {
        Some(idx) if shift_held => (idx + nodes.len() - 1) % nodes.len(),
        Some(idx) => (idx + 1) % nodes.len(),
        None => 0,
    };
    let Some(&(next_node, _)) = nodes.get(target_idx) else {
        return;
    };

    set_focus(&mut focus_manager, &mut commands, next_node);
}

use crate::touch::safe_inv_scale as safe_inverse_scale_factor;

#[inline]
const fn sanitize_vec2(v: Vec2) -> Vec2 {
    Vec2::new(
        if v.x.is_finite() { v.x } else { 0.0 },
        if v.y.is_finite() { v.y } else { 0.0 },
    )
}

#[inline]
const fn read_px_or(val: Val, fallback: f32) -> f32 {
    match val {
        Val::Px(v) if v.is_finite() => v,
        _ => fallback,
    }
}

#[inline]
const fn smooth_coord(current: f32, target: f32, alpha: f32, safe_dt: f32) -> f32 {
    let diff = target - current;
    if diff.abs() <= FOCUS_RING_SNAP_PX {
        target
    } else if safe_dt <= 0.0 {
        current
    } else {
        let next = current + diff * alpha;
        if !next.is_finite() || (target - next).abs() <= FOCUS_RING_SNAP_PX {
            target
        } else {
            next
        }
    }
}

type FocusableGeometryQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static ComputedNode,
        Option<&'static GlobalTransform>,
        Option<&'static UiGlobalTransform>,
        Option<&'static Node>,
        Option<&'static Visibility>,
        Option<&'static crate::surfaces::contour::ContourSurface>,
        Option<&'static crate::surfaces::contour::ContourHitMask>,
    ),
    Without<FocusRingVisual>,
>;

type FocusRingQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Node,
        &'static mut UiTransform,
        &'static mut Visibility,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut BorderColor>,
    ),
    With<FocusRingVisual>,
>;

fn resolve_effective_ring_style(
    configured: FocusRingStyle,
    theme: Option<&ThemeTokens>,
) -> FocusRingStyle {
    match configured {
        FocusRingStyle::Auto => {
            if theme.is_some_and(ThemeTokens::is_borderless) {
                FocusRingStyle::TonalGlow
            } else {
                FocusRingStyle::Outline
            }
        }
        explicit => explicit,
    }
}

/// Bundled overlay-root parenting queries for [`sync_focus_ring`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct FocusRingHierarchy<'w, 's> {
    root_query: Query<'w, 's, Entity, With<crate::portal::OverlayRoot>>,
    parent_query: Query<'w, 's, &'static ChildOf>,
    commands: Commands<'w, 's>,
}

impl core::fmt::Debug for FocusRingHierarchy<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FocusRingHierarchy").finish_non_exhaustive()
    }
}

fn apply_focus_ring_style(
    style: FocusRingStyle,
    theme: Option<&ThemeTokens>,
    contour_radius_px: Option<f32>,
    ring_node: &mut Mut<'_, Node>,
    bg_opt: &mut Option<Mut<'_, BackgroundColor>>,
    border_opt: &mut Option<Mut<'_, BorderColor>>,
) {
    let (desired_border, desired_radius, desired_bg, desired_border_col) = match style {
        FocusRingStyle::TonalGlow => {
            let base = theme.map_or(Color::srgba(0.95, 0.78, 0.42, 0.16), |t| t.focus_ring);
            let glow = base.with_alpha(base.alpha().min(0.16));
            let rad = contour_radius_px
                .unwrap_or_else(|| theme.map_or(FOCUS_RING_TONAL_RADIUS_PX, |t| t.radius_sm));
            (
                UiRect::ZERO,
                BorderRadius::all(Val::Px(rad)),
                glow,
                BorderColor::all(Color::NONE),
            )
        }
        FocusRingStyle::Outline | FocusRingStyle::Auto | FocusRingStyle::Hidden => {
            let stroke = theme.map_or(Color::WHITE, |t| t.focus_ring);
            let rad = contour_radius_px.unwrap_or_else(|| {
                theme.map_or(FOCUS_RING_TONAL_RADIUS_PX, |t| t.radius_sm.max(6.0))
            });
            (
                UiRect::all(Val::Px(FOCUS_RING_BORDER_PX.max(2.5))),
                BorderRadius::all(Val::Px(rad)),
                Color::NONE,
                BorderColor::all(stroke),
            )
        }
    };

    if ring_node.as_ref().border != desired_border {
        ring_node.border = desired_border;
    }
    if ring_node.as_ref().border_radius != desired_radius {
        ring_node.border_radius = desired_radius;
    }
    if let Some(bg) = bg_opt.as_mut()
        && bg.as_ref().0 != desired_bg
    {
        bg.0 = desired_bg;
    }
    if let Some(bc) = border_opt.as_mut()
        && *bc.as_ref() != desired_border_col
    {
        **bc = desired_border_col;
    }
}

fn smooth_focus_ring_bounds(
    computed: &ComputedNode,
    transform: Option<&GlobalTransform>,
    ui_gt: Option<&UiGlobalTransform>,
    ring_node: &mut Mut<'_, Node>,
    ring_tf: &mut Mut<'_, UiTransform>,
    snap_position: bool,
    raw_dt: f32,
) {
    let inv_scale = safe_inverse_scale_factor(computed);
    let size = sanitize_vec2(computed.size() * inv_scale);
    let center = match transform {
        Some(gt) if *gt != GlobalTransform::IDENTITY => sanitize_vec2(gt.translation().truncate()),
        _ => ui_gt.map_or(Vec2::ZERO, |ut| sanitize_vec2(ut.translation * inv_scale)),
    };
    let top_left = center - size * 0.5;

    // Keep `left`/`top` pinned at `0 px` and mutate `width`/`height` only when target dimensions
    // actually change so borders stay crisp (`0 px` distortion) and position glides incur `0`
    // Taffy relayouts (pure GPU `UiTransform::translation`).
    let node_ref = ring_node.as_ref();
    let target_w = Val::Px(size.x);
    let target_h = Val::Px(size.y);
    if node_ref.left != Val::Px(0.0)
        || node_ref.top != Val::Px(0.0)
        || node_ref.width != target_w
        || node_ref.height != target_h
    {
        let node_mut = ring_node.as_mut();
        node_mut.left = Val::Px(0.0);
        node_mut.top = Val::Px(0.0);
        node_mut.width = target_w;
        node_mut.height = target_h;
    }

    let target_tr = Val2::px(top_left.x, top_left.y);
    let cur_tr = ring_tf.as_ref().translation;
    if cur_tr == target_tr {
        return;
    }

    let next_tr = if snap_position {
        target_tr
    } else {
        let cur_l = read_px_or(cur_tr.x, top_left.x);
        let cur_t = read_px_or(cur_tr.y, top_left.y);
        let safe_dt = if raw_dt.is_finite() {
            raw_dt.max(0.0)
        } else {
            0.0
        };
        let alpha = 1.0 - (-FOCUS_RING_LERP_RATE * safe_dt).exp();
        Val2::px(
            smooth_coord(cur_l, top_left.x, alpha, safe_dt),
            smooth_coord(cur_t, top_left.y, alpha, safe_dt),
        )
    };

    if cur_tr != next_tr {
        ring_tf.translation = next_tr;
    }
}

/// Synchronizes [`FocusRingVisual`] geometry and borderless/outline styling via pure-GPU
/// [`UiTransform`] gliding with zero idle tick churn.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn sync_focus_ring(
    focus_manager: Res<'_, FocusManager>,
    theme: Option<Res<'_, ThemeTokens>>,
    nodes: FocusableGeometryQuery<'_, '_>,
    mut ring_query: FocusRingQuery<'_, '_>,
    mut hierarchy: FocusRingHierarchy<'_, '_>,
    time: Res<'_, Time>,
) {
    let Some(ring_entity) = focus_manager.focus_ring_entity else {
        return;
    };

    let Ok((entity, mut ring_node, mut ring_tf, mut visibility, mut bg_opt, mut border_opt)) =
        ring_query.get_mut(ring_entity)
    else {
        return;
    };

    if let Some(root) = hierarchy.root_query.iter().next()
        && !hierarchy
            .parent_query
            .get(entity)
            .is_ok_and(|p| p.0 == root)
    {
        hierarchy.commands.entity(root).add_child(entity);
    }

    let style = resolve_effective_ring_style(focus_manager.ring_style, theme.as_deref());
    if style == FocusRingStyle::Hidden || !focus_manager.focus_visible {
        if *visibility.as_ref() != Visibility::Hidden {
            *visibility = Visibility::Hidden;
        }
        return;
    }

    let Some(focused) = focus_manager.focused_entity else {
        if *visibility.as_ref() != Visibility::Hidden {
            *visibility = Visibility::Hidden;
        }
        return;
    };
    let Ok((computed, transform, ui_gt, f_node, f_vis, contour_surface_opt, contour_hit_mask_opt)) =
        nodes.get(focused)
    else {
        if *visibility.as_ref() != Visibility::Hidden {
            *visibility = Visibility::Hidden;
        }
        return;
    };
    if !is_focusable_visible(f_node, f_vis, None) {
        if *visibility.as_ref() != Visibility::Hidden {
            *visibility = Visibility::Hidden;
        }
        return;
    }

    let contour_opt = contour_surface_opt
        .map(|surface| surface.spec.contour)
        .or_else(|| contour_hit_mask_opt.map(|mask| mask.contour));
    let contour_radius_px = if let Some(contour) = contour_opt {
        let inv_scale = safe_inverse_scale_factor(computed);
        let logical_size = sanitize_vec2(computed.size() * inv_scale);
        let min_extent = logical_size.x.min(logical_size.y);
        let Some(radius_px) = contour.focus_ring_radius_px(min_extent) else {
            if *visibility.as_ref() != Visibility::Hidden {
                *visibility = Visibility::Hidden;
            }
            return;
        };
        Some(radius_px)
    } else {
        None
    };

    apply_focus_ring_style(
        style,
        theme.as_deref(),
        contour_radius_px,
        &mut ring_node,
        &mut bg_opt,
        &mut border_opt,
    );

    let was_hidden = *visibility.as_ref() == Visibility::Hidden;
    if *visibility.as_ref() != Visibility::Inherited {
        *visibility = Visibility::Inherited;
    }

    smooth_focus_ring_bounds(
        computed,
        transform,
        ui_gt,
        &mut ring_node,
        &mut ring_tf,
        was_hidden,
        time.delta_secs(),
    );
}
