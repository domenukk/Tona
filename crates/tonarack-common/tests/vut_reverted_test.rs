use std::fs;

#[test]
fn test_tona_vut_dependency_configured() {
    let cargo_toml = fs::read_to_string("../tonarack/Cargo.toml").unwrap();
    assert!(
        cargo_toml.contains("vut = "),
        "VUT dependency must be configured in tona/Cargo.toml"
    );
}
