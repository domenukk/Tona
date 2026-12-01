use std::path::Path;

#[test]
fn test_slider_is_deleted() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(
        !manifest_dir.join("src/ui/widgets/slider.rs").exists(),
        "slider.rs must be completely deleted!"
    );
}

#[test]
fn test_vut_is_used() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cargo_toml = std::fs::read_to_string(manifest_dir.join("Cargo.toml")).unwrap();
    assert!(
        cargo_toml.contains("vut = "),
        "VUT must be used in tona/Cargo.toml as per the deployment plan."
    );
}
