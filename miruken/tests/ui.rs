//! Compile-fail tests for the `#[handler]` macro's receiver rules.

#[test]
fn ui() {
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/ui/*.rs");
}
