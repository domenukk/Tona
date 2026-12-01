use tonband::{
    graph::GraphNode,
    modules::spatial::{AmbisonicsEncodeNode, AtmosNode},
};

use crate::harness::TestHarness;

#[test]
fn test_ambisonics_encode_static() {
    let mut harness = TestHarness::new();
    let mut encode = AmbisonicsEncodeNode::default();

    encode.set_parameter("azimuth", harness.create_control(0.0)); // Front
    encode.set_parameter("elevation", harness.create_control(0.0)); // Horizon

    let frames = 100;
    let input_data: Vec<f32> = vec![1.0; frames];
    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut encode, vec![input_buf], frames);

    assert_eq!(outputs.len(), 1);
    let data = TestHarness::get_audio_data(&outputs[0]);

    // Output interleaved W, X, Y, Z. For 0/0: W=s*0.7071, X=s, Y=0, Z=0.

    let channels = 4;
    for i in 0..frames {
        let w = data[i * channels];
        let x = data[i * channels + 1];
        let y = data[i * channels + 2];
        let z = data[i * channels + 3];

        assert!(
            (w - core::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5,
            "W channel incorrect at frame {i}"
        );
        assert!((x - 1.0).abs() < 1e-5, "X channel incorrect at frame {i}");
        assert!(y.abs() < 1e-5, "Y channel incorrect at frame {i}");
        assert!(z.abs() < 1e-5, "Z channel incorrect at frame {i}");
    }
}

#[test]
fn test_atmos_static() {
    let mut harness = TestHarness::new();
    let mut atmos = AtmosNode::default();

    atmos.set_parameter("x", harness.create_control(1.0)); // Front
    atmos.set_parameter("y", harness.create_control(0.0));
    atmos.set_parameter("z", harness.create_control(0.0));

    let frames = 100;
    let input_data: Vec<f32> = vec![1.0; frames];
    let input_buf = harness.create_audio(&input_data, 1);
    let outputs = harness.process(&mut atmos, vec![input_buf], frames);

    assert_eq!(outputs.len(), 1);
    let data = TestHarness::get_audio_data(&outputs[0]);

    let channels = 4;
    for i in 0..frames {
        let w = data[i * channels];
        let x = data[i * channels + 1];
        let y = data[i * channels + 2];
        let z = data[i * channels + 3];

        assert!(
            (w - core::f32::consts::FRAC_1_SQRT_2).abs() < 1e-5,
            "W channel incorrect at frame {i}"
        );
        assert!((x - 1.0).abs() < 1e-5, "X channel incorrect at frame {i}");
        assert!(y.abs() < 1e-5, "Y channel incorrect at frame {i}");
        assert!(z.abs() < 1e-5, "Z channel incorrect at frame {i}");
    }
}
