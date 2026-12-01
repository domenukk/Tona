//! Brand-free static SVG icon constants and restrained [`AnimatedVector`](super::AnimatedVector) presets.

/// Clean `24x24` `currentColor` SVG icons for everyday desktop, mobile, web, and game UIs.
pub mod icons {
    /// Crisp upward directional arrow centered on `(12, 12)` for radial pointers and navigation.
    pub const POINTER_ARROW_UP: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 44" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><path d="M12 38V6"/><path d="M6.5 11.5L12 5.5L17.5 11.5"/></svg>"#;

    /// Checkmark icon.
    pub const CHECK: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5L9.8 17.3L19 7.5"/></svg>"#;

    /// Search magnifier icon.
    pub const SEARCH: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><circle cx="11" cy="11" r="6.5"/><path d="M16 16L20.5 20.5"/></svg>"#;

    /// Mixing / settings sliders icon.
    pub const SLIDERS: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7H10M14 7H20"/><circle cx="12" cy="7" r="2.2"/><path d="M4 17H14M18 17H20"/><circle cx="16" cy="17" r="2.2"/></svg>"#;

    /// Layered surfaces icon.
    pub const LAYERS: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><polygon points="12 3 21 8 12 13 3 8"/><path d="M3 12.5L12 17.5L21 12.5"/><path d="M3 17L12 22L21 17"/></svg>"#;

    /// Compass navigation icon.
    pub const COMPASS: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><polygon points="15.8 8.2 13.7 13.7 8.2 15.8 10.3 10.3" fill="currentColor" fill-opacity="0.22"/></svg>"#;

    /// Shield security/status icon.
    pub const SHIELD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3L19.5 6.2V11.8C19.5 16.3 16.3 19.8 12 21.3C7.7 19.8 4.5 16.3 4.5 11.8V6.2Z"/><path d="M9 12.2L11.1 14.3L15.2 10"/></svg>"#;

    /// Folder icon.
    pub const FOLDER: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7.5C3 6.4 3.9 5.5 5 5.5H9.4L11.4 7.8H19C20.1 7.8 21 8.7 21 9.8V17.5C21 18.6 20.1 19.5 19 19.5H5C3.9 19.5 3 18.6 3 17.5Z"/></svg>"#;

    /// Bell notification icon.
    pub const BELL: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><path d="M6.5 16.5H17.5L16.2 14.2V10.5C16.2 8.1 14.3 6.2 12 6.2C9.7 6.2 7.8 8.1 7.8 10.5V14.2Z"/><path d="M10.2 19C10.6 19.7 11.2 20.1 12 20.1C12.8 20.1 13.4 19.7 13.8 19"/><path d="M12 4.2V6"/></svg>"#;

    /// Lightning bolt energy/performance icon.
    pub const BOLT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><polygon points="13 2.5 5 13.5 11.5 13.5 10.5 21.5 19 10.5 12.5 10.5" fill="currentColor" fill-opacity="0.18"/></svg>"#;

    /// Backspace keycap icon for mobile/touch keyboards.
    pub const BACKSPACE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6H19C20.1 6 21 6.9 21 8V16C21 17.1 20.1 18 19 18H9L3.5 12Z"/><path d="M12 9.5L16.5 14M16.5 9.5L12 14"/></svg>"#;

    /// Shift upward arrow keycap icon for mobile/touch keyboards.
    pub const SHIFT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4.5L20 13H15.5V19H8.5V13H4Z"/></svg>"#;

    /// Compact sidearm silhouette for radial loadout menus.
    pub const SIDEARM: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3.5 8H19.5V11.8H11.5L9.6 18.2H5.8L7.2 12.2H3.5Z" fill="currentColor" fill-opacity="0.16"/><path d="M11.5 11.8L12.8 14.2H9.9"/></svg>"#;

    /// Compact SMG silhouette for radial loadout menus.
    pub const SMG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 8.5H18.5V12H6.5L5.2 17.8H2.8L3.8 12H3Z" fill="currentColor" fill-opacity="0.16"/><path d="M18.5 10H21.5M12.5 12V18.2M8.5 8.5V6.5H13.5"/></svg>"#;

    /// Carbine rifle silhouette for radial loadout menus.
    pub const CARBINE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 10H17.5V12.8H8L6.5 17.5H3.2L4.2 12.8H2.5Z" fill="currentColor" fill-opacity="0.16"/><path d="M17.5 11.2H22M12.5 12.8L13.5 17.8M9 10V7.6H14.5V10"/></svg>"#;

    /// Heavy launcher/breacher silhouette for radial loadout menus.
    pub const BREACHER: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="8.2" width="16" height="4.2" rx="1.4" fill="currentColor" fill-opacity="0.16"/><path d="M19 10.3H21.8M7.5 12.4L6.2 17.8M13.5 12.4V16.2"/></svg>"#;

    /// Medical kit icon for radial loadout and status menus.
    pub const MEDKIT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><rect x="3.5" y="6.8" width="17" height="13" rx="2.6" fill="currentColor" fill-opacity="0.14"/><path d="M9 6.8V5.2C9 4.5 9.5 4 10.2 4H13.8C14.5 4 15 4.5 15 5.2V6.8"/><path d="M12 10.3V16.3M9 13.3H15"/></svg>"#;

    /// Signal flare / sun burst icon for radial utility slots.
    pub const FLARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4" fill="currentColor" fill-opacity="0.22"/><path d="M12 3V5.5M12 18.5V21M3 12H5.5M18.5 12H21M5.6 5.6L7.4 7.4M16.6 16.6L18.4 18.4M18.4 5.6L16.6 7.4M7.4 16.6L5.6 18.4"/></svg>"#;
}

/// Restrained, tasteful [`AnimatedVector`](super::AnimatedVector) presets ready to mount or bind.
pub mod animations {
    use alloc::vec;

    use crate::{
        motion::EaseCurve,
        vector::{
            AnimatedVector, StrokeTrim, TrackRepeat, VectorColor, VectorDocument, VectorGroup,
            VectorKeyframe, VectorLineCap, VectorLineJoin, VectorPaint, VectorPath, VectorPathEl,
            VectorPlayback, VectorShape, VectorStroke, VectorTrack, VectorTrackChannel,
        },
    };

    fn round_stroke(width: f32, alpha: f32) -> VectorStroke {
        VectorStroke {
            paint: VectorPaint::Color(VectorColor::CurrentColor { alpha }),
            width,
            cap: VectorLineCap::Round,
            join: VectorLineJoin::Round,
            ..VectorStroke::default()
        }
    }

    /// Clean `0.36 s` confirmation checkmark: draws the outer ring then strokes the checkmark.
    #[must_use]
    pub fn checkmark_draw() -> AnimatedVector {
        let ring =
            VectorShape::stroked(VectorPath::circle(12.0, 12.0, 9.0), round_stroke(1.9, 0.9))
                .with_id("ring")
                .with_trim(StrokeTrim {
                    start: 0.0,
                    end: 0.0,
                    offset: 0.0,
                });
        let tick = VectorShape::stroked(
            VectorPath::polyline(&[[7.6, 12.3], [10.7, 15.4], [16.6, 9.2]], false),
            round_stroke(2.2, 1.0),
        )
        .with_id("tick")
        .with_trim(StrokeTrim {
            start: 0.0,
            end: 0.0,
            offset: 0.0,
        });
        let doc = VectorDocument::new(24.0, 24.0)
            .with_title("Verified")
            .push_shape(ring)
            .push_shape(tick);
        AnimatedVector::new(doc, 0.36)
            .with_playback(VectorPlayback::Once)
            .with_reduced_motion_progress(1.0)
            .with_track(VectorTrack::draw_stroke("ring", 0.24, EaseCurve::CubicOut))
            .with_track(
                VectorTrack::draw_stroke("tick", 0.20, EaseCurve::CubicOut).with_delay(0.16),
            )
    }

    /// Calm `1.15 s` indeterminate progress spinner with subtle background track and sweeping arc.
    ///
    /// Settles gracefully to a static `70%` arc under [`MotionPolicy::Reduced`](crate::MotionPolicy::Reduced).
    #[must_use]
    pub fn spinner_arc() -> AnimatedVector {
        let track_ring =
            VectorShape::stroked(VectorPath::circle(12.0, 12.0, 8.8), round_stroke(2.1, 0.20));
        let active_arc =
            VectorShape::stroked(VectorPath::circle(12.0, 12.0, 8.8), round_stroke(2.1, 1.0))
                .with_id("arc");
        let group = VectorGroup::new()
            .with_id("spin")
            .push_shape(track_ring)
            .push_shape(active_arc);
        let doc = VectorDocument::new(24.0, 24.0)
            .with_title("Loading")
            .push_group(group);
        AnimatedVector::new(doc, 1.15)
            .with_playback(VectorPlayback::Loop)
            .with_reduced_motion_progress(0.45)
            .with_track(
                VectorTrack::rotate_around(
                    "spin",
                    [12.0, 12.0],
                    0.0,
                    360.0,
                    1.15,
                    EaseCurve::Linear,
                )
                .with_repeat(TrackRepeat::Indefinite),
            )
            .with_track(
                VectorTrack::new(
                    "arc",
                    1.15,
                    VectorTrackChannel::TrimEnd(vec![
                        VectorKeyframe::new(0.0, 0.22, EaseCurve::CubicInOut),
                        VectorKeyframe::new(0.5, 0.72, EaseCurve::CubicInOut),
                        VectorKeyframe::linear(1.0, 0.22),
                    ]),
                )
                .with_repeat(TrackRepeat::Indefinite),
            )
    }

    /// Smooth `0.18 s` Play (`0.0`) to Pause (`1.0`) Bezier path-morph icon (ready for `bind_toggle`).
    #[must_use]
    pub fn play_pause_morph() -> AnimatedVector {
        // Split the play triangle into matching left & right 4-corner quads so both halves morph
        // seamlessly into the two parallel pause bars without topology jumps.
        let play_left = VectorPath(vec![
            VectorPathEl::MoveTo([6.5, 5.2]),
            VectorPathEl::LineTo([12.8, 8.9]),
            VectorPathEl::LineTo([12.8, 15.1]),
            VectorPathEl::LineTo([6.5, 18.8]),
            VectorPathEl::ClosePath,
        ]);
        let pause_left = VectorPath(vec![
            VectorPathEl::MoveTo([6.2, 5.5]),
            VectorPathEl::LineTo([10.0, 5.5]),
            VectorPathEl::LineTo([10.0, 18.5]),
            VectorPathEl::LineTo([6.2, 18.5]),
            VectorPathEl::ClosePath,
        ]);
        let play_right = VectorPath(vec![
            VectorPathEl::MoveTo([12.8, 8.9]),
            VectorPathEl::LineTo([19.0, 12.0]),
            VectorPathEl::LineTo([19.0, 12.0]),
            VectorPathEl::LineTo([12.8, 15.1]),
            VectorPathEl::ClosePath,
        ]);
        let pause_right = VectorPath(vec![
            VectorPathEl::MoveTo([14.0, 5.5]),
            VectorPathEl::LineTo([17.8, 5.5]),
            VectorPathEl::LineTo([17.8, 18.5]),
            VectorPathEl::LineTo([14.0, 18.5]),
            VectorPathEl::ClosePath,
        ]);
        let doc = VectorDocument::new(24.0, 24.0)
            .with_title("Play or pause")
            .push_shape(
                VectorShape::filled(play_left.clone(), VectorPaint::current_color())
                    .with_id("bar_l"),
            )
            .push_shape(
                VectorShape::filled(play_right.clone(), VectorPaint::current_color())
                    .with_id("bar_r"),
            );
        AnimatedVector::new(doc, 0.18)
            .with_playback(VectorPlayback::Controlled)
            .with_reduced_motion_progress(0.0)
            .with_track(VectorTrack::morph_path(
                "bar_l",
                play_left,
                pause_left,
                0.18,
                EaseCurve::CubicInOut,
            ))
            .with_track(VectorTrack::morph_path(
                "bar_r",
                play_right,
                pause_right,
                0.18,
                EaseCurve::CubicInOut,
            ))
    }

    /// Crisp `0.20 s` Menu (`0.0`) to Close (`1.0`) 3-bar icon transition (ready for `bind_toggle`).
    #[must_use]
    pub fn menu_close_morph() -> AnimatedVector {
        let top = VectorShape::stroked(
            VectorPath::line(4.5, 7.0, 19.5, 7.0),
            round_stroke(2.0, 1.0),
        )
        .with_id("top");
        let mid = VectorShape::stroked(
            VectorPath::line(4.5, 12.0, 19.5, 12.0),
            round_stroke(2.0, 1.0),
        )
        .with_id("mid");
        let bot = VectorShape::stroked(
            VectorPath::line(4.5, 17.0, 19.5, 17.0),
            round_stroke(2.0, 1.0),
        )
        .with_id("bot");
        let doc = VectorDocument::new(24.0, 24.0)
            .with_title("Toggle menu")
            .push_shape(top)
            .push_shape(mid)
            .push_shape(bot);
        let ease = EaseCurve::CubicInOut;
        AnimatedVector::new(doc, 0.20)
            .with_playback(VectorPlayback::Controlled)
            .with_reduced_motion_progress(0.0)
            .with_track(VectorTrack::translate(
                "top",
                [0.0, 0.0],
                [0.0, 5.0],
                0.20,
                ease,
            ))
            .with_track(VectorTrack::rotate_around(
                "top",
                [12.0, 7.0],
                0.0,
                45.0,
                0.20,
                ease,
            ))
            .with_track(VectorTrack::fade("mid", 1.0, 0.0, 0.14, ease))
            .with_track(VectorTrack::translate(
                "bot",
                [0.0, 0.0],
                [0.0, -5.0],
                0.20,
                ease,
            ))
            .with_track(VectorTrack::rotate_around(
                "bot",
                [12.0, 17.0],
                0.0,
                -45.0,
                0.20,
                ease,
            ))
    }

    /// Determinate `0.0..=1.0` circular progress ring bound cleanly to `Signal<f32>`.
    #[must_use]
    pub fn progress_ring() -> AnimatedVector {
        let bg = VectorShape::stroked(VectorPath::circle(12.0, 12.0, 9.0), round_stroke(2.2, 0.18));
        let fg = VectorShape::stroked(VectorPath::circle(12.0, 12.0, 9.0), round_stroke(2.2, 1.0))
            .with_id("fill")
            .with_trim(StrokeTrim {
                start: 0.0,
                end: 0.0,
                offset: 0.0,
            });
        let doc = VectorDocument::new(24.0, 24.0)
            .with_title("Progress")
            .push_shape(bg)
            .push_shape(fg);
        AnimatedVector::new(doc, 1.0)
            .with_playback(VectorPlayback::Controlled)
            .with_track(VectorTrack::draw_stroke("fill", 1.0, EaseCurve::Linear))
    }

    /// Subtle `0.95 s` 4-bar audio activity indicator with calm, organic vertical modulation.
    #[must_use]
    pub fn audio_equalizer() -> AnimatedVector {
        let specs: [(&str, f32, f32, f32); 4] = [
            ("b0", 5.5, 0.42, 0.88),
            ("b1", 9.8, 0.92, 0.46),
            ("b2", 14.2, 0.56, 0.96),
            ("b3", 18.5, 0.78, 0.38),
        ];
        let mut doc = VectorDocument::new(24.0, 24.0).with_title("Audio activity");
        for &(id, x, _, _) in &specs {
            doc = doc.push_shape(
                VectorShape::stroked(VectorPath::line(x, 5.5, x, 18.5), round_stroke(2.3, 0.95))
                    .with_id(id),
            );
        }
        let mut anim = AnimatedVector::new(doc, 0.95)
            .with_playback(VectorPlayback::PingPong)
            .with_reduced_motion_progress(0.5);
        for &(id, x, lo, hi) in &specs {
            anim = anim.with_track(VectorTrack::scale_around(
                id,
                [x, 18.5],
                [1.0, lo],
                [1.0, hi],
                0.95,
                EaseCurve::CubicInOut,
            ));
        }
        anim
    }

    fn preset_svg_path(d: &'static str) -> VectorPath {
        match VectorPath::from_svg_d(d) {
            Ok(path) => path,
            Err(err) => {
                debug_assert!(false, "invalid built-in preset SVG path: {err}");
                VectorPath(alloc::vec::Vec::new())
            }
        }
    }

    /// Calm `1.4 s` dual-arrow sync indicator (ideal with `play_on_hover` or live sync states).
    #[must_use]
    pub fn sync_arrows() -> AnimatedVector {
        let a1 = VectorShape::stroked(
            preset_svg_path("M19 10A7.5 7.5 0 0 0 6.2 7.2M5.5 4.2V7.8H9.1"),
            round_stroke(1.9, 1.0),
        );
        let a2 = VectorShape::stroked(
            preset_svg_path("M5 14A7.5 7.5 0 0 0 17.8 16.8M18.5 19.8V16.2H14.9"),
            round_stroke(1.9, 1.0),
        );
        let rotor = VectorGroup::new()
            .with_id("rotor")
            .push_shape(a1)
            .push_shape(a2);
        let doc = VectorDocument::new(24.0, 24.0)
            .with_title("Sync")
            .push_group(rotor);
        AnimatedVector::new(doc, 1.4)
            .with_playback(VectorPlayback::Loop)
            .with_reduced_motion_progress(0.0)
            .with_track(
                VectorTrack::rotate_around(
                    "rotor",
                    [12.0, 12.0],
                    0.0,
                    360.0,
                    1.4,
                    EaseCurve::CubicInOut,
                )
                .with_repeat(TrackRepeat::Indefinite),
            )
    }
}
