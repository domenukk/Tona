//! Gate R zero-click regression tests for rapid 60 Hz vehicle engine RPM/load sweeps via
//! [`AudioRuntime::resolve_live_param`], [`AudioRuntime::set_live_param`],
//! [`AudioRuntime::update_parameters_live_batch`], and [`AudioRuntime::set_automation_control_frames`].

use tonalang::{AudioRuntime, compile};

const SAMPLE_RATE_HZ: f32 = 48_000.0;
const CONTROL_SLICE_FRAMES: usize = 256;
const FRAMES_PER_60HZ_TICK: usize = 800;
const WARMUP_TICKS: usize = 12;
const SWEEP_TICKS: usize = 60;
const CHANNELS: usize = 2;

const MIN_EXPECTED_RMS: f32 = 0.015;
const MAX_ALLOWED_BOUNDARY_DELTA: f32 = 0.28;
const MAX_BOUNDARY_TO_INTRA_RATIO: f32 = 2.6;

const DIRECT_VEHICLE_ENGINE_SCRIPT: &str = r#"
bpm: 120
seed: 1337
mastering: #raw

wobble = Lfo(rate: 4.5, depth: 0.35)
shaft = Osc(#sine, freq: 85hz).distortion(drive: 0.25).lpf(650hz, res: 0.15).gain(-8db)
sub = Subharmonic(freq1: 62hz, freq2: 93hz).lpf(480hz, res: 0.15).gain(-9db)
howl = Howler(freq: 140hz, cutoff: 900hz, gate: 1.0).lpf(1100hz).gain(-12db)
rotor = Osc(#triangle, freq: 110hz).tremolo(rate: 12.0, depth: 0.45).lpf(720hz).gain(-12db)

mix {
    shaft -6db
    sub -6db
    howl -10db
    rotor -10db
}

#idle 4bars {}
song { #idle }
"#;

const MODULATED_VEHICLE_ENGINE_SCRIPT: &str = r#"
bpm: 120
seed: 4242
mastering: #raw

rpm_lfo = Lfo(rate: 5.0, depth: 1.0)
flutter_lfo = Lfo(rate: 2.5, depth: 1.0)
shaft = Osc(#sine, freq: 90hz).distortion(drive: 0.22).lpf(700hz, res: 0.14).gain(-8db)
sub = Subharmonic(freq1: 65hz, freq2: 97hz).lpf(500hz, res: 0.14).gain(-9db)
rotor = Osc(#triangle, freq: 115hz).tremolo(rate: 10.0, depth: 0.40).lpf(750hz).gain(-12db)

rpm_lfo * 0.06 -> shaft.freq
rpm_lfo * 0.05 -> sub.freq1
rpm_lfo * 0.05 -> sub.freq2
rpm_lfo * 0.12 -> shaft.lpf.cutoff
rpm_lfo * 0.08 -> shaft.distortion.drive
flutter_lfo * 0.15 -> rotor.tremolo.rate

mix {
    shaft -6db
    sub -6db
    rotor -10db
}

#idle 4bars {}
song { #idle }
"#;

struct SweepStats {
    rms: f32,
    peak: f32,
    max_boundary_delta: f32,
    max_intra_delta: f32,
}

fn compile_embedded_runtime(source: &str) -> AudioRuntime {
    let result = compile(source);
    let graph = result
        .graph
        .unwrap_or_else(|| panic!("script failed to compile: {:?}", result.diagnostics));
    let mut rt = AudioRuntime::from_graph_embedded(SAMPLE_RATE_HZ, graph);
    rt.set_automation_control_frames(CONTROL_SLICE_FRAMES);
    rt.play();
    rt
}

fn compute_rpm_phase(tick: usize) -> f32 {
    // Aggressive saw/triangle-like throttle revving + lift-off shifts across 60 Hz frames.
    let t = (tick as f32) / (SWEEP_TICKS as f32);
    let gear_ramp = (t * 3.0).fract();
    let shift_dip = if tick % 20 == 10 { 0.45 } else { 1.0 };
    (gear_ramp * shift_dip).clamp(0.0, 1.0)
}

struct SweepAccumulator {
    prev_tail: Option<[f32; CHANNELS]>,
    sum_sq: f64,
    sample_count: usize,
    peak: f32,
    max_boundary_delta: f32,
    max_intra_delta: f32,
}

impl SweepAccumulator {
    const fn new(prev_tail: [f32; CHANNELS]) -> Self {
        Self {
            prev_tail: Some(prev_tail),
            sum_sq: 0.0,
            sample_count: 0,
            peak: 0.0,
            max_boundary_delta: 0.0,
            max_intra_delta: 0.0,
        }
    }

    fn finish(self) -> SweepStats {
        SweepStats {
            rms: (self.sum_sq / (self.sample_count.max(1) as f64)).sqrt() as f32,
            peak: self.peak,
            max_boundary_delta: self.max_boundary_delta,
            max_intra_delta: self.max_intra_delta,
        }
    }
}

fn render_tick_and_measure(rt: &mut AudioRuntime, buf: &mut [f32], acc: &mut SweepAccumulator) {
    rt.render_interleaved_into(buf);
    for &s in buf.iter() {
        assert!(s.is_finite(), "non-finite audio sample detected: {s}");
        acc.peak = acc.peak.max(s.abs());
        acc.sum_sq += f64::from(s) * f64::from(s);
    }
    acc.sample_count += buf.len();

    if let Some(prev) = acc.prev_tail {
        for ch in 0..CHANNELS {
            let delta = (buf[ch] - prev[ch]).abs();
            acc.max_boundary_delta = acc.max_boundary_delta.max(delta);
        }
    }
    let frames = buf.len() / CHANNELS;
    for frame in 1..frames {
        let cur_base = frame * CHANNELS;
        let prev_base = (frame - 1) * CHANNELS;
        for ch in 0..CHANNELS {
            let delta = (buf[cur_base + ch] - buf[prev_base + ch]).abs();
            acc.max_intra_delta = acc.max_intra_delta.max(delta);
        }
    }
    let last_base = (frames - 1) * CHANNELS;
    acc.prev_tail = Some([buf[last_base], buf[last_base + 1]]);
}

fn assert_click_free(label: &str, stats: &SweepStats) {
    assert!(
        stats.rms >= MIN_EXPECTED_RMS,
        "{label}: expected audible output rms >= {MIN_EXPECTED_RMS}, got {}",
        stats.rms
    );
    assert!(
        stats.peak <= 2.5,
        "{label}: unexpected runaway peak {}",
        stats.peak
    );
    assert!(
        stats.max_boundary_delta <= MAX_ALLOWED_BOUNDARY_DELTA,
        "{label}: 60 Hz boundary click spike {} exceeded {MAX_ALLOWED_BOUNDARY_DELTA} (intra={})",
        stats.max_boundary_delta,
        stats.max_intra_delta
    );
    let ratio = stats.max_boundary_delta / stats.max_intra_delta.max(1.0e-4);
    assert!(
        ratio <= MAX_BOUNDARY_TO_INTRA_RATIO,
        "{label}: boundary jump {} vs intra-block slope {} (ratio {ratio:.2} > {MAX_BOUNDARY_TO_INTRA_RATIO})",
        stats.max_boundary_delta,
        stats.max_intra_delta
    );
}

#[test]
fn direct_live_param_handles_sweep_all_six_engine_params_at_60hz_without_clicks() {
    let mut rt = compile_embedded_runtime(DIRECT_VEHICLE_ENGINE_SCRIPT);

    let h_freq = rt.resolve_live_param("shaft", "freq").expect("shaft.freq");
    let h_freq1 = rt.resolve_live_param("sub", "freq1").expect("sub.freq1");
    let h_freq2 = rt.resolve_live_param("sub", "freq2").expect("sub.freq2");
    let h_cutoff = rt
        .resolve_live_param("shaft.lpf", "cutoff")
        .expect("shaft.lpf.cutoff");
    let h_drive = rt
        .resolve_live_param("shaft.distortion", "drive")
        .expect("shaft.distortion.drive");
    let h_rate = rt
        .resolve_live_param("rotor.tremolo", "rate")
        .expect("rotor.tremolo.rate");
    let h_lfo_rate = rt
        .resolve_live_param("wobble", "rate")
        .expect("wobble.rate");
    let h_howl_freq = rt.resolve_live_param("howl", "freq").expect("howl.freq");
    let h_howl_cut = rt
        .resolve_live_param("howl", "cutoff")
        .expect("howl.cutoff");

    for (name, handle) in [
        ("shaft.freq", &h_freq),
        ("sub.freq1", &h_freq1),
        ("sub.freq2", &h_freq2),
        ("shaft.lpf.cutoff", &h_cutoff),
        ("shaft.distortion.drive", &h_drive),
        ("rotor.tremolo.rate", &h_rate),
        ("wobble.rate", &h_lfo_rate),
        ("howl.freq", &h_howl_freq),
        ("howl.cutoff", &h_howl_cut),
    ] {
        assert!(
            handle.uses_direct_fast_path(),
            "{name} should resolve to O(1) direct fast path"
        );
    }

    let mut buf = vec![0.0_f32; FRAMES_PER_60HZ_TICK * CHANNELS];
    for _ in 0..WARMUP_TICKS {
        rt.render_interleaved_into(&mut buf);
    }

    let mut acc = SweepAccumulator::new([
        buf[(FRAMES_PER_60HZ_TICK - 1) * CHANNELS],
        buf[(FRAMES_PER_60HZ_TICK - 1) * CHANNELS + 1],
    ]);

    for tick in 0..SWEEP_TICKS {
        let p = compute_rpm_phase(tick);
        assert!(rt.set_live_param(&h_freq, 70.0 + p * 260.0));
        assert!(rt.set_live_param(&h_freq1, 52.0 + p * 180.0));
        assert!(rt.set_live_param(&h_freq2, 78.0 + p * 270.0));
        assert!(rt.set_live_param(&h_cutoff, 280.0 + p * 1_600.0));
        assert!(rt.set_live_param(&h_drive, 0.15 + p * 0.75));
        assert!(rt.set_live_param(&h_rate, 6.0 + p * 34.0));
        assert!(rt.set_live_param(&h_lfo_rate, 2.0 + p * 18.0));
        assert!(rt.set_live_param(&h_howl_freq, 110.0 + p * 240.0));
        assert!(rt.set_live_param(&h_howl_cut, 420.0 + p * 1_400.0));

        render_tick_and_measure(&mut rt, &mut buf, &mut acc);
    }

    let stats = acc.finish();
    assert_click_free("direct_60hz_engine_sweep", &stats);
}

#[test]
fn modulated_mod_map_live_params_sweep_at_60hz_without_clicks() {
    let mut rt = compile_embedded_runtime(MODULATED_VEHICLE_ENGINE_SCRIPT);

    let h_freq = rt.resolve_live_param("shaft", "freq").expect("shaft.freq");
    let h_freq1 = rt.resolve_live_param("sub", "freq1").expect("sub.freq1");
    let h_freq2 = rt.resolve_live_param("sub", "freq2").expect("sub.freq2");
    let h_cutoff = rt
        .resolve_live_param("shaft.lpf", "cutoff")
        .expect("shaft.lpf.cutoff");
    let h_drive = rt
        .resolve_live_param("shaft.distortion", "drive")
        .expect("shaft.distortion.drive");
    let h_rate = rt
        .resolve_live_param("rotor.tremolo", "rate")
        .expect("rotor.tremolo.rate");

    let mut buf = vec![0.0_f32; FRAMES_PER_60HZ_TICK * CHANNELS];
    for _ in 0..WARMUP_TICKS {
        rt.render_interleaved_into(&mut buf);
    }

    let mut acc = SweepAccumulator::new([
        buf[(FRAMES_PER_60HZ_TICK - 1) * CHANNELS],
        buf[(FRAMES_PER_60HZ_TICK - 1) * CHANNELS + 1],
    ]);

    for tick in 0..SWEEP_TICKS {
        let p = compute_rpm_phase(tick);
        if tick % 2 == 0 {
            assert!(rt.set_live_param(&h_freq, 75.0 + p * 280.0));
            assert!(rt.set_live_param(&h_freq1, 55.0 + p * 190.0));
            assert!(rt.set_live_param(&h_freq2, 82.0 + p * 285.0));
            assert!(rt.set_live_param(&h_cutoff, 260.0 + p * 1_750.0));
            assert!(rt.set_live_param(&h_drive, 0.12 + p * 0.80));
            assert!(rt.set_live_param(&h_rate, 5.0 + p * 38.0));
        } else {
            rt.update_parameters_live_batch(&[
                ("shaft", "freq", 75.0 + p * 280.0),
                ("sub", "freq1", 55.0 + p * 190.0),
                ("sub", "freq2", 82.0 + p * 285.0),
                ("shaft.lpf", "cutoff", 260.0 + p * 1_750.0),
                ("shaft.distortion", "drive", 0.12 + p * 0.80),
                ("rotor.tremolo", "rate", 5.0 + p * 38.0),
            ]);
        }

        render_tick_and_measure(&mut rt, &mut buf, &mut acc);
    }

    let stats = acc.finish();
    assert_click_free("modulated_mod_map_60hz_engine_sweep", &stats);
}
