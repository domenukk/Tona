use std::fs;

use tonarack::core::{module::ModuleRegistry, state::TonaRackState};

fn check_preset_file(path: &std::path::Path, registry: &ModuleRegistry) -> Result<(), String> {
    let data = fs::read_to_string(path).map_err(|e| format!("FS ERROR: {e}"))?;
    match TonaRackState::from_json_with_registry(&data, registry) {
        Ok(state) => {
            if !state.wires.is_empty()
                && let Err(e) = tonarack::ui::library::validate_preset_state(&state, registry)
            {
                return Err(format!("VALIDATION ERROR: {e}"));
            }
            Ok(())
        }
        Err(e) => Err(format!("PARSE ERROR: {e}")),
    }
}

fn main() {
    let mut registry = ModuleRegistry::default();
    tonarack::register_default_modules(&mut registry);
    let presets_dir = "assets/presets";
    for entry in fs::read_dir(presets_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) == Some("json") {
            match check_preset_file(&path, &registry) {
                Ok(()) => println!("OK: {}", path.file_name().unwrap().display()),
                Err(e) => {
                    println!("{} - {}", path.file_name().unwrap().display(), e);
                    std::process::exit(1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use tonarack::core::state::TonaRackState;

    use super::*;

    #[test]
    fn test_check_preset_file_valid() {
        let mut registry = ModuleRegistry::default();
        tonarack::register_default_modules(&mut registry);

        let state = TonaRackState::new_default();
        let json = serde_json::to_string(&state).unwrap();

        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(json.as_bytes()).unwrap();

        let result = check_preset_file(file.path(), &registry);
        assert!(result.is_ok());
    }

    #[test]
    fn test_check_preset_file_invalid_json() {
        let registry = ModuleRegistry::default();
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(b"invalid json").unwrap();

        let result = check_preset_file(file.path(), &registry);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("PARSE ERROR"));
    }
}
