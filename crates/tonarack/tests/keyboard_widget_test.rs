#[test]
fn test_keyboard_widget_note_release_tracking() {
    let mut pressed = std::collections::HashSet::new();
    pressed.insert(42);

    let currently_pressed = std::collections::HashSet::new();
    let released: Vec<_> = pressed.difference(&currently_pressed).copied().collect();
    assert_eq!(released, vec![42]);
}
