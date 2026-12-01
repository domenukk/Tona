use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    environment::VutEnvironment,
    signals::OnChange,
    style::{HasModifier, Modifier},
    theme::TactilePalette,
    widget::Widget,
    widgets::{
        machined_button::MachinedButton,
        tooltip_host::{TooltipHost, TooltipPosition},
    },
};

use crate::widgets::arcade_record_button::ArcadeRecordButton;

const TRANSPORT_BAR_WIDTH_PX: f32 = 520.0;
const TRANSPORT_BAR_HEIGHT_PX: f32 = 40.0;
const TRANSPORT_BAR_PADDING_PX: f32 = 4.0;
const POSITION_READOUT_WIDTH_PX: f32 = 84.0;
const BPM_READOUT_WIDTH_PX: f32 = 56.0;
const READOUT_FONT_PX: f32 = 14.0;
const DEFAULT_POSITION_TEXT: &str = "001.01.00";
const DEFAULT_BPM_TEXT: &str = "120.0";
const METRONOME_LED_SIZE_PX: f32 = 10.0;
const METRONOME_LED_RADIUS_PX: f32 = 5.0;
const METRONOME_LED_OFF_COLOR: Color = Color::srgba(0.1, 0.1, 0.1, 1.0);

/// State component for the `TransportBar` widget.
#[derive(Component, Debug)]
pub struct TransportBarState;

/// Marker component for the metronome light in the transport bar.
#[derive(Component, Debug)]
pub struct MetronomeLight;

/// A widget that provides transport controls (Play, Pause, Stop, Record).
#[derive(Debug)]
pub struct TransportBar {
    /// Modifier for styling the widget.
    pub modifier: Modifier,
    /// Optional signal binding for the Play button.
    pub play_bind: Option<Entity>,
    /// Optional signal binding for the Pause button.
    pub pause_bind: Option<Entity>,
    /// Optional signal binding for the Stop button.
    pub stop_bind: Option<Entity>,
    /// Optional signal binding for the Record button.
    pub record_bind: Option<Entity>,
    /// Optional signal binding for the Automation Drawer toggle.
    pub drawer_bind: Option<Entity>,
    /// Optional signal binding for the Position readout.
    pub position_bind: Option<Entity>,
    /// Optional signal binding for the BPM display.
    pub bpm_bind: Option<Entity>,
    /// Optional signal binding for the Metronome toggle.
    pub metronome_bind: Option<Entity>,
    /// Optional signal binding for the Loop toggle.
    pub loop_bind: Option<Entity>,
}

impl TransportBar {
    /// Creates a new `TransportBar` with default styling.
    #[must_use]
    pub fn new() -> Self {
        let modifier = Modifier::new()
            .size(
                Val::Px(TRANSPORT_BAR_WIDTH_PX),
                Val::Px(TRANSPORT_BAR_HEIGHT_PX),
            )
            .row()
            .bg_theme(TactilePalette::InsetGrey)
            .padding(UiRect::all(Val::Px(TRANSPORT_BAR_PADDING_PX)))
            .justify_evenly()
            .align_center()
            .no_wrap();

        Self {
            modifier,
            play_bind: None,
            pause_bind: None,
            stop_bind: None,
            record_bind: None,
            drawer_bind: None,
            position_bind: None,
            bpm_bind: None,
            metronome_bind: None,
            loop_bind: None,
        }
    }

    /// Binds the Play button to a signal.
    #[must_use]
    pub const fn play_bind(mut self, sig: Entity) -> Self {
        self.play_bind = Some(sig);
        self
    }

    /// Binds the Pause button to a signal.
    #[must_use]
    pub const fn pause_bind(mut self, sig: Entity) -> Self {
        self.pause_bind = Some(sig);
        self
    }

    /// Binds the Stop button to a signal.
    #[must_use]
    pub const fn stop_bind(mut self, sig: Entity) -> Self {
        self.stop_bind = Some(sig);
        self
    }

    /// Binds the Record button to a signal.
    #[must_use]
    pub const fn record_bind(mut self, sig: Entity) -> Self {
        self.record_bind = Some(sig);
        self
    }

    /// Binds the Automation Drawer toggle button to a signal.
    #[must_use]
    pub const fn drawer_bind(mut self, sig: Entity) -> Self {
        self.drawer_bind = Some(sig);
        self
    }

    /// Binds the Position readout to a signal.
    #[must_use]
    pub const fn position_bind(mut self, sig: Entity) -> Self {
        self.position_bind = Some(sig);
        self
    }

    /// Binds the BPM display to a signal.
    #[must_use]
    pub const fn bpm_bind(mut self, sig: Entity) -> Self {
        self.bpm_bind = Some(sig);
        self
    }

    /// Binds the Metronome toggle to a signal.
    #[must_use]
    pub const fn metronome_bind(mut self, sig: Entity) -> Self {
        self.metronome_bind = Some(sig);
        self
    }

    /// Binds the Loop toggle to a signal.
    #[must_use]
    pub const fn loop_bind(mut self, sig: Entity) -> Self {
        self.loop_bind = Some(sig);
        self
    }
}

impl Default for TransportBar {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for TransportBar {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Spawns a fixed-width, non-wrapping digital readout cell bound to a `Signal<String>` so changing
/// beat counters or BPM digits never shifts sibling transport buttons.
fn spawn_fixed_readout(
    bar: &mut ChildSpawnerCommands,
    sig: Entity,
    initial_text: &str,
    fixed_width_px: f32,
) {
    let text_entity = bar
        .spawn((
            Node {
                width: Val::Px(fixed_width_px),
                min_width: Val::Px(fixed_width_px),
                max_width: Val::Px(fixed_width_px),
                flex_shrink: 0.0,
                overflow: Overflow::clip_x(),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            Text::new(initial_text),
            TextFont {
                font_size: bevy::text::FontSize::Px(READOUT_FONT_PX),
                ..default()
            },
            TextLayout::new(Justify::Center, LineBreak::NoWrap),
            TextColor(Color::from(TactilePalette::ChassisDark)),
        ))
        .id();

    let mut commands = bar.commands();
    vut::signals::SignalCommandsExt::observe_signal_scoped(
        &mut commands,
        sig,
        text_entity,
        move |trigger: On<OnChange<String>>, mut query: Query<&mut Text>| {
            if let Ok(mut text) = query.get_mut(text_entity)
                && text.as_ref().0 != trigger.new_value
            {
                text.0.clone_from(&trigger.new_value);
            }
        },
    );
}

impl Widget for TransportBar {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((Node::default(), TransportBarState));

        self.modifier.apply(&mut cmd);

        cmd.with_children(|bar| {
            let mut play = MachinedButton::new("Play");
            if let Some(sig) = self.play_bind {
                play = play.bind(sig);
            }
            TooltipHost::new(play, "Play")
                .position(TooltipPosition::Top)
                .spawn(bar, env);

            let mut pause = MachinedButton::new("Pause");
            if let Some(sig) = self.pause_bind {
                pause = pause.bind(sig);
            }
            TooltipHost::new(pause, "Pause")
                .position(TooltipPosition::Top)
                .spawn(bar, env);

            let mut stop = MachinedButton::new("Stop");
            if let Some(sig) = self.stop_bind {
                stop = stop.bind(sig);
            }
            TooltipHost::new(stop, "Stop")
                .position(TooltipPosition::Top)
                .spawn(bar, env);

            let mut record = ArcadeRecordButton::new();
            if let Some(sig) = self.record_bind {
                record = record.bind(sig);
            }
            TooltipHost::new(record, "Record")
                .position(TooltipPosition::Top)
                .spawn(bar, env);

            let mut drawer = MachinedButton::new("Auto");
            if let Some(sig) = self.drawer_bind {
                drawer = drawer.bind(sig);
            }
            TooltipHost::new(drawer, "Toggle Automation Drawer")
                .position(TooltipPosition::Top)
                .spawn(bar, env);

            if let Some(sig) = self.position_bind {
                spawn_fixed_readout(bar, sig, DEFAULT_POSITION_TEXT, POSITION_READOUT_WIDTH_PX);
            }

            if let Some(sig) = self.bpm_bind {
                spawn_fixed_readout(bar, sig, DEFAULT_BPM_TEXT, BPM_READOUT_WIDTH_PX);
            }

            let mut metro = MachinedButton::new("Metro");
            if let Some(sig) = self.metronome_bind {
                metro = metro.bind(sig);
            }
            TooltipHost::new(metro, "Metronome")
                .position(TooltipPosition::Top)
                .spawn(bar, env);

            if self.metronome_bind.is_some() {
                bar.spawn((
                    Node {
                        width: Val::Px(METRONOME_LED_SIZE_PX),
                        min_width: Val::Px(METRONOME_LED_SIZE_PX),
                        height: Val::Px(METRONOME_LED_SIZE_PX),
                        flex_shrink: 0.0,
                        border_radius: BorderRadius::all(Val::Px(METRONOME_LED_RADIUS_PX)),
                        ..default()
                    },
                    BackgroundColor(METRONOME_LED_OFF_COLOR),
                    MetronomeLight,
                ));
            }

            let mut loop_btn = MachinedButton::new("Loop");
            if let Some(sig) = self.loop_bind {
                loop_btn = loop_btn.bind(sig);
            }
            TooltipHost::new(loop_btn, "Loop")
                .position(TooltipPosition::Top)
                .spawn(bar, env);
        });

        cmd.id()
    }
}

#[cfg(test)]
mod tests {
    use vut::testing::VutTestHarness;

    use super::*;

    #[test]
    fn test_transport_readouts_have_fixed_non_wrapping_dimensions() {
        let mut harness = VutTestHarness::new();
        let pos_sig = harness.create_signal(DEFAULT_POSITION_TEXT.to_string());
        let bpm_sig = harness.create_signal(DEFAULT_BPM_TEXT.to_string());

        let bar_entity =
            harness.spawn(TransportBar::new().position_bind(pos_sig).bpm_bind(bpm_sig));
        let children = harness.children(bar_entity).unwrap();

        let mut found_pos = false;
        let mut found_bpm = false;
        for &child in children {
            let Some(text) = harness.app.world().get::<Text>(child) else {
                continue;
            };
            let node = harness.app.world().get::<Node>(child).unwrap();
            let layout = harness.app.world().get::<TextLayout>(child).unwrap();
            assert_eq!(layout.linebreak, LineBreak::NoWrap);
            assert_eq!(node.flex_shrink, 0.0);
            if text.0 == DEFAULT_POSITION_TEXT {
                assert_eq!(node.width, Val::Px(POSITION_READOUT_WIDTH_PX));
                assert_eq!(node.min_width, Val::Px(POSITION_READOUT_WIDTH_PX));
                found_pos = true;
            } else if text.0 == DEFAULT_BPM_TEXT {
                assert_eq!(node.width, Val::Px(BPM_READOUT_WIDTH_PX));
                assert_eq!(node.min_width, Val::Px(BPM_READOUT_WIDTH_PX));
                found_bpm = true;
            }
        }
        assert!(found_pos && found_bpm);
    }
}
