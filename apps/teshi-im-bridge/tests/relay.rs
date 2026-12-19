//! Full bridge process with two local fake endpoints.
#[test]
fn trusted_chat_restarts_approvals_and_redelivery() {
    let status = std::process::Command::new(if cfg!(windows) { "python" } else { "python3" })
        .args([
            "-I",
            "tests/relay.py",
            env!("CARGO_BIN_EXE_teshi-im-bridge"),
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .expect("start Python IM fixture");
    assert!(status.success());
}
