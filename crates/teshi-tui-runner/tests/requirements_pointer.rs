//! Requirements controls and modal ownership through a real terminal pointer.

#[path = "support/documents.rs"]
mod documents;
#[path = "support/requirement_project.rs"]
mod requirement_project;

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use teshi_core::authoring::{
    DocumentRevision, HierarchyPath, RequirementDocumentIndex, RequirementDocumentMeta,
    ReviewState, TestPoint, TestPointsFile, TextRange, create_requirement_link,
};
use teshi_tui_runner::{Launch, Terminal};

const ALPHA: &str = "# Alpha requirement\nalpha first\nalpha second\n";
const BETA: &str = "# Beta requirement\nbeta body\n";

struct Fixture {
    _root: tempfile::TempDir,
    config: Launch,
    store: PathBuf,
    points: PathBuf,
    source: PathBuf,
    artifact: PathBuf,
}

impl Fixture {
    fn new(case: &str, narrow: bool) -> Self {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let store = root.path().join("requirements");
        fs::create_dir(&project).unwrap();
        fs::create_dir(&store).unwrap();
        let source = project.join("sample.feature");
        fs::write(&source, "Feature: Pointer fixture\n").unwrap();
        fs::write(store.join("alpha.md"), ALPHA).unwrap();
        fs::write(store.join("beta.md"), BETA).unwrap();
        let mut index = RequirementDocumentIndex::initialize_empty_store();
        for (id, title, iteration) in [
            ("alpha", "Alpha requirement", "Sprint A"),
            ("beta", "Beta requirement", "Sprint B"),
        ] {
            let mut meta = RequirementDocumentMeta::new(
                id,
                format!("{id}.md"),
                title,
                DocumentRevision::new(format!("fixture-{id}")),
            );
            meta.iteration = Some(iteration.into());
            index.documents.push(meta);
        }
        requirement_project::associate(&project, &mut index);
        fs::write(
            store.join("_teshi.json"),
            serde_json::to_vec_pretty(&index).unwrap(),
        )
        .unwrap();
        let mut test_points = TestPointsFile::default();
        for (number, quote) in [(1, "alpha first"), (2, "alpha second")] {
            let start = ALPHA.find(quote).unwrap();
            test_points.test_points.push(TestPoint {
                id: format!("tp-{number}"),
                title: format!("Linked point {number}"),
                objective: format!("Verify {quote}"),
                preconditions: None,
                expected_outcomes: None,
                hierarchy_path: HierarchyPath::new(vec!["Pointer".into()]),
                review_state: ReviewState::Proposed,
                requirement_links: vec![
                    create_requirement_link(
                        index.store_id.clone().unwrap(),
                        "alpha",
                        "fixture-alpha",
                        ALPHA,
                        TextRange::new(
                            start.try_into().unwrap(),
                            (start + quote.len()).try_into().unwrap(),
                        ),
                    )
                    .unwrap(),
                ],
                scenario_refs: Vec::new(),
            });
        }
        let points = project.join("testpoints/testpoints.json");
        fs::create_dir(points.parent().unwrap()).unwrap();
        fs::write(&points, serde_json::to_vec_pretty(&test_points).unwrap()).unwrap();
        let binary = fs::canonicalize(std::env::var("TESHI_SELF_TEST_BIN").unwrap()).unwrap();
        let config = Launch {
            program: binary.to_string_lossy().into_owned(),
            args: vec![
                "--recursive".into(),
                project.to_string_lossy().into_owned(),
                "--requirements-root".into(),
                store.to_string_lossy().into_owned(),
            ],
            cwd: Some(root.path().to_string_lossy().into_owned()),
            env: std::iter::once(("TERM".into(), "xterm-256color".into()))
                .chain(
                    [
                        "APPDATA",
                        "LOCALAPPDATA",
                        "XDG_CONFIG_HOME",
                        "XDG_DATA_HOME",
                        "TESHI_APP_DATA_DIR",
                        "TESHI_ACP_STORE_DIR",
                        "TESHI_SESSION_DIR",
                    ]
                    .into_iter()
                    .map(|key| {
                        (
                            key.into(),
                            root.path().join(key).to_string_lossy().into_owned(),
                        )
                    }),
                )
                .collect(),
            cols: if narrow { 55 } else { 150 },
            rows: if narrow { 16 } else { 30 },
        };
        let artifact =
            PathBuf::from(std::env::var_os("TESHI_REQUIREMENTS_POINTER_ARTIFACTS").unwrap()).join(
                format!("{case}-{}", if narrow { "narrow" } else { "normal" }),
            );
        fs::create_dir_all(&artifact).unwrap();
        Self {
            _root: root,
            config,
            store,
            points,
            source,
            artifact,
        }
    }

    /// Below 70 columns only the focused pane is drawn, so the acceptance
    /// steps have to focus the pane they assert on.
    fn focus(&self, terminal: &Terminal, forward: bool) {
        if self.config.cols >= 60 {
            return;
        }
        // A new draft opens in insert mode, which owns Ctrl+w for text editing;
        // leave it first so the chord is not typed into the document.
        let screen = terminal.screen().unwrap();
        if ["[INSERT]", "[VISUAL]", "[V-LINE]"]
            .iter()
            .any(|mode| screen.contains(mode))
        {
            terminal.key("Escape").unwrap();
        }
        // The editor owns Left/Right for cursor movement, so cross panes with
        // the vim window prefix the app documents for this tab.
        terminal.key("Ctrl+w").unwrap();
        terminal.key(if forward { "l" } else { "h" }).unwrap();
        std::thread::sleep(Duration::from_millis(200));
    }

    /// Narrow terminals draw one pane at a time, so focus the tree before
    /// walking forward to whatever pane the next assertion needs.
    fn focus_tree(&self, terminal: &Terminal) {
        if self.config.cols >= 60 {
            return;
        }
        for _ in 0..3 {
            // A focus change repaints asynchronously, so poll the tree title
            // instead of sampling one frame after a fixed settle.
            if terminal.probe_text("╭Current project", true, 500).unwrap() {
                return;
            }
            self.focus(terminal, false);
        }
        terminal
            .expect_text("╭Current project", true, 1500)
            .unwrap();
    }

    /// Saves the focused requirement document with the Normal-mode `Ctrl+s`
    /// binding. Saving is keyboard-only since the footer action strip was
    /// pared back to Settings/Exit; `anchor` reveals the editor pane first on
    /// narrow terminals where only the focused pane is drawn.
    fn save_editor(&self, terminal: &Terminal, anchor: &str, stage: &str) {
        self.capture(terminal, &format!("{stage}-before"));
        self.reveal(terminal, anchor);
        terminal.key("Ctrl+s").unwrap();
        self.capture(terminal, &format!("{stage}-after"));
    }

    /// Clicks `label` on the lowest screen row that carries it.
    ///
    /// The label must be unique enough that a lower pane cannot steal the click.
    /// A linked-mindmap branch titled `Pointer` contains the substring ` Point`,
    /// so create-point uses the full `Point [n]` chip text instead.
    fn click_control(&self, terminal: &Terminal, label: &str, stage: &str) {
        self.capture(terminal, &format!("{stage}-before"));
        let screen = terminal.screen().unwrap();
        let rows: Vec<&str> = screen.lines().collect();
        let (row, line) = rows
            .iter()
            .enumerate()
            .rev()
            .find(|(_, line)| line.contains(label))
            .unwrap_or_else(|| panic!("control {label:?} is absent:\n{screen}"));
        let index = line.find(label).unwrap();
        let col = line[..index].chars().count();
        terminal
            .write(&format!(
                "\x1b[<0;{};{}M\x1b[<0;{};{}m",
                col + 1,
                row + 1,
                col + 1,
                row + 1
            ))
            .unwrap();
        self.capture(terminal, &format!("{stage}-after"));
    }

    fn reveal(&self, terminal: &Terminal, text: &str) {
        if self.config.cols >= 60 {
            return;
        }
        self.focus_tree(terminal);
        // Each pane paints only when it owns focus, and a focus change repaints
        // asynchronously: poll the text per pane instead of sampling one frame
        // per step, so a slow render cannot leave the walk a pane behind.
        for _ in 0..3 {
            if terminal.probe_text(text, true, 1000).unwrap() {
                return;
            }
            self.focus(terminal, true);
        }
        terminal.expect_text(text, true, 1500).unwrap();
    }

    fn launch(&self) -> Terminal {
        let terminal = Terminal::launch(self.config.clone()).unwrap();
        terminal.expect_text("sample", true, 10000).unwrap();
        terminal.key("1").unwrap();
        // Narrow panes show one column at a time and the tab may open on either
        // the list or the document, so walk forward until the document is drawn.
        // The document opens in the preview, so its body identifies the editor.
        self.reveal(&terminal, "alpha first");
        terminal.expect_text("alpha first", true, 10000).unwrap();
        // The tree owns the tab's shortcuts; tests walk into the editor explicitly.
        self.focus_tree(&terminal);
        self.capture(&terminal, "initial");
        terminal
    }

    /// Opens the Alpha source in Vim Normal mode with the cursor on its first
    /// body line, so pointer selection and `i` act on source text.
    fn edit_alpha_source(&self, terminal: &Terminal) {
        self.reveal(terminal, "alpha first");
        terminal.click_text("alpha first", 1500).unwrap();
        terminal.key("e").unwrap();
        terminal
            .expect_text("# Alpha requirement", true, 1500)
            .unwrap();
        terminal.click_text("alpha first", 1500).unwrap();
    }

    fn capture(&self, terminal: &Terminal, name: &str) -> PathBuf {
        std::thread::sleep(Duration::from_millis(100));
        fs::write(
            self.artifact.join(format!("{name}.txt")),
            terminal.screen().unwrap(),
        )
        .unwrap();
        let svg = self.artifact.join(format!("{name}.svg"));
        terminal.screenshot(&svg).unwrap();
        fs::copy(
            self.store.join("_teshi.json"),
            self.artifact.join(format!("{name}-index.json")),
        )
        .unwrap();
        fs::copy(
            &self.points,
            self.artifact.join(format!("{name}-testpoints.json")),
        )
        .unwrap();
        for name in ["alpha", "beta", "doc-1", "doc-2"] {
            let path = self.store.join(format!("{name}.md"));
            if path.is_file() {
                fs::copy(path, self.artifact.join(format!("{name}-latest.md"))).unwrap();
            }
        }
        svg
    }

    fn click(&self, terminal: &Terminal, label: &str, stage: &str) {
        self.capture(terminal, &format!("{stage}-before"));
        terminal.click_text(label, 1500).unwrap();
        self.capture(terminal, &format!("{stage}-after"));
    }

    fn click_new(&self, terminal: &Terminal) {
        let label = if terminal.screen().unwrap().contains("New doc") {
            "New doc"
        } else {
            "New"
        };
        self.click(terminal, label, "new");
    }

    fn index(&self) -> RequirementDocumentIndex {
        serde_json::from_slice(&fs::read(self.store.join("_teshi.json")).unwrap()).unwrap()
    }

    fn points(&self) -> TestPointsFile {
        serde_json::from_slice(&fs::read(&self.points).unwrap()).unwrap()
    }

    fn finish(&self, terminal: Terminal) {
        assert_eq!(
            fs::read_to_string(&self.source).unwrap(),
            "Feature: Pointer fixture\n"
        );
        terminal.key("ctrl+q").unwrap();
        terminal.expect_exit(0, 10000).unwrap();
    }
}

fn wait_until(mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !predicate() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        predicate(),
        "persisted state did not match within 5 seconds"
    );
}

fn new_document(narrow: bool) {
    let fixture = Fixture::new("new-save", narrow);
    let terminal = fixture.launch();
    fixture.click_new(&terminal);
    terminal.expect_text("# Document 1", true, 1500).unwrap();
    fixture.save_editor(&terminal, "# Document 1", "save-new");
    wait_until(|| documents::document_path(&fixture.store, "doc-1").is_some_and(|p| p.is_file()));
    let body = documents::document_path(&fixture.store, "doc-1").expect("doc-1 is indexed");
    assert_eq!(fs::read_to_string(body).unwrap(), "# Document 1\n\n");
    assert_eq!(fixture.index().documents.len(), 3);
    assert_eq!(
        fs::read_to_string(fixture.store.join("alpha.md")).unwrap(),
        ALPHA
    );
    fixture.capture(&terminal, "new-persisted");
    fixture.finish(terminal);
}

fn filter_and_group(narrow: bool) {
    let fixture = Fixture::new("filter-group", narrow);
    let terminal = fixture.launch();
    fixture.click(&terminal, "Filter", "open-filter");
    terminal
        .expect_text("Filter iteration", true, 1500)
        .unwrap();
    // Clicking the tab bar outside the non-destructive picker dismisses it without switching tabs.
    terminal.write("\x1b[<0;5;1M\x1b[<0;5;1m").unwrap();
    fixture.capture(&terminal, "filter-background-owned");
    terminal
        .expect_text("Filter iteration", false, 1500)
        .unwrap();
    terminal
        .expect_text("Alpha requirement", true, 1500)
        .unwrap();
    fixture.click(&terminal, "Filter", "reopen-filter");
    terminal
        .expect_text("Filter iteration", true, 1500)
        .unwrap();
    fixture.click(&terminal, "Sprint B", "choose-filter");
    fixture.reveal(&terminal, "beta body");
    terminal.expect_text("beta body", true, 1500).unwrap();
    terminal
        .expect_text("Filter iteration", false, 1500)
        .unwrap();
    terminal
        .expect_text("Alpha requirement", false, 1500)
        .unwrap();
    // Filter and View are tree commands, so narrow terminals return to the tree.
    fixture.focus_tree(&terminal);
    fixture.click(&terminal, "Filter", "reset-filter");
    fixture.click(&terminal, "All", "choose-all");
    fixture.reveal(&terminal, "beta body");
    terminal.expect_text("beta body", true, 1500).unwrap();
    fixture.focus_tree(&terminal);
    // Grouping is a tree command; the strip no longer carries a View chip.
    terminal.key("g").unwrap();
    fixture.reveal(&terminal, "Sprint A");
    terminal.expect_text("Sprint A", true, 1500).unwrap();
    terminal.expect_text("Sprint B", true, 1500).unwrap();
    fixture.focus_tree(&terminal);
    terminal.key("g").unwrap();
    terminal.expect_text("Sprint B", false, 1500).unwrap();
    fixture.click(&terminal, "Filter", "filter-unassigned");
    fixture.click(&terminal, "Unassigned", "choose-unassigned");
    terminal.expect_text("alpha first", false, 1500).unwrap();
    terminal.expect_text("beta body", false, 1500).unwrap();
    fixture.capture(&terminal, "unassigned-empty-view");
    fixture.click(&terminal, "Filter", "filter-from-empty");
    fixture.click(&terminal, "All", "restore-all-from-empty");
    fixture.reveal(&terminal, "alpha first");
    terminal.expect_text("alpha first", true, 1500).unwrap();
    assert_eq!(fixture.index().documents.len(), 2);
    fixture.finish(terminal);
}

fn iteration(narrow: bool) {
    let fixture = Fixture::new("iteration-modal", narrow);
    let terminal = fixture.launch();
    fixture.focus_tree(&terminal);
    terminal.key("I").unwrap();
    terminal.expect_text("Set iteration", true, 1500).unwrap();
    // An underlying tab and row remain visible while the modal owns input.
    terminal.write("\x1b[<0;5;1M\x1b[<0;5;1m").unwrap();
    for _ in "Sprint A".chars() {
        terminal.key("Backspace").unwrap();
    }
    terminal.write("迭代甲jkl").unwrap();
    fixture.capture(&terminal, "iteration-input-and-background-click");
    terminal.expect_text("Set iteration", true, 1500).unwrap();
    fixture.click(&terminal, "Confirm", "confirm-iteration");
    wait_until(|| fixture.index().documents[0].iteration.as_deref() == Some("迭代甲jkl"));
    assert_eq!(
        fs::read_to_string(fixture.store.join("alpha.md")).unwrap(),
        ALPHA
    );
    fixture.focus_tree(&terminal);
    terminal.key("I").unwrap();
    terminal.write("discarded").unwrap();
    fixture.click(&terminal, "Cancel", "cancel-iteration");
    terminal.expect_text("Set iteration", false, 1500).unwrap();
    assert_eq!(
        fixture.index().documents[0].iteration.as_deref(),
        Some("迭代甲jkl")
    );
    fixture.capture(&terminal, "iteration-persisted");
    fixture.finish(terminal);
}

fn deletion(narrow: bool) {
    let fixture = Fixture::new("delete-modal", narrow);
    let terminal = fixture.launch();
    fixture.click(&terminal, "Actions", "delete-menu");
    fixture.click(&terminal, "Delete requirement…", "delete-open");
    terminal
        .expect_text("Delete requirement", true, 1500)
        .unwrap();
    terminal.write("\x1b[<0;5;1M\x1b[<0;5;1m").unwrap();
    terminal
        .expect_text("Delete requirement", true, 1500)
        .unwrap();
    fixture.click(&terminal, "Cancel", "delete-cancel");
    terminal
        .expect_text("Delete requirement", false, 1500)
        .unwrap();
    assert_eq!(fixture.index().documents.len(), 2);
    assert_eq!(
        fs::read_to_string(fixture.store.join("alpha.md")).unwrap(),
        ALPHA
    );
    fixture.click(&terminal, "Actions", "delete-menu-again");
    fixture.click(&terminal, "Delete requirement…", "delete-open-again");
    fixture.click(&terminal, "Confirm", "delete-confirm");
    wait_until(|| {
        !fixture
            .index()
            .documents
            .iter()
            .any(|document| document.id == "alpha")
    });
    assert!(!fixture.store.join("alpha.md").exists());
    fixture.reveal(&terminal, "beta body");
    terminal.expect_text("beta body", true, 1500).unwrap();
    let points = fixture.points();
    assert_eq!(points.test_points.len(), 2);
    assert!(
        points
            .test_points
            .iter()
            .flat_map(|point| &point.requirement_links)
            .all(|link| link.resolution == teshi_core::authoring::ResolutionState::Stale)
    );
    fixture.capture(&terminal, "deletion-persisted");
    fixture.finish(terminal);
}

fn create_point(narrow: bool) {
    let fixture = Fixture::new("selection-point", narrow);
    let terminal = fixture.launch();
    // Test points quote source text, which only the source view can select.
    fixture.edit_alpha_source(&terminal);
    terminal.drag_text("alpha first", 1500).unwrap();
    fixture.capture(&terminal, "source-selection");
    // Point lives on the editor pane action strip. Match the full chip so a
    // linked-mindmap branch named Pointer cannot steal the lowest-row click.
    fixture.click_control(&terminal, "Point [n]", "create-point");
    wait_until(|| fixture.points().test_points.len() == 3);
    let points = fixture.points();
    let created = points.test_points.last().unwrap();
    assert_eq!(created.review_state, ReviewState::Approved);
    assert_eq!(created.requirement_links[0].document_id, "alpha");
    assert_eq!(created.requirement_links[0].quote.quote, "alpha first");
    assert_eq!(
        fs::read_to_string(fixture.store.join("alpha.md")).unwrap(),
        ALPHA
    );
    fixture.capture(&terminal, "created-point-persisted");
    fixture.finish(terminal);
}

fn dirty_modal(narrow: bool, save: bool) {
    let fixture = Fixture::new(if save { "dirty-save" } else { "dirty-discard" }, narrow);
    let terminal = fixture.launch();
    fixture.edit_alpha_source(&terminal);
    terminal.key("i").unwrap();
    terminal.write("draft ").unwrap();
    terminal.key("Escape").unwrap();
    fixture.click_new(&terminal);
    terminal
        .expect_text("Unsaved requirement", true, 1500)
        .unwrap();
    terminal.write("\x1b[<0;5;1M\x1b[<0;5;1m").unwrap();
    fixture.click(&terminal, "Cancel", "dirty-cancel");
    terminal
        .expect_text("Unsaved requirement", false, 1500)
        .unwrap();
    fixture.reveal(&terminal, "draft alpha first");
    terminal
        .expect_text("draft alpha first", true, 1500)
        .unwrap();
    assert_eq!(
        fs::read_to_string(fixture.store.join("alpha.md")).unwrap(),
        ALPHA
    );
    fixture.click_new(&terminal);
    // The modal labels carry their key, which keeps "Save" off the tree's
    // "Saved queries" row.
    fixture.click(
        &terminal,
        if save { "[S] Save" } else { "[D] Discard" },
        "dirty-resolve",
    );
    terminal.expect_text("# Document 1", true, 1500).unwrap();
    assert_eq!(
        fs::read_to_string(fixture.store.join("alpha.md")).unwrap(),
        if save {
            "# Alpha requirement\ndraft alpha first\nalpha second\n"
        } else {
            ALPHA
        }
    );
    fixture.save_editor(&terminal, "# Document 1", "save-new-after-dirty");
    wait_until(|| documents::document_path(&fixture.store, "doc-1").is_some_and(|p| p.is_file()));
    fixture.capture(&terminal, "dirty-resolution-persisted");
    fixture.finish(terminal);
}

/// Linked mindmap selection is a bold title plus selected fill, not the old `›` list marker.
fn selected_linked(terminal: &Terminal, title: &str) -> bool {
    let path = std::env::temp_dir().join(format!(
        "teshi-req-linked-{}-{}.svg",
        std::process::id(),
        title.replace(' ', "-")
    ));
    terminal.screenshot(&path).unwrap();
    let svg = fs::read_to_string(&path).unwrap();
    svg.split("<text ").any(|part| {
        part.split_once('>').is_some_and(|(attributes, content)| {
            attributes.contains("font-weight=\"bold\"")
                && content
                    .split("</text>")
                    .next()
                    .is_some_and(|text| text.contains(title))
        })
    })
}

fn priority_roundtrip(narrow: bool) {
    use teshi_core::authoring::RequirementPriority;
    let fixture = Fixture::new("priority-roundtrip", narrow);
    let terminal = fixture.launch();
    // The priority control sits on the editor's title, which narrow terminals
    // draw only while the editor is focused.
    fixture.reveal(&terminal, "Priority: Unset");
    fixture.click(&terminal, "Priority: Unset", "priority-open");
    terminal
        .expect_text("Requirement priority", true, 1500)
        .unwrap();
    terminal.key("Down").unwrap();
    fixture.click(&terminal, "Cancel", "priority-cancel");
    assert_eq!(fixture.index().documents[0].priority, None);
    // Metadata edits must neither save nor discard the dirty Markdown buffer.
    fixture.edit_alpha_source(&terminal);
    terminal.key("i").unwrap();
    terminal.write("draft ").unwrap();
    terminal.key("Escape").unwrap();
    fixture.reveal(&terminal, "Priority: Unset");
    fixture.click(&terminal, "Priority: Unset", "priority-dirty-open");
    terminal
        .expect_text("Requirement priority", true, 1500)
        .unwrap();
    // Backdrop click dismisses the non-destructive picker without switching tabs or losing the dirty draft.
    terminal.write("\x1b[<0;5;1M\x1b[<0;5;1m").unwrap();
    terminal
        .expect_text("Requirement priority", false, 1500)
        .unwrap();
    terminal
        .expect_text("draft alpha first", true, 1500)
        .unwrap();
    fixture.click(&terminal, "Priority: Unset", "priority-dirty-reopen");
    terminal
        .expect_text("Requirement priority", true, 1500)
        .unwrap();
    fixture.click(&terminal, "P1", "priority-p1");
    wait_until(|| fixture.index().documents[0].priority == Some(RequirementPriority::P1));
    fixture.reveal(&terminal, "Priority: P1");
    terminal.expect_text("Priority: P1", true, 1500).unwrap();
    terminal
        .expect_text("draft alpha first", true, 1500)
        .unwrap();
    assert_eq!(
        fs::read_to_string(fixture.store.join("alpha.md")).unwrap(),
        ALPHA
    );
    fixture.save_editor(&terminal, "draft alpha first", "priority-save-body");
    wait_until(|| {
        fs::read_to_string(fixture.store.join("alpha.md"))
            .unwrap()
            .contains("draft ")
    });
    assert_eq!(
        fixture.index().documents[0].priority,
        Some(RequirementPriority::P1)
    );
    let before = fixture.index();
    fixture.finish(terminal);
    let terminal = fixture.launch();
    fixture.reveal(&terminal, "Priority: P1");
    terminal.expect_text("Priority: P1", true, 1500).unwrap();
    assert_eq!(fixture.index(), before);
    // The keyboard entry remains on the tree, independent of the editor's Vim keys.
    fixture.focus_tree(&terminal);
    terminal.key("p").unwrap();
    terminal
        .expect_text("Requirement priority", true, 1500)
        .unwrap();
    terminal.key("Up").unwrap();
    terminal.key("Up").unwrap();
    terminal.key("Enter").unwrap();
    wait_until(|| fixture.index().documents[0].priority.is_none());
    fixture.reveal(&terminal, "Priority: Unset");
    terminal.expect_text("Priority: Unset", true, 1500).unwrap();
    fixture.capture(&terminal, "priority-cleared");
    assert_eq!(fixture.index().documents[0].id, "alpha");
    assert_eq!(
        fixture.index().documents[0].iteration.as_deref(),
        Some("Sprint A")
    );
    assert_eq!(fixture.index().documents[1], before.documents[1]);
    fixture.finish(terminal);
}

fn priority_write_failure(narrow: bool) {
    use teshi_core::authoring::RequirementPriority;
    let fixture = Fixture::new("priority-write-failure", narrow);
    let terminal = fixture.launch();
    let original = fs::read(fixture.store.join("_teshi.json")).unwrap();
    fs::create_dir(fixture.store.join("_teshi.tmp")).unwrap();
    fixture.reveal(&terminal, "Priority: Unset");
    fixture.click(&terminal, "Priority: Unset", "priority-failure-open");
    fixture.click(&terminal, "P0", "priority-failed-save");
    terminal
        .expect_text("Requirement priority", true, 1500)
        .unwrap();
    assert_eq!(
        fs::read(fixture.store.join("_teshi.json")).unwrap(),
        original
    );
    fs::remove_dir(fixture.store.join("_teshi.tmp")).unwrap();
    terminal.key("Enter").unwrap();
    wait_until(|| fixture.index().documents[0].priority == Some(RequirementPriority::P0));
    fixture.reveal(&terminal, "Priority: P0");
    terminal.expect_text("Priority: P0", true, 1500).unwrap();
    assert_eq!(
        fs::read_to_string(fixture.store.join("alpha.md")).unwrap(),
        ALPHA
    );
    fixture.capture(&terminal, "priority-retry-persisted");
    fixture.finish(terminal);
}

#[test]
#[ignore = "requires a built Teshi CLI; set TESHI_SELF_TEST_BIN"]
fn linked_point_pointer_selection_matches_keyboard_after_resize() {
    let fixture = Fixture::new("linked-selection", false);
    let terminal = fixture.launch();
    for _ in 0..2 {
        terminal.key("Ctrl+w").unwrap();
        terminal.key("l").unwrap();
    }
    fixture.capture(&terminal, "linked-keyboard-baseline");
    assert!(
        selected_linked(&terminal, "Linked point 1"),
        "keyboard-selected linked node must be visibly highlighted before testing pointer parity"
    );
    fixture.click(&terminal, "Linked point 2", "linked-second");
    fixture.capture(&terminal, "linked-second-selected");
    assert!(selected_linked(&terminal, "Linked point 2"));
    assert!(!selected_linked(&terminal, "Linked point 1"));
    terminal.key("k").unwrap();
    fixture.capture(&terminal, "linked-keyboard-first");
    assert!(selected_linked(&terminal, "Linked point 1"));
    assert!(!selected_linked(&terminal, "Linked point 2"));
    terminal.resize(55, 16).unwrap();
    // The narrow layout drops the wide detail pane, keeps the focused pane
    // full-width, and shortens the tab labels. Wait for that layout instead of
    // sampling before the repaint: the old "row disappears" check only passed
    // on the pre-repaint wide frame clipped at 55 columns.
    terminal
        .expect_stable_text("MindMap", false, 5000, 200)
        .unwrap();
    fixture.capture(&terminal, "linked-narrow-layout");
    terminal.expect_text("Linked point 2", true, 5000).unwrap();
    terminal.resize(150, 30).unwrap();
    terminal
        .expect_stable_text("MindMap", true, 5000, 200)
        .unwrap();
    terminal.expect_text("Linked point 2", true, 5000).unwrap();
    fixture.click(&terminal, "Linked point 2", "linked-after-resize");
    fixture.capture(&terminal, "linked-restored-selection");
    assert!(selected_linked(&terminal, "Linked point 2"));
    assert_eq!(fixture.points().test_points.len(), 2);
    fixture.finish(terminal);
}

macro_rules! acceptance {
    ($name:ident, $function:ident, $narrow:expr $(, $argument:expr)*) => {
        #[test]
        #[ignore = "requires a built Teshi CLI; set TESHI_SELF_TEST_BIN"]
        fn $name() { $function($narrow $(, $argument)*); }
    };
}

acceptance!(new_and_save_normal, new_document, false);
acceptance!(priority_roundtrip_normal, priority_roundtrip, false);
acceptance!(priority_roundtrip_narrow, priority_roundtrip, true);
acceptance!(priority_write_failure_normal, priority_write_failure, false);
acceptance!(priority_write_failure_narrow, priority_write_failure, true);
acceptance!(new_and_save_narrow, new_document, true);
acceptance!(filter_group_normal, filter_and_group, false);
acceptance!(filter_group_narrow, filter_and_group, true);
acceptance!(iteration_input_normal, iteration, false);
acceptance!(iteration_input_narrow, iteration, true);
acceptance!(delete_confirm_cancel_normal, deletion, false);
acceptance!(delete_confirm_cancel_narrow, deletion, true);
acceptance!(selection_creates_point_normal, create_point, false);
acceptance!(selection_creates_point_narrow, create_point, true);
acceptance!(dirty_save_cancel_normal, dirty_modal, false, true);
acceptance!(dirty_save_cancel_narrow, dirty_modal, true, true);
acceptance!(dirty_discard_cancel_normal, dirty_modal, false, false);
acceptance!(dirty_discard_cancel_narrow, dirty_modal, true, false);
