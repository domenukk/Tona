//! Content-addressed CAS blob upload (`PUT /api/tona/blobs/<sha256>`) and session-checked fetch
//! (`GET /api/tona/blobs/<sha256>`) with single-copy deduplication, disk quotas, and RBAC (`P0-2`, `P1-1`).

use std::{collections::BTreeSet, path::Path};

use axum::{
    body::Body,
    http::{HeaderMap, StatusCode},
    response::Response,
};
use tonalang::{
    collab::{
        HEADER_CONTENT_TYPE, STATUS_BAD_REQUEST, STATUS_INTERNAL_SERVER_ERROR, STATUS_NOT_FOUND,
        STATUS_OK,
    },
    server_hardening::{
        DEFAULT_SERVER_SESSION_ID, STATUS_FORBIDDEN, STATUS_INSUFFICIENT_STORAGE,
        check_blob_disk_quota,
    },
};

use super::{
    AgentHttpContext, SampleUploadJsonRequest, SampleUploadSuccessResponse,
    ServerStatusErrorResponse, add_hdr, attach_cors, extract_request_session_id, header_str,
    json_response, non_empty_trimmed, raw_json_response, static_and_auth,
};

const SHA256_HEX_LEN: usize = 64;
const GLOBAL_BLOBS_SUBDIR: &str = "blobs";

#[derive(serde::Serialize)]
struct TonaBlobUploadResponse<'a> {
    status: &'static str,
    sha256: &'a str,
    size_bytes: usize,
    deduplicated: bool,
}

fn percent_decode_query_component(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'%'
            && idx + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (
                (bytes[idx + 1] as char).to_digit(16),
                (bytes[idx + 2] as char).to_digit(16),
            )
        {
            out.push(((hi << 4) | lo) as u8);
            idx += 3;
        } else if bytes[idx] == b'+' {
            out.push(b' ');
            idx += 1;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8_lossy(&out).trim().to_string()
}

fn extract_optional_sample_name(headers: &HeaderMap, query: &str) -> Option<String> {
    for part in query.split('&') {
        if let Some(val) = part
            .strip_prefix("name=")
            .or_else(|| part.strip_prefix("filename="))
            .or_else(|| part.strip_prefix("logical_path="))
        {
            let decoded = percent_decode_query_component(val);
            if !decoded.is_empty() && !decoded.contains('\0') && !decoded.contains("..") {
                return Some(decoded);
            }
        }
    }
    header_str(headers, "X-Sample-Name")
        .filter(|s| !s.contains('\0') && !s.contains(".."))
        .map(str::to_string)
}

#[must_use]
pub fn validate_sha256_path_segment(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.len() == SHA256_HEX_LEN && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(trimmed.to_ascii_lowercase())
    } else {
        None
    }
}

fn existing_valid_blob_matches(path: &std::path::Path, expected_sha: &str) -> bool {
    if !path.is_file() {
        return false;
    }
    match std::fs::read(path) {
        Ok(bytes) => tonalang::collab::compute_sha256_bytes_hex(&bytes) == expected_sha,
        Err(err) => {
            tracing::debug!(
                path = %path.display(),
                error = %err,
                "Existing CAS blob unreadable during deduplication check"
            );
            false
        }
    }
}

#[must_use]
pub fn handle_tona_blob_upload(
    headers: &HeaderMap,
    expected_sha: &str,
    query: &str,
    raw_bytes: &[u8],
    ctx: &AgentHttpContext<'_>,
) -> Response {
    let session_id = extract_request_session_id(headers, query, None);
    let rbac_session = session_id.as_deref().unwrap_or(DEFAULT_SERVER_SESSION_ID);
    let rest_auth = tonalang::collab::ws::extract_collab_rest_auth_context(headers, false);
    if let Err((status, err_json)) = tonalang::collab::ws::verify_http_write_rbac(
        ctx.collab_manager,
        rbac_session,
        query,
        "",
        &rest_auth,
    ) {
        return raw_json_response(err_json, status);
    }

    let Some(sid) = session_id else {
        return json_response(
            &ServerStatusErrorResponse {
                status: "error",
                message: "Missing required session_id for CAS blob upload",
            },
            STATUS_BAD_REQUEST,
        );
    };

    let actual_sha = tonalang::collab::compute_sha256_bytes_hex(raw_bytes);
    if actual_sha != expected_sha {
        let msg = format!("SHA-256 integrity mismatch: expected {expected_sha}, got {actual_sha}");
        return json_response(
            &ServerStatusErrorResponse {
                status: "error",
                message: &msg,
            },
            STATUS_BAD_REQUEST,
        );
    }

    let global_blobs_dir = ctx
        .collab_manager
        .storage()
        .storage_dir()
        .join(GLOBAL_BLOBS_SUBDIR);
    let global_blob_path = global_blobs_dir.join(expected_sha);

    let session_shas: BTreeSet<String> = match ctx.collab_manager.get_session(&sid) {
        Ok(Some(view)) => view.sample_cas_refs.into_values().collect(),
        Ok(None) => BTreeSet::new(),
        Err(err) => {
            tracing::warn!(session_id = %sid, error = %err, "Failed reading session sample_cas_refs for quota check");
            BTreeSet::new()
        }
    };

    if let Err(quota_err) = check_blob_disk_quota(
        &global_blobs_dir,
        Some(&session_shas),
        expected_sha,
        raw_bytes.len() as u64,
        ctx.blob_quota,
    ) {
        let msg = quota_err.to_string();
        return json_response(
            &ServerStatusErrorResponse {
                status: "quota_exceeded",
                message: &msg,
            },
            STATUS_INSUFFICIENT_STORAGE,
        );
    }

    let deduplicated = existing_valid_blob_matches(&global_blob_path, expected_sha);
    if !deduplicated
        && let Err(err) = tonalang::collab::atomic_write_durable(&global_blob_path, raw_bytes)
    {
        let msg = format!("Failed to persist CAS blob '{expected_sha}': {err}");
        return json_response(
            &ServerStatusErrorResponse {
                status: "error",
                message: &msg,
            },
            STATUS_INTERNAL_SERVER_ERROR,
        );
    }

    let sample_name_opt = extract_optional_sample_name(headers, query);
    let logical_key = sample_name_opt
        .clone()
        .unwrap_or_else(|| format!("{GLOBAL_BLOBS_SUBDIR}/{expected_sha}"));
    if let Err(err) = ctx
        .collab_manager
        .record_sample_cas_ref(&sid, &logical_key, expected_sha)
    {
        let msg = format!("Failed recording session sample_cas_refs manifest entry: {err}");
        tracing::warn!(
            session_id = %sid,
            sha256 = %expected_sha,
            error = %err,
            "Failed recording session sample_cas_refs manifest entry"
        );
        return json_response(
            &ServerStatusErrorResponse {
                status: "error",
                message: &msg,
            },
            STATUS_INTERNAL_SERVER_ERROR,
        );
    }
    if let Some(sample_name) = sample_name_opt
        && raw_bytes.starts_with(b"RIFF")
    {
        match ctx.session_registry.get_or_create_slot(Some(&sid)) {
            Ok(slot) => {
                let resp = slot.studio_instance.execute_command(
                    tonalang::ffi::StudioBridgeRequest::LoadCustomSampleWav {
                        sample_name: sample_name.clone(),
                        wav_bytes: raw_bytes.to_vec(),
                    },
                );
                if let tonalang::ffi::StudioBridgeResponse::Error { message } = resp {
                    tracing::debug!(
                        sample_name = %sample_name,
                        error = %message,
                        "Optional CAS blob session sample registration skipped"
                    );
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "Failed resolving session slot for CAS sample registration");
            }
        }
    }

    json_response(
        &TonaBlobUploadResponse {
            status: "ok",
            sha256: expected_sha,
            size_bytes: raw_bytes.len(),
            deduplicated,
        },
        200,
    )
}

#[must_use]
pub fn handle_tona_blob_fetch(
    headers: &HeaderMap,
    expected_sha: &str,
    query: &str,
    is_head: bool,
    ctx: &AgentHttpContext<'_>,
) -> Response {
    let session_id = extract_request_session_id(headers, query, None);
    let Some(ref sid) = session_id else {
        return json_response(
            &ServerStatusErrorResponse {
                status: "forbidden",
                message: "Missing required session_id for CAS blob access",
            },
            STATUS_FORBIDDEN,
        );
    };

    let has_manifest_ref = match ctx
        .collab_manager
        .session_has_sample_cas_sha(sid, expected_sha)
    {
        Ok(found) => found,
        Err(err) => {
            tracing::warn!(session_id = %sid, error = %err, "Failed verifying session sample_cas_refs on blob GET");
            false
        }
    };
    let legacy_session_blob_path = match ctx.session_registry.get_existing_slot(sid) {
        Ok(Some(slot)) => Some(
            slot.session_studio_dir
                .join(GLOBAL_BLOBS_SUBDIR)
                .join(expected_sha),
        ),
        Ok(None) => None,
        Err(err) => {
            tracing::warn!(error = %err, "Failed looking up existing session slot for CAS blob");
            None
        }
    };
    let has_legacy_file = legacy_session_blob_path
        .as_ref()
        .is_some_and(|p| p.is_file());
    if !has_manifest_ref && !has_legacy_file {
        return json_response(
            &ServerStatusErrorResponse {
                status: "not_found",
                message: "CAS blob not found",
            },
            STATUS_NOT_FOUND,
        );
    }

    let global_blob_path = ctx
        .collab_manager
        .storage()
        .storage_dir()
        .join(GLOBAL_BLOBS_SUBDIR)
        .join(expected_sha);
    let candidate = global_blob_path
        .is_file()
        .then_some(global_blob_path)
        .or_else(|| legacy_session_blob_path.filter(|p| p.is_file()));
    let Some(blob_path) = candidate else {
        return json_response(
            &ServerStatusErrorResponse {
                status: "not_found",
                message: "CAS blob not found",
            },
            STATUS_NOT_FOUND,
        );
    };
    let bytes = match std::fs::read(&blob_path) {
        Ok(b) => b,
        Err(err) => {
            let msg = format!("Failed to read CAS blob '{expected_sha}': {err}");
            return json_response(
                &ServerStatusErrorResponse {
                    status: "error",
                    message: &msg,
                },
                500,
            );
        }
    };
    let actual_sha = tonalang::collab::compute_sha256_bytes_hex(&bytes);
    if actual_sha != expected_sha {
        return json_response(
            &ServerStatusErrorResponse {
                status: "error",
                message: "Corrupted CAS blob on disk: SHA-256 mismatch",
            },
            500,
        );
    }
    let total_len = bytes.len().to_string();
    let body = if is_head {
        Body::empty()
    } else {
        Body::from(bytes)
    };
    let mut resp = Response::new(body);
    *resp.status_mut() = StatusCode::from_u16(STATUS_OK).unwrap_or(StatusCode::OK);
    add_hdr(&mut resp, b"Content-Length", total_len.as_bytes());
    add_hdr(
        &mut resp,
        HEADER_CONTENT_TYPE.as_bytes(),
        tonalang::server_hardening::HEADER_CONTENT_TYPE_OCTET_STREAM.as_bytes(),
    );
    let etag = format!("\"{expected_sha}\"");
    add_hdr(&mut resp, b"ETag", etag.as_bytes());
    static_and_auth::attach_nosniff(&mut resp);
    attach_cors(&mut resp);
    resp
}

fn sanitize_uploaded_sample_filename(raw_name: &str) -> String {
    let raw_base = Path::new(raw_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("uploaded_sample.wav");
    let mut sanitized: String = raw_base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() || sanitized.starts_with('.') {
        sanitized = format!("sample_{sanitized}");
    }
    let has_valid_ext = Path::new(&sanitized)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "wav" | "flac" | "ogg" | "mp3"
            )
        });
    if !has_valid_ext {
        sanitized.push_str(".wav");
    }
    sanitized
}

fn directory_regular_files_bytes(dir: &Path, exclude_filename: Option<&str>) -> u64 {
    let entries = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return 0,
        Err(err) => {
            tracing::warn!(dir = %dir.display(), error = %err, "Failed scanning session sample upload directory for quota");
            return 0;
        }
    };
    let mut total = 0u64;
    for entry_res in entries {
        let entry = match entry_res {
            Ok(e) => e,
            Err(err) => {
                tracing::debug!(error = %err, "Skipped unreadable upload dir entry during quota scan");
                continue;
            }
        };
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && (name.contains(".tmp.") || exclude_filename == Some(name))
        {
            continue;
        }
        match std::fs::metadata(&path) {
            Ok(meta) if meta.is_file() => {
                total = total.saturating_add(meta.len());
            }
            Ok(_) => {}
            Err(err) => {
                tracing::debug!(path = %path.display(), error = %err, "Skipped upload metadata during quota scan");
            }
        }
    }
    total
}

#[must_use]
pub fn handle_sample_upload(
    headers: &HeaderMap,
    query: &str,
    raw_body: Vec<u8>,
    ctx: &AgentHttpContext<'_>,
) -> Response {
    let mut query_name = header_str(headers, "X-Sample-Name")
        .or_else(|| header_str(headers, "X-File-Name"))
        .unwrap_or("uploaded_sample.wav")
        .to_string();
    for part in query.split('&') {
        if let Some(val) = part
            .strip_prefix("name=")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            query_name = val.to_string();
        }
    }
    let json_text_opt = if raw_body.iter().copied().find(|b| !b.is_ascii_whitespace()) == Some(b'{')
    {
        match std::str::from_utf8(&raw_body) {
            Ok(s) => Some(s),
            Err(err) => {
                tracing::debug!(error = %err, "Sample upload body was non-UTF-8; treating as binary WAV");
                None
            }
        }
    } else {
        None
    };
    let json_opt = json_text_opt.and_then(|txt| {
        match serde_json::from_str::<SampleUploadJsonRequest>(txt) {
            Ok(dto) => Some(dto),
            Err(err) => {
                tracing::debug!(error = %err, "Sample upload payload was not JSON; treating as binary WAV");
                None
            }
        }
    });
    let body_sid = json_opt.as_ref().and_then(|dto| dto.session_id.as_deref());
    let session_id = extract_request_session_id(headers, query, body_sid);
    let rbac_session = session_id.as_deref().unwrap_or(DEFAULT_SERVER_SESSION_ID);
    let rest_auth = tonalang::collab::ws::extract_collab_rest_auth_context(headers, false);
    if let Err((status, err_json)) = tonalang::collab::ws::verify_http_write_rbac(
        ctx.collab_manager,
        rbac_session,
        query,
        json_text_opt.unwrap_or(""),
        &rest_auth,
    ) {
        return raw_json_response(err_json, status);
    }
    let Some(sid) = session_id else {
        return json_response(
            &ServerStatusErrorResponse {
                status: "error",
                message: "Missing required session_id for sample upload",
            },
            STATUS_BAD_REQUEST,
        );
    };
    let (file_name, audio_bytes) = if let Some(dto) = json_opt {
        let name = non_empty_trimmed(dto.name.as_deref()).unwrap_or(query_name);
        let bytes: Vec<u8> = dto.bytes.into_iter().map(|b| (b & 0xFF) as u8).collect();
        (name, bytes)
    } else {
        (query_name, raw_body)
    };
    if audio_bytes.is_empty() {
        return json_response(
            &ServerStatusErrorResponse {
                status: "error",
                message: "Uploaded sample payload is empty",
            },
            STATUS_BAD_REQUEST,
        );
    }

    let sanitized = sanitize_uploaded_sample_filename(&file_name);
    let decoded =
        match tonalang::ffi_offline_render::decode_wav_bytes_to_sample_buffer(&audio_bytes) {
            Ok(buf) => buf,
            Err(err) => {
                return json_response(
                    &ServerStatusErrorResponse {
                        status: "error",
                        message: &err,
                    },
                    STATUS_BAD_REQUEST,
                );
            }
        };

    let audio_sha = tonalang::collab::compute_sha256_bytes_hex(&audio_bytes);
    let global_blobs_dir = ctx
        .collab_manager
        .storage()
        .storage_dir()
        .join(GLOBAL_BLOBS_SUBDIR);
    let session_shas: BTreeSet<String> = match ctx.collab_manager.get_session(&sid) {
        Ok(Some(view)) => view.sample_cas_refs.into_values().collect(),
        Ok(None) => BTreeSet::new(),
        Err(err) => {
            tracing::warn!(session_id = %sid, error = %err, "Failed reading session sample_cas_refs for upload quota check");
            BTreeSet::new()
        }
    };
    if let Err(quota_err) = check_blob_disk_quota(
        &global_blobs_dir,
        Some(&session_shas),
        &audio_sha,
        audio_bytes.len() as u64,
        ctx.blob_quota,
    ) {
        let msg = quota_err.to_string();
        return json_response(
            &ServerStatusErrorResponse {
                status: "quota_exceeded",
                message: &msg,
            },
            STATUS_INSUFFICIENT_STORAGE,
        );
    }

    let slot = match ctx.session_registry.get_or_create_slot(Some(&sid)) {
        Ok(s) => s,
        Err(err) => {
            return json_response(
                &ServerStatusErrorResponse {
                    status: "error",
                    message: &err,
                },
                STATUS_INTERNAL_SERVER_ERROR,
            );
        }
    };
    let upload_dir = slot.session_studio_dir.join("samples").join("uploads");
    let existing_upload_bytes = directory_regular_files_bytes(&upload_dir, Some(&sanitized));
    if existing_upload_bytes.saturating_add(audio_bytes.len() as u64)
        > ctx.blob_quota.max_session_bytes
    {
        let msg = format!(
            "Session sample upload disk quota exceeded ({existing_upload_bytes} + {} > {} bytes)",
            audio_bytes.len(),
            ctx.blob_quota.max_session_bytes
        );
        return json_response(
            &ServerStatusErrorResponse {
                status: "quota_exceeded",
                message: &msg,
            },
            STATUS_INSUFFICIENT_STORAGE,
        );
    }

    let global_blob_path = global_blobs_dir.join(&audio_sha);
    if !existing_valid_blob_matches(&global_blob_path, &audio_sha)
        && let Err(err) = tonalang::collab::atomic_write_durable(&global_blob_path, &audio_bytes)
    {
        let msg = format!("Failed to persist CAS sample blob '{audio_sha}': {err}");
        return json_response(
            &ServerStatusErrorResponse {
                status: "error",
                message: &msg,
            },
            STATUS_INTERNAL_SERVER_ERROR,
        );
    }
    if let Err(err) = ctx.collab_manager.record_sample_cas_ref(
        &sid,
        &format!("samples/uploads/{sanitized}"),
        &audio_sha,
    ) {
        let msg = format!("Failed recording session sample CAS reference: {err}");
        return json_response(
            &ServerStatusErrorResponse {
                status: "error",
                message: &msg,
            },
            STATUS_INTERNAL_SERVER_ERROR,
        );
    }
    if let Err(err) =
        tonalang::collab::atomic_write_durable(&upload_dir.join(&sanitized), &audio_bytes)
    {
        let msg = format!("Failed to durably write session sample: {err}");
        return json_response(
            &ServerStatusErrorResponse {
                status: "error",
                message: &msg,
            },
            STATUS_INTERNAL_SERVER_ERROR,
        );
    }
    let load_resp = slot.studio_instance.execute_command(
        tonalang::ffi::StudioBridgeRequest::LoadCustomSampleWav {
            sample_name: sanitized.clone(),
            wav_bytes: audio_bytes,
        },
    );
    if let tonalang::ffi::StudioBridgeResponse::Error { message } = load_resp {
        return json_response(
            &ServerStatusErrorResponse {
                status: "error",
                message: &message,
            },
            STATUS_BAD_REQUEST,
        );
    }

    let stem = Path::new(&sanitized)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&sanitized)
        .to_string();
    let channels = decoded.channels.max(1);
    let total_frames = decoded.data.len() / channels;
    let duration_secs = (total_frames as f32) / decoded.sample_rate.max(1.0);
    let sample_meta = tonalang::runtime::DiskSampleMetadata {
        id: format!("upload:{stem}"),
        name: sanitized,
        category: String::from("Uploaded Sample"),
        sample_rate: decoded.sample_rate as u32,
        channels: channels as u32,
        duration_secs,
        waveform_peaks: tonalang::runtime::compute_waveform_peaks(
            &decoded.data,
            channels,
            tonalang::runtime::DEFAULT_WAVEFORM_PEAK_BINS,
        ),
    };
    let disk_samples = tonalang::runtime::discover_disk_samples();
    json_response(
        &SampleUploadSuccessResponse {
            status: "ok",
            session_id: &slot.session_id,
            sample: sample_meta,
            disk_samples,
        },
        STATUS_OK,
    )
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, HeaderValue};
    use tonalang::{
        collab::{CollabSessionManager, STATUS_NOT_FOUND, compute_sha256_bytes_hex},
        server_hardening::{
            BlobQuotaConfig, STATUS_FORBIDDEN, STATUS_INSUFFICIENT_STORAGE, SessionInstanceRegistry,
        },
    };

    use super::{handle_tona_blob_fetch, handle_tona_blob_upload};
    use crate::tona_server_handlers::{AgentHttpContext, CustomAgentEndpointPolicy};

    #[test]
    fn gate_r_c1_blobs_require_session_id_for_put_and_get_and_enforce_session_quota() {
        let dir = tempfile::tempdir().expect("tempdir");
        let collab = CollabSessionManager::with_storage(dir.path()).expect("collab");
        let registry = SessionInstanceRegistry::new(dir.path().to_path_buf(), collab.clone());
        let payload_a = vec![0xA1_u8; 64];
        let sha_a = compute_sha256_bytes_hex(&payload_a);
        let payload_b = vec![0xB2_u8; 64];
        let sha_b = compute_sha256_bytes_hex(&payload_b);

        let ctx = AgentHttpContext {
            collab_manager: &collab,
            session_registry: &registry,
            endpoint_policy: CustomAgentEndpointPolicy::LoopbackOnly,
            blob_quota: BlobQuotaConfig {
                max_session_bytes: 96,
                max_global_bytes: 1_024,
            },
        };
        let empty = HeaderMap::new();

        // 1. PUT without session_id MUST reject with 400 and never write to disk (prevents quota bypass).
        let unauth_put = handle_tona_blob_upload(&empty, &sha_a, "", &payload_a, &ctx);
        assert_eq!(unauth_put.status().as_u16(), 400);
        assert!(!dir.path().join("blobs").join(&sha_a).exists());

        // 2. PUT with session_id succeeds and records session CAS reference.
        let ok_put = handle_tona_blob_upload(&empty, &sha_a, "session_id=room_a", &payload_a, &ctx);
        assert_eq!(ok_put.status().as_u16(), 200);
        assert!(dir.path().join("blobs").join(&sha_a).is_file());

        // 3. GET WITHOUT session_id MUST return uniform 403 for BOTH existing AND missing shas (no oracle).
        let omitted_existing = handle_tona_blob_fetch(&empty, &sha_a, "", false, &ctx);
        let omitted_missing = handle_tona_blob_fetch(&empty, &sha_b, "", false, &ctx);
        assert_eq!(omitted_existing.status().as_u16(), STATUS_FORBIDDEN);
        assert_eq!(omitted_missing.status().as_u16(), STATUS_FORBIDDEN);

        // 4. GET with a non-owning session_id MUST return uniform 404 for BOTH existing AND missing shas (no oracle).
        let cross_existing =
            handle_tona_blob_fetch(&empty, &sha_a, "session_id=room_b", false, &ctx);
        let cross_missing =
            handle_tona_blob_fetch(&empty, &sha_b, "session_id=room_b", false, &ctx);
        assert_eq!(cross_existing.status().as_u16(), STATUS_NOT_FOUND);
        assert_eq!(cross_missing.status().as_u16(), STATUS_NOT_FOUND);

        // 5. GET existing blob with owning session_id (query or X-Tona-Session-Id header) succeeds.
        let ok_get = handle_tona_blob_fetch(&empty, &sha_a, "session_id=room_a", false, &ctx);
        assert_eq!(ok_get.status().as_u16(), 200);
        let mut hdr_sid = HeaderMap::new();
        hdr_sid.insert("X-Tona-Session-Id", HeaderValue::from_static("room_a"));
        let hdr_get = handle_tona_blob_fetch(&hdr_sid, &sha_a, "", false, &ctx);
        assert_eq!(hdr_get.status().as_u16(), 200);

        // 6. Second blob in room_a exceeds per-session 96-byte quota -> 507, and cannot bypass by omitting session_id.
        let quota_put =
            handle_tona_blob_upload(&empty, &sha_b, "session_id=room_a", &payload_b, &ctx);
        assert_eq!(quota_put.status().as_u16(), STATUS_INSUFFICIENT_STORAGE);
        let bypass_put = handle_tona_blob_upload(&empty, &sha_b, "", &payload_b, &ctx);
        assert_eq!(bypass_put.status().as_u16(), 400);
    }
}
