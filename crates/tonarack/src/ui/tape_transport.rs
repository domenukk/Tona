use bevy::{prelude::*, ui::ComputedNode};
use vut::Interaction;

use crate::{audio::music::Transport, ui::theme::Theme};

/// How many beats to jump per scrub press.
const SCRUB_JUMP_BEATS: f64 = 0.25;
/// Pitch fader range: min playback speed.
const PITCH_MIN: f32 = 0.5;
/// Pitch fader range: max playback speed.
const PITCH_MAX: f32 = 2.0;

#[derive(Component, Debug)]
pub struct TapeTransportPanel;

/// Play/Stop toggle button in the tape transport. Reflects and controls
/// [`Transport::is_playing`].
#[derive(Component, Debug)]
pub struct TapePlayButton;

/// Marker on the glyph text inside the [`TapePlayButton`] so it can be toggled
/// between play (▶) and stop (■).
#[derive(Component, Debug)]
pub struct TapePlayButtonText;

#[derive(Component, Debug)]
pub struct ScrubWheel {
    pub value: f32,
}

#[derive(Component, Debug)]
pub struct TapeRecordButton;

#[derive(Component, Debug)]
pub struct MetronomeLight;

#[derive(Component, Debug)]
pub struct PitchFader {
    pub value: f32,
}

#[derive(Component, Debug)]
pub struct PitchFaderTrack;

// Tape transport layout constants
const PANEL_HEIGHT: f32 = 50.0;
const PANEL_H_PADDING: f32 = 20.0;
const PANEL_Z_INDEX: i32 = 110;
const PLAY_WIDTH: f32 = 50.0;
const PLAY_HEIGHT: f32 = 30.0;
const PLAY_MARGIN_RIGHT: f32 = 20.0;
const SCRUB_WIDTH: f32 = 80.0;
const SCRUB_HEIGHT: f32 = 30.0;
const RECORD_WIDTH: f32 = 50.0;
const RECORD_HEIGHT: f32 = 30.0;
const RECORD_MARGIN_LEFT: f32 = 20.0;
const METRONOME_SIZE: f32 = 24.0;
const METRONOME_MARGIN_LEFT: f32 = 15.0;
const FADER_WIDTH: f32 = 120.0;
const FADER_HEIGHT: f32 = 20.0;
const FADER_MARGIN_LEFT: f32 = 40.0;
const FADER_HANDLE_WIDTH: f32 = 10.0;
const FADER_BG_ALPHA: f32 = 0.1;
const LABEL_FONT_SIZE: f32 = 12.0;
const LABEL_MARGIN_LEFT: f32 = 10.0;
const BORDER_WIDTH: f32 = 1.0;

/// Spawns the play/stop toggle button using vector SVG icons (`PlayTriangle` / `StopSquare`).
fn spawn_play_button(parent: &mut ChildSpawnerCommands) {
    parent
        .spawn((
            Node {
                width: Val::Px(PLAY_WIDTH),
                height: Val::Px(PLAY_HEIGHT),
                margin: UiRect::right(Val::Px(PLAY_MARGIN_RIGHT)),
                border: UiRect::all(Val::Px(BORDER_WIDTH)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            BorderColor::from(Theme::BACKGROUND_DARK),
            BackgroundColor(Theme::TE_GREEN),
            Interaction::default(),
            TapePlayButton,
        ))
        .with_children(|btn| {
            let icon = crate::ui::widgets::svg_icons::spawn_svg_icon(
                btn,
                crate::ui::widgets::svg_icons::SvgIconKind::PlayTriangle,
                12.0,
                Theme::BACKGROUND_DARK,
            );
            btn.commands().entity(icon).insert(TapePlayButtonText);
        });
}

/// Spawns the scrub wheel control.
fn spawn_scrub_wheel(parent: &mut ChildSpawnerCommands, font: &Handle<Font>) {
    parent
        .spawn((
            Node {
                width: Val::Px(SCRUB_WIDTH),
                height: Val::Px(SCRUB_HEIGHT),
                border: UiRect::all(Val::Px(BORDER_WIDTH)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new("SCRUB"),
                TextFont {
                    font: bevy::text::FontSource::Handle(font.clone()),
                    font_size: bevy::text::FontSize::Px(LABEL_FONT_SIZE),
                    ..default()
                },
                TextColor(Theme::TEXT_PRIMARY),
            ));
        })
        .insert((Interaction::default(), ScrubWheel { value: 0.0 }));
}

/// Spawns the record button.
fn spawn_record_button(parent: &mut ChildSpawnerCommands, font: &Handle<Font>) {
    parent
        .spawn((
            Node {
                width: Val::Px(RECORD_WIDTH),
                height: Val::Px(RECORD_HEIGHT),
                margin: UiRect::left(Val::Px(RECORD_MARGIN_LEFT)),
                border: UiRect::all(Val::Px(BORDER_WIDTH)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            BorderColor::from(Theme::BACKGROUND_DARK),
            BackgroundColor(Theme::RECORD_INACTIVE),
            Interaction::default(),
            TapeRecordButton,
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new("REC"),
                TextFont {
                    font: bevy::text::FontSource::Handle(font.clone()),
                    font_size: bevy::text::FontSize::Px(LABEL_FONT_SIZE),
                    ..default()
                },
                TextColor(Theme::TEXT_PRIMARY),
            ));
        });
}

/// Spawns the metronome indicator light.
fn spawn_metronome_light(parent: &mut ChildSpawnerCommands) {
    parent.spawn((
        Node {
            width: Val::Px(METRONOME_SIZE),
            height: Val::Px(METRONOME_SIZE),
            margin: UiRect::left(Val::Px(METRONOME_MARGIN_LEFT)),
            border: UiRect::all(Val::Px(BORDER_WIDTH)),
            ..default()
        },
        BorderColor::from(Theme::BACKGROUND_DARK),
        BackgroundColor(Theme::BACKGROUND_DARK),
        MetronomeLight,
    ));
}

/// Spawns the pitch fader control with its handle.
fn spawn_pitch_fader(parent: &mut ChildSpawnerCommands) {
    parent
        .spawn((
            Node {
                width: Val::Px(FADER_WIDTH),
                height: Val::Px(FADER_HEIGHT),
                margin: UiRect::left(Val::Px(FADER_MARGIN_LEFT)),
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, FADER_BG_ALPHA)), // fader track - semi-transparent
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
            PitchFaderTrack,
        ))
        .with_children(|fader| {
            fader.spawn((
                Node {
                    width: Val::Px(FADER_HANDLE_WIDTH),
                    height: Val::Percent(100.0),
                    left: Val::Percent(50.0),
                    ..default()
                },
                BackgroundColor(Theme::TEXT_PRIMARY),
                PitchFader { value: 1.0 },
                Interaction::default(),
            ));
        });
}

/// Spawns the "TAPE SPEED" label.
fn spawn_tape_speed_label(parent: &mut ChildSpawnerCommands, font: &Handle<Font>) {
    parent.spawn((
        Text::new("TAPE SPEED"),
        TextFont {
            font: bevy::text::FontSource::Handle(font.clone()),
            font_size: bevy::text::FontSize::Px(LABEL_FONT_SIZE),
            ..default()
        },
        TextColor(Theme::TEXT_PRIMARY),
        Node {
            margin: UiRect::left(Val::Px(LABEL_MARGIN_LEFT)),
            ..default()
        },
    ));
}

pub fn setup_tape_transport(mut commands: Commands, asset_server: Res<AssetServer>) {
    let font: Handle<Font> = asset_server.load(Theme::font_main());

    commands
        .spawn((
            Node {
                left: Val::Px(300.0),
                right: Val::Px(0.0),
                width: Val::Auto,
                height: Val::Px(PANEL_HEIGHT),
                position_type: PositionType::Absolute,
                bottom: Val::Px(0.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(PANEL_H_PADDING)),
                ..default()
            },
            BackgroundColor(Theme::BACKGROUND_NODE),
            BorderColor::from(Theme::BORDER_NODE),
            TapeTransportPanel,
            bevy::camera::visibility::RenderLayers::layer(1),
            GlobalZIndex(PANEL_Z_INDEX),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .with_children(|parent| {
            let reel_ent = crate::ui::widgets::tona_reel::spawn_tona_reel_widget(
                parent,
                30.0,
                false,
                Some(bevy::camera::visibility::RenderLayers::layer(1)),
            );
            parent
                .commands()
                .entity(reel_ent)
                .insert(Name::new("TapeTransportTonaReel"));
            spawn_play_button(parent);
            spawn_scrub_wheel(parent, &font);
            spawn_record_button(parent, &font);
            spawn_metronome_light(parent);
            spawn_pitch_fader(parent);
            spawn_tape_speed_label(parent, &font);
        });
}

type RecordQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (With<TapeRecordButton>, Changed<Interaction>),
>;

type PlayQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (
        With<TapePlayButton>,
        Without<TapeRecordButton>,
        Without<MetronomeLight>,
    ),
>;

#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct TapeInteractionQueries<'w, 's> {
    pub play: PlayQuery<'w, 's>,
    pub play_icon: Query<
        'w,
        's,
        &'static mut crate::ui::widgets::svg_icons::SvgIcon,
        With<TapePlayButtonText>,
    >,
    pub scrub: Query<'w, 's, (&'static Interaction, &'static mut ScrubWheel), Changed<Interaction>>,
    pub pitch: Query<
        'w,
        's,
        (
            &'static Interaction,
            &'static mut PitchFader,
            &'static mut Node,
        ),
        Without<ScrubWheel>,
    >,
    pub rec: RecordQuery<'w, 's>,
    pub metronome: Query<
        'w,
        's,
        &'static mut BackgroundColor,
        (With<MetronomeLight>, Without<TapeRecordButton>),
    >,
    pub fader_track:
        Query<'w, 's, (&'static GlobalTransform, &'static ComputedNode), With<PitchFaderTrack>>,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct TapeInputState<'w, 's> {
    pub time: Res<'w, Time>,
    pub window_query: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    pub mouse_input: Res<'w, ButtonInput<MouseButton>>,
}

impl std::fmt::Debug for TapeInputState<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TapeInputState").finish_non_exhaustive()
    }
}

pub fn handle_tape_interactions(
    mut transport: ResMut<Transport>,
    mut queries: TapeInteractionQueries,
    input: TapeInputState,
    mut metronome_flash: Local<f32>,
    mut last_step: Local<usize>,
    mut pitch_dragging: Local<bool>,
    mut play_was_pressed: Local<bool>,
) {
    // Toggle play/stop on press rising edge; color + glyph always reflect transport state.
    let mut any_play_pressed = false;
    for (interaction, mut bg_color) in &mut queries.play {
        let pressed = *interaction == Interaction::Pressed;
        any_play_pressed |= pressed;
        if pressed && !*play_was_pressed {
            transport.is_playing = !transport.is_playing;
        }
        let target_bg = if transport.is_playing {
            Theme::ACCENT_ERROR
        } else {
            Theme::TE_GREEN
        };
        if bg_color.0 != target_bg {
            bg_color.0 = target_bg;
        }
    }
    *play_was_pressed = any_play_pressed;

    let target_icon = if transport.is_playing {
        crate::ui::widgets::svg_icons::SvgIconKind::StopSquare
    } else {
        crate::ui::widgets::svg_icons::SvgIconKind::PlayTriangle
    };
    for mut icon in &mut queries.play_icon {
        if icon.kind != target_icon {
            icon.kind = target_icon;
        }
    }

    // Scrub wheel: advance or rewind by a fraction of a beat
    for (interaction, _) in &mut queries.scrub {
        if *interaction == Interaction::Pressed {
            transport.position_beats += SCRUB_JUMP_BEATS;
        }
    }

    for (interaction, mut bg_color) in &mut queries.rec {
        if *interaction == Interaction::Pressed {
            transport.is_recording = !transport.is_recording;
        }

        *bg_color = if transport.is_recording {
            BackgroundColor(Theme::RECORD_ACTIVE)
        } else {
            BackgroundColor(Theme::RECORD_INACTIVE)
        };
    }

    // 3. Metronome Flashing
    if transport.is_playing {
        let current_step = transport.current_step;
        if current_step != *last_step {
            if current_step.is_multiple_of(4) {
                *metronome_flash = 1.0;
            } else {
                *metronome_flash = 0.5;
            }
            *last_step = current_step;
        }
    } else {
        *metronome_flash = 0.0;
    }

    // Decay flash
    *metronome_flash = (*metronome_flash - input.time.delta_secs() * 5.0).max(0.0);

    let is_downbeat = transport.current_step.is_multiple_of(4);
    let base_color = if is_downbeat {
        Theme::METRONOME_DOWNBEAT
    } else {
        Theme::METRONOME_BEAT
    };

    let flash_intensity = *metronome_flash;
    let color = Color::srgba(
        base_color.to_srgba().red * flash_intensity + 0.1,
        base_color.to_srgba().green * flash_intensity + 0.1,
        base_color.to_srgba().blue * flash_intensity + 0.1,
        1.0,
    );

    for mut bg in &mut queries.metronome {
        if bg.0 != color {
            bg.0 = color;
        }
    }

    // Pitch fader drag logic
    for (interaction, _, _) in &mut queries.pitch {
        if *interaction == Interaction::Pressed {
            *pitch_dragging = true;
        }
    }

    if *pitch_dragging {
        if input.mouse_input.pressed(MouseButton::Left) {
            if let Some(window) = input.window_query.iter().next()
                && let Some(cursor_pos) = window.cursor_position()
                && let Some((track_gt, track_computed)) = queries.fader_track.iter().next()
            {
                // Map cursor X relative to the fader track's logical screen-space rect.
                let inv_scale = track_computed.inverse_scale_factor;
                let track_size = track_computed.size() * inv_scale;
                let track_pos = track_gt.translation().truncate() * inv_scale;
                let track_left = track_pos.x - track_size.x / 2.0;
                let track_width = track_size.x;

                // Guard against zero-width fader (e.g. minimized window).
                if track_width > f32::EPSILON {
                    let norm = ((cursor_pos.x - track_left) / track_width).clamp(0.0, 1.0);
                    let new_value = PITCH_MIN + norm * (PITCH_MAX - PITCH_MIN);

                    for (_, mut fader, mut node) in &mut queries.pitch {
                        fader.value = new_value;
                        let handle_pct =
                            ((new_value - PITCH_MIN) / (PITCH_MAX - PITCH_MIN)) * 100.0;
                        node.left = Val::Percent(handle_pct);
                    }
                    transport.playback_speed = new_value;
                }
            }
        } else {
            *pitch_dragging = false;
        }
    }
}

#[derive(Debug)]
pub struct TapeTransportPlugin;

impl Plugin for TapeTransportPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup_tape_transport)
            .add_systems(Update, handle_tape_interactions);
    }
}
