//! CLI helpers for listing, downloading (`flm-get`), inspecting capabilities, auditing, and
//! writing reproducible audio version locks (`audio_lock`).

use std::{path::Path, process::ExitCode};

use tonalang::{
    capabilities::RequiredCapabilities,
    vocal_models::{
        VocalModelInstallSource, VocalModelKind, collect_installed_vocal_model_locks,
        format_bytes_human, is_offline_mode, resolve_models_root_dir, vocal_model_statuses,
    },
    workspace::{
        AudioLockManifest, LockedVocalModel, ProjectTreeSnapshot, TONA_ENGINE_VERSION,
        TONA_VOCAL_DSP_PROFILE_VERSION, audit_tree_audio_lock, build_audio_lock_for_capabilities,
        parse_tree_manifest,
    },
};

/// Minimum interval between non-milestone progress updates written to stderr.
#[cfg(feature = "flm-fetch")]
const PROGRESS_THROTTLE_MS: u128 = 500;

/// Prints all known downloadable neural vocal models and their local installation status.
pub fn print_vocal_models() {
    let statuses = vocal_model_statuses();
    let root = resolve_models_root_dir();
    let fetch_status = if cfg!(feature = "flm-fetch") {
        "enabled (flm-get)"
    } else {
        "disabled (rebuild with --features flm-fetch)"
    };
    println!("Tona Neural Vocal Models (cache root: {})", root.display());
    println!("Downloader: {fetch_status}");
    println!("Default:    #formant (built-in DSP, 0 B download, always available)\n");
    for s in statuses {
        let state = match s.source {
            VocalModelInstallSource::InMemory => "installed (in-memory)",
            VocalModelInstallSource::LocalCache => "installed (local cache)",
            VocalModelInstallSource::Missing => "missing",
        };
        let repo = s
            .repo_id
            .as_deref()
            .unwrap_or("<unset; configure via env var>");
        println!(
            "  * {:<16} [{}]  (~{})",
            s.id,
            state,
            format_bytes_human(s.approx_bytes)
        );
        println!("    Name:  {}", s.display_name);
        println!("    Tags:  {}", s.tona_tags.join(", "));
        println!("    Repo:  {repo} (override: {})", s.kind.repo_env_var());
        if let Some(path) = s.local_path {
            println!("    Path:  {path}");
        } else {
            println!("    Dir:   {}", s.cache_dir);
        }
        println!();
    }
}

/// Parses `--pull-model <ID>` arguments into deduplicated [`VocalModelKind`] values.
pub fn parse_model_ids(raw_ids: &[String]) -> Result<Vec<VocalModelKind>, ExitCode> {
    let mut kinds = Vec::with_capacity(raw_ids.len());
    for raw in raw_ids {
        match VocalModelKind::parse_id(raw) {
            Ok(kind) => {
                if !kinds.contains(&kind) {
                    kinds.push(kind);
                }
            }
            Err(err) => {
                eprintln!("Error: {err}");
                return Err(ExitCode::FAILURE);
            }
        }
    }
    Ok(kinds)
}

/// Extracts locked vocal model entries from `tree`'s `project.json`, if present.
#[must_use]
pub fn locked_models_from_tree(tree: &ProjectTreeSnapshot) -> Vec<LockedVocalModel> {
    match parse_tree_manifest(tree) {
        Ok(manifest) => manifest.audio_lock.models,
        Err(err) => {
            eprintln!("Warning: could not read project.json audio_lock: {err}");
            Vec::new()
        }
    }
}

/// Downloads each requested neural vocal model via `flm-get`, honoring pinned `repo_id`,
/// `revision`, and file SHA-256 digests when `locked_models` contains an entry for that model.
pub fn pull_models_cli(
    kinds: &[VocalModelKind],
    offline: bool,
    locked_models: &[LockedVocalModel],
) -> Result<(), ExitCode> {
    if kinds.is_empty() {
        return Ok(());
    }
    if offline || is_offline_mode() {
        eprintln!(
            "Error: Offline mode is active; refusing to download neural vocal model(s): {}",
            kinds
                .iter()
                .map(|k| k.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        return Err(ExitCode::FAILURE);
    }

    #[cfg(not(feature = "flm-fetch"))]
    {
        let names = kinds
            .iter()
            .map(|k| k.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        eprintln!(
            "Error: Cannot download model(s) [{names}] ({} pinned lock(s)) because tona-render was built without `--features flm-fetch`.",
            locked_models.len()
        );
        eprintln!(
            "Hint: Rebuild with `cargo build --release -p tonalang --features flm-fetch --bin tona-render`."
        );
        Err(ExitCode::FAILURE)
    }

    #[cfg(feature = "flm-fetch")]
    {
        use std::time::Instant;

        use tonalang::vocal_models::{
            VocalModelPullOptions, pull_vocal_model_blocking, verify_locked_model_dir,
        };

        for &kind in kinds {
            let locked = locked_models.iter().find(|m| m.kind_id == kind.as_str());
            let pull_opts = VocalModelPullOptions {
                repo_override: locked
                    .map(|m| m.repo_id.clone())
                    .filter(|r| !r.trim().is_empty() && r != "<local>"),
                revision_override: locked
                    .map(|m| m.revision.clone())
                    .filter(|r| !r.trim().is_empty()),
                models_root_override: None,
                offline,
            };
            if let Some(pin) = locked {
                eprintln!(
                    "Pulling pinned vocal model '{}' ({}@{}, ~{}) via flm-get...",
                    kind.as_str(),
                    pin.repo_id,
                    pin.revision,
                    format_bytes_human(kind.approx_bytes())
                );
            } else {
                eprintln!(
                    "Pulling vocal model '{}' (~{}) via flm-get...",
                    kind.as_str(),
                    format_bytes_human(kind.approx_bytes())
                );
            }
            let mut last_print: Option<Instant> = None;
            let res = pull_vocal_model_blocking(kind, &pull_opts, |progress| {
                let now = Instant::now();
                let should_print = progress.unthrottled_milestone
                    || last_print.is_none_or(|prev| {
                        now.duration_since(prev).as_millis() >= PROGRESS_THROTTLE_MS
                    });
                if should_print {
                    eprintln!("  [{}] {}", kind.as_str(), progress.message);
                    last_print = Some(now);
                }
            });
            match res {
                Ok(dir) => {
                    if let Some(pin) = locked
                        && let Err(err) = verify_locked_model_dir(kind, &dir, pin)
                    {
                        eprintln!("Error: locked digest verification failed: {err}");
                        return Err(ExitCode::FAILURE);
                    }
                    eprintln!("Model '{}' ready at {}", kind.as_str(), dir.display());
                }
                Err(err) => {
                    eprintln!("Error: {err}");
                    return Err(ExitCode::FAILURE);
                }
            }
        }
        Ok(())
    }
}

/// Prints a script's structured [`RequiredCapabilities`] as human text or pretty JSON.
pub fn print_required_capabilities(
    caps: &RequiredCapabilities,
    as_json: bool,
) -> Result<(), ExitCode> {
    if as_json {
        match serde_json::to_string_pretty(caps) {
            Ok(json) => println!("{json}"),
            Err(err) => {
                eprintln!("Error serializing capabilities JSON: {err}");
                return Err(ExitCode::FAILURE);
            }
        }
    } else {
        for line in caps.format_summary_lines() {
            println!("{line}");
        }
    }
    Ok(())
}

/// Writes an [`AudioLockManifest`] JSON capturing engine version, DSP profile version, and exact
/// SHA-256 digests of every referenced locally installed neural vocal model.
pub fn write_audio_lock_json(path: &Path, caps: &RequiredCapabilities) -> Result<(), ExitCode> {
    let lock = build_audio_lock_for_capabilities(caps);
    let json = serde_json::to_string_pretty(&lock).map_err(|err| {
        eprintln!("Error serializing audio lock JSON: {err}");
        ExitCode::FAILURE
    })?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
        && let Err(err) = std::fs::create_dir_all(parent)
    {
        eprintln!(
            "Error creating parent directory '{}': {err}",
            parent.display()
        );
        return Err(ExitCode::FAILURE);
    }
    if let Err(err) = std::fs::write(path, json) {
        eprintln!("Error writing '{}': {err}", path.display());
        return Err(ExitCode::FAILURE);
    }
    println!(
        "Wrote audio version lock to '{}' ({} pinned vocal model{}).",
        path.display(),
        lock.models.len(),
        if lock.models.len() == 1 { "" } else { "s" },
    );
    Ok(())
}

/// Verifies a standalone `AudioLockManifest` JSON file against the active runtime and cached
/// neural vocal models, failing with exit code 1 on any detected drift.
pub fn check_standalone_audio_lock(path: &Path) -> Result<(), ExitCode> {
    let raw = std::fs::read_to_string(path).map_err(|err| {
        eprintln!("Error reading audio lock '{}': {err}", path.display());
        ExitCode::FAILURE
    })?;
    let lock: AudioLockManifest = serde_json::from_str(&raw).map_err(|err| {
        eprintln!("Error parsing audio lock '{}': {err}", path.display());
        ExitCode::FAILURE
    })?;
    let installed = collect_installed_vocal_model_locks();
    let drifts = lock.check_drift(
        TONA_ENGINE_VERSION,
        TONA_VOCAL_DSP_PROFILE_VERSION,
        &installed,
    );
    if drifts.is_empty() {
        println!(
            "Audio lock '{}' verified OK (engine {}, DSP {}, {} model{}).",
            path.display(),
            TONA_ENGINE_VERSION,
            TONA_VOCAL_DSP_PROFILE_VERSION,
            lock.models.len(),
            if lock.models.len() == 1 { "" } else { "s" },
        );
        return Ok(());
    }
    for drift in &drifts {
        eprintln!("  [drift] {}", drift.message);
    }
    eprintln!(
        "Audio lock '{}' reported {} drift issue(s).",
        path.display(),
        drifts.len()
    );
    Err(ExitCode::FAILURE)
}

/// Audits an embedded `project.json` `audio_lock` inside `tree`, emitting warnings on stderr and
/// failing when `strict` is `true`.
pub fn audit_loaded_tree_lock(tree: &ProjectTreeSnapshot, strict: bool) -> Result<(), ExitCode> {
    let audit = audit_tree_audio_lock(tree).map_err(|err| {
        eprintln!("Error auditing project audio_lock: {err}");
        ExitCode::FAILURE
    })?;
    let issues = audit.issue_messages();
    if issues.is_empty() {
        return Ok(());
    }
    for issue in &issues {
        eprintln!("  [warning] audio_lock: {issue}");
    }
    if strict {
        eprintln!(
            "Failed under --strict due to {} audio_lock drift/staleness issue(s) above.",
            issues.len()
        );
        return Err(ExitCode::FAILURE);
    }
    Ok(())
}
