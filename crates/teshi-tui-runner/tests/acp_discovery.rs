//! Real PTY coverage for passive chat and explicitly requested ACP startup.
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use teshi_tui_runner::{Launch, Terminal};

#[test]
#[ignore = "requires TESHI_SELF_TEST_BIN and TESHI_ACP_DISCOVERY_ARTIFACTS"]
fn restored_agent_stays_disconnected_until_explicit_startup() {
    for cols in [100, 64, 40] {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let store = root.path().join("acp");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&store).unwrap();
        fs::write(project.join("sample.feature"), "Feature: Discovery\n").unwrap();
        let provider = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/lazy_start_acp.py")
            .canonicalize()
            .unwrap();
        let trace = root.path().join("acp-trace.jsonl");
        fs::write(store.join("installed.json"), serde_json::to_vec(&serde_json::json!([
            {"id":"fixture", "name":"Fixture", "program": if cfg!(windows) {"python"} else {"python3"}, "args":[provider,trace,"ok"], "env":{}}
        ])).unwrap()).unwrap();
        let canonical_project = dunce::canonicalize(&project).unwrap();
        let selection_key = sha256_hex(canonical_project.as_os_str().as_encoded_bytes());
        let selection_dir = store.join("directory-selections");
        fs::create_dir_all(&selection_dir).unwrap();
        fs::write(
            selection_dir.join(format!("{selection_key}.json")),
            r#"{"backend":"acp","agent_id":"fixture"}"#,
        )
        .unwrap();
        let mut env: Vec<(String, String)> = [
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "TESHI_APP_DATA_DIR",
            "TESHI_SESSION_DIR",
        ]
        .into_iter()
        .map(|key| {
            (
                key.into(),
                root.path().join(key).to_string_lossy().into_owned(),
            )
        })
        .collect();
        env.push((
            "TESHI_ACP_STORE_DIR".into(),
            store.to_string_lossy().into_owned(),
        ));
        let terminal = Terminal::launch(Launch {
            program: fs::canonicalize(std::env::var("TESHI_SELF_TEST_BIN").unwrap())
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            args: vec![
                "--recursive".into(),
                project.to_string_lossy().into_owned(),
                "--requirements-root".into(),
                root.path()
                    .join("requirements")
                    .to_string_lossy()
                    .into_owned(),
            ],
            cwd: Some(project.to_string_lossy().into_owned()),
            env,
            cols,
            rows: 24,
        })
        .unwrap();
        // Connected ACP settings is a monochrome gear pinned to the right edge
        // of the left composer content, not the footer `Settings [F10]` label
        // and not the old right-side `Settings ▾` chip.
        let settings = "⚙";
        terminal.expect_text("sample", true, 10000).unwrap();
        terminal.key("3").unwrap();
        if cols < 92 {
            terminal.click_text("‹ Chat", 5000).unwrap();
        }
        terminal.expect_text("Not connected", true, 5000).unwrap();
        let output = PathBuf::from(std::env::var("TESHI_ACP_DISCOVERY_ARTIFACTS").unwrap())
            .join(cols.to_string());
        fs::create_dir_all(&output).unwrap();
        fs::write(output.join("disconnected.txt"), terminal.screen().unwrap()).unwrap();
        for _ in 0..3 {
            terminal.key("1").unwrap();
            terminal.key("3").unwrap();
            terminal.resize(cols + 2, 25).unwrap();
            terminal.resize(cols, 24).unwrap();
        }
        std::thread::sleep(Duration::from_millis(400));
        assert!(!trace.exists(), "browsing must not spawn an ACP process");
        if cols == 64 {
            // The composer's prompt glyph; the metrics sit in the meta strip above it.
            terminal.click_text("›", 2000).unwrap();
        } else {
            terminal
                .key(if cols == 40 { "i" } else { "Enter" })
                .unwrap();
        }
        // Narrow toolbars collapse discovery to ⋯, and a fast fixture can
        // reach the connected gear before "Loading" is sampled. Wait for an
        // observable frame transition from the exact matched loading snapshot
        // instead of sleeping a fixed interval so scheduler jitter or spinner
        // aliasing cannot flake the check.
        let first = terminal
            .expect_screen("ACP loading or connected toolbar", 10000, |screen| {
                screen.contains("Loading") || screen.contains(settings)
            })
            .unwrap();
        fs::write(output.join("loading-first.txt"), &first).unwrap();
        if first.contains("Loading") {
            let second = terminal
                .expect_screen("loading feedback animates or finishes", 2000, |screen| {
                    screen != first
                })
                .unwrap();
            fs::write(output.join("loading-second.txt"), &second).unwrap();
        }
        terminal.expect_text(settings, true, 10000).unwrap();
        wait_for_method(&trace, "spawn", 1, 5000);
        wait_for_method(&trace, "session/new", 1, 5000);
        assert_eq!(
            count_method(&trace, "session/prompt"),
            0,
            "focus must not send a prompt"
        );
        // Browsing the tabs must not start a process. Blur first: Esc on an
        // idle chat asks to quit, and Enter there would confirm it.
        terminal.key("Escape").unwrap();
        for _ in 0..2 {
            terminal.key("1").unwrap();
            terminal.key("3").unwrap();
        }
        wait_for_method(&trace, "spawn", 1, 1000);
        assert_eq!(count_method(&trace, "session/prompt"), 0);
        terminal.write("first explicit prompt").unwrap();
        terminal.key("Enter").unwrap();
        terminal.expect_text("LAZY_REPLY_1", true, 10000).unwrap();
        terminal.key("Escape").unwrap();
        terminal.click_text(settings, 1500).unwrap();
        terminal.expect_text("Model: Alpha", true, 3000).unwrap();
        fs::write(output.join("settings.txt"), terminal.screen().unwrap()).unwrap();
        terminal.key("Enter").unwrap();
        terminal.expect_text("Beta", true, 3000).unwrap();
        fs::write(output.join("model-picker.txt"), terminal.screen().unwrap()).unwrap();
        terminal.key("Escape").unwrap();
        terminal.key("1").unwrap();
        terminal.key("3").unwrap();
        wait_for_method(&trace, "spawn", 1, 1000);
        wait_for_method(&trace, "session/new", 1, 1000);
        wait_for_method(&trace, "session/prompt", 1, 5000);
        terminal.key("Enter").unwrap();
        terminal.write("/new").unwrap();
        terminal.key("Tab").unwrap();
        terminal.expect_text("LAZY_REPLY_1", false, 10000).unwrap();
        terminal.expect_text(settings, true, 10000).unwrap();
        wait_for_method(&trace, "spawn", 1, 5000);
        wait_for_method(&trace, "session/new", 2, 5000);
        terminal.write("/resume").unwrap();
        terminal.key("Enter").unwrap();
        terminal.expect_text("LAZY_REPLY_1", true, 10000).unwrap();
        terminal.expect_text("Not connected", true, 5000).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        // History restore stays passive; the shared pooled process remains at
        // spawn count 1 and session/new count 2 until Enter reconnects it.
        wait_for_method(&trace, "spawn", 1, 5000);
        wait_for_method(&trace, "session/new", 2, 5000);
        fs::write(output.join("restored.txt"), terminal.screen().unwrap()).unwrap();
        terminal.key("Enter").unwrap();
        terminal.expect_text(settings, true, 10000).unwrap();
        wait_for_method(&trace, "session/new", 3, 5000);
        // Windows sometimes reconnects on a fresh process instead of the shared
        // one; restore the strict count on every platform once
        // https://github.com/teshi-org/teshi/issues/79 is fixed.
        if cfg!(windows) {
            assert!(
                (1..=2).contains(&count_method(&trace, "spawn")),
                "reconnect must start at most one extra process:\n{}",
                fs::read_to_string(&trace).unwrap_or_default()
            );
        } else {
            wait_for_method(&trace, "spawn", 1, 5000);
        }
        wait_for_method(&trace, "session/prompt", 1, 1000);
        fs::copy(&trace, output.join("acp-trace.jsonl")).unwrap();
        terminal.close().unwrap();
    }
}

fn count_method(path: &std::path::Path, method: &str) -> usize {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| {
            serde_json::from_str::<serde_json::Value>(line)
                .ok()
                .is_some_and(|entry| entry["method"] == method)
        })
        .count()
}

/// Waits until the fixture trace records exactly `expected` calls of `method`.
///
/// The chip that proves the agent connected can paint before the agent's trace
/// write lands, and at 40 columns that chip is an ellipsis which also appears
/// while loading. Polling the trace keeps the assertion bound to the contract
/// instead of to the frame that happened to be sampled.
fn wait_for_method(path: &Path, method: &str, expected: usize, timeout_ms: u64) {
    let effective = teshi_tui_runner::effective_timeout(timeout_ms);
    let deadline = Instant::now() + effective;
    loop {
        let count = count_method(path, method);
        if count == expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out after {}ms waiting for {method} count {expected} (last {count}) in {}:\n{}",
            effective.as_millis(),
            path.display(),
            fs::read_to_string(path).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "requires TESHI_SELF_TEST_BIN and TESHI_ACP_DISCOVERY_ARTIFACTS"]
fn failed_explicit_selection_does_not_retry_while_browsing_and_can_be_reselected() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let store = root.path().join("TESHI_ACP_STORE_DIR");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&store).unwrap();
    fs::write(project.join("sample.feature"), "Feature: Startup failure\n").unwrap();
    let provider = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/lazy_start_acp.py")
        .canonicalize()
        .unwrap();
    let trace = root.path().join("acp-trace.jsonl");
    let configure = |mode: &str| {
        fs::write(store.join("installed.json"), serde_json::to_vec(&serde_json::json!([
            {"id":"fixture", "name":"Fixture", "program": if cfg!(windows) {"python"} else {"python3"}, "args":[provider,trace,mode], "env":{}}
        ])).unwrap()).unwrap();
    };
    configure("fail");
    let terminal = Terminal::launch(Launch {
        program: fs::canonicalize(std::env::var("TESHI_SELF_TEST_BIN").unwrap())
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        args: vec![
            "--recursive".into(),
            project.to_string_lossy().into_owned(),
            "--requirements-root".into(),
            root.path()
                .join("requirements")
                .to_string_lossy()
                .into_owned(),
        ],
        cwd: Some(project.to_string_lossy().into_owned()),
        env: [
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "TESHI_APP_DATA_DIR",
            "TESHI_SESSION_DIR",
            "TESHI_ACP_STORE_DIR",
        ]
        .into_iter()
        .map(|key| {
            (
                key.into(),
                root.path().join(key).to_string_lossy().into_owned(),
            )
        })
        .collect(),
        cols: 64,
        rows: 24,
    })
    .unwrap();
    terminal.expect_text("sample", true, 10000).unwrap();
    terminal.key("3").unwrap();
    terminal.click_text("‹ Chat", 5000).unwrap();
    terminal
        .expect_text("No agent selected", true, 5000)
        .unwrap();
    assert!(!trace.exists());
    let select = || {
        terminal.key("Enter").unwrap();
        terminal.write("/agent").unwrap();
        terminal.key("Enter").unwrap();
        terminal.expect_text("Fixture", true, 5000).unwrap();
        terminal.key("Down").unwrap();
        terminal.key("Enter").unwrap();
    };
    select();
    terminal.expect_text("Error", true, 10000).unwrap();
    terminal.key("Escape").unwrap();
    terminal.click_text("Error", 1500).unwrap();
    // The transcript guide narrows the body, so match a phrase that stays on one row.
    terminal
        .expect_text("fixture rejected", true, 5000)
        .unwrap();
    let output =
        PathBuf::from(std::env::var("TESHI_ACP_DISCOVERY_ARTIFACTS").unwrap()).join("failure");
    fs::create_dir_all(&output).unwrap();
    fs::write(output.join("startup-error.txt"), terminal.screen().unwrap()).unwrap();
    // Browsing must not retry the failed startup. Only ever blur: Esc on an
    // idle chat opens the quit prompt, and a following Enter would quit.
    for _ in 0..3 {
        terminal.key("1").unwrap();
        terminal.key("3").unwrap();
        terminal.key("Enter").unwrap();
        terminal.key("Escape").unwrap();
    }
    std::thread::sleep(Duration::from_millis(300));
    wait_for_method(&trace, "spawn", 1, 1000);
    assert_eq!(count_method(&trace, "session/prompt"), 0);
    configure("ok");
    select();
    terminal.expect_text("⚙", true, 10000).unwrap();
    wait_for_method(&trace, "spawn", 2, 5000);
    assert_eq!(count_method(&trace, "session/prompt"), 0);
    terminal.write("after explicit retry").unwrap();
    terminal.key("Enter").unwrap();
    terminal.expect_text("LAZY_REPLY_1", true, 10000).unwrap();
    wait_for_method(&trace, "spawn", 2, 1000);
    wait_for_method(&trace, "session/prompt", 1, 5000);
    fs::copy(&trace, output.join("acp-trace.jsonl")).unwrap();
    terminal.close().unwrap();
}

fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    h.into_iter().map(|word| format!("{word:08x}")).collect()
}
