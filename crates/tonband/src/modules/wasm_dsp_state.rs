use alloc::string::{String, ToString};

use serde::{Deserialize, Serialize};

use crate::graph::DataValue;

/// Persistent state for the WASM DSP module.
///
/// Always compiled so presets referencing `WasmDsp` can deserialize even
/// when the `wasmtime` runtime feature is disabled.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WasmDspState {
    /// Path to the `.wasm` module file.
    pub wasm_path: Option<String>,
    /// User-adjustable parameters exposed to the WASM module.
    pub params: [f32; 4],
}

impl Default for WasmDspState {
    fn default() -> Self {
        Self {
            wasm_path: None,
            params: [0.0; 4],
        }
    }
}

crate::impl_node_state!(WasmDspState, "WasmDsp", {
    fn parameter_index(&self, name: &str) -> Option<u32> {
        match name {
            "param_0" => Some(0),
            "param_1" => Some(1),
            "param_2" => Some(2),
            "param_3" => Some(3),
            _ => None,
        }
    }
    fn set_parameter_fast(&mut self, idx: u32, value: f32) {
        if let Some(slot) = self.params.get_mut(idx as usize) {
            *slot = value;
        }
    }
    fn get_parameter_fast(&self, idx: u32) -> Option<f32> {
        self.params.get(idx as usize).copied()
    }
    fn set_string_parameter(&mut self, name: &str, value: &str) {
        if name == "wasm_path" {
            self.wasm_path = Some(value.into());
        }
    }
    fn get_string_parameter(&self, name: &str) -> Option<String> {
        if name == "wasm_path" {
            self.wasm_path.clone()
        } else {
            None
        }
    }
    fn get_external_assets(&self) -> alloc::vec::Vec<alloc::string::String> {
        let mut assets = alloc::vec::Vec::new();
        if let Some(path) = &self.wasm_path
            && !path.is_empty()
        {
            assets.push(path.clone());
        }
        assets
    }
    fn set_external_asset(&mut self, old_path: &str, new_path: &str) {
        if let Some(path) = &mut self.wasm_path
            && path == old_path
        {
            *path = new_path.to_string();
        }
    }
    fn set_parameter(&mut self, name: &str, value: DataValue) {
        if let Some(v) = value.as_control() {
            match name {
                "param_0" => self.params[0] = v,
                "param_1" => self.params[1] = v,
                "param_2" => self.params[2] = v,
                "param_3" => self.params[3] = v,
                _ => {}
            }
        }
    }
    fn get_parameter(&self, name: &str) -> Option<DataValue> {
        match name {
            "param_0" => Some(DataValue::Control(self.params[0])),
            "param_1" => Some(DataValue::Control(self.params[1])),
            "param_2" => Some(DataValue::Control(self.params[2])),
            "param_3" => Some(DataValue::Control(self.params[3])),
            _ => None,
        }
    }
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{data_model::NodeState, graph::DataValue};

    #[test]
    fn test_default_state_has_no_path_and_zero_params() {
        let state = WasmDspState::default();
        assert_eq!(state.wasm_path, None);
        assert_eq!(state.params, [0.0; 4]);
        assert!(
            state.get_external_assets().is_empty(),
            "a default state references no external assets"
        );
    }

    #[test]
    fn test_string_parameter_round_trip() {
        let mut state = WasmDspState::default();

        // Unknown keys are ignored on set and return None on get.
        state.set_string_parameter("unknown", "ignored");
        assert_eq!(state.get_string_parameter("unknown"), None);
        assert_eq!(state.wasm_path, None);

        // The known "wasm_path" key round-trips.
        state.set_string_parameter("wasm_path", "dsp.wasm");
        assert_eq!(
            state.get_string_parameter("wasm_path"),
            Some("dsp.wasm".into())
        );
    }

    #[test]
    fn test_external_assets_listing() {
        // Empty path must not be reported as an asset.
        let state = WasmDspState {
            wasm_path: Some(String::new()),
            ..Default::default()
        };
        assert_eq!(state.get_external_assets().len(), 0);

        // A non-empty path is reported.
        let state = WasmDspState {
            wasm_path: Some("mod.wasm".to_string()),
            ..Default::default()
        };
        assert_eq!(state.get_external_assets(), alloc::vec!["mod.wasm"]);
    }

    #[test]
    fn test_set_external_asset_only_rewrites_matching_path() {
        let mut state = WasmDspState::default();

        // No-op when there is no current path.
        state.set_external_asset("old.wasm", "new.wasm");
        assert_eq!(state.wasm_path, None);

        state.wasm_path = Some("old.wasm".to_string());

        // Non-matching old path leaves the value unchanged.
        state.set_external_asset("other.wasm", "new.wasm");
        assert_eq!(state.wasm_path, Some("old.wasm".to_string()));

        // Matching old path is rewritten.
        state.set_external_asset("old.wasm", "new.wasm");
        assert_eq!(state.wasm_path, Some("new.wasm".to_string()));
    }

    #[test]
    fn test_control_parameter_get_set() {
        let mut state = WasmDspState::default();

        state.set_parameter("param_2", DataValue::Control(0.75));
        assert_eq!(state.params[2], 0.75);
        assert_eq!(
            state.get_parameter("param_2").and_then(|v| v.as_control()),
            Some(0.75)
        );

        // Unknown parameter names are ignored on set and return None on get.
        state.set_parameter("param_9", DataValue::Control(1.0));
        assert_eq!(state.params, [0.0, 0.0, 0.75, 0.0]);
        assert!(state.get_parameter("param_9").is_none());

        // A non-control DataValue does not modify any parameter.
        state.set_parameter("param_0", DataValue::None);
        assert_eq!(state.params[0], 0.0);
    }
}
