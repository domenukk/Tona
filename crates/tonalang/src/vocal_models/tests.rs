use super::*;
use crate::evaluator::constants::SEVERITY_ERROR;

#[test]
fn pocket_tts_entry_filter_selects_only_required_v1_files() {
    assert!(should_download_repo_entry(
        VocalModelKind::PocketTts,
        "tts_b6369a24.safetensors"
    ));
    assert!(should_download_repo_entry(
        VocalModelKind::PocketTts,
        "tokenizer.json"
    ));
    for speaker in POCKET_TTS_SPEAKERS {
        let path = format!("embeddings/{speaker}.safetensors");
        assert!(
            should_download_repo_entry(VocalModelKind::PocketTts, &path),
            "expected {path} to be accepted"
        );
    }

    for rejected in [
        "README.md",
        ".gitattributes",
        "tokenizer.model",
        "switch_to_bf16.py",
        "remove_voice_cloning_and_push.py",
        "cml_tts_nl_11290_9412_000030_0001.flac",
        "embeddings_v2/alba.safetensors",
        "embeddings_v3/marius.safetensors",
        "embeddings/nested/marius.safetensors",
        "embeddings/notes.txt",
        "languages/dutch/model.safetensors",
        "languages/spanish_24l/embeddings/marius.safetensors",
    ] {
        assert!(
            !should_download_repo_entry(VocalModelKind::PocketTts, rejected),
            "expected {rejected} to be filtered out"
        );
    }
}

#[test]
fn techsinger_entry_filter_selects_only_safetensors_and_phone_set() {
    assert!(should_download_repo_entry(
        VocalModelKind::TechSingerSvs,
        "techsinger_svs.safetensors"
    ));
    assert!(should_download_repo_entry(
        VocalModelKind::TechSingerSvs,
        "phone_set.json"
    ));
    assert!(!should_download_repo_entry(
        VocalModelKind::TechSingerSvs,
        "bilingual/stage1/model_ckpt_steps_200000.ckpt"
    ));
    assert!(!should_download_repo_entry(
        VocalModelKind::TechSingerSvs,
        "README.md"
    ));
}

#[test]
fn specs_serialize_roundtrip_and_default_pocket_tts_is_ungated() {
    let specs = all_vocal_model_specs();
    assert_eq!(specs.len(), 2);
    let pocket = specs
        .iter()
        .find(|s| s.kind == VocalModelKind::PocketTts)
        .expect("pocket_tts spec must exist");
    assert!(!pocket.requires_auth_token);
    assert_eq!(pocket.files.len(), 10);
    if std::env::var_os(ENV_POCKET_TTS_REPO).is_none()
        && std::env::var_os(ENV_POCKET_TTS_REVISION).is_none()
    {
        assert_eq!(pocket.revision, DEFAULT_POCKET_TTS_REVISION);
    }
    assert_eq!(
        resolve_revision(VocalModelKind::PocketTts, Some("custom/repo"), None),
        DEFAULT_REVISION
    );
    assert_eq!(
        resolve_revision(VocalModelKind::PocketTts, None, Some("abc123")),
        "abc123"
    );
    assert_eq!(
        resolve_repo_id(VocalModelKind::PocketTts, Some("custom/repo")).as_deref(),
        Some("custom/repo")
    );

    let json = serde_json::to_string(&specs).expect("serialize specs");
    let decoded: Vec<VocalModelSpec> = serde_json::from_str(&json).expect("deserialize specs");
    assert_eq!(decoded, specs);
}

#[test]
fn missing_required_paths_detects_incomplete_manifests() {
    let missing_all = missing_required_paths(VocalModelKind::PocketTts, core::iter::empty());
    assert_eq!(
        missing_all,
        vec![
            "tts_b6369a24.safetensors",
            "tokenizer.json",
            "embeddings/*.safetensors",
        ]
    );
    let complete = missing_required_paths(
        VocalModelKind::PocketTts,
        [
            "tts_b6369a24.safetensors",
            "tokenizer.json",
            "embeddings/marius.safetensors",
        ]
        .into_iter(),
    );
    assert!(complete.is_empty(), "unexpected missing: {complete:?}");

    let svs_ok = missing_required_paths(
        VocalModelKind::TechSingerSvs,
        ["techsinger_svs.safetensors"].into_iter(),
    );
    assert_eq!(svs_ok.len(), 0);
}

#[test]
fn sha256_verification_accepts_case_insensitive_hex_and_rejects_mismatch() {
    let empty_sha = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    verify_sha256_hex("empty.bin", &[], empty_sha).expect("lowercase digest matches");
    verify_sha256_hex("empty.bin", &[], &empty_sha.to_ascii_uppercase())
        .expect("uppercase digest matches");

    let mismatch =
        verify_sha256_hex("empty.bin", b"abc", empty_sha).expect_err("different payload must fail");
    assert!(matches!(mismatch, VocalModelError::DigestMismatch { .. }));

    let short =
        verify_sha256_hex("empty.bin", &[], "deadbeef").expect_err("truncated digest must fail");
    assert!(matches!(short, VocalModelError::DigestMismatch { .. }));
}

#[test]
fn missing_models_from_diagnostics_deduplicates_and_routes_tags() {
    let make_diag = |code: Option<DiagnosticCode>, msg: &str| {
        let mut d = Diagnostic::new(msg, 1, 1, SEVERITY_ERROR);
        d.code = code;
        d
    };
    let diags = vec![
        make_diag(None, "ModelNotInstalled: ignored without code"),
        make_diag(
            Some(DiagnosticCode::ModelNotInstalled),
            "ModelNotInstalled: Voice(model: #pocket_tts) missing",
        ),
        make_diag(
            Some(DiagnosticCode::ModelNotInstalled),
            "ModelNotInstalled: Voice(model: #pocket_tts) duplicate",
        ),
        make_diag(
            Some(DiagnosticCode::ModelNotInstalled),
            "ModelNotInstalled: Voice(model: #flm_rvq / #edge0) missing",
        ),
    ];
    let needed = missing_vocal_models_from_diagnostics(&diags);
    assert_eq!(
        needed,
        vec![VocalModelKind::PocketTts, VocalModelKind::TechSingerSvs]
    );
}

#[test]
fn register_from_files_rejects_missing_and_corrupt_payloads() {
    let err = register_vocal_model_from_files(VocalModelKind::TechSingerSvs, &[])
        .expect_err("empty file slice must fail");
    assert!(matches!(
        err,
        VocalModelError::MissingRequiredRepoFiles { .. }
    ));

    let corrupt = register_vocal_model_from_files(
        VocalModelKind::TechSingerSvs,
        &[("techsinger_svs.safetensors", b"not-valid")],
    )
    .expect_err("corrupt safetensors must fail");
    assert!(matches!(
        corrupt,
        VocalModelError::RegistrationFailed { .. }
    ));

    assert!(matches!(
        VocalModelKind::parse_id("unknown_voice_model"),
        Err(VocalModelError::UnknownModelId { .. })
    ));
    assert_eq!(
        VocalModelKind::parse_id("#pocket_tts").expect("parse pocket_tts"),
        VocalModelKind::PocketTts
    );
    assert_eq!(
        VocalModelKind::parse_id("techsinger").expect("parse techsinger"),
        VocalModelKind::TechSingerSvs
    );
}

#[test]
fn verify_locked_model_dir_accepts_matching_and_rejects_altered_or_missing_files() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let payload = b"{\"model\": \"tokenizer\"}";
    std::fs::write(tmp.path().join("tokenizer.json"), payload).expect("write tokenizer");

    let mut files = alloc::collections::BTreeMap::new();
    files.insert(String::from("tokenizer.json"), sha256_hex(payload));
    let lock = crate::workspace::LockedVocalModel {
        kind_id: String::from(MODEL_ID_POCKET_TTS),
        repo_id: String::from(DEFAULT_POCKET_TTS_REPO),
        revision: String::from(DEFAULT_POCKET_TTS_REVISION),
        files,
    };
    verify_locked_model_dir(VocalModelKind::PocketTts, tmp.path(), &lock)
        .expect("matching digest verifies");

    std::fs::write(tmp.path().join("tokenizer.json"), b"tampered").expect("overwrite");
    let mismatch = verify_locked_model_dir(VocalModelKind::PocketTts, tmp.path(), &lock)
        .expect_err("tampered file must fail");
    assert!(matches!(mismatch, VocalModelError::DigestMismatch { .. }));

    std::fs::remove_file(tmp.path().join("tokenizer.json")).expect("remove");
    let missing = verify_locked_model_dir(VocalModelKind::PocketTts, tmp.path(), &lock)
        .expect_err("missing file must fail");
    assert!(matches!(
        missing,
        VocalModelError::MissingRequiredRepoFiles { .. }
    ));
}

#[cfg(all(feature = "flm-fetch", not(target_arch = "wasm32")))]
#[test]
fn pull_vocal_model_rejects_offline_and_unconfigured_techsinger() {
    let offline_opts = VocalModelPullOptions {
        offline: true,
        ..VocalModelPullOptions::default()
    };
    let offline_err = pull_vocal_model_blocking(VocalModelKind::PocketTts, &offline_opts, |_| {})
        .expect_err("offline pull must fail loudly");
    assert!(matches!(
        offline_err,
        VocalModelError::Offline {
            kind: VocalModelKind::PocketTts
        }
    ));

    if std::env::var_os(ENV_TECHSINGER_REPO).is_none() && !is_offline_mode() {
        let svs_err = pull_vocal_model_blocking(
            VocalModelKind::TechSingerSvs,
            &VocalModelPullOptions::default(),
            |_| {},
        )
        .expect_err("unconfigured TechSinger repo must fail loudly");
        assert!(matches!(
            svs_err,
            VocalModelError::RepoNotConfigured {
                kind: VocalModelKind::TechSingerSvs,
                ..
            }
        ));
    }
}

#[test]
fn repo_entry_filter_and_lock_verifier_reject_backslash_traversal_and_unknown_keys() {
    assert!(!should_download_repo_entry(
        VocalModelKind::PocketTts,
        "embeddings/..\\..\\evil.safetensors"
    ));
    assert!(!should_download_repo_entry(
        VocalModelKind::PocketTts,
        "embeddings/.safetensors"
    ));
    assert!(!should_download_repo_entry(
        VocalModelKind::PocketTts,
        "embeddings/.hidden.safetensors"
    ));
    assert!(should_download_repo_entry(
        VocalModelKind::PocketTts,
        "embeddings/marius.safetensors"
    ));

    #[cfg(feature = "std")]
    {
        let tmp =
            std::env::temp_dir().join(alloc::format!("tona_lock_verify_{}", std::process::id()));
        match std::fs::remove_dir_all(&tmp) {
            Ok(()) => {}
            Err(err) => tracing::debug!(?err, "pre-test temp dir cleanup"),
        }
        std::fs::create_dir_all(&tmp).expect("create temp dir");
        let tampered = crate::workspace::LockedVocalModel {
            kind_id: String::from("pocket_tts"),
            repo_id: String::from("kyutai/pocket-tts-without-voice-cloning"),
            revision: String::from("main"),
            files: alloc::collections::BTreeMap::from([(
                String::from("../unexpected.bin"),
                String::from("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
            )]),
        };
        let res = verify_locked_model_dir(VocalModelKind::PocketTts, &tmp, &tampered);
        match std::fs::remove_dir_all(&tmp) {
            Ok(()) => {}
            Err(err) => tracing::debug!(?err, "post-test temp dir cleanup"),
        }
        assert!(
            res.is_err(),
            "verify_locked_model_dir must reject unexpected or unsafe lock file keys"
        );
    }
}
