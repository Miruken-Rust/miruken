//! Compile-fail tests for the `#[handler]` macro (receiver rules, lifestyle conflicts).

#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/ui/*.rs");
}
