//! CLI flag and environment variable parsing & validation for `tona-server` (`ML.82`, `ML.89`).

use std::path::{Path, PathBuf};

use tonalang::server_hardening::{
    DEFAULT_SERVER_BIND_HOST, ENV_TONA_SERVER_ALLOW_CUSTOM_AGENT_ENDPOINT,
    ENV_TONA_SERVER_AUTH_TOKEN, ENV_TONA_SERVER_CORS_ORIGINS, is_loopback_bind_host,
    normalize_cors_origin_entry,
};

use super::requests::{CustomAgentEndpointPolicy, StaticDirOrigin};

/// Default TCP listen port for `tona-server`.
pub const DEFAULT_SERVER_BIND_PORT: u16 = 3000;

#[must_use]
pub fn non_empty_env(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(val) if !val.trim().is_empty() => Some(val),
        Ok(_) | Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            eprintln!("[tona_server] Warning: environment variable {name} is not valid UTF-8");
            None
        }
    }
}

pub fn validate_env_auth_token_result(
    var_res: Result<String, std::env::VarError>,
) -> Result<Option<String>, String> {
    match var_res {
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!(
            "{ENV_TONA_SERVER_AUTH_TOKEN} contains invalid UTF-8 bytes"
        )),
        Ok(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Err(format!(
                    "{ENV_TONA_SERVER_AUTH_TOKEN} is set to an empty or whitespace-only value; unset it or provide a non-empty secret"
                ))
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
    }
}

/// Parses comma-separated origins into validated, deduplicated `http(s)://host[:port]` entries.
pub fn append_cors_origin_list(dest: &mut Vec<String>, raw_list: &str) -> Result<(), String> {
    let mut saw_any = false;
    for item in raw_list.split(',') {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        saw_any = true;
        let normalized = normalize_cors_origin_entry(trimmed)?;
        if !dest.contains(&normalized) {
            dest.push(normalized);
        }
    }
    if !saw_any {
        return Err(String::from(
            "Error: --cors-origin requires at least one valid http(s)://host[:port] origin",
        ));
    }
    Ok(())
}

/// Merges CLI `--cors-origin` values with optional `TONA_SERVER_CORS_ORIGINS`.
pub fn resolve_effective_cors_origins(cli_origins: &[String]) -> Result<Vec<String>, String> {
    let mut merged = cli_origins.to_vec();
    if let Some(env_raw) = non_empty_env(ENV_TONA_SERVER_CORS_ORIGINS) {
        append_cors_origin_list(&mut merged, &env_raw)
            .map_err(|err| format!("Invalid {ENV_TONA_SERVER_CORS_ORIGINS}: {err}"))?;
    }
    Ok(merged)
}

/// Rejects binding `tona-server` to non-loopback addresses (e.g. `0.0.0.0`, `::`, LAN IPs)
/// unless either an authentication token is configured or `--unsafe-no-auth` was explicitly passed.
pub fn validate_server_bind_auth_policy(
    cfg: &ServerCliConfig,
    resolved_auth_token: Option<&str>,
) -> Result<(), String> {
    if is_loopback_bind_host(&cfg.host) || resolved_auth_token.is_some() || cfg.unsafe_no_auth {
        return Ok(());
    }
    Err(format!(
        "Refusing to bind unauthenticated tona-server to non-loopback host '{}'. \
         Configure --auth-token <TOKEN> (or {ENV_TONA_SERVER_AUTH_TOKEN}), bind to {DEFAULT_SERVER_BIND_HOST}, \
         or pass --unsafe-no-auth to explicitly expose without authentication.",
        cfg.host
    ))
}

#[must_use]
pub fn resolve_custom_agent_endpoint_policy() -> CustomAgentEndpointPolicy {
    match non_empty_env(ENV_TONA_SERVER_ALLOW_CUSTOM_AGENT_ENDPOINT) {
        Some(val)
            if matches!(
                val.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes"
            ) =>
        {
            CustomAgentEndpointPolicy::AllowRemote
        }
        _ => CustomAgentEndpointPolicy::LoopbackOnly,
    }
}

pub fn resolve_default_server_storage_dir() -> Result<PathBuf, String> {
    if let Some(dir) = non_empty_env("TONA_STORAGE_DIR") {
        return Ok(PathBuf::from(dir));
    }
    tonalang::collab::resolve_user_tona_data_dir("server_data")
}

#[must_use]
pub fn parse_positive_usize_env(name: &str, default_val: usize) -> usize {
    let Some(raw) = non_empty_env(name) else {
        return default_val;
    };
    match raw.trim().parse::<usize>() {
        Ok(parsed) if parsed > 0 => parsed,
        Ok(_) => {
            eprintln!("[tona_server] Warning: {name} must be > 0; using default {default_val}");
            default_val
        }
        Err(err) => {
            eprintln!(
                "[tona_server] Warning: invalid usize '{raw}' in {name}: {err}; using default {default_val}"
            );
            default_val
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ServerCliConfig {
    pub host: String,
    pub port: u16,
    pub static_dir: PathBuf,
    pub static_dir_origin: StaticDirOrigin,
    pub cli_storage_dir: Option<PathBuf>,
    pub cli_auth_token: Option<String>,
    pub cors_origins: Vec<String>,
    pub open_files: Vec<PathBuf>,
    pub unsafe_no_auth: bool,
    pub lan_sync_enabled: bool,
    pub lan_sync_port: u16,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CliParseOutcome {
    Run(ServerCliConfig),
    Help,
    Version,
    Error(String),
}

#[must_use]
pub const fn format_cli_usage() -> &'static str {
    "Usage: tona-server [OPTIONS] [FILE.tona ...]\n\
     \n\
     Options:\n\
       -H, --host <HOST>              Bind host address (default: 127.0.0.1)\n\
       -p, --port <PORT>              Bind TCP port (default: 3000)\n\
       -o, --open <FILE.tona>         Seed any local .tona file into a live session on startup (repeatable)\n\
       -s, --static-dir <DIR>         Static Flutter web build directory (default: tona/build/web)\n\
       -d, --storage-dir <DIR>        Durable project/session storage directory (alias: --data-dir)\n\
           --auth-token <TOKEN>       Require constant-time Bearer / X-Tona-Auth-Token auth on API routes\n\
           --cors-origin <ORIGIN>     Allow explicit cross-origin URL (repeatable or comma-separated)\n\
           --lan-sync                 Start first-party UDP LAN peer sync bridge on boot (MIT OR Apache-2.0)\n\
           --lan-sync-port <PORT>     UDP port for LAN peer sync bridge (default: 20809)\n\
           --unsafe-no-auth           Explicitly allow non-loopback --host without --auth-token\n\
       -h, --help                     Print this help message and exit\n\
       -V, --version                  Print version information and exit\n"
}

fn take_required_value<'a>(
    args: &'a [String],
    idx: &mut usize,
    flag: &str,
) -> Result<&'a str, String> {
    if *idx + 1 >= args.len() {
        return Err(format!("Error: missing value for {flag}"));
    }
    let next = args[*idx + 1].as_str();
    if next.is_empty() || next.starts_with('-') {
        return Err(format!("Error: missing value for {flag}"));
    }
    *idx += 2;
    Ok(next)
}

fn validate_cli_auth_token(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err("Error: --auth-token must be a non-empty, non-whitespace secret".to_string());
    }
    Ok(trimmed.to_string())
}

fn parse_port_value(raw: &str, flag: &str) -> Result<u16, String> {
    if raw.is_empty() {
        return Err(format!("Error: missing value for {flag}"));
    }
    raw.parse::<u16>()
        .map_err(|err| format!("Error: invalid port '{raw}' for {flag}: {err}"))
}

#[must_use]
pub fn parse_cli_args_from(args: &[String]) -> CliParseOutcome {
    let mut cfg = ServerCliConfig {
        host: DEFAULT_SERVER_BIND_HOST.to_string(),
        port: DEFAULT_SERVER_BIND_PORT,
        static_dir: PathBuf::from("tona/build/web"),
        static_dir_origin: StaticDirOrigin::Default,
        cli_storage_dir: None,
        cli_auth_token: None,
        cors_origins: Vec::new(),
        open_files: Vec::new(),
        unsafe_no_auth: false,
        lan_sync_enabled: false,
        lan_sync_port: audio_engine::sync::TONA_LAN_SYNC_DEFAULT_PORT,
    };

    let mut i = 1;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-h" | "--help" => return CliParseOutcome::Help,
            "-V" | "--version" => return CliParseOutcome::Version,
            "--unsafe-no-auth" => {
                cfg.unsafe_no_auth = true;
                i += 1;
            }
            "--lan-sync" => {
                cfg.lan_sync_enabled = true;
                i += 1;
            }
            "--lan-sync-port" => {
                let val = match take_required_value(args, &mut i, arg) {
                    Ok(v) => v,
                    Err(msg) => return CliParseOutcome::Error(msg),
                };
                match parse_port_value(val, arg) {
                    Ok(p) => cfg.lan_sync_port = p,
                    Err(msg) => return CliParseOutcome::Error(msg),
                }
            }
            "-p" | "--port" => {
                let val = match take_required_value(args, &mut i, arg) {
                    Ok(v) => v,
                    Err(msg) => return CliParseOutcome::Error(msg),
                };
                match parse_port_value(val, arg) {
                    Ok(p) => cfg.port = p,
                    Err(msg) => return CliParseOutcome::Error(msg),
                }
            }
            "-H" | "--host" => match take_required_value(args, &mut i, arg) {
                Ok(v) => cfg.host = v.to_string(),
                Err(msg) => return CliParseOutcome::Error(msg),
            },
            "-o" | "--open" => match take_required_value(args, &mut i, arg) {
                Ok(v) => cfg.open_files.push(PathBuf::from(v)),
                Err(msg) => return CliParseOutcome::Error(msg),
            },
            "-s" | "--static-dir" => match take_required_value(args, &mut i, arg) {
                Ok(v) => {
                    cfg.static_dir = PathBuf::from(v);
                    cfg.static_dir_origin = StaticDirOrigin::ExplicitCli;
                }
                Err(msg) => return CliParseOutcome::Error(msg),
            },
            "-d" | "--storage-dir" | "--data-dir" => match take_required_value(args, &mut i, arg) {
                Ok(v) => cfg.cli_storage_dir = Some(PathBuf::from(v)),
                Err(msg) => return CliParseOutcome::Error(msg),
            },
            "--auth-token" => {
                if i + 1 >= args.len() {
                    return CliParseOutcome::Error(
                        "Error: missing value for --auth-token".to_string(),
                    );
                }
                match validate_cli_auth_token(&args[i + 1]) {
                    Ok(tok) => cfg.cli_auth_token = Some(tok),
                    Err(msg) => return CliParseOutcome::Error(msg),
                }
                i += 2;
            }
            "--cors-origin" => {
                let val = match take_required_value(args, &mut i, arg) {
                    Ok(v) => v,
                    Err(msg) => return CliParseOutcome::Error(msg),
                };
                if let Err(msg) = append_cors_origin_list(&mut cfg.cors_origins, val) {
                    return CliParseOutcome::Error(format!("Error: {msg}"));
                }
            }
            _ if let Some(val) = arg.strip_prefix("--port=") => {
                match parse_port_value(val, "--port") {
                    Ok(p) => cfg.port = p,
                    Err(msg) => return CliParseOutcome::Error(msg),
                }
                i += 1;
            }
            _ if let Some(val) = arg.strip_prefix("--host=") => {
                if val.is_empty() {
                    return CliParseOutcome::Error("Error: missing value for --host".to_string());
                }
                cfg.host = val.to_string();
                i += 1;
            }
            _ if let Some(val) = arg.strip_prefix("--static-dir=") => {
                if val.is_empty() {
                    return CliParseOutcome::Error(
                        "Error: missing value for --static-dir".to_string(),
                    );
                }
                cfg.static_dir = PathBuf::from(val);
                cfg.static_dir_origin = StaticDirOrigin::ExplicitCli;
                i += 1;
            }
            _ if let Some(val) = arg
                .strip_prefix("--storage-dir=")
                .or_else(|| arg.strip_prefix("--data-dir=")) =>
            {
                if val.is_empty() {
                    return CliParseOutcome::Error(
                        "Error: missing value for --storage-dir".to_string(),
                    );
                }
                cfg.cli_storage_dir = Some(PathBuf::from(val));
                i += 1;
            }
            _ if let Some(val) = arg.strip_prefix("--auth-token=") => {
                match validate_cli_auth_token(val) {
                    Ok(tok) => cfg.cli_auth_token = Some(tok),
                    Err(msg) => return CliParseOutcome::Error(msg),
                }
                i += 1;
            }
            _ if let Some(val) = arg.strip_prefix("--cors-origin=") => {
                if let Err(msg) = append_cors_origin_list(&mut cfg.cors_origins, val) {
                    return CliParseOutcome::Error(format!("Error: {msg}"));
                }
                i += 1;
            }
            _ if let Some(val) = arg.strip_prefix("--open=") => {
                if val.is_empty() {
                    return CliParseOutcome::Error("Error: missing value for --open".to_string());
                }
                cfg.open_files.push(PathBuf::from(val));
                i += 1;
            }
            _ if !arg.starts_with('-')
                && std::path::Path::new(arg).extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("tona") || ext.eq_ignore_ascii_case("vs")
                }) =>
            {
                cfg.open_files.push(PathBuf::from(arg));
                i += 1;
            }
            unknown => {
                return CliParseOutcome::Error(format!("Error: unknown option '{unknown}'"));
            }
        }
    }
    CliParseOutcome::Run(cfg)
}

#[must_use]
pub fn format_startup_banner(
    bind_addr: &str,
    static_dir: &Path,
    storage_dir: &Path,
    worker_threads: usize,
) -> String {
    format!(
        "tona-server v{}\n\
         Listening: http://{bind_addr} ({worker_threads} workers) | ws://{bind_addr}/ws/session/<hash>\n\
         Static:    {}\n\
         Storage:   {}\n\
         Routes:    GET /api/health, POST /api/tona/command, POST /api/tona/compile, POST /api/tona/render, POST /api/samples/upload\n\
         Agent API: GET  /api/agent/status, POST /api/agent/lint, POST /api/agent/chat",
        env!("CARGO_PKG_VERSION"),
        static_dir.display(),
        storage_dir.display(),
    )
}
