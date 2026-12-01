//! Wave 2A Gate-R Verification Suite (`M41`):
//! Collab P0-1/P0-2/P0-5/P0-8/P0-10/P1-1/P1-3/P1-5/P1-6, Server Hardening, Default Prefs, & `.mid`/`.als`.

#![cfg(feature = "server")]

mod collab_fixes;
mod server_hardening_and_interchange;
mod wave_r4;

use std::{
    collections::BTreeMap,
    io::{Read as _, Write as _},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use audio_engine::engine::input_capture::{WavEncodingFormat, encode_wav_bytes};
use tonalang::{
    agent_tools::{
        SharedRoomAgentPolicy, StudioWorkspaceState, WorkspaceToolSessionHandle,
        create_workspace_tool_registry_for_mode, create_workspace_tool_registry_for_session,
        with_proposal_only_workspace_tools,
    },
    collab::{
        ClockPing, ClockPong, CollabClientMessage, CollabServerEvent, CollabServerHandle,
        CollabSessionError, CollabSessionManager, CommentThread, MAX_ACTIVE_COLLAB_SESSIONS,
        MultiFileSurgicalEdit, NtpClockSyncEstimator, PeerPresenceFrame, ReviewCommentRequest,
        SessionRejectReason, SessionRole, SessionSnapshotRecord, SessionStorageBackend,
        SurgicalSpanEditOp, TransportSyncMode, compute_sha256_bytes_hex,
    },
    ffi_offline_render::parse_ableton_als_to_source,
    server_hardening::{
        BlobQuotaConfig, BlobQuotaError, ENV_TONA_SERVER_AUTH_RATE_LIMIT,
        ENV_TONA_SERVER_MAX_GLOBAL_BLOB_QUOTA_BYTES, ENV_TONA_SERVER_MAX_SESSION_BLOB_QUOTA_BYTES,
        ENV_TONA_SERVER_RENDER_RATE_LIMIT, HEADER_CONTENT_SECURITY_POLICY,
        HEADER_CROSS_ORIGIN_RESOURCE_POLICY, HEADER_REFERRER_POLICY, HEADER_RETRY_AFTER,
        HEADER_VALUE_CORP_CROSS_ORIGIN, HEADER_VALUE_CORP_SAME_ORIGIN,
        HEADER_VALUE_REFERRER_NO_REFERRER, STATUS_INSUFFICIENT_STORAGE, STATUS_TOO_MANY_REQUESTS,
        SlidingWindowRateLimiter, check_blob_disk_quota,
    },
    studio_preferences::UserPrefs,
    workspace::{
        TonaWorkspace,
        export_als_midi::{export_workspace_to_midi_smf, import_midi_smf_to_workspace},
    },
};
use tungstenite::{
    Message, WebSocket,
    client::IntoClientRequest as _,
    connect,
    http::{HeaderName, HeaderValue},
    stream::MaybeTlsStream,
};

const TEST_HTTP_TIMEOUT: Duration = Duration::from_secs(30);
const TEST_WS_TIMEOUT: Duration = Duration::from_secs(10);
const SERVER_STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const TOOL_EDIT_WORKSPACE_FILE: &str = "edit_workspace_file";
const TOOL_PROPOSE_WORKSPACE_EDIT: &str = "propose_workspace_edit";
const SHA_TEST_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_TEST_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

pub(crate) struct EphemeralServer {
    child: Child,
    pub(crate) port: u16,
    pub(crate) data_dir: tempfile::TempDir,
    _static_dir: tempfile::TempDir,
}

impl Drop for EphemeralServer {
    fn drop(&mut self) {
        if let Err(err) = self.child.kill() {
            tracing::debug!(error = %err, "Ephemeral tona-server already exited");
        }
        if let Err(err) = self.child.wait() {
            tracing::debug!(error = %err, "Failed waiting on ephemeral tona-server");
        }
    }
}

impl EphemeralServer {
    pub(crate) fn spawn(extra_args: &[&str], extra_env: &[(&str, &str)]) -> Self {
        let data_dir = tempfile::tempdir().expect("data_dir");
        let static_dir = tempfile::tempdir().expect("static_dir");
        std::fs::write(
            static_dir.path().join("index.html"),
            b"<!doctype html><html></html>",
        )
        .expect("index.html");
        let port = TcpListener::bind("127.0.0.1:0")
            .expect("bind")
            .local_addr()
            .expect("addr")
            .port();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_tona-server"));
        cmd.args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .arg("--data-dir")
            .arg(data_dir.path())
            .arg("--static-dir")
            .arg(static_dir.path())
            .args(extra_args)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for &(k, v) in extra_env {
            cmd.env(k, v);
        }
        let child = cmd.spawn().expect("spawn tona-server");
        let srv = Self {
            child,
            port,
            data_dir,
            _static_dir: static_dir,
        };
        let deadline = Instant::now() + SERVER_STARTUP_TIMEOUT;
        while Instant::now() < deadline {
            if TcpStream::connect(("127.0.0.1", port)).is_ok()
                && srv.status("GET", "/api/health", None, &[]) == 200
            {
                return srv;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        panic!("ephemeral tona-server on port {port} not healthy");
    }

    pub(crate) fn req(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        hdrs: &[(&str, &str)],
    ) -> (u16, String, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        s.set_read_timeout(Some(TEST_HTTP_TIMEOUT)).expect("rt");
        s.set_write_timeout(Some(TEST_HTTP_TIMEOUT)).expect("wt");
        let payload = body.unwrap_or(&[]);
        let mut head = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
            self.port
        );
        if body.is_some() {
            use std::fmt::Write as _;
            write!(head, "Content-Length: {}\r\n", payload.len()).expect("fmt");
        }
        for &(k, v) in hdrs {
            use std::fmt::Write as _;
            write!(head, "{k}: {v}\r\n").expect("fmt");
        }
        head.push_str("\r\n");
        s.write_all(head.as_bytes()).expect("write head");
        if !payload.is_empty() {
            s.write_all(payload).expect("write body");
        }
        s.flush().expect("flush");
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).expect("read");
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("delim");
        let hdr = String::from_utf8_lossy(&raw[..split]).into_owned();
        let st = hdr
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .expect("status")
            .parse::<u16>()
            .expect("u16");
        (st, hdr, raw[split + 4..].to_vec())
    }

    pub(crate) fn status(
        &self,
        m: &str,
        path: &str,
        body: Option<&[u8]>,
        hdrs: &[(&str, &str)],
    ) -> u16 {
        self.req(m, path, body, hdrs).0
    }
}

pub(crate) fn hdr_val(head: &str, name: &str) -> Option<String> {
    let target = name.to_ascii_lowercase();
    head.lines().skip(1).find_map(|line| {
        let (k, v) = line.split_once(':')?;
        (k.trim().to_ascii_lowercase() == target).then(|| v.trim().to_string())
    })
}

pub(crate) fn mgr_at(path: &Path) -> CollabSessionManager {
    CollabSessionManager::new(SessionStorageBackend::new(path, None).expect("storage"))
}

pub(crate) fn temp_mgr() -> (tempfile::TempDir, CollabSessionManager) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mgr = mgr_at(dir.path());
    (dir, mgr)
}

pub(crate) fn edit(
    peer: &str,
    rev: u64,
    start: usize,
    end: usize,
    text: &str,
) -> SurgicalSpanEditOp {
    SurgicalSpanEditOp {
        peer_id: String::from(peer),
        base_revision: rev,
        start_byte: start,
        end_byte: end,
        replacement_text: String::from(text),
        description: String::from("m41_op"),
    }
}

pub(crate) fn assert_lock_reject(ev: &CollabServerEvent, expected_track: &str) {
    assert!(
        matches!(
            ev,
            CollabServerEvent::Reject {
                reason: SessionRejectReason::TrackLockedByPeer { track_id, .. },
                ..
            } if track_id == expected_track
        ),
        "Expected TrackLockedByPeer({expected_track}), got {ev:?}"
    );
}

pub(crate) fn ws_open(
    url: &str,
    hdrs: &[(&'static str, &'static str)],
) -> WebSocket<MaybeTlsStream<TcpStream>> {
    let mut req = url.into_client_request().expect("req");
    for &(k, v) in hdrs {
        req.headers_mut()
            .insert(HeaderName::from_static(k), HeaderValue::from_static(v));
    }
    let (mut ws, _) = connect(req).expect("ws connect");
    if let MaybeTlsStream::Plain(s) = ws.get_mut() {
        s.set_read_timeout(Some(TEST_WS_TIMEOUT)).expect("timeout");
    }
    let _init = ws.read().expect("init SessionState");
    ws
}

pub(crate) fn ws_send(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>, msg: &CollabClientMessage) {
    let txt = serde_json::to_string(msg).expect("ser");
    ws.send(Message::Text(txt.into())).expect("send");
}

pub(crate) fn ws_next(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>) -> CollabServerEvent {
    let txt = ws.read().expect("read").into_text().expect("txt");
    serde_json::from_str(&txt).expect("parse")
}

pub(crate) fn pin(
    id: &str,
    hash: &str,
    peer: &str,
    file: &str,
    line: u32,
    track: Option<&str>,
) -> CommentThread {
    CommentThread::new_review_comment(ReviewCommentRequest {
        id,
        session_hash: hash,
        author_peer_id: peer,
        author_name: peer,
        author_color: "#38BDF8",
        timestamp_ms: 100,
        file_path: Some(String::from(file)),
        line: Some(line),
        track_id: track.map(String::from),
        bar_beat: None,
        initial_message_markdown: "Pin",
    })
}
