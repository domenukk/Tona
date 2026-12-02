//! M40.2 integration suite covering all 6 optimal-DAW closure deliverables:
//! 1. Post-fade 32-bit float audio/mixed clip consolidation + pattern-ident MIDI merge.
//! 2. Simultaneous dual-voice equal-power / custom-curve audio crossfades + mid-crossfade seek.
//! 3. Zero-alloc RT warped clip trigger, cepstral `#complex_pro` formants, & piecewise `WarpMarker`s.
//! 4. Universal `invert_phase` & `pre_fader` send parity (native/WAV/FLAC/MP3/stems/bounce/freeze).
//! 5. Full-song 32-bit float `Freeze Track` (repeated sections + FX tail), `Unfreeze`, & rollback.
//! 6. Baseline-safe multi-press undo, exact multi-edit OT (`op_id`), & RFC 6455 WS handshake.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    collections::BTreeMap,
    f64::consts::TAU,
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};

use audio_engine::{
    dsp::{microfft_wrapper::Fft2048, time_stretch::ElastiqueStretch},
    engine::input_capture::{WavEncodingFormat, encode_wav_bytes},
    graph::{AudioBufferPool, DataBatch, DataValue, GraphMessage, GraphNode as _, ProcessContext},
    io::WavReader,
    modules::{
        sampler::{SamplerNode, node::handlers::LoadSampleParams},
        warp::{
            FormantTextureWarpKernel, WarpKernel, complex_pv::ComplexPolyphonicPhaseVocoderKernel,
        },
    },
    safety::RealTimeGuard,
};
use tonalang::{
    collab::{
        CollabServerHandle, CollabSessionManager, SessionStorageBackend,
        span_ot_dag::{
            ClientRebaseOutcome, IncomingRemoteEdit, PendingLocalEdit,
            rebase_pending_local_edits_with_op_id,
        },
    },
    compile,
    evaluator::bounce::{
        BounceInPlaceParams, bounce_clip_in_place_with_samples,
        consolidate_audio_or_mixed_clips_with_samples, freeze_track_with_rendered_stem,
    },
    ffi_offline_render::{
        OfflineAudioRenderPayload, OfflineRenderDefaults, OfflineRenderRequest,
        decode_wav_bytes_to_sample_buffer, prepare_offline_runtime_window,
        render_offline_audio_window,
    },
    lens::{
        arrangement_and_fx::chain_mutations::track_ergonomics::{
            compute_track_freeze_duration, unfreeze_track_with_retired_path,
        },
        extract_document_lens,
        mix::{
            TrackMixMutation, set_track_phase_invert_in_source, set_track_send_pre_fader_in_source,
            update_mix_row,
        },
        workspace::consolidate_track_clips_in_source,
    },
    runtime::{AudioRuntime, SampleBuffer},
    types::constants::SEVERITY_ERROR,
    workspace::export_and_bundle::{
        AudioDitherMode, AudioExportFormat, AudioExportMasteringOptions, AudioNormalizationMode,
        encode_mastered_stereo_audio,
    },
};

const SR: u32 = 48_000;
const SPB: usize = 24_000; // 120 BPM @ 48 kHz

struct ThreadLocalTrackingAllocator;

thread_local! {
    static TRACK_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static DEALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to `std::alloc::System` while counting thread-local alloc/dealloc ops.
unsafe impl GlobalAlloc for ThreadLocalTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACK_ALLOCS.with(Cell::get) {
            ALLOC_COUNT.with(|c| c.set(c.get() + 1));
        }
        // SAFETY: Forwarded directly to `System::alloc`.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if TRACK_ALLOCS.with(Cell::get) {
            DEALLOC_COUNT.with(|c| c.set(c.get() + 1));
        }
        // SAFETY: Forwarded directly to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: ThreadLocalTrackingAllocator = ThreadLocalTrackingAllocator;

fn measure_thread_allocs<R>(f: impl FnOnce() -> R) -> (R, usize, usize) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TRACK_ALLOCS.with(|on| on.set(false));
        }
    }
    ALLOC_COUNT.with(|c| c.set(0));
    DEALLOC_COUNT.with(|c| c.set(0));
    TRACK_ALLOCS.with(|on| on.set(true));
    let (_g, out) = (Reset, f());
    TRACK_ALLOCS.with(|on| on.set(false));
    (
        out,
        ALLOC_COUNT.with(Cell::get),
        DEALLOC_COUNT.with(Cell::get),
    )
}

fn make_sine_buffer(freq_hz: f64, amp: f32, frames: usize, ramp_up: bool) -> SampleBuffer {
    let mut data = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let env = if ramp_up {
            0.1 + 0.9 * (i as f32 / frames.max(1) as f32)
        } else {
            1.0
        };
        let s = (TAU * freq_hz * (i as f64) / f64::from(SR)).sin() as f32 * amp * env;
        data.extend_from_slice(&[s, s]);
    }
    SampleBuffer {
        data,
        sample_rate: SR as f32,
        channels: 2,
        slices: Vec::new(),
    }
}

fn rms_slice(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / (samples.len() as f64)).sqrt()
}

fn goertzel_mag(samples: &[f32], target_hz: f64, sr: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let n = samples.len() as f64;
    let coeff = 2.0 * (TAU * target_hz / sr).cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for (idx, &x) in samples.iter().enumerate() {
        let hann = 0.5 - 0.5 * (TAU * (idx as f64) / (n - 1.0).max(1.0)).cos();
        let s0 = f64::from(x) * hann + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    ((s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0).sqrt() * 4.0) / n
}

fn wav_format_tag_and_bits(wav: &[u8]) -> (u16, u16, u16, u32) {
    assert!(wav.len() >= 44 && &wav[0..4] == b"RIFF" && &wav[8..12] == b"WAVE");
    let mut off = 12usize;
    while off + 8 <= wav.len() {
        let sz =
            u32::from_le_bytes([wav[off + 4], wav[off + 5], wav[off + 6], wav[off + 7]]) as usize;
        if &wav[off..off + 4] == b"fmt " && off + 24 <= wav.len() {
            let fmt = u16::from_le_bytes([wav[off + 8], wav[off + 9]]);
            let ch = u16::from_le_bytes([wav[off + 10], wav[off + 11]]);
            let sr =
                u32::from_le_bytes([wav[off + 12], wav[off + 13], wav[off + 14], wav[off + 15]]);
            let bits = u16::from_le_bytes([wav[off + 22], wav[off + 23]]);
            return (fmt, ch, bits, sr);
        }
        off += 8 + sz + (sz & 1);
    }
    panic!("Missing fmt chunk in WAV");
}

fn render_rt(
    src: &str,
    bank: &BTreeMap<String, SampleBuffer>,
    secs: f32,
) -> (AudioRuntime, Vec<f32>, Vec<f32>) {
    let compiled = compile(src);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "{:?}",
        compiled.diagnostics
    );
    let mut rt = AudioRuntime::new(SR as f32);
    rt.sample_bank
        .extend(bank.iter().map(|(k, v)| (k.clone(), v.clone())));
    rt.load_graph(compiled.graph.expect("graph"), false);
    let (l, r) = rt.render_offline(secs);
    (rt, l, r)
}

fn wav_pcm(bytes: &[u8]) -> Vec<f32> {
    WavReader::from_bytes(bytes).expect("wav").read_samples()
}

fn render_win<'a, I>(
    src: &str,
    bank: I,
    track: Option<&str>,
    b0: f64,
    b1: f64,
) -> OfflineAudioRenderPayload
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    let defs = OfflineRenderDefaults {
        sample_rate: SR as f32,
        bpm: 120.0,
    };
    let req = OfflineRenderRequest {
        track_id: track.map(String::from),
        bit_depth: Some(32),
        sample_rate: Some(SR),
        start_beat: Some(b0),
        end_beat: Some(b1),
        ..OfflineRenderRequest::default()
    };
    render_offline_audio_window(src, &extract_document_lens(src), bank, defs, req)
}

fn synthesize_formant_vowel(f0_hz: f64, frames: usize) -> Vec<f32> {
    let formants = [
        (730.0_f64, 90.0_f64, 1.0_f64),
        (1190.0, 110.0, 0.7),
        (2440.0, 160.0, 0.35),
    ];
    let max_harm = ((f64::from(SR) * 0.45) / f0_hz).floor() as usize;
    let harms: Vec<(f64, f64)> = (1..=max_harm)
        .map(|h| {
            let fh = (h as f64) * f0_hz;
            let env = formants
                .iter()
                .fold(0.02 / (h as f64).sqrt(), |acc, &(fc, bw, g)| {
                    acc + g / (1.0 + ((fh - fc) / (bw * 0.5)).powi(2)).sqrt()
                });
            (fh, env)
        })
        .collect();
    let mut out = vec![0.0_f32; frames];
    let mut peak = 1.0e-6_f32;
    for (n, slot) in out.iter_mut().enumerate() {
        let t = (n as f64) / f64::from(SR);
        let s = harms
            .iter()
            .map(|&(fh, a)| a * (TAU * fh * t).sin())
            .sum::<f64>() as f32;
        peak = peak.max(s.abs());
        *slot = s;
    }
    let scale = 0.65 / peak;
    for s in &mut out {
        *s *= scale;
    }
    out
}

/// Independent Welch-averaged direct-DFT auditory-band (Glasberg-Moore ERB) log-power envelope
/// across `350..3600 Hz`, computed purely in `f64` without calling any `audio_engine` routine.
fn measure_band_log_envelope(signal: &[f32]) -> Vec<f64> {
    const N: usize = 2048;
    const HOP: usize = 1024;
    const BANDS: usize = 24;
    let bin_hz = f64::from(SR) / (N as f64);
    let (k_lo, k_hi) = (8_usize, 175_usize);
    let n_frames = ((signal.len().saturating_sub(N)) / HOP + 1).max(1);
    let mut pow = vec![0.0_f64; k_hi - k_lo + 1];
    for fi in 0..n_frames {
        let off = fi * HOP;
        let win: Vec<f64> = (0..N)
            .map(|n| {
                f64::from(signal[off + n])
                    * (0.5 - 0.5 * (TAU * (n as f64) / ((N - 1) as f64)).cos())
            })
            .collect();
        for (slot, k) in pow.iter_mut().zip(k_lo..=k_hi) {
            let w = TAU * (k as f64) / (N as f64);
            let (re, im) = win.iter().enumerate().fold((0.0, 0.0), |(r, i), (n, &s)| {
                let (sn, cs) = (w * (n as f64)).sin_cos();
                (r + s * cs, i - s * sn)
            });
            *slot += (re * re + im * im) / (n_frames as f64);
        }
    }
    let mut env: Vec<f64> = (0..BANDS)
        .map(|b| {
            let fc = 350.0 * (3600.0_f64 / 350.0).powf((b as f64) / ((BANDS - 1) as f64));
            let sigma = (24.7 * (4.37 * fc * 0.001 + 1.0)).max(190.0);
            let (num, den) = pow.iter().enumerate().fold((0.0, 0.0), |(a, ws), (i, &p)| {
                let f = ((k_lo + i) as f64) * bin_hz;
                let wt = (-0.5 * ((f - fc) / sigma).powi(2)).exp();
                (a + wt * p, ws + wt)
            });
            0.5 * ((num / den.max(1.0e-12)).max(1.0e-12)).ln()
        })
        .collect();
    let mean = env.iter().sum::<f64>() / (env.len() as f64);
    for v in &mut env {
        *v -= mean;
    }
    env
}

fn pending_edit(op_id: &str, rev: u64, start: usize, end: usize, rep: &str) -> PendingLocalEdit {
    PendingLocalEdit {
        op_id: String::from(op_id),
        relative_path: String::from("main.tona"),
        base_revision: rev,
        start_byte: start,
        end_byte: end,
        replacement_text: String::from(rep),
    }
}

fn rebase_op(
    src: &str,
    rev: u64,
    author: &str,
    span: (usize, usize, usize),
    op_id: &str,
    pending: &[PendingLocalEdit],
) -> ClientRebaseOutcome {
    let incoming = IncomingRemoteEdit {
        remote_source: src,
        relative_path: "main.tona",
        remote_revision: rev,
        author_peer_id: author,
        local_peer_id: "peer_alice",
        start_byte: span.0,
        end_byte: span.1,
        replacement_len: span.2,
    };
    rebase_pending_local_edits_with_op_id(&incoming, op_id, 0, pending)
}

struct TestStudio {
    dir: tempfile::TempDir,
    handle: *mut tonalang::ffi::TonaNativeStudioInstance,
}

impl TestStudio {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tmp");
        let c = std::ffi::CString::new(dir.path().to_str().expect("utf8")).expect("cstr");
        // SAFETY: Valid NUL-terminated path; freed in `Drop`.
        let handle = unsafe { tonalang::ffi::tona_studio_create(48_000.0, c.as_ptr()) };
        assert!(!handle.is_null());
        Self { dir, handle }
    }
    fn exec_str(&self, payload: &str) -> String {
        let c = std::ffi::CString::new(payload).expect("cstr");
        // SAFETY: Live studio handle & NUL-terminated command string.
        let ptr =
            unsafe { tonalang::ffi::tona_studio_execute_command_json(self.handle, c.as_ptr()) };
        assert!(!ptr.is_null());
        // SAFETY: `ptr` is valid UTF-8 returned by `tona_studio_execute_command_json` and freed once.
        unsafe {
            let text = std::ffi::CStr::from_ptr(ptr)
                .to_str()
                .expect("utf8")
                .to_string();
            tonalang::ffi::tona_studio_free_string(ptr);
            text
        }
    }
    fn load(&self, code: &str) {
        let js = serde_json::to_string(code).expect("js");
        self.exec_str(&format!(
            "{{\"cmd\":\"load_script\",\"code\":{js},\"quantized\":false}}"
        ));
    }
    fn dispatch_ok(&self, event_json: &str) -> bool {
        let r = self.exec_str(&format!(
            "{{\"cmd\":\"dispatch_studio_event\",\"event\":{event_json}}}"
        ));
        !matches!(
            serde_json::from_str(&r).expect("resp"),
            tonalang::ffi::StudioBridgeResponse::Error { .. }
        )
    }
}

impl Drop for TestStudio {
    fn drop(&mut self) {
        // SAFETY: Destroys owned studio handle exactly once.
        unsafe { tonalang::ffi::tona_studio_destroy(self.handle) };
    }
}

#[test]
fn m40_2_1_post_fade_audio_mixed_and_pattern_consolidate_preserves_all_clips() {
    let mut bank = BTreeMap::from([
        (
            "samples/clip_a.wav".into(),
            make_sine_buffer(440.0, 0.6, 8 * SPB, false),
        ),
        (
            "samples/clip_b.wav".into(),
            make_sine_buffer(880.0, 0.6, 4 * SPB, true),
        ),
        (
            "samples/clip_c.wav".into(),
            make_sine_buffer(330.0, 0.4, 4 * SPB, false),
        ),
    ]);
    let g = |s: &[f32], hz: f64| goertzel_mag(s, hz, f64::from(SR));
    let src = r#"bpm: 120
kick = Drum(#kick)
vox = Audio()
#beat 1bar {
    kick [x _ x _]
}
song {
    kick 1 #beat dur: 6bars name: "kick_bed"
    vox 1 "samples/clip_a.wav" from: 1beat dur: 4beats gain: -6db fade_in: 1beat fade_out: 1beat name: "take_1"
    vox 2.3 "samples/clip_b.wav" dur: 4beats pitch: +5semitones reverse name: "take_2"
    vox 5 "samples/clip_c.wav" dur: 1bar name: "keep_later"
}
"#;
    let ids = ["take_1".into(), "take_2".into()];
    let res =
        consolidate_audio_or_mixed_clips_with_samples(src, "vox", &ids, None, None, SR, &bank)
            .expect("audio consolidate");
    assert_eq!(
        (res.wav_path.as_str(), res.left.len()),
        ("audio/consolidated/vox_0b_10b.wav", 10 * SPB)
    );
    assert!((res.start_beat - 0.0).abs() < 1e-6 && (res.duration_beats - 10.0).abs() < 1e-6);
    assert_eq!(wav_format_tag_and_bits(&res.wav_bytes), (3, 2, 32, SR));

    let (fi, body) = (
        rms_slice(&res.left[0..SPB / 4]),
        rms_slice(&res.left[SPB..3 * SPB]),
    );
    assert!(
        fi < body * 0.45
            && (0.13..=0.24).contains(&body)
            && g(&res.left[SPB..3 * SPB], 440.0) > 0.18
    );
    assert!(rms_slice(&res.left[(4 * SPB + SPB / 5)..(6 * SPB - SPB / 5)]) < 1.0e-3);
    let (be, bl) = (
        rms_slice(&res.left[(6 * SPB + SPB / 4)..8 * SPB]),
        rms_slice(&res.left[8 * SPB..(10 * SPB - SPB / 4)]),
    );
    assert!(
        be > bl * 1.4
            && g(
                &res.left[(6 * SPB + SPB / 4)..9 * SPB],
                880.0 * 2.0_f64.powf(5.0 / 12.0)
            ) > 0.08
    );

    let ns = &res.new_source;
    assert!(ns.contains("\"audio/consolidated/vox_0b_10b.wav\"") && ns.contains("dur: 10beats"));
    assert!(ns.contains("\"kick_bed\"") && ns.contains("\"samples/clip_c.wav\""));
    assert!(!ns.contains("take_1") && !ns.contains("take_2"));
    bank.insert(
        res.wav_path.clone(),
        decode_wav_bytes_to_sample_buffer(&res.wav_bytes).expect("w"),
    );
    let orig = render_win(src, &bank, Some("vox"), 0.0, 10.0);
    let rep = render_win(ns, &bank, Some("vox"), 0.0, 10.0);
    let (o1, o2) = (
        rms_slice(&orig.left[SPB..3 * SPB]),
        rms_slice(&orig.left[(6 * SPB + SPB / 4)..8 * SPB]),
    );
    let (r1, r2) = (
        rms_slice(&rep.left[SPB..3 * SPB]),
        rms_slice(&rep.left[(6 * SPB + SPB / 4)..8 * SPB]),
    );
    assert!(
        r1 > 0.10 && r2 > 0.10 && (r1 - o1).abs() < 0.002 && (r2 - o2).abs() < 0.002,
        "consolidated replay must match pre-consolidate stem level: r1={r1:.4} vs o1={o1:.4}, r2={r2:.4} vs o2={o2:.4}"
    );

    // 1B. Mixed MIDI + audio consolidation + 1C. Pattern-ident MIDI merge
    let msrc = r#"bpm: 120
lead = Sine()
#mel 1bar {
    lead [A4:1bar]
}
song {
    lead 1 #mel dur: 1bar name: "m"
    lead 2 "samples/clip_c.wav" dur: 1bar name: "a"
}
"#;
    let mix =
        consolidate_audio_or_mixed_clips_with_samples(msrc, "lead", &[], None, None, SR, &bank)
            .expect("mix");
    assert_eq!(mix.wav_path, "audio/consolidated/lead_0b_8b.wav");
    assert!(
        g(&mix.left[SPB / 2..3 * SPB], 440.0) > 0.15
            && g(&mix.left[4 * SPB + SPB / 2..7 * SPB], 330.0) > 0.15
    );

    let psrc = r#"bpm: 120
lead = Sine()
riff_a = [A4:1bar]
riff_b = [E5:1bar]
song {
    lead 1 riff_a dur: 1bar name: "p1"
    lead 2 riff_b dur: 1bar name: "p2"
}
"#;
    let plens = extract_document_lens(psrc);
    let merged =
        consolidate_track_clips_in_source(psrc, "lead", &[], None, None, &plens).expect("pat");
    assert!(
        compile(&merged)
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR)
    );
    let ppcm = render_win(&merged, std::iter::empty(), None, 0.0, 8.0);
    assert!(
        g(&ppcm.left[SPB / 2..3 * SPB], 440.0) > 0.12
            && g(&ppcm.left[4 * SPB + SPB / 2..7 * SPB], 659.255) > 0.12
    );
}

#[test]
fn m40_2_2_simultaneous_dual_voice_overlapping_audio_crossfades_and_mid_seek() {
    let bank = BTreeMap::from([
        (
            "xfade_a.wav".into(),
            make_sine_buffer(440.0, 0.45, 8 * SPB, false),
        ),
        (
            "xfade_b.wav".into(),
            make_sine_buffer(660.0, 0.45, 8 * SPB, false),
        ),
    ]);
    // Clip A [0, 6) overlaps Clip B [4, 10) -> 2-beat simultaneous equal-power crossfade [4, 6)
    let src = r#"bpm: 120
automix: off
vox = Audio()
song {
    vox 1 "xfade_a.wav" dur: 6beats name: "clip_a"
    vox 2.1 "xfade_b.wav" dur: 6beats name: "clip_b"
}
"#;
    let (mut rt, left, _) = render_rt(src, &bank, 5.0);
    let (solo_a, solo_b) = (
        rms_slice(&left[SPB..3 * SPB]),
        rms_slice(&left[7 * SPB..9 * SPB]),
    );
    assert!((solo_a - solo_b).abs() < 0.015 && solo_a > 0.20);

    for chunk in left[4 * SPB..6 * SPB].as_chunks::<2_400>().0 {
        let db = 20.0 * (rms_slice(chunk) / solo_a).log10();
        assert!(
            db.abs() < 1.0,
            "expected constant equal-power RMS, got {db:+.2} dB"
        );
    }
    let jump = left[(4 * SPB - 256)..(6 * SPB + 256)]
        .windows(2)
        .fold(0.0_f32, |m, p| m.max((p[1] - p[0]).abs()));
    assert!(jump < 0.12, "crossfade click jump={jump}");

    let mid = &left[(4 * SPB + 3 * SPB / 4)..(5 * SPB + SPB / 4)];
    let g = |s: &[f32], hz: f64| goertzel_mag(s, hz, f64::from(SR));
    let ref440 = g(&left[SPB..2 * SPB], 440.0);
    let (ra, rb) = (g(mid, 440.0) / ref440, g(mid, 660.0) / ref440);
    assert!(
        (0.58..=0.82).contains(&ra) && (0.58..=0.82).contains(&rb),
        "ra={ra:.3} rb={rb:.3}"
    );

    // Mid-crossfade seek to beat 5.0 resumes BOTH voices at constant RMS, then finishes A at 6.0
    prepare_offline_runtime_window(&mut rt, 5.0, 2.0);
    rt.is_running = true;
    let seek_l: Vec<f32> = (0..(2 * SPB / 256))
        .flat_map(|_| rt.process_block(256).0)
        .collect();
    let (sm, sa) = (&seek_l[256..SPB / 2], &seek_l[SPB + SPB / 4..2 * SPB - 256]);
    assert!(
        (rms_slice(sm) / solo_a - 1.0).abs() < 0.15 && g(sm, 440.0) > 0.12 && g(sm, 660.0) > 0.12
    );
    assert!(g(sa, 440.0) < 0.02 && g(sa, 660.0) > 0.25);

    for (tag, range) in [
        ("#lin", 0.90..=1.08),
        ("#smooth", 0.90..=1.08),
        ("#exp", 0.42..=0.58),
    ] {
        let cs = format!(
            r#"bpm: 120
automix: off
vox = Audio()
song {{
    vox 1 "xfade_a.wav" dur: 6beats crossfade: {tag}
    vox 2.1 "xfade_a.wav" from: 4beats dur: 6beats crossfade: {tag}
}}
"#
        );
        let (_, cl, _) = render_rt(&cs, &bank, 4.0);
        let r = rms_slice(&cl[(5 * SPB - 1200)..(5 * SPB + 1200)]) / solo_a;
        assert!(range.contains(&r), "{tag} ratio={r:.3}");
    }
    let touch = r#"bpm: 120
automix: off
vox = Audio()
song {
    vox 1 "xfade_a.wav" dur: 1bar
    vox 2 "xfade_a.wav" from: 4beats dur: 1bar
}
"#;
    let (_, tl, _) = render_rt(touch, &bank, 3.0);
    assert!(rms_slice(&tl[(4 * SPB - 1200)..(4 * SPB + 1200)]) > solo_a * 0.85);
}

mod part2;
