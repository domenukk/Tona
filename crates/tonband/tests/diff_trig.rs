use tonband::fast_math::trig::{fast_atan2, fast_tan_for_filter};

#[test]
fn diff_fast_atan2() {
    let mut max_err: f32 = 0.0;

    for ix in 0..100 {
        let x: f32 = -1000.0 + (ix as f32 + 0.5) * 20.0;
        for iy in 0..100 {
            let y: f32 = -1000.0 + (iy as f32 + 0.5) * 20.0;

            let expected = y.atan2(x);
            let actual = fast_atan2(y, x);
            let err = (expected - actual).abs();

            if err > max_err {
                max_err = err;
            }
            assert!(
                err < 0.01,
                "fast_atan2 failed for y={y}, x={x}: expected={expected}, actual={actual}"
            );
        }
    }
    println!("fast_atan2 max error: {max_err}");
}

#[test]
fn diff_fast_tan_for_filter() {
    let mut max_err: f32 = 0.0;

    for fc in 20..20000 {
        let expected = (std::f32::consts::PI * (fc as f32) / 48_000.0).tan();
        let actual = fast_tan_for_filter(fc as f32, 1.0 / 48_000.0);
        let err = (expected - actual).abs();

        if err > max_err {
            max_err = err;
        }
        if fc < 20_000 {
            assert!(
                err / expected.abs().max(1.0) < 0.05,
                "fast_tan failed at fc={fc}: expected={expected}, actual={actual}"
            );
        }
    }
    println!("fast_tan max error: {max_err}");
}
