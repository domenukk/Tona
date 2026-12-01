//! End-to-end proof that the R2 sampler chop vertical renders real, sliced audio.
//!
//! `Sample("chop4.wav").slice(4).play [0 1 2 3]` must:
//!   1. render non-silent audio,
//!   2. play four spectrally DISTINCT slices at the expected step times (each step window
//!      resonates most strongly at its own slice's source frequency), and
//!   3. play a reversed slice (`0.rev`) as a time-flipped version of the forward slice.
//!
//! The committed asset `tests/assets/chop4.wav` is a 44.1 kHz mono 16-bit PCM file with four
//! equal 0.25 s segments at 300 / 700 / 1500 / 3300 Hz (octave-plus spaced for unambiguous
//! spectral separation). Each slice `i` (triggered at MIDI `36 + i`) plays back at neutral `1.0x`
//! natural pitch unless explicitly pitch-locked. Segment 0 has a front-loaded (decaying) amplitude
//! envelope so reversal is detectable as a shift in the signal's temporal energy centroid.

use tonalang::{compile, runtime::AudioRuntime};

const SR: f32 = 44_100.0;

/// Source frequency of each of the four segments in `chop4.wav`. Sliced kits play every slice `i`
/// (triggered at MIDI `36 + i`) at neutral `1.0x` natural pitch (`is_melodic_slice = false`), so
/// the rendered dominant frequency of window `i` matches `SEGMENT_FREQS[i]` directly unless an
/// explicit per-step pitch offset is applied. These bands bracket each natural segment frequency
/// while staying strictly disjoint.
const SEGMENT_FREQS: [f64; 4] = [300.0, 700.0, 1500.0, 3300.0];
/// Inclusive `(low, high)` Hz band each rendered slice window is expected to peak within.
const SEGMENT_BANDS: [(f64, f64); 4] = [
    (240.0, 420.0),
    (560.0, 980.0),
    (1200.0, 2100.0),
    (2640.0, 4620.0),
];

fn asset_path() -> String {
    format!("{}/tests/assets/chop4.wav", env!("CARGO_MANIFEST_DIR"))
}

fn compile_and_render(script: &str, duration: f32) -> Vec<f32> {
    let res = compile(script);
    // The acceptance criterion requires the chop pattern to compile with NO warnings/errors.
    let has_problem = res.diagnostics.iter().any(|d| d.severity != "info");
    assert!(
        !has_problem,
        "chop script must compile without warnings/errors, got: {:?}",
        res.diagnostics
    );
    let graph = res
        .graph
        .unwrap_or_else(|| panic!("must compile; diagnostics: {:?}", res.diagnostics));
    let mut rt = AudioRuntime::new(SR);
    rt.load_graph(graph, false);
    let (left, _right) = rt.render_offline(duration);
    left
}

fn rms(buf: &[f32]) -> f32 {
    if buf.is_empty() {
        return 0.0;
    }
    (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt()
}

/// Goertzel power of `buf` at frequency `f` — cheap single-bin DFT magnitude.
fn goertzel(buf: &[f32], sr: f32, f: f64) -> f64 {
    let coeff = 2.0 * (2.0 * core::f64::consts::PI * f / f64::from(sr)).cos();
    let (mut s1, mut s2) = (0.0_f64, 0.0_f64);
    for &x in buf {
        let s0 = f64::from(x) + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    s1 * s1 + s2 * s2 - coeff * s1 * s2
}

/// Dominant frequency of `buf`, found by scanning 150..4800 Hz in 5 Hz steps and returning the
/// frequency with the strongest Goertzel response. Robust to small pitch shifts (unlike probing
/// a single fixed bin, whose sidelobes would miss a transposed tone).
fn dominant_freq(buf: &[f32]) -> f64 {
    let mut best_f = 0.0;
    let mut best_p = f64::NEG_INFINITY;
    // 150..=4800 Hz in 5 Hz steps (k * 5 Hz for k in 30..=960).
    for k in 30..=960 {
        let f = f64::from(k) * 5.0;
        let p = goertzel(buf, SR, f);
        if p > best_p {
            best_p = p;
            best_f = f;
        }
    }
    best_f
}

/// Center of mass (0.0..1.0) of the signal's energy along time.
fn energy_centroid(buf: &[f32]) -> f32 {
    let total: f64 = buf.iter().map(|s| f64::from(*s) * f64::from(*s)).sum();
    if total < 1e-12 {
        return 0.0;
    }
    let weighted: f64 = buf
        .iter()
        .enumerate()
        .map(|(i, s)| i as f64 * f64::from(*s) * f64::from(*s))
        .sum();
    (weighted / total / buf.len() as f64) as f32
}

/// A sliced-sample pattern renders non-silent audio whose four step windows each play a
/// spectrally distinct slice, in order, at the expected step times.
#[test]
fn sampler_chop_plays_distinct_slices_at_step_times() {
    let script = format!(
        "bpm: 120\n\
         brk = Sample(\"{}\").slice(4)\n\
         brk [0 1 2 3]\n\
         brk -> out\n",
        asset_path()
    );
    let audio = compile_and_render(&script, 1.0);

    // 1. Non-silent overall.
    let overall = rms(&audio);
    assert!(
        overall > 0.01,
        "sliced sample render must be non-silent, got rms={overall}"
    );

    // 2. Four distinct slices at the expected step times. At 120 BPM the default step is 0.25
    // beats = 0.125 s; slice `i` sounds in window `i`. Trim ~4.5 ms off each end to avoid
    // attack/release transients bleeding across windows.
    let step = (0.125 * SR) as usize;
    let guard = 200usize;
    let mut peaks = Vec::new();
    for i in 0..4 {
        let start = i * step + guard;
        let end = i * step + step - guard;
        let window = &audio[start..end];
        assert!(
            rms(window) > 0.01,
            "slice window {i} must be audible, got rms={}",
            rms(window)
        );
        let peak = dominant_freq(window);
        let (lo, hi) = SEGMENT_BANDS[i];
        assert!(
            peak >= lo && peak <= hi,
            "step window {i} should play slice {i} (source {} Hz, band {lo}..{hi} Hz), but peaked at {peak} Hz",
            SEGMENT_FREQS[i]
        );
        peaks.push(peak);
    }
    // Strictly increasing peak frequency confirms the four slices are ordered and distinct.
    for w in peaks.windows(2) {
        assert!(
            w[1] > w[0],
            "slice peak frequencies must strictly increase, got {peaks:?}"
        );
    }
}

/// `.rev` reverses a slice: the reversed render is a time-flipped version of the forward render,
/// detected as a later temporal energy centroid (slice 0 has a front-loaded amplitude envelope).
#[test]
fn sampler_chop_reverse_time_flips_slice() {
    let fwd_script = format!(
        "bpm: 120\n\
         brk = Sample(\"{}\").slice(4)\n\
         brk [0:1bar]\n\
         brk -> out\n",
        asset_path()
    );
    let rev_script = format!(
        "bpm: 120\n\
         brk = Sample(\"{}\").slice(4)\n\
         brk [0.rev:1bar]\n\
         brk -> out\n",
        asset_path()
    );

    // Analyze the first slice length (0.25 s at unity pitch for slice 0 at the root note).
    let slice_len = (0.25 * SR) as usize;
    let fwd = compile_and_render(&fwd_script, 1.0);
    let rev = compile_and_render(&rev_script, 1.0);

    let fwd_win = &fwd[..slice_len.min(fwd.len())];
    let rev_win = &rev[..slice_len.min(rev.len())];

    assert!(rms(fwd_win) > 0.01, "forward slice must be audible");
    assert!(rms(rev_win) > 0.01, "reversed slice must be audible");

    let fwd_centroid = energy_centroid(fwd_win);
    let rev_centroid = energy_centroid(rev_win);

    // Forward: front-loaded energy (centroid < 0.5). Reverse: back-loaded (centroid > forward).
    assert!(
        rev_centroid > fwd_centroid + 0.1,
        "reversed slice energy centroid ({rev_centroid}) must be clearly later than forward ({fwd_centroid}), proving time-flip"
    );
}

/// `.slice(2, start: 0.5, end: 1.0)` partitions only the second half of `chop4.wav`
/// (segments 2 and 3 at 1500 Hz and 3300 Hz), so slice 0 plays the 1500 Hz segment and
/// slice 1 plays the 3300 Hz segment.
#[test]
fn sampler_chop_trim_window_partitions_subrange() {
    let script = format!(
        "bpm: 120\n\
         brk = Sample(\"{}\").slice(2, start: 0.5, end: 1.0)\n\
         brk [0 1]\n\
         brk -> out\n",
        asset_path()
    );
    let audio = compile_and_render(&script, 0.5);
    let step = (0.125 * SR) as usize;
    let guard = 200usize;

    let win0 = &audio[guard..(step - guard)];
    let win1 = &audio[(step + guard)..(2 * step - guard)];
    assert!(rms(win0) > 0.01, "trimmed slice 0 must be audible");
    assert!(rms(win1) > 0.01, "trimmed slice 1 must be audible");

    let peak0 = dominant_freq(win0);
    let peak1 = dominant_freq(win1);
    let (lo2, hi2) = SEGMENT_BANDS[2];
    let (lo3, hi3) = SEGMENT_BANDS[3];
    assert!(
        peak0 >= lo2 && peak0 <= hi2,
        "trimmed slice 0 (from start: 0.5) should play segment 2 ({lo2}..{hi2} Hz), got {peak0} Hz"
    );
    assert!(
        peak1 >= lo3 && peak1 <= hi3,
        "trimmed slice 1 (to end: 1.0) should play segment 3 ({lo3}..{hi3} Hz), got {peak1} Hz"
    );
}

/// Combined pitch-shift and reverse (`0:1bar(pitch: +12semitones, reverse: true)` and
/// `0:1bar(reverse: true, pitch: +1octave)`) both time-flip slice 0 and transpose its 300 Hz
/// fundamental up by one octave (~600 Hz).
#[test]
fn sampler_chop_combined_pitch_and_reverse_renders_transposed_time_flip() {
    let fwd_script = format!(
        "bpm: 120\n\
         brk = Sample(\"{}\").slice(4)\n\
         brk [0:1bar]\n\
         brk -> out\n",
        asset_path()
    );
    let pitch_rev_a = format!(
        "bpm: 120\n\
         brk = Sample(\"{}\").slice(4)\n\
         brk [0:1bar(pitch: +12semitones, reverse: true)]\n\
         brk -> out\n",
        asset_path()
    );
    let pitch_rev_b = format!(
        "bpm: 120\n\
         brk = Sample(\"{}\").slice(4)\n\
         brk [0:1bar(reverse: true, pitch: +1octave)]\n\
         brk -> out\n",
        asset_path()
    );

    let fwd = compile_and_render(&fwd_script, 0.5);
    let rev_a = compile_and_render(&pitch_rev_a, 0.5);
    let rev_b = compile_and_render(&pitch_rev_b, 0.5);

    // At +12 semitones (2x speed), the 0.25 s slice finishes in 0.125 s.
    let pitched_len = (0.125 * SR) as usize;
    let fwd_len = (0.25 * SR) as usize;
    let fwd_win = &fwd[..fwd_len.min(fwd.len())];
    let win_a = &rev_a[..pitched_len.min(rev_a.len())];
    let win_b = &rev_b[..pitched_len.min(rev_b.len())];

    let fwd_freq = dominant_freq(fwd_win);
    let freq_a = dominant_freq(win_a);
    let freq_b = dominant_freq(win_b);
    assert!(
        (freq_a - 600.0).abs() <= 40.0,
        "0:1bar(pitch: +12semitones, reverse: true) should transpose 300 Hz to ~600 Hz (got {freq_a} Hz vs base {fwd_freq} Hz)"
    );
    assert!(
        (freq_b - 600.0).abs() <= 40.0,
        "0:1bar(reverse: true, pitch: +1octave) should transpose 300 Hz to ~600 Hz (got {freq_b} Hz vs base {fwd_freq} Hz)"
    );

    let fwd_centroid = energy_centroid(fwd_win);
    let centroid_a = energy_centroid(win_a);
    let centroid_b = energy_centroid(win_b);
    assert!(
        centroid_a > fwd_centroid + 0.1 && centroid_b > fwd_centroid + 0.1,
        "both pitch+reverse locks ({centroid_a}, {centroid_b}) must time-flip forward centroid ({fwd_centroid})"
    );
}

#[test]
fn disk_sample_discovery_and_upload_persistence_roundtrip() {
    // 1. Warm the catalog cache; subsequent calls must perform 0 audio decodes.
    let initial = tonalang::runtime::discover_disk_samples();
    assert!(
        initial.iter().any(|d| d.id == "chop4.wav"),
        "discover_disk_samples must include chop4.wav test asset"
    );
    let count_after_warm = tonalang::runtime::sample_decode_count();

    let cached_hit = tonalang::runtime::discover_disk_samples();
    assert_eq!(cached_hit.len(), initial.len());
    assert_eq!(
        tonalang::runtime::sample_decode_count(),
        count_after_warm,
        "repeated discover_disk_samples calls must hit the in-memory cache with 0 audio decodes"
    );

    // 2. Uploading a new sample decodes ONLY the uploaded file (+1 decode), and calling
    //    discover_disk_samples() immediately afterwards reuses that cached entry (0 extra decodes).
    let raw_bytes = std::fs::read(asset_path()).expect("read chop4.wav");
    let uploaded = tonalang::runtime::save_uploaded_sample("custom_chop_test.wav", &raw_bytes)
        .expect("save uploaded sample");
    assert_eq!(uploaded.id, "custom_chop_test.wav");
    assert_eq!(uploaded.category, "Uploaded Sample");
    assert_eq!(
        uploaded.waveform_peaks.len(),
        tonalang::runtime::DEFAULT_WAVEFORM_PEAK_BINS
    );
    let count_after_upload = tonalang::runtime::sample_decode_count();
    assert_eq!(
        count_after_upload,
        count_after_warm + 1,
        "save_uploaded_sample must decode only the 1 newly uploaded file"
    );

    let resolved = tonalang::runtime::resolve_sample_file_path("custom_chop_test.wav")
        .expect("resolve uploaded sample path");
    assert!(resolved.exists());

    let discovered = tonalang::runtime::discover_disk_samples();
    assert_eq!(
        tonalang::runtime::sample_decode_count(),
        count_after_upload,
        "discover_disk_samples after save_uploaded_sample must reuse cached entries with 0 decodes"
    );
    assert!(
        discovered.iter().any(|d| d.id == "custom_chop_test.wav"),
        "discover_disk_samples must include newly uploaded sample"
    );

    // 3. Invalid audio upload must fail loudly and clean up the invalid file.
    let bad_res = tonalang::runtime::save_uploaded_sample("corrupt_test.wav", b"not_a_valid_wav");
    assert!(bad_res.is_err(), "corrupt audio upload must return Err");
    assert!(
        tonalang::runtime::resolve_sample_file_path("corrupt_test.wav").is_none(),
        "corrupt upload file must be removed"
    );

    match std::fs::remove_file(&resolved) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => panic!("failed to remove {}: {err}", resolved.display()),
    }
}
