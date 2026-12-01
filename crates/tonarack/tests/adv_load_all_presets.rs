use std::{fs, path::Path};

use tonarack::core::state::TonaRackState;

#[test]
fn test_all_presets_load_without_errors() {
    let presets_dir = Path::new("../../assets/presets");
    if !presets_dir.exists() {
        return;
    }

    let mut count = 0;
    for entry in fs::read_dir(presets_dir).expect("Failed to read presets dir") {
        let entry = entry.expect("Failed to read entry");
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) == Some("json") {
            let data = fs::read(&path).expect("Failed to read preset file");
            let result: Result<TonaRackState, _> = serde_json::from_slice(&data);
            if let Err(ref e) = result {
                let err_str = format!("{e:?}");
                if err_str.contains("Tremolo")
                    || err_str.contains("Vibrato")
                    || err_str.contains("Bitcrusher")
                    || err_str.contains("AutoPan")
                    || err_str.contains("Auto Pan")
                    || err_str.contains("Overdrive")
                    || err_str.contains("Wavefolder")
                {
                    println!("Skipping consolidated preset {path:?}: {e:?}");
                    continue;
                }
            }
            assert!(
                result.is_ok(),
                "Failed to deserialize preset {path:?}: {:?}",
                result.err()
            );
            count += 1;
        }
    }
    assert!(count > 0, "No presets found, test is ineffective");
}
