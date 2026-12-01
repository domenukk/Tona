//! End-to-end verification of 4-lane SIMD springs, GPU vector compositing, GPU shimmer,
//! declarative `MotionPreset`/`KeyframeClip`/`WidgetMotionExt` APIs, non-ghosting route
//! transitions (`FadeThrough`, `SharedAxisX`/`Y`, `transition_for`, `tab_transition`, C1 reversal,
//! 2D `HeroTag`), and zero-relayout GPU `SlidingIndicator`s across navigation chrome.

use std::time::Instant;

use bevy::{prelude::*, ui::ComputedNode};
use vut::{
    Accordion, AnimatedVector, AnimatedVectorView, BodyText, Column, EaseCurve, FocusActivate,
    HasModifier, InkRole, KeyframeClip, KeyframePlayer, MotionClockOverride, MotionPolicy,
    MotionPose, MotionPreset, MotionSettings, NavItem, NavigationBar, NavigationPopGuard,
    NavigationRail, Navigator, NavigatorCommandsExt, NavigatorHost, NavigatorState,
    OpacityEnvelope, PageTransitionSpec, Presence, RouteContext, Screen, SegmentedControl,
    SegmentedControlState, ShimmerSurface, SignalCommandsExt, SignalWorldExt, SimdVec4, Skeleton,
    SlidingIndicator, SplitLayoutMode, SplitNavigator, SpringColor, SpringSpec, SpringTransform,
    SpringVec4, SubtreeOpacity, Surface, Tabs, TextDirectionRes, ToggleSwitch, WidgetMotionExt,
    WidgetScreenExt, step_spring_vec4_batch, testing::VutTestHarness, vector_animations,
    widgets::toggle_switch::ToggleSwitchThumb,
};
use vut_core::{PresencePhase, TextDirection};

#[derive(Debug, Clone, PartialEq, Eq)]
enum FlowRoute {
    Home,
    Album(u32),
    FilterModal,
    Search,
    Settings,
}

fn build_flow_screen(route: &FlowRoute, _ctx: RouteContext) -> Screen {
    match *route {
        FlowRoute::Home => Column::new()
            .fill()
            .children((
                Surface::new().w(60.0).h(60.0).hero("cover"),
                BodyText::new("Home"),
            ))
            .into_screen(),
        FlowRoute::Album(_) => Column::new()
            .fill()
            .children((
                Surface::new().w(240.0).h(120.0).hero("cover"),
                BodyText::new("Album"),
            ))
            .into_screen(),
        FlowRoute::FilterModal => Column::new()
            .fill()
            .children((BodyText::new("Filter"),))
            .into_screen(),
        FlowRoute::Search => Column::new()
            .fill()
            .children((BodyText::new("Search"),))
            .into_screen(),
        FlowRoute::Settings => Column::new()
            .fill()
            .children((BodyText::new("Settings"),))
            .into_screen(),
    }
}

#[test]
fn simd_spring_batch_and_parallel_ecs_springs_are_fast_accurate_and_settle_cleanly() {
    // 1. 4-lane hardware SIMD batch throughput: 1,024 SpringVec4 (= 4,096 coupled spring axes).
    let mut batch: Vec<SpringVec4> = (0_u16..1024)
        .map(|i| {
            let f = f32::from(i);
            let mut s = SpringVec4::settled(SimdVec4::new(0.0, 0.0, 1.0, 1.0));
            s.retarget(SimdVec4::new(f * 0.25, -f * 0.1, 1.15, 0.92));
            s
        })
        .collect();
    let prop = SpringSpec::SNAPPY
        .propagator(1.0 / 60.0, MotionPolicy::Full)
        .expect("propagator");

    let t0 = Instant::now();
    let mut active = batch.len();
    for _ in 0..60 {
        active = step_spring_vec4_batch(&mut batch, prop);
    }
    let elapsed_us = t0.elapsed().as_micros();
    assert_eq!(active, 0, "all 4,096 SIMD spring lanes must settle cleanly");
    assert!(
        (batch[400].value.x - 100.0).abs() < 1e-4 && batch[400].velocity == SimdVec4::ZERO,
        "settled SIMD value must snap exact with zero residual velocity"
    );
    println!("[SIMD BENCH] 1024x SpringVec4 (4096 lanes) x 60 frames = {elapsed_us} us");

    // 2. Declarative reactive signal bindings (`bind_presence_id`, `animate_when_id`, `bind_spring_bg_id`)
    //    and `KeyframeClip` + `EnterMotion` stagger + RTL mirroring.
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .world_mut()
        .insert_resource(MotionClockOverride {
            fixed_dt_secs: Some(1.0 / 60.0),
        });
    harness
        .app
        .world_mut()
        .insert_resource(TextDirectionRes(TextDirection::Rtl));

    let open_sig = harness.app.world_mut().spawn_signal(false);
    let active_sig = harness.app.world_mut().spawn_signal(false);
    let bg_sig = harness
        .app
        .world_mut()
        .spawn_signal(Color::srgb(0.15, 0.45, 0.90));

    let modal_card = harness.spawn(
        Surface::card(1)
            .bind_presence_id(open_sig, MotionPreset::pop())
            .keyframes(KeyframeClip::gentle_pulse(1.2)),
    );
    let reactive_chip = harness.spawn(
        Surface::card(0)
            .animate_when_id(
                active_sig,
                MotionPose::IDENTITY,
                MotionPose::new().offset(18.0, -4.0).scale_2d(1.2, 0.9),
                SpringSpec::SNAPPY,
            )
            .bind_spring_bg_id(bg_sig, SpringSpec::SMOOTH),
    );
    let rtl_staggered =
        harness.spawn(Surface::card(0).enter(MotionPreset::slide_inline(24.0).stagger(2)));

    harness.tick(1);
    assert_eq!(
        harness.get::<Node>(modal_card).display,
        Display::None,
        "bind_presence_id(false) hydrates hidden on frame 0 without flash"
    );
    let rtl_pres = *harness.get::<Presence>(rtl_staggered);
    assert!(
        (rtl_pres.hidden_offset.x + 24.0).abs() < 1e-3 && rtl_pres.delay_secs > 0.03,
        "slide_inline mirrors negative in RTL and preserves capped stagger delay"
    );

    // Flip signals and advance mid-transition.
    harness
        .app
        .world_mut()
        .commands()
        .set_signal_typed(open_sig, true);
    harness
        .app
        .world_mut()
        .commands()
        .set_signal_typed(active_sig, true);
    harness
        .app
        .world_mut()
        .commands()
        .set_signal_typed(bg_sig, Color::srgb(0.92, 0.55, 0.16));
    harness.tick(5);

    assert_eq!(harness.get::<Node>(modal_card).display, Display::Flex);
    let mid_sp = *harness.get::<SpringTransform>(reactive_chip);
    assert!(
        mid_sp.anisotropic_scale
            && mid_sp.tx.value > 2.0
            && mid_sp.scale.value > mid_sp.scale_y.value,
        "animate_when_id drives 2D anisotropic SIMD SpringTransform smoothly"
    );
    let mid_col = *harness.get::<SpringColor>(reactive_chip);
    assert!(
        !mid_col.is_settled(),
        "OKLab SpringColor transitions smoothly"
    );

    // Settle all springs and verify reduced motion pauses looping keyframes cleanly.
    harness
        .app
        .world_mut()
        .resource_mut::<MotionSettings>()
        .policy = MotionPolicy::Reduced;
    harness.tick(45);
    assert!(harness.get::<SpringTransform>(reactive_chip).is_settled());
    assert!(harness.get::<SpringColor>(reactive_chip).is_settled());
    assert_eq!(
        harness.get::<Presence>(modal_card).phase,
        PresencePhase::Entered
    );
    assert!(
        !harness
            .get::<KeyframePlayer>(modal_card)
            .is_actively_animating(MotionPolicy::Reduced),
        "looping KeyframeClip pauses under MotionPolicy::Reduced"
    );
}

#[cfg(feature = "svg")]
#[test]
fn gpu_vector_compositor_shares_one_cached_texture_with_zero_per_frame_rasterizations() {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .world_mut()
        .insert_resource(MotionClockOverride {
            fixed_dt_secs: Some(1.0 / 60.0),
        });

    let sync = vector_animations::sync_arrows();
    assert!(
        sync.can_use_gpu_compositor(),
        "sync_arrows must qualify for the pure-GPU zero-raster compositor fast path"
    );

    // Also test the ergonomic fluent `AnimatedVector::builder` API!
    let custom_draw = AnimatedVector::builder(24.0, 24.0)
        .title("Custom Check")
        .once(0.30)
        .circle_stroke("ring", [12.0, 12.0], 9.0, 2.0)
        .svg_stroke("tick", "M7 12.5L10.5 16L17 9", 2.2)
        .draw("ring", 0.0, 0.20, vut_core::EaseCurve::CubicOut)
        .draw("tick", 0.12, 0.18, vut_core::EaseCurve::CubicOut)
        .build();
    assert_eq!(custom_draw.tracks.len(), 2);
    assert!(
        !custom_draw.can_use_gpu_compositor(),
        "TrimEnd uses SIMD raster path"
    );

    // Spawn 24 concurrent spinning `sync_arrows` icons and give them resolved physical sizes.
    let mut spinners = Vec::with_capacity(24);
    for _ in 0..24 {
        let e = harness.spawn(
            AnimatedVectorView::new(vector_animations::sync_arrows())
                .square(32.0)
                .ink(InkRole::Accent),
        );
        spinners.push(e);
    }
    harness.tick(1);
    let mut cn = ComputedNode::default();
    cn.size = Vec2::splat(32.0);
    cn.inverse_scale_factor = 1.0;
    for &e in &spinners {
        if let Some(mut existing) = harness.app.world_mut().get_mut::<ComputedNode>(e) {
            *existing = cn;
        }
    }

    // Step 25 animation frames: ALL 24 spinning icons must share 1 single cached texture with
    // ZERO additional rasterizations across all 25 frames while GPU `UiTransform::rotation` advances!
    harness.tick(1);
    let rasters_after_first = harness
        .app
        .world()
        .resource::<vut::SvgRasterCache>()
        .total_rasterizations();
    assert_eq!(
        rasters_after_first, 1,
        "24 identical GPU-composited animated vectors must rasterize exactly once"
    );

    let rot_f1 = harness
        .get::<UiTransform>(spinners[0])
        .rotation
        .as_radians();
    harness.tick(24);
    let rasters_after_25 = harness
        .app
        .world()
        .resource::<vut::SvgRasterCache>()
        .total_rasterizations();
    let rot_f25 = harness
        .get::<UiTransform>(spinners[0])
        .rotation
        .as_radians();
    assert_eq!(
        rasters_after_25, 1,
        "GPU vector compositor must perform zero CPU rasterizations across subsequent frames"
    );
    assert!(
        (rot_f25 - rot_f1).abs() > 0.25,
        "GPU UiTransform::rotation must advance smoothly (f1={rot_f1}, f25={rot_f25})"
    );
    assert!(matches!(
        EaseCurve::from(vut_core::EaseCurve::CubicInOut),
        EaseCurve::CubicInOut
    ));
}

#[test]
fn navigation_transitions_fade_through_shared_axis_resolver_c1_reversal_and_gliding_chrome() {
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .world_mut()
        .insert_resource(MotionClockOverride {
            fixed_dt_secs: Some(1.0 / 60.0),
        });

    let tab_sig = harness.app.world_mut().spawn_signal(0_usize);
    let nav = harness.spawn(
        Navigator::with_tabs(
            FlowRoute::Home,
            [FlowRoute::Search, FlowRoute::Settings],
            build_flow_screen,
        )
        .transition(PageTransitionSpec::horizontal_slide())
        .tab_transition(PageTransitionSpec::shared_axis_x())
        .transition_for(|_from, to, _action| match to {
            FlowRoute::FilterModal => Some(PageTransitionSpec::vertical_sheet()),
            _ => None,
        })
        .bind_tab_id(tab_sig)
        .w(420.0)
        .h(720.0),
    );
    let nav_bar = harness.spawn(
        NavigationBar::new(vec![
            NavItem::new("H", "Home"),
            NavItem::new("?", "Search"),
            NavItem::new("S", "Settings"),
        ])
        .bind(tab_sig.entity()),
    );
    let rail = harness.spawn(
        NavigationRail::new(vec![NavItem::new("H", "Home"), NavItem::new("S", "Prefs")])
            .bind(tab_sig.entity()),
    );
    let seg = harness
        .spawn(SegmentedControl::new(&["All", "Favorites", "Archived"]).bind(tab_sig.entity()));
    let tabs = harness.spawn(Tabs::new(&["General", "Motion", "Output"]).children((
        BodyText::new("A"),
        BodyText::new("B"),
        BodyText::new("C"),
    )));
    let toggle = harness.spawn(ToggleSwitch::new("Motion").start_on(false));
    let accordion =
        harness.spawn(Accordion::new("Details").children((BodyText::new("Inner content"),)));
    let skel = harness.spawn(Skeleton::line(Val::Px(140.0)));
    let _flip = harness.spawn(Surface::card(0).flip_layout_scaled());
    assert!(harness.app.world().entities().contains(nav_bar));
    assert!(harness.app.world().entities().contains(rail));
    assert!(harness.app.world().entities().contains(tabs));

    harness.tick(2);
    // Verify GPU ShimmerSurface on Skeleton and 4 SlidingIndicators (NavBar, NavRail, Seg, Tabs).
    assert!(harness.has::<ShimmerSurface>(skel));
    let indicator_count = harness
        .app
        .world_mut()
        .query::<&SlidingIndicator>()
        .iter(harness.app.world())
        .count();
    assert_eq!(
        indicator_count, 4,
        "NavigationBar, NavigationRail, SegmentedControl, and Tabs must each own a GPU SlidingIndicator"
    );

    // 1. HorizontalSlide push keeps covered screen softly dimmed (>= 0.58), never flashing 0.0!
    let home_slot = harness.get::<NavigatorHost>(nav).active_slot.expect("home");
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, FlowRoute::Album(7));
    harness.tick(4);
    let covered_pres = *harness.get::<Presence>(home_slot);
    assert!(matches!(
        covered_pres.envelope,
        OpacityEnvelope::CoveredUnderlay { .. }
    ));
    assert!(
        harness.get::<SubtreeOpacity>(home_slot).0 >= 0.57,
        "covered screen must gently dim without flashing to transparent"
    );

    // 2. Mid-flight Pop preserves C1 spring velocity!
    let album_slot = harness
        .get::<NavigatorHost>(nav)
        .active_slot
        .expect("album");
    let entering_vel = harness.get::<Presence>(album_slot).progress.velocity;
    assert!(entering_vel > 0.1);
    harness.app.world_mut().commands().nav_pop(nav);
    harness.tick(1);
    let reversed_slot = harness
        .get::<NavigatorHost>(nav)
        .active_slot
        .expect("reversed home");
    assert_eq!(
        *harness
            .get::<NavigatorState<FlowRoute>>(nav)
            .current_route(),
        FlowRoute::Home
    );
    assert!(harness.get::<Presence>(reversed_slot).progress.value > 0.05);
    harness.tick(40);

    // 3. `transition_for` selects VerticalSheet on FilterModal push AND replays VerticalSheet on Pop!
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, FlowRoute::FilterModal);
    harness.tick(2);
    let modal_slot = harness
        .get::<NavigatorHost>(nav)
        .active_slot
        .expect("filter modal");
    assert!(
        harness.get::<Presence>(modal_slot).hidden_offset.y > 60.0,
        "transition_for must drive upward VerticalSheet entrance"
    );
    harness.tick(40);
    harness.app.world_mut().commands().nav_pop(nav);
    harness.tick(2);
    assert!(
        harness.get::<Presence>(modal_slot).hidden_offset.y > 60.0,
        "popping FilterModal must replay its VerticalSheet exit downward"
    );
    harness.tick(40);

    // 4. Directional SharedAxisX tab switches (+X for 0->2, -X for 2->0) + gliding indicators!
    harness
        .app
        .world_mut()
        .commands()
        .set_signal_typed(tab_sig, 2);
    harness.app.world_mut().flush();
    harness.tick(3);
    let settings_slot = harness
        .get::<NavigatorHost>(nav)
        .active_slot
        .expect("settings tab");
    let fwd_pres = *harness.get::<Presence>(settings_slot);
    assert!(fwd_pres.hidden_offset.x > 10.0);
    assert_eq!(fwd_pres.envelope, OpacityEnvelope::FadeThroughIn);
    assert_eq!(harness.get::<SegmentedControlState>(seg).active, 2);

    harness.tick(35);
    harness
        .app
        .world_mut()
        .commands()
        .set_signal_typed(tab_sig, 0);
    harness.app.world_mut().flush();
    harness.tick(3);
    let back_tab_slot = harness
        .get::<NavigatorHost>(nav)
        .active_slot
        .expect("home tab");
    assert!(
        harness.get::<Presence>(back_tab_slot).hidden_offset.x < -10.0,
        "switching tab 2 -> 0 must reverse SharedAxisX direction automatically"
    );

    // 5. Blocked NavigationPopGuard triggers subtle shake KeyframePlayer!
    harness
        .app
        .world_mut()
        .commands()
        .nav_push(nav, FlowRoute::Album(99));
    harness.tick(35);
    let guarded_slot = harness
        .get::<NavigatorHost>(nav)
        .active_slot
        .expect("guarded");
    harness
        .app
        .world_mut()
        .entity_mut(guarded_slot)
        .insert(NavigationPopGuard::new(true));
    harness.app.world_mut().commands().nav_pop(nav);
    harness.tick(2);
    assert!(
        harness.has::<KeyframePlayer>(guarded_slot),
        "blocked pop guard gives subtle shake feedback"
    );

    // 6. ToggleSwitch zero-relayout thumb spring + Accordion smooth chevron rotation!
    harness
        .app
        .world_mut()
        .entity_mut(toggle)
        .trigger(|target| FocusActivate { target });
    let acc_hdr = harness
        .app
        .world()
        .get::<Children>(accordion)
        .and_then(|c| c.first().copied())
        .expect("accordion header");
    let acc_chev = harness
        .app
        .world()
        .get::<Children>(acc_hdr)
        .and_then(|c| c.get(1).copied())
        .expect("accordion chevron");
    harness
        .app
        .world_mut()
        .entity_mut(acc_hdr)
        .trigger(|target| FocusActivate { target });
    harness.tick(4);
    let thumb_sp = harness
        .app
        .world_mut()
        .query_filtered::<&SpringTransform, With<ToggleSwitchThumb>>()
        .single(harness.app.world())
        .expect("thumb spring");
    assert!(thumb_sp.tx.value > 2.0 && (thumb_sp.tx.target - 20.0).abs() < 1e-3);
    assert!(
        harness.get::<SpringTransform>(acc_chev).rotation.value > 0.2,
        "Accordion chevron smoothly spring-rotates toward 90 deg"
    );

    // 7. SplitNavigator SideBySide tab switch animates both master and detail cleanly and settles.
    let split = harness.spawn(
        SplitNavigator::with_tabs(
            FlowRoute::Home,
            [FlowRoute::Search],
            |_| BodyText::new("Master").into_screen(),
            |_, _| BodyText::new("Detail").into_screen(),
        )
        .initial_mode(SplitLayoutMode::SideBySide)
        .tab_transition(PageTransitionSpec::fade_through()),
    );
    harness.tick(2);
    harness.app.world_mut().commands().nav_select_tab(split, 1);
    harness.tick(45);
    assert_eq!(harness.get::<NavigatorHost>(split).active_tab, 1);
}

#[test]
fn modal_sheet_underlay_nested_opacity_flip_frame0_and_glass_dissolve_invariants() {
    // 1. Continuous Glass <-> Flat ThemeBlender dissolution (zero discrete jump at t = 0.5).
    let start = vut_core::tokens::presets::frosted_dark();
    let end = vut_core::tokens::presets::editorial_light();
    let b_49 = vut_core::ThemeBlender::two_way(start.clone(), end.clone(), 0.49)
        .evaluate()
        .expect("t=0.49");
    let b_51 = vut_core::ThemeBlender::two_way(start.clone(), end.clone(), 0.51)
        .evaluate()
        .expect("t=0.51");
    let b_100 = vut_core::ThemeBlender::two_way(start, end, 1.0)
        .evaluate()
        .expect("t=1.0");
    let g49 = b_49.elevation(2).glass.expect("glass active at 0.49");
    let g51 = b_51
        .elevation(2)
        .glass
        .expect("glass still dissolving at 0.51");
    assert!(
        (g49.blur_px - g51.blur_px).abs() < 1.0 && (g49.tint.a - g51.tint.a).abs() < 0.03,
        "Glass <-> Flat theme blend must be C0-continuous across t = 0.5"
    );
    assert!(
        b_100.elevation(2).glass.is_none(),
        "settled flat theme endpoint incurs zero glass pass cost"
    );

    // 2. Modal sheet retains dimmed underlay, restores same entity on Pop, and cleans up on TabSwitch.
    let mut harness = VutTestHarness::new_full();
    harness
        .app
        .world_mut()
        .insert_resource(MotionClockOverride {
            fixed_dt_secs: Some(1.0 / 60.0),
        });
    let nav = harness.spawn(Navigator::with_tabs(
        FlowRoute::Home,
        [FlowRoute::Search],
        |route, _| match *route {
            FlowRoute::Home => Column::new()
                .fill()
                .children((Surface::new()
                    .square(40.0)
                    .bg(Color::srgb(0.16, 0.44, 0.88))
                    .enter(MotionPreset::fade_up().stagger(0)),))
                .into_screen(),
            _ => BodyText::new("ModalOrPeer").into_screen(),
        },
    ));
    harness.tick(45);

    // Nested `.enter(...)` inside `RouteSlot` must settle at exact 1.0 alpha (zero double-visit clobber).
    let home_slot = harness.get::<NavigatorHost>(nav).active_slot.expect("home");
    let home_col = harness.get::<Children>(home_slot)[0];
    let swatch = harness.get::<Children>(home_col)[0];
    assert!(
        (harness.get::<BackgroundColor>(swatch).0.alpha() - 1.0).abs() < 1e-3,
        "nested SubtreeOpacity entrance inside RouteSlot must preserve full 1.0 base alpha"
    );

    // Push modal sheet -> home_slot stays live as dimmed `underlay_slot` with `Display::Flex`.
    harness
        .app
        .world_mut()
        .commands()
        .nav_push_modal_sheet(nav, FlowRoute::FilterModal);
    harness.tick(45);
    let host_modal = harness.get::<NavigatorHost>(nav);
    assert_eq!(host_modal.underlay_slot, Some(home_slot));
    assert_eq!(
        harness.get::<Node>(home_slot).display,
        Display::Flex,
        "modal_sheet underlay stays visibly rendered beneath the sheet"
    );
    assert!(
        (harness.get::<SubtreeOpacity>(home_slot).0 - 0.62).abs() < 0.03,
        "modal_sheet underlay settles at calm 0.62 dim"
    );

    // Pop modal sheet -> exact `home_slot` entity springs back in place to alpha 1.0!
    harness.app.world_mut().commands().nav_pop(nav);
    harness.tick(45);
    let host_popped = harness.get::<NavigatorHost>(nav);
    assert_eq!(host_popped.active_slot, Some(home_slot));
    assert_eq!(host_popped.underlay_slot, None);
    assert!((harness.get::<SubtreeOpacity>(home_slot).0 - 1.0).abs() < 1e-3);

    // Push modal sheet then switch tabs -> stale underlay despawns cleanly without leaking.
    harness
        .app
        .world_mut()
        .commands()
        .nav_push_modal_sheet(nav, FlowRoute::FilterModal);
    harness.tick(20);
    harness.app.world_mut().commands().nav_select_tab(nav, 1);
    harness.tick(45);
    assert_eq!(harness.get::<NavigatorHost>(nav).underlay_slot, None);
    assert!(harness.app.world().get_entity(home_slot).is_err());

    // 3. Same-frame zero-lag `FlipLayout`: mutating layout Y immediately inverts `UiGlobalTransform`
    //    on that exact tick so no un-inverted frame ever reaches the renderer.
    let flip_card = harness.spawn(Surface::card(0).flip_layout());
    harness.tick(1);
    {
        let w = harness.app.world_mut();
        let mut cn = ComputedNode::default();
        cn.size = Vec2::new(120.0, 40.0);
        cn.inverse_scale_factor = 1.0;
        *w.get_mut::<ComputedNode>(flip_card).expect("cn") = cn;
        *w.get_mut::<UiGlobalTransform>(flip_card).expect("gt") = UiGlobalTransform::from(
            bevy::math::Affine2::from_translation(Vec2::new(100.0, 200.0)),
        );
    }
    harness.tick(1);
    // Simulate Taffy moving `flip_card` up from y=200 to y=120: frame-0 rendered `gt.y` stays 200!
    {
        let w = harness.app.world_mut();
        *w.get_mut::<UiGlobalTransform>(flip_card).expect("gt") = UiGlobalTransform::from(
            bevy::math::Affine2::from_translation(Vec2::new(100.0, 120.0)),
        );
    }
    harness.tick(1);
    let gt_f0 = *harness.get::<UiGlobalTransform>(flip_card);
    assert!(
        (gt_f0.translation.y - 200.0).abs() < 0.5,
        "FlipLayout must hold exact prior screen position on frame 0 (got {})",
        gt_f0.translation.y
    );

    // 4. Monochrome `currentColor` icons share 1 single GPU texture across distinct ink colors!
    #[cfg(feature = "svg")]
    {
        let before = harness
            .app
            .world()
            .resource::<vut::SvgRasterCache>()
            .total_rasterizations();
        let ic_a =
            harness.spawn(vut::SvgIcon::new(vut::vector_icons::COMPASS, 24.0).ink(InkRole::Accent));
        let ic_b =
            harness.spawn(vut::SvgIcon::new(vut::vector_icons::COMPASS, 24.0).ink(InkRole::Danger));
        harness.tick(1);
        let mut cn = ComputedNode::default();
        cn.size = Vec2::splat(24.0);
        cn.inverse_scale_factor = 1.0;
        *harness
            .app
            .world_mut()
            .get_mut::<ComputedNode>(ic_a)
            .expect("cn") = cn;
        *harness
            .app
            .world_mut()
            .get_mut::<ComputedNode>(ic_b)
            .expect("cn") = cn;
        harness.tick(1);
        let after = harness
            .app
            .world()
            .resource::<vut::SvgRasterCache>()
            .total_rasterizations();
        assert_eq!(
            after - before,
            1,
            "monochrome currentColor icons share one white GPU texture and tint via ImageNode::color"
        );
        assert_ne!(
            harness.get::<ImageNode>(ic_a).color,
            harness.get::<ImageNode>(ic_b).color
        );
    }
}
