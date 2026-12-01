//! Gate R (`M21.13` / `F8.8`) verification tests: persistent lexical scope chain for
//! [`tonalang::evaluator::Environment`], zero outer-binding deep clones across `.map`,
//! `.filter`, `.map_velocity`, `.sometimes`, and user `fn` / `synth` calls, zero redundant
//! `String` allocations on repeated `Environment::get` hits, `ML.27` unused-binding read
//! propagation + parameter shadowing accuracy, and rendered stereo PCM bit-identity.

use std::{fmt::Write, time::Instant};

use tonalang::{
    compile,
    evaluator::{Environment, RuntimeValue},
    runtime::AudioRuntime,
    types::constants::{SEVERITY_ERROR, SEVERITY_WARNING},
};

const SAMPLE_RATE_HZ: f32 = 44_100.0;
const RENDER_BLOCK_FRAMES: usize = 256;
const RENDER_DURATION_FRAMES: usize = 88_200;
const LARGE_BINDING_COUNT: usize = 500;
const SMALL_BINDING_COUNT: usize = 5;
const OUTER_ARRAY_ELEMENTS: usize = 64;
const PATTERN_STEP_COUNT: usize = 256;
const REPEATED_LOOKUP_COUNT: usize = 256;
const MIN_AUDIBLE_RMS: f64 = 0.01;
const MAX_LINEAR_PEAK: f32 = 1.0;
const BASE_MIDI_PITCH: usize = 48;
const PITCH_SPAN_SEMITONES: usize = 24;
const TIMING_WARMUP_RUNS: usize = 1;
const TIMING_MEASURED_RUNS: usize = 3;
const MAX_STEP_PASS_SLOWDOWN_RATIO: f64 = 4.0;
const KEY_OUTER_SHIFT: &str = "outer_shift";
const KEY_CASE_TARGET: &str = "TempoScaleFactor";
const KEY_CASE_QUERY: &str = "temposcalefactor";
const UNUSED_BINDING_SUBSTR: &str = "unused binding";

fn append_outer_array_bindings(buf: &mut String, binding_count: usize, array_len: usize) {
    for b in 0..binding_count {
        write!(buf, "_outer_arr_{b} = [").expect("write binding prefix");
        for idx in 0..array_len {
            if idx > 0 {
                buf.push_str(", ");
            }
            let midi = BASE_MIDI_PITCH + ((b + idx) % PITCH_SPAN_SEMITONES);
            write!(buf, "{midi}").expect("write midi element");
        }
        buf.push_str("]\n");
    }
}

fn build_scaling_script(binding_count: usize, step_count: usize) -> String {
    let mut src = String::with_capacity(binding_count * 280 + 1024);
    src.push_str("bpm: 128\n");
    append_outer_array_bindings(&mut src, binding_count, OUTER_ARRAY_ELEMENTS);
    write!(
        src,
        "{KEY_OUTER_SHIFT} = 2\n\
         fn shift_step(note_val, idx) {{\n\
             return note_val + {KEY_OUTER_SHIFT} + (idx % 3)\n\
         }}\n\
         seed_pat = [60, 62, 64, 67] * {}\n\
         mapped_pat = seed_pat.map((n, i) => shift_step(n, i))\n\
         filtered_pat = mapped_pat.filter((n, i) => n >= 60)\n\
         vel_pat = filtered_pat.map_velocity((i, v) => v * 0.85)\n\
         final_pat = vel_pat.sometimes(1.0, (step_el, i) => step_el)\n\
         lead = Saw(cutoff: 2200hz, res: 0.2)\n\
         #main 4bars {{\n\
             lead final_pat\n\
         }}\n",
        step_count / 4
    )
    .expect("write scaling script body");
    src
}

fn render_stereo_interleaved(script: &str, total_frames: usize) -> Vec<f32> {
    let compiled = compile(script);
    let errors: Vec<&str> = compiled
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_ERROR)
        .map(|d| d.message.as_str())
        .collect();
    assert!(
        errors.is_empty(),
        "expected clean compilation without errors, got: {errors:?}"
    );
    let graph = compiled
        .graph
        .expect("compiled script must produce a graph");

    let mut runtime = AudioRuntime::new(SAMPLE_RATE_HZ);
    runtime.enable_spectrum = false;
    runtime.load_graph(graph, false);
    runtime.play();

    let mut interleaved = Vec::with_capacity(total_frames * 2);
    let mut left = vec![0.0_f32; RENDER_BLOCK_FRAMES];
    let mut right = vec![0.0_f32; RENDER_BLOCK_FRAMES];
    let mut rendered_frames = 0_usize;
    while rendered_frames < total_frames {
        let block = (total_frames - rendered_frames).min(RENDER_BLOCK_FRAMES);
        left[..block].fill(0.0);
        right[..block].fill(0.0);
        runtime.process(&mut left[..block], &mut right[..block]);
        for i in 0..block {
            interleaved.push(left[i]);
            interleaved.push(right[i]);
        }
        rendered_frames += block;
    }
    interleaved
}

fn stereo_rms_and_peak(interleaved: &[f32]) -> (f64, f32) {
    assert_ne!(interleaved.len(), 0);
    let mut sum_sq = 0.0_f64;
    let mut peak = 0.0_f32;
    for &sample in interleaved {
        assert!(
            sample.is_finite(),
            "rendered sample must be finite, got {sample}"
        );
        sum_sq += f64::from(sample) * f64::from(sample);
        peak = peak.max(sample.abs());
    }
    let rms = (sum_sq / (interleaved.len() as f64)).sqrt();
    (rms, peak)
}

#[test]
fn test_f8_8_500_large_bindings_256_step_transforms_and_user_fn_perform_zero_outer_clones() {
    let script_500 = build_scaling_script(LARGE_BINDING_COUNT, PATTERN_STEP_COUNT);
    let script_500_4 = build_scaling_script(LARGE_BINDING_COUNT, 4);
    let script_5 = build_scaling_script(SMALL_BINDING_COUNT, PATTERN_STEP_COUNT);
    let script_5_4 = build_scaling_script(SMALL_BINDING_COUNT, 4);

    Environment::reset_perf_counters();
    let res_500 = compile(&script_500);
    let clones_500 = Environment::cloned_binding_entries();

    Environment::reset_perf_counters();
    let res_500_4 = compile(&script_500_4);
    let clones_500_4 = Environment::cloned_binding_entries();

    assert!(
        res_500
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "500-binding script must compile without errors: {:?}",
        res_500.diagnostics
    );
    assert!(res_500_4.graph.is_some());
    assert_eq!(
        clones_500, clones_500_4,
        "expected 0 per-step outer-binding clones across 500 array bindings + 256-step .map/.filter/.map_velocity/.sometimes + user fn (256 steps={clones_500} vs 4 steps={clones_500_4})"
    );

    Environment::reset_perf_counters();
    let res_5 = compile(&script_5);
    let clones_5 = Environment::cloned_binding_entries();

    Environment::reset_perf_counters();
    let res_5_4 = compile(&script_5_4);
    let clones_5_4 = Environment::cloned_binding_entries();

    assert!(res_5.graph.is_some());
    assert!(res_5_4.graph.is_some());
    assert_eq!(
        clones_5, clones_5_4,
        "expected 0 per-step outer-binding clones on 5-binding script (256 steps={clones_5} vs 4 steps={clones_5_4})"
    );

    // Measure ONLY the 256-step transform pass delta by comparing (500 bindings + 256 steps)
    // minus (500 bindings + 4 steps) vs (5 bindings + 256 steps) minus (5 bindings + 4 steps),
    // proving per-step evaluation time is independent of |env|.
    let parsed_500_256 = tonalang::parse_script(&script_500).expect("parse 500/256");
    let parsed_500_4 = tonalang::parse_script(&script_500_4).expect("parse 500/4");
    let parsed_5_256 = tonalang::parse_script(&script_5).expect("parse 5/256");

    for _ in 0..TIMING_WARMUP_RUNS {
        let mut ev = tonalang::evaluator::Evaluator::new();
        assert_ne!(ev.compile(&parsed_500_256).events.len(), 0);
    }

    let mut min_500_delta_secs = f64::MAX;
    let mut min_5_total_secs = f64::MAX;
    for _ in 0..TIMING_MEASURED_RUNS {
        let t0 = Instant::now();
        let mut ev_full = tonalang::evaluator::Evaluator::new();
        assert_ne!(ev_full.compile(&parsed_500_256).events.len(), 0);
        let d_full = t0.elapsed().as_secs_f64();

        let t1 = Instant::now();
        let mut ev_base = tonalang::evaluator::Evaluator::new();
        assert_ne!(ev_base.compile(&parsed_500_4).events.len(), 0);
        let d_base = t1.elapsed().as_secs_f64();

        min_500_delta_secs = min_500_delta_secs.min((d_full - d_base).max(0.0));

        let t2 = Instant::now();
        let mut ev_small = tonalang::evaluator::Evaluator::new();
        assert_ne!(ev_small.compile(&parsed_5_256).events.len(), 0);
        min_5_total_secs = min_5_total_secs.min(t2.elapsed().as_secs_f64());
    }
    assert!(
        min_500_delta_secs <= min_5_total_secs * MAX_STEP_PASS_SLOWDOWN_RATIO,
        "256-step transform pass scaled super-linearly with |env|: 500-binding step delta {min_500_delta_secs:.6}s > {MAX_STEP_PASS_SLOWDOWN_RATIO}x 5-binding compile {min_5_total_secs:.6}s"
    );
}

#[test]
fn test_f8_8_repeated_environment_get_allocates_read_binding_string_only_once() {
    let mut env = Environment::new();
    env.set(KEY_OUTER_SHIFT.to_string(), RuntimeValue::Number(7.0));
    env.set(KEY_CASE_TARGET.to_string(), RuntimeValue::Number(1.25));

    Environment::reset_perf_counters();
    for _ in 0..REPEATED_LOOKUP_COUNT {
        assert_eq!(env.get(KEY_OUTER_SHIFT), Some(&RuntimeValue::Number(7.0)));
        assert_eq!(
            env.get_case_insensitive(KEY_CASE_QUERY),
            Some(&RuntimeValue::Number(1.25))
        );
    }
    let allocs = Environment::read_binding_insert_allocs();
    assert_eq!(
        allocs, 2,
        "expected exactly 2 read_bindings String allocations (1 per distinct binding) across {REPEATED_LOOKUP_COUNT} repeated lookups, got {allocs}"
    );
    assert!(env.is_binding_read(KEY_OUTER_SHIFT));
    assert!(env.is_binding_read(KEY_CASE_TARGET));
}

#[test]
fn test_f8_8_ml27_unused_let_diagnostics_propagate_outer_reads_and_respect_shadowing() {
    let script = "\
bpm: 120
let unread_outer = [60, 64, 67, 71]
let shadowed_unread = [62, 65, 69, 72]
let used_in_map = 2
let used_in_filter = 58
let used_in_vel = 0.85
let used_in_fn = 3
let used_in_synth = 1800hz

fn add_fn_offset(note_num) {
    return note_num + used_in_fn
}

synth CustomSaw() {
    Saw(cutoff: used_in_synth)
}

let p0 = [60, 62, 64, 67]
let p1 = p0.map((shadowed_unread) => add_fn_offset(shadowed_unread + used_in_map))
let p2 = p1.filter((n) => n >= used_in_filter)
let p3 = p2.map_velocity((i, v) => v * used_in_vel)
lead = CustomSaw()
#sec 2bars {
    lead p3
}
";
    let res = compile(script);
    assert!(
        res.diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .all(|d| d.code == Some(tonalang::DiagnosticCode::RemovedSpelling)),
        "only RemovedSpelling diagnostics for legacy 'let' declarations are expected, got: {:?}",
        res.diagnostics
    );
    let unused_warnings: Vec<&str> = res
        .diagnostics
        .iter()
        .filter(|d| d.severity == SEVERITY_WARNING && d.message.contains(UNUSED_BINDING_SUBSTR))
        .map(|d| d.message.as_str())
        .collect();

    assert!(
        unused_warnings
            .iter()
            .any(|m| m.contains("unused binding 'unread_outer'")),
        "expected ML.27 unused warning for 'unread_outer', got: {unused_warnings:?}"
    );
    assert!(
        unused_warnings
            .iter()
            .any(|m| m.contains("unused binding 'shadowed_unread'")),
        "expected ML.27 unused warning for outer 'shadowed_unread' shadowed by lambda param, got: {unused_warnings:?}"
    );

    for used_name in [
        "used_in_map",
        "used_in_filter",
        "used_in_vel",
        "used_in_fn",
        "used_in_synth",
        "p0",
        "p1",
        "p2",
        "p3",
        "lead",
    ] {
        let needle = format!("unused binding '{used_name}'");
        assert!(
            !unused_warnings.iter().any(|m| m.contains(&needle)),
            "binding '{used_name}' was read inside lambda/fn/synth scope and must NOT be flagged unused, got: {unused_warnings:?}"
        );
    }
}

#[test]
fn test_f8_8_rendered_pcm_bit_identical_and_non_silent_across_500_outer_bindings() {
    let core_song = "\
shift_semitones = 7
fn transpose_step(n) {
    return n + shift_semitones
}
base_notes = [48, 53, 55, 60, 62, 65, 67, 72]
kept = base_notes.filter((n) => n >= 53)
shifted = kept.map((n) => transpose_step(n))
accented = shifted.map_velocity((i, v) => v * 0.75)
lead = Saw(cutoff: 2400hz, res: 0.25, release: 120ms)
#groove 2bars {
    lead accented
}
";

    let mut script_with_500 = String::with_capacity(LARGE_BINDING_COUNT * 280 + 1024);
    script_with_500.push_str("bpm: 120\nmastering: #raw\nautomix: off\n");
    append_outer_array_bindings(
        &mut script_with_500,
        LARGE_BINDING_COUNT,
        OUTER_ARRAY_ELEMENTS,
    );
    let mut base_500 = script_with_500.clone();
    base_500.push_str(
        "shift_semitones = 7\n\
         fn transpose_step(n) { return n + shift_semitones }\n\
         base_notes = [60]\n\
         kept = base_notes.filter((n) => n >= 53)\n\
         shifted = kept.map((n) => transpose_step(n))\n\
         accented = shifted.map_velocity((i, v) => v * 0.75)\n\
         lead = Saw(cutoff: 2400hz, res: 0.25, release: 120ms)\n\
         #groove 2bars { lead accented }\n",
    );
    script_with_500.push_str(core_song);

    let mut script_with_0 = String::from("bpm: 120\nmastering: #raw\nautomix: off\n");
    script_with_0.push_str(core_song);

    let explicit_reference = "\
bpm: 120
mastering: #raw
automix: off
ref_pat = [_ 60 62 67  69 72 74 79].vel(0.6375)
lead = Saw(cutoff: 2400hz, res: 0.25, release: 120ms)
#groove 2bars {
    lead ref_pat
}
";

    Environment::reset_perf_counters();
    let base_res = compile(&base_500);
    assert!(base_res.graph.is_some());
    let clones_base_500 = Environment::cloned_binding_entries();

    Environment::reset_perf_counters();
    let pcm_500 = render_stereo_interleaved(&script_with_500, RENDER_DURATION_FRAMES);
    let clones_500 = Environment::cloned_binding_entries();
    assert_eq!(
        clones_500, clones_base_500,
        "expected 0 per-step outer-binding clones across .filter/.map/.map_velocity while compiling 500-binding audio render script (got {clones_500} vs baseline {clones_base_500})"
    );

    let pcm_0 = render_stereo_interleaved(&script_with_0, RENDER_DURATION_FRAMES);
    let pcm_ref = render_stereo_interleaved(explicit_reference, RENDER_DURATION_FRAMES);

    let (rms_500, peak_500) = stereo_rms_and_peak(&pcm_500);
    assert!(
        rms_500 > MIN_AUDIBLE_RMS,
        "rendered audio must be non-silent, got RMS {rms_500:.6}"
    );
    assert!(
        peak_500 <= MAX_LINEAR_PEAK,
        "rendered peak must stay within [-1, 1], got {peak_500:.6}"
    );
    assert_eq!(pcm_500.len(), pcm_0.len(), "PCM frame counts must match");
    for (idx, (&a, &b)) in pcm_500.iter().zip(pcm_0.iter()).enumerate() {
        assert_eq!(
            a.to_bits(),
            b.to_bits(),
            "PCM sample {idx} diverged between 500-binding scope ({a}) and 0-binding scope ({b})"
        );
    }
    for (idx, (&a, &r)) in pcm_500.iter().zip(pcm_ref.iter()).enumerate() {
        assert_eq!(
            a.to_bits(),
            r.to_bits(),
            "PCM sample {idx} diverged between .filter/.map/.map_velocity ({a}) and explicit pattern ({r})"
        );
    }
}

#[test]
fn test_f8_8_nested_and_stored_closures_preserve_lexical_captures_with_zero_clones() {
    let build_closure_song = |repeats: usize| {
        let mut s = String::with_capacity(LARGE_BINDING_COUNT * 280 + 512);
        s.push_str("bpm: 120\n");
        append_outer_array_bindings(&mut s, LARGE_BINDING_COUNT, OUTER_ARRAY_ELEMENTS);
        write!(
            s,
            "\
adders = ([48, 52, 55, 60] * {repeats}).map((x) => (y) => x + y)
notes = adders.map((adder) => adder(12))
lead = Saw()
#main 4bars {{
    lead notes
}}
"
        )
        .expect("write closure song");
        s
    };
    let song_256 = build_closure_song(64);
    let song_4 = build_closure_song(1);

    Environment::reset_perf_counters();
    let compiled_4 = compile(&song_4);
    let clones_song_4 = Environment::cloned_binding_entries();
    assert!(compiled_4.graph.is_some());

    Environment::reset_perf_counters();
    let compiled_256 = compile(&song_256);
    let clones_song_256 = Environment::cloned_binding_entries();
    assert!(
        compiled_256
            .diagnostics
            .iter()
            .all(|d| d.severity != SEVERITY_ERROR),
        "256-closure song must compile without errors: {:?}",
        compiled_256.diagnostics
    );
    assert_eq!(
        clones_song_256, clones_song_4,
        "expected 0 per-closure outer-binding clones across 500 outer bindings + 256 escaping closures (256 closures={clones_song_256} vs 4 closures={clones_song_4})"
    );
    let graph = compiled_256.graph.expect("compiled 256-closure graph");
    let first_four_notes: Vec<f64> = graph
        .events
        .iter()
        .filter(|e| e.event_type == "note_on")
        .take(4)
        .filter_map(|e| e.params.get("note").and_then(serde_json::Value::as_f64))
        .collect();
    assert_eq!(first_four_notes, vec![60.0, 64.0, 67.0, 72.0]);

    let build_assert_script = |repeats: usize| {
        let mut s = String::new();
        append_outer_array_bindings(&mut s, SMALL_BINDING_COUNT, OUTER_ARRAY_ELEMENTS);
        write!(
            s,
            "\
adders = ([10, 20, 30] * {repeats}).map((x) => (y) => x + y)
applied = adders.map((adder) => adder(5))
assert_eq(applied, [15, 25, 35] * {repeats})
make_adder = (base) => (step) => base + step
f10 = make_adder(10)
f20 = make_adder(20)
assert_eq(f10(7), 17)
assert_eq(f20(7), 27)
nested = [100, 200].map((a) => [1, 2].map((b) => a + b))
assert_eq(nested, [[101, 102], [201, 202]])
"
        )
        .expect("write closure assert script");
        s
    };

    Environment::reset_perf_counters();
    let res_small = compile(&build_assert_script(1));
    let clones_small = Environment::cloned_binding_entries();

    Environment::reset_perf_counters();
    let res_large = compile(&build_assert_script(64));
    let clones_large = Environment::cloned_binding_entries();

    for res in [&res_small, &res_large] {
        let errors: Vec<&str> = res
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .map(|d| d.message.as_str())
            .collect();
        assert!(
            errors.is_empty(),
            "nested/stored closure assertions must pass without errors, got: {errors:?}"
        );
    }
    assert_eq!(
        clones_large, clones_small,
        "per-element closure creation/invocation must add 0 outer-binding clones (192 closures={clones_large} vs 3 closures={clones_small})"
    );
}
