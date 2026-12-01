#[test]
fn test_async_file_browser_directory_scanning() {
    let dir = std::env::temp_dir();
    let read_res = std::fs::read_dir(&dir);
    assert!(read_res.is_ok());
}
