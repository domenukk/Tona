use std::fs;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    Interaction,
    drag_drop::AudioClipPayload,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::Widget,
    widgets::text_input::{TextInput, TextInputState},
};

/// Event triggered when a file is clicked in the file browser.
#[derive(bevy::prelude::EntityEvent, Message, Debug, Clone)]
pub struct FileBrowserFileClicked {
    #[event_target]
    pub target: Entity,
    pub file_path: String,
}

/// `FileBrowser` widget for selecting samples, featuring tags and search.
#[derive(Debug, Default)]
pub struct FileBrowser {
    pub modifier: Modifier,
}

impl FileBrowser {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modifier: Modifier::new(),
        }
    }
}

impl HasModifier for FileBrowser {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[derive(Component, Debug)]
pub struct FileBrowserState {
    pub all_files: Vec<(String, String)>, // (path, tag)
    pub current_filter: String,
    pub current_tag: Option<String>,
    pub favorites: Vec<String>,
    pub show_favorites: bool,
}

#[derive(Component, Debug)]
pub struct FileBrowserListMarker;

#[derive(Component, Debug)]
pub struct FileBrowserSearchMarker;

#[derive(Component, Debug)]
pub struct FileBrowserTagMarker(pub String);

#[derive(Component, Debug)]
pub struct FileBrowserFavoritesMarker;

/// Scans the given `base_dir` for audio files (wav, mp3) and classifies
/// each by a simple tag derived from the filename.
fn scan_audio_files(base_dir: &std::path::Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(base_dir) else {
        return files;
    };
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let path = std::path::Path::new(name);
        let is_audio = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav") || ext.eq_ignore_ascii_case("mp3"));
        if is_audio {
            let tag = classify_audio_tag(name);
            let full_path = base_dir.join(name);
            if let Some(path_str) = full_path.to_str() {
                files.push((path_str.to_string(), tag.to_string()));
            }
        }
    }
    files
}

/// Classifies an audio filename into a category tag.
fn classify_audio_tag(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if lower.contains("kick") {
        "Kick"
    } else if lower.contains("snare") {
        "Snare"
    } else if lower.contains("pad") {
        "Pad"
    } else if lower.contains("vocal") {
        "Vocal"
    } else if lower.contains("hihat") || lower.contains("cymbal") {
        "Drums"
    } else if lower.contains("synth") {
        "Synth"
    } else {
        "FX"
    }
}

/// Reads category or tag metadata from a preset file containing a serialized `Patch`.
fn read_preset_tag(path: &std::path::Path) -> Option<String> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) => {
            bevy::log::debug!(
                "Failed reading preset file {} for tag scan: {err}",
                path.display()
            );
            return None;
        }
    };
    match serde_json::from_str::<audio_engine::graph::patch::Patch>(&content) {
        Ok(patch) => {
            if !patch.category.is_empty() {
                return Some(patch.category);
            }
            patch.tags.first().cloned()
        }
        Err(err) => {
            bevy::log::debug!(
                "Preset file {} did not deserialize as Patch: {err}",
                path.display()
            );
            None
        }
    }
}

/// Scans the given `preset_dir` for preset files (vpreset, json).
fn scan_preset_files(preset_dir: &std::path::Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let Ok(entries) = fs::read_dir(preset_dir) else {
        return files;
    };
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let path = std::path::Path::new(name);
        let is_preset = path.extension().is_some_and(|ext| {
            ext.eq_ignore_ascii_case("vpreset") || ext.eq_ignore_ascii_case("json")
        });
        if is_preset {
            let full_path = preset_dir.join(name);
            if let Some(path_str) = full_path.to_str() {
                let tag = read_preset_tag(&full_path).unwrap_or_else(|| "Presets".to_string());
                files.push((path_str.to_string(), tag));
            }
        }
    }
    files
}

/// Populates fallback sample files when no real files are found.
fn populate_fallback_files() -> Vec<(String, String)> {
    vec![
        ("instruments/PolySynth.vst".into(), "Instruments".into()),
        ("instruments/DrumMachine.vst".into(), "Instruments".into()),
        (
            "instruments/GrandPiano_Sampler.vst".into(),
            "Instruments".into(),
        ),
        (
            "instruments/WavetableSynth.vst".into(),
            "Instruments".into(),
        ),
        ("instruments/AnalogBass.vst".into(), "Instruments".into()),
        ("samples/drums/acoustic_kick.wav".into(), "Drums".into()),
        ("samples/drums/acoustic_snare.wav".into(), "Drums".into()),
        ("samples/drums/hihat_closed.wav".into(), "Drums".into()),
        ("samples/drums/hihat_open.wav".into(), "Drums".into()),
        ("samples/drums/sub_boom.wav".into(), "Drums".into()),
        ("samples/drums/crash_cymbal.wav".into(), "Drums".into()),
        ("samples/synth/analog_bass_C2.wav".into(), "Bass".into()),
        ("samples/synth/fm_pluck_C3.wav".into(), "Synth".into()),
        ("samples/synth/ambient_pad_chord.wav".into(), "Synth".into()),
        ("samples/keys/grand_piano_C3.wav".into(), "Keys".into()),
        (
            "samples/keys/vintage_epiano_chord.wav".into(),
            "Keys".into(),
        ),
        ("samples/loops/drum_break_120bpm.wav".into(), "Loops".into()),
        ("samples/loops/synth_arp_120bpm.wav".into(), "Loops".into()),
        ("samples/loops/guitar_riff_Am.wav".into(), "Loops".into()),
        ("samples/fx/cinematic_impact.wav".into(), "FX".into()),
        ("samples/fx/white_noise_sweep.wav".into(), "FX".into()),
        ("samples/fx/vinyl_crackle.wav".into(), "FX".into()),
        ("samples/vocal/vocal_chop_1.wav".into(), "Vocal".into()),
        ("samples/vocal/vocal_chop_2.wav".into(), "Vocal".into()),
    ]
}

/// Builds the interior content of the file browser (header, search, tags, file list).
fn build_file_browser_content(
    p: &mut ChildSpawnerCommands,
    env: &VutEnvironment,
    all_files: &[(String, String)],
) {
    // Header
    p.spawn((
        Text::new("Browser & Search"),
        TextFont {
            font_size: bevy::text::FontSize::Px(16.0),
            ..default()
        },
        TextColor(Color::WHITE),
        Node {
            margin: UiRect::bottom(Val::Px(10.0)),
            ..default()
        },
    ));

    // Search Bar
    let search_entity = TextInput::new()
        .placeholder("Search files...")
        .width(Val::Percent(100.0))
        .spawn(p, env);

    p.commands()
        .entity(search_entity)
        .insert(FileBrowserSearchMarker);

    // Tags container
    let tags = vec![
        "Instruments",
        "Drums",
        "Kick",
        "Snare",
        "Pad",
        "Synth",
        "Keys",
        "Bass",
        "FX",
        "Loops",
        "Vocal",
        "Presets",
    ];
    p.spawn((Node {
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrap::Wrap,
        width: Val::Percent(100.0),
        margin: UiRect::bottom(Val::Px(10.0)),
        ..default()
    },))
        .with_children(|f| {
            f.spawn((
                Node {
                    padding: UiRect::all(Val::Px(5.0)),
                    margin: UiRect::all(Val::Px(3.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.5, 0.3, 0.3)),
                Interaction::default(),
                FileBrowserFavoritesMarker,
            ))
            .with_children(|t| {
                t.spawn((Text::new("★ Favs"), TextColor(Color::WHITE)));
            });

            for tag in tags {
                let mut tag_cmd = f.spawn((
                    Node {
                        padding: UiRect::all(Val::Px(5.0)),
                        margin: UiRect::all(Val::Px(3.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.3, 0.4, 0.5)),
                    Interaction::default(),
                    FileBrowserTagMarker(tag.to_string()),
                ));
                tag_cmd.with_children(|t| {
                    t.spawn((Text::new(tag), TextColor(Color::WHITE)));
                });
            }
        });

    // File List Container
    p.spawn((
        Node {
            flex_direction: FlexDirection::Column,
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            overflow: Overflow::clip_y(),
            ..default()
        },
        FileBrowserListMarker,
    ))
    .with_children(|list| {
        // Initial population — show all files with their tags
        for (file, tag) in all_files {
            spawn_file_item(list, file);
            // Tag is used for filtering in update_file_browser; log for debugging
            tracing::trace!("Loaded file {file} with tag {tag}");
        }
    });
}

impl Widget for FileBrowser {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        // Scan assets directory for audio files
        let mut base_dir = std::path::PathBuf::from("assets/audio");
        if !base_dir.exists() {
            base_dir = std::path::PathBuf::from("../../assets/audio");
        }
        let mut all_files = scan_audio_files(&base_dir);

        // Scan assets directory for presets
        let mut preset_dir = std::path::PathBuf::from("assets/presets");
        if !preset_dir.exists() {
            preset_dir = std::path::PathBuf::from("../../assets/presets");
        }
        all_files.extend(scan_preset_files(&preset_dir));

        // Fallback if nothing found
        if all_files.is_empty() {
            all_files = populate_fallback_files();
        }

        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(2.0)),
                ..default()
            },
            BorderColor::all(Color::srgb(0.3, 0.3, 0.3)),
            BackgroundColor(Color::srgb(0.1, 0.1, 0.1)),
            FileBrowserState {
                all_files: all_files.clone(),
                current_filter: String::new(),
                current_tag: None,
                favorites: Vec::new(),
                show_favorites: false,
            },
        ));

        self.modifier.apply(&mut cmd);

        let entity = cmd.id();

        cmd.with_children(|p| {
            build_file_browser_content(p, env, &all_files);
        });

        entity
    }
}

fn spawn_file_item(parent: &mut ChildSpawnerCommands, file: &str) {
    let display_name = std::path::Path::new(file)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(file);

    let mut file_cmd = parent.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(30.0),
            margin: UiRect::bottom(Val::Px(5.0)),
            padding: UiRect::all(Val::Px(5.0)),
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(Color::srgb(0.2, 0.2, 0.2)),
        Interaction::default(),
    ));

    let file_path = file.to_string();
    file_cmd.observe(move |trigger: On<PointerClick>, mut commands: Commands| {
        commands.trigger(FileBrowserFileClicked {
            target: trigger.entity,
            file_path: file_path.clone(),
        });
    });

    file_cmd.with_children(|f| {
        f.spawn((
            Text::new(display_name.to_string()),
            TextFont {
                font_size: bevy::text::FontSize::Px(12.0),
                ..default()
            },
            TextColor(Color::WHITE),
        ));
    });

    vut::drag_drop::make_entity_draggable(
        &mut file_cmd,
        AudioClipPayload {
            file_path: file.to_string(),
            start_beat: 0.0,
            duration_beats: 1.0,
        },
    );
}

type TagQueryData = (&'static Interaction, &'static FileBrowserTagMarker);
type TagQueryFilter = (Changed<Interaction>, With<FileBrowserTagMarker>);
type FileBrowserTagQuery<'w, 's> = Query<'w, 's, TagQueryData, TagQueryFilter>;

/// System to update the file browser list based on search and tags.
pub fn update_file_browser(
    mut q_state: Query<&mut FileBrowserState>,
    q_search: Query<&TextInputState, (With<FileBrowserSearchMarker>, Changed<TextInputState>)>,
    q_tags: FileBrowserTagQuery,
    q_fav_btn: Query<&Interaction, (With<FileBrowserFavoritesMarker>, Changed<Interaction>)>,
    mut q_list: Query<(Entity, Option<&Children>), With<FileBrowserListMarker>>,
    mut commands: Commands,
) {
    let mut needs_update = false;

    // Handle search text change
    if let Some(search_state) = q_search.iter().next() {
        for mut state in &mut q_state {
            if state.current_filter != search_state.value {
                state.current_filter.clone_from(&search_state.value);
                needs_update = true;
            }
        }
    }

    // Handle tag clicks
    for (interaction, tag_marker) in q_tags.iter() {
        if *interaction == Interaction::Pressed {
            for mut state in &mut q_state {
                if state.current_tag.as_deref() == Some(&tag_marker.0) {
                    // Deselect tag if already selected
                    state.current_tag = None;
                } else {
                    state.current_tag = Some(tag_marker.0.clone());
                }
                needs_update = true;
            }
        }
    }

    // Handle favorites button clicks
    for interaction in q_fav_btn.iter() {
        if *interaction == Interaction::Pressed {
            for mut state in &mut q_state {
                state.show_favorites = !state.show_favorites;
                needs_update = true;
            }
        }
    }

    if needs_update {
        let Some((list_entity, children_opt)) = q_list.iter_mut().next() else {
            return;
        };

        // Despawn existing children
        if let Some(children) = children_opt {
            for child in children.iter() {
                commands.entity(child).try_despawn();
            }
        }

        // Respawn filtered files
        for state in q_state.iter() {
            let filter = state.current_filter.to_lowercase();

            commands.entity(list_entity).with_children(|parent| {
                for (file, tag) in &state.all_files {
                    let display_name = std::path::Path::new(file)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(file);

                    let matches_search =
                        filter.is_empty() || display_name.to_lowercase().contains(&filter);
                    let matches_tag =
                        state.current_tag.is_none() || state.current_tag.as_ref() == Some(tag);
                    let matches_fav = !state.show_favorites || state.favorites.contains(file);

                    if matches_search && matches_tag && matches_fav {
                        spawn_file_item(parent, file);
                    }
                }
            });
        }
    }
}
