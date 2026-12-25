pub mod acp;
pub mod agent;
pub mod api;
pub mod approval;
pub mod auth;
pub mod browser;
pub mod browser_endpoint;
pub mod check;
pub mod daemon;
pub mod desktop;
pub mod export;
pub mod install_skill;
pub mod locator_verify;
pub mod mcp;
pub(crate) mod replay_plan;
pub(crate) mod replay_protocol;
pub mod replay_screenshots;
pub mod requirements;
pub mod steps;
pub mod terminal;
pub mod testpoints;
pub mod trace;
pub mod update;
pub mod winapp;
pub mod workspace;

use std::path::PathBuf;

use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum, error::ErrorKind};
use teshi_engine::DEFAULT_BROWSER_LEASE_TTL_SECS;

#[derive(Debug, Parser)]
#[command(
    name = "teshi",
    version,
    about = "Terminal-first BDD editor with AI assistance",
    long_about = "Terminal UI: `teshi`, `teshi .`, and `teshi path/` load the project features/ using the system language.\n\
                  Without features/, load only .feature files directly in the target directory.\n\
                  Add `-R` or `--recursive` to scan the entire target directory recursively.\n\
                  Browser GUI: `teshi web [--project PATH]` or `teshi web --agent`.\n\
                  Native locator workflow: `teshi desktop [--project PATH]`.\n\
                  Headless CI runs: `teshi run [PATH] [--scenario NAME]`."
)]
pub struct Cli {
    /// Subcommands (auth, web, desktop, run, steps, browser, winapp)
    #[command(subcommand)]
    pub command: Option<Command>,

    /// Recursively scan subdirectories for `.feature` files (TUI mode)
    #[arg(long, short = 'R')]
    pub recursive: bool,

    /// Feature file or project directory paths for TUI mode
    #[arg(value_name = "PATH")]
    pub paths: Vec<String>,

    /// Open the TUI from a registered workspace (mutually exclusive with PATH)
    #[arg(long, value_name = "NAME|ID", conflicts_with = "paths")]
    pub workspace: Option<String>,

    /// Override the user-level requirement store root for this process
    #[arg(long, value_name = "PATH", global = true)]
    pub requirements_root: Option<PathBuf>,

    /// Run TUI in-process without connecting to or spawning the background agent daemon
    #[arg(long)]
    pub standalone: bool,
}

/// Parses process arguments with the product version display for `-V`/`--version`.
pub fn parse_cli() -> Cli {
    let command = Cli::command().version(crate::version_display());
    match command.try_get_matches() {
        Ok(matches) => Cli::from_arg_matches(&matches).unwrap_or_else(|err| err.exit()),
        Err(err) if err.kind() == ErrorKind::DisplayVersion => {
            println!("{}", crate::version_display());
            std::process::exit(err.exit_code());
        }
        Err(err) => err.exit(),
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run recorded terminal application scenarios through the Rust TUI runner
    Tui {
        /// Feature file or directory
        #[arg(value_name = "PATH")]
        path: String,
        /// Run only the named scenario
        #[arg(long)]
        scenario: Option<String>,
        /// TUI runner executable (default: TESHI_TUI_RUNNER or teshi-tui-runner)
        #[arg(long)]
        runner_cmd: Option<String>,
    },
    /// Check for and install a verified Teshi release bundle
    Update {
        /// Read local failures and the last helper result without contacting GitHub
        #[arg(long, conflicts_with_all = ["check", "channel", "yes", "retry_install", "force_close"])]
        status: bool,
        /// Retry the cached installation offline after revalidating its payload
        #[arg(long, conflicts_with_all = ["check", "channel"])]
        retry_install: bool,
        /// Force-close remaining processes from this installation after graceful shutdown (unsaved work may be lost)
        #[arg(long, conflicts_with = "check")]
        force_close: bool,
        /// Only check metadata; do not download or install a bundle
        #[arg(long)]
        check: bool,
        /// Explicitly switch to a release stream
        #[arg(long, value_parser = ["stable", "nightly"])]
        channel: Option<String>,
        /// Kept for compatibility; installation is automatic (does not bypass operating-system elevation)
        #[arg(long)]
        yes: bool,
        /// Print one JSON result, with progress on stderr
        #[arg(long)]
        json: bool,
    },
    /// Validate Feature source and report syntax or authoring diagnostics
    Check(CheckArgs),
    /// Manage API credentials
    Auth {
        #[command(subcommand)]
        action: AuthCommand,
    },
    /// Manage user-level ACP agent definitions
    Acp {
        #[command(subcommand)]
        action: AcpCommand,
    },
    /// Chat with the personal assistant and manage project sessions
    Agent {
        #[command(subcommand)]
        action: agent::AgentCommand,
    },
    /// Native desktop shell (Chrome extension locator, embedded terminal)
    Desktop {
        /// Project directory to open on startup
        #[arg(long)]
        project: Option<String>,
        /// Project directory (shortcut for `--project`)
        #[arg(value_name = "PATH")]
        path: Option<String>,
        /// Auto-start embedded browser on startup
        #[arg(long)]
        start_embedded: bool,
    },
    /// Inspect and manage the user-level requirement library
    Requirements {
        #[command(subcommand)]
        action: RequirementsCommand,
    },
    /// Inspect a project's test points and maintain their requirement links
    Testpoints {
        #[command(subcommand)]
        action: TestpointsCommand,
    },
    /// Register and inspect workspaces that group several project directories
    Workspace {
        #[command(subcommand)]
        action: WorkspaceCommand,
    },
    /// List or clear remembered ACP permission grants
    Approval {
        #[command(subcommand)]
        action: ApprovalCommand,
    },
    /// Run BDD features headlessly (CI / scripts; streams NDJSON runner events)
    Run {
        /// Feature file or project directory (default: current directory)
        #[arg(value_name = "PATH")]
        path: Option<String>,
        /// Specific scenario name to run
        #[arg(long)]
        scenario: Option<String>,
        /// Ad-hoc protocol v1 runner for every selected scenario, bypassing [[runners]]
        #[arg(long)]
        runner_cmd: Option<String>,
        /// Runner additional arguments (repeatable)
        #[arg(long, allow_hyphen_values = true)]
        runner_arg: Option<Vec<String>>,
        /// Runner working directory, relative to the project root
        #[arg(long)]
        runner_cwd: Option<String>,
        /// Write a persistent Feature/Scenario result report as JSON
        #[arg(long, value_name = "PATH")]
        report: Option<String>,
        /// Show which [[runners]] rule each scenario routes to, without running
        #[arg(long)]
        explain: bool,
        /// Print --explain output as JSON
        #[arg(long, requires = "explain")]
        json: bool,
        /// Print readable progress, outcomes and evidence paths instead of NDJSON
        #[arg(long, conflicts_with = "explain")]
        progress: bool,
        /// Fail before starting if any selected scenario has no matching [[runners]] rule
        #[arg(long, conflicts_with_all = ["runner_cmd", "explain"])]
        strict: bool,
        /// Deprecated alias for positional `PATH`
        #[arg(long, hide = true)]
        feature: Option<String>,
    },
    /// Manage recorded Gherkin step bindings
    Steps {
        #[command(subcommand)]
        action: StepsCommand,
    },
    /// Inspect and execute locators through the browser bridge
    Browser {
        #[command(subcommand)]
        action: Box<BrowserCommand>,
    },
    /// Serve Teshi's local agent integrations through Model Context Protocol
    Mcp {
        #[command(subcommand)]
        action: McpCommand,
    },
    /// Copy bundled agent skills into ~/.agents and link Agent discovery paths
    InstallSkill {
        /// Print the install plan without writing files
        #[arg(long)]
        dry_run: bool,
        /// Skip the confirmation prompt (required when stdin is not a TTY)
        #[arg(long)]
        yes: bool,
    },
    /// Inspect and execute locators through the WinUI3 bridge
    #[command(name = "winapp", alias = "win-app")]
    WinApp {
        #[command(subcommand)]
        action: WinAppCommand,
    },
    /// Start and inspect the HTTP API BDD sidecar
    Api {
        #[command(subcommand)]
        action: ApiCommand,
    },
    /// Control an interactive terminal via the terminal sidecar
    Terminal {
        #[command(subcommand)]
        action: TerminalCommand,
    },
    /// Export confirmed step-bindings to an external test project
    Export {
        #[command(flatten)]
        args: ExportArgs,
    },
    /// Manage the persistent user-level agent daemon (or project web daemon with --project)
    Daemon {
        /// Target the legacy project-level web daemon in PATH instead of the user-level global daemon
        #[arg(long, value_name = "PATH", global = true)]
        project: Option<PathBuf>,
        #[command(subcommand)]
        action: DaemonCommand,
    },
    /// Record browser interactions via the engine (JS-injected capture)
    Record {
        /// Starting URL (default: https://github.com)
        #[arg(long, default_value = "https://github.com")]
        url: String,
        /// Feature path to associate with the recording
        #[arg(long)]
        feature: Option<String>,
        /// Auto-propose recorded steps as pending locator proposals
        #[arg(long)]
        auto_propose: bool,
    },
    /// Generate code artifacts via the engine (PageObject, step defs, project)
    Generate {
        #[command(subcommand)]
        action: GenerateCommand,
    },
    /// Query local operation diagnostics
    Diagnostics {
        #[command(subcommand)]
        action: DiagnosticsCommand,
    },
    /// List and inspect exploration traces
    Trace {
        #[command(subcommand)]
        action: TraceCommand,
    },
}

/// Actions available for local operation timelines.
#[derive(Debug, Subcommand)]
pub enum DiagnosticsCommand {
    /// Show the retained events associated with an operation ID
    Show {
        /// Operation, turn or attachment ID
        id: String,
        /// Print a JSON array
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum AcpCommand {
    /// List configured ACP agents
    List {
        /// Print the definitions as JSON
        #[arg(long)]
        json: bool,
    },
    /// Show one configured ACP agent
    Show {
        /// ACP Agent ID
        id: String,
        /// Print the definition as JSON
        #[arg(long)]
        json: bool,
    },
    /// Add or replace a custom ACP agent
    Add {
        /// Stable ACP Agent ID (letters, numbers, '-' and '_')
        id: String,
        /// Executable path or name on PATH
        #[arg(long)]
        program: PathBuf,
        /// Display name (defaults to ID)
        #[arg(long)]
        name: Option<String>,
        /// Structured executable argument (repeatable)
        #[arg(long = "arg", allow_hyphen_values = true)]
        args: Vec<String>,
        /// Child environment reference NAME or NAME=SOURCE_ENV (repeatable)
        #[arg(long = "env", value_name = "NAME[=SOURCE_ENV]")]
        env_from: Vec<String>,
        /// Print the persisted definition as JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove a configured ACP agent
    Remove {
        /// ACP Agent ID
        id: String,
        /// Print the removed definition as JSON
        #[arg(long)]
        json: bool,
    },
    /// Set the runtime mode (auto, system, managed) for an ACP agent
    Runtime {
        /// ACP Agent ID
        id: String,
        /// Runtime mode: auto, system, or managed
        mode: String,
        /// Print the updated definition as JSON
        #[arg(long)]
        json: bool,
    },
    /// Update one or all managed ACP agents from the ACP Registry
    Update {
        /// ACP Agent ID (omit when using --all)
        id: Option<String>,
        /// Update all installed Registry ACP agents
        #[arg(long)]
        all: bool,
        /// Print update results as JSON
        #[arg(long)]
        json: bool,
    },
    /// Roll back a managed ACP agent to its previously installed version
    Rollback {
        /// ACP Agent ID
        id: String,
        /// Print the rolled-back definition as JSON
        #[arg(long)]
        json: bool,
    },
    /// Diagnose ACP runtime discovery, protocol, auth, and compatibility
    Doctor {
        /// ACP Agent ID (omit to check all configured agents)
        id: Option<String>,
        /// Run deep checks (creates a session and runs a prompt; may consume model quota)
        #[arg(long)]
        deep: bool,
        /// Print diagnostic report as JSON
        #[arg(long)]
        json: bool,
    },
    /// Print the resolved user-level ACP configuration path
    ConfigPath,
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    /// Validate one Feature path relative to the project root
    #[arg(long, value_name = "PATH", conflicts_with = "all")]
    pub feature: Option<PathBuf>,
    /// Explicitly validate every discovered Feature in the project
    #[arg(long, conflicts_with = "feature")]
    pub all: bool,
    /// Emit the stable machine-readable report envelope
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ExportArgs {
    /// Export target (currently `behave` only)
    #[arg(long, value_enum, default_value = "behave")]
    pub target: ExportTargetArg,
    /// Feature path relative to project root
    #[arg(long)]
    pub feature: String,
    /// Output directory for the generated project
    #[arg(long, short = 'o', default_value = "tests-e2e")]
    pub out: String,
    /// Include Page Object modules under `pages/`
    #[arg(long, default_value_t = true)]
    pub with_po: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ExportTargetArg {
    Behave,
}

/// Subcommands for `teshi requirements`.
#[derive(Debug, Subcommand)]
pub enum RequirementsCommand {
    /// Read or replace project folders and saved query collections
    Organize {
        /// Project directory (default: current directory)
        #[arg(long)]
        project: Option<PathBuf>,
        /// JSON configuration; omit to read the current configuration
        #[arg(long)]
        file: Option<PathBuf>,
        /// Create a manual folder path, including missing ancestors
        #[arg(long, conflicts_with_all = ["file", "query", "assign"])]
        folder: Option<String>,
        /// Create or update a root query collection by name
        #[arg(long, requires = "condition", conflicts_with_all = ["file", "assign"])]
        query: Option<String>,
        /// Query expression: status=planned & priority=P1 (also supports |, !, tag=AI, and folder=AI/Chat)
        #[arg(long, requires = "query")]
        condition: Option<String>,
        /// Link requirement IDs to the folder supplied with --to
        #[arg(long, num_args = 1.., requires = "to", conflicts_with = "file")]
        assign: Vec<String>,
        /// Existing manual folder path for --assign
        #[arg(long, requires = "assign")]
        to: Option<String>,
    },
    /// Create a timestamp-named requirement (no implicit project association)
    Create {
        /// Title; must match the first Markdown heading when a body is supplied
        #[arg(long)]
        title: String,
        /// Complete Markdown document
        #[arg(long, conflicts_with = "stdin")]
        file: Option<PathBuf>,
        /// Read complete Markdown from stdin
        #[arg(long)]
        stdin: bool,
        /// Priority (P0 through P2)
        #[arg(long, value_parser = ["P0", "P1", "P2"])]
        priority: Option<String>,
        /// Explicit project to associate with planned status
        #[arg(long)]
        project: Option<PathBuf>,
        /// Iteration name
        #[arg(long)]
        iteration: Option<String>,
        /// Comma-separated tags; whitespace around each name is trimmed
        #[arg(long, value_delimiter = ',')]
        tags: Vec<String>,
        /// Machine-readable result or diagnostic
        #[arg(long)]
        json: bool,
    },
    /// Print the resolved user-level requirement store path
    Path,
    /// Import a project's legacy `requirements/` directory into the current store
    ImportProject {
        /// Project directory (default: current directory)
        #[arg(value_name = "PROJECT")]
        project: Option<PathBuf>,
        /// Show the import plan without writing files
        #[arg(long)]
        dry_run: bool,
        /// Apply a conflict remapping plan without an interactive prompt
        #[arg(long)]
        yes: bool,
    },
    /// List requirement documents in the current store
    List {
        /// Project directory (default: current directory)
        #[arg(long, conflicts_with_all = ["all_projects", "unassigned_project"])]
        project: Option<PathBuf>,
        /// Include every project and unassigned documents
        #[arg(long, conflicts_with = "unassigned_project")]
        all_projects: bool,
        /// Include only documents not linked to any project
        #[arg(long)]
        unassigned_project: bool,
        /// Include only documents in this iteration
        #[arg(long, conflicts_with = "unassigned")]
        iteration: Option<String>,
        /// Include only documents with no iteration
        #[arg(long)]
        unassigned: bool,
        /// Include only documents carrying this tag; repeat to require every tag
        #[arg(long = "tag", value_name = "TAG")]
        tags: Vec<String>,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// Link requirements to a project without resetting existing delivery states
    LinkProject {
        /// Requirement IDs, paths, or unique titles
        #[arg(value_name = "REF", required = true)]
        refs: Vec<String>,
        /// Project directory (default: current directory)
        #[arg(long)]
        project: Option<PathBuf>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove only this project's associations, retaining the shared documents
    UnlinkProject {
        /// Requirement IDs, paths, or unique titles
        #[arg(value_name = "REF", required = true)]
        refs: Vec<String>,
        /// Project directory (default: current directory)
        #[arg(long)]
        project: Option<PathBuf>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Record delivery state for an already linked requirement in one project
    SetProjectStatus {
        /// Requirement IDs, paths, or unique titles
        #[arg(value_name = "REF", required = true)]
        refs: Vec<String>,
        /// Project directory (default: current directory)
        #[arg(long)]
        project: Option<PathBuf>,
        /// Explicitly recorded state; acceptance is never inferred
        #[arg(long, value_parser = ["planned", "implemented", "verified"])]
        status: String,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Export linked Markdown and source identities as a portable JSON snapshot
    ExportProject {
        /// Project directory (default: current directory)
        #[arg(long)]
        project: Option<PathBuf>,
        /// New snapshot file; existing files are never overwritten
        #[arg(long)]
        output: PathBuf,
    },
    /// Print one requirement document
    Show {
        /// Document ID, relative path, or unique title
        #[arg(value_name = "REF")]
        reference: String,
        /// Machine-readable JSON envelope including the Markdown body
        #[arg(long)]
        json: bool,
    },
    /// Edit a requirement document with $VISUAL/$EDITOR, --file, or stdin
    Edit {
        /// Document ID, relative path, or unique title
        #[arg(value_name = "REF")]
        reference: String,
        /// Read replacement Markdown from this file instead of launching an editor
        #[arg(long)]
        file: Option<PathBuf>,
        /// Overwrite even if the on-disk revision changed
        #[arg(long)]
        force: bool,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Set the iteration for one or more documents
    SetIteration {
        /// Document ID, relative path, or unique title
        #[arg(value_name = "REF", required = true)]
        refs: Vec<String>,
        /// Iteration name to assign
        #[arg(long, required = true)]
        iteration: String,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Clear the iteration for one or more documents
    ClearIteration {
        /// Document ID, relative path, or unique title
        #[arg(value_name = "REF", required = true)]
        refs: Vec<String>,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Add tags to one or more documents, keeping tags they already have
    AddTags {
        /// Document ID, relative path, or unique title
        #[arg(value_name = "REF", required = true)]
        refs: Vec<String>,
        /// Tags to add
        #[arg(long, value_name = "TAG", value_delimiter = ',', required = true)]
        tags: Vec<String>,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove tags from one or more documents; tags they do not have are ignored
    RemoveTags {
        /// Document ID, relative path, or unique title
        #[arg(value_name = "REF", required = true)]
        refs: Vec<String>,
        /// Tags to remove
        #[arg(long, value_name = "TAG", value_delimiter = ',', required = true)]
        tags: Vec<String>,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove every tag from one or more documents
    ClearTags {
        /// Document ID, relative path, or unique title
        #[arg(value_name = "REF", required = true)]
        refs: Vec<String>,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Set how one tag is displayed; options not given keep their value
    #[command(group = clap::ArgGroup::new("change").required(true).multiple(true))]
    SetTagStyle {
        /// Tag name (case-sensitive); it need not be in use yet
        #[arg(value_name = "TAG")]
        tag: String,
        /// Display color: red, green, blue, yellow, magenta, cyan, or gray
        #[arg(
            long,
            value_name = "COLOR",
            group = "change",
            conflicts_with = "no_color"
        )]
        color: Option<String>,
        /// Remove the display color
        #[arg(long, group = "change")]
        no_color: bool,
        /// Show the tag as a colored badge before the title
        #[arg(long, group = "change", conflicts_with = "no_prefix")]
        prefix: bool,
        /// Show the tag after the title again
        #[arg(long, group = "change")]
        no_prefix: bool,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Restore a tag's default display (no color, after the title)
    ClearTagStyle {
        /// Tag name (case-sensitive)
        #[arg(value_name = "TAG")]
        tag: String,
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// List every tag with non-default display settings
    ListTagStyles {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
}

/// Subcommands for `teshi testpoints`.
#[derive(Debug, Subcommand)]
pub enum TestpointsCommand {
    /// List test points with their review state and requirement links
    List {
        /// Project directory containing `testpoints/testpoints.json`
        /// (default: current directory)
        #[arg(long, value_name = "PROJECT")]
        project: Option<PathBuf>,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// Add, remove, or retarget one requirement link
    Link {
        #[command(subcommand)]
        action: TestpointLinkCommand,
    },
}

/// Arguments shared by every `teshi testpoints link` subcommand.
#[derive(Debug, Args)]
pub struct TestpointArgs {
    /// Project directory containing `testpoints/testpoints.json`
    /// (default: current directory)
    #[arg(long, value_name = "PROJECT")]
    pub project: Option<PathBuf>,
    /// Test point ID such as `tp-1`
    #[arg(value_name = "TP_ID")]
    pub test_point_id: String,
    /// Machine-readable JSON envelope
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum TestpointLinkCommand {
    /// Append a resolved requirement link to an existing test point
    Add {
        #[command(flatten)]
        base: TestpointArgs,
        /// Requirement document ID in the current requirement store
        #[arg(long)]
        document: String,
        /// `START:END` Unicode scalar range inside the target document
        #[arg(long)]
        range: String,
    },
    /// Remove one requirement link; with no selector the test point must have exactly one
    Remove {
        #[command(flatten)]
        base: TestpointArgs,
        /// Match only links to this requirement document ID
        #[arg(long)]
        document: Option<String>,
        /// Match only the link at this `START:END` Unicode scalar range
        #[arg(long)]
        range: Option<String>,
    },
    /// Replace one requirement link's document or range instead of appending
    Update {
        #[command(flatten)]
        base: TestpointArgs,
        /// Match only links to this requirement document ID
        #[arg(long)]
        document: Option<String>,
        /// Match only the link at this `START:END` Unicode scalar range
        #[arg(long)]
        range: Option<String>,
        /// New target requirement document ID
        #[arg(long)]
        to_document: String,
        /// New `START:END` Unicode scalar range inside the target document
        #[arg(long)]
        to_range: String,
    },
}

/// Subcommands for `teshi workspace`.
#[derive(Debug, Subcommand)]
pub enum WorkspaceCommand {
    /// Create a workspace owning one or more existing directories
    New {
        /// Display name, unique among workspaces
        #[arg(long)]
        name: String,
        /// Directory to include; repeat for several directories
        #[arg(long = "dir", value_name = "PATH", num_args = 1..)]
        dirs: Vec<PathBuf>,
        /// Repository to create a linked worktree from; added as the first directory
        #[arg(long, value_name = "REPO")]
        from: Option<PathBuf>,
        /// New branch for the worktree created by --from
        #[arg(long)]
        branch: Option<String>,
        /// Directory for the worktree created by --from
        #[arg(long, value_name = "PATH")]
        worktree: Option<PathBuf>,
        /// Base revision for the worktree created by --from (default: repository HEAD)
        #[arg(long)]
        base: Option<String>,
        /// Shared build directory for every workspace directory (default for Cargo projects: <first directory>/target)
        #[arg(long, value_name = "PATH")]
        target_dir: Option<PathBuf>,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// Add a directory to a workspace, optionally creating it as a linked worktree
    Attach {
        /// Directory to register; with --from, the new worktree's location
        #[arg(value_name = "PATH")]
        path: PathBuf,
        /// Workspace id or name; optional when exactly one workspace exists
        #[arg(long)]
        workspace: Option<String>,
        /// Repository to create PATH from as a linked worktree
        #[arg(long, value_name = "REPO")]
        from: Option<PathBuf>,
        /// New branch for the worktree created by --from
        #[arg(long)]
        branch: Option<String>,
        /// Base revision for the worktree created by --from (default: repository HEAD)
        #[arg(long)]
        base: Option<String>,
        /// Skip workspace.toml initialization for the new directory
        #[arg(long)]
        no_init: bool,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// Apply workspace.toml to workspace directories (copy declared files, run setup commands)
    Init {
        /// Workspace id or name; optional when exactly one workspace exists
        #[arg(long)]
        workspace: Option<String>,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// Remove a directory; linked git worktrees are deleted, branches are kept
    Archive {
        /// Directory name or path
        #[arg(value_name = "DIRECTORY")]
        member: String,
        /// Workspace id or name; optional when exactly one workspace exists
        #[arg(long)]
        workspace: Option<String>,
        /// Delete a worktree that has uncommitted changes or holds the shared build directory
        #[arg(long)]
        force: bool,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// List registered workspaces and their directories
    List {
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// Show one workspace; defaults to the workspace owning the current directory
    Show {
        /// Workspace id or name
        #[arg(value_name = "WORKSPACE")]
        workspace: Option<String>,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// Rename a workspace
    Rename {
        /// Workspace id, unique prefix, or name
        #[arg(value_name = "WORKSPACE")]
        workspace: String,
        /// New display name
        #[arg(value_name = "NEW_NAME")]
        new_name: String,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// Remove a workspace from the registry without deleting the directories
    Delete {
        /// Workspace id, unique prefix, or name
        #[arg(value_name = "WORKSPACE")]
        workspace: String,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// Add a read-only reference directory (docs, specs, related source)
    AddRef {
        /// Directory to attach as agent context
        #[arg(value_name = "PATH")]
        path: PathBuf,
        /// Workspace id or name; optional when exactly one workspace exists
        #[arg(long)]
        workspace: Option<String>,
        /// Optional alias shown in listings
        #[arg(long)]
        label: Option<String>,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// Remove a reference directory by path or label
    RemoveRef {
        /// Stored path or alias of the reference directory
        #[arg(value_name = "PATH_OR_LABEL")]
        path_or_label: String,
        /// Workspace id or name; optional when exactly one workspace exists
        #[arg(long)]
        workspace: Option<String>,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
}

/// Subcommands for `teshi approval`.
#[derive(Debug, Subcommand)]
pub enum ApprovalCommand {
    /// List remembered ACP permission grants
    List {
        /// Restrict to this workspace id or name
        #[arg(long, value_name = "NAME|ID")]
        workspace: Option<String>,
        /// Restrict to this unregistered directory
        #[arg(long, value_name = "PATH", conflicts_with = "workspace")]
        workdir: Option<PathBuf>,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
    /// Forget remembered ACP permission grants
    Clear {
        /// Forget grants for this workspace id or name
        #[arg(long, value_name = "NAME|ID")]
        workspace: Option<String>,
        /// Forget grants for this unregistered directory
        #[arg(long, value_name = "PATH", conflicts_with = "workspace")]
        workdir: Option<PathBuf>,
        /// Forget every stored grant
        #[arg(long, conflicts_with_all = ["workspace", "workdir"])]
        all: bool,
        /// Machine-readable JSON envelope
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum StepsCommand {
    /// List indexed step catalog with reuse statistics
    Catalog(StepsCatalogArgs),
    /// Set the active Gherkin step for locator recording
    Select(StepsSelectArgs),
    /// List steps that still need confirmed bindings
    Unbound(StepsFeatureArgs),
    /// Select the next unbound step and write active-step.json
    NextUnbound(StepsFeatureArgs),
    /// Write a pending locator proposal for the selected active step
    Propose(StepsProposeArgs),
    /// Confirm the pending proposal and persist it to step-bindings
    Confirm(StepsConfirmArgs),
    /// Reject the pending proposal
    Reject,
    /// Wait until the pending proposal is confirmed or rejected
    Wait(StepsWaitArgs),
    /// Resolve confirmed bindings for a feature
    Resolve(StepsResolveArgs),
    /// List persisted bindings and pending status for a feature
    List(StepsListArgs),
    /// Remove a confirmed binding for one step line
    Unbind(StepsUnbindArgs),
    /// Set or clear the feature-level execution target
    SetTarget(StepsSetTargetArgs),
}

/// Writes the Feature-level target that replay prepares before the first case.
#[derive(Debug, Args)]
pub struct StepsSetTargetArgs {
    /// Feature path relative to the project root
    #[arg(long)]
    pub feature: String,
    /// Target kind (`winapp` or `browser`)
    #[arg(long, default_value = "winapp")]
    pub kind: String,
    /// Name of a `[targets.<name>]` profile in `teshi.toml`
    #[arg(long)]
    pub profile: Option<String>,
    /// Window title fragment used when attaching without launching
    #[arg(long)]
    pub title: Option<String>,
    /// Process name used when attaching without launching
    #[arg(long)]
    pub process_name: Option<String>,
    /// Process id used when attaching without launching
    #[arg(long)]
    pub pid: Option<u32>,
    /// Window handle used when attaching without launching
    #[arg(long)]
    pub hwnd: Option<u64>,
    /// Remove the feature-level target instead of writing one
    #[arg(long)]
    pub clear: bool,
}

#[derive(Debug, Args)]
pub struct StepsProposeArgs {
    /// Candidate selector strategy, e.g. css
    #[arg(long, default_value = "css")]
    pub strategy: String,
    /// Candidate selector value; optional for navigate actions
    #[arg(long, alias = "selector")]
    pub value: Option<String>,
    /// Action to execute during replay
    #[arg(long, default_value = "click")]
    pub action: String,
    /// Optional input value for fill/assert_text/select/press_key/navigate
    #[arg(long)]
    pub value_arg: Option<String>,
    /// Candidate rank
    #[arg(long, default_value_t = 1)]
    pub rank: u32,
    /// Confidence in the selector, from 0.0 to 1.0
    #[arg(long, default_value_t = 0.8)]
    pub confidence: f64,
    /// Rationale shown in Desktop/web before confirmation
    #[arg(long, default_value = "Proposed by terminal agent")]
    pub rationale: String,
    /// Whether the primary candidate was highlighted successfully
    #[arg(long, default_value_t = false)]
    pub highlight_applied: bool,
    /// Require active-step.json line to match before proposing
    #[arg(long)]
    pub line: Option<usize>,
}

#[derive(Debug, Args)]
pub struct StepsConfirmArgs {
    /// Candidate rank to persist
    #[arg(long, default_value_t = 1)]
    pub rank: u32,
    /// Override selector value before persisting
    #[arg(long, alias = "selector")]
    pub value: Option<String>,
}

#[derive(Debug, Args)]
pub struct StepsWaitArgs {
    /// Terminal state to wait for
    #[arg(long, value_enum, default_value = "either")]
    pub until: WaitUntilArg,
    /// Timeout in seconds
    #[arg(long, default_value_t = 120)]
    pub timeout: u64,
    /// On timeout, auto-confirm pending proposal (or reject on step mismatch)
    #[arg(long)]
    pub auto_confirm: bool,
}

#[derive(Debug, Args)]
pub struct StepsResolveArgs {
    /// Feature path relative to the project root; defaults to active step feature
    #[arg(long)]
    pub feature: Option<String>,
    /// Only include bindings up to this source line
    #[arg(long)]
    pub until_line: Option<usize>,
}

#[derive(Debug, Args)]
pub struct StepsListArgs {
    /// Feature path relative to the project root; defaults to active step feature
    #[arg(long)]
    pub feature: Option<String>,
}

#[derive(Debug, Args)]
pub struct StepsSelectArgs {
    /// Feature path relative to the project root
    #[arg(long)]
    pub feature: String,
    /// 1-based source line of the Gherkin step
    #[arg(long)]
    pub line: usize,
}

#[derive(Debug, Args)]
pub struct StepsUnbindArgs {
    /// Feature path relative to the project root
    #[arg(long)]
    pub feature: String,
    /// 1-based source line of the Gherkin step
    #[arg(long)]
    pub line: usize,
}

#[derive(Debug, Args)]
pub struct StepsFeatureArgs {
    /// Feature path relative to the project root; defaults to active step feature
    #[arg(long)]
    pub feature: Option<String>,
}

#[derive(Debug, Args)]
pub struct StepsCatalogArgs {
    /// Project root directory (default: current directory)
    #[arg(long)]
    pub project_root: Option<String>,
    /// Minimum reuse count to include
    #[arg(long)]
    pub min_count: Option<usize>,
    /// Maximum number of entries to return
    #[arg(long)]
    pub top: Option<usize>,
    /// Omit location details from output
    #[arg(long)]
    pub no_locations: bool,
    /// Output format (json or text)
    #[arg(long, default_value = "json")]
    pub format: String,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum WaitUntilArg {
    Confirmed,
    Rejected,
    Either,
}

#[derive(Debug, Subcommand)]
pub enum BrowserCommand {
    /// List, approve, or revoke user-scoped Chrome extension pairing.
    Pairing {
        #[command(subcommand)]
        action: BrowserPairingCommand,
    },
    /// List registered browser-profile sessions and health
    Sessions,
    /// List windows and tabs for one browser-profile session
    Tabs(BrowserSessionArgs),
    /// Look up browser Profiles by opaque ID, label, browser name, or tab ID
    Lookup(BrowserLookupArgs),
    /// Set or clear a unique live Profile label
    ProfileLabel {
        #[command(subcommand)]
        action: BrowserProfileLabelCommand,
    },
    /// Mutate tabs, windows, and optional tab groups under a Profile lease
    Tab {
        #[command(subcommand)]
        action: BrowserTabCommand,
    },
    /// Acquire, renew, or release an exclusive browser-session lease
    Lease {
        #[command(subcommand)]
        action: BrowserLeaseCommand,
    },
    /// Manage explicit short-lived privileged browser capability grants
    Grant {
        #[command(subcommand)]
        action: BrowserGrantCommand,
    },
    /// List bounded metadata-only privileged audit records
    Audit(BrowserAuditArgs),
    /// Execute bounded arbitrary JavaScript under an explicit grant
    Javascript(BrowserJavascriptArgs),
    /// Execute a policy-allowlisted page-scoped raw CDP method
    Cdp(BrowserCdpArgs),
    /// List Cookies scoped to the selected tab (values need a second grant)
    Cookies(BrowserCookiesArgs),
    /// Read or set one allowlisted setting for the selected tab origin
    ContentSetting(BrowserContentSettingArgs),
    /// List bounded extension metadata (mutations remain disabled)
    Extensions(BrowserExtensionsArgs),
    /// Read page accessibility and interactive element snapshot
    Snapshot(BrowserSnapshotArgs),
    /// Read rendered page text, including static content and form descriptions
    Scan(BrowserScanArgs),
    /// Navigate the active browser tab to an explicit URL
    Navigate(BrowserNavigateArgs),
    /// Highlight a selector in the active browser
    Highlight(BrowserSelectorArgs),
    /// Clear active browser highlight
    ClearHighlight(BrowserTargetArgs),
    /// Execute one locator action in the active browser
    Execute(Box<BrowserExecuteArgs>),
    /// Replay confirmed step bindings
    Replay(BrowserReplayArgs),
    /// Start headless Playwright sidecar for CI/scripts (writes `.teshi/cdp-endpoint.json`)
    ServeEmbedded(BrowserServeEmbeddedArgs),
    /// Check sidecar health (TCP + snapshot probe)
    Doctor,
    /// Restart embedded sidecar and refresh `.teshi/cdp-endpoint.json`
    Reconnect(BrowserReconnectArgs),
    /// Highlight + execute a locator and append verification log (RVP R4–R5)
    Verify(BrowserVerifyArgs),
    /// Probe an element for the best-priority locator (testid > role > label > ...)
    Enhance(BrowserSelectorArgs),
    /// Execute a locator with automatic self-healing retry chain
    HealExecute(BrowserExecuteArgs),
    /// Generate and verify ranked Playwright locator candidates
    Locator(BrowserLocatorArgs),
    /// Re-verify one structured Playwright locator candidate
    LocatorVerify(BrowserLocatorVerifyArgs),
    /// Capture screenshot evidence tied to a target and page revision
    Evidence(BrowserEvidenceArgs),
    /// Capture a viewport screenshot into managed artifact storage
    Screenshot(BrowserScreenshotArgs),
    /// Generate a PDF into managed artifact storage
    Pdf(BrowserPdfArgs),
    /// Capture bounded console diagnostics (requires p1.observability_artifacts)
    Console {
        #[command(subcommand)]
        action: BrowserConsoleCommand,
    },
    /// Capture bounded network metadata and explicit response bodies (requires P1)
    Network {
        #[command(subcommand)]
        action: BrowserNetworkCommand,
    },
    /// Explicitly remove managed browser artifact files
    ArtifactCleanup(BrowserArtifactCleanupArgs),
}

#[derive(Debug, Subcommand)]
pub enum BrowserPairingCommand {
    /// Show durable trusted origins and live pending pairing requests.
    List,
    /// Explicitly approve one exact Origin or its 32-character extension ID.
    Approve(BrowserPairingApproveArgs),
    /// Revoke one exact Origin or its 32-character extension ID.
    Remove(BrowserPairingOriginArgs),
}

#[derive(Debug, Args)]
pub struct BrowserPairingApproveArgs {
    /// Exact chrome-extension:// origin, or the extension ID shown by pairing list.
    pub origin: String,
    /// Optional display-only label retained with the durable identity.
    #[arg(long)]
    pub display_name: Option<String>,
}

#[derive(Debug, Args)]
pub struct BrowserPairingOriginArgs {
    /// Exact chrome-extension:// origin, or the extension ID shown by pairing list.
    pub origin: String,
}

#[derive(Debug, Args, Default)]
pub struct BrowserTargetArgs {
    /// Opaque browser extension session identifier
    #[arg(long)]
    pub session: Option<String>,
    /// Browser-local window identifier
    #[arg(long, requires = "session")]
    pub window: Option<i64>,
    /// Browser-local tab identifier
    #[arg(long, requires = "session")]
    pub tab: Option<i64>,
    /// Exclusive browser-session lease token
    #[arg(long, requires = "session", allow_hyphen_values = true)]
    pub lease_token: Option<String>,
}

#[derive(Debug, Args)]
pub struct BrowserSessionArgs {
    /// Opaque browser extension session identifier
    #[arg(long)]
    pub session: String,
}

#[derive(Debug, Args)]
pub struct BrowserLookupArgs {
    #[arg(long)]
    pub session: Option<String>,
    #[arg(long)]
    pub label: Option<String>,
    #[arg(long)]
    pub browser_name: Option<String>,
    #[arg(long)]
    pub tab: Option<i64>,
}

#[derive(Debug, Subcommand)]
pub enum BrowserProfileLabelCommand {
    Set(BrowserProfileLabelSetArgs),
    Clear(BrowserSessionArgs),
}

#[derive(Debug, Args)]
pub struct BrowserProfileLabelSetArgs {
    #[arg(long)]
    pub session: String,
    #[arg(long)]
    pub label: String,
}

#[derive(Debug, Subcommand)]
pub enum BrowserTabCommand {
    Open(BrowserTabOpenArgs),
    Close(BrowserTargetArgs),
    Activate(BrowserTabActivateArgs),
    NewWindow(BrowserNewWindowArgs),
    Group(BrowserTabGroupArgs),
}

#[derive(Debug, Args)]
pub struct BrowserTabOpenArgs {
    pub url: String,
    #[arg(long)]
    pub active: bool,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserTabActivateArgs {
    #[arg(long)]
    pub focus_window: bool,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserNewWindowArgs {
    pub url: String,
    #[arg(long)]
    pub focused: bool,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserTabGroupArgs {
    #[arg(long = "tab-id", required = true)]
    pub tab_ids: Vec<i64>,
    #[arg(long)]
    pub title: Option<String>,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Subcommand)]
pub enum BrowserLeaseCommand {
    /// Acquire an exclusive browser-profile lease
    Acquire(BrowserLeaseAcquireArgs),
    /// Renew a matching browser-profile lease
    Renew(BrowserLeaseRenewArgs),
    /// Release a matching browser-profile lease
    Release(BrowserLeaseReleaseArgs),
}

#[derive(Debug, Subcommand)]
pub enum BrowserGrantCommand {
    /// Create a target-, project-, caller-, user-, and broker-bound grant
    Create(BrowserGrantCreateArgs),
    /// List active grant metadata without reusable secret tokens
    List(BrowserGrantListArgs),
    /// Revoke a grant by its public identifier
    Revoke(BrowserGrantRevokeArgs),
    /// Remove grants whose bounded lifetime has elapsed
    Expire,
}

#[derive(Debug, Args)]
pub struct BrowserGrantCreateArgs {
    #[arg(long, value_parser = ["javascript", "raw-cdp", "cookies", "cookie-values", "content-settings", "extension-management"])]
    pub capability: String,
    #[arg(long, default_value_t = 300)]
    pub ttl: u64,
    /// Confirm an interactive grant after reviewing its exact capability
    #[arg(long, conflicts_with = "non_interactive")]
    pub yes: bool,
    /// Request a policy-gated non-interactive grant
    #[arg(long)]
    pub non_interactive: bool,
    /// Exact capability acknowledgement required with --non-interactive
    #[arg(long, requires = "non_interactive")]
    pub acknowledge_capability: Option<String>,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserGrantListArgs {
    #[arg(long)]
    pub session: Option<String>,
}

#[derive(Debug, Args)]
pub struct BrowserGrantRevokeArgs {
    pub grant_id: String,
}

#[derive(Debug, Args)]
pub struct BrowserAuditArgs {
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u64).range(1..=1000))]
    pub limit: u64,
}

#[derive(Debug, Args)]
pub struct BrowserJavascriptArgs {
    #[arg(long, group = "javascript_source", required = true)]
    pub expression: Option<String>,
    #[arg(long, group = "javascript_source")]
    pub file: Option<PathBuf>,
    #[arg(long)]
    pub grant_token: String,
    #[arg(long)]
    pub page_revision: Option<String>,
    #[arg(long, default_value_t = 5000)]
    pub timeout_ms: u64,
    #[arg(long, default_value_t = 65_536, value_parser = clap::value_parser!(u64).range(1..=1_048_576))]
    pub max_result_bytes: u64,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserCdpArgs {
    pub method: String,
    #[arg(long, group = "cdp_params")]
    pub params_json: Option<String>,
    #[arg(long, group = "cdp_params")]
    pub params_file: Option<PathBuf>,
    #[arg(long)]
    pub grant_token: String,
    #[arg(long)]
    pub page_revision: Option<String>,
    #[arg(long, default_value_t = 65_536, value_parser = clap::value_parser!(u64).range(1..=1_048_576))]
    pub max_result_bytes: u64,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserCookiesArgs {
    /// Metadata-access grant token (`cookies`)
    #[arg(long)]
    pub grant_token: String,
    /// Include values; requires --value-grant-token for `cookie-values`
    #[arg(long, requires = "value_grant_token")]
    pub include_values: bool,
    /// Separate value-access grant token (`cookie-values`)
    #[arg(long, requires = "include_values")]
    pub value_grant_token: Option<String>,
    #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u64).range(1..=500))]
    pub max_entries: u64,
    #[arg(long, default_value_t = 262_144, value_parser = clap::value_parser!(u64).range(1..=1_048_576))]
    pub max_result_bytes: u64,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserContentSettingArgs {
    /// Allowlisted setting name (notifications, popups, geolocation, camera, microphone, automatic_downloads)
    pub setting: String,
    /// Set an origin-scoped value; omit to read (allow, block, ask)
    #[arg(long, value_parser = ["allow", "block", "ask"])]
    pub value: Option<String>,
    #[arg(long)]
    pub grant_token: String,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserExtensionsArgs {
    #[arg(long)]
    pub grant_token: String,
    #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u64).range(1..=500))]
    pub max_entries: u64,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserLeaseAcquireArgs {
    /// Opaque browser extension session identifier
    #[arg(long)]
    pub session: String,
    /// Display-only lease owner label
    #[arg(long, default_value = "teshi-cli")]
    pub owner: String,
    /// Requested lease idle timeout in seconds (bounded by the broker)
    #[arg(long, default_value_t = DEFAULT_BROWSER_LEASE_TTL_SECS)]
    pub ttl: u64,
}

#[derive(Debug, Args)]
pub struct BrowserLeaseRenewArgs {
    /// Opaque browser extension session identifier
    #[arg(long)]
    pub session: String,
    /// Secret lease token returned by acquisition
    #[arg(long, allow_hyphen_values = true)]
    pub lease_token: String,
    /// Requested lease idle timeout in seconds (bounded by the broker)
    #[arg(long, default_value_t = DEFAULT_BROWSER_LEASE_TTL_SECS)]
    pub ttl: u64,
}

#[derive(Debug, Args)]
pub struct BrowserLeaseReleaseArgs {
    /// Opaque browser extension session identifier
    #[arg(long)]
    pub session: String,
    /// Secret lease token returned by acquisition
    #[arg(long, allow_hyphen_values = true)]
    pub lease_token: String,
}

#[derive(Debug, Args)]
pub struct BrowserScanArgs {
    /// Optional CSS selector limiting the content scope
    #[arg(long)]
    pub selector: Option<String>,
    /// Unicode character offset into normalized page text
    #[arg(long, default_value_t = 0)]
    pub offset: u64,
    /// Maximum Unicode characters to return
    #[arg(long, default_value_t = 35000, value_parser = clap::value_parser!(u64).range(1..=100000))]
    pub limit: u64,
    /// Explicitly select text output (scan always returns structured text)
    #[arg(long)]
    pub text_only: bool,
    /// Timeout in milliseconds
    #[arg(long, default_value_t = 60000)]
    pub timeout_ms: u64,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserSnapshotArgs {
    /// Timeout in milliseconds waiting for the sidecar response
    #[arg(long, default_value_t = 60_000)]
    pub timeout_ms: u64,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserNavigateArgs {
    /// URL to open in the active browser tab
    pub url: String,
    /// Timeout in milliseconds
    #[arg(long, default_value_t = 15000)]
    pub timeout_ms: u64,
    /// Return bounded before/after page summaries and a structured diff
    #[arg(long)]
    pub monitor: bool,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserSelectorArgs {
    /// CSS selector to highlight
    pub selector: String,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserExecuteArgs {
    /// CSS compatibility selector (mutually exclusive with --reference/--candidate-json)
    #[arg(long, group = "browser_element_input")]
    pub selector: Option<String>,
    /// Revision-bound compact snapshot reference such as @e1
    #[arg(long, group = "browser_element_input")]
    pub reference: Option<String>,
    /// Structured Playwright locator candidate JSON
    #[arg(long, group = "browser_element_input")]
    pub candidate_json: Option<String>,
    /// Snapshot identity required when constraining a compact reference
    #[arg(long)]
    pub snapshot_id: Option<String>,
    /// Expected page-context revision
    #[arg(long)]
    pub page_revision: Option<String>,
    /// Action to execute
    #[arg(long, default_value = "click")]
    pub action: String,
    /// Optional input value for fill/assert_text/select/press_key
    #[arg(long)]
    pub value_arg: Option<String>,
    /// Explicit project-authorized local file to upload (repeatable; upload action only)
    #[arg(long = "file")]
    pub files: Vec<PathBuf>,
    /// Timeout in milliseconds
    #[arg(long, default_value_t = 5000)]
    pub timeout_ms: u64,
    /// Wait until URL contains this value after the action
    #[arg(long, group = "browser_wait")]
    pub wait_url: Option<String>,
    /// Wait until visible page text contains this value
    #[arg(long, group = "browser_wait")]
    pub wait_text: Option<String>,
    /// Wait for the selected element state: visible, hidden, enabled, disabled
    #[arg(long, group = "browser_wait")]
    pub wait_state: Option<String>,
    /// Wait for the page revision to change from --page-revision
    #[arg(long, group = "browser_wait", requires = "page_revision")]
    pub wait_revision_change: bool,
    /// Wait for bounded document load completion
    #[arg(long, group = "browser_wait")]
    pub wait_load: bool,
    /// Allow pointer action to focus/activate the target browser window
    #[arg(long)]
    pub focus: bool,
    /// Return bounded before/after page summaries and a structured diff
    #[arg(long)]
    pub monitor: bool,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserReplayArgs {
    /// Feature path relative to project root; defaults to active step feature
    #[arg(long)]
    pub feature: Option<String>,
    /// Replay one named scenario, including its background and all source steps
    #[arg(long)]
    pub scenario: Option<String>,
    /// Only replay bindings up to this source line
    #[arg(long)]
    pub until_line: Option<usize>,
    /// Print planned actions without executing them
    #[arg(long)]
    pub dry_run: bool,
    /// Replay without prompting between steps
    #[arg(long)]
    pub non_interactive: bool,
    /// Alias for --non-interactive
    #[arg(long)]
    pub yes: bool,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
    /// Report this replay as runner protocol case events for CASE_ID on
    /// stdout (used by the `builtin = "browser"` runner); progress goes to stderr
    #[arg(long, value_name = "CASE_ID", hide = true)]
    pub emit_runner_protocol: Option<String>,
    /// Evidence directory owned by the spawning runner; captures and protocol
    /// events are written for it instead of a private run.
    #[arg(long, value_name = "DIR", hide = true)]
    pub evidence_dir: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct BrowserServeEmbeddedArgs {
    /// Project directory (default: current working directory)
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// Navigate the embedded browser to this URL after the sidecar starts
    #[arg(long)]
    pub navigate: Option<String>,
}

#[derive(Debug, Args)]
pub struct BrowserReconnectArgs {
    /// Navigate after reconnect (default: last page_url from cdp-endpoint.json)
    #[arg(long)]
    pub navigate: Option<String>,
    /// Seconds to wait for the new sidecar (default 45)
    #[arg(long, default_value_t = 45)]
    pub wait_secs: u64,
}

#[derive(Debug, Args)]
pub struct BrowserVerifyArgs {
    /// Step line this verification applies to (for strict propose gate)
    #[arg(long)]
    pub step_line: u32,
    /// CSS selector
    #[arg(long)]
    pub selector: String,
    /// Locator action (must match a future `steps propose --action`)
    #[arg(long, default_value = "click")]
    pub action: String,
    /// Optional value for fill/type/assert_text/select/press_key
    #[arg(long)]
    pub value_arg: Option<String>,
    /// Timeout in milliseconds
    #[arg(long, default_value_t = 5000)]
    pub timeout_ms: u64,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
}

#[derive(Debug, Args)]
pub struct BrowserLocatorArgs {
    #[command(flatten)]
    pub target: BrowserTargetArgs,
    /// Human-readable element purpose
    #[arg(long)]
    pub purpose: Option<String>,
    /// Expected visible or accessible text
    #[arg(long)]
    pub text: Option<String>,
    /// Expected accessible role
    #[arg(long)]
    pub role: Option<String>,
    /// Snapshot-local element reference
    #[arg(long)]
    pub element_ref: Option<String>,
    /// Selected Gherkin step text
    #[arg(long)]
    pub gherkin_step: Option<String>,
    /// Override a project test-id attribute (repeatable)
    #[arg(long = "test-id-attribute")]
    pub test_id_attributes: Vec<String>,
    /// Operation timeout in milliseconds
    #[arg(long, default_value_t = 60_000)]
    pub timeout_ms: u64,
}

#[derive(Debug, Args)]
pub struct BrowserLocatorVerifyArgs {
    #[command(flatten)]
    pub target: BrowserTargetArgs,
    /// Structured locator candidate JSON returned by `browser locator`
    #[arg(long)]
    pub candidate_json: String,
    /// Expected page-context revision
    #[arg(long)]
    pub page_revision: String,
    /// Operation timeout in milliseconds
    #[arg(long, default_value_t = 30_000)]
    pub timeout_ms: u64,
}

#[derive(Debug, Args)]
pub struct BrowserEvidenceArgs {
    #[command(flatten)]
    pub target: BrowserTargetArgs,
    /// Expected page-context revision
    #[arg(long)]
    pub page_revision: String,
    /// Operation timeout in milliseconds
    #[arg(long, default_value_t = 30_000)]
    pub timeout_ms: u64,
}

#[derive(Debug, Args)]
pub struct BrowserScreenshotArgs {
    #[command(flatten)]
    pub target: BrowserTargetArgs,
    /// Optional expected page-context revision
    #[arg(long)]
    pub page_revision: Option<String>,
    /// Revision-bound compact element reference
    #[arg(long)]
    pub reference: Option<String>,
    /// Structured Playwright locator candidate JSON
    #[arg(long)]
    pub candidate_json: Option<String>,
    /// CSS compatibility selector for an element screenshot
    #[arg(long)]
    pub selector: Option<String>,
    /// Snapshot identity constraining --reference
    #[arg(long)]
    pub snapshot_id: Option<String>,
    /// Image format: png or jpeg
    #[arg(long, default_value = "png")]
    pub format: String,
    /// JPEG quality from 0 to 100 (JPEG only)
    #[arg(long)]
    pub quality: Option<u8>,
    /// Capture the full scrollable page instead of only the viewport
    #[arg(long)]
    pub full_page: bool,
    /// Operation timeout in milliseconds
    #[arg(long, default_value_t = 30_000)]
    pub timeout_ms: u64,
}

#[derive(Debug, Args)]
pub struct BrowserPdfArgs {
    #[command(flatten)]
    pub target: BrowserTargetArgs,
    #[arg(long)]
    pub page_revision: Option<String>,
    /// Paper format such as A4, Letter, or Legal
    #[arg(long, default_value = "A4")]
    pub paper: String,
    #[arg(long)]
    pub landscape: bool,
    /// Render scale from 0.1 to 2.0
    #[arg(long, default_value_t = 1.0)]
    pub scale: f64,
    #[arg(long)]
    pub print_background: bool,
    #[arg(long, default_value_t = 30_000)]
    pub timeout_ms: u64,
}

#[derive(Debug, Args)]
pub struct BrowserArtifactCleanupArgs {
    /// Exact managed artifact path to remove (repeatable)
    #[arg(long = "path", required = true)]
    pub paths: Vec<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum BrowserConsoleCommand {
    /// Start target-scoped bounded console capture
    Start(BrowserConsoleStartArgs),
    /// List captured console events with optional tighter limits
    List(BrowserConsoleListArgs),
    /// Clear retained events while capture remains active
    Clear(BrowserTargetArgs),
    /// Stop capture and discard retained events
    Stop(BrowserTargetArgs),
}

#[derive(Debug, Args)]
pub struct BrowserConsoleStartArgs {
    #[command(flatten)]
    pub target: BrowserTargetArgs,
    /// Levels to retain: debug,log,info,warn,error (comma-separated or repeatable)
    #[arg(long, value_delimiter = ',')]
    pub level: Vec<String>,
    #[arg(long)]
    pub max_age_ms: Option<u64>,
    #[arg(long)]
    pub max_entries: Option<u64>,
    #[arg(long)]
    pub max_bytes: Option<u64>,
    /// Additional sensitive field name to redact (repeatable)
    #[arg(long = "sensitive-field")]
    pub sensitive_fields: Vec<String>,
}

#[derive(Debug, Args)]
pub struct BrowserConsoleListArgs {
    #[command(flatten)]
    pub target: BrowserTargetArgs,
    #[arg(long, value_delimiter = ',')]
    pub level: Vec<String>,
    #[arg(long)]
    pub max_age_ms: Option<u64>,
    #[arg(long)]
    pub max_entries: Option<u64>,
    #[arg(long)]
    pub max_bytes: Option<u64>,
}

#[derive(Debug, Subcommand)]
pub enum BrowserNetworkCommand {
    /// Start target-scoped metadata-only network capture
    Start(BrowserNetworkStartArgs),
    /// List captured request/response metadata without bodies
    List(BrowserNetworkListArgs),
    /// Get one request's metadata and optionally its bounded response body
    Detail(BrowserNetworkDetailArgs),
    /// Clear retained request metadata while capture remains active
    Clear(BrowserTargetArgs),
    /// Stop capture and discard retained request metadata
    Stop(BrowserTargetArgs),
}

#[derive(Debug, Args)]
pub struct BrowserNetworkStartArgs {
    #[command(flatten)]
    pub target: BrowserTargetArgs,
    /// Exact hostname to capture (repeatable)
    #[arg(long = "host", required = true, value_parser = normalize_exact_hostname)]
    pub hosts: Vec<String>,
    /// Retain bounded raw request bodies for matching requests
    #[arg(long)]
    pub request_body: bool,
    /// Maximum bytes retained from each request body
    #[arg(long, requires = "request_body", value_parser = clap::value_parser!(u64).range(1..))]
    pub max_request_body_bytes: Option<u64>,
    #[arg(long)]
    pub max_age_ms: Option<u64>,
    #[arg(long)]
    pub max_entries: Option<u64>,
    #[arg(long)]
    pub max_bytes: Option<u64>,
    /// Maximum decoded response body bytes returned by an explicit detail request
    #[arg(long)]
    pub max_body_bytes: Option<u64>,
    /// Additional sensitive header or query-field name to redact (repeatable)
    #[arg(long = "sensitive-field")]
    pub sensitive_fields: Vec<String>,
}

/// Validates and canonicalizes one exact network-capture hostname.
///
/// # Errors
///
/// Returns an error when the input contains URL components, wildcards,
/// credentials, non-ASCII characters, or invalid DNS label syntax.
pub(crate) fn normalize_exact_hostname(value: &str) -> Result<String, String> {
    if value.is_empty() || value.trim() != value {
        return Err("hostname must not be empty or contain surrounding whitespace".into());
    }
    if value.contains("://") {
        return Err("hostname must not include a URL scheme".into());
    }
    if value.contains('@') {
        return Err("hostname must not include credentials".into());
    }
    if value.contains(':') {
        return Err("hostname must not include a port".into());
    }
    if value.chars().any(|character| "/\\?#".contains(character)) {
        return Err("hostname must not include a path, query, or fragment".into());
    }
    if value.contains('*') {
        return Err("hostname must not include a wildcard".into());
    }
    if !value.is_ascii() {
        return Err("hostname must contain only ASCII characters".into());
    }
    if value.ends_with("..") {
        return Err("hostname may have at most one trailing dot".into());
    }

    let normalized = value
        .strip_suffix('.')
        .unwrap_or(value)
        .to_ascii_lowercase();
    if normalized.is_empty() || normalized.len() > 253 {
        return Err("hostname must contain between 1 and 253 characters".into());
    }
    if normalized.split('.').any(|label| {
        label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    }) {
        return Err(
            "hostname labels must use 1-63 ASCII letters, digits, or interior hyphens".into(),
        );
    }
    Ok(normalized)
}

#[derive(Debug, Args)]
pub struct BrowserNetworkListArgs {
    #[command(flatten)]
    pub target: BrowserTargetArgs,
    #[arg(long)]
    pub max_age_ms: Option<u64>,
    #[arg(long)]
    pub max_entries: Option<u64>,
    #[arg(long)]
    pub max_bytes: Option<u64>,
}

#[derive(Debug, Args)]
pub struct BrowserNetworkDetailArgs {
    /// CDP request identifier returned by `browser network list`
    pub network_request_id: String,
    #[command(flatten)]
    pub target: BrowserTargetArgs,
    /// Explicitly request the bounded response body; omitted by default
    #[arg(long)]
    pub include_body: bool,
    #[arg(long, requires = "include_body")]
    pub max_body_bytes: Option<u64>,
}

#[derive(Debug, Subcommand)]
pub enum McpCommand {
    /// Serve the browser-agent tools over newline-delimited JSON-RPC on STDIO
    Serve(McpServeArgs),
    /// Internal proxy for a live ACP conversation's host tools
    #[command(hide = true)]
    AuthoringProxy {
        /// Private loopback listener of the owning conversation
        #[arg(long)]
        address: std::net::SocketAddr,
    },
}

#[derive(Debug, Args)]
pub struct McpServeArgs {
    /// Use standard input/output as the local MCP transport
    #[arg(long, default_value_t = false)]
    pub stdio: bool,
    /// Project root containing `.teshi/cdp-endpoint.json`
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// Advertise safe P0 mutation tools (disabled by default)
    #[arg(long, default_value_t = false)]
    pub allow_browser_mutations: bool,
    /// Explicit P2 tool capability allowlist; each entry must also be allowed by policy
    #[arg(long = "allow-privileged-capability", value_parser = ["javascript", "raw-cdp", "cookies", "cookie-values", "content-settings", "extension-management"])]
    pub allow_privileged_capabilities: Vec<String>,
}

#[derive(Debug, Subcommand)]
pub enum WinAppCommand {
    /// Run an explicitly supplied external checker with structured results and evidence
    ExternalCheck {
        /// JSON argv, input and check_timeout_ms; checker must be read-only
        #[arg(long)]
        file: PathBuf,
    },
    /// Execute an explicit bounded visual exploration plan; never creates bindings
    VisualPlan {
        /// JSON with steps and optional observation from a prior capture
        #[arg(long)]
        file: PathBuf,
        /// Physical input requires foreground mode
        #[arg(long, default_value = "auto", value_parser = ["auto", "foreground", "background"])]
        mode: String,
        /// Explicitly permit physical input for this plan
        #[arg(long)]
        allow_interactive_input: bool,
    },
    /// Launch, inspect, wait for, or stop only an executor-owned process instance
    Instance {
        /// JSON action with argv for launch or instance token for status/wait/stop
        #[arg(long)]
        file: PathBuf,
    },
    /// Query the supervisor without waiting for UI Automation
    Health,
    /// Cancel only the active request with this identity; never repeat its action
    Cancel {
        /// Active request identity reported by health
        #[arg(long)]
        request_id: String,
    },
    /// Save a visible UIA element as lossless PNG
    Screenshot(WinAppScreenshotArgs),
    /// Compare a visible UIA element with a PNG baseline
    AssertScreenshot(WinAppAssertScreenshotArgs),
    /// List visible top-level windows for attach
    ListWindows,
    /// Show WinApp executor and target integrity diagnostics
    Status,
    /// Attach to an existing WinUI3/native window
    Attach(WinAppAttachArgs),
    /// Launch an app and attach to its first visible window
    Launch(WinAppLaunchArgs),
    /// Read UI Automation tree and interactive element snapshot
    Snapshot(WinAppSnapshotArgs),
    /// Highlight a UIA selector in the attached app
    Highlight(WinAppSelectorArgs),
    /// Clear active WinUI3 highlight
    ClearHighlight,
    /// Execute one locator action in the attached app
    Execute(WinAppExecuteArgs),
    /// Replay confirmed UIA step bindings
    Replay(WinAppReplayArgs),
    /// Windows shell automation (taskbar notification area)
    Shell(WinAppShellArgs),
    /// Wait for a process window to become visible or hidden
    WaitWindow(WinAppWaitWindowArgs),
}

/// HTTP API BDD sidecar (`teshi api`).
#[derive(Debug, Subcommand)]
pub enum ApiCommand {
    /// Start (or reuse) the loopback API sidecar and write `.teshi/api-endpoint.json`
    Serve(ApiServeArgs),
    /// Check sidecar health (`ping` / `doctor`)
    Doctor,
    /// Stop the sidecar recorded in `.teshi/api-endpoint.json`
    Stop,
    /// Fetch one stored HTTP exchange (redacted by default)
    Exchange(ApiExchangeArgs),
}

/// Arguments for `teshi api serve`.
#[derive(Debug, Args)]
pub struct ApiServeArgs {
    /// Project directory (default: current working directory)
    #[arg(long)]
    pub project: Option<PathBuf>,
}

/// Arguments for `teshi api exchange`.
#[derive(Debug, Args)]
pub struct ApiExchangeArgs {
    /// Exchange id from an `http_exchange` event
    pub id: String,
    /// Return unredacted headers and bodies (inspector expand)
    #[arg(long)]
    pub plaintext: bool,
}

#[derive(Debug, Args)]
pub struct WinAppAttachArgs {
    /// Native top-level window handle
    #[arg(long)]
    pub hwnd: Option<u64>,
    /// Case-insensitive title fragment
    #[arg(long)]
    pub title: Option<String>,
    /// Process identifier owning the target window
    #[arg(long)]
    pub pid: Option<u32>,
    /// Case-insensitive process executable name fragment
    #[arg(long)]
    pub process_name: Option<String>,
}

#[derive(Debug, Args)]
pub struct WinAppLaunchArgs {
    /// App executable path
    pub path: String,
    /// Start the WinApp executor and target through the Windows UAC boundary
    #[arg(long)]
    pub elevated: bool,
    /// Optional title fragment to prefer after launch
    #[arg(long)]
    pub title: Option<String>,
    /// Timeout in milliseconds waiting for a visible window
    #[arg(long, default_value_t = 15000)]
    pub timeout_ms: u64,
    /// Arguments passed to the launched process
    #[arg(last = true)]
    pub args: Vec<String>,
}

#[derive(Debug, Args)]
pub struct WinAppSnapshotArgs {
    /// Timeout in milliseconds waiting for the sidecar response
    #[arg(long, default_value_t = 60_000)]
    pub timeout_ms: u64,
}

#[derive(Debug, Args)]
pub struct WinAppSelectorArgs {
    /// UIA selector, e.g. uia:automation_id=LoginButton
    pub selector: String,
}

/// Lossless UIA element capture arguments.
#[derive(Debug, Args)]
pub struct WinAppScreenshotArgs {
    /// UIA selector identifying exactly one visible interactive element
    #[arg(long)]
    pub selector: String,
    /// Destination PNG path
    #[arg(long)]
    pub out: PathBuf,
}

/// Pixel comparison arguments for a visible UIA element.
#[derive(Debug, Args)]
pub struct WinAppAssertScreenshotArgs {
    /// UIA selector identifying exactly one visible interactive element
    #[arg(long)]
    pub selector: String,
    /// Baseline PNG path
    #[arg(long)]
    pub baseline: PathBuf,
    /// Failure difference PNG path
    #[arg(long)]
    pub diff_out: PathBuf,
    /// Maximum allowed absolute difference in each RGB channel
    #[arg(long, default_value_t = 8)]
    pub pixel_tolerance: u8,
}

#[derive(Debug, Args)]
pub struct WinAppExecuteArgs {
    /// UIA selector to execute against
    #[arg(long)]
    pub selector: String,
    /// Action to execute; `click` uses UIA activation, while `pointer_click`
    /// moves the real pointer and requires --mode foreground --allow-interactive-input
    #[arg(long, default_value = "click")]
    pub action: String,
    /// Optional input value for fill/assert_text/select/press_key
    #[arg(long)]
    pub value_arg: Option<String>,
    /// Timeout in milliseconds
    #[arg(long, default_value_t = 5000)]
    pub timeout_ms: u64,
    /// Input policy: auto (default), background (strictly non-intrusive), or foreground
    /// (requires --allow-interactive-input); auto/background never inject physical input
    #[arg(
        long,
        default_value = "auto",
        value_parser = ["auto", "background", "foreground"]
    )]
    pub mode: String,
    /// Explicitly permit physical input and focus changes in foreground mode
    #[arg(long)]
    pub allow_interactive_input: bool,
}

/// `teshi winapp shell ...` arguments.
#[derive(Debug, Args)]
pub struct WinAppShellArgs {
    #[command(subcommand)]
    pub command: ShellCommand,
}

/// Shell automation surfaces outside the attached application.
#[derive(Debug, Subcommand)]
pub enum ShellCommand {
    /// Notification area (system tray) operations
    Tray(WinAppTrayArgs),
}

/// `teshi winapp shell tray ...` arguments.
#[derive(Debug, Args)]
pub struct WinAppTrayArgs {
    #[command(subcommand)]
    pub command: TrayCommand,
}

/// Notification area operations.
#[derive(Debug, Subcommand)]
pub enum TrayCommand {
    /// List notification area icons with tooltip name, area, and bounds
    List,
    /// Click a notification area icon by tooltip name
    Click(WinAppTrayClickArgs),
}

/// `teshi winapp shell tray click` arguments.
#[derive(Debug, Args)]
pub struct WinAppTrayClickArgs {
    /// Icon tooltip name (exact, case-insensitive)
    #[arg(long)]
    pub name: String,
    /// Disambiguate same-named icons by owning process id
    #[arg(long)]
    pub pid: Option<u32>,
    /// Mouse button to inject
    #[arg(long, default_value = "left", value_parser = ["left", "right"])]
    pub button: String,
    /// Number of clicks to inject (2 = double click)
    #[arg(long, default_value_t = 1)]
    pub count: u32,
    /// Input policy: auto (default), background (rejects physical input), or foreground (requires permission)
    #[arg(
        long,
        default_value = "auto",
        value_parser = ["auto", "background", "foreground"]
    )]
    pub mode: String,
    /// Explicitly permit physical input and focus changes in foreground mode
    #[arg(long)]
    pub allow_interactive_input: bool,
    /// Timeout in milliseconds for icon resolution and overflow opening
    #[arg(long, default_value_t = 10000)]
    pub timeout_ms: u64,
}

/// `teshi winapp wait-window` arguments.
#[derive(Debug, Args)]
pub struct WinAppWaitWindowArgs {
    /// Process identifier that owns the window
    #[arg(long)]
    pub pid: u32,
    /// Wait until a visible window exists (default)
    #[arg(long, conflicts_with = "hidden")]
    pub visible: bool,
    /// Wait until no visible window exists
    #[arg(long, conflicts_with = "visible")]
    pub hidden: bool,
    /// Timeout in milliseconds
    #[arg(long, default_value_t = 10000)]
    pub timeout_ms: u64,
}

#[derive(Debug, Args)]
pub struct WinAppReplayArgs {
    /// Feature path relative to project root; defaults to active step feature
    #[arg(long)]
    pub feature: Option<String>,
    /// Replay one named scenario, including its background and all source steps
    #[arg(long)]
    pub scenario: Option<String>,
    /// Only replay bindings up to this source line
    #[arg(long)]
    pub until_line: Option<usize>,
    /// Print planned actions without executing them
    #[arg(long)]
    pub dry_run: bool,
    /// Replay without prompting between steps
    #[arg(long)]
    pub non_interactive: bool,
    /// Alias for --non-interactive
    #[arg(long)]
    pub yes: bool,
    /// Launch this executable and attach before replay (when not already attached)
    #[arg(long)]
    pub launch: Option<String>,
    /// Input policy for each replay step: auto (default), background, or foreground
    #[arg(
        long,
        default_value = "auto",
        value_parser = ["auto", "background", "foreground"]
    )]
    pub mode: String,
    /// Explicitly permit physical input and focus changes in foreground mode
    #[arg(long)]
    pub allow_interactive_input: bool,
    /// Report this replay as runner protocol case events for CASE_ID on
    /// stdout (used by the `builtin = "winapp"` runner); progress goes to stderr
    #[arg(long, value_name = "CASE_ID", hide = true)]
    pub emit_runner_protocol: Option<String>,
    /// Evidence directory owned by the spawning runner; captures and protocol
    /// events are written for it instead of a private run.
    #[arg(long, value_name = "DIR", hide = true)]
    pub evidence_dir: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum TerminalCommand {
    /// Start the terminal sidecar (blocking, press Ctrl+C to stop)
    ServeEmbedded,
    /// Read the current terminal screen as a structured JSON grid
    Snapshot,
    /// Query terminal process state (low-cost polling)
    Status,
    /// Execute a command and wait for completion
    Exec(TerminalExecArgs),
    /// Write text to the terminal stdin
    Send(TerminalSendArgs),
    /// Resize the terminal viewport
    Resize(TerminalResizeArgs),
    /// Kill the current terminal session
    Kill,
}

#[derive(Debug, Args)]
pub struct TerminalExecArgs {
    /// Command to execute in the shell
    pub command: String,
    /// Timeout in milliseconds (default: 60000)
    #[arg(long, default_value_t = 60_000)]
    pub timeout_ms: u64,
}

#[derive(Debug, Args)]
pub struct TerminalSendArgs {
    /// Text to write to the terminal
    pub text: String,
    /// Append a newline after the text
    #[arg(long)]
    pub newline: bool,
}

#[derive(Debug, Args)]
pub struct TerminalResizeArgs {
    /// Number of columns
    pub cols: u16,
    /// Number of rows
    pub rows: u16,
}

#[derive(Debug, Subcommand)]
pub enum AuthCommand {
    /// Store an API key for a provider
    Login {
        /// Provider name (e.g. openai, deepseek, ollama)
        #[arg(long, short)]
        provider: Option<String>,
    },
    /// List stored providers (without showing keys)
    List,
    /// Remove a stored provider credential
    Remove {
        /// Provider name to remove
        provider: String,
    },
    /// Show configuration and connectivity status
    Status,
    /// Migrate API keys from environment variables to secure storage
    Migrate,
}

#[derive(Debug, Subcommand)]
pub enum DaemonCommand {
    /// Start the daemon if not already running
    Start,
    /// Stop the running daemon
    Stop {
        /// Force-close the verified daemon if graceful shutdown does not finish
        #[arg(long)]
        force: bool,
    },
    /// Show status, connected clients, and active background sessions
    Status {
        /// Print status as JSON
        #[arg(long)]
        json: bool,
    },
    /// Restart the running daemon cleanly
    Restart {
        /// Force-close the verified daemon if graceful shutdown does not finish
        #[arg(long)]
        force: bool,
    },
    /// Print recent lines from the user-level daemon log file
    Logs {
        /// Number of trailing lines to show
        #[arg(long, default_value_t = 50)]
        tail: usize,
    },
}

#[derive(Debug, Subcommand)]
pub enum GenerateCommand {
    /// Generate PageObject from recorded steps or feature bindings
    Po {
        /// Path to scenario JSON file
        #[arg(value_name = "SCENARIO_JSON")]
        scenario: Option<String>,
        /// Feature path to read bindings from
        #[arg(long)]
        feature: Option<String>,
        /// Output file
        #[arg(long, short = 'o')]
        output: Option<String>,
    },
    /// Generate behave step definitions from a PageObject
    Steps {
        /// Path to PageObject .py file
        #[arg(value_name = "PO_FILE")]
        page_object: Option<String>,
        /// Feature path to read bindings from (generates PO first, then steps)
        #[arg(long)]
        feature: Option<String>,
        /// Output file
        #[arg(long, short = 'o')]
        output: Option<String>,
    },
    /// Generate a complete behave BDD project
    Project {
        /// Feature path relative to project root (required)
        #[arg(long)]
        feature: String,
        /// Output directory (default: generated)
        #[arg(long, short = 'o', default_value = "generated")]
        output: String,
    },
}

impl Command {
    /// Builds run options from the `run` subcommand, resolving deprecated flags.
    pub fn run_options(
        path: Option<String>,
        scenario: Option<String>,
        runner_cmd: Option<String>,
        runner_arg: Option<Vec<String>>,
        runner_cwd: Option<String>,
        report: Option<String>,
        feature: Option<String>,
    ) -> crate::runner::RunCliOptions {
        let path = path.or(feature).map(PathBuf::from);
        crate::runner::RunCliOptions {
            path,
            scenario,
            runner_cmd,
            runner_args: runner_arg.unwrap_or_default(),
            runner_cwd: runner_cwd.map(PathBuf::from),
            report_path: report.map(PathBuf::from),
            ..Default::default()
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum TraceCommand {
    /// List all exploration traces
    List,
    /// Show details of a specific trace
    Show {
        /// Trace session ID (e.g. 'explore-1234567890')
        id: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{CommandFactory, Parser};

    fn browser_command(cli: Cli) -> BrowserCommand {
        let Some(Command::Browser { action }) = cli.command else {
            panic!("expected browser subcommand");
        };
        *action
    }

    #[test]
    fn cli_command_factory_has_valid_args() {
        Cli::command().debug_assert();
    }

    #[test]
    fn testpoints_link_add_parses_the_target_range_and_json() {
        let cli = Cli::try_parse_from([
            "teshi",
            "testpoints",
            "link",
            "add",
            "tp-1",
            "--document",
            "doc-9",
            "--range",
            "0:14",
            "--json",
            "--project",
            "/tmp/project",
        ])
        .expect("parse testpoints link add");
        let Some(Command::Testpoints {
            action:
                TestpointsCommand::Link {
                    action:
                        TestpointLinkCommand::Add {
                            base,
                            document,
                            range,
                        },
                },
        }) = cli.command
        else {
            panic!("expected testpoints link add");
        };
        assert_eq!(base.test_point_id, "tp-1");
        assert_eq!(
            base.project.as_deref(),
            Some(std::path::Path::new("/tmp/project"))
        );
        assert!(base.json);
        assert_eq!(document, "doc-9");
        assert_eq!(range, "0:14");
    }

    #[test]
    fn testpoints_link_update_leaves_the_selector_optional() {
        let cli = Cli::try_parse_from([
            "teshi",
            "testpoints",
            "link",
            "update",
            "tp-1",
            "--to-document",
            "doc-9",
            "--to-range",
            "0:14",
        ])
        .expect("parse testpoints link update");
        let Some(Command::Testpoints {
            action:
                TestpointsCommand::Link {
                    action:
                        TestpointLinkCommand::Update {
                            document,
                            range,
                            to_document,
                            to_range,
                            ..
                        },
                },
        }) = cli.command
        else {
            panic!("expected testpoints link update");
        };
        assert!(document.is_none(), "selector document should be optional");
        assert!(range.is_none(), "selector range should be optional");
        assert_eq!(to_document, "doc-9");
        assert_eq!(to_range, "0:14");
    }

    #[test]
    fn testpoints_list_defaults_to_the_current_directory() {
        let cli = Cli::try_parse_from(["teshi", "testpoints", "list", "--json"])
            .expect("parse testpoints list");
        let Some(Command::Testpoints {
            action: TestpointsCommand::List { project, json },
        }) = cli.command
        else {
            panic!("expected testpoints list");
        };
        assert!(project.is_none());
        assert!(json);
    }

    #[test]
    fn install_skill_parses_dry_run_and_yes() {
        let cli = Cli::try_parse_from(["teshi", "install-skill", "--dry-run", "--yes"])
            .expect("parse install-skill");
        let Some(Command::InstallSkill { dry_run, yes }) = cli.command else {
            panic!("expected install-skill subcommand");
        };
        assert!(dry_run);
        assert!(yes);
    }

    #[test]
    fn browser_execute_accepts_selector_and_value_arg() {
        let cli = Cli::try_parse_from([
            "teshi",
            "browser",
            "execute",
            "--selector",
            "input[name=email]",
            "--action",
            "fill",
            "--value-arg",
            "test@example.com",
        ])
        .expect("parse browser execute");
        let BrowserCommand::Execute(args) = browser_command(cli) else {
            panic!("expected browser execute subcommand");
        };
        assert_eq!(args.selector.as_deref(), Some("input[name=email]"));
        assert_eq!(args.action, "fill");
        assert_eq!(args.value_arg.as_deref(), Some("test@example.com"));
    }

    #[test]
    fn browser_execute_accepts_reference_pointer_and_typed_wait() {
        let cli = Cli::try_parse_from([
            "teshi",
            "browser",
            "execute",
            "--reference",
            "@e1",
            "--page-revision",
            "revision-a",
            "--snapshot-id",
            "snapshot-a",
            "--action",
            "pointer_click",
            "--wait-text",
            "Saved",
            "--focus",
            "--session",
            "profile-a",
            "--window",
            "7",
            "--tab",
            "42",
            "--lease-token",
            "lease-a",
        ])
        .expect("parse reference pointer action");
        let BrowserCommand::Execute(args) = browser_command(cli) else {
            panic!("expected browser execute subcommand");
        };
        assert_eq!(args.reference.as_deref(), Some("@e1"));
        assert_eq!(args.action, "pointer_click");
        assert_eq!(args.wait_text.as_deref(), Some("Saved"));
        assert!(args.focus);
    }

    #[test]
    fn browser_execute_accepts_monitoring_and_explicit_upload_files() {
        let cli = Cli::try_parse_from([
            "teshi",
            "browser",
            "execute",
            "--selector",
            "input[type=file]",
            "--action",
            "upload",
            "--file",
            "fixtures/avatar.png",
            "--file",
            "fixtures/profile.json",
            "--monitor",
        ])
        .expect("parse monitored upload action");
        let BrowserCommand::Execute(args) = browser_command(cli) else {
            panic!("expected browser execute subcommand");
        };
        assert_eq!(args.action, "upload");
        assert_eq!(args.files.len(), 2);
        assert!(args.monitor);
    }

    #[test]
    fn browser_execute_rejects_legacy_value_flag_for_action_input() {
        let err = Cli::try_parse_from([
            "teshi",
            "browser",
            "execute",
            "--selector",
            "h1",
            "--action",
            "assert_text",
            "--value",
            "Welcome",
        ])
        .expect_err("legacy --value should not parse as action input");
        let msg = err.to_string();
        assert!(
            msg.contains("value") || msg.contains("unexpected"),
            "unexpected error: {msg}"
        );
    }

    #[test]
    fn browser_locator_accepts_explicit_target_lease_and_intent() {
        let cli = Cli::try_parse_from([
            "teshi",
            "browser",
            "locator",
            "--session",
            "profile-a",
            "--window",
            "7",
            "--tab",
            "42",
            "--lease-token",
            "lease-a",
            "--role",
            "button",
            "--text",
            "Save",
            "--test-id-attribute",
            "data-qa",
        ])
        .expect("parse browser locator");
        let BrowserCommand::Locator(args) = browser_command(cli) else {
            panic!("expected browser locator subcommand");
        };
        assert_eq!(args.target.session.as_deref(), Some("profile-a"));
        assert_eq!(args.target.window, Some(7));
        assert_eq!(args.target.tab, Some(42));
        assert_eq!(args.target.lease_token.as_deref(), Some("lease-a"));
        assert_eq!(args.role.as_deref(), Some("button"));
        assert_eq!(args.test_id_attributes, ["data-qa"]);
    }

    #[test]
    fn browser_lease_acquire_has_bounded_owner_inputs() {
        let cli = Cli::try_parse_from([
            "teshi",
            "browser",
            "lease",
            "acquire",
            "--session",
            "profile-b",
            "--owner",
            "agent-two",
            "--ttl",
            "45",
        ])
        .expect("parse browser lease acquire");
        let BrowserCommand::Lease {
            action: BrowserLeaseCommand::Acquire(args),
        } = browser_command(cli)
        else {
            panic!("expected browser lease acquire subcommand");
        };
        assert_eq!(args.session, "profile-b");
        assert_eq!(args.owner, "agent-two");
        assert_eq!(args.ttl, 45);
    }

    #[test]
    fn browser_locator_accepts_legacy_hyphen_leading_lease_token() {
        let cli = Cli::try_parse_from([
            "teshi",
            "browser",
            "locator",
            "--session",
            "profile-a",
            "--window",
            "7",
            "--tab",
            "42",
            "--lease-token",
            "-legacy-token",
            "--role",
            "button",
        ])
        .expect("parse a lease token beginning with a hyphen");
        let BrowserCommand::Locator(args) = browser_command(cli) else {
            panic!("expected browser locator subcommand");
        };
        assert_eq!(args.target.lease_token.as_deref(), Some("-legacy-token"));
    }

    #[test]
    fn browser_console_start_accepts_target_filters_and_limits() {
        let cli = Cli::try_parse_from([
            "teshi",
            "browser",
            "console",
            "start",
            "--session",
            "profile-a",
            "--window",
            "7",
            "--tab",
            "42",
            "--lease-token",
            "lease-a",
            "--level",
            "info,error",
            "--max-entries",
            "200",
            "--sensitive-field",
            "account-id",
        ])
        .expect("parse console capture start");
        let BrowserCommand::Console {
            action: BrowserConsoleCommand::Start(args),
        } = browser_command(cli)
        else {
            panic!("expected browser console start subcommand");
        };
        assert_eq!(args.level, ["info", "error"]);
        assert_eq!(args.max_entries, Some(200));
        assert_eq!(args.sensitive_fields, ["account-id"]);
    }

    #[test]
    fn browser_grant_create_requires_explicit_scope_inputs() {
        let cli = Cli::try_parse_from([
            "teshi",
            "browser",
            "grant",
            "create",
            "--capability",
            "javascript",
            "--yes",
            "--session",
            "profile-a",
            "--window",
            "7",
            "--tab",
            "42",
            "--lease-token",
            "lease-a",
        ])
        .expect("parse privileged grant create");
        let BrowserCommand::Grant {
            action: BrowserGrantCommand::Create(args),
        } = browser_command(cli)
        else {
            panic!("expected browser grant create");
        };
        assert_eq!(args.capability, "javascript");
        assert!(args.yes);
        assert_eq!(args.target.session.as_deref(), Some("profile-a"));
    }

    #[test]
    fn browser_cookie_values_require_distinct_value_grant() {
        let cli = Cli::try_parse_from([
            "teshi",
            "browser",
            "cookies",
            "--grant-token",
            "metadata-grant",
            "--include-values",
            "--value-grant-token",
            "value-grant",
            "--session",
            "profile-a",
            "--window",
            "7",
            "--tab",
            "42",
            "--lease-token",
            "lease-a",
        ])
        .expect("parse privileged Cookie listing");
        let BrowserCommand::Cookies(args) = browser_command(cli) else {
            panic!("expected browser cookies subcommand");
        };
        assert!(args.include_values);
        assert_eq!(args.value_grant_token.as_deref(), Some("value-grant"));
    }

    #[test]
    fn browser_privileged_metadata_commands_parse_scoped_inputs() {
        let setting = Cli::try_parse_from([
            "teshi",
            "browser",
            "content-setting",
            "notifications",
            "--value",
            "block",
            "--grant-token",
            "setting-grant",
            "--session",
            "profile-a",
            "--window",
            "7",
            "--tab",
            "42",
            "--lease-token",
            "lease-a",
        ])
        .expect("parse content setting command");
        let BrowserCommand::ContentSetting(args) = browser_command(setting) else {
            panic!("expected content-setting subcommand");
        };
        assert_eq!(args.setting, "notifications");
        assert_eq!(args.value.as_deref(), Some("block"));

        let extensions = Cli::try_parse_from([
            "teshi",
            "browser",
            "extensions",
            "--grant-token",
            "management-grant",
            "--session",
            "profile-a",
            "--window",
            "7",
            "--tab",
            "42",
            "--lease-token",
            "lease-a",
        ])
        .expect("parse extension metadata command");
        let BrowserCommand::Extensions(args) = browser_command(extensions) else {
            panic!("expected extensions subcommand");
        };
        assert_eq!(args.max_entries, 200);
    }

    #[test]
    fn browser_network_detail_requires_explicit_body_flag_for_body_limit() {
        let cli = Cli::try_parse_from([
            "teshi",
            "browser",
            "network",
            "detail",
            "request-1",
            "--session",
            "profile-a",
            "--window",
            "7",
            "--tab",
            "42",
            "--lease-token",
            "lease-a",
            "--include-body",
            "--max-body-bytes",
            "65536",
        ])
        .expect("parse network detail");
        let BrowserCommand::Network {
            action: BrowserNetworkCommand::Detail(args),
        } = browser_command(cli)
        else {
            panic!("expected browser network detail subcommand");
        };
        assert_eq!(args.network_request_id, "request-1");
        assert!(args.include_body);
        assert_eq!(args.max_body_bytes, Some(65_536));

        Cli::try_parse_from([
            "teshi",
            "browser",
            "network",
            "detail",
            "request-1",
            "--session",
            "profile-a",
            "--window",
            "7",
            "--tab",
            "42",
            "--lease-token",
            "lease-a",
            "--max-body-bytes",
            "65536",
        ])
        .expect_err("body limit without --include-body must fail");
    }

    #[test]
    fn browser_network_start_requires_and_normalizes_repeatable_exact_hosts() {
        let cli = Cli::try_parse_from([
            "teshi",
            "browser",
            "network",
            "start",
            "--host",
            "API.Example.Test.",
            "--host",
            "uploads.example.test",
            "--request-body",
            "--max-request-body-bytes",
            "65536",
        ])
        .expect("parse filtered network capture");
        let BrowserCommand::Network {
            action: BrowserNetworkCommand::Start(args),
        } = browser_command(cli)
        else {
            panic!("expected browser network start subcommand");
        };
        assert_eq!(args.hosts, ["api.example.test", "uploads.example.test"]);
        assert!(args.request_body);
        assert_eq!(args.max_request_body_bytes, Some(65_536));

        Cli::try_parse_from(["teshi", "browser", "network", "start"])
            .expect_err("network start without --host must fail");
    }

    #[test]
    fn browser_network_start_rejects_non_hostname_filters() {
        for invalid in [
            "https://api.example.test",
            "api.example.test:443",
            "api.example.test/v1",
            "*.example.test",
            "user@example.test",
        ] {
            let result =
                Cli::try_parse_from(["teshi", "browser", "network", "start", "--host", invalid]);
            assert!(result.is_err(), "{invalid} must be rejected");
        }
    }

    #[test]
    fn mcp_stdio_server_accepts_project_root() {
        let cli = Cli::try_parse_from(["teshi", "mcp", "serve", "--stdio", "--project", "."])
            .expect("parse MCP server command");
        let Some(Command::Mcp {
            action: McpCommand::Serve(args),
        }) = cli.command
        else {
            panic!("expected mcp serve subcommand");
        };
        assert!(args.stdio);
        assert_eq!(args.project.as_deref(), Some(std::path::Path::new(".")));
    }

    #[test]
    fn winapp_execute_accepts_uia_selector_and_value_arg() {
        let cli = Cli::try_parse_from([
            "teshi",
            "winapp",
            "execute",
            "--selector",
            "uia:automation_id=SearchBox",
            "--action",
            "fill",
            "--value-arg",
            "hello",
        ])
        .expect("parse winapp execute");
        let Some(Command::WinApp {
            action: WinAppCommand::Execute(args),
        }) = cli.command
        else {
            panic!("expected winapp execute subcommand");
        };
        assert_eq!(args.selector, "uia:automation_id=SearchBox");
        assert_eq!(args.action, "fill");
        assert_eq!(args.value_arg.as_deref(), Some("hello"));
        assert_eq!(args.mode, "auto");
    }

    #[test]
    fn winapp_input_policy_accepts_three_modes_and_rejects_unknown_values() {
        for mode in ["auto", "background", "foreground"] {
            let cli = Cli::try_parse_from([
                "teshi",
                "winapp",
                "execute",
                "--selector",
                "uia:name=Save",
                "--action",
                "click",
                "--mode",
                mode,
            ])
            .expect("parse supported WinApp input policy");
            let Some(Command::WinApp {
                action: WinAppCommand::Execute(args),
            }) = cli.command
            else {
                panic!("expected winapp execute subcommand");
            };
            assert_eq!(args.mode, mode);
        }

        assert!(
            Cli::try_parse_from([
                "teshi",
                "winapp",
                "execute",
                "--selector",
                "uia:name=Save",
                "--action",
                "click",
                "--mode",
                "physical",
            ])
            .is_err()
        );
    }

    #[test]
    fn winapp_launch_accepts_elevated_mode_without_changing_path_arguments() {
        let cli = Cli::try_parse_from([
            "teshi",
            "winapp",
            "launch",
            "--elevated",
            "C:\\Apps\\Enhook.exe",
            "--",
            "--profile",
            "test",
        ])
        .expect("parse elevated winapp launch");
        let Some(Command::WinApp {
            action: WinAppCommand::Launch(args),
        }) = cli.command
        else {
            panic!("expected winapp launch subcommand");
        };
        assert!(args.elevated);
        assert_eq!(args.path, "C:\\Apps\\Enhook.exe");
        assert_eq!(args.args, ["--profile", "test"]);
    }

    #[test]
    fn winapp_launch_without_elevated_keeps_the_existing_default() {
        let cli = Cli::try_parse_from(["teshi", "winapp", "launch", "C:\\Apps\\Enhook.exe"])
            .expect("parse ordinary winapp launch");
        let Some(Command::WinApp {
            action: WinAppCommand::Launch(args),
        }) = cli.command
        else {
            panic!("expected winapp launch subcommand");
        };
        assert!(!args.elevated);
        assert_eq!(args.path, "C:\\Apps\\Enhook.exe");
    }

    #[test]
    fn winapp_attach_accepts_title() {
        let cli = Cli::try_parse_from(["teshi", "winapp", "attach", "--title", "My App"])
            .expect("parse winapp attach");
        let Some(Command::WinApp {
            action: WinAppCommand::Attach(args),
        }) = cli.command
        else {
            panic!("expected winapp attach subcommand");
        };
        assert_eq!(args.title.as_deref(), Some("My App"));
    }

    #[test]
    fn winapp_shell_tray_list_parses() {
        let cli = Cli::try_parse_from(["teshi", "winapp", "shell", "tray", "list"])
            .expect("parse winapp shell tray list");
        let Some(Command::WinApp {
            action: WinAppCommand::Shell(args),
        }) = cli.command
        else {
            panic!("expected winapp shell subcommand");
        };
        assert!(matches!(
            args.command,
            ShellCommand::Tray(ref tray) if matches!(tray.command, TrayCommand::List)
        ));
    }

    #[test]
    fn winapp_shell_tray_click_parses_name_pid_and_policy() {
        let cli = Cli::try_parse_from([
            "teshi",
            "winapp",
            "shell",
            "tray",
            "click",
            "--name",
            "Enhook",
            "--pid",
            "36788",
            "--button",
            "left",
            "--count",
            "2",
            "--mode",
            "auto",
            "--timeout-ms",
            "8000",
        ])
        .expect("parse winapp shell tray click");
        let Some(Command::WinApp {
            action: WinAppCommand::Shell(args),
        }) = cli.command
        else {
            panic!("expected winapp shell subcommand");
        };
        let ShellCommand::Tray(tray) = args.command;
        let TrayCommand::Click(click) = tray.command else {
            panic!("expected tray click subcommand");
        };
        assert_eq!(click.name, "Enhook");
        assert_eq!(click.pid, Some(36788));
        assert_eq!(click.button, "left");
        assert_eq!(click.count, 2);
        assert_eq!(click.mode, "auto");
        assert_eq!(click.timeout_ms, 8000);
    }

    #[test]
    fn winapp_shell_tray_click_rejects_unknown_button_and_mode() {
        assert!(
            Cli::try_parse_from([
                "teshi", "winapp", "shell", "tray", "click", "--name", "Enhook", "--button",
                "middle",
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "teshi", "winapp", "shell", "tray", "click", "--name", "Enhook", "--mode",
                "physical",
            ])
            .is_err()
        );
    }

    #[test]
    fn winapp_wait_window_parses_pid_and_state() {
        let cli = Cli::try_parse_from([
            "teshi",
            "winapp",
            "wait-window",
            "--pid",
            "36788",
            "--visible",
            "--timeout-ms",
            "10000",
        ])
        .expect("parse winapp wait-window");
        let Some(Command::WinApp {
            action: WinAppCommand::WaitWindow(args),
        }) = cli.command
        else {
            panic!("expected winapp wait-window subcommand");
        };
        assert_eq!(args.pid, 36788);
        assert!(args.visible);
        assert!(!args.hidden);
        assert_eq!(args.timeout_ms, 10000);
    }

    #[test]
    fn winapp_wait_window_defaults_to_visible_and_rejects_conflicting_state() {
        let cli = Cli::try_parse_from(["teshi", "winapp", "wait-window", "--pid", "1"])
            .expect("parse winapp wait-window defaults");
        let Some(Command::WinApp {
            action: WinAppCommand::WaitWindow(args),
        }) = cli.command
        else {
            panic!("expected winapp wait-window subcommand");
        };
        assert!(!args.visible);
        assert!(!args.hidden);
        assert_eq!(args.timeout_ms, 10000);

        assert!(
            Cli::try_parse_from([
                "teshi",
                "winapp",
                "wait-window",
                "--pid",
                "1",
                "--visible",
                "--hidden",
            ])
            .is_err()
        );
    }

    #[test]
    fn teshi_without_subcommand_does_not_select_requirements() {
        let cli = Cli::try_parse_from(["teshi"]).expect("parse teshi");
        assert!(cli.command.is_none());
    }

    #[test]
    fn requirements_path_and_import_project_still_parse() {
        let path = Cli::try_parse_from(["teshi", "requirements", "path"]).expect("parse path");
        assert!(matches!(
            path.command,
            Some(Command::Requirements {
                action: RequirementsCommand::Path
            })
        ));
        let import = Cli::try_parse_from(["teshi", "requirements", "import-project", "--dry-run"])
            .expect("parse import-project");
        let Some(Command::Requirements {
            action: RequirementsCommand::ImportProject { dry_run, .. },
        }) = import.command
        else {
            panic!("expected import-project");
        };
        assert!(dry_run);
    }

    #[test]
    fn requirements_list_rejects_conflicting_filters() {
        Cli::try_parse_from([
            "teshi",
            "requirements",
            "list",
            "--iteration",
            "Sprint 12",
            "--unassigned",
        ])
        .expect_err("iteration and unassigned conflict");
    }

    #[test]
    fn requirements_set_iteration_requires_flag() {
        Cli::try_parse_from([
            "teshi",
            "requirements",
            "set-iteration",
            "doc-12",
            "Sprint 12",
        ])
        .expect_err("iteration value must use --iteration");
        let cli = Cli::try_parse_from([
            "teshi",
            "requirements",
            "set-iteration",
            "doc-12",
            "doc-13",
            "--iteration",
            "Sprint 12",
        ])
        .expect("parse set-iteration");
        let Some(Command::Requirements {
            action:
                RequirementsCommand::SetIteration {
                    refs, iteration, ..
                },
        }) = cli.command
        else {
            panic!("expected set-iteration");
        };
        assert_eq!(refs, ["doc-12", "doc-13"]);
        assert_eq!(iteration, "Sprint 12");
    }

    #[test]
    fn version_flag_uses_product_display() {
        let command = Cli::command().version(crate::version_display());
        let err = command
            .try_get_matches_from(["teshi", "-V"])
            .expect_err("version flag exits");
        let rendered = err.render().to_string();
        assert!(
            rendered.contains(crate::version_display()),
            "version output: {rendered:?}"
        );
    }
}
