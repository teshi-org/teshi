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

#[test]
fn update_identity_prints_json_without_starting_bridge() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_teshi-im-bridge"))
        .arg("--update-identity")
        .output()
        .expect("run teshi-im-bridge --update-identity");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let identity: teshi_core::version::BuildIdentity =
        serde_json::from_slice(&output.stdout).expect("valid build identity JSON");
    assert_eq!(identity, teshi_core::version::build_identity());
}
