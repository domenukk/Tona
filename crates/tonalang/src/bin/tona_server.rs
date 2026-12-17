mod tona_server_handlers;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::Router;
use tokio::sync::{Semaphore, watch};
use tonalang::{
    collab::{
        CollabSessionManager,
        ws::{bind_nonblocking_std_listener, serve_hardened_http1_router},
    },
    server_hardening::{
        BlobQuotaConfig, DEFAULT_AUTH_FAILURE_LIMIT_PER_WINDOW, DEFAULT_AUTH_FAILURE_WINDOW_SECS,
        DEFAULT_MAX_CONCURRENT_RENDERS_PER_IP, DEFAULT_RENDER_LIMIT_PER_WINDOW,
        DEFAULT_RENDER_WINDOW_SECS, ENV_TONA_SERVER_AUTH_RATE_LIMIT, ENV_TONA_SERVER_AUTH_TOKEN,
        ENV_TONA_SERVER_MAX_BINARY_BODY_BYTES, ENV_TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES,
        ENV_TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES, ENV_TONA_SERVER_MAX_SESSION_SLOTS,
        ENV_TONA_SERVER_MAX_TEXT_BODY_BYTES, ENV_TONA_SERVER_RENDER_CONCURRENCY_PER_IP,
        ENV_TONA_SERVER_RENDER_RATE_LIMIT, MAX_BINARY_UPLOAD_BODY_BYTES,
        MAX_GLOBAL_BLOB_QUOTA_BYTES, MAX_SESSION_BLOB_QUOTA_BYTES, MAX_TEXT_REQUEST_BODY_BYTES,
        ServerRateLimiters,
    },
};

use self::tona_server_handlers::{
    CliParseOutcome, HTTP_QUEUE_CAPACITY, HTTP_WORKER_THREADS, LanSyncBridgeHandle,
    ServerSecurityConfig, ServerWorkerState, SessionInstanceRegistry, format_cli_usage,
    format_startup_banner, handle_axum_request, non_empty_env, parse_cli_args_from,
    parse_positive_usize_env, resolve_custom_agent_endpoint_policy,
    resolve_default_server_storage_dir, resolve_effective_cors_origins,
    validate_env_auth_token_result, validate_server_bind_auth_policy,
};

/// Number of async I/O reactor threads driving Hyper HTTP/1.1 + WebSocket sockets.
const SERVER_IO_REACTOR_THREADS: usize = 4;

fn main() {
    let raw_args: Vec<String> = std::env::args().collect();
    let cfg = match parse_cli_args_from(&raw_args) {
        CliParseOutcome::Help => {
            print!("{}", format_cli_usage());
            return;
        }
        CliParseOutcome::Version => {
            println!("tona-server {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        CliParseOutcome::Error(msg) => {
            eprintln!("{msg}\n\n{}", format_cli_usage());
            std::process::exit(1);
        }
        CliParseOutcome::Run(c) => c,
    };

    let resolved_auth_token = match cfg.cli_auth_token.clone() {
        Some(cli_tok) => Some(cli_tok),
        None => match validate_env_auth_token_result(std::env::var(ENV_TONA_SERVER_AUTH_TOKEN)) {
            Ok(env_tok) => env_tok,
            Err(err_msg) => {
                eprintln!("❌ Invalid authentication configuration: {err_msg}");
                std::process::exit(1);
            }
        },
    };
    if let Err(bind_err) = validate_server_bind_auth_policy(&cfg, resolved_auth_token.as_deref()) {
        eprintln!("❌ {bind_err}");
        std::process::exit(1);
    }
    let resolved_cors_origins = match resolve_effective_cors_origins(&cfg.cors_origins) {
        Ok(origins) => origins,
        Err(cors_err) => {
            eprintln!("❌ Invalid CORS configuration: {cors_err}");
            std::process::exit(1);
        }
    };

    let storage_dir = match cfg.cli_storage_dir {
        Some(dir) => dir,
        None => match resolve_default_server_storage_dir() {
            Ok(dir) => dir,
            Err(err) => {
                eprintln!("❌ {err} (or pass --data-dir <DIR>)");
                std::process::exit(1);
            }
        },
    };
    if let Err(err) = std::fs::create_dir_all(&storage_dir) {
        eprintln!(
            "❌ Failed to create durable storage directory '{}': {err}",
            storage_dir.display()
        );
        std::process::exit(1);
    }

    let bind_addr = format!("{}:{}", cfg.host, cfg.port);
    let collab_storage_dir = non_empty_env("TONA_SESSION_STORAGE_DIR")
        .map_or_else(|| storage_dir.clone(), PathBuf::from);
    let collab_manager = match tonalang::collab::CollabServer::with_storage(collab_storage_dir) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("❌ Failed to initialize CollabSessionManager: {e}");
            std::process::exit(1);
        }
    };

    let (std_listener, bound_addr) = match bind_nonblocking_std_listener(&bind_addr) {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("❌ {e}");
            std::process::exit(1);
        }
    };

    println!(
        "{}",
        format_startup_banner(
            &bound_addr.to_string(),
            &cfg.static_dir,
            &storage_dir,
            HTTP_WORKER_THREADS
        )
    );

    seed_startup_open_files(&collab_manager, &bound_addr.to_string(), &cfg.open_files);

    let studio_storage = non_empty_env("TONA_STUDIO_STORAGE_DIR")
        .map_or_else(|| storage_dir.join("studio"), PathBuf::from);
    let http_registry = match non_empty_env(ENV_TONA_SERVER_MAX_SESSION_SLOTS) {
        Some(_) => {
            let max_slots = parse_positive_usize_env(
                ENV_TONA_SERVER_MAX_SESSION_SLOTS,
                tonalang::server_hardening::MAX_ACTIVE_SESSION_SLOTS,
            );
            SessionInstanceRegistry::with_max_slots(
                studio_storage,
                collab_manager.clone(),
                max_slots,
            )
        }
        None => SessionInstanceRegistry::new(studio_storage, collab_manager.clone()),
    };
    let security = Arc::new(ServerSecurityConfig {
        auth_token: resolved_auth_token,
        max_text_body_bytes: parse_positive_usize_env(
            ENV_TONA_SERVER_MAX_TEXT_BODY_BYTES,
            MAX_TEXT_REQUEST_BODY_BYTES,
        ),
        max_binary_body_bytes: parse_positive_usize_env(
            ENV_TONA_SERVER_MAX_BINARY_BODY_BYTES,
            MAX_BINARY_UPLOAD_BODY_BYTES,
        ),
        cors_origins: resolved_cors_origins,
    });
    let blob_quota = BlobQuotaConfig {
        max_session_bytes: parse_positive_usize_env(
            ENV_TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES,
            MAX_SESSION_BLOB_QUOTA_BYTES as usize,
        ) as u64,
        max_global_bytes: parse_positive_usize_env(
            ENV_TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES,
            MAX_GLOBAL_BLOB_QUOTA_BYTES as usize,
        ) as u64,
    };
    let rate_limiters = Arc::new(ServerRateLimiters::new(
        parse_positive_usize_env(
            ENV_TONA_SERVER_AUTH_RATE_LIMIT,
            DEFAULT_AUTH_FAILURE_LIMIT_PER_WINDOW,
        ),
        Duration::from_secs(DEFAULT_AUTH_FAILURE_WINDOW_SECS),
        parse_positive_usize_env(
            ENV_TONA_SERVER_RENDER_RATE_LIMIT,
            DEFAULT_RENDER_LIMIT_PER_WINDOW,
        ),
        Duration::from_secs(DEFAULT_RENDER_WINDOW_SECS),
        parse_positive_usize_env(
            ENV_TONA_SERVER_RENDER_CONCURRENCY_PER_IP,
            DEFAULT_MAX_CONCURRENT_RENDERS_PER_IP,
        ),
    ));
    let lan_sync = match LanSyncBridgeHandle::new(cfg.lan_sync_port, cfg.lan_sync_enabled) {
        Ok(h) => h,
        Err(err) => {
            eprintln!("❌ {err}");
            std::process::exit(1);
        }
    };
    let relay_lan_sync = lan_sync.clone();
    let relay_collab = collab_manager.clone();
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let shutdown_flag = Arc::new(AtomicBool::new(false));
    let signal_shutdown_flag = Arc::clone(&shutdown_flag);
    let worker_state = ServerWorkerState {
        bound_addr: Some(bound_addr),
        static_dir: Arc::new(cfg.static_dir),
        static_dir_origin: cfg.static_dir_origin,
        collab_manager,
        lan_sync,
        session_registry: http_registry,
        security,
        endpoint_policy: resolve_custom_agent_endpoint_policy(),
        blob_quota,
        rate_limiters,
        active_ws_count: Arc::new(AtomicUsize::new(0)),
        worker_semaphore: Arc::new(Semaphore::new(HTTP_WORKER_THREADS)),
        queue_semaphore: Arc::new(Semaphore::new(HTTP_WORKER_THREADS + HTTP_QUEUE_CAPACITY)),
        shutdown_flag,
        shutdown_rx: shutdown_rx.clone(),
    };

    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(SERVER_IO_REACTOR_THREADS)
        .max_blocking_threads(HTTP_WORKER_THREADS + 8)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("❌ Failed to build Tokio runtime for tona-server: {err}");
            std::process::exit(1);
        }
    };

    let mut relay_shutdown = shutdown_rx.clone();
    rt.block_on(async move {
        tokio::spawn(async move {
            wait_for_shutdown_signal().await;
            signal_shutdown_flag.store(true, Ordering::Release);
            if let Err(err) = shutdown_tx.send(true) {
                tracing::debug!(error = %err, "No active shutdown listeners remained");
            }
        });
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(50));
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        let relayed_in = relay_lan_sync.relay_remote_changes_to_rooms(&relay_collab);
                        let relayed_out = relay_lan_sync.relay_room_changes_to_lan(&relay_collab);
                        if relayed_in > 0 || relayed_out {
                            tracing::debug!(
                                rooms = relayed_in,
                                outbound_lan = relayed_out,
                                "Relayed bidirectional LAN sync transport keyframe"
                            );
                        }
                    }
                    _ = relay_shutdown.changed() => {
                        break;
                    }
                }
            }
        });
        let router = Router::new()
            .fallback(handle_axum_request)
            .with_state(worker_state);
        if let Err(err) = serve_hardened_http1_router(std_listener, router, shutdown_rx).await {
            eprintln!("❌ tona-server HTTP listener exited with error: {err}");
            std::process::exit(1);
        }
    });
}

async fn await_signal_or_pend(signal_result: std::io::Result<()>, signal_name: &str) {
    if let Err(err) = signal_result {
        tracing::warn!(
            signal = signal_name,
            error = %err,
            "Signal listener failed; keeping listener pending instead of triggering shutdown"
        );
        std::future::pending::<()>().await;
    }
}

async fn wait_for_ctrl_c_or_pend() {
    await_signal_or_pend(tokio::signal::ctrl_c().await, "SIGINT").await;
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                let wait_sigterm = async {
                    if sigterm.recv().await.is_none() {
                        tracing::warn!(
                            "SIGTERM signal stream ended unexpectedly; keeping listener pending"
                        );
                        std::future::pending::<()>().await;
                    }
                };
                tokio::select! {
                    () = wait_for_ctrl_c_or_pend() => {}
                    () = wait_sigterm => {}
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "Failed installing SIGTERM handler; waiting on SIGINT");
                wait_for_ctrl_c_or_pend().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        wait_for_ctrl_c_or_pend().await;
    }
}

fn slugify_session_id_from_path(path: &std::path::Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("song");
    let mut slug = String::with_capacity(stem.len());
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if (ch == '_' || ch == '-' || ch == ' ') && !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let trimmed = slug.trim_matches('_');
    if trimmed.is_empty() {
        "song".to_string()
    } else {
        trimmed.to_string()
    }
}

fn seed_startup_open_files(
    collab_manager: &CollabSessionManager,
    bind_addr: &str,
    open_files: &[PathBuf],
) {
    for path in open_files {
        let source = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) => {
                eprintln!(
                    "Warning: could not read --open file '{}': {err}",
                    path.display()
                );
                continue;
            }
        };
        let slug = slugify_session_id_from_path(path);
        let title =
            tonalang::collab::extract_song_title_from_source(&source).unwrap_or_else(|| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&slug)
                    .replace(['_', '-'], " ")
            });
        match collab_manager.try_create_or_get_session_with_files(
            Some(&slug),
            Some(&title),
            Some(&source),
            None,
        ) {
            Ok(view) => {
                if view.source != source {
                    const CLI_OPEN_PEER_ID: &str = "cli-open";
                    let outcome = collab_manager.apply_surgical_edit(
                        &view.session_hash,
                        tonalang::collab::SurgicalSpanEditOp {
                            peer_id: String::from(CLI_OPEN_PEER_ID),
                            base_revision: view.revision,
                            start_byte: 0,
                            end_byte: view.source.len(),
                            replacement_text: source,
                            description: format!("Loaded {} via --open", path.display()),
                        },
                    );
                    if let Err(err) = outcome {
                        eprintln!(
                            "Warning: failed to update existing session '{}' from '{}': {err}",
                            view.session_hash,
                            path.display()
                        );
                    }
                }
                println!(
                    "Opened:    {} -> http://{bind_addr}/?s={}#s={}",
                    path.display(),
                    view.session_hash,
                    view.session_hash
                );
            }
            Err(err) => {
                eprintln!(
                    "Warning: failed to seed --open file '{}' as session '{slug}': {err}",
                    path.display()
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use tonalang::server_hardening::extract_ws_query_auth_token;

    use super::{
        CliParseOutcome, parse_cli_args_from, tona_server_handlers::StaticDirOrigin,
        validate_env_auth_token_result,
    };

    #[test]
    fn cli_auth_token_trimming_rejection_and_ws_query_roundtrip() {
        let args = vec![
            "tona-server".to_string(),
            "--port".to_string(),
            "4123".to_string(),
            "--auth-token".to_string(),
            "  unit-tok-99  ".to_string(),
        ];
        match parse_cli_args_from(&args) {
            CliParseOutcome::Run(cfg) => {
                assert_eq!(cfg.port, 4123);
                assert_eq!(cfg.static_dir_origin, StaticDirOrigin::Default);
                assert_eq!(cfg.cli_auth_token.as_deref(), Some("unit-tok-99"));
            }
            other => panic!("expected CliParseOutcome::Run, got {other:?}"),
        }
        assert!(matches!(
            parse_cli_args_from(&[
                "tona-server".to_string(),
                "--auth-token".to_string(),
                "   ".to_string()
            ]),
            CliParseOutcome::Error(_)
        ));
        assert!(matches!(
            parse_cli_args_from(&["tona-server".to_string(), "--auth-token=   ".to_string()]),
            CliParseOutcome::Error(_)
        ));
        assert!(validate_env_auth_token_result(Ok("   ".to_string())).is_err());
        assert_eq!(
            validate_env_auth_token_result(Ok("  env-tok  ".to_string())).expect("valid env tok"),
            Some("env-tok".to_string())
        );
        assert_eq!(
            extract_ws_query_auth_token("auth_token=unit-tok-99").as_deref(),
            Some("unit-tok-99")
        );
    }

    #[test]
    fn cli_open_flag_and_positional_tona_files_parse_cleanly() {
        let args = vec![
            "tona-server".to_string(),
            "--open".to_string(),
            "/tmp/my_song.tona".to_string(),
            "--open=/tmp/second.tona".to_string(),
            "/tmp/third_track.tona".to_string(),
        ];
        match parse_cli_args_from(&args) {
            CliParseOutcome::Run(cfg) => {
                assert_eq!(cfg.open_files.len(), 3);
                assert_eq!(cfg.open_files[0].to_string_lossy(), "/tmp/my_song.tona");
                assert_eq!(cfg.open_files[1].to_string_lossy(), "/tmp/second.tona");
                assert_eq!(cfg.open_files[2].to_string_lossy(), "/tmp/third_track.tona");
            }
            other => panic!("expected CliParseOutcome::Run, got {other:?}"),
        }
    }

    #[test]
    fn open_file_upgrades_placeholder_title_on_existing_persisted_session() {
        let tmp_dir =
            std::env::temp_dir().join(format!("tona_open_title_upgrade_{}", std::process::id()));
        if tmp_dir.exists() {
            std::fs::remove_dir_all(&tmp_dir).expect("clean stale temp dir");
        }
        let song_path = tmp_dir.join("neon_arcade_1994_vaporwave.tona");
        std::fs::create_dir_all(&tmp_dir).expect("create temp dir");
        std::fs::write(
            &song_path,
            "// Neon Arcade 1994 — Slowed Vaporwave\nbpm: 76\n",
        )
        .expect("write temp song");

        let server =
            tonalang::collab::CollabServer::with_storage(tmp_dir.join("sessions")).expect("srv");
        let created = server
            .try_create_or_get_session_with_files(
                Some("neon_arcade_1994_vaporwave"),
                None,
                Some("bpm: 120\n"),
                None,
            )
            .expect("seed placeholder");
        assert_eq!(created.title, tonalang::collab::DEFAULT_SESSION_TITLE);

        // Fresh server instance reloads placeholder record from disk, then --open upgrades its title.
        let reloaded =
            tonalang::collab::CollabServer::with_storage(tmp_dir.join("sessions")).expect("srv2");
        super::seed_startup_open_files(
            &reloaded,
            "127.0.0.1:3000",
            std::slice::from_ref(&song_path),
        );
        let updated = reloaded
            .get_session("neon_arcade_1994_vaporwave")
            .expect("get session")
            .expect("updated session");
        assert_eq!(updated.title, "Neon Arcade 1994");
        std::fs::remove_dir_all(&tmp_dir).expect("clean temp dir");
    }

    #[test]
    fn shutdown_signal_error_stays_pending_instead_of_exiting_early() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("build runtime");
        rt.block_on(async {
            let ok_done = tokio::time::timeout(
                std::time::Duration::from_millis(50),
                super::await_signal_or_pend(Ok(()), "TEST_OK"),
            )
            .await;
            assert!(ok_done.is_ok(), "Ok signal must resolve shutdown promptly");

            let err_pending = tokio::time::timeout(
                std::time::Duration::from_millis(25),
                super::await_signal_or_pend(
                    Err(std::io::Error::other("simulated unavailable tty")),
                    "TEST_ERR",
                ),
            )
            .await;
            assert!(
                err_pending.is_err(),
                "Failed signal listener must stay pending instead of terminating server"
            );
        });
    }
}
