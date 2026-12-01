use bevy::input::{
    ButtonState,
    keyboard::{Key, KeyboardInput},
};

use super::*;
use crate::testing::VutTestHarness;

fn tap_key(app: &mut App, key_code: KeyCode, logical_key: Key) {
    assert!(
        app.world_mut()
            .write_message(KeyboardInput {
                key_code,
                logical_key: logical_key.clone(),
                state: ButtonState::Pressed,
                text: None,
                repeat: false,
                window: Entity::PLACEHOLDER,
            })
            .is_some()
    );
    app.update();
    assert!(
        app.world_mut()
            .write_message(KeyboardInput {
                key_code,
                logical_key,
                state: ButtonState::Released,
                text: None,
                repeat: false,
                window: Entity::PLACEHOLDER,
            })
            .is_some()
    );
    app.update();
}

#[test]
fn radial_menu_supports_multi_page_hysteresis_mobile_fit_and_confirm_signal() {
    let geom_mobile = RadialGeometry::for_viewport(390.0, 844.0);
    assert!(
        geom_mobile.outer_span_px() <= 358.0,
        "mobile portrait span must stay strictly inside 390px: {}",
        geom_mobile.outer_span_px()
    );

    let mut h = VutTestHarness::new_full();
    let sig = h.create_signal(String::new());
    let menu = h.spawn(
        RadialMenu::new(vec![
            RadialPage::new(
                "WEAPONS",
                vec![
                    RadialItem::new("pistol", "SIDEARM")
                        .meta("15 / 120")
                        .detail("360 RPM · SIDEARM"),
                    RadialItem::new("smg", "BAYSIDE SMG")
                        .meta("32 / 224")
                        .detail("690 RPM · DRIVE-BY"),
                    RadialItem::new("carbine", "MARINA CARBINE")
                        .meta("00 / 180")
                        .alert(true),
                    RadialItem::new("locked", "LOCKED").disabled(true),
                ],
            ),
            RadialPage::new(
                "ITEMS",
                vec![
                    RadialItem::new("binos", "2.4X BINOS").meta("RECON"),
                    RadialItem::new("medkit", "MEDKIT").meta("2"),
                ],
            ),
        ])
        .start_open(true)
        .bind(sig),
    );
    h.tick(2);

    // Deadzone preserves None; 3 o'clock (+X) selects slot 1 ("smg"); tiny boundary drift holds via hysteresis.
    {
        let mut st = h.app.world_mut().get_mut::<RadialMenuState>(menu).unwrap();
        assert_eq!(st.requested_time_scale(), 0.20);
        assert_eq!(st.update_vector(Vec2::new(0.02, 0.02)), None);
        assert_eq!(st.update_vector(Vec2::new(0.85, 0.0)), Some(1));
        // Slightly inside slot 0 near the 45-deg boundary between slot 0 and slot 1 -> holds slot 1 via hysteresis!
        let clockwise_rad = core::f32::consts::FRAC_PI_4 - 0.03;
        let near_boundary = Vec2::new(clockwise_rad.sin(), clockwise_rad.cos());
        assert_eq!(st.update_vector(near_boundary), Some(1));
    }

    // Press E to flip to page 1 ("ITEMS"), then Digit1 to confirm "binos" and auto-close.
    tap_key(&mut h.app, KeyCode::KeyE, Key::Character("e".into()));
    assert_eq!(h.get::<RadialMenuState>(menu).active_page, 1);

    tap_key(&mut h.app, KeyCode::Digit1, Key::Character("1".into()));

    let closed = h.get::<RadialMenuState>(menu);
    assert!(!closed.open);
    assert_eq!(closed.requested_time_scale(), 1.0);
    assert_eq!(h.signal_value::<String>(sig).as_deref(), Some("binos"));
}
