#[test]
fn derive_tests() {
    let t = trybuild::TestCases::new();
    t.pass("tests/ui/pass_named_fields.rs");
    t.compile_fail("tests/ui/fail_unnamed_fields.rs");
}
