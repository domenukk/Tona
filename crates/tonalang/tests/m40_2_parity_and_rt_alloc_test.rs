//! Companion `M40.2` parity & real-time allocation audit suite:
//! 1. Strictly `(0, 0)` RT heap allocations/deallocations in `AudioRuntime::process_block` when
//!    triggering and mid-clip seeking an `Audio()` clip with piecewise `warp_markers:`.
//! 2. Pre-insert-FX / pre-channel-strip consolidate unity capture (no FX/fader/pan/width/polarity
//!    doubling), hard-pan (`pan: -1.0`/`+1.0`) WAV headroom (`peak <= 1.0`), contiguous faded /
//!    warped / panned / crossfaded slice WAV consolidation, 3/4 meter accuracy, and legacy FFI
//!    `consolidate_clips` parity without fallback `"lead"` or unrendered `bounce_in_place`.
//! 3. Pre-channel-strip Freeze Track replay parity (`0.0 dB` fader/pan/polarity/pre-fader sends +
//!    live post-freeze mixer changes) and continuous eventless generator stem isolation.
//! 4. Click-free per-sample smoothing on live `invert_phase` (`+1 <-> -1`) and `stereo_width`
//!    (`0..2`) toggles with exact static sample-0 initialization.
//! 5. Sequential Diamond-OT multi-edit convergence (`+3`/`-3` deltas, insert `"hello"` + immediate
//!    backspace inside `"hello"`, distinct/duplicate `op_id` local-echo verification) in Rust & FFI.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    collections::BTreeMap,
    f64::consts::TAU,
};

use audio_engine::{
    engine::input_capture::{WavEncodingFormat, encode_wav_bytes},
    graph::{AudioBufferPool, DataBatch, DataValue, ProcessContext},
    io::WavReader,
    safety::RealTimeGuard,
};
use tonalang::{
    collab::span_ot_dag::{
        IncomingRemoteEdit, PendingLocalEdit, rebase_pending_local_edits_with_op_id,
    },
    compile,
    evaluator::consolidate_and_freeze::{
        consolidate_audio_or_mixed_clips_with_samples, freeze_track_with_rendered_stem,
    },
    ffi_offline_render::{
        OfflineAudioRenderPayload, OfflineRenderDefaults, OfflineRenderRequest,
        decode_wav_bytes_to_sample_buffer, render_offline_audio_window,
    },
    lens::{
        arrangement_and_fx::chain_mutations::track_ergonomics::compute_track_freeze_duration,
        extract_document_lens,
        mix::{
            TrackMixMutation, set_track_phase_invert_in_source, set_track_send_pre_fader_in_source,
            set_track_stereo_width_in_source, update_mix_row,
        },
        workspace::consolidate_track_clips_in_source,
    },
    runtime::{
        AudioRuntime, SampleBuffer,
        mixer_ext::{PARAM_INVERT_PHASE, PARAM_STEREO_WIDTH, create_track_mix_ext_node},
    },
    types::constants::SEVERITY_ERROR,
};

const SR: u32 = 48_000;
const SPB: usize = 24_000; // 120 BPM @ 48 kHz

struct ThreadLocalTrackingAllocator;

thread_local! {
    static TRACK_ALLOCS: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static DEALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Forwards directly to `std::alloc::System` while counting thread-local heap operations.
unsafe impl GlobalAlloc for ThreadLocalTrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACK_ALLOCS.with(Cell::get) {
            ALLOC_COUNT.with(|c| c.set(c.get() + 1));
        }
        // SAFETY: Forwarded unchanged to `System::alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if TRACK_ALLOCS.with(Cell::get) {
            DEALLOC_COUNT.with(|c| c.set(c.get() + 1));
        }
        // SAFETY: Forwarded unchanged to `System::dealloc`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL_ALLOC: ThreadLocalTrackingAllocator = ThreadLocalTrackingAllocator;

fn measure_thread_allocs<R>(f: impl FnOnce() -> R) -> (R, usize, usize) {
    struct ResetGuard;
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            TRACK_ALLOCS.with(|on| on.set(false));
        }
    }
    ALLOC_COUNT.with(|c| c.set(0));
    DEALLOC_COUNT.with(|c| c.set(0));
    TRACK_ALLOCS.with(|on| on.set(true));
    let guard = ResetGuard;
    let out = f();
    drop(guard);
    (
        out,
        ALLOC_COUNT.with(Cell::get),
        DEALLOC_COUNT.with(Cell::get),
    )
}

fn make_stereo_sine(freq_hz: f64, amp_l: f32, amp_r: f32, frames: usize) -> SampleBuffer {
    let mut data = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let s = (TAU * freq_hz * (i as f64) / f64::from(SR)).sin() as f32;
        data.push(s * amp_l);
        data.push(s * amp_r);
    }
    SampleBuffer {
        data,
        sample_rate: SR as f32,
        channels: 2,
        slices: Vec::new(),
    }
}

fn rms(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    (sum_sq / (samples.len() as f64)).sqrt()
}

fn peak_abs(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0_f32, |m, &s| m.max(s.abs()))
}

fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .fold(0.0_f32, |m, (&x, &y)| m.max((x - y).abs()))
}

fn pearson_corr(a: &[f32], b: &[f32]) -> f64 {
    let n = a.len().min(b.len());
    let mut dot = 0.0_f64;
    let mut na = 0.0_f64;
    let mut nb = 0.0_f64;
    for i in 0..n {
        let x = f64::from(a[i]);
        let y = f64::from(b[i]);
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    dot / (na.sqrt() * nb.sqrt()).max(1.0e-12)
}

fn render_master(
    src: &str,
    bank: &BTreeMap<String, SampleBuffer>,
    secs: f32,
) -> (Vec<f32>, Vec<f32>) {
    let compiled = compile(src);
    assert!(
        compiled
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "compile errors: {:?}\nsource:\n{src}",
        compiled.diagnostics
    );
    let mut rt = AudioRuntime::new(SR as f32);
    for (k, v) in bank {
        rt.sample_bank.insert(k.clone(), v.clone());
    }
    rt.load_graph(compiled.graph.expect("compiled graph"), false);
    rt.render_offline(secs)
}

fn render_window<'a, I>(
    src: &str,
    bank: I,
    track: Option<&str>,
    start_beat: f64,
    end_beat: f64,
) -> OfflineAudioRenderPayload
where
    I: IntoIterator<Item = (&'a String, &'a SampleBuffer)>,
{
    render_offline_audio_window(
        src,
        &extract_document_lens(src),
        bank,
        OfflineRenderDefaults {
            sample_rate: SR as f32,
            bpm: 120.0,
        },
        OfflineRenderRequest {
            track_id: track.map(String::from),
            bit_depth: Some(32),
            sample_rate: Some(SR),
            start_beat: Some(start_beat),
            end_beat: Some(end_beat),
            ..OfflineRenderRequest::default()
        },
    )
}

fn wav_peak(wav_bytes: &[u8]) -> f32 {
    let pcm = WavReader::from_bytes(wav_bytes)
        .expect("valid float32 WAV")
        .read_samples();
    peak_abs(&pcm)
}

#[test]
fn m40_2_rt_zero_alloc_warp_markers_trigger_and_seek_in_process_block() {
    let mut transients = vec![0.0_f32; 4 * SPB];
    for &(beat, freq_hz) in &[(0.5_f64, 900.0_f64), (2.0, 1400.0), (3.0, 1900.0)] {
        let start = (beat * (SPB as f64)) as usize;
        for i in 0..720 {
            let win = (0.5 - 0.5 * (TAU * (i as f64) / 719.0).cos()) as f32;
            transients[start + i] =
                (TAU * freq_hz * (i as f64) / f64::from(SR)).sin() as f32 * win * 0.85;
        }
    }
    let src = "\
bpm: 120
drm = Audio(warp: #beats)
song {
    drm 1 \"wm_rt.wav\" dur: 1bar warp: #beats warp_markers: \"0->0, 250MS->1.25Beats, 2.0->2.0, 1.5Sec->3.5B, 4.0->4.0\"
}
";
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
    rt.sample_bank.insert(
        String::from("wm_rt.wav"),
        SampleBuffer {
            data: transients,
            sample_rate: SR as f32,
            channels: 1,
            slices: Vec::new(),
        },
    );
    rt.load_graph(compiled.graph.expect("graph"), false);

    // Pre-warm runtime buffer pool & scratch on a single pass, then rewind to beat 0 and enforce
    // strict `(0, 0)` allocations across the REAL `warp_markers:` clip trigger in `AudioRuntime::process`.
    let mut out_l = vec![0.0_f32; 256];
    let mut out_r = vec![0.0_f32; 256];
    rt.is_running = true;
    for _ in 0..8 {
        rt.process(&mut out_l, &mut out_r);
    }
    rt.stop();
    rt.seek_to_beat(0.0);
    rt.is_running = true;

    let (trigger_peak, trig_allocs, trig_deallocs) = measure_thread_allocs(|| {
        let _guard = RealTimeGuard::new();
        let mut max_s = 0.0_f32;
        // Render 1.6 beats (150 blocks of 256 frames = 38,400 frames) covering the 0.0 trigger AND
        // the warped transient pinned at beat 1.25 (frame 30,000).
        for _ in 0..150 {
            rt.process(&mut out_l, &mut out_r);
            max_s = max_s.max(peak_abs(&out_l)).max(peak_abs(&out_r));
        }
        max_s
    });
    assert_eq!(
        (trig_allocs, trig_deallocs),
        (0, 0),
        "AudioRuntime::process triggering warp_markers clip must be 0-alloc, got ({trig_allocs}, {trig_deallocs})"
    );
    assert!(
        trigger_peak > 0.25,
        "Expected audible warped transient at beat 1.25, got peak {trigger_peak}"
    );

    // Measure mid-clip seek staging (`stage_sampler_clip_voice_params` at elapsed=3.25) AND
    // post-seek `AudioRuntime::process` across warped beat 3.5 — both strictly `(0, 0)` allocs!
    let wm_event = rt
        .sorted_events
        .iter()
        .find(|e| e.params.contains_key("warp_markers"))
        .expect("scheduled warp_markers event")
        .clone();
    let (staged_count, stage_allocs, stage_deallocs) = measure_thread_allocs(|| {
        let _guard = RealTimeGuard::new();
        let mut count = 0usize;
        let ok = AudioRuntime::stage_sampler_clip_voice_params(
            &wm_event,
            1,
            rt.current_graph.as_ref(),
            (120.0, SR as f32, 3.25),
            Some((2.0, SR as f32)),
            |_name, val| {
                if val.is_finite() {
                    count += 1;
                }
            },
        );
        assert!(ok);
        count
    });
    assert_eq!((stage_allocs, stage_deallocs), (0, 0));
    assert!(staged_count >= 20);

    tonalang::ffi_offline_render::prepare_offline_runtime_window(&mut rt, 3.25, 0.5);
    rt.is_running = true;
    let (seek_peak, seek_allocs, seek_deallocs) = measure_thread_allocs(|| {
        let _guard = RealTimeGuard::new();
        let mut max_s = 0.0_f32;
        for _ in 0..48 {
            rt.process(&mut out_l, &mut out_r);
            max_s = max_s.max(peak_abs(&out_l)).max(peak_abs(&out_r));
        }
        max_s
    });
    assert_eq!(
        (seek_allocs, seek_deallocs),
        (0, 0),
        "Mid-clip seek + process_block on warp_markers clip must be 0-alloc, got ({seek_allocs}, {seek_deallocs})"
    );
    assert!(
        seek_peak > 0.25,
        "Expected audible warped transient after mid-clip seek to 3.25, got peak {seek_peak}"
    );
}

#[test]
fn m40_2_consolidate_pre_fx_pre_strip_unity_hard_pan_headroom_and_faded_slices() {
    let mut bank = BTreeMap::from([
        (
            String::from("samples/full_center.wav"),
            make_stereo_sine(440.0, 1.0, 1.0, 4 * SPB),
        ),
        (
            String::from("samples/full_b.wav"),
            make_stereo_sine(660.0, 1.0, 1.0, 4 * SPB),
        ),
        (
            String::from("samples/hard_l.wav"),
            make_stereo_sine(500.0, 1.0, 0.0, 4 * SPB),
        ),
        (
            String::from("samples/hard_r.wav"),
            make_stereo_sine(750.0, 0.0, 1.0, 4 * SPB),
        ),
    ]);

    // 1. Audio() track with insert LPF + `mix { vox: -6db, pan: -0.6 }` + `width=1.4` + `invert_phase=true`
    let base_fx = "\
bpm: 120
automix: off
vox = Audio().lpf(cutoff: 700hz)
song {
    vox 1 \"samples/full_center.wav\" dur: 2beats gain: -3db fade_in: 0.5beats name: \"c1\"
    vox 1.3 \"samples/full_b.wav\" dur: 2beats fade_out: 0.5beats name: \"c2\"
}
mix {
    vox: -6.0db  pan: -0.60
}
";
    let base_w = set_track_stereo_width_in_source(base_fx, "vox", 1.4).expect("width");
    let full_src = set_track_phase_invert_in_source(&base_w, "vox", true).expect("invert");

    let cons =
        consolidate_audio_or_mixed_clips_with_samples(&full_src, "vox", &[], None, None, SR, &bank)
            .expect("consolidate audio with fx + mix + invert_phase");
    assert!(
        wav_peak(&cons.wav_bytes) <= 1.0001,
        "Consolidated WAV peak must stay <= 1.0, got {}",
        wav_peak(&cons.wav_bytes)
    );
    bank.insert(
        cons.wav_path.clone(),
        decode_wav_bytes_to_sample_buffer(&cons.wav_bytes).expect("decode cons"),
    );

    let (orig_no_inv_l, _) = render_master(&base_w, &bank, 2.0);
    let (orig_l, orig_r) = render_master(&full_src, &bank, 2.0);
    let (rep_l, rep_r) = render_master(&cons.new_source, &bank, 2.0);
    let win = (SPB / 2)..(3 * SPB + SPB / 2);
    let db_err_l = 20.0 * (rms(&rep_l[win.clone()]) / rms(&orig_l[win.clone()])).log10();
    let db_err_r = 20.0 * (rms(&rep_r[win.clone()]) / rms(&orig_r[win.clone()])).log10();
    assert!(
        db_err_l.abs() < 0.05 && db_err_r.abs() < 0.05,
        "Zero FX/fader/pan/width doubling allowed: dL={db_err_l:+.4} dB, dR={db_err_r:+.4} dB"
    );
    assert!(
        pearson_corr(&rep_l[win.clone()], &orig_l[win.clone()]) > 0.9999
            && pearson_corr(&rep_l[win.clone()], &orig_no_inv_l[win]) < -0.9999,
        "Consolidated replay must preserve exact inverted polarity (zero (-1)*(-1)=+1 cancellation!)"
    );

    // 2. Hard-panned `pan: -1.0` & `pan: +1.0` full-scale stereo clips (track pan, song automation,
    //    mix pan, AND hard-L/R stereo files): consolidated 32f WAV peak <= 1.0 AND exact null match!
    for (label, hard_src) in [
        (
            "Audio(pan: -1.0)",
            "bpm: 120\nautomix: off\nvox = Audio(pan: -1.0)\nsong {\n    vox 1 \"samples/full_center.wav\" dur: 2beats name: \"a\"\n    vox 1.3 \"samples/full_b.wav\" dur: 2beats name: \"b\"\n}\n",
        ),
        (
            "Audio(pan: 1.0)",
            "bpm: 120\nautomix: off\nvox = Audio(pan: 1.0)\nsong {\n    vox 1 \"samples/full_center.wav\" dur: 2beats name: \"a\"\n    vox 1.3 \"samples/full_b.wav\" dur: 2beats name: \"b\"\n}\n",
        ),
        (
            "mix pan -1.0",
            "bpm: 120\nautomix: off\nvox = Audio()\nsong {\n    vox 1 \"samples/full_center.wav\" dur: 2beats name: \"a\"\n    vox 1.3 \"samples/full_b.wav\" dur: 2beats name: \"b\"\n}\nmix {\n    vox: 0.0db  pan: -1.0\n}\n",
        ),
        (
            "hard L/R stereo WAV",
            "bpm: 120\nautomix: off\nvox = Audio()\nsong {\n    vox 1 \"samples/hard_l.wav\" dur: 2beats name: \"a\"\n    vox 1.3 \"samples/hard_r.wav\" dur: 2beats name: \"b\"\n}\n",
        ),
    ] {
        let hc = consolidate_audio_or_mixed_clips_with_samples(
            hard_src,
            "vox",
            &[],
            None,
            None,
            SR,
            &bank,
        )
        .expect(label);
        let pk = wav_peak(&hc.wav_bytes);
        assert!(
            pk <= 1.0001,
            "{label}: consolidated 32f WAV peak must be <= 1.0 (NEVER 1.4142!), got {pk}"
        );
        let mut hbank = bank.clone();
        hbank.insert(
            hc.wav_path.clone(),
            decode_wav_bytes_to_sample_buffer(&hc.wav_bytes).expect("dec"),
        );
        let (ol, or) = render_master(hard_src, &hbank, 2.0);
        let (rl, rr) = render_master(&hc.new_source, &hbank, 2.0);
        let hw = 512..(4 * SPB - 512);
        let err_l = max_abs_diff(&ol[hw.clone()], &rl[hw.clone()]);
        let err_r = max_abs_diff(&or[hw.clone()], &rr[hw.clone()]);
        let rms_ol = rms(&ol[hw.clone()]);
        let rms_or = rms(&or[hw.clone()]);
        let rms_rl = rms(&rl[hw.clone()]);
        let rms_rr = rms(&rr[hw.clone()]);
        if rms_ol > 1.0e-4 {
            let db_l = 20.0 * (rms_rl / rms_ol).log10();
            let corr_l = pearson_corr(&ol[hw.clone()], &rl[hw.clone()]);
            assert!(
                db_l.abs() < 0.05 && corr_l > 0.999,
                "{label} L mismatch: db={db_l:+.4}, corr={corr_l:.6}, max_diff={err_l:.5}"
            );
        } else {
            assert!(
                rms_rl < 1.0e-4,
                "{label} silent L leaked: rms_rl={rms_rl:.6}"
            );
        }
        if rms_or > 1.0e-4 {
            let db_r = 20.0 * (rms_rr / rms_or).log10();
            let corr_r = pearson_corr(&or[hw.clone()], &rr[hw]);
            assert!(
                db_r.abs() < 0.05 && corr_r > 0.999,
                "{label} R mismatch: db={db_r:+.4}, corr={corr_r:.6}, max_diff={err_r:.5}"
            );
        } else {
            assert!(
                rms_rr < 1.0e-4,
                "{label} silent R leaked: rms_rr={rms_rr:.6}"
            );
        }
    }

    // 3. Synth track consolidate (full AND partial companion) with `mix { lead: -6db, pan: -0.5 }` + `invert_phase=true`
    let syn_base = "\
bpm: 120
automix: off
lead = Sine()
#a 1bar {
    lead [A4:1bar]
}
song {
    lead 1 #a dur: 2beats name: \"s1\"
    lead 1.3 #a dur: 2beats name: \"s2\"
}
mix {
    lead: -6.0db  pan: -0.50
}
";
    let syn_inv = set_track_phase_invert_in_source(syn_base, "lead", true).expect("syn inv");
    let syn_cons =
        consolidate_audio_or_mixed_clips_with_samples(&syn_inv, "lead", &[], None, None, SR, &bank)
            .expect("synth consolidate");
    assert!(
        wav_peak(&syn_cons.wav_bytes) <= 1.0001,
        "Synth consolidate WAV peak must be <= 1.0, got {}",
        wav_peak(&syn_cons.wav_bytes)
    );
    bank.insert(
        syn_cons.wav_path.clone(),
        decode_wav_bytes_to_sample_buffer(&syn_cons.wav_bytes).expect("dec syn"),
    );
    let (so_l, so_r) = render_master(&syn_inv, &bank, 2.0);
    let (sr_l, sr_r) = render_master(&syn_cons.new_source, &bank, 2.0);
    let sw = (SPB / 4)..(2 * SPB - SPB / 4);
    assert!((20.0 * (rms(&sr_l[sw.clone()]) / rms(&so_l[sw.clone()])).log10()).abs() < 0.05);
    assert!((20.0 * (rms(&sr_r[sw.clone()]) / rms(&so_r[sw.clone()])).log10()).abs() < 0.05);
    assert!(pearson_corr(&sr_l[sw.clone()], &so_l[sw]) > 0.9999);

    // 4. Contiguous faded / crossfaded / warp_markers / panned slices MUST NOT losslessly drop DSP!
    for must_render_src in [
        "bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"samples/full_center.wav\" dur: 2beats fade_out: 0.5beats\n    vox 1.3 \"samples/full_center.wav\" from: 2beats dur: 2beats fade_in: 0.5beats\n}\n",
        "bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"samples/full_center.wav\" dur: 3beats\n    vox 1.3 \"samples/full_center.wav\" from: 2beats dur: 2beats\n}\n",
        "bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"samples/full_center.wav\" dur: 2beats warp_markers: \"0->0, 0.5->1.2, 2->2\"\n    vox 1.3 \"samples/full_center.wav\" from: 2beats dur: 2beats\n}\n",
        "bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"samples/full_center.wav\" dur: 2beats pan: -0.7\n    vox 1.3 \"samples/full_center.wav\" from: 2beats dur: 2beats\n}\n",
    ] {
        let lens = extract_document_lens(must_render_src);
        assert!(
            consolidate_track_clips_in_source(must_render_src, "vox", &[], None, None, &lens)
                .is_err(),
            "Slices with fades/crossfade/warp_markers/pan must go through WAV render:\n{must_render_src}"
        );
    }
    let faded_slices = "bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"samples/full_center.wav\" dur: 2beats fade_out: 1beat\n    vox 1.3 \"samples/full_center.wav\" from: 2beats dur: 2beats fade_in: 1beat\n}\n";
    let faded_cons = consolidate_audio_or_mixed_clips_with_samples(
        faded_slices,
        "vox",
        &[],
        None,
        None,
        SR,
        &bank,
    )
    .expect("faded slices render");
    let body_rms = rms(&faded_cons.left[SPB / 4..3 * SPB / 4]);
    let seam_rms = rms(&faded_cons.left[2 * SPB - 1024..2 * SPB + 1024]);
    assert!(
        seam_rms < body_rms * 0.15,
        "Fade boundary dip must be preserved in consolidated WAV: seam={seam_rms:.4} vs body={body_rms:.4}"
    );

    // 5. 3/4 meter (`beats_per_bar = 3.0`) consolidate & freeze duration accuracy (zero magic 4.0!)
    let waltz = "\
bpm: 120
meter: 3/4
vox = Audio()
song {
    vox 1 \"samples/full_center.wav\" dur: 1bar name: \"w1\"
    vox 2 \"samples/full_b.wav\" dur: 1bar name: \"w2\"
}
";
    let waltz_dur = compute_track_freeze_duration(waltz, "vox");
    assert!(
        (waltz_dur.total_beats - 6.0).abs() < 1.0e-6
            && (waltz_dur.beats_per_bar - 3.0).abs() < 1.0e-6
    );
    let wc = consolidate_audio_or_mixed_clips_with_samples(
        waltz,
        "vox",
        &[String::from("w1"), String::from("w2")],
        None,
        None,
        SR,
        &bank,
    )
    .expect("3/4 consolidate");
    assert!((wc.duration_beats - 6.0).abs() < 1.0e-6 && wc.left.len() == 6 * SPB);
}

#[test]
fn m40_2_freeze_pre_strip_live_mixer_parity_and_eventless_isolation() {
    // Include an eventless continuous drone (`Osc`) alongside `lead` to prove strict isolation!
    let base = "\
bpm: 120
automix: off
send_1 = Amplifier(gain: 1.0)
drone = Osc(freq: 137hz, gain: 0.5)
drone > out
lead = Saw(cutoff: 1600hz).lpf(cutoff: 900hz)
#v 2bars {
    lead [C4 E4 G4 B4 C5 G4 E4 C4]
}
song {
    #v x2
}
mix {
    lead: -6.0db  pan: -0.50  send_1: -3.0db
    send_1: 0.0db
}
";
    let with_inv = set_track_phase_invert_in_source(base, "lead", true).expect("inv");
    let unfrozen =
        set_track_send_pre_fader_in_source(&with_inv, "lead", "send_1", true).expect("pre");

    let empty = BTreeMap::<String, SampleBuffer>::new();
    let frozen =
        freeze_track_with_rendered_stem(&unfrozen, "lead", None, SR, &empty).expect("freeze");
    assert!(
        frozen.new_source.contains("warp: #off") && frozen.new_source.contains("gain: +3.0103db"),
        "Frozen row must emit warp: #off and unity center-pan compensation: {}",
        frozen.new_source
    );

    let frozen_buf = decode_wav_bytes_to_sample_buffer(&frozen.wav_bytes).expect("decode freeze");
    // Eventless non-target continuous generator (`Osc`) yields strictly 0.0 leakage into `lead`:
    let silent_src = "bpm: 120\nautomix: off\ndrone = Osc(freq: 137hz, gain: 0.5)\ndrone > out\nlead = Sine()\n#v 1bar {\n    lead [_ _ _ _]\n}\n";
    let silent_frz =
        freeze_track_with_rendered_stem(silent_src, "lead", None, SR, &empty).expect("silent frz");
    assert!(
        wav_peak(&silent_frz.wav_bytes) < 1.0e-6,
        "Eventless non-target generator must NOT leak into frozen stem, peak={}",
        wav_peak(&silent_frz.wav_bytes)
    );

    let fbank = BTreeMap::from([(frozen.wav_path.clone(), frozen_buf)]);
    let u_stem = render_window(&unfrozen, &empty, Some("lead"), 0.0, 8.0);
    let f_stem = render_window(&frozen.new_source, &fbank, Some("lead"), 0.0, 8.0);
    let u_no_inv_stem = render_window(base, &empty, Some("lead"), 0.0, 8.0);
    let w = (SPB / 4)..(6 * SPB);
    let dl = 20.0 * (rms(&f_stem.left[w.clone()]) / rms(&u_stem.left[w.clone()])).log10();
    let dr = 20.0 * (rms(&f_stem.right[w.clone()]) / rms(&u_stem.right[w.clone()])).log10();
    assert!(
        dl.abs() < 0.05 && dr.abs() < 0.05,
        "Frozen stem must have exact 0.0 dB L/R parity: dL={dl:+.4} dB, dR={dr:+.4} dB"
    );
    assert!(pearson_corr(&f_stem.left[w.clone()], &u_stem.left[w.clone()]) > 0.9999);
    assert!(pearson_corr(&f_stem.left[w.clone()], &u_no_inv_stem.left[w]) < -0.9999);

    // Live mixer controls remain 100% functional on the frozen track without unfreezing:
    let dropped_fader = update_mix_row(
        &frozen.new_source,
        "lead",
        &TrackMixMutation {
            volume_db: Some(f64::NEG_INFINITY),
            sends: vec![(String::from("send_1"), -3.0)],
            ..TrackMixMutation::default()
        },
    )
    .expect("fader -inf on frozen track");
    let bus_after_drop = render_window(&dropped_fader, &fbank, Some("send_1"), 0.0, 4.0);
    assert!(
        rms(&bus_after_drop.left[SPB / 4..2 * SPB]) > 0.05,
        "Pre-fader send on frozen track must stay live even with track fader at -inf dB"
    );
    let flipped =
        set_track_phase_invert_in_source(&frozen.new_source, "lead", false).expect("un-invert");
    let f_uninv = render_window(&flipped, &fbank, Some("lead"), 0.0, 4.0);
    assert!(
        pearson_corr(
            &f_uninv.left[SPB / 4..2 * SPB],
            &f_stem.left[SPB / 4..2 * SPB]
        ) < -0.9999,
        "Live invert_phase toggle on frozen track must flip polarity cleanly"
    );

    // Freeze on an Audio() track referencing a missing sample fails and leaves source untouched:
    let bad_audio =
        "bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"samples/does_not_exist.wav\" dur: 1bar\n}\n";
    assert!(freeze_track_with_rendered_stem(bad_audio, "vox", None, SR, &empty).is_err());
}

#[test]
fn m40_2_polarity_and_stereo_width_smooth_per_sample_without_clicks() {
    let mut node = create_track_mix_ext_node(true, 1.0);
    let mut pool = AudioBufferPool::new();
    let ctx = ProcessContext::new(SR as f32, 2, 10_000);

    // Static initial config starts 100% exact at frame 0 (no initial slew artifact).
    let mut run_block =
        |node: &mut Box<dyn audio_engine::graph::GraphNode>, l_in: f32, r_in: f32| {
            let mut buf = pool.get_audio_buffer_zeroed(128, 2);
            for f in buf.frames_iter_mut() {
                f[0] = l_in;
                f[1] = r_in;
            }
            let b = DataBatch::new(vec![DataValue::Audio(buf)]);
            let mut out = node.process_buffer(b, 128, &mut pool, &ctx);
            let Some(DataValue::Audio(ab)) = out.pop() else {
                panic!("expected audio");
            };
            let pairs: Vec<(f32, f32)> = ab.frames_iter().map(|f| (f[0], f[1])).collect();
            pool.return_audio_buffer(ab);
            pairs
        };

    let first = run_block(&mut node, 0.8, -0.4);
    assert!((first[0].0 + 0.8).abs() < 1.0e-6 && (first[0].1 - 0.4).abs() < 1.0e-6);

    // Live polarity toggle -1 -> +1 ramps click-free per sample (< 0.02 step vs 1.6 hard jump).
    node.set_parameter(PARAM_INVERT_PHASE, DataValue::Control(0.0));
    let mut prev_l = first.last().expect("last").0;
    let mut max_step_l = 0.0_f32;
    for _ in 0..24 {
        for (l, _) in run_block(&mut node, 0.8, -0.4) {
            max_step_l = max_step_l.max((l - prev_l).abs());
            prev_l = l;
        }
    }
    assert!(
        max_step_l < 0.02,
        "expected smoothed polarity toggle, got step {max_step_l}"
    );
    assert!((prev_l - 0.8).abs() < 1.0e-3);

    // Live stereo_width toggle 1.0 -> 0.0 (mono mid = (0.8 + -0.4)/2 = +0.2) ramps click-free.
    node.set_parameter(PARAM_STEREO_WIDTH, DataValue::Control(0.0));
    let mut max_w_step = 0.0_f32;
    let mut prev_r = -0.4_f32;
    for _ in 0..24 {
        for (l, r) in run_block(&mut node, 0.8, -0.4) {
            max_w_step = max_w_step.max((l - prev_l).abs()).max((r - prev_r).abs());
            prev_l = l;
            prev_r = r;
        }
    }
    assert!(
        max_w_step < 0.02,
        "expected smoothed width toggle, got step {max_w_step}"
    );
    assert!((prev_l - 0.2).abs() < 1.0e-3 && (prev_r - 0.2).abs() < 1.0e-3);
}

#[test]
fn m40_2_diamond_ot_chained_deltas_insert_backspace_and_ffi_remote_op_id() {
    let mk = |id: &str, rev: u64, s: usize, e: usize, rep: &str| PendingLocalEdit {
        op_id: String::from(id),
        relative_path: String::from("main.tona"),
        base_revision: rev,
        start_byte: s,
        end_byte: e,
        replacement_text: String::from(rep),
    };

    // (a) Distinct & duplicate `op_id` local-echo verification
    let q_dup = vec![mk("op_a", 1, 1, 1, "X"), mk("op_b", 1, 2, 2, "Y")];
    let after_a = rebase_pending_local_edits_with_op_id(
        &IncomingRemoteEdit {
            remote_source: "aXb",
            relative_path: "main.tona",
            remote_revision: 2,
            author_peer_id: "alice",
            local_peer_id: "alice",
            start_byte: 1,
            end_byte: 1,
            replacement_len: 1,
        },
        "op_a",
        3,
        &q_dup,
    );
    assert_eq!(after_a.acked_op_ids, vec![String::from("op_a")]);
    assert_eq!(after_a.rebased_pending_edits.len(), 1);
    assert_eq!(after_a.rebased_pending_edits[0].op_id, "op_b");
    assert_eq!(after_a.composed_source, "aXYb");

    // Duplicate re-delivery / foreign op_id from same peer MUST NOT retire `op_b`!
    let after_dup = rebase_pending_local_edits_with_op_id(
        &IncomingRemoteEdit {
            remote_source: "aXb!",
            relative_path: "main.tona",
            remote_revision: 3,
            author_peer_id: "alice",
            local_peer_id: "alice",
            start_byte: 3,
            end_byte: 3,
            replacement_len: 1,
        },
        "op_a",
        3,
        &after_a.rebased_pending_edits,
    );
    assert_eq!(after_dup.acked_op_ids, Vec::<String>::new());
    assert_eq!(after_dup.rebased_pending_edits.len(), 1);
    assert_eq!(after_dup.composed_source, "aXYb!");

    // (b) 3 sequentially chained edits with `+3` and `-3` length deltas vs remote insert & delete
    let d0 = "bpm: 120\nlead = SawOsc()\nbass = Sine()\n";
    let mut local = String::from(d0);
    // e0: "120" (3) -> "128.50" (6) => +3 delta
    let p0 = local.find("120").expect("p0");
    let e0 = mk("e0_plus3", 1, p0, p0 + 3, "128.50");
    local.replace_range(p0..p0 + 3, "128.50");
    // e1 (on e0(d0)): "SawOsc" (6) -> "Saw" (3) => -3 delta
    let p1 = local.find("SawOsc").expect("p1");
    let e1 = mk("e1_minus3", 1, p1, p1 + 6, "Saw");
    local.replace_range(p1..p1 + 6, "Saw");
    // e2 (on e1(e0(d0))): "Sine" (4) -> "FmSynth" (7) => +3 delta
    let p2 = local.find("Sine").expect("p2");
    let e2 = mk("e2_plus3", 1, p2, p2 + 4, "FmSynth");
    local.replace_range(p2..p2 + 4, "FmSynth");
    assert_eq!(local, "bpm: 128.50\nlead = Saw()\nbass = FmSynth()\n");

    // Remote r1 inserts "// hdr\n" (7B) at 0; then remote r2 deletes "// " (3B) at 0;
    // then remote r3 inserts "\npad = Tri()\n" between lead and bass!
    let r1_src = format!("// hdr\n{d0}");
    let out1 = rebase_pending_local_edits_with_op_id(
        &IncomingRemoteEdit {
            remote_source: &r1_src,
            relative_path: "main.tona",
            remote_revision: 2,
            author_peer_id: "bob",
            local_peer_id: "alice",
            start_byte: 0,
            end_byte: 0,
            replacement_len: 7,
        },
        "bob_ins",
        local.len(),
        &[e0, e1, e2],
    );
    assert_eq!(out1.composed_source, format!("// hdr\n{local}"));

    let r2_src = format!("// h\n{d0}"); // deleted "dr" [4..6] -> "" (-2B)
    let out2 = rebase_pending_local_edits_with_op_id(
        &IncomingRemoteEdit {
            remote_source: &r2_src,
            relative_path: "main.tona",
            remote_revision: 3,
            author_peer_id: "bob",
            local_peer_id: "alice",
            start_byte: 4,
            end_byte: 6,
            replacement_len: 0,
        },
        "bob_del",
        out1.rebased_cursor_byte,
        &out1.rebased_pending_edits,
    );
    assert_eq!(out2.composed_source, format!("// h\n{local}"));

    let mid_idx = r2_src.find("bass =").expect("bass");
    let mut r3_src = r2_src;
    let mid_ins = "pad = Tri()\n";
    r3_src.insert_str(mid_idx, mid_ins);
    let out3 = rebase_pending_local_edits_with_op_id(
        &IncomingRemoteEdit {
            remote_source: &r3_src,
            relative_path: "main.tona",
            remote_revision: 4,
            author_peer_id: "bob",
            local_peer_id: "alice",
            start_byte: mid_idx,
            end_byte: mid_idx,
            replacement_len: mid_ins.len(),
        },
        "bob_mid",
        out2.rebased_cursor_byte,
        &out2.rebased_pending_edits,
    );
    assert_eq!(
        out3.composed_source,
        "// h\nbpm: 128.50\nlead = Saw()\npad = Tri()\nbass = FmSynth()\n"
    );

    // (c) Insert `"hello"` ([1..1] -> "hello") + immediate backspace ([5..6] -> "") inside `"hello"`!
    let ins_bs = vec![mk("ins_hello", 1, 1, 1, "hello"), mk("bs_o", 1, 5, 6, "")];
    for (rem_src, rs, re, rlen, expected, exp_cursor) in [
        ("ZZabcd", 0usize, 0usize, 2usize, "ZZahellbcd", 7usize),
        ("aXYbcd", 1, 1, 2, "aXYhellbcd", 7),
        ("abQd", 2, 3, 1, "ahellbQd", 5),
        ("aZd", 1, 3, 1, "ahellZd", 5),
        ("Xcd", 0, 2, 1, "Xhellcd", 5),
    ] {
        let res = rebase_pending_local_edits_with_op_id(
            &IncomingRemoteEdit {
                remote_source: rem_src,
                relative_path: "main.tona",
                remote_revision: 2,
                author_peer_id: "bob",
                local_peer_id: "alice",
                start_byte: rs,
                end_byte: re,
                replacement_len: rlen,
            },
            "bob_op",
            5, // cursor right after "ahell" in "ahellbcd"
            &ins_bs,
        );
        assert_eq!(res.composed_source, expected, "remote={rem_src}");
        assert_eq!(
            res.rebased_cursor_byte, exp_cursor,
            "cursor for remote={rem_src}"
        );
    }

    // Verify FFI `rebase_client_pending_edits` (`remote_op_id`) AND legacy `consolidate_clips` parity!
    #[cfg(feature = "server")]
    {
        let dir = tempfile::tempdir().expect("tmp");
        let c_dir = std::ffi::CString::new(dir.path().to_str().expect("utf8")).expect("cstr");
        // SAFETY: Valid NUL-terminated path; freed below via `tona_studio_destroy`.
        let handle = unsafe { tonalang::ffi::tona_studio_create(f64::from(SR), c_dir.as_ptr()) };
        let call = |val: serde_json::Value| -> serde_json::Value {
            let cs = std::ffi::CString::new(val.to_string()).expect("cstr");
            // SAFETY: Valid studio handle & NUL-terminated JSON command string.
            let ptr =
                unsafe { tonalang::ffi::tona_studio_execute_command_json(handle, cs.as_ptr()) };
            // SAFETY: Valid NUL-terminated UTF-8 string released via `tona_studio_free_string`.
            let s = unsafe { std::ffi::CStr::from_ptr(ptr) }
                .to_str()
                .expect("utf8")
                .to_owned();
            // SAFETY: Releases heap CString returned by `tona_studio_execute_command_json`.
            unsafe { tonalang::ffi::tona_studio_free_string(ptr) };
            serde_json::from_str(&s).expect("json")
        };

        // FFI OT: insert "hello" + backspace vs same-offset remote insert + foreign `remote_op_id`
        let ffi_ot = call(serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "rebase_client_pending_edits",
                "remote_source": "aXYbcd",
                "relative_path": "main.tona",
                "remote_revision": 2,
                "remote_author_peer_id": "alice",
                "remote_op_id": "foreign_tab_op",
                "local_peer_id": "alice",
                "remote_start_byte": 1,
                "remote_end_byte": 1,
                "remote_replacement_len": 2,
                "local_cursor_byte": 5,
                "pending_edits": [
                    {"op_id": "ins_hello", "relative_path": "main.tona", "base_revision": 1, "start_byte": 1, "end_byte": 1, "replacement_text": "hello"},
                    {"op_id": "bs_o", "relative_path": "main.tona", "base_revision": 1, "start_byte": 5, "end_byte": 6, "replacement_text": ""}
                ]
            }
        }));
        assert_eq!(ffi_ot["status"], "rebased_client_edits");
        assert_eq!(ffi_ot["outcome"]["acked_op_ids"], serde_json::json!([]));
        assert_eq!(ffi_ot["outcome"]["composed_source"], "aXYhellbcd");
        assert_eq!(ffi_ot["outcome"]["rebased_cursor_byte"], 7);

        // Echo `ins_hello` via `remote_op_id` -> retires ONLY `ins_hello`, keeps `bs_o`, composes `"aXYhellbcd"`!
        let ffi_ack = call(serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {
                "event_kind": "rebase_client_pending_edits",
                "remote_source": "aXYhellobcd",
                "relative_path": "main.tona",
                "remote_revision": 3,
                "remote_author_peer_id": "alice",
                "remote_op_id": "ins_hello",
                "local_peer_id": "alice",
                "remote_start_byte": 3,
                "remote_end_byte": 3,
                "remote_replacement_len": 5,
                "local_cursor_byte": 7,
                "pending_edits": ffi_ot["outcome"]["rebased_pending_edits"]
            }
        }));
        assert_eq!(
            ffi_ack["outcome"]["acked_op_ids"],
            serde_json::json!(["ins_hello"])
        );
        assert_eq!(
            ffi_ack["outcome"]["rebased_pending_edits"]
                .as_array()
                .expect("arr")
                .len(),
            1
        );
        assert_eq!(ffi_ack["outcome"]["composed_source"], "aXYhellbcd");

        // Legacy FFI `consolidate_clips`: empty/missing track fails cleanly; real audio track renders 32f WAV!
        std::fs::create_dir_all(dir.path().join("samples")).expect("mkdir");
        let w = |v: f32| encode_wav_bytes(&vec![v; 2 * SPB], 2, SR, WavEncodingFormat::Float32).0;
        std::fs::write(dir.path().join("samples/l1.wav"), w(0.4)).expect("w1");
        std::fs::write(dir.path().join("samples/l2.wav"), w(0.2)).expect("w2");
        call(serde_json::json!({
            "cmd": "load_script",
            "code": "bpm: 120\nvox = Audio()\nsong {\n    vox 1 \"samples/l1.wav\" dur: 1beat name: \"a\"\n    vox 1.3 \"samples/l2.wav\" dur: 1beat name: \"b\"\n}\n",
            "quantized": false
        }));
        let bad_empty = call(serde_json::json!({
            "cmd": "consolidate_clips",
            "track_id": ""
        }));
        assert_eq!(bad_empty["status"], "error");
        let ok_legacy = call(serde_json::json!({
            "cmd": "consolidate_clips",
            "track_id": "vox",
            "clip_ids": ["a", "b"]
        }));
        assert_ne!(ok_legacy["status"], "error", "{ok_legacy}");
        assert!(dir.path().join("audio/consolidated/vox_0b_3b.wav").exists());

        // FFI `vox = Sample("samples/vox.wav")` freeze+unfreeze preserves both `"samples/vox.wav"`
        // and bare `"vox.wav"` original PCM while purging `"audio/freeze/vox.wav"` & `"audio/freeze/vox"`.
        let vox_pcm: Vec<f32> = (0..SPB)
            .map(|i| (TAU * 520.0 * (i as f64) / f64::from(SR)).sin() as f32 * 0.45)
            .collect();
        let (vox_wav, _) = encode_wav_bytes(&vox_pcm, 1, SR, WavEncodingFormat::Float32);
        let reg_vox = call(serde_json::json!({
            "cmd": "load_custom_sample_wav",
            "sample_name": "samples/vox.wav",
            "wav_bytes": vox_wav
        }));
        assert_ne!(reg_vox["status"], "error", "{reg_vox}");
        let vox_src = "bpm: 120\nautomix: off\nvox = Sample(\"samples/vox.wav\").lpf(cutoff: 700hz)\n#a 1bar {\n    vox [C4 _ _ _]\n}\nsong {\n    #a\n}\n";
        let bare_src = "bpm: 120\nautomix: off\nvox = Sample(\"vox.wav\")\n#a 1bar {\n    vox [C4 _ _ _]\n}\nsong {\n    #a\n}\n";
        let render_left = |code: &str| -> Vec<f32> {
            let r = call(serde_json::json!({
                "cmd": "render_offline_audio",
                "code": code,
                "duration_seconds": 0.4
            }));
            r["left"]
                .as_array()
                .expect("left pcm")
                .iter()
                .map(|v| v.as_f64().expect("f") as f32)
                .collect()
        };
        let ref_full = render_left(vox_src);
        let ref_bare = render_left(bare_src);
        assert!(
            rms(&ref_full) > 0.04 && rms(&ref_bare) > 0.08,
            "full={} bare={}",
            rms(&ref_full),
            rms(&ref_bare)
        );
        call(serde_json::json!({"cmd": "load_script", "code": vox_src, "quantized": false}));
        let frz_v = call(serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {"event_kind": "freeze_track", "track_id": "vox"}
        }));
        assert_ne!(frz_v["status"], "error", "{frz_v}");
        let unf_v = call(serde_json::json!({
            "cmd": "dispatch_studio_event",
            "event": {"event_kind": "unfreeze_track", "track_id": "vox"}
        }));
        assert_ne!(unf_v["status"], "error", "{unf_v}");
        assert!(!dir.path().join("audio/freeze/vox.wav").exists());
        assert!(max_abs_diff(&ref_full, &render_left(vox_src)) < 1.0e-6);
        assert!(max_abs_diff(&ref_bare, &render_left(bare_src)) < 1.0e-6);
        for purged in ["audio/freeze/vox.wav", "audio/freeze/vox"] {
            let chk = call(serde_json::json!({
                "cmd": "load_script",
                "code": format!("bpm: 120\nt = Sample(\"{purged}\")\n#a 1bar {{\n    t [C4]\n}}\n"),
                "quantized": false
            }));
            assert!(
                chk["diagnostics"]
                    .as_array()
                    .is_some_and(|ds| !ds.is_empty()),
                "Retired freeze alias '{purged}' must not survive in FFI sample_bank: {chk}"
            );
        }

        // SAFETY: Releases handle created above exactly once.
        unsafe { tonalang::ffi::tona_studio_destroy(handle) };
    }
}
