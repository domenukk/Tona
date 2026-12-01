use tonband::status::{ClipLauncherStatusData, StatusUpdate};

#[test]
fn print_sizes() {
    let status_update_size = std::mem::size_of::<StatusUpdate>();
    let clip_launcher_data_size = std::mem::size_of::<ClipLauncherStatusData>();

    println!("StatusUpdate size: {status_update_size}");
    println!("ClipLauncherStatusData size: {clip_launcher_data_size}");

    // Ensure sizes don't unexpectedly blow up
    assert!(
        status_update_size <= 256,
        "StatusUpdate size is too large: {status_update_size}"
    );
    assert!(
        clip_launcher_data_size <= 256,
        "ClipLauncherStatusData size is too large: {clip_launcher_data_size}"
    );
}
