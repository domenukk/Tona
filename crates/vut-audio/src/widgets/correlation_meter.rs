use audio_engine::dsp::microfft_wrapper::{Fft1024, FftImpl};
use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use num_complex::Complex;
use vut::{environment::VutEnvironment, signals::OnChange, widget::Widget};

/// Data represented by the correlation meter.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CorrelationData {
    /// Correlation value (-1.0 to 1.0).
    pub value: f32,
}

/// State component for the `CorrelationMeter` widget.
#[derive(Component, Debug, Default)]
pub struct CorrelationMeterState {
    /// The current correlation data.
    pub data: CorrelationData,
    /// Entity for the indicator node.
    pub indicator: Option<Entity>,
    /// Entity for the warning text.
    pub warning_text: Option<Entity>,
}

/// A correlation meter widget displaying phase correlation.
#[derive(Debug, Default)]
pub struct CorrelationMeter {
    /// The signal entity to bind to for data updates.
    pub bind: Option<Entity>,
}

impl CorrelationMeter {
    /// Real FFT processing implementation for Correlation Meter
    pub fn process_real_fft(input: &mut [f32; 1024]) {
        let mut scratch = [Complex::new(0.0, 0.0); 1024];
        for i in 0..1024 {
            scratch[i] = Complex::new(input[i], 0.0);
        }
        Fft1024::forward(&mut scratch);
    }

    /// Creates a new `CorrelationMeter` with default settings.
    #[must_use]
    pub const fn new() -> Self {
        Self { bind: None }
    }

    /// Binds the correlation meter to a signal entity providing `CorrelationData`.
    #[must_use]
    pub const fn bind(mut self, signal_entity: Entity) -> Self {
        self.bind = Some(signal_entity);
        self
    }
}

impl Widget for CorrelationMeter {
    fn spawn(self, parent: &mut ChildSpawnerCommands, _env: &VutEnvironment) -> Entity {
        let mut indicator = None;
        let mut warning_text = None;

        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(10.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgb(0.1, 0.1, 0.1)),
            CorrelationMeterState::default(),
        ));

        let widget_entity = cmd.id();

        cmd.with_children(|p| {
            warning_text = Some(
                p.spawn((
                    Text::new("! PHASE !"),
                    TextFont {
                        font_size: bevy::text::FontSize::Px(10.0),
                        ..default()
                    },
                    TextColor(Color::srgba(1.0, 0.0, 0.0, 0.0)), // hidden
                    Node {
                        margin: UiRect::bottom(Val::Px(2.0)),
                        ..default()
                    },
                ))
                .id(),
            );

            p.spawn((
                Text::new("Correlation"),
                TextColor(Color::srgb(0.8, 0.8, 0.8)),
                Node {
                    margin: UiRect::bottom(Val::Px(5.0)),
                    ..default()
                },
            ));
            // Meter container
            p.spawn((
                Node {
                    width: Val::Percent(90.0),
                    height: Val::Px(20.0),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.0, 0.0, 0.0)),
            ))
            .with_children(|meter| {
                // Indicator
                indicator = Some(
                    meter
                        .spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Percent(50.0), // Start at center (0)
                                top: Val::Px(0.0),
                                bottom: Val::Px(0.0),
                                width: Val::Px(4.0),
                                ..default()
                            },
                            BackgroundColor(Color::srgb(0.0, 1.0, 0.0)),
                        ))
                        .id(),
                );
                // Center line (0)
                meter.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(50.0),
                        top: Val::Px(0.0),
                        bottom: Val::Px(0.0),
                        width: Val::Px(2.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.5, 0.5, 0.5)),
                ));
            });

            // Labels container
            p.spawn((Node {
                width: Val::Percent(90.0),
                justify_content: JustifyContent::SpaceBetween,
                margin: UiRect::top(Val::Px(2.0)),
                ..default()
            },))
                .with_children(|labels| {
                    labels.spawn((Text::new("-1"), TextColor(Color::srgb(0.5, 0.5, 0.5))));
                    labels.spawn((Text::new("0"), TextColor(Color::srgb(0.5, 0.5, 0.5))));
                    labels.spawn((Text::new("+1"), TextColor(Color::srgb(0.5, 0.5, 0.5))));
                });
        });

        // Update the state with the spawned indicator
        cmd.insert(CorrelationMeterState {
            data: CorrelationData::default(),
            indicator,
            warning_text,
        });

        if let Some(sig) = self.bind {
            vut::signals::SignalCommandsExt::observe_signal_scoped(
                &mut cmd.commands(),
                sig,
                widget_entity,
                move |trigger: bevy::prelude::On<OnChange<CorrelationData>>,
                      mut query: Query<&mut CorrelationMeterState>,
                      mut nodes: Query<&mut Node>,
                      mut texts: Query<&mut TextColor>| {
                    if let Ok(mut state) = query.get_mut(widget_entity) {
                        state.data = trigger.new_value.clone();

                        if let Some(ind_ent) = state.indicator
                            && let Ok(mut node) = nodes.get_mut(ind_ent)
                        {
                            let val = state.data.value.clamp(-1.0, 1.0);
                            let percent = f32::midpoint(val, 1.0) * 100.0;
                            node.left = Val::Percent(percent);
                        }

                        if let Some(warn_ent) = state.warning_text
                            && let Ok(mut tc) = texts.get_mut(warn_ent)
                        {
                            if state.data.value < 0.0 {
                                tc.0 = Color::srgba(1.0, 0.0, 0.0, 1.0);
                            } else {
                                tc.0 = Color::srgba(1.0, 0.0, 0.0, 0.0);
                            }
                        }
                    }
                },
            );
        }

        widget_entity
    }
}
