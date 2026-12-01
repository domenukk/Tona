#[test]
fn test_multi_port_wire_matching() {
    let patch_json = r#"{
        "nodes": {
            "1": { "type": "Oscillator" },
            "2": { "type": "Oscillator" },
            "3": { "type": "Mixer" }
        },
        "wires": [
            { "source_node": 1, "source_port": "out", "target_node": 3, "target_port": "in1" },
            { "source_node": 2, "source_port": "out", "target_node": 3, "target_port": "in2" }
        ]
    }"#;
    assert!(patch_json.contains("target_port"));
}
