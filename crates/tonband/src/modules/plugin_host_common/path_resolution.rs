//! Daemon executable lookup, strict plugin extension/bundle validation, and server sandbox guard.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
};

const BUNDLE_PLUGIN_EXTENSIONS: &[&str] = &["vst3", "clap", "component"];
const RAW_DYLIB_EXTENSIONS: &[&str] = &["so", "dylib", "dll"];
const PLUGIN_DYLIB_STEM_SUFFIXES: &[&str] = &["_vst3", "-vst3", ".vst3", "_clap", "-clap", ".clap"];
const BUILD_PROFILES: &[&str] = &["debug", "release"];

thread_local! {
    static PLUGIN_DAEMON_SANDBOX_DEPTH: Cell<usize> = const { Cell::new(0) };
}

struct PluginDaemonSandboxGuard;

impl Drop for PluginDaemonSandboxGuard {
    fn drop(&mut self) {
        PLUGIN_DAEMON_SANDBOX_DEPTH.with(|depth| {
            depth.set(depth.get().saturating_sub(1));
        });
    }
}

/// Runs `f` with out-of-process plugin daemon spawning and native plugin loading disabled on the
/// current thread, restoring the previous sandbox depth even if `f` panics.
pub fn with_plugin_daemon_sandbox<R, F: FnOnce() -> R>(f: F) -> R {
    PLUGIN_DAEMON_SANDBOX_DEPTH.with(|depth| {
        depth.set(depth.get().saturating_add(1));
    });
    let _guard = PluginDaemonSandboxGuard;
    f()
}

/// Returns `true` when [`with_plugin_daemon_sandbox`] is active on the current thread.
#[must_use]
pub fn is_plugin_daemon_sandbox_active() -> bool {
    PLUGIN_DAEMON_SANDBOX_DEPTH.with(|depth| depth.get() > 0)
}

fn has_bundle_plugin_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            BUNDLE_PLUGIN_EXTENSIONS
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

fn is_inside_plugin_bundle(path: &Path) -> bool {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if has_bundle_plugin_extension(dir) {
            return true;
        }
        cur = dir.parent();
    }
    false
}

/// Returns `true` if `path` denotes an allowed plugin bundle or plugin shared library.
///
/// Permits `.vst3`, `.clap`, and `.component` extensions directly, plus `.so`/`.dylib`/`.dll`
/// files inside a plugin bundle or carrying an explicit `*_vst3`/`*_clap` stem suffix.
/// Extensionless CAS blobs, audio samples, and unbundled system libraries are rejected.
#[must_use]
pub fn is_valid_plugin_binary_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    if BUNDLE_PLUGIN_EXTENSIONS
        .iter()
        .any(|allowed| ext.eq_ignore_ascii_case(allowed))
    {
        return true;
    }
    if RAW_DYLIB_EXTENSIONS
        .iter()
        .any(|allowed| ext.eq_ignore_ascii_case(allowed))
    {
        if is_inside_plugin_bundle(path) {
            return true;
        }
        let stem_lower = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        return PLUGIN_DYLIB_STEM_SUFFIXES
            .iter()
            .any(|suffix| stem_lower.ends_with(suffix));
    }
    false
}

fn resolve_bundle_directory_binary(
    bundle_dir: &Path,
    stem: &str,
    stem_lower: &str,
) -> Option<PathBuf> {
    if !has_bundle_plugin_extension(bundle_dir) {
        return None;
    }
    let contents = bundle_dir.join("Contents");
    for arch_dir in [
        "x86_64-linux",
        "aarch64-linux",
        "MacOS",
        "x86_64-win",
        "arm64-win",
    ] {
        let base = contents.join(arch_dir);
        for s in [stem, stem_lower] {
            for candidate_name in [
                format!("{s}.so"),
                format!("lib{s}.so"),
                format!("{s}.dylib"),
                format!("lib{s}.dylib"),
                format!("{s}.vst3"),
                format!("{s}.clap"),
                format!("{s}.dll"),
                s.to_string(),
            ] {
                let candidate = base.join(candidate_name);
                if candidate.is_file()
                    && (arch_dir == "MacOS" || is_valid_plugin_binary_path(&candidate))
                {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Resolves the path to a host daemon binary placed next to the current executable.
///
/// If the executable sits inside a `deps/` directory (cargo test layout), the
/// function steps up one level so the daemon binary is found alongside the
/// top-level target outputs.
#[must_use]
pub fn resolve_daemon_path(daemon_name: &str) -> PathBuf {
    let exe_path = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            crate::logging::warn!("Failed to resolve current exe; using cwd for daemon path: {e}");
            PathBuf::new()
        }
    };
    let current = exe_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    let mut check_path = current;
    if check_path.ends_with("deps") {
        check_path.pop();
    }
    let candidate = check_path.join(daemon_name);
    if candidate.is_file() {
        return candidate;
    }

    let mut search_dirs = Vec::new();
    let exe_dir = exe_path.parent().unwrap_or_else(|| Path::new("."));
    search_dirs.push(exe_dir.to_path_buf());
    if let Some(manifest_dir) = std::env::var_os("CARGO_MANIFEST_DIR") {
        search_dirs.push(PathBuf::from(manifest_dir));
    }
    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
        for profile in BUILD_PROFILES {
            let p = PathBuf::from(&target_dir).join(profile).join(daemon_name);
            if p.exists() {
                return p;
            }
        }
    }

    for start in search_dirs {
        let mut current = start.as_path();
        loop {
            for profile in BUILD_PROFILES {
                let cp = current
                    .join("crates")
                    .join(daemon_name)
                    .join("target")
                    .join(profile)
                    .join(daemon_name);
                if cp.exists() {
                    return cp;
                }
                let p = current.join("target").join(profile).join(daemon_name);
                if p.exists() {
                    return p;
                }
            }
            if let Some(parent) = current.parent() {
                current = parent;
            } else {
                break;
            }
        }
    }

    candidate
}

/// Resolves a plugin path string to a validated plugin binary on disk, searching standard
/// plugin directories and workspace build outputs when a plugin bundle/name is provided.
///
/// Rejects active server plugin sandboxes, empty inputs, extensionless CAS blobs, non-plugin
/// extensions, unvalidated directories, and arbitrary unbundled `.so`/`.dylib`/`.dll` files.
#[must_use]
pub fn resolve_plugin_path(plugin_path: &str) -> Option<PathBuf> {
    if is_plugin_daemon_sandbox_active() {
        return None;
    }
    let trimmed = plugin_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower_path = trimmed.to_ascii_lowercase();
    let is_tonarack_clap_id =
        lower_path == "dev.tona.tonarack" || lower_path == "org.tonarack.clap";
    let literal = Path::new(trimmed);
    let has_explicit_dir = trimmed.contains('/') || trimmed.contains('\\');
    let wants_vst3 = literal
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("vst3"));
    let wants_clap = literal
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("clap"))
        || is_tonarack_clap_id;
    let stem = if is_tonarack_clap_id {
        "TonaRack"
    } else {
        literal
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(trimmed)
            .trim_start_matches("lib")
    };
    let stem_lower = stem.to_ascii_lowercase();

    if literal.exists() {
        if literal.is_dir() {
            return resolve_bundle_directory_binary(literal, stem, stem_lower.as_str());
        }
        if literal.is_file() && is_valid_plugin_binary_path(literal) {
            return Some(literal.to_path_buf());
        }
        return None;
    }

    // Never fall back to fuzzy stem hunting when the caller passed an explicit path with directory
    // separators (e.g. `<storage>/blobs/<sha256>` or `/nonexistent/path`).
    if has_explicit_dir {
        return None;
    }

    let mut candidates = Vec::new();
    if !is_tonarack_clap_id && is_valid_plugin_binary_path(literal) {
        candidates.push(trimmed.to_string());
    }
    if wants_vst3 {
        candidates.push(format!("{stem}.vst3"));
        if stem_lower != stem {
            candidates.push(format!("{stem_lower}.vst3"));
        }
    } else if wants_clap {
        candidates.push(format!("{stem}.clap"));
        if stem_lower != stem {
            candidates.push(format!("{stem_lower}.clap"));
        }
    } else {
        candidates.push(format!("{stem}.vst3"));
        candidates.push(format!("{stem}.clap"));
    }
    if PLUGIN_DYLIB_STEM_SUFFIXES
        .iter()
        .any(|suf| stem_lower.ends_with(suf))
    {
        candidates.push(format!("lib{stem}.so"));
        if stem_lower != stem {
            candidates.push(format!("lib{stem_lower}.so"));
        }
        candidates.push(format!("lib{stem}.dylib"));
        candidates.push(format!("{stem}.dll"));
    }

    let mut vst3_dirs = Vec::new();
    let mut clap_dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home_path = PathBuf::from(home);
        vst3_dirs.push(home_path.join(".vst3"));
        clap_dirs.push(home_path.join(".clap"));
        #[cfg(target_os = "macos")]
        {
            vst3_dirs.push(home_path.join("Library/Audio/Plug-Ins/VST3"));
            clap_dirs.push(home_path.join("Library/Audio/Plug-Ins/CLAP"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(common) = std::env::var_os("CommonProgramFiles") {
            let common_path = PathBuf::from(common);
            vst3_dirs.push(common_path.join("VST3"));
            clap_dirs.push(common_path.join("CLAP"));
        }
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            let programs_common = PathBuf::from(local_app_data)
                .join("Programs")
                .join("Common");
            vst3_dirs.push(programs_common.join("VST3"));
            clap_dirs.push(programs_common.join("CLAP"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        vst3_dirs.push(PathBuf::from("/Library/Audio/Plug-Ins/VST3"));
        clap_dirs.push(PathBuf::from("/Library/Audio/Plug-Ins/CLAP"));
    }
    vst3_dirs.push(PathBuf::from("/usr/lib/vst3"));
    vst3_dirs.push(PathBuf::from("/usr/local/lib/vst3"));
    clap_dirs.push(PathBuf::from("/usr/lib/clap"));
    clap_dirs.push(PathBuf::from("/usr/local/lib/clap"));

    let plugin_dirs: Vec<PathBuf> = if wants_vst3 {
        vst3_dirs
    } else if wants_clap {
        clap_dirs
    } else {
        let mut all = vst3_dirs;
        all.extend(clap_dirs);
        all
    };

    for dir in &plugin_dirs {
        if !wants_clap {
            for s in [stem, stem_lower.as_str()] {
                let vst3_bundle = dir.join(format!("{s}.vst3"));
                if vst3_bundle.is_dir()
                    && let Some(resolved) =
                        resolve_bundle_directory_binary(&vst3_bundle, s, stem_lower.as_str())
                {
                    return Some(resolved);
                }
            }
        }
        for cand_name in &candidates {
            if wants_vst3 && cand_name.to_ascii_lowercase().ends_with(".clap") {
                continue;
            }
            if wants_clap && cand_name.to_ascii_lowercase().ends_with(".vst3") {
                continue;
            }
            let p = dir.join(cand_name);
            if p.is_file() && is_valid_plugin_binary_path(&p) {
                return Some(p);
            }
        }
    }

    if let Some(daemon_dir) = resolve_daemon_path("tonband-plugin-host").parent() {
        for cand_name in &candidates {
            let p = daemon_dir.join(cand_name);
            if p.is_file() && is_valid_plugin_binary_path(&p) {
                return Some(p);
            }
            let deps_p = daemon_dir.join("deps").join(cand_name);
            if deps_p.is_file() && is_valid_plugin_binary_path(&deps_p) {
                return Some(deps_p);
            }
        }
    }

    let mut search_dirs = Vec::new();
    if let Some(manifest_dir) = std::env::var_os("CARGO_MANIFEST_DIR") {
        search_dirs.push(PathBuf::from(manifest_dir));
    }
    match std::env::current_dir() {
        Ok(cwd) => search_dirs.push(cwd),
        Err(err) => {
            crate::logging::debug!("Failed to read current_dir during plugin resolution: {err}");
        }
    }

    let is_self_hosted_tonarack = !has_explicit_dir
        && stem_lower == "tonarack"
        && (wants_vst3 || wants_clap || is_tonarack_clap_id);
    for start in search_dirs {
        let mut current = start.as_path();
        loop {
            for profile in BUILD_PROFILES {
                let profile_dir = current.join("target").join(profile);
                if let Some(found) = resolve_workspace_profile_plugin(
                    &profile_dir,
                    &candidates,
                    stem,
                    stem_lower.as_str(),
                    is_self_hosted_tonarack,
                ) {
                    return Some(found);
                }
            }
            if let Some(parent) = current.parent() {
                current = parent;
            } else {
                break;
            }
        }
    }

    None
}

const SELF_HOSTED_TONARACK_CDYLIBS: &[&str] =
    &["libtonarack.so", "libtonarack.dylib", "tonarack.dll"];

fn resolve_workspace_profile_plugin(
    profile_dir: &Path,
    candidates: &[String],
    stem: &str,
    stem_lower: &str,
    is_self_hosted_tonarack: bool,
) -> Option<PathBuf> {
    for cand_name in candidates {
        let p = profile_dir.join(cand_name);
        if p.is_dir()
            && let Some(bundle_bin) = resolve_bundle_directory_binary(&p, stem, stem_lower)
        {
            return Some(bundle_bin);
        }
        if p.is_file() && is_valid_plugin_binary_path(&p) {
            return Some(p);
        }
        let deps_p = profile_dir.join("deps").join(cand_name);
        if deps_p.is_file() && is_valid_plugin_binary_path(&deps_p) {
            return Some(deps_p);
        }
    }
    if !is_self_hosted_tonarack {
        return None;
    }
    for dylib in SELF_HOSTED_TONARACK_CDYLIBS {
        let direct = profile_dir.join(dylib);
        if direct.is_file() {
            return Some(direct);
        }
        let deps = profile_dir.join("deps").join(dylib);
        if deps.is_file() {
            return Some(deps);
        }
    }
    let build_tonarack = profile_dir.join("build").join("tonarack");
    let entries = match std::fs::read_dir(&build_tonarack) {
        Ok(entries) => entries,
        Err(err) => {
            crate::logging::debug!(
                "Skipping workspace build-dir plugin scan at {}: {err}",
                build_tonarack.display()
            );
            return None;
        }
    };
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry_res in entries {
        let entry = match entry_res {
            Ok(e) => e,
            Err(err) => {
                crate::logging::debug!("Skipping unreadable build/tonarack entry: {err}");
                continue;
            }
        };
        let out_dir = entry.path().join("out");
        for dylib in SELF_HOSTED_TONARACK_CDYLIBS {
            let candidate = out_dir.join(dylib);
            if candidate.is_file() {
                let mtime = match std::fs::metadata(&candidate).and_then(|m| m.modified()) {
                    Ok(ts) => ts,
                    Err(err) => {
                        crate::logging::debug!("Failed to stat {}: {err}", candidate.display());
                        std::time::SystemTime::UNIX_EPOCH
                    }
                };
                if newest.as_ref().is_none_or(|(prev, _)| mtime > *prev) {
                    newest = Some((mtime, candidate));
                }
            }
        }
    }
    newest.map(|(_, p)| p)
}
