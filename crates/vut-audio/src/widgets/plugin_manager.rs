use std::path::PathBuf;

use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*};
use vut::{
    Interaction,
    environment::VutEnvironment,
    style::HasModifier,
    widget::Widget,
    widgets::text_input::{TextInput, TextInputState},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanStatus {
    Success,
    Failed,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct PluginInfo {
    pub name: String,
    pub category: String,
    pub path: String,
    pub scan_status: ScanStatus,
}

#[derive(Debug, Default)]
pub struct PluginManagerWidget {
    pub plugins: Vec<PluginInfo>,
}

impl PluginManagerWidget {
    #[must_use]
    pub const fn new(plugins: Vec<PluginInfo>) -> Self {
        Self { plugins }
    }
}

#[derive(Component, Debug)]
pub struct PluginManagerState {
    pub all_plugins: Vec<PluginInfo>,
    pub current_filter: String,
    pub current_category: String,
}

#[derive(Component, Debug)]
pub struct PluginManagerListMarker;

#[derive(Component, Debug)]
pub struct PluginManagerSearchMarker;

#[derive(Component, Debug)]
pub struct PluginManagerCategoryMarker(pub String);

fn scan_plugins() -> Vec<PluginInfo> {
    let mut search_paths = vec![
        PathBuf::from("/usr/lib/clap"),
        PathBuf::from("/usr/local/lib/clap"),
        PathBuf::from("/usr/lib/vst3"),
        PathBuf::from("/usr/local/lib/vst3"),
    ];

    #[cfg(windows)]
    {
        if let Some(common_pf) = std::env::var_os("CommonProgramFiles") {
            let base = PathBuf::from(common_pf);
            search_paths.push(base.join("CLAP"));
            search_paths.push(base.join("VST3"));
        }
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            let base = PathBuf::from(local_app_data)
                .join("Programs")
                .join("Common");
            search_paths.push(base.join("CLAP"));
            search_paths.push(base.join("VST3"));
        }
    }

    #[cfg(target_os = "macos")]
    {
        search_paths.push(PathBuf::from("/Library/Audio/Plug-Ins/CLAP"));
        search_paths.push(PathBuf::from("/Library/Audio/Plug-Ins/VST3"));
    }

    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home_dir = PathBuf::from(home);
        search_paths.push(home_dir.join(".clap"));
        search_paths.push(home_dir.join(".vst3"));
        #[cfg(target_os = "macos")]
        {
            search_paths.push(home_dir.join("Library/Audio/Plug-Ins/CLAP"));
            search_paths.push(home_dir.join("Library/Audio/Plug-Ins/VST3"));
        }
    }
    if let Some(clap_path) = std::env::var_os("CLAP_PATH") {
        search_paths.extend(std::env::split_paths(&clap_path));
    }
    if let Some(vst3_path) = std::env::var_os("VST3_PATH") {
        search_paths.extend(std::env::split_paths(&vst3_path));
    }
    scan_plugins_in_paths(&search_paths)
}

fn scan_plugins_in_paths(search_paths: &[PathBuf]) -> Vec<PluginInfo> {
    let mut plugins = Vec::new();
    for path in search_paths {
        match std::fs::read_dir(path) {
            Ok(entries) => {
                for entry in entries.flatten() {
                    let p = entry.path();
                    let ext = p.extension().and_then(|e| e.to_str());
                    if ext == Some("clap") || ext == Some("vst3") {
                        let Some(name) = p.file_name().and_then(|s| s.to_str()).map(str::to_owned)
                        else {
                            tracing::warn!(
                                path = %p.display(),
                                "Skipping plugin entry with non-UTF-8 filename"
                            );
                            continue;
                        };
                        let category = if ext == Some("clap") { "CLAP" } else { "VST3" };
                        plugins.push(PluginInfo {
                            name,
                            category: category.to_string(),
                            path: p.to_string_lossy().to_string(),
                            scan_status: ScanStatus::Success,
                        });
                    }
                }
            }
            Err(err) => {
                tracing::debug!(path = %path.display(), "Skipping unreadable plugin dir: {err}");
            }
        }
    }
    plugins
}

impl Widget for PluginManagerWidget {
    fn spawn(self, parent: &mut ChildSpawnerCommands, env: &VutEnvironment) -> Entity {
        let scanned_plugins = if self.plugins.is_empty() {
            scan_plugins()
        } else {
            self.plugins
        };
        let mut cmd = parent.spawn((
            Node {
                flex_direction: FlexDirection::Column,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.15, 0.15, 0.15)),
            PluginManagerState {
                all_plugins: scanned_plugins.clone(),
                current_filter: String::new(),
                current_category: "All".to_string(),
            },
        ));

        let entity = cmd.id();

        cmd.with_children(|p| {
            // Header
            p.spawn((Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                margin: UiRect::bottom(Val::Px(10.0)),
                ..default()
            },))
                .with_children(|header| {
                    header.spawn((Text::new("Plugin Manager"), TextColor(Color::WHITE)));
                });

            // Search Bar
            let search_entity = TextInput::new()
                .placeholder("Search plugins...")
                .width(Val::Percent(100.0))
                .spawn(p, env);

            p.commands()
                .entity(search_entity)
                .insert(PluginManagerSearchMarker);

            // Categories and list
            p.spawn((Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                margin: UiRect::top(Val::Px(10.0)),
                ..default()
            },))
                .with_children(|content| {
                    // Categories
                    content
                        .spawn((Node {
                            flex_direction: FlexDirection::Column,
                            width: Val::Percent(30.0),
                            margin: UiRect::right(Val::Px(10.0)),
                            ..default()
                        },))
                        .with_children(|cats| {
                            let mut categories = vec!["All".to_string()];
                            for plugin in &scanned_plugins {
                                if !categories.contains(&plugin.category) {
                                    categories.push(plugin.category.clone());
                                }
                            }
                            for cat in categories {
                                cats.spawn((
                                    Node {
                                        padding: UiRect::all(Val::Px(5.0)),
                                        margin: UiRect::bottom(Val::Px(2.0)),
                                        ..default()
                                    },
                                    BackgroundColor(Color::srgb(0.2, 0.2, 0.2)),
                                    Interaction::default(),
                                    PluginManagerCategoryMarker(cat.clone()),
                                ))
                                .with_children(|c| {
                                    c.spawn((
                                        Text::new(cat),
                                        TextColor(Color::srgb(0.8, 0.8, 0.8)),
                                    ));
                                });
                            }
                        });

                    // Plugins List
                    content
                        .spawn((
                            Node {
                                flex_direction: FlexDirection::Column,
                                width: Val::Percent(70.0),
                                height: Val::Percent(100.0),
                                overflow: Overflow::clip_y(),
                                ..default()
                            },
                            PluginManagerListMarker,
                        ))
                        .with_children(|list| {
                            // Initial population
                            for plugin in &scanned_plugins {
                                spawn_plugin_item(
                                    list,
                                    &plugin.name,
                                    &plugin.category,
                                    &plugin.path,
                                    &plugin.scan_status,
                                );
                            }
                        });
                });
        });

        entity
    }
}

#[derive(Component, Debug)]
pub struct PluginCpuLabel(pub String);

#[derive(Debug, Clone)]
pub struct InstantiatePluginEvent {
    pub path: String,
}
impl bevy::prelude::Message for InstantiatePluginEvent {}

#[derive(Component, Debug)]
pub struct PluginItemMarker(pub String);

fn spawn_plugin_item(
    parent: &mut ChildSpawnerCommands,
    name: &str,
    type_: &str,
    path: &str,
    status: &ScanStatus,
) {
    let status_str = match status {
        ScanStatus::Success => "OK",
        ScanStatus::Failed => "Failed",
        ScanStatus::Unknown => "???",
    };
    let status_color = match status {
        ScanStatus::Success => Color::srgb(0.0, 1.0, 0.0),
        ScanStatus::Failed => Color::srgb(1.0, 0.0, 0.0),
        ScanStatus::Unknown => Color::srgb(0.5, 0.5, 0.5),
    };

    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(5.0)),
                margin: UiRect::bottom(Val::Px(2.0)),
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            },
            BackgroundColor(Color::srgb(0.25, 0.25, 0.25)),
            Interaction::default(),
            PluginItemMarker(path.to_string()),
        ))
        .with_children(|f| {
            f.spawn((Text::new(name.to_string()), TextColor(Color::WHITE)));
            f.spawn((
                Text::new(type_.to_string()),
                TextColor(Color::srgb(0.5, 0.5, 0.5)),
            ));
            f.spawn((Text::new(status_str), TextColor(status_color)));
            // CPU Label
            f.spawn((
                Text::new("0.0% CPU"),
                TextFont {
                    font_size: bevy::text::FontSize::Px(10.0),
                    ..default()
                },
                TextColor(Color::srgb(0.5, 0.5, 0.5)),
                Node {
                    margin: UiRect::left(Val::Auto),
                    ..default()
                },
                PluginCpuLabel(path.to_string()),
            ));
        });
}

fn despawn_recursive(entity: Entity, commands: &mut Commands, children_query: &Query<&Children>) {
    if let Ok(children) = children_query.get(entity) {
        for child in children.iter() {
            despawn_recursive(child, commands, children_query);
        }
    }
    commands.entity(entity).try_despawn();
}

type CatQueryData = (&'static Interaction, &'static PluginManagerCategoryMarker);
type CatQueryFilter = (Changed<Interaction>, With<PluginManagerCategoryMarker>);
type PluginManagerCatQuery<'w, 's> = Query<'w, 's, CatQueryData, CatQueryFilter>;

#[derive(bevy::ecs::system::SystemParam)]
pub struct PluginManagerParams<'w, 's> {
    q_state: Query<'w, 's, &'static mut PluginManagerState>,
    q_search: Query<
        'w,
        's,
        &'static TextInputState,
        (With<PluginManagerSearchMarker>, Changed<TextInputState>),
    >,
    q_cats: PluginManagerCatQuery<'w, 's>,
    q_list: Query<'w, 's, (Entity, Option<&'static Children>), With<PluginManagerListMarker>>,
    q_children: Query<'w, 's, &'static Children>,
    commands: Commands<'w, 's>,
    ev_writer: MessageWriter<'w, InstantiatePluginEvent>,
    q_items: Query<'w, 's, (&'static Interaction, &'static PluginItemMarker), Changed<Interaction>>,
}

impl std::fmt::Debug for PluginManagerParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginManagerParams")
            .finish_non_exhaustive()
    }
}

pub fn update_plugin_manager(params: PluginManagerParams) {
    let mut q_state = params.q_state;
    let q_search = params.q_search;
    let q_cats = params.q_cats;
    let mut q_list = params.q_list;
    let q_children = params.q_children;
    let mut commands = params.commands;
    let mut ev_writer = params.ev_writer;
    let q_items = params.q_items;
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

    // Handle category clicks
    for (interaction, cat_marker) in q_cats.iter() {
        if *interaction == Interaction::Pressed {
            for mut state in &mut q_state {
                if state.current_category != cat_marker.0 {
                    state.current_category.clone_from(&cat_marker.0);
                    needs_update = true;
                }
            }
        }
    }

    // Handle item clicks
    for (interaction, marker) in q_items.iter() {
        if *interaction == Interaction::Pressed {
            ev_writer.write(InstantiatePluginEvent {
                path: marker.0.clone(),
            });
        }
    }

    if needs_update {
        let Some((list_entity, children_opt)) = q_list.iter_mut().next() else {
            return;
        };

        // Despawn existing children
        if let Some(children) = children_opt {
            for child in children.iter() {
                despawn_recursive(child, &mut commands, &q_children);
            }
        }

        // Respawn filtered plugins
        for state in q_state.iter() {
            let filter = state.current_filter.to_lowercase();
            let category = &state.current_category;

            commands.entity(list_entity).with_children(|parent| {
                for plugin in &state.all_plugins {
                    let matches_search =
                        filter.is_empty() || plugin.name.to_lowercase().contains(&filter);
                    let matches_cat = category == "All" || category == &plugin.category;

                    if matches_search && matches_cat {
                        spawn_plugin_item(
                            parent,
                            &plugin.name,
                            &plugin.category,
                            &plugin.path,
                            &plugin.scan_status,
                        );
                    }
                }
            });
        }
    }
}

/// Reported real-time CPU load percentages (`0.0..=100.0`) keyed by plugin path.
#[derive(Resource, Debug, Default, Clone)]
pub struct PluginCpuMetrics {
    pub loads_by_path: std::collections::HashMap<String, f32>,
}

/// System to update plugin CPU usage stats from real reported metrics without per-frame heap churn.
pub fn update_plugin_cpu_stats(
    mut q_labels: Query<(&mut Text, &PluginCpuLabel)>,
    metrics: Option<Res<PluginCpuMetrics>>,
    mut scratch: Local<String>,
) {
    use core::fmt::Write as _;

    if let Some(metrics) = metrics {
        let metrics_changed = metrics.is_changed();
        for (mut text, label) in &mut q_labels {
            if !metrics_changed && !text.as_ref().0.is_empty() {
                continue;
            }
            let cpu_pct = metrics
                .loads_by_path
                .get(&label.0)
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
                .max(0.0);
            scratch.clear();
            match write!(&mut *scratch, "{cpu_pct:.1}% CPU") {
                Ok(()) => {
                    if text.as_ref().0 != *scratch {
                        text.0.clone_from(&scratch);
                    }
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to format plugin CPU label");
                }
            }
        }
    } else {
        for (mut text, _) in &mut q_labels {
            if text.as_ref().0.is_empty() {
                text.0.push_str("0.0% CPU");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;

    use super::*;

    #[test]
    fn test_scan_plugins() {
        let temp_dir = tempfile::tempdir().unwrap();
        let clap_dir = temp_dir.path().join("clap");
        std::fs::create_dir(&clap_dir).unwrap();

        let plugin_path = clap_dir.join("test_plugin.clap");
        File::create(&plugin_path).unwrap();

        let plugins = scan_plugins_in_paths(&[clap_dir]);

        // Verify
        let found = plugins.iter().any(|p| p.name == "test_plugin.clap");
        assert!(found, "Plugin not found in scan");
    }

    #[test]
    fn test_update_plugin_cpu_stats_uses_reported_metrics_without_sine_jitter() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_systems(Update, update_plugin_cpu_stats);

        let entity = app
            .world_mut()
            .spawn((
                Text::new("0.0% CPU"),
                PluginCpuLabel("/plugins/synth.clap".to_string()),
            ))
            .id();

        let mut metrics = PluginCpuMetrics::default();
        metrics
            .loads_by_path
            .insert("/plugins/synth.clap".to_string(), 4.2);
        app.insert_resource(metrics);

        app.update();
        assert_eq!(app.world().get::<Text>(entity).unwrap().0, "4.2% CPU");

        // Subsequent updates at later timestamps must remain deterministic (zero sine jitter).
        app.update();
        assert_eq!(app.world().get::<Text>(entity).unwrap().0, "4.2% CPU");
    }
}
