use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use bevy_picking::prelude::PointerClick;
use vut::{Button, environment::VutEnvironment, widget::Widget, widgets::progress::ProgressBar};

#[derive(bevy::prelude::Event, Debug, Clone, Reflect)]
pub struct ExportRequest {
    pub format: String,
    pub sample_rate: u32,
    pub bit_depth: String,
    pub dither: String,
    pub tail_length: f32,
    pub bounce_selection: bool,
    pub stem_export: bool,
    pub progress_signal: Option<Entity>,
    pub spawn_cassette_parent: Option<Entity>,
}

#[derive(Component, Debug)]
pub struct ExportDialogState {
    pub format: String,
    pub sample_rate: u32,
    pub bit_depth: String,
    pub dither: String,
    pub tail_length: f32,
    pub bounce_selection: bool,
    pub stem_export: bool,
    pub progress_signal: Option<Entity>,
    pub spawn_cassette_parent: Option<Entity>,
}

#[derive(Component, Debug)]
pub struct FormatGroupMarker;
#[derive(Component, Debug)]
pub struct SampleRateGroupMarker;
#[derive(Component, Debug)]
pub struct BitDepthGroupMarker;
#[derive(Component, Debug)]
pub struct DitherGroupMarker;
#[derive(Component, Debug)]
pub struct BounceToggleMarker;
#[derive(Component, Debug)]
pub struct StemToggleMarker;

#[derive(Debug, Default)]
pub struct ExportDialogWidget {
    pub progress_signal: Option<Entity>,
}

impl ExportDialogWidget {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            progress_signal: None,
        }
    }

    #[must_use]
    pub const fn bind_progress(mut self, signal: Entity) -> Self {
        self.progress_signal = Some(signal);
        self
    }
}

impl Widget for ExportDialogWidget {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let signal = self.progress_signal;
        let entity = parent
            .spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    padding: UiRect::all(Val::Px(20.0)),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(Color::srgb(0.1, 0.1, 0.1)),
                ExportDialogState {
                    format: "WAV".to_string(),
                    sample_rate: 44100,
                    bit_depth: "16-bit".to_string(),
                    dither: "Tpdf".to_string(),
                    tail_length: 0.0,
                    bounce_selection: false,
                    stem_export: false,
                    progress_signal: signal,
                    spawn_cassette_parent: None,
                },
            ))
            .id();

        parent.commands().entity(entity).with_children(|p| {
            p.spawn((
                Text::new("Export Dialog"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(24.0),
                    ..default()
                },
                TextColor(Color::WHITE),
                Node {
                    margin: UiRect::bottom(Val::Px(20.0)),
                    ..default()
                },
            ));

            // Format
            let format_group = vut::widgets::radio_group::RadioGroup::new(
                "Format",
                &["WAV", "FLAC", "OGG", "MP3"],
            )
            .spawn(p, env);
            p.commands().entity(format_group).insert(FormatGroupMarker);

            // Sample Rate
            let sample_rate_group = vut::widgets::radio_group::RadioGroup::new(
                "Sample Rate",
                &["44100", "48000", "88200", "96000"],
            )
            .spawn(p, env);
            p.commands()
                .entity(sample_rate_group)
                .insert(SampleRateGroupMarker);

            // Bit Depth
            let bit_depth_group = vut::widgets::radio_group::RadioGroup::new(
                "Bit Depth",
                &["16-bit", "24-bit", "32-bit"],
            )
            .spawn(p, env);
            p.commands()
                .entity(bit_depth_group)
                .insert(BitDepthGroupMarker);

            // Dither
            let dither_group = vut::widgets::radio_group::RadioGroup::new(
                "Dither",
                &["None", "TPDF", "NoiseShaping"],
            )
            .spawn(p, env);
            p.commands().entity(dither_group).insert(DitherGroupMarker);

            // Bounce Selection
            let bounce_toggle =
                vut::widgets::toggle_switch::ToggleSwitch::new("Bounce Selection").spawn(p, env);
            p.commands()
                .entity(bounce_toggle)
                .insert(BounceToggleMarker);

            // Stem Export
            let stem_toggle =
                vut::widgets::toggle_switch::ToggleSwitch::new("Stem Export").spawn(p, env);
            p.commands().entity(stem_toggle).insert(StemToggleMarker);

            p.spawn((
                Button,
                Node {
                    width: Val::Px(150.0),
                    height: Val::Px(40.0),
                    margin: UiRect::vertical(Val::Px(20.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(Color::srgb(0.2, 0.6, 0.2)),
            ))
            .observe(
                move |_trigger: On<PointerClick>,
                      mut commands: Commands,
                      q_format: Query<
                    &vut::widgets::radio_group::RadioGroupState,
                    With<FormatGroupMarker>,
                >,
                      q_sample_rate: Query<
                    &vut::widgets::radio_group::RadioGroupState,
                    With<SampleRateGroupMarker>,
                >,
                      q_bit_depth: Query<
                    &vut::widgets::radio_group::RadioGroupState,
                    With<BitDepthGroupMarker>,
                >,
                      q_dither: Query<
                    &vut::widgets::radio_group::RadioGroupState,
                    With<DitherGroupMarker>,
                >,
                      q_bounce: Query<
                    &vut::widgets::toggle_switch::ToggleSwitchState,
                    With<BounceToggleMarker>,
                >,
                      q_stem: Query<
                    &vut::widgets::toggle_switch::ToggleSwitchState,
                    With<StemToggleMarker>,
                >,
                      q_state: Query<&ExportDialogState>| {
                    let format = q_format.iter().next().map_or_else(
                        || "WAV".to_string(),
                        |s| match s.selected_index {
                            1 => "FLAC".to_string(),
                            2 => "OGG".to_string(),
                            3 => "MP3".to_string(),
                            _ => "WAV".to_string(),
                        },
                    );

                    let sample_rate =
                        q_sample_rate
                            .iter()
                            .next()
                            .map_or(44100, |s| match s.selected_index {
                                1 => 48000,
                                2 => 88200,
                                3 => 96000,
                                _ => 44100,
                            });

                    let bit_depth = q_bit_depth.iter().next().map_or_else(
                        || "16-bit".to_string(),
                        |s| match s.selected_index {
                            1 => "24-bit".to_string(),
                            2 => "32-bit".to_string(),
                            _ => "16-bit".to_string(),
                        },
                    );

                    let dither = q_dither.iter().next().map_or_else(
                        || "Tpdf".to_string(),
                        |s| match s.selected_index {
                            0 => "None".to_string(),
                            2 => "NoiseShaping".to_string(),
                            _ => "Tpdf".to_string(),
                        },
                    );

                    let bounce_selection = q_bounce.iter().next().is_some_and(|s| s.is_on);
                    let stem_export = q_stem.iter().next().is_some_and(|s| s.is_on);

                    if let Ok(state) = q_state.get(entity) {
                        commands.trigger(ExportRequest {
                            format,
                            sample_rate,
                            bit_depth,
                            dither,
                            tail_length: state.tail_length,
                            bounce_selection,
                            stem_export,
                            progress_signal: state.progress_signal,
                            spawn_cassette_parent: None,
                        });
                    }
                },
            )
            .with_children(|btn| {
                btn.spawn((Text::new("Render"), TextColor(Color::WHITE)));
            });

            // Progress Bar
            let mut bar = ProgressBar::new(0.0);
            if let Some(s) = signal {
                bar = bar.bind(s);
            }
            bar.spawn(p, env);
        });

        entity
    }
}
