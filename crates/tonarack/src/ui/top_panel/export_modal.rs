//! Borderless, zoom-invariant Audio Export Settings modal for TonaRack (`File > Export Audio...`).

use audio_engine::io::{BitDepth, DitherType, ExportFormat, ExportOptions};
use bevy::{ecs::world::CommandQueue, prelude::*};
use vut::{Button, Interaction};

use crate::{
    audio::persistence::{
        ActivePatchTitle, ExportEvent, ExportStemsEvent, normalize_export_filename_and_mime,
        normalize_stems_zip_filename, sanitize_download_stem,
    },
    ui::{
        library::commands_despawn_recursive,
        library_browser::{ModalHudBaseNode, inverse_hud_scale, modal_hud_font, modal_hud_node},
        theme::{FixedThemeSurface, Theme, WorkspaceThemeMode},
        widgets::svg_icons::{SvgIconKind, spawn_svg_icon},
    },
};

/// Global Z-index for `ExportSettingsModal` (above `DocumentationModal` 310, below `FileSelector` 320).
pub const EXPORT_MODAL_Z_INDEX: i32 = 315;

const DEFAULT_EXPORT_STEM: &str = "tona_export";
const MODAL_OVERLAY_BG: Color = Color::srgba(0.10, 0.12, 0.15, 0.42);
const MODAL_WIDTH_PX: f32 = 500.0;
const MODAL_PADDING_PX: f32 = 22.0;
const MODAL_BORDER_PX: f32 = 1.5;
const MODAL_RADIUS_PX: f32 = 8.0;
const HEADER_MARGIN_BOTTOM_PX: f32 = 14.0;
const HEADER_TITLE_FONT_PX: f32 = 20.0;
const CLOSE_BTN_SIZE_PX: f32 = 30.0;
const CLOSE_BTN_RADIUS_PX: f32 = 6.0;
const CLOSE_ICON_SIZE_PX: f32 = 12.5;
const SECTION_ROW_GAP_PX: f32 = 10.0;
const LABEL_FONT_PX: f32 = 12.0;
const LABEL_WIDTH_PX: f32 = 92.0;
const OPTION_FONT_PX: f32 = 12.0;
const OPTION_PAD_X_PX: f32 = 10.0;
const OPTION_PAD_Y_PX: f32 = 5.0;
const OPTION_RADIUS_PX: f32 = 5.0;
const OPTION_GAP_PX: f32 = 5.0;
const PREVIEW_FONT_PX: f32 = 12.0;
const FOOTER_MARGIN_TOP_PX: f32 = 16.0;
const CONFIRM_BTN_PAD_X_PX: f32 = 16.0;
const CONFIRM_BTN_HEIGHT_PX: f32 = 34.0;
const CONFIRM_BTN_FONT_PX: f32 = 13.0;
const DEFAULT_SAMPLE_RATE_HZ: u32 = 48_000;
const SAMPLE_RATE_44100_THRESHOLD_HZ: f32 = 46_000.0;
const SAMPLE_RATE_96000_THRESHOLD_HZ: f32 = 72_000.0;

/// Supported audio container/codec formats in [`ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalFormat {
    #[default]
    Wav,
    Flac,
    Ogg,
}

impl ExportModalFormat {
    pub const ALL: [Self; 3] = [Self::Wav, Self::Flac, Self::Ogg];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Wav => "WAV",
            Self::Flac => "FLAC",
            Self::Ogg => "OGG",
        }
    }

    #[must_use]
    pub const fn to_export_format(self) -> ExportFormat {
        match self {
            Self::Wav => ExportFormat::Wav,
            Self::Flac => ExportFormat::Flac,
            Self::Ogg => ExportFormat::Ogg,
        }
    }
}

/// Supported sample rates in [`ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalSampleRate {
    Hz44100,
    #[default]
    Hz48000,
    Hz96000,
}

impl ExportModalSampleRate {
    pub const ALL: [Self; 3] = [Self::Hz44100, Self::Hz48000, Self::Hz96000];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hz44100 => "44.1 kHz",
            Self::Hz48000 => "48 kHz",
            Self::Hz96000 => "96 kHz",
        }
    }

    #[must_use]
    pub const fn hz(self) -> u32 {
        match self {
            Self::Hz44100 => 44_100,
            Self::Hz48000 => 48_000,
            Self::Hz96000 => 96_000,
        }
    }

    #[must_use]
    pub fn from_live_hz(live_hz: f32) -> Self {
        if !live_hz.is_finite() || live_hz <= 0.0 {
            return Self::Hz48000;
        }
        if live_hz < SAMPLE_RATE_44100_THRESHOLD_HZ {
            Self::Hz44100
        } else if live_hz >= SAMPLE_RATE_96000_THRESHOLD_HZ {
            Self::Hz96000
        } else {
            Self::Hz48000
        }
    }
}

/// Supported bit depths in [`ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalBitDepth {
    #[default]
    Pcm16,
    Pcm24,
    Float32,
}

impl ExportModalBitDepth {
    pub const ALL: [Self; 3] = [Self::Pcm16, Self::Pcm24, Self::Float32];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pcm16 => "16-bit",
            Self::Pcm24 => "24-bit",
            Self::Float32 => "32-bit Float",
        }
    }

    #[must_use]
    pub const fn to_bit_depth(self) -> BitDepth {
        match self {
            Self::Pcm16 => BitDepth::Pcm16,
            Self::Pcm24 => BitDepth::Pcm24,
            Self::Float32 => BitDepth::Float32,
        }
    }
}

/// Preset render lengths in [`ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalDuration {
    #[default]
    Secs10,
    Secs30,
    Secs60,
    Secs120,
    Secs180,
}

impl ExportModalDuration {
    pub const ALL: [Self; 5] = [
        Self::Secs10,
        Self::Secs30,
        Self::Secs60,
        Self::Secs120,
        Self::Secs180,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Secs10 => "10s",
            Self::Secs30 => "30s",
            Self::Secs60 => "1m",
            Self::Secs120 => "2m",
            Self::Secs180 => "3m",
        }
    }

    #[must_use]
    pub const fn secs(self) -> f64 {
        match self {
            Self::Secs10 => 10.0,
            Self::Secs30 => 30.0,
            Self::Secs60 => 60.0,
            Self::Secs120 => 120.0,
            Self::Secs180 => 180.0,
        }
    }
}

/// Reverb/delay tail lengths in [`ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalTail {
    #[default]
    Secs0,
    Secs2,
    Secs5,
}

impl ExportModalTail {
    pub const ALL: [Self; 3] = [Self::Secs0, Self::Secs2, Self::Secs5];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Secs0 => "0s",
            Self::Secs2 => "2s",
            Self::Secs5 => "5s",
        }
    }

    #[must_use]
    pub const fn secs(self) -> f64 {
        match self {
            Self::Secs0 => 0.0,
            Self::Secs2 => 2.0,
            Self::Secs5 => 5.0,
        }
    }
}

/// Whether to render the master bus mix or per-source stems.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportModalTarget {
    #[default]
    Master,
    Stems,
}

impl ExportModalTarget {
    pub const ALL: [Self; 2] = [Self::Master, Self::Stems];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Master => "Master Mix",
            #[cfg(target_arch = "wasm32")]
            Self::Stems => "Stems (ZIP)",
            #[cfg(not(target_arch = "wasm32"))]
            Self::Stems => "Stems",
        }
    }
}

/// Strongly-typed selector attached to each option chip in [`ExportSettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportModalOption {
    Format(ExportModalFormat),
    SampleRate(ExportModalSampleRate),
    BitDepth(ExportModalBitDepth),
    Duration(ExportModalDuration),
    Tail(ExportModalTail),
    Target(ExportModalTarget),
}

/// Root overlay marker for the Audio Export Settings modal.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct ExportSettingsModal;

/// Centered dialog card inside [`ExportSettingsModal`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct ExportSettingsModalWindow;

/// Close (`×`) button inside [`ExportSettingsModal`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct ExportModalCloseButton;

/// Primary confirm button inside [`ExportSettingsModal`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct ExportModalConfirmButton;

/// Filename preview text inside [`ExportSettingsModal`].
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct ExportModalFilenamePreview;

/// Option button marker carrying its strongly-typed [`ExportModalOption`] value.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportModalOptionButton(pub ExportModalOption);

/// Current user selections held on the [`ExportSettingsModal`] entity.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct ExportSettingsState {
    pub patch_stem: String,
    pub format: ExportModalFormat,
    pub sample_rate: ExportModalSampleRate,
    pub bit_depth: ExportModalBitDepth,
    pub duration: ExportModalDuration,
    pub tail: ExportModalTail,
    pub target: ExportModalTarget,
}

impl ExportSettingsState {
    #[must_use]
    pub fn new(patch_title: Option<&str>, live_sample_rate_hz: f32) -> Self {
        let stem = patch_title
            .map(sanitize_download_stem)
            .unwrap_or_else(|| DEFAULT_EXPORT_STEM.to_string());
        Self {
            patch_stem: stem,
            format: ExportModalFormat::Wav,
            sample_rate: ExportModalSampleRate::from_live_hz(live_sample_rate_hz),
            bit_depth: ExportModalBitDepth::Pcm16,
            duration: ExportModalDuration::Secs10,
            tail: ExportModalTail::Secs0,
            target: ExportModalTarget::Master,
        }
    }

    #[must_use]
    pub fn is_selected(&self, opt: ExportModalOption) -> bool {
        match opt {
            ExportModalOption::Format(v) => self.format == v,
            ExportModalOption::SampleRate(v) => self.sample_rate == v,
            ExportModalOption::BitDepth(v) => self.bit_depth == v,
            ExportModalOption::Duration(v) => self.duration == v,
            ExportModalOption::Tail(v) => self.tail == v,
            ExportModalOption::Target(v) => self.target == v,
        }
    }

    pub const fn apply_option(&mut self, opt: ExportModalOption) {
        match opt {
            ExportModalOption::Format(v) => self.format = v,
            ExportModalOption::SampleRate(v) => self.sample_rate = v,
            ExportModalOption::BitDepth(v) => self.bit_depth = v,
            ExportModalOption::Duration(v) => self.duration = v,
            ExportModalOption::Tail(v) => self.tail = v,
            ExportModalOption::Target(v) => self.target = v,
        }
    }

    /// Computes the normalized default output filename and [`ExportOptions`] for the current selection.
    #[must_use]
    pub fn build_export_plan(&self) -> (String, ExportOptions, std::ops::Range<f64>) {
        let format = self.format.to_export_format();
        let bit_depth = self.bit_depth.to_bit_depth();
        let dither_type = match bit_depth {
            BitDepth::Float32 => DitherType::None,
            BitDepth::Pcm16 | BitDepth::Pcm24 => DitherType::Tpdf,
        };
        let options = ExportOptions {
            format,
            bit_depth,
            dither_type,
            tail_length_seconds: self.tail.secs(),
            start_seconds: 0.0,
            sample_rate: Some(self.sample_rate.hz()),
        };
        let range = 0.0..self.duration.secs();
        let filename = match self.target {
            ExportModalTarget::Master => {
                normalize_export_filename_and_mime(&self.patch_stem, DEFAULT_EXPORT_STEM, format).0
            }
            ExportModalTarget::Stems => {
                let raw_stems = format!("{}_stems", self.patch_stem);
                normalize_stems_zip_filename(&raw_stems, DEFAULT_EXPORT_STEM)
            }
        };
        (filename, options, range)
    }
}

/// Fallback WAV export used only when `ExportSettingsModal` cannot be spawned (e.g. headless mode).
pub(super) fn trigger_fallback_wav_export(export_events: &mut MessageWriter<ExportEvent>) {
    let make_event = |path: String| ExportEvent {
        path,
        options: ExportOptions {
            format: ExportFormat::Wav,
            ..Default::default()
        },
        range: None,
        spawn_cassette_parent: None,
    };
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    if let Some(path) = rfd::FileDialog::new()
        .add_filter("WAV", &[crate::audio::persistence::EXT_WAV])
        .set_file_name("export.wav")
        .save_file()
        && let Some(s) = path.to_str()
    {
        export_events.write(make_event(s.to_string()));
    }
    #[cfg(target_os = "android")]
    if let Some(parent) = crate::audio::persistence::resolve_native_user_presets_dir()
        .and_then(|b| b.parent().map(std::path::Path::to_path_buf))
    {
        let dir = parent.join("exports");
        match std::fs::create_dir_all(&dir) {
            Ok(()) => {
                export_events.write(make_event(
                    dir.join("tona_export.wav").to_string_lossy().into_owned(),
                ));
            }
            Err(err) => {
                warn!(
                    "Failed creating Android export dir {}: {err}",
                    dir.display()
                );
            }
        }
    }
    #[cfg(target_arch = "wasm32")]
    export_events.write(make_event("tona_export.wav".to_string()));
}

/// Spawns [`ExportSettingsModal`] on `overlay_cam` if one is not already open.
pub fn spawn_export_settings_modal(
    commands: &mut Commands,
    asset_server: &AssetServer,
    overlay_cam: Entity,
) {
    let font_main = asset_server.load(Theme::font_main());
    let font_mono = asset_server.load(Theme::font_mono());

    commands.queue(move |world: &mut World| {
        let already_open = world
            .query_filtered::<Entity, With<ExportSettingsModal>>()
            .iter(world)
            .next()
            .is_some();
        if already_open {
            return;
        }
        let inv_scale = inverse_hud_scale(world.get_resource::<UiScale>());
        let mode = WorkspaceThemeMode::resolve(world.get_resource::<WorkspaceThemeMode>());
        let patch_title = world
            .get_resource::<ActivePatchTitle>()
            .map(|t| t.0.clone());
        let live_sr = world
            .get_resource::<crate::audio::backend::AudioBackend>()
            .map_or(DEFAULT_SAMPLE_RATE_HZ as f32, |be| be.live_sample_rate_hz());
        let initial_state = ExportSettingsState::new(patch_title.as_deref(), live_sr);

        let mut queue = CommandQueue::default();
        let mut inner = Commands::new(&mut queue, world);
        spawn_export_modal_inner(
            &mut inner,
            &font_main,
            &font_mono,
            overlay_cam,
            inv_scale,
            mode,
            initial_state,
        );
        queue.apply(world);
    });
}

fn spawn_option_row(
    parent: &mut ChildSpawnerCommands,
    label: &str,
    options: &[(&'static str, ExportModalOption)],
    state: &ExportSettingsState,
    font_main: &Handle<Font>,
    inv_scale: f32,
    palette: &crate::ui::theme::ThemePalette,
) {
    parent
        .spawn(modal_hud_node(
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(SECTION_ROW_GAP_PX),
                ..default()
            },
            inv_scale,
        ))
        .with_children(|row| {
            row.spawn((
                Text::new(label),
                modal_hud_font(font_main.clone(), LABEL_FONT_PX, inv_scale),
                TextColor(palette.ink_secondary),
                modal_hud_node(
                    Node {
                        width: Val::Px(LABEL_WIDTH_PX),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    inv_scale,
                ),
            ));
            row.spawn(modal_hud_node(
                Node {
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(OPTION_GAP_PX),
                    row_gap: Val::Px(OPTION_GAP_PX),
                    ..default()
                },
                inv_scale,
            ))
            .with_children(|chips| {
                for &(chip_label, opt) in options {
                    let selected = state.is_selected(opt);
                    let bg = if selected {
                        Theme::CHASSIS_KEYCAP_ACTIVE
                    } else {
                        Color::NONE
                    };
                    let fg = if selected {
                        Color::WHITE
                    } else {
                        palette.ink_secondary
                    };
                    chips
                        .spawn((
                            Button,
                            modal_hud_node(
                                Node {
                                    padding: UiRect::axes(
                                        Val::Px(OPTION_PAD_X_PX),
                                        Val::Px(OPTION_PAD_Y_PX),
                                    ),
                                    border_radius: BorderRadius::all(Val::Px(OPTION_RADIUS_PX)),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    ..default()
                                },
                                inv_scale,
                            ),
                            BackgroundColor(bg),
                            BorderColor::from(Color::NONE),
                            FixedThemeSurface,
                            ExportModalOptionButton(opt),
                            Interaction::default(),
                        ))
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new(chip_label),
                                modal_hud_font(font_main.clone(), OPTION_FONT_PX, inv_scale),
                                TextLayout::no_wrap(),
                                TextColor(fg),
                                FixedThemeSurface,
                                Pickable::IGNORE,
                                bevy::ui::FocusPolicy::Pass,
                            ));
                        });
                }
            });
        });
}

fn spawn_export_modal_inner(
    commands: &mut Commands,
    font_main: &Handle<Font>,
    font_mono: &Handle<Font>,
    overlay_cam: Entity,
    inv_scale: f32,
    mode: WorkspaceThemeMode,
    initial_state: ExportSettingsState,
) {
    let palette = mode.palette();
    let (preview_name, _, _) = initial_state.build_export_plan();

    let modal = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(MODAL_OVERLAY_BG),
            GlobalZIndex(EXPORT_MODAL_Z_INDEX),
            bevy::ui::FocusPolicy::Block,
            ExportSettingsModal,
            initial_state.clone(),
            UiTargetCamera(overlay_cam),
            bevy::camera::visibility::RenderLayers::layer(1),
            Interaction::default(),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();

    let win = commands
        .spawn((
            modal_hud_node(
                Node {
                    width: Val::Px(MODAL_WIDTH_PX),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(MODAL_PADDING_PX)),
                    border: UiRect::all(Val::Px(MODAL_BORDER_PX)),
                    border_radius: BorderRadius::all(Val::Px(MODAL_RADIUS_PX)),
                    row_gap: Val::Px(SECTION_ROW_GAP_PX),
                    ..default()
                },
                inv_scale,
            ),
            BackgroundColor(palette.chassis_surface),
            BorderColor::from(palette.chassis_border),
            ExportSettingsModalWindow,
            bevy::ui::FocusPolicy::Block,
            Interaction::default(),
            Transform::default(),
            GlobalTransform::default(),
            Visibility::default(),
            InheritedVisibility::default(),
            ViewVisibility::default(),
        ))
        .id();

    commands.entity(modal).add_child(win);

    let format_opts: Vec<_> = ExportModalFormat::ALL
        .iter()
        .map(|&v| (v.label(), ExportModalOption::Format(v)))
        .collect();
    let sr_opts: Vec<_> = ExportModalSampleRate::ALL
        .iter()
        .map(|&v| (v.label(), ExportModalOption::SampleRate(v)))
        .collect();
    let bd_opts: Vec<_> = ExportModalBitDepth::ALL
        .iter()
        .map(|&v| (v.label(), ExportModalOption::BitDepth(v)))
        .collect();
    let dur_opts: Vec<_> = ExportModalDuration::ALL
        .iter()
        .map(|&v| (v.label(), ExportModalOption::Duration(v)))
        .collect();
    let tail_opts: Vec<_> = ExportModalTail::ALL
        .iter()
        .map(|&v| (v.label(), ExportModalOption::Tail(v)))
        .collect();
    let target_opts: Vec<_> = ExportModalTarget::ALL
        .iter()
        .map(|&v| (v.label(), ExportModalOption::Target(v)))
        .collect();

    commands.entity(win).with_children(|body| {
        body.spawn(modal_hud_node(
            Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                margin: UiRect::bottom(Val::Px(HEADER_MARGIN_BOTTOM_PX - SECTION_ROW_GAP_PX)),
                ..default()
            },
            inv_scale,
        ))
        .with_children(|header| {
            header.spawn((
                Text::new("Export Audio"),
                modal_hud_font(font_main.clone(), HEADER_TITLE_FONT_PX, inv_scale),
                TextColor(palette.ink_primary),
            ));
            header
                .spawn((
                    Button,
                    modal_hud_node(
                        Node {
                            width: Val::Px(CLOSE_BTN_SIZE_PX),
                            height: Val::Px(CLOSE_BTN_SIZE_PX),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border_radius: BorderRadius::all(Val::Px(CLOSE_BTN_RADIUS_PX)),
                            ..default()
                        },
                        inv_scale,
                    ),
                    BackgroundColor(Color::NONE),
                    BorderColor::from(Color::NONE),
                    ExportModalCloseButton,
                    Interaction::default(),
                ))
                .with_children(|btn| {
                    let icon = spawn_svg_icon(
                        btn,
                        SvgIconKind::CloseX,
                        CLOSE_ICON_SIZE_PX * inv_scale,
                        palette.ink_secondary,
                    );
                    btn.commands()
                        .entity(icon)
                        .insert(ModalHudBaseNode::new(Node {
                            width: Val::Px(CLOSE_ICON_SIZE_PX),
                            height: Val::Px(CLOSE_ICON_SIZE_PX),
                            flex_shrink: 0.0,
                            ..default()
                        }));
                });
        });

        spawn_option_row(
            body,
            "Format",
            &format_opts,
            &initial_state,
            font_main,
            inv_scale,
            &palette,
        );
        spawn_option_row(
            body,
            "Sample Rate",
            &sr_opts,
            &initial_state,
            font_main,
            inv_scale,
            &palette,
        );
        spawn_option_row(
            body,
            "Bit Depth",
            &bd_opts,
            &initial_state,
            font_main,
            inv_scale,
            &palette,
        );
        spawn_option_row(
            body,
            "Duration",
            &dur_opts,
            &initial_state,
            font_main,
            inv_scale,
            &palette,
        );
        spawn_option_row(
            body,
            "Tail",
            &tail_opts,
            &initial_state,
            font_main,
            inv_scale,
            &palette,
        );
        spawn_option_row(
            body,
            "Output",
            &target_opts,
            &initial_state,
            font_main,
            inv_scale,
            &palette,
        );

        body.spawn(modal_hud_node(
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                margin: UiRect::top(Val::Px(FOOTER_MARGIN_TOP_PX - SECTION_ROW_GAP_PX)),
                ..default()
            },
            inv_scale,
        ))
        .with_children(|footer| {
            footer.spawn((
                Text::new(preview_name),
                modal_hud_font(font_mono.clone(), PREVIEW_FONT_PX, inv_scale),
                TextColor(palette.ink_secondary),
                ExportModalFilenamePreview,
            ));

            footer
                .spawn((
                    Button,
                    modal_hud_node(
                        Node {
                            height: Val::Px(CONFIRM_BTN_HEIGHT_PX),
                            padding: UiRect::horizontal(Val::Px(CONFIRM_BTN_PAD_X_PX)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border_radius: BorderRadius::all(Val::Px(CLOSE_BTN_RADIUS_PX)),
                            ..default()
                        },
                        inv_scale,
                    ),
                    BackgroundColor(Theme::CHASSIS_KEYCAP_ACTIVE),
                    BorderColor::from(Color::NONE),
                    FixedThemeSurface,
                    ExportModalConfirmButton,
                    Interaction::default(),
                ))
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("Export"),
                        modal_hud_font(font_main.clone(), CONFIRM_BTN_FONT_PX, inv_scale),
                        TextLayout::no_wrap(),
                        TextColor(Color::WHITE),
                        FixedThemeSurface,
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                    ));
                });
        });
    });
}

type ExportModalRootQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Ref<'static, Interaction>,
        &'static mut ExportSettingsState,
    ),
    (
        With<ExportSettingsModal>,
        Without<ExportModalOptionButton>,
        Without<ExportModalCloseButton>,
        Without<ExportModalConfirmButton>,
    ),
>;

type ExportOptionBtnQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static ExportModalOptionButton,
        &'static mut BackgroundColor,
        &'static Children,
    ),
    (
        Without<ExportSettingsModal>,
        Without<ExportModalCloseButton>,
        Without<ExportModalConfirmButton>,
    ),
>;

type ExportCloseBtnQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (
        With<ExportModalCloseButton>,
        Without<ExportModalOptionButton>,
        Without<ExportModalConfirmButton>,
    ),
>;

type ExportConfirmBtnQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Interaction, &'static mut BackgroundColor),
    (
        With<ExportModalConfirmButton>,
        Without<ExportModalOptionButton>,
        Without<ExportModalCloseButton>,
    ),
>;

type ExportModalSupportQueries<'w, 's> = (
    Query<'w, 's, &'static Interaction, With<ExportSettingsModalWindow>>,
    Query<'w, 's, &'static mut TextColor>,
    Query<'w, 's, &'static mut Text, With<ExportModalFilenamePreview>>,
    Query<'w, 's, &'static Children>,
);

type ExportModalWriters<'w> = (
    MessageWriter<'w, ExportEvent>,
    MessageWriter<'w, ExportStemsEvent>,
);

fn dispatch_export_action(
    state: &ExportSettingsState,
    export_writer: &mut MessageWriter<ExportEvent>,
    stems_writer: &mut MessageWriter<ExportStemsEvent>,
) {
    let (filename, options, range) = state.build_export_plan();
    match state.target {
        ExportModalTarget::Master => {
            #[cfg(target_arch = "wasm32")]
            {
                export_writer.write(ExportEvent {
                    path: filename,
                    options,
                    range: Some(range),
                    spawn_cassette_parent: None,
                });
            }
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            {
                let ext = crate::audio::persistence::export_format_extension(options.format);
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(state.format.label(), &[ext])
                    .set_file_name(&filename)
                    .save_file()
                    && let Some(path_str) = path.to_str()
                {
                    export_writer.write(ExportEvent {
                        path: path_str.to_string(),
                        options,
                        range: Some(range),
                        spawn_cassette_parent: None,
                    });
                }
            }
            #[cfg(target_os = "android")]
            {
                if let Some(parent) = crate::audio::persistence::resolve_native_user_presets_dir()
                    .and_then(|b| b.parent().map(std::path::Path::to_path_buf))
                {
                    let dir = parent.join("exports");
                    match std::fs::create_dir_all(&dir) {
                        Ok(()) => {
                            export_writer.write(ExportEvent {
                                path: dir.join(&filename).to_string_lossy().into_owned(),
                                options,
                                range: Some(range),
                                spawn_cassette_parent: None,
                            });
                        }
                        Err(err) => {
                            warn!(
                                "Failed creating Android export dir {}: {err}",
                                dir.display()
                            );
                        }
                    }
                }
            }
        }
        ExportModalTarget::Stems => {
            #[cfg(target_arch = "wasm32")]
            {
                stems_writer.write(ExportStemsEvent {
                    dir_path: filename,
                    options,
                    range: Some(range),
                });
            }
            #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
            {
                if let Some(dir) = rfd::FileDialog::new()
                    .set_title("Export Stems Folder")
                    .pick_folder()
                {
                    stems_writer.write(ExportStemsEvent {
                        dir_path: dir.to_string_lossy().into_owned(),
                        options,
                        range: Some(range),
                    });
                }
            }
            #[cfg(target_os = "android")]
            {
                if let Some(parent) = crate::audio::persistence::resolve_native_user_presets_dir()
                    .and_then(|b| b.parent().map(std::path::Path::to_path_buf))
                {
                    let dir = parent
                        .join("exports")
                        .join(format!("{}_stems", state.patch_stem));
                    stems_writer.write(ExportStemsEvent {
                        dir_path: dir.to_string_lossy().into_owned(),
                        options,
                        range: Some(range),
                    });
                }
            }
        }
    }
}

/// Handles option selection, Escape/backdrop/Close dismissal, and Export confirmation on [`ExportSettingsModal`].
pub fn handle_export_modal_interactions(
    mut commands: Commands,
    mut modal_q: ExportModalRootQuery,
    mut option_q: ExportOptionBtnQuery,
    mut close_q: ExportCloseBtnQuery,
    mut confirm_q: ExportConfirmBtnQuery,
    (win_q, mut text_col_q, mut preview_q, children_q): ExportModalSupportQueries,
    (keyboard, theme_mode): (
        Option<Res<ButtonInput<KeyCode>>>,
        Option<Res<WorkspaceThemeMode>>,
    ),
    (mut export_writer, mut stems_writer): ExportModalWriters,
) {
    let Ok((modal_ent, modal_inter, mut state)) = modal_q.single_mut() else {
        return;
    };

    let mode = WorkspaceThemeMode::resolve(theme_mode.as_deref());
    let palette = mode.palette();

    let escape_pressed = keyboard
        .as_deref()
        .is_some_and(|kb| kb.just_pressed(KeyCode::Escape));
    let mut close_clicked = false;
    for (inter, mut bg) in &mut close_q {
        match *inter {
            Interaction::Pressed => {
                *bg = BackgroundColor(palette.top_bar_btn_pressed);
                close_clicked = true;
            }
            Interaction::Hovered => *bg = BackgroundColor(palette.chassis_keycap_hover),
            Interaction::None => *bg = BackgroundColor(Color::NONE),
        }
    }

    let win_active = win_q
        .iter()
        .any(|i| matches!(*i, Interaction::Pressed | Interaction::Hovered));
    let backdrop_clicked =
        modal_inter.is_changed() && *modal_inter == Interaction::Pressed && !win_active;

    if escape_pressed || close_clicked || backdrop_clicked {
        commands_despawn_recursive(modal_ent, &mut commands, &children_q);
        return;
    }

    let mut selection_changed = false;
    for (inter, opt_btn, ..) in &option_q {
        if *inter == Interaction::Pressed && !state.is_selected(opt_btn.0) {
            state.apply_option(opt_btn.0);
            selection_changed = true;
        }
    }

    for (inter, opt_btn, mut bg, children) in &mut option_q {
        let selected = state.is_selected(opt_btn.0);
        let target_bg = if selected {
            Theme::CHASSIS_KEYCAP_ACTIVE
        } else {
            match *inter {
                Interaction::Pressed => palette.top_bar_btn_pressed,
                Interaction::Hovered => palette.chassis_keycap_hover,
                Interaction::None => Color::NONE,
            }
        };
        if bg.0 != target_bg {
            bg.0 = target_bg;
        }
        let target_fg = if selected {
            Color::WHITE
        } else {
            palette.ink_secondary
        };
        for child in children.iter() {
            if let Ok(mut tc) = text_col_q.get_mut(child)
                && tc.0 != target_fg
            {
                tc.0 = target_fg;
            }
        }
    }

    if selection_changed {
        let (preview_name, _, _) = state.build_export_plan();
        for mut txt in &mut preview_q {
            if txt.0 != preview_name {
                txt.0.clone_from(&preview_name);
            }
        }
    }

    let mut confirm_clicked = false;
    for (inter, mut bg) in &mut confirm_q {
        match *inter {
            Interaction::Pressed => {
                *bg = BackgroundColor(Theme::ACCENT_PRIMARY);
                confirm_clicked = true;
            }
            Interaction::Hovered => *bg = BackgroundColor(Theme::ACCENT_PRIMARY),
            Interaction::None => *bg = BackgroundColor(Theme::CHASSIS_KEYCAP_ACTIVE),
        }
    }

    if confirm_clicked {
        dispatch_export_action(&state, &mut export_writer, &mut stems_writer);
        commands_despawn_recursive(modal_ent, &mut commands, &children_q);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_settings_state_builds_matching_options_filename_and_range() {
        let mut state = ExportSettingsState::new(Some("Bass Face / Mix"), 44_100.0);
        assert_eq!(state.sample_rate, ExportModalSampleRate::Hz44100);

        state.apply_option(ExportModalOption::Format(ExportModalFormat::Flac));
        state.apply_option(ExportModalOption::BitDepth(ExportModalBitDepth::Pcm24));
        state.apply_option(ExportModalOption::Duration(ExportModalDuration::Secs60));
        state.apply_option(ExportModalOption::Tail(ExportModalTail::Secs2));

        let (filename, options, range) = state.build_export_plan();
        assert_eq!(filename, "Bass_Face_Mix.flac");
        assert_eq!(options.format, ExportFormat::Flac);
        assert_eq!(options.bit_depth, BitDepth::Pcm24);
        assert_eq!(options.sample_rate, Some(44_100));
        assert!((options.tail_length_seconds - 2.0).abs() < f64::EPSILON);
        assert_eq!(range, 0.0..60.0);

        state.apply_option(ExportModalOption::Target(ExportModalTarget::Stems));
        let (zip_name, _, _) = state.build_export_plan();
        assert_eq!(zip_name, "Bass_Face_Mix_stems.zip");

        state.apply_option(ExportModalOption::BitDepth(ExportModalBitDepth::Float32));
        let (_, f32_opts, _) = state.build_export_plan();
        assert_eq!(f32_opts.dither_type, DitherType::None);
    }

    #[test]
    fn spawn_export_settings_modal_deduplicates_selects_options_and_closes_on_escape() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Font>()
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(ActivePatchTitle("Neon Arp".to_string()))
            .add_message::<ExportEvent>()
            .add_message::<ExportStemsEvent>()
            .add_systems(Update, handle_export_modal_interactions);

        let overlay_cam = app.world_mut().spawn(crate::ui::editor::OverlayCamera).id();
        let assets = app.world().resource::<AssetServer>().clone();
        {
            let mut cmds = app.world_mut().commands();
            spawn_export_settings_modal(&mut cmds, &assets, overlay_cam);
            spawn_export_settings_modal(&mut cmds, &assets, overlay_cam);
        }
        app.update();

        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<ExportSettingsModal>>()
                .iter(app.world())
                .count(),
            1,
            "Duplicate ExportSettingsModal instances must not spawn"
        );

        let flac_btn = app
            .world_mut()
            .query::<(Entity, &ExportModalOptionButton)>()
            .iter(app.world())
            .find(|(_, opt)| opt.0 == ExportModalOption::Format(ExportModalFormat::Flac))
            .map(|(e, _)| e)
            .expect("FLAC option button must exist");
        *app.world_mut()
            .get_mut::<Interaction>(flac_btn)
            .expect("Interaction") = Interaction::Pressed;
        app.update();

        let preview_txt = app
            .world_mut()
            .query_filtered::<&Text, With<ExportModalFilenamePreview>>()
            .single(app.world())
            .expect("Filename preview must exist");
        assert_eq!(preview_txt.0, "Neon_Arp.flac");

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Escape);
        app.update();

        assert_eq!(
            app.world_mut()
                .query_filtered::<Entity, With<ExportSettingsModal>>()
                .iter(app.world())
                .count(),
            0,
            "Pressing Escape must close ExportSettingsModal"
        );
    }
}
