use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use tonband::dsp::{
    beat_detector::BeatDetector,
    crossover::Lr4Crossover,
    dj_filter::DjFilter,
    mixing::{apply_gain, mix_buffers},
};

const SAMPLE_RATE: f32 = 44100.0;
const BUFFER_SIZE: usize = 1024;
const FILTER_COLOR: f32 = 0.25;
const CROSSOVER_FREQ: f32 = 250.0;
const MIX_GAIN: f32 = 0.75;
const APPLY_GAIN_VAL: f32 = 0.5;

fn bench_dj_filter(c: &mut Criterion) {
    let mut filter = DjFilter::new();
    filter.set_params(FILTER_COLOR, SAMPLE_RATE);

    let mut group = c.benchmark_group("dj_filter");
    group.bench_function("process", |b| {
        b.iter(|| {
            let res = filter.process(black_box(0.5), black_box(FILTER_COLOR));
            black_box(res);
        });
    });

    group.bench_function("set_params", |b| {
        b.iter(|| {
            filter.set_params(black_box(FILTER_COLOR), black_box(SAMPLE_RATE));
        });
    });
    group.finish();
}

fn bench_crossover(c: &mut Criterion) {
    let mut crossover = Lr4Crossover::default();
    crossover.set_freq(CROSSOVER_FREQ, SAMPLE_RATE);

    c.bench_function("crossover_process", |b| {
        b.iter(|| {
            let (low, high) = crossover.process(black_box(0.5));
            black_box(low);
            black_box(high);
        });
    });
}

fn bench_beat_detector(c: &mut Criterion) {
    let audio_data: Vec<f32> = (0..BUFFER_SIZE * 4)
        .map(|i| if i % 512 == 0 { 1.0 } else { 0.0 })
        .collect();

    c.bench_function("beat_detector_analyze", |b| {
        b.iter(|| {
            let grid =
                BeatDetector::analyze_transients(black_box(&audio_data), black_box(SAMPLE_RATE));
            black_box(grid);
        });
    });
}

fn bench_mixing(c: &mut Criterion) {
    let mut dest = vec![0.0f32; BUFFER_SIZE];
    let source = vec![0.5f32; BUFFER_SIZE];

    let mut group = c.benchmark_group("mixing");
    group.bench_function("mix_buffers", |b| {
        b.iter(|| {
            mix_buffers(
                black_box(&mut dest),
                black_box(&source),
                black_box(MIX_GAIN),
            );
        });
    });

    group.bench_function("apply_gain", |b| {
        b.iter(|| {
            apply_gain(black_box(&mut dest), black_box(APPLY_GAIN_VAL));
        });
    });
    group.finish();
}

fn bench_biquad(c: &mut Criterion) {
    use tonband::dsp::biquad::{BiquadCoeffs, Df2tBiquadState, SmoothedBiquad};

    let mut group = c.benchmark_group("biquad");

    let coeffs = BiquadCoeffs::lowpass(SAMPLE_RATE, 1000.0, 0.707);
    group.bench_function("df2t_process_single", |b| {
        let mut state = Df2tBiquadState::new();
        b.iter(|| {
            black_box(state.process(black_box(0.5), &coeffs));
        });
    });

    group.bench_function("df2t_process_buffer_1024", |b| {
        let mut state = Df2tBiquadState::new();
        let mut buffer = vec![0.5f32; BUFFER_SIZE];
        b.iter(|| {
            for sample in &mut buffer {
                *sample = state.process(*sample, &coeffs);
            }
            black_box(&buffer);
        });
    });

    group.bench_function("smoothed_process_buffer_1024", |b| {
        let mut smoothed = SmoothedBiquad::new(coeffs, 0.001);
        let target = BiquadCoeffs::highpass(SAMPLE_RATE, 2000.0, 1.0);
        smoothed.set_target(target);
        let mut buffer = vec![0.5f32; BUFFER_SIZE];
        b.iter(|| {
            for sample in &mut buffer {
                *sample = smoothed.process(*sample);
            }
            black_box(&buffer);
        });
    });

    group.finish();
}

fn bench_mixing_mono_to_stereo(c: &mut Criterion) {
    use tonband::dsp::mixing::mix_mono_to_stereo_accumulate;

    let mut dest = vec![0.0f32; BUFFER_SIZE * 2];
    let source = vec![0.5f32; BUFFER_SIZE];

    c.bench_function("mix_mono_to_stereo_1024", |b| {
        b.iter(|| {
            mix_mono_to_stereo_accumulate(
                black_box(&mut dest),
                black_box(&source),
                black_box(MIX_GAIN),
            );
        });
    });
}

criterion_group!(
    benches,
    bench_dj_filter,
    bench_crossover,
    bench_beat_detector,
    bench_mixing,
    bench_biquad,
    bench_mixing_mono_to_stereo
);
criterion_main!(benches);
