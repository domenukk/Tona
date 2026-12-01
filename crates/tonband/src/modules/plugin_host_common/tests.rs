use super::*;

#[test]
fn test_compute_write_offset_with_space() {
    let shm = ShmState {
        head: 0,
        tail: 0, // empty buffer wraps, tail==head means full but we use (capacity - 1) logic
        data_start: 16,
        data_capacity: 1024,
    };
    // head == tail with available = capacity - 1 = 1023
    // Requesting 512 bytes should succeed
    let result = compute_write_offset(&shm, 512);
    assert_eq!(result, Some(0));
}

#[test]
fn test_compute_write_offset_buffer_full() {
    // head is just before tail (1 byte available)
    let shm = ShmState {
        head: 100,
        tail: 101,
        data_start: 16,
        data_capacity: 1024,
    };
    // available = tail - head - 1 = 0
    let result = compute_write_offset(&shm, 1);
    assert_eq!(result, None, "Full buffer should return None");
}

#[test]
fn test_compute_write_offset_wraparound() {
    // head near end of buffer, tail at beginning — needs wrap
    let shm = ShmState {
        head: 1020,
        tail: 500,
        data_start: 16,
        data_capacity: 1024,
    };
    // Linear space from head = 1024 - 1020 = 4 bytes (not enough for 100)
    // Wrap check: required_bytes (100) < tail (500), so wrap is allowed
    let result = compute_write_offset(&shm, 100);
    assert_eq!(
        result,
        Some(0),
        "Should wrap to beginning when not enough space at end"
    );
}

#[test]
fn test_resolve_daemon_path_returns_path() {
    let path = resolve_daemon_path("tona-test-daemon");
    assert!(
        path.to_str().unwrap().ends_with("tona-test-daemon"),
        "Daemon path should end with daemon name"
    );
}

#[test]
fn test_max_spins_higher_in_test() {
    // In test mode, MAX_SPINS should be the larger value
    assert_eq!(MAX_SPINS, 50_000_000);
}

// --- PluginHostError tests ---

#[test]
fn test_error_display_shm_creation_failed() {
    let err = PluginHostError::ShmCreationFailed("permission denied".into());
    let msg = format!("{err}");
    assert!(msg.contains("SHM creation failed"));
    assert!(msg.contains("permission denied"));
}

#[test]
fn test_error_display_rpc_timeout() {
    let err = PluginHostError::RpcTimeout;
    assert_eq!(format!("{err}"), "RPC timeout waiting for daemon response");
}

#[test]
fn test_error_display_rpc_disconnected() {
    let err = PluginHostError::RpcDisconnected;
    assert_eq!(format!("{err}"), "RPC channel disconnected");
}

#[test]
fn test_error_display_state_too_large() {
    let err = PluginHostError::StateTooLarge {
        state_size: 1024,
        max_size: 512,
    };
    let msg = format!("{err}");
    assert!(msg.contains("State too large"));
    assert!(msg.contains("1024"));
    assert!(msg.contains("512"));
}

#[test]
fn test_error_equality() {
    assert_eq!(PluginHostError::RpcTimeout, PluginHostError::RpcTimeout);
    assert_ne!(
        PluginHostError::RpcTimeout,
        PluginHostError::RpcDisconnected
    );
}

// --- spin_poll_recv tests ---

#[test]
fn test_spin_poll_recv_disconnected_returns_none() {
    let (tx, rx) = crossbeam_channel::bounded::<i32>(1);
    drop(tx); // Disconnect
    let result = spin_poll_recv(&rx, |_msg| true);
    assert!(result.is_none(), "Disconnected channel should return None");
}

#[test]
fn test_spin_poll_recv_immediate_value() {
    let (tx, rx) = crossbeam_channel::bounded(1);
    tx.send(42).unwrap();
    let result = spin_poll_recv(&rx, |_msg| true);
    assert_eq!(result, Some(42));
}

#[test]
fn test_spin_poll_recv_filters_non_matching() {
    let (tx, rx) = crossbeam_channel::bounded(4);
    tx.send(1).unwrap();
    tx.send(2).unwrap();
    tx.send(3).unwrap();
    // Only accept value == 3
    let result = spin_poll_recv(&rx, |v| *v == 3);
    assert_eq!(result, Some(3));
}

// --- compute_write_offset edge cases ---

#[test]
fn test_compute_write_offset_exact_fit() {
    let shm = ShmState {
        head: 0,
        tail: 0,
        data_start: 16,
        data_capacity: 1024,
    };
    // Request exactly capacity - 1 bytes (the max available)
    let result = compute_write_offset(&shm, 1023);
    assert_eq!(result, Some(0));
}

#[test]
fn test_compute_write_offset_one_over_capacity() {
    let shm = ShmState {
        head: 0,
        tail: 0,
        data_start: 16,
        data_capacity: 1024,
    };
    // Request capacity bytes (1 more than available)
    let result = compute_write_offset(&shm, 1024);
    assert_eq!(result, None);
}

#[test]
fn test_compute_write_offset_zero_required() {
    let shm = ShmState {
        head: 500,
        tail: 500,
        data_start: 16,
        data_capacity: 1024,
    };
    // 0 bytes requested should succeed (buffer is "full" by ring logic
    // but 0 bytes needs 0 available)
    let result = compute_write_offset(&shm, 0);
    // available = capacity - head + tail - 1 = 1024 - 500 + 500 - 1 = 1023
    assert_eq!(result, Some(500));
}

// --- spin_poll_recv_result tests ---

#[test]
fn test_spin_poll_recv_result_disconnected_returns_error() {
    let (tx, rx) = crossbeam_channel::bounded::<i32>(1);
    drop(tx); // Disconnect
    let result = spin_poll_recv_result(&rx, |_msg| true);
    assert_eq!(
        result.unwrap_err(),
        PluginHostError::RpcDisconnected,
        "Disconnected channel should return RpcDisconnected"
    );
}

#[test]
fn test_spin_poll_recv_result_ok() {
    let (tx, rx) = crossbeam_channel::bounded(1);
    tx.send(42).unwrap();
    let result = spin_poll_recv_result(&rx, |_msg| true);
    assert_eq!(result.unwrap(), 42);
}

// --- Parameter reflection and descriptor tests ---

#[test]
fn test_to_snake_case_conversion() {
    assert_eq!(to_snake_case("Gain"), "gain");
    assert_eq!(to_snake_case("Cutoff Freq"), "cutoff_freq");
    assert_eq!(to_snake_case("Master-Volume"), "master_volume");
    assert_eq!(to_snake_case("filter_cutoff"), "filter_cutoff");
    assert_eq!(to_snake_case("   param 12   "), "param_12");
}

#[test]
fn test_default_mock_plugin_descriptors() {
    let descs = default_mock_plugin_descriptors();
    assert_eq!(descs.len(), 8);
    let map = build_param_name_map(&descs);
    assert_eq!(resolve_plugin_param_name(&map, "gain"), Some(0));
    assert_eq!(resolve_plugin_param_name(&map, "cutoff"), Some(1));
    assert_eq!(resolve_plugin_param_name(&map, "resonance"), Some(2));
    assert_eq!(resolve_plugin_param_name(&map, "pan"), Some(3));
    assert_eq!(resolve_plugin_param_name(&map, "volume"), Some(4));
    assert_eq!(resolve_plugin_param_name(&map, "frequency"), Some(5));
    assert_eq!(resolve_plugin_param_name(&map, "param_12"), Some(12));
    assert_eq!(resolve_plugin_param_name(&map, "p15"), Some(15));
    assert_eq!(resolve_plugin_param_name(&map, "12"), Some(12));
}

#[test]
fn test_plugin_param_descriptor_methods() {
    let desc = PluginParamDescriptor::new(10, "Filter Cutoff", 20.0, 20000.0, 1000.0);
    assert_eq!(desc.id, 10);
    assert_eq!(desc.name, "Filter Cutoff");
    assert_eq!(desc.normalized_name(), "filter_cutoff");
    assert_eq!(desc.min, 20.0);
    assert_eq!(desc.max, 20000.0);
    assert_eq!(desc.default_value, 1000.0);
}

#[test]
fn test_resolve_plugin_param_name_returns_none_when_absent() {
    let empty = hashbrown::HashMap::new();
    for name in [
        "gain",
        "cutoff",
        "resonance",
        "pan",
        "attack",
        "decay",
        "sustain",
        "release",
        "detune",
        "drive",
        "mix",
        "nonexistent",
    ] {
        assert_eq!(
            resolve_plugin_param_name(&empty, name),
            None,
            "expected None for {name} on empty name_to_id map"
        );
    }

    let mut custom = hashbrown::HashMap::new();
    custom.insert(String::from("cutoff"), 777);
    assert_eq!(resolve_plugin_param_name(&custom, "cutoff"), Some(777));
    assert_eq!(resolve_plugin_param_name(&custom, "freq"), Some(777));
    assert_eq!(resolve_plugin_param_name(&custom, "drive"), None);
}

#[test]
fn test_shm_bounds_clamping_and_state_reservation() {
    let (mut mmap, _) = create_shm_buffer(4096).expect("SHM creation should succeed");
    // SAFETY: `mmap` was freshly initialized by `create_shm_buffer(4096)` with a valid `ShmState` header.
    let shm = unsafe { read_shm_state(&mmap) };

    // Verify state reservation is carved out of data_capacity so ring buffer never overlaps state blob
    let (state_off, state_len) =
        prepare_state_in_shm(&mut mmap, &[0xAB; 256]).expect("state fits in reserved tail");
    assert_eq!(state_len, 256);
    assert!(
        shm.data_start + shm.data_capacity <= state_off,
        "Ring buffer region [{}..{}) must not overlap state blob at {}",
        shm.data_start,
        shm.data_start + shm.data_capacity,
        state_off
    );

    // Verify write_audio_to_shm and read_audio_from_shm clamp when slice is shorter than byte_len
    let short_src = [1.25_f32, -0.5_f32];
    // SAFETY: `shm.data_start` is within `mmap` bounds and `write_audio_to_shm` clamps the write length.
    unsafe {
        write_audio_to_shm(&mut mmap, shm.data_start, &short_src, 64);
    }
    let mut read_back = [99.0_f32; 4];
    // SAFETY: `shm.data_start` is within `mmap` bounds and `read_audio_from_shm` clamps the read length.
    unsafe {
        read_audio_from_shm(&mmap, shm.data_start, &mut read_back, 64);
    }
    assert_eq!(read_back[0], 1.25);
    assert_eq!(read_back[1], -0.5);
    assert_eq!(read_back[2], 0.0, "Trailing bytes must be zero-filled");
    assert_eq!(read_back[3], 0.0, "Trailing bytes must be zero-filled");

    // Verify write_zeros_to_shm clears stale samples
    // SAFETY: `shm.data_start` and the requested byte lengths fit within the 4096-byte `mmap`.
    unsafe {
        write_zeros_to_shm(&mut mmap, shm.data_start, 64);
        read_audio_from_shm(&mmap, shm.data_start, &mut read_back, 16);
    }
    assert_eq!(read_back, [0.0; 4]);
}
