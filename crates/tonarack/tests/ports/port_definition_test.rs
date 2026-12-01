use tonarack::audio::graph::{DataType, PortDefinition};

#[test]
fn test_port_definition_valid_doc() {
    let port = PortDefinition::new(
        "TestPort",
        vec![DataType::Audio],
        tonarack::audio::graph::PortType::Optional,
        "Valid documentation",
    );
    assert_eq!(port.name, "TestPort");
    assert_eq!(port.data_types, vec![DataType::Audio]);
    assert_eq!(port.documentation, "Valid documentation");
    assert!(!port.required.is_mandatory());
    assert!(port.group.is_none());
    assert!(port.group_index.is_none());
}

#[test]
fn test_port_definition_empty_doc() {
    let port = PortDefinition::new(
        "TestPort",
        vec![DataType::Audio],
        tonarack::audio::graph::PortType::Optional,
        "",
    );
    assert_eq!(port.name, "TestPort");
    assert_eq!(port.documentation.len(), 0);
}

#[test]
fn test_port_definition_whitespace_doc() {
    let port = PortDefinition::new(
        "TestPort",
        vec![DataType::Audio],
        tonarack::audio::graph::PortType::Optional,
        "   ",
    );
    assert_eq!(port.name, "TestPort");
    assert_eq!(port.documentation, "   ");
}

#[test]
fn test_port_definition_mandatory() {
    let port = PortDefinition::new(
        "MandatoryPort",
        vec![DataType::Audio, DataType::Midi],
        tonarack::audio::graph::PortType::Mandatory,
        "A mandatory port",
    );
    assert_eq!(port.name, "MandatoryPort");
    assert_eq!(port.data_types.len(), 2);
    assert!(port.required.is_mandatory());
}

#[test]
fn test_port_definition_with_group() {
    let port = PortDefinition::new(
        "GroupPort",
        vec![DataType::Audio],
        tonarack::audio::graph::PortType::Optional,
        "Grouped",
    )
    .with_group("test_group", 3);
    assert_eq!(port.group, Some("test_group".to_string()));
    assert_eq!(port.group_index, Some(3));
}
