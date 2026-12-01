//! Asynchronous `axum` WebSocket event loop, `M39.10` connection-bound RBAC state, and
//! non-blocking outbound session broadcast delivery (`0` polling `Ping` frames).

use std::{
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::Duration,
};

use axum::extract::ws::{CloseFrame, Message, WebSocket, close_code};
use futures_util::SinkExt;
use tokio::sync::watch;

use crate::collab::{
    CapabilityToken, CollabClientMessage, CollabServerEvent, CollabSessionManager, SessionRole,
    SubscriberId, current_unix_ms, normalize_peer_handle, types,
};

/// Poll cadence (`5 ms`, well within [`super::WS_READ_POLL_TIMEOUT_MS`]) draining the session's
/// `mpsc::Receiver<CollabServerEvent>` inside `tokio::select!` without sending network `Ping`s.
const WS_BROADCAST_DRAIN_INTERVAL: Duration = Duration::from_millis(5);

/// Maximum idle connection silence (`300 s` without inbound frames or outbound broadcasts) before
/// closing stale half-open WebSocket connections cleanly.
const WS_IDLE_CONNECTION_TIMEOUT: Duration = Duration::from_secs(300);

pub(super) struct WsSubscriptionGuard {
    manager: CollabSessionManager,
    session_hash: String,
    subscriber_id: SubscriberId,
    bound_peer_id: Arc<std::sync::Mutex<Option<String>>>,
    _slot_guard: Option<Arc<dyn Send + Sync>>,
}

impl WsSubscriptionGuard {
    pub(super) fn new(
        manager: CollabSessionManager,
        session_hash: String,
        subscriber_id: SubscriberId,
        slot_guard: Option<Arc<dyn Send + Sync>>,
    ) -> Self {
        Self {
            manager,
            session_hash,
            subscriber_id,
            bound_peer_id: Arc::new(std::sync::Mutex::new(None)),
            _slot_guard: slot_guard,
        }
    }

    pub(super) const fn subscriber_id(&self) -> SubscriberId {
        self.subscriber_id
    }

    pub(super) fn record_peer_id(&self, peer_id: &str) {
        let clean = peer_id.trim();
        if clean.is_empty() {
            return;
        }
        let mut guard = self
            .bound_peer_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.as_deref() != Some(clean) {
            *guard = Some(String::from(clean));
        }
    }
}

impl Drop for WsSubscriptionGuard {
    fn drop(&mut self) {
        let peer_opt = self
            .bound_peer_id
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        self.manager.unsubscribe_session_with_peer(
            &self.session_hash,
            self.subscriber_id,
            peer_opt.as_deref(),
        );
    }
}

#[must_use]
pub fn client_message_peer_id(msg: &CollabClientMessage) -> Option<&str> {
    use CollabClientMessage as M;
    match msg {
        M::Join { peer_id, .. }
        | M::TouchStart { peer_id, .. }
        | M::TouchMove { peer_id, .. }
        | M::UpdateCursor { peer_id, .. }
        | M::LiveSeek { peer_id, .. }
        | M::JumpToSection { peer_id, .. }
        | M::MorphToSection { peer_id, .. }
        | M::PunchInFx { peer_id, .. }
        | M::CreateSnapshot { peer_id, .. }
        | M::RestoreRevision { peer_id, .. }
        | M::SliderSlidie { peer_id, .. }
        | M::TimingSync { peer_id, .. }
        | M::SetTransportSyncMode { peer_id, .. }
        | M::SampleCasPublished { peer_id, .. } => Some(peer_id.as_str()),
        M::SurgicalEdit { op } | M::TouchEnd { op } => Some(op.peer_id.as_str()),
        M::SubmitOp { record } => Some(record.author.as_str()),
        M::MultiFileEdit { edit } => Some(edit.peer_id.as_str()),
        M::ReplyCommentThread { author_peer_id, .. } => Some(author_peer_id.as_str()),
        M::SendChatMessage { message } => Some(message.author_peer_id.as_str()),
        M::PresenceFrame { frame } => Some(frame.peer_id.as_str()),
        M::BroadcastTransportKeyframe { keyframe } => Some(keyframe.initiated_by.as_str()),
        M::CreateCommentPin { thread } => Some(thread.author_peer_id.as_str()),
        M::ResolveCommentThread { .. }
        | M::RemoteVstCommand { .. }
        | M::RequestTelemetry
        | M::ClockPing { .. } => None,
    }
}

/// Maximum UTF-8 byte length of a WebSocket `CloseFrame` reason per RFC 6455 §5.5
/// (`125` maximum control-frame payload bytes minus the 2-byte status code = `123` bytes).
const MAX_WS_CLOSE_REASON_BYTES: usize = 123;

#[must_use]
fn truncate_rfc6455_close_reason(reason: &str) -> String {
    if reason.len() <= MAX_WS_CLOSE_REASON_BYTES {
        return String::from(reason);
    }
    let mut end = MAX_WS_CLOSE_REASON_BYTES;
    while end > 0 && !reason.is_char_boundary(end) {
        end -= 1;
    }
    String::from(&reason[..end])
}

#[derive(serde::Deserialize)]
struct LegacySubmitEditFrame {
    #[serde(rename = "type")]
    msg_type: String,
    #[serde(default)]
    base_revision: Option<u64>,
    new_source: String,
    #[serde(default)]
    peer_id: Option<String>,
    #[serde(default)]
    relative_path: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Default)]
pub(super) struct StrictJsonAuthMeta {
    pub(super) role: Option<SessionRole>,
    pub(super) peer_id: Option<String>,
    pub(super) capability_token: Option<CapabilityToken>,
    pub(super) invalid_capability_token: bool,
}

/// Strictly inspects EVERY top-level `role`, `peer_id`/`author`, and `capability_token` entry in a
/// JSON object without failing open on duplicate keys (`{"role":"viewer","role":"viewer"}`) or
/// malformed capability tokens (`{"capability_token":"forged"}`).
#[must_use]
pub(super) fn parse_json_auth_meta_strict(json: &str) -> StrictJsonAuthMeta {
    struct AuthMetaVisitor;

    impl<'de> serde::de::Visitor<'de> for AuthMetaVisitor {
        type Value = StrictJsonAuthMeta;

        fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.write_str("a JSON object with optional role, peer_id, and capability_token fields")
        }

        fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::MapAccess<'de>,
        {
            let mut out = StrictJsonAuthMeta::default();
            let mut saw_capability_key = false;
            while let Some(key) = map.next_key::<String>()? {
                if key == "role" {
                    let val: serde_json::Value = map.next_value()?;
                    if !val.is_null() {
                        let parsed = val
                            .as_str()
                            .map_or(SessionRole::ReadOnlyViewer, parse_session_role_fail_closed);
                        out.role = Some(out.role.map_or(parsed, |prev| prev.min(parsed)));
                    }
                } else if key == "peer_id" || key == "author" {
                    let val: serde_json::Value = map.next_value()?;
                    if out.peer_id.is_none()
                        && let Some(raw_pid) = val.as_str().map(str::trim).filter(|s| !s.is_empty())
                    {
                        out.peer_id = Some(String::from(raw_pid));
                    }
                } else if key == "capability_token" {
                    let val: serde_json::Value = map.next_value()?;
                    if saw_capability_key {
                        out.invalid_capability_token = true;
                        out.capability_token = None;
                    } else {
                        saw_capability_key = true;
                        if !val.is_null() {
                            match serde_json::from_value::<CapabilityToken>(val) {
                                Ok(tok) => out.capability_token = Some(tok),
                                Err(err) => {
                                    tracing::debug!(error = %err, "Rejected malformed capability_token in JSON payload");
                                    out.invalid_capability_token = true;
                                }
                            }
                        }
                    }
                } else {
                    map.next_value::<serde::de::IgnoredAny>()?;
                }
            }
            Ok(out)
        }
    }

    let trimmed = json.trim_start();
    if !trimmed.starts_with('{') {
        return StrictJsonAuthMeta::default();
    }
    let mut de = serde_json::Deserializer::from_str(trimmed);
    serde::Deserializer::deserialize_map(&mut de, AuthMetaVisitor).unwrap_or_else(|err| {
        tracing::debug!(error = %err, "Failed scanning top-level JSON object for RBAC metadata");
        StrictJsonAuthMeta::default()
    })
}

#[derive(Debug, Clone, Default)]
struct WsConnectionAuthState {
    query_role: Option<SessionRole>,
    session_role: Option<SessionRole>,
    peer_id: Option<String>,
}

enum WsFrameOutcome {
    Continue(Option<String>),
    CloseInvalidJson(String),
}

fn lookup_ws_peer_role(
    manager: &CollabSessionManager,
    session_hash: &str,
    peer_id: Option<&str>,
) -> Option<SessionRole> {
    let pid = peer_id.map(str::trim).filter(|s| !s.is_empty())?;
    manager.peer_session_role_if_exists(session_hash, pid)
}

/// Strictly RFC 3986 percent-decodes a query parameter key or value, rejecting truncated `%XX`,
/// invalid hex digits, NUL/control characters, and non-UTF-8 sequences.
pub(super) fn percent_decode_query_component_strict(raw: &str) -> Result<String, &'static str> {
    const ASCII_DEL: u8 = 0x7F;
    const MIN_PRINTABLE_ASCII: u8 = 0x20;
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        let byte = if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return Err("Malformed percent-encoding in query parameter");
            }
            let hi = (bytes[idx + 1] as char)
                .to_digit(16)
                .ok_or("Invalid hex digit in query parameter percent-encoding")?;
            let lo = (bytes[idx + 2] as char)
                .to_digit(16)
                .ok_or("Invalid hex digit in query parameter percent-encoding")?;
            idx += 3;
            ((hi << 4) | lo) as u8
        } else {
            let b = bytes[idx];
            idx += 1;
            b
        };
        if byte < MIN_PRINTABLE_ASCII || byte == ASCII_DEL {
            return Err("Disallowed control character in query parameter");
        }
        decoded.push(byte);
    }
    String::from_utf8(decoded).map_err(|err| {
        tracing::debug!(error = %err, "Rejected non-UTF-8 percent-encoded query parameter");
        "Query parameter is not valid UTF-8"
    })
}

/// Parses a collaborative role token into [`SessionRole`], returning `None` on unrecognized values.
#[must_use]
pub(super) fn parse_ws_session_role(raw: &str) -> Option<SessionRole> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "viewer" | "read_only_viewer" | "readonly" | "read_only" => {
            Some(SessionRole::ReadOnlyViewer)
        }
        "reviewer" | "comment_only" | "commenter" => Some(SessionRole::CommentOnly),
        "jammer" | "instrumentalist" => Some(SessionRole::Jammer),
        "producer" | "editor" => Some(SessionRole::Producer),
        "owner" | "admin" => Some(SessionRole::Owner),
        _ => None,
    }
}

/// Parses a collaborative role token, failing closed to [`SessionRole::ReadOnlyViewer`] when empty
/// or unrecognized (never elevating unknown roles to [`SessionRole::Producer`]).
#[must_use]
pub(super) fn parse_session_role_fail_closed(raw: &str) -> SessionRole {
    parse_ws_session_role(raw).unwrap_or(SessionRole::ReadOnlyViewer)
}

/// Strictly parses ALL `role` query parameters in `query` (percent-decoding keys and values),
/// rejecting malformed `%XX` encodings, failing closed to [`SessionRole::ReadOnlyViewer`] on any
/// empty/unrecognized `role` parameter, and combining duplicate `role=` parameters using the
/// least-privileged [`SessionRole`].
pub(super) fn parse_ws_query_role_strict(query: &str) -> Result<Option<SessionRole>, &'static str> {
    let clean = query.strip_prefix('?').unwrap_or(query);
    if clean.is_empty() {
        return Ok(None);
    }
    let mut least_privileged: Option<SessionRole> = None;
    for pair in clean.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_key, raw_val_opt) = match pair.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (pair, None),
        };
        let decoded_key = percent_decode_query_component_strict(raw_key)?;
        let decoded_val_opt = match raw_val_opt {
            Some(v) => Some(percent_decode_query_component_strict(v)?),
            None => None,
        };
        if decoded_key.trim().eq_ignore_ascii_case("role") {
            let role = match decoded_val_opt.as_deref() {
                Some(val) => parse_session_role_fail_closed(val),
                None => SessionRole::ReadOnlyViewer,
            };
            least_privileged = Some(least_privileged.map_or(role, |prev| prev.min(role)));
        }
    }
    Ok(least_privileged)
}

fn serialize_server_event_opt(ev: &CollabServerEvent) -> Option<String> {
    match serde_json::to_string(ev) {
        Ok(json) => Some(json),
        Err(err) => {
            tracing::warn!(error = %err, "Failed to serialize CollabServerEvent");
            None
        }
    }
}

fn sync_bound_subscriber_peer(
    manager: &CollabSessionManager,
    session_hash: &str,
    subscriber_id: Option<SubscriberId>,
    peer_id: Option<&str>,
) {
    if let (Some(sub_id), Some(pid)) = (subscriber_id, peer_id) {
        manager.bind_subscriber_peer(session_hash, sub_id, pid);
    }
}

fn check_ws_peer_spoofing(
    conn_auth: &WsConnectionAuthState,
    claimed_peer_id: Option<&str>,
) -> Option<WsFrameOutcome> {
    let raw_claimed = claimed_peer_id?;
    let claimed = raw_claimed.trim();
    let norm_claimed = normalize_peer_handle(claimed);
    if claimed.is_empty() || norm_claimed.is_empty() {
        let reason = match conn_auth.peer_id.as_deref() {
            Some(bound) => format!(
                "Peer ID spoofing rejected: WebSocket connection is bound to '{bound}', empty peer_id is not allowed"
            ),
            None => String::from(
                "Peer ID validation rejected: empty peer_id is not allowed on peer-authored WebSocket frames",
            ),
        };
        let denied = CollabServerEvent::PermissionDenied {
            role: conn_auth
                .session_role
                .or(conn_auth.query_role)
                .unwrap_or(SessionRole::ReadOnlyViewer),
            reason,
        };
        return Some(WsFrameOutcome::Continue(serialize_server_event_opt(
            &denied,
        )));
    }
    let bound = conn_auth.peer_id.as_deref()?;
    if norm_claimed != normalize_peer_handle(bound) {
        let reason = format!(
            "Peer ID spoofing rejected: WebSocket connection is bound to '{bound}', not '{claimed}'"
        );
        let denied = CollabServerEvent::PermissionDenied {
            role: conn_auth
                .session_role
                .or(conn_auth.query_role)
                .unwrap_or(SessionRole::ReadOnlyViewer),
            reason,
        };
        return Some(WsFrameOutcome::Continue(serialize_server_event_opt(
            &denied,
        )));
    }
    None
}

fn evaluate_ws_client_text_frame(
    session_hash: &str,
    manager: &CollabSessionManager,
    subscriber_id: Option<SubscriberId>,
    conn_auth: &mut WsConnectionAuthState,
    text_str: &str,
) -> WsFrameOutcome {
    let frame_meta = parse_json_auth_meta_strict(text_str);
    if frame_meta.invalid_capability_token {
        let denied = CollabServerEvent::PermissionDenied {
            role: SessionRole::ReadOnlyViewer,
            reason: String::from("Malformed or duplicate capability_token in WebSocket frame"),
        };
        return WsFrameOutcome::Continue(serialize_server_event_opt(&denied));
    }
    let frame_claimed_role = frame_meta.role;
    let now_unix_s = current_unix_ms() / 1_000;

    match serde_json::from_str::<CollabClientMessage>(text_str) {
        Ok(client_msg) => {
            let raw_msg_peer_id = client_message_peer_id(&client_msg);
            if let Some(spoof_outcome) = check_ws_peer_spoofing(conn_auth, raw_msg_peer_id) {
                return spoof_outcome;
            }
            let msg_peer_id = raw_msg_peer_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            if let CollabClientMessage::Join { ref peer_id, .. } = client_msg {
                let clean_pid = peer_id.trim();
                if !clean_pid.is_empty() && conn_auth.peer_id.is_none() {
                    conn_auth.peer_id = Some(String::from(clean_pid));
                }
                let joined_reg_role = lookup_ws_peer_role(manager, session_hash, Some(clean_pid));
                let tightened = [
                    conn_auth.query_role,
                    conn_auth.session_role,
                    frame_claimed_role,
                    joined_reg_role,
                ]
                .into_iter()
                .flatten()
                .min();
                if tightened.is_some() {
                    conn_auth.session_role = tightened;
                }
            } else if conn_auth.peer_id.is_none()
                && !matches!(client_msg, CollabClientMessage::PresenceFrame { .. })
                && let Some(pid) = msg_peer_id
            {
                let reg_role = lookup_ws_peer_role(manager, session_hash, Some(pid.as_str()));
                conn_auth.peer_id = Some(pid);
                if let Some(r) = reg_role {
                    conn_auth.session_role = Some(match conn_auth.session_role {
                        Some(prev) => prev.min(r),
                        None => r,
                    });
                }
            }
            let bound_peer_role =
                lookup_ws_peer_role(manager, session_hash, conn_auth.peer_id.as_deref());
            sync_bound_subscriber_peer(
                manager,
                session_hash,
                subscriber_id,
                conn_auth.peer_id.as_deref(),
            );
            let effective_conn_role = [
                conn_auth.query_role,
                conn_auth.session_role,
                bound_peer_role,
                frame_claimed_role,
            ]
            .into_iter()
            .flatten()
            .min();
            let broadcast_handled_by_manager = matches!(
                client_msg,
                CollabClientMessage::SurgicalEdit { .. }
                    | CollabClientMessage::SubmitOp { .. }
                    | CollabClientMessage::MultiFileEdit { .. }
                    | CollabClientMessage::TouchStart { .. }
                    | CollabClientMessage::TouchMove { .. }
                    | CollabClientMessage::TouchEnd { .. }
                    | CollabClientMessage::CreateCommentPin { .. }
                    | CollabClientMessage::ReplyCommentThread { .. }
                    | CollabClientMessage::ResolveCommentThread { .. }
                    | CollabClientMessage::SendChatMessage { .. }
                    | CollabClientMessage::UpdateCursor { .. }
                    | CollabClientMessage::LiveSeek { .. }
                    | CollabClientMessage::JumpToSection { .. }
                    | CollabClientMessage::MorphToSection { .. }
                    | CollabClientMessage::PunchInFx { .. }
                    | CollabClientMessage::CreateSnapshot { .. }
                    | CollabClientMessage::RestoreRevision { .. }
                    | CollabClientMessage::SliderSlidie { .. }
                    | CollabClientMessage::TimingSync { .. }
                    | CollabClientMessage::PresenceFrame { .. }
                    | CollabClientMessage::BroadcastTransportKeyframe { .. }
                    | CollabClientMessage::SetTransportSyncMode { .. }
                    | CollabClientMessage::SampleCasPublished { .. }
            );
            match manager.handle_authenticated_client_message(
                session_hash,
                effective_conn_role,
                frame_meta.capability_token.as_ref(),
                now_unix_s,
                client_msg,
            ) {
                Ok(reply_ev) => {
                    let direct_error_or_denial = matches!(
                        reply_ev,
                        CollabServerEvent::PermissionDenied { .. }
                            | CollabServerEvent::Reject { .. }
                            | CollabServerEvent::Error { .. }
                    );
                    if direct_error_or_denial || !broadcast_handled_by_manager {
                        WsFrameOutcome::Continue(serialize_server_event_opt(&reply_ev))
                    } else {
                        WsFrameOutcome::Continue(None)
                    }
                }
                Err(err_msg) => {
                    let err_ev = CollabServerEvent::Error { message: err_msg };
                    WsFrameOutcome::Continue(serialize_server_event_opt(&err_ev))
                }
            }
        }
        Err(e) => match serde_json::from_str::<types::OpLogRecord>(text_str) {
            Ok(record) => {
                if let Some(spoof_outcome) =
                    check_ws_peer_spoofing(conn_auth, Some(record.author.as_str()))
                {
                    return spoof_outcome;
                }
                if conn_auth.peer_id.is_none() && !record.author.trim().is_empty() {
                    conn_auth.peer_id = Some(String::from(record.author.trim()));
                }
                sync_bound_subscriber_peer(
                    manager,
                    session_hash,
                    subscriber_id,
                    conn_auth.peer_id.as_deref(),
                );
                let bound_peer_role =
                    lookup_ws_peer_role(manager, session_hash, conn_auth.peer_id.as_deref());
                let effective_conn_role = [
                    conn_auth.query_role,
                    conn_auth.session_role,
                    bound_peer_role,
                    frame_claimed_role,
                ]
                .into_iter()
                .flatten()
                .min();
                match manager.handle_authenticated_client_message(
                    session_hash,
                    effective_conn_role,
                    frame_meta.capability_token.as_ref(),
                    now_unix_s,
                    CollabClientMessage::SubmitOp { record },
                ) {
                    Ok(
                        ref reply_ev @ (CollabServerEvent::PermissionDenied { .. }
                        | CollabServerEvent::Reject { .. }
                        | CollabServerEvent::Error { .. }),
                    ) => WsFrameOutcome::Continue(serialize_server_event_opt(reply_ev)),
                    Ok(_) => WsFrameOutcome::Continue(None),
                    Err(err_msg) => {
                        let err_ev = CollabServerEvent::Error { message: err_msg };
                        WsFrameOutcome::Continue(serialize_server_event_opt(&err_ev))
                    }
                }
            }
            Err(op_err) => match serde_json::from_str::<LegacySubmitEditFrame>(text_str) {
                Ok(submit) if submit.msg_type.eq_ignore_ascii_case("submit_edit") => {
                    if let Some(spoof_outcome) =
                        check_ws_peer_spoofing(conn_auth, submit.peer_id.as_deref())
                    {
                        return spoof_outcome;
                    }
                    if conn_auth.peer_id.is_none()
                        && let Some(ref pid) = submit.peer_id
                        && !pid.trim().is_empty()
                    {
                        conn_auth.peer_id = Some(String::from(pid.trim()));
                    }
                    sync_bound_subscriber_peer(
                        manager,
                        session_hash,
                        subscriber_id,
                        conn_auth.peer_id.as_deref(),
                    );
                    let peer_id = submit
                        .peer_id
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or(conn_auth.peer_id.as_deref())
                        .unwrap_or(super::DEFAULT_SNAPSHOT_PEER_ID)
                        .to_string();
                    let bound_peer_role =
                        lookup_ws_peer_role(manager, session_hash, Some(peer_id.as_str()));
                    let effective_conn_role = [
                        conn_auth.query_role,
                        conn_auth.session_role,
                        bound_peer_role,
                        frame_claimed_role,
                    ]
                    .into_iter()
                    .flatten()
                    .min();
                    let rel_path = submit
                        .relative_path
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("main.tona");
                    let (cur_rev, cur_len) = match manager.get_session(session_hash) {
                        Ok(Some(view)) => {
                            let file_len = if rel_path == "main.tona" {
                                view.files
                                    .get("main.tona")
                                    .map_or(view.source.len(), String::len)
                            } else {
                                view.files.get(rel_path).map_or(0, String::len)
                            };
                            (view.revision, file_len)
                        }
                        Ok(None) => (submit.base_revision.unwrap_or(1), 0),
                        Err(err_msg) => {
                            let err_ev = CollabServerEvent::Error { message: err_msg };
                            return WsFrameOutcome::Continue(serialize_server_event_opt(&err_ev));
                        }
                    };
                    let raw_desc = submit
                        .description
                        .unwrap_or_else(|| String::from("Session source update"));
                    let op = crate::collab::SurgicalSpanEditOp::for_file(
                        peer_id,
                        submit.base_revision.unwrap_or(cur_rev),
                        rel_path,
                        0,
                        cur_len,
                        submit.new_source,
                        raw_desc,
                    );
                    match manager.handle_authenticated_client_message(
                        session_hash,
                        effective_conn_role,
                        frame_meta.capability_token.as_ref(),
                        now_unix_s,
                        CollabClientMessage::SurgicalEdit { op },
                    ) {
                        Ok(
                            ref reply_ev @ (CollabServerEvent::PermissionDenied { .. }
                            | CollabServerEvent::Reject { .. }
                            | CollabServerEvent::Error { .. }),
                        ) => WsFrameOutcome::Continue(serialize_server_event_opt(reply_ev)),
                        Ok(_) => WsFrameOutcome::Continue(None),
                        Err(err_msg) => {
                            let err_ev = CollabServerEvent::Error { message: err_msg };
                            WsFrameOutcome::Continue(serialize_server_event_opt(&err_ev))
                        }
                    }
                }
                Ok(_) => {
                    tracing::debug!(
                        client_msg_err = %e,
                        oplog_err = %op_err,
                        "Closing WebSocket with 1007 Invalid due to non-edit fallback JSON payload"
                    );
                    WsFrameOutcome::CloseInvalidJson(format!("Invalid JSON payload: {e}"))
                }
                Err(val_err) => {
                    tracing::debug!(
                        client_msg_err = %e,
                        oplog_err = %op_err,
                        value_err = %val_err,
                        "Closing WebSocket with 1007 Invalid due to malformed JSON payload"
                    );
                    WsFrameOutcome::CloseInvalidJson(format!("Invalid JSON payload: {e}"))
                }
            },
        },
    }
}

fn collect_pending_outbound_json(rx: &mpsc::Receiver<CollabServerEvent>) -> Vec<String> {
    let mut batch = Vec::new();
    while let Ok(server_ev) = rx.try_recv() {
        if let Some(json) = serialize_server_event_opt(&server_ev) {
            batch.push(json);
        }
    }
    batch
}

async fn flush_outbound_batch(socket: &mut WebSocket, batch: Vec<String>) -> Result<bool, ()> {
    let sent_any = !batch.is_empty();
    for json in batch {
        if let Err(err) = socket.send(Message::Text(json.into())).await {
            tracing::debug!(error = %err, "Failed to send WebSocket CollabServerEvent");
            return Err(());
        }
    }
    Ok(sent_any)
}

pub(super) struct WsSessionTaskArgs {
    pub(super) session_hash: String,
    pub(super) initial_view: crate::collab::CollabSessionView,
    pub(super) manager: CollabSessionManager,
    pub(super) rx: mpsc::Receiver<CollabServerEvent>,
    pub(super) initial_query_role: Option<SessionRole>,
    pub(super) shutdown_flag: Arc<AtomicBool>,
    pub(super) shutdown_rx: Option<watch::Receiver<bool>>,
    pub(super) subscription_guard: WsSubscriptionGuard,
}

pub(super) async fn run_axum_websocket_session(mut socket: WebSocket, args: WsSessionTaskArgs) {
    let WsSessionTaskArgs {
        session_hash,
        initial_view,
        manager,
        rx,
        initial_query_role,
        shutdown_flag,
        mut shutdown_rx,
        subscription_guard,
    } = args;
    let subscriber_id = subscription_guard.subscriber_id();
    let init_ev = CollabServerEvent::SessionState {
        session: Box::new(initial_view),
    };
    if let Some(init_json) = serialize_server_event_opt(&init_ev)
        && let Err(err) = socket.send(Message::Text(init_json.into())).await
    {
        tracing::debug!(error = %err, "Failed to send initial SessionState WS frame");
        return;
    }

    let mut conn_auth = WsConnectionAuthState {
        query_role: initial_query_role,
        session_role: initial_query_role,
        peer_id: None,
    };
    let mut drain_interval = tokio::time::interval(WS_BROADCAST_DRAIN_INTERVAL);
    drain_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut idle_deadline = tokio::time::Instant::now() + WS_IDLE_CONNECTION_TIMEOUT;

    while !shutdown_flag.load(std::sync::atomic::Ordering::Relaxed) {
        let pending = collect_pending_outbound_json(&rx);
        match flush_outbound_batch(&mut socket, pending).await {
            Ok(true) => {
                idle_deadline = tokio::time::Instant::now() + WS_IDLE_CONNECTION_TIMEOUT;
            }
            Ok(false) => {}
            Err(()) => return,
        }

        tokio::select! {
            biased;
            changed = async {
                match shutdown_rx.as_mut() {
                    Some(srx) => matches!(srx.changed().await, Ok(())) && *srx.borrow(),
                    None => std::future::pending::<bool>().await,
                }
            } => {
                if changed {
                    break;
                }
            }
            () = tokio::time::sleep_until(idle_deadline) => {
                tracing::debug!(session_hash = %session_hash, "Closing idle collaborative WebSocket session");
                break;
            }
            maybe_frame = socket.recv() => {
                match maybe_frame {
                    Some(Ok(Message::Text(text))) => {
                        idle_deadline = tokio::time::Instant::now() + WS_IDLE_CONNECTION_TIMEOUT;
                        let worker_permit = match Arc::clone(manager.ws_worker_semaphore())
                            .acquire_owned()
                            .await
                        {
                            Ok(permit) => permit,
                            Err(err) => {
                                tracing::warn!(
                                    session_hash = %session_hash,
                                    error = %err,
                                    "Collab WS blocking worker semaphore closed"
                                );
                                return;
                            }
                        };
                        let session_hash_for_task = session_hash.clone();
                        let manager_for_task = manager.clone();
                        let mut auth_for_task = conn_auth.clone();
                        let blocking_res = tokio::task::spawn_blocking(move || {
                            let _permit = worker_permit;
                            let out = crate::server_hardening::with_server_plugin_sandbox(|| {
                                evaluate_ws_client_text_frame(
                                    &session_hash_for_task,
                                    &manager_for_task,
                                    Some(subscriber_id),
                                    &mut auth_for_task,
                                    text.as_str(),
                                )
                            });
                            (auth_for_task, out)
                        })
                        .await;
                        let outcome = match blocking_res {
                            Ok((updated_auth, out)) => {
                                if let Some(ref pid) = updated_auth.peer_id {
                                    subscription_guard.record_peer_id(pid);
                                }
                                conn_auth = updated_auth;
                                out
                            }
                            Err(join_err) => {
                                tracing::warn!(
                                    session_hash = %session_hash,
                                    error = %join_err,
                                    "Collab WebSocket blocking worker task panicked or was cancelled"
                                );
                                let err_ev = CollabServerEvent::Error {
                                    message: String::from(
                                        "Internal collaborative WebSocket worker error",
                                    ),
                                };
                                WsFrameOutcome::Continue(serialize_server_event_opt(&err_ev))
                            }
                        };
                        match outcome {
                            WsFrameOutcome::Continue(Some(reply_json)) => {
                                if let Err(err) = socket.send(Message::Text(reply_json.into())).await {
                                    tracing::debug!(error = %err, "Failed sending direct WS reply frame");
                                    return;
                                }
                            }
                            WsFrameOutcome::Continue(None) => {}
                            WsFrameOutcome::CloseInvalidJson(reason) => {
                                let safe_reason = truncate_rfc6455_close_reason(&reason);
                                if let Err(err) = socket
                                    .send(Message::Close(Some(CloseFrame {
                                        code: close_code::INVALID,
                                        reason: safe_reason.into(),
                                    })))
                                    .await
                                {
                                    tracing::debug!(error = %err, "Failed sending 1007 CloseFrame");
                                }
                                if let Err(err) = SinkExt::close(&mut socket).await {
                                    tracing::debug!(error = %err, "WS close flush after 1007 finished");
                                }
                                return;
                            }
                        }
                    }
                    Some(Ok(Message::Ping(_))) => {
                        idle_deadline = tokio::time::Instant::now() + WS_IDLE_CONNECTION_TIMEOUT;
                        if let Err(err) = SinkExt::flush(&mut socket).await {
                            tracing::debug!(error = %err, "Failed flushing WebSocket Pong");
                            return;
                        }
                    }
                    Some(Ok(Message::Pong(_) | Message::Binary(_))) => {
                        idle_deadline = tokio::time::Instant::now() + WS_IDLE_CONNECTION_TIMEOUT;
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        if let Err(err) = SinkExt::close(&mut socket).await {
                            tracing::debug!(error = %err, "WebSocket graceful close finished");
                        }
                        return;
                    }
                    Some(Err(err)) => {
                        tracing::debug!(error = %err, "Collab WebSocket connection closed");
                        return;
                    }
                }
            }
            _ = drain_interval.tick() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{WsConnectionAuthState, WsFrameOutcome, check_ws_peer_spoofing};
    use crate::collab::{CollabServerEvent, SessionRole};

    #[test]
    fn gate_r_m3_rejects_empty_and_whitespace_peer_id_once_ws_bound() {
        let auth = WsConnectionAuthState {
            query_role: Some(SessionRole::Producer),
            session_role: Some(SessionRole::Producer),
            peer_id: Some(String::from("alice")),
        };

        // Non-peer-authored frame (`None`) passes cleanly.
        assert!(check_ws_peer_spoofing(&auth, None).is_none());
        // Matching bound peer (`"alice"`, `"@alice"`) passes cleanly.
        assert!(check_ws_peer_spoofing(&auth, Some("alice")).is_none());
        assert!(check_ws_peer_spoofing(&auth, Some("@alice")).is_none());

        // Empty or whitespace-only claimed peer_id MUST be rejected!
        for bad in ["", "   ", "\t\n"] {
            let outcome = check_ws_peer_spoofing(&auth, Some(bad))
                .expect("empty/whitespace peer_id must be rejected on bound WS");
            let WsFrameOutcome::Continue(Some(json)) = outcome else {
                panic!("Expected Continue(Some(PermissionDenied)) for '{bad:?}'");
            };
            let ev: CollabServerEvent = serde_json::from_str(&json).expect("parse event");
            assert!(
                matches!(ev, CollabServerEvent::PermissionDenied { ref reason, .. } if reason.contains("empty peer_id")),
                "Expected PermissionDenied mentioning empty peer_id, got {ev:?}"
            );
        }
    }
}
