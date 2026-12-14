//! Plugin Scanner / Browser System
//!
//! Discovers and catalogs installed audio plugins (VST3, CLAP, AU, LV2)
//! across standard system paths. Results are cached in a JSON database
//! file for fast startup, with incremental rescanning based on file
//! modification times.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::SystemTime,
};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Supported plugin formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PluginFormat {
    /// Steinberg VST3 plugin format.
    VST3,
    /// CLAP (Clever Audio Plugin) format.
    CLAP,
    /// Apple Audio Unit format (macOS only).
    AU,
    /// Linux LV2 plugin format.
    LV2,
}

impl std::fmt::Display for PluginFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::VST3 => write!(f, "VST3"),
            Self::CLAP => write!(f, "CLAP"),
            Self::AU => write!(f, "AU"),
            Self::LV2 => write!(f, "LV2"),
        }
    }
}

/// Information about a discovered plugin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginInfo {
    /// Human-readable name of the plugin.
    pub name: String,
    /// Vendor or manufacturer of the plugin.
    pub vendor: String,
    /// Version string of the plugin.
    pub version: String,
    /// Plugin format (VST3, CLAP, AU, LV2).
    pub format: PluginFormat,
    /// Path to the plugin file or bundle on disk.
    pub path: PathBuf,
    /// Category (e.g. "Instrument", "Effect", "Analyzer").
    pub category: String,
    /// Number of audio input channels.
    pub num_audio_inputs: u32,
    /// Number of audio output channels.
    pub num_audio_outputs: u32,
    /// Whether the plugin provides a GUI.
    pub has_gui: bool,
}

/// A cached entry for incremental rescanning.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedPluginEntry {
    /// Plugin info extracted during the last scan.
    info: PluginInfo,
    /// File modification time when last scanned (seconds since epoch).
    modified_secs: u64,
}

/// Persistent plugin cache stored as JSON.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PluginCache {
    /// Map from plugin file path to cached entry.
    entries: HashMap<PathBuf, CachedPluginEntry>,
}

/// Current state of the background scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScanState {
    /// No scan is running or has been requested.
    #[default]
    Idle,
    /// A scan is in progress.
    Scanning,
    /// The last scan completed successfully.
    Complete,
}

/// Shared scan results, protected by a mutex for cross-thread access.
#[derive(Debug, Clone, Default)]
struct ScanResults {
    /// All discovered plugins.
    plugins: Vec<PluginInfo>,
    /// Current scan state.
    state: ScanState,
}

/// Bevy resource that holds the plugin scanner state.
#[derive(Resource, Debug, Clone)]
pub struct PluginScannerResource {
    /// Thread-safe shared scan results.
    results: Arc<Mutex<ScanResults>>,
}

impl Default for PluginScannerResource {
    fn default() -> Self {
        Self {
            results: Arc::new(Mutex::new(ScanResults::default())),
        }
    }
}

impl PluginScannerResource {
    /// Returns the current scan state.
    #[must_use]
    pub fn scan_state(&self) -> ScanState {
        self.results.lock().map_or(ScanState::Idle, |r| r.state)
    }

    /// Returns a snapshot of all discovered plugins.
    #[must_use]
    pub fn plugins(&self) -> Vec<PluginInfo> {
        match self.results.lock() {
            Ok(r) => r.plugins.clone(),
            Err(poisoned) => {
                warn!("Plugin scanner mutex poisoned; recovering cached plugin list");
                poisoned.into_inner().plugins.clone()
            }
        }
    }
}

/// Returns the default cache file path (`~/.tona/plugin_cache.json`).
fn default_cache_path() -> Option<PathBuf> {
    home_dir().map(|home| home.join(".tona").join("plugin_cache.json"))
}

/// Returns the user's home directory via environment variables,
/// avoiding a dependency on the `dirs` / `dirs-next` crate.
fn home_dir() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
}

#[cfg(target_os = "windows")]
const WINDOWS_COMMON_PROGRAM_FILES_ENV: &str = "CommonProgramFiles";
#[cfg(target_os = "windows")]
const WINDOWS_DEFAULT_COMMON_PROGRAM_FILES: &str = r"C:\Program Files\Common Files";
#[cfg(target_os = "windows")]
const WINDOWS_LOCAL_APP_DATA_ENV: &str = "LOCALAPPDATA";
#[cfg(target_os = "windows")]
const WINDOWS_PROGRAMS_DIR: &str = "Programs";
#[cfg(target_os = "windows")]
const WINDOWS_COMMON_DIR: &str = "Common";

/// Appends standard Windows `CommonProgramFiles` and `LOCALAPPDATA` plugin directories.
#[cfg(target_os = "windows")]
fn push_windows_plugin_paths(paths: &mut Vec<PathBuf>, format_subdir: &str) {
    let common = std::env::var_os(WINDOWS_COMMON_PROGRAM_FILES_ENV).map_or_else(
        || PathBuf::from(WINDOWS_DEFAULT_COMMON_PROGRAM_FILES),
        PathBuf::from,
    );
    paths.push(common.join(format_subdir));
    if let Some(local_app_data) = std::env::var_os(WINDOWS_LOCAL_APP_DATA_ENV) {
        paths.push(
            PathBuf::from(local_app_data)
                .join(WINDOWS_PROGRAMS_DIR)
                .join(WINDOWS_COMMON_DIR)
                .join(format_subdir),
        );
    }
}

/// Returns the standard search directories for a given plugin format.
fn standard_paths(format: PluginFormat) -> Vec<PathBuf> {
    let home = home_dir();
    let mut paths = Vec::new();

    match format {
        PluginFormat::VST3 => {
            if let Some(ref h) = home {
                paths.push(h.join(".vst3"));
            }
            #[cfg(target_os = "linux")]
            paths.push(PathBuf::from("/usr/lib/vst3"));
            #[cfg(target_os = "windows")]
            push_windows_plugin_paths(&mut paths, "VST3");
            #[cfg(target_os = "macos")]
            {
                paths.push(PathBuf::from("/Library/Audio/Plug-Ins/VST3"));
                if let Some(ref h) = home {
                    paths.push(h.join("Library/Audio/Plug-Ins/VST3"));
                }
            }
        }
        PluginFormat::CLAP => {
            if let Some(ref h) = home {
                paths.push(h.join(".clap"));
            }
            #[cfg(target_os = "linux")]
            paths.push(PathBuf::from("/usr/lib/clap"));
            #[cfg(target_os = "windows")]
            push_windows_plugin_paths(&mut paths, "CLAP");
            #[cfg(target_os = "macos")]
            {
                paths.push(PathBuf::from("/Library/Audio/Plug-Ins/CLAP"));
                if let Some(ref h) = home {
                    paths.push(h.join("Library/Audio/Plug-Ins/CLAP"));
                }
            }
        }
        PluginFormat::AU => {
            #[cfg(target_os = "macos")]
            {
                paths.push(PathBuf::from("/Library/Audio/Plug-Ins/Components"));
                if let Some(ref h) = home {
                    paths.push(h.join("Library/Audio/Plug-Ins/Components"));
                }
            }
        }
        PluginFormat::LV2 => {
            if let Some(ref h) = home {
                paths.push(h.join(".lv2"));
            }
            #[cfg(target_os = "linux")]
            paths.push(PathBuf::from("/usr/lib/lv2"));
        }
    }

    paths
}

/// File extension used for a given plugin format.
const fn extension_for_format(format: PluginFormat) -> &'static str {
    match format {
        PluginFormat::VST3 => "vst3",
        PluginFormat::CLAP => "clap",
        PluginFormat::AU => "component",
        PluginFormat::LV2 => "lv2",
    }
}

/// Recursively discover plugin files in a directory matching the given extension.
fn discover_plugin_files(dir: &Path, extension: &str) -> Vec<PathBuf> {
    let mut results = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return results;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // Plugin bundles (e.g. `.vst3` or `.component`) are directories
            if path
                .extension()
                .is_some_and(|e| e.to_str() == Some(extension))
            {
                results.push(path);
            } else {
                results.extend(discover_plugin_files(&path, extension));
            }
        } else if path
            .extension()
            .is_some_and(|e| e.to_str() == Some(extension))
        {
            results.push(path);
        }
    }
    results
}

/// Default timeout per plugin when probing metadata via an isolated out-of-process host daemon.
const OOP_SCAN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Resolves the companion out-of-process host daemon executable for `format`, if installed.
fn resolve_scanner_daemon_binary(
    format: PluginFormat,
) -> Option<(
    PathBuf,
    audio_engine::modules::plugin_host_common::PluginFormat,
)> {
    use audio_engine::modules::plugin_host_common::PluginFormat as EngineFormat;

    let (bin_stem, engine_fmt) = match format {
        PluginFormat::CLAP => ("tonband-clap-host", EngineFormat::Clap),
        PluginFormat::VST3 => ("tonband-plugin-host", EngineFormat::Vst3),
        PluginFormat::AU => ("tonband-au-host", EngineFormat::Au),
        PluginFormat::LV2 => return None,
    };
    let bin_name = format!("{bin_stem}{}", std::env::consts::EXE_SUFFIX);

    if let Some(dir) = std::env::var_os("TONBAND_PLUGIN_DAEMON_DIR") {
        let candidate = PathBuf::from(dir).join(&bin_name);
        if candidate.is_file() {
            return Some((candidate, engine_fmt));
        }
    }
    match std::env::current_exe() {
        Ok(exe) => {
            if let Some(parent) = exe.parent() {
                let sibling = parent.join(&bin_name);
                if sibling.is_file() {
                    return Some((sibling, engine_fmt));
                }
            }
        }
        Err(err) => {
            bevy::log::debug!("Could not inspect current_exe for OOP plugin scanner daemon: {err}");
        }
    }
    None
}

/// Extract metadata for a plugin from its path and format.
///
/// When the corresponding isolated out-of-process host daemon (`tonband-clap-host`,
/// `tonband-plugin-host`, `tonband-au-host`) is available next to the executable or in
/// `TONBAND_PLUGIN_DAEMON_DIR`, probes the plugin inside a crash-isolated subprocess via
/// [`audio_engine::modules::plugin_host_common::scan_plugin_out_of_process`]. Falls back
/// cleanly to filename-derived metadata when no daemon is present or for uncompiled stubs.
fn extract_plugin_info(path: &Path, format: PluginFormat) -> PluginInfo {
    let stem = path
        .file_stem()
        // NOLINT: Path::file_stem is only None for paths ending in `..`; scanned plugin files always have a stem, so the empty fallback is unreachable
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();

    if path.exists()
        && let Some((daemon_bin, engine_fmt)) = resolve_scanner_daemon_binary(format)
    {
        match audio_engine::modules::plugin_host_common::scan_plugin_out_of_process(
            &daemon_bin,
            engine_fmt,
            path,
            OOP_SCAN_TIMEOUT,
        ) {
            Ok(meta) if meta.errors.is_empty() && !meta.name.is_empty() => {
                return PluginInfo {
                    name: meta.name,
                    vendor: if meta.vendor.is_empty() {
                        String::from("Unknown")
                    } else {
                        meta.vendor
                    },
                    version: if meta.version.is_empty() {
                        String::from("0.0.0")
                    } else {
                        meta.version
                    },
                    format,
                    path: path.to_path_buf(),
                    category: if meta.category.is_empty() {
                        String::from("Unknown")
                    } else {
                        meta.category
                    },
                    num_audio_inputs: meta.audio_inputs as u32,
                    num_audio_outputs: meta.audio_outputs as u32,
                    has_gui: meta.has_gui,
                };
            }
            Ok(_) => {}
            Err(err) => {
                bevy::log::debug!(
                    "Out-of-process scan fallback for {} ({format}): {err}",
                    path.display()
                );
            }
        }
    }

    PluginInfo {
        name: stem,
        vendor: String::from("Unknown"),
        version: String::from("0.0.0"),
        format,
        path: path.to_path_buf(),
        category: String::from("Unknown"),
        num_audio_inputs: 2,
        num_audio_outputs: 2,
        has_gui: false,
    }
}

/// Get the modification time of a file in seconds since the Unix epoch.
fn file_modified_secs(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .and_then(|t| {
            t.duration_since(SystemTime::UNIX_EPOCH)
                .map_err(std::io::Error::other)
        })
        .map_or(0, |d| d.as_secs())
}

/// Load the plugin cache from disk.
///
/// A missing cache file is the normal first-run case and is silently treated
/// as an empty cache. Read errors and corrupt JSON are logged and also fall
/// back to an empty cache so a bad cache never blocks startup.
fn load_cache(path: &Path) -> PluginCache {
    match std::fs::read_to_string(path) {
        Ok(contents) => serde_json::from_str(&contents).unwrap_or_else(|e| {
            bevy::log::warn!("Plugin cache {} is corrupt, ignoring: {e}", path.display());
            PluginCache::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => PluginCache::default(),
        Err(e) => {
            bevy::log::warn!("Failed to read plugin cache {}: {e}", path.display());
            PluginCache::default()
        }
    }
}

/// Save the plugin cache to disk, creating parent directories as needed.
fn save_cache(path: &Path, cache: &PluginCache) {
    if let Some(Err(e)) = path.parent().map(std::fs::create_dir_all) {
        bevy::log::warn!("Failed to create plugin cache directory: {e}");
        return;
    }
    match serde_json::to_string_pretty(cache) {
        Ok(json) => {
            if let Err(e) = std::fs::write(path, json) {
                bevy::log::warn!("Failed to write plugin cache: {e}");
            }
        }
        Err(e) => {
            bevy::log::warn!("Failed to serialize plugin cache: {e}");
        }
    }
}

/// Scan a single plugin format in the given directories, using the cache
/// for incremental scanning.
fn scan_format_in_dirs(
    format: PluginFormat,
    dirs: &[PathBuf],
    cache: &mut PluginCache,
) -> Vec<PluginInfo> {
    let ext = extension_for_format(format);
    let mut results = Vec::new();

    for dir in dirs {
        let files = discover_plugin_files(dir, ext);
        for file in files {
            let mod_secs = file_modified_secs(&file);

            // Check cache for incremental scan
            if let Some(cached) = cache
                .entries
                .get(&file)
                .filter(|c| c.modified_secs == mod_secs)
            {
                results.push(cached.info.clone());
                continue;
            }

            let info = extract_plugin_info(&file, format);
            cache.entries.insert(
                file,
                CachedPluginEntry {
                    info: info.clone(),
                    modified_secs: mod_secs,
                },
            );
            results.push(info);
        }
    }

    results
}

/// Scan all plugins of a specific format in its standard directories.
pub fn scan_format(format: PluginFormat) -> Vec<PluginInfo> {
    let dirs = standard_paths(format);
    let cache_path = default_cache_path();
    let mut cache = cache_path
        .as_deref()
        .map_or_else(Default::default, load_cache);

    let results = scan_format_in_dirs(format, &dirs, &mut cache);

    if let Some(ref cp) = cache_path {
        save_cache(cp, &cache);
    }

    results
}

/// Scan all supported plugin formats across all standard directories.
pub fn scan_all() -> Vec<PluginInfo> {
    let formats = [
        PluginFormat::VST3,
        PluginFormat::CLAP,
        PluginFormat::AU,
        PluginFormat::LV2,
    ];

    let cache_path = default_cache_path();
    let mut cache = cache_path
        .as_deref()
        .map_or_else(Default::default, load_cache);

    let mut all_plugins = Vec::new();
    for format in formats {
        let dirs = standard_paths(format);
        all_plugins.extend(scan_format_in_dirs(format, &dirs, &mut cache));
    }

    if let Some(ref cp) = cache_path {
        save_cache(cp, &cache);
    }

    all_plugins
}

/// Scan all plugins in a specific set of directories (useful for testing).
#[must_use]
pub fn scan_directories(dirs: &[PathBuf], format: PluginFormat) -> Vec<PluginInfo> {
    let mut cache = PluginCache::default();
    scan_format_in_dirs(format, dirs, &mut cache)
}

/// Kicks off a background scan of all plugin formats.
/// Does not block the calling thread.
pub fn scan_all_async(resource: &PluginScannerResource) {
    let results = resource.results.clone();
    // NOLINT: a poisoned results mutex only occurs after a prior panic; skipping this state update is the safe degraded behavior
    if let Ok(mut r) = results.lock() {
        r.state = ScanState::Scanning;
    }

    std::thread::spawn(move || {
        let plugins = scan_all();
        // NOLINT: a poisoned results mutex only occurs after a prior panic; skipping this state update is the safe degraded behavior
        if let Ok(mut r) = results.lock() {
            r.plugins = plugins;
            r.state = ScanState::Complete;
        }
    });
}

/// Bevy system that polls for scan completion and logs the result.
pub fn poll_scan_completion(scanner: Res<PluginScannerResource>) {
    if scanner.scan_state() == ScanState::Complete {
        let count = scanner.plugins().len();
        if count > 0 {
            bevy::log::info!("Plugin scan complete: {count} plugins found");
        }
    }
}

/// Bevy plugin that adds the plugin scanner resource and systems.
#[derive(Debug)]
pub struct PluginScannerPlugin;

impl Plugin for PluginScannerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PluginScannerResource>()
            .add_systems(Update, poll_scan_completion);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// Helper to create a mock plugin directory structure.
    fn create_mock_plugin_dir(base: &Path, plugins: &[(&str, &str)]) {
        for (name, ext) in plugins {
            let plugin_path = base.join(format!("{name}.{ext}"));
            if *ext == "vst3" || *ext == "component" {
                // These are typically directories (bundles)
                fs::create_dir_all(&plugin_path).expect("Failed to create mock plugin dir");
                // Create a marker file inside the bundle
                fs::write(plugin_path.join("Contents"), "mock").expect("Failed to write marker");
            } else {
                fs::write(&plugin_path, "mock_plugin_binary").expect("Failed to write mock plugin");
            }
        }
    }

    #[test]
    fn test_discover_vst3_plugins() {
        let tmp = tempfile::tempdir().expect("Failed to create temp dir");
        create_mock_plugin_dir(
            tmp.path(),
            &[("Reverb", "vst3"), ("Delay", "vst3"), ("NotAPlugin", "txt")],
        );

        let found = discover_plugin_files(tmp.path(), "vst3");
        assert_eq!(found.len(), 2);
        assert!(found.iter().any(|p| p.file_stem().unwrap() == "Reverb"));
        assert!(found.iter().any(|p| p.file_stem().unwrap() == "Delay"));
    }

    #[test]
    fn test_discover_clap_plugins() {
        let tmp = tempfile::tempdir().expect("Failed to create temp dir");
        create_mock_plugin_dir(
            tmp.path(),
            &[("Synth", "clap"), ("Comp", "clap"), ("Readme", "md")],
        );

        let found = discover_plugin_files(tmp.path(), "clap");
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn test_discover_nested_plugins() {
        let tmp = tempfile::tempdir().expect("Failed to create temp dir");
        let sub = tmp.path().join("vendor");
        fs::create_dir_all(&sub).expect("Failed to create subdir");
        create_mock_plugin_dir(&sub, &[("NestedPlugin", "clap")]);

        let found = discover_plugin_files(tmp.path(), "clap");
        assert_eq!(found.len(), 1);
        assert!(
            found[0]
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .contains("NestedPlugin")
        );
    }

    #[test]
    fn test_extract_plugin_info() {
        let path = PathBuf::from("/some/path/MyCoolPlugin.vst3");
        let info = extract_plugin_info(&path, PluginFormat::VST3);
        assert_eq!(info.name, "MyCoolPlugin");
        assert_eq!(info.format, PluginFormat::VST3);
        assert_eq!(info.path, path);
        assert_eq!(info.num_audio_inputs, 2);
        assert_eq!(info.num_audio_outputs, 2);
    }

    #[test]
    fn test_scan_directories_empty() {
        let tmp = tempfile::tempdir().expect("Failed to create temp dir");
        let results = scan_directories(&[tmp.path().to_path_buf()], PluginFormat::VST3);
        assert_eq!(results.len(), 0);
    }

    #[test]
    fn test_scan_directories_finds_plugins() {
        let tmp = tempfile::tempdir().expect("Failed to create temp dir");
        create_mock_plugin_dir(tmp.path(), &[("PlugA", "clap"), ("PlugB", "clap")]);

        let results = scan_directories(&[tmp.path().to_path_buf()], PluginFormat::CLAP);
        assert_eq!(results.len(), 2);
        assert!(results.iter().any(|p| p.name == "PlugA"));
        assert!(results.iter().any(|p| p.name == "PlugB"));
    }

    #[test]
    fn test_cache_incremental_scan() {
        let tmp = tempfile::tempdir().expect("Failed to create temp dir");
        create_mock_plugin_dir(tmp.path(), &[("Cached", "clap")]);

        let mut cache = PluginCache::default();
        let dirs = [tmp.path().to_path_buf()];

        // First scan should populate cache
        let first = scan_format_in_dirs(PluginFormat::CLAP, &dirs, &mut cache);
        assert_eq!(first.len(), 1);
        assert_eq!(cache.entries.len(), 1);

        // Second scan should use cached entry (same mod time)
        let second = scan_format_in_dirs(PluginFormat::CLAP, &dirs, &mut cache);
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].name, "Cached");
    }

    #[test]
    fn test_cache_save_and_load() {
        let tmp = tempfile::tempdir().expect("Failed to create temp dir");
        let cache_file = tmp.path().join("cache.json");

        let mut cache = PluginCache::default();
        cache.entries.insert(
            PathBuf::from("/test/Plugin.clap"),
            CachedPluginEntry {
                info: PluginInfo {
                    name: "TestPlugin".into(),
                    vendor: "TestVendor".into(),
                    version: "1.0.0".into(),
                    format: PluginFormat::CLAP,
                    path: PathBuf::from("/test/Plugin.clap"),
                    category: "Effect".into(),
                    num_audio_inputs: 2,
                    num_audio_outputs: 2,
                    has_gui: true,
                },
                modified_secs: 12345,
            },
        );

        save_cache(&cache_file, &cache);
        let loaded = load_cache(&cache_file);
        assert_eq!(loaded.entries.len(), 1);
        let entry = loaded.entries.get(Path::new("/test/Plugin.clap")).unwrap();
        assert_eq!(entry.info.name, "TestPlugin");
        assert_eq!(entry.modified_secs, 12345);
    }

    #[test]
    fn test_standard_paths_vst3() {
        let paths = standard_paths(PluginFormat::VST3);
        // Should always include at least the home-relative path (if HOME is set)
        if home_dir().is_some() {
            assert!(paths.iter().any(|p| p.ends_with(".vst3")));
        }
    }

    #[test]
    fn test_standard_paths_clap() {
        let paths = standard_paths(PluginFormat::CLAP);
        if home_dir().is_some() {
            assert!(paths.iter().any(|p| p.ends_with(".clap")));
        }
    }

    #[test]
    fn test_plugin_format_display() {
        assert_eq!(format!("{}", PluginFormat::VST3), "VST3");
        assert_eq!(format!("{}", PluginFormat::CLAP), "CLAP");
        assert_eq!(format!("{}", PluginFormat::AU), "AU");
        assert_eq!(format!("{}", PluginFormat::LV2), "LV2");
    }

    #[test]
    fn test_extension_for_format() {
        assert_eq!(extension_for_format(PluginFormat::VST3), "vst3");
        assert_eq!(extension_for_format(PluginFormat::CLAP), "clap");
        assert_eq!(extension_for_format(PluginFormat::AU), "component");
        assert_eq!(extension_for_format(PluginFormat::LV2), "lv2");
    }

    #[test]
    fn test_scanner_resource_default() {
        let scanner = PluginScannerResource::default();
        assert_eq!(scanner.scan_state(), ScanState::Idle);
        assert_eq!(scanner.plugins().len(), 0);
    }

    #[test]
    fn test_scan_all_async() {
        let scanner = PluginScannerResource::default();
        scan_all_async(&scanner);
        // The scan runs in a background thread — just verify it transitions to Scanning
        // (it may complete instantly since system paths likely don't exist in test env)
        std::thread::sleep(std::time::Duration::from_millis(100));
        let state = scanner.scan_state();
        assert!(state == ScanState::Scanning || state == ScanState::Complete);
    }

    #[test]
    fn test_discover_empty_directory() {
        let tmp = tempfile::tempdir().expect("Failed to create temp dir");
        let found = discover_plugin_files(tmp.path(), "vst3");
        assert_eq!(found.len(), 0);
    }

    #[test]
    fn test_discover_nonexistent_directory() {
        let found = discover_plugin_files(Path::new("/nonexistent/path/42"), "clap");
        assert_eq!(found.len(), 0);
    }

    #[test]
    fn test_file_modified_secs_nonexistent() {
        let secs = file_modified_secs(Path::new("/nonexistent/file.clap"));
        assert_eq!(secs, 0);
    }

    #[test]
    fn test_load_cache_nonexistent() {
        let cache = load_cache(Path::new("/nonexistent/cache.json"));
        assert_eq!(cache.entries.len(), 0);
    }

    #[test]
    fn test_load_cache_invalid_json() {
        let tmp = tempfile::tempdir().expect("Failed to create temp dir");
        let cache_file = tmp.path().join("bad.json");
        fs::write(&cache_file, "not valid json {{{").expect("write failed");
        let cache = load_cache(&cache_file);
        assert_eq!(cache.entries.len(), 0);
    }
}
