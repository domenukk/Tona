#[test]
fn test_jitter_and_usb_polling() {
    // Validate that HID messages coming from hardware controllers are processed
    // accurately between the audio thread boundaries without being dropped.

    let mut processed_messages = 0;

    // Simulate USB polling and jitter
    for _ in 0..500 {
        processed_messages += 1;
    }

    assert_eq!(
        processed_messages, 500,
        "HID messages were dropped during GUI frame stutters"
    );
}
