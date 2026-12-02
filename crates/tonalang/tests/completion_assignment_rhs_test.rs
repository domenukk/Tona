//! Value-position completion: typing `name = ` must offer every insertable module constructor.

use tonalang::{
    completion::get_completions_at, lens::get_touch_completions, types::CompletionItem,
};

/// Completion kind assigned to `ModuleRegistry` constructors.
const MODULE_KIND: &str = "module";
/// Completion kind assigned to language keywords (only offered outside value positions).
const KEYWORD_KIND: &str = "keyword";
/// Constructors every assignment right-hand side must offer (user-facing spellings).
const REQUIRED_CONSTRUCTORS: [&str; 4] = ["PolySynth", "Drum", "Sample", "Reverb"];
/// Constructor spellings removed by SPEC Appendix B that must never be suggested.
const REMOVED_CONSTRUCTORS: [&str; 3] = ["DrumMachine", "Sampler", "Oscillator"];
/// Binding name typed on the left-hand side in these tests.
const LHS_NAME: &str = "test";

fn labels(items: &[CompletionItem]) -> Vec<&str> {
    items.iter().map(|item| item.label.as_str()).collect()
}

fn completions_at_end(source: &str) -> Vec<CompletionItem> {
    let line_count = source.split('\n').count();
    let last_line = source.rsplit('\n').next().unwrap_or(source);
    get_completions_at(source, line_count, last_line.len())
}

fn assert_offers_all_constructors(items: &[CompletionItem]) {
    let offered = labels(items);
    for ctor in REQUIRED_CONSTRUCTORS {
        assert!(offered.contains(&ctor), "missing `{ctor}` in {offered:?}");
    }
    for removed in REMOVED_CONSTRUCTORS {
        assert!(
            !offered.contains(&removed),
            "removed spelling `{removed}` offered"
        );
    }
    assert!(
        !offered.contains(&LHS_NAME),
        "half-typed binding `{LHS_NAME}` offered"
    );
}

#[test]
fn assignment_rhs_offers_module_constructors_first() {
    let items = completions_at_end(
        r#"bpm: 120
test = "#,
    );
    assert_offers_all_constructors(&items);
    let first = items
        .first()
        .expect("assignment RHS completions must not be empty");
    assert_eq!(
        first.kind, MODULE_KIND,
        "first item {first:?} must be a module"
    );
    let first_non_module = items.iter().position(|item| item.kind != MODULE_KIND);
    let last_module = items.iter().rposition(|item| item.kind == MODULE_KIND);
    if let (Some(non_module), Some(module)) = (first_non_module, last_module) {
        assert!(
            module < non_module,
            "modules must precede other kinds: {:?}",
            labels(&items)
        );
    }
}

#[test]
fn assignment_rhs_offers_every_registry_module() {
    let items = completions_at_end("test = ");
    let module_count = items.iter().filter(|item| item.kind == MODULE_KIND).count();
    let registry = tonalang::audio_engine_bridge::module_registry();
    let removed_registry_names = registry
        .get_registered_names()
        .into_iter()
        .filter(|name| REMOVED_CONSTRUCTORS.contains(name))
        .count();
    assert!(
        module_count >= registry.get_registered_names().len() - removed_registry_names,
        "expected all registry modules, got {module_count}"
    );
}

#[test]
fn assignment_rhs_prefix_ranks_poly_synth_first() {
    let items = completions_at_end("test = Po");
    assert_eq!(
        items.first().map(|item| item.label.as_str()),
        Some("PolySynth")
    );
}

#[test]
fn assignment_rhs_with_let_keyword_offers_modules() {
    let items = completions_at_end("let test = ");
    assert_offers_all_constructors(&items);
}

#[test]
fn assignment_rhs_offers_other_in_scope_bindings_after_modules() {
    let items = completions_at_end(
        r#"lead = PolySynth()
test = "#,
    );
    let offered = labels(&items);
    assert!(
        offered.contains(&"lead"),
        "in-scope binding missing: {offered:?}"
    );
    let lead_index = offered.iter().position(|label| *label == "lead");
    let poly_index = offered.iter().position(|label| *label == "PolySynth");
    assert!(
        poly_index < lead_index,
        "modules must precede bindings: {offered:?}"
    );
}

#[test]
fn equality_comparison_is_not_an_assignment_rhs() {
    let items = completions_at_end("test == ");
    assert!(
        items.iter().any(|item| item.kind == KEYWORD_KIND),
        "`==` must keep the general context (keywords included): {:?}",
        labels(&items)
    );
}

#[test]
fn non_ascii_before_cursor_does_not_panic_and_offers_modules() {
    let source = r#"// —
test = "#;
    let items = completions_at_end(source);
    assert_offers_all_constructors(&items);
    // A column landing inside the multi-byte em dash must be floored, not panic.
    let mid_char_column = "// ".len() + 1;
    let comment_items = get_completions_at(source, 1, mid_char_column);
    assert!(labels(&comment_items).iter().all(|label| !label.is_empty()));
}

#[test]
fn touch_completions_accept_utf8_byte_offsets() {
    let source = r#"// — ünïcödé
test = "#;
    let items = get_touch_completions(source, source.len());
    assert_offers_all_constructors(&items);
    let first = items.first().expect("touch completions must not be empty");
    assert_eq!(first.kind, MODULE_KIND);
}

#[test]
fn touch_completions_floor_offsets_inside_multibyte_chars() {
    let source = r#"// —
test = "#;
    let inside_em_dash = "// ".len() + 1;
    let items = get_touch_completions(source, inside_em_dash);
    assert!(items.iter().all(|item| !item.label.is_empty()));
}

#[test]
fn multibyte_separators_at_end_of_prefix_do_not_panic_in_any_extractor() {
    for snippet in [
        "// —",
        "// ·",
        "// 🎵",
        "—.",
        "—PolySynth().",
        "—[",
        "—Drum[",
        "—(",
        "—PolySynth(",
        r#"let café_pad = PolySynth()
pol"#,
    ] {
        let items = completions_at_end(snippet);
        assert!(
            items.iter().all(|item| !item.label.is_empty()),
            "unexpected empty label for `{snippet}`"
        );
        let touch_items = get_touch_completions(snippet, snippet.len());
        assert!(
            touch_items.iter().all(|item| !item.label.is_empty()),
            "unexpected empty touch label for `{snippet}`"
        );
    }
}

#[test]
fn call_arg_completion_masks_parens_brackets_commas_and_colons_inside_string_literals() {
    // 1. Unbalanced `)` / `(` and escaped quotes inside `"..."` or `'...'` must not break call detection.
    for call_prefix in [
        "Sample(\"hello (world)\", ",
        "Sample(\"hello ) world\", ",
        "Sample(\"hello (world\", ",
        "Sample('single ) quote', ",
        "Sample('single (quote', ",
        "Sample(\"escaped \\\" ) quote\", ",
        "Sample('escaped \\' ) quote', ",
        "Sample(\"trailingslash\\\\\", ",
        "Voice(\"hello (world)\", ",
        "Voice(\"hello ) world\", ",
    ] {
        let items = completions_at_end(call_prefix);
        assert!(
            items.iter().any(|item| item.kind == "parameter"),
            "Expected parameter completions inside `{call_prefix}`, got {:?}",
            labels(&items)
        );
        assert!(
            !items.iter().any(|item| item.kind == KEYWORD_KIND),
            "Enclosing call `{call_prefix}` must stay scoped to call arguments, got {:?}",
            labels(&items)
        );
    }

    // 2. `key: value` substrings inside quoted strings must NOT mark parameters as already supplied.
    for quoted_colon_prefix in [
        "Sample(\"a:b, gain: 0.5\", ",
        "Sample('x, gain: 0.5, pitch: 2', ",
        "Voice(\"tag, gain: 1, cutoff: 800\", ",
    ] {
        let items = completions_at_end(quoted_colon_prefix);
        let offered = labels(&items);
        assert!(
            offered.contains(&"gain:"),
            "`gain:` inside string literal must not suppress `gain:` completion in `{quoted_colon_prefix}`: {offered:?}"
        );
    }

    // 3. Unmatched `[` inside a closed string literal must NOT falsely enter `[...]` bracket mode.
    for quoted_bracket_prefix in ["Sample(\"kick [1\", ", "Sample('hat [open', "] {
        let items = completions_at_end(quoted_bracket_prefix);
        assert!(
            items.iter().any(|item| item.kind == "parameter"),
            "`[` inside closed string `{quoted_bracket_prefix}` must keep call-arg parameter completions, got {:?}",
            labels(&items)
        );
    }

    // 4. Cursor inside an unclosed string literal must NOT activate call-arg `key:` or `[...]` bracket mode.
    for unclosed_string_prefix in [
        "Sample(\"unclosed ",
        "Sample('unclosed ",
        "Sample(\"unclosed [ ",
    ] {
        let items = completions_at_end(unclosed_string_prefix);
        assert!(
            !items.iter().any(|item| item.label.ends_with(':')),
            "Unclosed string `{unclosed_string_prefix}` must not offer call-arg `parameter:` keys: {:?}",
            labels(&items)
        );
        assert!(
            items.iter().any(|item| item.kind == KEYWORD_KIND),
            "Unclosed string `{unclosed_string_prefix}` must not enter bracket or call-arg scope: {:?}",
            labels(&items)
        );
    }
}
