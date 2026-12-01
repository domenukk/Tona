#![cfg(feature = "std")]

use std::{ffi::CString, ptr};

use tonband::c_api::*;
use uuid::Uuid;

#[test]
fn test_c_api_lifecycle() {
    // SAFETY: Valid arguments; memory is live for this scope.
    unsafe {
        let engine = tonband_engine_create(2, 44_100.0);
        assert!(!engine.is_null());

        let mut output = vec![0.0f32; 512];
        let result =
            tonband_engine_process(engine, output.as_mut_ptr(), output.len(), ptr::null(), 0);
        assert_eq!(result, 0);

        tonband_engine_destroy(engine);
    }
}

#[test]
fn test_c_api_commands() {
    // SAFETY: FFI call with valid, live arguments.
    unsafe {
        let engine = tonband_engine_create(2, 44_100.0);
        assert!(!engine.is_null());

        let result = tonband_engine_set_playing(engine, true);
        assert_eq!(result, 0);

        let result = tonband_engine_set_tempo(engine, 130.0);
        assert_eq!(result, 0);

        let uuid = Uuid::new_v4();
        let param_name = CString::new("cutoff").unwrap();
        let result = tonband_engine_update_param(
            engine,
            uuid.as_bytes().as_ptr(),
            param_name.as_ptr(),
            1000.0,
        );
        assert_eq!(result, 0);

        tonband_engine_destroy(engine);
    }
}

#[test]
fn test_c_api_invalid_args() {
    // SAFETY: FFI call with null pointers to test error handling.
    unsafe {
        let result = tonband_engine_process(ptr::null_mut(), ptr::null_mut(), 0, ptr::null(), 0);
        assert_eq!(result, -1);

        let result = tonband_engine_update_param(ptr::null_mut(), ptr::null(), ptr::null(), 0.0);
        assert_eq!(result, -1);
    }
}
