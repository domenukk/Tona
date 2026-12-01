use audio_engine::track::Track;
use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    environment::VutEnvironment,
    signals::{OnChange, SignalCommandsExt},
    style::{HasModifier, Modifier},
    theme::{ThemeTokens, ThemedColor},
    widget::Widget,
    widgets::{encoder::Encoder, fader::Fader, machined_button::MachinedButton},
};

use crate::widgets::{advanced_meter::AdvancedMeter, correlation_meter::CorrelationMeter};

/// State component for the `ChannelStrip` widget.
#[derive(Component, Debug)]
pub struct ChannelStripState;

/// A channel strip widget combining fader, meter, pan, and toggle switches.
#[derive(Debug)]
pub struct ChannelStrip {
    /// The label displayed at the top of the strip.
    pub label: String,
    /// Style modifier for the widget.
    pub modifier: Modifier,
    /// Signal entity for fader volume.
    pub fader_bind: Option<Entity>,
    /// Signal entity for pan value.
    pub pan_bind: Option<Entity>,
    /// Signal entity for mute state.
    pub mute_bind: Option<Entity>,
    /// Signal entity for solo state.
    pub solo_bind: Option<Entity>,
    /// Signal entity for arm (record) state.
    pub arm_bind: Option<Entity>,
    /// Signal entity for freeze state.
    pub freeze_bind: Option<Entity>,
    /// Signal entity for meter data.
    pub meter_bind: Option<Entity>,
    /// Signal entity for track data (alternatively binds vol/pan/mute/solo).
    pub track_bind: Option<Entity>,
    /// Prefix for state persistence keys.
    pub state_key_prefix: Option<String>,
    /// Signal entities for sends.
    pub send_binds: Vec<Entity>,
    /// Signal entity for correlation meter data (usually only on master).
    pub correlation_bind: Option<Entity>,
    /// Insert plugin labels.
    pub inserts: Vec<String>,
    /// Target group/bus label.
    pub group_target: Option<String>,
}

impl ChannelStrip {
    /// Creates a new `ChannelStrip` with the given label.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            modifier: Modifier::new()
                .size(Val::Px(110.0), Val::Px(450.0))
                .border(UiRect::all(Val::Px(1.0)))
                .column()
                .align_center()
                .padding(UiRect::all(Val::Px(4.0))),
            fader_bind: None,
            pan_bind: None,
            mute_bind: None,
            solo_bind: None,
            arm_bind: None,
            freeze_bind: None,
            meter_bind: None,
            track_bind: None,
            state_key_prefix: None,
            send_binds: Vec::new(),
            correlation_bind: None,
            inserts: Vec::new(),
            group_target: None,
        }
    }

    /// Sets the state key prefix for persistence.
    #[must_use]
    pub fn state_key_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.state_key_prefix = Some(prefix.into());
        self
    }

    /// Sets the inserts list.
    #[must_use]
    pub fn inserts(mut self, inserts: Vec<String>) -> Self {
        self.inserts = inserts;
        self
    }

    /// Sets the group/bus target.
    #[must_use]
    pub fn group_target(mut self, target: impl Into<String>) -> Self {
        self.group_target = Some(target.into());
        self
    }

    /// Binds the sends to signals.
    #[must_use]
    pub fn send_binds(mut self, binds: Vec<Entity>) -> Self {
        self.send_binds = binds;
        self
    }

    /// Binds the fader to a signal.
    #[must_use]
    pub const fn fader_bind(mut self, sig: Entity) -> Self {
        self.fader_bind = Some(sig);
        self
    }

    /// Binds the pan encoder to a signal.
    #[must_use]
    pub const fn pan_bind(mut self, sig: Entity) -> Self {
        self.pan_bind = Some(sig);
        self
    }

    /// Binds the mute switch to a signal.
    #[must_use]
    pub const fn mute_bind(mut self, sig: Entity) -> Self {
        self.mute_bind = Some(sig);
        self
    }

    /// Binds the solo switch to a signal.
    #[must_use]
    pub const fn solo_bind(mut self, sig: Entity) -> Self {
        self.solo_bind = Some(sig);
        self
    }

    /// Binds the arm switch to a signal.
    #[must_use]
    pub const fn arm_bind(mut self, sig: Entity) -> Self {
        self.arm_bind = Some(sig);
        self
    }

    /// Binds the freeze switch to a signal.
    #[must_use]
    pub const fn freeze_bind(mut self, sig: Entity) -> Self {
        self.freeze_bind = Some(sig);
        self
    }

    /// Binds the meter to a signal.
    #[must_use]
    pub const fn meter_bind(mut self, sig: Entity) -> Self {
        self.meter_bind = Some(sig);
        self
    }

    /// Binds the strip to a track signal.
    #[must_use]
    pub const fn bind_track(mut self, sig: Entity) -> Self {
        self.track_bind = Some(sig);
        self
    }

    /// Binds the correlation meter to a signal.
    #[must_use]
    pub const fn correlation_bind(mut self, sig: Entity) -> Self {
        self.correlation_bind = Some(sig);
        self
    }

    fn spawn_fader_meter(&self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) {
        let mut fader = Fader::new("Vol").min(-60.0).max(12.0);
        if let Some(sig) = self.fader_bind {
            fader = fader.bind(sig);
        }
        if let Some(prefix) = &self.state_key_prefix {
            fader = fader.state_key(format!("{prefix}_vol"));
        }
        fader.spawn(parent, env);

        let mut meter = AdvancedMeter::new();
        if let Some(sig) = self.meter_bind {
            meter = meter.bind(sig);
        }
        meter.spawn(parent, env);
    }

    fn spawn_mute_solo(&self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) {
        let mut mute = MachinedButton::new("M");
        if let Some(sig) = self.mute_bind {
            mute = mute.bind(sig);
        }
        if let Some(prefix) = &self.state_key_prefix {
            mute = mute.state_key(format!("{prefix}_mute"));
        }
        mute.spawn(parent, env);

        let mut solo = MachinedButton::new("S");
        if let Some(sig) = self.solo_bind {
            solo = solo.bind(sig);
        }
        if let Some(prefix) = &self.state_key_prefix {
            solo = solo.state_key(format!("{prefix}_solo"));
        }
        solo.spawn(parent, env);

        let mut arm = MachinedButton::new("R");
        if let Some(sig) = self.arm_bind {
            arm = arm.bind(sig);
        }
        if let Some(prefix) = &self.state_key_prefix {
            arm = arm.state_key(format!("{prefix}_arm"));
        }
        arm.spawn(parent, env);

        let mut freeze = MachinedButton::new("*");
        if let Some(sig) = self.freeze_bind {
            freeze = freeze.bind(sig);
        }
        if let Some(prefix) = &self.state_key_prefix {
            freeze = freeze.state_key(format!("{prefix}_freeze"));
        }
        freeze.spawn(parent, env);
    }

    fn spawn_routing(&self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) {
        use crate::widgets::{send_routing_ui::SendRoutingUi, track_grouping::TrackGrouping};

        // FX Slots (Inserts)
        parent
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    margin: UiRect::bottom(Val::Px(4.0)),
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
                Visibility::default(),
                InheritedVisibility::default(),
                ViewVisibility::default(),
            ))
            .with_children(|slots| {
                if self.inserts.is_empty() {
                    slots.spawn((
                        Text::new("Empty Slots"),
                        TextFont {
                            font_size: bevy::text::FontSize::Px(10.0),
                            ..default()
                        },
                        TextColor(Color::srgba(0.5, 0.5, 0.5, 1.0)),
                    ));
                } else {
                    for insert in &self.inserts {
                        slots
                            .spawn((
                                Node {
                                    padding: UiRect::all(Val::Px(2.0)),
                                    margin: UiRect::bottom(Val::Px(2.0)),
                                    border: UiRect::all(Val::Px(1.0)),
                                    ..default()
                                },
                                BorderColor::all(Color::srgba(0.4, 0.4, 0.4, 1.0)),
                                BackgroundColor(Color::srgba(0.1, 0.1, 0.1, 1.0)),
                            ))
                            .with_children(|bg| {
                                bg.spawn((
                                    Text::new(insert.clone()),
                                    TextFont {
                                        font_size: bevy::text::FontSize::Px(10.0),
                                        ..default()
                                    },
                                    TextColor(Color::srgba(0.8, 0.8, 0.8, 1.0)),
                                ));
                            });
                    }
                }
            });

        // Sends UI
        let num_sends = if self.send_binds.is_empty() {
            2
        } else {
            self.send_binds.len()
        };
        let mut sends = SendRoutingUi::new(num_sends).binds(self.send_binds.clone());
        if let Some(prefix) = &self.state_key_prefix {
            sends = sends.state_key_prefix(prefix);
        }
        sends.spawn(parent, env);

        // Track Grouping / Output UI
        TrackGrouping::new(self.group_target.as_deref().unwrap_or("Master")).spawn(parent, env);

        // Correlation Meter
        if let Some(sig) = self.correlation_bind {
            let meter = CorrelationMeter::new().bind(sig);
            meter.spawn(parent, env);
        }
    }
}

// Default implementation requires no label
impl Default for ChannelStrip {
    fn default() -> Self {
        Self::new("Track")
    }
}

impl HasModifier for ChannelStrip {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl Widget for ChannelStrip {
    fn spawn(mut self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let theme = ThemeTokens::default();
        let mut cmd = parent.spawn((
            Node::default(),
            Transform::default(),
            GlobalTransform::default(),
            ChannelStripState,
            BackgroundColor(theme.surface_container),
            ThemedColor::BackgroundSurfaceContainer,
            BorderColor::all(theme.outline),
        ));

        self.modifier.apply(&mut cmd);
        let strip_entity = cmd.id();

        // Build the layout internally
        cmd.with_children(|strip| {
            let pending_track_bind = if let Some(track_sig) = self.track_bind {
                let vol_sig = strip.spawn(vut::signals::Signal::new(0.0f32)).id();
                let pan_sig = strip.spawn(vut::signals::Signal::new(0.0f32)).id();
                let mute_sig = strip.spawn(vut::signals::Signal::new(false)).id();
                let solo_sig = strip.spawn(vut::signals::Signal::new(false)).id();

                self.fader_bind = Some(vol_sig);
                self.pan_bind = Some(pan_sig);
                self.mute_bind = Some(mute_sig);
                self.solo_bind = Some(solo_sig);
                Some((track_sig, vol_sig, pan_sig, mute_sig, solo_sig))
            } else {
                None
            };

            // Label
            strip.spawn((
                Text::new(self.label.clone()),
                TextFont {
                    font_size: bevy::text::FontSize::Px(12.0),
                    ..default()
                },
                TextColor(ThemeTokens::default().on_surface),
                ThemedColor::TextOnSurface,
                Node {
                    margin: UiRect::bottom(Val::Px(4.0)),
                    ..default()
                },
                Transform::default(),
                GlobalTransform::default(),
            ));

            // Pan Knob
            let mut pan = Encoder::new("Pan").min(-1.0).max(1.0);
            if let Some(sig) = self.pan_bind {
                pan = pan.bind(sig);
            }
            if let Some(prefix) = &self.state_key_prefix {
                pan = pan.state_key(format!("{prefix}_pan"));
            }
            pan.spawn(strip, env);

            // Fader + Meter Horizontal Layout
            strip
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        margin: UiRect::top(Val::Px(8.0)).with_bottom(Val::Px(8.0)),
                        ..default()
                    },
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .with_children(|fm_box| {
                    self.spawn_fader_meter(fm_box, env);
                });

            // Mute / Solo container
            strip
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::SpaceEvenly,
                        width: Val::Percent(100.0),
                        ..default()
                    },
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .with_children(|btn_box| {
                    self.spawn_mute_solo(btn_box, env);
                });

            // FX Routing / Output Layout
            strip
                .spawn((
                    Node {
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Stretch,
                        width: Val::Percent(100.0),
                        margin: UiRect::top(Val::Px(4.0)),
                        ..default()
                    },
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::default(),
                    InheritedVisibility::default(),
                    ViewVisibility::default(),
                ))
                .with_children(|fx_box| {
                    self.spawn_routing(fx_box, env);
                });

            if let Some((track_sig, vol_sig, pan_sig, mute_sig, solo_sig)) = pending_track_bind {
                strip.commands().queue(move |world: &mut World| {
                    let initial = world
                        .get::<vut::signals::Signal<Track>>(track_sig)
                        .map(|s| (s.value.volume, s.value.pan, s.value.mute, s.value.solo));
                    if let Some((volume, pan, mute, solo)) = initial {
                        let mut cmds = world.commands();
                        cmds.set_signal(vol_sig, volume);
                        cmds.set_signal(pan_sig, pan);
                        cmds.set_signal(mute_sig, mute);
                        cmds.set_signal(solo_sig, solo);
                    }
                });
                vut::signals::SignalCommandsExt::observe_signal_scoped(
                    &mut strip.commands(),
                    track_sig,
                    strip_entity,
                    move |trigger: bevy::prelude::On<OnChange<Track>>, mut commands: Commands| {
                        let track = &trigger.new_value;
                        commands.set_signal(vol_sig, track.volume);
                        commands.set_signal(pan_sig, track.pan);
                        commands.set_signal(mute_sig, track.mute);
                        commands.set_signal(solo_sig, track.solo);
                    },
                );
            }
        });

        strip_entity
    }
}
