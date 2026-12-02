//! Comprehensive test suite for ML.12:
//! Parse and evaluate the `live { }` block and live follow actions (`SPEC.md` §16, `TODO_TONALANG.md` §ML.12).

use tonalang::{
    ast::{FollowTarget, LiveBlock},
    compile,
    evaluator::{
        Evaluator,
        live::{LivePlaybackStatus, LiveStateMachine, LiveTransition},
    },
    types::ast::Statement,
};

#[test]
fn test_spec_live_block_ast_and_follow_action_parsing() {
    let script = r"
#intro 1bar { }
#verse 1bar { }
#build 1bar { }
#drop 1bar { }
#break 1bar { }
#outro 1bar { }
live {
    launch: 1bar
    #intro   then #verse
    #build   x2 then #drop
    #drop    x4 then #break
    #outro   then stop
}
";

    let res = compile(script);
    assert!(
        res.diagnostics.is_empty(),
        "Compilation diagnostics: {:?}",
        res.diagnostics
    );

    let live_stmt = res
        .ast
        .as_ref()
        .expect("Program AST should exist")
        .body
        .iter()
        .find_map(|s| match s {
            Statement::Live(lb) => Some(lb),
            _ => None,
        })
        .expect("Live block must exist in AST");

    assert!(!live_stmt.is_legacy_perform);
    let quant = live_stmt
        .launch_quantization
        .as_ref()
        .expect("Launch quantization must be present");
    assert_eq!(quant.value, 1.0);
    assert_eq!(quant.unit, "bar");
    assert_eq!(live_stmt.launch_quantization_beats(4.0), 4.0);

    assert_eq!(live_stmt.rows.len(), 4);

    // Row 0: #intro then #verse
    let r0 = &live_stmt.rows[0];
    assert_eq!(r0.section, "intro");
    assert_eq!(r0.repeats, 1);
    assert_eq!(r0.then, FollowTarget::Section(String::from("verse")));

    // Row 1: #build x2 then #drop
    let r1 = &live_stmt.rows[1];
    assert_eq!(r1.section, "build");
    assert_eq!(r1.repeats, 2);
    assert_eq!(r1.then, FollowTarget::Section(String::from("drop")));

    // Row 2: #drop x4 then #break
    let r2 = &live_stmt.rows[2];
    assert_eq!(r2.section, "drop");
    assert_eq!(r2.repeats, 4);
    assert_eq!(r2.then, FollowTarget::Section(String::from("break")));

    // Row 3: #outro then stop
    let r3 = &live_stmt.rows[3];
    assert_eq!(r3.section, "outro");
    assert_eq!(r3.repeats, 1);
    assert_eq!(r3.then, FollowTarget::Stop);
}

#[test]
fn test_perform_block_deprecated_alias_and_all_follow_targets() {
    let script = r"
#intro 1bar { }
#verse 1bar { }
#solo 1bar { }
#outro 1bar { }
perform {
    launch: 4bars
    #intro   then #verse
    #verse   then next
    #solo    then back
    #outro   then stop
}
";

    let res = compile(script);
    // Single-dialect enforcement emits a RemovedSpelling diagnostic for `perform { }`
    assert!(
        res.diagnostics.iter().any(|d| {
            d.code == Some(tonalang::types::DiagnosticCode::RemovedSpelling)
                && d.message.contains("'perform { }'")
        }),
        "Expected RemovedSpelling diagnostic for perform {{ }}, got: {:?}",
        res.diagnostics
    );

    let live_stmt = res
        .ast
        .as_ref()
        .expect("Program AST should exist")
        .body
        .iter()
        .find_map(|s| match s {
            Statement::Live(lb) => Some(lb),
            _ => None,
        })
        .expect("Live block must exist in AST");

    assert!(live_stmt.is_legacy_perform);
    let quant = live_stmt
        .launch_quantization
        .as_ref()
        .expect("Launch quantization must be present");
    assert_eq!(quant.value, 4.0);
    assert_eq!(quant.unit, "bars");
    assert_eq!(live_stmt.launch_quantization_beats(4.0), 16.0);

    assert_eq!(live_stmt.rows.len(), 4);
    assert_eq!(
        live_stmt.rows[0].then,
        FollowTarget::Section(String::from("verse"))
    );
    assert_eq!(live_stmt.rows[1].then, FollowTarget::Next);
    assert_eq!(live_stmt.rows[2].then, FollowTarget::Back);
    assert_eq!(live_stmt.rows[3].then, FollowTarget::Stop);
}

#[test]
fn test_launch_quantization_settings() {
    // 1bar
    let s1 = r#"#intro 1bar { }
live { launch: 1bar
 #intro then stop
 }"#;
    let b1 = compile(s1)
        .ast
        .unwrap()
        .body
        .into_iter()
        .find_map(|s| match s {
            Statement::Live(lb) => Some(lb),
            _ => None,
        })
        .unwrap();
    assert_eq!(b1.launch_quantization_beats(4.0), 4.0);

    // 4bars
    let s2 = r#"#intro 1bar { }
live { launch: 4bars
 #intro then stop
 }"#;
    let b2 = compile(s2)
        .ast
        .unwrap()
        .body
        .into_iter()
        .find_map(|s| match s {
            Statement::Live(lb) => Some(lb),
            _ => None,
        })
        .unwrap();
    assert_eq!(b2.launch_quantization_beats(4.0), 16.0);

    // 1beat
    let s3 = r#"#intro 1bar { }
live { launch: 1beat
 #intro then stop
 }"#;
    let b3 = compile(s3)
        .ast
        .unwrap()
        .body
        .into_iter()
        .find_map(|s| match s {
            Statement::Live(lb) => Some(lb),
            _ => None,
        })
        .unwrap();
    assert_eq!(b3.launch_quantization_beats(4.0), 1.0);

    // 0 (immediate)
    let s4 = r#"#intro 1bar { }
live { launch: 0
 #intro then stop
 }"#;
    let b4 = compile(s4)
        .ast
        .unwrap()
        .body
        .into_iter()
        .find_map(|s| match s {
            Statement::Live(lb) => Some(lb),
            _ => None,
        })
        .unwrap();
    assert_eq!(b4.launch_quantization_beats(4.0), 0.0);

    // Default when omitted: 1bar
    let s5 = r#"#intro 1bar { }
live {
 #intro then stop
 }"#;
    let b5 = compile(s5)
        .ast
        .unwrap()
        .body
        .into_iter()
        .find_map(|s| match s {
            Statement::Live(lb) => Some(lb),
            _ => None,
        })
        .unwrap();
    assert_eq!(b5.launch_quantization, None);
    assert_eq!(b5.launch_quantization_beats(4.0), 4.0);
}

#[test]
fn test_live_follow_action_state_transition_progression() {
    let script = r"
#intro 1bar { }
#verse 1bar { }
#chorus 1bar { }
#break 1bar { }
#next_one 1bar { }
#outro 1bar { }
#solo 1bar { }
live {
    launch: 1bar
    #intro   then #verse
    #verse   then #chorus
    #chorus  x2 then #break
    #break   then #chorus
    #outro   then stop
    #solo    then back
    #next_one then next
}
";

    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

    let block: LiveBlock = res
        .ast
        .unwrap()
        .body
        .into_iter()
        .find_map(|s| match s {
            Statement::Live(lb) => Some(lb),
            _ => None,
        })
        .unwrap();

    let declared_sections = vec![
        String::from("intro"),
        String::from("verse"),
        String::from("chorus"),
        String::from("break"),
        String::from("next_one"),
        String::from("outro"),
        String::from("solo"),
    ];

    let mut sm = LiveStateMachine::new(block, declared_sections);
    assert_eq!(sm.status, LivePlaybackStatus::Stopped);
    assert_eq!(sm.launch_quantization_beats(), 4.0);

    // 1. Test #chorus x2 then #break
    sm.launch_section("chorus");
    assert_eq!(
        sm.status,
        LivePlaybackStatus::PlayingSection(String::from("chorus"))
    );
    assert_eq!(sm.active_section.as_deref(), Some("chorus"));

    // Iteration 1 of chorus
    let t1 = sm.on_section_iteration_end();
    assert_eq!(
        t1,
        LiveTransition::Repeat {
            section: String::from("chorus"),
            current_repeat: 1,
            total_repeats: 2,
        }
    );
    assert_eq!(sm.active_section.as_deref(), Some("chorus"));

    // Iteration 2 of chorus -> triggers then #break
    let t2 = sm.on_section_iteration_end();
    assert_eq!(t2, LiveTransition::LaunchSection(String::from("break")));
    assert_eq!(sm.active_section.as_deref(), Some("break"));

    // Break has x1 (implicit) then #chorus
    let t3 = sm.on_section_iteration_end();
    assert_eq!(t3, LiveTransition::LaunchSection(String::from("chorus")));
    assert_eq!(sm.active_section.as_deref(), Some("chorus"));

    // 2. Test #outro then stop
    sm.launch_section("outro");
    let t_stop = sm.on_section_iteration_end();
    assert_eq!(t_stop, LiveTransition::Stop);
    assert_eq!(sm.status, LivePlaybackStatus::Stopped);
    assert_eq!(sm.active_section, None);

    // 3. Test #solo then back (return to arrangement timeline)
    sm.launch_section("solo");
    let t_back = sm.on_section_iteration_end();
    assert_eq!(t_back, LiveTransition::ReturnToArrangement);
    assert_eq!(sm.status, LivePlaybackStatus::TimelineArrangement);
    assert_eq!(sm.active_section, None);

    // 4. Test #next_one then next (next section in declaration order is outro)
    sm.launch_section("next_one");
    let t_next = sm.on_section_iteration_end();
    assert_eq!(t_next, LiveTransition::LaunchSection(String::from("outro")));
    assert_eq!(sm.active_section.as_deref(), Some("outro"));

    // 5. Test section without follow row (loops infinitely)
    sm.launch_section("unlisted_bridge");
    let t_loop = sm.on_section_iteration_end();
    assert_eq!(
        t_loop,
        LiveTransition::Loop(String::from("unlisted_bridge"))
    );
    assert_eq!(sm.active_section.as_deref(), Some("unlisted_bridge"));
}

#[test]
fn test_evaluator_integration_with_live_block() {
    let script = r"
bpm: 120
#intro 4bars {
    kick = Drum(#kick)
}
#verse 8bars {
    kick = Drum(#kick)
}
live {
    launch: 1bar
    #intro then #verse
    #verse then stop
}
";

    let mut evaluator = Evaluator::new();
    let res = compile(script);
    assert!(res.diagnostics.is_empty(), "{:?}", res.diagnostics);

    let prog = res.ast.unwrap();
    evaluator.compile(&prog);

    assert!(evaluator.live_block().is_some());
    let mut sm = evaluator
        .live_state_machine()
        .expect("Evaluator should provide LiveStateMachine");

    sm.launch_section("intro");
    let t1 = sm.on_section_iteration_end();
    assert_eq!(t1, LiveTransition::LaunchSection(String::from("verse")));
    let t2 = sm.on_section_iteration_end();
    assert_eq!(t2, LiveTransition::Stop);
}
