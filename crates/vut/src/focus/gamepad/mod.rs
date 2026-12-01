//! Gamepad UI focus traversal, activation, cancel, value-stepping, and shoulder-bumper tab cycling.

use bevy::{
    ecs::system::SystemParam,
    input::gamepad::{Gamepad, GamepadButton},
    prelude::*,
};

use super::{
    ActiveFocusScope, FocusActivate, FocusAxisCapture, FocusBumperStep, FocusCancel, FocusManager,
    FocusScope, FocusStepValue, TabIndex, is_focusable_visible, set_focus,
    spatial::{FocusCandidate, FocusDirection, find_best_spatial_target},
};

const DEFAULT_STICK_DEADZONE: f32 = 0.45;
const DEFAULT_INITIAL_REPEAT_DELAY_SECS: f32 = 0.30;
const DEFAULT_REPEAT_INTERVAL_SECS: f32 = 0.11;
const MAX_REPEAT_DT_SECS: f32 = 0.10;

/// Configuration resource for gamepad UI navigation (`feature = "gamepad"`).
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct GamepadNavConfig {
    /// Master switch enabling gamepad UI navigation (disable during live gameplay when no overlay is open).
    pub enabled: bool,
    /// Left thumbstick radial deadzone in `[0.05, 0.95]`.
    pub stick_deadzone: f32,
    /// Hold duration in seconds before directional auto-repeat starts.
    pub initial_repeat_delay_secs: f32,
    /// Interval in seconds between repeated directional steps while held.
    pub repeat_interval_secs: f32,
}

impl Default for GamepadNavConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            stick_deadzone: DEFAULT_STICK_DEADZONE,
            initial_repeat_delay_secs: DEFAULT_INITIAL_REPEAT_DELAY_SECS,
            repeat_interval_secs: DEFAULT_REPEAT_INTERVAL_SECS,
        }
    }
}

/// Internal repeat-timer state for held D-pad and left-thumbstick directions.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct GamepadNavRepeatState {
    held_dir: Option<FocusDirection>,
    cooldown_secs: f32,
}

impl GamepadNavRepeatState {
    fn poll(
        &mut self,
        desired: Option<FocusDirection>,
        dt: f32,
        config: &GamepadNavConfig,
    ) -> Option<FocusDirection> {
        let Some(dir) = desired else {
            self.held_dir = None;
            self.cooldown_secs = 0.0;
            return None;
        };
        let init_delay = if config.initial_repeat_delay_secs.is_finite() {
            config.initial_repeat_delay_secs.max(0.05)
        } else {
            DEFAULT_INITIAL_REPEAT_DELAY_SECS
        };
        let repeat_dt = if config.repeat_interval_secs.is_finite() {
            config.repeat_interval_secs.max(0.03)
        } else {
            DEFAULT_REPEAT_INTERVAL_SECS
        };
        if self.held_dir != Some(dir) {
            self.held_dir = Some(dir);
            self.cooldown_secs = init_delay;
            return Some(dir);
        }
        let safe_dt = if dt.is_finite() {
            dt.clamp(0.0, MAX_REPEAT_DT_SECS)
        } else {
            0.0
        };
        self.cooldown_secs -= safe_dt;
        if self.cooldown_secs <= 0.0 {
            self.cooldown_secs = repeat_dt;
            Some(dir)
        } else {
            None
        }
    }
}

fn read_gamepad_direction(gamepad: &Gamepad, deadzone: f32) -> Option<FocusDirection> {
    if gamepad.pressed(GamepadButton::DPadUp) {
        Some(FocusDirection::Up)
    } else if gamepad.pressed(GamepadButton::DPadDown) {
        Some(FocusDirection::Down)
    } else if gamepad.pressed(GamepadButton::DPadLeft) {
        Some(FocusDirection::Left)
    } else if gamepad.pressed(GamepadButton::DPadRight) {
        Some(FocusDirection::Right)
    } else {
        FocusDirection::from_stick(gamepad.left_stick(), deadzone)
    }
}

type GamepadCandidateQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static TabIndex,
        Option<&'static FocusScope>,
        Option<&'static FocusAxisCapture>,
        Option<&'static Node>,
        Option<&'static Visibility>,
        Option<&'static InheritedVisibility>,
        Option<&'static ComputedNode>,
        Option<&'static GlobalTransform>,
        Option<&'static UiGlobalTransform>,
    ),
>;

/// Bundled output message writers and scope/time resources for [`handle_gamepad_ui_navigation`].
#[derive(SystemParam)]
pub struct GamepadNavContext<'w, 's> {
    active_scope: Res<'w, ActiveFocusScope>,
    time: Option<Res<'w, Time>>,
    cancel: MessageWriter<'w, FocusCancel>,
    bumper: MessageWriter<'w, FocusBumperStep>,
    step_value: MessageWriter<'w, FocusStepValue>,
    parents: Query<'w, 's, &'static ChildOf>,
    ancestor_scopes: Query<'w, 's, &'static FocusScope>,
    spatial_candidates: Local<'s, Vec<FocusCandidate>>,
    ordered_tab: Local<'s, Vec<(Entity, usize)>>,
}

impl core::fmt::Debug for GamepadNavContext<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("GamepadNavContext").finish_non_exhaustive()
    }
}

fn select_gamepad_next_target(
    dir: FocusDirection,
    focused_entity: Option<Entity>,
    origin_candidate: Option<FocusCandidate>,
    spatial_candidates: &[FocusCandidate],
    ordered_tab: &[(Entity, usize)],
) -> Option<Entity> {
    if let Some(origin) = origin_candidate {
        return find_best_spatial_target(origin, dir, spatial_candidates);
    }
    if let Some(focused) = focused_entity
        && let Some(pos) = ordered_tab.iter().position(|&(e, _)| e == focused)
    {
        let step_back = matches!(dir, FocusDirection::Up | FocusDirection::Left);
        let idx = if step_back {
            (pos + ordered_tab.len() - 1) % ordered_tab.len()
        } else {
            (pos + 1) % ordered_tab.len()
        };
        return ordered_tab.get(idx).map(|&(e, _)| e);
    }
    ordered_tab.first().map(|&(e, _)| e)
}

/// Processes D-pad, left thumbstick, `South` (confirm), `East` (back), and `LB`/`RB` bumper
/// inputs across all connected gamepads within the current [`ActiveFocusScope`].
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_gamepad_ui_navigation(
    gamepads: Query<'_, '_, &Gamepad>,
    config: Res<'_, GamepadNavConfig>,
    mut repeat: ResMut<'_, GamepadNavRepeatState>,
    mut focus_manager: ResMut<'_, FocusManager>,
    candidates_q: GamepadCandidateQuery<'_, '_>,
    mut ctx: GamepadNavContext<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    if !config.enabled {
        repeat.held_dir = None;
        repeat.cooldown_secs = 0.0;
        return;
    }

    let mut confirm = false;
    let mut cancel = false;
    let mut fine_held = false;
    let mut bumper_delta: i32 = 0;
    let mut desired_dir: Option<FocusDirection> = None;

    for gp in &gamepads {
        confirm |= gp.just_pressed(GamepadButton::South);
        cancel |= gp.just_pressed(GamepadButton::East);
        fine_held |= gp.pressed(GamepadButton::LeftTrigger2);
        if gp.just_pressed(GamepadButton::LeftTrigger) {
            bumper_delta = bumper_delta.saturating_sub(1);
        }
        if gp.just_pressed(GamepadButton::RightTrigger) {
            bumper_delta = bumper_delta.saturating_add(1);
        }
        if desired_dir.is_none() {
            desired_dir = read_gamepad_direction(gp, config.stick_deadzone);
        }
    }

    if cancel {
        ctx.cancel.write(FocusCancel);
    }
    if bumper_delta != 0 {
        ctx.bumper.write(FocusBumperStep {
            delta: bumper_delta.signum(),
        });
    }
    if confirm
        && let Some(focused) = focus_manager.focused_entity
        && let Ok(mut entity_cmd) = commands.get_entity(focused)
    {
        entity_cmd.trigger(|target| FocusActivate { target });
    }

    let dt = ctx.time.as_deref().map_or(0.0, Time::delta_secs);
    let Some(dir) = repeat.poll(desired_dir, dt, &config) else {
        return;
    };
    let active_scope = *ctx.active_scope;

    // If the currently focused widget captures this axis (e.g., horizontal Slider capturing Left/Right),
    // dispatch a FocusStepValue message instead of moving focus away.
    if let Some(focused) = focus_manager.focused_entity
        && let Ok((_, _, scope, Some(capture), node, vis, inh, _, _, _)) = candidates_q.get(focused)
        && {
            let eff_scope =
                super::resolve_effective_scope(focused, scope, &ctx.parents, &ctx.ancestor_scopes);
            active_scope.matches(eff_scope.as_ref())
        }
        && is_focusable_visible(node, vis, inh)
        && let Some(step_sign) = capture.step_sign(dir)
    {
        ctx.step_value.write(FocusStepValue {
            target: focused,
            delta: step_sign,
            fine: fine_held,
        });
        return;
    }

    ctx.spatial_candidates.clear();
    ctx.ordered_tab.clear();
    let mut origin_candidate: Option<FocusCandidate> = None;

    for (entity, tab, scope, _, node, vis, inh, computed, gt, ui_gt) in &candidates_q {
        let eff_scope =
            super::resolve_effective_scope(entity, scope, &ctx.parents, &ctx.ancestor_scopes);
        if !active_scope.matches(eff_scope.as_ref()) || !is_focusable_visible(node, vis, inh) {
            continue;
        }
        ctx.ordered_tab.push((entity, tab.0));
        if let Some(comp) = computed
            && let Some(cand) = FocusCandidate::from_layout(entity, comp, gt, ui_gt)
        {
            if focus_manager.focused_entity == Some(entity) {
                origin_candidate = Some(cand);
            }
            ctx.spatial_candidates.push(cand);
        }
    }

    if ctx.ordered_tab.is_empty() {
        return;
    }
    ctx.ordered_tab.sort_by_key(|&(_, idx)| idx);

    if let Some(target) = select_gamepad_next_target(
        dir,
        focus_manager.focused_entity,
        origin_candidate,
        &ctx.spatial_candidates,
        &ctx.ordered_tab,
    ) {
        set_focus(&mut focus_manager, &mut commands, target);
    }
}
