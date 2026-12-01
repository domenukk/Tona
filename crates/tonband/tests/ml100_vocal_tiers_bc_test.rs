//! Gate R & adversarial regression suite (`ML.100`) for Tiers B & C.1 vocal synthesis:
//! - Phase-coherent dry mono output from TD-PSOLA (`L == R`, zero baked comb slapback)
//! - Melisma `_` stripping & structural Japanese Hepburn/Kunrei romaji mora G2P + sokuon closure
//! - Unified Kelly-Lochbaum LP-PSOLA spectral warping when `formant_shift != 0`
//! - `D4C`-style high-frequency (`> 3.8 kHz`) glottal-modulated breath decomposition
//! - Sentence-final `0.5 * f0` subharmonic vocal-fry healing
//! - Coarticulated Neural-Source-Filter (NSF) singing engine (`model: #flm_rvq`) across `C2..F5`
//!   with Japanese CV/CjV/N/Q phonology, Rd velocity dynamics, nasal pole-zero, and full vibrato.

use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use fast_rands::{Rand, StdRand};
use tonband::{
    dsp::vocal_synth::{
        ENV_FLM_SERVE_URL, ENV_FLM_VOICE_MODEL, SungSyllableNote, VoicePreset, VoiceSynthConfig,
        VoiceSynthModel, synthesize_sung_phrase,
    },
    io::{BitDepth, Cursor, DitherType, WavWriter},
    pitch_detection::{DEFAULT_YIN_THRESHOLD, detect_pitch_yin},
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

const ENV_VOICE_CACHE_DIR: &str = "FLM_VOICE_CACHE_DIR";
const ENV_DISABLE_EXTERNAL_TTS: &str = "FLM_DISABLE_EXTERNAL_TTS";
const ENV_MODEL_DIR: &str = "FLM_MODEL_DIR";

const SR_24K: u32 = 24_000;
const SR_24K_F32: f32 = 24_000.0;
const SR_44K_F32: f32 = 44_100.0;
const DEFAULT_BASE_MIDI: u8 = 60;
const CENTS_PER_OCTAVE: f32 = 1_200.0;
const SEMITONES_PER_OCTAVE: f32 = 12.0;

fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    match ENV_LOCK.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

struct ScopedEnv {
    saved: Vec<(&'static str, Option<String>)>,
}

impl ScopedEnv {
    fn set(pairs: &[(&'static str, Option<&str>)]) -> Self {
        let mut saved = Vec::with_capacity(pairs.len());
        for &(key, val) in pairs {
            let prev = match std::env::var(key) {
                Ok(v) => Some(v),
                Err(std::env::VarError::NotPresent) => None,
                Err(err) => panic!("invalid UTF-8 in {key}: {err}"),
            };
            saved.push((key, prev));
            // SAFETY: Serialized across all tests in this integration binary by `ENV_LOCK`.
            unsafe {
                match val {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
        Self { saved }
    }

    fn offline_cache(dir: &Path) -> Self {
        let s = dir.to_str().expect("valid UTF-8 temp dir");
        Self::set(&[
            (ENV_VOICE_CACHE_DIR, Some(s)),
            (ENV_DISABLE_EXTERNAL_TTS, Some("1")),
            (ENV_FLM_VOICE_MODEL, None),
            (ENV_MODEL_DIR, None),
            (ENV_FLM_SERVE_URL, None),
        ])
    }
}

impl Drop for ScopedEnv {
    fn drop(&mut self) {
        for (key, prev) in self.saved.drain(..) {
            // SAFETY: Serialized across all tests in this integration binary by `ENV_LOCK`.
            unsafe {
                match prev {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}

fn write_nova_cache_wav(cache_dir: &Path, exact_tts_query: &str, base_midi: u8, pcm_24k: &[f32]) {
    let wav_path = cache_dir.join(tonband::dsp::vocal_synth::pocket_tts_cache_wav_filename(
        VoicePreset::Nova,
        exact_tts_query,
        base_midi,
    ));
    let cursor = Cursor::new(Vec::new());
    let mut writer = WavWriter::new(cursor, SR_24K, 1, DitherType::None, BitDepth::Pcm16)
        .expect("create WavWriter");
    writer.write_samples(pcm_24k).expect("write samples");
    writer.finalize().expect("finalize wav");
    std::fs::write(&wav_path, writer.into_inner().into_inner()).expect("write cache wav");
}

fn synth_formant_vowel_24k(dur_sec: f32, f0_hz: f32, formants: &[(f32, f32)]) -> Vec<f32> {
    let n = (dur_sec * SR_24K_F32) as usize;
    let fade = (0.020 * SR_24K_F32) as usize;
    let mut pcm = vec![0.0_f32; n];
    for h in 1..=56_u32 {
        let f = (h as f32) * f0_hz;
        if f >= 5_400.0 {
            break;
        }
        let (mut re, mut im) = (1.0_f32, 0.0_f32);
        for &(fc, bw) in formants {
            let r = f / fc;
            let d = f * bw / (fc * fc);
            let a = 1.0 - r * r;
            let den = a * a + d * d;
            let (nr, ni) = (re * a + im * d, im * a - re * d);
            re = nr / den;
            im = ni / den;
        }
        let amp = re.hypot(im) / (h as f32);
        let ph = im.atan2(re) - 0.30 * (h as f32);
        for (i, s) in pcm.iter_mut().enumerate() {
            let t = (i as f32) / SR_24K_F32;
            *s += amp * (core::f32::consts::TAU * f * t + ph).cos();
        }
    }
    let pk = pcm.iter().fold(1e-9_f32, |m, &x| m.max(x.abs()));
    for (i, s) in pcm.iter_mut().enumerate() {
        let edge = i.min(n.saturating_sub(1 + i));
        let w = if edge < fade {
            0.5 * (1.0 - (core::f32::consts::PI * (edge as f32) / (fade as f32)).cos())
        } else {
            1.0
        };
        *s = (*s / pk) * 0.64 * w;
    }
    pcm
}

fn dft_level_db(window: &[f32], freq_hz: f32, sr: f32) -> f32 {
    let n = window.len().max(1) as f32;
    let (re, im) = window
        .iter()
        .enumerate()
        .fold((0.0_f64, 0.0_f64), |(re, im), (i, &x)| {
            let hann = 0.5 * (1.0 - (core::f64::consts::TAU * (i as f64) / f64::from(n)).cos());
            let ph = core::f64::consts::TAU * f64::from(freq_hz) * (i as f64) / f64::from(sr);
            (
                re + f64::from(x) * hann * ph.cos(),
                im - f64::from(x) * hann * ph.sin(),
            )
        });
    (10.0 * (re * re + im * im).max(1e-20).log10()) as f32
}

fn band_energy_db(window: &[f32], f_lo: f32, f_hi: f32, step_hz: f32, sr: f32) -> f32 {
    let steps = (((f_hi - f_lo) / step_hz.max(1.0)).floor() as usize) + 1;
    let mut sum = 0.0_f64;
    for k in 0..steps {
        let f = f_lo + (k as f32) * step_hz;
        let db = dft_level_db(window, f, sr);
        sum += 10.0_f64.powf(f64::from(db) * 0.1);
    }
    (10.0 * sum.max(1e-20).log10()) as f32
}

fn highpass_simple(input: &[f32], cutoff_hz: f32, sr: f32) -> Vec<f32> {
    let coeffs = tonband::dsp::biquad::BiquadCoeffs::highpass(
        sr,
        cutoff_hz,
        core::f32::consts::FRAC_1_SQRT_2,
    );
    let mut out = input.to_vec();
    for _ in 0..2 {
        let mut state = tonband::dsp::biquad::Df2tBiquadState::default();
        state.process_buffer_in_place(&mut out, &coeffs);
    }
    out
}

fn rms(samples: &[f32]) -> f32 {
    let sq: f32 = samples.iter().map(|&x| x * x).sum();
    (sq / (samples.len().max(1) as f32)).sqrt()
}

struct MockFlmServe {
    url: String,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockFlmServe {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock flm-serve");
        listener.set_nonblocking(true).expect("set_nonblocking");
        let addr = listener.local_addr().expect("local_addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);
        let wave: Vec<f32> = (0..4_800)
            .map(|i| {
                let t = (i as f32) / SR_24K_F32;
                0.38 * (core::f32::consts::TAU * 330.0 * t).sin()
                    + 0.30 * (core::f32::consts::TAU * 990.0 * t).sin()
                    + 0.22 * (core::f32::consts::TAU * 2_420.0 * t).sin()
            })
            .collect();
        let cursor = Cursor::new(Vec::new());
        let mut wav =
            WavWriter::new(cursor, SR_24K, 1, DitherType::None, BitDepth::Pcm16).expect("wav");
        wav.write_samples(&wave).expect("write");
        wav.finalize().expect("finalize");
        let wav_bytes = wav.into_inner().into_inner();

        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).expect("blocking");
                        stream
                            .set_read_timeout(Some(Duration::from_millis(1_500)))
                            .expect("timeout");
                        let mut buf = Vec::new();
                        let mut chunk = [0_u8; 4096];
                        let mut target_len = None;
                        loop {
                            match stream.read(&mut chunk) {
                                Ok(0) => break,
                                Ok(n) => {
                                    buf.extend_from_slice(&chunk[..n]);
                                    if target_len.is_none()
                                        && let Some(end) =
                                            buf.windows(4).position(|w| w == b"\r\n\r\n")
                                    {
                                        const EMPTY_CONTENT_LENGTH: usize = 0;
                                        let hdr = std::str::from_utf8(&buf[..end]).expect("utf8");
                                        let parsed_cl = hdr.lines().find_map(|l| {
                                            let rest = l
                                                .to_ascii_lowercase()
                                                .strip_prefix("content-length:")?
                                                .trim()
                                                .to_string();
                                            match rest.parse::<usize>() {
                                                Ok(len) => Some(len),
                                                Err(parse_err) => panic!(
                                                    "invalid mock Content-Length '{rest}': {parse_err}"
                                                ),
                                            }
                                        });
                                        let cl: usize = parsed_cl.unwrap_or(EMPTY_CONTENT_LENGTH);
                                        target_len = Some(end + 4 + cl);
                                    }
                                    if target_len.is_some_and(|t| buf.len() >= t) {
                                        break;
                                    }
                                }
                                Err(io_err)
                                    if matches!(
                                        io_err.kind(),
                                        std::io::ErrorKind::WouldBlock
                                            | std::io::ErrorKind::TimedOut
                                            | std::io::ErrorKind::ConnectionReset
                                            | std::io::ErrorKind::UnexpectedEof
                                    ) =>
                                {
                                    break;
                                }
                                Err(io_err) if io_err.kind() == std::io::ErrorKind::Interrupted => {
                                }
                                Err(io_err) => panic!("mock HTTP stream read failed: {io_err}"),
                            }
                        }
                        if buf.starts_with(b"GET /health") {
                            stream
                                .write_all(
                                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                                )
                                .expect("write mock health response");
                        } else {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                wav_bytes.len()
                            );
                            stream
                                .write_all(hdr.as_bytes())
                                .expect("write mock wav header");
                            stream
                                .write_all(&wav_bytes)
                                .expect("write mock wav payload");
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(3));
                    }
                    Err(e) => panic!("mock accept failed: {e}"),
                }
            }
        });
        Self {
            url: format!("http://{addr}"),
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for MockFlmServe {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            h.join().expect("join mock flm-serve");
        }
    }
}

#[test]
fn ml100_td_psola_outputs_phase_coherent_dry_mono_without_baked_slapback() {
    let _guard = lock_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let _env = ScopedEnv::offline_cache(tmp.path());
    let vowel_a = [(800.0_f32, 80.0_f32), (1_200.0, 100.0), (2_500.0, 150.0)];
    let spoken = synth_formant_vowel_24k(0.55, 195.0, &vowel_a);
    write_nova_cache_wav(tmp.path(), "drymono", DEFAULT_BASE_MIDI, &spoken);

    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::PocketTts,
        vibrato_depth: 0.25,
        text: String::from("drymono"),
        sample_rate: SR_44K_F32,
        base_midi: DEFAULT_BASE_MIDI,
        ..VoiceSynthConfig::default()
    };
    let notes = [SungSyllableNote {
        text: String::from("drymono"),
        midi_note: 69,
        start_sec: 0.0,
        duration_sec: 0.55,
        velocity: 0.92,
    }];
    let out = synthesize_sung_phrase(&cfg, &notes, 0.60, SR_44K_F32);
    assert!(rms(&out.left) > 0.08, "expected audible dry lead vocal");
    let max_lr_diff = out
        .left
        .iter()
        .zip(&out.right)
        .fold(0.0_f32, |m, (&l, &r)| m.max((l - r).abs()));
    assert_eq!(
        max_lr_diff, 0.0,
        "TD-PSOLA dry lead vocal must output phase-coherent center mono (L == R), got max |L-R|={max_lr_diff:.6}"
    );
}

#[test]
fn ml100_td_psola_strips_melisma_placeholders_before_tts_query() {
    let _guard = lock_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let _env = ScopedEnv::offline_cache(tmp.path());
    let vowel_a = [(760.0_f32, 80.0_f32), (1_240.0, 100.0), (2_480.0, 150.0)];
    let mut two_words = synth_formant_vowel_24k(0.35, 195.0, &vowel_a);
    two_words.extend_from_slice(&vec![0.0_f32; (0.04 * SR_24K_F32) as usize]);
    two_words.extend_from_slice(&synth_formant_vowel_24k(0.35, 190.0, &vowel_a));
    // Cache is keyed ONLY on the clean underscore-free English text `"Walking rain"`.
    write_nova_cache_wav(tmp.path(), "Walking rain", DEFAULT_BASE_MIDI, &two_words);

    let raw_lyric = "Walk-ing _ rain _";
    let notes = [
        SungSyllableNote {
            text: String::from("Walk"),
            midi_note: 60,
            start_sec: 0.0,
            duration_sec: 0.25,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("ing"),
            midi_note: 62,
            start_sec: 0.25,
            duration_sec: 0.25,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("_"),
            midi_note: 64,
            start_sec: 0.50,
            duration_sec: 0.25,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("rain"),
            midi_note: 65,
            start_sec: 0.75,
            duration_sec: 0.25,
            velocity: 0.9,
        },
        SungSyllableNote {
            text: String::from("_"),
            midi_note: 67,
            start_sec: 1.00,
            duration_sec: 0.30,
            velocity: 0.9,
        },
    ];
    let psola = synthesize_sung_phrase(
        &VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::PocketTts,
            vibrato_depth: 0.0,
            text: String::from(raw_lyric),
            sample_rate: SR_24K_F32,
            base_midi: DEFAULT_BASE_MIDI,
            ..VoiceSynthConfig::default()
        },
        &notes,
        1.35,
        SR_24K_F32,
    );
    let formant = synthesize_sung_phrase(
        &VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::Formant,
            vibrato_depth: 0.0,
            text: String::from(raw_lyric),
            sample_rate: SR_24K_F32,
            base_midi: DEFAULT_BASE_MIDI,
            ..VoiceSynthConfig::default()
        },
        &notes,
        1.35,
        SR_24K_F32,
    );
    assert_ne!(
        psola.left, formant.left,
        "TD-PSOLA must strip `_` melisma placeholders before querying PocketTTS cache"
    );
}

#[test]
fn ml100_td_psola_unifies_nonzero_formant_shift_with_upward_lp_psola() {
    let _guard = lock_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let _env = ScopedEnv::offline_cache(tmp.path());
    let vowel_o = [(460.0_f32, 72.0_f32), (860.0, 92.0), (2_420.0, 145.0)];
    let src_f0 = 196.0_f32; // G3
    let dst_midi = 62_u8; // D4 (+7 st, 293.66 Hz)
    let dst_f0 = 440.0 * 2.0_f32.powf((f32::from(dst_midi) - 69.0) / 12.0);
    let shift_st = -1.5_f32;
    let scale = 2.0_f32.powf(shift_st / 12.0);

    let spoken = synth_formant_vowel_24k(0.55, src_f0, &vowel_o);
    write_nova_cache_wav(tmp.path(), "lpformshift", DEFAULT_BASE_MIDI, &spoken);

    let cfg = VoiceSynthConfig {
        voice: VoicePreset::Nova,
        model: VoiceSynthModel::PocketTts,
        vibrato_depth: 0.0,
        formant_shift: shift_st,
        formant_shift_semitones: shift_st,
        text: String::from("lpformshift"),
        sample_rate: SR_24K_F32,
        base_midi: DEFAULT_BASE_MIDI,
        ..VoiceSynthConfig::default()
    };
    let notes = [SungSyllableNote {
        text: String::from("lpformshift"),
        midi_note: dst_midi,
        start_sec: 0.0,
        duration_sec: 0.70,
        velocity: 1.0,
    }];
    let out = synthesize_sung_phrase(&cfg, &notes, 0.70, SR_24K_F32);
    let win = &out.left[(0.24 * SR_24K_F32) as usize..(0.54 * SR_24K_F32) as usize];

    let env_at = |f: f32, env_scale: f32| -> f32 {
        let f_ref = f / env_scale;
        let mag: f32 = vowel_o
            .iter()
            .map(|&(fc, bw)| {
                let r = f_ref / fc;
                let d = f_ref * bw / (fc * fc);
                1.0 / ((1.0 - r * r).powi(2) + d * d).sqrt()
            })
            .product();
        20.0 * (mag / (f_ref / src_f0)).max(1e-9).log10()
    };
    let mut got = Vec::new();
    let mut target = Vec::new();
    for h in 1..=9_u32 {
        let f = (h as f32) * dst_f0;
        got.push(dft_level_db(win, f, SR_24K_F32));
        target.push(env_at(f, scale));
    }
    let mg = got.iter().sum::<f32>() / (got.len() as f32);
    let mt = target.iter().sum::<f32>() / (target.len() as f32);
    let err_db = (got
        .iter()
        .zip(&target)
        .map(|(&g, &t)| ((g - mg) - (t - mt)).powi(2))
        .sum::<f32>()
        / (got.len() as f32))
        .sqrt();
    assert!(
        err_db < 3.6,
        "formant_shift={shift_st} st on +7 st upward shift must preserve warped LP-PSOLA envelope (< 3.6 dB err), got {err_db:.2} dB"
    );
}

#[test]
fn ml100_td_psola_d4c_hf_breath_decomposition_eliminates_frozen_grain_buzz() {
    let _guard = lock_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let _env = ScopedEnv::offline_cache(tmp.path());
    let vowel_a = [(750.0_f32, 85.0_f32), (1_220.0, 110.0), (2_520.0, 160.0)];
    let mut breathy = synth_formant_vowel_24k(0.45, 195.0, &vowel_a);
    let mut rng = StdRand::with_seed(0xD4C0_B1EA_7701);
    let raw_noise: Vec<f32> = (0..breathy.len())
        .map(|_| (rng.next_float() as f32 * 2.0 - 1.0) * 0.14)
        .collect();
    let hf_noise = highpass_simple(&raw_noise, 4_200.0, SR_24K_F32);
    let n = breathy.len();
    let fade = (0.025 * SR_24K_F32) as usize;
    for i in 0..n {
        let edge = i.min(n - 1 - i);
        let w = if edge < fade {
            (edge as f32) / (fade as f32)
        } else {
            1.0
        };
        breathy[i] += hf_noise[i] * w;
    }
    write_nova_cache_wav(tmp.path(), "breathbuzz", DEFAULT_BASE_MIDI, &breathy);

    let notes = [SungSyllableNote {
        text: String::from("breathbuzz"),
        midi_note: 69, // A4 = 440 Hz
        start_sec: 0.0,
        duration_sec: 1.15,
        velocity: 0.92,
    }];
    let out = synthesize_sung_phrase(
        &VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::PocketTts,
            vibrato_depth: 0.0,
            breathiness: 0.0,
            breathiness_override: Some(0.0),
            text: String::from("breathbuzz"),
            sample_rate: SR_24K_F32,
            base_midi: DEFAULT_BASE_MIDI,
            ..VoiceSynthConfig::default()
        },
        &notes,
        1.20,
        SR_24K_F32,
    );
    let src_hf_ratio = rms(&highpass_simple(&breathy, 4_600.0, SR_24K_F32)) / rms(&breathy);
    let mid = &out.left[(0.28 * SR_24K_F32) as usize..(0.88 * SR_24K_F32) as usize];
    let hf = highpass_simple(mid, 4_600.0, SR_24K_F32);
    let out_hf_ratio = rms(&hf) / rms(mid).max(1e-6);
    assert!(
        out_hf_ratio >= 0.65 * src_hf_ratio && out_hf_ratio <= 1.85 * src_hf_ratio,
        "decomposed HF breath band must conserve source HF/total RMS ratio ({src_hf_ratio:.4}), got {out_hf_ratio:.4}"
    );
    let lag = (SR_24K_F32 / 440.0).round() as usize;
    let mut best_corr = 0.0_f32;
    for d_lag in lag.saturating_sub(2)..=lag + 2 {
        let len = hf.len() - d_lag;
        let (mut dot, mut e0, mut e1) = (0.0_f64, 0.0_f64, 0.0_f64);
        for i in 0..len {
            let a = f64::from(hf[i]);
            let b = f64::from(hf[i + d_lag]);
            dot += a * b;
            e0 += a * a;
            e1 += b * b;
        }
        let c = (dot / (e0 * e1).sqrt().max(1e-18)) as f32;
        best_corr = best_corr.max(c);
    }
    assert!(
        best_corr < 0.42,
        "HF (> 4.6 kHz) lag-T0 autocorrelation {best_corr:.3} indicates frozen repeated-grain buzz (must be < 0.42)"
    );
}

#[test]
fn ml100_td_psola_heals_sentence_final_subharmonic_vocal_fry() {
    let _guard = lock_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let _env = ScopedEnv::offline_cache(tmp.path());

    // Build a spoken vowel at modal 210 Hz whose second half enters strong 105 Hz (0.5 * f0)
    // subharmonic vocal fry (alternating strong/weak glottal cycles).
    let modal_f0 = 210.0_f32;
    let fry_f0 = 0.5 * modal_f0;
    let n = (0.72 * SR_24K_F32) as usize;
    let fry_onset = (0.34 * SR_24K_F32) as usize;
    let fade = (0.020 * SR_24K_F32) as usize;
    let mut pcm = vec![0.0_f32; n];
    for (i, s) in pcm.iter_mut().enumerate() {
        let t = (i as f32) / SR_24K_F32;
        let modal = 0.55 * (core::f32::consts::TAU * modal_f0 * t).sin()
            + 0.42 * (core::f32::consts::TAU * 2.0 * modal_f0 * t).sin()
            + 0.28 * (core::f32::consts::TAU * 3.0 * modal_f0 * t).sin()
            + 0.16 * (core::f32::consts::TAU * 4.0 * modal_f0 * t).sin();
        let fry_blend = if i <= fry_onset {
            0.0
        } else {
            (((i - fry_onset) as f32) / (0.06 * SR_24K_F32)).clamp(0.0, 1.0)
        };
        let subharm = 0.62 * (core::f32::consts::TAU * fry_f0 * t).sin()
            + 0.30 * (core::f32::consts::TAU * 3.0 * fry_f0 * t).sin();
        let edge = i.min(n - 1 - i);
        let env = if edge < fade {
            (edge as f32) / (fade as f32)
        } else {
            1.0
        };
        *s = ((1.0 - 0.35 * fry_blend) * modal + fry_blend * subharm) * 0.52 * env;
    }
    write_nova_cache_wav(tmp.path(), "frytail", DEFAULT_BASE_MIDI, &pcm);

    let target_midi = 64_u8; // E4 = 329.63 Hz
    let target_hz = 440.0 * 2.0_f32.powf((f32::from(target_midi) - 69.0) / 12.0);
    let notes = [SungSyllableNote {
        text: String::from("frytail"),
        midi_note: target_midi,
        start_sec: 0.0,
        duration_sec: 0.80,
        velocity: 0.92,
    }];
    let out = synthesize_sung_phrase(
        &VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::PocketTts,
            vibrato_depth: 0.0,
            text: String::from("frytail"),
            sample_rate: SR_24K_F32,
            base_midi: DEFAULT_BASE_MIDI,
            ..VoiceSynthConfig::default()
        },
        &notes,
        0.84,
        SR_24K_F32,
    );
    let tail = &out.left[(0.45 * SR_24K_F32) as usize..(0.70 * SR_24K_F32) as usize];
    let f0 = detect_pitch_yin(tail, SR_24K_F32, 90.0, 650.0, DEFAULT_YIN_THRESHOLD)
        .expect("healed fry tail must stay cleanly pitched");
    let cents = (CENTS_PER_OCTAVE * (f0 / target_hz).log2()).abs();
    let f0_db = dft_level_db(tail, target_hz, SR_24K_F32);
    let sub_db = dft_level_db(tail, 0.5 * target_hz, SR_24K_F32);
    assert!(
        cents <= 20.0 && f0_db - sub_db >= 14.0,
        "Sentence-final 0.5*f0 fry must heal onto modal {target_hz:.1} Hz (got {f0:.1} Hz, {cents:.1}c, f0-sub={:.1} dB)",
        f0_db - sub_db
    );
}

#[test]
fn ml100_japanese_romaji_respelling_and_geminate_sokuon_closure() {
    let _guard = lock_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let _env = ScopedEnv::offline_cache(tmp.path());

    let vowel_a = [(740.0_f32, 80.0_f32), (1_220.0, 100.0), (2_520.0, 150.0)];
    let gap = vec![0.0_f32; (0.032 * SR_24K_F32) as usize];
    let mut spoken = Vec::new();
    for _ in 0..3 {
        spoken.extend_from_slice(&synth_formant_vowel_24k(0.24, 215.0, &vowel_a));
        spoken.extend_from_slice(&gap);
    }
    // Japanese romaji `"yap-pa-ri"` respells structurally to pure 5-vowel morae `"yahp pah ree"`.
    write_nova_cache_wav(tmp.path(), "yahp pah ree", DEFAULT_BASE_MIDI, &spoken);

    let notes = [
        SungSyllableNote {
            text: String::from("yap"),
            midi_note: 65,
            start_sec: 0.0,
            duration_sec: 0.30,
            velocity: 0.92,
        },
        SungSyllableNote {
            text: String::from("pa"),
            midi_note: 67,
            start_sec: 0.30,
            duration_sec: 0.30,
            velocity: 0.92,
        },
        SungSyllableNote {
            text: String::from("ri"),
            midi_note: 69,
            start_sec: 0.60,
            duration_sec: 0.32,
            velocity: 0.92,
        },
    ];
    let out = synthesize_sung_phrase(
        &VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::PocketTts,
            vibrato_depth: 0.0,
            text: String::from("yap-pa-ri"),
            sample_rate: SR_24K_F32,
            base_midi: DEFAULT_BASE_MIDI,
            ..VoiceSynthConfig::default()
        },
        &notes,
        0.96,
        SR_24K_F32,
    );
    let formant = synthesize_sung_phrase(
        &VoiceSynthConfig {
            voice: VoicePreset::Nova,
            model: VoiceSynthModel::Formant,
            vibrato_depth: 0.0,
            text: String::from("yap-pa-ri"),
            sample_rate: SR_24K_F32,
            base_midi: DEFAULT_BASE_MIDI,
            ..VoiceSynthConfig::default()
        },
        &notes,
        0.96,
        SR_24K_F32,
    );
    assert_ne!(
        out.left, formant.left,
        "Japanese romaji phrase must hit pure-5-vowel phonetic respelling cache entry"
    );

    let vowel_rms = rms(&out.left[(0.08 * SR_24K_F32) as usize..(0.20 * SR_24K_F32) as usize]);
    let closure_rms = rms(&out.left[(0.282 * SR_24K_F32) as usize..(0.296 * SR_24K_F32) as usize]);
    let dip_db = 20.0 * (closure_rms / vowel_rms.max(1e-6)).max(1e-6).log10();
    let max_step = out
        .left
        .windows(2)
        .fold(0.0_f32, |m, w| m.max((w[1] - w[0]).abs()));
    assert!(
        dip_db <= -14.0 && max_step <= 0.28,
        "Geminate sokuon `yap-pa` must have a clean <= -14 dB raised-cosine stop closure without clicks (got dip={dip_db:.1} dB, max_step={max_step:.3})"
    );
}

#[test]
fn ml100_nsf_singer_rvq_pitch_accuracy_c2_to_f5_japanese_morae_velocity_and_vibrato() {
    let _guard = lock_env();
    let tmp = tempfile::tempdir().expect("tempdir");
    let server = MockFlmServe::start();
    let empty_str = tmp.path().to_str().expect("utf8");
    let _env = ScopedEnv::set(&[
        (ENV_FLM_SERVE_URL, Some(&server.url)),
        (ENV_FLM_VOICE_MODEL, Some("flm-audio")),
        (ENV_MODEL_DIR, Some(empty_str)),
        (ENV_DISABLE_EXTERNAL_TTS, None),
    ]);

    // 1. Sub-10-cent pitch accuracy across C2..F5 on Japanese CV/CjV/N/Q morae + dry mono solo.
    let phrase: &[(&str, u8)] = &[
        ("don", 36), // C2 = 65.41 Hz (moraic nasal)
        ("ki", 53),  // F3 = 174.61 Hz (high front /i/)
        ("ho", 60),  // C4 = 261.63 Hz (mid back /o/)
        ("ku", 65),  // F4 = 349.23 Hz (Japanese compressed /ɯ/)
        ("kyo", 69), // A4 = 440.00 Hz (palatalized CjV)
        ("yap", 72), // C5 = 523.25 Hz (geminate sokuon before pa)
        ("pa", 77),  // F5 = 698.46 Hz (soprano F1 tracking)
    ];
    let dur = 0.42_f32;
    let notes: Vec<SungSyllableNote> = phrase
        .iter()
        .enumerate()
        .map(|(idx, &(syl, midi))| SungSyllableNote {
            text: String::from(syl),
            midi_note: midi,
            start_sec: (idx as f32) * dur,
            duration_sec: dur,
            velocity: 0.90,
        })
        .collect();
    let total_sec = (notes.len() as f32) * dur + 0.05;
    let out = synthesize_sung_phrase(
        &VoiceSynthConfig {
            voice: VoicePreset::Shimmer,
            model: VoiceSynthModel::FerrisLmRvq,
            vibrato_depth: 0.0,
            breathiness: 0.04,
            text: String::from("don-ki-ho-ku-kyo-yap-pa"),
            sample_rate: SR_44K_F32,
            base_midi: 64,
            ..VoiceSynthConfig::default()
        },
        &notes,
        total_sec,
        SR_44K_F32,
    );
    let max_lr = out
        .left
        .iter()
        .zip(&out.right)
        .fold(0.0_f32, |m, (&l, &r)| m.max((l - r).abs()));
    assert_eq!(
        max_lr, 0.0,
        "Solo NSF singer must output clean phase-coherent mono (L == R), got max |L-R|={max_lr:.5}"
    );

    for (idx, &(syl, midi)) in phrase.iter().enumerate() {
        let target_hz = 440.0 * 2.0_f32.powf((f32::from(midi) - 69.0) / 12.0);
        let t0 = (idx as f32) * dur + 0.11;
        let t1 = ((idx + 1) as f32) * dur - 0.08;
        let seg = &out.left[(t0 * SR_44K_F32) as usize..(t1 * SR_44K_F32) as usize];
        assert!(
            rms(seg) > 0.04,
            "mora '{syl}' (MIDI {midi}) must be audible"
        );
        let detected = detect_pitch_yin(
            seg,
            SR_44K_F32,
            (target_hz * 0.55).max(40.0),
            (target_hz * 1.65).min(1_200.0),
            DEFAULT_YIN_THRESHOLD,
        )
        .expect("NSF singer mora must be cleanly pitched");
        let cents = (CENTS_PER_OCTAVE * (detected / target_hz).log2()).abs();
        assert!(
            cents < 10.0,
            "NSF mora '{syl}' MIDI {midi} ({target_hz:.2} Hz) pitch err {cents:.2}c must be < 10c (got {detected:.2} Hz)"
        );
    }

    // Check Japanese vowel formant contrast on exact harmonics: `ki` (/i/) has much stronger
    // F2/F3 (2.2-4.2 kHz) relative to low-back F2 (700-1350 Hz) than `ho` (/o/).
    let harmonic_band_db = |seg: &[f32], f0: f32, lo: f32, hi: f32| -> f32 {
        let max_h = (hi / f0.max(1.0)).floor() as u32;
        let mut sum = 0.0_f64;
        for h in 1..=max_h {
            let fh = (h as f32) * f0;
            if fh >= lo {
                sum += 10.0_f64.powf(f64::from(dft_level_db(seg, fh, SR_44K_F32)) * 0.1);
            }
        }
        (10.0 * sum.max(1e-20).log10()) as f32
    };
    let ki_f0 = 440.0 * 2.0_f32.powf((53.0 - 69.0) / 12.0);
    let ho_f0 = 440.0 * 2.0_f32.powf((60.0 - 69.0) / 12.0);
    let ki_seg =
        &out.left[((dur + 0.12) * SR_44K_F32) as usize..((dur + 0.32) * SR_44K_F32) as usize];
    let ho_seg = &out.left
        [((2.0 * dur + 0.12) * SR_44K_F32) as usize..((2.0 * dur + 0.32) * SR_44K_F32) as usize];
    let ki_hi_rel = harmonic_band_db(ki_seg, ki_f0, 2_200.0, 4_200.0)
        - harmonic_band_db(ki_seg, ki_f0, 700.0, 1_350.0);
    let ho_hi_rel = harmonic_band_db(ho_seg, ho_f0, 2_200.0, 4_200.0)
        - harmonic_band_db(ho_seg, ho_f0, 700.0, 1_350.0);
    assert!(
        ki_hi_rel > ho_hi_rel + 6.0,
        "Japanese /i/ ('ki') must have >= +6 dB brighter F2/F3 balance than /o/ ('ho'): ki={ki_hi_rel:.1} dB vs ho={ho_hi_rel:.1} dB"
    );

    // Check geminate sokuon closure between `yap` (idx 5) and `pa` (idx 6).
    let yap_end = 6.0 * dur;
    let yap_vow = rms(&out.left
        [((5.0 * dur + 0.14) * SR_44K_F32) as usize..((5.0 * dur + 0.28) * SR_44K_F32) as usize]);
    let yap_gap = rms(&out.left
        [((yap_end - 0.018) * SR_44K_F32) as usize..((yap_end - 0.005) * SR_44K_F32) as usize]);
    let sokuon_db = 20.0 * (yap_gap / yap_vow.max(1e-6)).max(1e-6).log10();
    assert!(
        sokuon_db <= -14.0,
        "NSF geminate sokuon `yap-pa` must produce <= -14 dB closure dip, got {sokuon_db:.1} dB"
    );

    // 2. Full 1.2 st vibrato support + Rd velocity-dependent spectral brightness.
    let render_a4 = |vel: f32, vib: f32| {
        let n = [SungSyllableNote {
            text: String::from("ka"),
            midi_note: 69,
            start_sec: 0.0,
            duration_sec: 0.85,
            velocity: vel,
        }];
        synthesize_sung_phrase(
            &VoiceSynthConfig {
                voice: VoicePreset::Nova,
                model: VoiceSynthModel::FerrisLmRvq,
                vibrato_depth: vib,
                breathiness: 0.03,
                text: String::from("ka"),
                sample_rate: SR_44K_F32,
                base_midi: 60,
                ..VoiceSynthConfig::default()
            },
            &n,
            0.90,
            SR_44K_F32,
        )
        .left
    };
    let vib_out = render_a4(0.90, 1.2);
    let mut f0s = Vec::new();
    let mut pos = (0.32 * SR_44K_F32) as usize;
    let win = 882_usize;
    while pos + win <= (0.78 * SR_44K_F32) as usize {
        if let Some(f) = detect_pitch_yin(&vib_out[pos..pos + win], SR_44K_F32, 260.0, 680.0, 0.20)
        {
            f0s.push(f);
        }
        pos += 220;
    }
    assert!(f0s.len() >= 16, "expected >= 16 pitched vibrato windows");
    let p2p_st = SEMITONES_PER_OCTAVE
        * (f0s.iter().copied().fold(0.0_f32, f32::max)
            / f0s.iter().copied().fold(f32::MAX, f32::min))
        .log2();
    assert!(
        (1.7..=3.1).contains(&p2p_st),
        "NSF 1.2 st vibrato must reach full ~2.4 st peak-to-peak swing, got {p2p_st:.2} st"
    );

    let loud = render_a4(0.96, 0.0);
    let soft = render_a4(0.24, 0.0);
    let slice_range = (0.20 * SR_44K_F32) as usize..(0.55 * SR_44K_F32) as usize;
    let loud_tilt = band_energy_db(
        &loud[slice_range.clone()],
        2_200.0,
        4_200.0,
        220.0,
        SR_44K_F32,
    ) - dft_level_db(&loud[slice_range.clone()], 440.0, SR_44K_F32);
    let soft_tilt = band_energy_db(
        &soft[slice_range.clone()],
        2_200.0,
        4_200.0,
        220.0,
        SR_44K_F32,
    ) - dft_level_db(&soft[slice_range], 440.0, SR_44K_F32);
    assert!(
        loud_tilt > soft_tilt + 2.5,
        "Rd Fant-LF glottal source must brighten upper formants on forte vs piano notes: loud={loud_tilt:.1} dB vs soft={soft_tilt:.1} dB"
    );
}
