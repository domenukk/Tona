use alloc::{boxed::Box, string::ToString, vec};

use super::*;
use crate::types::{SourceLocation, UseItem};

#[test]
fn test_environment_basic_get_set() {
    let mut env = Environment::new();
    env.set("tempo".to_string(), RuntimeValue::Number(128.0));
    assert_eq!(env.get("tempo"), Some(&RuntimeValue::Number(128.0)));
    assert!(env.contains("tempo"));
    assert_eq!(env.remove("tempo"), Some(RuntimeValue::Number(128.0)));
    assert!(!env.contains("tempo"));
}

#[test]
fn test_environment_symbol_aliases_normalization() {
    let mut env = Environment::new();
    env.set_alias("#canonical", ":alias1");
    env.set_alias("canonical", "#alias2");
    assert_eq!(env.resolve_symbol("#alias1"), "canonical");
    assert_eq!(env.resolve_symbol(":alias2"), "canonical");
    assert_eq!(env.resolve_symbol("alias1"), "canonical");
    assert_eq!(env.resolve_symbol("canonical"), "canonical");
}

#[test]
fn test_environment_transitive_symbol_alias_resolution() {
    let mut env = Environment::new();
    // #c -> #b -> #a -> canonical
    env.set_alias("canonical", "a");
    env.set_alias("a", "b");
    env.set_alias("b", "c");
    assert_eq!(env.resolve_symbol("#c"), "canonical");
    assert_eq!(env.resolve_symbol("c"), "canonical");
    assert_eq!(env.resolve_symbol(":b"), "canonical");
}

#[test]
fn test_environment_alias_cycle_guard() {
    let mut env = Environment::new();
    // Cycle: a -> b -> a
    env.set_alias("b", "a");
    env.set_alias("a", "b");
    // Should not panic or infinite loop, returns within 16 hops
    let res = env.resolve_symbol("a");
    assert!(res == "a" || res == "b");
}

#[test]
fn test_environment_sample_packs() {
    let mut env = Environment::new();
    env.register_sample_pack(
        "hiphop_kit".to_string(),
        "https://example.com/pack.tar.gz".to_string(),
    );
    assert_eq!(
        env.sample_packs().get("hiphop_kit"),
        Some(&"https://example.com/pack.tar.gz".to_string())
    );
}

#[test]
fn test_environment_import_all_and_selected() {
    let mut source = Environment::new();
    source.set("foo".to_string(), RuntimeValue::Number(1.0));
    source.set("bar".to_string(), RuntimeValue::Number(2.0));
    source.set_alias("canonical", "alias");

    let mut dest_all = Environment::new();
    dest_all.import_all(&source);
    assert_eq!(dest_all.get("foo"), Some(&RuntimeValue::Number(1.0)));
    assert_eq!(dest_all.get("bar"), Some(&RuntimeValue::Number(2.0)));
    assert_eq!(dest_all.resolve_symbol("alias"), "canonical");

    let mut dest_sel = Environment::new();
    let items = [
        UseItem {
            name: "foo".to_string(),
            alias: Some("renamed_foo".to_string()),
            loc: SourceLocation::default(),
        },
        UseItem {
            name: "missing".to_string(),
            alias: None,
            loc: SourceLocation::default(),
        },
    ];
    dest_sel.import_selected(&source, &items);
    assert_eq!(
        dest_sel.get("renamed_foo"),
        Some(&RuntimeValue::Number(1.0))
    );
    assert!(!dest_sel.contains("foo"));
    assert!(!dest_sel.contains("bar"));
    assert!(!dest_sel.contains("missing"));
}

#[test]
fn test_runtime_value_module_truthy_str_json() {
    let mut mod_env = Environment::new();
    mod_env.set("sub".to_string(), RuntimeValue::Number(42.0));
    let module_val = RuntimeValue::Module(Box::new(mod_env));
    assert!(module_val.is_truthy());
    assert_eq!(module_val.as_str(), "<module>");
    let json_val = module_val.to_json_val();
    assert_eq!(json_val["sub"], 42.0);
}

#[test]
fn test_values_are_equal_comprehensive() {
    // Booleans
    assert!(values_are_equal(
        &RuntimeValue::Bool(true),
        &RuntimeValue::Bool(true)
    ));
    assert!(!values_are_equal(
        &RuntimeValue::Bool(true),
        &RuntimeValue::Bool(false)
    ));

    // Numbers
    assert!(values_are_equal(
        &RuntimeValue::Number(42.0),
        &RuntimeValue::Number(42.000_000_1)
    ));
    assert!(!values_are_equal(
        &RuntimeValue::Number(42.0),
        &RuntimeValue::Number(43.0)
    ));

    // Strings
    assert!(values_are_equal(
        &RuntimeValue::Str("hello".to_string()),
        &RuntimeValue::Str("hello".to_string())
    ));
    assert!(!values_are_equal(
        &RuntimeValue::Str("hello".to_string()),
        &RuntimeValue::Str("world".to_string())
    ));

    // Notes and enharmonics
    assert!(values_are_equal(
        &RuntimeValue::Str("C#4".to_string()),
        &RuntimeValue::Str("Db4".to_string())
    ));
    assert!(values_are_equal(
        &RuntimeValue::Str("C4".to_string()),
        &RuntimeValue::Number(60.0)
    ));
    assert!(!values_are_equal(
        &RuntimeValue::Str("C4".to_string()),
        &RuntimeValue::Str("D4".to_string())
    ));

    // Cross-type mismatch
    assert!(!values_are_equal(
        &RuntimeValue::Bool(false),
        &RuntimeValue::Str("false".to_string())
    ));
    assert!(!values_are_equal(
        &RuntimeValue::Number(0.0),
        &RuntimeValue::Bool(false)
    ));

    // Arrays
    let arr1 = RuntimeValue::Array(vec![
        RuntimeValue::Number(1.0),
        RuntimeValue::Str("C4".to_string()),
    ]);
    let arr2 = RuntimeValue::Array(vec![RuntimeValue::Number(1.0), RuntimeValue::Number(60.0)]);
    let arr3 = RuntimeValue::Array(vec![RuntimeValue::Number(1.0)]);
    assert!(values_are_equal(&arr1, &arr2));
    assert!(!values_are_equal(&arr1, &arr3));
}

#[test]
fn test_eval_time_signature_expr_arbitrary_fractions() {
    for (src, expected_bpb) in [
        (
            "meter: 4/4\nkick = Drum(#kick)\n#a 1bar { kick [x _ _ _] }\n",
            4.0,
        ),
        (
            "meter: 11/8\nkick = Drum(#kick)\n#a 1bar { kick [x _ _ _] }\n",
            5.5,
        ),
        (
            "meter: 9/8\nkick = Drum(#kick)\n#a 1bar { kick [x _ _ _] }\n",
            4.5,
        ),
        (
            "meter: 5/8\nkick = Drum(#kick)\n#a 1bar { kick [x _ _ _] }\n",
            2.5,
        ),
        (
            "meter: 13/8\nkick = Drum(#kick)\n#a 1bar { kick [x _ _ _] }\n",
            6.5,
        ),
    ] {
        let compiled = crate::compile(src)
            .graph
            .expect("meter script should compile");
        assert_eq!(
            compiled.sections.get("a").copied(),
            Some((0.0, expected_bpb)),
            "expected section #a 1.bars = {expected_bpb} beats for {src:?}"
        );
        assert!(
            (compiled.loop_length_beats - expected_bpb).abs() < 1e-6,
            "expected 1 bar = {expected_bpb} loop_length_beats, got {}",
            compiled.loop_length_beats
        );
    }
}

#[test]
fn test_environment_child_scope_chain_get_mut_and_remove() {
    let mut root = Environment::new();
    root.set("outer".to_string(), RuntimeValue::Number(10.0));
    root.set("shadow".to_string(), RuntimeValue::Number(20.0));

    Environment::reset_perf_counters();
    let mut child = root.child_scope();
    child.set("shadow".to_string(), RuntimeValue::Number(99.0));
    assert_eq!(Environment::cloned_binding_entries(), 0);
    assert_eq!(child.get("shadow"), Some(&RuntimeValue::Number(99.0)));
    assert_eq!(child.get("outer"), Some(&RuntimeValue::Number(10.0)));
    assert!(root.is_binding_read("outer"));
    assert!(!root.is_binding_read("shadow"));

    if let Some(v) = child.get_mut("outer") {
        *v = RuntimeValue::Number(42.0);
    }
    assert_eq!(child.get("outer"), Some(&RuntimeValue::Number(42.0)));
    assert_eq!(root.get("outer"), Some(&RuntimeValue::Number(10.0)));
    assert_eq!(child.remove("outer"), Some(RuntimeValue::Number(42.0)));
    assert!(!child.contains("outer"));
}
