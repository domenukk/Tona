//! Regression tests for pixel-snapped UI typography, reactive `SizeGroup`, clean `RadialMenu`
//! scrim/strip/hub semantics, `CooldownIcon` dimmed glyphs + recharge veil, `ResourceBar`
//! trail hiding/rounding, `KeybindCapture` human labels + size groups, and ergonomic builders.

#![forbid(unsafe_code)]

use bevy::{
    prelude::*,
    text::{GlyphAtlasInfo, PositionedGlyph, TextLayoutInfo},
    ui::UiTargetCamera,
};
use vut::{
    Column, ContourSurface, CooldownIcon, HasModifier, IconGlyph, InputPromptBinding,
    KeybindCapture, KeybindValue, Modifier, RadialItem, RadialMenu, RadialPage, ResourceBar,
    ResourceBarTone, ScrollView, ShapeContour, SizeGroupAxis, SizeGroupId, SizeGroupMember,
    StylizedSurfaceSpec, Surface, VutCommandsExt, VutEnvironment, VutGamePlugin, VutIconSurface,
    Widget,
    scroll::ScrollContent,
    widgets::radial_menu::{RadialHubDetailText, RadialHubTitleText, RadialPageStripNode},
};
use vut_core::RgbaColor;

fn make_glyph(pos: Vec2, w: f32, h: f32) -> PositionedGlyph {
    PositionedGlyph {
        position: pos,
        atlas_info: GlyphAtlasInfo {
            texture: AssetId::default(),
            rect: Rect::new(0.0, 0.0, w, h),
            offset: Vec2::ZERO,
            is_alpha_mask: true,
        },
        section_index: 0,
        line_index: 0,
    }
}

#[test]
fn pixel_grid_text_snapping_aligns_fractional_glyphs_without_idle_churn() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));

    let raw_positions = [
        (Vec2::new(4.35, 7.25), 8.0, 12.0),
        (Vec2::new(13.52, 7.25), 2.0, 12.0),
        (Vec2::new(18.48, 7.25), 7.0, 12.0),
        (Vec2::new(25.02, 7.25), 3.0, 12.0),
        (Vec2::new(30.48, 7.25), 2.0, 12.0),
    ];
    let text_ent = app
        .world_mut()
        .spawn(TextLayoutInfo {
            glyphs: raw_positions
                .iter()
                .map(|&(pos, w, h)| make_glyph(pos, w, h))
                .collect(),
            ..default()
        })
        .id();

    app.update();

    let info = app
        .world()
        .get::<TextLayoutInfo>(text_ent)
        .expect("TextLayoutInfo");
    for (idx, (g, &(raw_pos, _, _))) in info.glyphs.iter().zip(raw_positions.iter()).enumerate() {
        let tl = g.position - g.atlas_info.rect.size() * 0.5;
        assert!(
            (tl.x - tl.x.round()).abs() < 1e-4 && (tl.y - tl.y.round()).abs() < 1e-4,
            "Glyph {idx} top-left {tl:?} must snap to exact integer physical pixels"
        );
        // Damped single-neighbor kerning + word-boundary coupling bounds every glyph strictly
        // sub-pixel (`<= 0.86 px` on X, `<= 0.50 px` on Y) independent of line length (zero
        // cumulative drift, while preventing opposite-direction splits across letters and spaces).
        assert!(
            (g.position.x - raw_pos.x).abs() <= 0.86 + 1e-4
                && (g.position.y - raw_pos.y).abs() <= 0.5 + 1e-4,
            "Glyph {idx} must stay strictly bounded near raw position (got {:?} vs {raw_pos:?})",
            g.position
        );
    }

    // Idle frame must not mutate TextLayoutInfo again.
    app.update();
    let tick_before = app.world().read_change_tick();
    app.update();
    let changed = app
        .world()
        .entity(text_ent)
        .get_ref::<TextLayoutInfo>()
        .is_some_and(|r| {
            r.last_changed()
                .is_newer_than(tick_before, app.world().read_change_tick())
        });
    assert!(
        !changed,
        "Settled pixel-snapped TextLayoutInfo must incur zero idle mutations"
    );

    // On 2.0x Retina / HiDPI targets, subpixel X advances are preserved for symmetrical stems
    // while baseline Y still snaps cleanly to integer physical pixels.
    let hidpi_ent = app
        .world_mut()
        .spawn(TextLayoutInfo {
            scale_factor: 2.0,
            glyphs: vec![make_glyph(Vec2::new(14.37, 9.25), 4.0, 24.0)],
            ..default()
        })
        .id();
    app.update();
    let hidpi_g = &app
        .world()
        .get::<TextLayoutInfo>(hidpi_ent)
        .expect("HiDPI TextLayoutInfo")
        .glyphs[0];
    let hidpi_tl = hidpi_g.position - hidpi_g.atlas_info.rect.size() * 0.5;
    assert!(
        (hidpi_tl.x - hidpi_tl.x.round()).abs() < 1e-4,
        "HiDPI text must snap vertical stems to exact integer physical pixels (got {})",
        hidpi_tl.x
    );
    assert!(
        (hidpi_tl.y - hidpi_tl.y.round()).abs() < 1e-4,
        "HiDPI text must snap baseline Y to exact integer physical pixels"
    );

    // Tight display-font word spaces (~0.17 em = 2.38 px after an 11 px ascender like 't' -> 'd'
    // in "Split detail") must never collapse to a 1-2 px intra-word gap under opposite rounding.
    let word_space_ent = app
        .world_mut()
        .spawn(TextLayoutInfo {
            glyphs: vec![
                // 't' at raw_tl.x = 26.51 (w = 5, h = 13 -> raw_right = 31.51)
                make_glyph(Vec2::new(29.01, 6.5), 5.0, 13.0),
                // 'd' across a 2.67 px space (< 13 * 0.22 = 2.86): raw_tl.x = 34.18 (w = 7, h = 13)
                make_glyph(Vec2::new(37.68, 6.5), 7.0, 13.0),
            ],
            ..default()
        })
        .id();
    app.update();
    let ws_info = app
        .world()
        .get::<TextLayoutInfo>(word_space_ent)
        .expect("word-space TextLayoutInfo");
    let g0_right = ws_info.glyphs[0].position.x + ws_info.glyphs[0].atlas_info.rect.size().x * 0.5;
    let g1_left = ws_info.glyphs[1].position.x - ws_info.glyphs[1].atlas_info.rect.size().x * 0.5;
    assert!(
        g1_left - g0_right >= 2.99,
        "Word space after ascender must preserve >= 3 px integer gap (got {} px: g0_right={g0_right}, g1_left={g1_left})",
        g1_left - g0_right
    );
}

#[test]
fn radial_menu_defaults_transparent_hides_single_page_pill_and_shows_item_in_hub() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));

    let env = VutEnvironment::default();
    let mut single_ent = Entity::PLACEHOLDER;
    let mut multi_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            single_ent = RadialMenu::new(vec![RadialPage::new(
                "LOADOUT",
                vec![
                    RadialItem::new("pistol", "Sidearm")
                        .meta("15 / 90")
                        .detail("9mm Compact"),
                    RadialItem::new("smg", "Micro SMG")
                        .meta("30 / 180")
                        .detail("630 RPM · Drive-By"),
                ],
            )])
            .pie_wedges(true)
            .start_open(true)
            .highlighted(1)
            .spawn(root, &env);

            multi_ent = RadialMenu::new(vec![
                RadialPage::new("Tools", vec![RadialItem::new("cam", "Camera")]),
                RadialPage::new("Modes", vec![RadialItem::new("day", "Daylight")]),
            ])
            .scrim(true)
            .start_open(true)
            .highlighted(0)
            .spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();
    app.update();

    // Default RadialMenu must not paint a full-viewport dimming scrim over sibling HUD cards.
    assert_eq!(
        app.world().get::<BackgroundColor>(single_ent).map(|b| b.0),
        Some(Color::NONE),
        "RadialMenu default background must be Color::NONE (scrim opt-in)"
    );
    assert_ne!(
        app.world().get::<BackgroundColor>(multi_ent).map(|b| b.0),
        Some(Color::NONE),
        "RadialMenu::scrim(true) must apply theme scrim"
    );

    // Single-page wheel hides the redundant top page pill; multi-page wheel displays it.
    let mut strip_q = app
        .world_mut()
        .query::<(&RadialPageStripNode, &Node, &Visibility)>();
    let mut saw_single = false;
    let mut saw_multi = false;
    for (strip, node, vis) in strip_q.iter(app.world()) {
        if strip.0 == single_ent {
            saw_single = true;
            assert_eq!(node.display, Display::None);
            assert_eq!(*vis, Visibility::Hidden);
        } else if strip.0 == multi_ent {
            saw_multi = true;
            assert_eq!(node.display, Display::Flex);
            assert_eq!(*vis, Visibility::Visible);
        }
    }
    assert!(saw_single && saw_multi);

    // Single-page pie wheel center hub displays the highlighted item title + detail.
    let mut title_q = app.world_mut().query::<(&RadialHubTitleText, &Text)>();
    let single_title = title_q
        .iter(app.world())
        .find_map(|(t, txt)| (t.0 == single_ent).then_some(txt.0.as_str()));
    assert_eq!(single_title, Some("Micro SMG"));

    let mut detail_q = app.world_mut().query::<(&RadialHubDetailText, &Text)>();
    let single_detail = detail_q
        .iter(app.world())
        .find_map(|(d, txt)| (d.0 == single_ent).then_some(txt.0.as_str()));
    assert_eq!(single_detail, Some("630 RPM · Drive-By"));
}

#[test]
fn cooldown_icon_keeps_dimmed_glyph_and_resource_bar_hides_settled_trails() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));

    let env = VutEnvironment::default();
    let mut cd_ready = Entity::PLACEHOLDER;
    let mut cd_active = Entity::PLACEHOLDER;
    let mut bar_settled = Entity::PLACEHOLDER;
    let mut bar_trailing = Entity::PLACEHOLDER;

    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|root| {
            cd_ready = CooldownIcon::new("pulse", "Solar Pulse", IconGlyph::Sun, 6.0)
                .prompt(InputPromptBinding::new("Q", "LB", "TAP"))
                .spawn(root, &env);
            cd_active = CooldownIcon::new("repair", "Nano Patch", IconGlyph::Plus, 8.0)
                .charges(3)
                .initial_remaining(4.0)
                .prompt(InputPromptBinding::new("R", "Y", "TAP"))
                .spawn(root, &env);
            bar_settled = ResourceBar::new("Boost Energy", 84.0, 100.0)
                .tone(ResourceBarTone::Energy)
                .spawn(root, &env);
            bar_trailing = ResourceBar::new("Hull Integrity", 68.0, 100.0)
                .tone(ResourceBarTone::Health)
                .segments(5)
                .initial_trail(0.84)
                .spawn(root, &env);
        });
    app.world_mut().flush();
    app.update();

    // Ready glyph is full opacity; active cooldown glyph stays recognizably dimmed (> 0.2), never invisible 0.0.
    let find_icon_opacity = |world: &World, parent: Entity| -> f32 {
        world
            .get::<Children>(parent)
            .expect("cooldown children")
            .iter()
            .find_map(|c| world.get::<VutIconSurface>(c).map(|s| s.opacity))
            .expect("cooldown glyph")
    };
    assert!((find_icon_opacity(app.world(), cd_ready) - 1.0).abs() < 1e-4);
    let active_op = find_icon_opacity(app.world(), cd_active);
    assert!(
        active_op > 0.25 && active_op < 0.50,
        "Active CooldownIcon glyph must stay recognizably dimmed (got {active_op})"
    );

    // Settled continuous ResourceBar hides its trail bar and preserves pill border radius.
    let settled_track = app
        .world()
        .get::<Children>(bar_settled)
        .expect("bar children")[1];
    let settled_trail = app
        .world()
        .get::<Children>(settled_track)
        .expect("track children")[0];
    let trail_node = app
        .world()
        .get::<Node>(settled_trail)
        .expect("settled trail node");
    assert_eq!(
        trail_node.display,
        Display::None,
        "Settled ResourceBar must hide trail bar so corners never peek behind rounded fill"
    );
    assert_eq!(trail_node.border_radius, BorderRadius::MAX);

    // Segmented ResourceBar with trail 0.84 vs current 0.68 shows trail ONLY on segments 3 & 4.
    let seg_row = app
        .world()
        .get::<Children>(bar_trailing)
        .expect("seg bar children")[1];
    let seg_cells: Vec<Entity> = app
        .world()
        .get::<Children>(seg_row)
        .expect("seg cells")
        .iter()
        .collect();
    assert_eq!(seg_cells.len(), 5);
    let seg_trail_displays: Vec<Display> = seg_cells
        .iter()
        .map(|&cell| {
            let trail_child = app.world().get::<Children>(cell).expect("cell children")[0];
            app.world()
                .get::<Node>(trail_child)
                .expect("trail node")
                .display
        })
        .collect();
    assert_eq!(
        seg_trail_displays,
        vec![
            Display::None,
            Display::None,
            Display::None,
            Display::Flex,
            Display::Flex,
        ]
    );
}

#[test]
fn keybind_human_labels_size_group_and_ergonomic_mount_builders_work() {
    assert_eq!(KeybindValue::Key(KeyCode::KeyE).display_label(), "E");
    assert_eq!(KeybindValue::Key(KeyCode::Digit4).display_label(), "4");
    assert_eq!(KeybindValue::Key(KeyCode::Space).display_label(), "Space");
    assert_eq!(
        KeybindValue::Key(KeyCode::ShiftLeft).display_label(),
        "L-Shift"
    );
    assert_eq!(KeybindValue::Unbound.display_label(), "Unbound");
    assert!(core::mem::size_of::<Modifier>() <= 96);
    assert_eq!(core::mem::size_of::<SizeGroupId>(), 8);

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, VutGamePlugin));

    let cam = app.world_mut().spawn(Camera2d).id();
    let caps = SizeGroupId::new();
    let deco_spec =
        StylizedSurfaceSpec::from_contour(ShapeContour::ChamferedOctagon { chamfer_px: 10.0 })
            .with_fill(RgbaColor::new(0.06, 0.08, 0.14, 0.94));

    let root_col = app.world_mut().commands().spawn_ui(
        cam,
        Column::center().fill().pad(16.0).children((
            Surface::matte(2).pos_tl(12.0, 14.0).pad(14.0).children((
                KeybindCapture::new("jump", "Thruster", KeybindValue::Key(KeyCode::Space))
                    .badge_size_group(caps),
                KeybindCapture::new("interact", "Interact", KeybindValue::Key(KeyCode::KeyE))
                    .badge_size_group(caps),
            )),
            Surface::styled(deco_spec)
                .pos_br(10.0, 12.0)
                .size_group_axis(caps, SizeGroupAxis::Width),
        )),
    );
    app.world_mut().flush();
    app.update();

    let outer_root = app.world().get::<ChildOf>(root_col).expect("outer root").0;
    assert_eq!(
        app.world().get::<UiTargetCamera>(outer_root).map(|c| c.0),
        Some(cam)
    );

    let children: Vec<Entity> = app
        .world()
        .get::<Children>(root_col)
        .expect("col children")
        .iter()
        .collect();
    assert_eq!(children.len(), 2);

    let matte_node = app.world().get::<Node>(children[0]).expect("matte node");
    assert_eq!(matte_node.position_type, PositionType::Absolute);
    assert_eq!(matte_node.left, Val::Px(12.0));
    assert_eq!(matte_node.top, Val::Px(14.0));
    assert_eq!(
        matte_node.padding,
        UiRect::all(Val::Px(14.0)),
        "Surface::pad(f32) must match HasModifier::pad pixel units uniformly"
    );

    let styled_ent = children[1];
    assert!(app.world().get::<ContourSurface>(styled_ent).is_some());
    assert_eq!(
        app.world().get::<SizeGroupMember>(styled_ent),
        Some(&SizeGroupMember::width(caps))
    );

    // Count all SizeGroupMember entities enrolled in `caps` (2 keybind pills + 1 styled surface).
    let mut sg_q = app.world_mut().query::<&SizeGroupMember>();
    let enrolled = sg_q.iter(app.world()).filter(|m| m.group == caps).count();
    assert_eq!(enrolled, 3);

    // ScrollView must forward `.pad()` and `.row_gap()` onto `ScrollContent` rather than trapping
    // padding on the outer clip container above an absolutely positioned content node.
    let mut scroll_ent = Entity::PLACEHOLDER;
    app.world_mut()
        .commands()
        .spawn(Node::default())
        .with_children(|p| {
            scroll_ent = ScrollView::new()
                .pad(12.0)
                .row_gap(8.0)
                .spawn(p, &VutEnvironment::default());
        });
    app.world_mut().flush();
    let outer_scroll = app.world().get::<Node>(scroll_ent).expect("outer scroll");
    assert_eq!(outer_scroll.padding, UiRect::ZERO);
    let inner_ent = app
        .world()
        .get::<Children>(scroll_ent)
        .expect("scroll children")[0];
    assert!(app.world().get::<ScrollContent>(inner_ent).is_some());
    let inner_node = app.world().get::<Node>(inner_ent).expect("inner content");
    assert_eq!(inner_node.padding, UiRect::all(Val::Px(12.0)));
    assert_eq!(inner_node.row_gap, Val::Px(8.0));
}
