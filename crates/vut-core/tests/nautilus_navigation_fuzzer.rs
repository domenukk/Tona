//! `LibAFL` Nautilus context-free grammar fuzzing suite for `vut-core` navigation primitives.
//!
//! Exercises `RouteStack`, `MultiTabStacks`, `RouteCodec::decode_uri_path` / `encode_uri_path`,
//! `PageTransitionSpec::solve`, `EdgeBackSwipeRecognizer`, and `SplitBreakpointState` using
//! `NautilusContext`, `NautilusGenerator`, `NautilusRandomMutator`, `NautilusRecursionMutator`,
//! and `NautilusSpliceMutator` (zero ad-hoc PRNG loops).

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
    EdgeBackSwipeRecognizer, MultiTabStacks, NavigationActionKind, PageTransitionKind,
    PageTransitionSpec, PointerIdKey, RouteCodec, RouteStack, SplitBreakpointState,
    SplitLayoutMode, SpringSpec, TextDirection,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum FuzzRoute {
    Root,
    Library,
    Detail(u32),
    Sheet,
    Settings,
}

impl RouteCodec for FuzzRoute {
    fn to_route_segment(&self) -> String {
        match *self {
            Self::Root => String::from("root"),
            Self::Library => String::from("library"),
            Self::Detail(id) => format!("detail:{id}"),
            Self::Sheet => String::from("sheet"),
            Self::Settings => String::from("settings"),
        }
    }

    fn from_route_segment(segment: &str) -> Option<Self> {
        match segment {
            "root" => Some(Self::Root),
            "library" => Some(Self::Library),
            "sheet" => Some(Self::Sheet),
            "settings" => Some(Self::Settings),
            rest => rest
                .strip_prefix("detail:")
                .and_then(|s| match s.parse::<u32>() {
                    Ok(id) => Some(Self::Detail(id)),
                    Err(_parse_err) => None,
                }),
        }
    }
}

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

#[test]
fn nautilus_fuzz_route_uri_codec_and_deep_stacks() {
    let rules: Vec<(&str, &[u8])> = vec![
        ("URI", b"{LEAD}{PATH}{TRAIL}"),
        ("URI", b"@{NUM}|{LEAD}{PATH}{TRAIL}|{LEAD}{PATH}{TRAIL}"),
        ("URI", b"@{NUM}|{LEAD}{PATH}{TRAIL}"),
        ("URI", b"@|{PATH}"),
        ("LEAD", b"/"),
        ("LEAD", b"///"),
        ("LEAD", b""),
        ("TRAIL", b""),
        ("TRAIL", b"/"),
        ("TRAIL", b"//"),
        ("PATH", b"{SEG}"),
        ("PATH", b"{SEG}/{PATH}"),
        ("PATH", b"{SEG}//{PATH}"),
        ("SEG", b"root"),
        ("SEG", b"library"),
        ("SEG", b"sheet"),
        ("SEG", b"settings"),
        ("SEG", b"detail:{NUM}"),
        ("SEG", b"unknown_seg"),
        ("SEG", b"   "),
        ("NUM", b"0"),
        ("NUM", b"42"),
        ("NUM", b"4294967295"),
        ("NUM", b"99999999999999999999"),
        ("NUM", b"-1"),
        ("NUM", b"abc"),
    ];

    let ctx = NautilusContext::with_rules(14, &rules).expect("valid URI grammar");
    let mut generator = NautilusGenerator::new(&ctx);
    let mut rand_mut = NautilusRandomMutator::new(&ctx);
    let mut rec_mut = NautilusRecursionMutator::new(&ctx);
    let mut splice_mut = NautilusSpliceMutator::new(&ctx);
    let mut state = build_nautilus_state(0x5655_545f_4e41_5631);

    let mut raw = Vec::with_capacity(512);
    let mut decoded_ok = 0usize;
    let mut decoded_none = 0usize;

    for i in 0..600 {
        let mut input = generator.generate(&mut state).expect("nautilus generate");
        let _m1 = rand_mut
            .mutate(&mut state, &mut input)
            .expect("rand mutate");
        if i % 3 == 0 {
            let _m2 = rec_mut.mutate(&mut state, &mut input).expect("rec mutate");
        }
        if i % 5 == 0 {
            let _m3 = splice_mut
                .mutate(&mut state, &mut input)
                .expect("splice mutate");
        }

        raw.clear();
        input.unparse(&ctx, &mut raw);
        let Ok(uri_str) = core::str::from_utf8(&raw) else {
            continue;
        };

        if let Some(multi) = MultiTabStacks::<FuzzRoute>::decode_uri_state(uri_str) {
            assert!(multi.active_tab() < multi.tab_count());
            let canonical_multi = multi.encode_uri_state();
            let rt_multi = MultiTabStacks::<FuzzRoute>::decode_uri_state(&canonical_multi)
                .expect("encoded canonical multi-tab URI must always decode");
            assert_eq!(rt_multi.active_tab(), multi.active_tab());
            assert_eq!(rt_multi.tab_count(), multi.tab_count());
        }

        if let Some(stack) = RouteStack::<FuzzRoute>::decode_uri_path(uri_str) {
            decoded_ok += 1;
            assert!(stack.depth() >= 1);
            assert!(stack.depth() <= vut_core::DEFAULT_MAX_STACK_DEPTH);
            assert_eq!(stack.can_pop(), stack.depth() > 1);
            assert!(!stack.can_go_forward());

            let canonical = stack.encode_uri_path();
            let roundtrip = RouteStack::<FuzzRoute>::decode_uri_path(&canonical)
                .expect("encoded canonical URI must always decode");
            let orig_routes: Vec<&FuzzRoute> = stack.iter().map(|e| &e.route).collect();
            let rt_routes: Vec<&FuzzRoute> = roundtrip.iter().map(|e| &e.route).collect();
            assert_eq!(orig_routes, rt_routes);
        } else {
            decoded_none += 1;
        }
    }

    assert!(decoded_ok > 0, "expected valid fuzzed URI stacks");
    assert!(
        decoded_none > 0,
        "expected invalid fuzzed URIs cleanly rejected"
    );
}

#[test]
fn nautilus_fuzz_multitab_action_sequences_and_motion_solvers() {
    let rules: Vec<(&str, &[u8])> = vec![
        ("PROG", b"{CMD}"),
        ("PROG", b"{CMD}\n{PROG}"),
        ("CMD", b"PUSH {ROUTE}"),
        ("CMD", b"DEDUP {ROUTE}"),
        ("CMD", b"SHEET {ROUTE}"),
        ("CMD", b"POP"),
        ("CMD", b"ROOT"),
        ("CMD", b"DEPTH {DEPTH}"),
        ("CMD", b"FWD"),
        ("CMD", b"REPL {ROUTE}"),
        ("CMD", b"RESET {ROUTE}"),
        ("CMD", b"TAB {TAB} {RESEL}"),
        ("CMD", b"SPLIT {DIM}"),
        ("CMD", b"SOLVE {KIND} {ACT} {DIR} {DIM} {DIM}"),
        ("CMD", b"SWIPE {DIR} {DIM} {DIM} {DT}"),
        ("ROUTE", b"root"),
        ("ROUTE", b"library"),
        ("ROUTE", b"sheet"),
        ("ROUTE", b"detail:1"),
        ("ROUTE", b"detail:2"),
        ("DEPTH", b"0"),
        ("DEPTH", b"1"),
        ("DEPTH", b"2"),
        ("DEPTH", b"4"),
        ("DEPTH", b"99"),
        ("TAB", b"0"),
        ("TAB", b"1"),
        ("TAB", b"2"),
        ("TAB", b"9"),
        ("RESEL", b"0"),
        ("RESEL", b"1"),
        ("KIND", b"H"),
        ("KIND", b"V"),
        ("KIND", b"S"),
        ("KIND", b"C"),
        ("KIND", b"I"),
        ("ACT", b"INIT"),
        ("ACT", b"PUSH"),
        ("ACT", b"POP"),
        ("ACT", b"FWD"),
        ("ACT", b"REPL"),
        ("ACT", b"RESET"),
        ("ACT", b"TAB"),
        ("DIR", b"LTR"),
        ("DIR", b"RTL"),
        ("DIM", b"0.0"),
        ("DIM", b"-240.0"),
        ("DIM", b"12.0"),
        ("DIM", b"390.0"),
        ("DIM", b"716.0"),
        ("DIM", b"720.0"),
        ("DIM", b"724.0"),
        ("DIM", b"732.0"),
        ("DIM", b"1280.0"),
        ("DIM", b"1e30"),
        ("DIM", b"NaN"),
        ("DIM", b"inf"),
        ("DT", b"0.0"),
        ("DT", b"-0.016"),
        ("DT", b"0.016"),
        ("DT", b"NaN"),
    ];

    let ctx = NautilusContext::with_rules(16, &rules).expect("valid action grammar");
    let mut generator = NautilusGenerator::new(&ctx);
    let mut rand_mut = NautilusRandomMutator::new(&ctx);
    let mut rec_mut = NautilusRecursionMutator::new(&ctx);
    let mut splice_mut = NautilusSpliceMutator::new(&ctx);
    let mut state = build_nautilus_state(0x5655_545f_4e41_5632);

    let mut raw = Vec::with_capacity(1024);
    let mut executed_cmds = 0usize;

    for i in 0..500 {
        let mut input = generator.generate(&mut state).expect("nautilus generate");
        let _m1 = rand_mut
            .mutate(&mut state, &mut input)
            .expect("rand mutate");
        if i % 2 == 0 {
            let _m2 = rec_mut.mutate(&mut state, &mut input).expect("rec mutate");
        }
        if i % 4 == 0 {
            let _m3 = splice_mut
                .mutate(&mut state, &mut input)
                .expect("splice mutate");
        }

        raw.clear();
        input.unparse(&ctx, &mut raw);
        let Ok(script) = core::str::from_utf8(&raw) else {
            continue;
        };

        let max_depth = 6usize;
        let mut tabs =
            MultiTabStacks::new(FuzzRoute::Root, [FuzzRoute::Library, FuzzRoute::Settings])
                .with_max_depth(max_depth);
        let mut split_bp = SplitBreakpointState::new(720.0);
        let mut swipe = EdgeBackSwipeRecognizer::default();

        for line in script.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            let Some(&op) = parts.first() else {
                continue;
            };
            executed_cmds += 1;

            match op {
                "PUSH" => {
                    if let Some(r) = parts.get(1).and_then(|s| FuzzRoute::from_route_segment(s)) {
                        tabs.active_stack_mut().push(r);
                    }
                }
                "DEDUP" => {
                    if let Some(r) = parts.get(1).and_then(|s| FuzzRoute::from_route_segment(s)) {
                        let _tx = tabs.active_stack_mut().push_dedup(r);
                    }
                }
                "SHEET" => {
                    if let Some(r) = parts.get(1).and_then(|s| FuzzRoute::from_route_segment(s)) {
                        tabs.active_stack_mut()
                            .push_with_transition(r, PageTransitionSpec::vertical_sheet());
                    }
                }
                "POP" => {
                    let _tx = tabs.active_stack_mut().pop();
                }
                "ROOT" => {
                    let _tx = tabs.active_stack_mut().pop_to_root();
                }
                "DEPTH" => {
                    if let Some(Ok(d)) = parts.get(1).map(|s| s.parse::<usize>()) {
                        let _tx = tabs.active_stack_mut().pop_to_depth(d);
                    }
                }
                "FWD" => {
                    let _tx = tabs.active_stack_mut().go_forward();
                }
                "REPL" => {
                    if let Some(r) = parts.get(1).and_then(|s| FuzzRoute::from_route_segment(s)) {
                        tabs.active_stack_mut().replace(r);
                    }
                }
                "RESET" => {
                    if let Some(r) = parts.get(1).and_then(|s| FuzzRoute::from_route_segment(s)) {
                        tabs.active_stack_mut().reset(r);
                    }
                }
                "TAB" => {
                    if let (Some(Ok(idx)), Some(resel)) =
                        (parts.get(1).map(|s| s.parse::<usize>()), parts.get(2))
                    {
                        let _tx = tabs.select_tab(idx, *resel == "1");
                    }
                }
                "SPLIT" => {
                    if let Some(Ok(w)) = parts.get(1).map(|s| s.parse::<f32>()) {
                        let before = split_bp.mode;
                        let flipped = split_bp.update(w);
                        if w.is_finite() && (712.5..=727.5).contains(&w) {
                            assert!(
                                flipped.is_none(),
                                "SplitBreakpointState must never flip inside deadband: w={w}, before={before:?}"
                            );
                        }
                        if matches!(
                            split_bp.mode,
                            SplitLayoutMode::Stacked | SplitLayoutMode::SideBySide
                        ) {
                            assert!(split_bp.breakpoint_px.is_finite());
                        }
                    }
                }
                "SOLVE" => {
                    let kind = match parts.get(1).copied() {
                        Some("V") => PageTransitionKind::VerticalSheet,
                        Some("S") => PageTransitionKind::SharedAxisScale,
                        Some("C") => PageTransitionKind::Crossfade,
                        Some("I") => PageTransitionKind::Instant,
                        _ => PageTransitionKind::HorizontalSlide,
                    };
                    let act = match parts.get(2).copied() {
                        Some("INIT") => NavigationActionKind::Initial,
                        Some("POP") => NavigationActionKind::Pop,
                        Some("FWD") => NavigationActionKind::Forward,
                        Some("REPL") => NavigationActionKind::Replace,
                        Some("RESET") => NavigationActionKind::Reset,
                        Some("TAB") => NavigationActionKind::TabSwitch,
                        _ => NavigationActionKind::Push,
                    };
                    let dir = if parts.get(3).copied() == Some("RTL") {
                        TextDirection::Rtl
                    } else {
                        TextDirection::Ltr
                    };
                    let parse_f32_or = |idx: usize, fallback: f32| match parts
                        .get(idx)
                        .map(|s| s.parse::<f32>())
                    {
                        Some(Ok(v)) => v,
                        Some(Err(_parse_err)) => fallback,
                        None => fallback,
                    };
                    let w = parse_f32_or(4, f32::NAN);
                    let h = parse_f32_or(5, f32::INFINITY);
                    for keeps_underlay in [false, true] {
                        let spec = PageTransitionSpec {
                            kind,
                            spring: SpringSpec::SMOOTH,
                            keeps_underlay,
                        };
                        let vecs = spec.solve(act, dir, [w, h]);
                        assert!(vecs.incoming_offset[0].is_finite());
                        assert!(vecs.incoming_offset[1].is_finite());
                        assert!(vecs.outgoing_offset[0].is_finite());
                        assert!(vecs.outgoing_offset[1].is_finite());
                        assert!(vecs.incoming_scale.is_finite() && vecs.incoming_scale > 0.0);
                        assert!(vecs.outgoing_scale.is_finite() && vecs.outgoing_scale > 0.0);
                    }
                }
                "SWIPE" => {
                    let dir = if parts.get(1).copied() == Some("RTL") {
                        TextDirection::Rtl
                    } else {
                        TextDirection::Ltr
                    };
                    let parse_f32_or = |idx: usize, fallback: f32| match parts
                        .get(idx)
                        .map(|s| s.parse::<f32>())
                    {
                        Some(Ok(v)) => v,
                        Some(Err(_parse_err)) => fallback,
                        None => fallback,
                    };
                    let start_x = parse_f32_or(2, 10.0);
                    let dx = parse_f32_or(3, 80.0);
                    let dt = parse_f32_or(4, 0.016);
                    let ptr = PointerIdKey(1);
                    if swipe.try_begin(
                        ptr,
                        [start_x, 200.0],
                        [0.0, 0.0, 400.0, 800.0],
                        dir,
                        tabs.active_stack().can_pop(),
                    ) {
                        if let Some(p) = swipe.update_drag(ptr, [dx, 0.0], dt, dir) {
                            assert!(p.is_finite() && (0.0..=1.0).contains(&p));
                        }
                        let _out = swipe.end_drag(ptr);
                    }
                }
                _ => {}
            }

            // Global invariants across every tab + lossless multi-tab URI round-trip after every command!
            assert!(tabs.active_tab() < tabs.tab_count());
            let encoded_state = tabs.encode_uri_state();
            let decoded_state = MultiTabStacks::<FuzzRoute>::decode_uri_state(&encoded_state)
                .expect("MultiTabStacks::encode_uri_state must decode losslessly");
            assert_eq!(decoded_state.active_tab(), tabs.active_tab());
            assert_eq!(decoded_state.tab_count(), tabs.tab_count());
            for tab_idx in 0..tabs.tab_count() {
                let st = tabs.tab_stack(tab_idx).expect("tab exists");
                let dec_st = decoded_state
                    .tab_stack(tab_idx)
                    .expect("decoded tab exists");
                let st_routes: Vec<&FuzzRoute> = st.iter().map(|e| &e.route).collect();
                let dec_routes: Vec<&FuzzRoute> = dec_st.iter().map(|e| &e.route).collect();
                assert_eq!(st_routes, dec_routes);
                assert!(
                    (1..=max_depth).contains(&st.depth()),
                    "depth {} violated 1..={max_depth}",
                    st.depth()
                );
                assert!(
                    st.forward_len() < max_depth,
                    "forward_len {} violated < {max_depth}",
                    st.forward_len()
                );
                assert_eq!(st.can_pop(), st.depth() > 1);
                assert_eq!(st.can_go_forward(), st.forward_len() > 0);
            }
        }
    }

    assert!(
        executed_cmds > 1000,
        "expected >= 1000 fuzzed commands executed"
    );
}
