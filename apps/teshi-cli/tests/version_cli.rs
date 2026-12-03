//! Integration coverage for the public CLI version output.

use std::process::Command;

#[test]
fn version_flag_prints_only_the_product_version() {
    let output = Command::new(env!("CARGO_BIN_EXE_teshi"))
        .arg("-V")
        .env_remove("CARGO")
        .env_remove("CARGO_MANIFEST_DIR")
        .output()
        .expect("run teshi -V");

    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).expect("version output is UTF-8"),
        format!("{}\n", teshi_core::version::version_info().display_string())
    );
    assert!(output.stderr.is_empty());
}

#[test]
fn version_flag_uses_cargo_run_startup_timestamp_when_launched_by_cargo() {
    let output = Command::new(env!("CARGO_BIN_EXE_teshi"))
        .arg("-V")
        .env("CARGO", "cargo")
        .env("CARGO_MANIFEST_DIR", env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run teshi -V under cargo");

    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).expect("version output is UTF-8");
    let rendered = stdout
        .strip_suffix('\n')
        .expect("version output ends with newline");
    let prefix = format!("{}-cargo-run-", env!("CARGO_PKG_VERSION"));
    let stamp = rendered
        .strip_prefix(&prefix)
        .unwrap_or_else(|| panic!("expected prefix {prefix}, got {rendered}"));
    let bytes = stamp.as_bytes();
    assert_eq!(bytes.len(), 18, "unexpected stamp length: {rendered}");
    assert_eq!(bytes[8], b'.', "expected dot in {rendered}");
    assert!(
        matches!(bytes[13], b'+' | b'-'),
        "expected offset sign in {rendered}"
    );
    assert!(
        bytes[..8].iter().all(u8::is_ascii_digit)
            && bytes[9..13].iter().all(u8::is_ascii_digit)
            && bytes[14..].iter().all(u8::is_ascii_digit),
        "expected digits in timestamp {rendered}"
    );
    assert!(output.stderr.is_empty());
}
