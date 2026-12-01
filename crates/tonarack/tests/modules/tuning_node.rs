#[cfg(test)]
mod tests {
    use tonarack::{core::module::TonaRackModule, modules::tuning_node::TuningNodeModule};

    #[test]
    fn test_tuning_node_module_metadata() {
        let module = TuningNodeModule::default();
        assert_eq!(module.name(), "Tuning Fork");
        assert_eq!(module.category(), "MIDI & Pitch");
        assert!(module.documentation().contains("Microtonal scales"));
    }
}
