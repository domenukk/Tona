//! Pure-Rust neural Singing Voice Synthesis (`TechSinger` + `HifiGAN_NSF` `48 kHz`) backend.
//!
//! Discovers local MIT-licensed `techsinger_svs.safetensors` weights, caches the pre-transposed
//! model in-process, partitions multi-bar phrases across rests (`>= 80 ms`) for fast L2-resident
//! inference and per-line WAV disk caching in `$FLM_VOICE_CACHE_DIR`, and renders expressive
//! studio-grade singing directly at each note's scheduled pitch and duration.

pub mod acoustic;
mod cache;
pub mod duration_plan;
pub mod ops;
pub mod phonemizer;
pub mod reflow_f0;
mod registry;
pub mod vocoder_nsf;

use alloc::{format, string::String, sync::Arc, vec, vec::Vec};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use fast_rands::StdRand;
use serde::Deserialize;

#[cfg(not(target_arch = "wasm32"))]
use self::ops::SubphraseWorkerLease;
use self::{
    acoustic::{
        CONTEXT_PAD_FRAMES, SPK_EN_ALTO_2, SPK_EN_BARITONE_1, SPK_EN_SOPRANO_1, SPK_EN_TENOR_1,
        SUBPHRASE_PREROLL_FRAMES, ScoreNoteSpec, TechSingerAcousticModel, TechniqueConditioning,
    },
    cache::{
        compute_subphrase_cache_hash, compute_subphrase_musical_seed, fnv_mix,
        quantize_svs_velocity, try_read_cached_48k_wav, write_cached_48k_wav,
    },
    ops::{parse_safetensors_views, read_safetensors_bytes},
    phonemizer::{PhoneVocabulary, SyllablePhonemes, is_vowel_phone, phonemize_syllable_sequence},
    vocoder_nsf::{
        HifiGanNsfVocoder, SVS_HOP_SAMPLES, SVS_VOCODER_SR_HZ, fold_midi_into_trained_svs_range,
        resample_cubic_to_length, warp_svs_formants_48k_with_f0,
    },
};
pub use self::{
    ops::svs_worker_spawn_count,
    registry::{
        clear_registered_techsinger_svs, has_registered_techsinger_svs,
        register_techsinger_svs_bytes,
    },
};
use super::{
    super::{
        SungSyllableNote, VoicePreset, VoiceSynthConfig, sung_syllables::remove_dc_slice_in_place,
    },
    ENV_FLM_MODEL_DIR, MODEL_CACHE_NAMESPACES, configured_model_cache_dir,
    is_external_tts_disabled, resolve_cache_home_os, resolve_user_home_os, resolve_voice_cache_dir,
    rvq_sung::{
        ENV_FLM_VOICE_MODEL, is_flm_serve_reachable, looks_like_filesystem_path, read_trimmed_env,
    },
};

const TECHSINGER_SAFETENSORS_FILE: &str = "techsinger_svs.safetensors";
const SVS_CACHE_NAMESPACES: [&str; 3] = MODEL_CACHE_NAMESPACES;
const PHONE_SET_JSON_FILE: &str = "phone_set.json";
const SAFETENSORS_HEADER_LEN_BYTES: usize = 8;
const MAX_HEADER_PROBE_BYTES: usize = 16 * 1024 * 1024;
const SUB_PHRASE_REST_SPLIT_SEC: f32 = 0.080;
const TARGET_UNIT_VEL_VOICED_RMS: f32 = 0.215;
const MIN_VOICED_ENVELOPE_RMS: f32 = 0.012;
const EDGE_FADE_SEC: f32 = 0.002;
const MIN_BREATH_ARCH_NOTE_SEC: f32 = 0.32;
const BREATH_ARCH_DEPTH: f32 = 0.045;
const CHOIR_MAIN_VOICE_GAIN: f32 = 0.68;
const CHOIR_CROSS_MIX_GAIN: f32 = 0.24;
const VOICED_RMS_PERCENTILE_NUM: usize = 65;
const MIN_SUBPHRASE_NORM_GAIN: f32 = 0.25;
const MAX_SUBPHRASE_NORM_GAIN: f32 = 4.50;
const SVS_SOFT_CLIP_KNEE: f32 = 0.88;
const SVS_SOFT_CLIP_HEADROOM: f32 = 0.10;
const SVS_RNG_BASE_SEED: u64 = 0x5445_4348_5349_4E47;
const SVS_CACHE_SCHEMA_SALT: &[u8] = b"svs_v19_rk2_midpoint_g2p_velq_zerocopy";
pub(super) const SVS_CACHE_FILE_PREFIX: &str = "svs_v19";
const SHIMMER_BASE_FALSETTO: f32 = 0.28;
const SHIMMER_BASE_STRONG: f32 = 0.12;
const MALE_BASE_STRONG: f32 = 0.35;
const DEFAULT_BASE_STRONG: f32 = 0.15;
const LEAD_IN_FRAME_EPS: f32 = 1.0e-3;
const CONTIGUOUS_NOTE_GAP_SEC: f32 = 0.018;
const MIN_SCORE_NOTE_DUR_SEC: f32 = 0.02;
/// Seconds of audio per acoustic-model frame.
const SVS_FRAME_SEC: f32 = (SVS_HOP_SAMPLES as f32) / SVS_VOCODER_SR_HZ;
const FNV1A_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;

#[derive(Deserialize)]
struct HeaderTensorShape {
    shape: Vec<usize>,
}

#[derive(Deserialize)]
struct TechSingerHeaderProbe {
    #[serde(rename = "s1.encoder.emb.weight")]
    s1_emb: Option<HeaderTensorShape>,
    #[serde(rename = "hg.conv_post.weight")]
    hg_post: Option<HeaderTensorShape>,
}

/// Complete cached `TechSinger` + `HifiGAN_NSF` neural singing engine.
#[derive(Debug)]
pub struct TechSingerSvsEngine {
    vocab: PhoneVocabulary,
    acoustic: TechSingerAcousticModel,
    vocoder: HifiGanNsfVocoder,
    weights_fingerprint: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified_ns: u128,
}

fn stat_file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(err) => {
            crate::logging::debug!("SVS file metadata stat skipped {}: {err}", path.display());
            return None;
        }
    };
    let modified_ns = match meta.modified() {
        Ok(ts) => match ts.duration_since(std::time::UNIX_EPOCH) {
            Ok(dur) => dur.as_nanos(),
            Err(err) => {
                crate::logging::debug!("SVS file mtime pre-epoch: {err}");
                0
            }
        },
        Err(err) => {
            crate::logging::debug!("SVS file mtime unavailable: {err}");
            0
        }
    };
    Some(FileStamp {
        len: meta.len(),
        modified_ns,
    })
}

struct CachedSvsEntry {
    st_path: PathBuf,
    st_stamp: Option<FileStamp>,
    phone_stamp: Option<FileStamp>,
    engine: Arc<TechSingerSvsEngine>,
}

static CACHED_SVS_ENGINE: OnceLock<Mutex<Option<CachedSvsEntry>>> = OnceLock::new();

/// Returns `true` when `path` is a `.safetensors` archive containing `TechSinger` + `HifiGAN_NSF` tensors.
#[must_use]
pub fn is_techsinger_svs_safetensors(path: &Path) -> bool {
    use std::io::Read;
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(err) => {
            crate::logging::debug!("Cannot open SVS safetensors {}: {err}", path.display());
            return false;
        }
    };
    let mut len_buf = [0u8; SAFETENSORS_HEADER_LEN_BYTES];
    if let Err(err) = file.read_exact(&mut len_buf) {
        crate::logging::debug!("Cannot read SVS safetensors header len: {err}");
        return false;
    }
    let hdr_len = match usize::try_from(u64::from_le_bytes(len_buf)) {
        Ok(n) if n > 0 && n <= MAX_HEADER_PROBE_BYTES => n,
        _ => return false,
    };
    let mut hdr_bytes = vec![0u8; hdr_len];
    if let Err(err) = file.read_exact(&mut hdr_bytes) {
        crate::logging::debug!("Truncated SVS safetensors header: {err}");
        return false;
    }
    match serde_json::from_slice::<TechSingerHeaderProbe>(&hdr_bytes) {
        Ok(p) => {
            p.s1_emb.is_some_and(|t| t.shape == [126, 256])
                && p.hg_post.is_some_and(|t| t.shape == [1, 32, 7])
        }
        Err(err) => {
            crate::logging::debug!("Invalid SVS safetensors header JSON: {err}");
            false
        }
    }
}

fn find_svs_in_base(base: &Path) -> Option<PathBuf> {
    if base.is_file() {
        return is_techsinger_svs_safetensors(base).then(|| base.to_path_buf());
    }
    for sub in [
        TECHSINGER_SAFETENSORS_FILE,
        "techsinger/techsinger_svs.safetensors",
        "models/techsinger/techsinger_svs.safetensors",
    ] {
        let cand = base.join(sub);
        if cand.is_file() && is_techsinger_svs_safetensors(&cand) {
            return Some(cand);
        }
    }
    None
}

/// Resolves the active local `techsinger_svs.safetensors` path when installed and permitted.
#[must_use]
pub fn resolve_local_techsinger_svs_model() -> Option<PathBuf> {
    if cfg!(target_arch = "wasm32") || is_external_tts_disabled() {
        return None;
    }
    if let Some(vm) = read_trimmed_env(ENV_FLM_VOICE_MODEL) {
        let clean = vm.trim_start_matches('#').to_ascii_lowercase();
        if matches!(clean.as_str(), "pocket_tts" | "pocket-tts" | "pockettts") {
            return None;
        }
        if looks_like_filesystem_path(&vm) {
            return find_svs_in_base(Path::new(&vm));
        }
    }
    match std::env::var(ENV_FLM_MODEL_DIR) {
        Ok(dir) => {
            let trimmed = dir.trim();
            if trimmed.is_empty() {
                return None;
            }
            return find_svs_in_base(Path::new(trimmed));
        }
        Err(std::env::VarError::NotPresent) => {}
        Err(err) => {
            crate::logging::debug!("FLM_MODEL_DIR invalid UTF-8: {err}");
            return None;
        }
    }

    if let Some(dir) = configured_model_cache_dir()
        && let Some(found) = find_svs_in_base(&dir)
    {
        return Some(found);
    }

    if let Some(cache_root) = resolve_cache_home_os() {
        for ns in SVS_CACHE_NAMESPACES {
            let p = PathBuf::from(&cache_root)
                .join(ns)
                .join("models")
                .join("techsinger")
                .join(TECHSINGER_SAFETENSORS_FILE);
            if p.is_file() && is_techsinger_svs_safetensors(&p) {
                return Some(p);
            }
        }
    }

    if let Some(home) = resolve_user_home_os() {
        for ns in SVS_CACHE_NAMESPACES {
            let p = PathBuf::from(&home)
                .join(".cache")
                .join(ns)
                .join("models")
                .join("techsinger")
                .join(TECHSINGER_SAFETENSORS_FILE);
            if p.is_file() && is_techsinger_svs_safetensors(&p) {
                return Some(p);
            }
        }
    }
    None
}

/// Returns `true` when `TechSinger` + `HifiGAN_NSF` weights are registered in memory or installed.
#[must_use]
pub fn is_techsinger_svs_available() -> bool {
    if is_external_tts_disabled() {
        return false;
    }
    if registry::get_registered_svs_engine().is_some() {
        return true;
    }
    resolve_local_techsinger_svs_model().is_some()
}

/// Returns a stable 64-bit fingerprint for the active SVS checkpoint (in-memory or on disk).
#[must_use]
pub fn active_svs_checkpoint_fingerprint() -> Option<u64> {
    if is_external_tts_disabled() {
        return None;
    }
    if let Some(engine) = registry::get_registered_svs_engine() {
        let mut h = FNV1A_OFFSET;
        fnv_mix(&mut h, SVS_CACHE_SCHEMA_SALT);
        fnv_mix(&mut h, &[0xFC]);
        fnv_mix(&mut h, SVS_CACHE_FILE_PREFIX.as_bytes());
        fnv_mix(&mut h, &engine.weights_fingerprint.to_le_bytes());
        return Some(h);
    }
    let path = resolve_local_techsinger_svs_model()?;
    let mut h = FNV1A_OFFSET;
    fnv_mix(&mut h, SVS_CACHE_SCHEMA_SALT);
    fnv_mix(&mut h, &[0xFD]);
    fnv_mix(&mut h, SVS_CACHE_FILE_PREFIX.as_bytes());
    fnv_mix(&mut h, &[0xFF]);
    fnv_mix(&mut h, path.as_os_str().as_encoded_bytes());
    fnv_mix(&mut h, &[0xFE]);
    if let Some(st_stamp) = stat_file_stamp(&path) {
        fnv_mix(&mut h, &[1]);
        fnv_mix(&mut h, &st_stamp.len.to_le_bytes());
        fnv_mix(&mut h, &st_stamp.modified_ns.to_le_bytes());
    } else {
        fnv_mix(&mut h, &[0]);
    }
    if let Some(phone_path) = path.parent().map(|d| d.join(PHONE_SET_JSON_FILE))
        && let Some(ph_stamp) = stat_file_stamp(&phone_path)
    {
        fnv_mix(&mut h, &[1]);
        fnv_mix(&mut h, &ph_stamp.len.to_le_bytes());
        fnv_mix(&mut h, &ph_stamp.modified_ns.to_le_bytes());
    } else {
        fnv_mix(&mut h, &[0]);
    }
    Some(h)
}

fn load_or_get_cached_svs_engine(st_path: &Path) -> Option<Arc<TechSingerSvsEngine>> {
    let phone_json = st_path.parent().map(|d| d.join(PHONE_SET_JSON_FILE));
    let cur_st_stamp = stat_file_stamp(st_path);
    let cur_phone_stamp = phone_json.as_deref().and_then(stat_file_stamp);
    let mtx = CACHED_SVS_ENGINE.get_or_init(|| Mutex::new(None));
    match mtx.lock() {
        Ok(guard) => {
            if let Some(ref entry) = *guard
                && entry.st_path == st_path
                && entry.st_stamp == cur_st_stamp
                && entry.phone_stamp == cur_phone_stamp
            {
                return Some(Arc::clone(&entry.engine));
            }
        }
        Err(err) => {
            crate::logging::warn!("CACHED_SVS_ENGINE mutex poisoned on read: {err}");
        }
    }

    let raw_bytes = read_safetensors_bytes(st_path)?;
    let (tensors, raw_archive_fp) = parse_safetensors_views(&raw_bytes)?;
    let vocab = PhoneVocabulary::from_json_or_builtin(phone_json.as_deref());
    let acoustic = TechSingerAcousticModel::load(&tensors)?;
    let vocoder = HifiGanNsfVocoder::load(&tensors)?;
    drop(tensors);
    drop(raw_bytes);

    let mut fp = FNV1A_OFFSET;
    fnv_mix(&mut fp, &vocab.fingerprint().to_le_bytes());
    fnv_mix(&mut fp, &raw_archive_fp.to_le_bytes());

    let loaded = Arc::new(TechSingerSvsEngine {
        vocab,
        acoustic,
        vocoder,
        weights_fingerprint: fp,
    });
    match mtx.lock() {
        Ok(mut guard) => {
            *guard = Some(CachedSvsEntry {
                st_path: st_path.to_path_buf(),
                st_stamp: cur_st_stamp,
                phone_stamp: cur_phone_stamp,
                engine: Arc::clone(&loaded),
            });
        }
        Err(err) => {
            crate::logging::warn!("CACHED_SVS_ENGINE mutex poisoned on write: {err}");
        }
    }
    Some(loaded)
}

/// Renders `notes` natively via `TechSinger` + `HifiGAN_NSF` when installed and `FLM_SERVE_URL` is unset.
pub fn try_render_notes_with_techsinger_svs(
    config: &VoiceSynthConfig,
    notes: &[SungSyllableNote],
    sr: f32,
    (left, right): (&mut [f32], &mut [f32]),
    (slices, syllables): (&mut Vec<(f32, f32)>, &mut Vec<String>),
) -> bool {
    if notes.is_empty()
        || !sr.is_finite()
        || sr <= 0.0
        || is_external_tts_disabled()
        || is_flm_serve_reachable()
    {
        return false;
    }
    let engine = if let Some(registered) = registry::get_registered_svs_engine() {
        registered
    } else {
        let Some(st_path) = resolve_local_techsinger_svs_model() else {
            return false;
        };
        let Some(loaded) = load_or_get_cached_svs_engine(&st_path) else {
            return false;
        };
        loaded
    };

    let total_frames = left.len().min(right.len());
    if total_frames == 0 {
        return false;
    }

    let max_horizon_sec = ((total_frames as f32) / sr + 2.0).clamp(1.0, 600.0);
    let sanitized_notes: Vec<SungSyllableNote> = notes
        .iter()
        .map(|n| SungSyllableNote {
            text: n.text.clone(),
            midi_note: n.midi_note,
            start_sec: if n.start_sec.is_finite() {
                n.start_sec.clamp(0.0, max_horizon_sec)
            } else {
                0.0
            },
            duration_sec: if n.duration_sec.is_finite() {
                n.duration_sec.clamp(0.01, max_horizon_sec)
            } else {
                0.25
            },
            velocity: if n.velocity.is_finite() {
                n.velocity.clamp(0.15, 1.0)
            } else {
                0.88
            },
        })
        .collect();

    let default_vowel = config.vowel.as_deref().unwrap_or("aah");
    let mut active_syl = String::from(default_vowel);
    let mut raw_tokens: Vec<&str> = Vec::with_capacity(sanitized_notes.len());
    for note in &sanitized_notes {
        let start_f = (libm::roundf(note.start_sec * sr) as usize).min(total_frames);
        let dur_f = (libm::roundf(note.duration_sec * sr) as usize).max(1);
        let end_f = start_f.saturating_add(dur_f).min(total_frames);
        slices.push((
            (start_f as f32) / (total_frames as f32),
            (end_f as f32) / (total_frames as f32),
        ));
        let raw_t = note.text.trim();
        if raw_t != "_" && !raw_t.is_empty() {
            active_syl = String::from(raw_t);
        }
        syllables.push(if raw_t.is_empty() {
            active_syl.clone()
        } else {
            String::from(raw_t)
        });
        raw_tokens.push(if raw_t.is_empty() {
            default_vowel
        } else {
            raw_t
        });
    }
    let all_phonemized = phonemize_syllable_sequence(&raw_tokens, config.vowel.as_deref());

    // Partition phrase into contiguous sub-phrases across rests `>= 80 ms` for per-bar caching & L2 speed.
    let sub_ranges = partition_contiguous_subphrases(&sanitized_notes);
    let cache_dir = resolve_voice_cache_dir();

    let mut sub_windows: Vec<(usize, usize, usize, SubphraseWindow)> =
        Vec::with_capacity(sub_ranges.len());
    let mut render_jobs: Vec<SubphraseJob<'_>> = Vec::with_capacity(sub_ranges.len() * 2);

    for (sub_start, sub_end) in sub_ranges {
        let sub_notes = &sanitized_notes[sub_start..sub_end];
        let sub_ph = &all_phonemized[sub_start..sub_end];
        let phrase_t0 = sub_notes[0].start_sec;
        let phrase_t1 = sub_notes
            .iter()
            .map(|n| n.start_sec + n.duration_sec)
            .fold(phrase_t0 + 0.02, f32::max);
        let lead_in_frames = (libm::floorf(phrase_t0 / SVS_FRAME_SEC + LEAD_IN_FRAME_EPS) as usize)
            .min(SUBPHRASE_PREROLL_FRAMES);
        let lead_in_sec = (lead_in_frames as f32) * SVS_FRAME_SEC;
        let out_f0 = (libm::roundf((phrase_t0 - lead_in_sec) * sr) as usize).min(total_frames);
        let out_f1 = (libm::roundf(phrase_t1 * sr) as usize).min(total_frames);
        if out_f1 <= out_f0 {
            continue;
        }
        let window = SubphraseWindow {
            dst_sr: sr,
            dst_len: out_f1 - out_f0,
            lead_in_frames,
        };
        let job_base = render_jobs.len();
        if config.voice == VoicePreset::Choir {
            render_jobs.push((sub_notes, sub_ph, (SPK_EN_ALTO_2, 0.0), window));
            render_jobs.push((sub_notes, sub_ph, (SPK_EN_SOPRANO_1, 0.0), window));
        } else {
            render_jobs.push((
                sub_notes,
                sub_ph,
                speaker_and_formant_for_preset(config.voice),
                window,
            ));
        }
        sub_windows.push((out_f0, window.dst_len, job_base, window));
    }

    let rendered_jobs = execute_subphrase_jobs_parallel(&engine, config, &render_jobs, &cache_dir);

    for (out_f0, dst_len, job_base, _) in sub_windows {
        if config.voice == VoicePreset::Choir {
            let alto1 = &rendered_jobs[job_base];
            let alto2 = &rendered_jobs[job_base + 1];
            let e1: f64 = alto1[..dst_len]
                .iter()
                .map(|&s| f64::from(s) * f64::from(s))
                .sum();
            let e2: f64 = alto2[..dst_len]
                .iter()
                .map(|&s| f64::from(s) * f64::from(s))
                .sum();
            let dot: f64 = alto1[..dst_len]
                .iter()
                .zip(&alto2[..dst_len])
                .map(|(&a, &b)| f64::from(a) * f64::from(b))
                .sum();
            let balance = if e1 > 1.0e-12 && e2 > 1.0e-12 {
                (libm::sqrt(e1 / e2) as f32).clamp(0.5, 2.0)
            } else {
                1.0
            };
            let signed_balance = if dot < 0.0 { -balance } else { balance };
            for i in 0..dst_len {
                let a1 = alto1[i];
                let a2 = alto2[i] * signed_balance;
                left[out_f0 + i] += CHOIR_MAIN_VOICE_GAIN * a1 + CHOIR_CROSS_MIX_GAIN * a2;
                right[out_f0 + i] += CHOIR_MAIN_VOICE_GAIN * a2 + CHOIR_CROSS_MIX_GAIN * a1;
            }
        } else {
            let mono = &rendered_jobs[job_base];
            for (i, &s) in mono.iter().enumerate() {
                left[out_f0 + i] += s;
                right[out_f0 + i] += s;
            }
        }
    }

    remove_dc_slice_in_place(&mut left[..total_frames], sr);
    remove_dc_slice_in_place(&mut right[..total_frames], sr);
    soft_clip_ceiling(&mut left[..total_frames]);
    soft_clip_ceiling(&mut right[..total_frames]);
    true
}

const fn speaker_and_formant_for_preset(preset: VoicePreset) -> (usize, f32) {
    match preset {
        VoicePreset::Nova | VoicePreset::Shimmer | VoicePreset::Choir => (SPK_EN_ALTO_2, 0.0),
        VoicePreset::Echo | VoicePreset::Robot => (SPK_EN_TENOR_1, 0.0),
        VoicePreset::Fable => (SPK_EN_BARITONE_1, 0.0),
        VoicePreset::Onyx => (SPK_EN_BARITONE_1, -2.2),
    }
}

fn partition_contiguous_subphrases(notes: &[SungSyllableNote]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0usize;
    for i in 1..notes.len() {
        let prev_end = notes[i - 1].start_sec + notes[i - 1].duration_sec;
        let gap = notes[i].start_sec - prev_end;
        if gap >= SUB_PHRASE_REST_SPLIT_SEC && notes[i].text.trim() != "_" {
            ranges.push((start, i));
            start = i;
        }
    }
    if start < notes.len() {
        ranges.push((start, notes.len()));
    }
    ranges
}

fn build_technique_for_config(
    config: &VoiceSynthConfig,
    spk_id: usize,
    breathiness: f32,
    vibrato_st: f32,
) -> TechniqueConditioning {
    TechniqueConditioning {
        spk_id,
        mix: 1.0,
        falsetto: if config.voice == VoicePreset::Shimmer {
            SHIMMER_BASE_FALSETTO
        } else {
            0.0
        },
        breathy: (breathiness * 1.45).clamp(0.0, 1.0),
        strong: match config.voice {
            VoicePreset::Echo | VoicePreset::Fable | VoicePreset::Onyx => MALE_BASE_STRONG,
            VoicePreset::Shimmer => SHIMMER_BASE_STRONG,
            VoicePreset::Nova | VoicePreset::Choir | VoicePreset::Robot => DEFAULT_BASE_STRONG,
        },
        vibrato: (vibrato_st * 2.8).clamp(0.0, 1.0),
        vibrato_depth_st: vibrato_st,
        hard_robotic_step: config.voice == VoicePreset::Robot,
    }
}

/// Where one rendered sub-phrase lands in the phrase buffer.
#[derive(Clone, Copy, Debug)]
struct SubphraseWindow {
    dst_sr: f32,
    /// Output samples from the start of the lead-in to the end of the last note.
    dst_len: usize,
    /// Acoustic-model frames rendered before the first note start.
    lead_in_frames: usize,
}

/// `sub_notes` with the first note extended backwards over the lead-in, so that note times
/// relative to the first note match sample positions in a buffer that starts at the lead-in.
fn notes_spanning_lead_in(
    sub_notes: &[SungSyllableNote],
    lead_in_sec: f32,
) -> Vec<SungSyllableNote> {
    let mut spanning = sub_notes.to_vec();
    if let Some(first) = spanning.first_mut() {
        first.start_sec -= lead_in_sec;
        first.duration_sec += lead_in_sec;
    }
    spanning
}

type SubphraseJob<'a> = (
    &'a [SungSyllableNote],
    &'a [SyllablePhonemes],
    (usize, f32),
    SubphraseWindow,
);

#[cfg(not(target_arch = "wasm32"))]
fn subphrase_span_sec(sub_notes: &[SungSyllableNote], lead_in_frames: usize) -> f32 {
    let Some(first) = sub_notes.first() else {
        return 0.0;
    };
    let t0 = first.start_sec;
    let t1 = sub_notes
        .iter()
        .map(|n| n.start_sec + n.duration_sec)
        .fold(t0, f32::max);
    (t1 - t0).max(0.0) + (lead_in_frames as f32) * SVS_FRAME_SEC
}

fn execute_subphrase_jobs_parallel(
    engine: &TechSingerSvsEngine,
    config: &VoiceSynthConfig,
    jobs: &[SubphraseJob<'_>],
    cache_dir: &Path,
) -> Vec<Vec<f32>> {
    if jobs.is_empty() {
        return Vec::new();
    }
    // Deduplicate 48 kHz neural synthesis strictly by `cache_hash` (`u64`), ignoring `±1`-sample
    // `dst_len` rounding jitter across repeated chorus bars.
    let mut unique_jobs: Vec<(u64, SubphraseJob<'_>)> = Vec::with_capacity(jobs.len());
    let mut job_to_unique: Vec<usize> = Vec::with_capacity(jobs.len());

    for &job in jobs {
        let (sub_notes, sub_ph, spk_fmt, win) = job;
        let cache_hash =
            preview_subphrase_job_hash(engine, config, sub_notes, sub_ph, spk_fmt, win);
        if let Some(existing_idx) = unique_jobs.iter().position(|&(h, _)| h == cache_hash) {
            job_to_unique.push(existing_idx);
        } else {
            let idx = unique_jobs.len();
            unique_jobs.push((cache_hash, job));
            job_to_unique.push(idx);
        }
    }

    let render_one =
        |&(cache_hash, (sub_notes, sub_ph, spk_fmt, win)): &(u64, SubphraseJob<'_>)| {
            render_or_load_cached_subphrase_48k(
                engine,
                config,
                sub_notes,
                sub_ph,
                spk_fmt,
                (win.lead_in_frames, cache_hash),
                cache_dir,
            )
        };

    let unique_48k: Vec<Vec<f32>> = {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let worker_lease = SubphraseWorkerLease::acquire(unique_jobs.len());
            let num_workers = worker_lease.worker_count();
            if num_workers >= 2 {
                // Longest-processing-time-first (LPT) dynamic atomic queue prevents straggler stalls.
                let mut lpt_order: Vec<usize> = (0..unique_jobs.len()).collect();
                lpt_order.sort_by(|&a, &b| {
                    let (_, (na, _, _, wa)) = unique_jobs[a];
                    let (_, (nb, _, _, wb)) = unique_jobs[b];
                    subphrase_span_sec(nb, wb.lead_in_frames)
                        .total_cmp(&subphrase_span_sec(na, wa.lead_in_frames))
                        .then_with(|| a.cmp(&b))
                });
                let slots: Vec<Mutex<Vec<f32>>> = (0..unique_jobs.len())
                    .map(|_| Mutex::new(Vec::new()))
                    .collect();
                let next_ticket = AtomicUsize::new(0);
                let drain_queue = || {
                    loop {
                        let ticket = next_ticket.fetch_add(1, Ordering::Relaxed);
                        if ticket >= lpt_order.len() {
                            break;
                        }
                        let u_idx = lpt_order[ticket];
                        let pcm_48k = render_one(&unique_jobs[u_idx]);
                        match slots[u_idx].lock() {
                            Ok(mut guard) => *guard = pcm_48k,
                            Err(poisoned) => *poisoned.into_inner() = pcm_48k,
                        }
                    }
                };
                std::thread::scope(|scope| {
                    for _ in 1..num_workers {
                        scope.spawn(drain_queue);
                    }
                    drain_queue();
                });
                slots
                    .into_iter()
                    .map(|m| match m.into_inner() {
                        Ok(v) => v,
                        Err(poisoned) => poisoned.into_inner(),
                    })
                    .collect()
            } else {
                unique_jobs.iter().map(render_one).collect()
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            unique_jobs.iter().map(render_one).collect()
        }
    };

    jobs.iter()
        .zip(job_to_unique)
        .map(|(&(sub_notes, sub_ph, _, win), u_idx)| {
            let buffer_notes =
                notes_spanning_lead_in(sub_notes, (win.lead_in_frames as f32) * SVS_FRAME_SEC);
            let mut resampled = resample_cubic_to_length(
                &unique_48k[u_idx],
                SVS_VOCODER_SR_HZ,
                win.dst_sr,
                win.dst_len,
            );
            normalize_and_apply_note_velocities(&mut resampled, &buffer_notes, sub_ph, win.dst_sr);
            resampled
        })
        .collect()
}

fn resolve_subphrase_conditioning(
    config: &VoiceSynthConfig,
    (spk_id, preset_formant_st): (usize, f32),
) -> (TechniqueConditioning, f32) {
    let raw_formant = if config.formant_shift.is_finite() && config.formant_shift.abs() > 1.0e-4 {
        config.formant_shift
    } else if config.formant_shift_semitones.is_finite() {
        config.formant_shift_semitones
    } else {
        0.0
    };
    let total_formant_st = (preset_formant_st + raw_formant).clamp(-12.0, 12.0);
    let raw_breath = config.breathiness_override.unwrap_or(config.breathiness);
    let breathiness = if raw_breath.is_finite() {
        raw_breath.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let vibrato_st = if config.voice == VoicePreset::Robot || !config.vibrato_depth.is_finite() {
        0.0
    } else {
        config.vibrato_depth.clamp(0.0, 2.0)
    };
    (
        build_technique_for_config(config, spk_id, breathiness, vibrato_st),
        total_formant_st,
    )
}

fn preview_subphrase_job_hash(
    engine: &TechSingerSvsEngine,
    config: &VoiceSynthConfig,
    sub_notes: &[SungSyllableNote],
    sub_ph: &[SyllablePhonemes],
    spk_fmt: (usize, f32),
    win: SubphraseWindow,
) -> u64 {
    let (tech, total_formant_st) = resolve_subphrase_conditioning(config, spk_fmt);
    compute_subphrase_cache_hash(
        engine.weights_fingerprint,
        &tech,
        total_formant_st,
        config.vowel.as_deref(),
        sub_notes,
        sub_ph,
        win.lead_in_frames,
    )
}

fn render_or_load_cached_subphrase_48k(
    engine: &TechSingerSvsEngine,
    config: &VoiceSynthConfig,
    sub_notes: &[SungSyllableNote],
    sub_ph: &[SyllablePhonemes],
    spk_fmt: (usize, f32),
    (lead_in_frames, cache_hash): (usize, u64),
    cache_dir: &Path,
) -> Vec<f32> {
    let wav_path = cache_dir.join(format!("{SVS_CACHE_FILE_PREFIX}_{cache_hash:016x}.wav"));
    if let Some(cached_48k) = try_read_cached_48k_wav(&wav_path) {
        return cached_48k;
    }
    let (tech, total_formant_st) = resolve_subphrase_conditioning(config, spk_fmt);
    let buffer_notes = notes_spanning_lead_in(sub_notes, (lead_in_frames as f32) * SVS_FRAME_SEC);
    let needs_warp = total_formant_st.abs() > 0.05
        || sub_notes
            .iter()
            .any(|nt| fold_midi_into_trained_svs_range(nt.midi_note).1.abs() > 0.05);
    let musical_seed = compute_subphrase_musical_seed(
        engine.weights_fingerprint,
        &tech,
        config.vowel.as_deref(),
        sub_notes,
        lead_in_frames,
    );
    let (rendered_48k, active_f0_hz, active_raw_midi) = synthesize_subphrase_48k(
        engine,
        sub_notes,
        sub_ph,
        &tech,
        lead_in_frames,
        musical_seed,
    );
    let warped_48k = if needs_warp {
        warp_svs_formants_48k_with_f0(
            &rendered_48k,
            &buffer_notes,
            total_formant_st,
            Some((&active_f0_hz, &active_raw_midi)),
        )
    } else {
        rendered_48k
    };
    write_cached_48k_wav(cache_dir, &wav_path, &warped_48k);
    warped_48k
}

/// Builds gap-free acoustic [`ScoreNoteSpec`]s from `sub_notes`, preserving `TechSinger`'s native
/// `NOTE_TYPE_SLUR` deferred-coda structure on `"_"` continuations and quantizing velocity to
/// `0.05` steps so repeated chorus phrases share cached mel/vocoder renders.
fn build_score_specs(
    sub_notes: &[SungSyllableNote],
    sub_ph: &[SyllablePhonemes],
    hard_robotic_step: bool,
) -> Vec<ScoreNoteSpec> {
    let mut score: Vec<ScoreNoteSpec> = Vec::with_capacity(sub_notes.len());
    for (idx, (note, ph)) in sub_notes.iter().zip(sub_ph).enumerate() {
        let is_melisma = idx > 0 && note.text.trim() == "_";
        let is_contiguous = idx > 0 && {
            let prev_end = sub_notes[idx - 1].start_sec + sub_notes[idx - 1].duration_sec;
            (note.start_sec - prev_end).abs() <= CONTIGUOUS_NOTE_GAP_SEC
        };
        let note_end = if idx + 1 < sub_notes.len() {
            sub_notes[idx + 1].start_sec
        } else {
            note.start_sec + note.duration_sec
        };
        let eff_dur = (note_end - note.start_sec).max(MIN_SCORE_NOTE_DUR_SEC);
        let (synth_midi, _) = fold_midi_into_trained_svs_range(note.midi_note);
        score.push(ScoreNoteSpec {
            phonemes: ph.clone(),
            midi_note: synth_midi,
            raw_midi: note.midi_note,
            duration_sec: eff_dur,
            velocity: quantize_svs_velocity(note.velocity),
            is_legato_from_prev: is_melisma && !hard_robotic_step,
            is_contiguous_from_prev: is_contiguous && !hard_robotic_step,
        });
    }
    score
}

fn synthesize_subphrase_48k(
    engine: &TechSingerSvsEngine,
    sub_notes: &[SungSyllableNote],
    sub_ph: &[SyllablePhonemes],
    tech: &TechniqueConditioning,
    lead_in_frames: usize,
    seed_mix: u64,
) -> (Vec<f32>, Vec<f32>, Vec<u8>) {
    let score = build_score_specs(sub_notes, sub_ph, tech.hard_robotic_step);

    let mut rng = StdRand::with_seed(SVS_RNG_BASE_SEED ^ seed_mix);
    let (mel_tc, f0_hz, raw_midi_frames, t_mel) =
        engine
            .acoustic
            .infer_mel_and_f0(&score, &engine.vocab, tech, lead_in_frames, &mut rng);
    let full_wav = engine
        .vocoder
        .synthesize_48k(&mel_tc, &f0_hz, t_mel, &mut rng);

    let trim_pad = CONTEXT_PAD_FRAMES * SVS_HOP_SAMPLES;
    let active_wav = if full_wav.len() > 2 * trim_pad {
        full_wav[trim_pad..full_wav.len() - trim_pad].to_vec()
    } else {
        full_wav
    };
    let active_f0 = if f0_hz.len() > 2 * CONTEXT_PAD_FRAMES {
        f0_hz[CONTEXT_PAD_FRAMES..f0_hz.len() - CONTEXT_PAD_FRAMES].to_vec()
    } else {
        f0_hz
    };
    let active_midis = if raw_midi_frames.len() > 2 * CONTEXT_PAD_FRAMES {
        raw_midi_frames[CONTEXT_PAD_FRAMES..raw_midi_frames.len() - CONTEXT_PAD_FRAMES].to_vec()
    } else {
        raw_midi_frames
    };
    (active_wav, active_f0, active_midis)
}

fn normalize_and_apply_note_velocities(
    pcm: &mut [f32],
    sub_notes: &[SungSyllableNote],
    sub_ph: &[SyllablePhonemes],
    sr: f32,
) {
    let n = pcm.len();
    if n == 0 || sub_notes.is_empty() {
        return;
    }
    let t0 = sub_notes[0].start_sec;
    // Build gap-free acoustic note boundaries shifting back by pre-beat consonant lead-in so
    // onset consonants inherit their own note's velocity and `< 80 ms` gaps never drop out.
    let mut acoustic_starts = Vec::with_capacity(sub_notes.len() + 1);
    for (idx, note) in sub_notes.iter().enumerate() {
        if idx == 0 {
            acoustic_starts.push(0usize);
            continue;
        }
        let nom_s = (libm::roundf((note.start_sec - t0).max(0.0) * sr) as usize).min(n);
        let prev_s = acoustic_starts[idx - 1];
        let has_cons_onset = sub_ph
            .get(idx)
            .and_then(|p| p.phones.first())
            .is_some_and(|&ph| !is_vowel_phone(ph));
        let lead = if has_cons_onset {
            ((0.045 * sr) as usize).min(nom_s.saturating_sub(prev_s) / 3)
        } else {
            0
        };
        acoustic_starts.push(nom_s.saturating_sub(lead).max(prev_s));
    }
    acoustic_starts.push(n);

    let mut vel_env = vec![0.88_f32; n];
    for (idx, note) in sub_notes.iter().enumerate() {
        let s0 = acoustic_starts[idx];
        let s1 = acoustic_starts[idx + 1].max(s0);
        let v = if note.velocity.is_finite() {
            note.velocity.clamp(0.15, 1.0)
        } else {
            0.88
        };
        let span = s1.saturating_sub(s0);
        let use_arch = note.duration_sec >= MIN_BREATH_ARCH_NOTE_SEC && span > 16;
        for (k, slot) in vel_env[s0..s1].iter_mut().enumerate() {
            let arch = if use_arch {
                let u = (k as f32) / (span as f32);
                1.0 + BREATH_ARCH_DEPTH * libm::sinf(core::f32::consts::PI * u)
            } else {
                1.0
            };
            *slot = v * arch;
        }
    }
    // Zero-phase forward + backward 1-pole smoothing (`8 ms` each) eliminates causal beat lag.
    let smooth_len = ((0.008 * sr) as usize).max(1);
    let alpha = 1.0 / (smooth_len as f32);
    let mut cur_v = vel_env[0];
    for v in &mut vel_env {
        cur_v += alpha * (*v - cur_v);
        *v = cur_v;
    }
    let mut rev_v = vel_env[n - 1];
    for v in vel_env.iter_mut().rev() {
        rev_v += alpha * (*v - rev_v);
        *v = rev_v;
    }

    let win = ((0.020 * sr) as usize).clamp(64, 2_048);
    let hop = (win / 2).max(1);
    let mut frame_rms = Vec::with_capacity(n / hop + 1);
    let mut pos = 0usize;
    while pos + win <= n {
        let e: f32 = pcm[pos..pos + win].iter().map(|&s| s * s).sum();
        let r = libm::sqrtf(e / (win as f32));
        if r >= MIN_VOICED_ENVELOPE_RMS {
            let local_v = vel_env[pos + win / 2].clamp(0.15, 1.0);
            // Undo gentle neural `TechEncoder` effort slope (`~0.18 * (v - 0.88)`) so `ref_rms`
            // is unbiased across mixed soft/loud phrases and quiet notes are never double-penalized.
            let effort_comp = (1.0 + 0.18 * (local_v - 0.88)).clamp(0.80, 1.05);
            frame_rms.push(r / effort_comp);
        }
        pos += hop;
    }
    let ref_rms = if frame_rms.is_empty() {
        libm::sqrtf(pcm.iter().map(|&s| s * s).sum::<f32>() / (n as f32)).max(1.0e-4)
    } else {
        frame_rms.sort_unstable_by(f32::total_cmp);
        frame_rms[(frame_rms.len() * VOICED_RMS_PERCENTILE_NUM) / 100].max(1.0e-4)
    };
    let base_gain = (TARGET_UNIT_VEL_VOICED_RMS / ref_rms)
        .clamp(MIN_SUBPHRASE_NORM_GAIN, MAX_SUBPHRASE_NORM_GAIN);

    let edge_fade = (libm::roundf(EDGE_FADE_SEC * sr) as usize)
        .min(n / 4)
        .max(1);
    for (i, sample) in pcm.iter_mut().enumerate() {
        let edge_dist = i.min(n - 1 - i);
        let fade = if edge_dist < edge_fade {
            0.5 * (1.0
                - libm::cosf(core::f32::consts::PI * (edge_dist as f32) / (edge_fade as f32)))
        } else {
            1.0
        };
        let v_eff = vel_env[i];
        let effort_comp = (1.0 + 0.18 * (v_eff.clamp(0.15, 1.0) - 0.88)).clamp(0.80, 1.05);
        *sample *= (base_gain / effort_comp) * v_eff * fade;
    }
}

fn soft_clip_ceiling(buf: &mut [f32]) {
    for s in buf {
        if !s.is_finite() {
            *s = 0.0;
            continue;
        }
        let a = s.abs();
        if a > SVS_SOFT_CLIP_KNEE {
            *s = libm::copysignf(
                SVS_SOFT_CLIP_KNEE
                    + SVS_SOFT_CLIP_HEADROOM
                        * libm::tanhf((a - SVS_SOFT_CLIP_KNEE) / SVS_SOFT_CLIP_HEADROOM),
                *s,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_speaker_map_avoids_muffled_spk38_and_zero_warps_clean_voices() {
        for preset in [
            VoicePreset::Nova,
            VoicePreset::Shimmer,
            VoicePreset::Choir,
            VoicePreset::Echo,
            VoicePreset::Fable,
            VoicePreset::Robot,
        ] {
            let (spk, formant_st) = speaker_and_formant_for_preset(preset);
            assert_ne!(spk, 38, "{preset:?} must never route to muffled speaker 38");
            assert!(
                formant_st.abs() < 1.0e-5,
                "{preset:?} must bypass default PSOLA formant warping, got {formant_st}"
            );
        }
        let (nova_spk, _) = speaker_and_formant_for_preset(VoicePreset::Nova);
        let (shim_spk, _) = speaker_and_formant_for_preset(VoicePreset::Shimmer);
        assert_eq!(nova_spk, SPK_EN_ALTO_2);
        assert_eq!(shim_spk, SPK_EN_ALTO_2);
        let (onyx_spk, onyx_shift) = speaker_and_formant_for_preset(VoicePreset::Onyx);
        assert_eq!(onyx_spk, SPK_EN_BARITONE_1);
        assert!((-2.5..0.0).contains(&onyx_shift));
    }

    #[test]
    fn subphrase_cache_hash_distinguishes_formant_shift_and_preset_techniques() {
        let notes = [SungSyllableNote {
            text: String::from("Hold"),
            midi_note: 60,
            start_sec: 0.0,
            duration_sec: 0.40,
            velocity: 0.9,
        }];
        let cfg_nova = VoiceSynthConfig {
            voice: VoicePreset::Nova,
            ..VoiceSynthConfig::default()
        };
        let cfg_shimmer = VoiceSynthConfig {
            voice: VoicePreset::Shimmer,
            ..VoiceSynthConfig::default()
        };
        let t_nova = build_technique_for_config(&cfg_nova, SPK_EN_ALTO_2, 0.04, 0.14);
        let t_shim = build_technique_for_config(&cfg_shimmer, SPK_EN_ALTO_2, 0.04, 0.14);

        let ph = phonemize_syllable_sequence(&["Hold"], None);
        let h_nova = compute_subphrase_cache_hash(123, &t_nova, 0.0, None, &notes, &ph, 0);
        let h_shim = compute_subphrase_cache_hash(123, &t_shim, 0.0, None, &notes, &ph, 0);
        let h_warped = compute_subphrase_cache_hash(123, &t_nova, 2.5, None, &notes, &ph, 0);
        assert_ne!(h_nova, h_shim, "#nova and #shimmer must not collide");
        assert_ne!(
            h_nova, h_warped,
            "formant_shift must differentiate cache hash"
        );
    }

    #[test]
    fn subphrase_cache_hash_and_seed_match_across_repeated_chorus_bars_at_124_and_167_bpm() {
        assert_eq!(SVS_CACHE_NAMESPACES, ["tona", "tonarack", "tonband"]);
        assert_eq!(SVS_CACHE_FILE_PREFIX, "svs_v19");
        let cfg = VoiceSynthConfig {
            voice: VoicePreset::Shimmer,
            ..VoiceSynthConfig::default()
        };
        let tech = build_technique_for_config(&cfg, SPK_EN_ALTO_2, 0.02, 0.06);
        assert!((tech.falsetto - SHIMMER_BASE_FALSETTO).abs() < 1.0e-6);
        assert!((tech.strong - SHIMMER_BASE_STRONG).abs() < 1.0e-6);

        let pattern: [(&str, u8, f32, f32); 6] = [
            ("Don", 69, 0.0, 0.75),
            ("ki", 71, 0.75, 0.25),
            ("ho", 73, 1.0, 0.75),
            ("_", 74, 1.75, 0.75),
            ("te", 73, 2.5, 0.50),
            ("yo", 69, 3.25, 0.75),
        ];
        let raw_syls: Vec<&str> = pattern.iter().map(|&(s, ..)| s).collect();
        let ph = phonemize_syllable_sequence(&raw_syls, None);

        for bpm in [90.0_f64, 110.0, 124.0, 128.0, 167.0] {
            let sec_per_beat = (60.0 / bpm) as f32;
            let build_bar = |bar: usize| -> Vec<SungSyllableNote> {
                let bar_beat = (bar as f32) * 4.0;
                pattern
                    .iter()
                    .map(|&(text, midi_note, rel_beat, dur_beats)| SungSyllableNote {
                        text: String::from(text),
                        midi_note,
                        start_sec: (bar_beat + rel_beat) * sec_per_beat,
                        duration_sec: dur_beats * sec_per_beat,
                        velocity: 0.90,
                    })
                    .collect()
            };
            let base = build_bar(0);
            let h0 = compute_subphrase_cache_hash(777, &tech, 0.0, None, &base, &ph, 12);
            let s0 = compute_subphrase_musical_seed(777, &tech, None, &base, 12);
            for bar in [4usize, 12, 28] {
                let notes = build_bar(bar);
                let hb = compute_subphrase_cache_hash(777, &tech, 0.0, None, &notes, &ph, 12);
                let sb = compute_subphrase_musical_seed(777, &tech, None, &notes, 12);
                assert_eq!(hb, h0, "cache_hash drifted at bpm={bpm} bar={bar}");
                assert_eq!(sb, s0, "musical_seed drifted at bpm={bpm} bar={bar}");
            }
        }
    }
}
