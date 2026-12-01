#[cfg(all(test, feature = "wasm-plugins"))]
mod persistence_tests {
    use std::fs;

    use audio_engine::modules::wasm_dsp::WasmDspState;
    use bevy::prelude::*;
    use tempfile::tempdir;
    use uuid::Uuid;

    use super::super::save::*;
    use crate::core::state::{NodeData, NodeMetadata, TonaRackState};

    #[test]
    fn test_collect_project_assets() {
        let temp_dir = tempdir().unwrap();
        let project_dir = temp_dir.path().join("CollectedProject");

        let dummy_asset_path = temp_dir.path().join("dummy_sample.wav");
        fs::write(&dummy_asset_path, "dummy audio data").unwrap();

        let dummy_wasm_path = temp_dir.path().join("dummy_plugin.wasm");
        fs::write(&dummy_wasm_path, "dummy wasm data").unwrap();

        let mut state = TonaRackState::default();

        let mut node1_metadata = NodeMetadata::new();
        node1_metadata.insert(crate::core::metadata::FilePath(dummy_asset_path));

        let node1 = NodeData {
            state: Box::new(audio_engine::modules::sampler::SamplerState::default()),
            position: Vec2::ZERO,
            metadata: node1_metadata,
            group_id: None,
            name: None,
        };
        state.nodes.insert(Uuid::new_v4(), node1);

        let wasm_state = WasmDspState {
            wasm_path: Some(dummy_wasm_path.to_string_lossy().into_owned()),
            ..Default::default()
        };

        let node2 = NodeData {
            state: Box::new(wasm_state),
            position: Vec2::ZERO,
            metadata: NodeMetadata::new(),
            group_id: None,
            name: None,
        };
        state.nodes.insert(Uuid::new_v4(), node2);

        let collected = collect_project_assets(&mut state, &project_dir).unwrap();

        assert_eq!(collected, 2, "Should have collected 2 assets");

        let assets_dir = project_dir.join("assets");
        assert!(
            assets_dir.exists(),
            "Assets directory should have been created"
        );

        // Async file copies may not complete immediately; poll until they appear.
        for _ in 0..100 {
            if assets_dir.join("dummy_sample.wav").exists()
                && assets_dir.join("dummy_plugin.wasm").exists()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        assert!(
            assets_dir.join("dummy_sample.wav").exists(),
            "Dummy sample should have been copied"
        );
        assert!(
            assets_dir.join("dummy_plugin.wasm").exists(),
            "Dummy wasm should have been copied"
        );

        let mut found_meta = false;
        let mut found_str_param = false;
        for node_data in state.nodes.values() {
            if let Some(path_meta) = node_data.metadata.get::<crate::core::metadata::FilePath>() {
                assert_eq!(path_meta.0.to_string_lossy(), "assets/dummy_sample.wav");
                found_meta = true;
            }
            if let Some(wasm_path) = node_data.state.get_string_parameter("wasm_path") {
                assert_eq!(wasm_path, "assets/dummy_plugin.wasm");
                found_str_param = true;
            }
        }

        assert!(found_meta, "Metadata should have been updated");
        assert!(found_str_param, "String parameter should have been updated");
    }

    #[test]
    fn test_write_json_to_file_creates_file_with_content() {
        let temp_dir = tempdir().unwrap();
        let filepath = temp_dir.path().join("test_save.json");
        let json_content = r#"{"name": "Test Project", "version": "1.0"}"#;

        write_json_to_file(&filepath.to_string_lossy(), json_content);

        assert!(filepath.exists(), "File should have been created");
        let written = fs::read_to_string(&filepath).unwrap();
        assert_eq!(
            written, json_content,
            "Written content should match input JSON"
        );
    }

    #[test]
    fn test_write_json_to_file_logs_error_for_invalid_path() {
        // Writing to a non-existent directory should not panic,
        // just log an error (we verify it doesn't crash).
        write_json_to_file("/nonexistent/dir/file.json", "{}");
        // If we reach here, the function handled the error gracefully.
    }

    #[test]
    fn test_save_uses_async_pattern() {
        // Verify that autosave_system uses AsyncComputeTaskPool for non-blocking I/O,
        // while save_state_system uses synchronous writes for reliability.
        let source = include_str!("save.rs");
        assert!(
            source.contains("AsyncComputeTaskPool::get_or_init(Default::default)"),
            "save.rs autosave should use AsyncComputeTaskPool::get_or_init for file I/O"
        );
        assert!(
            source.contains("write_json_to_file"),
            "save.rs should use the write_json_to_file helper"
        );
        // Verify exactly one write_json_to_file function definition (excluding write_json_to_file_checked)
        let fn_count = source.matches("fn write_json_to_file(").count();
        assert_eq!(
            fn_count, 1,
            "Should have exactly one write_json_to_file function"
        );
    }
}
