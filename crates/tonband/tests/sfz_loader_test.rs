#![cfg(feature = "std")]
#![cfg(all(feature = "symphonia", feature = "super-nodes"))]

use std::io::Write;

use tonband::sfz_loader::SfzLoader;

#[test]
#[cfg(all(feature = "symphonia", feature = "super-nodes"))]
fn test_load_sfz() {
    // Get asset path relative to crate directory using CARGO_MANIFEST_DIR
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();

    // Create a temp SFZ file
    let sfz_path = format!("{manifest_dir}/../../target/test_instrument.sfz");
    std::fs::create_dir_all(std::path::Path::new(&sfz_path).parent().unwrap()).unwrap();
    let mut file = std::fs::File::create(&sfz_path).unwrap();
    let audio_path = std::path::Path::new(&manifest_dir)
        .join("../../assets/audio/kick.wav")
        .to_str()
        .unwrap()
        .to_string();

    let sfz_content = format!("<region> sample={audio_path} key=60\n");

    file.write_all(sfz_content.as_bytes()).unwrap();
    drop(file);

    let result = SfzLoader::load(&sfz_path);
    assert!(result.is_ok(), "Failed to load SFZ: {:?}", result.err());
    let zones = result.unwrap();
    assert_eq!(zones.len(), 1);
    let zone = &zones[0];
    assert_eq!(zone.root_note, 60);
    assert_eq!(zone.note_range, (60, 60));
    assert_ne!(zone.data.len(), 0);

    // Clean up silently
    std::fs::remove_file(sfz_path).unwrap();
}

#[test]
#[cfg(all(feature = "symphonia", feature = "super-nodes"))]
fn test_load_bundled_drum_kit() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let sfz_path = std::path::Path::new(&manifest_dir)
        .join("../../assets/audio/drum_kit.sfz")
        .to_str()
        .unwrap()
        .to_string();

    let result = SfzLoader::load(&sfz_path);
    assert!(
        result.is_ok(),
        "Failed to load bundled SFZ: {:?}",
        result.err()
    );
    let zones = result.unwrap();
    assert_eq!(zones.len(), 3);

    let notes: Vec<u8> = zones.iter().map(|z| z.root_note).collect();
    assert!(notes.contains(&36));
    assert!(notes.contains(&38));
    assert!(notes.contains(&42));
}
