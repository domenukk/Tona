use tonarack_common::GameState;

#[test]
fn test_game_state_default() {
    let state = GameState::default();
    assert_eq!(state, GameState::Menu);
}

#[test]
fn test_game_state_copy() {
    let state = GameState::Playing;
    let copied = state;
    assert_eq!(state, copied);
}

#[test]
fn test_game_state_debug() {
    let state = GameState::Menu;
    assert_eq!(format!("{state:?}"), "Menu");
}
