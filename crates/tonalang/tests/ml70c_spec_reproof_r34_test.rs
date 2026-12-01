//! `ML.70c` Round-34 Gate R regression suite covering `R34-F01` .. `R34-F07`:
//! - `R34-F01`: `SamplerNode` `volume` port and parameter `max = 4.0` (up to `+12 dB`), allowing
//!   positive dB `gain:` boosts (`+3db`, `+6db`) in `Sample(...)`, `Audio(...)`, and slice locks.
//! - `R34-F02`: `.bpf(..., type: #ladder | #svf)` and `.notch(..., type: #ladder | #svf)` preserve
//!   their bandpass (`2.0`) and notch (`3.0`) response families while switching filter modules and
//!   resolving multi-stage `track.bpf#N` / `track.notch` selectors cleanly.
//! - `R34-F03`: `#section`-level `Audio()` clip `fade_out:` schedules a post-clip `CURVE_STEP`
//!   baseline gain restore so subsequent clips/sections are not muted.
//! - `R34-F04`: `Evaluator::resolve_sample_or_emit_diagnostic` walks `source_dir_stack` and
//!   workspace ancestors so `compile_file` on `tracks/<lane>.tona` and aliased `use` imports finds
//!   `<ws>/audio/<sample>.wav` independently of process `cwd`.
//! - `R34-F05`: Headless in-memory `explode_into_lane_files` excludes `MissingSampleFile` so
//!   multi-track songs referencing project-relative `Sample("...")` split and rejoin cleanly.
//! - `R34-F06`: `explode_into_lane_files` -> `join_lane_files` preserves interleaved `mix {}` row
//!   ordering (`main.tona` drum/bus rows + `tracks/*.tona` lane rows) and canonical group spacing.
//! - `R34-F07`: `tona_fmt_fix` rewrites space-separated `[Note vel]` pairs inside nested
//!   `[[Eb2 0.76] [Gb2 0.72]]` to `Note@vel` without altering numeric step arrays (`[0 0.8]`) or
//!   string literals.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Mutex,
};

use tonalang::{
    compile, compile_file,
    formatter::{tona_fmt, tona_fmt_fix},
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
    workspace::{add_lane, explode_into_lane_files, join_lane_files},
};

static CWD_LOCK: Mutex<()> = Mutex::new(());

const SR_48K: f32 = 48_000.0;
const FRAMES_QUARTER_BEAT_120BPM_48K: usize = 6_000;
const FRAMES_ONE_BEAT_120BPM_48K: usize = 24_000;
const FRAMES_TWO_BEATS_120BPM_48K: usize = 48_000;
const FRAMES_FOUR_BEATS_120BPM_48K: usize = 96_000;
const INNER_EDGE_SKIP_FRAMES: usize = 1_200;

const WAV_CHANNELS_STEREO: u16 = 2;
const WAV_BITS_PER_SAMPLE_16: u16 = 16;
const WAV_BYTES_PER_BYTE: u16 = 8;
const WAV_RIFF_HEADER_EXTRA_BYTES: u32 = 36;
const WAV_HEADER_TOTAL_BYTES: usize = 44;
const WAV_FMT_CHUNK_SIZE_PCM: u32 = 16;
const WAV_AUDIO_FORMAT_PCM: u16 = 1;
const WAV_PEAK_AMPLITUDE_I16: f32 = 10_000.0;
const WAV_SAMPLE_RATE_48K: u32 = 48_000;

const EXPECTED_SAMPLER_MAX_VOLUME: f32 = 4.0;
const PARAM_TOL_F32: f32 = 1.0e-5;
const FILTER_TYPE_BANDPASS: f64 = 2.0;
const FILTER_TYPE_NOTCH: f64 = 3.0;
const FILTER_TYPE_TOL: f64 = 0.05;
const EXPECTED_BPF_STAGE_COUNT: usize = 2;
const EXPECTED_TOTAL_FILTER_STAGES: usize = 3;

const MIN_AUDIBLE_RMS: f32 = 1.0e-3;
const PLUS_3DB_GAIN_RATIO_MIN: f32 = 1.33;
const PLUS_3DB_GAIN_RATIO_MAX: f32 = 1.50;
const PLUS_6DB_GAIN_RATIO_MIN: f32 = 1.88;
const PLUS_6DB_GAIN_RATIO_MAX: f32 = 2.12;
const FADE_EDGE_ATTEN_MAX_RATIO: f32 = 0.65;
const POST_FADE_RECOVERY_MIN_RATIO: f32 = 0.85;

const TONE_440HZ: f32 = 440.0;
const TONE_660HZ: f32 = 660.0;

struct CwdRestoreGuard {
    previous: PathBuf,
}

impl Drop for CwdRestoreGuard {
    fn drop(&mut self) {
        std::env::set_current_dir(&self.previous).expect("restore working directory");
    }
}

#[must_use]
fn compile_clean_graph(source: &str) -> CompiledGraph {
    let res = compile(source);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} {:?}: {}", d.line, d.column, d.code, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected 0 errors and 0 warnings, got: {issues:?}\n--- SOURCE ---\n{source}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph"))
}

#[must_use]
fn compile_file_clean_graph(path: &Path) -> CompiledGraph {
    let res = compile_file(path);
    let issues: Vec<String> = res
        .diagnostics
        .iter()
        .filter(|d| {
            d.severity == SEVERITY_ERROR
                || (d.severity == SEVERITY_WARNING && !d.message.contains("W011:"))
        })
        .map(|d| format!("L{}:C{} {:?}: {}", d.line, d.column, d.code, d.message))
        .collect();
    assert!(
        issues.is_empty(),
        "Expected 0 errors and 0 warnings for `{}`, got: {issues:?}",
        path.display()
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected compiled graph for `{}`", path.display()))
}

#[must_use]
fn slice_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

#[must_use]
fn stereo_rms(stereo: &(Vec<f32>, Vec<f32>)) -> f32 {
    slice_rms(&stereo.0).max(slice_rms(&stereo.1))
}

fn render_stereo_finite(graph: CompiledGraph, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(graph, false);
    rt.play();
    let stereo = rt.process_block(frames);
    assert!(
        stereo.0.iter().chain(&stereo.1).all(|s| s.is_finite()),
        "Rendered stereo buffer contained non-finite samples"
    );
    stereo
}

fn write_pcm_stereo_wav(path: &Path, frames: &[(i16, i16)]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create wav parent directory");
    }
    let block_align: u16 = WAV_CHANNELS_STEREO * (WAV_BITS_PER_SAMPLE_16 / WAV_BYTES_PER_BYTE);
    let byte_rate: u32 = WAV_SAMPLE_RATE_48K * u32::from(block_align);
    let data_bytes: u32 = (frames.len() * usize::from(block_align)) as u32;
    let riff_size: u32 = WAV_RIFF_HEADER_EXTRA_BYTES + data_bytes;

    let mut bytes = Vec::with_capacity(WAV_HEADER_TOTAL_BYTES + (data_bytes as usize));
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&riff_size.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&WAV_FMT_CHUNK_SIZE_PCM.to_le_bytes());
    bytes.extend_from_slice(&WAV_AUDIO_FORMAT_PCM.to_le_bytes());
    bytes.extend_from_slice(&WAV_CHANNELS_STEREO.to_le_bytes());
    bytes.extend_from_slice(&WAV_SAMPLE_RATE_48K.to_le_bytes());
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&block_align.to_le_bytes());
    bytes.extend_from_slice(&WAV_BITS_PER_SAMPLE_16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_bytes.to_le_bytes());
    for &(left, right) in frames {
        bytes.extend_from_slice(&left.to_le_bytes());
        bytes.extend_from_slice(&right.to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write pcm stereo wav fixture");
}

fn write_sine_wav(path: &Path, freq_hz: f32, total_frames: usize) {
    let mut frames = Vec::with_capacity(total_frames);
    for idx in 0..total_frames {
        let phase = (idx as f32) * freq_hz * core::f32::consts::TAU / (WAV_SAMPLE_RATE_48K as f32);
        let sample = (phase.sin() * WAV_PEAK_AMPLITUDE_I16) as i16;
        frames.push((sample, sample));
    }
    write_pcm_stereo_wav(path, &frames);
}

#[test]
fn r34_f01_sampler_positive_db_gain_boost_in_constructors_locks_and_modulation() {
    let vol_def = tonalang::audio_engine_bridge::module_registry()
        .get_parameter_definition("Sampler", "volume")
        .expect("Sampler volume parameter definition");
    assert!(
        (vol_def.max - EXPECTED_SAMPLER_MAX_VOLUME).abs() <= PARAM_TOL_F32,
        "Expected Sampler `volume` max == {EXPECTED_SAMPLER_MAX_VOLUME}, got {}",
        vol_def.max
    );

    let tmp = tempfile::tempdir().expect("create r34_f01 tempdir");
    let ws = tmp.path();
    write_sine_wav(
        &ws.join("audio/tone.wav"),
        TONE_440HZ,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let base_vs = ws.join("base.tona");
    std::fs::write(
        &base_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         brk = Sample(\"tone.wav\", attack: 1ms, release: 5ms).slice(4)\n\
         #s 1bar { brk [0:4 1:4 2:4 3:4] }\n\
         song { #s }\n",
    )
    .expect("write base.tona");
    let base_stereo = render_stereo_finite(
        compile_file_clean_graph(&base_vs),
        FRAMES_ONE_BEAT_120BPM_48K,
    );
    let base_rms = slice_rms(&base_stereo.0[INNER_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K]);
    assert!(
        base_rms > MIN_AUDIBLE_RMS,
        "Baseline Sampler must be audible"
    );

    let boost_vs = ws.join("boost.tona");
    std::fs::write(
        &boost_vs,
        "bpm: 120\nseed: 41\nmastering: #raw\nautomix: off\n\
         brk = Sample(\"tone.wav\", attack: 1ms, release: 5ms).slice([0.0, 0.25, 0.5, 0.75], choke: true)\n\
         #s 1bar {\n\
             brk [0(gain: +3db):4 1.rev(pan: choose([-1.0, 1.0], [0.5, 0.5]), gain: +6db):4 2:4 3:4]\n\
         }\n\
         song { #s }\n",
    )
    .expect("write boost.tona");
    let boost_stereo = render_stereo_finite(
        compile_file_clean_graph(&boost_vs),
        FRAMES_TWO_BEATS_120BPM_48K,
    );
    let step0_rms = slice_rms(&boost_stereo.0[INNER_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K]);
    let step1_l = slice_rms(
        &boost_stereo.0
            [FRAMES_ONE_BEAT_120BPM_48K + INNER_EDGE_SKIP_FRAMES..FRAMES_TWO_BEATS_120BPM_48K],
    );
    let step1_r = slice_rms(
        &boost_stereo.1
            [FRAMES_ONE_BEAT_120BPM_48K + INNER_EDGE_SKIP_FRAMES..FRAMES_TWO_BEATS_120BPM_48K],
    );
    let step1_eq_rms = step1_l.hypot(step1_r) * core::f32::consts::FRAC_1_SQRT_2;
    let ratio_3db = step0_rms / base_rms;
    let ratio_6db = step1_eq_rms / base_rms;
    assert!(
        (PLUS_3DB_GAIN_RATIO_MIN..=PLUS_3DB_GAIN_RATIO_MAX).contains(&ratio_3db),
        "Expected `+3db` slice lock gain ~1.4125x, got {ratio_3db:.4}"
    );
    assert!(
        (PLUS_6DB_GAIN_RATIO_MIN..=PLUS_6DB_GAIN_RATIO_MAX).contains(&ratio_6db),
        "Expected `+6db` `.rev` slice lock gain ~1.9953x, got {ratio_6db:.4}"
    );

    let audio_boost_vs = ws.join("audio_boost.tona");
    std::fs::write(
        &audio_boost_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         vox = Audio(gain: +3db)\n\
         #s 2beats { vox \"tone.wav\" }\n\
         song { #s }\n",
    )
    .expect("write audio_boost.tona");
    let audio_boost_stereo = render_stereo_finite(
        compile_file_clean_graph(&audio_boost_vs),
        FRAMES_ONE_BEAT_120BPM_48K,
    );
    assert!(stereo_rms(&audio_boost_stereo) > MIN_AUDIBLE_RMS);
}

#[test]
fn r34_f02_bpf_and_notch_preserve_response_family_across_ladder_and_svf_topologies() {
    let src = "bpm: 120\nmastering: #raw\nautomix: off\n\
        pad = Saw().bpf(650hz, res: 0.45, type: #svf).bpf(1.9khz, res: 0.4, type: #ladder).notch(1.1khz, res: 0.35, type: #ladder)\n\
        macro vowel_shift = 0.4 {\n\
            pad.bpf#1.cutoff: 450hz..900hz,\n\
            pad.bpf#2.cutoff: 1.4khz..2.8khz,\n\
            pad.notch.cutoff: 800hz..1.6khz\n\
        }\n\
        #a 1bar {\n\
            pad.bpf#1.cutoff = 550hz\n\
            pad.bpf#2.cutoff 1.5khz -> 2.4khz over 1bar\n\
            pad.notch.cutoff [900hz 1.1khz 1.3khz 1.5khz]\n\
            pad [<C3 G3 C4 E4>:1bar]\n\
        }\n\
        #b 1bar {\n\
            pad [<C3 G3 C4 E4>:1bar]\n\
        }\n\
        song {\n\
            #a\n\
            #b\n\
            vowel_shift       2: 0.1    3: 0.9\n\
            pad.bpf#1.cutoff  2: 500hz  3: 850hz\n\
            pad.bpf#2.cutoff  2: 1.6khz 3: 2.6khz\n\
            pad.notch.cutoff  2: 950hz  3: 1.4khz\n\
        }\n";
    let graph = compile_clean_graph(src);

    let mut bpf_ids: Vec<String> = graph
        .nodes
        .keys()
        .filter(|k| k.contains("_bpf_"))
        .cloned()
        .collect();
    bpf_ids.sort();
    assert_eq!(bpf_ids.len(), EXPECTED_BPF_STAGE_COUNT);
    let notch_id = graph
        .nodes
        .keys()
        .find(|k| k.contains("_notch_"))
        .cloned()
        .expect("notch stage node");

    let bpf1 = graph.nodes.get(&bpf_ids[0]).expect("bpf#1 config");
    let bpf1_mod = tonalang::audio_engine_bridge::resolve_canonical_module(&bpf1.module_type);
    let bpf1_ft = bpf1
        .params
        .get("filter_type")
        .and_then(serde_json::Value::as_f64)
        .expect("bpf#1 filter_type");
    assert_eq!(bpf1_mod, "ZdfFilter");
    assert!((bpf1_ft - FILTER_TYPE_BANDPASS).abs() <= FILTER_TYPE_TOL);

    let bpf2 = graph.nodes.get(&bpf_ids[1]).expect("bpf#2 config");
    let bpf2_mod = tonalang::audio_engine_bridge::resolve_canonical_module(&bpf2.module_type);
    let bpf2_ft = bpf2
        .params
        .get("filter_type")
        .and_then(serde_json::Value::as_f64)
        .expect("bpf#2 filter_type");
    assert_eq!(
        bpf2_mod, "LadderFilter",
        "`.bpf(..., type: #ladder)` must switch stage module to LadderFilter"
    );
    assert!((bpf2_ft - FILTER_TYPE_BANDPASS).abs() <= FILTER_TYPE_TOL);

    let notch = graph.nodes.get(&notch_id).expect("notch config");
    let notch_mod = tonalang::audio_engine_bridge::resolve_canonical_module(&notch.module_type);
    let notch_ft = notch
        .params
        .get("filter_type")
        .and_then(serde_json::Value::as_f64)
        .expect("notch filter_type");
    assert_eq!(
        notch_mod, "LadderFilter",
        "`.notch(..., type: #ladder)` must switch stage module to LadderFilter"
    );
    assert!((notch_ft - FILTER_TYPE_NOTCH).abs() <= FILTER_TYPE_TOL);

    let expected_stages: BTreeSet<&str> = graph
        .nodes
        .keys()
        .filter(|k| k.contains("_bpf_") || k.contains("_notch_"))
        .map(String::as_str)
        .collect();
    let automated_stages: BTreeSet<&str> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "automate" && expected_stages.contains(e.target_id.as_str()))
        .map(|e| e.target_id.as_str())
        .collect();
    assert_eq!(expected_stages.len(), EXPECTED_TOTAL_FILTER_STAGES);
    assert_eq!(automated_stages, expected_stages);

    let stereo = render_stereo_finite(graph, FRAMES_FOUR_BEATS_120BPM_48K * 2);
    assert!(stereo_rms(&stereo) > MIN_AUDIBLE_RMS);
}

#[test]
fn r34_f03_section_audio_clip_fade_out_restores_baseline_gain_on_subsequent_sections() {
    let tmp = tempfile::tempdir().expect("create r34_f03 tempdir");
    let ws = tmp.path();
    write_sine_wav(
        &ws.join("audio/clip_a.wav"),
        TONE_440HZ,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );
    write_sine_wav(
        &ws.join("audio/clip_b.wav"),
        TONE_660HZ,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let ref_b_vs = ws.join("ref_b.tona");
    std::fs::write(
        &ref_b_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         vox = Audio().hpf(60hz)\n\
         #s 2beats { vox \"clip_b.wav\" }\n\
         song { #s }\n",
    )
    .expect("write ref_b.tona");
    let ref_b_rms = stereo_rms(&render_stereo_finite(
        compile_file_clean_graph(&ref_b_vs),
        FRAMES_ONE_BEAT_120BPM_48K,
    ));
    assert!(ref_b_rms > MIN_AUDIBLE_RMS);

    let sec_fade_vs = ws.join("sec_fades.tona");
    std::fs::write(
        &sec_fade_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         vox = Audio().hpf(60hz)\n\
         #s1 1bar {\n\
             vox(\"clip_a.wav\", dur: 1bar, fade_in: 1beat, fade_out: 1beat)\n\
         }\n\
         #s2 1bar {\n\
             vox(\"clip_b.wav\", dur: 1bar)\n\
         }\n\
         song {\n\
             #s1\n\
             #s2\n\
         }\n",
    )
    .expect("write sec_fades.tona");
    let stereo = render_stereo_finite(
        compile_file_clean_graph(&sec_fade_vs),
        FRAMES_FOUR_BEATS_120BPM_48K * 2,
    );

    let fi_edge = slice_rms(&stereo.0[..FRAMES_QUARTER_BEAT_120BPM_48K]);
    let mid_rms = slice_rms(&stereo.0[FRAMES_ONE_BEAT_120BPM_48K..FRAMES_TWO_BEATS_120BPM_48K]);
    let fo_edge = slice_rms(
        &stereo.0[FRAMES_FOUR_BEATS_120BPM_48K - FRAMES_QUARTER_BEAT_120BPM_48K
            ..FRAMES_FOUR_BEATS_120BPM_48K],
    );
    assert!(
        mid_rms > MIN_AUDIBLE_RMS
            && fi_edge < mid_rms * FADE_EDGE_ATTEN_MAX_RATIO
            && fo_edge < mid_rms * FADE_EDGE_ATTEN_MAX_RATIO,
        "Expected `#s1` `fade_in`/`fade_out` envelope attenuation, got fi={fi_edge:.5}, mid={mid_rms:.5}, fo={fo_edge:.5}"
    );

    let bar2_rms = slice_rms(
        &stereo.0[FRAMES_FOUR_BEATS_120BPM_48K + INNER_EDGE_SKIP_FRAMES
            ..FRAMES_FOUR_BEATS_120BPM_48K + FRAMES_ONE_BEAT_120BPM_48K],
    );
    assert!(
        bar2_rms > ref_b_rms * POST_FADE_RECOVERY_MIN_RATIO,
        "Expected `#s2` after `#s1` `fade_out` to recover full track gain, got bar2_rms={bar2_rms:.6}, ref_b_rms={ref_b_rms:.6}"
    );
}

#[test]
fn r34_f04_compile_file_resolves_sample_paths_in_lane_tracks_and_aliased_imports_outside_cwd() {
    let lock_guard = CWD_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = tempfile::tempdir().expect("create r34_f04 tempdir");
    let ws = tmp.path().join("lane_ws");
    std::fs::create_dir_all(ws.join("tracks")).expect("mkdir lane_ws/tracks");
    write_sine_wav(
        &ws.join("audio/chop_loop.wav"),
        TONE_440HZ,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    std::fs::write(
        ws.join("tracks/shared_fx.tona"),
        "preset clean_hpf = .hpf(60hz, type: #svf)\n",
    )
    .expect("write shared_fx.tona");
    std::fs::write(
        ws.join("tracks/brk.tona"),
        "use \"tracks/shared_fx.tona\"\n\
         brk = Sample(\"chop_loop.wav\", attack: 1ms, release: 5ms).slice(4).clean_hpf()\n\
         #s {\n\
             brk [0 1.rev(pan: -0.8) 2 3]\n\
         }\n",
    )
    .expect("write brk.tona");
    std::fs::write(
        ws.join("main.tona"),
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         use \"tracks/brk.tona\"\n\
         #s 1bar {\n\
         }\n\
         song {\n\
             #s\n\
         }\n",
    )
    .expect("write main.tona");
    std::fs::write(
        ws.join("main_aliased.tona"),
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         use \"tracks/brk.tona\" as brk_mod\n\
         #intro 1bar {\n\
         }\n\
         song {\n\
             #intro\n\
         }\n",
    )
    .expect("write main_aliased.tona");

    let outside_cwd = tmp.path().join("outside_cwd");
    std::fs::create_dir_all(&outside_cwd).expect("mkdir outside_cwd");
    let prev_cwd = std::env::current_dir().expect("read current_dir");
    let restore = CwdRestoreGuard { previous: prev_cwd };
    std::env::set_current_dir(&outside_cwd).expect("chdir outside_cwd");

    let brk_graph = compile_file_clean_graph(&ws.join("tracks/brk.tona"));
    assert!(!brk_graph.nodes.is_empty());

    let main_graph = compile_file_clean_graph(&ws.join("main.tona"));
    let main_stereo = render_stereo_finite(main_graph, FRAMES_ONE_BEAT_120BPM_48K);
    assert!(stereo_rms(&main_stereo) > MIN_AUDIBLE_RMS);

    let aliased_graph = compile_file_clean_graph(&ws.join("main_aliased.tona"));
    assert!(!aliased_graph.nodes.is_empty());

    drop(restore);
    drop(lock_guard);
}

#[test]
fn r34_f05_explode_into_lane_files_succeeds_headless_with_project_relative_samples() {
    const EXPECTED_ROUNDTRIP_LANES: usize = 2;
    const EXPECTED_FULL_SONG_LANES: usize = 4;
    let lock_guard = CWD_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = tempfile::tempdir().expect("create r34_f05 tempdir");
    let empty_cwd = tmp.path().join("empty_cwd");
    std::fs::create_dir_all(&empty_cwd).expect("mkdir empty_cwd");
    let prev_cwd = std::env::current_dir().expect("read current_dir");
    let restore = CwdRestoreGuard { previous: prev_cwd };
    std::env::set_current_dir(&empty_cwd).expect("chdir empty_cwd");

    let roundtrip_song = "bpm: 124\nmastering: #raw\nautomix: off\n\n\
        brk = Sample(\"chop_loop.wav\", attack: 1ms, release: 5ms).slice(4)\n\
        lead = Saw(cutoff: 1.5khz)\n\n\
        #main 2bars {\n\
            brk [0 1.rev(pan: -1.0) 2 3]\n\
            lead [C3 E3 G3 B3]\n\
        }\n\n\
        song {\n\
            #main\n\
        }\n";
    let canonical = tona_fmt(roundtrip_song);
    let exploded = explode_into_lane_files(&canonical)
        .expect("explode_into_lane_files must succeed headless with project-relative Sample(...)");
    assert_eq!(exploded.lanes.len(), EXPECTED_ROUNDTRIP_LANES);
    let rejoined = join_lane_files(&exploded);
    assert_eq!(rejoined, canonical);

    let full_src = "bpm: 124\nseed: 34\nroot: C3\nscale: #minor\nmastering: #raw\nautomix: off\n\
        harmony [i:1bar bVI:1bar bIII:1bar bVII:1bar]\n\
        kit: #punchy_dance\n\n\
        brk = Sample(\"chop_loop.wav\", attack: 1ms, release: 5ms).slice(4)\n\
        lead = Saw(voices: 4, detune: 10cents).hpf(110hz, type: #svf).lpf(1.3khz, type: #ladder).lpf(2.6khz, type: #diode)\n\
        pad = PolySynth(waveform: #strings).bpf(800hz, res: 0.35, type: #svf).reverb(mix: 0.2)\n\
        vox = Audio().hpf(70hz)\n\n\
        #main 4bars {\n\
            brk [0 1.rev(pan: -1.0, pitch: +5semitones) 2 3(pan: 0.8, gain: -3db).rev]\n\
            pad.follow(harmony, [<1 3 5>:1bar])\n\
            lead [1 +2 +2 -1  1 +3 -1 -2]\n\
        }\n\n\
        song {\n\
            #main\n\
            vox  1  \"clip_a.wav\"  from: 2beats  dur: 2beats  fade_in: 10ms  fade_out: 100ms  gain: -3db\n\
        }\n";
    let canon_full = tona_fmt(full_src);
    let exploded_full = explode_into_lane_files(&canon_full)
        .expect("explode_into_lane_files on full SPEC song with Sample + Audio clips");
    assert_eq!(exploded_full.lanes.len(), EXPECTED_FULL_SONG_LANES);
    assert_eq!(join_lane_files(&exploded_full), canon_full);

    drop(restore);
    drop(lock_guard);
}

#[test]
fn r34_f06_explode_and_join_lane_files_preserves_interleaved_mix_rows_and_group_spacing() {
    const EXPECTED_EXPLODED_LANES: usize = 4;
    let lock_guard = CWD_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tmp = tempfile::tempdir().expect("create r34_f06 tempdir");
    let empty_cwd = tmp.path().join("empty_cwd");
    std::fs::create_dir_all(&empty_cwd).expect("mkdir empty_cwd");
    let prev_cwd = std::env::current_dir().expect("read current_dir");
    let restore = CwdRestoreGuard { previous: prev_cwd };
    std::env::set_current_dir(&empty_cwd).expect("chdir empty_cwd");

    let full_src = "bpm: 124\nseed: 34\nroot: C3\nscale: #minor\nmastering: #raw\nautomix: off\n\
        harmony [i:1bar bVI:1bar bIII:1bar bVII:1bar]\n\
        kit: #punchy_dance\n\
        brk = Sample(\"chop_loop.wav\", attack: 1ms, release: 5ms).slice(4)\n\
        lead = Saw(voices: 4, detune: 10cents).hpf(110hz, type: #svf).lpf(1.3khz, type: #ladder).lpf(2.6khz, type: #diode)\n\
        pad = PolySynth(waveform: #strings).bpf(800hz, res: 0.35, type: #svf).reverb(mix: 0.2)\n\
        vox = Audio().hpf(70hz)\n\
        drums = Bus(kick, snare, hats).compress(ratio: 3, thresh: -14db)\n\
        space = Bus().reverb(room: 0.85)\n\
        kick.duck(lead, pad, amount: 0.6, release: 90ms)\n\
        macro energy = 0.5 {\n            lead.hpf.cutoff: 90hz..260hz,\n            lead.lpf#1.cutoff: 700hz..1.9khz,\n            lead.lpf#2.cutoff: 1.5khz..4.2khz\n        }\n\
        w_seq = [#saw #pulse #triangle #saw]\n\
        mix {\n            kick   -2db\n            snare  -3db   space: -11db\n            hats   -7db   pan: 0.15\n            drums  -1db\n            brk    -3db\n            lead   -5db   space: -12db\n            pad    -8db   space: -8db\n            vox    -4db\n            space  -9db\n        }\n\
        #main 4bars {\n\
            kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n\
            snare [_ _ _ _  X _ _ _  _ _ _ _  X _ _ _]\n\
            hats [x x x x  x x x x  x x x x  x x x x]\n\
            brk [0 1.rev(pan: -1.0, pitch: +5semitones) 2 3(pan: 0.8, gain: -3db).rev]\n\
            pad.follow(harmony, [<1 3 5>:1bar])\n\
            lead [1 +2 +2 -1  1 +3 -1 -2]\n\
            at(1bar, dur: 1bar) {\n                lead.waveform w_seq\n            }\n\
            every(2bars, at: 1bar, dur: 1bar) {\n                lead.lpf#1.cutoff [800hz 1.1khz 1.5khz 1.9khz]\n            }\n\
            last(1bar) {\n                lead.lpf#2.cutoff 1.6khz -> 3.8khz over 1bar\n            }\n\
        }\n\
        #outro 4bars {\n            kick [X _ _ _  X _ _ _  X _ _ _  X _ _ _]\n            lead [1 _ 3 _  5 _ 3 _]\n        }\n\
        song {\n            #main\n            #outro\n            vox     1  \"clip_a.wav\"  from: 2beats  dur: 2beats  fade_in: 10ms  fade_out: 100ms  gain: -3db\n            energy  5: 0.25  7: 0.85  9: 0.5\n        }\n";

    let canon_full = tona_fmt(full_src);
    assert_eq!(tona_fmt(&canon_full), canon_full);
    let exploded = explode_into_lane_files(&canon_full).expect("explode full integration song");
    assert_eq!(exploded.lanes.len(), EXPECTED_EXPLODED_LANES);
    assert_eq!(tona_fmt(&exploded.main_source), exploded.main_source);
    assert_eq!(join_lane_files(&exploded), canon_full);

    let mut with_added = add_lane(&exploded, "arp", "Pluck()").expect("add arp lane");
    let arp_lane = with_added
        .lanes
        .iter_mut()
        .find(|l| l.track == "arp")
        .expect("find arp lane");
    arp_lane.source = tona_fmt("arp = Pluck()\n\nmix {\n    arp -6db\n}\n");
    let joined_added = join_lane_files(&with_added);
    assert_eq!(tona_fmt(&joined_added), joined_added);
    let arp_mix_pos = joined_added
        .find("arp     -6db")
        .expect("aligned arp mix row");
    let space_mix_pos = joined_added
        .find("space   -9db")
        .expect("aligned space mix row");
    assert!(arp_mix_pos < space_mix_pos);

    drop(restore);
    drop(lock_guard);
}

#[test]
fn r34_f07_tona_fmt_fix_rewrites_space_separated_pitch_velocity_pairs_without_corrupting_numeric_steps()
 {
    let fixed_melody = tona_fmt_fix("lead.melody([[Eb2 0.76] [Gb2 0.72]])\n");
    assert!(
        fixed_melody.contains("Eb2@0.76") && fixed_melody.contains("Gb2@0.72"),
        "Expected Eb2@0.76 and Gb2@0.72 in `{fixed_melody}`"
    );
    assert_eq!(tona_fmt_fix(&fixed_melody), fixed_melody);

    let mixed_src = "bpm: 120\ngrid_i = [[0, 1], [2, 3]]\nlabels = [\"[Eb2 0.76]\", \"[0 0.8]\"]\n\
        lead = Saw(cutoff: 1.2khz)\n\
        #s 1bar {\n    lead.res [0 0.8]\n    lead [[C4 0.9] [F#3 0.65] [Bb5 1.0] [A2 1.25]]\n}\n\
        song {\n    #s\n}\n";
    let fixed_mixed = tona_fmt_fix(mixed_src);
    assert_eq!(tona_fmt_fix(&fixed_mixed), fixed_mixed);
    assert!(fixed_mixed.contains("lead.res [0 0.8]"));
    assert!(fixed_mixed.contains("[[0, 1], [2, 3]]"));
    assert!(fixed_mixed.contains("\"[Eb2 0.76]\""));
    assert!(fixed_mixed.contains("C4@0.9") && fixed_mixed.contains("F#3@0.65"));
    assert!(fixed_mixed.contains("A2@1"));
    assert!(!compile_clean_graph(&fixed_mixed).nodes.is_empty());
}
