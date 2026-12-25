//! Real PTY acceptance for the top-bar Workspace entry chip and Workspace management overlay.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use teshi_tui_runner::{Launch, Terminal};

fn launch_config(binary: &Path, project: &Path, store: &Path, app_data: &Path) -> Launch {
    fs::create_dir_all(app_data).unwrap();
    Launch {
        program: binary.to_string_lossy().into_owned(),
        args: vec![
            "--recursive".into(),
            project.to_string_lossy().into_owned(),
            "--requirements-root".into(),
            store.to_string_lossy().into_owned(),
        ],
        cwd: Some(app_data.to_string_lossy().into_owned()),
        env: [
            ("APPDATA", app_data.join("appdata")),
            ("LOCALAPPDATA", app_data.join("localdata")),
            ("XDG_CONFIG_HOME", app_data.join("config")),
            ("XDG_DATA_HOME", app_data.join("data")),
            ("TESHI_APP_DATA_DIR", app_data.to_path_buf()),
            ("TESHI_SESSION_DIR", app_data.join("sessions")),
            ("TESHI_ACP_STORE_DIR", app_data.join("acp")),
            ("TESHI_WORKSPACES_DIR", app_data.join("workspaces")),
        ]
        .into_iter()
        .map(|(name, value)| (name.into(), value.to_string_lossy().into_owned()))
        .chain(std::iter::once((
            "TESHI_AGENT_BACKEND".into(),
            "native".into(),
        )))
        .collect(),
        cols: 120,
        rows: 35,
    }
}

fn write_project(root: &Path, name: &str) -> PathBuf {
    let project = root.join(name);
    fs::create_dir_all(&project).unwrap();
    fs::write(
        project.join("sample.feature"),
        format!("Feature: {name}\n  Scenario: Ready\n    Given the {name} step\n"),
    )
    .unwrap();
    project
}

fn binary() -> PathBuf {
    fs::canonicalize(std::env::var("TESHI_SELF_TEST_BIN").unwrap()).unwrap()
}

fn write_slow(terminal: &Terminal, text: &str) {
    for character in text.chars() {
        terminal.write(&character.to_string()).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "requires a built Teshi CLI; set TESHI_SELF_TEST_BIN"]
fn workspace_overlay_lifecycle_from_topbar_chip() {
    let binary = binary();
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("requirements");
    let app_data = root.path().join("app-data");
    let primary = write_project(root.path(), "member-a");
    let secondary = write_project(root.path(), "member-b");
    let ref_dir = root.path().join("docs-ref");
    fs::create_dir_all(&ref_dir).unwrap();

    let terminal = Terminal::launch(launch_config(&binary, &primary, &store, &app_data)).unwrap();

    // Top-bar workspace chip is visible right on the initial Explore tab.
    terminal.expect_text("Workspaces", true, 15000).unwrap();

    // Open overlay via top-bar chip, create a workspace using Ctrl+U to replace prefilled name.
    terminal.click_text("Workspaces", 10000).unwrap();
    terminal
        .expect_text("No workspaces yet", true, 10000)
        .unwrap();
    terminal.click_text("New [n]", 10000).unwrap();
    terminal.expect_text("New workspace", true, 10000).unwrap();
    terminal.key("ctrl+u").unwrap();
    write_slow(&terminal, "demo-ws");
    terminal.key("Enter").unwrap();

    // Detail opens with ID/Ports metadata and clickable management buttons.
    terminal.expect_text("demo-ws", true, 10000).unwrap();
    terminal.expect_text("Ports:", true, 10000).unwrap();

    // Attach a second workspace directory.
    terminal.click_text("+Dir [m]", 10000).unwrap();
    terminal
        .expect_text("Add directory to demo-ws", true, 10000)
        .unwrap();
    write_slow(&terminal, &secondary.to_string_lossy());
    terminal.key("Enter").unwrap();
    terminal
        .expect_text("Add directory to demo-ws", false, 10000)
        .unwrap();
    terminal.expect_text("member-b", true, 10000).unwrap();

    // Add a reference directory, select it, and verify Open [↵] is hidden while -Ref [x] appears.
    terminal.click_text("+Ref [a]", 10000).unwrap();
    terminal
        .expect_text("Add reference directory", true, 10000)
        .unwrap();
    write_slow(&terminal, &ref_dir.to_string_lossy());
    terminal.key("Down").unwrap();
    write_slow(&terminal, "docs");
    terminal.key("Enter").unwrap();
    terminal
        .expect_text("Add reference directory", false, 10000)
        .unwrap();
    terminal.expect_text("[ref]", true, 10000).unwrap();

    terminal.click_text("[ref]", 10000).unwrap();
    terminal.expect_text("-Ref [x]", true, 10000).unwrap();
    terminal.expect_text("Open [↵]", false, 5000).unwrap();
    terminal.click_text("-Ref [x]", 10000).unwrap();
    terminal
        .expect_text("Remove reference", true, 10000)
        .unwrap();
    terminal.key("y").unwrap();
    // The top-bar chip always shows "demo-ws", so wait for the removal itself:
    // the action bar re-lays out ("-Ref [x]" becomes "-Dir [x]") and a click
    // sent earlier can land on the member-removal button.
    terminal
        .expect_text("Remove reference", false, 10000)
        .unwrap();
    terminal.expect_text("[ref]", false, 10000).unwrap();
    terminal.expect_text("-Ref [x]", false, 10000).unwrap();

    // Rename workspace, close overlay, and confirm top-bar chip displays the new name.
    terminal.click_text("Rename [r]", 10000).unwrap();
    terminal.expect_text("Rename demo-ws", true, 10000).unwrap();
    terminal.key("ctrl+u").unwrap();
    write_slow(&terminal, "renamed-ws");
    terminal.key("Enter").unwrap();
    terminal
        .expect_text("Rename demo-ws", false, 10000)
        .unwrap();
    terminal.expect_text("renamed-ws", true, 10000).unwrap();

    // Close the overlay and verify the top-bar chip shows the renamed workspace.
    terminal.key("Escape").unwrap();
    terminal.key("Escape").unwrap();
    terminal.expect_text("Inspect [i]", false, 10000).unwrap();
    terminal.expect_text("renamed-ws", true, 10000).unwrap();

    // Alt+W opens the workspace detail directly. Escape returns to Browse.
    terminal.key("alt+w").unwrap();
    terminal.expect_text("Ports:", true, 10000).unwrap();
    terminal.key("Escape").unwrap();
    terminal.expect_text("Inspect [i]", true, 10000).unwrap();
    terminal.expect_text("renamed-ws", true, 10000).unwrap();
    terminal.click_text("Delete [d]", 10000).unwrap();
    terminal
        .expect_text("Unregister workspace", true, 10000)
        .unwrap();
    terminal.key("y").unwrap();
    terminal
        .expect_text("No workspaces yet", true, 10000)
        .unwrap();
    terminal.key("Escape").unwrap();

    terminal.key("ctrl+q").unwrap();
    terminal.expect_exit(0, 15000).unwrap();
}
