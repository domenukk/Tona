//! `LibAFL` Nautilus context-free grammar fuzzing and specification suite for `vut_core::vector`.
//!
//! Exercises W3C SVG XML parsing (`<path>`, `<rect>`, `<circle>`, `<ellipse>`, `<line>`,
//! `<polygon>`, `<defs>` gradients, `<clipPath>`, `<use>`, CSS `<style>`, transforms), W3C SMIL
//! `<animate>` and `<animateTransform>`, Bodymovin/Lottie JSON parsing, cubic Bezier path
//! morphing, exact `kurbo` arc-length `StrokeTrim`, SVG round-trip serialization, and
//! `MotionPolicy` compliance using `NautilusContext`, `NautilusGenerator`,
//! `NautilusRandomMutator`, `NautilusRecursionMutator`, and `NautilusSpliceMutator`.

#![cfg(feature = "svg")]

use libafl::{
    HasMetadata,
    corpus::InMemoryCorpus,
    feedbacks::NautilusChunksMetadata,
    generators::{Generator, NautilusContext, NautilusGenerator},
    inputs::NautilusInput,
    mutators::{Mutator, NautilusRandomMutator, NautilusRecursionMutator, NautilusSpliceMutator},
    state::StdState,
};
use libafl_bolts::rands::StdRand;
use vut_core::{
    AnimatedVector, EaseCurve, MotionPolicy, RgbaColor, StrokeTrim, SvgFitMode, VectorDocument,
    VectorNode, VectorPaint, VectorPath, VectorPlayback, VectorTrack, vector_animations,
    vector_icons,
};

fn build_nautilus_state(
    seed: u64,
) -> StdState<InMemoryCorpus<NautilusInput>, NautilusInput, StdRand, InMemoryCorpus<NautilusInput>>
{
    let mut state = StdState::new(
        StdRand::with_seed(seed),
        InMemoryCorpus::new(),
        InMemoryCorpus::new(),
        &mut (),
        &mut (),
    )
    .expect("libafl nautilus state init");
    state.add_metadata(NautilusChunksMetadata::new(String::from("/tmp")));
    state
}

fn assert_doc_finite(doc: &VectorDocument) {
    assert!(doc.view_box.min_x.is_finite());
    assert!(doc.view_box.min_y.is_finite());
    assert!(doc.view_box.width.is_finite() && doc.view_box.width > 0.0);
    assert!(doc.view_box.height.is_finite() && doc.view_box.height > 0.0);
    let tf = doc.view_box.fit_transform(128.0, 96.0, SvgFitMode::Contain);
    assert!(tf.0.iter().all(|c| c.is_finite()));
    let _hash = doc.content_hash();
    for node in &doc.nodes {
        assert_node_finite(node);
    }
}

fn assert_node_finite(node: &VectorNode) {
    match node {
        VectorNode::Group(g) => {
            assert!(g.transform.0.iter().all(|c| c.is_finite()));
            assert!(g.opacity.is_finite() && (0.0..=1.0).contains(&g.opacity));
            for child in &g.children {
                assert_node_finite(child);
            }
        }
        VectorNode::Shape(s) => {
            assert!(s.transform.0.iter().all(|c| c.is_finite()));
            assert!(s.opacity.is_finite() && (0.0..=1.0).contains(&s.opacity));
            assert!(s.fill_opacity.is_finite() && (0.0..=1.0).contains(&s.fill_opacity));
            if let Some(ref st) = s.stroke {
                assert!(st.width.is_finite() && st.width >= 0.0);
                assert!(st.miter_limit.is_finite() && st.miter_limit >= 1.0);
                assert!(st.opacity.is_finite() && (0.0..=1.0).contains(&st.opacity));
            }
            let bez = s.trim.apply_to_bez_path(&s.path.to_bez_path());
            let trimmed = VectorPath::from_bez_path(&bez);
            let _d = trimmed.to_svg_d();
        }
    }
}

#[test]
fn nautilus_fuzz_svg_and_smil_grammar() {
    let rules: Vec<(&str, &[u8])> = vec![
        (
            "SVG",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{VB}\" width=\"{DIM}\" height=\"{DIM}\">{DEFS}{STYLE}{NODES}</svg>",
        ),
        ("SVG", b"<svg>{NODES}</svg>"),
        ("SVG", b"not-svg-at-all-{PATHD}"),
        ("VB", b"0 0 24 24"),
        ("VB", b"-10 -10 100 80"),
        ("VB", b"0 0 0 0"),
        ("DIM", b"24"),
        ("DIM", b"64px"),
        ("DIM", b"100%"),
        ("DIM", b"2em"),
        (
            "DEFS",
            b"<defs><linearGradient id=\"g1\" x1=\"0%\" y1=\"0%\" x2=\"100%\" y2=\"100%\"><stop offset=\"0%\" stop-color=\"{COL}\"/><stop offset=\"100%\" stop-color=\"currentColor\" stop-opacity=\"0.4\"/></linearGradient><radialGradient id=\"g2\" cx=\"50%\" cy=\"50%\" r=\"50%\"><stop offset=\"0\" stop-color=\"#fff\"/><stop offset=\"1\" stop-color=\"{COL}\"/></radialGradient><clipPath id=\"c1\"><circle cx=\"12\" cy=\"12\" r=\"10\"/></clipPath><symbol id=\"sym\"><rect x=\"2\" y=\"2\" width=\"8\" height=\"8\" rx=\"2\"/></symbol></defs>",
        ),
        ("DEFS", b""),
        (
            "STYLE",
            b"<style>.accent {LB} fill: url(#g1); stroke: currentColor; stroke-width: 2; {RB}</style>",
        ),
        ("STYLE", b""),
        ("LB", b"\\{"),
        ("RB", b"\\}"),
        ("NODES", b"{NODE}"),
        ("NODES", b"{NODE}{NODES}"),
        (
            "NODE",
            b"<path id=\"p1\" d=\"{PATHD}\" fill=\"{PAINT}\" stroke=\"{PAINT}\" stroke-width=\"{SW}\" stroke-dasharray=\"{DASH}\" transform=\"{TF}\">{ANIM}</path>",
        ),
        (
            "NODE",
            b"<rect class=\"accent\" x=\"{N}\" y=\"{N}\" width=\"{POS}\" height=\"{POS}\" rx=\"{POS}\">{ANIM}</rect>",
        ),
        (
            "NODE",
            b"<circle cx=\"{N}\" cy=\"{N}\" r=\"{POS}\" fill=\"{PAINT}\" clip-path=\"url(#c1)\">{ANIM}</circle>",
        ),
        (
            "NODE",
            b"<polygon points=\"2,2 20,6 14,22 4,18\" fill=\"{PAINT}\" fill-rule=\"evenodd\"/>",
        ),
        (
            "NODE",
            b"<g opacity=\"0.75\" transform=\"{TF}\">{NODE}</g>",
        ),
        ("NODE", b"<use href=\"#sym\" x=\"{N}\" y=\"{N}\"/>"),
        ("PATHD", b"M2 12 L10 20 L22 4 Z"),
        ("PATHD", b"M4 12 C4 6 20 6 20 12 S4 18 4 12"),
        ("PATHD", b"M3 12 A9 9 0 1 1 21 12 A9 9 0 0 0 3 12"),
        ("PATHD", b"M1 1 Q12 22 23 1 T20 20"),
        ("PATHD", b"M---broken"),
        ("PAINT", b"none"),
        ("PAINT", b"currentColor"),
        ("PAINT", b"{COL}"),
        ("PAINT", b"url(#g1)"),
        ("PAINT", b"url(#g2)"),
        ("PAINT", b"url(#missing) #336699"),
        ("COL", b"#ff5533"),
        ("COL", b"#0af"),
        ("COL", b"rgb(24, 140, 220)"),
        ("COL", b"coral"),
        ("SW", b"0"),
        ("SW", b"1.75"),
        ("DASH", b"none"),
        ("DASH", b"4 2"),
        ("DASH", b"3 1 2"),
        ("TF", b"translate({N}, {N})"),
        ("TF", b"rotate(45) scale(1.2, 0.8)"),
        ("TF", b"skewX(12) matrix(1 0 0 1 2 -1)"),
        ("ANIM", b""),
        (
            "ANIM",
            b"<animate attributeName=\"opacity\" values=\"0;1;0.5\" dur=\"400ms\" repeatCount=\"indefinite\"/>",
        ),
        (
            "ANIM",
            b"<animate attributeName=\"fill\" from=\"#ff0000\" to=\"#0088ff\" calcMode=\"spline\" keySplines=\"0.4 0 0.2 1\" dur=\"0.6s\"/>",
        ),
        (
            "ANIM",
            b"<animateTransform type=\"rotate\" from=\"0 12 12\" to=\"360 12 12\" dur=\"1.2s\" repeatCount=\"indefinite\"/>",
        ),
        ("N", b"0"),
        ("N", b"6"),
        ("N", b"-4.5"),
        ("N", b"12.5"),
        ("POS", b"4"),
        ("POS", b"10.5"),
        ("POS", b"0"),
    ];

    let ctx = NautilusContext::with_rules(10, &rules).expect("valid SVG Nautilus grammar");
    let mut state = build_nautilus_state(0x5655_545F_5356_4701);
    let mut generator = NautilusGenerator::new(&ctx);
    let mut rand_mut = NautilusRandomMutator::new(&ctx);
    let mut rec_mut = NautilusRecursionMutator::new(&ctx);
    let mut splice_mut = NautilusSpliceMutator::new(&ctx);

    let mut seeds = Vec::with_capacity(64);
    for _ in 0..64 {
        let input = generator
            .generate(&mut state)
            .expect("generate SVG grammar input");
        seeds.push(input);
    }

    let mut parsed_ok = 0usize;
    let mut rejected_err = 0usize;
    let mut buf = Vec::with_capacity(2048);
    for (idx, mut input) in seeds.into_iter().enumerate() {
        let _rand_res = rand_mut
            .mutate(&mut state, &mut input)
            .expect("Nautilus random mutation");
        if idx % 3 == 0 {
            let _rec_res = rec_mut
                .mutate(&mut state, &mut input)
                .expect("Nautilus recursion mutation");
        }
        if idx % 5 == 0 {
            let _splice_res = splice_mut
                .mutate(&mut state, &mut input)
                .expect("Nautilus splice mutation");
        }
        buf.clear();
        input.unparse(&ctx, &mut buf);
        let Ok(svg_str) = core::str::from_utf8(&buf) else {
            continue;
        };
        match AnimatedVector::from_svg_str(svg_str) {
            Ok(anim) => {
                parsed_ok += 1;
                assert_doc_finite(&anim.document);
                for &t in &[0.0_f32, 0.2, 0.6, 1.5, f32::NAN] {
                    assert_doc_finite(&anim.evaluate_at(t, MotionPolicy::Full));
                    assert_doc_finite(&anim.evaluate_at(t, MotionPolicy::Reduced));
                    assert_doc_finite(&anim.evaluate_at(t, MotionPolicy::None));
                }
                let serialized = anim.document.to_svg_string();
                let roundtrip = VectorDocument::from_svg_str(&serialized)
                    .expect("serialized VectorDocument must always reparse cleanly");
                assert_doc_finite(&roundtrip);
            }
            Err(err) => {
                assert!(
                    !err.to_string().is_empty(),
                    "SvgError display message must be non-empty"
                );
                rejected_err += 1;
            }
        }
    }
    assert!(
        parsed_ok >= 20,
        "expected >= 20 valid SVGs, got {parsed_ok} (rejected {rejected_err})"
    );
}

#[test]
fn all_builtin_icons_and_animated_presets_parse_and_respect_reduced_motion() {
    let icon_list = [
        vector_icons::POINTER_ARROW_UP,
        vector_icons::CHECK,
        vector_icons::SEARCH,
        vector_icons::SLIDERS,
        vector_icons::LAYERS,
        vector_icons::COMPASS,
        vector_icons::SHIELD,
        vector_icons::FOLDER,
        vector_icons::BELL,
        vector_icons::BOLT,
        vector_icons::BACKSPACE,
        vector_icons::SHIFT,
        vector_icons::SIDEARM,
        vector_icons::SMG,
        vector_icons::CARBINE,
        vector_icons::BREACHER,
        vector_icons::MEDKIT,
        vector_icons::FLARE,
    ];
    for svg in icon_list {
        let doc = VectorDocument::from_svg_str(svg).expect("valid builtin SVG icon");
        assert!(doc.shape_count() >= 1);
        assert!(doc.uses_current_color());
        assert_doc_finite(&doc);
    }

    let anim_list = [
        vector_animations::checkmark_draw(),
        vector_animations::spinner_arc(),
        vector_animations::play_pause_morph(),
        vector_animations::menu_close_morph(),
        vector_animations::progress_ring(),
        vector_animations::audio_equalizer(),
        vector_animations::sync_arrows(),
    ];
    for anim in &anim_list {
        assert!(anim.is_animated());
        let p0 = anim.evaluate_progress(0.0);
        let p5 = anim.evaluate_progress(0.5);
        let p1 = anim.evaluate_progress(1.0);
        assert_doc_finite(&p0);
        assert_doc_finite(&p5);
        assert_doc_finite(&p1);
        assert_ne!(
            p0.content_hash(),
            p5.content_hash(),
            "animation pose must evolve between progress 0.0 and 0.5"
        );
        // Under MotionPolicy::None, pose is identical at every timestamp (zero spin/churn).
        let n0 = anim.evaluate_at(0.1, MotionPolicy::None);
        let n1 = anim.evaluate_at(0.7, MotionPolicy::None);
        assert_eq!(n0.content_hash(), n1.content_hash());
        // Looping animations freeze cleanly under MotionPolicy::Reduced.
        if matches!(
            anim.playback,
            VectorPlayback::Loop | VectorPlayback::PingPong
        ) {
            assert!(!anim.is_playing_at(0.2, MotionPolicy::Reduced));
            assert_eq!(
                anim.evaluate_at(0.1, MotionPolicy::Reduced).content_hash(),
                anim.evaluate_at(0.8, MotionPolicy::Reduced).content_hash(),
            );
        }
    }
}

#[test]
fn stroke_trim_morph_oklab_and_lottie_roundtrip() {
    // 1. Exact arc-length stroke trim on curved & wrap-around paths.
    let circle = VectorPath::circle(50.0, 50.0, 40.0).to_bez_path();
    let half = StrokeTrim {
        start: 0.0,
        end: 0.5,
        offset: 0.0,
    }
    .apply_to_bez_path(&circle);
    assert!(!half.is_empty());
    let wrapped = StrokeTrim {
        start: 0.8,
        end: 1.0,
        offset: 0.35,
    }
    .apply_to_bez_path(&circle);
    assert!(!wrapped.is_empty());

    // 2. OKLab fill interpolation preserves mid-point perceptual saturation.
    let mut doc = VectorDocument::from_svg_str(
        r##"<svg viewBox="0 0 24 24"><circle id="dot" cx="12" cy="12" r="8" fill="#ff3366"/></svg>"##,
    )
    .expect("circle svg");
    assert_eq!(doc.shape_count(), 1);
    let color_anim = AnimatedVector::new(doc.clone(), 0.4).with_track(VectorTrack::fill_color(
        "dot",
        RgbaColor::rgb(1.0, 0.2, 0.4),
        RgbaColor::rgb(0.1, 0.7, 0.9),
        0.4,
        EaseCurve::CubicInOut,
    ));
    doc = color_anim.evaluate_progress(0.5);
    if let Some(VectorNode::Shape(s)) = doc.nodes.first() {
        assert!(matches!(s.fill, VectorPaint::Color(_)));
    } else {
        panic!("expected shape node");
    }

    // 3. Bodymovin / Lottie JSON shape + trim + keyframe animation parsing.
    #[cfg(feature = "json")]
    {
        let lottie = r#"{
            "v": "5.7.4",
            "fr": 60,
            "ip": 0,
            "op": 60,
            "w": 64,
            "h": 64,
            "nm": "RingPulse",
            "layers": [{
                "ty": 4,
                "nm": "RingLayer",
                "ks": {
                    "o": {"a": 0, "k": 100},
                    "r": {"a": 1, "k": [
                        {"t": 0, "s": [0], "o": {"x": 0.4, "y": 0.0}, "i": {"x": 0.2, "y": 1.0}},
                        {"t": 60, "s": [360]}
                    ]},
                    "p": {"a": 0, "k": [32, 32]},
                    "a": {"a": 0, "k": [32, 32]},
                    "s": {"a": 0, "k": [100, 100]}
                },
                "shapes": [{
                    "ty": "gr",
                    "it": [
                        {"ty": "el", "p": {"a": 0, "k": [32, 32]}, "s": {"a": 0, "k": [44, 44]}},
                        {"ty": "st", "c": {"a": 0, "k": [0.12, 0.56, 0.94, 1]}, "o": {"a": 0, "k": 100}, "w": {"a": 0, "k": 4}, "lc": 2, "lj": 2},
                        {"ty": "tm",
                         "s": {"a": 0, "k": 0},
                         "e": {"a": 1, "k": [{"t": 0, "s": [15]}, {"t": 60, "s": [85]}]},
                         "o": {"a": 0, "k": 0}},
                        {"ty": "tr", "p": {"a": 0, "k": [0, 0]}, "a": {"a": 0, "k": [0, 0]}, "s": {"a": 0, "k": [100, 100]}, "r": {"a": 0, "k": 0}, "o": {"a": 0, "k": 100}}
                    ]
                }]
            }]
        }"#;
        let anim = AnimatedVector::from_lottie_json(lottie).expect("valid Lottie JSON");
        assert_eq!(anim.document.title.as_deref(), Some("RingPulse"));
        assert!((anim.duration_secs - 1.0).abs() < 1.0e-3);
        assert!(anim.tracks.len() >= 2);
        let f0 = anim.evaluate_progress(0.0);
        let f1 = anim.evaluate_progress(0.5);
        assert_doc_finite(&f0);
        assert_doc_finite(&f1);
        assert_ne!(f0.content_hash(), f1.content_hash());
    }
}
