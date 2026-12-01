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
    let src = "bpm: 120\nkick = Drum(#kick)\nvox = Audio()\n#beat 1bar {\n    kick [x _ x _]\n}\nsong {\n    kick 1 #beat dur: 6bars name: \"kick_bed\"\n    vox 1 \"samples/clip_a.wav\" from: 1beat dur: 4beats gain: -6db fade_in: 1beat fade_out: 1beat name: \"take_1\"\n    vox 2.3 \"samples/clip_b.wav\" dur: 4beats pitch: +5semitones reverse name: \"take_2\"\n    vox 5 \"samples/clip_c.wav\" dur: 1bar name: \"keep_later\"\n}\n";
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
    let msrc = "bpm: 120\nlead = Sine()\n#mel 1bar {\n    lead [A4:1bar]\n}\nsong {\n    lead 1 #mel dur: 1bar name: \"m\"\n    lead 2 \"samples/clip_c.wav\" dur: 1bar name: \"a\"\n}\n";
    let mix =
        consolidate_audio_or_mixed_clips_with_samples(msrc, "lead", &[], None, None, SR, &bank)
            .expect("mix");
    assert_eq!(mix.wav_path, "audio/consolidated/lead_0b_8b.wav");
    assert!(
        g(&mix.left[SPB / 2..3 * SPB], 440.0) > 0.15
            && g(&mix.left[4 * SPB + SPB / 2..7 * SPB], 330.0) > 0.15
    );

    let psrc = "bpm: 120\nlead = Sine()\nriff_a = [A4:1bar]\nriff_b = [E5:1bar]\nsong {\n    lead 1 riff_a dur: 1bar name: \"p1\"\n    lead 2 riff_b dur: 1bar name: \"p2\"\n}\n";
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
    let src = "bpm: 120\nautomix: off\nvox = Audio()\nsong {\n    vox 1 \"xfade_a.wav\" dur: 6beats name: \"clip_a\"\n    vox 2.1 \"xfade_b.wav\" dur: 6beats name: \"clip_b\"\n}\n";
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
            "bpm: 120\nautomix: off\nvox = Audio()\nsong {{\n    vox 1 \"xfade_a.wav\" dur: 6beats crossfade: {tag}\n    vox 2.1 \"xfade_a.wav\" from: 4beats dur: 6beats crossfade: {tag}\n}}\n"
        );
        let (_, cl, _) = render_rt(&cs, &bank, 4.0);
        let r = rms_slice(&cl[(5 * SPB - 1200)..(5 * SPB + 1200)]) / solo_a;
        assert!(range.contains(&r), "{tag} ratio={r:.3}");
    }
    let touch = "bpm: 120\nautomix: off\nvox = Audio()\nsong {\n    vox 1 \"xfade_a.wav\" dur: 1bar\n    vox 2 \"xfade_a.wav\" from: 4beats dur: 1bar\n}\n";
    let (_, tl, _) = render_rt(touch, &bank, 3.0);
    assert!(rms_slice(&tl[(4 * SPB - 1200)..(4 * SPB + 1200)]) > solo_a * 0.85);
}

#[test]
fn m40_2_3_zero_alloc_rt_warp_cepstral_complex_pro_and_piecewise_warp_markers() {
    // 3A. Zero heap allocs & zero deallocs in RT `SamplerNode::process_buffer` for `#beats`/`#complex`/`#complex_pro`
    let vowel = synthesize_formant_vowel(150.0, SR as usize);
    let vowel_buf = SampleBuffer {
        data: vowel.clone(),
        sample_rate: SR as f32,
        channels: 1,
        slices: Vec::new(),
    };
    for (warp_tag, stretch_param) in [
        ("#beats", 0.67_f32),
        ("#complex", 0.90),
        ("#complex_pro", 1.0),
    ] {
        let src = format!(
            "bpm: 120\nvox = Audio(warp: {warp_tag})\nsong {{\n    vox 1 \"vowel.wav\" dur: 2beats bpm: 96 pitch: +5semitones warp: {warp_tag}\n}}\n"
        );
        let mut rt = AudioRuntime::new(SR as f32);
        rt.sample_bank
            .insert(String::from("vowel.wav"), vowel_buf.clone());
        rt.load_graph(compile(&src).graph.expect("warped graph"), false);
        let dense = rt.context.state.node_id_to_dense[&rt.name_to_node_id["vox"]];
        let rt_sampler = rt.context.state.nodes[dense]
            .as_ref()
            .and_then(|n| n.as_any().downcast_ref::<SamplerNode>())
            .expect("SamplerNode");
        assert!(rt_sampler.voices.iter().all(|v| !v.vocoders.is_empty()));
        assert!(rt_sampler.scratch.vocoder_in.len() >= 1024 * 32);

        let mut sampler = SamplerNode::new(8);
        sampler.handle_load_sample(LoadSampleParams {
            note: 60,
            data: std::sync::Arc::new(vowel.clone()),
            sample_rate: Some(SR as f32),
            channels: Some(1),
            note_range: Some((0, 127)),
            velocity_range: None,
            base_bpm: Some(96.0),
            layer: 0,
        });
        let mut pool = AudioBufferPool::new();
        let warm = pool.get_audio_buffer_zeroed(256, 2);
        pool.return_audio_buffer(warm);
        let mut batch = DataBatch::with_capacity_and_pool(8, &mut pool);
        let ctx = ProcessContext::new(SR as f32, 2, 10_000);

        let (peak, allocs, deallocs) = measure_thread_allocs(|| {
            let _rt = RealTimeGuard::new();
            sampler.set_parameter("time_stretch", DataValue::Control(stretch_param));
            sampler.set_parameter("speed", DataValue::Control(1.25));
            sampler.set_parameter("pitch_offset", DataValue::Control(5.0));
            sampler.handle_message(GraphMessage::TriggerNote {
                note: 60,
                velocity: 0.9,
            });
            let mut max_abs = 0.0_f32;
            for _ in 0..32 {
                batch.clear(&mut pool);
                let mut out_b =
                    sampler.process_buffer(core::mem::take(&mut batch), 256, &mut pool, &ctx);
                if let Some(DataValue::Audio(buf)) = out_b.pop() {
                    for &s in buf.as_raw() {
                        assert!(s.is_finite());
                        max_abs = max_abs.max(s.abs());
                    }
                    pool.return_audio_buffer(buf);
                }
                batch = out_b;
            }
            max_abs
        });
        assert_eq!(
            (allocs, deallocs),
            (0, 0),
            "{warp_tag} RT allocs={allocs}, deallocs={deallocs}"
        );
        assert!(
            peak > 0.02,
            "{warp_tag} must render audible output, got {peak}"
        );
    }

    // 3B. True liftered cepstral `#complex_pro` preserves vocal formants in both ElastiqueStretch & WarpKernel
    let pitch_ratio = 2.0_f32.powf(7.0 / 12.0);
    let (mut raw_pv, mut pro_pv) = (
        ElastiqueStretch::<Fft2048>::new(512),
        ElastiqueStretch::<Fft2048>::new(512),
    );
    let (mut out_raw, mut out_pro) = (vec![0.0_f32; vowel.len()], vec![0.0_f32; vowel.len()]);
    raw_pv.process_block(&vowel, &mut out_raw, 1.0, pitch_ratio, false);
    pro_pv.process_block(&vowel, &mut out_pro, 1.0, pitch_ratio, true);

    let win = 8192..24576;
    let orig_env = measure_band_log_envelope(&vowel[win.clone()]);
    let rmse = |a: &[f64], b: &[f64]| -> f64 {
        (a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f64>() / (a.len() as f64)).sqrt()
    };
    let raw_err = rmse(&orig_env, &measure_band_log_envelope(&out_raw[win.clone()]));
    let pro_err = rmse(&orig_env, &measure_band_log_envelope(&out_pro[win.clone()]));
    assert!(
        pro_err < raw_err * 0.65,
        "ElastiqueStretch cepstral err={pro_err:.3} vs raw={raw_err:.3}"
    );

    let (mut w_raw, mut w_pro) = (
        ComplexPolyphonicPhaseVocoderKernel::new(),
        FormantTextureWarpKernel::new(),
    );
    let (mut wr_out, mut wp_out) = (vec![0.0_f32; vowel.len()], vec![0.0_f32; vowel.len()]);
    let ((), wa, wd) = measure_thread_allocs(|| {
        w_raw.process_block(
            &vowel,
            &mut wr_out,
            (1.0, 1.0),
            (pitch_ratio, pitch_ratio),
            false,
        );
        w_pro.process_block(
            &vowel,
            &mut wp_out,
            (1.0, 1.0),
            (pitch_ratio, pitch_ratio),
            true,
        );
    });
    assert_eq!((wa, wd), (0, 0));
    let wr_err = rmse(&orig_env, &measure_band_log_envelope(&wr_out[win.clone()]));
    let wp_err = rmse(&orig_env, &measure_band_log_envelope(&wp_out[win]));
    assert!(
        wp_err < wr_err * 0.70,
        "FormantTextureWarpKernel cepstral err={wp_err:.3} vs raw={wr_err:.3}"
    );

    // 3C. Piecewise `WarpMarker` mapping (`source_beat -> target_beat`) across playback & mid-clip seek
    let mut transients = vec![0.0_f32; 4 * SPB];
    for &(sb, freq) in &[(0.5_f64, 1000.0_f64), (2.0, 1500.0), (3.0, 2000.0)] {
        let start = (sb * SPB as f64) as usize;
        for i in 0..720 {
            let w = (0.5 - 0.5 * (TAU * (i as f64) / 719.0).cos()) as f32;
            transients[start + i] =
                (TAU * freq * (i as f64) / f64::from(SR)).sin() as f32 * w * 0.9;
        }
    }
    let wm_src = "bpm: 120\ndrm = Audio(warp: #beats)\nsong {\n    drm 1 \"trans.wav\" dur: 1bar warp: #beats warp_markers: \"0->0, 0.5->1.25, 2.0->2.0, 3.0->3.5, 4.0->4.0\"\n}\n";
    let wm_c = compile(wm_src);
    assert!(
        wm_c.diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "{:?}",
        wm_c.diagnostics
    );
    let mut wrt = AudioRuntime::new(SR as f32);
    wrt.sample_bank.insert(
        String::from("trans.wav"),
        SampleBuffer {
            data: transients,
            sample_rate: SR as f32,
            channels: 1,
            slices: Vec::new(),
        },
    );
    wrt.load_graph(wm_c.graph.expect("wm graph"), false);
    let (wl, _) = wrt.render_offline(2.0);
    let peak_in = |s: &[f32], b0: f64, b1: f64| -> (f64, f32) {
        let i0 = (b0 * SPB as f64) as usize;
        let i1 = ((b1 * SPB as f64) as usize).min(s.len());
        let (bi, bv) = s[i0..i1]
            .iter()
            .enumerate()
            .fold((i0, 0.0_f32), |(mi, mv), (k, &v)| {
                if v.abs() > mv {
                    (i0 + k, v.abs())
                } else {
                    (mi, mv)
                }
            });
        (bi as f64 / SPB as f64, bv)
    };
    let (_, old_p) = peak_in(&wl, 0.4, 0.7);
    let (h1_b, h1_p) = peak_in(&wl, 1.0, 1.6);
    let (h2_b, h2_p) = peak_in(&wl, 1.8, 2.3);
    let (h3_b, h3_p) = peak_in(&wl, 3.2, 3.8);
    assert!(old_p < 0.05 && h1_p > 0.25 && (h1_b - 1.25).abs() < 0.08);
    assert!(h2_p > 0.25 && (h2_b - 2.0).abs() < 0.08);
    assert!(h3_p > 0.25 && (h3_b - 3.5).abs() < 0.08);

    prepare_offline_runtime_window(&mut wrt, 3.25, 0.5);
    wrt.is_running = true;
    let mut seek_wm = Vec::with_capacity(SPB / 2);
    while seek_wm.len() < SPB / 2 {
        seek_wm.extend_from_slice(&wrt.process_block(128).0);
    }
    let (rel_b, seek_p) = peak_in(&seek_wm, 0.0, 0.5);
    assert!(
        seek_p > 0.25 && (rel_b - 0.25).abs() < 0.08,
        "got +{rel_b:.3}b peak={seek_p:.3}"
    );
}

#[test]
fn m40_2_4_universal_invert_phase_and_prefader_sends_parity() {
    let base = "bpm: 120\nlead = Saw(cutoff: 1800hz)\n#part 1bar {\n    lead [C4 E4 G4 B4]\n}\nmix {\n    lead: -6db\n}\n";
    let inv = set_track_phase_invert_in_source(base, "lead", true).expect("invert_phase");
    let empty = BTreeMap::<String, SampleBuffer>::new();
    let assert_neg = |a: &[f32], b: &[f32], tol: f32, tag: &str| {
        let n = a.len().min(b.len());
        assert!(
            n > 4096 && a.iter().fold(0.0_f32, |m, s| m.max(s.abs())) > 0.05,
            "{tag}"
        );
        let diff = a[..n]
            .iter()
            .zip(&b[..n])
            .fold(0.0_f32, |m, (x, y)| m.max((x + y).abs()));
        assert!(diff < tol, "{tag}: |a+b|={diff} >= {tol}");
    };

    // 1. Native `AudioRuntime::load_graph` + 2. WAV + 3. Stem + 4. FLAC + 5. MP3 + 6. Bounce + 7. Freeze
    let ((_, nl, nr), (_, il, ir)) = (render_rt(base, &empty, 1.0), render_rt(&inv, &empty, 1.0));
    assert_neg(&nl, &il, 1.0e-5, "native L");
    assert_neg(&nr, &ir, 1.0e-5, "native R");
    for track in [None, Some("lead")] {
        let (pn, pi) = (
            render_win(base, &empty, track, 0.0, 2.0),
            render_win(&inv, &empty, track, 0.0, 2.0),
        );
        assert_neg(&pn.left, &pi.left, 1.0e-5, track.unwrap_or("master WAV"));
        if track.is_none() {
            for (format, name) in [
                (AudioExportFormat::Wav, "WAV24"),
                (AudioExportFormat::Flac, "FLAC"),
            ] {
                let dither = AudioDitherMode::Off;
                let normalize = AudioNormalizationMode::Off;
                let opts = AudioExportMasteringOptions {
                    format,
                    sample_rate: SR,
                    bit_depth: 24,
                    dither,
                    normalize,
                };
                let (bn, (mn, _)) =
                    encode_mastered_stereo_audio(&pn.left, &pn.right, opts).expect("n");
                let (bi, (mi, _)) =
                    encode_mastered_stereo_audio(&pi.left, &pi.right, opts).expect("i");
                assert!(!bn.is_empty() && !bi.is_empty() && bn != bi);
                assert_neg(&mn, &mi, 1.0e-5, name);
            }
        }
    }
    let bp = BounceInPlaceParams {
        track_id: "lead".into(),
        duration_beats: 2.0,
        sample_rate: SR,
        bpm: 120.0,
        meter_bpb: 4.0,
        ..BounceInPlaceParams::default()
    };
    let bn = wav_pcm(
        &bounce_clip_in_place_with_samples(base, &bp, &empty)
            .expect("bn")
            .wav_bytes,
    );
    let bi = wav_pcm(
        &bounce_clip_in_place_with_samples(&inv, &bp, &empty)
            .expect("bi")
            .wav_bytes,
    );
    assert_neg(&bn, &bi, 1.0e-4, "bounce_in_place");
    let frz_n = freeze_track_with_rendered_stem(base, "lead", None, SR, &empty).expect("fn");
    let frz_i = freeze_track_with_rendered_stem(&inv, "lead", None, SR, &empty).expect("fi");
    let mk_fb = |p: String, b: &[u8]| {
        BTreeMap::from([(p, decode_wav_bytes_to_sample_buffer(b).expect("d"))])
    };
    let (_, fn_rep_l, fn_rep_r) = render_rt(
        &frz_n.new_source,
        &mk_fb(frz_n.wav_path, &frz_n.wav_bytes),
        1.0,
    );
    let (_, fi_rep_l, fi_rep_r) = render_rt(
        &frz_i.new_source,
        &mk_fb(frz_i.wav_path, &frz_i.wav_bytes),
        1.0,
    );
    assert_neg(&fn_rep_l, &fi_rep_l, 1.0e-5, "Frozen replay L polarity");
    assert_neg(&fn_rep_r, &fi_rep_r, 1.0e-5, "Frozen replay R polarity");
    let frz_db = (20.0 * (rms_slice(&fi_rep_l[512..]) / rms_slice(&nl[512..])).log10()).abs();
    let sum_v: Vec<f32> = nl[512..]
        .iter()
        .zip(&fi_rep_l[512..])
        .map(|(x, y)| x + y)
        .collect();
    assert!(frz_db < 0.05 && rms_slice(&sum_v) < rms_slice(&nl[512..]) * 0.05);

    // 8. Pre-fader send at FULL level for fader = -60 dB and -inf dB (native, offline, & bus stem)
    let sb = "bpm: 120\nsend_1 = Amplifier(gain: 1.0)\nlead = Sine()\n#p 1bar {\n    lead [A4:1bar]\n}\nmix {\n    lead: 0db\n    send_1: 0db\n}\n";
    for fader_db in [-60.0_f64, f64::NEG_INFINITY] {
        let m = TrackMixMutation {
            volume_db: Some(fader_db),
            sends: vec![("send_1".into(), 0.0)],
            ..TrackMixMutation::default()
        };
        let post = update_mix_row(sb, "lead", &m).expect("mix");
        let pre = set_track_send_pre_fader_in_source(&post, "lead", "send_1", true).expect("pre");
        let (po_rms, pr_rms) = (
            rms_slice(&render_rt(&post, &empty, 1.0).1),
            rms_slice(&render_rt(&pre, &empty, 1.0).1),
        );
        assert!(
            pr_rms > 0.10 && pr_rms > po_rms * 100.0,
            "{fader_db}: pre={pr_rms} post={po_rms}"
        );
        assert!(rms_slice(&render_win(&pre, &empty, Some("send_1"), 0.0, 2.0).left) > 0.10);
    }
}

#[test]
fn m40_2_5_full_song_32bit_float_freeze_unfreeze_tail_and_error_rollback() {
    // 8x #verse (4 bars) = 32 bars (128 beats) + 2 bars reverb tail (8 beats) = 34 bars (136 beats)
    let song = "bpm: 120\nlead = Saw(cutoff: 1800hz).reverb(decay: 0.88, mix: 0.45)\nbass = Sine()\n#verse 4bars {\n    lead [C4 _ E4 _ G4 _ B4 _ C5 _ G4 _ E4 _ C4 _]\n    bass [C2:4bars]\n}\nsong {\n    #verse x8\n}\n";
    let dur = compute_track_freeze_duration(song, "lead");
    assert!((dur.arrangement_beats - 128.0).abs() < 1e-6 && (dur.tail_beats - 8.0).abs() < 1e-6);
    assert!((dur.total_beats - 136.0).abs() < 1e-6 && (dur.total_bars - 34.0).abs() < 1e-6);

    let empty: [(&String, &SampleBuffer); 0] = [];
    let frozen = freeze_track_with_rendered_stem(song, "lead", None, SR, empty).expect("freeze");
    assert_eq!(frozen.wav_path, "audio/freeze/lead.wav");
    assert!(frozen.new_source.contains("dur: 34bars"));
    assert_eq!(wav_format_tag_and_bits(&frozen.wav_bytes), (3, 2, 32, SR));
    let dec = decode_wav_bytes_to_sample_buffer(&frozen.wav_bytes).expect("decode");
    assert_eq!(dec.data.len() / 2, 136 * SPB);
    assert!(rms_slice(&dec.data[0..4 * SPB * 2]) > 0.03);
    assert!(rms_slice(&dec.data[124 * SPB * 2..128 * SPB * 2]) > 0.03);
    assert!(rms_slice(&dec.data[128 * SPB * 2..130 * SPB * 2]) > 1.0e-3);

    let unfrz = unfreeze_track_with_retired_path(&frozen.new_source, "lead").expect("unfreeze");
    assert_eq!(
        unfrz.retired_wav_path.as_deref(),
        Some("audio/freeze/lead.wav")
    );
    assert_eq!(unfrz.edit.new_source, song);

    // Error rollback on missing sample leaves caller untouched
    let broken = "bpm: 120\nvox = Sample(\"missing_404.wav\")\n#a 1bar {\n    vox [C4]\n}\n";
    let err =
        freeze_track_with_rendered_stem(broken, "vox", None, SR, empty).expect_err("must fail");
    assert!(err.contains("Cannot freeze track"), "{err}");

    let st = TestStudio::new();
    st.load("bpm: 120\nlead = Saw(cutoff: 1500hz).delay(time: 0.25, feedback: 0.4, mix: 0.35)\n#v 2bars {\n    lead [C4 E4 G4 B4]\n}\nsong {\n    #v x2\n}\n");
    assert!(st.dispatch_ok(r#"{"event_kind":"freeze_track","track_id":"lead"}"#));
    let dwav = st.dir.path().join("audio/freeze/lead.wav");
    assert_eq!(
        wav_format_tag_and_bits(&std::fs::read(&dwav).expect("w")),
        (3, 2, 32, SR)
    );
    assert!(!st.dispatch_ok(r#"{"event_kind":"freeze_track","track_id":"ghost"}"#));
    assert!(st.dispatch_ok(r#"{"event_kind":"unfreeze_track","track_id":"lead"}"#));
    assert!(
        !dwav.exists(),
        "UnfreezeTrack must purge retired frozen WAV"
    );

    let cst = TestStudio::new();
    std::fs::create_dir_all(cst.dir.path().join("samples")).expect("mkdir");
    let wav32 = |v: f32| encode_wav_bytes(&vec![v; 2 * SPB], 2, SR, WavEncodingFormat::Float32).0;
    std::fs::write(cst.dir.path().join("samples/ca.wav"), wav32(0.4)).expect("ca");
    std::fs::write(cst.dir.path().join("samples/cb.wav"), wav32(0.25)).expect("cb");
    cst.load("bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"samples/ca.wav\" dur: 1beat name: \"a\"\n    vox 1.3 \"samples/cb.wav\" dur: 1beat name: \"b\"\n}\n");
    assert!(cst.dispatch_ok(r#"{"event_kind":"consolidate_selection","track_id":"vox"}"#));
    let cwav = cst.dir.path().join("audio/consolidated/vox_0b_3b.wav");
    assert_eq!(
        wav_format_tag_and_bits(&std::fs::read(&cwav).expect("w")),
        (3, 2, 32, SR)
    );
}

#[test]
fn m40_2_6_baseline_safe_undo_multi_edit_ot_op_id_and_clean_ws_handshake() {
    let st = TestStudio::new();
    let jexec =
        |cmd: &str| serde_json::from_str::<serde_json::Value>(&st.exec_str(cmd)).expect("js");
    let n_inst = |v: &serde_json::Value| {
        extract_document_lens(
            v["code"]
                .as_str()
                .or_else(|| v["studio_state"]["code_text"].as_str())
                .expect("code"),
        )
        .instruments
        .len()
    };
    let ev = |k: &str| jexec(&format!(r#"{{"cmd":"dispatch_studio_event","event":{k}}}"#));
    assert_eq!(n_inst(&jexec(r#"{"cmd":"get_studio_state"}"#)), 6);
    assert_eq!(n_inst(&ev(r#"{"event_kind":"jj_undo"}"#)), 6);
    assert_eq!(
        n_inst(&ev(r#"{"event_kind":"duplicate_track","track_id":"lead"}"#)),
        7
    );
    for press in 1..=3 {
        let u = ev(r#"{"event_kind":"jj_undo"}"#);
        assert_eq!(n_inst(&u), 6, "undo #{press} must hold 6-track baseline");
    }
    assert_eq!(n_inst(&ev(r#"{"event_kind":"redo"}"#)), 7);
    assert_eq!(n_inst(&ev(r#"{"event_kind":"jj_undo"}"#)), 6);
    assert_eq!(
        n_inst(&ev(r#"{"event_kind":"jj_restore_op","op_id":0}"#)),
        6
    );

    // 6B. Exact 3-edit & 5-edit sequential Diamond-OT convergence + strict `op_id` verification
    let base = "bpm: 120\nlead = Saw()\nbass = Sine()\npad = Tri()\n";
    let mut local_doc = String::from(base);
    let sp = local_doc.find("Saw").expect("s");
    local_doc.replace_range(sp..sp + 3, "PolySynth");
    let bp = local_doc.find("120").expect("b");
    local_doc.replace_range(bp..bp + 3, "128.5");
    let ip = local_doc.find("Sine").expect("i");
    local_doc.replace_range(ip..ip + 4, "FmSynth");
    let p3 = vec![
        pending_edit("op_2_saw", 1, sp, sp + 3, "PolySynth"),
        pending_edit("op_1_bpm", 1, bp, bp + 3, "128.5"),
        pending_edit("op_3_sine", 1, ip, ip + 4, "FmSynth"),
    ];
    let hdr = "// session header\n";
    let r2 = format!("{hdr}{base}");
    let exp = "// session header\nbpm: 128.5\nlead = PolySynth()\nbass = FmSynth()\npad = Tri()\n";
    let o2 = rebase_op(&r2, 2, "peer_bob", (0, 0, hdr.len()), "bob_1", &p3);
    assert!(
        o2.acked_op_ids.is_empty()
            && o2.rebased_pending_edits.len() == 3
            && o2.composed_source == exp
    );

    // Same-peer edit with foreign `op_id` MUST NOT retire any queued local edit
    let mut cur_src = format!("{r2}// tab2\n");
    let exp_tab = format!("{exp}// tab2\n");
    let o3 = rebase_op(
        &cur_src,
        3,
        "peer_alice",
        (r2.len(), r2.len(), 8),
        "other_tab",
        &o2.rebased_pending_edits,
    );
    assert!(
        o3.acked_op_ids.is_empty()
            && o3.rebased_pending_edits.len() == 3
            && o3.composed_source == exp_tab
    );

    // Out-of-order echo of `op_1_bpm` (idx 1), then `op_2_saw`, then `op_3_sine` -> exact convergence!
    let mut rem = o3.rebased_pending_edits;
    for (rev, op_id, old, rep) in [
        (4_u64, "op_1_bpm", "120", "128.5"),
        (5, "op_2_saw", "Saw", "PolySynth"),
        (6, "op_3_sine", "Sine", "FmSynth"),
    ] {
        let pos = cur_src.find(old).expect("token on server");
        cur_src.replace_range(pos..pos + old.len(), rep);
        let out = rebase_op(
            &cur_src,
            rev,
            "peer_alice",
            (pos, pos + old.len(), rep.len()),
            op_id,
            &rem,
        );
        assert_eq!(out.acked_op_ids, vec![String::from(op_id)]);
        assert_eq!(out.composed_source, exp_tab);
        rem = out.rebased_pending_edits;
    }
    assert_eq!(rem, Vec::<PendingLocalEdit>::new());

    // 5 rapid sequential chained edits directly rebased via Diamond OT (zero pre-normalization!)
    let mut seq = String::from("a=1\nb=2\nc=3\nd=4\ne=5\n");
    let mut chained = Vec::new();
    for (i, (old, rep)) in [
        ("1", "100"),
        ("2", "2000"),
        ("3", "30"),
        ("4", "40000"),
        ("5", "5"),
    ]
    .into_iter()
    .enumerate()
    {
        let p = seq.find(&format!("={old}\n")).expect("pos") + 1;
        chained.push(pending_edit(&format!("seq_{i}"), 1, p, p + old.len(), rep));
        seq.replace_range(p..p + old.len(), rep);
    }
    let o_seq = rebase_op(
        "// top\na=1\nb=2\nc=3\nd=4\ne=5\n",
        2,
        "peer_bob",
        (0, 0, 7),
        "b5",
        &chained,
    );
    assert_eq!(o_seq.composed_source, format!("// top\n{seq}"));

    // 6C. RFC 6455 clean WebSocket handshake on `/ws/session/<id>` (`submit_edit` + <=125B CloseFrame)
    let ws_tmp = tempfile::tempdir().expect("ws tmp");
    let manager =
        CollabSessionManager::new(SessionStorageBackend::new(ws_tmp.path(), None).expect("db"));
    manager
        .create_or_get_session(Some("m40share0001"), Some("M40 Share"), None)
        .expect("session");
    let server = CollabServerHandle::try_spawn("127.0.0.1:0", manager.clone()).expect("ws server");
    let addr = server.local_addr();
    let mut sock = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).expect("tcp");
    sock.set_read_timeout(Some(Duration::from_secs(3)))
        .expect("timeout");
    sock.write_all(
        format!(
            "GET /ws/session/m40share0001 HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .as_bytes(),
    )
    .expect("upgrade");

    let (mut raw, mut buf) = (Vec::new(), [0_u8; 4096]);
    let hdr_end = loop {
        let n = sock.read(&mut buf).expect("read");
        assert!(n > 0);
        raw.extend_from_slice(&buf[..n]);
        if let Some(p) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    assert!(
        std::str::from_utf8(&raw[..hdr_end])
            .expect("utf8")
            .starts_with("HTTP/1.1 101")
    );

    let read_frame = |s: &mut TcpStream, stash: &mut Vec<u8>| -> (u8, u8, Vec<u8>) {
        let ensure = |st: &mut TcpStream, b: &mut Vec<u8>, need: usize| {
            let mut tb = [0_u8; 4096];
            while b.len() < need {
                let n = st.read(&mut tb).expect("ws read");
                assert!(n > 0);
                b.extend_from_slice(&tb[..n]);
            }
        };
        ensure(s, stash, 2);
        let (b0, b1) = (stash[0], stash[1]);
        assert!(
            b0 & 0x70 == 0 && b1 & 0x80 == 0,
            "invalid WS header {b0:#x} {b1:#x}"
        );
        let len7 = b1 & 0x7F;
        let (hl, pl) = if len7 <= 125 {
            (2usize, usize::from(len7))
        } else if len7 == 126 {
            ensure(s, stash, 4);
            (4, usize::from(u16::from_be_bytes([stash[2], stash[3]])))
        } else {
            ensure(s, stash, 10);
            let n = u64::from_be_bytes(stash[2..10].try_into().expect("8b"));
            (10, n as usize)
        };
        ensure(s, stash, hl + pl);
        let payload = stash[hl..hl + pl].to_vec();
        stash.drain(..hl + pl);
        (b0 & 0x0F, len7, payload)
    };
    let send_masked = |s: &mut TcpStream, txt: &str| {
        let mask = [0x37_u8, 0xFA, 0x21, 0x3D];
        let bs = txt.as_bytes();
        let mut f = vec![0x81_u8];
        if bs.len() <= 125 {
            f.push(0x80 | (bs.len() as u8));
        } else {
            f.push(0x80 | 0x7E);
            f.extend_from_slice(&(bs.len() as u16).to_be_bytes());
        }
        f.extend_from_slice(&mask);
        f.extend(bs.iter().enumerate().map(|(i, &b)| b ^ mask[i & 3]));
        s.write_all(&f).expect("ws write");
    };

    let mut stash = raw[hdr_end..].to_vec();
    let (op0, _, init_p) = read_frame(&mut sock, &mut stash);
    let init_txt = std::str::from_utf8(&init_p).expect("utf8");
    assert!(op0 == 0x1 && init_txt.contains("session_state"));

    let shared = "bpm: 132\nlead = Saw()\n#main 1bar {\n    lead [C4 E4 G4 B4]\n}\n";
    let code_js = serde_json::to_string(shared).expect("js");
    let msg = format!(
        "{{\"type\":\"submit_edit\",\"base_revision\":1,\"peer_id\":\"host\",\"new_source\":{code_js},\"description\":\"Share\"}}"
    );
    send_masked(&mut sock, &msg);
    let (op1, _, edit_p) = read_frame(&mut sock, &mut stash);
    let edit_txt = std::str::from_utf8(&edit_p).expect("utf8");
    assert!(op1 == 0x1 && edit_txt.contains("bpm: 132"));
    let stored = manager.get_session("m40share0001").expect("db").expect("s");
    assert_eq!(stored.source, shared);

    send_masked(&mut sock, r#"{"type":"totally_unknown_variant_xyz"}"#);
    let (cop, clen7, cpay) = read_frame(&mut sock, &mut stash);
    assert!(cop == 0x8 && clen7 <= 125 && cpay.len() <= 125);
    assert_eq!(u16::from_be_bytes([cpay[0], cpay[1]]), 1007);
    drop(server);
}
