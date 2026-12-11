//! Integration tests for track `ML.106b`:
//! - Single-pass `AudioRuntime::render_mixer_stems_single_pass` & `export_mixer_stems_single_pass`
//!   (`1×` engine pass count across 6 & 24 tracks, `< 1e-4` RMS pre-master null sum, hard-L/hard-R
//!   pan, live kick->bass sidechain ducking, sub-bus & return-send preservation, multi-tail sum,
//!   variable-BPM `MasterTempoMap`, and warm `beat_window` pre-roll).
//! - `OfflineRenderContext::render_stems_single_pass_driven` equal-power lazy `buf.pan` extraction.
//! - Bit-exact parity between `render_offline_window_streaming` and `render_offline_window` across
//!   constant and ramped BPM curves.
//! - Constant-RAM `Mp4AudioSpool` RAII cleanup on `finish()` and early `Drop`/error plus sample-exact
//!   parity between `render_offline_with_video_streaming` and `render_offline_with_video`.

use std::{
    convert::Infallible,
    fmt::Write as _,
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use audio_engine::{
    commands::{AudioCommand, RenderWire},
    graph::{
        AudioBufferPool, DataBatch, DataType, DataValue, GraphNode, NodeDefinition, NodeId,
        PortDefinition, PortType, ProcessContext,
    },
    io::{BitDepth, WavReader},
    modules::MixerNode,
    offline_renderer::{OfflineRenderContext, StemTapSpec},
};
use tona_video::{RenderedVideoFrame, VideoFileExporter, VideoRenderConfig, export::Mp4AudioSpool};
use tonalang::{
    AudioRuntime, compile,
    runtime::{
        offline_render::export_mixer_stems_single_pass,
        subsystems_and_video::{MasterTempoMap, OfflineVideoStreamConfig},
    },
    stem_export::{MixerChannelStem, classify_mixer_channel_stems},
};

const SAMPLE_RATE_48K: f32 = 48_000.0;
const SAMPLE_RATE_48K_F64: f64 = 48_000.0;
const SAMPLE_RATE_48K_U32: u32 = 48_000;
const STEREO_CHANNELS: usize = 2;
const BLOCK_FRAMES_256: usize = 256;
const NULL_SUM_RMS_TOL: f64 = 1.0e-4;

fn rms(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt()
}

fn diff_rms(a: &[f32], b: &[f32]) -> f64 {
    assert_eq!(a.len(), b.len(), "signal lengths must match for RMS diff");
    if a.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| {
            let d = f64::from(x) - f64::from(y);
            d * d
        })
        .sum();
    (sum_sq / (a.len() as f64)).sqrt()
}

fn assert_bit_exact(label: &str, actual: &[f32], expected: &[f32]) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "{label}: frame count mismatch ({} vs {})",
        actual.len(),
        expected.len()
    );
    if let Some((idx, (&a, &b))) = actual
        .iter()
        .zip(expected)
        .enumerate()
        .find(|(_, (a, b))| a.to_bits() != b.to_bits())
    {
        panic!(
            "{label}: first bit mismatch at sample {idx}: got {a} (0x{:08x}) vs expected {b} (0x{:08x})",
            a.to_bits(),
            b.to_bits()
        );
    }
}

fn count_temp_spool_artifacts(dir: &Path) -> usize {
    fs::read_dir(dir)
        .expect("read output dir")
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let s = name.to_string_lossy();
            s.ends_with(".f32le") || s.ends_with(".mux.mp4")
        })
        .count()
}

/// Deterministic test generator emitting a mono or stereo sine wave with unbaked lazy `buf.pan`
/// and `buf.gain`, recording every `process_buffer` invocation.
#[derive(Debug)]
struct LazyPanSineNode {
    freq_hz: f64,
    out_channels: usize,
    lazy_gain: f32,
    lazy_pan: f32,
    frame_cursor: u64,
    steps: Arc<AtomicUsize>,
}

impl LazyPanSineNode {
    const fn new(
        freq_hz: f64,
        out_channels: usize,
        lazy_gain: f32,
        lazy_pan: f32,
        steps: Arc<AtomicUsize>,
    ) -> Self {
        Self {
            freq_hz,
            out_channels,
            lazy_gain,
            lazy_pan,
            frame_cursor: 0,
            steps,
        }
    }
}

impl GraphNode for LazyPanSineNode {
    audio_engine::impl_graph_node_as_any!();

    fn definition(&self) -> NodeDefinition {
        NodeDefinition {
            name: String::from("LazyPanSine"),
            inputs: Vec::new(),
            outputs: vec![PortDefinition::new(
                "out",
                vec![DataType::Audio],
                PortType::Mandatory,
                "Audio out",
            )],
        }
    }

    fn is_generator(&self) -> bool {
        true
    }

    fn process_buffer(
        &mut self,
        _inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch {
        self.steps.fetch_add(1, Ordering::SeqCst);
        let mut buf = pool.get_audio_buffer(frames, self.out_channels);
        let raw = buf.as_raw_mut();
        let step = core::f64::consts::TAU * self.freq_hz / ctx.sample_rate;
        for f in 0..frames {
            let phase = step * (self.frame_cursor as f64);
            self.frame_cursor += 1;
            let s = phase.sin() as f32 * 0.5;
            if self.out_channels == 1 {
                raw[f] = s;
            } else {
                raw[f * 2] = s;
                raw[f * 2 + 1] = (phase.cos() as f32) * 0.4;
            }
        }
        buf.set_gain(self.lazy_gain);
        buf.set_pan(self.lazy_pan);
        let mut out = pool.get_data_batch(1);
        out.push(DataValue::Audio(buf));
        out
    }
}

#[test]
fn single_pass_six_track_mixer_stems_1x_passes_pan_return_and_pre_master_sum() {
    const DURATION_SECS: f32 = 1.0;

    let script = r"
bpm: 120
automix: off
out = Amplifier(gain: 1.0)

kick = Drum(#kick, gain: 0.75)
snare = PolySynth(waveform: #triangle, cutoff: 2600hz, gain: 0.45)
hat = PolySynth(waveform: #square, cutoff: 4200hz, gain: 0.35)
bass = PolySynth(waveform: #saw, cutoff: 320hz, gain: 0.55)
    .compress(sidechain: kick, ratio: 8, thresh: -26db, attack: 1ms, release: 70ms)
lead = PolySynth(waveform: #saw, cutoff: 2200hz, gain: 0.4)
space = Bus().reverb(room: 0.9, mix: 1.0)

kick [X _ X _  X _ X _]
snare [_ C4 _ C4  _ E4 _ C4]
hat [G5 G5 G5 G5  A5 G5 A5 G5]
bass [C2:2 C2:2]
lead [C4 E4 G4 B4]

mix {
    kick -1db
    snare -2db pan: -1.0
    hat -3db pan: 1.0
    bass -1db
    lead -2db space: 0db
    space 0db
}
";
    let compiled = compile(script);
    assert!(
        compiled.diagnostics.is_empty(),
        "compile diagnostics: {:?}",
        compiled.diagnostics
    );
    let graph = compiled.graph.expect("compiled graph");
    let channels = classify_mixer_channel_stems(&graph);
    let names: Vec<&str> = channels.iter().map(|c| c.channel_id.as_str()).collect();
    assert_eq!(
        names,
        vec!["bass", "hat", "kick", "lead", "snare", "space"],
        "expected 6 classified mixer stems"
    );

    // Reference single-pass pre-master render.
    let mut ref_rt = AudioRuntime::new(SAMPLE_RATE_48K);
    ref_rt.load_graph(graph.clone(), false);
    let ref_before = ref_rt.engine_pass_count();
    let (ref_l, ref_r) = ref_rt.render_offline(DURATION_SECS);
    let single_render_passes = ref_rt.engine_pass_count() - ref_before;
    assert!(single_render_passes > 0);
    assert!(rms(&ref_l) > 0.02 && rms(&ref_r) > 0.02);

    // Single-pass 6-stem bounce + simultaneous master capture + pre-master (`__user_master`) tap.
    let mut stem_rt = AudioRuntime::new(SAMPLE_RATE_48K);
    stem_rt.load_graph(graph.clone(), false);
    let mut stem_pcm: Vec<(Vec<f32>, Vec<f32>)> = vec![(Vec::new(), Vec::new()); channels.len()];
    let mut master_l = Vec::new();
    let mut master_r = Vec::new();
    let mut master_cb = |l: &[f32], r: &[f32]| -> Result<(), Infallible> {
        master_l.extend_from_slice(l);
        master_r.extend_from_slice(r);
        Ok(())
    };

    let passes_before = stem_rt.engine_pass_count();
    let rendered_frames = stem_rt
        .render_mixer_stems_single_pass(
            &channels,
            DURATION_SECS,
            None,
            |ch_idx, l, r| {
                stem_pcm[ch_idx].0.extend_from_slice(l);
                stem_pcm[ch_idx].1.extend_from_slice(r);
                Ok(())
            },
            Some(&mut master_cb),
        )
        .unwrap_or_else(|never| match never {});
    let stem_render_passes = stem_rt.engine_pass_count() - passes_before;

    assert_eq!(
        stem_render_passes, single_render_passes,
        "6-track single-pass stem export must run in 1x engine passes ({single_render_passes}), got {stem_render_passes}"
    );
    assert_eq!(rendered_frames as usize, ref_l.len());
    assert_bit_exact("simultaneous master L", &master_l, &ref_l);
    assert_bit_exact("simultaneous master R", &master_r, &ref_r);

    // Reference pre-master bus (`__user_master`, before the mandatory MasterBus safety limiter).
    let pre_master_tap = [tonalang::stem_export::MixerChannelStem {
        channel_id: String::from("__user_master"),
        tail_node_ids: vec![String::from("__user_master")],
    }];
    let mut pre_master_rt = AudioRuntime::new(SAMPLE_RATE_48K);
    pre_master_rt.load_graph(graph, false);
    let mut pre_master_l = Vec::new();
    let mut pre_master_r = Vec::new();
    pre_master_rt
        .render_mixer_stems_single_pass(
            &pre_master_tap,
            DURATION_SECS,
            None,
            |_, l, r| {
                pre_master_l.extend_from_slice(l);
                pre_master_r.extend_from_slice(r);
                Ok::<(), Infallible>(())
            },
            None,
        )
        .unwrap_or_else(|never| match never {});

    // Sum all 6 stems sample-for-sample and verify null against pre-master (< 1e-4 RMS).
    let mut sum_l = vec![0.0_f32; pre_master_l.len()];
    let mut sum_r = vec![0.0_f32; pre_master_r.len()];
    for (idx, (sl, sr)) in stem_pcm.iter().enumerate() {
        assert_eq!(
            (sl.len(), sr.len()),
            (pre_master_l.len(), pre_master_r.len()),
            "stem {idx}"
        );
        for i in 0..pre_master_l.len() {
            sum_l[i] += sl[i];
            sum_r[i] += sr[i];
        }
    }
    let err_l = diff_rms(&sum_l, &pre_master_l);
    let err_r = diff_rms(&sum_r, &pre_master_r);
    assert!(
        err_l < NULL_SUM_RMS_TOL && err_r < NULL_SUM_RMS_TOL,
        "6 single-pass stems must sum to pre-master within {NULL_SUM_RMS_TOL}: err_l={err_l:.3e}, err_r={err_r:.3e}"
    );

    // Hard-L snare (idx 4) and hard-R hat (idx 1) must preserve full stereo isolation.
    let snare_idx = names.iter().position(|&n| n == "snare").expect("snare");
    let hat_idx = names.iter().position(|&n| n == "hat").expect("hat");
    let space_idx = names.iter().position(|&n| n == "space").expect("space");
    assert!(
        rms(&stem_pcm[snare_idx].0) > 0.01 && rms(&stem_pcm[snare_idx].1) < 1.0e-4,
        "hard-left snare must be audible in L and silent in R: L={}, R={}",
        rms(&stem_pcm[snare_idx].0),
        rms(&stem_pcm[snare_idx].1)
    );
    assert!(
        rms(&stem_pcm[hat_idx].1) > 0.01 && rms(&stem_pcm[hat_idx].0) < 1.0e-4,
        "hard-right hat must be audible in R and silent in L: L={}, R={}",
        rms(&stem_pcm[hat_idx].0),
        rms(&stem_pcm[hat_idx].1)
    );
    assert!(
        rms(&stem_pcm[space_idx].0) > 1.0e-3,
        "return bus 'space' must carry live post-fader reverb from 'lead'"
    );
}

#[test]
fn single_pass_stems_preserve_sidechain_ducking_sub_bus_multi_tail_and_24_channels() {
    const DURATION_SECS: f32 = 1.0;

    let with_kick_src = r"
bpm: 120
automix: off
master: off

kick = Drum(#kick, gain: 0.95)
hat = Drum(#hat_closed, gain: 0.45)
drums = bus(kick, hat).compress(ratio: 4, thresh: -18db)
bass = PolySynth(waveform: #saw, cutoff: 260hz, sustain: 1.0, attack: 1ms, release: 50ms, gain: 0.65)
    .compress(sidechain: kick, ratio: 16, thresh: -34db, attack: 1ms, release: 90ms)

kick [X _ X _]
hat [x x x x  x x x x]
bass [C2:4]
";
    let no_kick_src = with_kick_src.replace("kick [X _ X _]", "kick [_ _ _ _]");

    let g_duck = compile(with_kick_src).graph.expect("ducked graph");
    let g_free = compile(&no_kick_src).graph.expect("unducked graph");
    let ch_duck = classify_mixer_channel_stems(&g_duck);
    let ch_free = classify_mixer_channel_stems(&g_free);
    let bass_duck_idx = ch_duck
        .iter()
        .position(|c| c.channel_id == "bass")
        .expect("bass in ducked graph");
    let drums_duck_idx = ch_duck
        .iter()
        .position(|c| c.channel_id == "drums")
        .expect("drums sub-bus in ducked graph");
    let bass_free_idx = ch_free
        .iter()
        .position(|c| c.channel_id == "bass")
        .expect("bass in free graph");

    let mut duck_stems = vec![Vec::<f32>::new(); ch_duck.len()];
    let mut rt_duck = AudioRuntime::new(SAMPLE_RATE_48K);
    rt_duck.load_graph(g_duck.clone(), false);
    rt_duck
        .render_mixer_stems_single_pass(
            &ch_duck,
            DURATION_SECS,
            None,
            |idx, l, _| {
                duck_stems[idx].extend_from_slice(l);
                Ok::<(), Infallible>(())
            },
            None,
        )
        .unwrap_or_else(|never| match never {});

    let mut free_stems = vec![Vec::<f32>::new(); ch_free.len()];
    let mut rt_free = AudioRuntime::new(SAMPLE_RATE_48K);
    rt_free.load_graph(g_free, false);
    rt_free
        .render_mixer_stems_single_pass(
            &ch_free,
            DURATION_SECS,
            None,
            |idx, l, _| {
                free_stems[idx].extend_from_slice(l);
                Ok::<(), Infallible>(())
            },
            None,
        )
        .unwrap_or_else(|never| match never {});

    // Compare bass RMS during kick transient window [10 ms .. 100 ms] (samples 480..4800).
    let duck_win_rms = rms(&duck_stems[bass_duck_idx][480..4_800]);
    let free_win_rms = rms(&free_stems[bass_free_idx][480..4_800]);
    assert!(
        duck_win_rms < free_win_rms * 0.72,
        "live kick sidechain must measurably duck bass stem: ducked={duck_win_rms:.4} vs unducked={free_win_rms:.4}"
    );
    assert!(
        rms(&duck_stems[drums_duck_idx]) > 0.02,
        "drums sub-bus stem must be audible"
    );

    // Multi-tail MixerChannelStem summing both `drums` and `bass` tails must equal pointwise sum.
    let combined = [MixerChannelStem {
        channel_id: String::from("rhythm_group"),
        tail_node_ids: ch_duck[drums_duck_idx]
            .tail_node_ids
            .iter()
            .chain(ch_duck[bass_duck_idx].tail_node_ids.iter())
            .cloned()
            .collect(),
    }];
    assert!(combined[0].tail_node_ids.len() >= 2);
    let mut combined_l = Vec::new();
    let mut rt_multi = AudioRuntime::new(SAMPLE_RATE_48K);
    rt_multi.load_graph(g_duck, false);
    rt_multi
        .render_mixer_stems_single_pass(
            &combined,
            DURATION_SECS,
            None,
            |_, l, _| {
                combined_l.extend_from_slice(l);
                Ok::<(), Infallible>(())
            },
            None,
        )
        .unwrap_or_else(|never| match never {});
    let expected_sum: Vec<f32> = duck_stems[drums_duck_idx]
        .iter()
        .zip(&duck_stems[bass_duck_idx])
        .map(|(&a, &b)| a + b)
        .collect();
    assert!(
        diff_rms(&combined_l, &expected_sum) < 1.0e-6,
        "multi-tail stem must equal exact sum of constituent tail nodes"
    );

    // 24-channel mixer scale test: strictly 1x engine passes (not 24x).
    let mut script_24 = String::from(
        r#"bpm: 120
automix: off
master: off
"#,
    );
    for idx in 0..24_usize {
        writeln!(
            script_24,
            r#"ch{idx:02} = PolySynth(waveform: #sine, gain: 0.04)
ch{idx:02} > out
ch{idx:02} [C4 E4]"#
        )
        .expect("append channel script");
    }
    let g24 = compile(&script_24).graph.expect("24-channel graph");
    let ch24 = classify_mixer_channel_stems(&g24);
    assert_eq!(ch24.len(), 24);

    let mut ref24 = AudioRuntime::new(SAMPLE_RATE_48K);
    ref24.load_graph(g24.clone(), false);
    let b0 = ref24.engine_pass_count();
    let (ref24_l, _ref24_r) = ref24.render_offline(0.25);
    assert_eq!(ref24_l.len(), 12_000);
    let one_pass_24 = ref24.engine_pass_count() - b0;

    let mut stem24 = AudioRuntime::new(SAMPLE_RATE_48K);
    stem24.load_graph(g24, false);
    let s0 = stem24.engine_pass_count();
    stem24
        .render_mixer_stems_single_pass(&ch24, 0.25, None, |_, _, _| Ok::<(), Infallible>(()), None)
        .unwrap_or_else(|never| match never {});
    assert_eq!(
        stem24.engine_pass_count() - s0,
        one_pass_24,
        "24-channel stem bounce must execute in strictly 1x engine passes"
    );
}

#[test]
fn export_mixer_stems_single_pass_variable_bpm_and_warm_beat_window() {
    let script = r"
bpm: 96
automix: off
out = Amplifier(gain: 1.0)

kick = Drum(#kick, gain: 0.65)
snare = Drum(#snare, gain: 0.5)
hat = Drum(#hat_closed, gain: 0.4)
bass = PolySynth(waveform: #saw, cutoff: 340hz, gain: 0.45)
pad = PolySynth(waveform: #triangle, cutoff: 1800hz, release: 1.2, gain: 0.35).reverb(mix: 0.55, room: 0.88)
lead = PolySynth(waveform: #saw, cutoff: 2600hz, gain: 0.35)

#intro 1bar {
    bpm 96 -> 144
    kick [X _ X _]
    snare [_ X _ X]
    hat [x x x x]
    bass [C2 E2 G2 B2]
    pad [Cm7:4]
    lead [C4 E4 G4 C5]
}

#drop 1bar {
    bpm 144 -> 108
    kick [X _ X _]
    snare [_ X _ X]
    hat [x x x x]
    bass [F2 G2 A2 C3]
    pad [_:4]
    lead [F4 A4 C5 E5]
}

song {
    #intro
    #drop
}
";
    let graph = compile(script).graph.expect("variable-BPM graph");
    let tempo_map = MasterTempoMap::from_graph(&graph);
    assert!(
        !tempo_map.is_constant(),
        "tempo map must reflect BPM ramp automation"
    );

    let expected_secs = tempo_map.duration_secs_between(4.0, 8.0);
    let expected_frames = (expected_secs * SAMPLE_RATE_48K_F64).round() as usize;

    // Reference pre-master window render over `[4.0, 8.0]` with `2.0`-beat warm pre-roll
    // (tapping `__user_master`, before the mandatory terminal MasterBus safety limiter).
    let pre_master_tap = [tonalang::stem_export::MixerChannelStem {
        channel_id: String::from("__user_master"),
        tail_node_ids: vec![String::from("__user_master")],
    }];
    let mut ref_win = AudioRuntime::new(SAMPLE_RATE_48K);
    ref_win.load_graph(graph.clone(), false);
    let mut ref_win_l = Vec::new();
    let mut ref_win_r = Vec::new();
    ref_win
        .render_mixer_stems_single_pass(
            &pre_master_tap,
            0.0,
            Some((4.0, 8.0, 2.0)),
            |_, l, r| {
                ref_win_l.extend_from_slice(l);
                ref_win_r.extend_from_slice(r);
                Ok::<(), Infallible>(())
            },
            None,
        )
        .unwrap_or_else(|never| match never {});
    assert_eq!(ref_win_l.len(), expected_frames);

    // Export 6 stems in 1 line via `export_mixer_stems_single_pass` with warm beat_window.
    let warm_dir = tempfile::tempdir().expect("warm stems dir");
    let cold_dir = tempfile::tempdir().expect("cold stems dir");
    let warm_reports = export_mixer_stems_single_pass(
        &graph,
        warm_dir.path(),
        0.0,
        SAMPLE_RATE_48K,
        BitDepth::Float32,
        Some((4.0, 8.0, 2.0)),
    )
    .expect("warm single-pass stem export");
    let cold_reports = export_mixer_stems_single_pass(
        &graph,
        cold_dir.path(),
        0.0,
        SAMPLE_RATE_48K,
        BitDepth::Float32,
        Some((4.0, 8.0, 0.0)),
    )
    .expect("cold single-pass stem export");

    assert_eq!(warm_reports.len(), 6);
    assert_eq!(cold_reports.len(), 6);

    let mut sum_l = vec![0.0_f32; expected_frames];
    let mut sum_r = vec![0.0_f32; expected_frames];
    let mut warm_pad_head_rms = 0.0_f64;
    let mut cold_pad_head_rms = 0.0_f64;

    for (name, path, levels) in &warm_reports {
        assert!(path.is_file(), "missing exported stem {}", path.display());
        assert!(levels.sample_peak_dbfs.is_finite());
        let reader = WavReader::open(path.to_str().expect("utf8")).expect("read stem wav");
        assert_eq!(reader.sample_rate, SAMPLE_RATE_48K_U32);
        assert_eq!(reader.channels, STEREO_CHANNELS as u16);
        let interleaved = reader.read_samples();
        assert_eq!(interleaved.len(), expected_frames * STEREO_CHANNELS);
        for (i, [l, r]) in interleaved
            .as_chunks::<STEREO_CHANNELS>()
            .0
            .iter()
            .enumerate()
        {
            sum_l[i] += *l;
            sum_r[i] += *r;
        }
        if name == "pad" {
            let head_l: Vec<f32> = interleaved
                .as_chunks::<STEREO_CHANNELS>()
                .0
                .iter()
                .take(4_800)
                .map(|[l, _]| *l)
                .collect();
            warm_pad_head_rms = rms(&head_l);
        }
    }
    for (name, path, _) in &cold_reports {
        if name == "pad" {
            let interleaved = WavReader::open(path.to_str().expect("utf8"))
                .expect("read cold pad")
                .read_samples();
            let head_l: Vec<f32> = interleaved
                .as_chunks::<STEREO_CHANNELS>()
                .0
                .iter()
                .take(4_800)
                .map(|[l, _]| *l)
                .collect();
            cold_pad_head_rms = rms(&head_l);
        }
    }

    assert!(
        warm_pad_head_rms > cold_pad_head_rms + 1.0e-3,
        "warm pre-roll must preserve intro pad reverb tail across beat 4.0: warm={warm_pad_head_rms:.5} vs cold={cold_pad_head_rms:.5}"
    );
    assert!(
        diff_rms(&sum_l, &ref_win_l) < NULL_SUM_RMS_TOL
            && diff_rms(&sum_r, &ref_win_r) < NULL_SUM_RMS_TOL,
        "variable-BPM warm-window stems must sum to pre-master window within {NULL_SUM_RMS_TOL}"
    );
}

#[test]
fn driven_offline_context_applies_equal_power_lazy_pan_in_single_pass() {
    const TOTAL_FRAMES: u64 = 2_048;
    let mut ctx = OfflineRenderContext::new(SAMPLE_RATE_48K_F64, STEREO_CHANNELS);

    let mono_l_steps = Arc::new(AtomicUsize::new(0));
    let mono_c_steps = Arc::new(AtomicUsize::new(0));
    let stereo_r_steps = Arc::new(AtomicUsize::new(0));

    let mono_l_id = NodeId::new();
    let mono_c_id = NodeId::new();
    let stereo_r_id = NodeId::new();
    let mixer_id = NodeId::new();

    let mut mixer = MixerNode::default();
    mixer.gains[0] = 1.0;
    mixer.gains[1] = 1.0;
    mixer.gains[2] = 1.0;
    mixer.master_gain = 1.0;
    let mdef = mixer.definition();
    let p0 = mdef
        .inputs
        .iter()
        .position(|p| p.name == "in0")
        .expect("in0");
    let p1 = mdef
        .inputs
        .iter()
        .position(|p| p.name == "in1")
        .expect("in1");
    let p2 = mdef
        .inputs
        .iter()
        .position(|p| p.name == "in2")
        .expect("in2");

    ctx.state.handle_command(AudioCommand::SpawnNode(
        mono_l_id,
        Box::new(LazyPanSineNode::new(
            220.0,
            1,
            0.8,
            -1.0,
            mono_l_steps.clone(),
        )),
    ));
    ctx.state.handle_command(AudioCommand::SpawnNode(
        mono_c_id,
        Box::new(LazyPanSineNode::new(
            440.0,
            1,
            0.8,
            0.0,
            mono_c_steps.clone(),
        )),
    ));
    ctx.state.handle_command(AudioCommand::SpawnNode(
        stereo_r_id,
        Box::new(LazyPanSineNode::new(
            660.0,
            2,
            0.7,
            1.0,
            stereo_r_steps.clone(),
        )),
    ));
    ctx.state
        .handle_command(AudioCommand::SpawnNode(mixer_id, Box::new(mixer)));
    ctx.state
        .handle_command(AudioCommand::SetMasterOutput(Some(mixer_id)));
    ctx.state.topology_wires = [(mono_l_id, p0), (mono_c_id, p1), (stereo_r_id, p2)]
        .into_iter()
        .map(|(source, target_port)| RenderWire {
            source,
            source_port: 0,
            target: mixer_id,
            target_port,
            feedback: false,
        })
        .collect();
    ctx.state.handle_command(AudioCommand::ForceRebuild);

    let make_spec = |stem_id: &str, tap_node_id: NodeId| StemTapSpec {
        stem_id: String::from(stem_id),
        tap_node_id,
        output_port: 0,
        apply_fader: true,
        pre_fader_node_id: None,
        target_sample_rate: None,
        limiter_ceiling: None,
    };
    let specs = [
        make_spec("mono_hard_l", mono_l_id),
        make_spec("mono_center", mono_c_id),
        make_spec("stereo_hard_r", stereo_r_id),
    ];

    let mut before_calls = 0_usize;
    let mut captured: Vec<Vec<f32>> = vec![Vec::new(); specs.len()];
    let results = ctx
        .render_stems_single_pass_driven(
            &specs,
            TOTAL_FRAMES,
            BLOCK_FRAMES_256,
            None,
            |state, offset, frames| {
                assert_eq!(offset, (before_calls * BLOCK_FRAMES_256) as u64);
                assert_eq!(frames, BLOCK_FRAMES_256);
                state.transport.position_samples = offset as i64;
                before_calls += 1;
            },
            |idx, samples| {
                captured[idx].extend_from_slice(samples);
                Ok::<(), Infallible>(())
            },
        )
        .unwrap_or_else(|never| match never {});

    let expected_blocks = (TOTAL_FRAMES as usize) / BLOCK_FRAMES_256;
    assert_eq!(before_calls, expected_blocks);
    assert_eq!(mono_l_steps.load(Ordering::SeqCst), expected_blocks);
    assert_eq!(mono_c_steps.load(Ordering::SeqCst), expected_blocks);
    assert_eq!(stereo_r_steps.load(Ordering::SeqCst), expected_blocks);
    assert_eq!(results.len(), 3);

    let split_lr = |interleaved: &[f32]| -> (Vec<f32>, Vec<f32>) {
        interleaved
            .as_chunks::<STEREO_CHANNELS>()
            .0
            .iter()
            .map(|[l, r]| (*l, *r))
            .unzip()
    };

    // Mono hard-L: full 0.4 peak on L, ~0 on R.
    let (ml_l, ml_r) = split_lr(&captured[0]);
    assert!(rms(&ml_l) > 0.25 && rms(&ml_r) < 1.0e-4);

    // Mono center: equal-power cos(pi/4) == sin(pi/4) (-3 dB relative to hard-L).
    let (mc_l, mc_r) = split_lr(&captured[1]);
    assert!(diff_rms(&mc_l, &mc_r) < 1.0e-4);
    let ratio = rms(&mc_l) / rms(&ml_l);
    assert!(
        (ratio - f64::from(core::f32::consts::FRAC_1_SQRT_2)).abs() < 5.0e-3,
        "mono center stem must be equal-power (1/sqrt(2)) relative to hard-left, got {ratio}"
    );

    // Stereo hard-R: L attenuated to ~0, R scaled by SQRT_2 * 0.7 * 0.4 / sqrt(2) == 0.28 RMS.
    let (sr_l, sr_r) = split_lr(&captured[2]);
    assert!(rms(&sr_l) < 1.0e-4 && (rms(&sr_r) - 0.28).abs() < 1.0e-2);
}

#[test]
fn render_offline_window_streaming_is_bit_identical_to_render_offline_window() {
    const UNALIGNED_CHUNK_FRAMES: usize = 777;

    let constant_bpm_script = r"
bpm: 128
kick = Drum(#kick, gain: 0.7)
pad = PolySynth(waveform: #saw, cutoff: 1800hz, release: 0.9, gain: 0.35).reverb(mix: 0.4, room: 0.85)
lead = PolySynth(waveform: #triangle, cutoff: 2600hz, gain: 0.3).delay(time: 0.25, feedback: 0.4, mix: 0.3)
kick [X _ X _  X _ X _]
pad [Cm7:4 Fm7:4]
lead [C4 Eb4 G4 Bb4  Ab4 G4 F4 Eb4]
";

    let ramped_bpm_script = r"
bpm: 92
kick = Drum(#kick, gain: 0.7)
bass = PolySynth(waveform: #saw, cutoff: 420hz, gain: 0.45)
pad = PolySynth(waveform: #saw, cutoff: 1600hz, release: 1.0, gain: 0.3).reverb(mix: 0.45, room: 0.86)

#a 1bar {
    bpm 92 -> 152
    kick [X _ X _]
    bass [C2 Eb2 G2 Bb2]
    pad [Cm7:4]
}

#b 1bar {
    bpm 152 -> 104
    kick [X _ X _]
    bass [F2 Ab2 C3 Eb3]
    pad [Fm7:4]
}

song {
    #a
    #b
}
";

    for (label, script, start, end, warm_tail) in [
        ("constant_bpm_warm", constant_bpm_script, 4.0, 8.0, 2.0),
        ("constant_bpm_origin", constant_bpm_script, 0.0, 4.0, 0.0),
        ("ramped_bpm_warm", ramped_bpm_script, 4.0, 8.0, 3.0),
        ("ramped_bpm_cold", ramped_bpm_script, 4.0, 8.0, 0.0),
    ] {
        let graph = compile(script).graph.expect("compiled window graph");

        let mut mem_rt = AudioRuntime::new(SAMPLE_RATE_48K);
        mem_rt.load_graph(graph.clone(), false);
        let (mem_l, mem_r) = mem_rt.render_offline_window(start, end, warm_tail);
        assert!(rms(&mem_l) > 1.0e-3, "{label} should be audible");

        let mut stream_rt = AudioRuntime::new(SAMPLE_RATE_48K);
        stream_rt.load_graph(graph, false);
        let mut stream_l = Vec::new();
        let mut stream_r = Vec::new();
        let frames = stream_rt
            .render_offline_window_streaming(
                start,
                end,
                warm_tail,
                UNALIGNED_CHUNK_FRAMES,
                |l, r| {
                    stream_l.extend_from_slice(l);
                    stream_r.extend_from_slice(r);
                    Ok::<(), Infallible>(())
                },
            )
            .unwrap_or_else(|never| match never {});

        assert_eq!(frames as usize, mem_l.len(), "{label}: frame count");
        assert_bit_exact(&format!("{label} L"), &stream_l, &mem_l);
        assert_bit_exact(&format!("{label} R"), &stream_r, &mem_r);
    }
}

#[test]
fn streaming_video_export_sample_exact_and_mp4_audio_spool_raii_cleanup() {
    let dir = tempfile::tempdir().expect("temp video dir");

    // 1. Direct Mp4AudioSpool + VideoFileExporter cleanup on finish() and early Drop.
    let raw_mp4 = dir.path().join("direct_spool.mp4");
    let cfg = VideoRenderConfig {
        width: 64,
        height: 36,
        fps: 12.0,
        ..VideoRenderConfig::default()
    };
    let dropped_spool_path = {
        let mut spool =
            Mp4AudioSpool::create_unique_for(&raw_mp4, SAMPLE_RATE_48K_U32).expect("create spool");
        spool
            .push_stereo_chunk(&[0.25_f32; 256], &[-0.25_f32; 256])
            .expect("push chunk");
        assert_eq!(spool.frames_written(), 256);
        let p = spool.path().to_path_buf();
        assert!(p.is_file());
        p
    };
    assert!(
        !dropped_spool_path.exists(),
        "early Drop must close and unlink .f32le spool"
    );

    {
        let mut exporter = VideoFileExporter::from_path(&raw_mp4, cfg).expect("open mp4 exporter");
        let mut frame = RenderedVideoFrame::new(64, 36);
        frame.yuv420_y.fill(90);
        frame.yuv420_u.fill(128);
        frame.yuv420_v.fill(128);
        for i in 0..4_u64 {
            frame.frame_index = i;
            exporter.write_frame(&frame).expect("write frame");
        }
        for b in 0..16_u32 {
            let phase = (b as f32) * 0.2;
            let l = [phase.sin() * 0.4; 256];
            let r = [phase.cos() * 0.4; 256];
            exporter
                .push_stereo_audio_chunk(&l, &r, SAMPLE_RATE_48K_U32)
                .expect("stream audio chunk");
        }
        assert_eq!(count_temp_spool_artifacts(dir.path()), 1);
        let written = exporter.finish().expect("finish mp4");
        assert_eq!(written, 4);
    }
    assert_eq!(
        count_temp_spool_artifacts(dir.path()),
        0,
        "normal finish() must remove all .f32le/.mux.mp4 temporary files"
    );
    let mp4_bytes = fs::read(&raw_mp4).expect("read direct mp4");
    assert!(mp4_bytes.len() > 256 && mp4_bytes.windows(4).any(|w| w == b"ftyp"));

    // 2. Full AudioRuntime::render_offline_with_video_streaming vs render_offline_with_video parity
    //    plus early callback error cleanup.
    let script = r"
bpm: 120
kick = Drum(#kick, gain: 0.75)
lead = PolySynth(waveform: #saw, cutoff: 2400hz, gain: 0.45)
kick [X _ X _]
lead [C4 E4 G4 C5]
";
    let graph = compile(script).graph.expect("video test graph");

    let legacy_mp4 = dir.path().join("legacy.mp4");
    let stream_mp4 = dir.path().join("streamed.mp4");
    let abort_mp4 = dir.path().join("aborted.mp4");

    let mut rt_legacy = AudioRuntime::new(SAMPLE_RATE_48K);
    rt_legacy.load_graph(graph.clone(), false);
    let legacy_res =
        rt_legacy.render_offline_with_video(0.5, &legacy_mp4, (96, 54), 12.0, None, false);
    let (legacy_l, legacy_r, legacy_vframes) = match legacy_res {
        Ok(ok) => ok,
        Err(err) if err.contains("Failed to initialize GPU video renderer") => {
            // Headless environment without Vulkan/wgpu ICD — direct Mp4AudioSpool & container
            // checks above already ran unconditionally.
            return;
        }
        Err(err) => panic!("render_offline_with_video failed unexpectedly: {err}"),
    };

    let mut rt_stream = AudioRuntime::new(SAMPLE_RATE_48K);
    rt_stream.load_graph(graph.clone(), false);
    let mut streamed_l = Vec::new();
    let mut streamed_r = Vec::new();
    let mut max_callback_block = 0_usize;
    let stream_vframes = rt_stream
        .render_offline_with_video_streaming(
            OfflineVideoStreamConfig {
                duration_secs: 0.5,
                video_path: &stream_mp4,
                resolution: (96, 54),
                fps: 12.0,
                preset_override: None,
                enable_external_io: false,
            },
            |l, r| {
                max_callback_block = max_callback_block.max(l.len());
                streamed_l.extend_from_slice(l);
                streamed_r.extend_from_slice(r);
                Ok(())
            },
        )
        .expect("render_offline_with_video_streaming succeeds");

    assert_eq!((stream_vframes, u64::from(legacy_vframes)), (6, 6));
    assert_eq!(max_callback_block, BLOCK_FRAMES_256);
    assert_bit_exact("video streaming L", &streamed_l, &legacy_l);
    assert_bit_exact("video streaming R", &streamed_r, &legacy_r);
    let streamed_mp4_bytes = fs::read(&stream_mp4).expect("read streamed mp4");
    assert!(
        streamed_mp4_bytes.len() > 256
            && streamed_mp4_bytes.windows(4).any(|w| w == b"ftyp")
            && streamed_mp4_bytes.windows(4).any(|w| w == b"moov")
    );
    assert_eq!(count_temp_spool_artifacts(dir.path()), 0);

    // 3. Simulated mid-stream sink failure cleans up `.f32le` spool and restores runtime state.
    let mut rt_abort = AudioRuntime::new(SAMPLE_RATE_48K);
    rt_abort.load_graph(graph, false);
    let mut seen_blocks = 0_usize;
    let abort_cfg = OfflineVideoStreamConfig {
        duration_secs: 0.5,
        video_path: &abort_mp4,
        resolution: (96, 54),
        fps: 12.0,
        preset_override: None,
        enable_external_io: false,
    };
    let abort_err = rt_abort
        .render_offline_with_video_streaming(abort_cfg, |_, _| {
            seen_blocks += 1;
            if seen_blocks == 3 {
                Err(String::from("simulated audio sink error"))
            } else {
                Ok(())
            }
        })
        .expect_err("expected early sink error");
    assert_eq!(abort_err, "simulated audio sink error");
    assert_eq!(seen_blocks, 3);
    assert!(!rt_abort.is_running);
    assert!(rt_abort.enable_spectrum);
    assert_eq!(
        count_temp_spool_artifacts(dir.path()),
        0,
        "early error in render_offline_with_video_streaming must unlink Mp4AudioSpool temp file"
    );
}
