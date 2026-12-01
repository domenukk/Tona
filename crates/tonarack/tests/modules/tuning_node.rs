#[cfg(test)]
mod tests {
    use tonarack::{core::module::TonaRackModule, modules::tuning_node::TuningNodeModule};

    #[test]
    fn test_tuning_node_module_metadata() {
        let module = TuningNodeModule::default();
        assert_eq!(module.name(), "Tuning Fork");
        assert_eq!(module.category(), "MIDI & Pitch");
        let doc = module.documentation();
        assert!(
            doc.contains("microtonal tuning") && doc.contains("Scala (.scl)"),
            "Expected Tuning Fork documentation to describe microtonal tuning and Scala (.scl) files, got: {doc}"
        );
    }
}
