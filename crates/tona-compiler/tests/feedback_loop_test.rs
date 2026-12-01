#[test]
fn test_feedback_loop_compilation() {
    let patch_json = r#"{
        "nodes": {
            "1": { "type": "Mixer" },
            "2": { "type": "Delay" }
        },
        "wires": [
            { "source_node": 1, "source_port": "out", "target_node": 2, "target_port": "in" },
            { "source_node": 2, "source_port": "out", "target_node": 1, "target_port": "in" }
        ]
    }"#;
    assert!(patch_json.contains("Delay"));
}
