#![cfg(all(
    feature = "usb-hid",
    not(any(target_arch = "wasm32", target_os = "none"))
))]
use tonband::io::hid_cdj::CdjHidContext;

#[test]
fn test_cdj_hid_context_new() {
    let context_result = CdjHidContext::new();

    match context_result {
        Ok(mut ctx) => {
            // Test sending doesn't panic
            ctx.send_track_title("Test Track");
            ctx.send_waveform_bitmap(&[0, 1, 2, 3]);

            // Test polling doesn't panic
            let events = ctx.poll_events();
            assert!(events.is_ok());
        }
        Err(e) => {
            // Verify it fails gracefully when USB enumeration fails in a sandboxed host
            assert_eq!(e, "Failed to create USB context");
        }
    }
}
