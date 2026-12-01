use bevy::{
    ecs::{hierarchy::ChildSpawnerCommands, system::SystemParam},
    prelude::*,
};
use vut::{
    Button, Interaction,
    environment::VutEnvironment,
    focus::{FocusManager, next_auto_tab_index, set_focus},
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::TactilePalette,
    widget::Widget,
};

const ARCADE_RECORD_OFF_LUMINANCE: f32 = 0.25;
const ARCADE_RECORD_ON_LUMINANCE: f32 = 0.4;

/// Computes the background color for an [`ArcadeRecordButton`] in idle or recording state.
#[must_use]
pub(crate) fn arcade_record_bg_color(is_recording: bool) -> Color {
    let luminance = if is_recording {
        ARCADE_RECORD_ON_LUMINANCE
    } else {
        ARCADE_RECORD_OFF_LUMINANCE
    };
    Color::from(TactilePalette::SafetyRed).with_luminance(luminance)
}

/// An arcade-style circular Record button widget.
#[derive(Debug)]
pub struct ArcadeRecordButton {
    /// The target signal to bind to
    pub bind: Option<Entity>,
    /// Modifier for geometry/layout
    pub modifier: Modifier,
}

impl ArcadeRecordButton {
    #[must_use]
    pub fn new() -> Self {
        let modifier = Modifier::new()
            .size(Val::Px(32.0), Val::Px(32.0))
            .corner_radius(16.0)
            .border(UiRect::all(Val::Px(2.5)))
            .center()
            .margin(UiRect::all(Val::Px(4.0)))
            .bg(arcade_record_bg_color(false));
        Self {
            bind: None,
            modifier,
        }
    }

    #[must_use]
    pub const fn bind(mut self, sig: Entity) -> Self {
        self.bind = Some(sig);
        self
    }
}

impl Default for ArcadeRecordButton {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for ArcadeRecordButton {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[derive(Component, Debug)]
pub struct ArcadeRecordState {
    pub is_recording: bool,
}

/// Component storing the bound `Signal<bool>` entity for an [`ArcadeRecordButton`].
#[derive(Component, Debug, Clone, Copy)]
pub struct ArcadeRecordBindSignal(pub Entity);

impl Widget for ArcadeRecordButton {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node::default(),
            Button,
            ArcadeRecordState {
                is_recording: false,
            },
            next_auto_tab_index(),
            Transform::default(),
            GlobalTransform::default(),
            Interaction::None,
        ));
        if let Some(sig) = self.bind {
            cmd.insert(ArcadeRecordBindSignal(sig));
        }

        let final_modifier = self.modifier.clone();
        final_modifier.apply(&mut cmd);

        let entity = cmd.id();
        let bind_signal = self.bind;

        // Inner circle icon
        cmd.with_children(|inner| {
            let mut inner_cmd = inner.spawn((
                Node::default(),
                Transform::default(),
                GlobalTransform::default(),
            ));
            let inner_mod = Modifier::new()
                .size(Val::Px(12.0), Val::Px(12.0))
                .corner_radius(6.0)
                .bg(Color::from(TactilePalette::ChassisDark));
            inner_mod.apply(&mut inner_cmd);
        });

        // Focus on press
        cmd.observe(
            move |_trigger: On<PointerPress>,
                  focus_manager: Option<ResMut<FocusManager>>,
                  mut commands: Commands| {
                if let Some(mut fm) = focus_manager {
                    set_focus(&mut fm, &mut commands, entity);
                }
            },
        );

        // Click interaction
        cmd.observe(
            move |_trigger: On<PointerClick>,
                  mut q_state: Query<(&mut ArcadeRecordState, Option<&mut BackgroundColor>)>,
                  focus_manager: Option<ResMut<FocusManager>>,
                  mut commands: Commands| {
                if let Some(mut fm) = focus_manager {
                    set_focus(&mut fm, &mut commands, entity);
                }
                if let Ok((mut state, bg_opt)) = q_state.get_mut(entity) {
                    state.is_recording = !state.is_recording;
                    let is_on = state.is_recording;
                    if let Some(mut bg) = bg_opt {
                        let next_bg = arcade_record_bg_color(is_on);
                        if bg.as_ref().0 != next_bg {
                            bg.0 = next_bg;
                        }
                    }
                    if let Some(b) = bind_signal {
                        commands.set_signal(b, is_on);
                    }
                }
            },
        );

        // If bound, observe the signal
        if let Some(sig) = bind_signal {
            vut::signals::SignalCommandsExt::observe_signal_scoped(
                &mut cmd.commands(),
                sig,
                entity,
                move |trigger: bevy::prelude::On<OnChange<bool>>,
                      mut q_btn: Query<(&mut BackgroundColor, &mut ArcadeRecordState)>| {
                    if let Ok((mut bg, mut state)) = q_btn.get_mut(entity) {
                        let is_on = trigger.new_value;
                        if state.as_ref().is_recording != is_on {
                            state.is_recording = is_on;
                        }
                        let next_bg = arcade_record_bg_color(is_on);
                        if bg.as_ref().0 != next_bg {
                            bg.0 = next_bg;
                        }
                    }
                },
            );
        }

        entity
    }
}

const ARCADE_PRESSED_SCALE: f32 = 0.92;
const ARCADE_PRESSED_Y: f32 = 2.0;
const ARCADE_HOVERED_SCALE: f32 = 1.08;
const ARCADE_HOVERED_Y: f32 = -1.0;
const ARCADE_REST_SCALE: f32 = 1.0;
const ARCADE_REST_Y: f32 = 0.0;
const ARCADE_ANIM_RATE: f32 = 15.0;
const ARCADE_ANIM_SNAP_EPSILON: f32 = 1e-4;

type ArcadeAnimQuery<'w, 's> =
    Query<'w, 's, (&'static Interaction, &'static mut Transform), With<ArcadeRecordState>>;

pub fn update_arcade_button_animations(time: Res<Time>, mut query: ArcadeAnimQuery) {
    let raw_dt = time.delta_secs();
    let safe_dt = if raw_dt.is_finite() {
        raw_dt.max(0.0)
    } else {
        0.0
    };
    let alpha = 1.0 - (-ARCADE_ANIM_RATE * safe_dt).exp();

    for (interaction, mut transform) in &mut query {
        let (target_scale, target_y) = match interaction {
            Interaction::Pressed => (ARCADE_PRESSED_SCALE, ARCADE_PRESSED_Y),
            Interaction::Hovered => (ARCADE_HOVERED_SCALE, ARCADE_HOVERED_Y),
            Interaction::None => (ARCADE_REST_SCALE, ARCADE_REST_Y),
        };
        let target_vec = Vec3::splat(target_scale);
        let tf_ref = transform.as_ref();
        let cur_scale = tf_ref.scale;
        let cur_y = tf_ref.translation.y;

        if !cur_scale.is_finite() || !cur_y.is_finite() {
            let tf_mut = transform.as_mut();
            tf_mut.scale = target_vec;
            tf_mut.translation.y = target_y;
            continue;
        }
        if cur_scale == target_vec && cur_y == target_y {
            continue;
        }

        let scale_close = (cur_scale.x - target_scale).abs() <= ARCADE_ANIM_SNAP_EPSILON
            && (cur_scale.y - target_scale).abs() <= ARCADE_ANIM_SNAP_EPSILON
            && (cur_scale.z - target_scale).abs() <= ARCADE_ANIM_SNAP_EPSILON;
        let y_close = (cur_y - target_y).abs() <= ARCADE_ANIM_SNAP_EPSILON;
        if scale_close && y_close {
            let tf_mut = transform.as_mut();
            tf_mut.scale = target_vec;
            tf_mut.translation.y = target_y;
            continue;
        }
        if safe_dt <= 0.0 {
            continue;
        }

        let raw_scale = cur_scale.lerp(target_vec, alpha);
        let next_scale = if (raw_scale.x - target_scale).abs() <= ARCADE_ANIM_SNAP_EPSILON {
            target_vec
        } else {
            raw_scale
        };
        let raw_y = cur_y + (target_y - cur_y) * alpha;
        let next_y = if (raw_y - target_y).abs() <= ARCADE_ANIM_SNAP_EPSILON {
            target_y
        } else {
            raw_y
        };
        if next_scale != cur_scale || next_y != cur_y {
            let tf_mut = transform.as_mut();
            tf_mut.scale = next_scale;
            tf_mut.translation.y = next_y;
        }
    }
}

type ArcadeRecordKbStateQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ArcadeRecordState,
        Option<&'static mut BackgroundColor>,
        Option<&'static ArcadeRecordBindSignal>,
        Option<&'static vut::persistence::StateKey>,
    ),
>;

/// System parameters for keyboard activation of [`ArcadeRecordButton`] widgets.
#[derive(SystemParam)]
pub struct ArcadeRecordKbParams<'w, 's> {
    states: ArcadeRecordKbStateQuery<'w, 's>,
}

impl core::fmt::Debug for ArcadeRecordKbParams<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ArcadeRecordKbParams")
            .finish_non_exhaustive()
    }
}

impl ArcadeRecordKbParams<'_, '_> {
    /// Toggles `focused` if it is an [`ArcadeRecordButton`], syncing color, signal, and
    /// persistence.
    pub(crate) fn activate_focused(&mut self, focused: Entity, commands: &mut Commands) -> bool {
        let Ok((mut state, bg_opt, bind_sig, state_key)) = self.states.get_mut(focused) else {
            return false;
        };
        let next_rec = !state.as_ref().is_recording;
        state.is_recording = next_rec;
        if let Some(mut bg) = bg_opt {
            let next_bg = arcade_record_bg_color(next_rec);
            if bg.as_ref().0 != next_bg {
                bg.0 = next_bg;
            }
        }
        if let Some(sig) = bind_sig {
            commands.set_signal(sig.0, next_rec);
        }
        if let Some(key) = state_key {
            commands.trigger(vut::persistence::SaveStateKey {
                key: key.0.clone(),
                value: vut::persistence::SerializedValue::Bool(next_rec),
            });
        }
        true
    }
}
