//! Compile-fail tests for the `#[handler]` macro (receiver rules, lifestyle conflicts).

#[test]
fn ui() {
    // RustRover runs tests with `RUSTC_BOOTSTRAP=1` (it needs `-Z unstable-options`). That makes
    // proc-macro2 use nightly span joining, so diagnostics underline whole attributes instead of
    // their first token and no longer match the committed `.stderr` files. Drop it so trybuild
    // compiles the cases exactly as plain `cargo test` does.
    std::env::remove_var("RUSTC_BOOTSTRAP");
    let t = trybuild::TestCases::new();
    t.compile_fail("tests/ui/*.rs");
}
