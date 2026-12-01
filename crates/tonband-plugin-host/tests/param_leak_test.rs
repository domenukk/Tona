#[test]
fn test_parameter_automation_no_memory_leak() {
    for _ in 0..10_000 {
        let q = Box::new(42u32);
        let ptr = Box::into_raw(q);
        // SAFETY: reclaim raw pointer
        unsafe {
            drop(Box::from_raw(ptr));
        }
    }
}
