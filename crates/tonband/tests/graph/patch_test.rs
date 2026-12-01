use tonband::graph::*;

#[test]
fn test_patch_signal_chain() {
    let mut patch = Patch::new();
    let id1 = NodeId::new();
    let id2 = NodeId::new();
    let id3 = NodeId::new();

    patch.add_fruit(id1);
    patch.add_fruit(id2);
    assert_eq!(patch.signal_chain, vec![id1, id2]);

    patch.insert_fruit(1, id3);
    assert_eq!(patch.signal_chain, vec![id1, id3, id2]);

    patch.swap_fruits(0, 2);
    assert_eq!(patch.signal_chain, vec![id2, id3, id1]);

    patch.remove_fruit(id3);
    assert_eq!(patch.signal_chain, vec![id2, id1]);
}

#[test]
fn test_patch_modulators() {
    let mut patch = Patch::new();
    let id1 = NodeId::new();
    let id2 = NodeId::new();

    patch.add_spider(id1);
    patch.add_spider(id2);
    assert_eq!(patch.modulators, vec![id1, id2]);

    patch.remove_spider(id1);
    assert_eq!(patch.modulators, vec![id2]);
}

#[test]
fn test_patch_modulation_matrix() {
    let mut patch = Patch::new();
    let src = NodeId::new();
    let dst = NodeId::new();

    patch.add_modulation(src, dst, "cutoff".into(), 0.5);
    assert_eq!(patch.mod_matrix.len(), 1);

    let binding = patch.find_modulation_binding(dst, "cutoff").unwrap();
    assert_eq!(binding.source_node, src);
    assert_eq!(binding.amount, 0.5);

    patch.remove_modulation(src, dst, "cutoff");
    assert_eq!(patch.mod_matrix.len(), 0);
}

#[test]
fn test_patch_macros() {
    let mut patch = Patch::new();
    let id = NodeId::new();

    patch.bind_macro(0, id, "volume".into());
    assert_eq!(patch.macros[0], Some((id, "volume".into())));

    // Out of bounds should be ignored
    patch.bind_macro(9, id, "ignored".into());
}

#[test]
fn test_patch_clear() {
    let mut patch = Patch::new();
    patch.add_fruit(NodeId::new());
    patch.add_spider(NodeId::new());
    patch.bind_macro(0, NodeId::new(), "param".into());

    patch.clear();

    assert_eq!(patch.signal_chain.len(), 0);
    assert_eq!(patch.modulators.len(), 0);
    assert_eq!(patch.mod_matrix.len(), 0);
    assert!(patch.macros.iter().all(std::option::Option::is_none));
}

#[test]
fn test_patch_generate_wires() {
    let mut patch = Patch::new();
    let id1 = NodeId::new();
    let id2 = NodeId::new();

    patch.add_fruit(id1);
    patch.add_fruit(id2);

    let source = NodeId::new();
    let target = NodeId::new();

    let wires = patch.generate_wires(Some(source), Some(target));

    // Should connect source -> id1 -> id2 -> target
    assert_eq!(wires.len(), 3);
    assert_eq!(wires[0].output_node, source);
    assert_eq!(wires[0].input_node, id1);
    assert_eq!(wires[1].output_node, id1);
    assert_eq!(wires[1].input_node, id2);
    assert_eq!(wires[2].output_node, id2);
    assert_eq!(wires[2].input_node, target);
}

#[test]
fn test_patch_serialization() {
    let mut patch = Patch::new();
    let id1 = NodeId::new();
    let id2 = NodeId::new();
    let src = NodeId::new();

    patch.add_fruit(id1);
    patch.add_fruit(id2);
    patch.add_spider(src);
    patch.add_modulation(src, id1, "cutoff".into(), 0.5);
    patch.bind_macro(0, id1, "volume".into());

    // Serialize to JSON
    let json = serde_json::to_string(&patch).unwrap();

    // Deserialize back
    let deserialized: Patch = serde_json::from_str(&json).unwrap();

    assert_eq!(deserialized.signal_chain, patch.signal_chain);
    assert_eq!(deserialized.modulators, patch.modulators);
    assert_eq!(deserialized.mod_matrix.len(), patch.mod_matrix.len());
    assert_eq!(
        deserialized.mod_matrix[0].source_node,
        patch.mod_matrix[0].source_node
    );
    assert_eq!(
        deserialized.mod_matrix[0].target_node,
        patch.mod_matrix[0].target_node
    );
    assert_eq!(
        deserialized.mod_matrix[0].target_parameter,
        patch.mod_matrix[0].target_parameter
    );
    assert_eq!(
        deserialized.mod_matrix[0].amount,
        patch.mod_matrix[0].amount
    );
    assert_eq!(deserialized.macros[0], patch.macros[0]);
}
