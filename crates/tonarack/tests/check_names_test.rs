use tonarack::{core::module::ModuleRegistry, register_default_modules};

#[test]
fn test_mismatches() {
    let mut registry = ModuleRegistry::default();
    register_default_modules(&mut registry);
    for (name, module) in &registry.modules {
        let state_name = module.default_state().module_name().to_string();
        if name != &state_name {
            println!("MISMATCH: UI Name '{name}', Engine Name '{state_name}'");
        }
    }
}
