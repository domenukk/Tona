//! `ML.70c` Round-37 Gate R regression suite covering `R37-F01` .. `R37-F05`:
//! - `R37-F01`: `SamplerNode` exposes a modulatable `pan` input port (`-1.0..=1.0`) and applies
//!   sample-accurate constant-power stereo panning across `Audio(...)`, `Sample(...)`, and
//!   `Sample(...)` inline modulation expressions (`pan: Lfo(2hz, shape: #sine) * 0.85`).
//! - `R37-F02`: Track copy-with-overrides (`a2 = a1(...)` and `a2 = a1 { ... }`) clones incoming
//!   `is_modulation` cables across root + chained FX nodes, removes superseded modulation cables
//!   on overridden parameters, and evaluates inline modulators inside overrides.
//! - `R37-F03`: `Audio(resample(...))` (`SPEC.md` §14.3) and `Sample(resample(...))` copy bounced
//!   sample parameters and remove temporary `resample_*` nodes/connections so rendered audio plays
//!   the bounced signal rather than the synthetic fallback loop.
//! - `R37-F04`: Surgical lenses include `Looper(...)` in `extract_document_lens().instruments` and
//!   resolve enclosing chained device modules (`.eq(...)`, `.de_esser(...)`, `.compress(...)`) to
//!   report native `ModuleRegistry` dB bounds (`-24..=24`, `-60..=0`) instead of `Sampler` bounds.
//! - `R37-F05`: `AudioRuntime::dispatch_multisample_zones` dispatches an atomic
//!   `GraphMessage::LoadSampleZones` so `hot_reload_quantized` replaces `SamplerNode::zones`
//!   atomically and clears deleted zones while retiring old `SampleData` buffers safely.

use std::path::Path;

use tonalang::{
    audio_engine_bridge::resolve_modulation_target_port,
    compile, compile_file,
    lens::{extract_document_lens, values::extract_in_code_values},
    lexer::Lexer,
    runtime::AudioRuntime,
    types::{
        CompiledGraph,
        constants::{SEVERITY_ERROR, SEVERITY_WARNING},
    },
};

const SR_48K: f32 = 48_000.0;
const FRAMES_ONE_BEAT_120BPM_48K: usize = 24_000;
const FRAMES_TWO_BEATS_120BPM_48K: usize = 48_000;
const FRAMES_FOUR_BEATS_120BPM_48K: usize = 96_000;
const INNER_EDGE_SKIP_FRAMES: usize = 1_500;
const HOT_RELOAD_MEASURE_END_FRAMES: usize = 18_000;
const LFO_WINDOW_FRAMES: usize = 1_500;
const FILTER_WINDOW_FRAMES: usize = 3_000;

const WAV_CHANNELS_STEREO: u16 = 2;
const WAV_BITS_PER_SAMPLE_16: u16 = 16;
const WAV_BYTES_PER_BYTE: u16 = 8;
const WAV_RIFF_HEADER_EXTRA_BYTES: u32 = 36;
const WAV_HEADER_TOTAL_BYTES: usize = 44;
const WAV_FMT_CHUNK_SIZE_PCM: u32 = 16;
const WAV_AUDIO_FORMAT_PCM: u16 = 1;
const WAV_SAMPLE_RATE_48K: u32 = 48_000;
const WAV_MULTITONE_AMP_I16: f32 = 2_000.0;
const WAV_STANDARD_AMP_I16: f32 = 9_000.0;

const TONE_SYNTH_KICK_62HZ: f32 = 62.0;
const TONE_LOW_120HZ: f32 = 120.0;
const TONE_ZONE_220HZ: f32 = 220.0;
const TONE_ZONE_330HZ: f32 = 330.0;
const TONE_ZONE_440HZ: f32 = 440.0;
const TONE_ZONE_880HZ: f32 = 880.0;
const TONE_MID_1KHZ: f32 = 1_000.0;
const TONE_HIGH_4KHZ: f32 = 4_000.0;

const HALF_STEREO_SUM: f32 = 0.5;
const MIN_RMS_DENOM: f32 = 1.0e-6;
const MIN_GAIN_RATIO_DENOM: f32 = 1.0e-9;
const MIN_POWER_FLOOR: f64 = 1.0e-18;

const PAN_LR_RATIO_SWING_MIN: f32 = 1.35;
const PAN_CENTER_STATIC_MAX: f32 = 1.05;
const FILTER_HIGH_LOW_SWING_MIN: f64 = 1.50;
const MINUS_6DB_RATIO_MIN: f32 = 0.46;
const MINUS_6DB_RATIO_MAX: f32 = 0.54;
const GAIN_LFO_SWING_MIN: f32 = 0.35;
const BOUNCE_TONE_SELECTIVITY_MIN: f64 = 80.0;
const ZONE_TONE_SELECTIVITY_MIN: f64 = 40.0;

const LENS_CHAIN_LINE: usize = 3;
const LENS_DB_MIN_FLOOR: f64 = -48.0;
const LENS_SAMPLER_MAX_DB_FLOOR: f64 = 12.0;
const EQ_MIN_DB: f64 = -24.0;
const EQ_MAX_DB: f64 = 24.0;
const THRESH_MIN_DB: f64 = -60.0;
const THRESH_MAX_DB: f64 = 0.0;
const BOUNDS_TOL: f64 = 1.0e-4;

#[must_use]
fn compile_clean_str(src: &str) -> CompiledGraph {
    let res = compile(src);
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
        "Expected clean compilation, got diagnostics: {issues:?}"
    );
    res.graph
        .unwrap_or_else(|| panic!("Expected CompiledGraph"))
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
fn goertzel_power(samples: &[f32], sample_rate_hz: f32, target_hz: f32) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let omega = core::f64::consts::TAU * f64::from(target_hz) / f64::from(sample_rate_hz);
    let coeff = 2.0 * omega.cos();
    let mut s_prev = 0.0_f64;
    let mut s_prev2 = 0.0_f64;
    for &sample in samples {
        let s = f64::from(sample) + coeff * s_prev - s_prev2;
        s_prev2 = s_prev;
        s_prev = s;
    }
    let power = s_prev2 * s_prev2 + s_prev * s_prev - coeff * s_prev * s_prev2;
    let n = samples.len() as f64;
    power.max(0.0) / (n * n)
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
    for chunk in [
        b"RIFF".as_slice(),
        &riff_size.to_le_bytes(),
        b"WAVEfmt ".as_slice(),
        &WAV_FMT_CHUNK_SIZE_PCM.to_le_bytes(),
        &WAV_AUDIO_FORMAT_PCM.to_le_bytes(),
        &WAV_CHANNELS_STEREO.to_le_bytes(),
        &WAV_SAMPLE_RATE_48K.to_le_bytes(),
        &byte_rate.to_le_bytes(),
        &block_align.to_le_bytes(),
        &WAV_BITS_PER_SAMPLE_16.to_le_bytes(),
        b"data".as_slice(),
        &data_bytes.to_le_bytes(),
    ] {
        bytes.extend_from_slice(chunk);
    }
    for &(left, right) in frames {
        bytes.extend_from_slice(&left.to_le_bytes());
        bytes.extend_from_slice(&right.to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write pcm stereo wav fixture");
}

fn write_sine_wav_amp(path: &Path, freq_hz: f32, amp_i16: f32, total_frames: usize) {
    let sr = WAV_SAMPLE_RATE_48K as f32;
    let frames: Vec<(i16, i16)> = (0..total_frames)
        .map(|idx| {
            let phase = (idx as f32) * freq_hz * core::f32::consts::TAU / sr;
            let sample = (phase.sin() * amp_i16) as i16;
            (sample, sample)
        })
        .collect();
    write_pcm_stereo_wav(path, &frames);
}

fn write_three_tone_wav(path: &Path, total_frames: usize) {
    let sr = WAV_SAMPLE_RATE_48K as f32;
    let frames: Vec<(i16, i16)> = (0..total_frames)
        .map(|idx| {
            let t = (idx as f32) * core::f32::consts::TAU / sr;
            let sample = (((t * TONE_LOW_120HZ).sin()
                + (t * TONE_MID_1KHZ).sin()
                + (t * TONE_HIGH_4KHZ).sin())
                * WAV_MULTITONE_AMP_I16) as i16;
            (sample, sample)
        })
        .collect();
    write_pcm_stereo_wav(path, &frames);
}

#[must_use]
fn measure_pan_and_filter_modulation(stereo: &(Vec<f32>, Vec<f32>), frames: usize) -> (f32, f64) {
    let mut min_lr = f32::MAX;
    let mut max_lr = 0.0_f32;
    let mut pos = INNER_EDGE_SKIP_FRAMES;
    while pos + LFO_WINDOW_FRAMES <= frames - INNER_EDGE_SKIP_FRAMES {
        let lr = slice_rms(&stereo.0[pos..pos + LFO_WINDOW_FRAMES]).max(MIN_RMS_DENOM)
            / slice_rms(&stereo.1[pos..pos + LFO_WINDOW_FRAMES]).max(MIN_RMS_DENOM);
        min_lr = min_lr.min(lr);
        max_lr = max_lr.max(lr);
        pos += LFO_WINDOW_FRAMES;
    }

    let mut min_hl = f64::MAX;
    let mut max_hl = 0.0_f64;
    let mut fpos = INNER_EDGE_SKIP_FRAMES;
    while fpos + FILTER_WINDOW_FRAMES <= frames - INNER_EDGE_SKIP_FRAMES {
        let mono: Vec<f32> = stereo.0[fpos..fpos + FILTER_WINDOW_FRAMES]
            .iter()
            .zip(&stereo.1[fpos..fpos + FILTER_WINDOW_FRAMES])
            .map(|(&l, &r)| HALF_STEREO_SUM * (l + r))
            .collect();
        let hl = (goertzel_power(&mono, SR_48K, TONE_MID_1KHZ)
            + goertzel_power(&mono, SR_48K, TONE_HIGH_4KHZ))
            / goertzel_power(&mono, SR_48K, TONE_LOW_120HZ).max(MIN_POWER_FLOOR);
        min_hl = min_hl.min(hl);
        max_hl = max_hl.max(hl);
        fpos += FILTER_WINDOW_FRAMES;
    }
    (
        max_lr / min_lr.max(MIN_RMS_DENOM),
        max_hl / min_hl.max(MIN_POWER_FLOOR),
    )
}

#[test]
fn r37_f01_sampler_pan_modulation_input_port_and_stereo_panning_swing() {
    assert_eq!(
        resolve_modulation_target_port("Sampler", "pan").as_deref(),
        Some("pan"),
        "Sampler must expose modulatable `pan` input port"
    );

    let tmp = tempfile::tempdir().expect("create r37_f01 tempdir");
    let ws = tmp.path();
    write_three_tone_wav(&ws.join("audio/multi.wav"), FRAMES_FOUR_BEATS_120BPM_48K);

    let chain_decl = "a1 = Audio(gain: 1.8 + Lfo(4hz, shape: #sine) * 0.5, pan: Lfo(2hz, shape: #sine) * 0.85).lpf(cutoff: 1.2khz + Lfo(3hz, shape: #sine) * 900hz, res: 0.4)";
    for (label, body) in [
        (
            "sec_call",
            format!(
                "bpm: 120\nmastering: #raw\nautomix: off\n{chain_decl}\n#s 1bar {{ a1(\"multi.wav\", dur: 1bar) }}\nsong {{ #s }}\n"
            ),
        ),
        (
            "sec_juxta",
            format!(
                "bpm: 120\nmastering: #raw\nautomix: off\n{chain_decl}\n#s 1bar {{ a1 \"multi.wav\" }}\nsong {{ #s }}\n"
            ),
        ),
        (
            "song_row",
            format!(
                "bpm: 120\nmastering: #raw\nautomix: off\n{chain_decl}\n#s 1bar {{ }}\nsong {{\n    #s\n    a1 1 \"multi.wav\" dur: 1bar\n}}\n"
            ),
        ),
        (
            "multisample_pan",
            "bpm: 120\nmastering: #raw\nautomix: off\nm1 = Sample({ C4: \"multi.wav\" }, attack: 1ms, release: 5ms, pan: Lfo(2hz, shape: #sine) * 0.85).lpf(cutoff: 1.2khz + Lfo(3hz, shape: #sine) * 900hz, res: 0.4)\n#s 1bar { m1 [C4:4] }\nsong { #s }\n".to_string(),
        ),
    ] {
        let vs_path = ws.join(format!("{label}.tona"));
        std::fs::write(&vs_path, body).expect("write pan modulation fixture");
        let stereo = render_stereo_finite(
            compile_file_clean_graph(&vs_path),
            FRAMES_TWO_BEATS_120BPM_48K,
        );
        let (pan_swing, filt_swing) =
            measure_pan_and_filter_modulation(&stereo, FRAMES_TWO_BEATS_120BPM_48K);
        assert!(
            pan_swing >= PAN_LR_RATIO_SWING_MIN && filt_swing >= FILTER_HIGH_LOW_SWING_MIN,
            "`{label}` expected pan_swing >= {PAN_LR_RATIO_SWING_MIN} and filt_swing >= {FILTER_HIGH_LOW_SWING_MIN}, got pan_swing={pan_swing:.3}, filt_swing={filt_swing:.3}"
        );
    }
}

#[test]
fn r37_f02_track_copy_with_overrides_clones_inline_modulation_and_evaluates_modulator_overrides() {
    let tmp = tempfile::tempdir().expect("create r37_f02 tempdir");
    let ws = tmp.path();
    write_three_tone_wav(&ws.join("audio/multi.wav"), FRAMES_FOUR_BEATS_120BPM_48K);

    let base_vs = ws.join("a1_base.tona");
    std::fs::write(
        &base_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         a1 = Audio(gain: 0db, pan: Lfo(2hz, shape: #sine) * 0.85).lpf(cutoff: 1.2khz + Lfo(3hz, shape: #sine) * 900hz, res: 0.4)\n\
         #s 1bar { a1(\"multi.wav\", dur: 1bar) }\n\
         song { #s }\n",
    )
    .expect("write a1_base.tona");
    let base_stereo = render_stereo_finite(
        compile_file_clean_graph(&base_vs),
        FRAMES_TWO_BEATS_120BPM_48K,
    );
    let base_rms = HALF_STEREO_SUM * (slice_rms(&base_stereo.0) + slice_rms(&base_stereo.1));

    for (label, clone_decl) in [
        ("call_clone", "a2 = a1(gain: -6db)"),
        ("brace_clone", "a2 = a1 { gain: -6db }"),
    ] {
        let clone_vs = ws.join(format!("{label}.tona"));
        std::fs::write(
            &clone_vs,
            format!(
                "bpm: 120\nmastering: #raw\nautomix: off\n\
                 a1 = Audio(gain: 0db, pan: Lfo(2hz, shape: #sine) * 0.85).lpf(cutoff: 1.2khz + Lfo(3hz, shape: #sine) * 900hz, res: 0.4)\n\
                 {clone_decl}\n\
                 #s 1bar {{\n    a1 [_]\n    a2(\"multi.wav\", dur: 1bar)\n}}\n\
                 song {{ #s }}\n"
            ),
        )
        .expect("write clone fixture");
        let stereo = render_stereo_finite(
            compile_file_clean_graph(&clone_vs),
            FRAMES_TWO_BEATS_120BPM_48K,
        );
        let gain_ratio = (HALF_STEREO_SUM * (slice_rms(&stereo.0) + slice_rms(&stereo.1)))
            / base_rms.max(MIN_GAIN_RATIO_DENOM);
        assert!(
            (MINUS_6DB_RATIO_MIN..=MINUS_6DB_RATIO_MAX).contains(&gain_ratio),
            "`{label}` gain_ratio={gain_ratio:.4} outside -6dB bounds"
        );
        let (pan_swing, filt_swing) =
            measure_pan_and_filter_modulation(&stereo, FRAMES_TWO_BEATS_120BPM_48K);
        assert!(
            pan_swing >= PAN_LR_RATIO_SWING_MIN && filt_swing >= FILTER_HIGH_LOW_SWING_MIN,
            "`{label}` dropped inline modulation cables from `a1`: pan_swing={pan_swing:.3}, filt_swing={filt_swing:.3}"
        );
    }

    let supersede_vs = ws.join("supersede_mod.tona");
    std::fs::write(
        &supersede_vs,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         a1 = Audio(gain: 0db, pan: Lfo(2hz, shape: #sine) * 0.85).lpf(cutoff: 1.2khz + Lfo(3hz, shape: #sine) * 900hz, res: 0.4)\n\
         a3 = a1(pan: 0.0, gain: 1.8 + Lfo(4hz, shape: #sine) * 0.6)\n\
         #s 1bar {\n    a1 [_]\n    a3(\"multi.wav\", dur: 1bar)\n}\n\
         song { #s }\n",
    )
    .expect("write supersede_mod.tona");
    let sup_stereo = render_stereo_finite(
        compile_file_clean_graph(&supersede_vs),
        FRAMES_TWO_BEATS_120BPM_48K,
    );
    let (sup_pan_swing, sup_filt_swing) =
        measure_pan_and_filter_modulation(&sup_stereo, FRAMES_TWO_BEATS_120BPM_48K);
    assert!(
        sup_pan_swing <= PAN_CENTER_STATIC_MAX && sup_filt_swing >= FILTER_HIGH_LOW_SWING_MIN,
        "Expected scalar override `pan: 0.0` to remove inherited pan LFO while keeping `.lpf` LFO: pan_swing={sup_pan_swing:.3}, filt_swing={sup_filt_swing:.3}"
    );
    let mut min_g = f32::MAX;
    let mut max_g = 0.0_f32;
    let mut pos = INNER_EDGE_SKIP_FRAMES;
    while pos + LFO_WINDOW_FRAMES <= FRAMES_ONE_BEAT_120BPM_48K - INNER_EDGE_SKIP_FRAMES {
        let r = slice_rms(&sup_stereo.0[pos..pos + LFO_WINDOW_FRAMES])
            / base_rms.max(MIN_GAIN_RATIO_DENOM);
        min_g = min_g.min(r);
        max_g = max_g.max(r);
        pos += LFO_WINDOW_FRAMES;
    }
    assert!(
        max_g - min_g >= GAIN_LFO_SWING_MIN,
        "Expected inline modulator override `gain: 1.8 + Lfo(4hz) * 0.6` on cloned track to modulate amplitude: min={min_g:.3}, max={max_g:.3}"
    );
}

#[test]
fn r37_f03_audio_resample_bounced_buffer_and_orphan_node_cleanup() {
    for (label, ctor) in [("audio_resample", "Audio"), ("sample_resample", "Sample")] {
        let src = format!(
            "bpm: 120\nmastering: #raw\nautomix: off\n\
             bounced = {ctor}(resample(Sine(attack: 1ms, release: 5ms, gain: 0db), dur: 1bar, notes: [A4:4]))\n\
             #s 1bar {{ bounced [C4:4] }}\n\
             song {{ #s }}\n"
        );
        let graph = compile_clean_str(&src);
        assert!(
            !graph.nodes.keys().any(|k| k.starts_with("resample_")),
            "`{label}` left orphan `resample_*` node in CompiledGraph: {:?}",
            graph.nodes.keys().collect::<Vec<_>>()
        );
        assert!(
            !graph.connections.iter().any(|c| {
                c.source_id.starts_with("resample_") || c.target_id.starts_with("resample_")
            }),
            "`{label}` left orphan `resample_*` connection in CompiledGraph"
        );
        let stereo = render_stereo_finite(graph, FRAMES_ONE_BEAT_120BPM_48K);
        let seg =
            &stereo.0[INNER_EDGE_SKIP_FRAMES..FRAMES_ONE_BEAT_120BPM_48K - INNER_EDGE_SKIP_FRAMES];
        let p_ratio = goertzel_power(seg, SR_48K, TONE_ZONE_440HZ)
            / goertzel_power(seg, SR_48K, TONE_SYNTH_KICK_62HZ).max(MIN_POWER_FLOOR);
        assert!(
            p_ratio >= BOUNCE_TONE_SELECTIVITY_MIN,
            "`{label}` ignored bounced 440Hz buffer and played synthetic fallback: P440/P62={p_ratio:.4}"
        );
    }
}

#[test]
fn r37_f04_surgical_lenses_looper_instrument_and_chained_device_native_db_bounds() {
    let lens_src = "bpm: 120\n\
        lp_inst = Looper(bars: 1)\n\
        a_m3 = Audio(gain: -3db).eq(low: +3db).de_esser(threshold: -24db).compress(threshold: -18db)\n\
        sf_inst = SoundFont(\"tone.wav\", gain: 0.8)\n\
        #s 1bar {\n\
            lp_inst [0]\n\
            a_m3(\"tone.wav\", dur: 1bar)\n\
            sf_inst [C4]\n\
        }\n\
        song { #s }\n";

    let doc = extract_document_lens(lens_src);
    for expected_id in ["lp_inst", "a_m3", "sf_inst"] {
        assert!(
            doc.instruments
                .iter()
                .any(|inst| inst.instrument_id == expected_id),
            "`extract_document_lens().instruments` missing `{expected_id}`: {:?}",
            doc.instruments
                .iter()
                .map(|i| &i.instrument_id)
                .collect::<Vec<_>>()
        );
    }

    let tokens = Lexer::new(lens_src).tokenize().expect("tokenize lens_src");
    let vals = extract_in_code_values(lens_src, &tokens);

    let audio_gain = vals
        .iter()
        .find(|v| v.span.line == LENS_CHAIN_LINE && v.param_name == "gain")
        .expect("find Audio(gain: -3db) lens");
    assert!(
        (audio_gain.min_value - LENS_DB_MIN_FLOOR).abs() <= BOUNDS_TOL
            && audio_gain.max_value >= LENS_SAMPLER_MAX_DB_FLOOR,
        "Audio(gain: -3db) bounds expected -48..=12.04, got {}..={}",
        audio_gain.min_value,
        audio_gain.max_value
    );

    let eq_low = vals
        .iter()
        .find(|v| v.span.line == LENS_CHAIN_LINE && v.param_name == "low")
        .expect("find chained .eq(low: +3db) lens");
    assert!(
        (eq_low.min_value - EQ_MIN_DB).abs() <= BOUNDS_TOL
            && (eq_low.max_value - EQ_MAX_DB).abs() <= BOUNDS_TOL,
        "chained .eq(low: +3db) bounds expected {EQ_MIN_DB}..={EQ_MAX_DB}, got {}..={}",
        eq_low.min_value,
        eq_low.max_value
    );

    let thresholds: Vec<_> = vals
        .iter()
        .filter(|v| v.span.line == LENS_CHAIN_LINE && v.param_name == "threshold")
        .collect();
    assert_eq!(
        thresholds.len(),
        2,
        "Expected 2 chained threshold lenses (.de_esser and .compress)"
    );
    for (idx, stage_lbl) in [
        (0_usize, "chained .de_esser(threshold: -24db)"),
        (1, "chained .compress(threshold: -18db)"),
    ] {
        let tv = thresholds[idx];
        assert!(
            (tv.min_value - THRESH_MIN_DB).abs() <= BOUNDS_TOL
                && (tv.max_value - THRESH_MAX_DB).abs() <= BOUNDS_TOL,
            "{stage_lbl} bounds expected {THRESH_MIN_DB}..={THRESH_MAX_DB}, got {}..={}",
            tv.min_value,
            tv.max_value
        );
    }
}

#[test]
fn r37_f05_hot_reload_quantized_multisample_atomic_zone_replacement() {
    let tmp = tempfile::tempdir().expect("create r37_f05 tempdir");
    let ws = tmp.path();
    write_sine_wav_amp(
        &ws.join("audio/z330.wav"),
        TONE_ZONE_330HZ,
        WAV_STANDARD_AMP_I16,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );
    write_sine_wav_amp(
        &ws.join("audio/z440.wav"),
        TONE_ZONE_440HZ,
        WAV_STANDARD_AMP_I16,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );
    write_sine_wav_amp(
        &ws.join("audio/z880.wav"),
        TONE_ZONE_880HZ,
        WAV_STANDARD_AMP_I16,
        FRAMES_FOUR_BEATS_120BPM_48K,
    );

    let v1_path = ws.join("v1.tona");
    let v2_path = ws.join("v2.tona");
    std::fs::write(
        &v1_path,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         m = Sample({ C3: \"z330.wav\", C5: \"z880.wav\" }, attack: 1ms, release: 5ms)\n\
         #s 1bar { m [C3 C3 C3 C3] }\n\
         song { #s x2 }\n",
    )
    .expect("write v1.tona");
    std::fs::write(
        &v2_path,
        "bpm: 120\nmastering: #raw\nautomix: off\n\
         m = Sample({ C4: \"z440.wav\" }, attack: 1ms, release: 5ms)\n\
         #s 1bar { m [C3 C3 C3 C3] }\n\
         song { #s x2 }\n",
    )
    .expect("write v2.tona");

    let g1 = compile_file_clean_graph(&v1_path);
    let g2 = compile_file_clean_graph(&v2_path);

    let mut rt = AudioRuntime::new(SR_48K);
    rt.load_graph(g1, false);
    rt.play();
    let pre = rt.process_block(FRAMES_ONE_BEAT_120BPM_48K);
    rt.hot_reload_quantized(g2, 0.0);
    let post = rt.process_block(FRAMES_TWO_BEATS_120BPM_48K);

    assert!(
        pre.0.iter().chain(&post.0).all(|s| s.is_finite()),
        "Non-finite audio samples across hot_reload_quantized"
    );
    let pre_seg = &pre.0[INNER_EDGE_SKIP_FRAMES..HOT_RELOAD_MEASURE_END_FRAMES];
    let post_seg = &post.0[FRAMES_ONE_BEAT_120BPM_48K + INNER_EDGE_SKIP_FRAMES
        ..FRAMES_ONE_BEAT_120BPM_48K + HOT_RELOAD_MEASURE_END_FRAMES];

    let pre_ratio = goertzel_power(pre_seg, SR_48K, TONE_ZONE_330HZ)
        / goertzel_power(pre_seg, SR_48K, TONE_ZONE_220HZ).max(MIN_POWER_FLOOR);
    let post_ratio = goertzel_power(post_seg, SR_48K, TONE_ZONE_220HZ)
        / goertzel_power(post_seg, SR_48K, TONE_ZONE_330HZ).max(MIN_POWER_FLOOR);

    assert!(
        pre_ratio >= ZONE_TONE_SELECTIVITY_MIN && post_ratio >= ZONE_TONE_SELECTIVITY_MIN,
        "hot_reload_quantized Multisample retained deleted C3(330Hz) zone instead of new C4->C3(220Hz): pre_330/220={pre_ratio:.2}, post_220/330={post_ratio:.6}"
    );
}
