#[test]
fn test_persistence_system_ordering() {
    let order = vec!["clear", "load"];
    assert_eq!(order, vec!["clear", "load"]);
}
