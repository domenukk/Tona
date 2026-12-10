//! Directory, audio sample, and plugin list population for `FileBrowserPanel`.

#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
#[cfg(target_arch = "wasm32")]
use std::path::PathBuf;

use bevy::prelude::*;
#[cfg(target_arch = "wasm32")]
use vut::Button;

#[cfg(not(target_arch = "wasm32"))]
use super::{
    DEFAULT_CLIP_DURATION_BEATS, DIM_TEXT_COLOR, PluginCpuLabel, SECONDARY_TEXT_COLOR,
    STATUS_TEXT_COLOR,
};
use super::{
    FileBrowserContent, FileBrowserItem, FileBrowserPathText, FileBrowserState,
    FileFavoriteToggleButton, FileTags, ITEM_FONT_SIZE, ITEM_HEIGHT, ITEM_RADIUS, PANEL_PADDING,
    SMALL_FONT_SIZE, TAG_FONT_SIZE,
    hud_scale::{fb_font, fb_node},
};
use crate::{core::state::TonaRackState, ui::theme::Theme};

const FAVORITE_STAR_ACTIVE_COLOR: Color = Color::srgb(0.95, 0.72, 0.22);
const FAVORITE_BTN_WIDTH_PX: f32 = 22.0;
const FAVORITE_STAR_ICON_PX: f32 = 12.5;

fn spawn_favorite_star_button(
    btn: &mut ChildSpawnerCommands,
    path: String,
    is_fav: bool,
    muted_color: Color,
) {
    let icon_kind = if is_fav {
        crate::ui::widgets::svg_icons::SvgIconKind::StarFilled
    } else {
        crate::ui::widgets::svg_icons::SvgIconKind::StarOutline
    };
    let color = if is_fav {
        FAVORITE_STAR_ACTIVE_COLOR
    } else {
        muted_color
    };
    btn.spawn((
        vut::Button,
        FileFavoriteToggleButton { path },
        fb_node(Node {
            width: Val::Px(FAVORITE_BTN_WIDTH_PX),
            height: Val::Px(FAVORITE_BTN_WIDTH_PX),
            flex_shrink: 0.0,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border_radius: BorderRadius::all(Val::Px(4.0)),
            ..default()
        }),
        BackgroundColor(Color::NONE),
        vut::Interaction::None,
    ))
    .with_children(|star| {
        let icon_ent = crate::ui::widgets::svg_icons::spawn_svg_icon(
            star,
            icon_kind,
            FAVORITE_STAR_ICON_PX,
            color,
        );
        star.commands().entity(icon_ent).insert((
            super::hud_scale::FileBrowserBaseNode(Node {
                width: Val::Px(FAVORITE_STAR_ICON_PX),
                height: Val::Px(FAVORITE_STAR_ICON_PX),
                flex_shrink: 0.0,
                ..default()
            }),
            crate::ui::theme::FixedThemeSurface,
        ));
    });
}

/// Creates the standard file browser item row layout.
fn file_browser_item_node() -> (Node, super::hud_scale::FileBrowserBaseNode) {
    fb_node(Node {
        width: Val::Percent(100.0),
        height: Val::Px(ITEM_HEIGHT),
        align_items: AlignItems::Center,
        padding: UiRect::new(
            Val::Px(PANEL_PADDING),
            Val::Px(PANEL_PADDING + super::RESIZE_HANDLE_WIDTH_PX),
            Val::Px(0.0),
            Val::Px(0.0),
        ),
        border_radius: BorderRadius::all(Val::Px(ITEM_RADIUS)),
        overflow: Overflow::clip(),
        ..default()
    })
}

/// Spawns a clean single-line text child for a file browser row.
fn spawn_item_label(
    btn: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    label: &str,
    color: Color,
) {
    btn.spawn((
        Text::new(label),
        TextLayout::no_wrap(),
        fb_font(font, ITEM_FONT_SIZE),
        TextColor(color),
        Pickable::IGNORE,
        bevy::ui::FocusPolicy::Pass,
    ));
}

#[cfg(not(target_arch = "wasm32"))]
mod native_fs {
    use std::path::{Path, PathBuf};

    use bevy::prelude::*;
    use vut::Button;

    use super::{
        DEFAULT_CLIP_DURATION_BEATS, DIM_TEXT_COLOR, FileBrowserItem, FileBrowserState, FileTags,
        ITEM_FONT_SIZE, PANEL_PADDING, PluginCpuLabel, SECONDARY_TEXT_COLOR, SMALL_FONT_SIZE,
        STATUS_TEXT_COLOR, TAG_FONT_SIZE, Theme, fb_font, fb_node, file_browser_item_node,
        spawn_favorite_star_button, spawn_item_label,
    };

    pub(super) fn scan_plugins() -> Vec<PathBuf> {
        let mut search_paths = vec![
            PathBuf::from("/usr/lib/clap"),
            PathBuf::from("/usr/local/lib/clap"),
            PathBuf::from("/usr/lib/vst3"),
            PathBuf::from("/usr/local/lib/vst3"),
            PathBuf::from("/Library/Audio/Plug-Ins/CLAP"),
            PathBuf::from("/Library/Audio/Plug-Ins/VST3"),
            PathBuf::from("/Library/Audio/Plug-Ins/Components"),
            PathBuf::from("C:\\Program Files\\Common Files\\CLAP"),
            PathBuf::from("C:\\Program Files\\Common Files\\VST3"),
        ];

        if let Some(common) = std::env::var_os("CommonProgramFiles") {
            let common_path = PathBuf::from(common);
            search_paths.push(common_path.join("CLAP"));
            search_paths.push(common_path.join("VST3"));
        }
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            let home_path = PathBuf::from(home);
            search_paths.push(home_path.join(".clap"));
            search_paths.push(home_path.join(".vst3"));
            search_paths.push(home_path.join("Library/Audio/Plug-Ins/CLAP"));
            search_paths.push(home_path.join("Library/Audio/Plug-Ins/VST3"));
            search_paths.push(home_path.join("Library/Audio/Plug-Ins/Components"));
        }

        let mut plugins = Vec::new();
        for path in search_paths {
            let entries = match std::fs::read_dir(&path) {
                Ok(entries) => entries,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    debug!("Skipping unreadable plugin directory {path:?}: {e}");
                    continue;
                }
            };
            for entry_res in entries {
                match entry_res {
                    Ok(entry) => {
                        let p = entry.path();
                        if p.extension()
                            .is_some_and(|ext| ext == "clap" || ext == "vst3" || ext == "component")
                        {
                            plugins.push(p);
                        }
                    }
                    Err(e) => {
                        debug!("Skipping unreadable plugin entry in {path:?}: {e}");
                    }
                }
            }
        }
        plugins.sort();
        plugins
    }

    /// Returns true if `name` contains `query_lower` (case-insensitive).
    fn matches_search_lower(name: &str, query_lower: &str) -> bool {
        query_lower.is_empty() || name.to_ascii_lowercase().contains(query_lower)
    }

    fn entry_display_name(path: &Path) -> String {
        path.file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    }

    /// Spawns a navigation entry row (parent folder or plugins switch).
    fn spawn_nav_button(
        p: &mut ChildSpawnerCommands,
        font: &Handle<Font>,
        label: &str,
        path: PathBuf,
    ) {
        p.spawn((
            Button,
            file_browser_item_node(),
            BackgroundColor(Color::NONE),
            FileBrowserItem { path, is_dir: true },
        ))
        .with_children(|btn| {
            spawn_item_label(btn, font, label, Theme::INK_SECONDARY);
        });
    }

    /// Populates the plugins virtual directory view with clean bracket-free labels.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn populate_plugins_view(
        p: &mut ChildSpawnerCommands,
        font_main: &Handle<Font>,
        font_mono: &Handle<Font>,
        query_lower: &str,
    ) {
        p.spawn((
            Button,
            file_browser_item_node(),
            BackgroundColor(Color::NONE),
            FileBrowserItem {
                path: PathBuf::from("assets/audio"),
                is_dir: true,
            },
        ))
        .with_children(|btn| {
            crate::ui::widgets::svg_icons::spawn_svg_icon(
                btn,
                crate::ui::widgets::svg_icons::SvgIconKind::ChevronLeft,
                11.0,
                Theme::INK_SECONDARY,
            );
            spawn_item_label(btn, font_main, "Samples", Theme::INK_SECONDARY);
        });

        let plugins = scan_plugins();

        p.spawn((fb_node(Node {
            width: Val::Percent(100.0),
            padding: UiRect::axes(Val::Px(PANEL_PADDING), Val::Px(4.0)),
            ..default()
        }),))
            .with_children(|status| {
                status.spawn((
                    Text::new(format!("{} installed plugins", plugins.len())),
                    fb_font(font_main, SMALL_FONT_SIZE),
                    TextColor(STATUS_TEXT_COLOR),
                ));
            });

        for plugin in plugins {
            let name = entry_display_name(&plugin);
            if name.is_empty() || !matches_search_lower(&name, query_lower) {
                continue;
            }
            spawn_plugin_item(p, font_main, font_mono, &plugin, &name);
        }
    }

    /// Spawns a single plugin entry row with a right-aligned monospace CPU load label.
    fn spawn_plugin_item(
        p: &mut ChildSpawnerCommands,
        font_main: &Handle<Font>,
        font_mono: &Handle<Font>,
        plugin: &Path,
        name: &str,
    ) {
        p.spawn((
            Button,
            file_browser_item_node(),
            BackgroundColor(Color::NONE),
            FileBrowserItem {
                path: plugin.to_path_buf(),
                is_dir: false,
            },
        ))
        .with_children(|btn| {
            btn.spawn((
                Text::new(name),
                TextLayout::no_wrap(),
                fb_font(font_main, ITEM_FONT_SIZE),
                TextColor(Theme::INK_PRIMARY),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));

            btn.spawn((
                Text::new("0.0% CPU"),
                TextLayout::no_wrap(),
                fb_font(font_mono, TAG_FONT_SIZE),
                TextColor(DIM_TEXT_COLOR),
                fb_node(Node {
                    margin: UiRect::left(Val::Auto),
                    flex_shrink: 0.0,
                    ..default()
                }),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
                PluginCpuLabel {
                    plugin_path: plugin.to_path_buf(),
                },
            ));
        });
    }

    /// Spawns the parent directory (`..`) or `Plugins` navigation row, resolving relative paths
    /// against `current_dir` so navigating up never dead-ends at a single-component relative path.
    fn spawn_parent_directory_nav(
        p: &mut ChildSpawnerCommands,
        font: &Handle<Font>,
        current_path: &Path,
    ) {
        if let Some(root_os) = std::env::var_os(crate::ui::android_ux::USER_SAMPLES_DIR_ENV)
            && Path::new(&root_os) == current_path
        {
            return;
        }
        let resolved_parent = current_path
            .parent()
            .filter(|par| !par.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| {
                let abs = match std::fs::canonicalize(current_path) {
                    Ok(c) => c,
                    Err(err) => {
                        debug!("Could not canonicalize browser path {current_path:?}: {err}");
                        match std::env::current_dir() {
                            Ok(cwd) => cwd.join(current_path),
                            Err(cwd_err) => {
                                warn!("Could not resolve current_dir for browser nav: {cwd_err}");
                                return None;
                            }
                        }
                    }
                };
                abs.parent()
                    .filter(|par| !par.as_os_str().is_empty() && *par != abs)
                    .map(Path::to_path_buf)
            });
        if let Some(parent) = resolved_parent {
            spawn_nav_button(p, font, "..", parent);
        }
        #[cfg(not(target_os = "android"))]
        spawn_nav_button(p, font, "Plugins/", PathBuf::from("plugins://"));
    }

    /// Reads and filters directory entries into sorted `(dirs, files)` vectors.
    fn read_filtered_entries(
        current_path: &Path,
        query_lower: &str,
    ) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let mut dirs = Vec::new();
        let mut files = Vec::new();

        match std::fs::read_dir(current_path) {
            Ok(entries) => {
                for entry_res in entries {
                    let entry = match entry_res {
                        Ok(e) => e,
                        Err(e) => {
                            debug!("Skipping unreadable entry in {current_path:?}: {e}");
                            continue;
                        }
                    };
                    let path = entry.path();
                    let name = entry_display_name(&path);
                    if name.is_empty() || name.starts_with('.') {
                        continue;
                    }
                    if path.is_dir() {
                        if matches_search_lower(&name, query_lower) {
                            dirs.push(path);
                        }
                    } else if path.is_file() && matches_search_lower(&name, query_lower) {
                        files.push(path);
                    }
                }
            }
            Err(e) => {
                warn!("Failed to read directory {current_path:?}: {e}");
            }
        }

        dirs.sort();
        files.sort();
        (dirs, files)
    }

    /// Spawns a clean folder row (`folder_name/`).
    fn spawn_directory_item(p: &mut ChildSpawnerCommands, font: &Handle<Font>, dir: PathBuf) {
        let name = entry_display_name(&dir);
        p.spawn((
            Button,
            file_browser_item_node(),
            BackgroundColor(Color::NONE),
            FileBrowserItem {
                path: dir,
                is_dir: true,
            },
        ))
        .with_children(|btn| {
            spawn_item_label(btn, font, &format!("{name}/"), Theme::INK_PRIMARY);
        });
    }

    /// Returns true if `path` has a supported sample audio extension.
    pub(super) fn is_audio_file(path: &Path) -> bool {
        path.extension().is_some_and(|ext| {
            ext.eq_ignore_ascii_case("wav")
                || ext.eq_ignore_ascii_case("mp3")
                || ext.eq_ignore_ascii_case("flac")
        })
    }

    /// Spawns a single sample/file row with clean minimal typography, star favorite toggle, and audio drag-and-drop.
    fn spawn_file_item(
        p: &mut ChildSpawnerCommands,
        font: &Handle<Font>,
        file: PathBuf,
        is_fav: bool,
        tags: &[String],
    ) {
        let name = entry_display_name(&file);
        let path_str = file.to_string_lossy().into_owned();
        let (mut row_node, mut row_base) = file_browser_item_node();
        row_node.justify_content = JustifyContent::SpaceBetween;
        row_node.column_gap = Val::Px(4.0);
        row_base.0.justify_content = JustifyContent::SpaceBetween;
        row_base.0.column_gap = Val::Px(4.0);

        let mut entity_cmds = p.spawn((
            Button,
            row_node,
            row_base,
            BackgroundColor(Color::NONE),
            FileBrowserItem {
                path: file.clone(),
                is_dir: false,
            },
        ));

        if is_audio_file(&file) {
            vut::drag_drop::make_entity_draggable(
                &mut entity_cmds,
                vut::drag_drop::AudioClipPayload {
                    file_path: path_str.clone(),
                    start_beat: 0.0,
                    duration_beats: DEFAULT_CLIP_DURATION_BEATS,
                },
            );
        }

        entity_cmds.with_children(|btn| {
            btn.spawn(fb_node(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                flex_shrink: 1.0,
                min_width: Val::Px(0.0),
                overflow: Overflow::clip(),
                ..default()
            }))
            .with_children(|lead| {
                lead.spawn((
                    Text::new(name),
                    TextLayout::no_wrap(),
                    fb_font(font, ITEM_FONT_SIZE),
                    TextColor(SECONDARY_TEXT_COLOR),
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ));

                if !tags.is_empty() {
                    lead.spawn((
                        Text::new(format!("  {}", tags.join(" · "))),
                        TextLayout::no_wrap(),
                        fb_font(font, TAG_FONT_SIZE),
                        TextColor(DIM_TEXT_COLOR),
                        Pickable::IGNORE,
                        bevy::ui::FocusPolicy::Pass,
                    ));
                }
            });
            spawn_favorite_star_button(btn, path_str, is_fav, DIM_TEXT_COLOR);
        });
    }

    /// Populates a regular directory listing filtered by search query, favorites, and tag.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn populate_directory_view(
        p: &mut ChildSpawnerCommands,
        font: &Handle<Font>,
        state: &FileBrowserState,
        file_tags: Option<&FileTags>,
        query_lower: &str,
    ) {
        spawn_parent_directory_nav(p, font, &state.current_path);

        let (dirs, files) = read_filtered_entries(&state.current_path, query_lower);

        for dir in dirs {
            spawn_directory_item(p, font, dir);
        }

        let mut shown_files = 0usize;
        let empty_tags: &[String] = &[];
        for file in files {
            let path_str = file.to_string_lossy();
            let tags = file_tags
                .and_then(|ft| ft.tags.get(path_str.as_ref()))
                .map_or(empty_tags, Vec::as_slice);
            let is_fav =
                file_tags.is_some_and(|ft| ft.favorites.iter().any(|fav| fav == path_str.as_ref()));

            if state.show_favorites && !is_fav {
                continue;
            }
            if let Some(active_tag) = &state.active_tag {
                let tag_match = tags.contains(active_tag)
                    || file.file_name().is_some_and(|n| {
                        n.to_string_lossy()
                            .to_ascii_lowercase()
                            .contains(&active_tag.to_ascii_lowercase())
                    });
                if !tag_match {
                    continue;
                }
            }

            spawn_file_item(p, font, file, is_fav, tags);
            shown_files += 1;
        }
        if state.show_favorites && shown_files == 0 {
            p.spawn(fb_node(Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(PANEL_PADDING), Val::Px(14.0)),
                ..default()
            }))
            .with_children(|hint| {
                hint.spawn((
                    Text::new("No favorites yet — click the star on any file"),
                    fb_font(font, SMALL_FONT_SIZE),
                    TextColor(DIM_TEXT_COLOR),
                ));
            });
        }
    }
}

/// Curated bundled studio samples served at `assets/audio/*.wav` (`(path, brand_free_label, tag)`).
#[cfg(target_arch = "wasm32")]
const BUNDLED_WEB_SAMPLES: [(&str, &str, &str); 21] = [
    ("assets/audio/grand_piano_C3.wav", "Grand Piano C3", "Synth"),
    (
        "assets/audio/vintage_epiano_chord.wav",
        "Electric Piano Chord",
        "Synth",
    ),
    (
        "assets/audio/ambient_pad_chord.wav",
        "Ambient Pad Chord",
        "Synth",
    ),
    ("assets/audio/analog_bass_C2.wav", "Analog Bass C2", "Synth"),
    ("assets/audio/fm_pluck_C3.wav", "FM Pluck C3", "Synth"),
    ("assets/audio/guitar_riff_Am.wav", "Guitar Riff Am", "Loops"),
    (
        "assets/audio/synth_arp_120bpm.wav",
        "Synth Arp 120",
        "Loops",
    ),
    (
        "assets/audio/drum_break_120bpm.wav",
        "Drum Break 120",
        "Loops",
    ),
    ("assets/audio/kick.wav", "Punch Kick", "Drums"),
    ("assets/audio/acoustic_kick.wav", "Acoustic Kick", "Drums"),
    ("assets/audio/sub_boom.wav", "Sub Bass Boom", "Drums"),
    ("assets/audio/snare.wav", "Tight Snare", "Drums"),
    ("assets/audio/acoustic_snare.wav", "Acoustic Snare", "Drums"),
    ("assets/audio/hihat_closed.wav", "Closed Hat", "Drums"),
    ("assets/audio/hihat.wav", "Crisp Hat", "Drums"),
    ("assets/audio/hihat_open.wav", "Open Hat", "Drums"),
    ("assets/audio/crash_cymbal.wav", "Crash Cymbal", "Drums"),
    ("assets/audio/vocal_chop_1.wav", "Vocal Chop 1", "Vocal"),
    ("assets/audio/vocal_chop_2.wav", "Vocal Chop 2", "Vocal"),
    (
        "assets/audio/cinematic_impact.wav",
        "Cinematic Impact",
        "FX",
    ),
    ("assets/audio/white_noise_sweep.wav", "Noise Sweep", "FX"),
];

#[cfg(target_arch = "wasm32")]
fn spawn_web_sample_row(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    path_str: &str,
    display_label: &str,
    tag: &str,
    is_fav: bool,
    palette: &crate::ui::theme::ThemePalette,
) {
    let (mut row_node, mut row_base) = file_browser_item_node();
    row_node.justify_content = JustifyContent::SpaceBetween;
    row_node.column_gap = Val::Px(4.0);
    row_base.0.justify_content = JustifyContent::SpaceBetween;
    row_base.0.column_gap = Val::Px(4.0);
    parent
        .spawn((
            Button,
            row_node,
            row_base,
            BackgroundColor(Color::NONE),
            vut::Interaction::None,
            FileBrowserItem {
                path: PathBuf::from(path_str),
                is_dir: false,
            },
        ))
        .with_children(|btn| {
            btn.spawn(super::fb_node(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                flex_shrink: 1.0,
                min_width: Val::Px(0.0),
                overflow: Overflow::clip(),
                ..default()
            }))
            .with_children(|lead| {
                let wave = crate::ui::widgets::svg_icons::spawn_svg_icon(
                    lead,
                    crate::ui::widgets::svg_icons::SvgIconKind::AudioWave,
                    super::ROW_WAVE_ICON_SIZE_PX,
                    palette.ink_muted,
                );
                lead.commands()
                    .entity(wave)
                    .insert(super::hud_scale::FileBrowserBaseNode(Node {
                        width: Val::Px(super::ROW_WAVE_ICON_SIZE_PX),
                        height: Val::Px(super::ROW_WAVE_ICON_SIZE_PX),
                        flex_shrink: 0.0,
                        ..default()
                    }));
                spawn_item_label(lead, font, display_label, palette.ink_primary);
            });
            btn.spawn(super::fb_node(Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                flex_shrink: 0.0,
                ..default()
            }))
            .with_children(|trail| {
                trail.spawn((
                    Text::new(tag),
                    TextLayout::no_wrap(),
                    fb_font(font, TAG_FONT_SIZE),
                    TextColor(palette.ink_muted),
                    Pickable::IGNORE,
                    bevy::ui::FocusPolicy::Pass,
                ));
                spawn_favorite_star_button(trail, path_str.to_string(), is_fav, palette.ink_muted);
            });
        });
}

#[cfg(target_arch = "wasm32")]
fn populate_web_samples_view(
    parent: &mut ChildSpawnerCommands,
    font: &Handle<Font>,
    state: &FileBrowserState,
    file_tags: Option<&FileTags>,
    query_lower: &str,
    web_store: Option<&crate::ui::file_dialog_web::WebFileStore>,
    palette: &crate::ui::theme::ThemePalette,
) {
    parent
        .spawn((
            Button,
            super::WebUploadAudioButton,
            fb_node(Node {
                width: Val::Percent(100.0),
                height: Val::Px(ITEM_HEIGHT + 4.0),
                margin: UiRect::bottom(Val::Px(6.0)),
                padding: UiRect::horizontal(Val::Px(PANEL_PADDING)),
                border_radius: BorderRadius::all(Val::Px(ITEM_RADIUS)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                ..default()
            }),
            BackgroundColor(palette.chassis_keycap),
            vut::Interaction::None,
        ))
        .with_children(|btn| {
            let up_icon = crate::ui::widgets::svg_icons::spawn_svg_icon(
                btn,
                crate::ui::widgets::svg_icons::SvgIconKind::UploadArrow,
                super::UPLOAD_ICON_SIZE_PX,
                palette.ink_primary,
            );
            btn.commands()
                .entity(up_icon)
                .insert(super::hud_scale::FileBrowserBaseNode(Node {
                    width: Val::Px(super::UPLOAD_ICON_SIZE_PX),
                    height: Val::Px(super::UPLOAD_ICON_SIZE_PX),
                    flex_shrink: 0.0,
                    ..default()
                }));
            btn.spawn((
                Text::new("Upload Audio"),
                TextLayout::no_wrap(),
                fb_font(font, SMALL_FONT_SIZE),
                TextColor(palette.ink_primary),
                Pickable::IGNORE,
                bevy::ui::FocusPolicy::Pass,
            ));
        });

    let active_tag = state.active_tag.as_deref();
    let is_fav_path = |p: &str| file_tags.is_some_and(|ft| ft.favorites.iter().any(|f| f == p));
    let mut shown = 0usize;
    if let Some(store) = web_store
        && active_tag.is_none()
    {
        for uuid in store.audio_order.iter().rev() {
            let label = store
                .names
                .get(uuid)
                .map_or("Uploaded Sample", String::as_str);
            if !query_lower.is_empty() && !label.to_ascii_lowercase().contains(query_lower) {
                continue;
            }
            let mem_uri = format!("mem://{uuid}");
            let is_fav = is_fav_path(&mem_uri);
            if state.show_favorites && !is_fav {
                continue;
            }
            spawn_web_sample_row(parent, font, &mem_uri, label, "Upload", is_fav, palette);
            shown += 1;
        }
    }

    for (asset_path, label, tag) in BUNDLED_WEB_SAMPLES {
        let is_fav = is_fav_path(asset_path);
        if state.show_favorites && !is_fav {
            continue;
        }
        if let Some(req_tag) = active_tag
            && !tag.eq_ignore_ascii_case(req_tag)
        {
            continue;
        }
        if !query_lower.is_empty()
            && !label.to_ascii_lowercase().contains(query_lower)
            && !tag.to_ascii_lowercase().contains(query_lower)
            && !asset_path.to_ascii_lowercase().contains(query_lower)
        {
            continue;
        }
        spawn_web_sample_row(parent, font, asset_path, label, tag, is_fav, palette);
        shown += 1;
    }
    if state.show_favorites && shown == 0 {
        parent
            .spawn(fb_node(Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(PANEL_PADDING), Val::Px(14.0)),
                ..default()
            }))
            .with_children(|hint| {
                hint.spawn((
                    Text::new("No favorites yet — tap the star on any sample"),
                    fb_font(font, SMALL_FONT_SIZE),
                    TextColor(palette.ink_muted),
                ));
            });
    }
}

type FileBrowserStateQueries<'w, 's> = (
    Query<'w, 's, &'static FileBrowserState, Changed<FileBrowserState>>,
    Query<'w, 's, &'static FileBrowserState>,
    Local<'s, FileBrowserListCache>,
);

#[cfg(target_arch = "wasm32")]
type WebFileBrowserExtra<'w, 's> = (
    Option<Res<'w, crate::ui::file_dialog_web::WebFileStore>>,
    Local<'s, u64>,
);

type FileBrowserDomQueries<'w, 's> = (
    Query<'w, 's, Entity, With<FileBrowserContent>>,
    Query<'w, 's, &'static mut Text, With<FileBrowserPathText>>,
);

/// Tracks the listing key used by the last `populate_file_browser` build so resizing
/// (`desired_width_px` / `is_resizing`) never despawns and re-spawns every row.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct FileBrowserListCache {
    initialized: bool,
    current_path: std::path::PathBuf,
    search_query: String,
    active_tag: Option<String>,
    show_favorites: bool,
    favorites: Vec<String>,
}

/// Rebuilds the visible file listing when [`FileBrowserState`], favorites, or uploaded web audio changes.
pub fn populate_file_browser(
    mut commands: Commands,
    (state_query, all_state_query, mut list_cache): FileBrowserStateQueries,
    (content_query, mut path_text_query): FileBrowserDomQueries,
    asset_server: Res<AssetServer>,
    children_query: Query<&Children>,
    tonarack_state: Res<TonaRackState>,
    #[cfg(target_arch = "wasm32")] (web_store, mut last_upload_rev): WebFileBrowserExtra,
) {
    #[cfg(target_arch = "wasm32")]
    let upload_changed = {
        let rev = web_store.as_deref().map_or(0, |s| s.audio_revision);
        if rev != *last_upload_rev {
            *last_upload_rev = rev;
            true
        } else {
            false
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    let upload_changed = false;

    let file_tags = tonarack_state.get_global::<FileTags>();
    let favs_changed = tonarack_state.is_changed()
        && file_tags.map_or(list_cache.favorites.as_slice(), |ft| {
            ft.favorites.as_slice()
        }) != list_cache.favorites.as_slice()
        || (file_tags.is_none() && !list_cache.favorites.is_empty());

    if state_query.is_empty() && !upload_changed && !favs_changed {
        return;
    }
    let Ok(content_entity) = content_query.single() else {
        return;
    };
    let Some(state) = state_query
        .iter()
        .next()
        .or_else(|| all_state_query.iter().next())
    else {
        return;
    };
    let next_favs = file_tags.map_or_else(Vec::new, |ft| ft.favorites.clone());
    let next_key = FileBrowserListCache {
        initialized: true,
        current_path: state.current_path.clone(),
        search_query: state.search_query.clone(),
        active_tag: state.active_tag.clone(),
        show_favorites: state.show_favorites,
        favorites: next_favs,
    };
    if !upload_changed && *list_cache == next_key {
        return;
    }
    *list_cache = next_key;

    let font_main = asset_server.load(Theme::font_main());
    #[cfg(not(target_arch = "wasm32"))]
    let font_mono = asset_server.load(Theme::font_mono());

    {
        #[cfg(target_arch = "wasm32")]
        let path_display = "Select Sampler & click to load".to_string();
        #[cfg(not(target_arch = "wasm32"))]
        let path_display = {
            if let Some(root_os) = std::env::var_os(crate::ui::android_ux::USER_SAMPLES_DIR_ENV) {
                match state.current_path.strip_prefix(Path::new(&root_os)) {
                    Ok(rel) if rel.as_os_str().is_empty() => "Samples".to_string(),
                    Ok(rel) => format!("Samples / {}", rel.to_string_lossy()),
                    Err(err) => {
                        bevy::log::debug!(
                            "File browser path `{}` outside staged samples root: {err}",
                            state.current_path.display()
                        );
                        state.current_path.to_string_lossy().into_owned()
                    }
                }
            } else {
                state.current_path.to_string_lossy().into_owned()
            }
        };
        for mut pt in &mut path_text_query {
            if pt.0 != path_display {
                pt.0.clone_from(&path_display);
            }
        }

        if let Ok(children) = children_query.get(content_entity) {
            for child in children {
                crate::ui::despawn_with_children(&mut commands, *child, &children_query);
            }
        }

        let query_lower = state.search_query.trim().to_ascii_lowercase();
        commands.entity(content_entity).with_children(|p| {
            #[cfg(target_arch = "wasm32")]
            {
                let light_palette = crate::ui::theme::ThemePalette::LIGHT;
                populate_web_samples_view(
                    p,
                    &font_main,
                    state,
                    file_tags,
                    &query_lower,
                    web_store.as_deref(),
                    &light_palette,
                );
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                if state.current_path == Path::new("plugins://") {
                    native_fs::populate_plugins_view(p, &font_main, &font_mono, &query_lower);
                    return;
                }
                native_fs::populate_directory_view(p, &font_main, state, file_tags, &query_lower);
            }
        });
    }
}
