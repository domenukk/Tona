use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    environment::VutEnvironment,
    signals::OnChange,
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
};

/// Data represented by the advanced meter.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MeterData {
    /// Peak level for the left channel.
    pub l_peak: f32,
    /// Peak level for the right channel.
    pub r_peak: f32,
    /// True peak level for the left channel.
    pub l_true_peak: f32,
    /// True peak level for the right channel.
    pub r_true_peak: f32,
    /// RMS level for the left channel.
    pub l_rms: f32,
    /// RMS level for the right channel.
    pub r_rms: f32,
    /// Momentary LUFS value.
    pub lufs_momentary: f32,
    /// Short-term LUFS value.
    pub lufs_short_term: f32,
    /// Integrated LUFS value.
    pub lufs_integrated: f32,
}

/// State component for the `AdvancedMeter` widget.
#[derive(Component, Debug, Default)]
pub struct AdvancedMeterState {
    /// The current meter data.
    pub data: MeterData,
    /// Left peak hold normalized value (0.0..1.0).
    pub l_peak_hold: f32,
    /// Left peak hold timer remaining in seconds.
    pub l_peak_hold_timer: f32,
    /// Right peak hold normalized value (0.0..1.0).
    pub r_peak_hold: f32,
    /// Right peak hold timer remaining in seconds.
    pub r_peak_hold_timer: f32,
    /// Clip indicator latched state.
    pub clip_latched: bool,
    /// Entity for the left peak fill node.
    pub l_peak_fill: Option<Entity>,
    /// Entity for the left RMS fill node.
    pub l_rms_fill: Option<Entity>,
    /// Entity for the right peak fill node.
    pub r_peak_fill: Option<Entity>,
    /// Entity for the right RMS fill node.
    pub r_rms_fill: Option<Entity>,
    /// Entity for the text display node.
    pub text_node: Option<Entity>,
    /// Entity for the True Peak warning indicator.
    pub warning_node: Option<Entity>,
}

/// Converts linear amplitude to a normalized dB scale between 0.0 and 1.0.
///
/// Logarithmic mapping: dB = 20.0 * log10(val), mapped linearly from `min_db..max_db` to 0.0..1.0.
#[must_use]
pub fn linear_to_db_normalized(val: f32, min_db: f32, max_db: f32) -> f32 {
    if val <= 1e-5 {
        0.0
    } else {
        let db = 20.0 * val.log10();
        ((db - min_db) / (max_db - min_db)).clamp(0.0, 1.0)
    }
}

/// Updates peak hold level with a 1.5s hold time followed by continuous decay.
pub fn update_peak_hold(current_norm: f32, peak_hold: &mut f32, timer: &mut f32, dt: f32) {
    if current_norm >= *peak_hold {
        *peak_hold = current_norm;
        *timer = 1.5; // 1.5 second peak hold
    } else if *timer > 0.0 {
        *timer = (*timer - dt).max(0.0);
    } else {
        // Continuous decay rate (0.5 units per second)
        let decay_rate = 0.5;
        *peak_hold = (*peak_hold - decay_rate * dt).max(current_norm);
    }
}

/// An advanced meter widget displaying peak, RMS, and LUFS.
#[derive(Debug)]
pub struct AdvancedMeter {
    /// The signal entity to bind to for data updates.
    pub bind: Option<Entity>,
    /// Style modifier for the widget.
    pub modifier: Modifier,
}

impl AdvancedMeter {
    /// Creates a new `AdvancedMeter` with default settings.
    #[must_use]
    pub fn new() -> Self {
        Self {
            bind: None,
            modifier: Modifier::new()
                .size(Val::Px(40.0), Val::Percent(100.0)) // widened for more text
                .border(UiRect::all(Val::Px(1.0)))
                .column()
                .align_center(),
        }
    }

    /// Binds the meter to a signal entity providing `MeterData`.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }
}

impl Default for AdvancedMeter {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for AdvancedMeter {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for AdvancedMeter {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
            AdvancedMeterState::default(),
        ));

        self.modifier.apply(&mut cmd);

        let theme = ThemeTokens::default();
        cmd.insert((
            ThemedColor::BackgroundSurfaceDim,
            BackgroundColor(theme.surface_dim),
        ));
        cmd.insert((ThemedColor::BorderOutline, BorderColor::all(theme.outline)));

        let mut l_peak_fill = None;
        let mut l_rms_fill = None;
        let mut r_peak_fill = None;
        let mut r_rms_fill = None;
        let mut text_node = None;
        let mut warning_node = None;

        cmd.with_children(|meter| {
            // Top warning indicator (!)
            warning_node = Some(
                meter
                    .spawn((
                        Text::new("!"),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(14.0),
                            ..default()
                        },
                        TextColor(Color::srgba(1.0, 0.0, 0.0, 0.0)), // hidden by default
                        Node {
                            margin: UiRect::bottom(Val::Px(2.0)),
                            ..default()
                        },
                        Transform::default(),
                        GlobalTransform::default(),
                    ))
                    .id(),
            );

            // Meter bars container
            meter
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(60.0), // reduced to leave room for text
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceEvenly,
                        padding: UiRect::top(Val::Px(2.0)).with_bottom(Val::Px(2.0)),
                        ..default()
                    },
                    Transform::default(),
                    GlobalTransform::default(),
                ))
                .with_children(|bars| {
                    // Left Channel Track
                    bars.spawn((
                        Node {
                            width: Val::Px(8.0),
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Column,
                            justify_content: JustifyContent::FlexEnd,
                            ..default()
                        },
                        Transform::default(),
                        GlobalTransform::default(),
                        BackgroundColor::from(Color::BLACK),
                    ))
                    .with_children(|track| {
                        // Left Peak
                        l_peak_fill = Some(
                            track
                                .spawn((
                                    Node {
                                        width: Val::Percent(100.0),
                                        height: Val::Percent(0.0),
                                        position_type: PositionType::Absolute,
                                        bottom: Val::Px(0.0),
                                        ..default()
                                    },
                                    BackgroundColor::from(theme.secondary),
                                    ThemedColor::BackgroundSecondary,
                                    Transform::default(),
                                    GlobalTransform::default(),
                                ))
                                .id(),
                        );
                        // Left RMS
                        l_rms_fill = Some(
                            track
                                .spawn((
                                    Node {
                                        width: Val::Percent(100.0),
                                        height: Val::Percent(0.0),
                                        position_type: PositionType::Absolute,
                                        bottom: Val::Px(0.0),
                                        ..default()
                                    },
                                    BackgroundColor::from(theme.tertiary),
                                    ThemedColor::BackgroundTertiary,
                                    Transform::default(),
                                    GlobalTransform::default(),
                                ))
                                .id(),
                        );
                    });

                    // Right Channel Track
                    bars.spawn((
                        Node {
                            width: Val::Px(8.0),
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Column,
                            justify_content: JustifyContent::FlexEnd,
                            ..default()
                        },
                        Transform::default(),
                        GlobalTransform::default(),
                        BackgroundColor::from(Color::BLACK),
                    ))
                    .with_children(|track| {
                        // Right Peak
                        r_peak_fill = Some(
                            track
                                .spawn((
                                    Node {
                                        width: Val::Percent(100.0),
                                        height: Val::Percent(0.0),
                                        position_type: PositionType::Absolute,
                                        bottom: Val::Px(0.0),
                                        ..default()
                                    },
                                    BackgroundColor::from(theme.secondary),
                                    ThemedColor::BackgroundSecondary,
                                    Transform::default(),
                                    GlobalTransform::default(),
                                ))
                                .id(),
                        );
                        // Right RMS
                        r_rms_fill = Some(
                            track
                                .spawn((
                                    Node {
                                        width: Val::Percent(100.0),
                                        height: Val::Percent(0.0),
                                        position_type: PositionType::Absolute,
                                        bottom: Val::Px(0.0),
                                        ..default()
                                    },
                                    BackgroundColor::from(theme.tertiary),
                                    ThemedColor::BackgroundTertiary,
                                    Transform::default(),
                                    GlobalTransform::default(),
                                ))
                                .id(),
                        );
                    });
                });

            // LUFS Text Below
            text_node = Some(
                meter
                    .spawn((
                        Text::new("M: -inf\nS: -inf\nI: -inf"),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(9.0),
                            ..default()
                        },
                        TextColor(theme.on_surface),
                        ThemedColor::TextOnSurface,
                        Node {
                            margin: UiRect::top(Val::Px(4.0)),
                            ..default()
                        },
                        Transform::default(),
                        GlobalTransform::default(),
                    ))
                    .id(),
            );
        });

        cmd.insert(AdvancedMeterState {
            data: MeterData::default(),
            l_peak_hold: 0.0,
            l_peak_hold_timer: 0.0,
            r_peak_hold: 0.0,
            r_peak_hold_timer: 0.0,
            clip_latched: false,
            l_peak_fill,
            l_rms_fill,
            r_peak_fill,
            r_rms_fill,
            text_node,
            warning_node,
        });

        let widget_entity = cmd.id();

        if let Some(sig) = self.bind {
            vut::signals::SignalCommandsExt::observe_signal_scoped(
                &mut cmd.commands(),
                sig,
                widget_entity,
                move |trigger: bevy::prelude::On<OnChange<MeterData>>,
                      mut query: Query<&mut AdvancedMeterState>,
                      mut nodes: Query<&mut Node>,
                      mut texts: Query<&mut Text>,
                      mut text_colors: Query<&mut TextColor>| {
                    if let Ok(mut state) = query.get_mut(widget_entity) {
                        state.data = trigger.new_value.clone();

                        let l_peak_norm = linear_to_db_normalized(state.data.l_peak, -60.0, 0.0);
                        let r_peak_norm = linear_to_db_normalized(state.data.r_peak, -60.0, 0.0);
                        let l_rms_norm = linear_to_db_normalized(state.data.l_rms, -60.0, 0.0);
                        let r_rms_norm = linear_to_db_normalized(state.data.r_rms, -60.0, 0.0);

                        let dt = 0.016; // approx step frame time
                        let l_peak_val = {
                            let AdvancedMeterState {
                                ref mut l_peak_hold,
                                ref mut l_peak_hold_timer,
                                ..
                            } = *state;
                            update_peak_hold(l_peak_norm, l_peak_hold, l_peak_hold_timer, dt);
                            *l_peak_hold
                        };

                        let r_peak_val = {
                            let AdvancedMeterState {
                                ref mut r_peak_hold,
                                ref mut r_peak_hold_timer,
                                ..
                            } = *state;
                            update_peak_hold(r_peak_norm, r_peak_hold, r_peak_hold_timer, dt);
                            *r_peak_hold
                        };

                        if state.data.l_true_peak > 0.0
                            || state.data.r_true_peak > 0.0
                            || state.data.l_peak >= 1.0
                            || state.data.r_peak >= 1.0
                        {
                            state.clip_latched = true;
                        }

                        if let Some(fill_ent) = state.l_peak_fill
                            && let Ok(mut node) = nodes.get_mut(fill_ent)
                        {
                            node.height = Val::Percent(l_peak_val * 100.0);
                        }

                        if let Some(fill_ent) = state.l_rms_fill
                            && let Ok(mut node) = nodes.get_mut(fill_ent)
                        {
                            node.height = Val::Percent(l_rms_norm * 100.0);
                        }

                        if let Some(fill_ent) = state.r_peak_fill
                            && let Ok(mut node) = nodes.get_mut(fill_ent)
                        {
                            node.height = Val::Percent(r_peak_val * 100.0);
                        }

                        if let Some(fill_ent) = state.r_rms_fill
                            && let Ok(mut node) = nodes.get_mut(fill_ent)
                        {
                            node.height = Val::Percent(r_rms_norm * 100.0);
                        }

                        if let Some(text_ent) = state.text_node
                            && let Ok(mut text) = texts.get_mut(text_ent)
                        {
                            text.0 = format!(
                                "M: {:.1}\nS: {:.1}\nI: {:.1}",
                                state.data.lufs_momentary,
                                state.data.lufs_short_term,
                                state.data.lufs_integrated
                            );
                        }

                        // Update True Peak / Clip Warning with Latching
                        if let Some(warn_ent) = state.warning_node
                            && let Ok(mut tc) = text_colors.get_mut(warn_ent)
                        {
                            if state.clip_latched {
                                tc.0 = Color::srgba(1.0, 0.0, 0.0, 1.0); // Latched Red
                            } else {
                                tc.0 = Color::srgba(1.0, 0.0, 0.0, 0.0); // Hidden
                            }
                        }
                    }
                },
            );
            cmd.commands().queue(move |world: &mut World| {
                if let Some(signal) = world.get::<vut::signals::Signal<MeterData>>(sig) {
                    let initial = signal.value.clone();
                    world.trigger(OnChange {
                        target: sig,
                        new_value: initial,
                    });
                }
            });
        }

        widget_entity
    }
}
