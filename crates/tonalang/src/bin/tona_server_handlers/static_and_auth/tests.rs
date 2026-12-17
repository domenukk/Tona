use axum::http::HeaderMap;

use super::{StaticDirOrigin, handle_static_or_not_found, header_str, read_request_body_bytes};

#[tokio::test]
async fn m40_1_wasm_static_serving_emits_strong_etag_no_cache_and_304_not_modified() {
    let dir = tempfile::tempdir().expect("create static tempdir");
    let wasm_v1: Vec<u8> = b"\0asm\x01\0\0\0\x01\x04\x01\x60\0\0".to_vec();
    let sha_v1 = tonalang::collab::compute_sha256_bytes_hex(&wasm_v1);
    let expected_etag_v1 = format!("\"{sha_v1}\"");
    let wasm_path = dir.path().join("tona_studio_wasm_bg.wasm");
    std::fs::write(&wasm_path, &wasm_v1).expect("write wasm v1");

    // 1. Cold loopback request returns 200 OK with Cache-Control: no-cache + strong SHA-256 ETag + COOP/COEP.
    let mut loopback_hdrs = HeaderMap::new();
    loopback_hdrs.insert("Host", "localhost:3000".parse().expect("valid Host"));
    let cold_resp = handle_static_or_not_found(
        &loopback_hdrs,
        "/tona_studio_wasm_bg.wasm",
        false,
        dir.path(),
        StaticDirOrigin::ExplicitCli,
    );
    assert_eq!(cold_resp.status().as_u16(), 200);
    assert_eq!(
        header_str(cold_resp.headers(), "Cache-Control"),
        Some("no-cache"),
        "WASM must use Cache-Control: no-cache (never no-store)"
    );
    let etag_hdr = header_str(cold_resp.headers(), "ETag")
        .expect("WASM response must carry strong ETag")
        .to_string();
    assert_eq!(etag_hdr, expected_etag_v1);
    assert!(!etag_hdr.starts_with("W/"), "WASM ETag must be strong");
    assert_eq!(
        header_str(cold_resp.headers(), "Cross-Origin-Opener-Policy"),
        Some("same-origin")
    );
    assert_eq!(
        header_str(cold_resp.headers(), "Cross-Origin-Embedder-Policy"),
        Some("require-corp")
    );
    let empty_hdrs = HeaderMap::new();
    let cold_body = read_request_body_bytes(&empty_hdrs, cold_resp.into_body(), 1024, None)
        .await
        .expect("read cold wasm body");
    assert_eq!(cold_body, wasm_v1);

    // 2. Warm reload with matching If-None-Match returns 304 Not Modified with 0-byte body.
    let mut warm_headers = HeaderMap::new();
    warm_headers.insert("Host", "127.0.0.1:3000".parse().expect("valid Host"));
    warm_headers.insert(
        "If-None-Match",
        etag_hdr.parse().expect("valid etag header"),
    );
    let warm_resp = handle_static_or_not_found(
        &warm_headers,
        "/tona_studio_wasm_bg.wasm",
        false,
        dir.path(),
        StaticDirOrigin::ExplicitCli,
    );
    assert_eq!(warm_resp.status().as_u16(), 304);
    assert_eq!(
        header_str(warm_resp.headers(), "ETag"),
        Some(expected_etag_v1.as_str())
    );
    assert_eq!(
        header_str(warm_resp.headers(), "Cache-Control"),
        Some("no-cache")
    );
    assert_eq!(
        header_str(warm_resp.headers(), "Cross-Origin-Opener-Policy"),
        Some("same-origin")
    );
    let warm_body = read_request_body_bytes(&empty_hdrs, warm_resp.into_body(), 1024, None)
        .await
        .expect("read 304 body");
    assert!(
        warm_body.is_empty(),
        "304 Not Modified must have 0-byte body"
    );

    // 3. Rebuilding the .wasm binary invalidates the prior ETag immediately (200 + new strong hash).
    let wasm_v2: Vec<u8> = b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\x01\x7f".to_vec();
    let sha_v2 = tonalang::collab::compute_sha256_bytes_hex(&wasm_v2);
    let expected_etag_v2 = format!("\"{sha_v2}\"");
    std::fs::write(&wasm_path, &wasm_v2).expect("write wasm v2");
    let rebuilt_resp = handle_static_or_not_found(
        &warm_headers,
        "/tona_studio_wasm_bg.wasm",
        false,
        dir.path(),
        StaticDirOrigin::ExplicitCli,
    );
    assert_eq!(rebuilt_resp.status().as_u16(), 200);
    assert_eq!(
        header_str(rebuilt_resp.headers(), "ETag"),
        Some(expected_etag_v2.as_str())
    );
    let rebuilt_body = read_request_body_bytes(&empty_hdrs, rebuilt_resp.into_body(), 1024, None)
        .await
        .expect("read rebuilt wasm body");
    assert_eq!(rebuilt_body, wasm_v2);

    // 4. Representation-aware `.wasm.gz` ETag (`"{sha}-gzip"`), RFC 9110 §13.1.2 `W/` weak tag,
    //    multi-ETag list, and multi-header `If-None-Match` + `Accept-Encoding` handling.
    let fake_gz: Vec<u8> = b"\x1f\x8b\x08\0\0\0\0\0\x02\xff\x03\0\0\0\0\0\0\0\0\0".to_vec();
    let wasm_gz_path = dir.path().join("tona_studio_wasm_bg.wasm.gz");
    std::fs::write(&wasm_gz_path, &fake_gz).expect("write sidecar wasm.gz");
    let expected_gz_etag = format!("\"{sha_v2}-gzip\"");

    let mut gz_cold_hdrs = HeaderMap::new();
    gz_cold_hdrs.append("Accept-Encoding", "br".parse().expect("br"));
    gz_cold_hdrs.append("Accept-Encoding", "gzip".parse().expect("gzip"));
    let gz_cold_resp = handle_static_or_not_found(
        &gz_cold_hdrs,
        "/tona_studio_wasm_bg.wasm",
        false,
        dir.path(),
        StaticDirOrigin::ExplicitCli,
    );
    assert_eq!(gz_cold_resp.status().as_u16(), 200);
    assert_eq!(
        header_str(gz_cold_resp.headers(), "ETag"),
        Some(expected_gz_etag.as_str())
    );
    assert_eq!(
        header_str(gz_cold_resp.headers(), "Content-Encoding"),
        Some("gzip")
    );
    let gz_body = read_request_body_bytes(&empty_hdrs, gz_cold_resp.into_body(), 1024, None)
        .await
        .expect("read gz wasm body");
    assert_eq!(gz_body, fake_gz);

    // 4b. When a fresh `.wasm.br` sidecar is present, `Accept-Encoding: br, gzip` prefers `br`
    //     with its distinct `"{sha}-br"` ETag.
    let fake_br: Vec<u8> = b"\x0b\x02\x80br".to_vec();
    std::fs::write(dir.path().join("tona_studio_wasm_bg.wasm.br"), &fake_br)
        .expect("write sidecar wasm.br");
    let expected_br_etag = format!("\"{sha_v2}-br\"");
    let br_resp = handle_static_or_not_found(
        &gz_cold_hdrs,
        "/tona_studio_wasm_bg.wasm",
        false,
        dir.path(),
        StaticDirOrigin::ExplicitCli,
    );
    assert_eq!(br_resp.status().as_u16(), 200);
    assert_eq!(
        header_str(br_resp.headers(), "ETag"),
        Some(expected_br_etag.as_str())
    );
    assert_eq!(
        header_str(br_resp.headers(), "Content-Encoding"),
        Some("br")
    );
    let br_body = read_request_body_bytes(&empty_hdrs, br_resp.into_body(), 1024, None)
        .await
        .expect("read br wasm body");
    assert_eq!(br_body, fake_br);

    // 4c. Matching `"{sha}-br"` (with `W/` weak form) on `Accept-Encoding: br, gzip` -> 304 (0 B).
    let mut br_warm_hdrs = HeaderMap::new();
    br_warm_hdrs.insert("Accept-Encoding", "br, gzip".parse().expect("br, gzip"));
    br_warm_hdrs.insert(
        "If-None-Match",
        format!("W/{expected_br_etag}")
            .parse()
            .expect("weak br etag"),
    );
    let br_warm_resp = handle_static_or_not_found(
        &br_warm_hdrs,
        "/tona_studio_wasm_bg.wasm",
        false,
        dir.path(),
        StaticDirOrigin::ExplicitCli,
    );
    assert_eq!(br_warm_resp.status().as_u16(), 304);
    assert_eq!(
        header_str(br_warm_resp.headers(), "ETag"),
        Some(expected_br_etag.as_str())
    );
    let br_304_body = read_request_body_bytes(&empty_hdrs, br_warm_resp.into_body(), 1024, None)
        .await
        .expect("read br 304 body");
    assert!(br_304_body.is_empty(), "brotli 304 must have 0 body bytes");

    // 4d. Cross-representation: sending `"{sha}-br"` ETag to gzip-only request -> 200 gzip.
    let mut gz_with_br_etag = HeaderMap::new();
    gz_with_br_etag.insert("Accept-Encoding", "gzip".parse().expect("gzip"));
    gz_with_br_etag.insert(
        "If-None-Match",
        expected_br_etag.parse().expect("br etag on gzip req"),
    );
    let gz_cross_resp = handle_static_or_not_found(
        &gz_with_br_etag,
        "/tona_studio_wasm_bg.wasm",
        false,
        dir.path(),
        StaticDirOrigin::ExplicitCli,
    );
    assert_eq!(gz_cross_resp.status().as_u16(), 200);
    assert_eq!(
        header_str(gz_cross_resp.headers(), "Content-Encoding"),
        Some("gzip")
    );
    assert_eq!(
        header_str(gz_cross_resp.headers(), "ETag"),
        Some(expected_gz_etag.as_str())
    );
    let gz_cross_body = read_request_body_bytes(&empty_hdrs, gz_cross_resp.into_body(), 1024, None)
        .await
        .expect("read cross-rep gz body");
    assert_eq!(gz_cross_body, fake_gz);

    // 4e. Cross-representation: sending `"{sha}-br"` ETag to identity request -> 200 raw.
    let mut id_with_br_etag = HeaderMap::new();
    id_with_br_etag.insert(
        "If-None-Match",
        expected_br_etag.parse().expect("br etag on identity req"),
    );
    let id_br_resp = handle_static_or_not_found(
        &id_with_br_etag,
        "/tona_studio_wasm_bg.wasm",
        false,
        dir.path(),
        StaticDirOrigin::ExplicitCli,
    );
    assert_eq!(id_br_resp.status().as_u16(), 200);
    assert_eq!(header_str(id_br_resp.headers(), "Content-Encoding"), None);
    assert_eq!(
        header_str(id_br_resp.headers(), "ETag"),
        Some(expected_etag_v2.as_str())
    );

    // Multi-header + multi-ETag + `W/` weak prefix with `Accept-Encoding: gzip` -> 304 (0 bytes).
    let mut gz_warm_hdrs = HeaderMap::new();
    gz_warm_hdrs.append("Accept-Encoding", "deflate".parse().expect("deflate"));
    gz_warm_hdrs.append("Accept-Encoding", "gzip".parse().expect("gzip"));
    gz_warm_hdrs.append(
        "If-None-Match",
        "\"stale-a\", W/\"stale-b\"".parse().expect("inm 1"),
    );
    gz_warm_hdrs.append(
        "If-None-Match",
        format!("W/{expected_gz_etag}").parse().expect("inm 2 weak"),
    );
    let gz_warm_resp = handle_static_or_not_found(
        &gz_warm_hdrs,
        "/tona_studio_wasm_bg.wasm",
        false,
        dir.path(),
        StaticDirOrigin::ExplicitCli,
    );
    assert_eq!(gz_warm_resp.status().as_u16(), 304);
    assert_eq!(
        header_str(gz_warm_resp.headers(), "ETag"),
        Some(expected_gz_etag.as_str())
    );
    let gz_304_body = read_request_body_bytes(&empty_hdrs, gz_warm_resp.into_body(), 1024, None)
        .await
        .expect("read gz 304 body");
    assert!(gz_304_body.is_empty(), "gzip 304 must have 0 body bytes");

    // Same `"{sha}-gzip"` ETag sent WITHOUT `Accept-Encoding: gzip` (identity) -> 200 raw bytes.
    let mut id_with_gz_etag = HeaderMap::new();
    id_with_gz_etag.insert(
        "If-None-Match",
        expected_gz_etag.parse().expect("gz etag on identity req"),
    );
    let id_resp = handle_static_or_not_found(
        &id_with_gz_etag,
        "/tona_studio_wasm_bg.wasm",
        false,
        dir.path(),
        StaticDirOrigin::ExplicitCli,
    );
    assert_eq!(id_resp.status().as_u16(), 200);
    assert_eq!(
        header_str(id_resp.headers(), "ETag"),
        Some(expected_etag_v2.as_str())
    );
    assert_eq!(header_str(id_resp.headers(), "Content-Encoding"), None);
    let id_body = read_request_body_bytes(&empty_hdrs, id_resp.into_body(), 1024, None)
        .await
        .expect("read identity body");
    assert_eq!(id_body, wasm_v2);

    // Non-matching weak/strong ETags -> 200 OK with gzipped body.
    let mut mismatch_hdrs = HeaderMap::new();
    mismatch_hdrs.insert("Accept-Encoding", "gzip".parse().expect("gzip"));
    mismatch_hdrs.insert(
        "If-None-Match",
        format!("W/{expected_etag_v2}, \"other\"")
            .parse()
            .expect("mismatch"),
    );
    let mismatch_resp = handle_static_or_not_found(
        &mismatch_hdrs,
        "/tona_studio_wasm_bg.wasm",
        false,
        dir.path(),
        StaticDirOrigin::ExplicitCli,
    );
    assert_eq!(mismatch_resp.status().as_u16(), 200);
}

#[test]
fn unmatched_api_and_ws_paths_return_404_json_while_spa_routes_serve_index_html() {
    let dir = tempfile::tempdir().expect("create static tempdir");
    std::fs::write(
        dir.path().join("index.html"),
        b"<!doctype html><title>Tona</title>",
    )
    .expect("write index.html");
    let hdrs = HeaderMap::new();

    for missing_route in [
        "/api",
        "/API/catalog",
        "/api/v99/unknown",
        "/ws",
        "/ws/missing",
    ] {
        assert!(
            super::is_reserved_api_or_ws_path(missing_route),
            "{missing_route}"
        );
        let resp = handle_static_or_not_found(
            &hdrs,
            missing_route,
            false,
            dir.path(),
            StaticDirOrigin::ExplicitCli,
        );
        assert_eq!(
            resp.status().as_u16(),
            404,
            "unmatched API/WS route {missing_route} must return 404 (not SPA 200)"
        );
        let ct = header_str(resp.headers(), "Content-Type").unwrap_or("");
        assert!(
            ct.starts_with("application/json"),
            "404 on {missing_route} must return application/json, got {ct}"
        );
    }

    for spa_route in ["/session/demo_room", "/api-docs", "/workspace"] {
        assert!(!super::is_reserved_api_or_ws_path(spa_route), "{spa_route}");
        let resp = handle_static_or_not_found(
            &hdrs,
            spa_route,
            false,
            dir.path(),
            StaticDirOrigin::ExplicitCli,
        );
        assert_eq!(
            resp.status().as_u16(),
            200,
            "expected SPA index.html for {spa_route}"
        );
        let spa_ct = header_str(resp.headers(), "Content-Type").unwrap_or("");
        assert!(spa_ct.starts_with("text/html"));
    }
}
