use tonarack::{core::module::TonaRackModule, modules::hardware_ping::HardwarePingModule};

#[test]
fn test_hardware_ping_module_basics() {
    let module = HardwarePingModule;
    assert_eq!(module.name(), "Hardware Ping");
    module.default_state();
    module.spawn_audio_node();
}
