use super::*;

#[test]
fn b4_rejects_non_ascii_empty_and_duplicate_origin_and_host_headers() {
    use tonalang::collab::CollabServerHandle;

    const STATUS_BAD_REQUEST: u16 = 400;
    const STATUS_FORBIDDEN: u16 = 403;
    const RFC6455_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

    let srv = start_server_configured(&[], &[], None);
    let collab_tmp = tempfile::tempdir().expect("collab dir");
    let mgr = CollabServer::with_storage(collab_tmp.path()).expect("collab mgr");
    let mut collab_srv = CollabServerHandle::spawn("127.0.0.1:0", mgr).expect("spawn collab");

    for port in [srv.port, collab_srv.local_addr().port()] {
        let mut ws_non_ascii = format!(
            "GET /ws/session/b4cswsh HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: {RFC6455_KEY}\r\nSec-WebSocket-Version: 13\r\n\
             Origin: https://evil.example"
        )
        .into_bytes();
        ws_non_ascii.extend_from_slice(b"\x80\r\n\r\n");
        assert_eq!(send_raw_wire_bytes(port, &ws_non_ascii).0, STATUS_FORBIDDEN);

        let mut post_non_ascii = format!(
            "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n\
             Content-Length: 2\r\nConnection: close\r\nOrigin: https://evil.example"
        )
        .into_bytes();
        post_non_ascii.extend_from_slice(b"\x80\r\n\r\n{}");
        assert_eq!(
            send_raw_wire_bytes(port, &post_non_ascii).0,
            STATUS_FORBIDDEN
        );

        for forbidden_req in [
            format!(
                "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
                 Origin: http://127.0.0.1:{port}\r\nOrigin: https://evil.example\r\n\
                 Content-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            ),
            format!(
                "GET /ws/session/b4dup HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
                 Connection: Upgrade\r\nSec-WebSocket-Key: {RFC6455_KEY}\r\nSec-WebSocket-Version: 13\r\n\
                 Origin: http://127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\n\r\n"
            ),
            format!(
                "POST /api/sessions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
                 Origin:    \r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            ),
        ] {
            assert_eq!(
                send_raw_wire_bytes(port, forbidden_req.as_bytes()).0,
                STATUS_FORBIDDEN
            );
        }

        let dup_host = format!(
            "GET /api/sessions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nHost: evil.example\r\nConnection: close\r\n\r\n"
        );
        assert_eq!(
            send_raw_wire_bytes(port, dup_host.as_bytes()).0,
            STATUS_BAD_REQUEST
        );
        assert_eq!(
            send_raw_wire_bytes(
                port,
                b"GET /api/sessions HTTP/1.1\r\nHost: 127.0.0.1\x80\r\nConnection: close\r\n\r\n",
            )
            .0,
            STATUS_BAD_REQUEST
        );
    }
    collab_srv.stop();
}

#[test]
fn b5_enforces_ws_query_and_rest_rbac_read_only_get_and_session_cap() {
    use tonalang::collab::{
        CollabClientMessage, CollabServerEvent, CollabServerHandle, CollabSessionError,
        MAX_ACTIVE_COLLAB_SESSIONS, SessionRole, SurgicalSpanEditOp,
    };

    const CAP_TTL_SECS: u64 = 300;
    const SMALL_ACTIVE_CAP: usize = 3;
    const SIG_HEX_LEN: usize = 64;
    assert_eq!(MAX_ACTIVE_COLLAB_SESSIONS, 256);

    let tmp = tempfile::tempdir().expect("b5 tempdir");
    let mgr = CollabServer::with_storage(tmp.path().join("main")).expect("collab mgr");
    let hash = "b5rbac000001";
    let _seed = mgr
        .create_or_get_session(
            Some(hash),
            Some("B5"),
            Some(
                r#"bpm: 120
lead = PolySynth()
"#,
            ),
        )
        .expect("seed b5");
    let mut srv = CollabServerHandle::spawn("127.0.0.1:0", mgr.clone()).expect("spawn collab");
    let port = srv.local_addr().port();

    assert_eq!(
        ws_upgrade_status(port, &format!("/ws/session/{hash}?role=%ZZviewer"), &[]),
        400
    );

    let edit_op = SurgicalSpanEditOp {
        base_revision: 1,
        peer_id: String::from("probe_peer"),
        start_byte: 5,
        end_byte: 8,
        replacement_text: String::from("140"),
        description: String::from("rbac probe edit"),
    };
    let edit_msg_json = serde_json::to_string(&CollabClientMessage::SurgicalEdit {
        op: edit_op.clone(),
    })
    .expect("serialize SurgicalEdit");

    for q in [
        "role=read%5Fonly&role=viewer",
        "role=producer&r%6Fle=read%5Fonly",
        "role=instrumentalist&role=viewer",
        "role=unrecognized_tier",
        "role=",
    ] {
        let (mut ws, _) =
            tungstenite::connect(format!("{}?{q}", srv.ws_session_url(hash))).expect("connect ws");
        let _init = ws.read().expect("initial SessionState");
        ws.send(tungstenite::Message::Text(edit_msg_json.clone().into()))
            .expect("send edit");
        let txt = ws.read().expect("reply").into_text().expect("utf8");
        let ev: CollabServerEvent = serde_json::from_str(&txt).expect("parse event");
        assert!(matches!(ev, CollabServerEvent::PermissionDenied { role, .. } if role.is_viewer()));
        assert!(ws.close(None).is_ok());
    }

    let edit_body = serde_json::to_vec(&edit_op).expect("serialize edit_op");
    let viewer_cap = serde_json::to_string(&mgr.mint_capability_token(
        hash,
        SessionRole::ReadOnlyViewer,
        CAP_TTL_SECS,
    ))
    .expect("viewer cap");
    let prod_tok = mgr.mint_capability_token(hash, SessionRole::Producer, CAP_TTL_SECS);
    let mut forged_tok = prod_tok.clone();
    forged_tok.signature_hex = "0".repeat(SIG_HEX_LEN);
    let forged_cap = serde_json::to_string(&forged_tok).expect("forged cap");
    let prod_cap = serde_json::to_string(&prod_tok).expect("prod cap");
    let edit_path = format!("/api/sessions/{hash}/edit");
    let tona_path = format!("/api/tona/session/{hash}");
    let snap_path = format!("/api/sessions/{hash}/snapshots");

    for (path, payload, extra_hdr) in [
        (
            format!("{edit_path}?role=viewer"),
            edit_body.as_slice(),
            None,
        ),
        (
            edit_path.clone(),
            edit_body.as_slice(),
            Some(("X-Tona-Role", "bogus_role")),
        ),
        (
            edit_path.clone(),
            edit_body.as_slice(),
            Some(("X-Tona-Capability", viewer_cap.as_str())),
        ),
        (
            edit_path.clone(),
            edit_body.as_slice(),
            Some(("X-Tona-Capability", forged_cap.as_str())),
        ),
        (
            edit_path.clone(),
            edit_body.as_slice(),
            Some(("Origin", "https://evil.example")),
        ),
        (
            tona_path,
            edit_msg_json.as_bytes(),
            Some(("X-Tona-Role", "read_only")),
        ),
        (
            snap_path,
            br#"{"peer_id":"v1","label":"no"}"#.as_slice(),
            Some(("X-Tona-Role", "viewer")),
        ),
    ] {
        let mut hdrs = vec![("Content-Type", "application/json")];
        if let Some(h) = extra_hdr {
            hdrs.push(h);
        }
        assert_eq!(
            http_request_raw(port, "POST", &path, Some(payload), &hdrs).0,
            403,
            "{path}"
        );
    }
    assert_eq!(
        mgr.get_session(hash)
            .expect("ok")
            .expect("present")
            .revision,
        1
    );

    let (st_ok, _, _) = http_request_raw(
        port,
        "POST",
        &edit_path,
        Some(&edit_body),
        &[
            ("Content-Type", "application/json"),
            ("X-Tona-Capability", prod_cap.as_str()),
        ],
    );
    assert_eq!(st_ok, 200);
    assert_eq!(
        mgr.get_session(hash)
            .expect("ok")
            .expect("present")
            .revision,
        2
    );

    for missing in [
        "/api/sessions/nevercreated99",
        "/api/tona/session/nevercreated99",
    ] {
        let (st, hdrs, _) = http_request_raw(
            port,
            "GET",
            missing,
            None,
            &[("Origin", "https://evil.example")],
        );
        assert_eq!(st, 404);
        assert!(
            !hdrs
                .to_ascii_lowercase()
                .contains("access-control-allow-origin")
        );
    }
    assert!(mgr.get_session("nevercreated99").expect("lookup").is_none());
    srv.stop();

    let cap_store = SessionStorageBackend::new(tmp.path().join("cap"), None).expect("storage");
    let cap_mgr = CollabServer::with_max_active_sessions(cap_store, SMALL_ACTIVE_CAP);
    let mut cap_srv = CollabServerHandle::spawn("127.0.0.1:0", cap_mgr.clone()).expect("spawn");
    for idx in 0..SMALL_ACTIVE_CAP {
        let b = format!(r#"{{"hash":"capsess{idx:04}"}}"#);
        let st = http_request_raw(
            cap_srv.local_addr().port(),
            "POST",
            "/api/sessions",
            Some(b.as_bytes()),
            &[("Content-Type", "application/json")],
        )
        .0;
        assert_eq!(st, 200);
    }
    assert_eq!(
        cap_mgr.try_create_or_get_session(Some("overflow01"), None, None),
        Err(CollabSessionError::SessionLimitExceeded {
            max_sessions: SMALL_ACTIVE_CAP
        })
    );
    let st_503 = http_request_raw(
        cap_srv.local_addr().port(),
        "POST",
        "/api/sessions",
        Some(br#"{"hash":"overflow02"}"#),
        &[("Content-Type", "application/json")],
    )
    .0;
    assert_eq!(st_503, 503);
    cap_srv.stop();
}

#[test]
fn b7_enforces_loopback_bind_cloud_nosniff_bounded_subscribers_tcp_sem_and_body_limits() {
    use tonalang::collab::{
        CollabClientMessage, CollabServerHandle, MAX_SUBSCRIBER_EVENT_QUEUE,
        ws::{
            AxumBodyReadError, MAX_CONCURRENT_TCP_CONNECTIONS, MAX_TOTAL_BODY_READ_DURATION,
            bind_nonblocking_std_listener, read_axum_body_bytes_bounded_with_timeouts,
            serve_hardened_http1_router_with_max_connections,
        },
    };

    const OVERFLOW_EXTRA: usize = 40;
    const TEST_TCP_SEM_CAP: usize = 2;
    const SMALL_BODY_CAP: usize = 64;
    const HUGE_CL: usize = 1_048_576;

    assert_eq!(MAX_CONCURRENT_TCP_CONNECTIONS, 256);
    assert_eq!(MAX_SUBSCRIBER_EVENT_QUEUE, 512);
    assert_eq!(MAX_TOTAL_BODY_READ_DURATION, Duration::from_secs(30));

    let tmp = tempfile::tempdir().expect("b7 tempdir");
    let mgr = CollabServer::with_storage(tmp.path()).expect("collab mgr");

    for non_loopback in ["0.0.0.0:0", "[::]:0"] {
        let io_err = CollabServerHandle::try_bind(non_loopback, mgr.clone()).expect_err("reject");
        assert_eq!(io_err.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(io_err.to_string().contains("tona-server --auth-token"));
        assert!(
            CollabServerHandle::spawn(non_loopback, mgr.clone())
                .expect_err("spawn reject")
                .contains("tona-server --auth-token")
        );
    }

    let mut srv = CollabServerHandle::bind("127.0.0.1:0", mgr.clone()).expect("bind loopback");
    let html_blob = b"<script>alert(1)</script>";
    assert_eq!(
        http_request_raw(
            srv.local_addr().port(),
            "PUT",
            "/cloud/p.html",
            Some(html_blob),
            &[]
        )
        .0,
        200
    );
    let (st_get, hdrs_get, body_get) =
        http_request_raw(srv.local_addr().port(), "GET", "/cloud/p.html", None, &[]);
    assert_eq!(st_get, 200);
    assert_eq!(body_get, html_blob);
    let lower = hdrs_get.to_ascii_lowercase();
    assert!(
        lower.contains("content-type: application/octet-stream"),
        "{hdrs_get}"
    );
    assert!(
        lower.contains("x-content-type-options: nosniff"),
        "{hdrs_get}"
    );

    let tona_srv = start_server_configured(&[], &[("TONA_SERVER_MAX_TEXT_BODY_BYTES", "64")], None);
    let oversized_hdr = format!(
        "POST /api/vibe/compile HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: {HUGE_CL}\r\nConnection: close\r\n\r\n",
        tona_srv.port
    );
    assert_eq!(
        send_raw_wire_bytes(tona_srv.port, oversized_hdr.as_bytes()).0,
        413
    );

    let (sub_id, _, rx) = mgr
        .subscribe_session_with_id("b7boundedsub")
        .expect("subscribe");
    for cursor in 0..(MAX_SUBSCRIBER_EVENT_QUEUE + OVERFLOW_EXTRA) {
        let _ev = mgr
            .handle_client_message(
                "b7boundedsub",
                CollabClientMessage::UpdateCursor {
                    peer_id: String::from("fast_sender"),
                    cursor_byte: cursor,
                    active_section: None,
                    active_instrument: None,
                },
            )
            .expect("broadcast");
    }
    let mut drained = 0_usize;
    while let Ok(_ev) = rx.try_recv() {
        drained += 1;
    }
    assert_eq!(drained, MAX_SUBSCRIBER_EVENT_QUEUE);
    drop(rx);
    let _prune = mgr
        .handle_client_message(
            "b7boundedsub",
            CollabClientMessage::UpdateCursor {
                peer_id: String::from("fast_sender"),
                cursor_byte: 0,
                active_section: None,
                active_instrument: None,
            },
        )
        .expect("prune disconnected");
    mgr.unsubscribe_session("b7boundedsub", sub_id);
    srv.stop();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("rt");
    rt.block_on(async {
        let drip = futures_util::stream::unfold(0_u8, |n| async move {
            tokio::time::sleep(Duration::from_millis(35)).await;
            Some((
                Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"a")),
                n.wrapping_add(1),
            ))
        });
        let res = read_axum_body_bytes_bounded_with_timeouts(
            axum::body::Body::from_stream(drip),
            SMALL_BODY_CAP,
            Duration::from_millis(120),
            Duration::from_millis(90),
        )
        .await;
        assert_eq!(res, Err(AxumBodyReadError::TimedOut));

        let (listener, addr) = bind_nonblocking_std_listener("127.0.0.1:0").expect("listener");
        let (tx, srx) = tokio::sync::watch::channel(false);
        let router = axum::Router::new().route("/ok", axum::routing::get(|| async { "ok" }));
        let task = tokio::spawn(serve_hardened_http1_router_with_max_connections(
            listener,
            router,
            srx,
            TEST_TCP_SEM_CAP,
        ));
        let hold_a = tokio::net::TcpStream::connect(addr).await.expect("hold a");
        let hold_b = tokio::net::TcpStream::connect(addr).await.expect("hold b");
        tokio::time::sleep(Duration::from_millis(25)).await;
        let mut excess = tokio::net::TcpStream::connect(addr).await.expect("excess");
        let mut probe = [0_u8; 8];
        let n = match tokio::time::timeout(
            Duration::from_millis(500),
            tokio::io::AsyncReadExt::read(&mut excess, &mut probe),
        )
        .await
        .expect("excess closed promptly")
        {
            Ok(bytes) => bytes,
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::UnexpectedEof
                ) =>
            {
                0
            }
            Err(err) => panic!("unexpected excess socket read error: {err}"),
        };
        assert_eq!(n, 0);
        drop((hold_a, hold_b));
        assert!(tx.send(true).is_ok());
        assert!(task.await.expect("join").is_ok());
    });
}

#[test]
fn r2_blocks_dup_role_malformed_cap_viewer_mint_timing_and_multiline_json() {
    use tonalang::collab::{CollabClientMessage, CollabServerEvent, CollabServerHandle};

    let srv = start_server_configured(&[], &[], None);
    let tmp = tempfile::tempdir().expect("r2 tempdir");
    let mgr = CollabServer::with_storage(tmp.path()).expect("collab mgr");
    let mut csrv = CollabServerHandle::spawn("127.0.0.1:0", mgr).expect("spawn collab");
    let cport = csrv.local_addr().port();

    // 1. Multi-line JSON payloads (`\n` escapes) succeed on /api/sessions, /api/tona/lens, /api/tona/touch_completions.
    let (st_create, _, _) = http_request_raw(
        cport,
        "POST",
        "/api/sessions",
        Some(br#"{"hash":"r2seed01","title":"Seed","code":"bpm: 120\nlead = PolySynth()\n"}"#),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(st_create, 200);
    let (st_lens, _, _) = http_request_raw(
        cport,
        "POST",
        "/api/tona/lens",
        Some(br#"{"code":"bpm: 124\npad = PolySynth()\n"}"#),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(st_lens, 200);
    let (st_comp, _, _) = http_request_raw(
        cport,
        "POST",
        "/api/tona/touch_completions",
        Some(br#"{"code":"bpm: 124\npad = ","cursor_byte":15}"#),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(st_comp, 200);

    // 2. Duplicate JSON `"role"` keys and malformed `"capability_token"` fail closed on REST (403).
    for bad_body in [
        r#"{"role":"viewer","role":"viewer","base_revision":1,"peer_id":"p","start_byte":5,"end_byte":8,"replacement_text":"140","description":"dup"}"#,
        r#"{"role":"owner","role":"viewer","base_revision":1,"peer_id":"p","start_byte":5,"end_byte":8,"replacement_text":"140","description":"mix"}"#,
        r#"{"capability_token":"forged","base_revision":1,"peer_id":"p","start_byte":5,"end_byte":8,"replacement_text":"140","description":"cap"}"#,
    ] {
        let (st, _, _) = http_request_raw(
            cport,
            "POST",
            "/api/sessions/r2seed01/edit",
            Some(bad_body.as_bytes()),
            &[("Content-Type", "application/json")],
        );
        assert_eq!(st, 403, "expected 403 for payload {bad_body}");
    }

    // 3. Viewers cannot mint new sessions via POST /api/tona/session/<new> or WS /ws/session/<new>.
    let (st_mint, _, _) = http_request_raw(
        cport,
        "POST",
        "/api/tona/session/r2viewermint?role=viewer",
        Some(br#"{"type":"join","peer_id":"v1","display_name":"V","color_hex":"000000"}"#),
        &[("Content-Type", "application/json")],
    );
    assert_eq!(st_mint, 404);
    assert_eq!(
        http_request_raw(cport, "GET", "/api/sessions/r2viewermint", None, &[]).0,
        404
    );

    // 4. ReadOnlyViewer cannot broadcast TimingSync or SetTransportSyncMode.
    let timing_res = csrv
        .manager()
        .handle_authenticated_client_message(
            "r2seed01",
            Some(tonalang::collab::SessionRole::ReadOnlyViewer),
            None,
            1_800_000_000,
            CollabClientMessage::TimingSync {
                peer_id: String::from("evil_viewer"),
                current_beat: 999.0,
                bpm: 300.0,
                client_timestamp_ms: 1,
            },
        )
        .expect("timing check");
    assert!(matches!(
        timing_res,
        CollabServerEvent::PermissionDenied { .. }
    ));

    // 5. POST /api/vibe/command honors X-Tona-Role: viewer (403) & GET /api/vibe/blobs/<sha>?session_id=<ghost> never creates a session.
    let (st_cmd, _, _) = http_request_raw(
        srv.port,
        "POST",
        "/api/vibe/command",
        Some(br#"{"cmd":"load_script","code":"bpm: 199\n","session_id":"r2cmd01"}"#),
        &[
            ("Content-Type", "application/json"),
            ("X-Tona-Role", "viewer"),
        ],
    );
    assert_eq!(st_cmd, 403);
    let missing_sha = "0".repeat(64);
    let (st_blob, _, _) = http_request_raw(
        srv.port,
        "GET",
        &format!("/api/vibe/blobs/{missing_sha}?session_id=r2ghostblob1"),
        None,
        &[],
    );
    assert_eq!(st_blob, 404);
    assert_eq!(
        http_request_raw(srv.port, "GET", "/api/sessions/r2ghostblob1", None, &[]).0,
        404
    );
    csrv.stop();
}
